//! Runnable CLI runner for `BD-357` (`bd-kftl.1`, `bd-kftl.2`) salted internal review:
//! exact Clopper–Pearson catch-rate intervals, sealed `ReviewKey` BLAKE3 commitments, and
//! reviewer-safe packet generation (`RISK-32` basis-switch exclusion and key-isolation guard).
//!
//! Determinism: BitwisePortable (exact binomial inversion via `+ - * /` and BLAKE3/Philox).

use std::fs::{self, OpenOptions};
use std::io::{Read as _, Write as _};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Component, Path, PathBuf};

use fmine_core::hash::Digest32;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_gen::review::{
    RealRecordInput, ReviewKey, SeedClass, SeedRequest, build_packet_with_log, clopper_pearson,
    commit, generate_os_nonce, parse_seed_class, verify, write_packet_dir,
};
use fmine_registry::toml_subset::{TomlDoc, TomlRow, TomlValue, parse_subset};

use crate::pilot::push_json_str;

/// Schema identifier for input salted-review packet specification TOML files (`BD-357.S2`).
pub const PACKET_SPEC_SCHEMA: &str = "fmine.review-packet-spec.v1";

/// Schema identifier for sealed `ReviewKey` TOML files written outside the reviewer packet (`BD-357.S1`).
pub const REVIEW_KEY_SCHEMA: &str = "fmine.review-key.v1";

/// Maximum file size accepted for spec, record body, or key TOML inputs (16 MiB).
pub const MAX_REVIEW_FILE_BYTES: u64 = 16 * 1024 * 1024;

const USAGE: &str = concat!(
    "usage:\n",
    "  xtask salted-review estimate --caught <x> --total <n> [--alpha <f64>] [--json]\n",
    "  xtask salted-review build-packet --spec <spec.toml> --out-dir <dir> --key-out <key.toml> [--nonce-hex <64hex>] [--json]\n",
    "  xtask salted-review verify-key --key <key.toml> --commitment <64hex> [--json]"
);

/// Parsed subcommand for `xtask salted-review`.
#[derive(Debug, Clone, PartialEq)]
pub enum SaltedReviewCommand {
    Estimate {
        caught: u32,
        total: u32,
        alpha: f64,
        json: bool,
    },
    BuildPacket {
        spec: PathBuf,
        out_dir: PathBuf,
        key_out: PathBuf,
        nonce_hex: Option<String>,
        json: bool,
    },
    VerifyKey {
        key: PathBuf,
        commitment_hex: String,
        json: bool,
    },
}

/// Parses CLI arguments after `xtask salted-review`.
pub fn parse_salted_review_args(args: &[String]) -> Result<SaltedReviewCommand, String> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(USAGE.to_string());
    };
    let rest = &args[1..];
    match sub {
        "estimate" => parse_estimate_args(rest),
        "build-packet" => parse_build_packet_args(rest),
        "verify-key" => parse_verify_key_args(rest),
        other => Err(format!(
            "unknown salted-review subcommand '{other}'\n{USAGE}"
        )),
    }
}

fn next_flag_val(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    *idx += 1;
    args.get(*idx)
        .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
        .cloned()
        .ok_or_else(|| format!("missing value for {flag}\n{USAGE}"))
}

fn parse_estimate_args(args: &[String]) -> Result<SaltedReviewCommand, String> {
    let mut caught: Option<u32> = None;
    let mut total: Option<u32> = None;
    let mut alpha: Option<f64> = None;
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        match flag {
            "--caught" => {
                let raw = next_flag_val(args, &mut i, flag)?;
                let v = raw
                    .parse::<u32>()
                    .map_err(|_| format!("invalid --caught '{raw}'\n{USAGE}"))?;
                if caught.replace(v).is_some() {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--total" => {
                let raw = next_flag_val(args, &mut i, flag)?;
                let v = raw
                    .parse::<u32>()
                    .map_err(|_| format!("invalid --total '{raw}'\n{USAGE}"))?;
                if total.replace(v).is_some() {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--alpha" => {
                let raw = next_flag_val(args, &mut i, flag)?;
                let v = raw
                    .parse::<f64>()
                    .map_err(|_| format!("invalid --alpha '{raw}'\n{USAGE}"))?;
                if alpha.replace(v).is_some() {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--json" => {
                if json {
                    return Err(format!("duplicate --json\n{USAGE}"));
                }
                json = true;
            }
            other => return Err(format!("unknown argument '{other}'\n{USAGE}")),
        }
        i += 1;
    }
    Ok(SaltedReviewCommand::Estimate {
        caught: caught.ok_or_else(|| format!("missing --caught\n{USAGE}"))?,
        total: total.ok_or_else(|| format!("missing --total\n{USAGE}"))?,
        alpha: alpha.unwrap_or(0.05),
        json,
    })
}

fn parse_build_packet_args(args: &[String]) -> Result<SaltedReviewCommand, String> {
    let mut spec: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut key_out: Option<PathBuf> = None;
    let mut nonce_hex: Option<String> = None;
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        match flag {
            "--spec" => {
                if spec
                    .replace(PathBuf::from(next_flag_val(args, &mut i, flag)?))
                    .is_some()
                {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--out-dir" => {
                if out_dir
                    .replace(PathBuf::from(next_flag_val(args, &mut i, flag)?))
                    .is_some()
                {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--key-out" => {
                if key_out
                    .replace(PathBuf::from(next_flag_val(args, &mut i, flag)?))
                    .is_some()
                {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--nonce-hex" => {
                if nonce_hex
                    .replace(next_flag_val(args, &mut i, flag)?)
                    .is_some()
                {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--json" => {
                if json {
                    return Err(format!("duplicate --json\n{USAGE}"));
                }
                json = true;
            }
            other => return Err(format!("unknown argument '{other}'\n{USAGE}")),
        }
        i += 1;
    }
    Ok(SaltedReviewCommand::BuildPacket {
        spec: spec.ok_or_else(|| format!("missing --spec\n{USAGE}"))?,
        out_dir: out_dir.ok_or_else(|| format!("missing --out-dir\n{USAGE}"))?,
        key_out: key_out.ok_or_else(|| format!("missing --key-out\n{USAGE}"))?,
        nonce_hex,
        json,
    })
}

fn parse_verify_key_args(args: &[String]) -> Result<SaltedReviewCommand, String> {
    let mut key: Option<PathBuf> = None;
    let mut commitment_hex: Option<String> = None;
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        match flag {
            "--key" => {
                if key
                    .replace(PathBuf::from(next_flag_val(args, &mut i, flag)?))
                    .is_some()
                {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--commitment" => {
                if commitment_hex
                    .replace(next_flag_val(args, &mut i, flag)?)
                    .is_some()
                {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--json" => {
                if json {
                    return Err(format!("duplicate --json\n{USAGE}"));
                }
                json = true;
            }
            other => return Err(format!("unknown argument '{other}'\n{USAGE}")),
        }
        i += 1;
    }
    Ok(SaltedReviewCommand::VerifyKey {
        key: key.ok_or_else(|| format!("missing --key\n{USAGE}"))?,
        commitment_hex: commitment_hex.ok_or_else(|| format!("missing --commitment\n{USAGE}"))?,
        json,
    })
}

fn domain_err(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, detail)
}

fn read_utf8_bounded(path: &Path, label: &str) -> Result<String, Refusal> {
    let file = fs::File::open(path).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("cannot read {label} at {}: {e}", path.display()),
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
    file.take(MAX_REVIEW_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| {
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("failed to read {label} at {}: {e}", path.display()),
            )
        })?;
    if buf.len() as u64 > MAX_REVIEW_FILE_BYTES {
        return Err(domain_err(format!(
            "{label} at {} exceeds limit {MAX_REVIEW_FILE_BYTES} bytes",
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

fn req_top_str<'a>(doc: &'a TomlDoc, key: &str, label: &str) -> Result<&'a str, Refusal> {
    let f = doc
        .top_get(key)
        .ok_or_else(|| domain_err(format!("{label}: missing required top-level key '{key}'")))?;
    match &f.value {
        TomlValue::Str(s) => Ok(s.as_str()),
        TomlValue::Int(_) => Err(domain_err(format!(
            "{label}: line {}: '{key}' must be a quoted string",
            f.line
        ))),
    }
}

fn req_row_str<'a>(row: &'a TomlRow, key: &str, label: &str) -> Result<&'a str, Refusal> {
    let f = row.get(key).ok_or_else(|| {
        domain_err(format!(
            "{label}: line {} [[{}]] missing required key '{key}'",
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

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

fn parse_hex32(hex: &str, label: &str) -> Result<[u8; 32], Refusal> {
    if hex.len() != 64 {
        return Err(domain_err(format!(
            "{label} must be 64 lowercase hex characters"
        )));
    }
    let bytes = hex.as_bytes();
    let mut out = [0u8; 32];
    for (idx, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble(bytes[idx * 2])
            .ok_or_else(|| domain_err(format!("{label} contains invalid lowercase hex")))?;
        let lo = hex_nibble(bytes[idx * 2 + 1])
            .ok_or_else(|| domain_err(format!("{label} contains invalid lowercase hex")))?;
        *slot = (hi << 4) | lo;
    }
    Ok(out)
}

fn bytes_to_hex(bytes: &[u8; 32]) -> String {
    Digest32(*bytes).to_hex()
}

fn seed_class_token(class: SeedClass) -> &'static str {
    match class {
        SeedClass::S1CloseCitesNonExercisingTest => "S1",
        SeedClass::S2CloseCitesNonPassRecord => "S2",
        SeedClass::S3MisCitedCell => "S3",
        SeedClass::S4RefusedShownReproduced => "S4",
        SeedClass::S5StaleShownCurrent => "S5",
        SeedClass::S6WrongCauseClass => "S6",
    }
}

fn escape_toml_basic(s: &str) -> Result<String, Refusal> {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                return Err(domain_err(
                    "control characters are forbidden in review key TOML",
                ));
            }
            c => out.push(c),
        }
    }
    Ok(out)
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve_with_existing_ancestor(path: &Path) -> PathBuf {
    let norm = normalize_lexical(path);
    let mut tail = Vec::new();
    let mut cur = norm.as_path();
    while !cur.exists() {
        let Some(name) = cur.file_name() else {
            return norm;
        };
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            return norm;
        };
        if parent.as_os_str().is_empty() {
            return norm;
        }
        cur = parent;
    }
    let Ok(mut base) = fs::canonicalize(cur) else {
        return norm;
    };
    for part in tail.into_iter().rev() {
        base.push(part);
    }
    base
}

fn has_protected_workspace_component(path: &Path) -> Option<&'static str> {
    for comp in path.components() {
        if let Component::Normal(name) = comp {
            if name == ".beads" {
                return Some(".beads");
            }
            if name == "corpus_of_input_docs" {
                return Some("corpus_of_input_docs");
            }
            if name == ".git" {
                return Some(".git");
            }
        }
    }
    None
}

/// Refuses output paths targeting protected workspace directories (`.beads`, `corpus_of_input_docs`,
/// `.git`) both lexically and after symlink/ancestor resolution (`FMINE-REF-301`).
pub(crate) fn ensure_not_in_protected_workspace_dir(
    path: &Path,
    label: &str,
) -> Result<(), Refusal> {
    let norm = normalize_lexical(path);
    if let Some(dir) = has_protected_workspace_component(&norm) {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            format!(
                "{label} '{}' must not write into protected directory '{dir}'",
                path.display()
            ),
        ));
    }
    let resolved = resolve_with_existing_ancestor(path);
    if let Some(dir) = has_protected_workspace_component(&resolved) {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            format!(
                "{label} '{}' resolves inside protected directory '{dir}'",
                path.display()
            ),
        ));
    }
    Ok(())
}

fn ensure_key_isolated_from_packet_dir(out_dir: &Path, key_out: &Path) -> Result<(), Refusal> {
    let norm_out = normalize_lexical(out_dir);
    let norm_key = normalize_lexical(key_out);
    if norm_key == norm_out || norm_key.starts_with(&norm_out) {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            format!(
                "sealed review key path '{}' must not reside inside reviewer packet directory '{}'",
                key_out.display(),
                out_dir.display()
            ),
        ));
    }
    let canon_out = resolve_with_existing_ancestor(out_dir);
    let canon_key = resolve_with_existing_ancestor(key_out);
    if canon_key == canon_out || canon_key.starts_with(&canon_out) {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            format!(
                "sealed review key path '{}' resolves inside reviewer packet directory '{}'",
                key_out.display(),
                out_dir.display()
            ),
        ));
    }
    Ok(())
}

/// Parses a strict `fmine.review-packet-spec.v1` TOML specification (`BD-357.S2`).
pub fn parse_packet_spec_toml(
    text: &str,
    base_dir: &Path,
) -> Result<(String, Vec<RealRecordInput>, Vec<SeedRequest>), Refusal> {
    let doc = parse_subset(text)
        .map_err(|e| domain_err(format!("review packet spec TOML error: {e}")))?;
    check_allowed_top(&doc, &["schema", "round_id"], "review packet spec")?;
    let schema = req_top_str(&doc, "schema", "review packet spec")?;
    if schema != PACKET_SPEC_SCHEMA {
        return Err(domain_err(format!(
            "review packet spec schema '{schema}' != '{PACKET_SPEC_SCHEMA}'"
        )));
    }
    let round_id = req_top_str(&doc, "round_id", "review packet spec")?.to_string();

    let mut records = Vec::new();
    let mut seeds = Vec::new();
    for row in &doc.rows {
        match row.table.as_str() {
            "real" => {
                check_allowed_row(row, &["body", "path"], "review packet spec")?;
                let body = resolve_body_or_path(row, base_dir, "real record")?;
                records.push(RealRecordInput { body });
            }
            "seed" => {
                check_allowed_row(row, &["class", "body", "path"], "review packet spec")?;
                let class_token = req_row_str(row, "class", "review packet spec")?.to_string();
                let body = resolve_body_or_path(row, base_dir, "salted seed")?;
                seeds.push(SeedRequest { class_token, body });
            }
            other => {
                return Err(domain_err(format!(
                    "review packet spec: line {}: unknown table [[{other}]]",
                    row.line
                )));
            }
        }
    }
    Ok((round_id, records, seeds))
}

fn resolve_body_or_path(row: &TomlRow, base_dir: &Path, label: &str) -> Result<String, Refusal> {
    let body = opt_row_str(row, "body", "review packet spec")?;
    let path = opt_row_str(row, "path", "review packet spec")?;
    match (body, path) {
        (Some(b), None) => Ok(b.to_string()),
        (None, Some(rel)) => read_utf8_bounded(&base_dir.join(rel), label),
        (Some(_), Some(_)) => Err(domain_err(format!(
            "review packet spec: line {}: [[{}]] must specify either 'body' or 'path', not both",
            row.line, row.table
        ))),
        (None, None) => Err(domain_err(format!(
            "review packet spec: line {}: [[{}]] requires 'body' or 'path'",
            row.line, row.table
        ))),
    }
}

/// Renders a sealed [`ReviewKey`] and its BLAKE3 commitment to canonical TOML (`BD-357.S1`).
pub fn render_review_key_toml(key: &ReviewKey, commitment: Digest32) -> Result<String, Refusal> {
    key.validate()?;
    let mut sorted = key.items.clone();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = String::new();
    out.push_str(
        "# Sealed salted-review answer key (BD-357.S1). Keep isolated from reviewer packet.\n",
    );
    out.push_str(&format!("schema = \"{REVIEW_KEY_SCHEMA}\"\n"));
    out.push_str(&format!(
        "round_id = \"{}\"\n",
        escape_toml_basic(&key.round_id)?
    ));
    out.push_str(&format!("nonce_hex = \"{}\"\n", bytes_to_hex(&key.nonce)));
    out.push_str(&format!("commitment_hex = \"{}\"\n", commitment.to_hex()));
    for (item_id, class) in sorted {
        out.push_str("\n[[item]]\n");
        out.push_str(&format!("item_id = \"{}\"\n", escape_toml_basic(&item_id)?));
        out.push_str(&format!("class = \"{}\"\n", seed_class_token(class)));
    }
    Ok(out)
}

/// Parses a strict `fmine.review-key.v1` sealed TOML file back into a [`ReviewKey`].
pub fn parse_review_key_toml(text: &str) -> Result<ReviewKey, Refusal> {
    let doc = parse_subset(text).map_err(|e| domain_err(format!("review key TOML error: {e}")))?;
    check_allowed_top(
        &doc,
        &["schema", "round_id", "nonce_hex", "commitment_hex"],
        "review key",
    )?;
    let schema = req_top_str(&doc, "schema", "review key")?;
    if schema != REVIEW_KEY_SCHEMA {
        return Err(domain_err(format!(
            "review key schema '{schema}' != '{REVIEW_KEY_SCHEMA}'"
        )));
    }
    let round_id = req_top_str(&doc, "round_id", "review key")?.to_string();
    let nonce = parse_hex32(req_top_str(&doc, "nonce_hex", "review key")?, "nonce_hex")?;
    let declared_commitment = if let Some(field) = doc.top_get("commitment_hex") {
        let TomlValue::Str(s) = &field.value else {
            return Err(domain_err(format!(
                "review key: line {}: 'commitment_hex' must be a quoted string",
                field.line
            )));
        };
        Some(parse_hex32(s, "commitment_hex")?)
    } else {
        None
    };

    let mut items = Vec::new();
    for row in &doc.rows {
        if row.table != "item" {
            return Err(domain_err(format!(
                "review key: line {}: unknown table [[{}]]",
                row.line, row.table
            )));
        }
        check_allowed_row(row, &["item_id", "class"], "review key")?;
        let item_id = req_row_str(row, "item_id", "review key")?.to_string();
        let class = parse_seed_class(req_row_str(row, "class", "review key")?)?;
        items.push((item_id, class));
    }

    let key = ReviewKey {
        round_id,
        nonce,
        items,
    };
    key.validate()?;
    if let Some(expected) = declared_commitment {
        verify(&key, &Digest32(expected))?;
    }
    Ok(key)
}

/// Executes a parsed `xtask salted-review` subcommand.
pub fn run_salted_review(
    workspace_root: &Path,
    cmd: &SaltedReviewCommand,
) -> Result<String, Refusal> {
    match cmd {
        SaltedReviewCommand::Estimate {
            caught,
            total,
            alpha,
            json,
        } => {
            let (lower, upper) = clopper_pearson(*caught, *total, *alpha)?;
            if *json {
                Ok(format!(
                    "{{\"command\":\"salted-review estimate\",\"caught\":{caught},\"total\":{total},\"alpha\":{alpha},\"lower\":{lower:.6},\"upper\":{upper:.6}}}"
                ))
            } else {
                Ok(format!(
                    "salted-review estimate: {caught}/{total} (alpha={alpha}) -> [{lower:.4}, {upper:.4}]"
                ))
            }
        }
        SaltedReviewCommand::BuildPacket {
            spec,
            out_dir,
            key_out,
            nonce_hex,
            json,
        } => {
            let spec_path = workspace_root.join(spec);
            let out_path = workspace_root.join(out_dir);
            let key_path = workspace_root.join(key_out);
            ensure_not_in_protected_workspace_dir(&out_path, "reviewer packet directory")?;
            ensure_not_in_protected_workspace_dir(&key_path, "sealed review key path")?;
            ensure_key_isolated_from_packet_dir(&out_path, &key_path)?;
            if out_path
                .join("review-packet.toml")
                .symlink_metadata()
                .is_ok()
                || out_path.join("items").symlink_metadata().is_ok()
            {
                return Err(Refusal::new(
                    RefusalCode::FrozenRecordMutation507,
                    format!(
                        "reviewer packet directory already contains packet artifacts at {}; refusing to overwrite",
                        out_path.display()
                    ),
                ));
            }
            if key_path.symlink_metadata().is_ok() {
                return Err(Refusal::new(
                    RefusalCode::FrozenRecordMutation507,
                    format!(
                        "sealed review key already exists at {}; refusing to overwrite",
                        key_path.display()
                    ),
                ));
            }
            let base_dir = spec_path.parent().unwrap_or(workspace_root);
            let spec_text = read_utf8_bounded(&spec_path, "review packet spec")?;
            let (round_id, records, seeds) = parse_packet_spec_toml(&spec_text, base_dir)?;
            let nonce = match nonce_hex {
                Some(hex) => parse_hex32(hex, "nonce_hex")?,
                None => generate_os_nonce()?,
            };
            let (packet, key, ndjson_log) =
                build_packet_with_log(&round_id, &records, &seeds, nonce)?;
            let commitment = commit(&key)?;
            let key_toml = render_review_key_toml(&key, commitment)?;

            if let Some(parent) = key_path.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent).map_err(|e| {
                    Refusal::new(
                        RefusalCode::InputMissingOrUnreadable506,
                        format!("cannot create key parent dir {}: {e}", parent.display()),
                    )
                })?;
            }
            let manifest_path = write_packet_dir(&out_path, &packet)?;
            let mut key_opts = OpenOptions::new();
            key_opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                key_opts.mode(0o600);
            }
            let mut kf = key_opts.open(&key_path).map_err(|e| {
                Refusal::new(
                    RefusalCode::FrozenRecordMutation507,
                    format!("cannot create sealed key at {}: {e}", key_path.display()),
                )
            })?;
            kf.write_all(key_toml.as_bytes()).map_err(|e| {
                Refusal::new(
                    RefusalCode::InputMissingOrUnreadable506,
                    format!("failed writing sealed key at {}: {e}", key_path.display()),
                )
            })?;

            if *json {
                Ok(ndjson_log.trim_end_matches('\n').to_string())
            } else {
                Ok(format!(
                    "salted-review build-packet: PASS round_id={} items={} manifest={} commitment={}",
                    packet.round_id,
                    packet.items.len(),
                    manifest_path.display(),
                    commitment.to_hex()
                ))
            }
        }
        SaltedReviewCommand::VerifyKey {
            key,
            commitment_hex,
            json,
        } => {
            let key_path = workspace_root.join(key);
            let text = read_utf8_bounded(&key_path, "sealed review key")?;
            let parsed = parse_review_key_toml(&text)?;
            let commitment = Digest32(parse_hex32(commitment_hex, "commitment")?);
            verify(&parsed, &commitment)?;
            if *json {
                let mut out = String::from(
                    "{\"command\":\"salted-review verify-key\",\"verified\":true,\"round_id\":",
                );
                push_json_str(&mut out, &parsed.round_id);
                out.push_str(&format!(
                    ",\"salted_items\":{},\"commitment\":\"{}\"}}",
                    parsed.items.len(),
                    commitment.to_hex()
                ));
                Ok(out)
            } else {
                Ok(format!(
                    "salted-review verify-key: PASS round_id={} salted_items={} commitment={}",
                    parsed.round_id,
                    parsed.items.len(),
                    commitment.to_hex()
                ))
            }
        }
    }
}
