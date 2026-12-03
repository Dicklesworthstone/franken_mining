//! Monthly ERP trial-balance mirror planner, open/closed re-extraction drift handler,
//! go-live `PeriodBalances` migration planner, `I1` `fa assert-balance` attestation, and
//! `FA-ACC-14` live conformance (`ADR-ERP-MIRROR-01`, `bd-l7mc.3`).
//!
//! For any book with `ledger_of_record = "erp:<system>"`, the ERP stays the statutory ledger
//! and the ERP mirror is the sole trunk channel into `franken_accounting` (`I3`). Every money
//! amount uses exact signed integer minor units (`i128`: Debit `+`, Credit `-`); nothing is
//! ever plugged or implicitly converted. Large periods split strictly by whole balanced ERP
//! documents, never by account.
//!
//! Never writes to any ERP, never embeds real issuer or personal data, and never retries an
//! exit-9 `fa` post blindly (reconcile by `idempotency_key` first).
//!
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::path::Path;
use std::time::Duration;

use fmine_core::hash::{Digest32, blake3_hash};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::omf::json::{self, Json};
use fmine_registry::books::{BookRow, LedgerOfRecord};
use fmine_runtime::WallClock;
use fmine_runtime::process::run_program_with_timeout;
use fmine_runtime::region::{Cx, FinanceBridgeRegion, Region, RegionKind};

use crate::erp_match::{
    MatchReport, MatchState, RawSapExtractRow, SapLine, append_extract_field, append_extract_rows,
};
use crate::merkle_fold::{PostingSide, format_minor_amount};
use crate::token::SiteExtractProfile;
use crate::trunk_guard::{
    FA_MAX_IDEMPOTENCY_KEY_BYTES, FaCommand, TrunkChannel, TrunkPostIntent, plan_trunk_post,
};

/// Maximum legs in one ordinary FA entry (`FACT`, FA `41363acb:registries/limits.toml:25-26`).
pub const FA_MAX_ORDINARY_ENTRY_LEGS: usize = 4_096;

/// Maximum evidence references on one ordinary FA entry
/// (`FACT`, FA `41363acb:registries/limits.toml:64-65`).
pub const FA_MAX_EVIDENCE_REFS: usize = 1_024;

/// Maximum stdout bytes captured from a single `fa --json` subprocess reply.
const MAX_MIRROR_REPLY_BYTES: usize = 4 << 20;

/// Canonical idempotency key prefix shared across FrankenMining bridge slots.
pub const MIRROR_KEY_PREFIX: &str = "fmine1";

/// Canonical slot kind for ERP trial-balance mirror entries.
pub const MIRROR_SLOT_KIND: &str = "mirror";

/// Registered FA currency units and exact decimal scales (`FACT`, FA `41363acb:registries/units.toml`).
///
/// FA has 13 units and zero metal units; the ERP mirror is strictly money-only.
pub const FA_MONEY_CURRENCY_SCALES: [(&str, u8); 8] = [
    ("USD", 2),
    ("EUR", 2),
    ("GBP", 2),
    ("JPY", 0),
    ("CHF", 2),
    ("CAD", 2),
    ("AUD", 2),
    ("KWD", 3),
];

/// Returns the registered FA decimal scale for a money currency unit, refusing metal,
/// commodity, count, or unregistered units (`FACT`, FA `41363acb:registries/units.toml`).
pub fn mirror_currency_scale(unit: &str) -> Result<u8, Refusal> {
    for &(code, scale) in &FA_MONEY_CURRENCY_SCALES {
        if code == unit {
            return Ok(scale);
        }
    }
    Err(Refusal::new(
        RefusalCode::UndeclaredUnitBasisOrTz107,
        format!(
            "ERP mirror is money-only under FA 41363acb; unit '{unit}' is not a registered FA currency"
        ),
    ))
}

/// Formats an exact signed integer minor-unit balance for `fa assert-balance --balance`
/// (debit positive, credit negative, e.g. `150_000` -> `"1500.00 USD"`, `-150_000` -> `"-1500.00 USD"`).
pub fn format_signed_minor_amount(
    signed_minor: i128,
    decimals: u8,
    unit: &str,
) -> Result<String, Refusal> {
    let expected_scale = mirror_currency_scale(unit)?;
    if decimals != expected_scale {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            format!("unit '{unit}' requires decimal scale {expected_scale}, got {decimals}"),
        ));
    }
    let sign = if signed_minor < 0 { "-" } else { "" };
    let mag: u128 = signed_minor.unsigned_abs();
    if decimals == 0 {
        return Ok(format!("{sign}{mag} {unit}"));
    }
    let factor = 10u128.pow(u32::from(decimals));
    let whole = mag / factor;
    let frac = mag % factor;
    let width = usize::from(decimals);
    Ok(format!("{sign}{whole}.{frac:0width$} {unit}"))
}

/// Parses an exact FA `"<signed-decimal> <UNIT>"` balance string back into signed integer minor units.
pub fn parse_signed_minor_amount(raw: &str, expected_unit: &str) -> Result<i128, Refusal> {
    let decimals = mirror_currency_scale(expected_unit)?;
    let (num, unit) = raw.trim().split_once(' ').ok_or_else(|| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("FA amount '{raw}' must have '<decimal> <UNIT>' format"),
        )
    })?;
    if unit != expected_unit {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            format!("FA amount unit '{unit}' does not match expected '{expected_unit}'"),
        ));
    }
    let (neg, unsigned) = match num.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, num),
    };
    let (whole_str, frac_str) = if decimals == 0 {
        if unsigned.contains('.') {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "unit '{expected_unit}' has scale 0; fractional digits not allowed in '{raw}'"
                ),
            ));
        }
        (unsigned, "")
    } else {
        let (w, f) = unsigned.split_once('.').ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("unit '{expected_unit}' requires {decimals} decimal places in '{raw}'"),
            )
        })?;
        if f.len() != usize::from(decimals) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("unit '{expected_unit}' requires {decimals} decimal places in '{raw}'"),
            ));
        }
        (w, f)
    };
    if whole_str.is_empty()
        || !whole_str.bytes().all(|b| b.is_ascii_digit())
        || !frac_str.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("FA amount '{raw}' contains non-digit characters"),
        ));
    }
    let combined = format!("{whole_str}{frac_str}");
    let magnitude: i128 = combined.parse().map_err(|_| {
        Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!("FA amount '{raw}' overflows i128 minor units"),
        )
    })?;
    if neg {
        magnitude.checked_neg().ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("FA amount '{raw}' overflows signed i128"),
            )
        })
    } else {
        Ok(magnitude)
    }
}

/// Builds the canonical monthly mirror idempotency key (`bd-l7mc.3`):
/// - unsplit: `fmine1:<book>:mirror:<cc>:tb:<period>:g<gen>`
/// - split batch `p`: `fmine1:<book>:mirror:<cc>:tb:<period>:g<gen>:p<p>`
///
/// Refuses keys exceeding FA's 64-byte cap (`FA_MAX_IDEMPOTENCY_KEY_BYTES`).
pub fn build_mirror_idempotency_key(
    book_id: &str,
    company_code: &str,
    period: &str,
    generation: u32,
    part: Option<u32>,
) -> Result<String, Refusal> {
    build_scoped_mirror_key(book_id, company_code, "tb", period, generation, part)
}

/// Builds the canonical closed-period adjusting mirror key:
/// `fmine1:<book>:mirror:<cc>:adj:<period>:g<gen>[:p<p>]` (`<= 64` bytes).
pub fn build_mirror_adjusting_key(
    book_id: &str,
    company_code: &str,
    period: &str,
    generation: u32,
    part: Option<u32>,
) -> Result<String, Refusal> {
    build_scoped_mirror_key(book_id, company_code, "adj", period, generation, part)
}

/// Builds the canonical open-period drift reversal key:
/// `fmine1:<book>:mirror:<cc>:rev:<period>:g<gen>[:p<p>]` (`<= 64` bytes).
pub fn build_mirror_reversal_key(
    book_id: &str,
    company_code: &str,
    period: &str,
    generation: u32,
    part: Option<u32>,
) -> Result<String, Refusal> {
    build_scoped_mirror_key(book_id, company_code, "rev", period, generation, part)
}

fn build_scoped_mirror_key(
    book_id: &str,
    company_code: &str,
    kind: &str,
    period: &str,
    generation: u32,
    part: Option<u32>,
) -> Result<String, Refusal> {
    for (label, value) in [
        ("book_id", book_id),
        ("company_code", company_code),
        ("kind", kind),
        ("period", period),
    ] {
        validate_key_segment(label, value)?;
    }
    let key = match part {
        Some(idx) => {
            format!(
                "{MIRROR_KEY_PREFIX}:{book_id}:{MIRROR_SLOT_KIND}:{company_code}:{kind}:{period}:g{generation}:p{idx}"
            )
        }
        None => {
            format!(
                "{MIRROR_KEY_PREFIX}:{book_id}:{MIRROR_SLOT_KIND}:{company_code}:{kind}:{period}:g{generation}"
            )
        }
    };
    if key.len() > FA_MAX_IDEMPOTENCY_KEY_BYTES {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "mirror idempotency key '{key}' length {} exceeds FA limit {} bytes",
                key.len(),
                FA_MAX_IDEMPOTENCY_KEY_BYTES
            ),
        ));
    }
    Ok(key)
}

fn validate_key_segment(label: &str, value: &str) -> Result<(), Refusal> {
    if value.is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("mirror key segment '{label}' must not be empty"),
        ));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_graphic() && b != b':' && b != b'"' && b != b'\\')
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("mirror key segment '{label}' contains invalid characters: '{value}'"),
        ));
    }
    Ok(())
}

fn validate_iso_date(date: &str) -> Result<(), Refusal> {
    let bytes = date.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes[..4].iter().all(u8::is_ascii_digit)
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
        || !bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("effective_date '{date}' must be YYYY-MM-DD"),
        ));
    }
    let year: u16 = date[..4].parse().unwrap_or(0);
    let month: u8 = date[5..7].parse().unwrap_or(0);
    let day: u8 = date[8..10].parse().unwrap_or(0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap =
                (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
            if leap { 29 } else { 28 }
        }
        _ => 0,
    };
    if year == 0 || max_day == 0 || !(1..=max_day).contains(&day) {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("effective_date '{date}' is not a valid calendar date"),
        ));
    }
    Ok(())
}

fn validate_cli_value(label: &str, value: &str) -> Result<(), Refusal> {
    if value.is_empty()
        || value.trim() != value
        || value.starts_with('-')
        || value.chars().any(char::is_control)
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "CLI value '{label}' must be non-empty, trimmed, non-flag, and free of control characters"
            ),
        ));
    }
    Ok(())
}

fn require_erp_book(book: &BookRow) -> Result<&str, Refusal> {
    match &book.ledger_of_record {
        LedgerOfRecord::Erp(system) => Ok(system.as_str()),
        LedgerOfRecord::Fa => Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            format!(
                "ERP mirror operation refused for FA-mode book '{}' (ledger_of_record='fa')",
                book.book_id
            ),
        )),
    }
}

/// CSV column map supplied to `fa migrate import --action prepare` in `PeriodBalances` mode
/// for one-time ERP go-live into locked `Historical` periods (`FACT`, FA `41363acb:verbs.toml:519`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoLiveCsvColumnMap {
    pub journal_id: String,
    pub date: String,
    pub account: String,
    pub debit: String,
    pub credit: String,
    pub currency: Option<String>,
    pub description: Option<String>,
}

/// Input specification for the one-time ERP go-live path (`fa migrate import` in `PeriodBalances` mode).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoLiveMigrationSpec {
    pub book: BookRow,
    pub run_key: String,
    pub source_document_oid: Digest32,
    pub default_unit: String,
    /// Exact source journal IDs that carry opening stock balances (required by FA `PeriodBalances`).
    pub opening_entries: Vec<String>,
    /// Explicit legacy ERP account -> FA leaf account code mapping.
    pub account_map: BTreeMap<String, String>,
    pub column_map: GoLiveCsvColumnMap,
}

/// Deterministic go-live migration preparation plan (`fa migrate import --action prepare --intent -`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoLiveMigrationPlan {
    pub cli_args: Vec<String>,
    pub intent_json: String,
    /// FA `PeriodBalances` staging and finalization require two independent Human approvals.
    pub requires_two_human_approvals: bool,
    /// `fa migrate import` operates strictly on locked `Historical` periods at go-live, never monthly.
    pub locked_historical_only: bool,
}

/// Plans the one-time go-live ERP trial-balance migration via `fa migrate import` in
/// `PeriodBalances` mode with `format = "csv"` and an explicit column map (`bd-l7mc.3`).
pub fn plan_golive_period_balances_import(
    spec: &GoLiveMigrationSpec,
) -> Result<GoLiveMigrationPlan, Refusal> {
    let _erp = require_erp_book(&spec.book)?;
    let _scale = mirror_currency_scale(&spec.default_unit)?;
    validate_key_segment("run_key", &spec.run_key)?;
    if spec.source_document_oid == Digest32::default() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "go-live migration requires a nonzero retained FA source_document_oid",
        ));
    }
    if spec.opening_entries.is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "PeriodBalances go-live migration requires at least one opening_entries journal ID",
        ));
    }
    if spec.account_map.is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "go-live migration requires an explicit non-empty legacy-to-leaf account_map",
        ));
    }
    for (label, col) in [
        ("journal_id", &spec.column_map.journal_id),
        ("date", &spec.column_map.date),
        ("account", &spec.column_map.account),
        ("debit", &spec.column_map.debit),
        ("credit", &spec.column_map.credit),
    ] {
        if col.trim().is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("go-live CSV column_map field '{label}' must not be empty"),
            ));
        }
    }

    let mut opening = spec.opening_entries.clone();
    opening.sort();
    opening.dedup();
    let opening_json: Vec<String> = opening
        .iter()
        .map(|id| format!("\"{}\"", json_escape(id)))
        .collect();

    let account_entries: Vec<String> = spec
        .account_map
        .iter()
        .map(|(k, v)| format!("\"{}\":\"{}\"", json_escape(k), json_escape(v)))
        .collect();

    let mut col_toml = format!(
        "journal_id = \"{}\"\ndate = \"{}\"\naccount = \"{}\"\ndebit = \"{}\"\ncredit = \"{}\"\n",
        toml_escape(&spec.column_map.journal_id),
        toml_escape(&spec.column_map.date),
        toml_escape(&spec.column_map.account),
        toml_escape(&spec.column_map.debit),
        toml_escape(&spec.column_map.credit),
    );
    if let Some(ref curr) = spec.column_map.currency {
        col_toml.push_str(&format!("currency = \"{}\"\n", toml_escape(curr)));
    }
    if let Some(ref desc) = spec.column_map.description {
        col_toml.push_str(&format!("description = \"{}\"\n", toml_escape(desc)));
    }

    let intent_json = format!(
        r#"{{"run":"{}","mode":"PeriodBalances","source":"D:{}","format":"csv","default_unit":"{}","opening_entries":[{}],"account_map":{{{}}},"column_map":"{}"}}"#,
        json_escape(&spec.run_key),
        spec.source_document_oid.to_hex(),
        json_escape(&spec.default_unit),
        opening_json.join(","),
        account_entries.join(","),
        json_escape(&col_toml),
    );

    Ok(GoLiveMigrationPlan {
        cli_args: vec![
            "--json".to_string(),
            "migrate".to_string(),
            "import".to_string(),
            "--action".to_string(),
            "prepare".to_string(),
            "--intent".to_string(),
            "-".to_string(),
        ],
        intent_json,
        requires_two_human_approvals: true,
        locked_historical_only: true,
    })
}

/// Sanitizes raw ERP extract rows at the ingest boundary, dropping all personal ERP user fields.
#[must_use]
pub fn ingest_raw_extract(
    profile: &SiteExtractProfile,
    raw_rows: Vec<RawSapExtractRow>,
) -> Vec<SapLine> {
    raw_rows
        .into_iter()
        .map(|row| SapLine::from_raw_extract(row, profile))
        .collect()
}

/// One validated, self-balancing ERP journal document (`sum(signed_minor) == 0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorDocument {
    pub doc_ref: String,
    pub lines: Vec<SapLine>,
    /// Exact net signed minor units per account within this single document (`+` debit, `-` credit).
    pub net_by_account: BTreeMap<String, i128>,
}

/// Groups sanitized ERP lines into whole balanced documents for `(book, company_code, period)`.
///
/// Refuses any cross-book/company/period line (`BasisMismatch105`) and any unbalanced ERP
/// document (`Conservation101`, `INV-005`) without ever inserting a plug row.
pub fn group_and_validate_erp_documents(
    book: &BookRow,
    company_code: &str,
    period: &str,
    lines: &[SapLine],
) -> Result<Vec<MirrorDocument>, Refusal> {
    let _erp = require_erp_book(book)?;
    validate_key_segment("company_code", company_code)?;
    validate_key_segment("period", period)?;

    let mut by_doc: BTreeMap<String, Vec<SapLine>> = BTreeMap::new();
    for line in lines {
        if line.book_id != book.book_id
            || line.company_code != company_code
            || line.period != period
        {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                format!(
                    "ERP line doc '{}' scope ({}/{}/{}) disagrees with mirror target ({}/{}/{})",
                    line.doc_ref,
                    line.book_id,
                    line.company_code,
                    line.period,
                    book.book_id,
                    company_code,
                    period
                ),
            ));
        }
        if line.doc_ref.trim().is_empty() || line.account.trim().is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "ERP line doc_ref and account must not be empty",
            ));
        }
        by_doc
            .entry(line.doc_ref.clone())
            .or_default()
            .push(line.clone());
    }

    let mut docs = Vec::with_capacity(by_doc.len());
    for (doc_ref, doc_lines) in by_doc {
        let mut net_by_account: BTreeMap<String, i128> = BTreeMap::new();
        let mut doc_sum: i128 = 0;
        for line in &doc_lines {
            doc_sum = doc_sum.checked_add(line.signed_minor).ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("ERP doc '{doc_ref}' minor-unit sum overflow"),
                )
            })?;
            let entry = net_by_account.entry(line.account.clone()).or_insert(0);
            *entry = entry.checked_add(line.signed_minor).ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!(
                        "ERP doc '{doc_ref}' account '{}' minor-unit sum overflow",
                        line.account
                    ),
                )
            })?;
        }
        if doc_sum != 0 {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "ERP doc '{doc_ref}' is out of balance by {doc_sum} minor units; mirror refuses without plugging"
                ),
            ));
        }
        net_by_account.retain(|_, v| *v != 0);
        docs.push(MirrorDocument {
            doc_ref,
            lines: doc_lines,
            net_by_account,
        });
    }
    Ok(docs)
}

/// Computes the canonical deterministic BLAKE3 digest of a period's sanitized ERP extract lines
/// (order-independent over documents and sorted length-prefixed line fields; zero personal fields).
#[must_use]
pub fn compute_extract_digest(
    book_id: &str,
    company_code: &str,
    period: &str,
    lines: &[SapLine],
) -> Digest32 {
    let (preimage, _) = encode_extract(book_id, company_code, period, lines);
    blake3_hash(&preimage)
}

fn encode_extract(
    book_id: &str,
    company_code: &str,
    period: &str,
    lines: &[SapLine],
) -> (Vec<u8>, usize) {
    let mut preimage = b"fmine:erp-mirror-extract:v2\0".to_vec();
    for field in [book_id, company_code, period] {
        append_extract_field(&mut preimage, field);
    }
    let rows_offset = preimage.len();
    append_extract_rows(&mut preimage, lines);
    (preimage, rows_offset)
}

fn verified_extract_digest(
    req: &MirrorPeriodRequest<'_>,
    lines: &[SapLine],
    report: &MatchReport,
) -> Result<Digest32, Refusal> {
    let (preimage, rows_offset) =
        encode_extract(&req.book.book_id, req.company_code, req.period, lines);
    if !report.matches_encoded_extract(&preimage[rows_offset..]) {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "ERP Workpaper reconciliation belongs to a different sanitized extract",
        ));
    }
    Ok(blake3_hash(&preimage))
}

/// Computes the exact ERP trial balance `ERP_TB(a, e, p)` in signed minor units (`+` debit, `-` credit).
pub fn compute_erp_trial_balance(
    docs: &[MirrorDocument],
) -> Result<BTreeMap<String, i128>, Refusal> {
    let mut tb: BTreeMap<String, i128> = BTreeMap::new();
    for doc in docs {
        for (acct, &amt) in &doc.net_by_account {
            let entry = tb.entry(acct.clone()).or_insert(0);
            *entry = entry.checked_add(amt).ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("ERP trial balance overflow on account '{acct}'"),
                )
            })?;
        }
    }
    tb.retain(|_, v| *v != 0);
    let total: i128 = tb
        .values()
        .try_fold(0i128, |acc, &v| acc.checked_add(v))
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "ERP trial balance total overflow",
            )
        })?;
    if total != 0 {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            format!("ERP trial balance does not sum to zero (residual={total})"),
        ));
    }
    Ok(tb)
}

/// FA entry class emitted by the ERP mirror.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirrorEntryClass {
    /// Monthly mirror posting in an `Open` FA period.
    Original,
    /// Delta correction posted into a `Closed` FA period on re-extraction drift.
    Adjusting,
}

impl MirrorEntryClass {
    #[must_use]
    pub const fn as_fa_str(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Adjusting => "Adjusting",
        }
    }
}

/// One balanced leg of a mirror entry (`amount_minor > 0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorEntryLeg {
    pub account: String,
    pub side: PostingSide,
    /// Strictly positive minor-unit magnitude.
    pub amount_minor: i128,
    /// Optional FA legal entity code for multi-entity books.
    pub entity: Option<String>,
}

impl MirrorEntryLeg {
    /// Signed minor units (`+` debit, `-` credit).
    #[must_use]
    pub const fn signed_minor(&self) -> i128 {
        match self.side {
            PostingSide::Debit => self.amount_minor,
            PostingSide::Credit => -self.amount_minor,
        }
    }
}

/// Bounds controlling whole-document splitting for large ERP periods (`bd-l7mc.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MirrorSplitConfig {
    /// Maximum legs per mirror entry (`2..=FA_MAX_ORDINARY_ENTRY_LEGS`).
    pub max_legs_per_entry: usize,
    /// Maximum evidence references per mirror entry (`1..=FA_MAX_EVIDENCE_REFS`).
    pub max_evidence_refs: usize,
}

impl Default for MirrorSplitConfig {
    fn default() -> Self {
        Self {
            max_legs_per_entry: FA_MAX_ORDINARY_ENTRY_LEGS,
            max_evidence_refs: FA_MAX_EVIDENCE_REFS,
        }
    }
}

/// One balanced FA mirror entry admitted through `trunk_guard::plan_trunk_post` (`ErpMirror`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorEntryPlan {
    pub class: MirrorEntryClass,
    pub book_id: String,
    pub company_code: String,
    pub period: String,
    pub effective_date: String,
    pub unit: String,
    pub generation: u32,
    pub part_index: u32,
    pub part_count: u32,
    pub idempotency_key: String,
    /// Whole ERP documents packed into this entry (sorted, disjoint across parts).
    pub doc_refs: Vec<String>,
    /// Evidence OIDs cited on this entry: ERP extract Document + matched Workpapers.
    pub evidence_oids: Vec<Digest32>,
    /// Netted balanced legs (`sum(debit) == sum(credit)`).
    pub legs: Vec<MirrorEntryLeg>,
    /// Deterministic `fa --json post --intent -` JSON payload.
    pub intent_json: String,
    pub trunk_intent: TrunkPostIntent,
    pub fa_command: FaCommand,
}

impl MirrorEntryPlan {
    /// Returns exact `(total_debits, total_credits)` in minor units.
    pub fn debit_credit_totals(&self) -> Result<(i128, i128), Refusal> {
        let mut debits: i128 = 0;
        let mut credits: i128 = 0;
        for leg in &self.legs {
            if leg.amount_minor <= 0 {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("mirror leg on '{}' must be strictly positive", leg.account),
                ));
            }
            match leg.side {
                PostingSide::Debit => {
                    debits = debits.checked_add(leg.amount_minor).ok_or_else(|| {
                        Refusal::new(
                            RefusalCode::NumericalCertificateFailed207,
                            "mirror debit total overflow",
                        )
                    })?;
                }
                PostingSide::Credit => {
                    credits = credits.checked_add(leg.amount_minor).ok_or_else(|| {
                        Refusal::new(
                            RefusalCode::NumericalCertificateFailed207,
                            "mirror credit total overflow",
                        )
                    })?;
                }
            }
        }
        Ok((debits, credits))
    }

    /// Returns `true` iff total debits equal total credits exactly.
    #[must_use]
    pub fn is_balanced(&self) -> bool {
        matches!(self.debit_credit_totals(), Ok((dr, cr)) if dr == cr)
    }
}

/// Complete planned mirror for one `(book, company_code, period, generation)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorPeriodPlan {
    pub book_id: String,
    pub company_code: String,
    pub period: String,
    pub effective_date: String,
    pub unit: String,
    /// FA entity tag shared by every entry in this plan, also retained for empty plans.
    pub entity: Option<String>,
    pub generation: u32,
    pub extract_digest: Digest32,
    /// Exact expected `ERP_TB(a, e, p)` in signed minor units (`+` debit, `-` credit).
    pub expected_tb: BTreeMap<String, i128>,
    pub entries: Vec<MirrorEntryPlan>,
    pub was_split: bool,
}

/// Request inputs for [`plan_mirror_period`].
#[derive(Debug, Clone)]
pub struct MirrorPeriodRequest<'a> {
    pub book: &'a BookRow,
    pub company_code: &'a str,
    pub period: &'a str,
    pub effective_date: &'a str,
    pub unit: &'a str,
    pub generation: u32,
    /// Retained FA Document OID of the sanitized ERP extract file.
    pub extract_document_oid: Digest32,
    /// Optional legal entity code tagged on each FA leg (for multi-entity books).
    pub entity: Option<&'a str>,
    /// Maps each matched reviewed Workpaper digest to its retained FA Document OID.
    /// A posting requires a nonzero OID for every `Matched` or `MatchedByAttestation` item.
    pub workpaper_fa_oids: &'a BTreeMap<[u8; 32], Digest32>,
    pub split_config: MirrorSplitConfig,
}

fn validate_mirror_extract(req: &MirrorPeriodRequest<'_>) -> Result<(), Refusal> {
    if req.extract_document_oid == Digest32::default() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "mirror period requires a nonzero retained extract_document_oid",
        ));
    }
    let max_legs = req.split_config.max_legs_per_entry;
    let max_evidence = req.split_config.max_evidence_refs;
    if !(2..=FA_MAX_ORDINARY_ENTRY_LEGS).contains(&max_legs) {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "max_legs_per_entry {max_legs} must be within 2..={FA_MAX_ORDINARY_ENTRY_LEGS}"
            ),
        ));
    }
    if !(1..=FA_MAX_EVIDENCE_REFS).contains(&max_evidence) {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("max_evidence_refs {max_evidence} must be within 1..={FA_MAX_EVIDENCE_REFS}"),
        ));
    }
    Ok(())
}

/// Plans the monthly balanced ERP mirror entry (or whole-document split entries) for one period.
///
/// - Enforces `LedgerOfRecord::Erp(_)` and money-only currency units.
/// - Splits large periods strictly by **whole ERP documents**, never by account, so every batch
///   balances with zero plug rows.
/// - Attaches the ERP extract Document OID plus every matched Workpaper OID from `match_report`.
/// - Admits every planned entry through `trunk_guard::plan_trunk_post(..., TrunkChannel::ErpMirror, ...)`.
pub fn plan_mirror_period(
    req: &MirrorPeriodRequest<'_>,
    lines: &[SapLine],
    match_report: &MatchReport,
) -> Result<MirrorPeriodPlan, Refusal> {
    let _erp = require_erp_book(req.book)?;
    let decimals = mirror_currency_scale(req.unit)?;
    validate_iso_date(req.effective_date)?;
    validate_mirror_extract(req)?;
    let max_legs = req.split_config.max_legs_per_entry;
    let max_evidence = req.split_config.max_evidence_refs;

    let docs = group_and_validate_erp_documents(req.book, req.company_code, req.period, lines)?;
    let extract_digest = verified_extract_digest(req, lines, match_report)?;
    let expected_tb = compute_erp_trial_balance(&docs)?;
    let evidence_oids = collect_mirror_evidence_oids(
        req.extract_document_oid,
        match_report,
        req.workpaper_fa_oids,
        max_evidence,
    )?;

    // Filter out documents that have zero net effect on every account (e.g. self-cancelling doc)
    // only after keeping them in extract_digest; non-zero documents pack greedily by whole document.
    let active_docs: Vec<&MirrorDocument> = docs
        .iter()
        .filter(|d| !d.net_by_account.is_empty())
        .collect();

    if active_docs.is_empty() {
        return Ok(MirrorPeriodPlan {
            book_id: req.book.book_id.clone(),
            company_code: req.company_code.to_string(),
            period: req.period.to_string(),
            effective_date: req.effective_date.to_string(),
            unit: req.unit.to_string(),
            entity: req.entity.map(str::to_owned),
            generation: req.generation,
            extract_digest,
            expected_tb,
            entries: Vec::new(),
            was_split: false,
        });
    }

    // Whole-document packing: NEVER split inside a document or by account.
    let mut batches: Vec<(Vec<String>, BTreeMap<String, i128>)> = Vec::new();
    let mut cur_docs: Vec<String> = Vec::new();
    let mut cur_net: BTreeMap<String, i128> = BTreeMap::new();

    for doc in active_docs {
        if doc.net_by_account.len() > max_legs {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "single ERP document '{}' has {} distinct non-zero accounts exceeding max_legs_per_entry={}; mirror refuses to split a document by account",
                    doc.doc_ref,
                    doc.net_by_account.len(),
                    max_legs
                ),
            ));
        }

        let tentative = merge_checked(&cur_net, &doc.net_by_account)?;
        if !cur_docs.is_empty() && tentative.len() > max_legs {
            batches.push((cur_docs, cur_net));
            cur_docs = vec![doc.doc_ref.clone()];
            cur_net = doc.net_by_account.clone();
        } else {
            cur_docs.push(doc.doc_ref.clone());
            cur_net = tentative;
        }
    }
    if !cur_docs.is_empty() {
        // Guard against a sequence of documents whose combined net cancelled completely to 0
        // (for instance an original doc and its exact reversal doc packed into one batch).
        if !cur_net.is_empty() {
            batches.push((cur_docs, cur_net));
        }
    }

    // Drop any earlier batch whose whole documents cancelled completely to 0 net legs
    // (FA forbids zero-leg entries; conservation still holds identically because net == 0).
    batches.retain(|(_, net)| !net.is_empty());

    let part_count = u32::try_from(batches.len()).map_err(|_| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "mirror split batch count exceeds u32",
        )
    })?;
    let was_split = part_count > 1;
    let mut entries = Vec::with_capacity(batches.len());
    let mut reconstructed_tb: BTreeMap<String, i128> = BTreeMap::new();

    for (idx, (doc_refs, net_map)) in batches.into_iter().enumerate() {
        let part_index = u32::try_from(idx).map_err(|_| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "mirror part index exceeds u32",
            )
        })?;
        let part_opt = if was_split { Some(part_index) } else { None };
        let idempotency_key = build_mirror_idempotency_key(
            &req.book.book_id,
            req.company_code,
            req.period,
            req.generation,
            part_opt,
        )?;
        let entry = build_admitted_mirror_entry(
            req.book,
            MirrorEntryClass::Original,
            req.company_code,
            req.period,
            req.effective_date,
            req.unit,
            decimals,
            req.generation,
            part_index,
            part_count,
            idempotency_key,
            doc_refs,
            evidence_oids.clone(),
            &net_map,
            req.entity,
            extract_digest.0,
        )?;
        for leg in &entry.legs {
            let slot = reconstructed_tb.entry(leg.account.clone()).or_insert(0);
            *slot = slot.checked_add(leg.signed_minor()).ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "reconstructed mirror trial balance overflow",
                )
            })?;
        }
        entries.push(entry);
    }

    reconstructed_tb.retain(|_, v| *v != 0);
    if reconstructed_tb != expected_tb {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            "mirror split entries fail exact trial-balance conservation against ERP_TB",
        ));
    }

    Ok(MirrorPeriodPlan {
        book_id: req.book.book_id.clone(),
        company_code: req.company_code.to_string(),
        period: req.period.to_string(),
        effective_date: req.effective_date.to_string(),
        unit: req.unit.to_string(),
        entity: req.entity.map(str::to_owned),
        generation: req.generation,
        extract_digest,
        expected_tb,
        entries,
        was_split,
    })
}

fn collect_mirror_evidence_oids(
    extract_document_oid: Digest32,
    match_report: &MatchReport,
    workpaper_fa_oids: &BTreeMap<[u8; 32], Digest32>,
    max_evidence: usize,
) -> Result<Vec<Digest32>, Refusal> {
    let mut oids = BTreeSet::new();
    oids.insert(extract_document_oid);

    // Every matched Workpaper (Matched or MatchedByAttestation) attaches as evidence to the mirror.
    for item in &match_report.items {
        if matches!(
            item.state,
            MatchState::Matched | MatchState::MatchedByAttestation
        ) {
            let digest = item.workpaper_digest.ok_or_else(|| {
                Refusal::new(
                    RefusalCode::DigestMismatch505,
                    "matched ERP item has no reviewed Workpaper digest",
                )
            })?;
            let oid = workpaper_fa_oids
                .get(&digest)
                .copied()
                .filter(|oid| *oid != Digest32::default())
                .ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::InputMissingOrUnreadable506,
                        format!(
                            "matched Workpaper {} has no retained FA Document OID",
                            Digest32(digest).to_hex()
                        ),
                    )
                })?;
            oids.insert(oid);
        }
    }

    if oids.len() > max_evidence {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "mirror evidence reference count {} exceeds FA limit {max_evidence}",
                oids.len()
            ),
        ));
    }
    Ok(oids.into_iter().collect())
}

fn merge_checked(
    base: &BTreeMap<String, i128>,
    delta: &BTreeMap<String, i128>,
) -> Result<BTreeMap<String, i128>, Refusal> {
    let mut out = base.clone();
    for (acct, &amt) in delta {
        let slot = out.entry(acct.clone()).or_insert(0);
        *slot = slot.checked_add(amt).ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("minor-unit overflow while packing account '{acct}'"),
            )
        })?;
    }
    out.retain(|_, v| *v != 0);
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn build_admitted_mirror_entry(
    book: &BookRow,
    class: MirrorEntryClass,
    company_code: &str,
    period: &str,
    effective_date: &str,
    unit: &str,
    decimals: u8,
    generation: u32,
    part_index: u32,
    part_count: u32,
    idempotency_key: String,
    mut doc_refs: Vec<String>,
    evidence_oids: Vec<Digest32>,
    net_by_account: &BTreeMap<String, i128>,
    entity: Option<&str>,
    evidence_digest: [u8; 32],
) -> Result<MirrorEntryPlan, Refusal> {
    if let Some(ent) = entity {
        validate_cli_value("entity", ent)?;
    }
    doc_refs.sort();
    doc_refs.dedup();

    let mut legs = Vec::with_capacity(net_by_account.len());
    let mut debit_total: i128 = 0;
    let mut credit_total: i128 = 0;

    for (acct, &signed) in net_by_account {
        if signed == 0 {
            continue;
        }
        if acct.trim().is_empty() || acct.chars().any(char::is_control) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "mirror leg account must be non-empty and free of control characters",
            ));
        }
        let (side, mag) = if signed > 0 {
            (PostingSide::Debit, signed)
        } else {
            let pos = signed.checked_neg().ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("credit magnitude overflow on account '{acct}'"),
                )
            })?;
            (PostingSide::Credit, pos)
        };
        match side {
            PostingSide::Debit => {
                debit_total = debit_total.checked_add(mag).ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "mirror debit sum overflow",
                    )
                })?;
            }
            PostingSide::Credit => {
                credit_total = credit_total.checked_add(mag).ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "mirror credit sum overflow",
                    )
                })?;
            }
        }
        legs.push(MirrorEntryLeg {
            account: acct.clone(),
            side,
            amount_minor: mag,
            entity: entity.map(str::to_string),
        });
    }

    if legs.is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "cannot build a zero-leg FA mirror entry",
        ));
    }
    if legs.len() > FA_MAX_ORDINARY_ENTRY_LEGS {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "mirror entry '{idempotency_key}' has {} legs exceeding FA limit {FA_MAX_ORDINARY_ENTRY_LEGS}",
                legs.len()
            ),
        ));
    }
    if debit_total != credit_total {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            format!(
                "mirror entry '{idempotency_key}' out of balance: debits={debit_total} credits={credit_total}; never plugged"
            ),
        ));
    }

    let trunk_intent = TrunkPostIntent {
        book_id: book.book_id.clone(),
        period: period.to_string(),
        idempotency_key: idempotency_key.clone(),
        intent_path: "-".to_string(),
        workpaper_digest: evidence_digest,
    };
    let fa_command = plan_trunk_post(book, TrunkChannel::ErpMirror, &trunk_intent)?;

    let evidence_json: Vec<String> = evidence_oids
        .iter()
        .map(|oid| format!("\"D:{}\"", oid.to_hex()))
        .collect();
    let mut legs_json = Vec::with_capacity(legs.len());
    for leg in &legs {
        let side_str = match leg.side {
            PostingSide::Debit => "debit",
            PostingSide::Credit => "credit",
        };
        let amt = format_minor_amount(leg.amount_minor, decimals, unit)?;
        let leg_str = if let Some(ref ent) = leg.entity {
            format!(
                r#"{{"side":"{}","account":"{}","amount":"{}","entity":"{}"}}"#,
                side_str,
                json_escape(&leg.account),
                json_escape(&amt),
                json_escape(ent),
            )
        } else {
            format!(
                r#"{{"side":"{}","account":"{}","amount":"{}"}}"#,
                side_str,
                json_escape(&leg.account),
                json_escape(&amt),
            )
        };
        legs_json.push(leg_str);
    }

    let intent_json = format!(
        r#"{{"class":"{}","effective_date":"{}","idempotency_key":"{}","evidence":[{}],"legs":[{}]}}"#,
        class.as_fa_str(),
        json_escape(effective_date),
        json_escape(&idempotency_key),
        evidence_json.join(","),
        legs_json.join(","),
    );

    Ok(MirrorEntryPlan {
        class,
        book_id: book.book_id.clone(),
        company_code: company_code.to_string(),
        period: period.to_string(),
        effective_date: effective_date.to_string(),
        unit: unit.to_string(),
        generation,
        part_index,
        part_count,
        idempotency_key,
        doc_refs,
        evidence_oids,
        legs,
        intent_json,
        trunk_intent,
        fa_command,
    })
}

/// FA period lifecycle state controlling re-extraction drift recovery (`bd-l7mc.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaPeriodState {
    /// Open FA period: re-extraction drift reverses `g` and replaces at `g + 1`.
    Open,
    /// Closed FA period: re-extraction drift posts a balanced `Adjusting` delta entry at `g + 1`.
    Closed,
}

/// Mirror slot status for one `(book, company_code, period)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MirrorPeriodStatus {
    Applied {
        generation: u32,
        extract_digest: Digest32,
    },
    Drift {
        previous_generation: u32,
        previous_digest: Digest32,
        new_digest: Digest32,
    },
}

/// Snapshot of a previously applied mirror generation for re-extraction diffing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedMirrorState {
    pub book_id: String,
    pub company_code: String,
    pub period: String,
    /// Currency of each signed minor-unit balance in `mirrored_tb`.
    pub unit: String,
    /// Exact optional FA entity tag of the applied plan.
    pub entity: Option<String>,
    pub generation: u32,
    pub extract_digest: Digest32,
    pub mirrored_tb: BTreeMap<String, i128>,
    /// Active mirror entry idempotency keys from `generation` (reversed on open-period drift).
    pub active_entry_keys: Vec<String>,
}

impl AppliedMirrorState {
    /// Captures the applied state from a [`MirrorPeriodPlan`].
    #[must_use]
    pub fn from_plan(plan: &MirrorPeriodPlan) -> Self {
        Self {
            book_id: plan.book_id.clone(),
            company_code: plan.company_code.clone(),
            period: plan.period.clone(),
            unit: plan.unit.clone(),
            entity: plan.entity.clone(),
            generation: plan.generation,
            extract_digest: plan.extract_digest,
            mirrored_tb: plan.expected_tb.clone(),
            active_entry_keys: plan
                .entries
                .iter()
                .map(|e| e.idempotency_key.clone())
                .collect(),
        }
    }
}

/// Deterministic re-extraction drift plan (`bd-l7mc.3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReextractAction {
    /// Extract digest and trial balance are unchanged (or zero net delta in a closed period).
    NoChange {
        status: MirrorPeriodStatus,
        generation: u32,
        extract_digest: Digest32,
    },
    /// Open FA period drifted: reverse every `g` entry and replace at `g + 1`.
    ReverseAndReplace {
        status: MirrorPeriodStatus,
        previous_generation: u32,
        next_generation: u32,
        /// `(original_entry_key, reversal_key)` pairs to reverse in FA before/with replacement.
        reversals: Vec<(String, String)>,
        replacement: MirrorPeriodPlan,
    },
    /// Closed FA period drifted: post one balanced `Adjusting` delta entry at `g + 1`
    /// (requires independent approval and `--grant post_closed` in live FA).
    PostAdjustingDelta {
        status: MirrorPeriodStatus,
        previous_generation: u32,
        next_generation: u32,
        new_extract_digest: Digest32,
        new_expected_tb: BTreeMap<String, i128>,
        delta_by_account: BTreeMap<String, i128>,
        adjusting_entry: Box<MirrorEntryPlan>,
    },
}

/// Plans re-extraction handling when a later ERP extract arrives for a previously mirrored period.
///
/// - Identical extract -> [`ReextractAction::NoChange`].
/// - Different extract with identical balances in a closed period -> retain the new digest
///   without another posting or generation.
/// - Differing extract in [`FaPeriodState::Open`] -> enters `Drift`, reverses original mirror
///   entries from `g`, and replaces them at `g + 1`.
/// - Differing extract in [`FaPeriodState::Closed`] -> enters `Drift` and posts a balanced
///   `Adjusting` delta entry at `g + 1` (never plugging).
pub fn plan_mirror_reextract(
    req: &MirrorPeriodRequest<'_>,
    period_state: FaPeriodState,
    previous: &AppliedMirrorState,
    new_lines: &[SapLine],
    new_match_report: &MatchReport,
) -> Result<ReextractAction, Refusal> {
    let _erp = require_erp_book(req.book)?;
    let decimals = mirror_currency_scale(req.unit)?;
    validate_iso_date(req.effective_date)?;

    if previous.book_id != req.book.book_id
        || previous.company_code != req.company_code
        || previous.period != req.period
    {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            "previous AppliedMirrorState scope disagrees with re-extraction request",
        ));
    }
    if previous.unit != req.unit || previous.entity.as_deref() != req.entity {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            format!(
                "re-extraction currency {} and entity {:?} differ from applied currency {} and entity {:?}",
                req.unit, req.entity, previous.unit, previous.entity
            ),
        ));
    }

    validate_mirror_extract(req)?;
    let docs = group_and_validate_erp_documents(req.book, req.company_code, req.period, new_lines)?;
    let new_digest = verified_extract_digest(req, new_lines, new_match_report)?;
    let new_tb = compute_erp_trial_balance(&docs)?;

    if new_digest == previous.extract_digest && new_tb == previous.mirrored_tb {
        return Ok(ReextractAction::NoChange {
            status: MirrorPeriodStatus::Applied {
                generation: previous.generation,
                extract_digest: previous.extract_digest,
            },
            generation: previous.generation,
            extract_digest: previous.extract_digest,
        });
    }

    let next_generation = || {
        previous.generation.checked_add(1).ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "mirror generation counter overflow",
            )
        })
    };
    let status = MirrorPeriodStatus::Drift {
        previous_generation: previous.generation,
        previous_digest: previous.extract_digest,
        new_digest,
    };

    match period_state {
        FaPeriodState::Open => {
            let next_gen = next_generation()?;
            let mut reversals = Vec::with_capacity(previous.active_entry_keys.len());
            let multi_prev = previous.active_entry_keys.len() > 1;
            for (idx, orig_key) in previous.active_entry_keys.iter().enumerate() {
                let part = if multi_prev {
                    Some(u32::try_from(idx).map_err(|_| {
                        Refusal::new(
                            RefusalCode::OutsidePhysicalDomain109,
                            "previous active entry count exceeds u32",
                        )
                    })?)
                } else {
                    None
                };
                let rev_key = build_mirror_reversal_key(
                    &req.book.book_id,
                    req.company_code,
                    req.period,
                    previous.generation,
                    part,
                )?;
                reversals.push((orig_key.clone(), rev_key));
            }
            let next_req = MirrorPeriodRequest {
                generation: next_gen,
                ..*req
            };
            let replacement = plan_mirror_period(&next_req, new_lines, new_match_report)?;
            Ok(ReextractAction::ReverseAndReplace {
                status,
                previous_generation: previous.generation,
                next_generation: next_gen,
                reversals,
                replacement,
            })
        }
        FaPeriodState::Closed => {
            let mut delta_by_account = BTreeMap::new();
            let all_accounts: BTreeSet<&String> =
                previous.mirrored_tb.keys().chain(new_tb.keys()).collect();
            let mut delta_sum: i128 = 0;
            for acct in all_accounts {
                let prev_v = previous.mirrored_tb.get(acct).copied().unwrap_or(0);
                let new_v = new_tb.get(acct).copied().unwrap_or(0);
                let diff = new_v.checked_sub(prev_v).ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("closed-period delta overflow on account '{acct}'"),
                    )
                })?;
                if diff != 0 {
                    delta_sum = delta_sum.checked_add(diff).ok_or_else(|| {
                        Refusal::new(
                            RefusalCode::NumericalCertificateFailed207,
                            "closed-period delta sum overflow",
                        )
                    })?;
                    delta_by_account.insert(acct.clone(), diff);
                }
            }
            if delta_by_account.is_empty() {
                return Ok(ReextractAction::NoChange {
                    status,
                    generation: previous.generation,
                    extract_digest: new_digest,
                });
            }
            let next_gen = next_generation()?;
            if delta_sum != 0 {
                return Err(Refusal::new(
                    RefusalCode::Conservation101,
                    format!(
                        "closed-period adjusting delta out of balance by {delta_sum} minor units"
                    ),
                ));
            }
            if delta_by_account.len() > req.split_config.max_legs_per_entry {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "closed-period adjusting delta has {} accounts exceeding max_legs_per_entry={}",
                        delta_by_account.len(),
                        req.split_config.max_legs_per_entry
                    ),
                ));
            }
            let evidence_oids = collect_mirror_evidence_oids(
                req.extract_document_oid,
                new_match_report,
                req.workpaper_fa_oids,
                req.split_config.max_evidence_refs,
            )?;
            let doc_refs: Vec<String> = docs.iter().map(|d| d.doc_ref.clone()).collect();
            let adj_key = build_mirror_adjusting_key(
                &req.book.book_id,
                req.company_code,
                req.period,
                next_gen,
                None,
            )?;
            let adjusting_entry = build_admitted_mirror_entry(
                req.book,
                MirrorEntryClass::Adjusting,
                req.company_code,
                req.period,
                req.effective_date,
                req.unit,
                decimals,
                next_gen,
                0,
                1,
                adj_key,
                doc_refs,
                evidence_oids,
                &delta_by_account,
                req.entity,
                new_digest.0,
            )?;
            Ok(ReextractAction::PostAdjustingDelta {
                status,
                previous_generation: previous.generation,
                next_generation: next_gen,
                new_extract_digest: new_digest,
                new_expected_tb: new_tb,
                delta_by_account,
                adjusting_entry: Box::new(adjusting_entry),
            })
        }
    }
}

/// Recorded `RegisterEquals` balance attestation bound to the trunk fold digest (`FA-ACC-14`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BalanceAttestationRecord {
    pub book_id: String,
    pub period: String,
    pub account: String,
    pub signed_minor: i128,
    pub unit: String,
    pub evidence_oid: Digest32,
    pub known_at: u64,
    pub fold_digest: Digest32,
}

/// Typed `fa assert-balance` refusal (`FA-REF-140`, exit `3`), writing nothing to the book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaRef140Error {
    pub code: &'static str,
    pub exit_code: i32,
    pub account: String,
    pub period: String,
    pub asserted_minor: i128,
    pub actual_minor: i128,
    pub diff_minor: i128,
}

impl fmt::Display for FaRef140Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} (exit {}): account '{}' period '{}' asserted {} != actual {} (diff={})",
            self.code,
            self.exit_code,
            self.account,
            self.period,
            self.asserted_minor,
            self.actual_minor,
            self.diff_minor
        )
    }
}

/// Certified period outcome proving `I1`, `I2`, and `I3` hold simultaneously with zero plugs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodCertification {
    pub book_id: String,
    pub period: String,
    pub attested_cells: Vec<BalanceAttestationRecord>,
    pub fold_digest: Digest32,
    pub i1_holds: bool,
    pub i2_accounting_identity_holds: bool,
    pub i2_closed: bool,
    pub i3_holds: bool,
}

/// Stored entry inside [`InProcessErpBook`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct FoldedTrunkEntry {
    idempotency_key: String,
    period: String,
    class: MirrorEntryClass,
    channel: TrunkChannel,
    legs: Vec<MirrorEntryLeg>,
    doc_refs: Vec<String>,
    reversed: bool,
}

/// Deterministic in-process folded-trunk model of an ERP-mode FA book for unit, negative-control,
/// and 1,000-seed Philox interleaving property tests (`bd-l7mc.3`).
///
/// **Honesty notice (`§33.1`):** This model is NOT `franken_accounting`. Live FA conformance is
/// proven separately by `test_e2e_fa_sap_mirror_three_periods` and
/// `test_fa_acc_14_assert_balance_exact_and_pm1` (`scripts/e2e/fa_sap_mirror.sh`).
#[derive(Debug, Clone)]
pub struct InProcessErpBook {
    book: BookRow,
    unit: String,
    decimals: u8,
    period_states: BTreeMap<String, FaPeriodState>,
    entries: BTreeMap<String, FoldedTrunkEntry>,
    attestations: Vec<BalanceAttestationRecord>,
    known_at: u64,
    bridge_post_entries: usize,
}

impl InProcessErpBook {
    /// Creates a new empty ERP-mode in-process book; refuses FA-mode books or non-currency units.
    pub fn new(book: BookRow, unit: impl Into<String>) -> Result<Self, Refusal> {
        let _erp = require_erp_book(&book)?;
        let unit = unit.into();
        let decimals = mirror_currency_scale(&unit)?;
        Ok(Self {
            book,
            unit,
            decimals,
            period_states: BTreeMap::new(),
            entries: BTreeMap::new(),
            attestations: Vec::new(),
            known_at: 0,
            bridge_post_entries: 0,
        })
    }

    #[must_use]
    pub fn book(&self) -> &BookRow {
        &self.book
    }

    #[must_use]
    pub fn known_at(&self) -> u64 {
        self.known_at
    }

    #[must_use]
    pub fn bridge_post_count(&self) -> usize {
        self.bridge_post_entries
    }

    #[must_use]
    pub fn attestations(&self) -> &[BalanceAttestationRecord] {
        &self.attestations
    }

    pub fn set_period_state(&mut self, period: impl Into<String>, state: FaPeriodState) {
        self.period_states.insert(period.into(), state);
    }

    #[must_use]
    pub fn period_state(&self, period: &str) -> FaPeriodState {
        self.period_states
            .get(period)
            .copied()
            .unwrap_or(FaPeriodState::Open)
    }

    /// Attempts a `TrunkChannel::BridgePost` against this ERP-mode book.
    /// Rule `I3` guarantees this ALWAYS refuses before mutating `known_at` or trunk entries.
    pub fn attempt_bridge_post(&mut self, intent: &TrunkPostIntent) -> Result<FaCommand, Refusal> {
        let cmd = plan_trunk_post(&self.book, TrunkChannel::BridgePost, intent)?;
        // Unreachable for LedgerOfRecord::Erp(_) books because plan_trunk_post refuses first.
        self.bridge_post_entries += 1;
        Ok(cmd)
    }

    /// Applies one admitted mirror entry (`Original` in `Open`, `Adjusting` in `Open` or `Closed`).
    pub fn apply_mirror_entry(&mut self, entry: &MirrorEntryPlan) -> Result<(), Refusal> {
        let _cmd = plan_trunk_post(&self.book, TrunkChannel::ErpMirror, &entry.trunk_intent)?;
        if entry.unit != self.unit {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                format!(
                    "mirror entry unit '{}' disagrees with book unit '{}'",
                    entry.unit, self.unit
                ),
            ));
        }
        if entry.class == MirrorEntryClass::Original
            && self.period_state(&entry.period) == FaPeriodState::Closed
        {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                format!(
                    "cannot post Original mirror entry '{}' into Closed period '{}' (use Adjusting)",
                    entry.idempotency_key, entry.period
                ),
            ));
        }
        let (dr, cr) = entry.debit_credit_totals()?;
        if dr != cr {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "mirror entry '{}' out of balance (dr={dr}, cr={cr})",
                    entry.idempotency_key
                ),
            ));
        }

        if let Some(existing) = self.entries.get(&entry.idempotency_key) {
            if existing.legs == entry.legs
                && existing.period == entry.period
                && existing.class == entry.class
            {
                return Ok(());
            }
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                format!(
                    "idempotency key '{}' already committed with different legs",
                    entry.idempotency_key
                ),
            ));
        }

        self.entries.insert(
            entry.idempotency_key.clone(),
            FoldedTrunkEntry {
                idempotency_key: entry.idempotency_key.clone(),
                period: entry.period.clone(),
                class: entry.class,
                channel: TrunkChannel::ErpMirror,
                legs: entry.legs.clone(),
                doc_refs: entry.doc_refs.clone(),
                reversed: false,
            },
        );
        if let Err(err) = self.trial_balance(&entry.period) {
            self.entries.remove(&entry.idempotency_key);
            return Err(err);
        }
        self.known_at += 1;
        Ok(())
    }

    /// Applies every entry in a [`MirrorPeriodPlan`], returning its [`AppliedMirrorState`].
    pub fn apply_mirror_plan(
        &mut self,
        plan: &MirrorPeriodPlan,
    ) -> Result<AppliedMirrorState, Refusal> {
        for entry in &plan.entries {
            self.apply_mirror_entry(entry)?;
        }
        Ok(AppliedMirrorState::from_plan(plan))
    }

    /// Reverses an existing active mirror entry in an open period (atomic exact reversal).
    /// Refuses empty/overlong `reversal_key`, self-reversal (`reversal_key == original_key`), or
    /// any collision with an existing entry carrying different legs.
    pub fn reverse_mirror_entry(
        &mut self,
        original_key: &str,
        reversal_key: &str,
    ) -> Result<(), Refusal> {
        if reversal_key.is_empty()
            || reversal_key.len() > FA_MAX_IDEMPOTENCY_KEY_BYTES
            || !reversal_key.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "mirror reversal key '{reversal_key}' must be 1..={FA_MAX_IDEMPOTENCY_KEY_BYTES} printable ASCII bytes"
                ),
            ));
        }
        if reversal_key == original_key {
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                format!(
                    "mirror reversal key '{reversal_key}' must differ from original_key '{original_key}'"
                ),
            ));
        }
        let orig = self.entries.get(original_key).ok_or_else(|| {
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("cannot reverse unknown mirror entry '{original_key}'"),
            )
        })?;
        if self.period_state(&orig.period) == FaPeriodState::Closed {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                format!(
                    "cannot reverse mirror entry '{original_key}' in Closed period '{}'",
                    orig.period
                ),
            ));
        }
        let rev_legs: Vec<MirrorEntryLeg> = orig
            .legs
            .iter()
            .map(|leg| MirrorEntryLeg {
                account: leg.account.clone(),
                side: match leg.side {
                    PostingSide::Debit => PostingSide::Credit,
                    PostingSide::Credit => PostingSide::Debit,
                },
                amount_minor: leg.amount_minor,
                entity: leg.entity.clone(),
            })
            .collect();
        let period = orig.period.clone();
        if let Some(existing) = self.entries.get(reversal_key) {
            if existing.legs == rev_legs && existing.period == period && existing.reversed {
                return Ok(());
            }
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                format!(
                    "reversal key '{reversal_key}' collides with an existing entry in this book"
                ),
            ));
        }
        if orig.reversed {
            return Ok(());
        }
        let rev_entry = FoldedTrunkEntry {
            idempotency_key: reversal_key.to_string(),
            period,
            class: MirrorEntryClass::Original,
            channel: TrunkChannel::ErpMirror,
            legs: rev_legs,
            doc_refs: Vec::new(),
            reversed: true,
        };
        if let Some(orig_mut) = self.entries.get_mut(original_key) {
            orig_mut.reversed = true;
        }
        self.entries.insert(reversal_key.to_string(), rev_entry);
        self.known_at += 1;
        Ok(())
    }

    /// Applies a [`ReextractAction`] atomically to this book and returns the updated applied state.
    pub fn apply_reextract(
        &mut self,
        previous: &AppliedMirrorState,
        action: &ReextractAction,
    ) -> Result<AppliedMirrorState, Refusal> {
        match action {
            ReextractAction::NoChange { extract_digest, .. } => Ok(AppliedMirrorState {
                extract_digest: *extract_digest,
                ..previous.clone()
            }),
            ReextractAction::ReverseAndReplace {
                reversals,
                replacement,
                ..
            } => {
                // Stage both halves so a refused replacement leaves the model's fold intact.
                let mut staged = self.clone();
                for (orig_key, rev_key) in reversals {
                    staged.reverse_mirror_entry(orig_key, rev_key)?;
                }
                let applied = staged.apply_mirror_plan(replacement)?;
                *self = staged;
                Ok(applied)
            }
            ReextractAction::PostAdjustingDelta {
                next_generation,
                new_extract_digest,
                new_expected_tb,
                adjusting_entry,
                ..
            } => {
                self.apply_mirror_entry(adjusting_entry)?;
                let mut keys = previous.active_entry_keys.clone();
                keys.push(adjusting_entry.idempotency_key.clone());
                Ok(AppliedMirrorState {
                    book_id: previous.book_id.clone(),
                    company_code: previous.company_code.clone(),
                    period: previous.period.clone(),
                    unit: previous.unit.clone(),
                    entity: previous.entity.clone(),
                    generation: *next_generation,
                    extract_digest: *new_extract_digest,
                    mirrored_tb: new_expected_tb.clone(),
                    active_entry_keys: keys,
                })
            }
        }
    }

    /// Folds the exact trial balance `FA_trunk(a, e, p)` for `period` in signed integer minor units.
    pub fn trial_balance(&self, period: &str) -> Result<BTreeMap<String, i128>, Refusal> {
        let mut tb: BTreeMap<String, i128> = BTreeMap::new();
        for entry in self.entries.values() {
            if entry.period != period {
                continue;
            }
            for leg in &entry.legs {
                let slot = tb.entry(leg.account.clone()).or_insert(0);
                *slot = slot.checked_add(leg.signed_minor()).ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!(
                            "in-process trunk fold overflow on account '{}'",
                            leg.account
                        ),
                    )
                })?;
            }
        }
        tb.retain(|_, v| *v != 0);
        Ok(tb)
    }

    /// Deterministic BLAKE3 fold digest over every committed trunk entry (unchanged when a refused
    /// `assert-balance` writes nothing).
    #[must_use]
    pub fn fold_digest(&self) -> Digest32 {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"fmine:erp-mirror-fold:v1\0");
        buf.extend_from_slice(self.book.book_id.as_bytes());
        buf.push(0);
        buf.extend_from_slice(self.unit.as_bytes());
        buf.push(0);
        buf.extend_from_slice(&[self.decimals]);
        buf.extend_from_slice(&(self.entries.len() as u64).to_le_bytes());
        for entry in self.entries.values() {
            buf.extend_from_slice(&(entry.idempotency_key.len() as u32).to_le_bytes());
            buf.extend_from_slice(entry.idempotency_key.as_bytes());
            buf.extend_from_slice(&(entry.period.len() as u32).to_le_bytes());
            buf.extend_from_slice(entry.period.as_bytes());
            buf.push(match entry.channel {
                TrunkChannel::BridgePost => 1,
                TrunkChannel::ErpMirror => 2,
            });
            buf.extend_from_slice(&(entry.legs.len() as u32).to_le_bytes());
            for leg in &entry.legs {
                buf.extend_from_slice(&(leg.account.len() as u32).to_le_bytes());
                buf.extend_from_slice(leg.account.as_bytes());
                buf.extend_from_slice(&leg.signed_minor().to_le_bytes());
            }
        }
        blake3_hash(&buf)
    }

    /// In-process `FA-ACC-14` `RegisterEquals` balance assertion:
    /// - Exact match: records an attestation bound to `fold_digest()` and advances `known_at`.
    /// - Any mismatch (including `±1` minor unit): refuses `FA-REF-140` (exit 3) and writes NOTHING
    ///   (`known_at` and `fold_digest()` stay strictly unchanged).
    pub fn assert_balance(
        &mut self,
        period: &str,
        account: &str,
        expected_signed_minor: i128,
        evidence_oid: Digest32,
    ) -> Result<BalanceAttestationRecord, Box<FaRef140Error>> {
        let tb = self.trial_balance(period).unwrap_or_default();
        let actual = tb.get(account).copied().unwrap_or(0);
        if actual != expected_signed_minor {
            return Err(Box::new(FaRef140Error {
                code: "FA-REF-140",
                exit_code: 3,
                account: account.to_string(),
                period: period.to_string(),
                asserted_minor: expected_signed_minor,
                actual_minor: actual,
                diff_minor: expected_signed_minor.saturating_sub(actual),
            }));
        }
        let fold_digest = self.fold_digest();
        self.known_at += 1;
        let record = BalanceAttestationRecord {
            book_id: self.book.book_id.clone(),
            period: period.to_string(),
            account: account.to_string(),
            signed_minor: expected_signed_minor,
            unit: self.unit.clone(),
            evidence_oid,
            known_at: self.known_at,
            fold_digest,
        };
        self.attestations.push(record.clone());
        Ok(record)
    }

    /// Certifies identities `I1`, `I2`, and `I3` for `period`.
    ///
    /// If `I1` or `I2` fails to close, certification is refused with a 2xx refusal
    /// (`FMINE-REF-207`, exit `3`; dedicated ERP-mirror code OPEN under `BD-328`).
    /// Nothing is ever plugged.
    pub fn certify_period_i1_i2_i3(
        &mut self,
        period: &str,
        expected_tb: &BTreeMap<String, i128>,
        match_report: &MatchReport,
        evidence_oid: Digest32,
        require_i2_closed: bool,
    ) -> Result<PeriodCertification, Refusal> {
        // I3: zero bridge-originated entries on trunk.
        if self.bridge_post_entries != 0
            || self
                .entries
                .values()
                .any(|e| e.channel == TrunkChannel::BridgePost)
        {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "rule I3 violated on ERP-mode book '{}': bridge-originated entry present on trunk",
                    self.book.book_id
                ),
            ));
        }

        // I1: FA_trunk(a, e, p) == ERP_TB(a, e, p) on the full union of accounts.
        let actual_tb = self.trial_balance(period)?;
        let all_accounts: BTreeSet<String> = expected_tb
            .keys()
            .chain(actual_tb.keys())
            .cloned()
            .collect();
        let mut attested_cells = Vec::with_capacity(all_accounts.len());
        for acct in &all_accounts {
            let expected = expected_tb.get(acct).copied().unwrap_or(0);
            match self.assert_balance(period, acct, expected, evidence_oid) {
                Ok(rec) => attested_cells.push(rec),
                Err(err) => {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!(
                            "I1 certification refused ({}): period '{}' account '{}' FA={} vs ERP={} (diff={}); nothing plugged",
                            err.code,
                            period,
                            acct,
                            err.actual_minor,
                            err.asserted_minor,
                            err.diff_minor
                        ),
                    ));
                }
            }
        }

        // I2: exact Workpaper reconciliation identity (plus optional closed-exception requirement).
        if !match_report.i2_accounting_identity_holds {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("I2 accounting identity failed to close for period '{period}'"),
            ));
        }
        if require_i2_closed && !match_report.i2_closed {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "I2 certification refused for period '{period}': open ERP matching exceptions or unconfirmed proposals remain"
                ),
            ));
        }

        Ok(PeriodCertification {
            book_id: self.book.book_id.clone(),
            period: period.to_string(),
            attested_cells,
            fold_digest: self.fold_digest(),
            i1_holds: true,
            i2_accounting_identity_holds: match_report.i2_accounting_identity_holds,
            i2_closed: match_report.i2_closed,
            i3_holds: true,
        })
    }
}

/// Exact NDJSON step log record required by `bd-l7mc.3`:
/// `{step, book, period, token, state, fa_exit, fa_refusal, elapsed_ms, digest}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorStepLog {
    pub step: String,
    pub book: String,
    pub period: String,
    pub token: Option<String>,
    pub state: String,
    pub fa_exit: i64,
    pub fa_refusal: Option<String>,
    pub elapsed_ms: u64,
    pub digest: String,
}

impl MirrorStepLog {
    #[must_use]
    pub fn to_ndjson_line(&self) -> String {
        let token_json = match &self.token {
            Some(t) => format!("\"{}\"", json_escape(t)),
            None => "null".to_string(),
        };
        let refusal_json = match &self.fa_refusal {
            Some(r) => format!("\"{}\"", json_escape(r)),
            None => "null".to_string(),
        };
        format!(
            r#"{{"step":"{}","book":"{}","period":"{}","token":{},"state":"{}","fa_exit":{},"fa_refusal":{},"elapsed_ms":{},"digest":"{}"}}"#,
            json_escape(&self.step),
            json_escape(&self.book),
            json_escape(&self.period),
            token_json,
            json_escape(&self.state),
            self.fa_exit,
            refusal_json,
            self.elapsed_ms,
            json_escape(&self.digest),
        )
    }
}

/// Exact final NDJSON summary line required by `bd-l7mc.3`:
/// `{"periods":3,"accounts":N,"i1_cells_attested":N,"double_counts":0,"fa_ref_140_on_pm1":true}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorSummaryLog {
    pub periods: usize,
    pub accounts: usize,
    pub i1_cells_attested: usize,
    pub double_counts: usize,
    pub fa_ref_140_on_pm1: bool,
}

impl MirrorSummaryLog {
    #[must_use]
    pub fn to_ndjson_line(&self) -> String {
        format!(
            r#"{{"periods":{},"accounts":{},"i1_cells_attested":{},"double_counts":{},"fa_ref_140_on_pm1":{}}}"#,
            self.periods,
            self.accounts,
            self.i1_cells_attested,
            self.double_counts,
            self.fa_ref_140_on_pm1,
        )
    }
}

/// Parameters for one live `fa --json assert-balance` invocation (`FA-ACC-14`, `I1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssertBalanceRequest<'a> {
    pub account: &'a str,
    pub period: &'a str,
    /// Posted debit minus credit within `period` (FA 41363acb, fa-registers/src/entity.rs).
    pub signed_minor: i128,
    pub unit: &'a str,
    pub entity: Option<&'a str>,
    pub evidence_oid: Option<&'a str>,
}

/// Structured outcome of a live `fa --json assert-balance` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssertBalanceOutcome {
    /// Exit `0`, event `"attestation_recorded"` (`RegisterEquals`).
    Recorded {
        known_at: u64,
        attestation_vid: Option<String>,
        elapsed_ms: u64,
        response_digest: Digest32,
    },
    /// Exit `3`, refusal `FA-REF-140` (`REGISTER_CLAIM_FALSE`), writing nothing.
    RefusedFaRef140 {
        exit_code: i64,
        known_at: Option<u64>,
        elapsed_ms: u64,
        response_digest: Digest32,
    },
}

/// Builds the exact `argv` vector for `fa --json assert-balance` (`FACT`, FA `41363acb:verbs.toml`).
pub fn build_assert_balance_args(
    book_dir: &Path,
    req: &AssertBalanceRequest<'_>,
    via_fad: bool,
) -> Result<Vec<OsString>, Refusal> {
    validate_cli_value("account", req.account)?;
    validate_cli_value("period", req.period)?;
    let scale = mirror_currency_scale(req.unit)?;
    let balance = format_signed_minor_amount(req.signed_minor, scale, req.unit)?;

    let mut args = vec![
        OsString::from("--json"),
        OsString::from("assert-balance"),
        OsString::from("--account"),
        OsString::from(req.account),
        OsString::from("--period"),
        OsString::from(req.period),
        OsString::from("--balance"),
        OsString::from(balance),
    ];
    if let Some(ent) = req.entity {
        validate_cli_value("entity", ent)?;
        args.push(OsString::from("--entity"));
        args.push(OsString::from(ent));
    }
    if let Some(oid) = req.evidence_oid {
        validate_cli_value("evidence_oid", oid)?;
        args.push(OsString::from("--evidence"));
        args.push(OsString::from(oid));
    }
    if !via_fad {
        // FACT (FA 41363acb, fa-cli/src/cli.rs). fad rejects per-request grants.
        args.push(OsString::from("--grant"));
        args.push(OsString::from("reconcile"));
    }
    args.push(OsString::from("--book"));
    args.push(book_dir.as_os_str().to_owned());
    if via_fad {
        args.push(OsString::from("--via"));
        args.push(OsString::from("fad"));
    }
    Ok(args)
}

/// Executes live `fa --json assert-balance` inside `FinanceBridgeRegion` and parses the exact v1
/// NDJSON envelope (`RegisterEquals` on exit `0` or `FA-REF-140` on exit `3`).
pub fn run_fa_assert_balance(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    fa_bin: &Path,
    book_dir: &Path,
    req: &AssertBalanceRequest<'_>,
    via_fad: bool,
    timeout: Duration,
) -> Result<AssertBalanceOutcome, Refusal> {
    validate_bridge_paths(cx, fa_bin, book_dir)?;
    let args = build_assert_balance_args(book_dir, req, via_fad)?;
    let clock = cx.clock();
    let started_ns = clock.now_ns().ok();
    let res = run_program_with_timeout(fa_bin, &args, &[], MAX_MIRROR_REPLY_BYTES, timeout)
        .map_err(|e| {
            Refusal::new(
                RefusalCode::SiblingUnavailable503,
                format!("fa assert-balance subprocess failed: {e}"),
            )
        })?;
    let elapsed_ms = elapsed_ms_since(&clock, started_ns);
    let exit_code = res.output.status.code().map(i64::from).ok_or_else(|| {
        Refusal::new(
            RefusalCode::SiblingUnavailable503,
            "fa assert-balance terminated without exit code",
        )
    })?;
    parse_assert_balance_reply(exit_code, &res.output.stdout, elapsed_ms)
}

/// Parses one `fa --json assert-balance` NDJSON envelope.
pub fn parse_assert_balance_reply(
    exit_code: i64,
    stdout: &[u8],
    elapsed_ms: u64,
) -> Result<AssertBalanceOutcome, Refusal> {
    let response_digest = blake3_hash(stdout);
    let envelope = parse_single_fa_v1_envelope(stdout)?;
    let event = envelope.get("event").and_then(Json::as_str);
    let data = envelope.get("data").ok_or_else(|| {
        Refusal::new(
            RefusalCode::FaRefusalRelayed501,
            "FA assert-balance envelope missing data object",
        )
    })?;
    let known_at = envelope
        .get("coordinate")
        .and_then(|c| c.get("known_at"))
        .and_then(Json::u64);

    if exit_code == 0 && event == Some("attestation_recorded") {
        let claim_ok = data
            .get("claim")
            .and_then(Json::as_str)
            .is_none_or(|c| c == "RegisterEquals");
        let holds_ok = data.get("holds").and_then(Json::as_bool).is_none_or(|h| h);
        if !claim_ok || !holds_ok {
            return Err(Refusal::new(
                RefusalCode::FaRefusalRelayed501,
                "FA attestation_recorded envelope is not a holding RegisterEquals claim",
            ));
        }
        let known_at = known_at.ok_or_else(|| {
            Refusal::new(
                RefusalCode::FaRefusalRelayed501,
                "FA attestation_recorded envelope missing coordinate.known_at",
            )
        })?;
        let attestation_vid = data
            .get("vid")
            .or_else(|| data.get("attestation_vid"))
            .and_then(Json::as_str)
            .map(str::to_string);
        return Ok(AssertBalanceOutcome::Recorded {
            known_at,
            attestation_vid,
            elapsed_ms,
            response_digest,
        });
    }

    if exit_code == 3
        && event == Some("error")
        && data.get("exit").and_then(Json::i64).is_none_or(|e| e == 3)
        && extract_fa_refusal_code(data) == Some("FA-REF-140")
    {
        return Ok(AssertBalanceOutcome::RefusedFaRef140 {
            exit_code,
            known_at,
            elapsed_ms,
            response_digest,
        });
    }

    Err(Refusal::new(
        RefusalCode::FaRefusalRelayed501,
        format!(
            "unexpected FA assert-balance outcome: exit={exit_code}, event={event:?}, refusal={:?}",
            extract_fa_refusal_code(data)
        ),
    ))
}

/// Request for a certified dimensional trial balance (`fa tb --period p --dimension k=v --certify`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DimensionTbRequest<'a> {
    pub period: &'a str,
    pub dimension_key: &'a str,
    pub dimension_value: &'a str,
    pub unit: &'a str,
    pub certify: bool,
}

/// Verified outcome of `fa --json tb --period <p> --dimension <k>=<v> [--certify]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DimensionTbOutcome {
    pub known_at: u64,
    pub certificate: Option<String>,
    pub net_by_account: BTreeMap<String, i128>,
    pub elapsed_ms: u64,
    pub response_digest: Digest32,
}

/// Builds the exact `argv` for `fa --json tb --period <p> --dimension <k>=<v> [--certify]`.
pub fn build_dimension_tb_args(
    book_dir: &Path,
    req: &DimensionTbRequest<'_>,
    via_fad: bool,
) -> Result<Vec<OsString>, Refusal> {
    let _scale = mirror_currency_scale(req.unit)?;
    validate_cli_value("period", req.period)?;
    validate_cli_value("dimension_key", req.dimension_key)?;
    validate_cli_value("dimension_value", req.dimension_value)?;
    if req.dimension_key.contains('=') {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "dimension tb dimension_key must not contain '='",
        ));
    }
    let mut args = vec![
        OsString::from("--json"),
        OsString::from("tb"),
        OsString::from("--period"),
        OsString::from(req.period),
        OsString::from("--dimension"),
        OsString::from(format!("{}={}", req.dimension_key, req.dimension_value)),
    ];
    if req.certify {
        args.push(OsString::from("--certify"));
    }
    args.push(OsString::from("--book"));
    args.push(book_dir.as_os_str().to_owned());
    if via_fad {
        args.push(OsString::from("--via"));
        args.push(OsString::from("fad"));
    }
    Ok(args)
}

/// Executes live `fa --json tb --period <p> --dimension <k>=<v> [--certify]`.
pub fn run_fa_dimension_tb(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    fa_bin: &Path,
    book_dir: &Path,
    req: &DimensionTbRequest<'_>,
    via_fad: bool,
    timeout: Duration,
) -> Result<DimensionTbOutcome, Refusal> {
    validate_bridge_paths(cx, fa_bin, book_dir)?;
    let args = build_dimension_tb_args(book_dir, req, via_fad)?;
    let clock = cx.clock();
    let started_ns = clock.now_ns().ok();
    let res = run_program_with_timeout(fa_bin, &args, &[], MAX_MIRROR_REPLY_BYTES, timeout)
        .map_err(|e| {
            Refusal::new(
                RefusalCode::SiblingUnavailable503,
                format!("fa tb --dimension subprocess failed: {e}"),
            )
        })?;
    let elapsed_ms = elapsed_ms_since(&clock, started_ns);
    let exit_code = res.output.status.code().map(i64::from).ok_or_else(|| {
        Refusal::new(
            RefusalCode::SiblingUnavailable503,
            "fa tb terminated without exit code",
        )
    })?;
    parse_dimension_tb_reply(
        exit_code,
        &res.output.stdout,
        req.unit,
        req.certify,
        elapsed_ms,
    )
}

/// Parses one `fa --json tb` envelope into exact signed minor units per account.
pub fn parse_dimension_tb_reply(
    exit_code: i64,
    stdout: &[u8],
    unit: &str,
    require_certificate: bool,
    elapsed_ms: u64,
) -> Result<DimensionTbOutcome, Refusal> {
    let response_digest = blake3_hash(stdout);
    let envelope = parse_single_fa_v1_envelope(stdout)?;
    if exit_code != 0 || envelope.get("event").and_then(Json::as_str) != Some("trial_balance") {
        let code = envelope
            .get("data")
            .and_then(extract_fa_refusal_code)
            .unwrap_or("unknown");
        return Err(Refusal::new(
            RefusalCode::FaRefusalRelayed501,
            format!("fa tb failed: exit={exit_code}, refusal={code}"),
        ));
    }
    let known_at = envelope
        .get("coordinate")
        .and_then(|c| c.get("known_at"))
        .and_then(Json::u64)
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::FaRefusalRelayed501,
                "fa tb envelope missing coordinate.known_at",
            )
        })?;
    let certificate = envelope
        .get("certificate")
        .and_then(Json::as_str)
        .map(str::to_string);
    if require_certificate && certificate.is_none() {
        return Err(Refusal::new(
            RefusalCode::FaRefusalRelayed501,
            "certified fa tb reply missing certificate digest",
        ));
    }
    let rows = envelope
        .get("data")
        .and_then(|d| d.get("rows"))
        .and_then(Json::as_array)
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::FaRefusalRelayed501,
                "fa tb envelope missing data.rows array",
            )
        })?;
    let mut net_by_account = BTreeMap::new();
    for row in rows {
        let acct = row.get("code").and_then(Json::as_str).ok_or_else(|| {
            Refusal::new(
                RefusalCode::FaRefusalRelayed501,
                "fa tb row missing account code",
            )
        })?;
        let net_str = row.get("net").and_then(Json::as_str).ok_or_else(|| {
            Refusal::new(
                RefusalCode::FaRefusalRelayed501,
                format!("fa tb row '{acct}' missing net balance"),
            )
        })?;
        let net_minor = parse_signed_minor_amount(net_str, unit)?;
        if net_minor != 0 {
            net_by_account.insert(acct.to_string(), net_minor);
        }
    }
    Ok(DimensionTbOutcome {
        known_at,
        certificate,
        net_by_account,
        elapsed_ms,
        response_digest,
    })
}

/// Outcome of posting one admitted ERP mirror entry through `fa --json post --via fad`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MirrorPostOutcome {
    Posted {
        entry_vid: String,
        known_at: u64,
        already_recorded: bool,
        elapsed_ms: u64,
        response_digest: Digest32,
    },
    /// Exit `9` (or unconfirmed transport failure): NEVER retry blindly (`§30.1`); caller MUST
    /// reconcile by `idempotency_key` before deciding next step.
    UnconfirmedReconcileByKey {
        idempotency_key: String,
        exit_code: Option<i64>,
        elapsed_ms: u64,
        detail: String,
    },
}

/// Posts one admitted `MirrorEntryPlan` through `fa --json post --via fad --intent -`.
///
/// Enforces `plan_trunk_post(book, TrunkChannel::ErpMirror, ...)` before spawning `fa`.
/// On exit `9` (ambiguous daemon/transport outcome), returns
/// [`MirrorPostOutcome::UnconfirmedReconcileByKey`] and NEVER retries blindly.
pub fn run_fa_mirror_post(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    fa_bin: &Path,
    book_dir: &Path,
    book: &BookRow,
    entry: &MirrorEntryPlan,
    via_fad: bool,
    timeout: Duration,
) -> Result<MirrorPostOutcome, Refusal> {
    let _admitted = plan_trunk_post(book, TrunkChannel::ErpMirror, &entry.trunk_intent)?;
    validate_bridge_paths(cx, fa_bin, book_dir)?;
    let mut args = vec![
        OsString::from("--json"),
        OsString::from("post"),
        OsString::from("--intent"),
        OsString::from("-"),
        OsString::from("--book"),
        book_dir.as_os_str().to_owned(),
    ];
    if via_fad {
        args.push(OsString::from("--via"));
        args.push(OsString::from("fad"));
    }
    let clock = cx.clock();
    let started_ns = clock.now_ns().ok();
    let res = match run_program_with_timeout(
        fa_bin,
        &args,
        entry.intent_json.as_bytes(),
        MAX_MIRROR_REPLY_BYTES,
        timeout,
    ) {
        Ok(out) => out,
        Err(err) => {
            let elapsed_ms = elapsed_ms_since(&clock, started_ns);
            return Ok(MirrorPostOutcome::UnconfirmedReconcileByKey {
                idempotency_key: entry.idempotency_key.clone(),
                exit_code: None,
                elapsed_ms,
                detail: format!("subprocess transport/timeout error ({err}); reconcile by key"),
            });
        }
    };
    let elapsed_ms = elapsed_ms_since(&clock, started_ns);
    let exit_code = res.output.status.code().map(i64::from);
    if exit_code == Some(9) || exit_code.is_none() {
        return Ok(MirrorPostOutcome::UnconfirmedReconcileByKey {
            idempotency_key: entry.idempotency_key.clone(),
            exit_code,
            elapsed_ms,
            detail: "FA exit 9 / signal: do not retry blindly; reconcile by idempotency_key"
                .to_string(),
        });
    }
    let exit = exit_code.unwrap_or(-1);
    if exit == 0 && res.input_error.is_some() {
        return Err(Refusal::new(
            RefusalCode::FaRefusalRelayed501,
            "FA mirror post exited 0 without consuming the complete intent stdin payload",
        ));
    }
    let response_digest = blake3_hash(&res.output.stdout);
    let envelope = parse_single_fa_v1_envelope(&res.output.stdout)?;
    let event = envelope.get("event").and_then(Json::as_str);
    let data = envelope.get("data").ok_or_else(|| {
        Refusal::new(
            RefusalCode::FaRefusalRelayed501,
            "FA mirror post envelope missing data",
        )
    })?;
    if exit == 0 && matches!(event, Some("posted" | "recorded")) {
        let entry_vid = data
            .get("vid")
            .or_else(|| data.get("entry_vid"))
            .and_then(Json::as_str)
            .ok_or_else(|| {
                Refusal::new(
                    RefusalCode::FaRefusalRelayed501,
                    "FA mirror post reply missing entry vid",
                )
            })?
            .to_string();
        let known_at = envelope
            .get("coordinate")
            .and_then(|c| c.get("known_at"))
            .and_then(Json::u64)
            .ok_or_else(|| {
                Refusal::new(
                    RefusalCode::FaRefusalRelayed501,
                    "FA mirror post reply missing coordinate.known_at",
                )
            })?;
        // FACT (FA 41363acb, fa-cli/src/cli.rs:10524-10536): idempotent replays emit
        // event="recorded" without an explicit `already_recorded` boolean field.
        let already_recorded = data
            .get("already_recorded")
            .and_then(Json::as_bool)
            .unwrap_or(event == Some("recorded"));
        return Ok(MirrorPostOutcome::Posted {
            entry_vid,
            known_at,
            already_recorded,
            elapsed_ms,
            response_digest,
        });
    }
    let code = extract_fa_refusal_code(data).unwrap_or("unknown");
    Err(Refusal::new(
        RefusalCode::FaRefusalRelayed501,
        format!("FA mirror post refused: exit={exit}, event={event:?}, code={code}"),
    ))
}

fn elapsed_ms_since(clock: &impl WallClock, started_ns: Option<i64>) -> u64 {
    let (Some(t0), Ok(t1)) = (started_ns, clock.now_ns()) else {
        return 0;
    };
    u64::try_from(t1.saturating_sub(t0).max(0) / 1_000_000).unwrap_or(0)
}

fn validate_bridge_paths(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    fa_bin: &Path,
    book_dir: &Path,
) -> Result<(), Refusal> {
    if cx.region() != RegionKind::FinanceBridge {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            "ERP mirror FA invocation requires FinanceBridgeRegion",
        ));
    }
    if !fa_bin.is_absolute() || !book_dir.is_absolute() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "ERP mirror FA invocation requires absolute executable and book paths",
        ));
    }
    Ok(())
}

fn parse_single_fa_v1_envelope(stdout: &[u8]) -> Result<Json, Refusal> {
    let text = std::str::from_utf8(stdout).map_err(|_| {
        Refusal::new(
            RefusalCode::FaRefusalRelayed501,
            "FA stdout is not valid UTF-8",
        )
    })?;
    let mut non_empty = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = non_empty.next().ok_or_else(|| {
        Refusal::new(
            RefusalCode::FaRefusalRelayed501,
            "FA emitted empty stdout in --json mode",
        )
    })?;
    if non_empty.next().is_some() {
        return Err(Refusal::new(
            RefusalCode::FaRefusalRelayed501,
            "FA emitted multiple NDJSON lines where exactly one reply envelope is required",
        ));
    }
    let envelope = json::parse(first.as_bytes()).map_err(|_| {
        Refusal::new(
            RefusalCode::FaRefusalRelayed501,
            "FA stdout line is not valid JSON",
        )
    })?;
    if envelope.get("v").and_then(Json::u64) != Some(1) {
        return Err(Refusal::new(
            RefusalCode::FaRefusalRelayed501,
            "FA reply envelope version is not 1",
        ));
    }
    Ok(envelope)
}

fn extract_fa_refusal_code(data: &Json) -> Option<&str> {
    if let Some(code) = data
        .get("refusal")
        .and_then(|r| r.get("code"))
        .and_then(Json::as_str)
    {
        return Some(code);
    }
    if let Some(id) = data.get("refusal_id").and_then(Json::as_str) {
        return Some(id.split(':').next().unwrap_or(id));
    }
    None
}

fn json_escape(s: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn toml_escape(s: &str) -> String {
    json_escape(s)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use std::fmt::Write as _;
    use std::time::Instant;

    use super::*;
    use crate::erp_match::{
        ManualMatchAttestation, PostingLeg, ReviewedWorkpaper, match_period,
        match_period_with_attestations,
    };
    use crate::token::{TokenRegistry, issue_token};
    use fmine_core::rand::{PhiloxStream, RngKey};
    use fmine_runtime::region::NodeRegion;

    const SYN_BOOK_ID: &str = "BK-SYN-USD-IFRS";
    const SYN_SITE: &str = "SYN";
    const SYN_CO: &str = "SYN1";
    const SYN_PERIOD: &str = "2027-P03";
    const SYN_DATE: &str = "2027-03-31";
    const FM_DOC_TYPE: &str = "ZFM";

    fn syn_erp_book() -> BookRow {
        BookRow {
            book_id: SYN_BOOK_ID.to_string(),
            site: SYN_SITE.to_string(),
            legal_entity: SYN_CO.to_string(),
            ledger_of_record: LedgerOfRecord::Erp("sap".to_string()),
        }
    }

    fn syn_profile() -> SiteExtractProfile {
        SiteExtractProfile::new("XBLNR", FM_DOC_TYPE).expect("valid synthetic profile")
    }

    fn syn_workpaper(
        reg: &mut TokenRegistry,
        period: &str,
        step: &str,
        digest_byte: u8,
        legs: Vec<PostingLeg>,
    ) -> ReviewedWorkpaper {
        let key = format!("fmine1:{SYN_BOOK_ID}:{step}:{SYN_SITE}:{period}:g0");
        let digest = [digest_byte; 32];
        let token = issue_token(SYN_BOOK_ID, &key, digest, reg).expect("issue token");
        ReviewedWorkpaper {
            book_id: SYN_BOOK_ID.to_string(),
            period: period.to_string(),
            idempotency_key: key,
            workpaper_digest: digest,
            token,
            legs,
        }
    }

    fn syn_raw_doc(
        period: &str,
        doc_ref: &str,
        doc_type: &str,
        token: Option<&str>,
        legs: &[(&str, i128)],
        reversed_doc_ref: Option<&str>,
    ) -> Vec<RawSapExtractRow> {
        legs.iter()
            .map(|(acct, amt)| RawSapExtractRow {
                book_id: SYN_BOOK_ID.to_string(),
                company_code: SYN_CO.to_string(),
                period: period.to_string(),
                doc_ref: doc_ref.to_string(),
                doc_type: doc_type.to_string(),
                token_field: token.map(str::to_string),
                account: (*acct).to_string(),
                signed_minor: *amt,
                reversed_doc_ref: reversed_doc_ref.map(str::to_string),
                sap_user_name: Some("SYN_USER_PRIVATE_DROP_ME".to_string()),
            })
            .collect()
    }

    fn worked_example_fixture() -> (
        SiteExtractProfile,
        Vec<ReviewedWorkpaper>,
        Vec<SapLine>,
        BTreeMap<[u8; 32], Digest32>,
    ) {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        // W1, NRV write-down: Dr 6100 / Cr 1410, 1,250,000.00.
        let w1 = syn_workpaper(
            &mut reg,
            SYN_PERIOD,
            "nrv",
            0x11,
            vec![
                PostingLeg::debit("6100", 125_000_000),
                PostingLeg::credit("1410", 125_000_000),
            ],
        );
        // W2, ARO accretion: Dr 7200 / Cr 2610, 84,300.00.
        let w2 = syn_workpaper(
            &mut reg,
            SYN_PERIOD,
            "aro",
            0x22,
            vec![
                PostingLeg::debit("7200", 8_430_000),
                PostingLeg::credit("2610", 8_430_000),
            ],
        );
        // W3, survey true-up: Dr 1410 / Cr 5100, 412,000.00.
        let w3 = syn_workpaper(
            &mut reg,
            SYN_PERIOD,
            "survey",
            0x33,
            vec![
                PostingLeg::debit("1410", 41_200_000),
                PostingLeg::credit("5100", 41_200_000),
            ],
        );

        let mut raw = Vec::new();
        // Doc 100045: W1 exact with token -> Matched.
        raw.extend(syn_raw_doc(
            SYN_PERIOD,
            "100045",
            FM_DOC_TYPE,
            Some(w1.token.as_str()),
            &[("6100", 125_000_000), ("1410", -125_000_000)],
            None,
        ));
        // Doc 100051: W2 edited to 84,000.00 with token -> AmountDiffers (-300.00 on 2610).
        raw.extend(syn_raw_doc(
            SYN_PERIOD,
            "100051",
            FM_DOC_TYPE,
            Some(w2.token.as_str()),
            &[("7200", 8_400_000), ("2610", -8_400_000)],
            None,
        ));
        // Doc 100063: W3 under FM doc type with empty token -> DocTypeWithoutToken + Proposal.
        raw.extend(syn_raw_doc(
            SYN_PERIOD,
            "100063",
            FM_DOC_TYPE,
            Some(""),
            &[("1410", 41_200_000), ("5100", -41_200_000)],
            None,
        ));

        let sap_lines = ingest_raw_extract(&profile, raw);
        let mut wp_oids = BTreeMap::new();
        wp_oids.insert(w1.workpaper_digest, Digest32([0xA1; 32]));
        wp_oids.insert(w2.workpaper_digest, Digest32([0xA2; 32]));
        wp_oids.insert(w3.workpaper_digest, Digest32([0xA3; 32]));
        (profile, vec![w1, w2, w3], sap_lines, wp_oids)
    }

    /// Negative-control simulator for the REJECTED rule (test-only; never exists in prod):
    /// mirror drops ERP lines carrying an origin token, while the bridge posts every reviewed
    /// Workpaper directly to FA trunk.
    fn simulate_rejected_rule_tb(
        workpapers: &[ReviewedWorkpaper],
        sap_lines: &[SapLine],
    ) -> BTreeMap<String, i128> {
        let mut fa_tb: BTreeMap<String, i128> = BTreeMap::new();
        // 1. Rejected mirror drops tokened ERP lines, keeping untokened lines (e.g. stripped-token Doc 100063).
        for line in sap_lines {
            let has_token = line
                .token
                .as_deref()
                .map(str::trim)
                .is_some_and(|t| !t.is_empty());
            if !has_token {
                *fa_tb.entry(line.account.clone()).or_insert(0) += line.signed_minor;
            }
        }
        // 2. Rejected bridge also posts every reviewed Workpaper directly to FA trunk.
        for wp in workpapers {
            for leg in &wp.legs {
                *fa_tb.entry(leg.account.clone()).or_insert(0) += leg.signed_minor;
            }
        }
        fa_tb.retain(|_, v| *v != 0);
        fa_tb
    }

    #[test]
    fn test_mirror_key_le_64_bytes() {
        let key = build_mirror_idempotency_key(SYN_BOOK_ID, SYN_CO, SYN_PERIOD, 0, None)
            .expect("synthetic 49-byte mirror key");
        assert_eq!(key, "fmine1:BK-SYN-USD-IFRS:mirror:SYN1:tb:2027-P03:g0");
        assert_eq!(key.len(), 49);
        assert!(key.len() <= FA_MAX_IDEMPOTENCY_KEY_BYTES);

        let split_key = build_mirror_idempotency_key(SYN_BOOK_ID, SYN_CO, SYN_PERIOD, 12, Some(7))
            .expect("split key fits in 64 bytes");
        assert!(split_key.len() <= FA_MAX_IDEMPOTENCY_KEY_BYTES);

        let exact_64 = build_mirror_idempotency_key(
            "BK-SYN-USD-IFRS-LONG-BOOK-NAME",
            SYN_CO,
            SYN_PERIOD,
            0,
            None,
        )
        .expect("exactly 64 bytes accepted");
        assert_eq!(exact_64.len(), FA_MAX_IDEMPOTENCY_KEY_BYTES);

        let over_64 = build_mirror_idempotency_key(
            "BK-SYN-USD-IFRS-LONG-BOOK-NAME1",
            SYN_CO,
            SYN_PERIOD,
            0,
            None,
        )
        .expect_err("65-byte mirror key must be refused");
        assert_eq!(over_64.code, "FMINE-REF-109");
        assert_eq!(over_64.exit_code, 3);
    }

    #[test]
    fn test_mirror_split_by_whole_documents_never_by_account() {
        let book = syn_erp_book();
        let profile = syn_profile();
        let mut raw = Vec::new();
        // 4 whole balanced ERP documents touching 8 distinct accounts (2 accounts each).
        raw.extend(syn_raw_doc(
            SYN_PERIOD,
            "D001",
            "SA",
            None,
            &[("6100", 100_000), ("1000", -100_000)],
            None,
        ));
        raw.extend(syn_raw_doc(
            SYN_PERIOD,
            "D002",
            "SA",
            None,
            &[("6200", 200_000), ("1010", -200_000)],
            None,
        ));
        raw.extend(syn_raw_doc(
            SYN_PERIOD,
            "D003",
            "SA",
            None,
            &[("6300", 300_000), ("1020", -300_000)],
            None,
        ));
        raw.extend(syn_raw_doc(
            SYN_PERIOD,
            "D004",
            "SA",
            None,
            &[("6400", 400_000), ("1030", -400_000)],
            None,
        ));
        let sap_lines = ingest_raw_extract(&profile, raw);
        let report = match_period(&profile, &[], &sap_lines).unwrap();
        let empty_oids = BTreeMap::new();

        // Cap legs per entry at 4 so 4 two-account documents must split into 2 whole-document batches.
        let req = MirrorPeriodRequest {
            book: &book,
            company_code: SYN_CO,
            period: SYN_PERIOD,
            effective_date: SYN_DATE,
            unit: "USD",
            generation: 0,
            extract_document_oid: Digest32([0x55; 32]),
            entity: None,
            workpaper_fa_oids: &empty_oids,
            split_config: MirrorSplitConfig {
                max_legs_per_entry: 4,
                max_evidence_refs: FA_MAX_EVIDENCE_REFS,
            },
        };
        let plan = plan_mirror_period(&req, &sap_lines, &report).expect("split plan succeeds");
        assert!(plan.was_split);
        assert_eq!(plan.entries.len(), 2);

        let mut seen_docs = BTreeSet::new();
        let mut combined_tb: BTreeMap<String, i128> = BTreeMap::new();
        for entry in &plan.entries {
            assert!(
                entry.is_balanced(),
                "every split entry must balance with zero plug legs: {}",
                entry.idempotency_key
            );
            assert!(entry.legs.len() <= 4);
            assert!(entry.idempotency_key.len() <= FA_MAX_IDEMPOTENCY_KEY_BYTES);
            for doc in &entry.doc_refs {
                assert!(
                    seen_docs.insert(doc.clone()),
                    "ERP document '{doc}' must never be split across two mirror entries"
                );
            }
            for leg in &entry.legs {
                *combined_tb.entry(leg.account.clone()).or_insert(0) += leg.signed_minor();
            }
        }
        assert_eq!(seen_docs.len(), 4);
        assert_eq!(combined_tb, plan.expected_tb);

        // Single 4-account document under max_legs=3 MUST refuse rather than splitting by account.
        let big_doc = ingest_raw_extract(
            &profile,
            syn_raw_doc(
                SYN_PERIOD,
                "D_BIG",
                "SA",
                None,
                &[
                    ("6100", 100_000),
                    ("6200", 50_000),
                    ("1000", -75_000),
                    ("1010", -75_000),
                ],
                None,
            ),
        );
        let tiny_req = MirrorPeriodRequest {
            split_config: MirrorSplitConfig {
                max_legs_per_entry: 3,
                max_evidence_refs: FA_MAX_EVIDENCE_REFS,
            },
            ..req
        };
        let big_report = match_period(&profile, &[], &big_doc).unwrap();
        let err = plan_mirror_period(&tiny_req, &big_doc, &big_report)
            .expect_err("must refuse rather than splitting one ERP document by account");
        assert_eq!(err.code, "FMINE-REF-109");
        assert_eq!(err.exit_code, 3);
    }

    #[test]
    fn test_reextract_open_period_reverses_and_replaces_g_plus_1() {
        let book = syn_erp_book();
        let profile = syn_profile();
        let empty_oids = BTreeMap::new();
        let extract_v0 = ingest_raw_extract(
            &profile,
            syn_raw_doc(
                SYN_PERIOD,
                "100001",
                "SA",
                None,
                &[("6100", 500_000), ("1410", -500_000)],
                None,
            ),
        );
        let report_v0 = match_period(&profile, &[], &extract_v0).unwrap();
        let req_v0 = MirrorPeriodRequest {
            book: &book,
            company_code: SYN_CO,
            period: SYN_PERIOD,
            effective_date: SYN_DATE,
            unit: "USD",
            generation: 0,
            extract_document_oid: Digest32([0x10; 32]),
            entity: Some(SYN_CO),
            workpaper_fa_oids: &empty_oids,
            split_config: MirrorSplitConfig::default(),
        };
        let plan_g0 = plan_mirror_period(&req_v0, &extract_v0, &report_v0).expect("g0 mirror");
        let mut ledger = InProcessErpBook::new(book.clone(), "USD").expect("erp book");
        ledger.set_period_state(SYN_PERIOD, FaPeriodState::Open);
        let applied_g0 = ledger.apply_mirror_plan(&plan_g0).expect("apply g0");

        // Later extract adds Doc 100002 -> Open period enters Drift, reverses g0, replaces at g1.
        let mut extract_v1 = extract_v0.clone();
        extract_v1.extend(ingest_raw_extract(
            &profile,
            syn_raw_doc(
                SYN_PERIOD,
                "100002",
                "SA",
                None,
                &[("6100", 125_000), ("1410", -125_000)],
                None,
            ),
        ));
        let report_v1 = match_period(&profile, &[], &extract_v1).unwrap();
        let req_v1 = MirrorPeriodRequest {
            extract_document_oid: Digest32([0x11; 32]),
            ..req_v0
        };
        let action = plan_mirror_reextract(
            &req_v1,
            FaPeriodState::Open,
            &applied_g0,
            &extract_v1,
            &report_v1,
        )
        .expect("reextract open period");

        match &action {
            ReextractAction::ReverseAndReplace {
                status,
                previous_generation,
                next_generation,
                reversals,
                replacement,
            } => {
                assert!(matches!(status, MirrorPeriodStatus::Drift { .. }));
                assert_eq!(*previous_generation, 0);
                assert_eq!(*next_generation, 1);
                assert_eq!(reversals.len(), 1);
                assert_eq!(
                    reversals[0].0,
                    "fmine1:BK-SYN-USD-IFRS:mirror:SYN1:tb:2027-P03:g0"
                );
                assert_eq!(
                    reversals[0].1,
                    "fmine1:BK-SYN-USD-IFRS:mirror:SYN1:rev:2027-P03:g0"
                );
                assert_eq!(replacement.generation, 1);
                assert_eq!(
                    replacement.entries[0].idempotency_key,
                    "fmine1:BK-SYN-USD-IFRS:mirror:SYN1:tb:2027-P03:g1"
                );
            }
            other => panic!("expected ReverseAndReplace in open period, got {other:?}"),
        }

        let competing_req = MirrorPeriodRequest {
            generation: 1,
            ..req_v0
        };
        let competing = plan_mirror_period(&competing_req, &extract_v0, &report_v0)
            .expect("different entry at the replacement key");
        let mut conflicted = ledger.clone();
        conflicted.apply_mirror_plan(&competing).unwrap();
        let entries_before = conflicted.entries.clone();
        let fold_before = conflicted.fold_digest();
        let known_at_before = conflicted.known_at();
        assert_eq!(
            conflicted
                .apply_reextract(&applied_g0, &action)
                .unwrap_err()
                .code,
            "FMINE-REF-505"
        );
        assert_eq!(conflicted.known_at(), known_at_before);
        assert_eq!(conflicted.fold_digest(), fold_before);
        assert_eq!(conflicted.entries, entries_before);

        let applied_g1 = ledger
            .apply_reextract(&applied_g0, &action)
            .expect("apply open-period reversal + g1 replacement");
        assert_eq!(applied_g1.generation, 1);
        assert_eq!(applied_g1.unit, req_v1.unit);
        assert_eq!(applied_g1.entity.as_deref(), req_v1.entity);
        let tb = ledger.trial_balance(SYN_PERIOD).expect("tb");
        assert_eq!(tb.get("6100"), Some(&625_000));
        assert_eq!(tb.get("1410"), Some(&-625_000));
        let fold_before_retry = ledger.fold_digest();
        let known_at_before_retry = ledger.known_at();
        assert_eq!(
            ledger.apply_reextract(&applied_g0, &action).unwrap(),
            applied_g1
        );
        assert_eq!(ledger.fold_digest(), fold_before_retry);
        assert_eq!(ledger.known_at(), known_at_before_retry);
        let cert = ledger
            .certify_period_i1_i2_i3(
                SYN_PERIOD,
                &applied_g1.mirrored_tb,
                &report_v1,
                Digest32([0x11; 32]),
                true,
            )
            .expect("I1-I3 certify after open-period g+1 replacement");
        assert!(cert.i1_holds && cert.i2_closed && cert.i3_holds);
    }

    #[test]
    fn test_reextract_closed_period_posts_adjusting() {
        let book = syn_erp_book();
        let profile = syn_profile();
        let empty_oids = BTreeMap::new();
        let extract_v0 = ingest_raw_extract(
            &profile,
            syn_raw_doc(
                SYN_PERIOD,
                "100010",
                "SA",
                None,
                &[("6100", 800_000), ("1410", -800_000)],
                None,
            ),
        );
        let report_v0 = match_period(&profile, &[], &extract_v0).unwrap();
        let req = MirrorPeriodRequest {
            book: &book,
            company_code: SYN_CO,
            period: SYN_PERIOD,
            effective_date: SYN_DATE,
            unit: "USD",
            generation: 0,
            extract_document_oid: Digest32([0x20; 32]),
            entity: Some(SYN_CO),
            workpaper_fa_oids: &empty_oids,
            split_config: MirrorSplitConfig::default(),
        };
        let plan_g0 = plan_mirror_period(&req, &extract_v0, &report_v0).expect("g0 mirror");
        let mut ledger = InProcessErpBook::new(book.clone(), "USD").expect("erp book");
        ledger.set_period_state(SYN_PERIOD, FaPeriodState::Open);
        let applied_g0 = ledger.apply_mirror_plan(&plan_g0).expect("apply g0");

        // Close the FA period, then re-extract with a late ERP posting.
        ledger.set_period_state(SYN_PERIOD, FaPeriodState::Closed);
        let mut extract_v1 = extract_v0.clone();
        extract_v1.extend(ingest_raw_extract(
            &profile,
            syn_raw_doc(
                SYN_PERIOD,
                "100011",
                "SA",
                None,
                &[("7200", 95_000), ("2610", -95_000)],
                None,
            ),
        ));
        let report_v1 = match_period(&profile, &[], &extract_v1).unwrap();
        let req_v1 = MirrorPeriodRequest {
            extract_document_oid: Digest32([0x21; 32]),
            ..req
        };
        let invalid_requests = [
            MirrorPeriodRequest {
                extract_document_oid: Digest32::default(),
                ..req_v1
            },
            MirrorPeriodRequest {
                split_config: MirrorSplitConfig {
                    max_legs_per_entry: FA_MAX_ORDINARY_ENTRY_LEGS + 1,
                    ..req_v1.split_config
                },
                ..req_v1
            },
            MirrorPeriodRequest {
                split_config: MirrorSplitConfig {
                    max_evidence_refs: FA_MAX_EVIDENCE_REFS + 1,
                    ..req_v1.split_config
                },
                ..req_v1
            },
        ];
        let mut accepted = Vec::new();
        for (index, invalid) in invalid_requests.iter().enumerate() {
            assert_eq!(
                plan_mirror_period(invalid, &extract_v1, &report_v1)
                    .unwrap_err()
                    .code,
                "FMINE-REF-109"
            );
            for state in [FaPeriodState::Open, FaPeriodState::Closed] {
                for (lines, report) in [(&extract_v0, &report_v0), (&extract_v1, &report_v1)] {
                    match plan_mirror_reextract(invalid, state, &applied_g0, lines, report) {
                        Ok(_) => accepted.push((index, state, lines.len())),
                        Err(refusal) => assert_eq!(refusal.code, "FMINE-REF-109"),
                    }
                }
            }
        }
        assert!(
            accepted.is_empty(),
            "accepted invalid requests: {accepted:?}"
        );

        let action = plan_mirror_reextract(
            &req_v1,
            FaPeriodState::Closed,
            &applied_g0,
            &extract_v1,
            &report_v1,
        )
        .expect("reextract closed period");

        match &action {
            ReextractAction::PostAdjustingDelta {
                status,
                previous_generation,
                next_generation,
                delta_by_account,
                adjusting_entry,
                ..
            } => {
                assert!(matches!(status, MirrorPeriodStatus::Drift { .. }));
                assert_eq!(*previous_generation, 0);
                assert_eq!(*next_generation, 1);
                assert_eq!(adjusting_entry.class, MirrorEntryClass::Adjusting);
                assert_eq!(
                    adjusting_entry.idempotency_key,
                    "fmine1:BK-SYN-USD-IFRS:mirror:SYN1:adj:2027-P03:g1"
                );
                assert!(
                    adjusting_entry
                        .intent_json
                        .contains(r#""class":"Adjusting""#)
                );
                assert!(adjusting_entry.is_balanced());
                assert_eq!(adjusting_entry.evidence_oids, [req_v1.extract_document_oid]);
                assert_eq!(delta_by_account.get("7200"), Some(&95_000));
                assert_eq!(delta_by_account.get("2610"), Some(&-95_000));
            }
            other => panic!("expected PostAdjustingDelta in closed period, got {other:?}"),
        }

        let applied_g1 = ledger
            .apply_reextract(&applied_g0, &action)
            .expect("apply closed-period Adjusting delta");
        assert_eq!(applied_g1.unit, req_v1.unit);
        assert_eq!(applied_g1.entity.as_deref(), req_v1.entity);
        let tb = ledger.trial_balance(SYN_PERIOD).expect("tb");
        assert_eq!(tb.get("6100"), Some(&800_000));
        assert_eq!(tb.get("1410"), Some(&-800_000));
        assert_eq!(tb.get("7200"), Some(&95_000));
        assert_eq!(tb.get("2610"), Some(&-95_000));
        let cert = ledger
            .certify_period_i1_i2_i3(
                SYN_PERIOD,
                &applied_g1.mirrored_tb,
                &report_v1,
                Digest32([0x21; 32]),
                true,
            )
            .expect("I1-I3 certify after closed-period Adjusting entry");
        assert!(cert.i1_holds && cert.i2_closed && cert.i3_holds);
    }

    #[test]
    fn test_reextract_refuses_a_different_currency_or_entity() {
        let book = syn_erp_book();
        let profile = syn_profile();
        let oids = BTreeMap::new();
        let request = MirrorPeriodRequest {
            book: &book,
            company_code: SYN_CO,
            period: SYN_PERIOD,
            effective_date: SYN_DATE,
            unit: "USD",
            generation: 0,
            extract_document_oid: Digest32([0x30; 32]),
            entity: Some("synthetic_parent"),
            workpaper_fa_oids: &oids,
            split_config: MirrorSplitConfig::default(),
        };
        let extract = |minor| {
            ingest_raw_extract(
                &profile,
                syn_raw_doc(
                    SYN_PERIOD,
                    "100010",
                    "SA",
                    None,
                    &[("6100", minor), ("1410", -minor)],
                    None,
                ),
            )
        };
        let original = extract(80_000);
        let amended = extract(110_000);
        let mut wrongly_accepted = Vec::new();
        for previous_lines in [&[][..], original.as_slice()] {
            let report = match_period(&profile, &[], previous_lines).unwrap();
            let plan = plan_mirror_period(&request, previous_lines, &report).expect("plan");
            let previous = AppliedMirrorState::from_plan(&plan);
            assert_eq!(previous.unit, request.unit);
            assert_eq!(previous.entity.as_deref(), request.entity);
            for period_state in [FaPeriodState::Open, FaPeriodState::Closed] {
                assert!(matches!(
                    plan_mirror_reextract(
                        &request,
                        period_state,
                        &previous,
                        previous_lines,
                        &report
                    ),
                    Ok(ReextractAction::NoChange { .. })
                ));
                for new_lines in [previous_lines, amended.as_slice()] {
                    let report = match_period(&profile, &[], new_lines).unwrap();
                    for (unit, entity) in [
                        ("EUR", request.entity),
                        ("JPY", request.entity),
                        ("USD", Some("synthetic_subsidiary")),
                        ("USD", None),
                    ] {
                        let drift = MirrorPeriodRequest {
                            unit,
                            entity,
                            ..request
                        };
                        match plan_mirror_reextract(
                            &drift,
                            period_state,
                            &previous,
                            new_lines,
                            &report,
                        ) {
                            Err(refusal) => {
                                assert_eq!(refusal.code, RefusalCode::BasisMismatch105.as_str());
                            }
                            Ok(_) => wrongly_accepted.push((
                                previous_lines.len(),
                                period_state,
                                new_lines == previous_lines,
                                unit,
                                entity,
                            )),
                        }
                    }
                }
            }
        }
        assert!(wrongly_accepted.is_empty(), "{wrongly_accepted:?}");
    }

    /// Worked example (SYNTHETIC: BK-SYN-USD-IFRS, SYN1, 2027-P03) reproduced under BOTH rules:
    /// - Chosen rule: FA == ERP on every account, I2 holds on 1410, I3 refuses BridgePost.
    /// - Rejected rule (negative control): FA 1410 exceeds ERP by +412,000.00 and 2610 differs by 300.00.
    #[test]
    fn test_worked_example_rejected_rule_double_counts_412000() {
        let book = syn_erp_book();
        let (profile, workpapers, sap_lines, wp_oids) = worked_example_fixture();
        let report = match_period(&profile, &workpapers, &sap_lines).unwrap();

        // 1. Chosen rule (single channel = ERP mirror only).
        let req = MirrorPeriodRequest {
            book: &book,
            company_code: SYN_CO,
            period: SYN_PERIOD,
            effective_date: SYN_DATE,
            unit: "USD",
            generation: 0,
            extract_document_oid: Digest32([0xE0; 32]),
            entity: None,
            workpaper_fa_oids: &wp_oids,
            split_config: MirrorSplitConfig::default(),
        };
        let plan = plan_mirror_period(&req, &sap_lines, &report).expect("chosen-rule mirror plan");
        assert_eq!(plan.entries.len(), 1);
        // Only the matched W1 and the extract contribute citations.
        assert_eq!(
            plan.entries[0].evidence_oids,
            [Digest32([0xA1; 32]), req.extract_document_oid]
        );
        assert!(
            !plan.entries[0]
                .intent_json
                .contains("SYN_USER_PRIVATE_DROP_ME"),
            "personal SAP user fields must never reach mirror intent JSON"
        );

        let mut ledger = InProcessErpBook::new(book.clone(), "USD").expect("erp book");
        // Rule I3: BridgePost of W3 is refused without mutating trunk.
        let stray_bridge = TrunkPostIntent {
            book_id: book.book_id.clone(),
            period: SYN_PERIOD.to_string(),
            idempotency_key: workpapers[2].idempotency_key.clone(),
            intent_path: "-".to_string(),
            workpaper_digest: workpapers[2].workpaper_digest,
        };
        let bridge_err = ledger
            .attempt_bridge_post(&stray_bridge)
            .expect_err("I3 refuses BridgePost on ERP book");
        assert_eq!(bridge_err.code, "FMINE-REF-101");
        assert_eq!(bridge_err.exit_code, 3);
        assert_eq!(ledger.known_at(), 0);

        let _applied = ledger
            .apply_mirror_plan(&plan)
            .expect("apply chosen mirror");
        let chosen_tb = ledger.trial_balance(SYN_PERIOD).expect("chosen TB");
        assert_eq!(
            chosen_tb, plan.expected_tb,
            "chosen rule: FA_trunk must equal ERP_TB on every account"
        );
        assert_eq!(chosen_tb.get("1410"), Some(&-83_800_000));
        assert_eq!(chosen_tb.get("2610"), Some(&-8_400_000));
        assert_eq!(chosen_tb.get("5100"), Some(&-41_200_000));
        assert_eq!(chosen_tb.get("6100"), Some(&125_000_000));
        assert_eq!(chosen_tb.get("7200"), Some(&8_400_000));

        // I1 attests every account; ±1 minor unit refuses FA-REF-140 and leaves fold digest unchanged.
        let digest_before = ledger.fold_digest();
        let known_before = ledger.known_at();
        for (acct, &expected) in &plan.expected_tb {
            let plus_err = ledger
                .assert_balance(SYN_PERIOD, acct, expected + 1, Digest32([0xE0; 32]))
                .expect_err("+1 minor unit must refuse FA-REF-140");
            assert_eq!(plus_err.code, "FA-REF-140");
            assert_eq!(plus_err.exit_code, 3);
            let minus_err = ledger
                .assert_balance(SYN_PERIOD, acct, expected - 1, Digest32([0xE0; 32]))
                .expect_err("-1 minor unit must refuse FA-REF-140");
            assert_eq!(minus_err.code, "FA-REF-140");
            assert_eq!(minus_err.exit_code, 3);
        }
        assert_eq!(ledger.fold_digest(), digest_before);
        assert_eq!(ledger.known_at(), known_before);

        // Certify I1 + I2 identity (worked example has open exceptions W2 AmountDiffers and W3 Proposal,
        // so strict require_i2_closed=true must refuse with 2xx exit 3, while I1 + I2 decomposition holds).
        let strict_err = ledger
            .certify_period_i1_i2_i3(
                SYN_PERIOD,
                &plan.expected_tb,
                &report,
                Digest32([0xE0; 32]),
                true,
            )
            .expect_err("open W2/W3 exceptions must refuse closed-period certification");
        assert_eq!(strict_err.code, "FMINE-REF-207");
        assert_eq!(strict_err.exit_code, 3);

        let cert = ledger
            .certify_period_i1_i2_i3(
                SYN_PERIOD,
                &plan.expected_tb,
                &report,
                Digest32([0xE0; 32]),
                false,
            )
            .expect("I1 + I2 accounting identity + I3 hold");
        assert!(cert.i1_holds && cert.i2_accounting_identity_holds && cert.i3_holds);

        // 2. Rejected rule (negative control): mirror drops tokened lines AND bridge posts W1/W2/W3.
        let rejected_tb = simulate_rejected_rule_tb(&workpapers, &sap_lines);
        let erp_1410 = *plan.expected_tb.get("1410").unwrap();
        let rej_1410 = *rejected_tb.get("1410").unwrap();
        assert_eq!(
            rej_1410 - erp_1410,
            41_200_000,
            "rejected rule must double-count Doc 100063 + W3 so FA 1410 exceeds ERP by +412,000.00"
        );
        let erp_2610 = *plan.expected_tb.get("2610").unwrap();
        let rej_2610 = *rejected_tb.get("2610").unwrap();
        assert_eq!(
            rej_2610 - erp_2610,
            -30_000,
            "rejected rule must cause FA 2610 to differ from ERP by 300.00 (-30,000 minor units)"
        );
    }

    /// Parent mutation 4: mutating the mirror to drop tokened ERP lines MUST break I1 and be caught
    /// immediately by `assert_balance` (`FA-REF-140`) and period certification (`FMINE-REF-207`).
    #[test]
    fn test_mirror_drop_tokened_lines_mutation_is_caught() {
        let book = syn_erp_book();
        let (profile, workpapers, sap_lines, wp_oids) = worked_example_fixture();
        let report = match_period(&profile, &workpapers, &sap_lines).unwrap();
        let full_docs =
            group_and_validate_erp_documents(&book, SYN_CO, SYN_PERIOD, &sap_lines).expect("docs");
        let full_erp_tb = compute_erp_trial_balance(&full_docs).expect("full ERP TB");

        // Mutation 4: strip tokened lines before feeding the mirror.
        let mutated_lines: Vec<SapLine> = sap_lines
            .iter()
            .filter(|l| l.token.as_deref().map(str::trim).is_none_or(str::is_empty))
            .cloned()
            .collect();
        let req = MirrorPeriodRequest {
            book: &book,
            company_code: SYN_CO,
            period: SYN_PERIOD,
            effective_date: SYN_DATE,
            unit: "USD",
            generation: 0,
            extract_document_oid: Digest32([0xE4; 32]),
            entity: None,
            workpaper_fa_oids: &wp_oids,
            split_config: MirrorSplitConfig::default(),
        };
        let stale = plan_mirror_period(&req, &mutated_lines, &report)
            .expect_err("full extract report cannot certify a subset");
        assert_eq!(stale.code, "FMINE-REF-505");
        let mutated_report = match_period(&profile, &workpapers, &mutated_lines).unwrap();
        let mutated_plan = plan_mirror_period(&req, &mutated_lines, &mutated_report)
            .expect("mutated subset balances");
        let mut ledger = InProcessErpBook::new(book, "USD").expect("erp book");
        ledger
            .apply_mirror_plan(&mutated_plan)
            .expect("apply mutated subset");

        // Catch 1: assert_balance on 1410 against true ERP_TB refuses FA-REF-140 (off by 1,250,000.00).
        let err_1410 = ledger
            .assert_balance(
                SYN_PERIOD,
                "1410",
                *full_erp_tb.get("1410").unwrap(),
                Digest32([0xE4; 32]),
            )
            .expect_err("dropping tokened lines must fail I1 on 1410");
        assert_eq!(err_1410.code, "FA-REF-140");
        assert_eq!(err_1410.exit_code, 3);
        assert_eq!(err_1410.diff_minor, -125_000_000);

        // Catch 2: period certification refuses with 2xx exit 3 (never plugs).
        let cert_err = ledger
            .certify_period_i1_i2_i3(
                SYN_PERIOD,
                &full_erp_tb,
                &mutated_report,
                Digest32([0xE4; 32]),
                false,
            )
            .expect_err("dropping tokened lines must refuse period certification");
        assert_eq!(cert_err.code, "FMINE-REF-207");
        assert_eq!(cert_err.exit_code, 3);
    }

    #[test]
    fn test_planners_bind_workpaper_matches_to_the_exact_extract() {
        let book = syn_erp_book();
        let (profile, workpapers, lines, oids) = worked_example_fixture();
        let req = MirrorPeriodRequest {
            book: &book,
            company_code: SYN_CO,
            period: SYN_PERIOD,
            effective_date: SYN_DATE,
            unit: "USD",
            generation: 0,
            extract_document_oid: Digest32([0xA0; 32]),
            entity: Some(SYN_CO),
            workpaper_fa_oids: &oids,
            split_config: MirrorSplitConfig::default(),
        };
        let report = match_period(&profile, &workpapers, &lines).unwrap();
        let original = plan_mirror_period(&req, &lines, &report).unwrap();
        // FACT (b1e535ef). This exact fixture produced the pinned v2 digest before row binding.
        assert_eq!(
            original.extract_digest.to_hex(),
            "dad9e8fed2cf82222ca14b001379aa0c6284c5b288bbffef1dcedc6f86e2064c"
        );
        let applied = AppliedMirrorState::from_plan(&original);
        let reversed: Vec<_> = lines.iter().rev().cloned().collect();
        let reversed_report = match_period(&profile, &workpapers, &reversed).unwrap();
        assert_eq!(
            plan_mirror_period(&req, &reversed, &report).unwrap(),
            original
        );
        assert_eq!(
            plan_mirror_period(&req, &lines, &reversed_report).unwrap(),
            original
        );

        let mut changed = lines.clone();
        changed[0].doc_type.push('X');
        let renewed = match_period(&profile, &workpapers, &changed).unwrap();
        let renewed_plan = plan_mirror_period(&req, &changed, &renewed).unwrap();
        assert_eq!(renewed_plan.expected_tb, original.expected_tb);
        assert_ne!(renewed_plan.extract_digest, original.extract_digest);
        for generation in [0, u32::MAX] {
            let refresh_req = MirrorPeriodRequest { generation, ..req };
            let initial = plan_mirror_period(&refresh_req, &lines, &report).unwrap();
            let mut ledger = InProcessErpBook::new(book.clone(), "USD").unwrap();
            let previous = ledger.apply_mirror_plan(&initial).unwrap();
            ledger.set_period_state(SYN_PERIOD, FaPeriodState::Closed);
            let fold_before = ledger.fold_digest();
            let known_at_before = ledger.known_at();

            let action = plan_mirror_reextract(
                &refresh_req,
                FaPeriodState::Closed,
                &previous,
                &changed,
                &renewed,
            )
            .unwrap();
            assert_eq!(
                action,
                ReextractAction::NoChange {
                    status: MirrorPeriodStatus::Drift {
                        previous_generation: generation,
                        previous_digest: previous.extract_digest,
                        new_digest: renewed_plan.extract_digest,
                    },
                    generation,
                    extract_digest: renewed_plan.extract_digest,
                }
            );
            let observed = ledger.apply_reextract(&previous, &action).unwrap();
            assert_eq!(observed.extract_digest, renewed_plan.extract_digest);
            assert_eq!(observed.generation, generation);
            assert_eq!(observed.active_entry_keys, previous.active_entry_keys);
            assert_eq!(observed.mirrored_tb, previous.mirrored_tb);

            let retry = plan_mirror_reextract(
                &refresh_req,
                FaPeriodState::Closed,
                &observed,
                &changed,
                &renewed,
            )
            .unwrap();
            assert!(matches!(
                retry,
                ReextractAction::NoChange {
                    status: MirrorPeriodStatus::Applied { .. },
                    ..
                }
            ));
            assert_eq!(ledger.apply_reextract(&observed, &retry).unwrap(), observed);
            assert_eq!(ledger.fold_digest(), fold_before);
            assert_eq!(ledger.known_at(), known_at_before);
        }

        let wrongly_admitted: Vec<_> = [
            (
                "original",
                plan_mirror_period(&req, &changed, &report).map(|_| ()),
            ),
            (
                "open",
                plan_mirror_reextract(&req, FaPeriodState::Open, &applied, &changed, &report)
                    .map(|_| ()),
            ),
            (
                "closed",
                plan_mirror_reextract(&req, FaPeriodState::Closed, &applied, &changed, &report)
                    .map(|_| ()),
            ),
            (
                "unchanged",
                plan_mirror_reextract(&req, FaPeriodState::Closed, &applied, &lines, &renewed)
                    .map(|_| ()),
            ),
        ]
        .into_iter()
        .filter_map(|(case, result)| match result {
            Ok(()) => Some(case),
            Err(refusal) => {
                assert_eq!(refusal.code, "FMINE-REF-505", "{case}");
                None
            }
        })
        .collect();
        assert!(
            wrongly_admitted.is_empty(),
            "accepted: {wrongly_admitted:?}"
        );
    }

    #[test]
    fn test_mirror_requires_exact_retained_evidence_for_both_match_kinds() {
        let book = syn_erp_book();
        let profile = syn_profile();
        let wp = syn_workpaper(
            &mut TokenRegistry::new(),
            SYN_PERIOD,
            "review",
            0xA1,
            vec![
                PostingLeg::debit("6100", 100),
                PostingLeg::credit("1410", 100),
            ],
        );
        let workpaper_oid = Digest32([0xB1; 32]);
        let oids = BTreeMap::from([(wp.workpaper_digest, workpaper_oid)]);
        let req = MirrorPeriodRequest {
            book: &book,
            company_code: SYN_CO,
            period: SYN_PERIOD,
            effective_date: SYN_DATE,
            unit: "USD",
            generation: 0,
            extract_document_oid: Digest32([0xB0; 32]),
            entity: None,
            workpaper_fa_oids: &oids,
            split_config: MirrorSplitConfig::default(),
        };
        let empty_report = match_period(&profile, &[], &[]).unwrap();
        let empty = plan_mirror_period(&req, &[], &empty_report).unwrap();
        let previous = AppliedMirrorState::from_plan(&empty);
        let expected_oids = [req.extract_document_oid, workpaper_oid];

        for matched_state in [MatchState::Matched, MatchState::MatchedByAttestation] {
            let tokened = matched_state == MatchState::Matched;
            let rows = ingest_raw_extract(
                &profile,
                syn_raw_doc(
                    SYN_PERIOD,
                    "100045",
                    FM_DOC_TYPE,
                    tokened.then_some(wp.token.as_str()),
                    &[("6100", 100), ("1410", -100)],
                    None,
                ),
            );
            let confirmations: Vec<_> = (!tokened)
                .then(|| ManualMatchAttestation {
                    book_id: wp.book_id.clone(),
                    period: wp.period.clone(),
                    doc_ref: "100045".into(),
                    token: wp.token.clone(),
                    workpaper_digest: wp.workpaper_digest,
                    attestor_role: "role:synthetic-controller".into(),
                    attested_at_epoch_ns: 1_800_000_000_000_000_000,
                })
                .into_iter()
                .collect();
            let report = match_period_with_attestations(
                &profile,
                std::slice::from_ref(&wp),
                &rows,
                &confirmations,
            )
            .unwrap();
            assert_eq!(report.items[0].state, matched_state);
            assert_eq!(report.items[0].workpaper_digest, Some(wp.workpaper_digest));
            let initial = plan_mirror_period(&req, &rows, &report).unwrap();
            assert_eq!(initial.entries[0].evidence_oids, expected_oids);
            assert_eq!(
                initial.expected_tb,
                BTreeMap::from([("1410".into(), -100), ("6100".into(), 100)])
            );
            let reextract = |request: &MirrorPeriodRequest<'_>, state| {
                plan_mirror_reextract(request, state, &previous, &rows, &report)
            };

            let ReextractAction::ReverseAndReplace { replacement, .. } =
                reextract(&req, FaPeriodState::Open).unwrap()
            else {
                panic!("expected an open-period replacement");
            };
            assert_eq!(replacement.entries[0].evidence_oids, expected_oids);
            let ReextractAction::PostAdjustingDelta {
                adjusting_entry, ..
            } = reextract(&req, FaPeriodState::Closed).unwrap()
            else {
                panic!("expected a closed-period adjustment");
            };
            assert_eq!(adjusting_entry.evidence_oids, expected_oids);

            for missing in [
                BTreeMap::new(),
                BTreeMap::from([(wp.workpaper_digest, Digest32::default())]),
                BTreeMap::from([([0xEE; 32], workpaper_oid)]),
            ] {
                let invalid = MirrorPeriodRequest {
                    workpaper_fa_oids: &missing,
                    ..req
                };
                assert_eq!(
                    plan_mirror_period(&invalid, &rows, &report)
                        .unwrap_err()
                        .code,
                    "FMINE-REF-506"
                );
                for state in [FaPeriodState::Open, FaPeriodState::Closed] {
                    assert_eq!(
                        reextract(&invalid, state).unwrap_err().code,
                        "FMINE-REF-506"
                    );
                }
            }
        }
    }

    /// 1,000-seed Philox interleaving property test (`bd-l7mc.3`):
    /// randomly interleaves prepare/review Workpapers, controller SAP posts (exact, stripped token,
    /// edited amount, split/duplicate, partial, wrong doc type, foreign token), reversals,
    /// ERP-native postings, stray `BridgePost` attempts, extracts, mirror applies, and open/closed
    /// re-extractions. Asserts I1, I2, I3, single counting of every ERP line, zero personal data
    /// leakage, and `FA-REF-140` on `±1` minor units after EVERY mirror apply.
    #[test]
    fn test_interleavings_preserve_i1_i3_1000_seeds() {
        let accounts = [
            "1000", "1410", "2610", "5100", "6100", "6200", "7200", "7300",
        ];
        let book = syn_erp_book();
        let profile = syn_profile();

        for seed in 0..1_000u64 {
            let mut rng = PhiloxStream::new(RngKey {
                seed_root: seed.wrapping_add(0x4D49_5252_4F52),
                partition: 13,
                domain: 3,
                var_group: 1,
                realization: seed as u32,
                brick: 0,
            });

            let mut ledger = InProcessErpBook::new(book.clone(), "USD").expect("erp book");
            ledger.set_period_state(SYN_PERIOD, FaPeriodState::Open);
            let mut token_reg = TokenRegistry::new();
            let mut workpapers: Vec<ReviewedWorkpaper> = Vec::new();
            let mut wp_oids: BTreeMap<[u8; 32], Digest32> = BTreeMap::new();
            let mut raw_extract: Vec<RawSapExtractRow> = Vec::new();
            type PostedDocRecord = (String, Vec<(&'static str, i128)>, Option<String>);
            let mut posted_doc_refs: Vec<PostedDocRecord> = Vec::new();
            let mut applied_state: Option<AppliedMirrorState> = None;
            let mut next_doc_id: u32 = 100_000;
            let mut next_wp_id: u32 = 0;
            let mut mirror_applies: usize = 0;

            // Vary split cap across seeds (4, 6, or 4096) to exercise whole-document splitting too.
            let max_legs = match rng.next_u64() % 3 {
                0 => 4,
                1 => 6,
                _ => FA_MAX_ORDINARY_ENTRY_LEGS,
            };
            let step_count = 16 + (rng.next_u64() % 12) as usize;

            for step_idx in 0..step_count {
                let action = if step_idx == step_count - 1 {
                    // Always end with an extract + mirror apply check.
                    6
                } else {
                    rng.next_u64() % 7
                };

                match action {
                    0 => {
                        // Prepare + review a balanced Workpaper (2 distinct accounts).
                        let dr_idx = (rng.next_u64() as usize) % accounts.len();
                        let cr_idx =
                            (dr_idx + 1 + (rng.next_u64() as usize) % (accounts.len() - 1))
                                % accounts.len();
                        let amount = 10_000 + i128::from((rng.next_u64() % 500_000) as u32);
                        let mut digest = [0u8; 32];
                        digest[0..8].copy_from_slice(&seed.to_le_bytes());
                        digest[8..12].copy_from_slice(&next_wp_id.to_le_bytes());
                        let key = format!(
                            "fmine1:{SYN_BOOK_ID}:wp{next_wp_id}:{SYN_SITE}:{SYN_PERIOD}:g0"
                        );
                        let token = issue_token(SYN_BOOK_ID, &key, digest, &mut token_reg)
                            .expect("unique token");
                        let wp = ReviewedWorkpaper {
                            book_id: SYN_BOOK_ID.to_string(),
                            period: SYN_PERIOD.to_string(),
                            idempotency_key: key,
                            workpaper_digest: digest,
                            token,
                            legs: vec![
                                PostingLeg::debit(accounts[dr_idx], amount),
                                PostingLeg::credit(accounts[cr_idx], amount),
                            ],
                        };
                        let mut oid_bytes = digest;
                        oid_bytes[31] ^= 0x5A;
                        wp_oids.insert(digest, Digest32(oid_bytes));
                        workpapers.push(wp);
                        next_wp_id += 1;
                    }
                    1 => {
                        // Controller SAP post of an existing Workpaper under various realistic behaviors.
                        if let Some(wp) = workpapers
                            .get((rng.next_u64() as usize) % workpapers.len().max(1))
                            .cloned()
                        {
                            let dr_acct = accounts
                                .iter()
                                .copied()
                                .find(|a| *a == wp.legs[0].account)
                                .unwrap();
                            let cr_acct = accounts
                                .iter()
                                .copied()
                                .find(|a| *a == wp.legs[1].account)
                                .unwrap();
                            let amt = wp.legs[0].signed_minor;
                            let variant = rng.next_u64() % 6;
                            next_doc_id += 1;
                            let doc_ref = format!("D{next_doc_id}");
                            match variant {
                                0 => {
                                    // Exact match with token.
                                    let legs = vec![(dr_acct, amt), (cr_acct, -amt)];
                                    raw_extract.extend(syn_raw_doc(
                                        SYN_PERIOD,
                                        &doc_ref,
                                        FM_DOC_TYPE,
                                        Some(wp.token.as_str()),
                                        &legs,
                                        None,
                                    ));
                                    posted_doc_refs.push((
                                        doc_ref,
                                        legs,
                                        Some(wp.token.as_str().to_string()),
                                    ));
                                }
                                1 => {
                                    // Stripped token -> DocTypeWithoutToken + Proposal.
                                    let legs = vec![(dr_acct, amt), (cr_acct, -amt)];
                                    raw_extract.extend(syn_raw_doc(
                                        SYN_PERIOD,
                                        &doc_ref,
                                        FM_DOC_TYPE,
                                        Some(""),
                                        &legs,
                                        None,
                                    ));
                                    posted_doc_refs.push((doc_ref, legs, None));
                                }
                                2 => {
                                    // Edited amount -> AmountDiffers.
                                    let edited = (amt - 500).max(1);
                                    let legs = vec![(dr_acct, edited), (cr_acct, -edited)];
                                    raw_extract.extend(syn_raw_doc(
                                        SYN_PERIOD,
                                        &doc_ref,
                                        FM_DOC_TYPE,
                                        Some(wp.token.as_str()),
                                        &legs,
                                        None,
                                    ));
                                    posted_doc_refs.push((
                                        doc_ref,
                                        legs,
                                        Some(wp.token.as_str().to_string()),
                                    ));
                                }
                                3 => {
                                    // Split into two balanced docs with same token -> Duplicate.
                                    let half = amt / 2;
                                    let rest = amt - half;
                                    let legs1 = vec![(dr_acct, half), (cr_acct, -half)];
                                    raw_extract.extend(syn_raw_doc(
                                        SYN_PERIOD,
                                        &doc_ref,
                                        FM_DOC_TYPE,
                                        Some(wp.token.as_str()),
                                        &legs1,
                                        None,
                                    ));
                                    posted_doc_refs.push((
                                        doc_ref,
                                        legs1,
                                        Some(wp.token.as_str().to_string()),
                                    ));
                                    if rest > 0 {
                                        next_doc_id += 1;
                                        let doc_ref2 = format!("D{next_doc_id}");
                                        let legs2 = vec![(dr_acct, rest), (cr_acct, -rest)];
                                        raw_extract.extend(syn_raw_doc(
                                            SYN_PERIOD,
                                            &doc_ref2,
                                            FM_DOC_TYPE,
                                            Some(wp.token.as_str()),
                                            &legs2,
                                            None,
                                        ));
                                        posted_doc_refs.push((
                                            doc_ref2,
                                            legs2,
                                            Some(wp.token.as_str().to_string()),
                                        ));
                                    }
                                }
                                4 => {
                                    // Wrong doc type with token -> TokenWithoutDocType.
                                    let legs = vec![(dr_acct, amt), (cr_acct, -amt)];
                                    raw_extract.extend(syn_raw_doc(
                                        SYN_PERIOD,
                                        &doc_ref,
                                        "SA",
                                        Some(wp.token.as_str()),
                                        &legs,
                                        None,
                                    ));
                                    posted_doc_refs.push((
                                        doc_ref,
                                        legs,
                                        Some(wp.token.as_str().to_string()),
                                    ));
                                }
                                _ => {
                                    // Foreign token on balanced doc -> ForeignToken.
                                    let legs = vec![(dr_acct, amt), (cr_acct, -amt)];
                                    raw_extract.extend(syn_raw_doc(
                                        SYN_PERIOD,
                                        &doc_ref,
                                        FM_DOC_TYPE,
                                        Some("FMAAAAAAAAAA"),
                                        &legs,
                                        None,
                                    ));
                                    posted_doc_refs.push((
                                        doc_ref,
                                        legs,
                                        Some("FMAAAAAAAAAA".to_string()),
                                    ));
                                }
                            }
                        }
                    }
                    2 => {
                        // Reverse a previously posted ERP document through reversed_doc_ref.
                        if !posted_doc_refs.is_empty() {
                            let idx = (rng.next_u64() as usize) % posted_doc_refs.len();
                            let (orig_ref, orig_legs, orig_tok) = posted_doc_refs.remove(idx);
                            let rev_legs: Vec<(&'static str, i128)> =
                                orig_legs.iter().map(|(a, v)| (*a, -*v)).collect();
                            next_doc_id += 1;
                            let rev_ref = format!("R{next_doc_id}");
                            raw_extract.extend(syn_raw_doc(
                                SYN_PERIOD,
                                &rev_ref,
                                "AB",
                                orig_tok.as_deref(),
                                &rev_legs,
                                Some(&orig_ref),
                            ));
                        }
                    }
                    3 => {
                        // ERP-native balanced posting (non-FM doc type, no token).
                        let dr_idx = (rng.next_u64() as usize) % accounts.len();
                        let cr_idx =
                            (dr_idx + 1 + (rng.next_u64() as usize) % (accounts.len() - 1))
                                % accounts.len();
                        let amt = 5_000 + i128::from((rng.next_u64() % 250_000) as u32);
                        next_doc_id += 1;
                        let doc_ref = format!("N{next_doc_id}");
                        let legs = vec![(accounts[dr_idx], amt), (accounts[cr_idx], -amt)];
                        raw_extract
                            .extend(syn_raw_doc(SYN_PERIOD, &doc_ref, "SA", None, &legs, None));
                        posted_doc_refs.push((doc_ref, legs, None));
                    }
                    4 => {
                        // Adversarial I3 probe: attempt BridgePost on the ERP-mode book.
                        let stray = TrunkPostIntent {
                            book_id: book.book_id.clone(),
                            period: SYN_PERIOD.to_string(),
                            idempotency_key: format!(
                                "fmine1:{SYN_BOOK_ID}:stray:{SYN_SITE}:{SYN_PERIOD}:g{step_idx}"
                            ),
                            intent_path: "-".to_string(),
                            workpaper_digest: [0xBB; 32],
                        };
                        let before_digest = ledger.fold_digest();
                        let before_known = ledger.known_at();
                        let err = ledger
                            .attempt_bridge_post(&stray)
                            .expect_err("I3 must refuse every BridgePost on ERP book");
                        assert_eq!(err.code, "FMINE-REF-101");
                        assert_eq!(err.exit_code, 3);
                        assert_eq!(ledger.fold_digest(), before_digest);
                        assert_eq!(ledger.known_at(), before_known);
                    }
                    5 => {
                        // Optionally close period after at least one mirror apply to exercise Adjusting drift.
                        if applied_state.is_some()
                            && ledger.period_state(SYN_PERIOD) == FaPeriodState::Open
                            && rng.next_u64().is_multiple_of(3)
                        {
                            ledger.set_period_state(SYN_PERIOD, FaPeriodState::Closed);
                        }
                    }
                    _ => {
                        // Extract + Match + Mirror apply (or Re-extract).
                        let sanitized = ingest_raw_extract(&profile, raw_extract.clone());
                        let match_report = match_period(&profile, &workpapers, &sanitized).unwrap();
                        let mut ext_oid = [0u8; 32];
                        ext_oid[0..8].copy_from_slice(&seed.to_le_bytes());
                        ext_oid[8..16].copy_from_slice(&(mirror_applies as u64 + 1).to_le_bytes());
                        let req = MirrorPeriodRequest {
                            book: &book,
                            company_code: SYN_CO,
                            period: SYN_PERIOD,
                            effective_date: SYN_DATE,
                            unit: "USD",
                            generation: 0,
                            extract_document_oid: Digest32(ext_oid),
                            entity: None,
                            workpaper_fa_oids: &wp_oids,
                            split_config: MirrorSplitConfig {
                                max_legs_per_entry: max_legs,
                                max_evidence_refs: FA_MAX_EVIDENCE_REFS,
                            },
                        };

                        let new_state = if let Some(ref prev) = applied_state {
                            let state = ledger.period_state(SYN_PERIOD);
                            // In Closed mode, delta_by_account can touch up to all 8 accounts.
                            let effective_req = if state == FaPeriodState::Closed {
                                MirrorPeriodRequest {
                                    split_config: MirrorSplitConfig::default(),
                                    ..req
                                }
                            } else {
                                req
                            };
                            let re_action = plan_mirror_reextract(
                                &effective_req,
                                state,
                                prev,
                                &sanitized,
                                &match_report,
                            )
                            .expect("reextract plan");
                            ledger
                                .apply_reextract(prev, &re_action)
                                .expect("apply reextract")
                        } else {
                            let plan = plan_mirror_period(&req, &sanitized, &match_report)
                                .expect("mirror plan");
                            ledger.apply_mirror_plan(&plan).expect("apply mirror")
                        };

                        // Independent oracle: sum every single sanitized ERP line directly.
                        let mut direct_erp_tb: BTreeMap<String, i128> = BTreeMap::new();
                        for l in &sanitized {
                            *direct_erp_tb.entry(l.account.clone()).or_insert(0) += l.signed_minor;
                        }
                        direct_erp_tb.retain(|_, v| *v != 0);

                        // Assert I1, I2, I3 and single-counting after EVERY mirror apply.
                        let trunk_tb = ledger.trial_balance(SYN_PERIOD).expect("trunk tb");
                        assert_eq!(
                            trunk_tb, direct_erp_tb,
                            "seed {seed} apply {mirror_applies}: I1 violated or ERP line double-counted"
                        );
                        assert_eq!(new_state.mirrored_tb, direct_erp_tb);
                        assert!(
                            match_report.i2_accounting_identity_holds,
                            "seed {seed} apply {mirror_applies}: I2 accounting identity failed"
                        );
                        assert_eq!(
                            ledger.bridge_post_count(),
                            0,
                            "seed {seed} apply {mirror_applies}: I3 violated"
                        );

                        let cert = ledger
                            .certify_period_i1_i2_i3(
                                SYN_PERIOD,
                                &direct_erp_tb,
                                &match_report,
                                Digest32(ext_oid),
                                false,
                            )
                            .expect("I1+I2+I3 certification must succeed");
                        assert!(
                            cert.i1_holds && cert.i2_accounting_identity_holds && cert.i3_holds
                        );

                        // Also spot-check ±1 minor-unit FA-REF-140 invariance on first non-zero account.
                        if let Some((acct, &bal)) = direct_erp_tb.iter().next() {
                            let d_before = ledger.fold_digest();
                            let k_before = ledger.known_at();
                            assert!(
                                ledger
                                    .assert_balance(SYN_PERIOD, acct, bal + 1, Digest32(ext_oid))
                                    .is_err()
                            );
                            assert!(
                                ledger
                                    .assert_balance(SYN_PERIOD, acct, bal - 1, Digest32(ext_oid))
                                    .is_err()
                            );
                            assert_eq!(ledger.fold_digest(), d_before);
                            assert_eq!(ledger.known_at(), k_before);
                        }

                        applied_state = Some(new_state);
                        mirror_applies += 1;
                    }
                }
            }
            assert!(mirror_applies >= 1);
        }
    }

    #[test]
    fn test_golive_period_balances_plan_and_money_only_guard() {
        let book = syn_erp_book();
        let mut account_map = BTreeMap::new();
        account_map.insert("SAP-1410".to_string(), "1410".to_string());
        account_map.insert("SAP-6100".to_string(), "6100".to_string());
        let spec = GoLiveMigrationSpec {
            book,
            run_key: "golive-syn1-2027".to_string(),
            source_document_oid: Digest32([0x77; 32]),
            default_unit: "USD".to_string(),
            opening_entries: vec!["OPEN-2027-001".to_string()],
            account_map,
            column_map: GoLiveCsvColumnMap {
                journal_id: "BELNR".to_string(),
                date: "BUDAT".to_string(),
                account: "HKONT".to_string(),
                debit: "WRBTR_DR".to_string(),
                credit: "WRBTR_CR".to_string(),
                currency: Some("WAERS".to_string()),
                description: Some("SGTXT".to_string()),
            },
        };
        let plan = plan_golive_period_balances_import(&spec).expect("go-live migration plan");
        assert!(plan.requires_two_human_approvals);
        assert!(plan.locked_historical_only);
        assert!(plan.intent_json.contains(r#""mode":"PeriodBalances""#));
        assert!(plan.intent_json.contains(r#""format":"csv""#));
        assert!(plan.intent_json.contains("BELNR"));

        // Metal units must be refused by mirror_currency_scale (money-only mirror).
        let metal_err = mirror_currency_scale("XAU_OZ").expect_err("metal unit refused");
        assert_eq!(metal_err.code, "FMINE-REF-107");
        assert_eq!(metal_err.exit_code, 3);
    }

    #[cfg(unix)]
    #[test]
    fn test_subprocess_assert_balance_dimension_tb_and_exit9_no_blind_retry() {
        use std::os::unix::fs::PermissionsExt as _;

        struct DirGuard(std::path::PathBuf);
        impl Drop for DirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let dir = std::env::temp_dir().join(format!(
            "fmine-mirror-wire-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let _guard = DirGuard(dir.clone());
        let book_dir = dir.join("book");
        std::fs::create_dir_all(&book_dir).unwrap();
        let fake_fa = dir.join("fake_fa.sh");

        let script = r#"#!/bin/sh
case "$2" in
  assert-balance)
    if [ "$8" = "1500.00 USD" ]; then
      printf '{"v":1,"event":"attestation_recorded","coordinate":{"known_at":12},"data":{"vid":"att001"}}\n'
      exit 0
    else
      printf '{"v":1,"event":"error","coordinate":{"known_at":12},"data":{"exit":3,"refusal":{"code":"FA-REF-140"}}}\n'
      exit 3
    fi
    ;;
  tb)
    printf '{"v":1,"event":"trial_balance","certificate":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","coordinate":{"known_at":12},"data":{"rows":[{"code":"1410","net":"-1500.00 USD"},{"code":"6100","net":"1500.00 USD"}]}}\n'
    exit 0
    ;;
  post)
    exit 9
    ;;
esac
exit 2
"#;
        std::fs::write(&fake_fa, script).unwrap();
        std::fs::set_permissions(&fake_fa, std::fs::Permissions::from_mode(0o700)).unwrap();

        let cx = Cx::ambient_root()
            .open::<NodeRegion>()
            .open::<FinanceBridgeRegion>();

        let exact = run_fa_assert_balance(
            &cx,
            &fake_fa,
            &book_dir,
            &AssertBalanceRequest {
                account: "6100",
                period: "FY2027-P03",
                signed_minor: 150_000,
                unit: "USD",
                entity: None,
                evidence_oid: None,
            },
            true,
            Duration::from_secs(5),
        )
        .expect("exact assert-balance");
        assert!(matches!(
            exact,
            AssertBalanceOutcome::Recorded { known_at: 12, .. }
        ));

        let pm1 = run_fa_assert_balance(
            &cx,
            &fake_fa,
            &book_dir,
            &AssertBalanceRequest {
                account: "6100",
                period: "FY2027-P03",
                signed_minor: 150_001,
                unit: "USD",
                entity: None,
                evidence_oid: None,
            },
            true,
            Duration::from_secs(5),
        )
        .expect("±1 returns RefusedFaRef140");
        assert!(matches!(
            pm1,
            AssertBalanceOutcome::RefusedFaRef140 {
                exit_code: 3,
                known_at: Some(12),
                ..
            }
        ));

        let dim_tb = run_fa_dimension_tb(
            &cx,
            &fake_fa,
            &book_dir,
            &DimensionTbRequest {
                period: "FY2027-P03",
                dimension_key: "cost_center",
                dimension_value: "CC-MILL",
                unit: "USD",
                certify: true,
            },
            true,
            Duration::from_secs(5),
        )
        .expect("dimension tb");
        assert_eq!(dim_tb.known_at, 12);
        assert_eq!(dim_tb.net_by_account.get("1410"), Some(&-150_000));
        assert_eq!(dim_tb.net_by_account.get("6100"), Some(&150_000));

        // Exit 9 on mirror post MUST return UnconfirmedReconcileByKey (never blindly retry).
        let book = syn_erp_book();
        let profile = syn_profile();
        let lines = ingest_raw_extract(
            &profile,
            syn_raw_doc(
                SYN_PERIOD,
                "D9",
                "SA",
                None,
                &[("6100", 150_000), ("1410", -150_000)],
                None,
            ),
        );
        let report = match_period(&profile, &[], &lines).unwrap();
        let empty_oids = BTreeMap::new();
        let plan = plan_mirror_period(
            &MirrorPeriodRequest {
                book: &book,
                company_code: SYN_CO,
                period: SYN_PERIOD,
                effective_date: SYN_DATE,
                unit: "USD",
                generation: 0,
                extract_document_oid: Digest32([0x99; 32]),
                entity: None,
                workpaper_fa_oids: &empty_oids,
                split_config: MirrorSplitConfig::default(),
            },
            &lines,
            &report,
        )
        .expect("plan");
        let post_out = run_fa_mirror_post(
            &cx,
            &fake_fa,
            &book_dir,
            &book,
            &plan.entries[0],
            true,
            Duration::from_secs(5),
        )
        .expect("exit 9 returns UnconfirmedReconcileByKey");
        assert!(matches!(
            post_out,
            MirrorPostOutcome::UnconfirmedReconcileByKey {
                exit_code: Some(9),
                ..
            }
        ));

        // FA 41363acb idempotent replay emits event="recorded" with NO `already_recorded` field;
        // verify run_fa_mirror_post sets already_recorded=true cleanly.
        let fake_fa_replay = dir.join("fake_fa_replay.sh");
        let replay_script = r#"#!/bin/sh
cat >/dev/null
printf '{"v":1,"event":"recorded","coordinate":{"known_at":13},"data":{"vid":"0102030405060708090a0b0c0d0e0f10","recorded_at":13}}\n'
exit 0
"#;
        std::fs::write(&fake_fa_replay, replay_script).unwrap();
        std::fs::set_permissions(&fake_fa_replay, std::fs::Permissions::from_mode(0o700)).unwrap();
        let replay_out = run_fa_mirror_post(
            &cx,
            &fake_fa_replay,
            &book_dir,
            &book,
            &plan.entries[0],
            true,
            Duration::from_secs(5),
        )
        .expect("idempotent recorded replay");
        assert!(matches!(
            replay_out,
            MirrorPostOutcome::Posted {
                already_recorded: true,
                known_at: 13,
                ..
            }
        ));
    }

    // -------------------------------------------------------------------------
    // Live FA conformance tests (`#[ignore]`): run in BD-213's FA conformance job
    // via `scripts/e2e/fa_sap_mirror.sh` with `FMINE_FA_BIN_DIR` pointing at the
    // pinned `franken_accounting` (`git:41363acb`) `fa` and `fad` binaries.
    // -------------------------------------------------------------------------

    struct LiveTempDir(std::path::PathBuf);
    impl LiveTempDir {
        fn new(tag: &str) -> Self {
            let root = std::fs::canonicalize(std::env::temp_dir()).expect("canonical temp dir");
            let dir = root.join(format!(
                "fmine_sap_mirror_{tag}_{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir(&dir).expect("create isolated live temp dir");
            Self(dir)
        }
    }
    impl Drop for LiveTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct LiveFadGuard {
        child: Option<std::process::Child>,
        fad_bin: std::path::PathBuf,
        book_dir: std::path::PathBuf,
    }
    impl LiveFadGuard {
        fn start(fad_bin: &Path, book_dir: &Path, files_root: &Path) -> Self {
            let child = std::process::Command::new(fad_bin)
                .args(["serve", "--book"])
                .arg(book_dir)
                .arg("--files-root")
                .arg(files_root)
                .arg("--json")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("spawn fad serve");
            let expected_pid = i64::from(child.id());
            let mut guard = Self {
                child: Some(child),
                fad_bin: fad_bin.to_path_buf(),
                book_dir: book_dir.to_path_buf(),
            };
            let sock = book_dir.join("fad.sock");
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline {
                if let Some(c) = guard.child.as_mut()
                    && let Ok(Some(st)) = c.try_wait()
                {
                    panic!("fad exited prematurely with status {st}");
                }
                if sock.exists()
                    && let Ok(out) = std::process::Command::new(fad_bin)
                        .args(["status", "--book"])
                        .arg(book_dir)
                        .arg("--json")
                        .output()
                    && out.status.code() == Some(0)
                    && let Ok(env) = parse_single_fa_v1_envelope(&out.stdout)
                    && let Some(data) = env.get("data")
                    && data.get("serving").and_then(Json::as_bool) == Some(true)
                    && data.get("pid").and_then(Json::i64) == Some(expected_pid)
                {
                    return guard;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("timed out waiting for fad on {}", sock.display());
        }
    }
    impl Drop for LiveFadGuard {
        fn drop(&mut self) {
            let _ = std::process::Command::new(&self.fad_bin)
                .args(["stop", "--book"])
                .arg(&self.book_dir)
                .arg("--json")
                .output();
            if let Some(mut c) = self.child.take() {
                let deadline = Instant::now() + Duration::from_secs(2);
                while Instant::now() < deadline {
                    if matches!(c.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    fn resolve_live_fa_bins() -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::var("FMINE_FA_BIN_DIR")
            .map(std::path::PathBuf::from)
            .expect(
                "FMINE_FA_BIN_DIR must point at pinned franken_accounting binaries (git:41363acb)",
            );
        let fa = std::fs::canonicalize(dir.join("fa")).expect("resolve fa binary");
        let fad = std::fs::canonicalize(dir.join("fad")).expect("resolve fad binary");
        (fa, fad)
    }

    fn live_fa_cmd(fa_bin: &Path, book_dir: &Path, args: &[&str]) -> (i64, Vec<u8>, u64) {
        let started = Instant::now();
        let out = std::process::Command::new(fa_bin)
            .arg("--json")
            .args(args)
            .arg("--book")
            .arg(book_dir)
            .output()
            .expect("invoke fa");
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let code = i64::from(out.status.code().expect("fa exit code"));
        (code, out.stdout, elapsed_ms)
    }

    fn setup_live_erp_book(fa_bin: &Path, root: &Path, book_dir: &Path) -> (Digest32, String) {
        let (code, _, _) = live_fa_cmd(
            fa_bin,
            book_dir,
            &[
                "book",
                "create",
                "--name",
                "Synthetic ERP Mirror Mine Co",
                "--base-unit",
                "USD",
                "--time-zone",
                "UTC",
            ],
        );
        assert_eq!(code, 0, "fa book create");

        let chart_path = root.join("chart.json");
        std::fs::write(
            &chart_path,
            r#"{"accounts":[
                {"code":"1000","name":"Cash","type":"Asset","leaf":true,"unit":"USD"},
                {"code":"1410","name":"Ore Stockpile","type":"Asset","leaf":true,"unit":"USD"},
                {"code":"2610","name":"ARO Liability","type":"Liability","leaf":true,"unit":"USD"},
                {"code":"5100","name":"Production Revenue","type":"Revenue","leaf":true,"unit":"USD"},
                {"code":"6100","name":"NRV Expense","type":"Expense","leaf":true,"unit":"USD"},
                {"code":"7200","name":"ARO Accretion","type":"Expense","leaf":true,"unit":"USD"}
            ]}"#,
        )
        .expect("write chart.json");
        let (code, _, _) = live_fa_cmd(
            fa_bin,
            book_dir,
            &["chart", "import", chart_path.to_str().unwrap()],
        );
        assert_eq!(code, 0, "fa chart import");

        let (code, _, _) = live_fa_cmd(
            fa_bin,
            book_dir,
            &["period", "create", "--fiscal-year", "2027"],
        );
        assert_eq!(code, 0, "fa period create 2027");
        for p in ["FY2027-P01", "FY2027-P02", "FY2027-P03"] {
            let (code, _, _) = live_fa_cmd(fa_bin, book_dir, &["period", "open", p]);
            assert_eq!(code, 0, "fa period open {p}");
        }

        // Retain and independently review a synthetic ERP extract Document.
        let doc_path = root.join("synthetic_erp_extract.txt");
        std::fs::write(
            &doc_path,
            "SYNTHETIC ERP TB EXTRACT FOR BK-SYN-USD-IFRS SYN1 (NO REAL COMPANY DATA)\n",
        )
        .expect("write synthetic extract");
        retain_live_document(fa_bin, book_dir, &doc_path, "Invoice")
    }

    fn retain_live_document(
        fa_bin: &Path,
        book_dir: &Path,
        doc_path: &Path,
        kind: &str,
    ) -> (Digest32, String) {
        let (code, out, _) = live_fa_cmd(
            fa_bin,
            book_dir,
            &[
                "document",
                "add",
                doc_path.to_str().unwrap(),
                "--kind",
                kind,
                "--mime",
                "text/plain",
                "--as",
                "role_uploader",
            ],
        );
        assert_eq!(code, 0, "fa document add");
        let env = parse_single_fa_v1_envelope(&out).expect("document add envelope");
        let oid_hex = env
            .get("data")
            .and_then(|d| d.get("oid"))
            .and_then(Json::as_str)
            .expect("document oid")
            .to_string();
        let (code, _, _) = live_fa_cmd(
            fa_bin,
            book_dir,
            &[
                "document",
                "attest",
                "review",
                &oid_hex,
                "--as",
                "role_reviewer",
            ],
        );
        assert_eq!(code, 0, "fa document attest review");

        let oid_bytes: Vec<u8> = (0..32)
            .map(|i| u8::from_str_radix(&oid_hex[i * 2..i * 2 + 2], 16).unwrap())
            .collect();
        let oid = Digest32(oid_bytes.try_into().unwrap());
        (oid, oid_hex)
    }

    fn retain_live_workpaper(
        fa_bin: &Path,
        book_dir: &Path,
        root: &Path,
        registry: &mut TokenRegistry,
        period: &str,
        step: &str,
        legs: Vec<PostingLeg>,
    ) -> (ReviewedWorkpaper, Digest32) {
        let key = format!("fmine1:{SYN_BOOK_ID}:{step}:{SYN_SITE}:{period}:g0");
        let mut text = format!("SYNTHETIC WORKPAPER {key}\n");
        for leg in &legs {
            writeln!(text, "{} {}", leg.account, leg.signed_minor).unwrap();
        }
        let workpaper_digest = blake3_hash(text.as_bytes()).0;
        let token = issue_token(SYN_BOOK_ID, &key, workpaper_digest, registry).unwrap();
        let path = root.join(format!("workpaper-{period}-{step}.txt"));
        std::fs::write(&path, text).unwrap();
        let (oid, _) = retain_live_document(fa_bin, book_dir, &path, "Workpaper");
        (
            ReviewedWorkpaper {
                book_id: SYN_BOOK_ID.into(),
                period: period.into(),
                idempotency_key: key,
                workpaper_digest,
                token,
                legs,
            },
            oid,
        )
    }

    /// Proposed `FA-ACC-14` (`bd-l7mc.3`): `fa assert-balance` records `RegisterEquals` on exact
    /// amounts and refuses both `+1` and `-1` minor units with `FA-REF-140` (exit 3), writing
    /// nothing (leaving `known_at` and the read-only TB fold digest unchanged).
    #[test]
    #[ignore = "requires pinned franken_accounting binaries via FMINE_FA_BIN_DIR (BD-213 conformance job)"]
    fn test_fa_acc_14_assert_balance_exact_and_pm1() {
        let (fa_bin, fad_bin) = resolve_live_fa_bins();
        let tmp = LiveTempDir::new("fa_acc_14");
        let book_dir = tmp.0.join("book");
        let (extract_oid, extract_oid_hex) = setup_live_erp_book(&fa_bin, &tmp.0, &book_dir);
        let _fad = LiveFadGuard::start(&fad_bin, &book_dir, &tmp.0);

        let cx = Cx::ambient_root()
            .open::<NodeRegion>()
            .open::<FinanceBridgeRegion>();
        let book = syn_erp_book();
        let profile = syn_profile();
        let sap_lines = ingest_raw_extract(
            &profile,
            syn_raw_doc(
                "FY2027-P03",
                "ACC14-01",
                "SA",
                None,
                &[("6100", 150_000), ("1410", -150_000)],
                None,
            ),
        );
        let report = match_period(&profile, &[], &sap_lines).unwrap();
        let empty_oids = BTreeMap::new();
        let plan = plan_mirror_period(
            &MirrorPeriodRequest {
                book: &book,
                company_code: SYN_CO,
                period: "FY2027-P03",
                effective_date: "2027-03-31",
                unit: "USD",
                generation: 0,
                extract_document_oid: extract_oid,
                entity: None,
                workpaper_fa_oids: &empty_oids,
                split_config: MirrorSplitConfig::default(),
            },
            &sap_lines,
            &report,
        )
        .expect("mirror plan");
        let post = run_fa_mirror_post(
            &cx,
            &fa_bin,
            &book_dir,
            &book,
            &plan.entries[0],
            true,
            Duration::from_secs(30),
        )
        .expect("mirror post");
        assert!(matches!(post, MirrorPostOutcome::Posted { .. }));

        // Exact debit (+1500.00 USD) and credit (-1500.00 USD) must record RegisterEquals.
        for (acct, expected) in [("6100", 150_000_i128), ("1410", -150_000_i128)] {
            let outcome = run_fa_assert_balance(
                &cx,
                &fa_bin,
                &book_dir,
                &AssertBalanceRequest {
                    account: acct,
                    period: "FY2027-P03",
                    signed_minor: expected,
                    unit: "USD",
                    entity: None,
                    evidence_oid: Some(&extract_oid_hex),
                },
                true,
                Duration::from_secs(30),
            )
            .expect("exact assert-balance");
            assert!(matches!(outcome, AssertBalanceOutcome::Recorded { .. }));
        }

        // Snapshot read-only TB fold before ±1 minor-unit perturbations.
        let (code_before, tb_before, _) = live_fa_cmd(
            &fa_bin,
            &book_dir,
            &["tb", "--period", "FY2027-P03", "--via", "fad"],
        );
        assert_eq!(code_before, 0);
        let digest_before = blake3_hash(&tb_before);

        for (acct, perturbed) in [
            ("6100", 150_001_i128),
            ("6100", 149_999_i128),
            ("1410", -150_001_i128),
            ("1410", -149_999_i128),
        ] {
            let outcome = run_fa_assert_balance(
                &cx,
                &fa_bin,
                &book_dir,
                &AssertBalanceRequest {
                    account: acct,
                    period: "FY2027-P03",
                    signed_minor: perturbed,
                    unit: "USD",
                    entity: None,
                    evidence_oid: Some(&extract_oid_hex),
                },
                true,
                Duration::from_secs(30),
            )
            .expect("±1 returns RefusedFaRef140");
            assert!(matches!(
                outcome,
                AssertBalanceOutcome::RefusedFaRef140 { exit_code: 3, .. }
            ));
        }

        let (code_after, tb_after, _) = live_fa_cmd(
            &fa_bin,
            &book_dir,
            &["tb", "--period", "FY2027-P03", "--via", "fad"],
        );
        assert_eq!(code_after, 0);
        assert_eq!(
            blake3_hash(&tb_after),
            digest_before,
            "FA-REF-140 must write nothing and leave the fold digest unchanged"
        );
        assert_eq!(tb_before, tb_after);
    }

    /// Three-period live E2E test driven by `scripts/e2e/fa_sap_mirror.sh` (`bd-l7mc.3`).
    /// Runs synthetic periods `FY2027-P01`, `FY2027-P02`, and `FY2027-P03` (the worked example)
    /// through live `fad` and `fa --json`, emitting per-step NDJSON and final summary line.
    #[test]
    #[ignore = "requires pinned franken_accounting binaries via FMINE_FA_BIN_DIR (scripts/e2e/fa_sap_mirror.sh)"]
    fn test_e2e_fa_sap_mirror_three_periods() {
        let (fa_bin, fad_bin) = resolve_live_fa_bins();
        let tmp = LiveTempDir::new("e2e_three_periods");
        let book_dir = tmp.0.join("book");
        let (extract_oid, extract_oid_hex) = setup_live_erp_book(&fa_bin, &tmp.0, &book_dir);

        let cx = Cx::ambient_root()
            .open::<NodeRegion>()
            .open::<FinanceBridgeRegion>();
        let book = syn_erp_book();
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        let mut ndjson_lines: Vec<String> = Vec::new();
        let mut cumulative_tb: BTreeMap<String, i128> = BTreeMap::new();
        let mut i1_cells_attested: usize = 0;

        // Build three synthetic periods (P01 normal, P02 multi-doc, P03 worked example).
        let (wp_p1, oid_p1) = retain_live_workpaper(
            &fa_bin,
            &book_dir,
            &tmp.0,
            &mut reg,
            "FY2027-P01",
            "nrv",
            vec![
                PostingLeg::debit("6100", 50_000_000),
                PostingLeg::credit("1410", 50_000_000),
            ],
        );
        let p1_lines = ingest_raw_extract(
            &profile,
            [
                syn_raw_doc(
                    "FY2027-P01",
                    "100001",
                    FM_DOC_TYPE,
                    Some(wp_p1.token.as_str()),
                    &[("6100", 50_000_000), ("1410", -50_000_000)],
                    None,
                ),
                syn_raw_doc(
                    "FY2027-P01",
                    "100002",
                    "SA",
                    None,
                    &[("1000", 200_000_000), ("5100", -200_000_000)],
                    None,
                ),
            ]
            .concat(),
        );

        let (wp_p2, oid_p2) = retain_live_workpaper(
            &fa_bin,
            &book_dir,
            &tmp.0,
            &mut reg,
            "FY2027-P02",
            "aro",
            vec![
                PostingLeg::debit("7200", 8_000_000),
                PostingLeg::credit("2610", 8_000_000),
            ],
        );
        let p2_lines = ingest_raw_extract(
            &profile,
            [
                syn_raw_doc(
                    "FY2027-P02",
                    "100021",
                    FM_DOC_TYPE,
                    Some(wp_p2.token.as_str()),
                    &[("7200", 8_000_000), ("2610", -8_000_000)],
                    None,
                ),
                syn_raw_doc(
                    "FY2027-P02",
                    "100022",
                    "SA",
                    None,
                    &[("1410", 30_000_000), ("1000", -30_000_000)],
                    None,
                ),
            ]
            .concat(),
        );

        // Period 3: exact worked example (W1 Matched, W2 AmountDiffers -300.00, W3 DocTypeWithoutToken).
        let (w1, oid_w1) = retain_live_workpaper(
            &fa_bin,
            &book_dir,
            &tmp.0,
            &mut reg,
            "FY2027-P03",
            "nrv",
            vec![
                PostingLeg::debit("6100", 125_000_000),
                PostingLeg::credit("1410", 125_000_000),
            ],
        );
        let (w2, oid_w2) = retain_live_workpaper(
            &fa_bin,
            &book_dir,
            &tmp.0,
            &mut reg,
            "FY2027-P03",
            "aro",
            vec![
                PostingLeg::debit("7200", 8_430_000),
                PostingLeg::credit("2610", 8_430_000),
            ],
        );
        let (w3, oid_w3) = retain_live_workpaper(
            &fa_bin,
            &book_dir,
            &tmp.0,
            &mut reg,
            "FY2027-P03",
            "survey",
            vec![
                PostingLeg::debit("1410", 41_200_000),
                PostingLeg::credit("5100", 41_200_000),
            ],
        );
        let p3_lines = ingest_raw_extract(
            &profile,
            [
                syn_raw_doc(
                    "FY2027-P03",
                    "100045",
                    FM_DOC_TYPE,
                    Some(w1.token.as_str()),
                    &[("6100", 125_000_000), ("1410", -125_000_000)],
                    None,
                ),
                syn_raw_doc(
                    "FY2027-P03",
                    "100051",
                    FM_DOC_TYPE,
                    Some(w2.token.as_str()),
                    &[("7200", 8_400_000), ("2610", -8_400_000)],
                    None,
                ),
                syn_raw_doc(
                    "FY2027-P03",
                    "100063",
                    FM_DOC_TYPE,
                    Some(""),
                    &[("1410", 41_200_000), ("5100", -41_200_000)],
                    None,
                ),
            ]
            .concat(),
        );

        let workpaper_oids = BTreeMap::from([
            (wp_p1.workpaper_digest, oid_p1),
            (wp_p2.workpaper_digest, oid_p2),
            (w1.workpaper_digest, oid_w1),
            (w2.workpaper_digest, oid_w2),
            (w3.workpaper_digest, oid_w3),
        ]);
        let _fad = LiveFadGuard::start(&fad_bin, &book_dir, &tmp.0);
        let periods = [
            ("FY2027-P01", "2027-01-31", vec![wp_p1], p1_lines),
            ("FY2027-P02", "2027-02-28", vec![wp_p2], p2_lines),
            ("FY2027-P03", "2027-03-31", vec![w1, w2, w3], p3_lines),
        ];
        let distinct_accounts: BTreeSet<&str> = periods
            .iter()
            .flat_map(|(_, _, _, lines)| lines.iter().map(|line| line.account.as_str()))
            .collect();
        let final_period = periods.last().unwrap().0;
        let mut final_inventory_activity = None;

        for (period, eff_date, wps, lines) in &periods {
            // I3: verify BridgePost refuses locally before any FA call.
            let stray = TrunkPostIntent {
                book_id: book.book_id.clone(),
                period: (*period).to_string(),
                idempotency_key: wps[0].idempotency_key.clone(),
                intent_path: "-".to_string(),
                workpaper_digest: wps[0].workpaper_digest,
            };
            let i3_err = plan_trunk_post(&book, TrunkChannel::BridgePost, &stray)
                .expect_err("I3 must refuse BridgePost without calling FA");
            assert_eq!(i3_err.exit_code, 3);
            ndjson_lines.push(
                MirrorStepLog {
                    step: "i3_trunk_guard".to_string(),
                    book: book.book_id.clone(),
                    period: (*period).to_string(),
                    token: Some(wps[0].token.as_str().to_string()),
                    state: "RefusedBridgePost".to_string(),
                    fa_exit: i64::from(i3_err.exit_code),
                    fa_refusal: Some(i3_err.code.to_string()),
                    elapsed_ms: 0,
                    digest: blake3_hash(stray.idempotency_key.as_bytes()).to_hex(),
                }
                .to_ndjson_line(),
            );

            let mut replayed_workpapers = wps.clone();
            replayed_workpapers.extend(wps.iter().cloned());
            let report = match_period(&profile, &replayed_workpapers, lines).unwrap();
            assert_eq!(report.workpaper_count, wps.len());
            assert!(report.i2_accounting_identity_holds);
            for item in &report.items {
                ndjson_lines.push(
                    MirrorStepLog {
                        step: "erp_match".to_string(),
                        book: book.book_id.clone(),
                        period: (*period).to_string(),
                        token: item.token.clone(),
                        state: item.state.as_str().to_string(),
                        fa_exit: 0,
                        fa_refusal: None,
                        elapsed_ms: 0,
                        digest: blake3_hash(
                            format!(
                                "{}:{}:{:?}:{}",
                                item.period,
                                item.state.as_str(),
                                item.doc_refs,
                                item.residual_minor
                            )
                            .as_bytes(),
                        )
                        .to_hex(),
                    }
                    .to_ndjson_line(),
                );
            }
            let plan = plan_mirror_period(
                &MirrorPeriodRequest {
                    book: &book,
                    company_code: SYN_CO,
                    period,
                    effective_date: eff_date,
                    unit: "USD",
                    generation: 0,
                    extract_document_oid: extract_oid,
                    entity: None,
                    workpaper_fa_oids: &workpaper_oids,
                    split_config: MirrorSplitConfig::default(),
                },
                lines,
                &report,
            )
            .expect("mirror period plan");

            for entry in &plan.entries {
                let outcome = run_fa_mirror_post(
                    &cx,
                    &fa_bin,
                    &book_dir,
                    &book,
                    entry,
                    true,
                    Duration::from_secs(30),
                )
                .expect("post mirror entry via fad");
                let MirrorPostOutcome::Posted {
                    entry_vid,
                    elapsed_ms,
                    response_digest,
                    ..
                } = outcome
                else {
                    panic!("expected MirrorPostOutcome::Posted");
                };
                let (code, readback, _) = live_fa_cmd(
                    &fa_bin,
                    &book_dir,
                    &["explain", "entry", &entry_vid, "--via", "fad"],
                );
                assert_eq!(code, 0, "committed mirror entry readback");
                let explained = parse_single_fa_v1_envelope(&readback).unwrap();
                assert_eq!(
                    explained.get("event").and_then(Json::as_str),
                    Some("entry_explained")
                );
                let mut cited: Vec<_> = explained
                    .get("data")
                    .and_then(|data| data.get("evidence"))
                    .and_then(Json::as_array)
                    .unwrap()
                    .iter()
                    .map(|evidence| evidence.get("document_oid").and_then(Json::as_str).unwrap())
                    .collect();
                cited.sort_unstable();
                let mut expected = [extract_oid, workpaper_oids[&wps[0].workpaper_digest]];
                expected.sort_unstable();
                assert_eq!(cited, expected.map(|oid| oid.to_hex()));
                ndjson_lines.push(
                    MirrorStepLog {
                        step: "mirror_post".to_string(),
                        book: book.book_id.clone(),
                        period: (*period).to_string(),
                        token: None,
                        state: "Posted".to_string(),
                        fa_exit: 0,
                        fa_refusal: None,
                        elapsed_ms,
                        digest: response_digest.to_hex(),
                    }
                    .to_ndjson_line(),
                );
            }

            // FACT (FA 41363acb, fa-registers/src/entity.rs). RegisterEquals folds only
            // this period; the final stock trial balance is checked separately.
            for (acct, &delta) in &plan.expected_tb {
                *cumulative_tb.entry(acct.clone()).or_insert(0) += delta;
            }

            for &acct in &distinct_accounts {
                let expected_activity = plan.expected_tb.get(acct).copied().unwrap_or(0);
                let outcome = run_fa_assert_balance(
                    &cx,
                    &fa_bin,
                    &book_dir,
                    &AssertBalanceRequest {
                        account: acct,
                        period,
                        signed_minor: expected_activity,
                        unit: "USD",
                        entity: None,
                        evidence_oid: Some(&extract_oid_hex),
                    },
                    true,
                    Duration::from_secs(30),
                )
                .expect("I1 assert-balance");
                let AssertBalanceOutcome::Recorded {
                    elapsed_ms,
                    response_digest,
                    ..
                } = outcome
                else {
                    panic!("expected RegisterEquals for {period} account {acct}");
                };
                i1_cells_attested += 1;
                ndjson_lines.push(
                    MirrorStepLog {
                        step: format!("assert_balance_{acct}"),
                        book: book.book_id.clone(),
                        period: (*period).to_string(),
                        token: None,
                        state: "RegisterEquals".to_string(),
                        fa_exit: 0,
                        fa_refusal: None,
                        elapsed_ms,
                        digest: response_digest.to_hex(),
                    }
                    .to_ndjson_line(),
                );
            }
            if *period == "FY2027-P02" {
                assert_eq!(plan.expected_tb["1000"], -30_000_000);
                assert_eq!(cumulative_tb["1000"], 170_000_000);
                let wrong_basis = run_fa_assert_balance(
                    &cx,
                    &fa_bin,
                    &book_dir,
                    &AssertBalanceRequest {
                        account: "1000",
                        period,
                        signed_minor: cumulative_tb["1000"],
                        unit: "USD",
                        entity: None,
                        evidence_oid: Some(&extract_oid_hex),
                    },
                    true,
                    Duration::from_secs(30),
                )
                .expect("cumulative stock is the wrong basis for a period-cell assertion");
                assert!(matches!(
                    wrong_basis,
                    AssertBalanceOutcome::RefusedFaRef140 { exit_code: 3, .. }
                ));
            }
            if *period == final_period {
                final_inventory_activity = plan.expected_tb.get("1410").copied();
            }
        }
        assert_eq!(i1_cells_attested, periods.len() * distinct_accounts.len());

        // Verify FA-REF-140 on ±1 minor unit at final period with unchanged fold digest.
        let (code_before, tb_before, _) = live_fa_cmd(
            &fa_bin,
            &book_dir,
            &["tb", "--period", "FY2027-P03", "--via", "fad"],
        );
        assert_eq!(code_before, 0);
        let fold_before = blake3_hash(&tb_before);

        let activity_1410 = final_inventory_activity.expect("1410 activity in the final period");
        let mut pm1_ok = true;
        for (label, perturbed) in [
            ("pm1_plus", activity_1410 + 1),
            ("pm1_minus", activity_1410 - 1),
        ] {
            let outcome = run_fa_assert_balance(
                &cx,
                &fa_bin,
                &book_dir,
                &AssertBalanceRequest {
                    account: "1410",
                    period: "FY2027-P03",
                    signed_minor: perturbed,
                    unit: "USD",
                    entity: None,
                    evidence_oid: Some(&extract_oid_hex),
                },
                true,
                Duration::from_secs(30),
            )
            .expect("±1 assert-balance");
            match outcome {
                AssertBalanceOutcome::RefusedFaRef140 {
                    exit_code,
                    elapsed_ms,
                    response_digest,
                    ..
                } => {
                    ndjson_lines.push(
                        MirrorStepLog {
                            step: label.to_string(),
                            book: book.book_id.clone(),
                            period: "FY2027-P03".to_string(),
                            token: None,
                            state: "Refused".to_string(),
                            fa_exit: exit_code,
                            fa_refusal: Some("FA-REF-140".to_string()),
                            elapsed_ms,
                            digest: response_digest.to_hex(),
                        }
                        .to_ndjson_line(),
                    );
                }
                AssertBalanceOutcome::Recorded { .. } => pm1_ok = false,
            }
        }
        let (code_after, tb_after, _) = live_fa_cmd(
            &fa_bin,
            &book_dir,
            &["tb", "--period", "FY2027-P03", "--via", "fad"],
        );
        assert_eq!(code_after, 0);
        assert_eq!(blake3_hash(&tb_after), fold_before);
        assert!(pm1_ok);

        // Measure double counts directly from live FA's own TB fold against expected cumulative ERP TB.
        let live_tb = parse_dimension_tb_reply(code_after, &tb_after, "USD", false, 0)
            .expect("parse live FA final trial balance");
        let mut expected_nonzero = cumulative_tb.clone();
        expected_nonzero.retain(|_, v| *v != 0);
        let all_final_accts: BTreeSet<&String> = live_tb
            .net_by_account
            .keys()
            .chain(expected_nonzero.keys())
            .collect();
        let mut double_counts = 0usize;
        for acct in all_final_accts {
            if live_tb.net_by_account.get(acct).copied().unwrap_or(0)
                != expected_nonzero.get(acct).copied().unwrap_or(0)
            {
                double_counts += 1;
            }
        }
        assert_eq!(
            double_counts, 0,
            "live FA final trial balance must match cumulative ERP TB on every account with zero double counts"
        );

        let summary = MirrorSummaryLog {
            periods: 3,
            accounts: distinct_accounts.len(),
            i1_cells_attested,
            double_counts,
            fa_ref_140_on_pm1: pm1_ok,
        }
        .to_ndjson_line();
        ndjson_lines.push(summary);

        if let Ok(log_path) = std::env::var("FMINE_E2E_LOG_PATH") {
            let content = format!("{}\n", ndjson_lines.join("\n"));
            std::fs::write(&log_path, content).expect("write FMINE_E2E_LOG_PATH");
        }
        for line in &ndjson_lines {
            println!("{line}");
        }
    }

    #[test]
    fn test_fresh_eyes_regressions_dates_reversals_envelopes_escaping_and_digest() {
        // 1. Gregorian calendar date validation rejects impossible dates and accepts leap day.
        assert!(validate_iso_date("2027-02-28").is_ok());
        assert!(validate_iso_date("2028-02-29").is_ok());
        assert!(validate_iso_date("2027-02-29").is_err());
        assert!(validate_iso_date("2027-02-30").is_err());
        assert!(validate_iso_date("2027-04-31").is_err());
        assert!(validate_iso_date("0000-01-01").is_err());

        // 2. Reverse key collision guard refuses overwriting existing entries or self-reversal.
        let book = syn_erp_book();
        let profile = syn_profile();
        let empty_oids = BTreeMap::new();
        let lines = ingest_raw_extract(
            &profile,
            syn_raw_doc(
                SYN_PERIOD,
                "D1",
                "SA",
                None,
                &[("6100", 10_000), ("1410", -10_000)],
                None,
            ),
        );
        let report = match_period(&profile, &[], &lines).unwrap();
        let plan = plan_mirror_period(
            &MirrorPeriodRequest {
                book: &book,
                company_code: SYN_CO,
                period: SYN_PERIOD,
                effective_date: SYN_DATE,
                unit: "USD",
                generation: 0,
                extract_document_oid: Digest32([0x41; 32]),
                entity: None,
                workpaper_fa_oids: &empty_oids,
                split_config: MirrorSplitConfig::default(),
            },
            &lines,
            &report,
        )
        .expect("plan");
        let mut ledger = InProcessErpBook::new(book.clone(), "USD").expect("erp book");
        ledger.apply_mirror_plan(&plan).expect("apply g0");
        let orig_key = plan.entries[0].idempotency_key.clone();
        let self_rev = ledger
            .reverse_mirror_entry(&orig_key, &orig_key)
            .expect_err("self reversal key must be refused");
        assert_eq!(self_rev.code, "FMINE-REF-505");
        assert_eq!(
            ledger.trial_balance(SYN_PERIOD).unwrap().get("6100"),
            Some(&10_000),
            "refused reversal must leave trunk unchanged"
        );

        // 3. Single-line envelope enforcement, RegisterEquals claim verification, and data.exit agreement.
        assert!(
            parse_single_fa_v1_envelope(
                b"{\"v\":1,\"event\":\"posted\",\"data\":{}}\n{\"v\":1,\"event\":\"error\",\"data\":{}}\n"
            )
            .is_err()
        );
        assert!(
            parse_assert_balance_reply(
                0,
                br#"{"v":1,"event":"attestation_recorded","coordinate":{"known_at":5},"data":{"claim":"Reviewed","holds":true}}"#,
                1
            )
            .is_err()
        );
        assert!(
            parse_assert_balance_reply(
                0,
                br#"{"v":1,"event":"attestation_recorded","coordinate":{"known_at":5},"data":{"claim":"RegisterEquals","holds":false}}"#,
                1
            )
            .is_err()
        );
        assert!(
            parse_assert_balance_reply(
                3,
                br#"{"v":1,"event":"error","coordinate":{"known_at":5},"data":{"exit":7,"refusal":{"code":"FA-REF-140"}}}"#,
                1
            )
            .is_err()
        );

        // 4. Control-character JSON escaping produces valid parseable JSON.
        let escaped = json_escape("a\x00b\x08c\x1fd");
        assert_eq!(escaped, "a\\u0000b\\u0008c\\u001fd");

        // 5. Length-prefixed extract digest separates fields containing '|'.
        let row_a = SapLine {
            book_id: SYN_BOOK_ID.into(),
            company_code: SYN_CO.into(),
            period: SYN_PERIOD.into(),
            doc_ref: "A|B".into(),
            doc_type: "C".into(),
            token: None,
            account: "6100".into(),
            signed_minor: 100,
            reversed_doc_ref: None,
        };
        let row_b = SapLine {
            doc_ref: "A".into(),
            doc_type: "B|C".into(),
            ..row_a.clone()
        };
        assert_ne!(
            compute_extract_digest(SYN_BOOK_ID, SYN_CO, SYN_PERIOD, &[row_a]),
            compute_extract_digest(SYN_BOOK_ID, SYN_CO, SYN_PERIOD, &[row_b])
        );

        // 6. CLI flag-injection rejection and route-specific authority arguments.
        let request = AssertBalanceRequest {
            account: "6100",
            period: "FY2027-P03",
            signed_minor: 0,
            unit: "USD",
            entity: None,
            evidence_oid: None,
        };
        let book_dir = Path::new("/tmp/book");
        let invalid = AssertBalanceRequest {
            account: "--book",
            ..request
        };
        assert!(build_assert_balance_args(book_dir, &invalid, true).is_err());
        let daemon_args = build_assert_balance_args(book_dir, &request, true).unwrap();
        assert!(daemon_args.ends_with(&["--via", "fad"].map(OsString::from)));
        assert!(!daemon_args.iter().any(|arg| arg == "--grant"));
        let direct_args = build_assert_balance_args(book_dir, &request, false).unwrap();
        assert!(
            direct_args
                .windows(2)
                .any(|pair| pair == ["--grant", "reconcile"].map(OsString::from))
        );
        assert!(!direct_args.iter().any(|arg| arg == "--via"));
        assert!(
            build_dimension_tb_args(
                Path::new("/tmp/book"),
                &DimensionTbRequest {
                    period: "FY2027-P03",
                    dimension_key: "cost=center",
                    dimension_value: "CC1",
                    unit: "USD",
                    certify: true,
                },
                true,
            )
            .is_err()
        );
    }
}
