//! `L-6` (plan PO-UNIT-2, BD-009, bd-u56b, bd-bsb8): no K or E public API exposes a bare `f64` for a physical quantity.
//!
//! Two checks run under `xtask check-claims`:
//! 1. **Parameters (deny by default):** every parameter typed exactly `f64` in a `pub fn` of a K or E crate's
//!    production code fails unless [`ALLOW_PATH`] holds a matching row (`generic` or `debt`). Stale rows fail.
//! 2. **Return types and `pub struct` / `pub enum` fields (non-regressing baseline ratchet, `bd-bsb8` / `NB-11`):**
//!    every `pub fn` return type containing standalone `f64` (outside `Claim<...>`) and every public field of a
//!    `pub struct` (named or tuple) or variant field of a `pub enum` containing standalone `f64` (outside `Claim<...>`)
//!    is counted per crate and checked against [`DEBT_PATH`]. Any crate exceeding its ceiling fails `check-claims`.
//!
//! Comments (`//` and nested `/* ... */`) and string/char literal contents are stripped while preserving newlines so
//! line numbers remain exact and string literals are never misread as code.

use std::collections::{BTreeMap, BTreeSet};

use fmine_registry::toml_subset::{TomlRow, TomlValue, parse_subset};

/// The allow-list for `pub fn` parameters, relative to the workspace root.
pub const ALLOW_PATH: &str = "registries/l6_allow.toml";

/// The non-regressing per-crate baseline ceiling for bare `f64` return types and `pub struct`/`pub enum` fields.
pub const DEBT_PATH: &str = "registries/l6_struct_debt.toml";

/// The two kinds of allow-list row.
pub const KINDS: [&str; 2] = ["generic", "debt"];

const FIELDS: [&str; 6] = ["crate", "file", "fn", "params", "kind", "reason"];
const DEBT_FIELDS: [&str; 3] = ["crate", "max_returns", "max_fields"];

/// One bare `f64` parameter of a `pub fn`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BareParam {
    /// 1-based line of the parameter.
    pub line: usize,
    /// The function's name.
    pub func: String,
    /// The parameter's name.
    pub param: String,
}

/// One `[[allow]]` row of [`ALLOW_PATH`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowRow {
    /// Line of the `[[allow]]` header.
    pub line: usize,
    /// Package name, e.g. `fmine-metrics`.
    pub krate: String,
    /// Path inside the crate, e.g. `src/lib.rs`.
    pub file: String,
    /// Function name.
    pub func: String,
    /// The excused parameters.
    pub params: Vec<String>,
    /// `generic` or `debt`.
    pub kind: String,
    /// Why the parameter may stay a bare `f64`.
    pub reason: String,
}

/// A scanned site: the crate, the file inside it, and the parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    /// Package name.
    pub krate: String,
    /// Path inside the crate, with `/` separators.
    pub file: String,
    /// The parameter.
    pub bare: BareParam,
}

/// One bare `f64` return type of a `pub fn`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BareReturn {
    /// 1-based line of the `->` return type.
    pub line: usize,
    /// The function's name.
    pub func: String,
    /// The trimmed return type snippet.
    pub ret_ty: String,
}

/// One public field of a `pub struct` or variant field of a `pub enum` exposing bare `f64`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BareField {
    /// 1-based line of the field.
    pub line: usize,
    /// Owning struct or enum name.
    pub owner: String,
    /// Field name (or tuple position / `Variant.field`).
    pub field: String,
}

/// One `[[debt]]` row of [`DEBT_PATH`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebtRow {
    pub line: usize,
    pub krate: String,
    pub max_returns: usize,
    pub max_fields: usize,
}

/// Observed bare `f64` return and field counts for one crate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DebtCounts {
    pub returns: usize,
    pub fields: usize,
}

/// Removes `//` comments, nested `/* ... */` block comments, and string/raw-string/char literal
/// bodies while replacing removed non-newline bytes with spaces so byte offsets and line numbers match.
fn strip_comments_and_literals(source: &str) -> String {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0usize;
    while i < len {
        let b = bytes[i];
        // Line comment.
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < len && bytes[i] != b'\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        // Nested block comment.
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let mut depth = 1usize;
            out.push_str("  ");
            i += 2;
            while i < len && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                } else if bytes[i] == b'\n' {
                    out.push('\n');
                    i += 1;
                } else {
                    out.push(' ');
                    i += 1;
                }
            }
            continue;
        }
        // Raw string literal: r"...", r#"..."#, br#"..."#.
        if (b == b'r' || (b == b'b' && bytes.get(i + 1) == Some(&b'r')))
            && (i == 0 || !is_ident(bytes[i - 1]))
        {
            let start_r = if b == b'b' { i + 1 } else { i };
            let mut h = start_r + 1;
            while bytes.get(h) == Some(&b'#') {
                h += 1;
            }
            if bytes.get(h) == Some(&b'"') {
                let hashes = h - (start_r + 1);
                for _ in i..=h {
                    out.push(' ');
                }
                i = h + 1;
                while i < len {
                    if bytes[i] == b'"' {
                        let mut matched = 0usize;
                        while matched < hashes && bytes.get(i + 1 + matched) == Some(&b'#') {
                            matched += 1;
                        }
                        if matched == hashes {
                            for _ in 0..=hashes {
                                out.push(' ');
                            }
                            i += 1 + hashes;
                            break;
                        }
                    }
                    if bytes[i] == b'\n' {
                        out.push('\n');
                    } else {
                        out.push(' ');
                    }
                    i += 1;
                }
                continue;
            }
        }
        // Normal quoted string literal.
        if b == b'"' {
            out.push(' ');
            i += 1;
            let mut escaped = false;
            while i < len {
                let c = bytes[i];
                if c == b'\n' {
                    out.push('\n');
                    escaped = false;
                } else {
                    out.push(' ');
                    if escaped {
                        escaped = false;
                    } else if c == b'\\' {
                        escaped = true;
                    } else if c == b'"' {
                        i += 1;
                        break;
                    }
                }
                i += 1;
            }
            continue;
        }
        // Char literal (avoid confusing lifetimes like `'a` with char literals).
        if b == b'\'' {
            if bytes.get(i + 1) == Some(&b'\\') {
                let mut end = i + 2;
                while end < len && end < i + 12 && bytes[end] != b'\'' && bytes[end] != b'\n' {
                    end += 1;
                }
                if bytes.get(end) == Some(&b'\'') {
                    for _ in i..=end {
                        out.push(' ');
                    }
                    i = end + 1;
                    continue;
                }
            } else if let Some(ch) = source.get(i + 1..).and_then(|s| s.chars().next()) {
                let clen = ch.len_utf8();
                if ch != '\n' && bytes.get(i + 1 + clen) == Some(&b'\'') {
                    for _ in 0..(2 + clen) {
                        out.push(' ');
                    }
                    i += 2 + clen;
                    continue;
                }
            }
        }
        // Copy valid UTF-8 char verbatim.
        if let Some(ch) = source.get(i..).and_then(|s| s.chars().next()) {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            out.push(' ');
            i += 1;
        }
    }
    out
}

/// Removes `//` comments outside string literals, keeping every line so that offsets map to the same lines.
fn without_line_comments(source: &str) -> String {
    strip_comments_and_literals(source)
}

/// True if type expression `ty` contains standalone identifier `f64` outside `Claim<...>`.
#[must_use]
pub fn contains_bare_f64(ty: &str) -> bool {
    let bytes = ty.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < len && is_ident(bytes[i]) {
                i += 1;
            }
            let ident = &ty[start..i];
            if ident == "Claim" {
                let k = skip_ws(bytes, i);
                if bytes.get(k) == Some(&b'<')
                    && let Some(after) = matching_close(bytes, k)
                {
                    i = after;
                    continue;
                }
            } else if ident == "f64" {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

fn is_pub_unrestricted(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if at > 0 && bytes.get(at - 1).copied().is_some_and(is_ident) {
        return None;
    }
    if !bytes.get(at + 3).is_some_and(u8::is_ascii_whitespace) {
        return None;
    }
    let next = skip_ws(bytes, at + 3);
    if bytes.get(next) == Some(&b'(') {
        return None;
    }
    Some(next)
}

fn strip_leading_attrs(s: &str) -> &str {
    let mut rest = s.trim_start();
    while rest.starts_with("#[") {
        let bytes = rest.as_bytes();
        let Some(after) = matching_close(bytes, 1) else {
            break;
        };
        rest = rest.get(after..).unwrap_or("").trim_start();
    }
    rest
}

/// Every `pub fn` return type containing bare `f64` outside `Claim<...>`.
#[must_use]
pub fn bare_f64_returns(prod_code: &str) -> Vec<BareReturn> {
    let text = strip_comments_and_literals(prod_code);
    let bytes = text.as_bytes();
    let line_of = |at: usize| text.get(..at).map_or(1, |s| s.matches('\n').count() + 1);
    let mut found = Vec::new();
    let mut i = 0usize;
    while let Some(off) = text.get(i..).and_then(|s| s.find("pub")) {
        let at = i + off;
        i = at + 3;
        let Some(mut j) = is_pub_unrestricted(&text, at) else {
            continue;
        };
        for qualifier in ["const", "async", "unsafe"] {
            if text.get(j..).is_some_and(|s| s.starts_with(qualifier))
                && bytes
                    .get(j + qualifier.len())
                    .is_some_and(u8::is_ascii_whitespace)
            {
                j = skip_ws(bytes, j + qualifier.len());
            }
        }
        if !(text.get(j..).is_some_and(|s| s.starts_with("fn"))
            && bytes.get(j + 2).is_some_and(u8::is_ascii_whitespace))
        {
            continue;
        }
        let name_start = skip_ws(bytes, j + 2);
        let mut name_end = name_start;
        while bytes.get(name_end).copied().is_some_and(is_ident) {
            name_end += 1;
        }
        let Some(func) = text.get(name_start..name_end).filter(|n| !n.is_empty()) else {
            continue;
        };
        let mut k = skip_ws(bytes, name_end);
        if bytes.get(k) == Some(&b'<') {
            let Some(after) = matching_close(bytes, k) else {
                continue;
            };
            k = skip_ws(bytes, after);
        }
        if bytes.get(k) != Some(&b'(') {
            continue;
        }
        let Some(close) = matching_close(bytes, k) else {
            continue;
        };
        let after_params = skip_ws(bytes, close);
        if text.get(after_params..after_params + 2) != Some("->") {
            i = close;
            continue;
        }
        let ret_start = skip_ws(bytes, after_params + 2);
        let mut depth = 0usize;
        let mut p = ret_start;
        while p < bytes.len() {
            match bytes[p] {
                b'(' | b'[' | b'<' => depth += 1,
                b'>' if p > 0 && bytes[p - 1] == b'-' => {}
                b')' | b']' | b'>' => depth = depth.saturating_sub(1),
                b'{' | b';' if depth == 0 => break,
                b'w' if depth == 0
                    && text.get(p..).is_some_and(|s| s.starts_with("where"))
                    && (p == 0 || !is_ident(bytes[p - 1]))
                    && bytes.get(p + 5).is_none_or(|c| !is_ident(*c)) =>
                {
                    break;
                }
                _ => {}
            }
            p += 1;
        }
        let ret_ty = text.get(ret_start..p).unwrap_or("").trim();
        if contains_bare_f64(ret_ty) {
            found.push(BareReturn {
                line: line_of(ret_start),
                func: func.to_string(),
                ret_ty: ret_ty.split_whitespace().collect::<Vec<_>>().join(" "),
            });
        }
        i = p;
    }
    found
}

/// Every public field of a `pub struct` (named or tuple) and every variant field of a `pub enum`
/// whose type contains bare `f64` outside `Claim<...>`.
#[must_use]
pub fn bare_f64_fields(prod_code: &str) -> Vec<BareField> {
    let text = strip_comments_and_literals(prod_code);
    let bytes = text.as_bytes();
    let line_of = |at: usize| text.get(..at).map_or(1, |s| s.matches('\n').count() + 1);
    let mut found = Vec::new();
    let mut i = 0usize;
    while let Some(off) = text.get(i..).and_then(|s| s.find("pub")) {
        let at = i + off;
        i = at + 3;
        let Some(j) = is_pub_unrestricted(&text, at) else {
            continue;
        };
        let is_struct = text.get(j..).is_some_and(|s| s.starts_with("struct"))
            && bytes.get(j + 6).is_some_and(u8::is_ascii_whitespace);
        let is_enum = text.get(j..).is_some_and(|s| s.starts_with("enum"))
            && bytes.get(j + 4).is_some_and(u8::is_ascii_whitespace);
        if !is_struct && !is_enum {
            continue;
        }
        let kw_len = if is_struct { 6 } else { 4 };
        let name_start = skip_ws(bytes, j + kw_len);
        let mut name_end = name_start;
        while bytes.get(name_end).copied().is_some_and(is_ident) {
            name_end += 1;
        }
        let Some(owner) = text.get(name_start..name_end).filter(|n| !n.is_empty()) else {
            continue;
        };
        let mut k = skip_ws(bytes, name_end);
        if bytes.get(k) == Some(&b'<') {
            let Some(after) = matching_close(bytes, k) else {
                continue;
            };
            k = skip_ws(bytes, after);
        }
        // Tuple struct: `pub struct Foo(pub f64, ...);`
        if is_struct && bytes.get(k) == Some(&b'(') {
            let Some(close) = matching_close(bytes, k) else {
                continue;
            };
            for (idx, (from, to)) in split_params(bytes, k + 1, close - 1)
                .into_iter()
                .enumerate()
            {
                let raw = text.get(from..to).unwrap_or("");
                let piece = strip_leading_attrs(raw);
                if let Some(after_pub) = piece.strip_prefix("pub")
                    && after_pub.starts_with(char::is_whitespace)
                {
                    let ty = after_pub.trim_start();
                    if !ty.starts_with('(') && contains_bare_f64(ty) {
                        found.push(BareField {
                            line: line_of(from),
                            owner: owner.to_string(),
                            field: idx.to_string(),
                        });
                    }
                }
            }
            i = close;
            continue;
        }
        // Skip optional `where ...` clause up to `{` or `;`.
        let mut depth = 0usize;
        while k < bytes.len() {
            match bytes[k] {
                b'(' | b'[' | b'<' => depth += 1,
                b'>' if k > 0 && bytes[k - 1] == b'-' => {}
                b')' | b']' | b'>' => depth = depth.saturating_sub(1),
                b'{' | b';' if depth == 0 => break,
                _ => {}
            }
            k += 1;
        }
        if bytes.get(k) != Some(&b'{') {
            i = k.saturating_add(1);
            continue;
        }
        let Some(close) = matching_close(bytes, k) else {
            continue;
        };
        if is_struct {
            for (from, to) in split_params(bytes, k + 1, close - 1) {
                let raw = text.get(from..to).unwrap_or("");
                let piece = strip_leading_attrs(raw);
                let Some(after_pub) = piece.strip_prefix("pub") else {
                    continue;
                };
                if !after_pub.starts_with(char::is_whitespace) {
                    continue;
                }
                let rest = after_pub.trim_start();
                if rest.starts_with('(') {
                    continue;
                }
                if let Some((fname, ty)) = rest.split_once(':') {
                    let fname = fname.trim();
                    if !fname.is_empty() && fname.bytes().all(is_ident) && contains_bare_f64(ty) {
                        let lead = raw.len() - raw.trim_start().len();
                        found.push(BareField {
                            line: line_of(from + lead),
                            owner: owner.to_string(),
                            field: fname.to_string(),
                        });
                    }
                }
            }
        } else {
            // Enum variants: every field of a `pub enum` is public.
            for (from, to) in split_params(bytes, k + 1, close - 1) {
                let raw = text.get(from..to).unwrap_or("");
                let piece = strip_leading_attrs(raw);
                if piece.is_empty() {
                    continue;
                }
                let pbytes = piece.as_bytes();
                let mut ve = 0usize;
                while pbytes.get(ve).copied().is_some_and(is_ident) {
                    ve += 1;
                }
                let vname = &piece[..ve];
                if vname.is_empty() {
                    continue;
                }
                let vk = skip_ws(pbytes, ve);
                let base_off = from + (raw.len() - raw.trim_start().len());
                if pbytes.get(vk) == Some(&b'{') {
                    if let Some(vclose) = matching_close(pbytes, vk) {
                        for (ff, ft) in split_params(pbytes, vk + 1, vclose - 1) {
                            let fraw = piece.get(ff..ft).unwrap_or("");
                            let fpiece = strip_leading_attrs(fraw);
                            if let Some((fname, ty)) = fpiece.split_once(':') {
                                let fname = fname.trim();
                                if !fname.is_empty() && contains_bare_f64(ty) {
                                    found.push(BareField {
                                        line: line_of(base_off + ff),
                                        owner: owner.to_string(),
                                        field: format!("{vname}.{fname}"),
                                    });
                                }
                            }
                        }
                    }
                } else if pbytes.get(vk) == Some(&b'(')
                    && let Some(vclose) = matching_close(pbytes, vk)
                {
                    for (idx, (ff, ft)) in split_params(pbytes, vk + 1, vclose - 1)
                        .into_iter()
                        .enumerate()
                    {
                        let fraw = piece.get(ff..ft).unwrap_or("");
                        let fty = strip_leading_attrs(fraw).trim();
                        if !fty.is_empty() && contains_bare_f64(fty) {
                            found.push(BareField {
                                line: line_of(base_off + ff),
                                owner: owner.to_string(),
                                field: format!("{vname}.{idx}"),
                            });
                        }
                    }
                }
            }
        }
        i = close;
    }
    found
}

/// Parses [`DEBT_PATH`] (`[[debt]]` rows with `crate`, `max_returns`, `max_fields`).
pub fn parse_debt(text: &str) -> Result<Vec<DebtRow>, Vec<String>> {
    let doc = parse_subset(text).map_err(|e| vec![format!("{DEBT_PATH}: {e}")])?;
    let mut errors = Vec::new();
    if let Some(f) = doc.top.first() {
        errors.push(format!(
            "{DEBT_PATH}:{}: top-level key `{}`; only [[debt]] rows are read",
            f.line, f.key
        ));
    }
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    for row in &doc.rows {
        if row.table != "debt" {
            errors.push(format!(
                "{DEBT_PATH}:{}: unknown table [[{}]]",
                row.line, row.table
            ));
            continue;
        }
        if let Some(extra) = row
            .fields
            .iter()
            .find(|f| !DEBT_FIELDS.contains(&f.key.as_str()))
        {
            errors.push(format!(
                "{DEBT_PATH}:{}: unknown field `{}`",
                extra.line, extra.key
            ));
            continue;
        }
        let krate = match row.get("crate").map(|f| &f.value) {
            Some(TomlValue::Str(s)) if !s.trim().is_empty() => s.clone(),
            _ => {
                errors.push(format!(
                    "{DEBT_PATH}:{}: `crate` must be a non-empty string",
                    row.line
                ));
                continue;
            }
        };
        let get_nonneg = |key: &str| -> Result<usize, String> {
            match row.get(key).map(|f| &f.value) {
                Some(TomlValue::Int(v)) if *v >= 0 => usize::try_from(*v)
                    .map_err(|_| format!("{DEBT_PATH}:{}: `{key}` overflows usize", row.line)),
                _ => Err(format!(
                    "{DEBT_PATH}:{}: `{key}` must be a non-negative integer",
                    row.line
                )),
            }
        };
        let (max_returns, max_fields) = match (get_nonneg("max_returns"), get_nonneg("max_fields"))
        {
            (Ok(r), Ok(f)) => (r, f),
            (Err(e1), Err(e2)) => {
                errors.push(e1);
                errors.push(e2);
                continue;
            }
            (Err(e), _) | (_, Err(e)) => {
                errors.push(e);
                continue;
            }
        };
        if !seen.insert(krate.clone()) {
            errors.push(format!(
                "{DEBT_PATH}:{}: duplicate debt row for `{krate}`",
                row.line
            ));
            continue;
        }
        rows.push(DebtRow {
            line: row.line,
            krate,
            max_returns,
            max_fields,
        });
    }
    if errors.is_empty() {
        Ok(rows)
    } else {
        Err(errors)
    }
}

/// Checks observed per-crate bare `f64` return and field counts against [`DEBT_PATH`] ceilings.
/// Any crate exceeding its recorded ceiling (or unlisted with > 0) returns a hard error.
#[must_use]
pub fn evaluate_debt(observed: &BTreeMap<String, DebtCounts>, rows: &[DebtRow]) -> Vec<String> {
    let ceilings: BTreeMap<&str, &DebtRow> = rows.iter().map(|r| (r.krate.as_str(), r)).collect();
    let mut errors = Vec::new();
    for (krate, counts) in observed {
        let (max_r, max_f) = ceilings
            .get(krate.as_str())
            .map_or((0, 0), |r| (r.max_returns, r.max_fields));
        if counts.returns > max_r || counts.fields > max_f {
            errors.push(format!(
                "crates/{krate}: L-6 baseline ratchet exceeded — observed {} bare f64 pub fn return(s) (max {max_r}), {} bare f64 pub struct/enum field(s) (max {max_f}); wrap new quantities in fmine-units or Claim<T> instead of raising {DEBT_PATH}",
                counts.returns, counts.fields
            ));
        }
    }
    for row in rows {
        if row.max_returns == 0 && row.max_fields == 0 {
            errors.push(format!(
                "{DEBT_PATH}:{}: `{}` has 0/0 ceiling; remove retired row",
                row.line, row.krate
            ));
        } else if !observed.contains_key(&row.krate) {
            errors.push(format!(
                "{DEBT_PATH}:{}: `{}` is not a scanned K/E crate; remove stale row",
                row.line, row.krate
            ));
        }
    }
    errors
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    i
}

/// The byte just past the bracket that closes the one at `open`, counting `()`, `[]`, `{}` and `<>`. A `>` after
/// `-` (an arrow) closes nothing.
fn matching_close(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (i, &b) in bytes.iter().enumerate().skip(open) {
        match b {
            b'(' | b'[' | b'{' | b'<' => depth += 1,
            b'>' if i > 0 && bytes.get(i - 1) == Some(&b'-') => {}
            b')' | b']' | b'}' | b'>' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// The start offsets of the depth-0 pieces between `start` and `end`, split at commas.
fn split_params(bytes: &[u8], start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut pieces = Vec::new();
    let (mut depth, mut from) = (0_usize, start);
    for i in start..end {
        match bytes.get(i) {
            Some(b'(' | b'[' | b'{' | b'<') => depth += 1,
            Some(b'>') if i > 0 && bytes.get(i - 1) == Some(&b'-') => {}
            Some(b')' | b']' | b'}' | b'>') => depth = depth.saturating_sub(1),
            Some(b',') if depth == 0 => {
                pieces.push((from, i));
                from = i + 1;
            }
            _ => {}
        }
    }
    pieces.push((from, end));
    pieces
}

/// Every parameter typed exactly `f64` in a `pub fn` (also `pub const`, `async` or `unsafe fn`) of `prod_code`.
#[must_use]
pub fn bare_f64_params(prod_code: &str) -> Vec<BareParam> {
    let text = without_line_comments(prod_code);
    let bytes = text.as_bytes();
    let line_of = |at: usize| text.get(..at).map_or(1, |s| s.matches('\n').count() + 1);
    let mut found = Vec::new();
    let mut i = 0;
    while let Some(off) = text.get(i..).and_then(|s| s.find("pub")) {
        let at = i + off;
        i = at + 3;
        if at > 0 && bytes.get(at - 1).copied().is_some_and(is_ident) {
            continue;
        }
        if !bytes.get(at + 3).is_some_and(u8::is_ascii_whitespace) {
            continue;
        }
        let mut j = skip_ws(bytes, at + 3);
        for qualifier in ["const", "async", "unsafe"] {
            if text.get(j..).is_some_and(|s| s.starts_with(qualifier))
                && bytes
                    .get(j + qualifier.len())
                    .is_some_and(u8::is_ascii_whitespace)
            {
                j = skip_ws(bytes, j + qualifier.len());
            }
        }
        if !(text.get(j..).is_some_and(|s| s.starts_with("fn"))
            && bytes.get(j + 2).is_some_and(u8::is_ascii_whitespace))
        {
            continue;
        }
        let name_start = skip_ws(bytes, j + 2);
        let mut name_end = name_start;
        while bytes.get(name_end).copied().is_some_and(is_ident) {
            name_end += 1;
        }
        let Some(func) = text.get(name_start..name_end).filter(|n| !n.is_empty()) else {
            continue;
        };
        let mut k = skip_ws(bytes, name_end);
        if bytes.get(k) == Some(&b'<') {
            let Some(after) = matching_close(bytes, k) else {
                continue;
            };
            k = skip_ws(bytes, after);
        }
        if bytes.get(k) != Some(&b'(') {
            continue;
        }
        let Some(close) = matching_close(bytes, k) else {
            continue;
        };
        for (from, to) in split_params(bytes, k + 1, close - 1) {
            let Some(piece) = text.get(from..to) else {
                continue;
            };
            let Some((name, ty)) = piece.split_once(':') else {
                continue;
            };
            let name = name.trim();
            let name = name.strip_prefix("mut ").map_or(name, str::trim);
            if ty.trim() == "f64" && !name.is_empty() && name.bytes().all(is_ident) {
                let lead = piece.len() - piece.trim_start().len();
                found.push(BareParam {
                    line: line_of(from + lead),
                    func: func.to_string(),
                    param: name.to_string(),
                });
            }
        }
        i = close;
    }
    found
}

fn row_str<'a>(row: &'a TomlRow, key: &str) -> Result<&'a str, String> {
    match row.get(key).map(|f| &f.value) {
        Some(TomlValue::Str(s)) => Ok(s.as_str()),
        Some(TomlValue::Int(_)) => Err(format!(
            "{ALLOW_PATH}:{}: `{key}` must be a string",
            row.line
        )),
        None => Err(format!(
            "{ALLOW_PATH}:{}: [[allow]] lacks `{key}`",
            row.line
        )),
    }
}

/// Parses [`ALLOW_PATH`]. Every error is reported, each with its line.
pub fn parse_allow(text: &str) -> Result<Vec<AllowRow>, Vec<String>> {
    let doc = parse_subset(text).map_err(|e| vec![format!("{ALLOW_PATH}: {e}")])?;
    let mut errors = Vec::new();
    if let Some(f) = doc.top.first() {
        errors.push(format!(
            "{ALLOW_PATH}:{}: top-level key `{}`; only [[allow]] rows are read",
            f.line, f.key
        ));
    }
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    for row in &doc.rows {
        if row.table != "allow" {
            errors.push(format!(
                "{ALLOW_PATH}:{}: unknown table [[{}]]",
                row.line, row.table
            ));
            continue;
        }
        if let Some(extra) = row
            .fields
            .iter()
            .find(|f| !FIELDS.contains(&f.key.as_str()))
        {
            errors.push(format!(
                "{ALLOW_PATH}:{}: unknown field `{}`",
                extra.line, extra.key
            ));
            continue;
        }
        let fields: Result<Vec<&str>, String> = FIELDS.iter().map(|k| row_str(row, k)).collect();
        let [krate, file, func, params, kind, reason] = match fields.as_deref() {
            Ok(&[a, b, c, d, e, f]) => [a, b, c, d, e, f],
            Ok(_) => continue,
            Err(e) => {
                errors.push(e.clone());
                continue;
            }
        };
        if !KINDS.contains(&kind) {
            errors.push(format!(
                "{ALLOW_PATH}:{}: kind `{kind}` is not `generic` or `debt`",
                row.line
            ));
        }
        if reason.trim().is_empty() {
            errors.push(format!("{ALLOW_PATH}:{}: empty reason", row.line));
        }
        let params: Vec<String> = params
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
        if params.is_empty() {
            errors.push(format!("{ALLOW_PATH}:{}: no params", row.line));
        }
        for p in &params {
            if !seen.insert((
                krate.to_string(),
                file.to_string(),
                func.to_string(),
                p.clone(),
            )) {
                errors.push(format!(
                    "{ALLOW_PATH}:{}: `{krate}` {file} `{func}({p})` is listed twice",
                    row.line
                ));
            }
        }
        rows.push(AllowRow {
            line: row.line,
            krate: krate.to_string(),
            file: file.to_string(),
            func: func.to_string(),
            params,
            kind: kind.to_string(),
            reason: reason.to_string(),
        });
    }
    if errors.is_empty() {
        Ok(rows)
    } else {
        Err(errors)
    }
}

/// Every site no row excuses, and every row parameter that matches no site.
#[must_use]
pub fn evaluate(sites: &[Site], rows: &[AllowRow]) -> Vec<String> {
    let allowed = |s: &Site| {
        rows.iter().any(|r| {
            r.krate == s.krate
                && r.file == s.file
                && r.func == s.bare.func
                && r.params.contains(&s.bare.param)
        })
    };
    let mut errors: Vec<String> = sites
        .iter()
        .filter(|s| !allowed(s))
        .map(|s| {
            format!(
                "crates/{}/{}:{}: `{}: f64` in K/E public fn `{}` (L-6): take a typed quantity (fmine-units) or a \
                 Claim; only a dimensionless or unit-generic value may get a `generic` row in {ALLOW_PATH}",
                s.krate, s.file, s.bare.line, s.bare.param, s.bare.func
            )
        })
        .collect();
    for r in rows {
        for p in &r.params {
            let hit = sites.iter().any(|s| {
                s.krate == r.krate
                    && s.file == r.file
                    && s.bare.func == r.func
                    && &s.bare.param == p
            });
            if !hit {
                errors.push(format!(
                    "{ALLOW_PATH}:{}: crates/{}/{} has no `pub fn {}` with a bare `{p}: f64`; remove it from the row",
                    r.line, r.krate, r.file, r.func
                ));
            }
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(code: &str) -> Vec<(usize, String, String)> {
        bare_f64_params(code)
            .into_iter()
            .map(|b| (b.line, b.func, b.param))
            .collect()
    }

    fn site(krate: &str, file: &str, func: &str, param: &str) -> Site {
        Site {
            krate: krate.to_string(),
            file: file.to_string(),
            bare: BareParam {
                line: 1,
                func: func.to_string(),
                param: param.to_string(),
            },
        }
    }

    #[test]
    fn test_l6_any_bare_f64_parameter_fails_on_one_line_or_several() {
        assert_eq!(
            names("pub fn f(tonnes: f64) -> f64 { tonnes }"),
            [(1, "f".to_string(), "tonnes".to_string())]
        );
        assert_eq!(
            names(
                "impl A {\n    pub fn g(\n        &self,\n        grade: f64,\n        n: usize,\n    ) {}\n}"
            ),
            [(4, "g".to_string(), "grade".to_string())]
        );
        assert_eq!(
            names("pub const fn h(mut x: f64, y: f64) {}\npub async fn k(z: f64) {}"),
            [
                (1, "h".to_string(), "x".to_string()),
                (1, "h".to_string(), "y".to_string()),
                (2, "k".to_string(), "z".to_string()),
            ]
        );
        assert_eq!(
            names(
                "pub fn solve<F: FnMut(f64) -> f64>(cost: f64, f: F) -> f64 where F: Fn(f64) -> f64 { 0.0 }"
            ),
            [(1, "solve".to_string(), "cost".to_string())]
        );
    }

    #[test]
    fn test_l6_typed_private_and_commented_parameters_pass() {
        let code = "\
/// pub fn doc(x: f64) {}
// pub fn commented(x: f64) {}
pub fn typed(t: Qty<Mass, Dry>, n: usize, v: &[f64], c: Claim<f64>) -> f64 { 0.0 }
pub(crate) fn inner(x: f64) {}
fn private(x: f64) {}
pub fn closure(f: impl Fn(f64) -> f64, pair: (f64, f64)) {}
pub struct S { pub mass: f64 }
let s = \"https://example.org\"; pub fn after(y: f64) {}
";
        assert_eq!(names(code), [(8, "after".to_string(), "y".to_string())]);
    }

    #[test]
    fn test_l6_allow_rows_excuse_their_sites_and_refuse_stale_or_empty_ones() {
        let text = "\
[[allow]]
crate = \"fmine-metrics\"
file = \"src/lib.rs\"
fn = \"compute_geo\"
params = \"gold_koz, copper_mlb\"
kind = \"debt\"
reason = \"gold in koz and copper in Mlb, passed bare (bd-u56b)\"
";
        let rows = parse_allow(text).expect("rows");
        let geo = |p: &str| site("fmine-metrics", "src/lib.rs", "compute_geo", p);
        assert!(evaluate(&[geo("gold_koz"), geo("copper_mlb")], &rows).is_empty());

        // A site no row names fails, naming the file, line and parameter.
        let other = site("fmine-metrics", "src/lib.rs", "compute", "depletion_moz");
        let errs = evaluate(&[geo("gold_koz"), geo("copper_mlb"), other], &rows);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(
            errs[0].starts_with("crates/fmine-metrics/src/lib.rs:1: `depletion_moz: f64`"),
            "{errs:?}"
        );

        // A row parameter that matches no site, or a site in another file, is stale.
        let moved = site("fmine-metrics", "src/geo.rs", "compute_geo", "gold_koz");
        let errs = evaluate(&[moved, geo("copper_mlb")], &rows);
        assert_eq!(errs.len(), 2, "{errs:?}");
        assert!(
            errs.iter()
                .any(|e| e.contains("has no `pub fn compute_geo` with a bare `gold_koz: f64`"))
        );

        // Empty reason, unknown kind, missing field, unknown field and a repeated parameter are refused.
        let bad = text.replace("kind = \"debt\"", "kind = \"later\"").replace(
            "reason = \"gold in koz and copper in Mlb, passed bare (bd-u56b)\"",
            "reason = \" \"",
        );
        let errs = parse_allow(&bad).unwrap_err();
        assert!(errs.iter().any(|e| e.ends_with("empty reason")), "{errs:?}");
        assert!(errs.iter().any(|e| e.contains("kind `later`")), "{errs:?}");
        let errs = parse_allow(&text.replace("file = \"src/lib.rs\"\n", "")).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("lacks `file`")), "{errs:?}");
        let errs = parse_allow(&text.replace("kind = ", "why = ")).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("unknown field `why`")),
            "{errs:?}"
        );
        let errs = parse_allow(&format!("{text}{text}")).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("listed twice")), "{errs:?}");
    }

    #[test]
    fn test_l6_bare_f64_returns_and_struct_enum_fields_detected_and_ratcheted() {
        let code = r#"
/// pub fn doc_ret() -> f64 { 0.0 }
/* pub struct Commented { pub x: f64 } */
pub fn bare_ret() -> f64 { 0.0 }
pub fn res_ret() -> Result<Option<f64>, String> { Ok(None) }
pub fn claim_ret() -> Result<Claim<f64>, String> { unreachable!() }
pub(crate) fn internal_ret() -> f64 { 0.0 }
fn private_ret() -> f64 { 0.0 }
pub fn string_lit() -> &'static str { "pub fn fake() -> f64 {}" }

pub struct Report {
    pub mass: f64,
    pub interval: [f64; 2],
    pub opt: Option<f64>,
    pub claim: Claim<f64>,
    pub(crate) internal: f64,
    private: f64,
}
pub struct TuplePair(pub f64, f64, pub Claim<f64>);
pub enum Mode {
    Numeric { value: f64, safe: Claim<f64> },
    Scalar(Vec<f64>),
    Empty,
}
"#;
        let rets = bare_f64_returns(code);
        assert_eq!(
            rets.iter().map(|r| r.func.as_str()).collect::<Vec<_>>(),
            vec!["bare_ret", "res_ret"],
            "{rets:?}"
        );
        let fields = bare_f64_fields(code);
        assert_eq!(
            fields
                .iter()
                .map(|f| (f.owner.as_str(), f.field.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("Report", "mass"),
                ("Report", "interval"),
                ("Report", "opt"),
                ("TuplePair", "0"),
                ("Mode", "Numeric.value"),
                ("Mode", "Scalar.0"),
            ],
            "{fields:?}"
        );

        let debt_toml = "\
[[debt]]
crate = \"fmine-recon\"
max_returns = 2
max_fields = 6
";
        let rows = parse_debt(debt_toml).expect("valid debt toml");
        let mut obs = BTreeMap::new();
        obs.insert(
            "fmine-recon".to_string(),
            DebtCounts {
                returns: 2,
                fields: 6,
            },
        );
        assert!(evaluate_debt(&obs, &rows).is_empty());

        // Adding one bare `-> f64` return fails.
        obs.insert(
            "fmine-recon".to_string(),
            DebtCounts {
                returns: 3,
                fields: 6,
            },
        );
        let errs = evaluate_debt(&obs, &rows);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("observed 3 bare f64 pub fn return(s) (max 2)"));

        // Adding one bare `pub field: f64` fails.
        obs.insert(
            "fmine-recon".to_string(),
            DebtCounts {
                returns: 2,
                fields: 7,
            },
        );
        let errs = evaluate_debt(&obs, &rows);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("7 bare f64 pub struct/enum field(s) (max 6)"));

        // An unlisted crate introducing bare f64 fails.
        obs.insert(
            "fmine-new".to_string(),
            DebtCounts {
                returns: 0,
                fields: 1,
            },
        );
        let errs = evaluate_debt(&obs, &rows);
        assert!(errs.iter().any(|e| e.contains("crates/fmine-new")));

        // Shrinking below baseline passes cleanly.
        obs.remove("fmine-new");
        obs.insert(
            "fmine-recon".to_string(),
            DebtCounts {
                returns: 1,
                fields: 4,
            },
        );
        assert!(evaluate_debt(&obs, &rows).is_empty());
    }
}
