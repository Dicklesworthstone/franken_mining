//! DESIGN (BD-215): request a single-entry plan from the pinned FA CLI using its local dry-run protocol.
//! Determinism: Exact for admission and wire validation; the plan reflects the external book snapshot.

use std::ffi::OsString;
use std::fmt;
use std::path::Path;
use std::time::Duration;

use fmine_evidence::Refusal;
use fmine_io::omf::json::{self, Json};
use fmine_registry::books::BookRow;
use fmine_runtime::budget::FaBuild;
use fmine_runtime::process::{ProcessError, run_program_with_timeout};
use fmine_runtime::region::{Cx, FinanceBridgeRegion, Region, RegionKind};

use crate::trunk_guard::{TrunkChannel, TrunkPostIntent, plan_trunk_post};

const MAX_INTENT_BYTES: usize = 1 << 20;
const MAX_REPLY_BYTES: usize = 4 << 20;

#[derive(Debug)]
pub enum DryRunError {
    Admission(Refusal),
    InvalidInput(&'static str),
    Process(ProcessError),
    Protocol(&'static str),
    Accounting { exit: i64, data: Json },
}

impl fmt::Display for DryRunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Admission(refusal) => write!(f, "{refusal}"),
            Self::InvalidInput(detail) | Self::Protocol(detail) => f.write_str(detail),
            Self::Process(error) => write!(f, "FA dry run: {error}"),
            Self::Accounting { exit, .. } => write!(f, "FA dry run returned exit {exit}"),
        }
    }
}

impl std::error::Error for DryRunError {}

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
    if cx.region() != RegionKind::FinanceBridge
        || !executable.is_absolute()
        || !book_directory.is_absolute()
    {
        return Err(DryRunError::InvalidInput(
            "FA dry run needs the finance region and explicit absolute executable and book paths",
        ));
    }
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
    let exit = result
        .output
        .status
        .code()
        .map(i64::from)
        .ok_or(DryRunError::Protocol(
            "FA child terminated without an exit code",
        ))?;
    if exit == 0 && result.input_error.is_some() {
        return Err(DryRunError::Protocol(
            "FA did not consume the complete intent",
        ));
    }
    plan_reply(
        exit,
        &result.output.stdout,
        &intent.period,
        &admitted.idempotency_key,
    )
}

fn text<'a>(value: &'a Json, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Json::as_str)
}

fn plan_reply(
    exit: i64,
    stdout: &[u8],
    period: &str,
    key: &str,
) -> Result<DryRunPlan, DryRunError> {
    let stdout =
        std::str::from_utf8(stdout).map_err(|_| DryRunError::Protocol("FA output is not UTF-8"))?;
    let mut lines = stdout.lines();
    let line = lines
        .next()
        .filter(|_| lines.next().is_none())
        .ok_or(DryRunError::Protocol(
            "FA dry run requires exactly one NDJSON line",
        ))?;
    let envelope = json::parse(line.as_bytes())
        .map_err(|_| DryRunError::Protocol("invalid FA envelope JSON"))?;
    let Some(data) = envelope
        .get("data")
        .filter(|data| data.as_object().is_some())
    else {
        return Err(DryRunError::Protocol("FA envelope has no data object"));
    };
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
    if exit != 0 || event != Some("plan") {
        return Err(DryRunError::Protocol(
            "FA exit status and event disagree with a dry run",
        ));
    }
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
