//! Transcription registries, `registries/transcriptions/<issuer>.toml` (schema `fmine.transcriptions.v1`,
//! bd-plx1).
//!
//! The repository has no PDF reader, so a value printed only in a PDF enters as a transcription. Each reader
//! enters it once, at a locator (document, page, and the table, row and column labels as printed), with the
//! token exactly as printed. A value is accepted only when two or more different readers entered the same
//! locator and agree on the token, the quantity key, unit, basis and period. A disagreement is listed for a
//! third re-read and never resolved here. Every entry names the sha256 of the bytes it was read from, which must
//! be the registered document's: a re-posted document is a new vintage, and its rows are read again.
//!
//! Real rows are held back from the repository pending the owner's decision on OPEN-R7-1 (committing
//! transcribed values): the default path is git-ignored, and the tests use synthetic rows.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::path::Path;

use fmine_core::hash::sha256;

use crate::sources::{DocumentRow, Fields, SourcesError, fail, is_lower_hex64};
use crate::toml_subset::{TomlValue, parse_subset};

/// Legacy schema id: `reader_kind` is optional (validated if present).
pub const TRANSCRIPTIONS_SCHEMA: &str = "fmine.transcriptions.v1";
/// Strict schema id (`bd-bsw3` / `NB-14`): `reader_kind = "human" | "agent"` is mandatory on every row.
pub const TRANSCRIPTIONS_SCHEMA_V2: &str = "fmine.transcriptions.v2";

/// Whether a transcription entry was read by a human analyst/QP or an automated AI agent (`bd-bsw3`, `INV-006`).
///
/// Agent cross-reads are strictly distinct from independent human verification and never upgrade to human provenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReaderKind {
    Human,
    Agent,
}

impl ReaderKind {
    /// Parses `"human"` or `"agent"`; rejects every other string.
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "human" => Ok(Self::Human),
            "agent" => Ok(Self::Agent),
            other => Err(format!(
                "reader_kind {other:?} must be \"human\" or \"agent\""
            )),
        }
    }

    /// Canonical lowercase serialization token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
        }
    }
}

impl fmt::Display for ReaderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Summary of reader provenance at one locator (`INV-006`: agent or untagged rows never promote to human).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReaderProvenance {
    /// At least two distinct readers explicitly tagged `reader_kind = "human"`.
    TwoOrMoreHumans,
    /// Mix of human and agent (or only one human) readers; does not satisfy two-human independence.
    MixedOrSingleHuman,
    /// Every tagged reader at this locator is `reader_kind = "agent"`.
    AgentOnly,
    /// Legacy `v1` rows omitting `reader_kind` (unclassified; never treated as human-verified).
    UnclassifiedLegacy,
}
/// The most decimal places a token may print.
pub const MAX_SCALE: u32 = 18;

/// A printed decimal, `mantissa × 10^−scale`. Its rounding step is `10^−scale`: "6.7" is 67 at scale 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decimal {
    pub mantissa: i128,
    pub scale: u32,
}

/// What a token prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    /// One number.
    Point(Decimal),
    /// A range with `lo ≤ hi`, preserving each endpoint's printed scale.
    Range(Decimal, Decimal),
    /// An inclusive upper bound, without an implied lower bound or probability.
    AtMost(Decimal),
    /// An inclusive lower bound, without an implied upper bound or probability.
    AtLeast(Decimal),
}

/// One number: digits with optional thousands commas and decimal point, negative in parentheses or after a
/// minus sign (`-` or U+2212).
fn parse_number(s: &str) -> Result<Decimal, String> {
    let s = s.trim();
    let (negative, body) =
        if let Some(inner) = s.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
            (true, inner)
        } else if let Some(rest) = s.strip_prefix(['-', '\u{2212}']) {
            (true, rest)
        } else {
            (false, s)
        };
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    let mut groups = int.split(',');
    let first = groups.next().unwrap_or_default();
    let digits = |g: &str| !g.is_empty() && g.bytes().all(|c| c.is_ascii_digit());
    if !digits(first) || !groups.all(|g| first.len() <= 3 && g.len() == 3 && digits(g)) {
        return Err("not a number (digits, thousands commas, one decimal point, sign)".to_string());
    }
    if int.len() > 1 && int.starts_with('0') {
        return Err("a leading zero".to_string());
    }
    if body.contains('.') && !digits(frac) {
        return Err("no digits after the decimal point".to_string());
    }
    let scale = u32::try_from(frac.len()).unwrap_or(u32::MAX);
    if scale > MAX_SCALE {
        return Err(format!("more than {MAX_SCALE} decimal places"));
    }
    let mut mantissa: i128 = 0;
    for c in int.bytes().filter(u8::is_ascii_digit).chain(frac.bytes()) {
        mantissa = mantissa
            .checked_mul(10)
            .and_then(|m| m.checked_add(i128::from(c - b'0')))
            .ok_or_else(|| "too many digits".to_string())?;
    }
    Ok(Decimal {
        mantissa: if negative { -mantissa } else { mantissa },
        scale,
    })
}

/// Parses a token as printed: "(708)" is −708, "6.7" is 67 at scale 1 (step 0.1), "200 - 230" is the range
/// [200, 230]. Inclusive bounds use `<=`, `≤`, `at most`, `>=`, `≥` or `at least`. Strict bounds
/// and qualified estimates remain unsupported; a bound never becomes a point or a finite range.
/// The reason names no value, so it can be logged.
pub fn parse_token(token: &str) -> Result<Token, String> {
    let token = token.trim();
    let bound = |prefixes: [&str; 3]| prefixes.into_iter().find_map(|p| token.strip_prefix(p));
    if let Some(value) = bound(["<=", "≤", "at most "]) {
        return parse_number(value).map(Token::AtMost);
    }
    if let Some(value) = bound([">=", "≥", "at least "]) {
        return parse_number(value).map(Token::AtLeast);
    }
    match token.split_once(" - ").or_else(|| token.split_once('–')) {
        Some((lo, hi)) => parse_range(lo, hi),
        None => parse_number(token).map(Token::Point),
    }
}

fn parse_range(lo: &str, hi: &str) -> Result<Token, String> {
    let (lo, hi) = (parse_number(lo)?, parse_number(hi)?);
    let scale = lo.scale.max(hi.scale);
    let scaled = |d: Decimal| {
        let factor = 10_i128.checked_pow(scale - d.scale)?;
        d.mantissa.checked_mul(factor)
    };
    if scaled(lo).ok_or("too many digits")? > scaled(hi).ok_or("too many digits")? {
        return Err("a range whose low end exceeds its high end".into());
    }
    Ok(Token::Range(lo, hi))
}

/// Interpret a printed token with its declared unit, including currency and percentage signs.
pub fn parse_token_for_unit(token: &str, unit: &str) -> Result<Token, String> {
    let token = token.trim();
    if let ("percent", Some(value)) = (unit, token.strip_suffix('%')) {
        return parse_number(value.trim_end()).map(Token::Point);
    }
    // FACT (bd-bi9f.20). Zaldívar prints "4.80 -5.10". Keep this form specific to unsigned cents.
    if let ("usd_per_lb", Some((lo, hi))) = (unit, token.split_once(" -"))
        && [lo, hi].iter().all(|s| {
            s.starts_with(|c: char| c.is_ascii_digit())
                && s.split_once('.')
                    .is_some_and(|(_, f)| f.len() == 2 && f.bytes().all(|b| b.is_ascii_digit()))
        })
    {
        return parse_range(lo, hi);
    }
    match (unit, token.strip_prefix('$')) {
        ("usd_per_oz" | "usd_per_lb", Some(price)) => match price.split_once(" to $") {
            Some((lo, hi)) => parse_range(lo, hi),
            None => parse_number(price).map(Token::Point),
        },
        _ => parse_token(token),
    }
}

/// Where a value is printed. Cited as `<doc>:p<page>:<table>:<row>/<col>`. Each field's terminating separator
/// is escaped as uppercase percent hex, as are percent signs and ASCII controls.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Locator {
    pub doc: String,
    pub page: u64,
    pub table: String,
    pub row: String,
    pub col: String,
}

impl Locator {
    /// Join a source filename with an already formatted in-document locator.
    #[must_use]
    pub fn format_citation(doc: &str, in_document: &str) -> String {
        format!("{}:{in_document}", escaped_field(doc, Some(':')))
    }
}

impl fmt::Display for Locator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:p{}:{}:{}/{}",
            escaped_field(&self.doc, Some(':')),
            self.page,
            escaped_field(&self.table, Some(':')),
            escaped_field(&self.row, Some('/')),
            escaped_field(&self.col, None)
        )
    }
}

fn escaped_field(value: &str, separator: Option<char>) -> Cow<'_, str> {
    let escape = |ch: char| ch == '%' || ch.is_ascii_control() || separator == Some(ch);
    if !value.contains(escape) {
        return Cow::Borrowed(value);
    }
    let mut encoded = String::with_capacity(value.len());
    for ch in value.chars() {
        if escape(ch) {
            let _ = write!(encoded, "%{:02X}", u32::from(ch));
        } else {
            encoded.push(ch);
        }
    }
    Cow::Owned(encoded)
}

/// One reader's entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryRow {
    pub locator: Locator,
    pub doc_sha256: String,
    /// Exactly as printed.
    pub token: String,
    pub value: Token,
    /// The key of what the value measures (lowercase letters, digits and `_`). Two documents that print the
    /// same quantity share the key; that is what a tie discovery reads.
    pub quantity: String,
    pub unit: String,
    pub basis: String,
    pub period: String,
    /// A role id, never a person's name.
    pub reader: String,
    /// Explicit provenance distinguishing human from automated agent readers (`bd-bsw3`, `INV-006`).
    /// Mandatory under [`TRANSCRIPTIONS_SCHEMA_V2`]; optional (validated if supplied) under [`TRANSCRIPTIONS_SCHEMA`].
    pub reader_kind: Option<ReaderKind>,
    pub line: usize,
}

/// A checked transcription registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptionRegistry {
    pub issuer: String,
    /// In file order.
    pub entries: Vec<EntryRow>,
}

impl TranscriptionRegistry {
    /// Classifies reader provenance for `locator` without promoting agent or legacy untagged rows (`INV-006`).
    #[must_use]
    pub fn provenance_for_locator(&self, locator: &Locator) -> ReaderProvenance {
        let mut human_readers: BTreeSet<&str> = BTreeSet::new();
        let mut has_agent = false;
        let mut has_unclassified = false;
        for entry in self.entries.iter().filter(|e| &e.locator == locator) {
            match entry.reader_kind {
                Some(ReaderKind::Human) => {
                    human_readers.insert(entry.reader.as_str());
                }
                Some(ReaderKind::Agent) => has_agent = true,
                None => has_unclassified = true,
            }
        }
        if human_readers.len() >= 2 {
            ReaderProvenance::TwoOrMoreHumans
        } else if !human_readers.is_empty() {
            ReaderProvenance::MixedOrSingleHuman
        } else if has_agent && !has_unclassified {
            ReaderProvenance::AgentOnly
        } else {
            ReaderProvenance::UnclassifiedLegacy
        }
    }

    /// True iff at least two distinct readers explicitly tagged `reader_kind = "human"` entered `locator`.
    #[must_use]
    pub fn has_two_independent_humans(&self, locator: &Locator) -> bool {
        self.provenance_for_locator(locator) == ReaderProvenance::TwoOrMoreHumans
    }
}

fn is_key(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
}

/// Parses and checks a transcription registry for `issuer` against its registered documents.
pub fn parse_transcriptions(
    text: &str,
    issuer: &str,
    documents: &[DocumentRow],
) -> Result<TranscriptionRegistry, SourcesError> {
    parse_transcriptions_in_period(text, issuer, documents, None, false)
}

/// Checks every row while allowing a quantity to recur in distinct explicitly named periods.
/// Each reader may still enter that quantity only once per document and period. No rows or readers
/// are selected away; use [`agree_all_periods`] to keep the same period boundary during agreement.
pub fn parse_transcriptions_all_periods(
    text: &str,
    issuer: &str,
    documents: &[DocumentRow],
) -> Result<TranscriptionRegistry, SourcesError> {
    parse_transcriptions_in_period(text, issuer, documents, None, true)
}

/// Checks all registry rows, then selects one period before checking quantity uniqueness.
/// Selection retains every reader at a matching locator, including a reader who disagrees about
/// the period. Distinct comparative columns can coexist without supplying missing current values.
pub fn parse_transcriptions_for_period(
    text: &str,
    issuer: &str,
    documents: &[DocumentRow],
    period: &str,
) -> Result<TranscriptionRegistry, SourcesError> {
    if period.trim().is_empty() {
        return fail(0, "transcription period selection must be nonempty");
    }
    parse_transcriptions_in_period(text, issuer, documents, Some(period), false)
}

fn parse_transcriptions_in_period(
    text: &str,
    issuer: &str,
    documents: &[DocumentRow],
    selected_period: Option<&str>,
    independent_periods: bool,
) -> Result<TranscriptionRegistry, SourcesError> {
    let doc = parse_subset(text)?;
    let top = Fields {
        fields: &doc.top,
        line: 0,
        what: "the top level".to_string(),
    };
    top.only(&["schema", "issuer"])?;
    let (schema, schema_line) = top.string("schema")?;
    let require_reader_kind = match schema.as_str() {
        TRANSCRIPTIONS_SCHEMA => false,
        TRANSCRIPTIONS_SCHEMA_V2 => true,
        _ => {
            return fail(
                schema_line,
                format!(
                    "schema {schema:?} is not {TRANSCRIPTIONS_SCHEMA:?} or {TRANSCRIPTIONS_SCHEMA_V2:?}"
                ),
            );
        }
    };
    let (named, issuer_line) = top.string("issuer")?;
    if named != issuer {
        return fail(
            issuer_line,
            format!("issuer {named:?} is not the sources registry's {issuer:?}"),
        );
    }
    let mut entries: Vec<EntryRow> = Vec::new();
    let mut reader_kinds: BTreeMap<String, ReaderKind> = BTreeMap::new();
    for row in &doc.rows {
        if row.table != "entry" {
            return fail(row.line, format!("unknown table [[{}]]", row.table));
        }
        let f = Fields::of_row(row);
        f.only(&[
            "doc",
            "doc_sha256",
            "page",
            "table",
            "row",
            "col",
            "token",
            "quantity",
            "unit",
            "basis",
            "period",
            "reader",
            "reader_kind",
        ])?;
        let reader_kind = match row.get("reader_kind") {
            Some(field) => match &field.value {
                TomlValue::Str(raw) => match ReaderKind::parse(raw) {
                    Ok(kind) => Some(kind),
                    Err(reason) => return fail(field.line, reason),
                },
                TomlValue::Int(_) => {
                    return fail(
                        field.line,
                        "reader_kind must be a string (\"human\" or \"agent\")",
                    );
                }
            },
            None if require_reader_kind => {
                return fail(
                    row.line,
                    "missing required field \"reader_kind\" (\"human\" or \"agent\") under fmine.transcriptions.v2",
                );
            }
            None => None,
        };
        let (doc_name, doc_line) = f.string("doc")?;
        let (doc_sha256, sha_line) = f.string("doc_sha256")?;
        let (page, page_line) = f.positive_int("page")?;
        let (token, token_line) = f.string("token")?;
        let (quantity, quantity_line) = f.string("quantity")?;
        let (period, _) = f.string("period")?;
        let (reader, reader_line) = f.string("reader")?;
        let Some(registered) = documents.iter().find(|d| d.file == doc_name) else {
            return fail(
                doc_line,
                format!("doc {doc_name:?} is not a registered [[document]]"),
            );
        };
        if !is_lower_hex64(&doc_sha256) {
            return fail(sha_line, "doc_sha256 must be 64 lowercase hex characters");
        }
        if doc_sha256 != registered.sha256 {
            return fail(
                sha_line,
                format!(
                    "doc_sha256 is not the registered digest of {doc_name:?}: the entry was read from other bytes"
                ),
            );
        }
        if page > registered.pages {
            return fail(
                page_line,
                format!(
                    "page {page} is past {doc_name:?}'s {} pages",
                    registered.pages
                ),
            );
        }
        let (unit, _) = f.string("unit")?;
        let value = parse_token_for_unit(&token, &unit).map_err(|why| SourcesError {
            line: token_line,
            reason: format!("token: {why}"),
        })?;
        if !is_key(&quantity) || quantity.contains('-') {
            return fail(
                quantity_line,
                format!("quantity {quantity:?} must be lowercase letters, digits or _"),
            );
        }
        if !is_key(&reader) {
            return fail(
                reader_line,
                format!("reader {reader:?} must be a role id (lowercase letters, digits, _ or -)"),
            );
        }
        if let Some(kind) = reader_kind
            && let Some(&prev) = reader_kinds.get(&reader)
            && prev != kind
        {
            return fail(
                reader_line,
                format!(
                    "reader {reader:?} declared conflicting reader_kind {kind:?} (previously {prev:?})"
                ),
            );
        }
        if let Some(kind) = reader_kind {
            reader_kinds.insert(reader.clone(), kind);
        }
        let locator = Locator {
            doc: doc_name,
            page,
            table: f.string("table")?.0,
            row: f.string("row")?.0,
            col: f.string("col")?.0,
        };
        if entries
            .iter()
            .any(|e| e.reader == reader && e.locator == locator)
        {
            return fail(row.line, format!("{reader} enters {locator} twice"));
        }
        if selected_period.is_none()
            && entries.iter().any(|e| {
                e.reader == reader
                    && e.locator.doc == locator.doc
                    && e.quantity == quantity
                    && (!independent_periods || e.period == period)
            })
        {
            return fail(
                quantity_line,
                format!(
                    "{reader} enters quantity {quantity:?} twice in {:?}",
                    locator.doc
                ),
            );
        }
        entries.push(EntryRow {
            locator,
            doc_sha256,
            token,
            value,
            quantity,
            unit,
            basis: f.string("basis")?.0,
            period,
            reader,
            reader_kind,
            line: row.line,
        });
    }
    if let Some(period) = selected_period {
        let locators: BTreeSet<Locator> = entries
            .iter()
            .filter(|entry| entry.period == period)
            .map(|entry| entry.locator.clone())
            .collect();
        entries.retain(|entry| locators.contains(&entry.locator));
        let mut seen = BTreeSet::new();
        for entry in &entries {
            if !seen.insert((&entry.reader, &entry.locator.doc, &entry.quantity)) {
                return fail(
                    entry.line,
                    format!(
                        "{} enters quantity {:?} twice in {:?} within selected period {period:?}",
                        entry.reader, entry.quantity, entry.locator.doc
                    ),
                );
            }
        }
    }
    Ok(TranscriptionRegistry {
        issuer: issuer.to_string(),
        entries,
    })
}

/// Reads and checks a transcription registry file.
pub fn load_transcriptions(
    path: &Path,
    issuer: &str,
    documents: &[DocumentRow],
) -> Result<TranscriptionRegistry, SourcesError> {
    load_required_transcriptions(path, issuer, documents, None)
}

/// Reads a registry using the complete validation and locator-preserving period selection above.
pub fn load_transcriptions_for_period(
    path: &Path,
    issuer: &str,
    documents: &[DocumentRow],
    period: &str,
) -> Result<TranscriptionRegistry, SourcesError> {
    load_required_transcriptions(path, issuer, documents, Some(period))
}

fn load_required_transcriptions(
    path: &Path,
    issuer: &str,
    documents: &[DocumentRow],
    period: Option<&str>,
) -> Result<TranscriptionRegistry, SourcesError> {
    load_optional_transcriptions(path, issuer, documents, period)?.ok_or_else(|| SourcesError {
        line: 0,
        reason: format!("cannot read {}: file not found", path.display()),
    })
}

/// Loads a regular registry file or a link to one. Only an absent entry is optional.
/// Errors locating a present entry or following a link retain the unusable path.
pub fn load_optional_transcriptions(
    path: &Path,
    issuer: &str,
    documents: &[DocumentRow],
    period: Option<&str>,
) -> Result<Option<TranscriptionRegistry>, SourcesError> {
    load_optional_with_periods(path, issuer, documents, period, false)
}

/// Loads all comparative periods without relaxing per-locator or within-period uniqueness.
pub fn load_optional_transcriptions_all_periods(
    path: &Path,
    issuer: &str,
    documents: &[DocumentRow],
) -> Result<Option<TranscriptionRegistry>, SourcesError> {
    load_optional_with_periods(path, issuer, documents, None, true)
}

fn load_optional_with_periods(
    path: &Path,
    issuer: &str,
    documents: &[DocumentRow],
    period: Option<&str>,
    independent_periods: bool,
) -> Result<Option<TranscriptionRegistry>, SourcesError> {
    let cannot_read = |error: std::io::Error| SourcesError {
        line: 0,
        reason: format!("cannot read {}: {error}", path.display()),
    };
    let metadata = match path.symlink_metadata() {
        Ok(metadata) if metadata.is_symlink() => path.metadata().map_err(cannot_read)?,
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(cannot_read(error)),
    };
    if !metadata.is_file() {
        return fail(
            0,
            format!("cannot read {}: expected a regular file", path.display()),
        );
    }
    let text = std::fs::read_to_string(path).map_err(cannot_read)?;
    match (period, independent_periods) {
        (Some(period), _) => parse_transcriptions_for_period(&text, issuer, documents, period),
        (None, true) => parse_transcriptions_all_periods(&text, issuer, documents),
        (None, false) => parse_transcriptions(&text, issuer, documents),
    }
    .map(Some)
}

/// A value two or more readers agree on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    pub locator: Locator,
    pub doc_sha256: String,
    pub token: String,
    pub value: Token,
    pub quantity: String,
    pub unit: String,
    pub basis: String,
    pub period: String,
    /// Sorted.
    pub readers: Vec<String>,
}

impl Accepted {
    /// Recheck the exact token under the same unit rules used at ingestion.
    pub fn reparse(&self) -> Result<Token, String> {
        parse_token_for_unit(&self.token, &self.unit)
    }
}

/// Readers who entered one locator differently: the fields that differ, by name (never their values).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disagreement {
    pub locator: Locator,
    pub readers: Vec<String>,
    pub fields: Vec<&'static str>,
}

/// The two-reader check over a registry.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Agreement {
    /// In locator order.
    pub accepted: Vec<Accepted>,
    /// Locators only one reader has entered so far, with that reader.
    pub single_reader: Vec<(Locator, String)>,
    pub disagreements: Vec<Disagreement>,
    /// One quantity agreed at two locators of one document: `(doc, quantity, locators)`. Neither is accepted.
    /// With [`agree_all_periods`], a clash requires the same explicitly named period as well.
    pub quantity_clashes: Vec<(String, String, Vec<Locator>)>,
    /// Every quantity named by any reader at a rejected locator. No raw tokens are retained here.
    /// Missing metadata remains unknown, including for manually constructed legacy agreements.
    pub rejected_quantities: BTreeMap<Locator, BTreeSet<String>>,
}

impl Agreement {
    /// sha256 over `"{locator}\t{doc_sha256}\t{token}\t{quantity}\t{unit}\t{basis}\t{period}\n"` for every
    /// accepted value in locator order. Percent signs and ASCII controls in metadata are escaped within
    /// their fields. Readers are left out, so a third reader who agrees reproduces it.
    #[must_use]
    pub fn digest(&self) -> String {
        let mut lines = String::new();
        for a in &self.accepted {
            let _ = writeln!(
                lines,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                a.locator,
                escaped_field(&a.doc_sha256, None),
                escaped_field(&a.token, None),
                escaped_field(&a.quantity, None),
                escaped_field(&a.unit, None),
                escaped_field(&a.basis, None),
                escaped_field(&a.period, None)
            );
        }
        sha256(lines.as_bytes()).to_hex()
    }

    /// Whether every entered locator is accepted or still waits for its second reader.
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        self.disagreements.is_empty() && self.quantity_clashes.is_empty()
    }

    /// Accepted quantities with competing pending locations in the same document, in stable order.
    /// Missing rejection metadata leaves the pending identity unknown and conservatively competing.
    /// An unrelated pending quantity does not invalidate an otherwise agreed value.
    #[must_use]
    pub fn accepted_pending_clashes(&self) -> Vec<String> {
        let mut clashes = BTreeSet::new();
        for (at, reader) in &self.single_reader {
            let quantities = self.rejected_quantities.get(at);
            let unknown = quantities.is_none_or(BTreeSet::is_empty);
            for accepted in &self.accepted {
                if accepted.locator.doc == at.doc
                    && (unknown || quantities.is_some_and(|q| q.contains(&accepted.quantity)))
                {
                    clashes.insert(format!(
                        "quantity {}: accepted at {}; pending at {at} by {reader}{}",
                        accepted.quantity,
                        accepted.locator,
                        if unknown {
                            " (quantity identity unknown)"
                        } else {
                            ""
                        },
                    ));
                }
            }
        }
        clashes.into_iter().collect()
    }

    /// Whether this quantity namespace has no pending or conflicting readings. Every reader's identity
    /// participates: disagreement about whether a quantity is guidance cannot move it outside this gate.
    /// Unknown or incomplete rejection metadata fails closed. An empty prefix covers every quantity.
    #[must_use]
    pub fn is_complete_for_prefix(&self, prefix: &str) -> bool {
        let rejected: BTreeSet<&Locator> = self
            .single_reader
            .iter()
            .map(|(at, _)| at)
            .chain(self.disagreements.iter().map(|d| &d.locator))
            .chain(self.quantity_clashes.iter().flat_map(|(_, _, at)| at))
            .collect();
        if rejected.len() != self.rejected_quantities.len() {
            return false;
        }
        for (doc, quantity, locators) in &self.quantity_clashes {
            if locators.is_empty()
                || locators.iter().any(|at| {
                    at.doc != *doc
                        || self
                            .rejected_quantities
                            .get(at)
                            .is_none_or(|quantities| !quantities.contains(quantity))
                })
            {
                return false;
            }
        }
        rejected.into_iter().all(|at| {
            self.rejected_quantities.get(at).is_some_and(|quantities| {
                !quantities.is_empty()
                    && quantities.iter().all(|quantity| {
                        is_key(quantity) && !quantity.contains('-') && !quantity.starts_with(prefix)
                    })
            })
        })
    }
}

/// Groups entries by locator and accepts those that two or more readers entered alike.
#[must_use]
pub fn agree(registry: &TranscriptionRegistry) -> Agreement {
    agree_with_periods(registry, false)
}

/// Accepts comparative columns independently, while keeping every reader at a locator together.
/// A period disagreement at one locator still refuses; this does not select a preferred year or reader.
#[must_use]
pub fn agree_all_periods(registry: &TranscriptionRegistry) -> Agreement {
    agree_with_periods(registry, true)
}

fn agree_with_periods(registry: &TranscriptionRegistry, independent_periods: bool) -> Agreement {
    let mut by_locator: BTreeMap<&Locator, Vec<&EntryRow>> = BTreeMap::new();
    for e in &registry.entries {
        by_locator.entry(&e.locator).or_default().push(e);
    }
    let mut out = Agreement::default();
    for (locator, entries) in by_locator {
        let mut readers: Vec<String> = entries.iter().map(|e| e.reader.clone()).collect();
        readers.sort();
        let [first, rest @ ..] = entries.as_slice() else {
            continue;
        };
        if rest.is_empty() {
            out.single_reader
                .push((locator.clone(), first.reader.clone()));
            continue;
        }
        let mut fields = Vec::new();
        for (name, get) in [
            (
                "token",
                (|e: &EntryRow| e.token.clone()) as fn(&EntryRow) -> String,
            ),
            ("quantity", |e| e.quantity.clone()),
            ("unit", |e| e.unit.clone()),
            ("basis", |e| e.basis.clone()),
            ("period", |e| e.period.clone()),
        ] {
            if rest.iter().any(|e| get(e) != get(first)) {
                fields.push(name);
            }
        }
        if fields.is_empty() {
            out.accepted.push(Accepted {
                locator: locator.clone(),
                doc_sha256: first.doc_sha256.clone(),
                token: first.token.clone(),
                value: first.value,
                quantity: first.quantity.clone(),
                unit: first.unit.clone(),
                basis: first.basis.clone(),
                period: first.period.clone(),
                readers,
            });
        } else {
            out.disagreements.push(Disagreement {
                locator: locator.clone(),
                readers,
                fields,
            });
        }
    }
    let mut seen: BTreeMap<(String, String, Option<String>), Vec<Locator>> = BTreeMap::new();
    for a in &out.accepted {
        seen.entry((
            a.locator.doc.clone(),
            a.quantity.clone(),
            independent_periods.then(|| a.period.clone()),
        ))
        .or_default()
        .push(a.locator.clone());
    }
    for ((doc, quantity, period), locators) in seen {
        if locators.len() > 1 {
            out.accepted.retain(|a| {
                !(a.locator.doc == doc
                    && a.quantity == quantity
                    && period.as_ref().is_none_or(|period| a.period == *period))
            });
            out.quantity_clashes.push((doc, quantity, locators));
        }
    }
    let rejected: BTreeSet<Locator> = out
        .single_reader
        .iter()
        .map(|(at, _)| at.clone())
        .chain(out.disagreements.iter().map(|d| d.locator.clone()))
        .chain(
            out.quantity_clashes
                .iter()
                .flat_map(|(_, _, at)| at.iter().cloned()),
        )
        .collect();
    for entry in &registry.entries {
        if rejected.contains(&entry.locator) {
            out.rejected_quantities
                .entry(entry.locator.clone())
                .or_default()
                .insert(entry.quantity.clone());
        }
    }
    out
}

include!("../../xtask/testdata/registry_transcriptions_unit_tests.rs");
