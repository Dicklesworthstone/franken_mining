//! Determinism: BitwisePortable
//!
//! `INT-FTUI-001` admission and parity gate for `fmine-tui` (`BD-245`, plan §30.3, §34):
//! verifies inline-mode purity (zero alternate-screen escapes), zero authority write paths /
//! zero unregistered or mutating CLI verbs, permanent `INV-002` all-false footer, `CATALOG`
//! refusal parity, `INV-007` wall clearance enforcement, terminal escape neutralization, and
//! bitwise render determinism (`INV-010`).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_evidence::{Refusal, RefusalCode};

use crate::app::{OpsApp, RenderMode, TuiAction, TuiPanel};
use crate::daemon::demo_synthetic_snapshot;
use crate::render::{
    FORBIDDEN_ALT_SCREEN_SEQUENCES, render_frame, render_inline_update, sanitize_terminal_text,
};
use crate::snapshot::{OpsSnapshot, TUI_NO_CLAIM};

/// Relative path to `registries/verbs.toml` inside a FrankenMining workspace.
pub const VERBS_REGISTRY_REL_PATH: &str = "registries/verbs.toml";

/// Honest gate identifier emitted while `fmine-tui` runs on the pure-`std` inline renderer
/// without `frankentui` linked in `Cargo.lock` (`NB-19.2`, `bd-c36z.2`, Plan §34.2 `R7-C017`).
pub const GATE_ID_STD_FALLBACK: &str = "INT-FTUI-001-STD-FALLBACK";

/// Explicit backend mode label reported by `fmine-tui --check-gate`.
pub const RENDER_BACKEND_MODE: &str = "std_inline_fallback";

/// Compile-time truth flag: `frankentui` (`FD-FTUI-00`) is not linked in `Cargo.lock`.
pub const FRANKENTUI_LINKED: bool = false;

/// Read-only CLI verbs referenced by `fmine-tui` operator hints (`INT-FTUI-001`: every verb MUST
/// exist in `registries/verbs.toml` with `mutates_authority = false`).
pub const REFERENCED_READ_VERBS: [&str; 4] =
    ["doctor", "repair plan", "robot-docs", "robot schema"];

/// Single structured `INT-FTUI-001` gate violation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateViolation {
    pub rule: String,
    pub subject: String,
    pub detail: String,
}

/// Complete `INT-FTUI-001` gate verification report with canonical `TUIG` v1 BLAKE3 digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuiGateReport {
    pub registry_sha256: [u8; 32],
    pub panels_checked: usize,
    pub referenced_verbs_checked: usize,
    pub violations: Vec<GateViolation>,
    pub passed: bool,
    pub gate_digest: Digest32,
}

impl TuiGateReport {
    /// Fail closed with `FMINE-REF-207` whenever any `INT-FTUI-001` violation is present.
    pub fn require_passed(&self) -> Result<(), Refusal> {
        if self.passed && self.violations.is_empty() {
            return Ok(());
        }
        let summary = self
            .violations
            .iter()
            .take(5)
            .map(|v| format!("[{}] {}: {}", v.rule, v.subject, v.detail))
            .collect::<Vec<_>>()
            .join("; ");
        Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!(
                "{GATE_ID_STD_FALLBACK} gate failed with {} violation(s): {summary}",
                self.violations.len()
            ),
        ))
    }

    /// Canonical one-line JSON summary for CI and `fmine-tui --check-gate`.
    ///
    /// Emits `INT-FTUI-001-STD-FALLBACK` with `frankentui_linked: false` so an unlinked fallback
    /// build never claims upstream `INT-FTUI-001` admission (`NB-19.2`, Plan §34.2).
    #[must_use]
    pub fn to_json_string(&self) -> String {
        let viols: Vec<String> = self
            .violations
            .iter()
            .map(|v| {
                format!(
                    "{{\"rule\":\"{}\",\"subject\":\"{}\",\"detail\":\"{}\"}}",
                    escape_json(&v.rule),
                    escape_json(&v.subject),
                    escape_json(&v.detail),
                )
            })
            .collect();
        format!(
            "{{\"gate\":\"{GATE_ID_STD_FALLBACK}\",\"frankentui_linked\":{FRANKENTUI_LINKED},\"mode\":\"{RENDER_BACKEND_MODE}\",\"passed\":{},\"panels_checked\":{},\"referenced_verbs_checked\":{},\"gate_digest\":\"{}\",\"violations\":[{}]}}",
            self.passed,
            self.panels_checked,
            self.referenced_verbs_checked,
            self.gate_digest.to_hex(),
            viols.join(","),
        )
    }
}

fn push_v(
    out: &mut Vec<GateViolation>,
    rule: &str,
    subject: impl Into<String>,
    detail: impl Into<String>,
) {
    out.push(GateViolation {
        rule: rule.to_string(),
        subject: subject.into(),
        detail: detail.into(),
    });
}

/// Run the full `INT-FTUI-001` gate against a candidate [`OpsSnapshot`], `registries/verbs.toml`
/// bytes, and the list of CLI verbs referenced by `fmine-tui`.
#[must_use]
pub fn verify_int_ftui_001(
    registry_bytes: &[u8],
    referenced_verbs: &[&str],
    snapshot: &OpsSnapshot,
) -> TuiGateReport {
    let registry_sha256 = sha256(registry_bytes).0;
    let mut violations = Vec::new();

    // 1. Parse registries/verbs.toml and verify every referenced verb exists and is read-only.
    let reg_map = match parse_verbs_mutates_map(registry_bytes) {
        Ok(m) => m,
        Err(e) => {
            push_v(&mut violations, "INT-FTUI-001", "verbs.toml", e);
            BTreeMap::new()
        }
    };
    for &verb in referenced_verbs {
        match reg_map.get(verb) {
            None => push_v(
                &mut violations,
                "INT-FTUI-001",
                verb,
                "TUI references a verb absent from registries/verbs.toml",
            ),
            Some(&true) => push_v(
                &mut violations,
                "INT-FTUI-001",
                verb,
                "TUI references a mutates_authority=true verb; ops console must add no write path (§30.3)",
            ),
            Some(&false) => {}
        }
    }

    // 2. Verify snapshot invariants (INV-002 flags all false, CATALOG refusal parity, posting slots).
    if let Err(r) = snapshot.verify_invariants() {
        push_v(&mut violations, "INV-002", "snapshot", r.what);
    }

    // 3. Render every panel in InlineAnsi mode, verifying:
    //    - zero alternate-screen escapes (inline mode purity),
    //    - permanent INV-002 no-claim footer present,
    //    - bitwise determinism across repeated renders (INV-010).
    let mut panels_checked = 0usize;
    match OpsApp::new(
        snapshot.clone(),
        Confidentiality::public(),
        180,
        24,
        RenderMode::InlineAnsi,
    ) {
        Err(r) => push_v(&mut violations, "INT-FTUI-001", "app_init", r.what),
        Ok(mut app) => {
            let mut prev_lines = 0usize;
            for panel in TuiPanel::ALL {
                panels_checked += 1;
                if let Err(r) = app.update(TuiAction::SelectPanel(panel)) {
                    push_v(&mut violations, "INT-FTUI-001", panel.title(), r.what);
                    continue;
                }
                match (render_frame(&app), render_frame(&app)) {
                    (Ok(f1), Ok(f2)) => {
                        if f1.frame_digest != f2.frame_digest || f1.rendered != f2.rendered {
                            push_v(
                                &mut violations,
                                "INV-010",
                                panel.title(),
                                "non-deterministic TUI frame render",
                            );
                        }
                        let stream = render_inline_update(&f1, prev_lines, true);
                        prev_lines = f1.plain_lines.len();
                        for seq in FORBIDDEN_ALT_SCREEN_SEQUENCES {
                            if stream.contains(seq) {
                                push_v(
                                    &mut violations,
                                    "INT-FTUI-001",
                                    panel.title(),
                                    format!(
                                        "inline mode emitted forbidden alternate-screen sequence {seq:?}"
                                    ),
                                );
                            }
                        }
                        let has_footer = f1.plain_lines.iter().any(|l| l.contains(TUI_NO_CLAIM));
                        if !has_footer {
                            push_v(
                                &mut violations,
                                "INV-002",
                                panel.title(),
                                "rendered frame missing permanent INV-002 no-claim footer",
                            );
                        }
                    }
                    (Err(r), _) | (_, Err(r)) => {
                        push_v(&mut violations, "INT-FTUI-001", panel.title(), r.what);
                    }
                }
            }
        }
    }

    // 4. Verify terminal escape injection neutralization.
    let hostile = "cell\x1b[?1049h\x1b[31m-evil\x1b]0;pwn\x07\r\n";
    let clean = sanitize_terminal_text(hostile);
    if clean.contains('\x1b')
        || clean.contains('\r')
        || clean.contains('\n')
        || clean.contains('\x07')
    {
        push_v(
            &mut violations,
            "INT-FTUI-001",
            "sanitize_terminal_text",
            format!("hostile escape survived sanitization: {clean:?}"),
        );
    }

    // 5. Verify INV-007 wall clearance blocks public session on MNPI-walled snapshot.
    if let Ok(labels) = LabelRegistry::new(["NGM"], ["W-GATE"])
        && let Ok(wall) = labels.wall("W-GATE")
    {
        let mut walled = snapshot.clone();
        walled.confidentiality = Confidentiality::mnpi(wall);
        match OpsApp::new(
            walled,
            Confidentiality::public(),
            100,
            24,
            RenderMode::PlainText,
        ) {
            Ok(_) => push_v(
                &mut violations,
                "INV-007",
                "wall_clearance",
                "public session admitted MNPI-walled ops snapshot",
            ),
            Err(r) if r.code != RefusalCode::MnpiWall301.as_str() => push_v(
                &mut violations,
                "INV-007",
                "wall_clearance",
                format!("expected FMINE-REF-301, got {}", r.code),
            ),
            Err(_) => {}
        }
    }

    let passed = violations.is_empty();
    let mut enc = Encoder::new_frame(*b"TUIG", 1);
    enc.put_fixed(&registry_sha256);
    enc.put_fixed(&snapshot.snapshot_digest.0);
    enc.put_u64(panels_checked as u64);
    enc.put_u64(referenced_verbs.len() as u64);
    enc.put_u8(u8::from(passed));
    enc.put_u64(violations.len() as u64);
    for v in &violations {
        enc.put_str(&v.rule);
        enc.put_str(&v.subject);
        enc.put_str(&v.detail);
    }
    let gate_digest = blake3_hash(&enc.finish());

    TuiGateReport {
        registry_sha256,
        panels_checked,
        referenced_verbs_checked: referenced_verbs.len(),
        violations,
        passed,
        gate_digest,
    }
}

/// Run the live `INT-FTUI-001` gate against `<workspace_root>/registries/verbs.toml` and the
/// canonical synthetic demo snapshot.
pub fn verify_workspace_int_ftui_001(workspace_root: &Path) -> Result<TuiGateReport, Refusal> {
    let path = workspace_root.join(VERBS_REGISTRY_REL_PATH);
    let bytes = fs::read(&path).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("failed to read {}: {e}", path.display()),
        )
    })?;
    let snap = demo_synthetic_snapshot(1_780_000_000_000_000_000)?;
    Ok(verify_int_ftui_001(&bytes, &REFERENCED_READ_VERBS, &snap))
}

fn parse_verbs_mutates_map(bytes: &[u8]) -> Result<BTreeMap<String, bool>, String> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| "verbs.toml is not valid UTF-8".to_string())?;
    let mut saw_schema_version = false;
    let mut in_verb = false;
    let mut map = BTreeMap::new();
    let mut cur_path: Option<String> = None;
    let mut cur_mut: Option<bool> = None;
    let flush = |in_verb: bool,
                 path: &mut Option<String>,
                 mutates: &mut Option<bool>,
                 map: &mut BTreeMap<String, bool>|
     -> Result<(), String> {
        if !in_verb {
            return Ok(());
        }
        let p = path
            .take()
            .ok_or_else(|| "[[verb]] entry missing path".to_string())?;
        let m = mutates
            .take()
            .ok_or_else(|| format!("[[verb]] {p:?} missing mutates_authority"))?;
        if map.insert(p.clone(), m).is_some() {
            return Err(format!("duplicate [[verb]] path {p:?}"));
        }
        Ok(())
    };
    for (idx, raw) in text.lines().enumerate() {
        let line = idx + 1;
        let s = raw.trim();
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        if s.starts_with("[[verb]]") {
            if !saw_schema_version {
                return Err(format!(
                    "line {line}: schema_version = 1 must precede first [[verb]]"
                ));
            }
            flush(in_verb, &mut cur_path, &mut cur_mut, &mut map)?;
            in_verb = true;
            continue;
        }
        if let Some((k, v)) = s.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if !in_verb {
                if key == "schema_version" {
                    let tok = val
                        .split(|c: char| c.is_whitespace() || c == '#')
                        .next()
                        .unwrap_or("");
                    if tok != "1" {
                        return Err(format!("line {line}: unsupported schema_version {tok:?}"));
                    }
                    saw_schema_version = true;
                }
                continue;
            }
            if key == "path" {
                let Some(stripped) = val.strip_prefix('"') else {
                    return Err(format!("line {line}: path must be a basic quoted string"));
                };
                let Some(end) = stripped.find('"') else {
                    return Err(format!("line {line}: unterminated path string"));
                };
                cur_path = Some(stripped[..end].to_string());
            } else if key == "mutates_authority" {
                let tok = val
                    .split(|c: char| c.is_whitespace() || c == '#')
                    .next()
                    .unwrap_or("");
                match tok {
                    "true" => cur_mut = Some(true),
                    "false" => cur_mut = Some(false),
                    other => {
                        return Err(format!("line {line}: invalid mutates_authority {other:?}"));
                    }
                }
            }
        }
    }
    flush(in_verb, &mut cur_path, &mut cur_mut, &mut map)?;
    if !saw_schema_version || map.is_empty() {
        return Err("verbs.toml requires schema_version = 1 and at least one [[verb]]".to_string());
    }
    Ok(map)
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out
}
