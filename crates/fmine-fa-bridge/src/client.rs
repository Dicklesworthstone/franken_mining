//! DESIGN (BD-215): prepare external Workpapers and request single-entry plans through the FA CLI.
//! Determinism: Exact for admission and wire validation; the plan reflects the external book snapshot.

use std::ffi::OsString;
use std::fmt;
use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;

use fmine_core::hash::Digest32;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::omf::json::{self, Json};
use fmine_registry::books::{BookRow, LedgerOfRecord};
use fmine_runtime::budget::FaBuild;
use fmine_runtime::process::{ProcessError, run_program_with_timeout};
use fmine_runtime::region::{Cx, FinanceBridgeRegion, Region, RegionKind};

use crate::merkle_fold::{FA_EXTERNAL_SUBLEDGER_FORMAT, FoldedBatch, MAX_DETAIL_BYTES};
use crate::trunk_guard::{TrunkChannel, TrunkPostIntent, plan_trunk_post};

const MAX_INTENT_BYTES: usize = 1 << 20;
const MAX_REPLY_BYTES: usize = 4 << 20;
const MAX_WORKPAPER_REPLY_BYTES: usize = 64 << 10;
pub const EXTERNAL_WORKPAPER_MIME: &str = "application/vnd.franken.subledger-detail.v1";

#[derive(Debug)]
pub enum FaClientError {
    Admission(Refusal),
    InvalidInput(&'static str),
    Process(ProcessError),
    Protocol(&'static str),
    Accounting { exit: i64, data: Json },
}

pub use FaClientError as DryRunError;

impl fmt::Display for FaClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Admission(refusal) => write!(f, "{refusal}"),
            Self::InvalidInput(detail) | Self::Protocol(detail) => f.write_str(detail),
            Self::Process(error) => write!(f, "FA subprocess: {error}"),
            Self::Accounting { exit, .. } => write!(f, "FA subprocess returned exit {exit}"),
        }
    }
}

impl std::error::Error for FaClientError {}

/// Exact FA-native document ready for a controller to retain and arrange independent review.
#[derive(Debug, PartialEq, Eq)]
pub struct PreparedExternalWorkpaper {
    pub source_batch_digest: Digest32,
    pub idempotency_key: String,
    pub document_oid: Digest32,
    pub document_commit: Digest32,
    pub bytes: Vec<u8>,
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
    if book.ledger_of_record != LedgerOfRecord::Fa {
        return Err(FaClientError::Admission(Refusal::new(
            RefusalCode::Conservation101,
            "rule I3: external-subledger bridge preparation requires an FA-mode book",
        )));
    }
    let mut key = batch.idempotency_key.split(':');
    if key.next() != Some("fmine1")
        || key.next() != Some(book.book_id.as_str())
        || key.next() != Some("extsub")
        || key.next() != Some(book.site.as_str())
        || !key.next().is_some_and(|family| !family.is_empty())
        || !key.next().is_some_and(|period| !period.is_empty())
        || !key
            .next()
            .and_then(|generation| generation.strip_prefix('g'))
            .is_some_and(|generation| {
                generation
                    .parse::<u32>()
                    .is_ok_and(|value| generation == value.to_string())
            })
        || key.next().is_some()
        || batch.idempotency_key != batch.batch_key
    {
        return Err(FaClientError::Admission(Refusal::new(
            RefusalCode::BasisMismatch105,
            "external-subledger workpaper key disagrees with the registered book, site or batch",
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
    Ok(PreparedExternalWorkpaper {
        source_batch_digest: batch.batch_digest,
        idempotency_key: batch.idempotency_key.clone(),
        document_oid: reply_digest(data, "document_oid")?,
        document_commit: reply_digest(data, "doc_commit")?,
        bytes,
    })
}

fn reply_digest(data: &Json, name: &str) -> Result<Digest32, FaClientError> {
    text(data, name)
        .and_then(|hex| decode_hex(hex, 32))
        .and_then(|bytes| bytes.try_into().ok())
        .map(Digest32)
        .filter(|digest| *digest != Digest32::default())
        .ok_or(FaClientError::Protocol(
            "invalid FA Workpaper document identity",
        ))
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
}

impl DryRunPlan {
    #[must_use]
    pub fn envelope(&self) -> &Json {
        &self.envelope
    }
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
    let admitted = plan_trunk_post(book, channel, intent).map_err(DryRunError::Admission)?;
    validate_target(cx, executable, book_directory)?;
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
    let args = [
        OsString::from("--json"),
        OsString::from("post"),
        OsString::from("--book"),
        book_directory.as_os_str().to_owned(),
        OsString::from("--via"),
        OsString::from("fad"),
        OsString::from("--intent"),
        OsString::from("-"),
        OsString::from("--dry-run"),
    ];
    let result = run_program_with_timeout(
        executable,
        &args,
        intent_json,
        MAX_REPLY_BYTES,
        Duration::from_nanos(FaBuild::Debug.post_deadline_ns()),
    )
    .map_err(DryRunError::Process)?;
    let exit = child_exit(&result.output.status, result.input_error.is_some())?;
    plan_reply(
        exit,
        &result.output.stdout,
        &intent.period,
        &admitted.idempotency_key,
    )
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

fn plan_reply(
    exit: i64,
    stdout: &[u8],
    period: &str,
    key: &str,
) -> Result<DryRunPlan, DryRunError> {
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
    Ok(DryRunPlan { envelope })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::merkle_fold::{
        DimensionTag, FoldGranularity, FoldSlotRequest, PostingSide, SourceLine, SourceMovement,
        fold_slot,
    };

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
            granularity: FoldGranularity::AggregateByBucket,
        };
        let movements: Vec<_> = (0..17)
            .map(|id| SourceMovement {
                movement_id: format!("m{id}"),
                cost_center: if id < 16 { "A".into() } else { "B".into() },
                product: "ore".into(),
                lines: [PostingSide::Debit, PostingSide::Credit]
                    .into_iter()
                    .enumerate()
                    .map(|(i, side)| SourceLine {
                        ledger_batch_digest: Digest32([1; 32]),
                        line_seq: i as u32,
                        account: format!("1{id:02}{i}"),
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
        for (index, row) in batch.rows.iter().enumerate() {
            bytes.extend(row.source_digest.0);
            bytes.extend([u8::try_from(index + 1).unwrap(); 16]);
            bytes.push(row.key.side.tag());
            bytes.extend(1u32.to_le_bytes());
            bytes.extend((row.amount_minor + amount_delta).to_le_bytes());
            bytes.extend((row.key.dimensions.len() as u32).to_le_bytes());
            for dimension in &row.key.dimensions {
                bytes.extend(dimension.kind_id.to_le_bytes());
                bytes.extend([3; 16]);
            }
        }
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
            batch.batch_digest,
            Digest32([7; 32])
        )
    }

    #[test]
    fn workpaper_reply_checks_part_and_native_minor_units() {
        let parts = folded_parts();
        let batch = &parts[0];
        let correct = detail_envelope(batch, 0);
        let prepared = workpaper_reply(0, correct.as_bytes(), batch).unwrap();
        assert_eq!(prepared.source_batch_digest, batch.batch_digest);
        assert_eq!(prepared.document_oid, batch.batch_digest);
        assert_eq!(prepared.document_commit, Digest32([7; 32]));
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
            workpaper_reply(0, correct.replace(&"07".repeat(32), &"00".repeat(32)).as_bytes(), batch),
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
        let mut script = String::from(
            r#"#!/bin/sh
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
        for batch in &parts {
            let workpaper =
                prepare_external_workpaper(&cx, &path, directory, &book, batch).unwrap();
            assert_eq!(workpaper.idempotency_key, batch.idempotency_key);
            assert_eq!(workpaper.source_batch_digest, batch.batch_digest);
            assert_eq!(workpaper.bytes.len(), batch.fa_wire_bytes);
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
    }
}
