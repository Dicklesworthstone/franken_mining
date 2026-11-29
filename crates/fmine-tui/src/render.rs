//! Determinism: BitwisePortable
//!
//! Deterministic inline-mode terminal frame renderer for `fmine-tui` (`BD-245`, `INT-FTUI-001`,
//! plan §30.3 & §30.5). Preserves terminal scrollback (NEVER emits alternate-screen escape codes),
//! neutralizes control/ANSI escape bytes in untrusted data, renders colour-blind-safe palettes
//! paired with explicit ASCII status badges, and stamps every frame with the permanent `INV-002`
//! no-claim footer and canonical `TUIF` v1 BLAKE3 `frame_digest`.

use std::fmt::Write as _;

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_evidence::Refusal;

use crate::app::{OpsApp, PaletteMode, RenderMode, TuiPanel};
use crate::snapshot::{RHO_BPS_SCALE, Severity, TUI_NO_CLAIM};

/// Supported viewport bounds preventing degenerate layouts or unbounded memory allocation.
pub const MIN_COLS: u16 = 40;
pub const MAX_COLS: u16 = 320;
pub const MIN_ROWS: u16 = 12;
pub const MAX_ROWS: u16 = 120;

/// Forbidden alternate-screen ANSI sequences (must NEVER appear in inline-mode `fmine-tui` output).
pub const FORBIDDEN_ALT_SCREEN_SEQUENCES: [&str; 6] = [
    "\x1b[?1049h",
    "\x1b[?1049l",
    "\x1b[?47h",
    "\x1b[?47l",
    "\x1b[?1047h",
    "\x1b[?1047l",
];

// Okabe-Ito-derived high-contrast ANSI 256-color codes (blue, orange, vermilion, dim gray, bold).
const ANSI_RESET: &str = "\x1b[0m";
const ANSI_BOLD: &str = "\x1b[1m";
const ANSI_DIM: &str = "\x1b[2m";
const ANSI_OK: &str = "\x1b[38;5;32m"; // Okabe-Ito blue (colour-blind safe vs vermilion/orange)
const ANSI_WARN: &str = "\x1b[38;5;214m"; // Okabe-Ito orange
const ANSI_CRIT: &str = "\x1b[38;5;196m"; // High-contrast vermilion/red
const ANSI_ACTIVE_TAB: &str = "\x1b[1;7m";

/// Rendered inline-mode frame with both plain-text lines and optional inline ANSI representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameBuffer {
    pub width: u16,
    pub height: u16,
    pub plain_lines: Vec<String>,
    pub rendered: String,
    pub frame_digest: Digest32,
}

/// Sanitize untrusted operational strings before printing to a terminal so embedded ANSI escapes
/// or C0/C1 control characters (`ESC`, `CR`, `LF`, `NUL`, `0x7F`, `0x80..=0x9F`) cannot inject
/// terminal control sequences or corrupt inline cursor math.
#[must_use]
pub fn sanitize_terminal_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            // Strip full CSI (`ESC [ ... <final>`) or OSC (`ESC ] ... BEL/ST`) payload cleanly.
            match chars.peek().copied() {
                Some('[') => {
                    let _ = chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    let _ = chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            let _ = chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let code = ch as u32;
        if code < 0x20 || code == 0x7F || (0x80..=0x9F).contains(&code) {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Truncate (in Unicode scalar count) a sanitized line to at most `width` columns.
fn fit_line(raw: &str, width: usize) -> String {
    sanitize_terminal_text(raw).chars().take(width).collect()
}

fn color_for(sev: Severity, use_color: bool) -> &'static str {
    if !use_color {
        return "";
    }
    match sev {
        Severity::Nominal => ANSI_OK,
        Severity::Warning => ANSI_WARN,
        Severity::Critical => ANSI_CRIT,
    }
}

/// Render an ASCII fixed-width gauge for utilization `ρ` (`10_000` bps = `1.00`).
#[must_use]
pub fn render_rho_gauge(rho_bps: u32, bar_width: usize) -> String {
    let clamped = rho_bps.min(RHO_BPS_SCALE);
    let filled = ((u64::from(clamped) * bar_width as u64) / u64::from(RHO_BPS_SCALE)) as usize;
    let filled = filled.min(bar_width);
    let mut bar = String::with_capacity(bar_width + 2);
    bar.push('[');
    for i in 0..bar_width {
        if i < filled {
            bar.push(if rho_bps >= RHO_BPS_SCALE { '!' } else { '#' });
        } else {
            bar.push('-');
        }
    }
    bar.push(']');
    bar
}

/// Render the current [`OpsApp`] state into a deterministic inline [`FrameBuffer`].
///
/// Re-checks `INV-002` and `INV-007` clearance on every render so even mutated structs fail closed.
pub fn render_frame(app: &OpsApp) -> Result<FrameBuffer, Refusal> {
    let snap = app.snapshot();
    snap.verify_invariants()?;
    snap.check_clearance(app.session_clearance())?;

    let width = usize::from(app.cols());
    let height = usize::from(app.rows());
    let use_ansi = app.render_mode() == RenderMode::InlineAnsi;
    let use_color = use_ansi && app.palette() == PaletteMode::ColorBlindSafe;

    let mut plain_lines: Vec<String> = Vec::with_capacity(height);
    let mut styled_lines: Vec<String> = Vec::with_capacity(height);

    // Line 1: Header bar with node, role, mode, synthetic tag, overall status badge, and digest.
    let synth_tag = if snap.synthetic {
        " [SYNTHETIC DEMO]"
    } else {
        ""
    };
    let degraded_tag = match &snap.read_only_degraded_cell {
        Some(cell) => format!(" DEGRADED({cell})"),
        None => String::new(),
    };
    let overall = snap.overall_severity();
    let header_plain = fit_line(
        &format!(
            "fmine-tui {} | node={} role={} mode={}{}{} | dig={}",
            overall.badge(),
            snap.node_id,
            snap.role,
            snap.mode,
            degraded_tag,
            synth_tag,
            &snap.snapshot_digest.to_hex()[..10]
        ),
        width,
    );
    let header_styled = if use_ansi {
        format!(
            "{}{}{}{}",
            ANSI_BOLD,
            color_for(overall, use_color),
            header_plain,
            ANSI_RESET
        )
    } else {
        header_plain.clone()
    };
    plain_lines.push(header_plain);
    styled_lines.push(header_styled);

    // Line 2: Panel navigation tabs (`[1:Overview] ... [6:Refusals]`) + active filter, strictly
    // width-bounded in visible columns so narrow terminals never wrap and break inline cursor math.
    let mut tab_plain = String::new();
    let mut tab_styled = String::new();
    let mut vis_cols = 0usize;
    let push_bounded =
        |plain: &mut String, styled: &mut String, used: &mut usize, text: &str, style: &str| {
            let rem = width.saturating_sub(*used);
            if rem == 0 {
                return;
            }
            let slice: String = text.chars().take(rem).collect();
            let took = slice.chars().count();
            if took == 0 {
                return;
            }
            plain.push_str(&slice);
            if use_ansi && !style.is_empty() {
                let _ = write!(styled, "{style}{slice}{ANSI_RESET}");
            } else {
                styled.push_str(&slice);
            }
            *used += took;
        };
    for (idx, panel) in TuiPanel::ALL.iter().enumerate() {
        if idx > 0 {
            push_bounded(&mut tab_plain, &mut tab_styled, &mut vis_cols, " ", "");
        }
        let label = format!("{}:{}", panel.key_digit(), panel.title());
        if *panel == app.active_panel() {
            let chunk = format!("[{label}]");
            push_bounded(
                &mut tab_plain,
                &mut tab_styled,
                &mut vis_cols,
                &chunk,
                ANSI_ACTIVE_TAB,
            );
        } else {
            push_bounded(
                &mut tab_plain,
                &mut tab_styled,
                &mut vis_cols,
                &label,
                ANSI_DIM,
            );
        }
    }
    if !app.filter().is_empty() {
        let filt = format!(" | filter={}", sanitize_terminal_text(app.filter()));
        push_bounded(&mut tab_plain, &mut tab_styled, &mut vis_cols, &filt, "");
    }
    plain_lines.push(tab_plain);
    styled_lines.push(tab_styled);

    // Line 3: Divider rule.
    let rule = "-".repeat(width);
    plain_lines.push(rule.clone());
    styled_lines.push(rule.clone());

    // Reserve bottom 3 lines for divider, key-help line, and permanent INV-002 no-claim footer.
    let footer_reserved = 3usize;
    let body_budget = height.saturating_sub(3 + footer_reserved);

    let (body_rows, detail_line) = render_panel_body(app, width, body_budget);
    for (line, sev, selected) in body_rows {
        let fitted = fit_line(&line, width);
        plain_lines.push(fitted.clone());
        if use_ansi {
            let prefix = if selected {
                ANSI_ACTIVE_TAB
            } else {
                color_for(sev, use_color)
            };
            if prefix.is_empty() {
                styled_lines.push(fitted);
            } else {
                styled_lines.push(format!("{prefix}{fitted}{ANSI_RESET}"));
            }
        } else {
            styled_lines.push(fitted);
        }
    }

    // Optional detail line if space remains inside body_budget.
    if app.show_detail()
        && let Some(detail) = detail_line
        && plain_lines.len() < height.saturating_sub(footer_reserved)
    {
        let fitted = fit_line(&format!("Detail: {detail}"), width);
        plain_lines.push(fitted.clone());
        styled_lines.push(if use_ansi {
            format!("{ANSI_DIM}{fitted}{ANSI_RESET}")
        } else {
            fitted
        });
    }

    // Pad remaining body rows cleanly to keep inline redraw height strictly constant.
    while plain_lines.len() < height.saturating_sub(footer_reserved) {
        plain_lines.push(String::new());
        styled_lines.push(String::new());
    }

    // Footer lines (always present): divider + navigation help + permanent INV-002 no-claim banner.
    plain_lines.push(rule.clone());
    styled_lines.push(rule);

    let help = fit_line(
        "Keys: 1-6 panel | Tab/h/l next/prev | j/k row | d detail | c palette | q quit (READ-ONLY)",
        width,
    );
    plain_lines.push(help.clone());
    styled_lines.push(if use_ansi {
        format!("{ANSI_DIM}{help}{ANSI_RESET}")
    } else {
        help
    });

    // Always render full INV-002 no-claim markers even on narrow terminals (`MIN_COLS = 40` fits).
    let no_claim_line = if width >= TUI_NO_CLAIM.len() {
        TUI_NO_CLAIM.to_string()
    } else {
        fit_line("READ-ONLY | INV-002 all flags=false", width)
    };
    plain_lines.push(no_claim_line.clone());
    styled_lines.push(if use_ansi {
        format!("{ANSI_BOLD}{no_claim_line}{ANSI_RESET}")
    } else {
        no_claim_line
    });

    let rendered = styled_lines.join("\n");
    let frame_digest = compute_frame_digest(app.cols(), app.rows(), &plain_lines, &rendered);

    Ok(FrameBuffer {
        width: app.cols(),
        height: app.rows(),
        plain_lines,
        rendered,
        frame_digest,
    })
}

/// Emit an inline-mode terminal repaint byte stream preserving scrollback above the console.
///
/// On frame 0 (`prev_line_count == 0`), prints the frame directly into normal scrollback.
/// On subsequent repaints (`prev_line_count > 0`), moves cursor up `prev_line_count` lines in place
/// (`\x1b[{n}A\r\x1b[J`) and redraws WITHOUT ever entering alternate screen (`INT-FTUI-001`).
#[must_use]
pub fn render_inline_update(frame: &FrameBuffer, prev_line_count: usize, use_ansi: bool) -> String {
    let mut out = String::with_capacity(frame.rendered.len() + 32);
    if use_ansi && prev_line_count > 0 {
        let _ = write!(out, "\x1b[{prev_line_count}A\r\x1b[J");
    }
    out.push_str(&frame.rendered);
    out.push('\n');
    out
}

/// Compute the `[start, end)` sliding viewport window keeping `selected` visible within `capacity`.
fn visible_window(total: usize, selected: usize, capacity: usize) -> (usize, usize) {
    if total == 0 || capacity == 0 {
        return (0, 0);
    }
    if total <= capacity {
        return (0, total);
    }
    let sel = selected.min(total - 1);
    let start = if sel < capacity {
        0
    } else {
        (sel + 1 - capacity).min(total - capacity)
    };
    (start, (start + capacity).min(total))
}

fn render_panel_body(
    app: &OpsApp,
    _width: usize,
    budget: usize,
) -> (Vec<(String, Severity, bool)>, Option<String>) {
    let snap = app.snapshot();
    let needle = app.filter().to_ascii_lowercase();
    let matches = |s: &str| needle.is_empty() || s.to_ascii_lowercase().contains(&needle);
    let max_rows = budget.saturating_sub(if app.show_detail() { 1 } else { 0 });
    let mut rows: Vec<(String, Severity, bool)> = Vec::new();
    let mut detail = None;

    match app.active_panel() {
        TuiPanel::Overview => {
            let sync_bad = snap
                .sync_cells
                .iter()
                .filter(|c| c.severity != Severity::Nominal)
                .count();
            let sync_sev = snap
                .sync_cells
                .iter()
                .map(|c| c.severity)
                .max()
                .unwrap_or(Severity::Nominal);
            let max_rho = snap
                .ingest_sites
                .iter()
                .map(|s| s.rho_bps)
                .max()
                .unwrap_or(0);
            let total_dropped: u64 = snap.ingest_sites.iter().map(|s| s.total_dropped).sum();
            let ingest_sev = snap
                .ingest_sites
                .iter()
                .map(|s| s.severity)
                .max()
                .unwrap_or(Severity::Nominal);
            let ob_sev = if snap.obligations.overdue_count > 0 {
                Severity::Critical
            } else if snap.obligations.total_open > 0 {
                Severity::Warning
            } else {
                Severity::Nominal
            };
            let post_refused = snap
                .posting_slots
                .iter()
                .filter(|p| p.state == crate::snapshot::PostingSlotState::Refused)
                .count();
            let post_sev = snap
                .posting_slots
                .iter()
                .map(|p| p.state.severity())
                .max()
                .unwrap_or(Severity::Nominal);
            let ref_sev = if snap.refusals.is_empty() {
                Severity::Nominal
            } else {
                Severity::Critical
            };

            let items = [
                (
                    format!(
                        "{} 1. Sync Lag     | cells={} attention={} stale_peers={} regions={}",
                        sync_sev.badge(),
                        snap.sync_cells.len(),
                        sync_bad,
                        snap.stale_peers.len(),
                        snap.running_regions.len()
                    ),
                    sync_sev,
                    "Press 2 for per-cell lag watermarks, epochs, missing batches, and MMR roots."
                        .to_string(),
                ),
                (
                    format!(
                        "{} 2. Ingest ρ     | sites={} max_rho={}.{:02} {} dropped={}",
                        ingest_sev.badge(),
                        snap.ingest_sites.len(),
                        max_rho / RHO_BPS_SCALE,
                        (max_rho % RHO_BPS_SCALE) / 100,
                        render_rho_gauge(max_rho, 10),
                        total_dropped
                    ),
                    ingest_sev,
                    "Press 3 for per-site utilization ρ, verified ContinuityReceipts, and ring buffer."
                        .to_string(),
                ),
                (
                    format!(
                        "{} 3. Obligations  | open={} overdue={} resolved={} aborted={} oldest={}ms",
                        ob_sev.badge(),
                        snap.obligations.total_open,
                        snap.obligations.overdue_count,
                        snap.obligations.total_resolved,
                        snap.obligations.total_aborted,
                        snap.obligations.oldest_open_age_ms
                    ),
                    ob_sev,
                    "Press 4 for open OB-SYNC-ACK / OB-SEAL / OB-POST / OB-TARP queue details."
                        .to_string(),
                ),
                (
                    format!(
                        "{} 4. Posting Slot | total={} refused={} (read-only mirror; zero write path)",
                        post_sev.badge(),
                        snap.posting_slots.len(),
                        post_refused
                    ),
                    post_sev,
                    "Press 5 for per-period posting slot states and FA EntryRef / OB-POST bindings."
                        .to_string(),
                ),
                (
                    format!(
                        "{} 5. Refusals     | active={} restarts_total={}",
                        ref_sev.badge(),
                        snap.refusals.len(),
                        snap.restarts_total
                    ),
                    ref_sev,
                    "Press 6 for typed FMINE-REF-* refusals with CATALOG exit codes and fix hints."
                        .to_string(),
                ),
            ];
            for (i, (text, sev, det)) in items.into_iter().take(max_rows).enumerate() {
                let sel = i == app.selected_row();
                if sel {
                    detail = Some(det);
                }
                rows.push((text, sev, sel));
            }
        }
        TuiPanel::SyncLag => {
            if max_rows > 0 {
                rows.push((
                    "STATUS  CELL                     EPOCH  LOCAL  REMOTE  LAG    MMR".to_string(),
                    Severity::Nominal,
                    false,
                ));
            }
            let filtered: Vec<_> = snap
                .sync_cells
                .iter()
                .filter(|r| matches(&r.cell_id) || matches(&r.status_label))
                .collect();
            if filtered.is_empty() && rows.len() < max_rows {
                rows.push((
                    "  (no sync cells matching filter)".to_string(),
                    Severity::Nominal,
                    false,
                ));
            }
            let cap = max_rows.saturating_sub(rows.len());
            let (win_start, win_end) = visible_window(filtered.len(), app.selected_row(), cap);
            for (i, cell) in filtered[win_start..win_end]
                .iter()
                .enumerate()
                .map(|(off, c)| (win_start + off, *c))
            {
                let sel = i == app.selected_row();
                if sel {
                    detail = Some(format!(
                        "cell={} holder={} status={} mmr={}",
                        cell.cell_id,
                        if cell.holder_id.is_empty() {
                            "-"
                        } else {
                            &cell.holder_id
                        },
                        cell.status_label,
                        cell.mmr_root_short
                    ));
                }
                let line = format!(
                    "{:<6}  {:<24} {:>5}  {:>5}  {:>6}  {:<12} {}",
                    cell.severity.badge(),
                    cell.cell_id,
                    cell.epoch,
                    cell.local_seq,
                    cell.remote_seq,
                    cell.status_label,
                    cell.mmr_root_short
                );
                rows.push((line, cell.severity, sel));
            }
        }
        TuiPanel::IngestRho => {
            if max_rows > 0 {
                rows.push((
                    "STATUS  SITE              RHO   GAUGE        OFFERED  ADMIT  DROP  RING  RCPTS"
                        .to_string(),
                    Severity::Nominal,
                    false,
                ));
            }
            let filtered: Vec<_> = snap
                .ingest_sites
                .iter()
                .filter(|r| matches(&r.site_id))
                .collect();
            if filtered.is_empty() && rows.len() < max_rows {
                rows.push((
                    "  (no telemetry sites matching filter)".to_string(),
                    Severity::Nominal,
                    false,
                ));
            }
            let cap = max_rows.saturating_sub(rows.len());
            let (win_start, win_end) = visible_window(filtered.len(), app.selected_row(), cap);
            for (i, site) in filtered[win_start..win_end]
                .iter()
                .enumerate()
                .map(|(off, s)| (win_start + off, *s))
            {
                let sel = i == app.selected_row();
                if sel {
                    detail = Some(format!(
                        "site={} rho={} offered={} admitted={} dropped={} reason={}",
                        site.site_id,
                        site.rho_display(),
                        site.total_offered,
                        site.total_admitted,
                        site.total_dropped,
                        site.last_drop_reason.as_deref().unwrap_or("none")
                    ));
                }
                let line = format!(
                    "{:<6}  {:<16} {:>5}  {}  {:>7} {:>6} {:>5} {:>4}/{:<4} {:>3}",
                    site.severity.badge(),
                    site.site_id,
                    site.rho_display(),
                    render_rho_gauge(site.rho_bps, 10),
                    site.total_offered,
                    site.total_admitted,
                    site.total_dropped,
                    site.ring_retained,
                    site.ring_capacity,
                    site.receipt_count
                );
                rows.push((line, site.severity, sel));
            }
        }
        TuiPanel::Obligations => {
            if max_rows > 0 {
                rows.push((
                    "STATUS  OBLIGATION_ID        FAMILY       REGION         AGE_MS  OVERDUE"
                        .to_string(),
                    Severity::Nominal,
                    false,
                ));
            }
            let filtered: Vec<_> = snap
                .obligations
                .open_items
                .iter()
                .filter(|r| {
                    matches(&r.obligation_id) || matches(&r.kind_code) || matches(&r.owner_region)
                })
                .collect();
            if filtered.is_empty() && rows.len() < max_rows {
                rows.push((
                    format!(
                        "  (0 open obligations; resolved={} aborted={})",
                        snap.obligations.total_resolved, snap.obligations.total_aborted
                    ),
                    Severity::Nominal,
                    false,
                ));
            }
            let cap = max_rows.saturating_sub(rows.len());
            let (win_start, win_end) = visible_window(filtered.len(), app.selected_row(), cap);
            for (i, ob) in filtered[win_start..win_end]
                .iter()
                .enumerate()
                .map(|(off, o)| (win_start + off, *o))
            {
                let sel = i == app.selected_row();
                if sel {
                    detail = Some(format!(
                        "id={} family={} region={} state={} age_ms={} overdue={}",
                        ob.obligation_id,
                        ob.kind_code,
                        ob.owner_region,
                        ob.state,
                        ob.age_ms,
                        ob.overdue
                    ));
                }
                let line = format!(
                    "{:<6}  {:<20} {:<12} {:<14} {:>6}  {}",
                    ob.severity.badge(),
                    ob.obligation_id,
                    ob.kind_code,
                    ob.owner_region,
                    ob.age_ms,
                    if ob.overdue { "YES" } else { "no" }
                );
                rows.push((line, ob.severity, sel));
            }
        }
        TuiPanel::PostingSlots => {
            if max_rows > 0 {
                rows.push((
                    "STATUS  PERIOD   SITE           SLOT_ID         STATE       ENTRY_REF / REFUSAL"
                        .to_string(),
                    Severity::Nominal,
                    false,
                ));
            }
            let filtered: Vec<_> = snap
                .posting_slots
                .iter()
                .filter(|r| {
                    matches(&r.slot_id)
                        || matches(&r.site_id)
                        || matches(&r.period)
                        || matches(r.state.as_str())
                })
                .collect();
            if filtered.is_empty() && rows.len() < max_rows {
                rows.push((
                    "  (no posting slots matching filter)".to_string(),
                    Severity::Nominal,
                    false,
                ));
            }
            let cap = max_rows.saturating_sub(rows.len());
            let (win_start, win_end) = visible_window(filtered.len(), app.selected_row(), cap);
            for (i, slot) in filtered[win_start..win_end]
                .iter()
                .enumerate()
                .map(|(off, s)| (win_start + off, *s))
            {
                let sel = i == app.selected_row();
                let ref_or_err = slot
                    .refusal_code
                    .as_deref()
                    .or(slot.entry_ref.as_deref())
                    .unwrap_or("-");
                if sel {
                    detail = Some(format!(
                        "slot={} site={} period={} state={} ob_post={} cert={} ref={}",
                        slot.slot_id,
                        slot.site_id,
                        slot.period,
                        slot.state.as_str(),
                        slot.ob_post_id.as_deref().unwrap_or("-"),
                        slot.certificate_digest_short.as_deref().unwrap_or("-"),
                        ref_or_err
                    ));
                }
                let line = format!(
                    "{:<6}  {:<8} {:<14} {:<15} {:<11} {}",
                    slot.state.severity().badge(),
                    slot.period,
                    slot.site_id,
                    slot.slot_id,
                    slot.state.as_str(),
                    ref_or_err
                );
                rows.push((line, slot.state.severity(), sel));
            }
        }
        TuiPanel::Refusals => {
            if max_rows > 0 {
                rows.push((
                    "STATUS  SEQ  CODE           EXIT  SUBSYSTEM    WHAT".to_string(),
                    Severity::Nominal,
                    false,
                ));
            }
            let filtered: Vec<_> = snap
                .refusals
                .iter()
                .filter(|r| matches(&r.code) || matches(&r.subsystem) || matches(&r.what))
                .collect();
            if filtered.is_empty() && rows.len() < max_rows {
                rows.push((
                    "  (0 active refusals matching filter)".to_string(),
                    Severity::Nominal,
                    false,
                ));
            }
            let cap = max_rows.saturating_sub(rows.len());
            let (win_start, win_end) = visible_window(filtered.len(), app.selected_row(), cap);
            for (i, r) in filtered[win_start..win_end]
                .iter()
                .enumerate()
                .map(|(off, item)| (win_start + off, *item))
            {
                let sel = i == app.selected_row();
                if sel {
                    detail = Some(format!(
                        "{} (exit {}): {} | fix: {}",
                        r.code, r.exit_code, r.what, r.fix
                    ));
                }
                let line = format!(
                    "{:<6}  {:>3}  {:<14} {:>4}  {:<12} {}",
                    Severity::Critical.badge(),
                    r.seq,
                    r.code,
                    r.exit_code,
                    r.subsystem,
                    r.what
                );
                rows.push((line, Severity::Critical, sel));
            }
        }
    }

    (rows, detail)
}

fn compute_frame_digest(
    width: u16,
    height: u16,
    plain_lines: &[String],
    rendered: &str,
) -> Digest32 {
    let mut enc = Encoder::new_frame(*b"TUIF", 1);
    enc.put_u16(width);
    enc.put_u16(height);
    enc.put_u64(plain_lines.len() as u64);
    for l in plain_lines {
        enc.put_str(l);
    }
    enc.put_str(rendered);
    blake3_hash(&enc.finish())
}
