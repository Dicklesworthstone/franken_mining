//! Determinism: BitwisePortable
//!
//! `fmine-tui` inline-mode operations console binary (`BD-245`, `INT-FTUI-001`, plan §30.3).

use std::env;
use std::fs::File;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use fmine_claim::Confidentiality;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_runtime::{HostWallClock, WallClock};
#[cfg(unix)]
use fmine_tui::poll_fmined_socket;
use fmine_tui::{
    OpsApp, RefusalRow, RenderMode, TuiAction, TuiPanel, UpdateOutcome, demo_synthetic_snapshot,
    parse_fmined_status_json, parse_key_bytes, render_frame, render_inline_update,
    verify_workspace_int_ftui_001,
};

const MAX_STATUS_FILE_BYTES: usize = 256 * 1024;

fn read_bounded_status_file(path: &Path) -> Result<String, (u8, String)> {
    let file =
        File::open(path).map_err(|e| (5u8, format!("failed to open {}: {e}", path.display())))?;
    let mut buf = Vec::new();
    file.take(MAX_STATUS_FILE_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| (5u8, format!("failed to read {}: {e}", path.display())))?;
    if buf.len() > MAX_STATUS_FILE_BYTES {
        return Err((
            3u8,
            format!(
                "{} exceeds maximum status file size ({MAX_STATUS_FILE_BYTES} bytes)",
                path.display()
            ),
        ));
    }
    String::from_utf8(buf).map_err(|_| (3u8, format!("{} is not valid UTF-8", path.display())))
}

fn usage() -> &'static str {
    "Usage: fmine-tui [--workspace <dir>] [--socket <fmined.sock> | --status-file <json> | --demo] [--panel <overview|sync|ingest|obligations|posting|refusals>] [--width <40..=320>] [--height <12..=120>] [--plain] [--once] [--check-gate]"
}

fn current_now_ns() -> i64 {
    HostWallClock.now_ns().unwrap_or(0)
}

fn run() -> Result<u8, (u8, String)> {
    let mut workspace_root = env::current_dir()
        .map_err(|e| (3u8, format!("failed to resolve current directory: {e}")))?;
    let mut socket_path: Option<PathBuf> = None;
    let mut status_file: Option<PathBuf> = None;
    let mut demo = false;
    let mut panel = TuiPanel::Overview;
    let mut width: u16 = 120;
    let mut height: u16 = 24;
    let mut render_mode = RenderMode::InlineAnsi;
    let mut once = false;
    let mut check_gate = false;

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
            "--socket" => {
                let Some(val) = args.next().filter(|s| !s.trim().is_empty()) else {
                    return Err((
                        2,
                        format!("--socket requires a non-empty path\n{}", usage()),
                    ));
                };
                socket_path = Some(PathBuf::from(val));
            }
            "--status-file" => {
                let Some(val) = args.next().filter(|s| !s.trim().is_empty()) else {
                    return Err((
                        2,
                        format!("--status-file requires a non-empty path\n{}", usage()),
                    ));
                };
                status_file = Some(PathBuf::from(val));
            }
            "--demo" => demo = true,
            "--panel" => {
                let Some(val) = args.next() else {
                    return Err((2, format!("--panel requires a panel name\n{}", usage())));
                };
                let Some(parsed) = TuiPanel::from_cli_name(&val) else {
                    return Err((
                        2,
                        format!(
                            "unknown --panel {val:?} (expected overview|sync|ingest|obligations|posting|refusals)"
                        ),
                    ));
                };
                panel = parsed;
            }
            "--width" => {
                let Some(val) = args.next() else {
                    return Err((2, format!("--width requires an integer\n{}", usage())));
                };
                width = val
                    .parse::<u16>()
                    .map_err(|_| (2, format!("invalid --width {val:?}")))?;
            }
            "--height" => {
                let Some(val) = args.next() else {
                    return Err((2, format!("--height requires an integer\n{}", usage())));
                };
                height = val
                    .parse::<u16>()
                    .map_err(|_| (2, format!("invalid --height {val:?}")))?;
            }
            "--plain" => render_mode = RenderMode::PlainText,
            "--once" => once = true,
            "--check-gate" => check_gate = true,
            other => {
                return Err((2, format!("unknown argument {other:?}\n{}", usage())));
            }
        }
    }

    if check_gate {
        let report =
            verify_workspace_int_ftui_001(&workspace_root).map_err(|r| (r.exit_code, r.what))?;
        println!("{}", report.to_json_string());
        return if report.passed { Ok(0) } else { Ok(3) };
    }

    let source_count =
        usize::from(socket_path.is_some()) + usize::from(status_file.is_some()) + usize::from(demo);
    if source_count > 1 {
        return Err((
            2,
            format!(
                "--socket, --status-file, and --demo are mutually exclusive\n{}",
                usage()
            ),
        ));
    }

    let now_ns = current_now_ns();
    let snapshot = if let Some(ref sock) = socket_path {
        #[cfg(unix)]
        {
            poll_fmined_socket(sock, now_ns).map_err(|r| (r.exit_code, r.what))?
        }
        #[cfg(not(unix))]
        {
            let _ = sock;
            return Err((
                3,
                "Unix socket polling is only supported on Unix hosts".to_string(),
            ));
        }
    } else if let Some(ref file) = status_file {
        let text = read_bounded_status_file(file)?;
        parse_fmined_status_json(&text, now_ns).map_err(|r| (r.exit_code, r.what))?
    } else if demo {
        demo_synthetic_snapshot(now_ns).map_err(|r| (r.exit_code, r.what))?
    } else {
        return Err((
            2,
            format!(
                "specify a live data source (--socket <fmined.sock>, --status-file <json>, or --demo)\n{}",
                usage()
            ),
        ));
    };

    let mut app = OpsApp::new(
        snapshot,
        Confidentiality::public(),
        width,
        height,
        render_mode,
    )
    .map_err(|r| (r.exit_code, r.what))?;
    app.update(TuiAction::SelectPanel(panel))
        .map_err(|r| (r.exit_code, r.what))?;

    let mut stdout = io::stdout().lock();
    let use_ansi = render_mode == RenderMode::InlineAnsi;
    let first = render_frame(&app).map_err(|r| (r.exit_code, r.what))?;
    let mut prev_lines = first.plain_lines.len();
    let first_stream = render_inline_update(&first, 0, use_ansi);
    stdout
        .write_all(first_stream.as_bytes())
        .and_then(|()| stdout.flush())
        .map_err(|e| (5u8, format!("stdout write failed: {e}")))?;
    app.record_frame_emitted();

    if once {
        return Ok(0);
    }

    // Deterministic bounded inline command loop over stdin (keys 1-6, j, k, h, l, d, c, x, r, q).
    const MAX_CMD_BYTES: usize = 1024;
    let mut refresh_refusal_seq = app
        .snapshot()
        .refusals
        .iter()
        .map(|r| r.seq)
        .max()
        .unwrap_or(0);
    let stdin = io::stdin();
    let mut buf = Vec::new();
    let mut reader = stdin.lock();
    loop {
        buf.clear();
        let mut oversized = false;
        let mut saw_any = false;
        loop {
            let avail = reader
                .fill_buf()
                .map_err(|e| (5u8, format!("stdin read failed: {e}")))?;
            if avail.is_empty() {
                break;
            }
            saw_any = true;
            let (chunk, consumed, done) = match avail.iter().position(|&b| b == b'\n') {
                Some(pos) => (&avail[..pos], pos + 1, true),
                None => (avail, avail.len(), false),
            };
            if !oversized {
                if buf.len().saturating_add(chunk.len()) > MAX_CMD_BYTES {
                    oversized = true;
                    buf.clear();
                } else {
                    buf.extend_from_slice(chunk);
                }
            }
            reader.consume(consumed);
            if done {
                break;
            }
        }
        if !saw_any {
            return Ok(0);
        }
        if oversized {
            continue;
        }
        let Ok(line) = std::str::from_utf8(&buf) else {
            continue;
        };
        let raw_cmd = line.trim_end_matches(['\r', '\n']);
        if raw_cmd.is_empty() {
            continue;
        }
        let cmd = if raw_cmd == "\t" || raw_cmd == " " {
            raw_cmd
        } else {
            let trimmed = raw_cmd.trim();
            if trimmed.is_empty() {
                continue;
            }
            trimmed
        };
        let action = if let Some(q) = cmd.strip_prefix('/') {
            Some(TuiAction::SetFilter(q.to_string()))
        } else if cmd == "r" {
            let now = current_now_ns();
            let mut record_refusal = |refusal: Refusal| {
                let floor = app
                    .snapshot()
                    .refusals
                    .iter()
                    .map(|r| r.seq)
                    .max()
                    .unwrap_or(0);
                refresh_refusal_seq = refresh_refusal_seq.max(floor).saturating_add(1);
                Some(TuiAction::RecordRefreshRefusal(RefusalRow::from_refusal(
                    refresh_refusal_seq,
                    now,
                    "Adit",
                    &refusal,
                )))
            };
            if let Some(ref sock) = socket_path {
                #[cfg(unix)]
                {
                    match poll_fmined_socket(sock, now) {
                        Ok(refreshed) => Some(TuiAction::RefreshSnapshot(Box::new(refreshed))),
                        Err(refusal) => record_refusal(refusal),
                    }
                }
                #[cfg(not(unix))]
                {
                    let _ = &mut record_refusal;
                    None
                }
            } else if let Some(ref file) = status_file {
                let res = match read_bounded_status_file(file) {
                    Ok(text) => parse_fmined_status_json(&text, now),
                    Err((exit_code, msg)) => {
                        let code = if exit_code == 5 {
                            RefusalCode::InputMissingOrUnreadable506
                        } else {
                            RefusalCode::OutsidePhysicalDomain109
                        };
                        Err(Refusal::new(code, msg))
                    }
                };
                match res {
                    Ok(refreshed) => Some(TuiAction::RefreshSnapshot(Box::new(refreshed))),
                    Err(refusal) => record_refusal(refusal),
                }
            } else {
                None
            }
        } else {
            parse_key_bytes(cmd.as_bytes())
        };

        let Some(act) = action else {
            continue;
        };
        let outcome = match app.update(act) {
            Ok(out) => out,
            Err(_) => continue,
        };
        match outcome {
            UpdateOutcome::Quit => return Ok(0),
            UpdateOutcome::Redraw => {
                let frame = render_frame(&app).map_err(|r| (r.exit_code, r.what))?;
                let stream = render_inline_update(&frame, prev_lines, use_ansi);
                prev_lines = frame.plain_lines.len();
                stdout
                    .write_all(stream.as_bytes())
                    .and_then(|()| stdout.flush())
                    .map_err(|e| (5u8, format!("stdout write failed: {e}")))?;
                app.record_frame_emitted();
            }
        }
    }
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
