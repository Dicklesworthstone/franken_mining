//! Label-anchored `.xlsx` workbook and worksheet extractor (`BD-057`, `BD-271`, `G-BULL-1`, `G-BULL-2`).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use fmine_core::anchor::SourceAnchor;
use fmine_core::hash::sha256;

use crate::IoError;
use crate::numfmt::{self, DisplayRefusal, Displayed};
use crate::styles::{NumberFormat, Styles, decimal_is_non_integer, parse_styles_with_theme};
use crate::zip_inflate::{read_zip_entries, write_stored_zip};

/// Typed cell value preserving the distinction between `0.0`, `Placeholder` (`"-"`/`"N/A"`),
/// and `FormulaError` (`"#REF!"`) (`G-BULL-1`, `G-BULL-2`, `BD-057`).
#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    /// Clean numeric scalar.
    Number(f64),
    /// Explicit disclosure placeholder (`"-"`, `"–"`, `"—"`, `"N/A"`, `"n/a"`), with the token exactly as stored,
    /// surrounding whitespace included (`"— "` and `"—"` stay distinct).
    Placeholder(String),
    /// Spreadsheet formula error (`"#REF!"`, `"#DIV/0!"`, `"#VALUE!"`, `"#N/A"`).
    FormulaError(String),
    /// Non-empty text label or header.
    Text(String),
}

impl CellValue {
    /// Returns `Some(f64)` if and only if this cell is `CellValue::Number`.
    #[must_use]
    pub const fn as_number(&self) -> Option<f64> {
        match *self {
            Self::Number(v) => Some(v),
            _ => None,
        }
    }

    /// Returns `Some(&str)` if this cell is `Text`.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

/// Single extracted worksheet cell with 1-based `(row, col)` and Excel `cell_ref` (`"N14"`).
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedCell {
    pub cell_ref: String,
    pub row: u32,
    pub col: u32,
    pub value: CellValue,
    pub formula: Option<String>,
    /// For a `CellValue::Number`, the value's text exactly as stored in `<v>` (surrounding whitespace removed),
    /// e.g. `"0"`, `"2026"` or `"1.25"`; `None` for every other kind. Readers that must tell an integer-typed
    /// cell from a float-typed one, or report the printed token, use this instead of re-formatting the `f64`.
    pub number_text: Option<String>,
    /// The cell's `s` attribute (an index into `cellXfs`), if it has one (bd-jg43.1).
    pub style: Option<u32>,
    /// The number format the style resolves to; built-in 0 (General) when the workbook has no styles part.
    pub format: NumberFormat,
}

/// Numeric cells of one number format in `Workbook::format_census`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FormatCount {
    pub numeric: usize,
    /// Numeric cells whose stored decimal text is not an integer (decided exactly, never on the `f64`).
    pub non_integer: usize,
}

impl ExtractedCell {
    /// For a numeric cell, its displayed value under its number format, or why it has none (bd-jg43.2);
    /// `None` for every other kind.
    #[must_use]
    pub fn displayed(&self) -> Option<Result<Displayed, DisplayRefusal>> {
        let CellValue::Number(_) = self.value else {
            return None;
        };
        Some(match &self.number_text {
            Some(raw) => numfmt::display(raw, &self.format),
            None => Err(DisplayRefusal {
                code: numfmt::BAD_STORED_TEXT,
                reason: "numeric cell without stored text".to_string(),
            }),
        })
    }
}

/// Displayed values over the visible sheets (bd-jg43.2): the digest of every numeric cell's displayed text and
/// how the cells divide into shown numbers, zero tokens and refusals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayedCensus {
    /// SHA-256 over `"{sheet}\t{cell_ref}\t{text}\n"` for every numeric cell, in `CellCensus::numeric_digest`'s
    /// order. `text` is `Displayed::text` or `REFUSED:<code>`.
    pub digest: [u8; 32],
    pub shown: usize,
    pub token: usize,
    pub refused: usize,
    /// Each refusal as `"{sheet}!{cell_ref}: {code}: {reason}"`; the reason names the format code.
    pub refusals: Vec<String>,
}

/// Item quarantined by `G-BULL-1` (`BD-271`) during workbook ingestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuarantineItem {
    /// Hidden or veryHidden worksheet (e.g. external-link scratch tab).
    HiddenSheet { sheet_name: String, state: String },
    /// Broken formula cell (`#REF!`, `#VALUE!`, `#DIV/0!`).
    FormulaErrorCell {
        sheet_name: String,
        cell_ref: String,
        error_token: String,
    },
}

/// Extracted visible worksheet from an `.xlsx` workbook.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub name: String,
    pub cells_by_coord: BTreeMap<(u32, u32), ExtractedCell>,
}

impl Sheet {
    /// Looks up a cell by 1-based `(row, col)`.
    #[must_use]
    pub fn cell(&self, row: u32, col: u32) -> Option<&ExtractedCell> {
        self.cells_by_coord.get(&(row, col))
    }

    /// Returns all cells on 1-based `row` ordered by ascending column.
    #[must_use]
    pub fn row_cells(&self, row: u32) -> Vec<&ExtractedCell> {
        self.cells_by_coord
            .range((row, 0)..=(row, u32::MAX))
            .map(|(_, c)| c)
            .collect()
    }

    /// Finds all 1-based row numbers whose text cells in columns `1..=4` match `needle` (case-insensitive substring).
    #[must_use]
    pub fn find_rows_by_label(&self, needle: &str) -> Vec<u32> {
        let needle_lower = needle.to_ascii_lowercase();
        let mut rows = Vec::new();
        for (&(r, c), cell) in &self.cells_by_coord {
            if c <= 4
                && let CellValue::Text(t) = &cell.value
                && t.to_ascii_lowercase().contains(&needle_lower)
                && !rows.contains(&r)
            {
                rows.push(r);
            }
        }
        rows
    }
}

/// Extracted `.xlsx` workbook with SHA-256 digest and `G-BULL-1` quarantine log (`BD-057`, `BD-271`).
/// Equality compares every field, so an edit to a parsed cell makes two workbooks unequal even when their
/// `sha256` (of the original bytes) agrees.
#[derive(Debug, Clone, PartialEq)]
pub struct Workbook {
    pub artifact_path: String,
    pub sha256: [u8; 32],
    /// Visible worksheets, in workbook order.
    pub sheets: Vec<Sheet>,
    /// Hidden and very hidden worksheets, parsed the same way (BD-331.S2). Never in `cell_census`, the
    /// numeric digest, `sheet()` or the quarantine log's cell items.
    pub hidden_sheets: Vec<Sheet>,
    pub quarantined: Vec<QuarantineItem>,
}

/// Per-workbook cell counts over visible sheets, plus the canonical digest of every numeric cell
/// (`GATE-BULL-01` part 1: extraction fidelity is measured by comparing these with an independent reader).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellCensus {
    pub visible_sheets: usize,
    pub hidden_sheets: usize,
    pub numeric_cells: usize,
    pub placeholder_cells: usize,
    pub formula_error_cells: usize,
    pub text_cells: usize,
    /// SHA-256 over `"{sheet}\t{cell_ref}\t{value}\n"` for every numeric cell, sheets in workbook order and
    /// cells in `(row, col)` order; `value` is the shortest round-trip decimal in positional notation (Rust
    /// `f64` `Display`). DESIGN: the format is fixed so a reader written independently can reproduce it.
    pub numeric_digest: [u8; 32],
}

impl Workbook {
    /// Reads and parses an `.xlsx` file from disk. A missing or unreadable file is an error naming the
    /// path; there is no fallback content of any kind (`BD-321`).
    pub fn from_file(path: &Path) -> Result<Self, IoError> {
        let bytes = fs::read(path).map_err(|e| IoError::FileRead {
            path: path.display().to_string(),
            detail: e.to_string(),
        })?;
        Self::from_bytes(path.display().to_string(), &bytes)
    }

    /// Counts cells by kind over the visible sheets and computes the canonical numeric-cell digest.
    #[must_use]
    pub fn cell_census(&self) -> CellCensus {
        let mut census = CellCensus {
            visible_sheets: self.sheets.len(),
            hidden_sheets: self
                .quarantined
                .iter()
                .filter(|q| matches!(q, QuarantineItem::HiddenSheet { .. }))
                .count(),
            numeric_cells: 0,
            placeholder_cells: 0,
            formula_error_cells: 0,
            text_cells: 0,
            numeric_digest: [0; 32],
        };
        let mut listing = String::new();
        for sheet in &self.sheets {
            for cell in sheet.cells_by_coord.values() {
                match &cell.value {
                    CellValue::Number(v) => {
                        census.numeric_cells += 1;
                        listing.push_str(&format!("{}\t{}\t{v}\n", sheet.name, cell.cell_ref));
                    }
                    CellValue::Placeholder(_) => census.placeholder_cells += 1,
                    CellValue::FormulaError(_) => census.formula_error_cells += 1,
                    CellValue::Text(_) => census.text_cells += 1,
                }
            }
        }
        census.numeric_digest = sha256(listing.as_bytes()).0;
        census
    }

    /// Numeric cells of the visible sheets by number-format code (`NumberFormat::code`), each with how many
    /// store a non-integer decimal (bd-jg43.1). `cell_census` is unaffected.
    #[must_use]
    pub fn format_census(&self) -> BTreeMap<String, FormatCount> {
        let mut out: BTreeMap<String, FormatCount> = BTreeMap::new();
        for cell in self.sheets.iter().flat_map(|s| s.cells_by_coord.values()) {
            if let CellValue::Number(_) = cell.value {
                let count = out.entry(cell.format.code()).or_default();
                count.numeric += 1;
                if cell
                    .number_text
                    .as_deref()
                    .and_then(decimal_is_non_integer)
                    .unwrap_or(false)
                {
                    count.non_integer += 1;
                }
            }
        }
        out
    }

    /// The displayed value of every numeric cell of the visible sheets (bd-jg43.2). `cell_census` is unaffected.
    #[must_use]
    pub fn displayed_census(&self) -> DisplayedCensus {
        let mut census = DisplayedCensus {
            digest: [0; 32],
            shown: 0,
            token: 0,
            refused: 0,
            refusals: Vec::new(),
        };
        let mut listing = String::new();
        for sheet in &self.sheets {
            for cell in sheet.cells_by_coord.values() {
                let Some(displayed) = cell.displayed() else {
                    continue;
                };
                let text = match displayed {
                    Ok(d) => {
                        if d.token.is_some() {
                            census.token += 1;
                        } else {
                            census.shown += 1;
                        }
                        d.text()
                    }
                    Err(r) => {
                        census.refused += 1;
                        census.refusals.push(format!(
                            "{}!{}: {}: {}",
                            sheet.name, cell.cell_ref, r.code, r.reason
                        ));
                        format!("REFUSED:{}", r.code)
                    }
                };
                listing.push_str(&format!("{}\t{}\t{text}\n", sheet.name, cell.cell_ref));
            }
        }
        census.digest = sha256(listing.as_bytes()).0;
        census
    }

    /// Parses an `.xlsx` workbook from in-memory bytes and computes its SHA-256 digest.
    pub fn from_bytes(artifact_path: impl Into<String>, bytes: &[u8]) -> Result<Self, IoError> {
        let artifact_path = artifact_path.into();
        let digest = sha256(bytes).0;
        let entries = read_zip_entries(bytes).map_err(|e| IoError::Zip(e.to_string()))?;

        if let Some(root) = entries.get("_rels/.rels") {
            let root = String::from_utf8_lossy(root);
            check_office_document(&parser_view("_rels/.rels", &root)?)?;
        }
        let wb_xml = entries
            .get("xl/workbook.xml")
            .ok_or_else(|| IoError::Xml("missing xl/workbook.xml".to_string()))?;
        let wb_raw = String::from_utf8_lossy(wb_xml);
        let wb_text = parser_view("xl/workbook.xml", &wb_raw)?;

        let rels_raw = entries
            .get("xl/_rels/workbook.xml.rels")
            .map(|b| String::from_utf8_lossy(b));
        let rels_text = rels_raw
            .as_deref()
            .map(|rels| parser_view("xl/_rels/workbook.xml.rels", rels))
            .transpose()?;
        let relationships = parse_workbook_rels(rels_text.as_deref().unwrap_or_default())?;
        let shared_strings = workbook_metadata(
            &entries,
            &relationships,
            "sharedStrings",
            "xl/sharedStrings.xml",
        )?
        .map(|bytes| {
            let text = String::from_utf8_lossy(bytes);
            parse_shared_strings(&parser_view("shared strings part", &text)?)
        })
        .transpose()?
        .unwrap_or_default();
        let theme = workbook_metadata(&entries, &relationships, "theme", "xl/theme/theme1.xml")
            .ok()
            .flatten()
            .map(String::from_utf8_lossy);
        let styles = workbook_metadata(&entries, &relationships, "styles", "xl/styles.xml")?
            .map(|b| parse_styles_with_theme(&String::from_utf8_lossy(b), theme.as_deref()))
            .transpose()?;

        let mut sheets = Vec::new();
        let mut hidden_sheets = Vec::new();
        let mut quarantined = Vec::new();
        let mut parts = BTreeMap::new();
        for (position, declaration) in parse_workbook_sheets(&wb_text)?.into_iter().enumerate() {
            let SheetDeclaration {
                name: sheet_name,
                rel_id,
                state,
            } = declaration;
            let part = if rels_text.is_none() {
                // Legacy minimal workbooks omit relationships and number every sheet in workbook order.
                format!("xl/worksheets/sheet{}.xml", position + 1)
            } else {
                let relationship = relationships.get(&rel_id).ok_or_else(|| {
                    IoError::Xml(format!(
                        "sheet {sheet_name:?}: unresolved workbook relationship {rel_id:?}"
                    ))
                })?;
                internal_workbook_part(relationship, &format!("sheet {sheet_name:?}"), &|part| {
                    entries.contains_key(part)
                })?
            };
            if let Some(prior) = parts.insert(part.clone(), sheet_name.clone()) {
                return Err(IoError::Xml(format!(
                    "shared worksheet part {part:?} for sheets {prior:?} and {sheet_name:?}"
                )));
            }
            let bytes = entries.get(&part).ok_or_else(|| {
                IoError::Xml(format!(
                    "sheet {sheet_name:?}: missing worksheet part {part:?}"
                ))
            })?;
            let hidden = state == "hidden" || state == "veryHidden";
            let mut hidden_items = Vec::new();
            let raw = String::from_utf8_lossy(bytes);
            let text = parser_view(&part, &raw)?;
            let mut cells_by_coord = parse_worksheet_cells(
                &sheet_name,
                &text,
                &shared_strings,
                styles.as_ref(),
                if hidden {
                    &mut hidden_items
                } else {
                    &mut quarantined
                },
            )?;
            if !hidden
                && let Some(styles) = styles.as_ref().filter(|s| s.has_short_general_styles())
            {
                qualify_short_general(&text, styles, &mut cells_by_coord);
            }
            let sheet = Sheet {
                name: sheet_name,
                cells_by_coord,
            };
            if hidden {
                quarantined.push(QuarantineItem::HiddenSheet {
                    sheet_name: sheet.name.clone(),
                    state,
                });
                hidden_sheets.push(sheet);
            } else {
                sheets.push(sheet);
            }
        }

        Ok(Self {
            artifact_path,
            sha256: digest,
            sheets,
            hidden_sheets,
            quarantined,
        })
    }

    /// Finds a visible worksheet by exact or case-insensitive name.
    #[must_use]
    pub fn sheet(&self, name: &str) -> Option<&Sheet> {
        self.sheets
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// Creates a `SourceAnchor` for `<sheet_name>!<cell_ref>` in this workbook.
    #[must_use]
    pub fn make_anchor(&self, sheet_name: &str, cell_ref: &str) -> SourceAnchor {
        SourceAnchor::new(
            self.artifact_path.clone(),
            self.sha256,
            format!("{sheet_name}!{cell_ref}"),
        )
    }

    /// Total number of extracted cells across all visible sheets.
    #[must_use]
    pub fn total_cells(&self) -> usize {
        self.sheets.iter().map(|s| s.cells_by_coord.len()).sum()
    }
}

/// DESIGN (bd-272.3): the six-glyph display is supported only in the proved visible layout.
/// Missing, overlapping and ambiguous column evidence gives no new display capability.
fn short_general_columns(xml: &str) -> Option<Vec<std::ops::RangeInclusive<u32>>> {
    let tags = iter_xml_start_tags(xml, "cols");
    let [start] = tags.as_slice() else {
        return None;
    };
    let (body, _) = xml_element_contents(
        &xml[start.as_ptr() as usize - xml.as_ptr() as usize..],
        "</cols",
    )?;
    let mut supported = Vec::new();
    let mut previous = 0;
    for col in iter_xml_start_tags(body, "col") {
        let attrs = workbook_attributes(col, "column layout").ok()?;
        let first: u32 = attrs.get("min")?.parse().ok()?;
        let last: u32 = attrs.get("max")?.parse().ok()?;
        if first <= previous || last < first || last > 16384 {
            return None;
        }
        previous = last;
        let visible = attrs
            .get("hidden")
            .is_none_or(|v| matches!(v.as_str(), "0" | "false"));
        let width = attrs.get("width").and_then(|v| v.parse::<f64>().ok());
        if visible && width.is_some_and(|width| (6.5..=255.0).contains(&width)) {
            supported.push(first..=last);
        }
    }
    Some(supported)
}

fn qualify_short_general(
    xml: &str,
    styles: &Styles,
    cells: &mut BTreeMap<(u32, u32), ExtractedCell>,
) {
    if [
        "conditionalFormatting",
        "extLst",
        "tableParts",
        "autoFilter",
    ]
    .iter()
    .any(|tag| !iter_xml_start_tags(xml, tag).is_empty())
        || iter_xml_start_tags(xml, "sheetFormatPr").iter().any(|tag| {
            extract_attr_exact(tag, "zeroHeight").is_some_and(|v| v != "0" && v != "false")
        })
        || iter_xml_start_tags(xml, "row")
            .iter()
            .any(|tag| extract_attr_exact(tag, "hidden").is_some_and(|v| v != "0" && v != "false"))
    {
        return;
    }
    let Some(columns) = short_general_columns(xml) else {
        return;
    };
    let Some(merged) = iter_xml_start_tags(xml, "mergeCell")
        .iter()
        .map(|tag| {
            let range = extract_attr_exact(tag, "ref")?;
            let (begin, end) = range.split_once(':').unwrap_or((&range, &range));
            Some((parse_a1_ref(begin)?, parse_a1_ref(end)?))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    for cell in cells.values_mut() {
        if cell.format == NumberFormat::Builtin(0)
            && cell.number_text.is_some()
            && cell.formula.is_none()
            && styles.supports_short_general(cell.style)
            && columns.iter().any(|range| range.contains(&cell.col))
            && !merged.iter().any(|&((r1, c1), (r2, c2))| {
                (r1..=r2).contains(&cell.row) && (c1..=c2).contains(&cell.col)
            })
        {
            cell.format = NumberFormat::GeneralWithRoom;
        }
    }
}

/// Resolve the target against xl/workbook.xml; a leading slash names a package part directly. Older inputs spell
/// a target with an `xl/` prefix (`xl/worksheets/sheet1.xml`), which is kept while the standard resolution
/// (`xl/xl/worksheets/sheet1.xml`) names no part. When it names one, a spreadsheet program reads that part, and so
/// does this reader; if the legacy part exists too, the target is ambiguous and refuses.
fn workbook_part(target: &str, exists: &dyn Fn(&str) -> bool) -> Result<String, String> {
    let invalid = || "is invalid".to_string();
    let standard =
        resolve_part((!target.starts_with('/')).then_some("xl"), target).ok_or_else(invalid)?;
    if target.starts_with("xl/") {
        let legacy = resolve_part(None, target).ok_or_else(invalid)?;
        if !exists(&standard) {
            return Ok(legacy);
        }
        if legacy != standard && exists(&legacy) {
            return Err(format!(
                "names {standard:?} as a spreadsheet program resolves it and {legacy:?} by the legacy xl/ spelling"
            ));
        }
    }
    Ok(standard)
}

fn resolve_part(base: Option<&str>, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.into_iter().collect();
    for component in target.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The package's root relationships must name exactly one office document, at `xl/workbook.xml`: the only
/// location this reader reads, while a spreadsheet program opens whichever part they name.
fn check_office_document(rels_xml: &str) -> Result<(), IoError> {
    let relationships = parse_workbook_rels(rels_xml)?;
    let mut documents = relationships.values().filter(|attrs| {
        attrs
            .get("Type")
            .is_some_and(|kind| kind.ends_with("/officeDocument"))
    });
    let (Some(document), None) = (documents.next(), documents.next()) else {
        return Err(IoError::Xml(
            "_rels/.rels does not name exactly one officeDocument part".to_string(),
        ));
    };
    let target = document.get("Target").map_or("", String::as_str);
    let components: Vec<&str> = target
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .collect();
    if components != ["xl", "workbook.xml"] {
        return Err(IoError::Xml(format!(
            "_rels/.rels names the workbook part {target:?}; only xl/workbook.xml is read"
        )));
    }
    Ok(())
}

/// Without the archive's part list, a legacy `xl/` target resolves the legacy way.
pub(crate) fn metadata_part_name(rels_xml: &str, kind: &str) -> Result<Option<String>, IoError> {
    let rels = parser_view("workbook relationships", rels_xml)?;
    workbook_metadata_part(&parse_workbook_rels(&rels)?, kind, &|_| false)
}

/// Attribute name to decoded value.
type WorkbookAttributes<'a> = BTreeMap<&'a str, String>;
type WorkbookRelationships<'a> = BTreeMap<String, WorkbookAttributes<'a>>;

fn workbook_metadata_part(
    relationships: &WorkbookRelationships<'_>,
    kind: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Result<Option<String>, IoError> {
    let suffix = format!("/{kind}");
    let mut links = relationships.values().filter(|attrs| {
        attrs
            .get("Type")
            .is_some_and(|kind| kind.ends_with(&suffix))
    });
    let Some(relationship) = links.next() else {
        return Ok(None);
    };
    if links.next().is_some() {
        return Err(IoError::Xml(format!(
            "workbook specifies multiple {kind} parts"
        )));
    }
    internal_workbook_part(relationship, &format!("workbook {kind}"), exists).map(Some)
}

fn internal_workbook_part(
    attrs: &WorkbookAttributes<'_>,
    context: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Result<String, IoError> {
    match attrs.get("TargetMode").map(String::as_str) {
        None | Some("Internal") => {}
        Some("External") => return Err(IoError::Xml(format!("external {context} part"))),
        Some(mode) => {
            return Err(IoError::Xml(format!(
                "{context} relationship has invalid target mode {mode:?}"
            )));
        }
    }
    let target = attrs
        .get("Target")
        .filter(|target| !target.is_empty())
        .ok_or_else(|| IoError::Xml(format!("{context} relationship has no target")))?;
    workbook_part(target, exists)
        .map_err(|detail| IoError::Xml(format!("{context} target {target:?} {detail}")))
}

fn workbook_metadata<'a>(
    entries: &'a BTreeMap<String, Vec<u8>>,
    relationships: &WorkbookRelationships<'_>,
    kind: &str,
    legacy_path: &str,
) -> Result<Option<&'a [u8]>, IoError> {
    let Some(part) =
        workbook_metadata_part(relationships, kind, &|part| entries.contains_key(part))?
    else {
        return Ok(entries.get(legacy_path).map(Vec::as_slice));
    };
    let bytes = entries
        .get(&part)
        .ok_or_else(|| IoError::Xml(format!("missing workbook {kind} part {part:?}")))?;
    Ok(Some(bytes))
}

fn parse_workbook_rels(xml: &str) -> Result<WorkbookRelationships<'_>, IoError> {
    let mut map = BTreeMap::new();
    for (position, tag) in iter_xml_start_tags(xml, "Relationship")
        .into_iter()
        .enumerate()
    {
        let context = format!("workbook relationship {}", position + 1);
        let attrs = workbook_attributes(tag, &context)?;
        let id = attrs
            .get("Id")
            .filter(|id| !id.is_empty())
            .cloned()
            .ok_or_else(|| IoError::Xml(format!("{context} has no ID")))?;
        if map.insert(id.clone(), attrs).is_some() {
            return Err(IoError::Xml(format!(
                "duplicate workbook relationship ID {id:?}"
            )));
        }
    }
    Ok(map)
}

struct SheetDeclaration {
    name: String,
    rel_id: String,
    state: String,
}

/// The relationships namespace, transitional and strict. A sheet's relationship ID is its `id` attribute in this
/// namespace, whatever prefix the workbook binds to it.
const RELATIONSHIP_NAMESPACES: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "http://purl.oclc.org/ooxml/officeDocument/relationships",
];

fn parse_workbook_sheets(xml: &str) -> Result<Vec<SheetDeclaration>, IoError> {
    // The attribute names that carry a relationship ID: `{prefix}:id` for every prefix the workbook element binds
    // to the relationships namespace. `r:id` with `r` bound elsewhere is not one. A workbook binding no prefix
    // (minimal fixtures) keeps the literal `r:id`. A declaration on `<sheets>` or `<sheet>` could rebind a prefix
    // there, which this scanner does not track, so it refuses.
    let mut id_names = Vec::new();
    if let Some(root) = iter_xml_start_tags(xml, "workbook").into_iter().next() {
        for (key, value) in workbook_attributes(root, "workbook element")? {
            if let Some(prefix) = key.strip_prefix("xmlns:")
                && RELATIONSHIP_NAMESPACES.contains(&value.as_str())
            {
                id_names.push(format!("{prefix}:id"));
            }
        }
    }
    if id_names.is_empty() {
        id_names.push("r:id".to_string());
    }
    for tag in iter_xml_start_tags(xml, "sheets") {
        if workbook_attributes(tag, "sheets element")?
            .keys()
            .any(|key| key.starts_with("xmlns"))
        {
            return Err(IoError::Xml(
                "the sheets element declares a namespace".to_string(),
            ));
        }
    }
    let mut out = Vec::new();
    let mut names = BTreeSet::new();
    for (position, tag) in iter_xml_start_tags(xml, "sheet").into_iter().enumerate() {
        let context = format!("sheet declaration {}", position + 1);
        let attrs = workbook_attributes(tag, &context)?;
        let name = attrs
            .get("name")
            .filter(|name| !name.is_empty())
            .cloned()
            .ok_or_else(|| IoError::Xml(format!("{context} has no name")))?;
        if !names.insert(name.to_ascii_lowercase()) {
            return Err(IoError::Xml(format!("duplicate worksheet name {name:?}")));
        }
        if attrs.keys().any(|key| key.starts_with("xmlns")) {
            return Err(IoError::Xml(format!("sheet {name:?} declares a namespace")));
        }
        let mut bound = id_names.iter().filter_map(|id| attrs.get(id.as_str()));
        let rel_id = bound.next();
        if bound.next().is_some() {
            return Err(IoError::Xml(format!(
                "sheet {name:?} has more than one relationship ID"
            )));
        }
        if rel_id.is_some() && attrs.contains_key("id") {
            return Err(IoError::Xml(format!(
                "sheet {name:?} has both r:id and id relationship bindings"
            )));
        }
        let rel_id = rel_id
            .or_else(|| attrs.get("id"))
            .cloned()
            .unwrap_or_default();
        let state = attrs
            .get("state")
            .cloned()
            .unwrap_or_else(|| "visible".to_string());
        out.push(SheetDeclaration {
            name,
            rel_id,
            state,
        });
    }
    Ok(out)
}

fn parse_shared_strings(mut xml: &str) -> Result<Vec<String>, IoError> {
    let mut strings = Vec::new();
    while let Some(at) = find_xml_start(xml, "<si") {
        let malformed = || {
            IoError::Xml(format!(
                "shared strings part index {}: malformed string",
                strings.len()
            ))
        };
        let (body, rest) = xml_element_contents(&xml[at..], "</si")
            .filter(|(body, _)| find_xml_start(body, "<si").is_none())
            .ok_or_else(malformed)?;
        let text = rich_string_text(body).ok_or_else(malformed)?;
        strings.push(text);
        xml = rest;
    }
    Ok(strings)
}

/// Concatenate the visible text runs in shared and inline strings, keeping whitespace and
/// applying entity decoding once. A phonetic run is annotation text, separate from the label.
fn rich_string_text(mut xml: &str) -> Option<String> {
    let mut text = String::new();
    while let Some(at) = xml.find('<') {
        let start = &xml[at..];
        if xml_start_matches(start, "<rPh") {
            let (_, rest) = xml_element_contents(start, "</rPh")
                .filter(|(body, _)| find_xml_start(body, "<rPh").is_none())?;
            xml = rest;
        } else if xml_start_matches(start, "<t") {
            let (body, rest) = xml_element_contents(start, "</t")?;
            if body.contains('<') {
                return None;
            }
            text.push_str(&decode_xml_entities(body));
            xml = rest;
        } else {
            xml = &start[xml_opening_end(start)? + 1..];
        }
    }
    Some(text)
}

fn parse_worksheet_cells(
    sheet_name: &str,
    xml: &str,
    shared_strings: &[String],
    styles: Option<&Styles>,
    quarantined: &mut Vec<QuarantineItem>,
) -> Result<BTreeMap<(u32, u32), ExtractedCell>, IoError> {
    let mut cells = BTreeMap::new();
    // Every cell tag is placed exactly once, including empty ones, so a repeated reference refuses even when
    // one copy is blank. A cell is never dropped or re-typed silently: a value the reader cannot anchor or
    // type refuses the workbook with its locator.
    let mut placed = BTreeSet::new();
    let mut ordinal = 0_usize;
    let mut pos = 0;
    while let Some(c_idx) = find_xml_start(&xml[pos..], "<c") {
        let abs_c = pos + c_idx;
        ordinal += 1;
        let gt = xml_opening_end(&xml[abs_c..]).ok_or_else(|| {
            IoError::Xml(format!(
                "{sheet_name} cell {ordinal}: unterminated opening tag"
            ))
        })?;
        let open_tag = &xml[abs_c..abs_c + gt + 1];
        let Some((cell_ref, (row, col))) = extract_attr_exact(open_tag, "r")
            .and_then(|r| parse_a1_ref(&r).map(|coord| (r, coord)))
        else {
            return Err(IoError::Xml(format!(
                "{sheet_name} cell {ordinal}: no usable cell reference"
            )));
        };
        let locator = format!("{sheet_name}!{cell_ref}");
        let attrs = workbook_attributes(open_tag, &locator)?;
        if !placed.insert((row, col)) {
            return Err(IoError::Xml(format!("{locator}: repeated cell reference")));
        }
        if open_tag.ends_with("/>") {
            pos = abs_c + gt + 1;
            continue;
        }
        let body_start = abs_c + gt + 1;
        let rest = &xml[body_start..];
        let (c_body, remaining) = xml_element_close(rest, "</c")
            .ok_or_else(|| IoError::Xml(format!("{locator}: missing closing cell tag")))?;
        if find_xml_start(c_body, "<c").is_some() {
            return Err(IoError::Xml(format!(
                "{locator}: another cell starts before this cell closes"
            )));
        }
        pos = xml.len() - remaining.len();

        let cell_type = attrs.get("t").map_or("", String::as_str);
        let style = attrs
            .get("s")
            .map(|s| {
                s.parse::<u32>().map_err(|_| {
                    IoError::Xml(format!(
                        "{sheet_name}!{cell_ref}: style index {s:?} is not an unsigned integer"
                    ))
                })
            })
            .transpose()?;
        let format = styles.map_or(NumberFormat::Builtin(0), |st| st.format_of(style));
        let formula = extract_element_text(c_body, "f").map(|s| decode_xml_entities(&s));
        // Decoded once, as a parser delivers it: `<v>&#52;2</v>` is the number 42.
        let raw_v = if cell_type == "inlineStr"
            && let Some(at) = find_xml_start(c_body, "<is")
        {
            xml_element_contents(&c_body[at..], "</is")
                .filter(|(body, rest)| {
                    find_xml_start(body, "<is").is_none() && find_xml_start(rest, "<is").is_none()
                })
                .and_then(|(body, _)| rich_string_text(body))
                .ok_or_else(|| IoError::Xml(format!("{locator}: malformed inline string")))?
        } else {
            decode_xml_entities(
                &extract_element_text(c_body, "v")
                    .or_else(|| extract_element_text(c_body, "t"))
                    .unwrap_or_default(),
            )
        };

        let mut number_text = None;
        let value = match cell_type {
            "s" => {
                let s = raw_v
                    .trim_matches(is_xml_space)
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| shared_strings.get(i))
                    .ok_or_else(|| {
                        IoError::Xml(format!(
                            "{sheet_name}!{cell_ref}: unresolved shared string index {raw_v:?}"
                        ))
                    })?;
                classify_string_cell(sheet_name, &cell_ref, s.clone(), quarantined)
            }
            "str" | "inlineStr" => classify_string_cell(sheet_name, &cell_ref, raw_v, quarantined),
            // The stored 1 or 0 of a boolean is not a number, and CellValue has no boolean variant.
            "b" => {
                return Err(IoError::Xml(format!(
                    "{sheet_name}!{cell_ref}: boolean cell has no typed value in this reader"
                )));
            }
            "e" => {
                quarantined.push(QuarantineItem::FormulaErrorCell {
                    sheet_name: sheet_name.to_string(),
                    cell_ref: cell_ref.clone(),
                    error_token: raw_v.clone(),
                });
                CellValue::FormulaError(raw_v)
            }
            _ => {
                let trimmed = raw_v.trim_matches(is_xml_space);
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(num) = trimmed.parse::<f64>() {
                    if !num.is_finite() {
                        return Err(IoError::Xml(format!(
                            "{sheet_name}!{cell_ref}: number {trimmed:?} is not finite"
                        )));
                    }
                    number_text = Some(trimmed.to_string());
                    CellValue::Number(num)
                } else {
                    classify_string_cell(sheet_name, &cell_ref, trimmed.to_string(), quarantined)
                }
            }
        };

        cells.insert(
            (row, col),
            ExtractedCell {
                cell_ref,
                row,
                col,
                value,
                formula,
                number_text,
                style,
                format,
            },
        );
    }
    Ok(cells)
}

/// End of a tag, allowing `>` in quoted attribute values.
fn xml_opening_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (at, byte) in tag.bytes().enumerate().skip(1) {
        match quote {
            _ if byte == b'<' => return None,
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if matches!(byte, b'\'' | b'"') => quote = Some(byte),
            None if byte == b'>' => return Some(at),
            None => {}
        }
    }
    None
}

fn xml_element_contents<'a>(start: &'a str, close: &str) -> Option<(&'a str, &'a str)> {
    let end = xml_opening_end(start)?;
    let rest = &start[end + 1..];
    if start[..end].ends_with('/') {
        Some(("", rest))
    } else {
        xml_element_close(rest, close)
    }
}

pub(crate) fn xml_element_close<'a>(xml: &'a str, close: &str) -> Option<(&'a str, &'a str)> {
    xml.match_indices(close).find_map(|(at, tag)| {
        xml[at + tag.len()..]
            .trim_start_matches(is_xml_space)
            .strip_prefix('>')
            .map(|rest| (&xml[..at], rest))
    })
}

/// Match a whole opening tag name, retaining a truncated tag for the caller to refuse.
fn xml_start_matches(xml: &str, prefix: &str) -> bool {
    xml.strip_prefix(prefix).is_some_and(|rest| {
        rest.as_bytes()
            .first()
            .is_none_or(|ch| ch.is_ascii_whitespace() || matches!(ch, b'>' | b'/'))
    })
}

fn find_xml_start(xml: &str, prefix: &str) -> Option<usize> {
    xml.match_indices(prefix)
        .find_map(|(start, _)| xml_start_matches(&xml[start..], prefix).then_some(start))
}

/// XML whitespace (`S`): what a numeric value's surrounding whitespace may be. A no-break space is not.
const fn is_xml_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\r' | '\n')
}

fn classify_string_cell(
    sheet_name: &str,
    cell_ref: &str,
    s: String,
    quarantined: &mut Vec<QuarantineItem>,
) -> CellValue {
    let t = s.trim();
    if matches!(t, "-" | "–" | "—" | "N/A" | "n/a" | "NA" | "na") {
        // Keep the token as stored: the issuer's `'— '` (trailing space) and `'—'` are counted separately
        // in the W1 census, so trimming here would make that census unreproducible (bd-gwf1.1).
        CellValue::Placeholder(s)
    } else if matches!(
        t,
        "#REF!" | "#DIV/0!" | "#VALUE!" | "#NAME?" | "#N/A" | "#NUM!"
    ) {
        quarantined.push(QuarantineItem::FormulaErrorCell {
            sheet_name: sheet_name.to_string(),
            cell_ref: cell_ref.to_string(),
            error_token: t.to_string(),
        });
        CellValue::FormulaError(t.to_string())
    } else {
        CellValue::Text(s)
    }
}

/// Converts a 1-based column index into Excel letters (`1 -> "A"`, `27 -> "AA"`); `0` gives `""`.
#[must_use]
pub fn col_index_to_letters(mut col: u32) -> String {
    let mut out = Vec::new();
    while col > 0 {
        let rem = (col - 1) % 26;
        out.push(char::from(b'A' + rem as u8));
        col = (col - 1) / 26;
    }
    out.iter().rev().collect()
}

/// One cell for [`build_minimal_xlsx`].
#[derive(Debug, Clone, PartialEq)]
pub enum MinimalCell {
    Number(f64),
    Text(String),
    /// A formula-error token such as `#REF!`, written as an error-typed cell.
    Error(String),
    /// A number stored as this decimal text, with cell style `xf` (an index into [`MinimalStyles::xfs`]).
    Styled {
        raw: String,
        xf: u32,
    },
}

/// The styles part for [`build_minimal_xlsx_styled`] (bd-jg43.3): custom number formats by id, and the cell
/// styles (`cellXfs`), each naming its number format id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinimalStyles {
    pub num_fmts: Vec<(u32, String)>,
    pub xfs: Vec<u32>,
}

/// One worksheet for [`build_minimal_xlsx`]: cells keyed by A1 reference.
#[derive(Debug, Clone, PartialEq)]
pub struct MinimalSheet {
    pub name: String,
    pub hidden: bool,
    pub cells: Vec<(String, MinimalCell)>,
}

/// Writes a minimal valid `.xlsx` (stored ZIP, inline strings, no styles) holding the given sheets.
/// It exists so tests and the synthetic lane can build workbooks in a real filing's layout without shipping
/// any issuer's bytes. Cells whose reference does not parse are skipped.
#[must_use]
pub fn build_minimal_xlsx(sheets: &[MinimalSheet]) -> Vec<u8> {
    build_minimal_xlsx_styled(sheets, None)
}

/// [`build_minimal_xlsx`] with a styles part (`xl/styles.xml` and its workbook relationship) when `styles` is
/// given; with `None` the bytes are exactly [`build_minimal_xlsx`]'s.
#[must_use]
pub fn build_minimal_xlsx_styled(
    sheets: &[MinimalSheet],
    styles: Option<&MinimalStyles>,
) -> Vec<u8> {
    let mut wb_xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>",
    );
    let mut rels_xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    let mut sheet_xmls = Vec::with_capacity(sheets.len());
    for (i, sheet) in sheets.iter().enumerate() {
        let n = i + 1;
        let state = if sheet.hidden {
            " state=\"hidden\""
        } else {
            ""
        };
        wb_xml.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{n}\"{state} r:id=\"rId{n}\"/>",
            escape_xml(&sheet.name)
        ));
        rels_xml.push_str(&format!(
            "<Relationship Id=\"rId{n}\" Target=\"worksheets/sheet{n}.xml\"/>"
        ));
        let mut rows: BTreeMap<u32, BTreeMap<u32, String>> = BTreeMap::new();
        for (cell_ref, cell) in &sheet.cells {
            let Some((row, col)) = parse_a1_ref(cell_ref) else {
                continue;
            };
            let xml = match cell {
                MinimalCell::Number(v) => format!("<c r=\"{cell_ref}\"><v>{v}</v></c>"),
                MinimalCell::Text(t) => format!(
                    "<c r=\"{cell_ref}\" t=\"inlineStr\"><is><t>{}</t></is></c>",
                    escape_xml(t)
                ),
                MinimalCell::Error(t) => {
                    format!("<c r=\"{cell_ref}\" t=\"e\"><v>{}</v></c>", escape_xml(t))
                }
                MinimalCell::Styled { raw, xf } => {
                    format!(
                        "<c r=\"{cell_ref}\" s=\"{xf}\"><v>{}</v></c>",
                        escape_xml(raw)
                    )
                }
            };
            rows.entry(row).or_default().insert(col, xml);
        }
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>",
        );
        for (row, cells) in rows {
            xml.push_str(&format!("<row r=\"{row}\">"));
            for c in cells.values() {
                xml.push_str(c);
            }
            xml.push_str("</row>");
        }
        xml.push_str("</sheetData></worksheet>");
        sheet_xmls.push((format!("xl/worksheets/sheet{n}.xml"), xml));
    }
    wb_xml.push_str("</sheets></workbook>");
    let styles_xml = styles.map(|s| {
        rels_xml.push_str(&format!(
            "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
            sheets.len() + 1
        ));
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
        );
        if !s.num_fmts.is_empty() {
            xml.push_str(&format!("<numFmts count=\"{}\">", s.num_fmts.len()));
            for (id, code) in &s.num_fmts {
                xml.push_str(&format!(
                    "<numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>",
                    escape_xml(code)
                ));
            }
            xml.push_str("</numFmts>");
        }
        xml.push_str(&format!("<cellXfs count=\"{}\">", s.xfs.len()));
        for id in &s.xfs {
            xml.push_str(&format!("<xf numFmtId=\"{id}\"/>"));
        }
        xml.push_str("</cellXfs></styleSheet>");
        xml
    });
    rels_xml.push_str("</Relationships>");
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("xl/workbook.xml", wb_xml.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels_xml.as_bytes()),
    ];
    if let Some(xml) = &styles_xml {
        entries.push(("xl/styles.xml", xml.as_bytes()));
    }
    for (name, xml) in &sheet_xmls {
        entries.push((name.as_str(), xml.as_bytes()));
    }
    write_stored_zip(&entries)
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Parses a literal worksheet cell address such as `"N14"` into 1-based `(row, col)`.
/// Formula syntax and aliases are outside the worksheet address space.
#[must_use]
pub fn parse_a1_ref(cell_ref: &str) -> Option<(u32, u32)> {
    let letters = cell_ref.bytes().take_while(u8::is_ascii_uppercase).count();
    let (col, row) = cell_ref.split_at(letters);
    if !(1..=3).contains(&letters)
        || row.len() > 7
        || row.starts_with('0')
        || !row.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let row: u32 = row.parse().ok()?;
    let col = col
        .bytes()
        .fold(0, |index, byte| index * 26 + u32::from(byte - b'A' + 1));
    (row <= 1_048_576 && col <= 16_384).then_some((row, col))
}

pub(crate) fn iter_xml_start_tags<'a>(xml: &'a str, tag_name: &'a str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let pat = format!("<{tag_name}");
    let mut remaining = xml;
    while let Some(at) = remaining.find('<') {
        let start = &remaining[at..];
        let ignored = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")]
            .into_iter()
            .find_map(|(open, close)| start.strip_prefix(open).map(|body| (body, close)));
        if let Some((body, close)) = ignored {
            let Some((_, next)) = body.split_once(close) else {
                break;
            };
            remaining = next;
        } else if start.strip_prefix(&pat).is_some_and(|suffix| {
            suffix
                .as_bytes()
                .first()
                .is_some_and(|ch| ch.is_ascii_whitespace() || matches!(ch, b'>' | b'/'))
        }) {
            let mut quote = None;
            let Some(end) = start.bytes().position(|ch| {
                if let Some(open) = quote {
                    if ch == open {
                        quote = None;
                    }
                } else if matches!(ch, b'\'' | b'"') {
                    quote = Some(ch);
                } else if ch == b'>' {
                    return true;
                }
                false
            }) else {
                break;
            };
            out.push(&start[..=end]);
            remaining = &start[end + 1..];
        } else {
            remaining = &start[1..];
        }
    }
    out
}

/// The value of attribute `name` in a start tag, matched as a whole name: preceded by whitespace and followed
/// by `=` (whitespace allowed around it), with either quote style. `cs="9"` does not match `s`. The value is
/// returned decoded, so `t="&#115;"` is the shared-string type `s`, as an XML parser reads it.
pub(crate) fn extract_attr_exact(tag: &str, name: &str) -> Option<String> {
    let mut attrs = xml_attribute_text(tag);
    while let Some((key, body, tail)) = next_xml_attribute(attrs) {
        if key == name {
            return Some(decode_attribute(body));
        }
        attrs = tail.trim_start();
    }
    None
}

pub(crate) fn workbook_attributes<'a>(
    tag: &'a str,
    context: &str,
) -> Result<WorkbookAttributes<'a>, IoError> {
    let mut attrs = xml_attribute_text(tag);
    let mut values = BTreeMap::new();
    while !attrs.is_empty() {
        let (key, value, tail) = next_xml_attribute(attrs)
            .ok_or_else(|| IoError::Xml(format!("{context} has malformed attributes")))?;
        if values.insert(key, decode_attribute(value)).is_some() {
            return Err(IoError::Xml(format!(
                "{context} has duplicate attribute {key:?}"
            )));
        }
        attrs = tail.trim_start();
    }
    Ok(values)
}

fn xml_attribute_text(tag: &str) -> &str {
    let Some(at) = tag.find(|ch: char| ch.is_ascii_whitespace()) else {
        return "";
    };
    let attrs = &tag[at..];
    attrs
        .strip_suffix("/>")
        .or_else(|| attrs.strip_suffix('>'))
        .unwrap_or(attrs)
        .trim()
}

fn next_xml_attribute(attrs: &str) -> Option<(&str, &str, &str)> {
    let (key, value) = attrs.split_once('=')?;
    let key = key.trim_end();
    if key.is_empty()
        || key.contains(|ch: char| {
            ch.is_ascii_whitespace() || matches!(ch, '<' | '>' | '/' | '\'' | '"')
        })
    {
        return None;
    }
    let value = value.trim_start();
    let quote = value
        .chars()
        .next()
        .filter(|quote| matches!(quote, '"' | '\''))?;
    let (body, tail) = value[1..].split_once(quote)?;
    if body.contains('<')
        || !(tail.is_empty() || tail.starts_with(|ch: char| ch.is_ascii_whitespace()))
    {
        return None;
    }
    Some((key, body, tail))
}

fn extract_element_text(xml: &str, tag_name: &str) -> Option<String> {
    let open_pat = format!("<{tag_name}");
    let idx = xml.find(&open_pat)?;
    let gt = xml[idx..].find('>')? + idx;
    if xml[idx..=gt].ends_with("/>") {
        return None;
    }
    let close_pat = format!("</{tag_name}>");
    let end = xml[gt + 1..].find(&close_pat)? + gt + 1;
    Some(xml[gt + 1..end].to_string())
}

/// An attribute value as an XML parser delivers it: a literal tab or line break reads as a space, and then
/// references decode, so `&#10;` is still a line break.
fn decode_attribute(body: &str) -> String {
    if body.contains(['\t', '\n', '\r']) {
        decode_xml_entities(&body.replace(['\t', '\n', '\r'], " "))
    } else {
        decode_xml_entities(body)
    }
}

/// Decodes, in one pass, the five predefined entities and every character reference (`&#52;`, `&#x34;`) to a
/// valid XML character, as an XML parser does. The text `&amp;lt;` stays `&lt;`: nothing is decoded twice. A
/// reference that is neither stays as written; [`parser_view`] refuses such a part before it is read.
pub(crate) fn decode_xml_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        match after
            .find(';')
            .and_then(|end| Some((reference_char(&after[..end])?, end)))
        {
            Some((ch, end)) => {
                out.push(ch);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The character a reference's name (between `&` and `;`) stands for: one of the five predefined entities, or a
/// decimal (`#52`) or lowercase-x hexadecimal (`#x34`) character reference to an XML 1.0 `Char`.
fn reference_char(name: &str) -> Option<char> {
    let code = match name {
        "lt" => return Some('<'),
        "gt" => return Some('>'),
        "amp" => return Some('&'),
        "quot" => return Some('"'),
        "apos" => return Some('\''),
        _ => {
            if let Some(hex) = name.strip_prefix("#x") {
                hex.bytes()
                    .all(|b| b.is_ascii_hexdigit())
                    .then(|| u32::from_str_radix(hex, 16).ok())??
            } else {
                let digits = name.strip_prefix('#')?;
                digits
                    .bytes()
                    .all(|b| b.is_ascii_digit())
                    .then(|| digits.parse::<u32>().ok())??
            }
        }
    };
    matches!(code, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10_FFFF)
        .then(|| char::from_u32(code))?
}

/// The text of a part as an XML parser sees its markup (`T1`). Comments and processing instructions, the XML
/// declaration included, are removed, so a commented-out `<c r="B1"><v>999</v></c>` is not read as a cell, and a
/// commented-out `<si>` does not shift every shared-string index. Line ends read as LF. Refused, because a parser
/// would expand them, reject them, or read them differently from this scanner: a CDATA section, a document type or
/// other `<!` declaration, a comment containing `--`, an unterminated comment, processing instruction or tag, a
/// `<` inside an attribute value, a bare `&`, and a reference [`decode_xml_entities`] does not decode. Of the 462
/// parts this reader opens in the 42 local corpus workbooks, none holds any of these beyond a leading XML
/// declaration.
pub(crate) fn parser_view<'a>(part: &str, xml: &'a str) -> Result<Cow<'a, str>, IoError> {
    let refuse = |what: &str| IoError::Xml(format!("{part}: {what} is not read"));
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    let body = match xml.strip_prefix("<?xml") {
        Some(decl) if decl.starts_with(|c: char| c.is_ascii_whitespace() || c == '?') => decl
            .split_once("?>")
            .map(|(_, rest)| rest)
            .ok_or_else(|| refuse("an unterminated XML declaration"))?,
        _ => xml,
    };
    let text = if body.contains("<!") || body.contains("<?") {
        let mut out = String::with_capacity(body.len());
        let mut rest = body;
        while let Some(at) = rest.find('<') {
            out.push_str(&rest[..at]);
            let tail = &rest[at..];
            if let Some(after) = tail.strip_prefix("<!--") {
                let (comment, after) = after
                    .split_once("-->")
                    .ok_or_else(|| refuse("an unterminated comment"))?;
                if comment.contains("--") {
                    return Err(refuse("a comment containing \"--\""));
                }
                rest = after;
            } else if let Some(after) = tail.strip_prefix("<?") {
                rest = after
                    .split_once("?>")
                    .map(|(_, after)| after)
                    .ok_or_else(|| refuse("an unterminated processing instruction"))?;
            } else if tail.starts_with("<![CDATA[") {
                return Err(refuse("a CDATA section"));
            } else if tail.starts_with("<!") {
                return Err(refuse("a document type or other declaration"));
            } else {
                // A tag, copied through its closing `>`. A quoted value may hold `>`, but not `<`: that is
                // malformed, and could hide a comment marker from this pass.
                let mut quote = None;
                let mut end = None;
                for (i, ch) in tail.char_indices().skip(1) {
                    match quote {
                        Some(q) if ch == q => quote = None,
                        Some(_) if ch == '<' => {
                            return Err(refuse("a '<' inside an attribute value"));
                        }
                        Some(_) => {}
                        None if matches!(ch, '"' | '\'') => quote = Some(ch),
                        None if ch == '>' => {
                            end = Some(i);
                            break;
                        }
                        None if ch == '<' => break,
                        None => {}
                    }
                }
                let end = end.ok_or_else(|| refuse("an unterminated tag"))?;
                out.push_str(&tail[..=end]);
                rest = &tail[end + 1..];
            }
        }
        out.push_str(rest);
        Cow::Owned(out)
    } else {
        Cow::Borrowed(body)
    };
    // A parser reads CR LF, and a CR alone, as LF before anything else.
    let text = if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        text
    };
    let mut rest = text.as_ref();
    while let Some(at) = rest.find('&') {
        let after = &rest[at + 1..];
        match after.find(';').map(|end| &after[..end]) {
            Some(name) if reference_char(name).is_some() => rest = &after[name.len() + 1..],
            _ => {
                let shown: String = after.chars().take(12).collect();
                return Err(refuse(&format!(
                    "the reference or bare ampersand at \"&{shown}\""
                )));
            }
        }
    }
    Ok(text)
}
