//! `fmine-mcp` binary entry point (`BD-244`, `INT-FMCP-001`, plan §30.3).
//! Determinism: BitwisePortable

use std::collections::BTreeSet;
use std::env;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use fmine_authz::wall::DisclosureCalendar;
use fmine_claim::Confidentiality;
use fmine_mcp::{
    ExposureMode, JsonValue, McpServer, McpServerConfig, SubprocessFmineExecutor,
    load_workspace_mcp_catalog, to_canonical_json, verify_workspace_mcp_parity,
};

fn usage() -> &'static str {
    "Usage: fmine-mcp [--workspace <dir>] [--fmine-bin <path>] [--fmined-bin <path>] [--fmined-socket <path>] [--disclosure-calendar <path>] [--issuer <name>] [--now-ns <i64>] [--block-public-blackout] [--cluster <name>]... [--read-only] [--risk-17-decision <id>] [--require-risk-17] [--list-clusters | --check-parity]"
}

fn default_fmine_bin() -> PathBuf {
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(if cfg!(windows) { "fmine.exe" } else { "fmine" });
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from("fmine")
}

fn run() -> Result<u8, (u8, String)> {
    let mut workspace_root = env::current_dir()
        .map_err(|e| (3u8, format!("failed to resolve current directory: {e}")))?;
    let mut fmine_bin = default_fmine_bin();
    let mut fmined_bin: Option<PathBuf> = None;
    let mut allowed_fmined_socket: Option<PathBuf> = None;
    let mut disclosure_calendar_path: Option<PathBuf> = None;
    let mut disclosure_issuer: Option<String> = None;
    let mut token_now_ns: Option<i64> = None;
    let mut block_public_during_blackout = false;
    let mut exposure_mode = ExposureMode::FullPrepare;
    let mut clusters: BTreeSet<String> = BTreeSet::new();
    let mut risk_17_decision_id: Option<String> = None;
    let mut require_risk_17_decision = false;
    let mut list_clusters = false;
    let mut check_parity = false;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{}", usage());
                return Ok(0);
            }
            "--workspace" => {
                let Some(val) = args.next().filter(|s| !s.trim().is_empty()) else {
                    return Err((
                        2,
                        format!("--workspace requires a non-empty path\n{}", usage()),
                    ));
                };
                workspace_root = PathBuf::from(val);
            }
            "--fmine-bin" => {
                let Some(val) = args.next().filter(|s| !s.trim().is_empty()) else {
                    return Err((
                        2,
                        format!("--fmine-bin requires a non-empty path\n{}", usage()),
                    ));
                };
                fmine_bin = PathBuf::from(val);
            }
            "--fmined-bin" => {
                let Some(val) = args.next().filter(|s| !s.trim().is_empty()) else {
                    return Err((
                        2,
                        format!("--fmined-bin requires a non-empty path\n{}", usage()),
                    ));
                };
                fmined_bin = Some(PathBuf::from(val));
            }
            "--fmined-socket" => {
                let Some(val) = args.next().filter(|s| !s.trim().is_empty()) else {
                    return Err((
                        2,
                        format!("--fmined-socket requires a non-empty path\n{}", usage()),
                    ));
                };
                allowed_fmined_socket = Some(PathBuf::from(val));
            }
            "--disclosure-calendar" => {
                let Some(val) = args.next().filter(|s| !s.trim().is_empty()) else {
                    return Err((
                        2,
                        format!(
                            "--disclosure-calendar requires a non-empty path\n{}",
                            usage()
                        ),
                    ));
                };
                disclosure_calendar_path = Some(PathBuf::from(val));
            }
            "--issuer" => {
                let Some(val) = args.next().filter(|s| !s.trim().is_empty()) else {
                    return Err((
                        2,
                        format!("--issuer requires a non-empty name\n{}", usage()),
                    ));
                };
                disclosure_issuer = Some(val);
            }
            "--now-ns" => {
                let Some(val) = args.next().and_then(|s| s.parse::<i64>().ok()) else {
                    return Err((
                        2,
                        format!("--now-ns requires an i64 timestamp\n{}", usage()),
                    ));
                };
                token_now_ns = Some(val);
            }
            "--block-public-blackout" => {
                block_public_during_blackout = true;
            }
            "--cluster" => {
                let Some(val) = args.next().filter(|s| !s.trim().is_empty()) else {
                    return Err((
                        2,
                        format!("--cluster requires a non-empty name\n{}", usage()),
                    ));
                };
                clusters.insert(val);
            }
            "--read-only" => {
                exposure_mode = ExposureMode::ReadOnlyPilot;
            }
            "--risk-17-decision" => {
                let Some(val) = args.next().filter(|s| !s.trim().is_empty()) else {
                    return Err((
                        2,
                        format!(
                            "--risk-17-decision requires a non-empty decision id\n{}",
                            usage()
                        ),
                    ));
                };
                risk_17_decision_id = Some(val);
            }
            "--require-risk-17" => {
                require_risk_17_decision = true;
            }
            "--list-clusters" => {
                list_clusters = true;
            }
            "--check-parity" => {
                check_parity = true;
            }
            other => {
                return Err((2, format!("unknown argument {other:?}\n{}", usage())));
            }
        }
    }

    if list_clusters && check_parity {
        return Err((
            2,
            format!(
                "--list-clusters and --check-parity are mutually exclusive\n{}",
                usage()
            ),
        ));
    }

    if check_parity {
        let report =
            verify_workspace_mcp_parity(&workspace_root).map_err(|r| (r.exit_code, r.what))?;
        println!("{}", to_canonical_json(&report.to_json()));
        return if report.passed { Ok(0) } else { Ok(3) };
    }

    let catalog = load_workspace_mcp_catalog(&workspace_root).map_err(|r| (r.exit_code, r.what))?;
    if !clusters.is_empty() {
        let _ = catalog
            .visible_tools(exposure_mode, Some(&clusters))
            .map_err(|r| (r.exit_code, r.what))?;
    }
    if list_clusters {
        let effective = if exposure_mode == ExposureMode::ReadOnlyPilot {
            catalog.read_only_view()
        } else {
            catalog
        };
        let items: Vec<JsonValue> = effective
            .clusters
            .iter()
            .filter(|c| clusters.is_empty() || clusters.contains(&c.name))
            .map(|c| {
                JsonValue::object([
                    ("name", JsonValue::Str(c.name.clone())),
                    ("subsystem", JsonValue::Str(c.subsystem.clone())),
                    ("count", JsonValue::Int(c.tool_names.len() as i64)),
                    (
                        "tools",
                        JsonValue::Array(
                            c.tool_names
                                .iter()
                                .map(|t| JsonValue::Str(t.clone()))
                                .collect(),
                        ),
                    ),
                ])
            })
            .collect();
        let doc = JsonValue::object([
            (
                "exposure_mode",
                JsonValue::Str(exposure_mode.as_str().to_string()),
            ),
            (
                "catalog_digest",
                JsonValue::Str(effective.catalog_digest.to_hex()),
            ),
            ("clusters", JsonValue::Array(items)),
        ]);
        println!("{}", to_canonical_json(&doc));
        return Ok(0);
    }

    let disclosure_calendar = match disclosure_calendar_path {
        Some(ref path) => {
            const MAX_CALENDAR_BYTES: u64 = 1_048_576;
            let meta = std::fs::metadata(path).map_err(|e| {
                (
                    5u8,
                    format!(
                        "failed to stat disclosure calendar '{}': {e}",
                        path.display()
                    ),
                )
            })?;
            if !meta.is_file() || meta.len() > MAX_CALENDAR_BYTES {
                return Err((
                    3u8,
                    format!(
                        "disclosure calendar '{}' must be a regular file <= {MAX_CALENDAR_BYTES} bytes",
                        path.display()
                    ),
                ));
            }
            let text = std::fs::read_to_string(path).map_err(|e| {
                (
                    5u8,
                    format!(
                        "failed to read disclosure calendar '{}': {e}",
                        path.display()
                    ),
                )
            })?;
            Some(DisclosureCalendar::parse(&text).map_err(|e| {
                let r = e.to_refusal();
                (r.exit_code, r.what)
            })?)
        }
        None => None,
    };

    let allowed_clusters = if clusters.is_empty() {
        None
    } else {
        Some(clusters)
    };
    let config = McpServerConfig {
        workspace_root,
        exposure_mode,
        allowed_clusters,
        session_clearance: Confidentiality::public(),
        workspace_data_label: Confidentiality::public(),
        risk_17_decision_id,
        require_risk_17_decision,
        allowed_fmined_socket,
        token_now_ns,
        disclosure_calendar,
        disclosure_issuer,
        block_public_during_blackout,
        ..McpServerConfig::public_read_only(PathBuf::new())
    };
    let mut executor = SubprocessFmineExecutor::new(fmine_bin);
    if let Some(bin) = fmined_bin {
        executor = executor.with_fmined_bin(bin);
    }
    let server = McpServer::new(catalog, config, executor).map_err(|r| (r.exit_code, r.what))?;

    let stdin = io::stdin();
    let stdout = io::stdout();
    server
        .serve_stdio(stdin.lock(), stdout.lock())
        .map_err(|r| (r.exit_code, r.what))?;
    Ok(0)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err((code, msg)) => {
            eprintln!("error: {msg}");
            ExitCode::from(code)
        }
    }
}
