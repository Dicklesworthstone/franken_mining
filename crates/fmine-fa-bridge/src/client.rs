//! DESIGN (BD-061, BD-215): replay certified activity and submit reviewed single-entry plans through FA.
//! Determinism: Exact for admission and wire validation; the plan reflects the external book snapshot.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fmt;
use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;

use fmine_core::hash::{Digest32, blake3_hash};
use fmine_core::outbox::FaOutboxIntent;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::omf::json::{self, Json};
use fmine_registry::books::{BookRow, LedgerOfRecord};
use fmine_runtime::budget::FaBuild;
use fmine_runtime::process::{ProcessError, run_program_with_timeout};
use fmine_runtime::region::{Cx, FinanceBridgeRegion, Region, RegionKind};

use crate::merkle_fold::{FA_EXTERNAL_SUBLEDGER_FORMAT, FoldedBatch, MAX_DETAIL_BYTES};
use crate::trunk_guard::{TrunkChannel, TrunkPostIntent, plan_trunk_post};

const MAX_INTENT_BYTES: usize = 1 << 20;
pub(crate) const MAX_REPLY_BYTES: usize = 4 << 20;
const MAX_WORKPAPER_REPLY_BYTES: usize = 64 << 10;
// FACT (FA 41363acb, fa-model limits.rs): the entry reserves one citation for the Workpaper.
const MAX_SUPPORTING_DOCUMENTS: usize = 1023;
const FA_DOCUMENT_CHUNK_BYTES: usize = 4096;
const FA_WORKPAPER_KIND: u8 = 21;
pub const EXTERNAL_WORKPAPER_MIME: &str = "application/vnd.franken.subledger-detail.v1";

#[derive(Debug)]
pub enum FaClientError {
    Admission(Refusal),
    InvalidInput(&'static str),
    Process(ProcessError),
    Protocol(&'static str),
    Accounting {
        exit: i64,
        data: Json,
    },
    /// An invocation was attempted without obtaining a verified commit receipt.
    CommitUnconfirmed(Box<FaClientError>),
}

pub use FaClientError as DryRunError;

impl fmt::Display for FaClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Admission(refusal) => write!(f, "{refusal}"),
            Self::InvalidInput(detail) | Self::Protocol(detail) => f.write_str(detail),
            Self::Process(error) => write!(f, "FA subprocess: {error}"),
            Self::Accounting { exit, .. } => write!(f, "FA subprocess returned exit {exit}"),
            Self::CommitUnconfirmed(error) => write!(f, "FA commit unconfirmed: {error}"),
        }
    }
}

impl std::error::Error for FaClientError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::CommitUnconfirmed(error) => Some(error.as_ref()),
            _ => None,
        }
    }
}

/// Local FA daemon endpoint. The caller supplies trusted paths and the executable's build class.
pub struct FaDaemon<'a> {
    executable: &'a Path,
    book_directory: &'a Path,
    token_file: Option<&'a Path>,
    build: FaBuild,
}

impl<'a> FaDaemon<'a> {
    /// Use an operator-issued capability on every request. FA reads and verifies the token file.
    pub fn token_bound(
        executable: &'a Path,
        book_directory: &'a Path,
        token_file: &'a Path,
        build: FaBuild,
    ) -> Result<Self, FaClientError> {
        if !executable.is_absolute() || !book_directory.is_absolute() || !token_file.is_absolute() {
            return Err(FaClientError::InvalidInput(
                "FA requires absolute executable, book and token paths",
            ));
        }
        if book_directory.to_str().is_none() || token_file.to_str().is_none() {
            return Err(FaClientError::InvalidInput(
                "FA requires UTF-8 book and token paths",
            ));
        }
        Ok(Self {
            executable,
            book_directory,
            token_file: Some(token_file),
            build,
        })
    }

    fn default_authority(executable: &'a Path, book_directory: &'a Path) -> Self {
        Self {
            executable,
            book_directory,
            token_file: None,
            build: FaBuild::Debug,
        }
    }

    fn invoke(
        &self,
        mut args: Vec<OsString>,
        input: &[u8],
    ) -> Result<(i64, Vec<u8>), FaClientError> {
        if let Some(token_file) = self.token_file {
            args.extend([OsString::from("--token"), token_file.as_os_str().to_owned()]);
        }
        let result = run_program_with_timeout(
            self.executable,
            &args,
            input,
            MAX_REPLY_BYTES,
            Duration::from_nanos(self.build.post_deadline_ns()),
        )
        .map_err(FaClientError::Process)?;
        let exit = child_exit(&result.output.status, result.input_error.is_some())?;
        Ok((exit, result.output.stdout))
    }
}

/// Independently selected coordinate of a retained native FA certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActivityExpectation<'a> {
    pub native_book: [u8; 16],
    pub period: &'a str,
    pub known_at: u64,
    pub certificate: Digest32,
}

/// Posted account activity in exact USD cents, as replayed by FA.
#[derive(Debug, PartialEq, Eq)]
pub struct ActivityRow {
    pub account: String,
    pub account_type: String,
    pub debit_usd_cents: i128,
    pub credit_usd_cents: i128,
}

/// A checked native reply. The native certificate and exact reply remain available
/// for citation. Account types describe the input and imply no metric mapping.
#[derive(Debug, PartialEq, Eq)]
pub struct CertifiedActivity<'a> {
    scope: ActivityExpectation<'a>,
    rows: Vec<ActivityRow>,
    response: Vec<u8>,
}

impl<'a> CertifiedActivity<'a> {
    #[must_use]
    pub fn scope(&self) -> ActivityExpectation<'a> {
        self.scope
    }

    #[must_use]
    pub fn rows(&self) -> &[ActivityRow] {
        &self.rows
    }

    #[must_use]
    pub fn response_bytes(&self) -> &[u8] {
        &self.response
    }
}

/// Replay an FA-mode book's retained activity certificate. The trusted FA
/// executable checks the certificate and read capability against its ledger.
/// This command does not create a certificate or submit a posting.
pub fn replay_certified_activity<'a>(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    endpoint: &FaDaemon<'_>,
    book: &BookRow,
    expected: ActivityExpectation<'a>,
) -> Result<CertifiedActivity<'a>, FaClientError> {
    validate_target(cx, endpoint.executable, endpoint.book_directory)?;
    if endpoint.token_file.is_none()
        || book.ledger_of_record != LedgerOfRecord::Fa
        || expected.native_book == [0; 16]
        || expected.certificate == Digest32([0; 32])
        || expected.period.trim() != expected.period
        || expected.period.is_empty()
        || expected.period.chars().any(char::is_control)
    {
        return Err(FaClientError::InvalidInput(
            "certified activity requires an FA-mode book, token, period, and independent native certificate coordinate",
        ));
    }
    let (exit, response) = endpoint.invoke(
        vec![
            "--json".into(),
            "replay".into(),
            format!("C:{}", expected.certificate).into(),
            "--book".into(),
            endpoint.book_directory.as_os_str().to_owned(),
        ],
        &[],
    )?;
    let rows = certified_activity_rows(exit, &response, expected)?;
    Ok(CertifiedActivity {
        scope: expected,
        rows,
        response,
    })
}

pub(crate) fn certified_activity_rows(
    exit: i64,
    response: &[u8],
    expected: ActivityExpectation<'_>,
) -> Result<Vec<ActivityRow>, FaClientError> {
    let envelope = checked_reply(exit, response, "trial_balance")?;
    let data = reply_data(&envelope)?;
    let effective = format!("period:{}", expected.period);
    let selector_matches = envelope
        .get("coordinate")
        .and_then(|coordinate| text(coordinate, "effective"))
        == Some(effective.as_str());
    if trunk_head(&envelope, &expected.native_book)? != expected.known_at
        || required_digest(&envelope, "certificate")? != expected.certificate
        || !selector_matches
        || data.get("known_at").and_then(Json::u64) != Some(expected.known_at)
        || !matches!(
            data.get("periods").and_then(Json::as_array),
            Some([period]) if period.as_str() == Some(expected.period)
        )
        || data.get("activity").and_then(Json::as_bool) != Some(true)
        || text(data, "mode") != Some("activity")
        || data.get("effective_through") != Some(&Json::Null)
        || data.get("dimension") != Some(&Json::Null)
        || data.get("balanced").and_then(Json::as_bool) != Some(true)
    {
        return Err(FaClientError::Protocol(
            "FA reply is not the expected certified, whole-book period activity",
        ));
    }
    let rows = data
        .get("rows")
        .and_then(Json::as_array)
        .ok_or(FaClientError::Protocol("FA activity has no account rows"))?;
    let mut accounts = BTreeSet::new();
    let mut total_debits = 0_i128;
    let mut total_credits = 0_i128;
    let mut activity = Vec::with_capacity(rows.len());
    for row in rows {
        let required = |field| {
            text(row, field)
                .filter(|value| !value.trim().is_empty() && !value.chars().any(char::is_control))
                .ok_or(FaClientError::Protocol("invalid FA activity account"))
        };
        let account = required("code")?;
        let account_type = required("type")?;
        let debit = usd_cents(row, "debits")?;
        let credit = usd_cents(row, "credits")?;
        if !accounts.insert(account)
            || debit < 0
            || credit < 0
            || debit.checked_sub(credit) != Some(usd_cents(row, "net")?)
        {
            return Err(FaClientError::Protocol(
                "duplicate FA activity account or inconsistent posted amounts",
            ));
        }
        let overflow = || FaClientError::Protocol("FA activity exceeds exact USD cents");
        total_debits = total_debits.checked_add(debit).ok_or_else(overflow)?;
        total_credits = total_credits.checked_add(credit).ok_or_else(overflow)?;
        activity.push(ActivityRow {
            account: account.into(),
            account_type: account_type.into(),
            debit_usd_cents: debit,
            credit_usd_cents: credit,
        });
    }
    let totals = match data.get("unit_totals").and_then(Json::as_array) {
        Some([]) if rows.is_empty() => (0, 0),
        Some([total]) if text(total, "unit") == Some("USD") => {
            (usd_cents(total, "debits")?, usd_cents(total, "credits")?)
        }
        _ => {
            return Err(FaClientError::Protocol(
                "FA activity must use a single USD unit",
            ));
        }
    };
    if total_debits != total_credits || totals != (total_debits, total_credits) {
        return Err(FaClientError::Protocol(
            "FA activity rows and posted USD totals disagree",
        ));
    }
    Ok(activity)
}

/// DESIGN (bd-ucir). One pinned, unposted USD Original with one leg per
/// account. The external SHA-256 covers both the rendering and the binary plan.
pub(crate) fn draft_rows(
    response: &[u8],
    expected: ActivityExpectation<'_>,
    date: &str,
    key: &str,
) -> Result<Vec<ActivityRow>, FaClientError> {
    let envelope = plan_reply(0, response, expected.period, key)?;
    let data = reply_data(&envelope)?;
    let (_, certificate) = checked_post_plan_digests(data)?;
    let mismatch = || FaClientError::Protocol("not a matching, balanced monthly USD draft");
    let effective = format!("period:{}", expected.period);
    if certificate != expected.certificate
        || trunk_head(&envelope, &expected.native_book)? != expected.known_at
        || envelope
            .get("coordinate")
            .and_then(|c| text(c, "effective"))
            != Some(effective.as_str())
        || data.get("snapshot_seq").and_then(Json::u64) != Some(expected.known_at)
        || text(data, "effective_date") != Some(date)
        || text(data, "class") != Some("Original")
    {
        return Err(mismatch());
    }
    let legs = data
        .get("legs")
        .and_then(Json::as_array)
        .ok_or_else(mismatch)?;
    let mut seen = BTreeSet::new();
    let mut net = 0_i128;
    let mut rows = Vec::new();
    for (i, leg) in legs.iter().enumerate() {
        let account = text(leg, "account").ok_or_else(mismatch)?;
        let cents = usd_cents(leg, "amount")?;
        if cents <= 0
            || account.is_empty()
            || !seen.insert(account)
            || leg.get("ordinal").and_then(Json::u64) != Some(i as u64)
            || !matches!(leg.get("dimensions").and_then(Json::as_array), Some([]))
        {
            return Err(mismatch());
        }
        let (debit, credit) = match text(leg, "side") {
            Some("debit") => (cents, 0),
            Some("credit") => (0, cents),
            _ => return Err(mismatch()),
        };
        net = net.checked_add(debit - credit).ok_or_else(mismatch)?;
        rows.push(ActivityRow {
            account: account.to_owned(),
            account_type: "unposted".into(),
            debit_usd_cents: debit,
            credit_usd_cents: credit,
        });
    }
    if rows.is_empty() || net != 0 {
        return Err(mismatch());
    }
    Ok(rows)
}

fn usd_cents(row: &Json, field: &str) -> Result<i128, FaClientError> {
    let parse = || {
        let value = text(row, field)?.strip_suffix(" USD")?;
        let (whole, fraction) = value.split_once('.')?;
        let digits = whole.strip_prefix('-').unwrap_or(whole);
        if digits.is_empty()
            || !digits.bytes().all(|byte| byte.is_ascii_digit())
            || fraction.len() != 2
            || !fraction.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        format!("{whole}{fraction}").parse().ok()
    };
    parse().ok_or(FaClientError::Protocol(
        "FA amount is not exact unversioned USD cents",
    ))
}

/// Exact FA-native document ready for a controller to retain and arrange independent review.
#[derive(Debug, PartialEq, Eq)]
pub struct PreparedExternalWorkpaper {
    source_batch_digest: Digest32,
    idempotency_key: String,
    effective_date: String,
    document_oid: Digest32,
    document_commit: Digest32,
    bytes: Vec<u8>,
}

impl PreparedExternalWorkpaper {
    #[must_use]
    pub fn source_batch_digest(&self) -> Digest32 {
        self.source_batch_digest
    }

    #[must_use]
    pub fn idempotency_key(&self) -> &str {
        &self.idempotency_key
    }

    #[must_use]
    pub fn document_oid(&self) -> Digest32 {
        self.document_oid
    }

    #[must_use]
    pub fn document_commit(&self) -> Digest32 {
        self.document_commit
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Build a deterministic FA PostEntry snapshot citing this exact Workpaper and explicit
    /// supporting documents. FA resolves those references and checks the Workpaper review at plan time.
    pub fn post_intent(
        &self,
        book: &BookRow,
        supporting_documents: &[Digest32],
    ) -> Result<ExternalPostIntent, FaClientError> {
        let period = external_slot_period(book, &self.idempotency_key)?;
        if supporting_documents.is_empty() || supporting_documents.len() > MAX_SUPPORTING_DOCUMENTS
        {
            return Err(FaClientError::InvalidInput(
                "external-subledger intent needs 1 through 1023 supporting document OIDs",
            ));
        }
        let mut evidence = BTreeSet::new();
        for &oid in supporting_documents {
            if oid == self.document_oid || oid == Digest32::default() || !evidence.insert(oid) {
                return Err(FaClientError::InvalidInput(
                    "supporting document OIDs must be unique, nonzero and distinct from the Workpaper",
                ));
            }
        }
        let evidence = evidence
            .iter()
            .map(|oid| format!("\"D:{oid}\""))
            .collect::<Vec<_>>()
            .join(",");
        // The verified key and ISO date admit no JSON delimiters. OIDs render as lowercase hex.
        let json = format!(
            r#"{{"class":"Original","effective_date":"{}","idempotency_key":"{}","external_subledger":"D:{}","evidence":[{evidence}]}}"#,
            self.effective_date, self.idempotency_key, self.document_oid
        );
        Ok(ExternalPostIntent {
            trunk: TrunkPostIntent {
                book_id: book.book_id.clone(),
                period: period.to_string(),
                idempotency_key: self.idempotency_key.clone(),
                intent_path: "-".to_string(),
                workpaper_digest: self.source_batch_digest.0,
            },
            native_book: *native_workpaper_book(&self.bytes).ok_or(FaClientError::Protocol(
                "prepared Workpaper has no native book identity",
            ))?,
            effective_date: self.effective_date.clone(),
            json,
        })
    }
}

/// The exact single-entry intent bytes and their bound FrankenMining posting metadata.
#[derive(Debug, PartialEq, Eq)]
pub struct ExternalPostIntent {
    trunk: TrunkPostIntent,
    native_book: [u8; 16],
    effective_date: String,
    json: String,
}

/// Read-only observation at a particular FA trunk head.
#[derive(Debug, PartialEq, Eq)]
pub struct EntryReadback {
    pub entry_vid: u128,
    pub known_at: u64,
    /// Same proposal observed at this VID, if present.
    pub entry: Option<MatchingEntry>,
}

/// FA's checked entry digest and recorded sequence. A matching proposal does not prove
/// which invocation or plan certificate wrote the entry.
#[derive(Debug, PartialEq, Eq)]
pub struct MatchingEntry {
    pub entry_digest: Digest32,
    pub recorded_at: u64,
}

/// A checked acknowledgement from the trusted FA invocation of one exact Original plan.
#[derive(Debug, PartialEq, Eq)]
pub struct CommitReceipt {
    pub entry_vid: u128,
    pub entry: MatchingEntry,
    pub plan_digest: Digest32,
    pub certificate_digest: Digest32,
    pub known_at: u64,
    pub already_recorded: bool,
}

impl ExternalPostIntent {
    pub(crate) fn outbox_frame<'a>(
        &'a self,
        book: &'a BookRow,
    ) -> Result<FaOutboxIntent<'a>, FaClientError> {
        external_slot_period(book, &self.trunk.idempotency_key)?;
        plan_trunk_post(book, TrunkChannel::BridgePost, &self.trunk)
            .map_err(FaClientError::Admission)?;
        Ok(FaOutboxIntent {
            book: &book.book_id,
            site: &book.site,
            legal_entity: &book.legal_entity,
            period: &self.trunk.period,
            key: &self.trunk.idempotency_key,
            date: &self.effective_date,
            native_book: self.native_book,
            workpaper_digest: self.trunk.workpaper_digest,
            json: &self.json,
        })
    }

    pub(crate) fn from_outbox_frame(
        book: &BookRow,
        key: &str,
        record: FaOutboxIntent<'_>,
    ) -> Result<Self, FaClientError> {
        let period = external_slot_period(book, key)?;
        if record.book != book.book_id
            || record.site != book.site
            || record.legal_entity != book.legal_entity
            || record.key != key
            || record.period != period
        {
            return Err(FaClientError::Admission(Refusal::new(
                RefusalCode::BasisMismatch105,
                "signed outbox intent disagrees with its registered book or slot",
            )));
        }
        let json = json::parse(record.json.as_bytes())
            .map_err(|_| FaClientError::InvalidInput("invalid signed outbox intent JSON"))?;
        if text(&json, "idempotency_key") != Some(key)
            || text(&json, "class") != Some("Original")
            || text(&json, "effective_date") != Some(record.date)
            || json.get("intents").is_some()
            || !text(&json, "external_subledger")
                .and_then(|value| value.strip_prefix("D:"))
                .is_some_and(|oid| decode_hex(oid, 32).is_some())
        {
            return Err(FaClientError::InvalidInput(
                "signed outbox draft disagrees with its Original intent",
            ));
        }
        let trunk = TrunkPostIntent {
            book_id: record.book.into(),
            period: record.period.into(),
            idempotency_key: record.key.into(),
            intent_path: "-".into(),
            workpaper_digest: record.workpaper_digest,
        };
        plan_trunk_post(book, TrunkChannel::BridgePost, &trunk)
            .map_err(FaClientError::Admission)?;
        Ok(Self {
            trunk,
            native_book: record.native_book,
            effective_date: record.date.into(),
            json: record.json.into(),
        })
    }

    #[must_use]
    pub fn trunk(&self) -> &TrunkPostIntent {
        &self.trunk
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        self.json.as_bytes()
    }

    /// Ask FA to plan the exact snapshot through fad. The book must already retain the
    /// Workpaper and its independent review. FA remains the authority on this evidence.
    pub fn dry_run(
        &self,
        cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
        executable: &Path,
        book_directory: &Path,
        book: &BookRow,
    ) -> Result<DryRunPlan, FaClientError> {
        self.dry_run_via(
            cx,
            &FaDaemon::default_authority(executable, book_directory),
            book,
        )
    }

    /// Ask the explicitly configured daemon to plan this exact Workpaper intent.
    pub fn dry_run_via(
        &self,
        cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
        daemon: &FaDaemon<'_>,
        book: &BookRow,
    ) -> Result<DryRunPlan, FaClientError> {
        external_slot_period(book, &self.trunk.idempotency_key)?;
        daemon.dry_run(
            cx,
            book,
            TrunkChannel::BridgePost,
            &self.trunk,
            self.as_bytes(),
        )
    }

    /// Read FA's entry at the VID derived from this exact draft and its admitted plan.
    /// An absent observation is at one trunk head. It carries no authorization to retry a write.
    pub fn read_back(
        &self,
        cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
        executable: &Path,
        book_directory: &Path,
        book: &BookRow,
        plan: &DryRunPlan,
    ) -> Result<EntryReadback, FaClientError> {
        self.read_back_via(
            cx,
            &FaDaemon::default_authority(executable, book_directory),
            book,
            plan,
        )
    }

    /// Look up the admitted proposal using the configured daemon's read authority.
    pub fn read_back_via(
        &self,
        cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
        daemon: &FaDaemon<'_>,
        book: &BookRow,
        plan: &DryRunPlan,
    ) -> Result<EntryReadback, FaClientError> {
        external_slot_period(book, &self.trunk.idempotency_key)?;
        validate_target(cx, daemon.executable, daemon.book_directory)?;
        let target = self.entry_lookup(plan)?;
        let args = vec![
            OsString::from("--json"),
            OsString::from("entry"),
            OsString::from("show"),
            OsString::from(format!("{:032x}", target.vid)),
            OsString::from("--book"),
            daemon.book_directory.as_os_str().to_owned(),
            OsString::from("--via"),
            OsString::from("fad"),
        ];
        let (exit, stdout) = daemon.invoke(args, &[])?;
        self.entry_reply(exit, &stdout, &target)
    }

    /// Restore a retained Original plan for receipt checks or readback after restart.
    /// The expected digest comes from independently trusted checkpoint state.
    pub fn restore_plan(
        &self,
        book: &BookRow,
        response: &[u8],
        expected_checkpoint: Digest32,
    ) -> Result<DryRunPlan, FaClientError> {
        external_slot_period(book, &self.trunk.idempotency_key)?;
        if response.len() > MAX_REPLY_BYTES {
            return Err(FaClientError::Protocol(
                "retained FA plan exceeds the reply byte limit",
            ));
        }
        let intent_snapshot_digest = blake3_hash(self.as_bytes());
        if plan_checkpoint_digest(intent_snapshot_digest, response) != expected_checkpoint {
            return Err(FaClientError::Admission(Refusal::new(
                RefusalCode::DigestMismatch505,
                "retained FA plan or exact intent disagrees with the checkpoint",
            )));
        }
        let envelope = plan_reply(0, response, &self.trunk.period, &self.trunk.idempotency_key)?;
        checked_post_plan_digests(reply_data(&envelope)?)?;
        let plan = DryRunPlan {
            envelope,
            intent_snapshot_digest,
            response: response.to_vec(),
        };
        self.entry_lookup(&plan)?;
        Ok(plan)
    }

    /// Submit one reviewed Original plan through an explicitly token-bound daemon.
    /// The caller supplies the checkpoint approved by the finance reviewer. FA checks the
    /// issued token, the plan's authentication, and the book and trunk identity at commit.
    /// After an unconfirmed result, reconcile the exact plan by readback. No retry is attempted.
    pub fn commit_reviewed_via(
        &self,
        cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
        daemon: &FaDaemon<'_>,
        book: &BookRow,
        plan: &DryRunPlan,
        approved_checkpoint: Digest32,
    ) -> Result<CommitReceipt, FaClientError> {
        external_slot_period(book, &self.trunk.idempotency_key)?;
        validate_target(cx, daemon.executable, daemon.book_directory)?;
        if daemon.token_file.is_none() {
            return Err(FaClientError::InvalidInput(
                "FA commit requires an explicitly issued capability token",
            ));
        }
        if plan.checkpoint_digest() != approved_checkpoint {
            return Err(FaClientError::Admission(Refusal::new(
                RefusalCode::DigestMismatch505,
                "FA commit plan disagrees with the reviewed checkpoint",
            )));
        }
        self.entry_lookup(plan)?;
        let data = reply_data(plan.envelope())?;
        checked_post_plan_digests(data)?;
        let bytes =
            text(data, "bytes").ok_or(FaClientError::Protocol("FA plan has no canonical bytes"))?;
        // FACT (FA 41363acb, fa-cli `read_post_plan`): stdin accepts complete plan hex.
        let args = vec![
            OsString::from("--json"),
            OsString::from("commit"),
            OsString::from("--book"),
            daemon.book_directory.as_os_str().to_owned(),
            OsString::from("--via"),
            OsString::from("fad"),
            OsString::from("--plan"),
            OsString::from("-"),
        ];
        daemon
            .invoke(args, bytes.as_bytes())
            .and_then(|(exit, stdout)| self.check_commit_receipt(plan, exit, &stdout))
            .map_err(|error| FaClientError::CommitUnconfirmed(Box::new(error)))
    }

    /// Check a complete FA commit acknowledgement supplied by the finance runner.
    /// The caller is responsible for capturing the exit status and stdout from its trusted FA.
    pub fn check_commit_receipt(
        &self,
        plan: &DryRunPlan,
        exit: i64,
        stdout: &[u8],
    ) -> Result<CommitReceipt, FaClientError> {
        if stdout.len() > MAX_REPLY_BYTES {
            return Err(FaClientError::Protocol(
                "FA commit reply exceeds the byte limit",
            ));
        }
        let target = self.entry_lookup(plan)?;
        let envelope = checked_reply(exit, stdout, "plan_committed")?;
        let data = reply_data(&envelope)?;
        let known_at = trunk_head(&envelope, &self.native_book)?;
        let (plan_digest, certificate_digest) =
            checked_post_plan_digests(reply_data(plan.envelope())?)?;
        if text(data, "vid") != Some(format!("{:032x}", target.vid).as_str())
            || required_digest(data, "plan_digest")? != plan_digest
            || required_digest(data, "certificate_digest")? != certificate_digest
        {
            return Err(FaClientError::Admission(Refusal::new(
                RefusalCode::DigestMismatch505,
                "FA commit receipt refers to a different entry, plan or certificate",
            )));
        }
        let already_recorded =
            data.get("already_recorded")
                .and_then(Json::as_bool)
                .ok_or(FaClientError::Protocol(
                    "FA commit reply lacks its replay flag",
                ))?;
        // FACT (FA 41363acb, fa-cli cli.rs). The first commit names its period.
        // An exact replay has no new period effect and reports null.
        let period_matches = if already_recorded {
            data.get("period") == Some(&Json::Null)
        } else {
            text(data, "period") == Some(self.trunk.period.as_str())
        };
        let recorded_at = data
            .get("recorded_at")
            .and_then(Json::u64)
            .filter(|&seq| target.snapshot < seq && seq <= known_at)
            .ok_or(FaClientError::Protocol(
                "FA commit has no valid recorded sequence",
            ))?;
        if !period_matches {
            return Err(FaClientError::Protocol(
                "FA commit period disagrees with the plan or replay flag",
            ));
        }
        Ok(CommitReceipt {
            entry_vid: target.vid,
            entry: MatchingEntry {
                entry_digest: required_digest(data, "entry_digest")?,
                recorded_at,
            },
            plan_digest,
            certificate_digest,
            known_at,
            already_recorded,
        })
    }

    fn entry_lookup(&self, plan: &DryRunPlan) -> Result<EntryLookup, FaClientError> {
        if plan.intent_snapshot_digest != blake3_hash(self.as_bytes()) {
            return Err(FaClientError::Admission(Refusal::new(
                RefusalCode::DigestMismatch505,
                "FA plan was obtained for a different intent snapshot",
            )));
        }
        let data = reply_data(plan.envelope())?;
        let Some(snapshot) = data.get("snapshot_seq").and_then(Json::u64) else {
            return Err(FaClientError::Protocol(
                "FA plan lacks its snapshot sequence",
            ));
        };
        if trunk_head(plan.envelope(), &self.native_book)? != snapshot
            || text(data, "class") != Some("Original")
            || text(data, "effective_date") != Some(self.effective_date.as_str())
            || text(data, "period") != Some(self.trunk.period.as_str())
        {
            return Err(FaClientError::Protocol(
                "FA plan book, class, date or snapshot disagrees with the Original draft",
            ));
        }
        let principal = text(data, "principal")
            .and_then(|value| decode_hex(value, 16))
            .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
            .map(u128::from_be_bytes)
            .ok_or(FaClientError::Protocol("FA plan lacks its principal VID"))?;
        Ok(EntryLookup {
            vid: original_entry_vid(&self.native_book, principal, &self.trunk.idempotency_key),
            proposal_digest: required_digest(data, "proposal_digest")?,
            snapshot,
        })
    }

    fn entry_reply(
        &self,
        exit: i64,
        stdout: &[u8],
        target: &EntryLookup,
    ) -> Result<EntryReadback, FaClientError> {
        let envelope = checked_reply(exit, stdout, "entry")?;
        let known_at = trunk_head(&envelope, &self.native_book)?;
        let data = reply_data(&envelope)?;
        if text(data, "vid") != Some(format!("{:032x}", target.vid).as_str())
            || known_at < target.snapshot
        {
            return Err(FaClientError::Protocol(
                "FA entry VID or read head disagrees with the query",
            ));
        }
        let entry = match data.get("found").and_then(Json::as_bool) {
            Some(false) => None,
            Some(true) => {
                if required_digest(data, "proposal_digest")? != target.proposal_digest
                    || text(data, "class") != Some("Original")
                    || text(data, "effective_date") != Some(self.effective_date.as_str())
                {
                    return Err(FaClientError::Admission(Refusal::new(
                        RefusalCode::DigestMismatch505,
                        "the FA entry identity is occupied by a different proposal",
                    )));
                }
                let recorded_at = data
                    .get("recorded_at")
                    .and_then(Json::u64)
                    .filter(|&seq| seq > 0 && seq <= known_at)
                    .ok_or(FaClientError::Protocol(
                        "FA entry has no valid recorded sequence",
                    ))?;
                Some(MatchingEntry {
                    entry_digest: required_digest(data, "entry_digest")?,
                    recorded_at,
                })
            }
            None => {
                return Err(FaClientError::Protocol(
                    "FA entry reply lacks the found flag",
                ));
            }
        };
        Ok(EntryReadback {
            entry_vid: target.vid,
            known_at,
            entry,
        })
    }
}

struct EntryLookup {
    vid: u128,
    proposal_digest: Digest32,
    snapshot: u64,
}

// FACT (FA 41363acb, fa-journal plan.rs and fa-model ids.rs). This identity law is for an
// Original entry. Reversals and resolutions use different domains.
fn original_entry_vid(book: &[u8; 16], principal: u128, key: &str) -> u128 {
    let digest = blake3_hash(
        &[
            b"fa:vid:entry:v1".as_slice(),
            &16u32.to_le_bytes(),
            book,
            &16u32.to_le_bytes(),
            &principal.to_le_bytes(),
            &(key.len() as u32).to_le_bytes(),
            key.as_bytes(),
        ]
        .concat(),
    );
    let mut low = [0; 16];
    low.copy_from_slice(&digest.as_bytes()[..16]);
    u128::from_le_bytes(low)
}

fn trunk_head(envelope: &Json, book: &[u8; 16]) -> Result<u64, FaClientError> {
    let Some(coordinate) = envelope.get("coordinate") else {
        return Err(FaClientError::Protocol("FA reply has no book coordinate"));
    };
    if text(envelope, "book")
        .and_then(|value| decode_hex(value, 16))
        .as_deref()
        != Some(book.as_slice())
        || text(coordinate, "branch") != Some("trunk")
    {
        return Err(FaClientError::Protocol(
            "FA reply is for a different book or branch",
        ));
    }
    coordinate
        .get("known_at")
        .and_then(Json::u64)
        .ok_or(FaClientError::Protocol(
            "FA reply has no trunk head sequence",
        ))
}

fn required_digest(data: &Json, field: &str) -> Result<Digest32, FaClientError> {
    text(data, field)
        .and_then(|value| decode_hex(value, 32))
        .and_then(|bytes| bytes.try_into().ok())
        .map(Digest32)
        .ok_or(FaClientError::Protocol("FA reply lacks a required digest"))
}

fn checked_post_plan_digests(data: &Json) -> Result<(Digest32, Digest32), FaClientError> {
    let bytes = text(data, "bytes")
        .and_then(|hex| decode_hex(hex, hex.len() / 2))
        .ok_or(FaClientError::Protocol("FA plan has no canonical bytes"))?;
    let certificate = post_plan_certificate(&bytes)
        .ok_or(FaClientError::Protocol("FA plan has invalid v1 framing"))?;
    // FACT (FA 41363acb, fa-intents lib.rs and fa-model ids.rs). The two digests
    // hash separately length-prefixed binary artifacts in distinct domains.
    let digest = |domain: &[u8], artifact: &[u8]| {
        blake3_hash(&[domain, &(artifact.len() as u32).to_le_bytes(), artifact].concat())
    };
    let plan_digest = digest(b"fa:post-plan:v1", &bytes);
    let certificate_digest = digest(b"fa:post-plan-certificate:v1", certificate);
    if required_digest(data, "plan_digest")? != plan_digest
        || required_digest(data, "certificate_digest")? != certificate_digest
    {
        return Err(FaClientError::Admission(Refusal::new(
            RefusalCode::DigestMismatch505,
            "FA plan or certificate digest disagrees with its canonical bytes",
        )));
    }
    Ok((plan_digest, certificate_digest))
}

fn post_plan_certificate(bytes: &[u8]) -> Option<&[u8]> {
    // FACT (FA 41363acb, fa-intents lib.rs). A v1 PostPlan is a header and three
    // framed values for the intent, prepared entry and certificate, in order.
    let mut remaining = bytes.strip_prefix(b"FA-POST-PLAN\0\x01\0\0\0")?;
    let mut field: &[u8] = &[];
    for _ in 0..3 {
        let (size, payload) = remaining.split_first_chunk::<4>()?;
        (field, remaining) = payload.split_at_checked(u32::from_le_bytes(*size) as usize)?;
        if field.is_empty() {
            return None;
        }
    }
    (remaining.is_empty() && field.starts_with(b"FA-POST-CERT\0\x01\0\0\0")).then_some(field)
}

/// Translate one verified external-subledger part into the pinned FA Workpaper format.
/// The caller supplies the trusted association between the registry row and local book path.
pub fn prepare_external_workpaper(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    executable: &Path,
    book_directory: &Path,
    book: &BookRow,
    batch: &FoldedBatch,
) -> Result<PreparedExternalWorkpaper, FaClientError> {
    external_slot_period(book, &batch.idempotency_key)?;
    if batch.idempotency_key != batch.batch_key {
        return Err(FaClientError::Admission(Refusal::new(
            RefusalCode::BasisMismatch105,
            "external-subledger batch key must match its posting idempotency key",
        )));
    }
    validate_target(cx, executable, book_directory)?;
    let input = batch
        .to_fa_subledger_json()
        .map_err(FaClientError::Admission)?;
    let args = [
        OsString::from("--json"),
        OsString::from("subledger"),
        OsString::from("detail"),
        OsString::from("--book"),
        book_directory.as_os_str().to_owned(),
        OsString::from("--input"),
        OsString::from("-"),
    ];
    let result = run_program_with_timeout(
        executable,
        &args,
        input.as_bytes(),
        MAX_WORKPAPER_REPLY_BYTES,
        Duration::from_nanos(FaBuild::Debug.post_deadline_ns()),
    )
    .map_err(FaClientError::Process)?;
    let exit = child_exit(&result.output.status, result.input_error.is_some())?;
    workpaper_reply(exit, &result.output.stdout, batch)
}

pub(crate) fn external_slot_period<'a>(
    book: &BookRow,
    idempotency_key: &'a str,
) -> Result<&'a str, FaClientError> {
    if book.ledger_of_record != LedgerOfRecord::Fa {
        return Err(FaClientError::Admission(Refusal::new(
            RefusalCode::Conservation101,
            "rule I3: external-subledger bridge requires an FA-mode book",
        )));
    }
    let mut key = idempotency_key.split(':');
    let scope_matches = [
        "fmine1",
        book.book_id.as_str(),
        "extsub",
        book.site.as_str(),
    ]
    .into_iter()
    .all(|field| key.next() == Some(field));
    let family = key.next().filter(|family| !family.is_empty());
    let period = key.next().filter(|period| !period.is_empty());
    let generation_valid = key
        .next()
        .and_then(|generation| generation.strip_prefix('g'))
        .is_some_and(|generation| {
            generation
                .parse::<u32>()
                .is_ok_and(|value| generation == value.to_string())
        });
    if let Some(period) = period
        && scope_matches
        && family.is_some()
        && generation_valid
        && key.next().is_none()
    {
        return Ok(period);
    }
    Err(FaClientError::Admission(Refusal::new(
        RefusalCode::BasisMismatch105,
        "external-subledger workpaper key disagrees with the registered book or site",
    )))
}

fn workpaper_reply(
    exit: i64,
    stdout: &[u8],
    batch: &FoldedBatch,
) -> Result<PreparedExternalWorkpaper, FaClientError> {
    let envelope = checked_reply(exit, stdout, "external_subledger_detail")?;
    let data = reply_data(&envelope)?;
    if text(data, "feed") != Some(batch.feed.as_str())
        || text(data, "batch_key") != Some(batch.batch_key.as_str())
        || text(data, "effective_date") != Some(batch.effective_date.as_str())
        || text(data, "kind") != Some("Workpaper")
        || text(data, "mime") != Some(EXTERNAL_WORKPAPER_MIME)
        || data.get("detail_rows").and_then(Json::u64) != Some(batch.rows.len() as u64)
        || data.get("summary_legs").and_then(Json::u64) != Some(batch.summary_legs.len() as u64)
    {
        return Err(FaClientError::Protocol(
            "FA detail reply disagrees with the folded batch",
        ));
    }
    let bytes = text(data, "bytes")
        .and_then(|hex| decode_hex(hex, batch.fa_wire_bytes))
        .filter(|bytes| bytes.len() <= MAX_DETAIL_BYTES)
        .ok_or(FaClientError::Protocol("invalid FA Workpaper bytes"))?;
    if matching_detail_rows(&bytes, batch).is_none() {
        return Err(FaClientError::Protocol(
            "FA Workpaper row identity, side or minor units disagree with the folded batch",
        ));
    }
    let (document_oid, document_commit) = workpaper_identity(&bytes).ok_or(
        FaClientError::Protocol("invalid native FA Workpaper identity inputs"),
    )?;
    if text(data, "document_oid") != Some(document_oid.to_hex().as_str())
        || text(data, "doc_commit") != Some(document_commit.to_hex().as_str())
    {
        return Err(FaClientError::Protocol(
            "FA Workpaper document identity does not commit to the returned bytes",
        ));
    }
    Ok(PreparedExternalWorkpaper {
        source_batch_digest: batch.batch_digest,
        idempotency_key: batch.idempotency_key.clone(),
        effective_date: batch.effective_date.clone(),
        document_oid,
        document_commit,
        bytes,
    })
}

// FACT (FA 41363acb, fa-journal evidence.rs and fa-model ids.rs). Native detail fits at
// most two evidence chunks. The OID binds the Workpaper commitment to the native book ID.
fn workpaper_identity(bytes: &[u8]) -> Option<(Digest32, Digest32)> {
    if bytes.len() > MAX_DETAIL_BYTES {
        return None;
    }
    let book = native_workpaper_book(bytes)?;
    let mut leaves = bytes
        .chunks(FA_DOCUMENT_CHUNK_BYTES)
        .enumerate()
        .map(|(index, chunk)| {
            blake3_hash(
                &[
                    b"fa:doc:leaf:v1".as_slice(),
                    &(index as u64).to_le_bytes(),
                    &(chunk.len() as u64).to_le_bytes(),
                    chunk,
                ]
                .concat(),
            )
        });
    let first = leaves.next()?;
    let root = leaves.next().map_or(first, |second| {
        blake3_hash(
            &[
                b"fa:doc:node:v1".as_slice(),
                first.as_bytes(),
                second.as_bytes(),
            ]
            .concat(),
        )
    });
    let commitment = blake3_hash(
        &[
            b"fa:doc:v1".as_slice(),
            &[FA_WORKPAPER_KIND],
            &(bytes.len() as u64).to_le_bytes(),
            root.as_bytes(),
        ]
        .concat(),
    );
    let oid = blake3_hash(
        &[
            b"fa:oid:document:v1".as_slice(),
            &16u32.to_le_bytes(),
            book,
            &32u32.to_le_bytes(),
            commitment.as_bytes(),
        ]
        .concat(),
    );
    Some((oid, commitment))
}

fn native_workpaper_book(bytes: &[u8]) -> Option<&[u8; 16]> {
    bytes
        .strip_prefix(FA_EXTERNAL_SUBLEDGER_FORMAT.as_bytes())?
        .first_chunk()
}

fn decode_hex(value: &str, len: usize) -> Option<Vec<u8>> {
    if value.len() != len.checked_mul(2)? {
        return None;
    }
    fn nibble(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            _ => None,
        }
    }
    let (pairs, _) = value.as_bytes().as_chunks::<2>();
    pairs
        .iter()
        .map(|&[high, low]| Some((nibble(high)? << 4) | nibble(low)?))
        .collect()
}

fn matching_detail_rows(bytes: &[u8], batch: &FoldedBatch) -> Option<()> {
    // FACT (FA 41363acb, fa-journal external_subledger.rs): FA resolves the book, account,
    // unit and dimension value IDs. Each known source digest, posting side and exact
    // mantissa must survive that translation, including the book's unit-scale lookup.
    let mut bytes = bytes
        .strip_prefix(FA_EXTERNAL_SUBLEDGER_FORMAT.as_bytes())?
        .get(16..)?;
    for value in [&batch.feed, &batch.batch_key] {
        bytes = bytes
            .strip_prefix(&u32::try_from(value.len()).ok()?.to_le_bytes())?
            .strip_prefix(value.as_bytes())?;
    }
    bytes = bytes
        .get(4..)?
        .strip_prefix(&u32::try_from(batch.rows.len()).ok()?.to_le_bytes())?;
    for row in &batch.rows {
        bytes = bytes
            .strip_prefix(row.source_digest.as_bytes())?
            .get(16..)?
            .strip_prefix(&[row.key.side.tag()])?
            .get(4..)?
            .strip_prefix(&row.amount_minor.to_le_bytes())?
            .strip_prefix(&u32::try_from(row.key.dimensions.len()).ok()?.to_le_bytes())?;
        for dimension in &row.key.dimensions {
            bytes = bytes
                .strip_prefix(&dimension.kind_id.to_le_bytes())?
                .get(16..)?;
        }
    }
    bytes.is_empty().then_some(())
}

/// The checked `plan` envelope. Its data includes FA's canonical plan bytes in hex.
#[derive(Debug)]
pub struct DryRunPlan {
    envelope: Json,
    intent_snapshot_digest: Digest32,
    response: Vec<u8>,
}

impl DryRunPlan {
    #[must_use]
    pub fn envelope(&self) -> &Json {
        &self.envelope
    }

    /// Exact FA stdout for retention alongside the reviewed intent.
    #[must_use]
    pub fn response_bytes(&self) -> &[u8] {
        &self.response
    }

    /// Bind the intent and exact response for an independently trusted checkpoint.
    #[must_use]
    pub fn checkpoint_digest(&self) -> Digest32 {
        plan_checkpoint_digest(self.intent_snapshot_digest, self.response_bytes())
    }
}

fn plan_checkpoint_digest(intent: Digest32, response: &[u8]) -> Digest32 {
    blake3_hash(
        &[
            b"fmine:fa-dry-run-checkpoint:v1".as_slice(),
            intent.as_bytes(),
            blake3_hash(response).as_bytes(),
        ]
        .concat(),
    )
}

/// Ask FA to admit an exact intent snapshot. The caller supplies the trusted local executable and
/// local book directory for the selected book. No flags for closing or committing a book are exposed.
pub fn dry_run(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    executable: &Path,
    book_directory: &Path,
    book: &BookRow,
    channel: TrunkChannel,
    intent: &TrunkPostIntent,
    intent_json: &[u8],
) -> Result<DryRunPlan, DryRunError> {
    FaDaemon::default_authority(executable, book_directory).dry_run(
        cx,
        book,
        channel,
        intent,
        intent_json,
    )
}

impl FaDaemon<'_> {
    /// Request a single-entry plan through the configured daemon.
    pub fn dry_run(
        &self,
        cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
        book: &BookRow,
        channel: TrunkChannel,
        intent: &TrunkPostIntent,
        intent_json: &[u8],
    ) -> Result<DryRunPlan, DryRunError> {
        let admitted = plan_trunk_post(book, channel, intent).map_err(DryRunError::Admission)?;
        validate_target(cx, self.executable, self.book_directory)?;
        if intent_json.len() > MAX_INTENT_BYTES {
            return Err(DryRunError::InvalidInput(
                "FA dry-run intent exceeds the input byte limit",
            ));
        }
        let parsed = json::parse(intent_json)
            .map_err(|_| DryRunError::InvalidInput("FA dry-run intent is invalid JSON"))?;
        if parsed.get("intents").is_some()
            || text(&parsed, "idempotency_key") != Some(admitted.idempotency_key.as_str())
        {
            return Err(DryRunError::InvalidInput(
                "FA dry run needs one intent with the admitted idempotency key",
            ));
        }
        let args = vec![
            OsString::from("--json"),
            OsString::from("post"),
            OsString::from("--book"),
            self.book_directory.as_os_str().to_owned(),
            OsString::from("--via"),
            OsString::from("fad"),
            OsString::from("--intent"),
            OsString::from("-"),
            OsString::from("--dry-run"),
        ];
        let (exit, stdout) = self.invoke(args, intent_json)?;
        let envelope = plan_reply(exit, &stdout, &intent.period, &admitted.idempotency_key)?;
        Ok(DryRunPlan {
            envelope,
            intent_snapshot_digest: blake3_hash(intent_json),
            response: stdout,
        })
    }
}

fn validate_target(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    executable: &Path,
    book_directory: &Path,
) -> Result<(), FaClientError> {
    if cx.region() != RegionKind::FinanceBridge
        || !executable.is_absolute()
        || !book_directory.is_absolute()
    {
        return Err(FaClientError::InvalidInput(
            "FA requires the finance region and explicit absolute executable and book paths",
        ));
    }
    Ok(())
}

fn child_exit(status: &ExitStatus, incomplete_input: bool) -> Result<i64, FaClientError> {
    let exit = status.code().map(i64::from).ok_or(FaClientError::Protocol(
        "FA child terminated without an exit code",
    ))?;
    if exit == 0 && incomplete_input {
        return Err(FaClientError::Protocol(
            "FA did not consume the complete input",
        ));
    }
    Ok(exit)
}

fn text<'a>(value: &'a Json, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Json::as_str)
}

fn reply_data(envelope: &Json) -> Result<&Json, FaClientError> {
    envelope
        .get("data")
        .filter(|data| data.as_object().is_some())
        .ok_or(FaClientError::Protocol("FA envelope has no data object"))
}

fn checked_reply(exit: i64, stdout: &[u8], expected_event: &str) -> Result<Json, FaClientError> {
    let stdout =
        std::str::from_utf8(stdout).map_err(|_| DryRunError::Protocol("FA output is not UTF-8"))?;
    let mut lines = stdout.lines();
    let line = lines
        .next()
        .filter(|_| lines.next().is_none())
        .ok_or(DryRunError::Protocol(
            "FA requires exactly one NDJSON reply line",
        ))?;
    let envelope = json::parse(line.as_bytes())
        .map_err(|_| DryRunError::Protocol("invalid FA envelope JSON"))?;
    let data = reply_data(&envelope)?;
    if envelope.get("v").and_then(Json::u64) != Some(1) {
        return Err(DryRunError::Protocol("unsupported FA envelope version"));
    }
    let event = text(&envelope, "event");
    if (2..=8).contains(&exit)
        && event == Some("error")
        && data.get("exit").and_then(Json::i64) == Some(exit)
    {
        return Err(DryRunError::Accounting {
            exit,
            data: data.clone(),
        });
    }
    if exit != 0 || event != Some(expected_event) {
        return Err(DryRunError::Protocol(
            "FA exit status and event disagree with the requested operation",
        ));
    }
    Ok(envelope)
}

fn plan_reply(exit: i64, stdout: &[u8], period: &str, key: &str) -> Result<Json, DryRunError> {
    let envelope = checked_reply(exit, stdout, "plan")?;
    let data = reply_data(&envelope)?;
    let digits = b"0123456789abcdef";
    let encoded_key = key.bytes().flat_map(|byte| {
        [
            digits[usize::from(byte >> 4)],
            digits[usize::from(byte & 15)],
        ]
    });
    if text(data, "intent_kind") != Some("PostEntry")
        || text(data, "period") != Some(period)
        || !text(data, "idempotency_key").is_some_and(|key| key.bytes().eq(encoded_key))
        || !text(data, "bytes").is_some_and(|bytes| {
            !bytes.is_empty()
                && bytes.len().is_multiple_of(2)
                && bytes.bytes().all(|byte| digits.contains(&byte))
        })
    {
        return Err(DryRunError::Protocol(
            "FA plan is missing canonical bytes or does not match the admitted period and key",
        ));
    }
    Ok(envelope)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::merkle_fold::{
        DimensionTag, FoldGranularity, FoldSlotRequest, PostingSide, SourceLine, SourceMovement,
        fold_slot,
    };

    const ACTIVITY_SCOPE: ActivityExpectation<'static> = ActivityExpectation {
        native_book: [1; 16],
        period: "FY2026-P03",
        known_at: 7,
        certificate: Digest32([2; 32]),
    };

    fn activity_reply() -> String {
        let book = "01".repeat(16);
        let certificate = ACTIVITY_SCOPE.certificate;
        format!(
            r#"{{"v":1,"event":"trial_balance","book":"{book}","certificate":"{certificate}","coordinate":{{"branch":"trunk","known_at":7,"effective":"period:FY2026-P03"}},"data":{{"periods":["FY2026-P03"],"known_at":7,"effective_through":null,"activity":true,"mode":"activity","balanced":true,"dimension":null,"rows":[{{"code":"6100","type":"Expense","debits":"1500.01 USD","credits":"0.00 USD","net":"1500.01 USD","debits_pending":"2.00 USD","credits_pending":"0.00 USD"}},{{"code":"2100","type":"Liability","debits":"0.00 USD","credits":"1500.01 USD","net":"-1500.01 USD","debits_pending":"0.00 USD","credits_pending":"2.00 USD"}}],"unit_totals":[{{"unit":"USD","debits":"1500.01 USD","credits":"1500.01 USD"}}]}}}}"#
        )
    }

    #[test]
    fn certified_activity_refuses_changed_coordinates_basis_and_posted_amounts() {
        let reply = activity_reply();
        let check = |reply: &str| certified_activity_rows(0, reply.as_bytes(), ACTIVITY_SCOPE);
        let rows = check(&reply).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0].debit_usd_cents, rows[0].credit_usd_cents),
            (150_001, 0)
        );
        assert_eq!(
            (rows[1].debit_usd_cents, rows[1].credit_usd_cents),
            (0, 150_001)
        );
        for changed in [
            reply.replace(&"01".repeat(16), &"03".repeat(16)),
            reply.replace(&"02".repeat(32), &"03".repeat(32)),
            reply.replace("\"branch\":\"trunk\"", "\"branch\":\"proposed\""),
            reply.replacen("\"known_at\":7", "\"known_at\":8", 1),
            reply.replace("FY2026-P03", "FY2026-P02"),
            reply.replace("\"activity\":true", "\"activity\":false"),
            reply.replace("\"dimension\":null", "\"dimension\":{}"),
            reply.replace("\"code\":\"2100\"", "\"code\":\"6100\""),
            reply.replace("\"net\":\"-1500.01 USD\"", "\"net\":\"-1500.02 USD\""),
            reply.replace("1500.01 USD", "1500.01 CAD"),
            reply.replace("1500.01 USD", "1500.010 USD"),
            reply.replacen(
                "\"unit\":\"USD\",\"debits\":\"1500.01 USD\"",
                "\"unit\":\"USD\",\"debits\":\"1500.02 USD\"",
                1,
            ),
        ] {
            assert!(
                matches!(check(&changed), Err(FaClientError::Protocol(_))),
                "{changed}"
            );
        }
        assert!(matches!(
            certified_activity_rows(
                7,
                br#"{"v":1,"event":"error","data":{"exit":7}}"#,
                ACTIVITY_SCOPE
            ),
            Err(FaClientError::Accounting { exit: 7, .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn replays_retained_activity_via_the_token_bound_native_read_command() {
        use fmine_runtime::region::NodeRegion;
        use std::os::unix::fs::PermissionsExt as _;

        let path = std::env::temp_dir().join(format!(
            "fmine-fa-activity-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let response = activity_reply()
            .replace(
                r#""code":"6100","type":"Expense","debits":"1500.01 USD","credits":"0.00 USD","net":"1500.01 USD""#,
                r#""code":"6100","type":"Expense","debits":"1000.00 USD","credits":"0.00 USD","net":"1000.00 USD""#,
            )
            .replace(
                r#"},{"code":"2100""#,
                r#"},{"code":"6101","type":"Expense","debits":"500.01 USD","credits":"0.00 USD","net":"500.01 USD"},{"code":"2100""#,
            );
        let cert = ACTIVITY_SCOPE.certificate;
        let script = format!(
            r#"#!/bin/sh
[ "$#" -eq 7 ] && [ "$1" = --json ] && [ "$2" = replay ] && [ "$3" = 'C:{cert}' ] &&
[ "$4" = --book ] && [ "$5" = '/synthetic book' ] && [ "$6" = --token ] &&
[ "$7" = '/synthetic token' ] && [ -z "$(cat)" ] || exit 1
printf '%s\n' '{response}'
"#
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let root = Path::new("/synthetic book");
        let endpoint =
            FaDaemon::token_bound(&path, root, Path::new("/synthetic token"), FaBuild::Release)
                .unwrap();
        let cx = Cx::ambient_root()
            .open::<NodeRegion>()
            .open::<FinanceBridgeRegion>();
        let book = BookRow {
            book_id: "SYN".into(),
            site: "SITE".into(),
            legal_entity: "SYN".into(),
            ledger_of_record: LedgerOfRecord::Fa,
        };
        let result = replay_certified_activity(&cx, &endpoint, &book, ACTIVITY_SCOPE).unwrap();
        assert_eq!(result.scope(), ACTIVITY_SCOPE);
        assert_eq!(result.rows()[0].account, "6100");
        assert_eq!(result.response_bytes(), format!("{response}\n").as_bytes());
        crate::cost_activity::tests::maps_replayed_activity(&result);
        let erp = BookRow {
            ledger_of_record: LedgerOfRecord::Erp("sap".into()),
            ..book
        };
        assert!(matches!(
            replay_certified_activity(&cx, &endpoint, &erp, ACTIVITY_SCOPE),
            Err(FaClientError::InvalidInput(_))
        ));
    }

    fn folded_parts() -> Vec<FoldedBatch> {
        let req = FoldSlotRequest {
            book_id: "SYN".into(),
            slot_kind: "extsub".into(),
            site_id: "SITE".into(),
            family_or_step: "ore".into(),
            period: "FY2026-P03".into(),
            generation: 0,
            effective_date: "2026-03-31".into(),
            feed: "mine".into(),
            unit_decimals: [("USD".into(), 2)].into(),
            granularity: FoldGranularity::PerMovementSlice,
        };
        let movements: Vec<_> = (0..20)
            .map(|id| SourceMovement {
                movement_id: format!("m{id}"),
                cost_center: if id < 19 { "A".into() } else { "B".into() },
                product: "ore".into(),
                lines: [PostingSide::Debit, PostingSide::Credit]
                    .into_iter()
                    .enumerate()
                    .map(|(i, side)| SourceLine {
                        ledger_batch_digest: Digest32([1; 32]),
                        line_seq: i as u32,
                        account: format!("1{:02}{i}", if id == 19 { id } else { id % 16 }),
                        side,
                        unit: "USD".into(),
                        amount_minor: i128::from(id) + 125,
                        dimensions: vec![
                            DimensionTag {
                                kind_id: 1,
                                key: "entity".into(),
                                value: "SYN".into(),
                            },
                            DimensionTag {
                                kind_id: 12,
                                key: "party".into(),
                                value: "SYN-MILL".into(),
                            },
                        ],
                    })
                    .collect(),
            })
            .collect();
        let folded = fold_slot(&req, &movements).unwrap();
        assert!(folded.was_split);
        assert_eq!(folded.batches.len(), 2);
        assert!(folded.batches[0].fa_wire_bytes > FA_DOCUMENT_CHUNK_BYTES);
        folded.batches
    }

    // Synthetic FA ABI fixture. The pinned CLI owns the native book, account and unit IDs.
    fn detail_envelope(batch: &FoldedBatch, amount_delta: i128) -> String {
        use std::fmt::Write as _;

        let mut bytes = FA_EXTERNAL_SUBLEDGER_FORMAT.as_bytes().to_vec();
        bytes.extend([1; 16]);
        for value in [&batch.feed, &batch.batch_key] {
            bytes.extend((value.len() as u32).to_le_bytes());
            bytes.extend(value.as_bytes());
        }
        bytes.extend(20_543i32.to_le_bytes()); // 2026-03-31
        bytes.extend((batch.rows.len() as u32).to_le_bytes());
        for row in &batch.rows {
            bytes.extend(row.source_digest.0);
            bytes.extend(row.key.account.parse::<u128>().unwrap().to_le_bytes());
            bytes.push(row.key.side.tag());
            bytes.extend(1u32.to_le_bytes());
            bytes.extend((row.amount_minor + amount_delta).to_le_bytes());
            bytes.extend((row.key.dimensions.len() as u32).to_le_bytes());
            for dimension in &row.key.dimensions {
                bytes.extend(dimension.kind_id.to_le_bytes());
                bytes.extend([3; 16]);
            }
        }
        let (document_oid, document_commit) = workpaper_identity(&bytes).unwrap();
        let mut hex = String::new();
        for byte in bytes {
            write!(hex, "{byte:02x}").unwrap();
        }
        format!(
            r#"{{"v":1,"event":"external_subledger_detail","data":{{"feed":"{}","batch_key":"{}","effective_date":"{}","kind":"Workpaper","mime":"{EXTERNAL_WORKPAPER_MIME}","detail_rows":{},"summary_legs":{},"document_oid":"{}","doc_commit":"{}","bytes":"{hex}"}}}}"#,
            batch.feed,
            batch.batch_key,
            batch.effective_date,
            batch.rows.len(),
            batch.summary_legs.len(),
            document_oid,
            document_commit
        )
    }

    #[test]
    fn workpaper_identity_matches_native_fa_documents() {
        // FACT. These identities come from FA on an isolated synthetic USD book. The
        // second reference is a retained Workpaper with a deterministic two-chunk payload.
        let native_hex = concat!(
            "66613a65787465726e616c2d7375626c65646765722d64657461696c3a7631b8b89b1728ce7b71e15363661cd3f6e1",
            "040000006d696e6528000000666d696e65313a53594e3a6578747375623a534954453a6f72653a4659323032362d5030333a67303f50000002000000",
            "010101010101010101010101010101010101010101010101010101010101010180489ad6a3b0c303791a0b944b4183ef00000000007d00000000000000000000000000000000000000",
            "0202020202020202020202020202020202020202020202020202020202020202bab1b794deb7629016ad6c2b2da16df901000000007d00000000000000000000000000000000000000",
        );
        let mut bytes = decode_hex(native_hex, 253).unwrap();
        let (oid, commitment) = workpaper_identity(&bytes).unwrap();
        assert_eq!(
            oid.to_hex(),
            "2eb362bc83611715a28cefcd2c46b1a5267c0e47e48acacae426c66a09748f48"
        );
        assert_eq!(
            commitment.to_hex(),
            "6d7cb65d606198732573e39f5db5ac46f659f85ea176c6f954726fa67b540f39"
        );

        bytes.truncate(FA_EXTERNAL_SUBLEDGER_FORMAT.len() + 16);
        bytes.resize(MAX_DETAIL_BYTES, b'a');
        let (oid, commitment) = workpaper_identity(&bytes).unwrap();
        assert_eq!(
            oid.to_hex(),
            "8d25b311a2ca164d23fd808e70e315475bc135f259eb57f2bbeded5c7619172d"
        );
        assert_eq!(
            commitment.to_hex(),
            "9e7aaa444a3d9b9434d152013223c580a08ba2e26cf5189ce88cd1e0b54c0b99"
        );
        bytes.push(b'a');
        assert!(workpaper_identity(&bytes).is_none());
    }

    #[test]
    fn workpaper_reply_checks_part_and_native_minor_units() {
        let parts = folded_parts();
        let batch = &parts[0];
        let correct = detail_envelope(batch, 0);
        let prepared = workpaper_reply(0, correct.as_bytes(), batch).unwrap();
        assert_eq!(prepared.source_batch_digest, batch.batch_digest);
        assert_eq!(prepared.bytes.len(), batch.fa_wire_bytes);
        assert!(workpaper_reply(0, correct.as_bytes(), &parts[1]).is_err());
        let mismatch = detail_envelope(batch, 1);
        assert!(matches!(
            workpaper_reply(0, mismatch.as_bytes(), batch),
            Err(FaClientError::Protocol(message)) if message.contains("minor units")
        ));
        let other_source =
            correct.replacen(&batch.rows[0].source_digest.to_hex(), &"00".repeat(32), 1);
        assert!(matches!(
            workpaper_reply(0, other_source.as_bytes(), batch),
            Err(FaClientError::Protocol(message)) if message.contains("row identity")
        ));
        assert!(matches!(
            workpaper_reply(0, correct.replace(&prepared.document_commit().to_hex(), &"00".repeat(32)).as_bytes(), batch),
            Err(FaClientError::Protocol(message)) if message.contains("document identity")
        ));
        let other =
            workpaper_reply(0, detail_envelope(&parts[1], 0).as_bytes(), &parts[1]).unwrap();
        let other_oid = correct.replace(
            &prepared.document_oid().to_hex(),
            &other.document_oid().to_hex(),
        );
        assert!(matches!(
            workpaper_reply(0, other_oid.as_bytes(), batch),
            Err(FaClientError::Protocol(message)) if message.contains("document identity")
        ));
        let refused = br#"{"v":1,"event":"error","data":{"exit":3,"refusal_id":"FA-REF-192"}}"#;
        assert!(matches!(
            workpaper_reply(3, refused, batch),
            Err(FaClientError::Accounting { exit: 3, .. })
        ));
        assert!(matches!(
            workpaper_reply(2, refused, batch),
            Err(FaClientError::Protocol(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn prepare_external_workpaper_sends_each_verified_part() {
        use std::fmt::Write as _;
        use std::os::unix::fs::PermissionsExt;

        use fmine_runtime::region::NodeRegion;

        let parts = folded_parts();
        let path = std::env::temp_dir().join(format!(
            "fmine-fa-workpaper-fixture-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let native_book = "01".repeat(16);
        let proposal_digest = Digest32([3; 32]);
        let target = original_entry_vid(&[1; 16], 0x102, &parts[0].idempotency_key);
        let mut script = format!(
            r#"#!/bin/sh
if [ "$2" = entry ]; then
  [ "$#" -eq 10 ] && [ "$1" = --json ] && [ "$3" = show ] && [ "$4" = '{target:032x}' ] &&
    [ "$5" = --book ] && [ "$6" = '/synthetic book' ] && [ "$7" = --via ] && [ "$8" = fad ] &&
    [ "$9" = --token ] && [ "${{10}}" = '/synthetic token file' ] &&
    [ -z "$(cat)" ] || exit 1
  printf '%s\n' '{{"v":1,"event":"entry","book":"{native_book}","coordinate":{{"branch":"trunk","known_at":41}},"data":{{"vid":"{target:032x}","found":false}}}}'
  exit 0
fi
"#
        );
        script.push_str(
            r#"
if [ "$2" = post ]; then
  [ "$#" -eq 11 ] && [ "$1" = --json ] && [ "$3" = --book ] &&
    [ "$4" = '/synthetic book' ] && [ "$5" = --via ] && [ "$6" = fad ] &&
    [ "$7" = --intent ] && [ "$8" = - ] && [ "$9" = --dry-run ] &&
    [ "${10}" = --token ] && [ "${11}" = '/synthetic token file' ] || exit 1
  case "$(cat)" in
"#,
        );
        let supporting_oid = Digest32([9; 32]);
        // Synthetic IPC replies isolate forwarding and refusal handling. FA owns review.
        for (index, batch) in parts.iter().enumerate() {
            let key = &batch.idempotency_key;
            let detail = json::parse(detail_envelope(batch, 0).as_bytes()).unwrap();
            let oid = text(reply_data(&detail).unwrap(), "document_oid").unwrap();
            let key_hex: String = key.bytes().map(|byte| format!("{byte:02x}")).collect();
            let expected = format!(
                r#"{{"class":"Original","effective_date":"2026-03-31","idempotency_key":"{key}","external_subledger":"D:{oid}","evidence":["D:{supporting_oid}"]}}"#
            );
            if index == 0 {
                writeln!(script,
                    "'{expected}') printf '%s\\n' '{{\"v\":1,\"event\":\"plan\",\"book\":\"{native_book}\",\"coordinate\":{{\"branch\":\"trunk\",\"known_at\":40}},\"data\":{{\"intent_kind\":\"PostEntry\",\"class\":\"Original\",\"effective_date\":\"2026-03-31\",\"period\":\"FY2026-P03\",\"principal\":\"00000000000000000000000000000102\",\"snapshot_seq\":40,\"proposal_digest\":\"{proposal_digest}\",\"idempotency_key\":\"{key_hex}\",\"bytes\":\"0102\"}}}}'; exit 0 ;;"
                ).unwrap();
            } else {
                writeln!(script,
                    "'{expected}') printf '%s\\n' '{{\"v\":1,\"event\":\"error\",\"data\":{{\"exit\":3,\"refusal_id\":\"FA-REF-192\"}}}}'; exit 3 ;;"
                ).unwrap();
            }
        }
        script.push_str(
            r#"  *) exit 1 ;;
  esac
fi
[ "$#" -eq 7 ] && [ "$1" = --json ] && [ "$2" = subledger ] && [ "$3" = detail ] &&
  [ "$4" = --book ] && [ "$5" = '/synthetic book' ] && [ "$6" = --input ] && [ "$7" = - ] || exit 1
case "$(cat)" in
"#,
        );
        for batch in &parts {
            writeln!(
                script,
                "'{}') printf '%s\\n' '{}' ;;",
                batch.to_fa_subledger_json().unwrap(),
                detail_envelope(batch, 0)
            )
            .unwrap();
        }
        script.push_str("*) exit 1 ;;\nesac\n");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut book = BookRow {
            book_id: "SYN".into(),
            site: "SITE".into(),
            legal_entity: "SYN".into(),
            ledger_of_record: LedgerOfRecord::Fa,
        };
        let cx = Cx::ambient_root()
            .open::<NodeRegion>()
            .open::<FinanceBridgeRegion>();
        let directory = Path::new("/synthetic book");
        let daemon = FaDaemon::token_bound(
            &path,
            directory,
            Path::new("/synthetic token file"),
            FaBuild::Release,
        )
        .unwrap();
        for (index, batch) in parts.iter().enumerate() {
            let workpaper =
                prepare_external_workpaper(&cx, &path, directory, &book, batch).unwrap();
            assert_eq!(workpaper.idempotency_key(), batch.idempotency_key);
            assert_eq!(workpaper.source_batch_digest(), batch.batch_digest);
            assert_eq!(workpaper.bytes().len(), batch.fa_wire_bytes);
            let draft = workpaper.post_intent(&book, &[supporting_oid]).unwrap();
            assert_eq!(draft.trunk().workpaper_digest, batch.batch_digest.0);
            assert_eq!(draft.trunk().period, "FY2026-P03");
            let result = draft.dry_run_via(&cx, &daemon, &book);
            if index == 0 {
                let plan = result.unwrap();
                assert_eq!(text(plan.envelope(), "event"), Some("plan"));
                assert_eq!(
                    draft.read_back_via(&cx, &daemon, &book, &plan).unwrap(),
                    EntryReadback {
                        entry_vid: target,
                        known_at: 41,
                        entry: None
                    },
                );
            } else {
                assert!(matches!(
                    result,
                    Err(FaClientError::Accounting { exit: 3, data })
                        if text(&data, "refusal_id") == Some("FA-REF-192")
                ));
            }
        }
        // The missing executable distinguishes refusal before any subprocess.
        let missing = Path::new("/missing-fa-test-executable");
        book.site = "OTHER".into();
        assert!(matches!(
            prepare_external_workpaper(&cx, missing, directory, &book, &parts[0]),
            Err(FaClientError::Admission(r)) if r.code == RefusalCode::BasisMismatch105.as_str()
        ));
        book.site = "SITE".into();
        book.ledger_of_record = LedgerOfRecord::Erp("sap".into());
        assert!(matches!(
            prepare_external_workpaper(&cx, missing, directory, &book, &parts[0]),
            Err(FaClientError::Admission(r)) if r.code == RefusalCode::Conservation101.as_str()
        ));
    }

    #[test]
    fn external_post_intent_preserves_part_scope_and_evidence() {
        let parts = folded_parts();
        let mut book = BookRow {
            book_id: "SYN".into(),
            site: "SITE".into(),
            legal_entity: "SYN".into(),
            ledger_of_record: LedgerOfRecord::Fa,
        };
        let mut drafts = Vec::new();
        let early = Digest32([3; 32]);
        let late = Digest32([4; 32]);
        for batch in &parts {
            let reply = detail_envelope(batch, 0);
            let prepared = workpaper_reply(0, reply.as_bytes(), batch).unwrap();
            let draft = prepared.post_intent(&book, &[late, early]).unwrap();
            assert_eq!(draft, prepared.post_intent(&book, &[early, late]).unwrap());
            let json = json::parse(draft.as_bytes()).unwrap();
            assert_eq!(text(&json, "class"), Some("Original"));
            assert_eq!(text(&json, "effective_date"), Some("2026-03-31"));
            assert_eq!(
                text(&json, "idempotency_key"),
                Some(batch.idempotency_key.as_str())
            );
            assert_eq!(
                text(&json, "external_subledger"),
                Some(format!("D:{}", prepared.document_oid()).as_str())
            );
            assert_eq!(
                json.get("evidence").and_then(Json::as_array).unwrap(),
                [
                    Json::String(format!("D:{early}")),
                    Json::String(format!("D:{late}"))
                ]
            );
            assert!(json.get("legs").is_none());
            for invalid in [
                &[][..],
                &[early, early],
                &[Digest32::default()],
                &[prepared.document_oid()],
            ] {
                assert!(matches!(
                    prepared.post_intent(&book, invalid),
                    Err(FaClientError::InvalidInput(_))
                ));
            }
            let too_many = vec![early; MAX_SUPPORTING_DOCUMENTS + 1];
            assert!(matches!(
                prepared.post_intent(&book, &too_many),
                Err(FaClientError::InvalidInput(_))
            ));
            book.site = "OTHER".into();
            assert!(matches!(
                prepared.post_intent(&book, &[early]),
                Err(FaClientError::Admission(_))
            ));
            book.site = "SITE".into();
            book.ledger_of_record = LedgerOfRecord::Erp("sap".into());
            assert!(matches!(
                prepared.post_intent(&book, &[early]),
                Err(FaClientError::Admission(_))
            ));
            book.ledger_of_record = LedgerOfRecord::Fa;
            drafts.push(draft);
        }
        assert_ne!(drafts[0].as_bytes(), drafts[1].as_bytes());
    }

    #[test]
    fn original_entry_vid_matches_fa_framing_and_byte_order() {
        // FACT (FA 41363acb, fa-model ids.rs). Expected VID calculated with b3sum
        // from the length-framed book, little-endian principal and UTF-8 key.
        assert_eq!(
            original_entry_vid(
                &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
                0x11223344556677889900aabbccddeeff,
                "fmine1:SYN:extsub:SITE:power:FY2026-P03:g3:p000001",
            ),
            0x9d94a9c33089ae8a1abe750bfc9f7b95,
        );
    }

    #[test]
    fn entry_readback_distinguishes_a_match_an_absence_and_a_conflict() {
        let book = BookRow {
            book_id: "SYN".into(),
            site: "SITE".into(),
            legal_entity: "SYN".into(),
            ledger_of_record: LedgerOfRecord::Fa,
        };
        let batch = folded_parts().remove(0);
        let reply = detail_envelope(&batch, 0);
        let prepared = workpaper_reply(0, reply.as_bytes(), &batch).unwrap();
        let draft = prepared.post_intent(&book, &[Digest32([2; 32])]).unwrap();
        let other_draft = prepared.post_intent(&book, &[Digest32([3; 32])]).unwrap();
        let native_book = "01".repeat(16);
        let proposal_digest = Digest32([4; 32]);
        let response = format!(
            r#"{{"book":"{native_book}","coordinate":{{"branch":"trunk","known_at":7}},"data":{{"class":"Original","period":"FY2026-P03","effective_date":"2026-03-31","principal":"00000000000000000000000000000102","snapshot_seq":7,"proposal_digest":"{proposal_digest}"}}}}"#
        ).into_bytes();
        let plan = DryRunPlan {
            envelope: json::parse(&response).unwrap(),
            intent_snapshot_digest: blake3_hash(draft.as_bytes()),
            response,
        };
        assert!(matches!(
            other_draft.entry_lookup(&plan),
            Err(FaClientError::Admission(_))
        ));
        let target = draft.entry_lookup(&plan).unwrap();

        let missing = format!(
            r#"{{"v":1,"event":"entry","book":"{native_book}","coordinate":{{"branch":"trunk","known_at":7}},"data":{{"vid":"{:032x}","found":false}}}}"#,
            target.vid
        );
        assert_eq!(
            draft.entry_reply(0, missing.as_bytes(), &target).unwrap(),
            EntryReadback {
                entry_vid: target.vid,
                known_at: 7,
                entry: None
            }
        );
        for rejected in [
            missing.replace(r#""known_at":7"#, r#""known_at":6"#),
            missing.replace(&native_book, &"02".repeat(16)),
            missing.replace("trunk", "draft"),
            missing.replace(&format!("{:032x}", target.vid), &"11".repeat(16)),
        ] {
            assert!(matches!(
                draft.entry_reply(0, rejected.as_bytes(), &target),
                Err(FaClientError::Protocol(_))
            ));
        }
        let entry_digest = Digest32([5; 32]);
        let found = format!(
            r#"{{"v":1,"event":"entry","book":"{native_book}","coordinate":{{"branch":"trunk","known_at":9}},"data":{{"vid":"{:032x}","found":true,"class":"Original","effective_date":"2026-03-31","proposal_digest":"{proposal_digest}","entry_digest":"{entry_digest}","recorded_at":8}}}}"#,
            target.vid
        );
        assert_eq!(
            draft
                .entry_reply(0, found.as_bytes(), &target)
                .unwrap()
                .entry,
            Some(MatchingEntry {
                entry_digest,
                recorded_at: 8
            })
        );
        assert!(matches!(
            draft.entry_reply(
                0,
                found
                    .replace(r#""recorded_at":8"#, r#""recorded_at":10"#)
                    .as_bytes(),
                &target
            ),
            Err(FaClientError::Protocol(_))
        ));
        let conflict = found.replace(&proposal_digest.to_hex(), &"06".repeat(32));
        assert!(matches!(
            draft.entry_reply(0, conflict.as_bytes(), &target),
            Err(FaClientError::Admission(refusal)) if refusal.code == RefusalCode::DigestMismatch505.as_str()
        ));
    }

    #[test]
    fn checkpoint_digest_binds_intent_and_exact_fa_response() {
        // Independently calculated from the two raw inputs using b3sum.
        let digest = plan_checkpoint_digest(blake3_hash(b"intent"), b"reply\n");
        assert_eq!(
            digest.to_hex(),
            "a8de5e9c34d144a87f41b9052f6811f5e379007bbc76bc0c7112e499193406f8"
        );
        assert_ne!(
            digest,
            plan_checkpoint_digest(blake3_hash(b"intent"), b"reply")
        );
        assert_ne!(
            digest,
            plan_checkpoint_digest(blake3_hash(b"other"), b"reply\n")
        );
    }

    #[cfg(unix)]
    #[test]
    fn signed_outbox_reopens_exact_intent_and_resumes_a_torn_record() {
        use crate::outbox::{OutboxError, load_original, stage_original};
        use ed25519_dalek::SigningKey;
        use fmine_runtime::region::NodeRegion;

        let cx = Cx::ambient_root()
            .open::<NodeRegion>()
            .open::<FinanceBridgeRegion>();
        let root = std::env::temp_dir().join(format!(
            "fmine-outbox-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let book = BookRow {
            book_id: "SYN".into(),
            site: "SITE".into(),
            legal_entity: "SYN".into(),
            ledger_of_record: LedgerOfRecord::Fa,
        };
        let batch = folded_parts().remove(0);
        let prepared = workpaper_reply(0, detail_envelope(&batch, 0).as_bytes(), &batch).unwrap();
        let draft = prepared.post_intent(&book, &[Digest32([2; 32])]).unwrap();
        let another = prepared.post_intent(&book, &[Digest32([3; 32])]).unwrap();
        let signer = SigningKey::from_bytes(&[31; 32]);
        let trusted = signer.verifying_key();
        let path = stage_original(&cx, &root, &book, &draft, &signer).unwrap();
        let sealed = std::fs::read(&path).unwrap();
        let key = &draft.trunk().idempotency_key;
        assert_eq!(
            load_original(&cx, &root, &book, key, &trusted).unwrap(),
            draft
        );
        assert_eq!(
            stage_original(&cx, &root, &book, &draft, &signer).unwrap(),
            path
        );
        assert!(matches!(
            stage_original(&cx, &root, &book, &another, &signer),
            Err(OutboxError::Conflict)
        ));
        let locked = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        locked.try_lock().unwrap();
        assert!(matches!(
            load_original(&cx, &root, &book, key, &trusted),
            Err(OutboxError::Busy)
        ));
        assert!(matches!(
            stage_original(&cx, &root, &book, &draft, &signer),
            Err(OutboxError::Busy)
        ));
        locked.unlock().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), sealed);
        assert!(matches!(
            load_original(
                &cx,
                &root,
                &book,
                key,
                &SigningKey::from_bytes(&[47; 32]).verifying_key()
            ),
            Err(OutboxError::Signature)
        ));
        let wrong_entity = BookRow {
            legal_entity: "OTHER".into(),
            ..book.clone()
        };
        assert!(matches!(
            load_original(&cx, &root, &wrong_entity, key, &trusted),
            Err(OutboxError::Intent(_))
        ));
        let erp = BookRow {
            ledger_of_record: LedgerOfRecord::Erp("sap".into()),
            ..book.clone()
        };
        assert!(matches!(
            stage_original(&cx, &root, &erp, &draft, &signer),
            Err(OutboxError::Intent(_))
        ));
        assert!(matches!(
            load_original(&cx, &root, &erp, key, &trusted),
            Err(OutboxError::Intent(_))
        ));

        let restart = root.join("restart");
        std::fs::create_dir(&restart).unwrap();
        let interrupted = restart.join(path.file_name().unwrap());
        std::fs::write(&interrupted, &sealed[..sealed.len() - 5]).unwrap();
        assert!(matches!(
            load_original(&cx, &restart, &book, key, &trusted),
            Err(OutboxError::Signature)
        ));
        assert_eq!(
            stage_original(&cx, &restart, &book, &draft, &signer).unwrap(),
            interrupted
        );
        assert_eq!(std::fs::read(interrupted).unwrap(), sealed);
        assert_eq!(
            load_original(&cx, &restart, &book, key, &trusted).unwrap(),
            draft
        );
    }

    #[test]
    fn commit_receipt_binds_sealed_plan_certificate_and_publication() {
        let book = BookRow {
            book_id: "SYN".into(),
            site: "SITE".into(),
            legal_entity: "SYN".into(),
            ledger_of_record: LedgerOfRecord::Fa,
        };
        let batch = folded_parts().remove(0);
        let prepared = workpaper_reply(0, detail_envelope(&batch, 0).as_bytes(), &batch).unwrap();
        let draft = prepared.post_intent(&book, &[Digest32([2; 32])]).unwrap();
        let other_draft = prepared.post_intent(&book, &[Digest32([3; 32])]).unwrap();
        let native_book = "01".repeat(16);
        let proposal_digest = Digest32([4; 32]);
        let entry_digest = Digest32([5; 32]);
        // Synthetic framing vector with independent b3sum known answers. Intent,
        // entry and certificate payloads here exercise framing only.
        let bytes = "46412d504f53542d504c414e00010000000b000000746573742d696e74656e740a000000746573742d656e7472792100000046412d504f53542d434552540001000000746573742d6365727469666963617465";
        let plan_digest = "e26e53b709bef93016833e62f21cc60ad9fb4d5c8ff61bfb7918fd574aca2a48";
        let certificate_digest = "7d95fcd88f558b78518e61102ec5f8364f85913c78335269268d5c356852ccb2";
        let key_hex = batch
            .idempotency_key
            .bytes()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let plan_json = format!(
            r#"{{"v":1,"event":"plan","book":"{native_book}","coordinate":{{"branch":"trunk","known_at":7}},"data":{{"intent_kind":"PostEntry","idempotency_key":"{key_hex}","class":"Original","period":"FY2026-P03","effective_date":"2026-03-31","principal":"00000000000000000000000000000102","snapshot_seq":7,"proposal_digest":"{proposal_digest}","bytes":"{bytes}","plan_digest":"{plan_digest}","certificate_digest":"{certificate_digest}"}}}}"#
        );
        let plan_from = |json: &str| DryRunPlan {
            envelope: json::parse(json.as_bytes()).unwrap(),
            intent_snapshot_digest: blake3_hash(draft.as_bytes()),
            response: json.as_bytes().to_vec(),
        };
        let (retained, checkpoint) = {
            let admitted = plan_from(&plan_json);
            (
                admitted.response_bytes().to_vec(),
                admitted.checkpoint_digest(),
            )
        };
        let plan = draft.restore_plan(&book, &retained, checkpoint).unwrap();
        assert_eq!(plan.response_bytes(), retained);
        assert_eq!(plan.checkpoint_digest(), checkpoint);
        assert!(matches!(
            other_draft.restore_plan(&book, &retained, checkpoint),
            Err(FaClientError::Admission(r)) if r.code == RefusalCode::DigestMismatch505.as_str()
        ));
        let mut altered = retained;
        altered.push(b'\n');
        assert!(matches!(
            draft.restore_plan(&book, &altered, checkpoint),
            Err(FaClientError::Admission(r)) if r.code == RefusalCode::DigestMismatch505.as_str()
        ));
        let wrong_book = BookRow {
            ledger_of_record: LedgerOfRecord::Erp("sap".into()),
            ..book.clone()
        };
        assert!(matches!(
            draft.restore_plan(&wrong_book, plan.response_bytes(), checkpoint),
            Err(FaClientError::Admission(r)) if r.code == RefusalCode::Conservation101.as_str()
        ));
        let wrong_certificate = plan_from(&plan_json.replace(certificate_digest, &"04".repeat(32)));
        assert!(matches!(
            draft.restore_plan(&book, wrong_certificate.response_bytes(), wrong_certificate.checkpoint_digest()),
            Err(FaClientError::Admission(r)) if r.code == RefusalCode::DigestMismatch505.as_str()
        ));
        let vid = original_entry_vid(&[1; 16], 0x102, &batch.idempotency_key);
        let first = format!(
            r#"{{"v":1,"event":"plan_committed","book":"{native_book}","coordinate":{{"branch":"trunk","known_at":8}},"data":{{"vid":"{vid:032x}","entry_digest":"{entry_digest}","plan_digest":"{plan_digest}","certificate_digest":"{certificate_digest}","already_recorded":false,"period":"FY2026-P03","recorded_at":8}}}}"#
        );
        let receipt = draft
            .check_commit_receipt(&plan, 0, first.as_bytes())
            .unwrap();
        assert_eq!(receipt.entry_vid, vid);
        assert_eq!(receipt.known_at, 8);
        assert_eq!(
            receipt.entry,
            MatchingEntry {
                entry_digest,
                recorded_at: 8
            }
        );
        assert!(!receipt.already_recorded);
        let replay = first
            .replace(r#""known_at":8"#, r#""known_at":9"#)
            .replace(r#""already_recorded":false"#, r#""already_recorded":true"#)
            .replace(r#""period":"FY2026-P03""#, r#""period":null"#);
        let repeated = draft
            .check_commit_receipt(&plan, 0, replay.as_bytes())
            .unwrap();
        assert!(repeated.already_recorded);
        assert_eq!(repeated.known_at, 9);
        assert_eq!(repeated.entry, receipt.entry);
        assert_eq!(repeated.plan_digest, receipt.plan_digest);
        assert_eq!(repeated.certificate_digest, receipt.certificate_digest);

        for wrong in [
            first.replace(&format!("{vid:032x}"), &"11".repeat(16)),
            first.replace(plan_digest, &"02".repeat(32)),
            replay.replace(certificate_digest, &"03".repeat(32)),
        ] {
            assert!(matches!(
                draft.check_commit_receipt(&plan, 0, wrong.as_bytes()),
                Err(FaClientError::Admission(r)) if r.code == RefusalCode::DigestMismatch505.as_str()
            ));
        }
        for malformed in [
            first.replace(&native_book, &"02".repeat(16)),
            first.replace("trunk", "draft"),
            first.replace(r#""recorded_at":8"#, r#""recorded_at":7"#),
            first.replace(r#""recorded_at":8"#, r#""recorded_at":9"#),
            first.replace("FY2026-P03", "FY2026-P04"),
            replay.replace(r#""period":null"#, r#""period":"FY2026-P03""#),
            replay.replace(r#","period":null"#, ""),
        ] {
            assert!(matches!(
                draft.check_commit_receipt(&plan, 0, malformed.as_bytes()),
                Err(FaClientError::Protocol(_))
            ));
        }
        for wrong_plan in [
            plan_json.replace(bytes, &format!("{bytes}00")),
            plan_json.replace(bytes, "0102"),
            plan_json.replace(
                bytes,
                &bytes.replace("746573742d696e74656e74", "746573742d696e74656e75"),
            ),
            plan_json.replace(certificate_digest, &"04".repeat(32)),
        ] {
            assert!(
                draft
                    .check_commit_receipt(&plan_from(&wrong_plan), 0, first.as_bytes())
                    .is_err()
            );
        }
        assert!(matches!(
            other_draft.check_commit_receipt(&plan, 0, first.as_bytes()),
            Err(FaClientError::Admission(_))
        ));
        let stale = br#"{"v":1,"event":"error","data":{"exit":6,"refusal_id":"FA-REF-034"}}"#;
        assert!(matches!(
            draft.check_commit_receipt(&plan, 6, stale),
            Err(FaClientError::Accounting { exit: 6, data })
                if text(&data, "refusal_id") == Some("FA-REF-034")
        ));
        assert!(matches!(
            draft.check_commit_receipt(&plan, 0, stale),
            Err(FaClientError::Protocol(_))
        ));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;

            use ed25519_dalek::SigningKey;
            use fmine_runtime::region::NodeRegion;

            use crate::outbox::{
                OutboxError, ReplayOutcome, ReviewedReplay, replay_reviewed_batch,
                replay_reviewed_plan, stage_original, stage_reviewed_plan,
            };

            let root = std::env::temp_dir().join(format!(
                "fmine-fa-reviewed-commit-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir(&root).unwrap();
            let executable = root.join("fa-fixture");
            let calls = root.join("fa-fixture.calls");
            let reads = root.join("fa-fixture.reads");
            // Synthetic IPC fixture: tests argv, exact transport bytes, and reply handling.
            let refusal = std::str::from_utf8(stale).unwrap();
            let absent = format!(
                r#"{{"v":1,"event":"entry","book":"{native_book}","coordinate":{{"branch":"trunk","known_at":7}},"data":{{"vid":"{vid:032x}","found":false}}}}"#,
            );
            let present = format!(
                r#"{{"v":1,"event":"entry","book":"{native_book}","coordinate":{{"branch":"trunk","known_at":9}},"data":{{"vid":"{vid:032x}","found":true,"class":"Original","effective_date":"2026-03-31","proposal_digest":"{proposal_digest}","entry_digest":"{entry_digest}","recorded_at":8}}}}"#,
            );
            let conflict = present.replace(&proposal_digest.to_string(), &"08".repeat(32));
            let outdated = absent.replace(r#""known_at":7"#, r#""known_at":6"#);
            let script = format!(
                r#"#!/bin/sh
if [ "$2" = entry ]; then
  printf '%s\n' read >> "$0.reads" || exit 1
  [ "$#" -eq 10 ] && [ "$1" = --json ] && [ "$3" = show ] && [ "$4" = '{vid:032x}' ] &&
    [ "$5" = --book ] && [ "$6" = '/synthetic book' ] && [ "$7" = --via ] && [ "$8" = fad ] &&
    [ "$9" = --token ] && [ "${{10}}" = '/synthetic token file' ] && [ -z "$(cat)" ] || exit 1
  case "$(wc -l < "$0.reads" | tr -d ' ')" in
    1) printf '%s\n' '{absent}' ;;
    2) printf '%s\n' '{present}' ;;
    3) printf '%s\n' '{conflict}' ;;
    4) printf '%s\n' '{outdated}' ;;
    *) exit 1 ;;
  esac
  exit 0
fi
test -f "$0.reads" || exit 1
printf '%s\n' called >> "$0.calls" || exit 1
[ "$#" -eq 10 ] && [ "$1" = --json ] && [ "$2" = commit ] && [ "$3" = --book ] &&
  [ "$4" = '/synthetic book' ] && [ "$5" = --via ] && [ "$6" = fad ] &&
  [ "$7" = --plan ] && [ "$8" = - ] && [ "$9" = --token ] &&
  [ "${{10}}" = '/synthetic token file' ] && [ "$(cat)" = '{bytes}' ] || exit 1
case "$(wc -l < "$0.calls" | tr -d ' ')" in
  1) printf '%s\n' '{first}' ;;
  2) printf '%s\n' '{replay}' ;;
  3) printf '%s\n' '{refusal}'; exit 6 ;;
  4) printf '%s\n' '{{"v":1,"event":"plan_committed","data":{{}}}}' ;;
  *) exit 1 ;;
esac
"#
            );
            std::fs::write(&executable, script).unwrap();
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
            let cx = Cx::ambient_root()
                .open::<NodeRegion>()
                .open::<FinanceBridgeRegion>();
            let signer = SigningKey::from_bytes(&[83; 32]);
            let (recovered_draft, recovered_plan) =
                check_reviewed_plan_restarts(&cx, &root, &book, &draft, &plan, &signer);
            let directory = Path::new("/synthetic book");
            let daemon = FaDaemon::token_bound(
                &executable,
                directory,
                Path::new("/synthetic token file"),
                FaBuild::Release,
            )
            .unwrap();
            let untokened = FaDaemon::default_authority(&executable, directory);
            assert!(matches!(
                draft.commit_reviewed_via(&cx, &untokened, &book, &plan, checkpoint),
                Err(FaClientError::InvalidInput(_))
            ));
            for result in [
                draft.commit_reviewed_via(&cx, &daemon, &book, &plan, Digest32([0; 32])),
                other_draft.commit_reviewed_via(&cx, &daemon, &book, &plan, checkpoint),
                draft.commit_reviewed_via(&cx, &daemon, &wrong_book, &plan, checkpoint),
                draft.commit_reviewed_via(
                    &cx,
                    &daemon,
                    &book,
                    &wrong_certificate,
                    wrong_certificate.checkpoint_digest(),
                ),
            ] {
                assert!(matches!(result, Err(FaClientError::Admission(_))));
            }
            assert!(!calls.exists());
            let restart = root.join("restart");
            let trusted = signer.verifying_key();
            let replay = |approved| {
                replay_reviewed_plan(
                    &cx,
                    &restart,
                    &book,
                    &batch.idempotency_key,
                    &trusted,
                    approved,
                    &daemon,
                )
            };
            let approval = ReviewedReplay {
                key: &batch.idempotency_key,
                approved_checkpoint: checkpoint,
            };
            let replay_batch = |approvals: &[ReviewedReplay<'_>]| {
                replay_reviewed_batch(&cx, &restart, &book, &trusted, &daemon, approvals)
            };
            assert!(replay_batch(&[]).unwrap().is_empty());
            let duplicate = replay_batch(&[approval, approval]).unwrap_err();
            assert_eq!(duplicate.failed_at, 1);
            assert!(duplicate.completed.is_empty());
            assert!(matches!(
                duplicate.error,
                OutboxError::Intent(FaClientError::InvalidInput(_))
            ));
            let foreign = replay_batch(&[
                approval,
                ReviewedReplay {
                    key: "fmine1:SYN:extsub:FOREIGN:ore:FY2026-P03:g0",
                    ..approval
                },
            ])
            .unwrap_err();
            assert_eq!(foreign.failed_at, 1);
            assert!(foreign.completed.is_empty());
            assert!(matches!(
                foreign.error,
                OutboxError::Intent(FaClientError::Admission(r))
                    if r.code == RefusalCode::BasisMismatch105.as_str()
            ));
            assert!(matches!(
                replay(Digest32([0; 32])),
                Err(OutboxError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound
            ));
            assert!(!reads.exists());
            assert!(!calls.exists());
            assert_eq!(
                replay_batch(&[approval]).unwrap(),
                [ReplayOutcome::Submitted(receipt)]
            );

            let tail = folded_parts().remove(1);
            let tail_key = &tail.idempotency_key;
            let tail_draft = workpaper_reply(0, detail_envelope(&tail, 0).as_bytes(), &tail)
                .unwrap()
                .post_intent(&book, &[Digest32([2; 32])])
                .unwrap();
            let tail_key_hex = tail_key
                .bytes()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            let tail_response = plan_json.replace(&key_hex, &tail_key_hex);
            let tail_checkpoint = plan_checkpoint_digest(
                blake3_hash(tail_draft.as_bytes()),
                tail_response.as_bytes(),
            );
            let tail_plan = tail_draft
                .restore_plan(&book, tail_response.as_bytes(), tail_checkpoint)
                .unwrap();
            stage_original(&cx, &restart, &book, &tail_draft, &signer).unwrap();
            stage_reviewed_plan(
                &cx,
                &restart,
                &book,
                tail_key,
                &trusted,
                &tail_plan,
                tail_checkpoint,
            )
            .unwrap();
            let partial = replay_batch(&[
                approval,
                ReviewedReplay {
                    key: "fmine1:SYN:extsub:SITE:absent:FY2026-P03:g0",
                    ..approval
                },
                ReviewedReplay {
                    key: tail_key,
                    approved_checkpoint: tail_checkpoint,
                },
            ])
            .unwrap_err();
            assert_eq!(partial.failed_at, 1);
            assert!(matches!(
                partial.error,
                OutboxError::Io(error) if error.kind() == std::io::ErrorKind::NotFound
            ));
            assert_eq!(
                partial.completed,
                [ReplayOutcome::Existing(EntryReadback {
                    entry_vid: vid,
                    known_at: 9,
                    entry: Some(MatchingEntry {
                        entry_digest,
                        recorded_at: 8,
                    }),
                })]
            );
            assert_eq!(std::fs::read_to_string(&reads).unwrap().lines().count(), 2);
            assert_eq!(std::fs::read_to_string(&calls).unwrap().lines().count(), 1);
            assert!(matches!(
                replay(checkpoint),
                Err(OutboxError::Intent(FaClientError::Admission(_)))
            ));
            assert!(matches!(
                replay(checkpoint),
                Err(OutboxError::Intent(FaClientError::Protocol(_)))
            ));
            assert_eq!(std::fs::read_to_string(&reads).unwrap().lines().count(), 4);
            assert_eq!(std::fs::read_to_string(&calls).unwrap().lines().count(), 1);
            let commit = || {
                recovered_draft.commit_reviewed_via(
                    &cx,
                    &daemon,
                    &book,
                    &recovered_plan,
                    checkpoint,
                )
            };
            assert_eq!(commit().unwrap(), repeated);
            assert!(matches!(
                commit(),
                Err(FaClientError::CommitUnconfirmed(cause))
                    if matches!(*cause, FaClientError::Accounting { exit: 6, .. })
            ));
            assert_eq!(std::fs::read_to_string(&calls).unwrap().lines().count(), 3);
            assert!(matches!(
                commit(),
                Err(FaClientError::CommitUnconfirmed(cause))
                    if matches!(*cause, FaClientError::Protocol(_))
            ));
            assert_eq!(std::fs::read_to_string(&calls).unwrap().lines().count(), 4);
        }
    }

    #[cfg(unix)]
    fn check_reviewed_plan_restarts(
        cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
        directory: &Path,
        book: &BookRow,
        draft: &ExternalPostIntent,
        plan: &DryRunPlan,
        signer: &ed25519_dalek::SigningKey,
    ) -> (ExternalPostIntent, DryRunPlan) {
        use crate::outbox::{OutboxError, load_reviewed_plan, stage_original, stage_reviewed_plan};
        use ed25519_dalek::SigningKey;

        let trusted = signer.verifying_key();
        let key = draft.trunk().idempotency_key.as_str();
        let checkpoint = plan.checkpoint_digest();
        assert!(matches!(
            stage_reviewed_plan(cx, directory, book, key, &trusted, plan, checkpoint),
            Err(OutboxError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound
        ));
        stage_original(cx, directory, book, draft, signer).unwrap();
        assert!(matches!(
            stage_reviewed_plan(cx, directory, book, key, &trusted, plan, Digest32([0; 32])),
            Err(OutboxError::Intent(FaClientError::Admission(_)))
        ));
        let path =
            stage_reviewed_plan(cx, directory, book, key, &trusted, plan, checkpoint).unwrap();
        let exact = plan.response_bytes();
        assert_eq!(std::fs::read(&path).unwrap(), exact);

        let restart = directory.join("restart");
        std::fs::create_dir(&restart).unwrap();
        stage_original(cx, &restart, book, draft, signer).unwrap();
        let torn = restart.join(path.file_name().unwrap());
        std::fs::write(&torn, &exact[..exact.len() - 1]).unwrap();
        assert!(matches!(
            load_reviewed_plan(cx, &restart, book, key, &trusted, checkpoint),
            Err(OutboxError::Intent(FaClientError::Admission(_)))
        ));
        assert_eq!(
            stage_reviewed_plan(cx, &restart, book, key, &trusted, plan, checkpoint).unwrap(),
            torn
        );
        assert_eq!(
            stage_reviewed_plan(cx, &restart, book, key, &trusted, plan, checkpoint).unwrap(),
            torn
        );
        let loaded = load_reviewed_plan(cx, &restart, book, key, &trusted, checkpoint).unwrap();
        assert_eq!(&loaded.0, draft);
        assert_eq!(loaded.1.response_bytes(), exact);
        assert_eq!(loaded.1.checkpoint_digest(), checkpoint);
        let wrong_key = SigningKey::from_bytes(&[91; 32]).verifying_key();
        assert!(matches!(
            load_reviewed_plan(cx, &restart, book, key, &wrong_key, checkpoint),
            Err(OutboxError::Signature)
        ));

        let mut newer = exact.to_vec();
        newer.push(b'\n');
        let newer_checkpoint = plan_checkpoint_digest(blake3_hash(draft.as_bytes()), &newer);
        let newer = draft.restore_plan(book, &newer, newer_checkpoint).unwrap();
        let newer_path =
            stage_reviewed_plan(cx, &restart, book, key, &trusted, &newer, newer_checkpoint)
                .unwrap();
        assert_ne!(torn, newer_path);
        assert_eq!(std::fs::read(&torn).unwrap(), exact);
        assert_eq!(
            load_reviewed_plan(cx, &restart, book, key, &trusted, newer_checkpoint)
                .unwrap()
                .1
                .response_bytes(),
            newer.response_bytes()
        );
        let conflict = directory.join(newer_path.file_name().unwrap());
        std::fs::write(&conflict, b"conflicting bytes").unwrap();
        assert!(matches!(
            stage_reviewed_plan(cx, directory, book, key, &trusted, &newer, newer_checkpoint),
            Err(OutboxError::Conflict)
        ));
        assert_eq!(std::fs::read(conflict).unwrap(), b"conflicting bytes");
        loaded
    }

    #[test]
    fn dry_run_reply_binds_period_key_and_process_result() {
        let plan = r#"{"v":1,"event":"plan","data":{"intent_kind":"PostEntry","period":"2027-P03","idempotency_key":"666d","bytes":"0102"}}"#;
        assert!(plan_reply(0, plan.as_bytes(), "2027-P03", "fm").is_ok());
        for bad in [
            plan.replace("0102", "1"),
            plan.replace("plan", "posted"),
            format!("{plan}\n{plan}"),
        ] {
            assert!(matches!(
                plan_reply(0, bad.as_bytes(), "2027-P03", "fm"),
                Err(DryRunError::Protocol(_))
            ));
        }
        assert!(plan_reply(0, plan.as_bytes(), "2027-P04", "fm").is_err());
        assert!(plan_reply(0, plan.as_bytes(), "2027-P03", "fn").is_err());
        let refused = br#"{"v":1,"event":"error","data":{"exit":3,"refusal_id":"FA-REF-001"}}"#;
        assert!(matches!(
            plan_reply(3, refused, "2027-P03", "fm"),
            Err(DryRunError::Accounting { exit: 3, .. })
        ));
        for wrong in [0, 1, 6, 9] {
            assert!(matches!(
                plan_reply(wrong, refused, "2027-P03", "fm"),
                Err(DryRunError::Protocol(_))
            ));
        }
    }

    #[test]
    fn token_bound_daemon_refuses_implicit_paths() {
        let executable = Path::new("/fa");
        let book_directory = Path::new("/book");
        let token_file = Path::new("/token");
        for (executable, book_directory, token_file) in [
            (Path::new("fa"), book_directory, token_file),
            (executable, Path::new("book"), token_file),
            (executable, book_directory, Path::new("token")),
            (executable, book_directory, Path::new("-")),
        ] {
            assert!(matches!(
                FaDaemon::token_bound(executable, book_directory, token_file, FaBuild::Release),
                Err(FaClientError::InvalidInput(_))
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn dry_run_uses_daemon_transport_and_sends_the_exact_snapshot() {
        use std::os::unix::fs::PermissionsExt;

        use fmine_registry::books::LedgerOfRecord;
        use fmine_runtime::region::NodeRegion;

        let path = std::env::temp_dir().join(format!(
            "fmine-fa-dry-run-fixture-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        // This executable is a synthetic IPC fixture. It checks argv and stdin, not FA admission.
        std::fs::write(&path, r#"#!/bin/sh
[ "$#" -eq 9 ] && [ "$1" = --json ] && [ "$2" = post ] && [ "$3" = --book ] &&
  [ "$4" = '/synthetic book' ] && [ "$5" = --via ] && [ "$6" = fad ] &&
  [ "$7" = --intent ] && [ "$8" = - ] && [ "$9" = --dry-run ] || exit 1
[ "$(cat)" = '{ "idempotency_key" : "fm" }' ] || exit 1
printf '%s\n' '{"v":1,"event":"plan","data":{"intent_kind":"PostEntry","period":"2027-P03","idempotency_key":"666d","bytes":"0102"}}'
"#).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let cx = Cx::ambient_root()
            .open::<NodeRegion>()
            .open::<FinanceBridgeRegion>();
        let mut book = BookRow {
            book_id: "SYN".into(),
            site: "SYN".into(),
            legal_entity: "SYN".into(),
            ledger_of_record: LedgerOfRecord::Fa,
        };
        let intent = TrunkPostIntent {
            book_id: "SYN".into(),
            period: "2027-P03".into(),
            idempotency_key: "fm".into(),
            intent_path: "unused-in-the-stdin-route".into(),
            workpaper_digest: [0; 32],
        };
        let directory = Path::new("/synthetic book");
        let channel = TrunkChannel::BridgePost;
        let bytes = br#"{ "idempotency_key" : "fm" }"#;
        let plan = dry_run(&cx, &path, directory, &book, channel, &intent, bytes).unwrap();
        assert_eq!(text(plan.envelope(), "event"), Some("plan"));
        assert_eq!(
            plan.response_bytes(),
            b"{\"v\":1,\"event\":\"plan\",\"data\":{\"intent_kind\":\"PostEntry\",\"period\":\"2027-P03\",\"idempotency_key\":\"666d\",\"bytes\":\"0102\"}}\n"
        );
        assert!(matches!(
            dry_run(
                &cx,
                &path,
                directory,
                &book,
                channel,
                &intent,
                br#"{"idempotency_key":"changed"}"#
            ),
            Err(DryRunError::InvalidInput(_))
        ));
        book.ledger_of_record = LedgerOfRecord::Erp("sap".into());
        assert!(matches!(
            dry_run(&cx, &path, directory, &book, channel, &intent, bytes),
            Err(DryRunError::Admission(_))
        ));
        let _ = std::fs::remove_file(&path);
    }

    #[cfg(unix)]
    #[test]
    fn test_po_bed_10_1000_seeded_outbox_crash_and_replay_recovery() {
        use std::os::unix::fs::PermissionsExt as _;

        use ed25519_dalek::SigningKey;
        use fmine_core::rand::{PhiloxStream, RngKey};
        use fmine_runtime::region::NodeRegion;

        use crate::outbox::{
            OutboxError, ReplayOutcome, ReviewedReplay, load_original, load_reviewed_plan,
            replay_reviewed_batch, stage_original, stage_reviewed_plan,
        };

        struct CleanupDir(std::path::PathBuf);
        impl Drop for CleanupDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let root = std::env::temp_dir().join(format!(
            "fmine-po-bed-10-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let _cleanup = CleanupDir(root.clone());

        let cx = Cx::ambient_root()
            .open::<NodeRegion>()
            .open::<FinanceBridgeRegion>();
        let book = BookRow {
            book_id: "SYN".into(),
            site: "SITE".into(),
            legal_entity: "SYN".into(),
            ledger_of_record: LedgerOfRecord::Fa,
        };
        let parts = folded_parts();
        assert!(parts.len() >= 2);
        let native_book = "01".repeat(16);
        let proposal_digest = Digest32([4; 32]);
        let entry_digest = Digest32([5; 32]);
        // Synthetic framing vector matching commit_receipt_binds_sealed_plan_certificate_and_publication.
        let bytes = "46412d504f53542d504c414e00010000000b000000746573742d696e74656e740a000000746573742d656e7472792100000046412d504f53542d434552540001000000746573742d6365727469666963617465";
        let plan_digest = "e26e53b709bef93016833e62f21cc60ad9fb4d5c8ff61bfb7918fd574aca2a48";
        let certificate_digest = "7d95fcd88f558b78518e61102ec5f8364f85913c78335269268d5c356852ccb2";

        let prepared_slots: Vec<_> = parts
            .iter()
            .take(2)
            .map(|batch| {
                let draft = workpaper_reply(0, detail_envelope(batch, 0).as_bytes(), batch)
                    .unwrap()
                    .post_intent(&book, &[Digest32([2; 32])])
                    .unwrap();
                let key_hex: String = batch
                    .idempotency_key
                    .bytes()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                let plan_json = format!(
                    r#"{{"v":1,"event":"plan","book":"{native_book}","coordinate":{{"branch":"trunk","known_at":7}},"data":{{"intent_kind":"PostEntry","idempotency_key":"{key_hex}","class":"Original","period":"FY2026-P03","effective_date":"2026-03-31","principal":"00000000000000000000000000000102","snapshot_seq":7,"proposal_digest":"{proposal_digest}","bytes":"{bytes}","plan_digest":"{plan_digest}","certificate_digest":"{certificate_digest}"}}}}"#
                );
                let checkpoint =
                    plan_checkpoint_digest(blake3_hash(draft.as_bytes()), plan_json.as_bytes());
                let plan = draft
                    .restore_plan(&book, plan_json.as_bytes(), checkpoint)
                    .unwrap();
                let vid = original_entry_vid(&[1; 16], 0x102, &batch.idempotency_key);
                (batch.idempotency_key.clone(), draft, plan, checkpoint, vid)
            })
            .collect();

        // Phase 1: 1,000 Philox-seeded torn-write, resume, single-bit-flip conflict,
        // signature-mismatch, and checkpoint-mismatch recovery trials on real disk files.
        let disk_dir = root.join("disk");
        std::fs::create_dir(&disk_dir).unwrap();
        for seed in 0u64..1_000 {
            let mut rng = PhiloxStream::new(RngKey {
                seed_root: seed,
                partition: 0xB0,
                domain: 10,
                var_group: 0,
                realization: 0,
                brick: 0,
            });
            let (key, draft, plan, checkpoint, _) =
                &prepared_slots[(rng.next_u64() as usize) % prepared_slots.len()];
            let mut secret = [0u8; 32];
            for chunk in secret.as_chunks_mut::<8>().0 {
                *chunk = rng.next_u64().to_le_bytes();
            }
            let signer = SigningKey::from_bytes(&secret);
            let trusted = signer.verifying_key();
            secret[0] ^= 0x01;
            let wrong_key = SigningKey::from_bytes(&secret).verifying_key();

            let orig_path = stage_original(&cx, &disk_dir, &book, draft, &signer).unwrap();
            let sealed = std::fs::read(&orig_path).unwrap();

            // Torn .fmout prefix fails closed and resumes cleanly on exact same-key retry.
            let cut = (rng.next_u64() as usize) % sealed.len();
            std::fs::write(&orig_path, &sealed[..cut]).unwrap();
            assert!(
                load_original(&cx, &disk_dir, &book, key, &trusted).is_err(),
                "seed {seed}: torn original cut={cut} loaded"
            );
            assert_eq!(
                stage_original(&cx, &disk_dir, &book, draft, &signer).unwrap(),
                orig_path
            );
            assert_eq!(std::fs::read(&orig_path).unwrap(), sealed);
            assert_eq!(
                &load_original(&cx, &disk_dir, &book, key, &trusted).unwrap(),
                draft
            );
            assert!(matches!(
                load_original(&cx, &disk_dir, &book, key, &wrong_key),
                Err(OutboxError::Signature)
            ));

            // Single-bit flip anywhere in .fmout refuses both reload and overwrite.
            let mut flipped = sealed.clone();
            let flip_idx = (rng.next_u64() as usize) % flipped.len();
            let flip_bit = 1u8 << ((rng.next_u64() as u8) % 8);
            flipped[flip_idx] ^= flip_bit;
            std::fs::write(&orig_path, &flipped).unwrap();
            assert!(
                load_original(&cx, &disk_dir, &book, key, &trusted).is_err(),
                "seed {seed}: flipped original byte={flip_idx} loaded"
            );
            assert!(matches!(
                stage_original(&cx, &disk_dir, &book, draft, &signer),
                Err(OutboxError::Conflict)
            ));
            assert_eq!(std::fs::read(&orig_path).unwrap(), flipped);
            std::fs::write(&orig_path, &sealed).unwrap();

            // Wrong approved checkpoint is rejected with FMINE-REF-505 before staging .fmplan.
            let mut bad_cp = checkpoint.0;
            bad_cp[(rng.next_u64() as usize) % 32] ^= 0x80;
            assert!(matches!(
                stage_reviewed_plan(&cx, &disk_dir, &book, key, &trusted, plan, Digest32(bad_cp)),
                Err(OutboxError::Intent(FaClientError::Admission(r)))
                    if r.code == RefusalCode::DigestMismatch505.as_str()
            ));

            // Torn .fmplan prefix fails closed and resumes cleanly; bit flip triggers Conflict.
            let plan_path =
                stage_reviewed_plan(&cx, &disk_dir, &book, key, &trusted, plan, *checkpoint)
                    .unwrap();
            let plan_bytes = std::fs::read(&plan_path).unwrap();
            let plan_cut = (rng.next_u64() as usize) % plan_bytes.len();
            std::fs::write(&plan_path, &plan_bytes[..plan_cut]).unwrap();
            assert!(
                load_reviewed_plan(&cx, &disk_dir, &book, key, &trusted, *checkpoint).is_err(),
                "seed {seed}: torn plan cut={plan_cut} loaded"
            );
            assert_eq!(
                stage_reviewed_plan(&cx, &disk_dir, &book, key, &trusted, plan, *checkpoint)
                    .unwrap(),
                plan_path
            );
            let loaded =
                load_reviewed_plan(&cx, &disk_dir, &book, key, &trusted, *checkpoint).unwrap();
            assert_eq!(&loaded.0, draft);
            assert_eq!(loaded.1.response_bytes(), plan.response_bytes());

            let mut flipped_plan = plan_bytes.clone();
            let p_idx = (rng.next_u64() as usize) % flipped_plan.len();
            flipped_plan[p_idx] ^= 1u8 << ((rng.next_u64() as u8) % 8);
            std::fs::write(&plan_path, &flipped_plan).unwrap();
            assert!(
                load_reviewed_plan(&cx, &disk_dir, &book, key, &trusted, *checkpoint).is_err(),
                "seed {seed}: flipped plan byte={p_idx} loaded"
            );
            assert!(matches!(
                stage_reviewed_plan(&cx, &disk_dir, &book, key, &trusted, plan, *checkpoint),
                Err(OutboxError::Conflict)
            ));
            assert_eq!(std::fs::read(&plan_path).unwrap(), flipped_plan);

            std::fs::remove_file(&plan_path).unwrap();
            std::fs::remove_file(&orig_path).unwrap();
        }

        // Phase 2: 32 Philox-seeded stateful FA subprocess crash/replay campaigns verifying
        // readback-before-commit and at-most-once commitment across read errors, stale plans,
        // and indeterminate exit-9 crashes (both before and after simulated ledger commit).
        let stale_json = r#"{"v":1,"event":"error","data":{"exit":6,"refusal_id":"FA-REF-034"}}"#;
        let vid0 = format!("{:032x}", prepared_slots[0].4);
        let vid1 = format!("{:032x}", prepared_slots[1].4);
        let signer = SigningKey::from_bytes(&[73; 32]);
        let trusted = signer.verifying_key();
        let replay_dir = root.join("replay_outbox");
        std::fs::create_dir(&replay_dir).unwrap();
        for (key, draft, plan, checkpoint, _) in &prepared_slots {
            stage_original(&cx, &replay_dir, &book, draft, &signer).unwrap();
            stage_reviewed_plan(&cx, &replay_dir, &book, key, &trusted, plan, *checkpoint).unwrap();
        }
        let approvals = [
            ReviewedReplay {
                key: &prepared_slots[0].0,
                approved_checkpoint: prepared_slots[0].3,
            },
            ReviewedReplay {
                key: &prepared_slots[1].0,
                approved_checkpoint: prepared_slots[1].3,
            },
        ];
        let mut total_fault_retries = 0usize;
        let mut total_crash_after_write_recoveries = 0usize;
        for seed in 0u64..32 {
            let mut rng = PhiloxStream::new(RngKey {
                seed_root: seed,
                partition: 0xB1,
                domain: 10,
                var_group: 1,
                realization: 0,
                brick: 0,
            });
            let run_dir = root.join(format!("campaign-{seed}"));
            std::fs::create_dir(&run_dir).unwrap();
            // Fault codes: 0=clean, 1=read_err, 2=crash_after_write, 3=crash_before_write, 4=stale_plan
            let read_faults: String = (0..12)
                .map(|i| {
                    if i < 6 && rng.next_u64().is_multiple_of(4) {
                        "1\n"
                    } else {
                        "0\n"
                    }
                })
                .collect();
            let commit_faults: String = (0..12)
                .map(|i| {
                    if i < 6 {
                        match rng.next_u64() % 4 {
                            0 => "0\n",
                            1 => "2\n",
                            2 => "3\n",
                            _ => "4\n",
                        }
                    } else {
                        "0\n"
                    }
                })
                .collect();
            std::fs::write(run_dir.join("read_faults"), read_faults).unwrap();
            std::fs::write(run_dir.join("commit_faults"), commit_faults).unwrap();
            let exe = run_dir.join("fa-sim");
            let state = run_dir.to_str().unwrap();
            assert!(!state.contains('\''));
            let script = format!(
                r#"#!/bin/sh
STATE='{state}'
if [ "$2" = entry ]; then
  VID="$4"
  : > "$STATE/last_absent"
  N=0
  [ -f "$STATE/rn" ] && read -r N < "$STATE/rn"
  N=$((N + 1))
  printf '%s\n' "$N" > "$STATE/rn"
  I=0
  F=0
  while IFS= read -r LINE; do
    I=$((I + 1))
    if [ "$I" -eq "$N" ]; then
      F="$LINE"
      break
    fi
  done < "$STATE/read_faults"
  if [ "$F" = 1 ]; then
    exit 5
  fi
  if [ -f "$STATE/committed_$VID" ]; then
    printf '{{"v":1,"event":"entry","book":"{native_book}","coordinate":{{"branch":"trunk","known_at":9}},"data":{{"vid":"%s","found":true,"class":"Original","effective_date":"2026-03-31","proposal_digest":"{proposal_digest}","entry_digest":"{entry_digest}","recorded_at":8}}}}\n' "$VID"
  else
    printf '%s\n' "$VID" > "$STATE/last_absent"
    printf '{{"v":1,"event":"entry","book":"{native_book}","coordinate":{{"branch":"trunk","known_at":7}},"data":{{"vid":"%s","found":false}}}}\n' "$VID"
  fi
  exit 0
fi
[ "$2" = commit ] || exit 1
BODY=""
if IFS= read -r BODY; then
  exit 1
fi
[ "$BODY" = '{bytes}' ] || exit 1
if [ ! -s "$STATE/last_absent" ]; then
  : > "$STATE/blind_commit"
  exit 98
fi
read -r VID < "$STATE/last_absent"
: > "$STATE/last_absent"
printf '%s\n' "$VID" >> "$STATE/commits"
if [ -f "$STATE/committed_$VID" ]; then
  : > "$STATE/dup_error"
  exit 99
fi
N=0
[ -f "$STATE/cn" ] && read -r N < "$STATE/cn"
N=$((N + 1))
printf '%s\n' "$N" > "$STATE/cn"
I=0
F=0
while IFS= read -r LINE; do
  I=$((I + 1))
  if [ "$I" -eq "$N" ]; then
    F="$LINE"
    break
  fi
done < "$STATE/commit_faults"
case "$F" in
  2)
    : > "$STATE/committed_$VID"
    printf '%s\n' "$VID" >> "$STATE/crash_after_write"
    printf '%s\n' "$VID" >> "$STATE/ledger"
    printf '{{"v":1,"event":"partial"'
    exit 9
    ;;
  3)
    exit 9
    ;;
  4)
    printf '%s\n' '{stale_json}'
    exit 6
    ;;
  *)
    : > "$STATE/committed_$VID"
    printf '%s\n' "$VID" >> "$STATE/ledger"
    printf '{{"v":1,"event":"plan_committed","book":"{native_book}","coordinate":{{"branch":"trunk","known_at":8}},"data":{{"vid":"%s","entry_digest":"{entry_digest}","plan_digest":"{plan_digest}","certificate_digest":"{certificate_digest}","already_recorded":false,"period":"FY2026-P03","recorded_at":8}}}}\n' "$VID"
    ;;
esac
"#
            );
            std::fs::write(&exe, script).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            let daemon = FaDaemon::token_bound(
                &exe,
                Path::new("/synthetic book"),
                Path::new("/synthetic token file"),
                FaBuild::Release,
            )
            .unwrap();

            let mut final_outcomes = None;
            for _attempt in 0..16 {
                match replay_reviewed_batch(&cx, &replay_dir, &book, &trusted, &daemon, &approvals)
                {
                    Ok(outcomes) => {
                        final_outcomes = Some(outcomes);
                        break;
                    }
                    Err(_) => {
                        total_fault_retries += 1;
                    }
                }
            }
            assert!(
                !run_dir.join("blind_commit").exists(),
                "seed {seed}: commit issued without prior absent readback!"
            );
            assert!(
                !run_dir.join("dup_error").exists(),
                "seed {seed}: duplicate commit attempted!"
            );
            if let Ok(caw) = std::fs::read_to_string(run_dir.join("crash_after_write")) {
                total_crash_after_write_recoveries += caw.lines().count();
            }
            let outcomes = final_outcomes.expect("seed campaign must converge within 16 retries");
            assert_eq!(outcomes.len(), 2, "seed {seed}");
            let ledger: Vec<String> = std::fs::read_to_string(run_dir.join("ledger"))
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect();
            assert_eq!(
                ledger,
                vec![vid0.clone(), vid1.clone()],
                "seed {seed}: exact-once commitment order violated"
            );
            let commits_before = std::fs::read_to_string(run_dir.join("commits"))
                .unwrap()
                .lines()
                .count();
            // Clear any unconsumed read faults from the campaign before testing healthy settled replay.
            std::fs::write(run_dir.join("read_faults"), "").unwrap();
            let idempotent =
                replay_reviewed_batch(&cx, &replay_dir, &book, &trusted, &daemon, &approvals)
                    .unwrap();
            assert!(
                idempotent
                    .iter()
                    .all(|o| matches!(o, ReplayOutcome::Existing(_))),
                "seed {seed}: settled replay must return Existing for every slot"
            );
            let commits_after = std::fs::read_to_string(run_dir.join("commits"))
                .unwrap()
                .lines()
                .count();
            assert_eq!(
                commits_before, commits_after,
                "seed {seed}: settled replay issued an unexpected commit"
            );
        }
        assert!(
            total_fault_retries > 0,
            "seeded crash schedule must trigger at least one retry"
        );
        assert!(
            total_crash_after_write_recoveries > 0,
            "seeded crash schedule must exercise at least one indeterminate crash-after-write recovery"
        );
    }
}
