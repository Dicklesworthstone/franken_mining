//! Runnable CLI runner for `fmine-reserves` (Phase A Hallmark: `BD-222`/`PO-HALL-2`,
//! `BD-293`/`PO-HALL-1`, `BD-294`/`G-HALL-6`, advancing `bd-070`, `bd-063`, `bd-22cw`):
//! - `rollforward`: exact rational statement-to-statement reconciliation across the 7 §24.7 driver
//!   categories (zero plugs, `FMINE-REF-101`), named reserve replacement ratios, and optional
//!   order-independent `2^k` multi-factor Shapley attribution (`1 <= k <= 4`);
//! - `ownership`: bitemporal ownership timeline conservation (100% equity/economic/capex shares,
//!   free-carried capex zero check), cross-document ownership conflict detection, and `G-HALL-6`
//!   tenure expiry / ungranted-permit highlighting (`decides_classification = false`);
//! - `render`: pure-function Hallmark disclosure table renderer (`PO-HALL-1` unrounded-sum-first
//!   rounding, `G-HALL-2` draft banner, `G-HALL-3` CP coverage, `G-HALL-4` S-K 1300 cut-off guard,
//!   `G-HALL-5` public MNPI/sensitivity wall).
//!
//! Determinism: BitwisePortable (100% exact `i128` rational arithmetic; zero floating point).
//!
//! DESIGN (BD-335). The actual public table row cannot supply a signed Hallmark statement.
//! Both types are available together here without a dependency between the two engines.
//!
//! ```compile_fail,E0277
//! use fmine_metrics::reserves::IssuerReserveRow;
//! use fmine_reserves::register::EstimateStatement;
//! fn promote(row: IssuerReserveRow) -> EstimateStatement {
//!     row.into()
//! }
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_registry::toml_subset::{TomlDoc, TomlRow, TomlValue, parse_subset};
use fmine_reserves::ownership::{
    ControlBasis, HolderKind, InterestBasis, OfftakeArrangement, OwnershipConflictState,
    OwnershipInterest, OwnershipRef, OwnershipTimeline, RenewalState, TenureClaim, TenureFlagKind,
    check_document_ownership_conflict, evaluate_tenure_g_hall_6,
};
use fmine_reserves::register::{
    ClassificationDecision, ClassificationLabel, CoMetalEntry, CompetentPersonAct, CutoffSpec,
    DateYmd, DryTonnes, EstimateStatement, ExactQuantity, ExactRatio, Item22Treatment, MetalStage,
    MetalUnit, PointOfReference, ProcessInventoryInclusion, ProcessRoute, QpRelationship,
    ReserveClass, ResourceClass, ResourceInclusion, SnapshotTriple, SourceKind, StatementKind,
    StatementRow,
};
use fmine_reserves::render::{
    DisclosureCode, NumberRounding, OwnershipBasis, RenderLane, TableRenderSpec, TableRoundingRule,
    render_statement_table,
};
use fmine_reserves::rollforward::{
    FactorSpec, ReserveReplacementDef, RollForwardDriver, RollForwardDriverKind,
    compute_reserve_replacement, reconcile_statements, shapley_decompose_factors,
};

use crate::pilot::push_json_str;

/// Schema for `xtask reserves-check rollforward` worksheets (`PO-HALL-2`).
pub const ROLLFORWARD_SCHEMA: &str = "fmine.reserves-rollforward.v1";

/// Schema for `xtask reserves-check ownership` worksheets (`BD-294`, `G-HALL-6`).
pub const OWNERSHIP_SCHEMA: &str = "fmine.reserves-ownership.v1";

/// Schema for `xtask reserves-check render` worksheets (`BD-293`, `PO-HALL-1`).
pub const RENDER_SCHEMA: &str = "fmine.reserves-render.v1";

/// Maximum admitted reserves worksheet size (16 MiB).
pub const MAX_RESERVES_FILE_BYTES: u64 = 16 * 1024 * 1024;

const USAGE: &str = concat!(
    "usage:\n",
    "  xtask reserves-check rollforward --spec <rollforward.toml> [--json]\n",
    "  xtask reserves-check ownership --spec <ownership.toml> [--json]\n",
    "  xtask reserves-check render --spec <render.toml> [--json]"
);

/// Parsed subcommand for `xtask reserves-check`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReservesCheckCommand {
    Rollforward { spec: PathBuf, json: bool },
    Ownership { spec: PathBuf, json: bool },
    Render { spec: PathBuf, json: bool },
}

impl ReservesCheckCommand {
    #[must_use]
    pub const fn json(&self) -> bool {
        match self {
            Self::Rollforward { json, .. }
            | Self::Ownership { json, .. }
            | Self::Render { json, .. } => *json,
        }
    }
}

/// Parses CLI arguments after `reserves-check`.
pub fn parse_reserves_check_args(args: &[String]) -> Result<ReservesCheckCommand, String> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(USAGE.to_string());
    };
    let mut spec: Option<PathBuf> = None;
    let mut json = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--spec" => {
                if spec.is_some() {
                    return Err(format!("duplicate --spec\n{USAGE}"));
                }
                let raw = args
                    .get(i + 1)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| format!("missing path for --spec\n{USAGE}"))?;
                spec = Some(PathBuf::from(raw));
                i += 2;
            }
            "--json" => {
                if json {
                    return Err(format!("duplicate --json\n{USAGE}"));
                }
                json = true;
                i += 1;
            }
            other => {
                return Err(format!("unknown reserves-check flag '{other}'\n{USAGE}"));
            }
        }
    }
    let spec = spec.ok_or_else(|| format!("missing --spec\n{USAGE}"))?;
    match sub {
        "rollforward" => Ok(ReservesCheckCommand::Rollforward { spec, json }),
        "ownership" => Ok(ReservesCheckCommand::Ownership { spec, json }),
        "render" => Ok(ReservesCheckCommand::Render { spec, json }),
        other => Err(format!(
            "unknown reserves-check subcommand '{other}'\n{USAGE}"
        )),
    }
}

fn domain_err(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, detail)
}

fn read_utf8_bounded(path: &Path, label: &str) -> Result<String, Refusal> {
    let file = fs::File::open(path).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("cannot open {label} at {}: {e}", path.display()),
        )
    })?;
    let meta = file.metadata().map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("cannot stat {label} at {}: {e}", path.display()),
        )
    })?;
    if !meta.is_file() {
        return Err(Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("{label} at {} is not a regular file", path.display()),
        ));
    }
    let mut buf = Vec::new();
    file.take(MAX_RESERVES_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| {
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("cannot read {label} at {}: {e}", path.display()),
            )
        })?;
    if buf.len() as u64 > MAX_RESERVES_FILE_BYTES {
        return Err(domain_err(format!(
            "{label} at {} exceeds {MAX_RESERVES_FILE_BYTES} bytes",
            path.display()
        )));
    }
    String::from_utf8(buf).map_err(|e| {
        Refusal::new(
            RefusalCode::SourceCellUnusable208,
            format!("{label} at {} is not valid UTF-8: {e}", path.display()),
        )
    })
}

fn check_allowed_top(doc: &TomlDoc, allowed: &[&str], label: &str) -> Result<(), Refusal> {
    for f in &doc.top {
        if !allowed.contains(&f.key.as_str()) {
            return Err(domain_err(format!(
                "{label}: line {}: unknown top-level key '{}'",
                f.line, f.key
            )));
        }
    }
    Ok(())
}

fn check_allowed_row(row: &TomlRow, allowed: &[&str], label: &str) -> Result<(), Refusal> {
    for f in &row.fields {
        if !allowed.contains(&f.key.as_str()) {
            return Err(domain_err(format!(
                "{label}: line {}: unknown key '{}' in [[{}]]",
                f.line, f.key, row.table
            )));
        }
    }
    Ok(())
}

fn req_top_str<'a>(doc: &'a TomlDoc, key: &str, label: &str) -> Result<&'a str, Refusal> {
    let f = doc
        .top_get(key)
        .ok_or_else(|| domain_err(format!("{label}: missing required key '{key}'")))?;
    match &f.value {
        TomlValue::Str(s) => Ok(s.as_str()),
        TomlValue::Int(_) => Err(domain_err(format!(
            "{label}: line {}: '{key}' must be a quoted string",
            f.line
        ))),
    }
}

fn opt_top_str<'a>(doc: &'a TomlDoc, key: &str, label: &str) -> Result<Option<&'a str>, Refusal> {
    let Some(f) = doc.top_get(key) else {
        return Ok(None);
    };
    match &f.value {
        TomlValue::Str(s) => Ok(Some(s.as_str())),
        TomlValue::Int(_) => Err(domain_err(format!(
            "{label}: line {}: '{key}' must be a quoted string",
            f.line
        ))),
    }
}

fn req_row_str<'a>(row: &'a TomlRow, key: &str, label: &str) -> Result<&'a str, Refusal> {
    let f = row.get(key).ok_or_else(|| {
        domain_err(format!(
            "{label}: line {}: [[{}]] missing required key '{key}'",
            row.line, row.table
        ))
    })?;
    match &f.value {
        TomlValue::Str(s) => Ok(s.as_str()),
        TomlValue::Int(_) => Err(domain_err(format!(
            "{label}: line {}: '{key}' must be a quoted string",
            f.line
        ))),
    }
}

fn opt_row_str<'a>(row: &'a TomlRow, key: &str, label: &str) -> Result<Option<&'a str>, Refusal> {
    let Some(f) = row.get(key) else {
        return Ok(None);
    };
    match &f.value {
        TomlValue::Str(s) => Ok(Some(s.as_str())),
        TomlValue::Int(_) => Err(domain_err(format!(
            "{label}: line {}: '{key}' must be a quoted string",
            f.line
        ))),
    }
}

fn parse_bool_str(raw: &str, ctx: &str) -> Result<bool, Refusal> {
    match raw {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(domain_err(format!(
            "{ctx}: expected \"true\" or \"false\", got '{other}'"
        ))),
    }
}

/// Parses an exact rational `"n/d"` or plain decimal string into [`ExactRatio`] (zero `f64`).
pub fn parse_exact_ratio(raw: &str, ctx: &str) -> Result<ExactRatio, Refusal> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(domain_err(format!("{ctx}: empty exact rational")));
    }
    if let Some((num_s, den_s)) = s.split_once('/') {
        let num = num_s
            .trim()
            .parse::<i128>()
            .map_err(|_| domain_err(format!("{ctx}: invalid numerator in '{raw}'")))?;
        let den = den_s
            .trim()
            .parse::<i128>()
            .map_err(|_| domain_err(format!("{ctx}: invalid denominator in '{raw}'")))?;
        if den <= 0 {
            return Err(domain_err(format!(
                "{ctx}: denominator must be positive in '{raw}'"
            )));
        }
        return ExactRatio::new(num, den).map_err(|e| e.to_refusal());
    }
    let (neg, unsigned) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    if unsigned.is_empty() || unsigned.contains(['e', 'E']) {
        return Err(domain_err(format!(
            "{ctx}: invalid decimal/fraction '{raw}'"
        )));
    }
    let (int_part, frac_part) = match unsigned.split_once('.') {
        Some((a, b)) => (a, b),
        None => (unsigned, ""),
    };
    if (int_part.is_empty() && frac_part.is_empty())
        || !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(domain_err(format!("{ctx}: invalid decimal '{raw}'")));
    }
    if frac_part.len() > 24 {
        return Err(domain_err(format!(
            "{ctx}: decimal '{raw}' exceeds 24 fractional digits"
        )));
    }
    let mut digits = String::with_capacity(int_part.len() + frac_part.len());
    digits.push_str(int_part);
    digits.push_str(frac_part);
    let mag = digits
        .parse::<i128>()
        .map_err(|_| domain_err(format!("{ctx}: decimal '{raw}' overflows i128")))?;
    let num = if neg {
        mag.checked_neg()
            .ok_or_else(|| domain_err(format!("{ctx}: decimal '{raw}' negation overflow")))?
    } else {
        mag
    };
    let mut den: i128 = 1;
    for _ in 0..frac_part.len() {
        den = den
            .checked_mul(10)
            .ok_or_else(|| domain_err(format!("{ctx}: scale overflow in '{raw}'")))?;
    }
    ExactRatio::new(num, den).map_err(|e| e.to_refusal())
}

fn parse_date_ymd(raw: &str, ctx: &str) -> Result<DateYmd, Refusal> {
    let parts: Vec<&str> = raw.split('-').collect();
    if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 || parts[2].len() != 2 {
        return Err(domain_err(format!(
            "{ctx}: expected YYYY-MM-DD date, got '{raw}'"
        )));
    }
    let y = parts[0]
        .parse::<u16>()
        .map_err(|_| domain_err(format!("{ctx}: invalid year in '{raw}'")))?;
    let m = parts[1]
        .parse::<u8>()
        .map_err(|_| domain_err(format!("{ctx}: invalid month in '{raw}'")))?;
    let d = parts[2]
        .parse::<u8>()
        .map_err(|_| domain_err(format!("{ctx}: invalid day in '{raw}'")))?;
    DateYmd::new(y, m, d).map_err(|e| e.to_refusal())
}

fn parse_digest32(hex: &str, ctx: &str) -> Result<Digest32, Refusal> {
    if hex.len() != 64 {
        return Err(domain_err(format!(
            "{ctx}: expected 64 lowercase hex characters"
        )));
    }
    let bytes = hex.as_bytes();
    let mut out = [0u8; 32];
    for (idx, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble(bytes[idx * 2])
            .ok_or_else(|| domain_err(format!("{ctx}: invalid lowercase hex")))?;
        let lo = hex_nibble(bytes[idx * 2 + 1])
            .ok_or_else(|| domain_err(format!("{ctx}: invalid lowercase hex")))?;
        *slot = (hi << 4) | lo;
    }
    Ok(Digest32(out))
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

fn parse_metal_unit(raw: &str, ctx: &str) -> Result<MetalUnit, Refusal> {
    match raw {
        "toz" => Ok(MetalUnit::TroyOz),
        "kg" => Ok(MetalUnit::Kilogram),
        "t" => Ok(MetalUnit::Tonne),
        "lb" => Ok(MetalUnit::Pound),
        other => Err(domain_err(format!(
            "{ctx}: unit must be toz, kg, t, or lb; got '{other}'"
        ))),
    }
}

fn parse_statement_kind(raw: &str, ctx: &str) -> Result<StatementKind, Refusal> {
    match raw {
        "reserve" => Ok(StatementKind::Reserve),
        "resource" => Ok(StatementKind::Resource),
        other => Err(domain_err(format!(
            "{ctx}: kind must be 'reserve' or 'resource', got '{other}'"
        ))),
    }
}

fn parse_driver_kind(raw: &str, ctx: &str) -> Result<RollForwardDriverKind, Refusal> {
    match raw {
        "depletion" => Ok(RollForwardDriverKind::Depletion),
        "model_update" => Ok(RollForwardDriverKind::ModelUpdate),
        "price_deck_and_cost" => Ok(RollForwardDriverKind::PriceDeckAndCost),
        "cutoff_change" => Ok(RollForwardDriverKind::CutoffChange),
        "class_conversion" => Ok(RollForwardDriverKind::ClassConversion),
        "acquisition_divestment" => Ok(RollForwardDriverKind::AcquisitionDivestment),
        "ownership_change" => Ok(RollForwardDriverKind::OwnershipChange),
        other => Err(domain_err(format!(
            "{ctx}: unknown roll-forward driver kind '{other}'"
        ))),
    }
}

/// Parses a confidentiality expression (`public`, `internal`, `venture:<id>`, `mnpi:<W-id>`,
/// or comma-joined combinations) into a [`Confidentiality`] label via [`LabelRegistry`].
pub(crate) fn parse_confidentiality_label(
    raw: &str,
    ctx: &str,
) -> Result<Confidentiality, Refusal> {
    let tokens: Vec<&str> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.is_empty() {
        return Err(domain_err(format!("{ctx}: empty confidentiality label")));
    }
    let mut ventures = Vec::new();
    let mut walls = Vec::new();
    for tok in &tokens {
        if let Some(v) = tok.strip_prefix("venture:") {
            ventures.push(v);
        } else if let Some(w) = tok.strip_prefix("mnpi:") {
            walls.push(w);
        } else if !matches!(*tok, "public" | "internal") {
            return Err(domain_err(format!(
                "{ctx}: unknown confidentiality token '{tok}' (expected public, internal, venture:<id>, or mnpi:<W-id>)"
            )));
        }
    }
    let reg = LabelRegistry::new(ventures.iter().copied(), walls.iter().copied())
        .map_err(|e| domain_err(format!("{ctx}: invalid confidentiality label ({e:?})")))?;
    let mut label = Confidentiality::public();
    for tok in tokens {
        let part = if tok == "public" {
            Confidentiality::public()
        } else if tok == "internal" {
            Confidentiality::internal()
        } else if let Some(v) = tok.strip_prefix("venture:") {
            let vid = reg
                .venture(v)
                .map_err(|e| domain_err(format!("{ctx}: {e:?}")))?;
            Confidentiality::venture(vid)
        } else if let Some(w) = tok.strip_prefix("mnpi:") {
            let wid = reg
                .wall(w)
                .map_err(|e| domain_err(format!("{ctx}: {e:?}")))?;
            Confidentiality::mnpi(wid)
        } else {
            return Err(domain_err(format!("{ctx}: invalid token '{tok}'")));
        };
        label = label.join(&part);
    }
    Ok(label)
}

fn fmt_ratio(r: ExactRatio) -> String {
    if r.den() == 1 {
        r.num().to_string()
    } else {
        format!("{}/{}", r.num(), r.den())
    }
}

fn derived_snapshot(worksheet_sha: Digest32, tag: &str) -> SnapshotTriple {
    let mut ev_buf = Vec::from(tag.as_bytes());
    ev_buf.extend_from_slice(b":evidence:");
    ev_buf.extend_from_slice(&worksheet_sha.0);
    let mut sp_buf = Vec::from(tag.as_bytes());
    sp_buf.extend_from_slice(b":spec:");
    sp_buf.extend_from_slice(&worksheet_sha.0);
    let mut pr_buf = Vec::from(tag.as_bytes());
    pr_buf.extend_from_slice(b":projection:");
    pr_buf.extend_from_slice(&worksheet_sha.0);
    SnapshotTriple {
        evidence_cut: sha256(&ev_buf),
        spec_hash: sha256(&sp_buf),
        projection_receipt_hashes: vec![sha256(&pr_buf)],
    }
}

fn run_rollforward(text: &str, json: bool) -> Result<String, Refusal> {
    let doc = parse_subset(text).map_err(|e| domain_err(format!("rollforward TOML error: {e}")))?;
    check_allowed_top(
        &doc,
        &[
            "schema",
            "deposit_id",
            "metal",
            "unit",
            "kind",
            "opening_statement_id",
            "closing_statement_id",
            "opening_date",
            "closing_date",
            "opening_metal",
            "closing_metal",
            "opening_tonnes",
            "closing_tonnes",
            "cp_act_ref",
            "price_deck_ref",
            "ownership_share",
        ],
        "rollforward",
    )?;
    let schema = req_top_str(&doc, "schema", "rollforward")?;
    if schema != ROLLFORWARD_SCHEMA {
        return Err(domain_err(format!(
            "rollforward schema '{schema}' != '{ROLLFORWARD_SCHEMA}'"
        )));
    }
    let deposit_id = req_top_str(&doc, "deposit_id", "rollforward")?.to_string();
    let metal = req_top_str(&doc, "metal", "rollforward")?.to_string();
    let unit = parse_metal_unit(req_top_str(&doc, "unit", "rollforward")?, "unit")?;
    let kind = parse_statement_kind(req_top_str(&doc, "kind", "rollforward")?, "kind")?;
    let opening_id = req_top_str(&doc, "opening_statement_id", "rollforward")?.to_string();
    let closing_id = req_top_str(&doc, "closing_statement_id", "rollforward")?.to_string();
    let opening_date = parse_date_ymd(
        req_top_str(&doc, "opening_date", "rollforward")?,
        "opening_date",
    )?;
    let closing_date = parse_date_ymd(
        req_top_str(&doc, "closing_date", "rollforward")?,
        "closing_date",
    )?;
    let opening_metal = parse_exact_ratio(
        req_top_str(&doc, "opening_metal", "rollforward")?,
        "opening_metal",
    )?;
    let closing_metal = parse_exact_ratio(
        req_top_str(&doc, "closing_metal", "rollforward")?,
        "closing_metal",
    )?;
    let opening_tonnes = parse_exact_ratio(
        req_top_str(&doc, "opening_tonnes", "rollforward")?,
        "opening_tonnes",
    )?;
    let closing_tonnes = parse_exact_ratio(
        req_top_str(&doc, "closing_tonnes", "rollforward")?,
        "closing_tonnes",
    )?;
    let cp_act_ref = req_top_str(&doc, "cp_act_ref", "rollforward")?.to_string();
    let price_deck_ref = req_top_str(&doc, "price_deck_ref", "rollforward")?.to_string();
    let ownership_share = match opt_top_str(&doc, "ownership_share", "rollforward")? {
        Some(raw) => parse_exact_ratio(raw, "ownership_share")?,
        None => ExactRatio::one(),
    };

    let class = match kind {
        StatementKind::Reserve => ClassificationLabel::Reserve(ReserveClass::Probable),
        StatementKind::Resource => ClassificationLabel::Resource(ResourceClass::Indicated),
    };
    let mk_stmt = |stmt_id: String,
                   date: DateYmd,
                   tonnes: ExactRatio,
                   amt: ExactRatio,
                   tag: &str|
     -> Result<EstimateStatement, Refusal> {
        let payload = format!(
            "v1|{deposit_id}|{stmt_id}|{date}|{}|{metal}|{}|{}|{}|{cp_act_ref}|{price_deck_ref}|{}",
            kind.tag(),
            unit.code(),
            fmt_ratio(tonnes),
            fmt_ratio(amt),
            fmt_ratio(ownership_share),
        );
        let snapshot = derived_snapshot(sha256(payload.as_bytes()), &stmt_id);
        Ok(EstimateStatement {
            statement_id: stmt_id,
            deposit_id: deposit_id.clone(),
            effective_date: date,
            kind,
            snapshot,
            process_inventory: ProcessInventoryInclusion::Excluded,
            price_deck_ref: price_deck_ref.clone(),
            cutoffs: Vec::new(),
            ownership_share,
            resource_inclusion: ResourceInclusion::Exclusive,
            qp_relationship: QpRelationship::Employee,
            item22: Item22Treatment::ProducingIssuerExemption,
            rows: vec![StatementRow {
                row_id: format!("{tag}-total"),
                domain: "deposit-total".to_string(),
                source: SourceKind::InSituOpenPit,
                route: Some(ProcessRoute::Mill),
                point_of_reference: PointOfReference::RomAtCrusher,
                metal_stage: MetalStage::Contained,
                tonnes: Some(DryTonnes::new(tonnes).map_err(|e| e.to_refusal())?),
                class,
                metal: metal.clone(),
                metal_qty: ExactQuantity::new(amt, unit),
                co_metals: Vec::new(),
            }],
            cp_acts: vec![cp_act_ref.clone()],
            mnpi: Confidentiality::public(),
            supersedes: None,
        })
    };
    let opening = mk_stmt(
        opening_id,
        opening_date,
        opening_tonnes,
        opening_metal,
        "open",
    )?;
    let closing = mk_stmt(
        closing_id,
        closing_date,
        closing_tonnes,
        closing_metal,
        "close",
    )?;

    let mut direct_drivers = Vec::new();
    let mut shapley_factors = Vec::new();
    let mut shapley_states: BTreeMap<u8, ExactQuantity> = BTreeMap::new();

    for row in &doc.rows {
        match row.table.as_str() {
            "driver" => {
                check_allowed_row(
                    row,
                    &[
                        "driver_id",
                        "kind",
                        "metal_delta",
                        "tonnage_delta",
                        "note",
                        "evidence_sha256",
                    ],
                    "rollforward",
                )?;
                let driver_id = req_row_str(row, "driver_id", "rollforward")?.to_string();
                let dkind =
                    parse_driver_kind(req_row_str(row, "kind", "rollforward")?, "driver.kind")?;
                let metal_delta = parse_exact_ratio(
                    req_row_str(row, "metal_delta", "rollforward")?,
                    "driver.metal_delta",
                )?;
                let tonnage_delta = match opt_row_str(row, "tonnage_delta", "rollforward")? {
                    Some(raw) => Some(parse_exact_ratio(raw, "driver.tonnage_delta")?),
                    None => None,
                };
                let note = req_row_str(row, "note", "rollforward")?.to_string();
                let ev = parse_digest32(
                    req_row_str(row, "evidence_sha256", "rollforward")?,
                    "driver.evidence_sha256",
                )?;
                direct_drivers.push(RollForwardDriver {
                    driver_id,
                    kind: dkind,
                    metal_delta: ExactQuantity::new(metal_delta, unit),
                    tonnage_delta,
                    note,
                    evidence_digest: ev,
                });
            }
            "shapley_factor" => {
                check_allowed_row(row, &["driver_id", "kind", "note"], "rollforward")?;
                shapley_factors.push(FactorSpec {
                    driver_id: req_row_str(row, "driver_id", "rollforward")?.to_string(),
                    kind: parse_driver_kind(
                        req_row_str(row, "kind", "rollforward")?,
                        "shapley_factor.kind",
                    )?,
                    note: req_row_str(row, "note", "rollforward")?.to_string(),
                });
            }
            "shapley_state" => {
                check_allowed_row(row, &["mask", "metal"], "rollforward")?;
                let mask_field = row.get("mask").ok_or_else(|| {
                    domain_err(format!(
                        "rollforward: line {}: [[shapley_state]] missing 'mask'",
                        row.line
                    ))
                })?;
                let mask: u8 = match &mask_field.value {
                    TomlValue::Int(n) => u8::try_from(*n).map_err(|_| {
                        domain_err(format!(
                            "rollforward: line {}: shapley_state.mask {} out of u8 range",
                            row.line, n
                        ))
                    })?,
                    TomlValue::Str(s) => s.trim().parse::<u8>().map_err(|_| {
                        domain_err(format!(
                            "rollforward: line {}: invalid shapley_state.mask '{s}'",
                            row.line
                        ))
                    })?,
                };
                let amt = parse_exact_ratio(
                    req_row_str(row, "metal", "rollforward")?,
                    "shapley_state.metal",
                )?;
                if shapley_states
                    .insert(mask, ExactQuantity::new(amt, unit))
                    .is_some()
                {
                    return Err(domain_err(format!(
                        "rollforward: line {}: duplicate shapley_state mask {mask}",
                        row.line
                    )));
                }
            }
            other => {
                return Err(domain_err(format!(
                    "rollforward: line {}: unknown table [[{other}]]",
                    row.line
                )));
            }
        }
    }

    let shapley_drivers = if !shapley_factors.is_empty() || !shapley_states.is_empty() {
        shapley_decompose_factors(&shapley_factors, &shapley_states, unit)
            .map_err(|e| e.to_refusal())?
    } else {
        Vec::new()
    };

    let mut all_drivers = direct_drivers;
    all_drivers.extend(shapley_drivers.iter().cloned());

    let rec = reconcile_statements(&opening, &closing, &metal, unit, &all_drivers)
        .map_err(|e| e.to_refusal())?;

    let depletion = rec.delta_for_kind(RollForwardDriverKind::Depletion);
    let (rep_net, rep_gross) = if depletion.is_negative() {
        let net =
            compute_reserve_replacement(&rec, ReserveReplacementDef::NetAdditionsOverDepletion)
                .map_err(|e| e.to_refusal())?;
        let gross =
            compute_reserve_replacement(&rec, ReserveReplacementDef::GrossAdditionsOverDepletion)
                .map_err(|e| e.to_refusal())?;
        (Some(net), Some(gross))
    } else {
        (None, None)
    };

    if json {
        let mut out = String::from(
            "{\"command\":\"reserves-check rollforward\",\"reserve_disclosure_claim\":false,\"deposit_id\":",
        );
        push_json_str(&mut out, &rec.deposit_id);
        out.push_str(",\"opening_statement_id\":");
        push_json_str(&mut out, &rec.opening_statement_id);
        out.push_str(",\"closing_statement_id\":");
        push_json_str(&mut out, &rec.closing_statement_id);
        out.push_str(",\"metal\":");
        push_json_str(&mut out, &rec.metal);
        out.push_str(",\"unit\":");
        push_json_str(&mut out, rec.unit.code());
        out.push_str(",\"opening_metal\":");
        push_json_str(&mut out, &fmt_ratio(rec.opening_metal.amount));
        out.push_str(",\"closing_metal\":");
        push_json_str(&mut out, &fmt_ratio(rec.closing_metal.amount));
        out.push_str(",\"net_change\":");
        push_json_str(&mut out, &fmt_ratio(rec.net_change.amount));
        out.push_str(",\"closure_gap\":");
        push_json_str(&mut out, &fmt_ratio(rec.closure_gap));
        out.push_str(",\"digest\":");
        push_json_str(&mut out, &rec.digest.to_hex());
        out.push_str(",\"by_kind\":{");
        for (idx, (k, v)) in rec.by_kind.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            push_json_str(&mut out, k.code());
            out.push(':');
            push_json_str(&mut out, &fmt_ratio(*v));
        }
        out.push_str("},\"replacement_net\":");
        match rep_net {
            Some(r) => push_json_str(&mut out, &fmt_ratio(r)),
            None => out.push_str("null"),
        }
        out.push_str(",\"replacement_gross\":");
        match rep_gross {
            Some(r) => push_json_str(&mut out, &fmt_ratio(r)),
            None => out.push_str("null"),
        }
        out.push_str(",\"shapley_drivers\":[");
        for (idx, d) in shapley_drivers.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"driver_id\":");
            push_json_str(&mut out, &d.driver_id);
            out.push_str(",\"kind\":");
            push_json_str(&mut out, d.kind.code());
            out.push_str(",\"metal_delta\":");
            push_json_str(&mut out, &fmt_ratio(d.metal_delta.amount));
            out.push('}');
        }
        out.push_str("]}");
        Ok(out)
    } else {
        let mut out = format!(
            "reserves-check rollforward: PASS deposit={} {} -> {} metal={} ({}) opening={} closing={} net={} gap=0 digest={}",
            rec.deposit_id,
            rec.opening_statement_id,
            rec.closing_statement_id,
            rec.metal,
            rec.unit.code(),
            fmt_ratio(rec.opening_metal.amount),
            fmt_ratio(rec.closing_metal.amount),
            fmt_ratio(rec.net_change.amount),
            rec.digest.to_hex()
        );
        if let (Some(net), Some(gross)) = (rep_net, rep_gross) {
            let _ = write!(
                out,
                "\n  replacement: net_over_depletion={} gross_over_depletion={}",
                fmt_ratio(net),
                fmt_ratio(gross)
            );
        }
        for (k, v) in &rec.by_kind {
            let _ = write!(out, "\n  driver {:24} {}", k.code(), fmt_ratio(*v));
        }
        out.push_str("\n  reserve_disclosure_claim=false");
        Ok(out)
    }
}

fn parse_holder_kind(raw: &str, ctx: &str) -> Result<HolderKind, Refusal> {
    match raw {
        "listed_corp" => Ok(HolderKind::ListedCorp),
        "federal_soe" => Ok(HolderKind::FederalSoe),
        "provincial_govt" => Ok(HolderKind::ProvincialGovt),
        "national_govt" => Ok(HolderKind::NationalGovt),
        "local_stakeholder" => Ok(HolderKind::LocalStakeholder),
        "private_entity" => Ok(HolderKind::PrivateEntity),
        "joint_venture_vehicle" => Ok(HolderKind::JointVentureVehicle),
        other => Err(domain_err(format!("{ctx}: unknown holder_kind '{other}'"))),
    }
}

fn parse_interest_basis(raw: &str, ctx: &str) -> Result<InterestBasis, Refusal> {
    match raw {
        "funded" => Ok(InterestBasis::Funded),
        "free_carried" => Ok(InterestBasis::FreeCarried),
        "economic_benefit_split" => Ok(InterestBasis::EconomicBenefitSplit),
        other => Err(domain_err(format!("{ctx}: unknown basis '{other}'"))),
    }
}

fn run_ownership(text: &str, json: bool) -> Result<String, Refusal> {
    let doc = parse_subset(text).map_err(|e| domain_err(format!("ownership TOML error: {e}")))?;
    check_allowed_top(
        &doc,
        &["schema", "deposit_id", "as_of", "series_from", "series_to"],
        "ownership",
    )?;
    let schema = req_top_str(&doc, "schema", "ownership")?;
    if schema != OWNERSHIP_SCHEMA {
        return Err(domain_err(format!(
            "ownership schema '{schema}' != '{OWNERSHIP_SCHEMA}'"
        )));
    }
    let deposit_id = req_top_str(&doc, "deposit_id", "ownership")?.to_string();
    let as_of = parse_date_ymd(req_top_str(&doc, "as_of", "ownership")?, "as_of")?;
    let series_range = match (
        opt_top_str(&doc, "series_from", "ownership")?,
        opt_top_str(&doc, "series_to", "ownership")?,
    ) {
        (Some(a), Some(b)) => Some((
            parse_date_ymd(a, "series_from")?,
            parse_date_ymd(b, "series_to")?,
        )),
        (None, None) => None,
        _ => {
            return Err(domain_err(
                "ownership: series_from and series_to must be provided together",
            ));
        }
    };

    for row in &doc.rows {
        if !matches!(
            row.table.as_str(),
            "interval" | "holder" | "document_check" | "tenure"
        ) {
            return Err(domain_err(format!(
                "ownership: line {}: unknown table [[{}]]",
                row.line, row.table
            )));
        }
    }

    let mut holders_by_interval: BTreeMap<String, Vec<OwnershipInterest>> = BTreeMap::new();
    for row in doc.rows_of("holder") {
        check_allowed_row(
            row,
            &[
                "interval_id",
                "holder_id",
                "holder_kind",
                "basis",
                "equity_share",
                "economic_share",
                "capex_funding_share",
            ],
            "ownership",
        )?;
        let iv_id = req_row_str(row, "interval_id", "ownership")?.to_string();
        holders_by_interval
            .entry(iv_id)
            .or_default()
            .push(OwnershipInterest {
                holder_id: req_row_str(row, "holder_id", "ownership")?.to_string(),
                holder_kind: parse_holder_kind(
                    req_row_str(row, "holder_kind", "ownership")?,
                    "holder.holder_kind",
                )?,
                basis: parse_interest_basis(
                    req_row_str(row, "basis", "ownership")?,
                    "holder.basis",
                )?,
                equity_share: parse_exact_ratio(
                    req_row_str(row, "equity_share", "ownership")?,
                    "holder.equity_share",
                )?,
                economic_share: parse_exact_ratio(
                    req_row_str(row, "economic_share", "ownership")?,
                    "holder.economic_share",
                )?,
                capex_funding_share: parse_exact_ratio(
                    req_row_str(row, "capex_funding_share", "ownership")?,
                    "holder.capex_funding_share",
                )?,
            });
    }

    let mut intervals_by_id: BTreeMap<String, OwnershipRef> = BTreeMap::new();
    let mut intervals = Vec::new();
    for row in doc.rows_of("interval") {
        check_allowed_row(
            row,
            &[
                "interval_id",
                "valid_from",
                "valid_to",
                "operator_id",
                "controlling_party_id",
                "separate_from_equity",
                "governance_note",
                "arrangement",
                "agent_id",
                "principals",
                "evidence_ref",
            ],
            "ownership",
        )?;
        let iv_id = req_row_str(row, "interval_id", "ownership")?.to_string();
        let valid_from = parse_date_ymd(
            req_row_str(row, "valid_from", "ownership")?,
            "interval.valid_from",
        )?;
        let valid_to = match opt_row_str(row, "valid_to", "ownership")? {
            Some(raw) => Some(parse_date_ymd(raw, "interval.valid_to")?),
            None => None,
        };
        let separate_from_equity = match opt_row_str(row, "separate_from_equity", "ownership")? {
            Some(raw) => parse_bool_str(raw, "interval.separate_from_equity")?,
            None => false,
        };
        let arrangement = match req_row_str(row, "arrangement", "ownership")? {
            "in_kind" => OfftakeArrangement::InKind,
            "entity" => OfftakeArrangement::Entity,
            "marketing_agent" => {
                let agent_id = req_row_str(row, "agent_id", "ownership")?.to_string();
                let principals: Vec<String> = req_row_str(row, "principals", "ownership")?
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                OfftakeArrangement::MarketingAgent {
                    agent_id,
                    principal_ids: principals,
                }
            }
            other => {
                return Err(domain_err(format!(
                    "ownership: line {}: unknown arrangement '{other}'",
                    row.line
                )));
            }
        };
        let interests = holders_by_interval.remove(&iv_id).unwrap_or_default();
        let own_ref = OwnershipRef {
            deposit_id: deposit_id.clone(),
            valid_from,
            valid_to,
            interests,
            control_basis: ControlBasis {
                operator_id: req_row_str(row, "operator_id", "ownership")?.to_string(),
                controlling_party_id: opt_row_str(row, "controlling_party_id", "ownership")?
                    .map(str::to_string),
                separate_from_equity,
                governance_note: req_row_str(row, "governance_note", "ownership")?.to_string(),
            },
            arrangement,
            evidence_ref: req_row_str(row, "evidence_ref", "ownership")?.to_string(),
        };
        if intervals_by_id
            .insert(iv_id.clone(), own_ref.clone())
            .is_some()
        {
            return Err(domain_err(format!(
                "ownership: line {}: duplicate interval_id '{iv_id}'",
                row.line
            )));
        }
        intervals.push(own_ref);
    }
    if let Some(orphan) = holders_by_interval.keys().next() {
        return Err(domain_err(format!(
            "ownership: [[holder]] references unknown interval_id '{orphan}'"
        )));
    }

    let timeline = OwnershipTimeline::new(&deposit_id, intervals).map_err(|e| e.to_refusal())?;
    let segments = match series_range {
        Some((start, end)) => timeline
            .segment_series(start, end)
            .map_err(|e| e.to_refusal())?,
        None => Vec::new(),
    };

    let mut doc_checks = Vec::new();
    for row in doc.rows_of("document_check") {
        check_allowed_row(
            row,
            &[
                "interval_id",
                "holder_id",
                "printed_label_share",
                "implied_value_share",
            ],
            "ownership",
        )?;
        let iv_id = req_row_str(row, "interval_id", "ownership")?;
        let recorded = intervals_by_id.get(iv_id).ok_or_else(|| {
            domain_err(format!(
                "ownership: line {}: [[document_check]] references unknown interval_id '{iv_id}'",
                row.line
            ))
        })?;
        let holder_id = req_row_str(row, "holder_id", "ownership")?;
        let printed = parse_exact_ratio(
            req_row_str(row, "printed_label_share", "ownership")?,
            "document_check.printed_label_share",
        )?;
        let implied = parse_exact_ratio(
            req_row_str(row, "implied_value_share", "ownership")?,
            "document_check.implied_value_share",
        )?;
        let state = check_document_ownership_conflict(recorded, holder_id, printed, implied)
            .map_err(|e| e.to_refusal())?;
        doc_checks.push((iv_id.to_string(), holder_id.to_string(), state));
    }

    let mut tenure_claims = Vec::new();
    for row in doc.rows_of("tenure") {
        check_allowed_row(
            row,
            &[
                "instrument_id",
                "jurisdiction",
                "expiry",
                "renewal_state",
                "renewal_date",
                "depended_on_from",
                "depended_on_to",
                "condition_note",
                "evidence_ref",
            ],
            "ownership",
        )?;
        let renewal_state = match req_row_str(row, "renewal_state", "ownership")? {
            "granted" => RenewalState::Granted,
            "not_applied" => RenewalState::NotApplied,
            "applied" => RenewalState::Applied {
                submitted_on: parse_date_ymd(
                    req_row_str(row, "renewal_date", "ownership")?,
                    "tenure.renewal_date",
                )?,
            },
            "pending" => RenewalState::Pending {
                expected: parse_date_ymd(
                    req_row_str(row, "renewal_date", "ownership")?,
                    "tenure.renewal_date",
                )?,
            },
            "refused" => RenewalState::Refused {
                refused_on: parse_date_ymd(
                    req_row_str(row, "renewal_date", "ownership")?,
                    "tenure.renewal_date",
                )?,
            },
            other => {
                return Err(domain_err(format!(
                    "ownership: line {}: unknown renewal_state '{other}'",
                    row.line
                )));
            }
        };
        let expiry = match opt_row_str(row, "expiry", "ownership")? {
            Some(raw) => Some(parse_date_ymd(raw, "tenure.expiry")?),
            None => None,
        };
        tenure_claims.push(TenureClaim {
            instrument_id: req_row_str(row, "instrument_id", "ownership")?.to_string(),
            deposit_id: deposit_id.clone(),
            jurisdiction: req_row_str(row, "jurisdiction", "ownership")?.to_string(),
            expiry,
            renewal_state,
            depended_on_from: parse_date_ymd(
                req_row_str(row, "depended_on_from", "ownership")?,
                "tenure.depended_on_from",
            )?,
            depended_on_to: parse_date_ymd(
                req_row_str(row, "depended_on_to", "ownership")?,
                "tenure.depended_on_to",
            )?,
            condition_note: opt_row_str(row, "condition_note", "ownership")?.map(str::to_string),
            evidence_ref: req_row_str(row, "evidence_ref", "ownership")?.to_string(),
        });
    }

    let assessment = evaluate_tenure_g_hall_6(&tenure_claims, as_of).map_err(|e| e.to_refusal())?;

    if json {
        let mut out = String::from(
            "{\"command\":\"reserves-check ownership\",\"reserve_disclosure_claim\":false,\"decides_classification\":false,\"deposit_id\":",
        );
        push_json_str(&mut out, &deposit_id);
        out.push_str(",\"as_of\":");
        push_json_str(&mut out, &as_of.to_string());
        let _ = write!(
            out,
            ",\"intervals\":{},\"series_segments\":{},\"document_conflicts\":{},\"tenure_flags\":[",
            intervals_by_id.len(),
            segments.len(),
            doc_checks
                .iter()
                .filter(|(_, _, st)| matches!(st, OwnershipConflictState::Conflicted { .. }))
                .count()
        );
        for (idx, flag) in assessment.flags.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            let kind_tok = match flag.kind {
                TenureFlagKind::ScheduleExceedsExpiry { .. } => "schedule_exceeds_expiry",
                TenureFlagKind::ExpiredAsOf { .. } => "expired_as_of",
                TenureFlagKind::PermitNotGranted { .. } => "permit_not_granted",
            };
            out.push_str("{\"instrument_id\":");
            push_json_str(&mut out, &flag.instrument_id);
            out.push_str(",\"kind\":");
            push_json_str(&mut out, kind_tok);
            out.push_str(",\"detail\":");
            push_json_str(&mut out, &flag.detail);
            out.push('}');
        }
        out.push_str("],\"tenure_digest\":");
        push_json_str(&mut out, &assessment.digest.to_hex());
        out.push('}');
        Ok(out)
    } else {
        let conflicts = doc_checks
            .iter()
            .filter(|(_, _, st)| matches!(st, OwnershipConflictState::Conflicted { .. }))
            .count();
        let mut out = format!(
            "reserves-check ownership: PASS deposit={} as_of={} intervals={} series_segments={} document_conflicts={} tenure_flags={} tenure_digest={}",
            deposit_id,
            as_of,
            intervals_by_id.len(),
            segments.len(),
            conflicts,
            assessment.flags.len(),
            assessment.digest.to_hex()
        );
        for (iv_id, holder_id, st) in &doc_checks {
            if let OwnershipConflictState::Conflicted { detail } = st {
                let _ = write!(out, "\n  conflict [{iv_id}/{holder_id}]: {detail}");
            }
        }
        for flag in &assessment.flags {
            let _ = write!(
                out,
                "\n  G-HALL-6 [{}]: {}",
                flag.instrument_id, flag.detail
            );
        }
        out.push_str("\n  decides_classification=false reserve_disclosure_claim=false");
        Ok(out)
    }
}

fn parse_class_label(raw: &str, ctx: &str) -> Result<ClassificationLabel, Refusal> {
    match raw {
        "measured" => Ok(ClassificationLabel::Resource(ResourceClass::Measured)),
        "indicated" => Ok(ClassificationLabel::Resource(ResourceClass::Indicated)),
        "inferred" => Ok(ClassificationLabel::Resource(ResourceClass::Inferred)),
        "proved" => Ok(ClassificationLabel::Reserve(ReserveClass::Proved)),
        "probable" => Ok(ClassificationLabel::Reserve(ReserveClass::Probable)),
        other => Err(domain_err(format!("{ctx}: unknown class '{other}'"))),
    }
}

fn parse_source_kind(raw: &str, ctx: &str) -> Result<SourceKind, Refusal> {
    match raw {
        "open_pit" => Ok(SourceKind::InSituOpenPit),
        "underground" => Ok(SourceKind::InSituUnderground),
        "stockpile" => Ok(SourceKind::Stockpile),
        "process_inventory" => Ok(SourceKind::ProcessInventory),
        other => Err(domain_err(format!("{ctx}: unknown source '{other}'"))),
    }
}

fn parse_route(raw: &str) -> ProcessRoute {
    match raw {
        "heap_leach" => ProcessRoute::HeapLeach,
        "dump_leach" => ProcessRoute::DumpLeach,
        "mill" => ProcessRoute::Mill,
        "flotation_pox" => ProcessRoute::FlotationPox,
        "autoclave" => ProcessRoute::Autoclave,
        "roaster" => ProcessRoute::Roaster,
        other => ProcessRoute::Other(other.strip_prefix("other:").unwrap_or(other).to_string()),
    }
}

fn parse_point_of_ref(raw: &str, ctx: &str) -> Result<PointOfReference, Refusal> {
    match raw {
        "in_situ" => Ok(PointOfReference::InSitu),
        "rom_at_crusher" => Ok(PointOfReference::RomAtCrusher),
        "plant_feed" => Ok(PointOfReference::PlantFeed),
        "product" => Ok(PointOfReference::Product),
        other => Err(domain_err(format!(
            "{ctx}: unknown point_of_reference '{other}'"
        ))),
    }
}

fn parse_disclosure_code(raw: &str, ctx: &str) -> Result<DisclosureCode, Refusal> {
    match raw {
        "jorc_2012" => Ok(DisclosureCode::Jorc2012),
        "jorc_2026_draft" => Ok(DisclosureCode::Jorc2026Draft),
        "crirsco_2024" => Ok(DisclosureCode::Crirsco2024),
        "ni_43_101" => Ok(DisclosureCode::Ni43101Current),
        "ni_43_101_proposed" => Ok(DisclosureCode::Ni43101Proposed),
        "sk_1300" => Ok(DisclosureCode::Sk1300),
        other => Err(domain_err(format!(
            "{ctx}: unknown disclosure code '{other}'"
        ))),
    }
}

fn run_render(text: &str, json: bool) -> Result<String, Refusal> {
    let doc = parse_subset(text).map_err(|e| domain_err(format!("render TOML error: {e}")))?;
    check_allowed_top(
        &doc,
        &[
            "schema",
            "statement_id",
            "deposit_id",
            "effective_date",
            "kind",
            "code",
            "lane",
            "confidentiality",
            "ownership_basis",
            "ownership_share",
            "rounding",
            "price_deck_ref",
            "process_inventory",
            "resource_inclusion",
            "qp_relationship",
            "item22",
            "contains_internal_sensitivity",
            "metals",
        ],
        "render",
    )?;
    let schema = req_top_str(&doc, "schema", "render")?;
    if schema != RENDER_SCHEMA {
        return Err(domain_err(format!(
            "render schema '{schema}' != '{RENDER_SCHEMA}'"
        )));
    }
    let statement_id = req_top_str(&doc, "statement_id", "render")?.to_string();
    let deposit_id = req_top_str(&doc, "deposit_id", "render")?.to_string();
    let effective_date = parse_date_ymd(
        req_top_str(&doc, "effective_date", "render")?,
        "effective_date",
    )?;
    let kind = parse_statement_kind(req_top_str(&doc, "kind", "render")?, "kind")?;
    let code = parse_disclosure_code(req_top_str(&doc, "code", "render")?, "code")?;
    let lane = match req_top_str(&doc, "lane", "render")? {
        "public" => RenderLane::Public,
        "internal" => RenderLane::Internal,
        other => return Err(domain_err(format!("render: unknown lane '{other}'"))),
    };
    let mnpi = parse_confidentiality_label(
        req_top_str(&doc, "confidentiality", "render")?,
        "confidentiality",
    )?;
    let ownership_basis = match req_top_str(&doc, "ownership_basis", "render")? {
        "project_100" => OwnershipBasis::Project100,
        "attributable" => OwnershipBasis::Attributable,
        other => {
            return Err(domain_err(format!(
                "render: unknown ownership_basis '{other}'"
            )));
        }
    };
    let ownership_share = parse_exact_ratio(
        req_top_str(&doc, "ownership_share", "render")?,
        "ownership_share",
    )?;
    let rounding = match req_top_str(&doc, "rounding", "render")? {
        "pueblo_viejo_2026" => TableRoundingRule::pueblo_viejo_2026(),
        "exact" => TableRoundingRule {
            tonnes_scale: ExactRatio::one(),
            tonnes_rounding: NumberRounding::Exact,
            metal_scale: ExactRatio::one(),
            metal_rounding: NumberRounding::Exact,
            grade_rounding: NumberRounding::Exact,
            inferred_grade_rounding: NumberRounding::Exact,
        },
        other => return Err(domain_err(format!("render: unknown rounding '{other}'"))),
    };
    let price_deck_ref = req_top_str(&doc, "price_deck_ref", "render")?.to_string();
    let process_inventory = match opt_top_str(&doc, "process_inventory", "render")? {
        None | Some("excluded") => ProcessInventoryInclusion::Excluded,
        Some("included") => ProcessInventoryInclusion::Included,
        Some(other) => {
            return Err(domain_err(format!(
                "render: unknown process_inventory '{other}'"
            )));
        }
    };
    let resource_inclusion = match opt_top_str(&doc, "resource_inclusion", "render")? {
        None | Some("exclusive") => ResourceInclusion::Exclusive,
        Some("inclusive") => ResourceInclusion::Inclusive,
        Some(other) => {
            return Err(domain_err(format!(
                "render: unknown resource_inclusion '{other}'"
            )));
        }
    };
    let qp_relationship = match opt_top_str(&doc, "qp_relationship", "render")? {
        None | Some("independent") => QpRelationship::Independent,
        Some("employee") => QpRelationship::Employee,
        Some(other) => {
            return Err(domain_err(format!(
                "render: unknown qp_relationship '{other}'"
            )));
        }
    };
    let item22 = match opt_top_str(&doc, "item22", "render")? {
        None | Some("producing_issuer_exemption") => Item22Treatment::ProducingIssuerExemption,
        Some("included") => Item22Treatment::Included,
        Some(other) => return Err(domain_err(format!("render: unknown item22 '{other}'"))),
    };
    let contains_internal_sensitivity =
        match opt_top_str(&doc, "contains_internal_sensitivity", "render")? {
            None => false,
            Some(raw) => parse_bool_str(raw, "contains_internal_sensitivity")?,
        };
    let mut metals = Vec::new();
    for entry in req_top_str(&doc, "metals", "render")?
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let (sym, unit_s) = entry.split_once(':').ok_or_else(|| {
            domain_err(format!(
                "render: metals entry '{entry}' must be '<METAL>:<unit>' (e.g. 'Au:toz')"
            ))
        })?;
        metals.push((
            sym.trim().to_string(),
            parse_metal_unit(unit_s.trim(), "metals")?,
        ));
    }

    for row in &doc.rows {
        if !matches!(
            row.table.as_str(),
            "cp_act" | "decision" | "cutoff" | "row" | "co_metal"
        ) {
            return Err(domain_err(format!(
                "render: line {}: unknown table [[{}]]",
                row.line, row.table
            )));
        }
    }

    let mut decisions_by_act: BTreeMap<String, Vec<ClassificationDecision>> = BTreeMap::new();
    for row in doc.rows_of("decision") {
        check_allowed_row(
            row,
            &["act_id", "domain", "class", "rationale", "support_pack_ref"],
            "render",
        )?;
        let act_id = req_row_str(row, "act_id", "render")?.to_string();
        decisions_by_act
            .entry(act_id)
            .or_default()
            .push(ClassificationDecision {
                domain: req_row_str(row, "domain", "render")?.to_string(),
                assigned_class: parse_class_label(
                    req_row_str(row, "class", "render")?,
                    "decision.class",
                )?,
                rationale: req_row_str(row, "rationale", "render")?.to_string(),
                support_pack_ref: req_row_str(row, "support_pack_ref", "render")?.to_string(),
            });
    }

    let mut acts: BTreeMap<String, CompetentPersonAct> = BTreeMap::new();
    let mut act_ids = BTreeSet::new();
    for row in doc.rows_of("cp_act") {
        check_allowed_row(
            row,
            &[
                "act_id",
                "person_ref",
                "rpo_membership",
                "relevant_experience_doc",
                "support_pack_ref",
                "signature_sha256",
                "date",
            ],
            "render",
        )?;
        let act_id = req_row_str(row, "act_id", "render")?.to_string();
        let act = CompetentPersonAct {
            act_id: act_id.clone(),
            person_ref: req_row_str(row, "person_ref", "render")?.to_string(),
            rpo_membership: req_row_str(row, "rpo_membership", "render")?.to_string(),
            relevant_experience_doc: req_row_str(row, "relevant_experience_doc", "render")?
                .to_string(),
            scope_deposit_id: deposit_id.clone(),
            decisions: decisions_by_act.remove(&act_id).unwrap_or_default(),
            support_pack_ref: req_row_str(row, "support_pack_ref", "render")?.to_string(),
            signature_digest: parse_digest32(
                req_row_str(row, "signature_sha256", "render")?,
                "cp_act.signature_sha256",
            )?,
            date: parse_date_ymd(req_row_str(row, "date", "render")?, "cp_act.date")?,
        };
        if !act_ids.insert(act_id.clone()) {
            return Err(domain_err(format!(
                "render: line {}: duplicate cp_act '{act_id}'",
                row.line
            )));
        }
        acts.insert(act_id, act);
    }
    if let Some(orphan) = decisions_by_act.keys().next() {
        return Err(domain_err(format!(
            "render: [[decision]] references unknown cp_act '{orphan}'"
        )));
    }

    let mut cutoffs = Vec::new();
    for row in doc.rows_of("cutoff") {
        check_allowed_row(
            row,
            &["domain", "metal", "value", "unit", "basis_note"],
            "render",
        )?;
        cutoffs.push(CutoffSpec {
            domain: req_row_str(row, "domain", "render")?.to_string(),
            metal: req_row_str(row, "metal", "render")?.to_string(),
            value: parse_exact_ratio(req_row_str(row, "value", "render")?, "cutoff.value")?,
            unit: req_row_str(row, "unit", "render")?.to_string(),
            basis_note: req_row_str(row, "basis_note", "render")?.to_string(),
        });
    }

    let mut co_metals_by_row: BTreeMap<String, Vec<CoMetalEntry>> = BTreeMap::new();
    for row in doc.rows_of("co_metal") {
        check_allowed_row(
            row,
            &["row_id", "metal", "metal_amount", "metal_unit"],
            "render",
        )?;
        let rid = req_row_str(row, "row_id", "render")?.to_string();
        co_metals_by_row.entry(rid).or_default().push(CoMetalEntry {
            metal: req_row_str(row, "metal", "render")?.to_string(),
            metal_qty: ExactQuantity::new(
                parse_exact_ratio(
                    req_row_str(row, "metal_amount", "render")?,
                    "co_metal.metal_amount",
                )?,
                parse_metal_unit(
                    req_row_str(row, "metal_unit", "render")?,
                    "co_metal.metal_unit",
                )?,
            ),
        });
    }

    let mut stmt_rows = Vec::new();
    for row in doc.rows_of("row") {
        check_allowed_row(
            row,
            &[
                "row_id",
                "domain",
                "source",
                "route",
                "point_of_reference",
                "metal_stage",
                "tonnes",
                "class",
                "metal",
                "metal_amount",
                "metal_unit",
            ],
            "render",
        )?;
        let row_id = req_row_str(row, "row_id", "render")?.to_string();
        let metal_stage = match opt_row_str(row, "metal_stage", "render")? {
            None | Some("contained") => MetalStage::Contained,
            Some(raw) => match raw.strip_prefix("recoverable:") {
                Some(card) => MetalStage::Recoverable {
                    card_ref: card.to_string(),
                },
                None => {
                    return Err(domain_err(format!(
                        "render: line {}: metal_stage must be 'contained' or 'recoverable:<card_ref>', got '{raw}'",
                        row.line
                    )));
                }
            },
        };
        let tonnes = match opt_row_str(row, "tonnes", "render")? {
            Some(raw) => Some(
                DryTonnes::new(parse_exact_ratio(raw, "row.tonnes")?)
                    .map_err(|e| e.to_refusal())?,
            ),
            None => None,
        };
        let co_metals = co_metals_by_row.remove(&row_id).unwrap_or_default();
        stmt_rows.push(StatementRow {
            row_id,
            domain: req_row_str(row, "domain", "render")?.to_string(),
            source: parse_source_kind(req_row_str(row, "source", "render")?, "row.source")?,
            route: opt_row_str(row, "route", "render")?.map(parse_route),
            point_of_reference: parse_point_of_ref(
                req_row_str(row, "point_of_reference", "render")?,
                "row.point_of_reference",
            )?,
            metal_stage,
            tonnes,
            class: parse_class_label(req_row_str(row, "class", "render")?, "row.class")?,
            metal: req_row_str(row, "metal", "render")?.to_string(),
            metal_qty: ExactQuantity::new(
                parse_exact_ratio(
                    req_row_str(row, "metal_amount", "render")?,
                    "row.metal_amount",
                )?,
                parse_metal_unit(req_row_str(row, "metal_unit", "render")?, "row.metal_unit")?,
            ),
            co_metals,
        });
    }
    if let Some(orphan) = co_metals_by_row.keys().next() {
        return Err(domain_err(format!(
            "render: [[co_metal]] references unknown row_id '{orphan}'"
        )));
    }

    let ws_sha = sha256(text.as_bytes());
    let statement = EstimateStatement {
        statement_id,
        deposit_id,
        effective_date,
        kind,
        snapshot: derived_snapshot(ws_sha, "render"),
        process_inventory,
        price_deck_ref,
        cutoffs,
        ownership_share,
        resource_inclusion,
        qp_relationship,
        item22,
        rows: stmt_rows,
        cp_acts: act_ids.into_iter().collect(),
        mnpi,
        supersedes: None,
    };
    let spec = TableRenderSpec {
        code,
        lane,
        ownership_basis,
        contains_internal_sensitivity,
        metals,
        rounding,
    };
    let table = render_statement_table(&statement, &acts, &spec).map_err(|e| e.to_refusal())?;

    if json {
        let mut out = String::from(
            "{\"command\":\"reserves-check render\",\"reserve_disclosure_claim\":false,\"statement_id\":",
        );
        push_json_str(&mut out, &table.statement_id);
        out.push_str(",\"deposit_id\":");
        push_json_str(&mut out, &table.deposit_id);
        out.push_str(",\"code\":");
        push_json_str(&mut out, table.code.code());
        out.push_str(",\"draft_banner\":");
        match &table.draft_banner {
            Some(b) => push_json_str(&mut out, b),
            None => out.push_str("null"),
        }
        out.push_str(",\"primary_total\":{\"label\":");
        push_json_str(&mut out, &table.primary_total.label);
        out.push_str(",\"tonnes\":");
        push_json_str(&mut out, &table.primary_total.rounded_tonnes);
        out.push_str(",\"metals\":[");
        for (idx, m) in table.primary_total.metals.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"metal\":");
            push_json_str(&mut out, &m.metal);
            out.push_str(",\"unit\":");
            push_json_str(&mut out, m.unit.code());
            out.push_str(",\"amount\":");
            push_json_str(&mut out, &m.rounded_amount);
            out.push_str(",\"grade_gpt\":");
            push_json_str(&mut out, &m.rounded_grade_gpt);
            out.push('}');
        }
        out.push_str("]},\"rows\":");
        let _ = write!(out, "{}", table.rows.len());
        out.push_str(",\"digest\":");
        push_json_str(&mut out, &table.digest.to_hex());
        out.push('}');
        Ok(out)
    } else {
        let mut out = format!(
            "reserves-check render: PASS statement={} deposit={} code={} rows={} digest={}",
            table.statement_id,
            table.deposit_id,
            table.code.code(),
            table.rows.len(),
            table.digest.to_hex()
        );
        if let Some(banner) = &table.draft_banner {
            let _ = write!(out, "\n  banner: {banner}");
        }
        let _ = write!(
            out,
            "\n  {} tonnes={}",
            table.primary_total.label, table.primary_total.rounded_tonnes
        );
        for m in &table.primary_total.metals {
            let _ = write!(
                out,
                " {}={} ({} g/t)",
                m.metal, m.rounded_amount, m.rounded_grade_gpt
            );
        }
        out.push_str("\n  reserve_disclosure_claim=false");
        Ok(out)
    }
}

/// Executes a parsed `xtask reserves-check` subcommand (`BD-222`/`BD-293`/`BD-294`).
pub fn run_reserves_check(
    workspace_root: &Path,
    cmd: &ReservesCheckCommand,
) -> Result<String, Refusal> {
    match cmd {
        ReservesCheckCommand::Rollforward { spec, json } => {
            let text = read_utf8_bounded(&workspace_root.join(spec), "reserves rollforward spec")?;
            run_rollforward(&text, *json)
        }
        ReservesCheckCommand::Ownership { spec, json } => {
            let text = read_utf8_bounded(&workspace_root.join(spec), "reserves ownership spec")?;
            run_ownership(&text, *json)
        }
        ReservesCheckCommand::Render { spec, json } => {
            let text = read_utf8_bounded(&workspace_root.join(spec), "reserves render spec")?;
            run_render(&text, *json)
        }
    }
}
