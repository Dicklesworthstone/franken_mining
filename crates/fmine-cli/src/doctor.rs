//! Upgraded `fmine doctor` (`BD-117`, plan §26.11, §28.4.2, §30.2).
//!
//! Preserves all existing top-level diagnostic fields (`registries_ok`, `units_count`, `crs_count`,
//! `refusals_count`, `verbs_count`, `issuers`) while adding:
//! - `pins`: `franken-stack.lock` foundation pin summary;
//! - `budgets`: `registries/loc_budget.toml` per-crate 80%-warning and overrun diagnostics;
//! - `lifts`: `registries/lifts.toml` lifted-file presence & provenance check;
//! - `forecasts`: `forecasts/` manifest/rules/timestamp presence audit;
//! - `chains`: optional `--segment <path>` (`FMT-SEG-1`) and `--journal <path>` (`FJR1`/`RLJ1`)
//!   hash-chain verification;
//! - `runtime`: live inspection of `--obligations <path>` (`DurableObligationRegistry`, `PO-BED-5`),
//!   `--hwm <cell_id>=<seq>` (projection high-water marks checked against verified `--segment` heads),
//!   and `--little-queue <name>:<lambda>:<mu>:<occupancy>` (`PO-BED-7` Little's-law `ρ ≤ 0.7` audit),
//!   falling back honestly to `"not_deployed"` when a runtime input is not supplied;
//! - `healthy`, `findings_count`, `findings`: top-level fault list across every checked dimension.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use fmine_core::cert::{RecoveryClearance, VerifiedHeadBinding};
use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::omf::json::{Json, parse as parse_json};
use fmine_ledger::segment::SegmentChainWriter;
use fmine_ledger::verify::verify_segment;
use fmine_public::sources::{load_issuer_profile, read_workbook_source, registered_issuers};
use fmine_registry::RegistryCatalog;
use fmine_runtime::obligations::{
    DurableObligationRegistry, ObligationError, ObligationKind, RotatingObligationStore,
};
use fmine_runtime::recovery::{RecoveryError, emit_recovery_clearance};
use fmine_units::ExactQty;

use crate::claim_inspection::resolve_fmined_bin;
use crate::repair::inspect_journal_path;
use crate::{Envelope, NextAction, ROBOT_DOCS_WHY, escape_json};

const MAX_DAEMON_IPC_BYTES: usize = 64 * 1024;
const DEFAULT_CLEARANCE_NODE_ID: &str = "fmined-local";

/// CLI usage summary for `fmine doctor`.
pub const USAGE: &str = "doctor [--segment <file-or-directory>]... [--journal <path>]... [--obligations <file-or-directory>]... [--ob-lab-sla-hours <hours> --as-of-ns <ns>] [--hwm <cell_id>=<seq>]... [--little-queue <name>:<lambda>:<mu>:<occupancy>]... [--socket <fmined.sock> [--fmined-bin <path>]] [--emit-clearance <new-path> [--node-id <id>]]";

/// Machine-readable documentation block for `fmine robot-docs`.
pub const ROBOT_DOCS_JSON: &str = concat!(
    "{\"schema\":\"fmine.doctor.v2\",",
    "\"checks\":[\"registries\",\"issuers\",\"pins\",\"budgets\",\"lifts\",\"forecasts\",\"chains\",\"runtime\",\"findings\"],",
    "\"flags\":[\"--segment <path>\",\"--journal <path>\",\"--obligations <path>\",\"--ob-lab-sla-hours <hours>\",\"--as-of-ns <ns>\",\"--hwm <cell_id>=<seq>\",\"--little-queue <name>:<lambda>:<mu>:<occupancy>\",\"--socket <fmined.sock>\",\"--fmined-bin <path>\",\"--emit-clearance <path>\",\"--node-id <id>\"],",
    "\"scope\":\"Read-only diagnostics cover chain directories, standalone segments, obligations, OB-LAB SLA, HWMs, foundation pins, LOC budgets, Little's-law queues and live fmined probes. --emit-clearance checks complete authority chains and one distinct obligation chain under lock before writing a new diagnostic receipt. For a node using .fmseg files and a rotating obligation WAL, --node-id selects the node receipt. Neither receipt grants authority or replaces fresh verification.\"}"
);

/// Projection high-water mark assertion (`--hwm <cell_id>=<projected_seq>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HwmTarget {
    pub cell_id: String,
    pub projected_seq: u64,
}

/// Exact Little's-law queue observation (`--little-queue <name>:<lambda>:<mu>:<occupancy>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LittleQueueSample {
    pub name: String,
    pub arrival_rate_per_s: ExactQty,
    pub service_rate_per_s: ExactQty,
    pub mean_occupancy: ExactQty,
}

/// Parsed `fmine doctor` command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Command {
    /// Optional `FMT-SEG-1` files or complete chain directories to verify.
    pub segments: Vec<PathBuf>,
    /// Optional `FJR1` / `RLJ1` journal files to hash-chain verify.
    pub journals: Vec<PathBuf>,
    /// Optional durable `OB-*` journal files or complete chain directories (`PO-BED-5`).
    pub obligations: Vec<PathBuf>,
    /// Optional standalone `CLRN` receipt, requiring complete authority and obligation directories.
    pub emit_clearance: Option<PathBuf>,
    /// Optional projection high-water marks to verify against `--segment` authority heads.
    pub hwms: Vec<HwmTarget>,
    /// Optional ingest queue observations to audit under Little's law (`PO-BED-7`, `ρ ≤ 0.7`).
    pub little_queues: Vec<LittleQueueSample>,
    /// Optional live `fmined` Unix domain socket path to probe (`status`, `version_vector`, `telemetry_status`).
    pub socket: Option<PathBuf>,
    /// Optional explicit `fmined` executable path used for `--ipc-send` socket probes.
    pub fmined_bin: Option<PathBuf>,
    /// Optional target `fmined` node identifier bound into `--emit-clearance`.
    pub node_id: Option<String>,
    /// Optional `OB-LAB` turnaround SLA threshold in hours (`NB-23.6`, paired with `--as-of-ns`).
    pub ob_lab_sla_hours: Option<u32>,
    /// Optional explicit evaluation timestamp in UTC nanoseconds (`L-3`, paired with `--ob-lab-sla-hours`).
    pub as_of_ns: Option<i64>,
}

impl Command {
    /// True when no explicit diagnostic target flags were provided.
    #[must_use]
    pub fn is_default(&self) -> bool {
        self.segments.is_empty()
            && self.journals.is_empty()
            && self.obligations.is_empty()
            && self.emit_clearance.is_none()
            && self.hwms.is_empty()
            && self.little_queues.is_empty()
            && self.socket.is_none()
            && self.fmined_bin.is_none()
            && self.node_id.is_none()
            && self.ob_lab_sla_hours.is_none()
            && self.as_of_ns.is_none()
    }
}

/// Parse `doctor` options after global options are stripped.
pub fn parse(words: &[String]) -> Result<Command, String> {
    if words.first().map(String::as_str) != Some("doctor") {
        return Err(format!("expected 'fmine {USAGE}'"));
    }
    let mut cmd = Command::default();
    let mut i = 1;
    while let Some(arg) = words.get(i) {
        match arg.as_str() {
            "--segment" => {
                i += 1;
                let value = words
                    .get(i)
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .ok_or("missing value for --segment")?;
                cmd.segments.push(PathBuf::from(value));
            }
            "--journal" => {
                i += 1;
                let value = words
                    .get(i)
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .ok_or("missing value for --journal")?;
                cmd.journals.push(PathBuf::from(value));
            }
            "--obligations" => {
                i += 1;
                let value = words
                    .get(i)
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .ok_or("missing value for --obligations")?;
                cmd.obligations.push(PathBuf::from(value));
            }
            "--emit-clearance" => {
                i += 1;
                let value = words
                    .get(i)
                    .filter(|value| !value.trim().is_empty() && !value.starts_with("--"))
                    .ok_or("missing value for --emit-clearance")?;
                if cmd.emit_clearance.replace(PathBuf::from(value)).is_some() {
                    return Err("--emit-clearance may be supplied only once".to_string());
                }
            }
            "--hwm" => {
                i += 1;
                let value = words
                    .get(i)
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .ok_or("missing value for --hwm")?;
                cmd.hwms.push(parse_hwm(value)?);
            }
            "--little-queue" => {
                i += 1;
                let value = words
                    .get(i)
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .ok_or("missing value for --little-queue")?;
                cmd.little_queues.push(parse_little_queue(value)?);
            }
            "--socket" => {
                i += 1;
                let value = words
                    .get(i)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or("missing value for --socket")?;
                if cmd.socket.replace(PathBuf::from(value)).is_some() {
                    return Err("--socket may be supplied only once".to_string());
                }
            }
            "--fmined-bin" => {
                i += 1;
                let value = words
                    .get(i)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or("missing value for --fmined-bin")?;
                if cmd.fmined_bin.replace(PathBuf::from(value)).is_some() {
                    return Err("--fmined-bin may be supplied only once".to_string());
                }
            }
            "--node-id" => {
                i += 1;
                let value = words
                    .get(i)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or("missing value for --node-id")?;
                if cmd.node_id.replace(value.clone()).is_some() {
                    return Err("--node-id may be supplied only once".to_string());
                }
            }
            "--ob-lab-sla-hours" => {
                i += 1;
                let value = words
                    .get(i)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or("missing value for --ob-lab-sla-hours")?;
                let hours = value.trim().parse::<u32>().map_err(|_| {
                    format!("invalid --ob-lab-sla-hours '{value}': expected positive u32")
                })?;
                if hours == 0 {
                    return Err("--ob-lab-sla-hours must be >= 1".to_string());
                }
                if cmd.ob_lab_sla_hours.replace(hours).is_some() {
                    return Err("--ob-lab-sla-hours may be supplied only once".to_string());
                }
            }
            "--as-of-ns" => {
                i += 1;
                let value = words
                    .get(i)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or("missing value for --as-of-ns")?;
                let ts = value.trim().parse::<i64>().map_err(|_| {
                    format!("invalid --as-of-ns '{value}': expected i64 nanoseconds")
                })?;
                if cmd.as_of_ns.replace(ts).is_some() {
                    return Err("--as-of-ns may be supplied only once".to_string());
                }
            }
            flag if flag.starts_with("--") => return Err(format!("unknown flag '{flag}'")),
            extra => return Err(format!("unexpected argument '{extra}' after 'doctor'")),
        }
        i += 1;
    }
    if cmd.fmined_bin.is_some() && cmd.socket.is_none() {
        return Err("--fmined-bin requires --socket <fmined.sock>".to_string());
    }
    if cmd.node_id.is_some() && cmd.emit_clearance.is_none() {
        return Err("--node-id requires --emit-clearance <path>".to_string());
    }
    if cmd.emit_clearance.is_some() && cmd.segments.is_empty() && cmd.obligations.is_empty() {
        return Err(
            "--emit-clearance requires at least one --segment or --obligations path".to_string(),
        );
    }
    // origin/main requires at least one --segment and exactly one --obligations.
    // Local accepted either path when --node-id selects a node receipt.
    if cmd.ob_lab_sla_hours.is_some() != cmd.as_of_ns.is_some() {
        return Err(
            "--ob-lab-sla-hours and --as-of-ns must be supplied together (zero ambient clock)"
                .to_string(),
        );
    }
    if cmd.ob_lab_sla_hours.is_some() && cmd.obligations.is_empty() {
        return Err("--ob-lab-sla-hours requires at least one --obligations <path>".to_string());
    }
    if cmd.emit_clearance.is_some()
        && cmd.node_id.is_none()
        && (cmd.segments.is_empty() || cmd.obligations.len() != 1)
    {
        return Err("--emit-clearance requires at least one --segment directory and exactly one --obligations directory".to_string());
    }
    Ok(cmd)
}

fn parse_hwm(raw: &str) -> Result<HwmTarget, String> {
    let Some((cell, seq_str)) = raw.split_once('=') else {
        return Err(format!(
            "invalid --hwm '{raw}' (expected <cell_id>=<projected_seq>)"
        ));
    };
    let cell_id = cell.trim();
    if cell_id.is_empty() {
        return Err(format!("invalid --hwm '{raw}': empty cell_id"));
    }
    let projected_seq = seq_str
        .trim()
        .parse::<u64>()
        .map_err(|_| format!("invalid --hwm '{raw}': projected_seq must be a u64"))?;
    Ok(HwmTarget {
        cell_id: cell_id.to_string(),
        projected_seq,
    })
}

fn parse_little_queue(raw: &str) -> Result<LittleQueueSample, String> {
    let parts: Vec<&str> = raw.split(':').collect();
    if parts.len() != 4 {
        return Err(format!(
            "invalid --little-queue '{raw}' (expected <name>:<lambda>:<mu>:<occupancy>)"
        ));
    }
    let name = parts[0].trim();
    if name.is_empty() {
        return Err(format!("invalid --little-queue '{raw}': empty queue name"));
    }
    let arrival_rate_per_s = ExactQty::from_decimal_str(parts[1].trim())
        .map_err(|_| format!("invalid --little-queue '{raw}': lambda must be a decimal number"))?;
    if arrival_rate_per_s.signum() < 0 {
        return Err(format!(
            "invalid --little-queue '{raw}': lambda must be >= 0"
        ));
    }
    let service_rate_per_s = ExactQty::from_decimal_str(parts[2].trim())
        .map_err(|_| format!("invalid --little-queue '{raw}': mu must be a decimal number"))?;
    if service_rate_per_s.signum() <= 0 {
        return Err(format!("invalid --little-queue '{raw}': mu must be > 0"));
    }
    let mean_occupancy = ExactQty::from_decimal_str(parts[3].trim()).map_err(|_| {
        format!("invalid --little-queue '{raw}': occupancy must be a decimal number")
    })?;
    if mean_occupancy.signum() < 0 {
        return Err(format!(
            "invalid --little-queue '{raw}': occupancy must be >= 0"
        ));
    }
    Ok(LittleQueueSample {
        name: name.to_string(),
        arrival_rate_per_s,
        service_rate_per_s,
        mean_occupancy,
    })
}

/// Execute `fmine doctor`.
pub fn execute(cmd: &Command, workspace_root: &Path) -> Envelope {
    let cat = match RegistryCatalog::load_from_root(workspace_root) {
        Ok(cat) => cat,
        Err(err) => {
            return Envelope::refused(
                "doctor",
                Refusal::new(RefusalCode::InputMissingOrUnreadable506, err.to_string()),
                vec![NextAction::new("fmine robot-docs", ROBOT_DOCS_WHY)],
            );
        }
    };

    let mut findings = Vec::new();
    let issuers = diagnose_issuers(workspace_root, &mut findings);
    let pins = diagnose_pins(workspace_root, &mut findings);
    let budgets = diagnose_budgets(workspace_root, &mut findings);
    let lifts = diagnose_lifts(workspace_root, &mut findings);
    let forecasts = diagnose_forecasts_with_findings(workspace_root, &mut findings);
    let chains = diagnose_chains(cmd, workspace_root, &mut findings);
    let runtime = diagnose_runtime(cmd, workspace_root, &chains.authority_heads, &mut findings);

    let clearance_fragment = if let Some(raw_out) = &cmd.emit_clearance {
        if !chains.errors.is_empty() || !runtime.obligation_errors.is_empty() {
            let mut reasons = Vec::new();
            reasons.extend(chains.errors.iter().cloned());
            reasons.extend(runtime.obligation_errors.iter().cloned());
            return Envelope::refused(
                "doctor",
                Refusal::new(
                    RefusalCode::DigestMismatch505,
                    format!(
                        "refusing to emit recovery clearance because {} chain integrity error(s) were detected: {}",
                        reasons.len(),
                        reasons.join("; ")
                    ),
                ),
                vec![NextAction::new(
                    "fmine repair plan --segment <path>",
                    "inspect torn tail before repairing and re-running fmine doctor --emit-clearance",
                )],
            );
        }
        if chains.has_segment_chain || runtime.has_segment_chain {
            if cmd.node_id.is_some()
                || !chains.bindings.is_empty()
                || !runtime.obligation_summaries.is_empty()
            {
                return Envelope::usage_error(
                    "doctor",
                    "cannot mix a node receipt with segment-chain recovery",
                );
            }
            let Some(obligations) = cmd
                .obligations
                .first()
                .filter(|_| cmd.obligations.len() == 1)
            else {
                return Envelope::usage_error(
                    "doctor",
                    "clearance requires exactly one obligation chain directory",
                );
            };
            let output = raw_out;
            let authorities: Vec<PathBuf> = cmd
                .segments
                .iter()
                .map(|path| resolve_input_path(path, workspace_root))
                .collect();
            match emit_recovery_clearance(
                &authorities,
                &resolve_input_path(obligations, workspace_root),
                &resolve_input_path(output, workspace_root),
            ) {
                Ok(clearance) => format!(
                    ",\"recovery_clearance\":{{\"path\":\"{}\",\"format\":\"CLRN/1\",\"clearance_digest\":\"{}\",\"segment_count\":{},\"obligation_head\":\"{}\",\"execution_authorized\":false,\"reserve_disclosure_claim\":false,\"geotechnical_signoff\":false,\"regulatory_compliance_claim\":false}}",
                    escape_json(&output.to_string_lossy()),
                    clearance.clearance_digest(),
                    clearance.segment_heads().len(),
                    clearance.obligation_head(),
                ),
                Err(error) => {
                    return Envelope::refused(
                        "doctor",
                        recovery_refusal(error),
                        vec![NextAction::new(
                            "fmine robot-docs",
                            "inspect complete chain directories and resolve durable obligations before issuing a recovery receipt",
                        )],
                    );
                }
            }
        } else {
            if runtime.obligation_summaries.len() > 1 {
                return Envelope::refused(
                    "doctor",
                    Refusal::new(
                        RefusalCode::UndeclaredUnitBasisOrTz107,
                        "--emit-clearance supports at most one --obligations store per node clearance",
                    ),
                    vec![NextAction::new("fmine doctor --help", "check doctor flags")],
                );
            }
            let ob =
                runtime
                    .obligation_summaries
                    .first()
                    .copied()
                    .unwrap_or(ObligationAuditSummary {
                        head_digest: Digest32([0u8; 32]),
                        segment_count: 0,
                        event_count: 0,
                        open_count: 0,
                    });
            let node_id = cmd.node_id.as_deref().unwrap_or(DEFAULT_CLEARANCE_NODE_ID);
            let clearance = match RecoveryClearance::build(
                node_id,
                "fmine doctor",
                chains.bindings,
                ob.head_digest,
                ob.segment_count,
                ob.event_count,
                ob.open_count,
            ) {
                Ok(c) => c,
                Err(err) => {
                    return Envelope::refused(
                        "doctor",
                        Refusal::new(
                            RefusalCode::UndeclaredUnitBasisOrTz107,
                            format!("cannot construct recovery clearance: {err}"),
                        ),
                        vec![NextAction::new("fmine robot-docs", ROBOT_DOCS_WHY)],
                    );
                }
            };
            let out_path = resolve_input_path(raw_out, workspace_root);
            if let Err(refusal) = write_clearance_atomic_new(&out_path, &clearance) {
                return Envelope::refused(
                    "doctor",
                    refusal,
                    vec![NextAction::new("fmine robot-docs", ROBOT_DOCS_WHY)],
                );
            }
            format!(
                ",\"clearance\":{{\"emitted\":true,\"path\":\"{}\",\"node_id\":\"{}\",\"clearance_digest\":\"{}\",\"segments_bound\":{},\"obligation_segments\":{},\"obligation_events\":{},\"obligation_open\":{},\"obligation_head_digest\":\"{}\"}}",
                escape_json(&raw_out.to_string_lossy()),
                escape_json(&clearance.node_id),
                clearance.clearance_digest.to_hex(),
                clearance.segment_heads.len(),
                clearance.obligation_segment_count,
                clearance.obligation_event_count,
                clearance.obligation_open_count,
                clearance.obligation_head_digest.to_hex(),
            )
        }
    } else {
        String::new()
    };

    let healthy = findings.is_empty();
    let findings_json: Vec<String> = findings
        .iter()
        .map(|f| format!("\"{}\"", escape_json(f)))
        .collect();

    let payload = format!(
        "{{\"registries_ok\":true,\"healthy\":{healthy},\"findings_count\":{},\"findings\":[{}],\"units_count\":{},\"crs_count\":{},\"refusals_count\":{},\"verbs_count\":{},\"issuers\":[{}],\"pins\":{pins},\"budgets\":{budgets},\"lifts\":{lifts},\"forecasts\":{forecasts},\"chains\":{},\"runtime\":{}{clearance_fragment}}}",
        findings.len(),
        findings_json.join(","),
        cat.unit_symbols.len(),
        cat.crs_codes.len(),
        cat.refusal_codes.len(),
        cat.verb_names.len(),
        issuers.join(","),
        chains.json,
        runtime.json,
    );

    Envelope::ok(
        "doctor",
        payload,
        vec![NextAction::new(
            "fmine assure public --synthetic",
            "known-answer run on synthetic workbooks that exercises every ledger state",
        )],
    )
}

fn recovery_refusal(error: RecoveryError) -> Refusal {
    let code = match &error {
        RecoveryError::Ledger(error) => return error.to_refusal(),
        RecoveryError::Obligations(ObligationError::Store(error)) => return error.to_refusal(),
        RecoveryError::Io { .. } => RefusalCode::InputMissingOrUnreadable506,
        RecoveryError::UnresolvedObligations { .. }
        | RecoveryError::UnresolvedAuthorityObligations { .. } => {
            RefusalCode::FrozenRecordMutation507
        }
        RecoveryError::Inventory { .. }
        | RecoveryError::Obligations(_)
        | RecoveryError::Clearance(_) => RefusalCode::DigestMismatch505,
    };
    Refusal::new(code, error.to_string())
}

/// Each registered source of one issuer, as `(file, [present, bytes_ok, digest_ok])`, or why the issuer's
/// source registry does not load.
pub(crate) type SourceChecks = Result<Vec<(String, [bool; 3])>, String>;

/// Returns (registered, present, verified). Verification requires both registered pins to match.
pub(crate) fn source_counts(files: &[(String, [bool; 3])]) -> (usize, usize, usize) {
    let present = files.iter().filter(|(_, [present, _, _])| *present).count();
    let verified = files
        .iter()
        .filter(|(_, [present, bytes_ok, digest_ok])| *present && *bytes_ok && *digest_ok)
        .count();
    (files.len(), present, verified)
}

/// DESIGN (bd-xzvb.1). Verify the original filing, including annual reports larger than the
/// table parser accepts. A digest match grants neither parsing nor two-reader agreement.
fn html_source_check(root: &Path, source: &fmine_public::sources::HtmlSourceRow) -> [bool; 3] {
    let path = root.join(&source.dir).join(&source.file);
    let Ok(resolved) = path.canonicalize() else {
        return [path.exists(), false, false];
    };
    if !root.canonicalize().is_ok_and(|r| resolved.starts_with(r)) || !resolved.is_file() {
        return [true, false, false];
    }
    let Ok(file) = File::open(resolved) else {
        return [true, false, false];
    };
    let mut bytes = Vec::new();
    if file
        .take(source.bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 != source.bytes
    {
        return [true, false, false];
    }
    [true, true, sha256(&bytes).to_hex() == source.sha256]
}

/// Bare triage predicts workbook assurance. Only doctor includes optional HTML filings.
pub(crate) fn issuer_source_checks(
    workspace_root: &Path,
    include_html: bool,
) -> Vec<(String, SourceChecks)> {
    registered_issuers(workspace_root)
        .into_iter()
        .map(|name| {
            let checks = load_issuer_profile(workspace_root, &name)
                .map(|p| {
                    let dir = workspace_root.join(&p.corpus_dir);
                    let html = p
                        .html_sources
                        .iter()
                        .filter(|_| include_html)
                        .map(|s| (s.file.clone(), html_source_check(workspace_root, s)));
                    p.sources
                        .iter()
                        .map(|s| {
                            let path = dir.join(&s.file_name);
                            let check = match read_workbook_source(&path) {
                                Ok(bytes) => [
                                    true,
                                    bytes.len() as u64 == s.bytes,
                                    sha256(&bytes).to_hex() == s.sha256_hex,
                                ],
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => [false; 3],
                                // Record presence only if the path can be observed.
                                Err(_) => [path.exists(), false, false],
                            };
                            (s.file_name.clone(), check)
                        })
                        .chain(html)
                        .collect()
                })
                .map_err(|r| r.what);
            (name, checks)
        })
        .collect()
}

fn diagnose_issuers(workspace_root: &Path, findings: &mut Vec<String>) -> Vec<String> {
    issuer_source_checks(workspace_root, true)
        .iter()
        .map(|(name, checks)| match checks {
            Ok(checks) => {
                let (registered, present, verified) = source_counts(checks);
                let rows: Vec<String> = checks
                    .iter()
                    .map(|(file, [present, bytes_ok, digest_ok])| {
                        if !*present {
                            let kind = if file.ends_with(".htm") || file.ends_with(".html") {
                                "HTML filing"
                            } else {
                                "workbook"
                            };
                            findings.push(format!(
                                "issuer:{name}:{file}: registered {kind} was not found or could not be accessed"
                            ));
                        } else if !*bytes_ok || !*digest_ok {
                            findings.push(format!(
                                "issuer:{name}:{file}: present corpus entry unreadable or failed byte/digest check"
                            ));
                        }
                        format!(
                            "{{\"file\":\"{}\",\"present\":{present},\"bytes_ok\":{bytes_ok},\"digest_ok\":{digest_ok}}}",
                            escape_json(file)
                        )
                    })
                    .collect();
                format!(
                    "{{\"issuer\":\"{}\",\"registry_ok\":true,\"sources_registered\":{registered},\"sources_present\":{present},\"sources_verified\":{verified},\"sources\":[{}]}}",
                    escape_json(name),
                    rows.join(",")
                )
            }
            Err(what) => {
                findings.push(format!("issuer:{name}: registry error: {what}"));
                format!(
                    "{{\"issuer\":\"{}\",\"registry_ok\":false,\"error\":\"{}\"}}",
                    escape_json(name),
                    escape_json(what)
                )
            }
        })
        .collect()
}

fn diagnose_pins(workspace_root: &Path, findings: &mut Vec<String>) -> String {
    let path = workspace_root.join("franken-stack.lock");
    let Ok(text) = std::fs::read_to_string(&path) else {
        findings.push("pins: franken-stack.lock missing or unreadable".to_string());
        return "{\"present\":false,\"foundations\":0,\"asupersync_pin\":null}".to_string();
    };
    let mut foundations = 0usize;
    let mut asupersync_pin: Option<String> = None;
    let mut in_asupersync = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line == "[[foundation]]" {
            foundations += 1;
            in_asupersync = false;
        } else if line == "name = \"asupersync\"" {
            in_asupersync = true;
        } else if in_asupersync && let Some(rest) = line.strip_prefix("pin = \"") {
            asupersync_pin = rest
                .strip_suffix('"')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
        }
    }
    if foundations == 0 {
        findings.push("pins: franken-stack.lock contains 0 foundation entries".to_string());
    }
    if asupersync_pin.is_none() {
        findings.push("pins: missing asupersync pin in franken-stack.lock".to_string());
    }
    let pin_json = asupersync_pin.map_or_else(
        || "null".to_string(),
        |p| format!("\"{}\"", escape_json(&p)),
    );
    format!("{{\"present\":true,\"foundations\":{foundations},\"asupersync_pin\":{pin_json}}}")
}

fn diagnose_budgets(workspace_root: &Path, findings: &mut Vec<String>) -> String {
    // Per `docs/delivery/DECISION-2026-12-08-loc-budget-telemetry.md` (`NB-19.1`, `bd-c36z.1`),
    // per-crate LOC ceilings are non-blocking telemetry and share the S0 scanner with `xtask`.
    // origin/main pushed a `budget:{crate}` finding when LOC exceeded ceiling.
    let scan = match fmine_registry::catalog::scan_workspace_loc_budgets(workspace_root) {
        Ok(s) => s,
        Err(msg) => {
            findings.push(format!("budgets: {msg}"));
            return "{\"present\":false,\"telemetry_only\":true,\"crates_checked\":0,\"total_actual_loc\":0,\"crate_loc\":[],\"warn_80_pct\":[],\"over_planned\":[],\"over_ceiling\":[]}"
                .to_string();
        }
    };
    let mut crate_loc = Vec::new();
    let mut warn_80 = Vec::new();
    let mut over_planned = Vec::new();
    let mut over_ceiling = Vec::new();

    for row in &scan.rows {
        if !row.crate_dir_exists {
            continue;
        }
        crate_loc.push(format!(
            "{{\"crate\":\"{}\",\"actual_loc\":{}}}",
            escape_json(&row.name),
            row.actual_loc
        ));
        if row.over_ceiling {
            over_ceiling.push(format!("\"{}\"", escape_json(&row.name)));
        } else if row.over_planned {
            over_planned.push(format!("\"{}\"", escape_json(&row.name)));
        } else if row.warn_80_pct {
            warn_80.push(format!("\"{}\"", escape_json(&row.name)));
        }
    }

    format!(
        "{{\"present\":true,\"telemetry_only\":true,\"crates_checked\":{},\"total_actual_loc\":{},\"crate_loc\":[{}],\"warn_80_pct\":[{}],\"over_planned\":[{}],\"over_ceiling\":[{}]}}",
        crate_loc.len(),
        scan.total_actual,
        crate_loc.join(","),
        warn_80.join(","),
        over_planned.join(","),
        over_ceiling.join(",")
    )
}

fn diagnose_lifts(workspace_root: &Path, findings: &mut Vec<String>) -> String {
    let path = workspace_root.join("registries/lifts.toml");
    let Ok(text) = std::fs::read_to_string(&path) else {
        findings.push("lifts: registries/lifts.toml missing or unreadable".to_string());
        return "{\"present\":false,\"entries\":0,\"missing_targets\":[]}".to_string();
    };
    let mut entries = 0usize;
    let mut missing = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line == "[[lift]]" {
            entries += 1;
        } else if let Some(rest) = line.strip_prefix("target = \"")
            && let Some(target) = rest.strip_suffix('"')
            && !workspace_root.join(target).is_file()
        {
            missing.push(format!("\"{}\"", escape_json(target)));
            findings.push(format!("lifts: missing lifted target '{target}'"));
        }
    }
    format!(
        "{{\"present\":true,\"entries\":{entries},\"missing_targets\":[{}]}}",
        missing.join(",")
    )
}

pub(crate) fn diagnose_forecasts(workspace_root: &Path) -> String {
    let mut ignored = Vec::new();
    diagnose_forecasts_with_findings(workspace_root, &mut ignored)
}

fn diagnose_forecasts_with_findings(workspace_root: &Path, findings: &mut Vec<String>) -> String {
    let dir = workspace_root.join("forecasts");
    let first_finding = findings.len();
    if dir.is_symlink() || !dir.is_dir() {
        if dir.is_symlink() || dir.exists() {
            findings.push("forecasts: expected a directory without a symbolic link".to_owned());
        }
        return "{\"present\":false,\"rules_files\":0,\"tsr_proofs\":0,\"records\":0,\"manifests\":0,\"manifest_paths\":[]}"
            .to_string();
    }
    let mut rules_files = 0usize;
    let mut tsr_proofs = 0usize;
    let mut records = 0usize;
    let mut manifests = Vec::new();
    let mut stack = vec![dir.clone()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&cur) else {
            findings.push(format!(
                "forecasts: unreadable directory '{}'",
                cur.display()
            ));
            continue;
        };
        for entry in rd {
            let Ok(entry) = entry else {
                findings.push(format!(
                    "forecasts: unreadable entry in '{}'",
                    cur.display()
                ));
                continue;
            };
            let p = entry.path();
            let Ok(kind) = entry.file_type() else {
                findings.push(format!("forecasts: unknown entry type '{}'", p.display()));
                continue;
            };
            if kind.is_dir() {
                stack.push(p);
            } else if kind.is_symlink() {
                findings.push(format!(
                    "forecasts: excluded symbolic link '{}'",
                    p.display()
                ));
            } else if kind.is_file()
                && let Some(name) = p.file_name().and_then(|n| n.to_str())
            {
                if name.ends_with(".rules.toml") || name == "rules.toml" {
                    rules_files += 1;
                } else if name.ends_with(".tsr") {
                    tsr_proofs += 1;
                } else if name == "record.toml" || name == "forecasts.csv" {
                    records += 1;
                } else if name == "manifest.toml" {
                    let Some(relative) = p.strip_prefix(&dir).ok().and_then(Path::to_str) else {
                        findings.push("forecasts: manifest path is not representable".to_owned());
                        continue;
                    };
                    let relative = relative.replace(std::path::MAIN_SEPARATOR, "/");
                    if relative.contains(['\\', ':']) {
                        findings.push("forecasts: non-portable manifest path".to_owned());
                        continue;
                    }
                    manifests.push(format!("\"{}\"", escape_json(&relative)));
                    match std::fs::read_to_string(&p) {
                        Ok(txt) if !txt.trim().is_empty() => {}
                        Ok(_) => {
                            findings.push(format!("forecasts: empty manifest '{}'", p.display()))
                        }
                        Err(e) => findings.push(format!(
                            "forecasts: unreadable manifest '{}': {e}",
                            p.display()
                        )),
                    }
                }
            }
        }
    }
    manifests.sort();
    findings[first_finding..].sort();
    format!(
        "{{\"present\":true,\"rules_files\":{rules_files},\"tsr_proofs\":{tsr_proofs},\"records\":{records},\"manifests\":{},\"manifest_paths\":[{}]}}",
        manifests.len(),
        manifests.join(",")
    )
}

fn resolve_input_path(raw: &Path, workspace_root: &Path) -> PathBuf {
    if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        workspace_root.join(raw)
    }
}

struct ChainDiagnostics {
    has_segment_chain: bool,
    json: String,
    authority_heads: BTreeMap<String, Result<u64, String>>,
    bindings: Vec<VerifiedHeadBinding>,
    errors: Vec<String>,
}

#[derive(Clone, Copy)]
struct ObligationAuditSummary {
    head_digest: Digest32,
    segment_count: u32,
    event_count: u64,
    open_count: u64,
}

struct RuntimeDiagnostics {
    has_segment_chain: bool,
    json: String,
    obligation_summaries: Vec<ObligationAuditSummary>,
    obligation_errors: Vec<String>,
}

fn write_clearance_atomic_new(
    out_path: &Path,
    clearance: &RecoveryClearance,
) -> Result<(), Refusal> {
    if out_path.exists() {
        return Err(Refusal::new(
            RefusalCode::FrozenRecordMutation507,
            format!(
                "refusing to overwrite existing clearance file '{}'",
                out_path.display()
            ),
        ));
    }
    let bytes = clearance.to_bytes().map_err(|e| {
        Refusal::new(
            RefusalCode::DigestMismatch505,
            format!("failed to encode recovery clearance: {e}"),
        )
    })?;
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| {
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("failed to create clearance parent dir: {e}"),
            )
        })?;
    }
    let mut partial_name = out_path
        .file_name()
        .map(std::ffi::OsStr::to_os_string)
        .unwrap_or_else(|| std::ffi::OsString::from("clearance"));
    partial_name.push(".partial");
    let partial = out_path.with_file_name(partial_name);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&partial).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("failed to create '{}': {e}", partial.display()),
        )
    })?;
    if let Err(e) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
        let _ = fs::remove_file(&partial);
        return Err(Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("failed to write/sync '{}': {e}", partial.display()),
        ));
    }
    drop(file);
    if let Err(e) = fs::rename(&partial, out_path) {
        let _ = fs::remove_file(&partial);
        return Err(Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!(
                "failed to atomically rename '{}' -> '{}': {e}",
                partial.display(),
                out_path.display()
            ),
        ));
    }
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
        && let Ok(dir) = File::open(parent)
    {
        let _ = dir.sync_all();
    }
    Ok(())
}

fn expand_segment_targets(
    raw_targets: &[PathBuf],
    workspace_root: &Path,
    findings: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> Vec<(PathBuf, PathBuf)> {
    let mut expanded = Vec::new();
    for raw in raw_targets {
        let resolved = resolve_input_path(raw, workspace_root);
        if resolved.is_dir() {
            match fs::read_dir(&resolved) {
                Ok(entries) => {
                    let mut segs = Vec::new();
                    let mut chain = false;
                    for entry in entries {
                        let p = match entry {
                            Ok(e) => e.path(),
                            Err(e) => {
                                let msg = format!("chain:segment:{}: {e}", raw.display());
                                findings.push(msg.clone());
                                errors.push(msg);
                                continue;
                            }
                        };
                        chain |= p.extension().is_some_and(|e| e == "seg");
                        if p.extension().and_then(|e| e.to_str()) == Some("fmseg") {
                            segs.push(p);
                        }
                    }
                    if chain || segs.is_empty() {
                        expanded.push((raw.clone(), resolved));
                        continue;
                    }
                    segs.sort();
                    for p in segs {
                        let display = p
                            .file_name()
                            .map_or_else(|| p.clone(), |name| raw.join(name));
                        expanded.push((display, p));
                    }
                }
                Err(err) => {
                    let msg = format!(
                        "chain:segment:{}: cannot read directory: {err}",
                        raw.display()
                    );
                    findings.push(msg.clone());
                    errors.push(msg);
                }
            }
        } else {
            expanded.push((raw.clone(), resolved));
        }
    }
    expanded
}

fn diagnose_chains(
    cmd: &Command,
    workspace_root: &Path,
    findings: &mut Vec<String>,
) -> ChainDiagnostics {
    let mut authority_heads: BTreeMap<String, Result<u64, String>> = BTreeMap::new();
    let mut bindings: Vec<VerifiedHeadBinding> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let expanded_segments =
        expand_segment_targets(&cmd.segments, workspace_root, findings, &mut errors);
    let mut has_segment_chain = false;
    let seg_rows: Vec<String> = expanded_segments
        .iter()
        .map(|(raw, path)| {
            if path.is_dir() {
                has_segment_chain = true;
                return diagnose_chain_directory(raw, path, &mut authority_heads, findings);
            }
            match verify_segment(path) {
            Ok(v) => {
                let ok = v.torn_bytes == 0;
                if ok {
                    match authority_heads.get(&v.cell_id) {
                        None => {
                            authority_heads.insert(v.cell_id.clone(), Ok(v.record_count));
                            bindings.push(VerifiedHeadBinding::new(
                                v.cell_id.clone(),
                                v.record_count,
                                v.head_hash,
                                v.mmr_root,
                                v.file_sha256,
                            ));
                        }
                        Some(Ok(prev)) if *prev == v.record_count => {}
                        Some(Ok(prev)) => {
                            let msg = format!(
                                "conflicting segment record counts for {}: {} vs {}",
                                v.cell_id, prev, v.record_count
                            );
                            let full = format!("chain:segment:{}: {msg}", raw.display());
                            findings.push(full.clone());
                            errors.push(full);
                            authority_heads.insert(v.cell_id.clone(), Err(msg));
                        }
                        Some(Err(_)) => {
                            // Preserve existing unhealthy status for this cell_id; never
                            // let a second healthy segment mask an unhealthy one.
                        }
                    }
                } else {
                    authority_heads
                        .insert(v.cell_id.clone(), Err(format!("segment status {}", v.status)));
                    let full = format!(
                        "chain:segment:{}: {} ({} torn bytes)",
                        raw.display(),
                        v.status,
                        v.torn_bytes
                    );
                    findings.push(full.clone());
                    errors.push(full);
                }
                format!(
                    "{{\"path\":\"{}\",\"kind\":\"fmt_seg_1\",\"ok\":{ok},\"status\":\"{}\",\"cell_id\":\"{}\",\"records\":{},\"head_hash\":\"{}\",\"mmr_root\":\"{}\",\"verified_bytes\":{},\"total_bytes\":{},\"torn_bytes\":{},\"issue\":{}}}",
                    escape_json(&raw.to_string_lossy()),
                    v.status,
                    escape_json(&v.cell_id),
                    v.record_count,
                    v.head_hash,
                    v.mmr_root,
                    v.verified_bytes,
                    v.total_bytes,
                    v.torn_bytes,
                    v.issue.as_ref().map_or_else(
                        || "null".to_string(),
                        |s| format!("\"{}\"", escape_json(s))
                    )
                )
            }
            Err(err) => {
                let full = format!("chain:segment:{}: corrupt: {err}", raw.display());
                findings.push(full.clone());
                errors.push(full);
                format!(
                    "{{\"path\":\"{}\",\"kind\":\"fmt_seg_1\",\"ok\":false,\"status\":\"corrupt\",\"error\":\"{}\"}}",
                    escape_json(&raw.to_string_lossy()),
                    escape_json(&err.to_string())
                )
            }
        }
        })
        .collect();

    let journal_rows: Vec<String> = cmd
        .journals
        .iter()
        .map(|raw| {
            let path = resolve_input_path(raw, workspace_root);
            match inspect_journal_path(&path, None) {
                Ok(j) => {
                    let ok = j.torn_bytes == 0;
                    if !ok {
                        let full = format!(
                            "chain:journal:{}: torn_tail ({} torn bytes)",
                            raw.display(),
                            j.torn_bytes
                        );
                        findings.push(full.clone());
                        errors.push(full);
                    }
                    format!(
                        "{{\"path\":\"{}\",\"kind\":\"{}\",\"ok\":{ok},\"status\":\"{}\",\"records\":{},\"head_hash\":\"{}\",\"verified_bytes\":{},\"total_bytes\":{},\"torn_bytes\":{},\"issue\":{}}}",
                        escape_json(&raw.to_string_lossy()),
                        j.kind_label,
                        if ok { "clean" } else { "torn_tail" },
                        j.retained_records,
                        j.last_verified_head,
                        j.verified_bytes,
                        j.original_bytes,
                        j.torn_bytes,
                        if ok {
                            "null".to_string()
                        } else {
                            format!("\"{}\"", escape_json(&j.reason))
                        }
                    )
                }
                Err(err) => {
                    let full = format!("chain:journal:{}: corrupt: {}", raw.display(), err.what);
                    findings.push(full.clone());
                    errors.push(full);
                    format!(
                        "{{\"path\":\"{}\",\"kind\":\"journal\",\"ok\":false,\"status\":\"corrupt\",\"error\":\"{}\"}}",
                        escape_json(&raw.to_string_lossy()),
                        escape_json(&err.what)
                    )
                }
            }
        })
        .collect();

    bindings.sort();
    ChainDiagnostics {
        has_segment_chain,
        json: format!(
            "{{\"segments\":[{}],\"journals\":[{}]}}",
            seg_rows.join(","),
            journal_rows.join(",")
        ),
        authority_heads,
        bindings,
        errors,
    }
}

fn diagnose_chain_directory(
    raw: &Path,
    path: &Path,
    authority_heads: &mut BTreeMap<String, Result<u64, String>>,
    findings: &mut Vec<String>,
) -> String {
    match SegmentChainWriter::inspect(path) {
        Ok(inspected) => {
            let snapshot = &inspected.snapshot;
            match authority_heads.get(&snapshot.cell_id) {
                None => {
                    authority_heads.insert(snapshot.cell_id.clone(), Ok(snapshot.committed_count));
                }
                Some(Ok(previous)) if *previous != snapshot.committed_count => {
                    let detail = format!(
                        "conflicting authority counts for {}: {} vs {}",
                        snapshot.cell_id, previous, snapshot.committed_count
                    );
                    findings.push(format!("chain:segment:{}: {detail}", raw.display()));
                    authority_heads.insert(snapshot.cell_id.clone(), Err(detail));
                }
                Some(_) => {}
            }
            if !snapshot.open_obligations.is_empty() {
                findings.push(format!(
                    "chain:segment:{}: {} unresolved authority obligations",
                    raw.display(),
                    snapshot.open_obligations.len()
                ));
            }
            let segments: Vec<String> = inspected.segments.iter().map(|segment| format!(
                "{{\"file_name\":\"{}\",\"first_seq\":{},\"records\":{},\"head_hash\":\"{}\",\"blake3_root\":\"{}\",\"sealed\":{}}}",
                escape_json(&segment.file_name), segment.first_seq, segment.record_count,
                segment.head_hash, segment.blake3_root, segment.sealed,
            )).collect();
            format!(
                "{{\"path\":\"{}\",\"kind\":\"fmt_seg_1_chain\",\"ok\":true,\"status\":\"clean\",\"cell_id\":\"{}\",\"records\":{},\"head_hash\":\"{}\",\"mmr_root\":\"{}\",\"segment_count\":{},\"torn_bytes\":0,\"open_obligations\":{},\"segments\":[{}]}}",
                escape_json(&raw.to_string_lossy()),
                escape_json(&snapshot.cell_id),
                snapshot.committed_count,
                snapshot.head_hash,
                snapshot.mmr_root,
                inspected.segments.len(),
                snapshot.open_obligations.len(),
                segments.join(","),
            )
        }
        Err(error) => {
            findings.push(format!(
                "chain:segment:{}: corrupt or unreadable: {error}",
                raw.display()
            ));
            format!(
                "{{\"path\":\"{}\",\"kind\":\"fmt_seg_1_chain\",\"ok\":false,\"status\":\"corrupt\",\"error\":\"{}\"}}",
                escape_json(&raw.to_string_lossy()),
                escape_json(&error.to_string()),
            )
        }
    }
}

fn diagnose_runtime(
    cmd: &Command,
    workspace_root: &Path,
    authority_heads: &BTreeMap<String, Result<u64, String>>,
    findings: &mut Vec<String>,
) -> RuntimeDiagnostics {
    let hwm_json = if cmd.hwms.is_empty() {
        "\"not_deployed\"".to_string()
    } else {
        let rows: Vec<String> = cmd
            .hwms
            .iter()
            .map(|h| match authority_heads.get(&h.cell_id) {
                None => {
                    findings.push(format!(
                        "hwm:{}: no verified --segment authority supplied for cell",
                        h.cell_id
                    ));
                    format!(
                        "{{\"cell_id\":\"{}\",\"projected_seq\":{},\"authority_records\":null,\"lag\":null,\"ok\":false,\"status\":\"unknown_authority\"}}",
                        escape_json(&h.cell_id),
                        h.projected_seq
                    )
                }
                Some(Err(reason)) => {
                    findings.push(format!(
                        "hwm:{}: authority segment unhealthy ({reason})",
                        h.cell_id
                    ));
                    format!(
                        "{{\"cell_id\":\"{}\",\"projected_seq\":{},\"authority_records\":null,\"lag\":null,\"ok\":false,\"status\":\"authority_unhealthy\",\"error\":\"{}\"}}",
                        escape_json(&h.cell_id),
                        h.projected_seq,
                        escape_json(reason)
                    )
                }
                Some(Ok(auth_records)) => {
                    if h.projected_seq > *auth_records {
                        findings.push(format!(
                            "hwm:{}: projected_seq {} exceeds authority records {}",
                            h.cell_id, h.projected_seq, auth_records
                        ));
                        format!(
                            "{{\"cell_id\":\"{}\",\"projected_seq\":{},\"authority_records\":{auth_records},\"lag\":null,\"ok\":false,\"status\":\"ahead_of_authority\"}}",
                            escape_json(&h.cell_id),
                            h.projected_seq
                        )
                    } else if h.projected_seq < *auth_records {
                        let lag = auth_records - h.projected_seq;
                        findings.push(format!(
                            "hwm:{}: projection lags authority by {lag} batch(es)",
                            h.cell_id
                        ));
                        format!(
                            "{{\"cell_id\":\"{}\",\"projected_seq\":{},\"authority_records\":{auth_records},\"lag\":{lag},\"ok\":false,\"status\":\"lagging\"}}",
                            escape_json(&h.cell_id),
                            h.projected_seq
                        )
                    } else {
                        format!(
                            "{{\"cell_id\":\"{}\",\"projected_seq\":{},\"authority_records\":{auth_records},\"lag\":0,\"ok\":true,\"status\":\"caught_up\"}}",
                            escape_json(&h.cell_id),
                            h.projected_seq
                        )
                    }
                }
            })
            .collect();
        format!("[{}]", rows.join(","))
    };

    let mut has_segment_chain = false;
    let mut obligation_summaries = Vec::new();
    let mut obligation_errors = Vec::new();
    let obligations_json = if cmd.obligations.is_empty() {
        "\"not_deployed\"".to_string()
    } else {
        let rows: Vec<String> = cmd
            .obligations
            .iter()
            .map(|raw| {
                let path = resolve_input_path(raw, workspace_root);
                if path.is_dir() && path.join("ob_000001.seg").is_file() && !path.join("segment_000001.seg").exists() {
                    match RotatingObligationStore::inspect_dir(&path) {
                        Ok(inspected) => {
                            let open = inspected.registry.open_obligations();
                            let indeterminate = inspected.registry.indeterminate_obligations();
                            let quiescent = open.is_empty();
                            if !quiescent {
                                findings.push(format!(
                                    "obligations:{}: {} open obligation(s) violate quiescence (PO-BED-5)",
                                    raw.display(),
                                    open.len()
                                ));
                            }
                            obligation_summaries.push(ObligationAuditSummary {
                                head_digest: inspected.head_digest,
                                segment_count: inspected.segment_count(),
                                event_count: inspected.total_events(),
                                open_count: open.len() as u64,
                            });
                            let open_rows: Vec<String> = open
                                .iter()
                                .map(|rec| {
                                    format!(
                                        "{{\"id\":\"{}\",\"kind\":\"{}\",\"region\":\"{:?}\",\"opened_at_ns\":{}}}",
                                        escape_json(&rec.obligation_id),
                                        rec.kind.code(),
                                        rec.owner_region,
                                        rec.opened_at_ns
                                    )
                                })
                                .collect();
                            let overdue_lab_rows: Vec<String> =
                                if let (Some(sla_hours), Some(as_of_ns)) =
                                    (cmd.ob_lab_sla_hours, cmd.as_of_ns)
                                {
                                    let sla_ns = i64::from(sla_hours).saturating_mul(3_600_000_000_000);
                                    let overdue: Vec<String> = open
                                        .iter()
                                        .filter(|rec| rec.kind == ObligationKind::ObLab)
                                        .filter_map(|rec| {
                                            let deadline = rec.opened_at_ns.saturating_add(sla_ns);
                                            (as_of_ns > deadline).then(|| {
                                                format!(
                                                    "{{\"id\":\"{}\",\"opened_at_ns\":{},\"deadline_ns\":{},\"overdue_ns\":{}}}",
                                                    escape_json(&rec.obligation_id),
                                                    rec.opened_at_ns,
                                                    deadline,
                                                    as_of_ns.saturating_sub(deadline)
                                                )
                                            })
                                        })
                                        .collect();
                                    if !overdue.is_empty() {
                                        findings.push(format!(
                                            "obligations:{}: {} OB-LAB obligation(s) overdue past {}h turnaround SLA",
                                            raw.display(),
                                            overdue.len(),
                                            sla_hours
                                        ));
                                    }
                                    overdue
                                } else {
                                    Vec::new()
                                };
                            let overdue_suffix = if cmd.ob_lab_sla_hours.is_some() {
                                format!(
                                    ",\"overdue_ob_lab_count\":{},\"overdue_ob_labs\":[{}]",
                                    overdue_lab_rows.len(),
                                    overdue_lab_rows.join(",")
                                )
                            } else {
                                String::new()
                            };
                            format!(
                                "{{\"path\":\"{}\",\"kind\":\"rotating_wal\",\"ok\":{quiescent},\"status\":\"{}\",\"quiescent\":{quiescent},\"segments\":{},\"open_count\":{},\"indeterminate_count\":{},\"total_events\":{},\"head_digest\":\"{}\",\"open_obligations\":[{}]{overdue_suffix}}}",
                                escape_json(&raw.to_string_lossy()),
                                if quiescent { "quiescent" } else { "open_obligations" },
                                inspected.segment_count(),
                                open.len(),
                                indeterminate.len(),
                                inspected.total_events(),
                                inspected.head_digest.to_hex(),
                                open_rows.join(",")
                            )
                        }
                        Err(err) => {
                            let full = format!(
                                "obligations:{}: corrupt or unreadable: {err}",
                                raw.display()
                            );
                            findings.push(full.clone());
                            obligation_errors.push(full);
                            format!(
                                "{{\"path\":\"{}\",\"kind\":\"rotating_wal\",\"ok\":false,\"status\":\"corrupt\",\"quiescent\":false,\"error\":\"{}\"}}",
                                escape_json(&raw.to_string_lossy()),
                                escape_json(&err.to_string())
                            )
                        }
                    }
                } else {
                    let inspected = if path.is_dir() {
                        has_segment_chain = true;
                        DurableObligationRegistry::inspect_segmented(&path).map(|inspection| inspection.registry)
                    } else {
                        DurableObligationRegistry::open(&path).map(|durable| {
                            let registry = durable.registry();
                            obligation_summaries.push(ObligationAuditSummary {
                                head_digest: durable.head_digest(),
                                segment_count: 1,
                                event_count: registry.journal().len() as u64,
                                open_count: registry.open_obligations().len() as u64,
                            });
                            registry.clone()
                        })
                    };
                    match inspected {
                        Ok(reg) => {
                            let open = reg.open_obligations();
                            let quiescent = open.is_empty();
                            if !quiescent {
                                findings.push(format!(
                                    "obligations:{}: {} open obligation(s) violate quiescence (PO-BED-5)",
                                    raw.display(),
                                    open.len()
                                ));
                            }
                            let open_rows: Vec<String> = open
                                .iter()
                                .map(|rec| {
                                    format!(
                                        "{{\"id\":\"{}\",\"kind\":\"{}\",\"region\":\"{:?}\",\"opened_at_ns\":{}}}",
                                        escape_json(&rec.obligation_id),
                                        rec.kind.code(),
                                        rec.owner_region,
                                        rec.opened_at_ns
                                    )
                                })
                                .collect();
                            let overdue_lab_rows: Vec<String> =
                                if let (Some(sla_hours), Some(as_of_ns)) =
                                    (cmd.ob_lab_sla_hours, cmd.as_of_ns)
                                {
                                    let sla_ns = i64::from(sla_hours).saturating_mul(3_600_000_000_000);
                                    let overdue: Vec<String> = open
                                        .iter()
                                        .filter(|rec| rec.kind == ObligationKind::ObLab)
                                        .filter_map(|rec| {
                                            let deadline = rec.opened_at_ns.saturating_add(sla_ns);
                                            (as_of_ns > deadline).then(|| {
                                                format!(
                                                    "{{\"id\":\"{}\",\"opened_at_ns\":{},\"deadline_ns\":{},\"overdue_ns\":{}}}",
                                                    escape_json(&rec.obligation_id),
                                                    rec.opened_at_ns,
                                                    deadline,
                                                    as_of_ns.saturating_sub(deadline)
                                                )
                                            })
                                        })
                                        .collect();
                                    if !overdue.is_empty() {
                                        findings.push(format!(
                                            "obligations:{}: {} OB-LAB obligation(s) overdue past {}h turnaround SLA",
                                            raw.display(),
                                            overdue.len(),
                                            sla_hours
                                        ));
                                    }
                                    overdue
                                } else {
                                    Vec::new()
                                };
                            let overdue_suffix = if cmd.ob_lab_sla_hours.is_some() {
                                format!(
                                    ",\"overdue_ob_lab_count\":{},\"overdue_ob_labs\":[{}]",
                                    overdue_lab_rows.len(),
                                    overdue_lab_rows.join(",")
                                )
                            } else {
                                String::new()
                            };
                            format!(
                                "{{\"path\":\"{}\",\"ok\":{quiescent},\"status\":\"{}\",\"quiescent\":{quiescent},\"open_count\":{},\"total_events\":{},\"open_obligations\":[{}]{overdue_suffix}}}",
                                escape_json(&raw.to_string_lossy()),
                                if quiescent { "quiescent" } else { "open_obligations" },
                                open.len(),
                                reg.journal().len(),
                                open_rows.join(",")
                            )
                        }
                        Err(err) => {
                            let full = format!(
                                "obligations:{}: corrupt or unreadable: {err}",
                                raw.display()
                            );
                            findings.push(full.clone());
                            obligation_errors.push(full);
                            format!(
                                "{{\"path\":\"{}\",\"ok\":false,\"status\":\"corrupt\",\"quiescent\":false,\"error\":\"{}\"}}",
                                escape_json(&raw.to_string_lossy()),
                                escape_json(&err.to_string())
                            )
                        }
                    }
                }
            })
            .collect();
        format!("[{}]", rows.join(","))
    };

    let little_json = if cmd.little_queues.is_empty() {
        "\"not_deployed\"".to_string()
    } else {
        let target_rho = ExactQty::new(7, 10).unwrap_or_else(|_| ExactQty::from_integer(1));
        let unity = ExactQty::from_integer(1);
        let rows: Vec<String> = cmd
            .little_queues
            .iter()
            .map(|q| {
                let rho_res = q.arrival_rate_per_s.checked_div(q.service_rate_per_s);
                let Ok(rho) = rho_res else {
                    findings.push(format!("little_queue:{}: utilization overflow", q.name));
                    return format!(
                        "{{\"name\":\"{}\",\"ok\":false,\"status\":\"overflow\"}}",
                        escape_json(&q.name)
                    );
                };
                let (mut ok, mut status) = match (rho.checked_cmp(unity), rho.checked_cmp(target_rho))
                {
                    (Err(_), _) | (_, Err(_)) => {
                        findings.push(format!(
                            "little_queue:{}: exact utilization comparison overflowed (PO-BED-7)",
                            q.name
                        ));
                        (false, "comparison_overflow")
                    }
                    (Ok(Ordering::Greater | Ordering::Equal), _) => {
                        findings.push(format!(
                            "little_queue:{}: unstable utilization rho={:.6} >= 1.0 (PO-BED-7)",
                            q.name,
                            rho.to_f64()
                        ));
                        (false, "unstable")
                    }
                    (_, Ok(Ordering::Greater)) => {
                        findings.push(format!(
                            "little_queue:{}: utilization rho={:.6} exceeds 0.7 target (PO-BED-7)",
                            q.name,
                            rho.to_f64()
                        ));
                        (false, "over_target")
                    }
                    _ if q.arrival_rate_per_s.signum() == 0 && q.mean_occupancy.signum() > 0 => {
                        findings.push(format!(
                            "little_queue:{}: stalled backlog (L={:.6} with lambda=0)",
                            q.name,
                            q.mean_occupancy.to_f64()
                        ));
                        (false, "stalled_backlog")
                    }
                    _ => (true, "healthy"),
                };
                let implied_wait_json = if q.arrival_rate_per_s.signum() > 0 {
                    match q.mean_occupancy.checked_div(q.arrival_rate_per_s) {
                        Ok(wait) => format!("{:.6}", wait.to_f64()),
                        Err(_) => {
                            if ok {
                                ok = false;
                                status = "wait_overflow";
                            }
                            findings.push(format!(
                                "little_queue:{}: implied wait L/lambda overflowed",
                                q.name
                            ));
                            "null".to_string()
                        }
                    }
                } else {
                    "null".to_string()
                };
                format!(
                    "{{\"name\":\"{}\",\"ok\":{ok},\"status\":\"{status}\",\"lambda_per_s\":{:.6},\"mu_per_s\":{:.6},\"rho\":{:.6},\"rho_ceiling\":0.700000,\"mean_occupancy\":{:.6},\"implied_wait_s\":{implied_wait_json}}}",
                    escape_json(&q.name),
                    q.arrival_rate_per_s.to_f64(),
                    q.service_rate_per_s.to_f64(),
                    rho.to_f64(),
                    q.mean_occupancy.to_f64()
                )
            })
            .collect();
        format!("[{}]", rows.join(","))
    };

    let daemon_json = diagnose_daemon(cmd, workspace_root, findings);

    RuntimeDiagnostics {
        has_segment_chain,
        json: format!(
            "{{\"daemon_status\":{daemon_json},\"high_water_marks\":{hwm_json},\"durable_obligations\":{obligations_json},\"little_queue_audit\":{little_json}}}"
        ),
        obligation_summaries,
        obligation_errors,
    }
}

fn send_daemon_ipc(
    helper_bin: &Path,
    socket: &Path,
    request: &str,
) -> Result<(String, Json), String> {
    let argv = [
        std::ffi::OsString::from("--ipc-send"),
        socket.as_os_str().to_os_string(),
    ];
    let piped = fmine_runtime::process::run_program(
        helper_bin,
        &argv,
        request.as_bytes(),
        MAX_DAEMON_IPC_BYTES,
    )
    .map_err(|e| format!("failed to execute '{}': {e}", helper_bin.display()))?;
    if !piped.output.status.success() {
        let stderr = String::from_utf8_lossy(&piped.output.stderr)
            .trim()
            .to_string();
        return Err(if stderr.is_empty() {
            format!("fmined IPC exited with {}", piped.output.status)
        } else {
            stderr
        });
    }
    if let Some(err) = piped.input_error {
        return Err(format!("failed to write IPC request: {err}"));
    }
    let text = std::str::from_utf8(&piped.output.stdout)
        .map_err(|_| "fmined returned non-UTF-8 response".to_string())?;
    let trimmed = text.trim();
    if trimmed.contains('\n') || trimmed.contains('\r') {
        return Err("fmined returned multi-line non-NDJSON response".to_string());
    }
    let parsed =
        parse_json(trimmed.as_bytes()).map_err(|e| format!("fmined returned invalid JSON: {e}"))?;
    if !matches!(parsed, Json::Object(_)) {
        return Err("fmined returned non-object JSON".to_string());
    }
    Ok((trimmed.to_string(), parsed))
}

fn ipc_reply_error(parsed: &Json) -> Option<String> {
    let ok = parsed.get("ok").and_then(Json::as_bool);
    let exit_code = parsed.get("exit_code").and_then(Json::u64);
    if ok == Some(true) && exit_code == Some(0) {
        return None;
    }
    let detail = parsed
        .get("error")
        .and_then(Json::as_str)
        .unwrap_or("unspecified IPC error");
    Some(match exit_code {
        Some(code) => format!("exit {code}: {detail}"),
        None => detail.to_string(),
    })
}

fn probe_daemon_op(
    helper: &Path,
    resolved: &Path,
    sock: &str,
    op: &str,
    findings: &mut Vec<String>,
) -> (String, Option<Json>) {
    match send_daemon_ipc(helper, resolved, &format!("{{\"op\":\"{op}\"}}\n")) {
        Ok((reply, parsed)) => match ipc_reply_error(&parsed) {
            Some(err) => {
                findings.push(format!("daemon:{sock}: {op} returned error ({err})"));
                (reply, None)
            }
            None => (reply, Some(parsed)),
        },
        Err(err) => {
            findings.push(format!("daemon:{sock}: {op} probe failed ({err})"));
            (
                format!("{{\"ok\":false,\"error\":\"{}\"}}", escape_json(&err)),
                None,
            )
        }
    }
}

fn diagnose_daemon(cmd: &Command, workspace_root: &Path, findings: &mut Vec<String>) -> String {
    let Some(raw) = cmd.socket.as_deref() else {
        return "\"not_deployed\"".to_string();
    };
    let resolved = resolve_input_path(raw, workspace_root);
    let helper_bin = resolve_fmined_bin(cmd.fmined_bin.as_deref());
    let sock = raw.display().to_string();
    let sock_escaped = escape_json(&raw.to_string_lossy());
    let (status_json, status_val) =
        match send_daemon_ipc(&helper_bin, &resolved, "{\"op\":\"status\"}\n") {
            Ok(reply) => reply,
            Err(err) => {
                findings.push(format!("daemon:{sock}: unreachable ({err})"));
                return format!(
                    "{{\"reachable\":false,\"socket\":\"{sock_escaped}\",\"error\":\"{}\"}}",
                    escape_json(&err)
                );
            }
        };
    {
        let mut flag = |msg: String| findings.push(format!("daemon:{sock}: {msg}"));
        let status_ok = status_val.get("ok").and_then(Json::as_bool) == Some(true);
        let status_exit = status_val.get("exit_code").and_then(Json::u64);
        let status_obj = status_val.get("status");
        let mode = status_obj
            .and_then(|o| o.get("mode"))
            .and_then(Json::as_str);
        if mode == Some("read_only_degraded") || status_exit == Some(4) {
            flag("degraded read-only mode (exit 4); verify segment chains before restart".into());
        } else if !status_ok || status_exit != Some(0) || mode != Some("running") {
            let reason = status_val
                .get("error")
                .and_then(Json::as_str)
                .or(mode)
                .unwrap_or("unknown");
            flag(format!("daemon not running ({reason})"));
        }
        if let Some(stale) = status_obj
            .and_then(|o| o.get("stale_peers"))
            .and_then(Json::as_array)
            && !stale.is_empty()
        {
            let names: Vec<&str> = stale.iter().filter_map(Json::as_str).collect();
            let summary = if names.is_empty() {
                format!("{} peer(s)", stale.len())
            } else {
                names.join(", ")
            };
            flag(format!("{} stale peer(s): {summary}", stale.len()));
        }
        let open_cnt = match status_obj.and_then(|o| o.get("open_obligations_count")) {
            None | Some(Json::Null) => None,
            Some(v) => v.u64().or_else(|| {
                flag("malformed open_obligations_count (PO-BED-5)".into());
                None
            }),
        };
        let open_len = match status_obj.and_then(|o| o.get("open_obligations")) {
            None | Some(Json::Null) => None,
            Some(v) => v.as_array().map(<[_]>::len).or_else(|| {
                flag("malformed open_obligations (PO-BED-5)".into());
                None
            }),
        };
        let open_n = open_cnt.or_else(|| open_len.map(|n| n as u64)).unwrap_or(0);
        if open_n > 0 {
            flag(format!("{open_n} open durable obligation(s) (PO-BED-5)"));
        }
        if let (Some(c), Some(l)) = (open_cnt, open_len)
            && usize::try_from(c) != Ok(l)
        {
            flag(format!(
                "open_obligations_count ({c}) != open_obligations.len() ({l}) (PO-BED-5)"
            ));
        }
    }
    let (vv_json, _) = probe_daemon_op(&helper_bin, &resolved, &sock, "version_vector", findings);
    let (tel_json, tel_val) =
        probe_daemon_op(&helper_bin, &resolved, &sock, "telemetry_status", findings);
    if let Some(parsed) = tel_val {
        audit_daemon_telemetry(&sock, &parsed, findings);
    }
    format!(
        "{{\"reachable\":true,\"socket\":\"{sock_escaped}\",\"status\":{status_json},\"version_vector\":{vv_json},\"telemetry_status\":{tel_json}}}"
    )
}

fn audit_daemon_telemetry(sock: &str, parsed: &Json, findings: &mut Vec<String>) {
    let mut flag = |msg: String| findings.push(format!("daemon:{sock}: {msg}"));
    let Some(tel) = parsed.get("telemetry") else {
        return flag("telemetry_status missing telemetry object (PO-BED-7)".into());
    };
    match tel.get("enabled").and_then(Json::as_bool) {
        Some(false) => return,
        Some(true) => {}
        None => return flag("telemetry_status missing boolean enabled (PO-BED-7)".into()),
    }
    let get_u = |k| tel.get(k).and_then(Json::u64);
    let (Some(off), Some(adm), Some(drp), Some(rcp), Some(rlen)) = (
        get_u("total_offered"),
        get_u("total_admitted"),
        get_u("total_dropped"),
        get_u("continuity_receipts"),
        get_u("raw_ring_len"),
    ) else {
        return flag("telemetry_status missing required PO-BED-7 counter(s)".into());
    };
    let last_batch = match tel.get("last_batch_offered") {
        None | Some(Json::Null) => None,
        Some(v) => match v.u64() {
            Some(n) => Some(n),
            None => return flag("malformed telemetry last_batch_offered (PO-BED-7)".into()),
        },
    };
    let cap = match tel.get("capacity_samples") {
        None | Some(Json::Null) => None,
        Some(v) => match v.u64().filter(|&n| n > 0) {
            Some(n) => Some(n),
            None => return flag("malformed or zero telemetry capacity_samples (PO-BED-7)".into()),
        },
    };
    if adm.checked_add(drp) != Some(off) || last_batch.is_some_and(|lb| lb > off) {
        flag(format!(
            "PO-BED-7 telemetry conservation failure (admitted={adm}, dropped={drp}, offered={off}, last_batch={last_batch:?})"
        ));
    }
    if let Some(v) = tel.get("raw_ring_capacity")
        && !matches!(v, Json::Null)
        && v.u64().is_none_or(|rcap| rlen > rcap)
    {
        flag(format!(
            "PO-BED-7 raw_ring_len ({rlen}) exceeds or fails raw_ring_capacity"
        ));
    }
    let overloaded = drp > 0 || matches!((last_batch, cap), (Some(lb), Some(c)) if lb > c);
    if overloaded && rcp == 0 {
        flag(format!(
            "PO-BED-7 silent telemetry drop (dropped={drp}, last_batch={last_batch:?}, 0 continuity receipts)"
        ));
    } else if overloaded {
        flag(format!(
            "telemetry backpressure active (dropped={drp}, receipts={rcp}, last_batch={last_batch:?})"
        ));
    }
}

#[cfg(test)]
mod recovery_tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use fmine_runtime::obligations::ObligationKind;
    use fmine_runtime::region::RegionKind;

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    fn words(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_string()).collect()
    }

    #[test]
    fn clearance_parser_requires_authority_and_one_obligation_directory() {
        let command = parse(&words(&[
            "doctor",
            "--segment",
            "authority",
            "--obligations",
            "obligations",
            "--emit-clearance",
            "receipt.clrn",
        ]))
        .unwrap();
        assert_eq!(command.emit_clearance, Some(PathBuf::from("receipt.clrn")));
        assert!(!command.is_default());
        for invalid in [
            vec!["doctor", "--emit-clearance", "receipt.clrn"],
            vec![
                "doctor",
                "--segment",
                "authority",
                "--emit-clearance",
                "receipt.clrn",
            ],
            vec![
                "doctor",
                "--segment",
                "authority",
                "--obligations",
                "a",
                "--obligations",
                "b",
                "--emit-clearance",
                "receipt.clrn",
            ],
            vec![
                "doctor",
                "--segment",
                "authority",
                "--obligations",
                "a",
                "--emit-clearance",
                "receipt.clrn",
                "--emit-clearance",
                "other.clrn",
            ],
        ] {
            assert!(parse(&words(&invalid)).is_err());
        }
    }

    #[test]
    fn directory_diagnostics_replay_chains_without_creating_or_sealing_files() {
        let root = std::env::temp_dir().join(format!(
            "fmine-doctor-chains-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir(&root).unwrap();
        let authority = root.join("authority");
        SegmentChainWriter::create(&authority, "CELL-AUTHORITY", 1024).unwrap();
        let obligations = root.join("obligations");
        let mut journal =
            DurableObligationRegistry::create_segmented(&obligations, "CELL-OBLIGATIONS", 1024)
                .unwrap();
        for index in 0..4 {
            let id = format!("ob/{index}");
            journal
                .open_obligation(
                    &id,
                    ObligationKind::ObSeal,
                    RegionKind::LedgerWriter,
                    index * 2,
                )
                .unwrap();
            journal.resolve(&id, index * 2 + 1, "sealed").unwrap();
        }
        drop(journal);
        let before = SegmentChainWriter::inspect(&obligations).unwrap();
        assert!(before.segments.len() >= 3);
        let command = Command {
            segments: vec![authority],
            obligations: vec![obligations.clone()],
            ..Command::default()
        };
        let mut findings = Vec::new();
        let chains = diagnose_chains(&command, &root, &mut findings);
        let runtime = diagnose_runtime(&command, &root, &chains.authority_heads, &mut findings);
        assert!(findings.is_empty(), "{findings:?}");
        assert!(chains.has_segment_chain && runtime.has_segment_chain);
        assert!(chains.json.contains("\"kind\":\"fmt_seg_1_chain\""));
        assert!(runtime.json.contains("\"quiescent\":true"));
        parse_json(chains.json.as_bytes()).unwrap();
        parse_json(runtime.json.as_bytes()).unwrap();
        assert_eq!(SegmentChainWriter::inspect(&obligations).unwrap(), before);
    }
}
