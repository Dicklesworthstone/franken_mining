//! Reads of verified source projections, including the typed recovery model's retained Claim DAG.

use fmine_claim::{Claim, ClaimId};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::recovery::render::{fit, projection, quantity, rational};
use fmine_metrics::reserve_replacement::{NO_CLAIM, claims::value_json, reading_json};
use fmine_public::{PublicAssuranceReport, recovery::RecoveryReport, sources::IssuerProfile};
use fmine_report::claim_trace::{Node, trace};
use std::collections::BTreeMap;

use crate::{
    ClaimView, CliCommand, Envelope, NextAction, OutputFormat, claim_actions, escape_json,
    json_string as js,
};
use std::path::{Path, PathBuf};

/// Export the complete checked canonical Claim beside its caller-supplied typed value.
pub(crate) use fmine_claim::inspection::public_json as canonical_claim_json;

/// Keep the typed value beside the exact canonical body; reading never upgrades its evidence.
fn node<T>(claim: &Claim<T>, category: &str, value: String) -> Result<Node, Refusal> {
    Node::from_claim(
        claim,
        category,
        &value,
        fmine_metrics::recovery::MODEL_CAVEAT,
    )
}

fn inventory(report: &RecoveryReport) -> Result<BTreeMap<ClaimId, Node>, Refusal> {
    let mut nodes = BTreeMap::new();
    nodes.insert(
        report.ownership.claim_id,
        node(
            &report.ownership,
            "ownership",
            format!(
                "{{\"unit\":\"percent\",\"point\":{}}}",
                rational(report.ownership.value)
            ),
        )?,
    );
    nodes.insert(
        report.fit.claim_id,
        node(&report.fit, "fit", fit(&report.fit.value))?,
    );
    for row in &report.training {
        for claim in [&row.head, &row.recovery] {
            nodes.insert(
                claim.claim_id,
                node(claim, "training", quantity(&claim.value))?,
            );
        }
    }
    for row in &report.quarters {
        for cell in &row.inputs {
            nodes.insert(
                cell.claim.claim_id,
                node(&cell.claim, "source", cell.to_json())?,
            );
        }
        if let Some(operating) = &row.operating {
            for claim in [
                &operating.head,
                &operating.recovery,
                &operating.processed,
                &operating.produced,
            ] {
                nodes.insert(
                    claim.claim_id,
                    node(claim, "operating", quantity(&claim.value))?,
                );
            }
        }
        if let Ok(models) = &row.outcome {
            for claim in [&models.constant_tails, &models.grade_dependent_tails] {
                nodes.insert(
                    claim.claim_id,
                    node(claim, "projection", projection(&claim.value))?,
                );
            }
        }
    }
    Ok(nodes)
}

const TRACE_BOUNDARY: &str = "Verified workbook cells and agreed PDF transcriptions are source assertions; no upstream measurement history or dependency-invalidation replay is asserted.";

fn recovery(
    report: &PublicAssuranceReport,
    id: &str,
    view: ClaimView,
    selector: &str,
) -> Result<Option<Envelope>, Refusal> {
    let Some(recovery) = &report.recovery else {
        return Ok(None);
    };
    let Ok(id_value) = id.parse::<ClaimId>() else {
        return Ok(None);
    };
    let nodes = inventory(recovery)?;
    let Some(node) = nodes.get(&id_value) else {
        return Ok(None);
    };
    let inspection = match view {
        ClaimView::Show => String::new(),
        ClaimView::Why => format!(",\"why\":{}", node.why),
        ClaimView::Trace => format!(
            ",\"trace\":{}",
            trace(
                id_value,
                &nodes,
                "selected_recovery_claim_dag",
                TRACE_BOUNDARY
            )
        ),
    };
    let payload = format!(
        "{{\"schema\":\"fmine.claim_read.v1\",\"issuer\":{},\"lane\":{},\"read_mode\":\"verified_recovery_projection\",\"recovery_digest\":{},\"source_identity_anchor_id\":{},\"source_identity_state_root\":{},\"recovery_in_identity_certificate\":false,\"descriptive_only\":true,\"rules_version\":{},\"claim\":{}{inspection}}}",
        js(&report.issuer),
        js(report.lane.as_str()),
        js(&recovery.digest().to_hex()),
        js(&report.ledger_anchor.anchor_id().to_string()),
        js(&report.ledger_anchor.state_root.to_hex()),
        js(fmine_public::recovery::RULES_VERSION),
        node.json
    );
    let mut envelope = Envelope::ok(view.verb(), payload, claim_actions(id, view, selector));
    envelope.no_claim = Some(fmine_metrics::recovery::NO_CLAIM);
    Ok(Some(envelope))
}

pub(super) fn reserve_claim(
    report: &mut PublicAssuranceReport,
    profile: &IssuerProfile,
    root: &Path,
    id: &str,
    view: ClaimView,
    selector: &str,
) -> Result<Option<Envelope>, Refusal> {
    let Ok(claim_id) = id.parse::<ClaimId>() else {
        return Ok(None);
    };
    let Some(reserve) = crate::reserve::in_assurance(root, profile, report)? else {
        return Ok(None);
    };
    let Some(series) = reserve.claims.iter().find(|series| {
        series.derived().claim_id == claim_id
            || series
                .inputs()
                .iter()
                .any(|claim| claim.claim_id == claim_id)
    }) else {
        return Ok(None);
    };
    let mut nodes = BTreeMap::new();
    for claim in series.inputs() {
        let node = Node::from_claim(
            claim,
            claim.value.role.as_str(),
            &reading_json(&claim.value.reading),
            NO_CLAIM,
        )?;
        nodes.insert(claim.claim_id, node);
    }
    let derived = series.derived();
    let node = Node::from_claim(
        derived,
        "reserve_replacement",
        &value_json(&derived.value),
        NO_CLAIM,
    )?;
    nodes.insert(derived.claim_id, node);
    let Some(node) = nodes.get(&claim_id) else {
        return Ok(None);
    };
    let inspection = match view {
        ClaimView::Show => String::new(),
        ClaimView::Why => format!(",\"why\":{}", node.why),
        ClaimView::Trace => format!(
            ",\"trace\":{}",
            trace(
                claim_id,
                &nodes,
                "selected_reserve_replacement_claim_dag",
                TRACE_BOUNDARY
            )
        ),
    };
    crate::assure_figures::bind(report, Some(&reserve))?;
    let payload = format!(
        "{{\"schema\":\"fmine.claim_read.v1\",\"issuer\":{},\"lane\":{},\"read_mode\":\"verified_reserve_replacement_projection\",\"reserve_replacement_digest\":{},\"claim\":{}{inspection}}}",
        js(&report.issuer),
        js(report.lane.as_str()),
        js(&reserve.digest),
        node.json,
    );
    Ok(Some(Envelope::report(
        view.verb(),
        report.ledger_anchor.anchor_id().to_string(),
        report.ledger_anchor.state_root.to_hex(),
        payload,
        claim_actions(id, view, selector),
    )))
}

/// The workbook branch retains its established payload and certificate; recovery has a separate digest.
pub(super) fn selected(
    report: &mut PublicAssuranceReport,
    profile: &IssuerProfile,
    root: &Path,
    id: &str,
    view: ClaimView,
    selector: &str,
) -> Envelope {
    let Some(cell) = report
        .public_claims
        .cells
        .values()
        .find(|cell| cell.claim.claim_id.to_string() == id)
    else {
        let resolved = recovery(report, id, view, selector).and_then(|claim| match claim {
            Some(_) => Ok(claim),
            None => reserve_claim(report, profile, root, id, view, selector),
        });
        return match resolved {
            Ok(Some(envelope)) => envelope,
            result => Envelope::refused(
                view.verb(),
                result.err().unwrap_or_else(|| {
                    Refusal::new(
                        RefusalCode::NoClaimInDomain201,
                        format!(
                            "claim '{id}' is absent from the selected {} snapshot",
                            report.issuer
                        ),
                    )
                }),
                vec![NextAction::new(
                    format!("fmine assure public {selector}"),
                    "the verified source snapshot containing these public Claims",
                )],
            ),
        };
    };
    let digest = fmine_public::key::claims_digest(report.public_claims.cells.values()).to_hex();
    let inspection = match view {
        ClaimView::Show => String::new(),
        ClaimView::Why => format!(",\"why\":{}", fmine_public::key::inspect::why_json(cell)),
        ClaimView::Trace => format!(
            ",\"trace\":{}",
            fmine_public::key::inspect::trace_json(cell, profile)
        ),
    };
    let payload = format!(
        "{{\"schema\":\"fmine.claim_read.v1\",\"issuer\":\"{}\",\"lane\":\"{}\",\"read_mode\":\"verified_source_projection\",\"claims_digest\":\"{digest}\",\"claim\":{},\"stale\":{},\"calibration_failed\":{},\"decision_uu_present\":{}{inspection}}}",
        escape_json(&report.issuer),
        report.lane.as_str(),
        cell.to_json(),
        cell.claim.stale,
        cell.claim.calibration_failed,
        !cell.claim.uu_terms.is_empty()
    );
    Envelope::report(
        view.verb(),
        report.ledger_anchor.anchor_id().to_string(),
        report.ledger_anchor.state_root.to_hex(),
        payload,
        claim_actions(id, view, selector),
    )
}

/// Usage line for the pinned historical lineage trace mode (`bd-sa9g`).
pub const HISTORICAL_TRACE_USAGE: &str = "claim trace <node_id> --socket <fmined.sock> --cell <cell_id> --as-of-seq <seq> --anchor-applied <n> --anchor-head <64-hex> [--clearance-token <path> --now-ns <i64>] [--fmined-bin <path>]";

const MAX_IPC_LINE_BYTES: usize = 64 * 1024;
const MAX_CLEARANCE_TOKEN_BYTES: usize = 16 * 1024;

/// Parsed CLI arguments for `fmine claim trace <node_id> --socket ...` (`bd-sa9g`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoricalTraceArgs {
    pub root_id: String,
    pub socket: PathBuf,
    pub cell_id: String,
    pub as_of_seq: u64,
    pub anchor_applied: u64,
    pub anchor_head: String,
    pub clearance_token: Option<PathBuf>,
    pub now_ns: Option<i64>,
    pub fmined_bin: Option<PathBuf>,
}

/// Returns `true` when `args` carry any pinned historical lineage flag.
pub(crate) fn has_historical_flags(args: &[String]) -> bool {
    const FLAGS: [&str; 8] = [
        "--socket",
        "--cell",
        "--as-of-seq",
        "--anchor-applied",
        "--anchor-head",
        "--clearance-token",
        "--now-ns",
        "--fmined-bin",
    ];
    args.iter().any(|a| {
        FLAGS
            .iter()
            .any(|f| a == f || a.starts_with(f) && a.as_bytes().get(f.len()) == Some(&b'='))
    })
}

/// Parses `fmine claim trace <node_id> --socket <path> --cell <id> --as-of-seq <seq> --anchor-applied <n> --anchor-head <hex>`.
pub(crate) fn parse_historical(
    args: &[String],
    default_root: &Path,
) -> Result<(CliCommand, OutputFormat, PathBuf), String> {
    let mut format = OutputFormat::Json;
    let mut workspace = default_root.to_path_buf();
    let mut positional: Vec<String> = Vec::new();
    let mut socket: Option<PathBuf> = None;
    let mut cell_id: Option<String> = None;
    let mut as_of_seq: Option<u64> = None;
    let mut anchor_applied: Option<u64> = None;
    let mut anchor_head: Option<String> = None;
    let mut clearance_token: Option<PathBuf> = None;
    let mut now_ns: Option<i64> = None;
    let mut fmined_bin: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => format = OutputFormat::Json,
            "--format" => {
                i += 1;
                match args.get(i).map(String::as_str) {
                    Some("json") => format = OutputFormat::Json,
                    Some("markdown") => format = OutputFormat::Markdown,
                    Some(other) => {
                        return Err(format!(
                            "unsupported --format '{other}' (expected json|markdown)"
                        ));
                    }
                    None => return Err("missing value for --format".to_string()),
                }
            }
            "--workspace" => {
                i += 1;
                workspace = PathBuf::from(args.get(i).ok_or("missing value for --workspace")?);
            }
            "--socket" => {
                i += 1;
                let v = args.get(i).ok_or("missing value for --socket")?;
                if socket.replace(PathBuf::from(v)).is_some() {
                    return Err("--socket may be supplied only once".to_string());
                }
            }
            "--cell" => {
                i += 1;
                let v = args.get(i).ok_or("missing value for --cell")?;
                if cell_id.replace(v.clone()).is_some() {
                    return Err("--cell may be supplied only once".to_string());
                }
            }
            "--as-of-seq" => {
                i += 1;
                let v = args.get(i).ok_or("missing value for --as-of-seq")?;
                let parsed = v
                    .parse::<u64>()
                    .map_err(|_| format!("--as-of-seq '{v}' must be an unsigned integer"))?;
                if as_of_seq.replace(parsed).is_some() {
                    return Err("--as-of-seq may be supplied only once".to_string());
                }
            }
            "--anchor-applied" => {
                i += 1;
                let v = args.get(i).ok_or("missing value for --anchor-applied")?;
                let parsed = v
                    .parse::<u64>()
                    .map_err(|_| format!("--anchor-applied '{v}' must be an unsigned integer"))?;
                if anchor_applied.replace(parsed).is_some() {
                    return Err("--anchor-applied may be supplied only once".to_string());
                }
            }
            "--anchor-head" => {
                i += 1;
                let v = args.get(i).ok_or("missing value for --anchor-head")?;
                if anchor_head.replace(v.clone()).is_some() {
                    return Err("--anchor-head may be supplied only once".to_string());
                }
            }
            "--clearance-token" => {
                i += 1;
                let v = args.get(i).ok_or("missing value for --clearance-token")?;
                if clearance_token.replace(PathBuf::from(v)).is_some() {
                    return Err("--clearance-token may be supplied only once".to_string());
                }
            }
            "--now-ns" => {
                i += 1;
                let v = args.get(i).ok_or("missing value for --now-ns")?;
                let parsed = v
                    .parse::<i64>()
                    .map_err(|_| format!("--now-ns '{v}' must be a signed 64-bit integer"))?;
                if now_ns.replace(parsed).is_some() {
                    return Err("--now-ns may be supplied only once".to_string());
                }
            }
            "--fmined-bin" => {
                i += 1;
                let v = args.get(i).ok_or("missing value for --fmined-bin")?;
                if fmined_bin.replace(PathBuf::from(v)).is_some() {
                    return Err("--fmined-bin may be supplied only once".to_string());
                }
            }
            flag if flag.starts_with("--") => {
                return Err(format!(
                    "unsupported flag '{flag}' for historical claim trace (usage: fmine {HISTORICAL_TRACE_USAGE})"
                ));
            }
            arg => positional.push(arg.to_string()),
        }
        i += 1;
    }

    if positional.len() != 3 || positional[0] != "claim" || positional[1] != "trace" {
        return Err(format!("expected 'fmine {HISTORICAL_TRACE_USAGE}'"));
    }
    if clearance_token.is_some() != now_ns.is_some() {
        return Err("--clearance-token and --now-ns must be supplied together".to_string());
    }

    let parsed = HistoricalTraceArgs {
        root_id: positional[2].clone(),
        socket: socket.ok_or("historical claim trace requires --socket <path>")?,
        cell_id: cell_id.ok_or("historical claim trace requires --cell <cell_id>")?,
        as_of_seq: as_of_seq.ok_or("historical claim trace requires --as-of-seq <u64>")?,
        anchor_applied: anchor_applied
            .ok_or("historical claim trace requires --anchor-applied <u64>")?,
        anchor_head: anchor_head.ok_or("historical claim trace requires --anchor-head <64-hex>")?,
        clearance_token,
        now_ns,
        fmined_bin,
    };
    Ok((CliCommand::ClaimTraceHistorical(parsed), format, workspace))
}

/// Executes a pinned historical claim lineage trace via `fmined --ipc-send <socket>` through
/// `fmine_runtime::process::run_program` (`bd-sa9g`, `BD-073` capability confinement).
pub(crate) fn run_historical(args: &HistoricalTraceArgs) -> Envelope {
    let verb = "claim trace";
    let actions = || {
        vec![NextAction::new(
            "fmine doctor",
            "verify workspace integrity and authority chain health",
        )]
    };

    let token_field = match (&args.clearance_token, args.now_ns) {
        (Some(path), Some(ts)) => {
            let bytes = match std::fs::read(path) {
                Ok(b) if !b.is_empty() && b.len() <= MAX_CLEARANCE_TOKEN_BYTES => b,
                Ok(b) => {
                    return Envelope::refused(
                        verb,
                        Refusal::new(
                            RefusalCode::OutsidePhysicalDomain109,
                            format!(
                                "clearance token length {} outside 1..={MAX_CLEARANCE_TOKEN_BYTES}",
                                b.len()
                            ),
                        ),
                        actions(),
                    );
                }
                Err(e) => {
                    return Envelope::refused(
                        verb,
                        Refusal::new(
                            RefusalCode::InputMissingOrUnreadable506,
                            format!("failed to read clearance token '{}': {e}", path.display()),
                        ),
                        actions(),
                    );
                }
            };
            let mut hex = String::with_capacity(bytes.len() * 2);
            for b in bytes {
                use std::fmt::Write as _;
                let _ = write!(&mut hex, "{b:02x}");
            }
            format!(",\"clearance_token_hex\":\"{hex}\",\"now_ns\":{ts}")
        }
        (None, None) => String::new(),
        _ => {
            return Envelope::usage_error(
                verb,
                "--clearance-token and --now-ns must be supplied together",
            );
        }
    };

    let request = format!(
        "{{\"op\":\"claim_trace_historical\",\"cell_id\":{},\"root_id\":{},\"as_of_seq\":{},\"anchor_applied\":{},\"anchor_head\":{}{token_field}}}\n",
        js(&args.cell_id),
        js(&args.root_id),
        args.as_of_seq,
        args.anchor_applied,
        js(&args.anchor_head),
    );
    if request.len() > MAX_IPC_LINE_BYTES {
        return Envelope::refused(
            verb,
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "historical claim trace request exceeds IPC line budget",
            ),
            actions(),
        );
    }

    let helper_bin = resolve_fmined_bin(args.fmined_bin.as_deref());
    let argv = [
        std::ffi::OsString::from("--ipc-send"),
        args.socket.as_os_str().to_os_string(),
    ];
    let piped = match fmine_runtime::process::run_program(
        &helper_bin,
        &argv,
        request.as_bytes(),
        MAX_IPC_LINE_BYTES,
    ) {
        Ok(p) => p,
        Err(e) => {
            return Envelope::refused(
                verb,
                Refusal::new(
                    RefusalCode::SiblingUnavailable503,
                    format!(
                        "failed to execute fmined IPC helper '{}': {e}",
                        helper_bin.display()
                    ),
                ),
                actions(),
            );
        }
    };
    if !piped.output.status.success() {
        let stderr = String::from_utf8_lossy(&piped.output.stderr)
            .trim()
            .to_string();
        let detail = if stderr.is_empty() {
            format!("fmined IPC helper exited with {}", piped.output.status)
        } else {
            stderr
        };
        return Envelope::refused(
            verb,
            Refusal::new(RefusalCode::InputMissingOrUnreadable506, detail),
            actions(),
        );
    }
    if let Some(err) = piped.input_error {
        return Envelope::refused(
            verb,
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("failed to write request to fmined IPC helper: {err}"),
            ),
            actions(),
        );
    }
    let Ok(line) = std::str::from_utf8(&piped.output.stdout) else {
        return Envelope::refused(
            verb,
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                "fmined returned non-UTF-8 response",
            ),
            actions(),
        );
    };
    let trimmed = line.trim();
    if let Some(payload) = extract_ipc_payload(trimmed) {
        return Envelope::ok(verb, payload.to_string(), actions());
    }
    let code_str = extract_flat_string(trimmed, "code");
    let detail = extract_flat_string(trimmed, "error")
        .unwrap_or_else(|| "fmined refused historical claim trace".to_string());
    let code = code_str
        .as_deref()
        .and_then(|c| RefusalCode::ALL.iter().copied().find(|rc| rc.as_str() == c))
        .unwrap_or(RefusalCode::InputMissingOrUnreadable506);
    let summary_prefix = format!("{}: ", code.spec().summary);
    let clean_detail = detail
        .strip_prefix(&summary_prefix)
        .unwrap_or(&detail)
        .to_string();
    Envelope::refused(verb, Refusal::new(code, clean_detail), actions())
}

pub(crate) fn resolve_fmined_bin(explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit {
        return path.to_path_buf();
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("fmined");
        if sibling.is_file() {
            return sibling;
        }
        if dir.file_name().and_then(|n| n.to_str()) == Some("deps")
            && let Some(parent) = dir.parent()
        {
            let up = parent.join("fmined");
            if up.is_file() {
                return up;
            }
        }
        // Cargo build-dir test layout: `<profile>/build/<pkg>/<hash>/out/<test_bin>`.
        if dir.file_name().and_then(|n| n.to_str()) == Some("out")
            && let Some(build_dir) = dir.ancestors().nth(3)
            && build_dir.file_name().and_then(|n| n.to_str()) == Some("build")
            && let Some(profile_dir) = build_dir.parent()
        {
            let up = profile_dir.join("fmined");
            if up.is_file() {
                return up;
            }
        }
    }
    PathBuf::from("fmined")
}

fn extract_ipc_payload(resp: &str) -> Option<&str> {
    let prefix = "{\"ok\":true,\"exit_code\":0,\"payload\":";
    let rest = resp.strip_prefix(prefix)?;
    let payload = rest.strip_suffix('}')?;
    (payload.starts_with('{') && payload.ends_with('}')).then_some(payload)
}

fn extract_flat_string(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let mut offset = 0usize;
    let start = loop {
        let rel = json[offset..].find(&needle)?;
        let pos = offset + rel;
        let prev = json[..pos].trim_end().as_bytes().last().copied();
        if matches!(prev, Some(b'{' | b',')) {
            break pos + needle.len();
        }
        offset = pos + 1;
    };
    let mut out = String::new();
    let mut chars = json[start..].chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

include!("../../xtask/testdata/cli_claim_inspection_unit_tests.rs");
