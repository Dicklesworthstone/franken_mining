//! Label-anchored reader for the issuer's quarterly "Mine Statistics" workbooks (bd-gwf1.1; BD-322, WP-03).
//!
//! Blocks are found from the column-A text "For the (three|six|nine|twelve) months …", never from a row or
//! column number of an earlier vintage. On the `Minestats*` sheets the data columns are the ones whose block
//! header holds a year, and each column's site name comes from the row above, carried left across merged
//! blanks. Metric labels lose a trailing one- or two-digit footnote number, because the issuer renumbers
//! footnotes between files. The `QTD`/`YTD` summary sheets are read the same way, with each column header
//! mapped to a field id. The rules are those of research note W1 §3, §4 and §13.
//!
//! Every data cell becomes a typed value with its locator and its token as stored. The token set is a number,
//! `—` (with or without a trailing space), `n/a` and blank. A cell outside that set is refused by name and not
//! emitted. So is a block whose header names no known period, and a label repeated within a block.
//! A numeric zero stays a number: deciding that a zero in a divested site's column means "no value" belongs to
//! the subject-status registry (BD-332.S3), not to the reader.
//!
//! The reference is W1's openpyxl reader (`scripts/oracle/mine_stats_extract3.py`), written before this code.
//! The two reads are compared line by line: [`MineStatsRead::canonical_lines`] here and
//! `scripts/oracle/mine_stats_lines.py` there produce the same line format. Where the reference reader turns a
//! cell into text (labels, site names), this module follows Python's `str()` and whitespace rules.
//!
//! The issuer registry's `[[mine_stats_label]]` rows are the label vocabulary ([`LabelVocabulary`]). When it is
//! given, a data row whose `(section, label)` is not registered is refused by locator.
//!
//! Which rows are sub-rows of the row above comes from the same vocabulary (a label registered under a
//! section); W1's list (`CHILD_ROWS`) stands in only for a read without one. A summary header must print the
//! unit its field id promises (thousand ounces, kilotonnes, $/oz, $/lb), and a header naming no known field is
//! refused, never dropped.
//!
//! The reader reports what the file prints. W1-DR-01 (Porgera's stale share) and W1-DR-02 (the 2024 copper rows
//! labelled "(millions of pounds)" that hold kilotonnes) are registry data read by the ledger (`mine_ledger`,
//! `[[printed_share_correction]]` and `[[mine_stats_label_alias]]`); values keep the label as printed. The ledger
//! asks the region map (`[[region_member]]`) by release; values carry no map version.

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::Refusal;
use fmine_io::xlsx::{CellValue, QuarantineItem, Sheet, Workbook, col_index_to_letters};

/// Which kind of sheet a value was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// `QTD` and `YTD`: one row per site, columns are fields (cost of sales, cash costs, AISC, ounces).
    Summary,
    /// `Minestats1`–`Minestats4`: one column per site, rows are metrics.
    Minestats,
}

impl View {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Summary => "summary",
            Self::Minestats => "minestats",
        }
    }
}

/// A typed data cell. Placeholders keep their token exactly as stored (`"— "` keeps its trailing space).
#[derive(Debug, Clone, PartialEq)]
pub enum MineStatsCell {
    /// A number, with its text as stored (`"0"` for the numeric-zero placeholders of divested sites).
    Number { raw_text: String, value: f64 },
    /// `—`: no value reported.
    Nil { token: String },
    /// `n/a`: the metric does not apply to this site.
    NotApplicable { token: String },
    /// An empty cell in a row that has data in other columns.
    Missing,
}

impl MineStatsCell {
    /// `number`, `nil`, `na` or `missing`.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Number { .. } => "number",
            Self::Nil { .. } => "nil",
            Self::NotApplicable { .. } => "na",
            Self::Missing => "missing",
        }
    }

    /// The token in a canonical line: a number as its IEEE-754 bits in 16 hex digits (exact, no decimal
    /// formatting), a placeholder as stored, a missing cell as the empty string.
    fn canonical_token(&self) -> String {
        match self {
            Self::Number { value, .. } => format!("{:016x}", value.to_bits()),
            Self::Nil { token } | Self::NotApplicable { token } => token.clone(),
            Self::Missing => String::new(),
        }
    }
}

/// One data cell read from a Mine Statistics workbook.
#[derive(Debug, Clone, PartialEq)]
pub struct MineStatsValue {
    /// `<quarter>:<sheet>!<cell>`, e.g. `2026Q2:Minestats1!B10`.
    pub locator: String,
    pub sheet: String,
    pub cell: String,
    pub view: View,
    /// Length of the block's period in months: 3, 6, 9 or 12.
    pub months: u8,
    /// `2026Q2`, `2026H1`, `20269M` or `2026FY`: the year from the block header, the quarter from the file.
    pub period: String,
    /// The block header with whitespace collapsed, e.g. `For the three months ended June 30,`.
    pub period_label: String,
    /// The site header as printed (trimmed), e.g. `Carlin (61.5%)` or `Long Canyon (61.5%)1`.
    pub site_raw: String,
    /// The site without footnote number or ownership share, e.g. `Carlin`.
    pub site: String,
    /// The ownership share printed in the site header (`"61.5"`), or `None` where none is printed (100%).
    pub printed_share: Option<String>,
    /// `Minestats*`: the row label without its footnote number. Summary: the field id from the column header
    /// (e.g. `aisc_usd_per_oz`).
    pub label: String,
    /// The label (row label or column header) as printed, units included.
    pub label_as_printed: String,
    /// The footnote number stripped from a `Minestats*` row label.
    pub footnote: Option<u8>,
    /// For a sub-row (`Open Pit`, `Processed`, `Royalties`, …), the label of the row it belongs to.
    pub section: Option<String>,
    pub value: MineStatsCell,
}

impl MineStatsValue {
    /// `sheet \t cell \t view \t period \t site_raw \t site \t label \t section \t kind \t token`, the format of
    /// `scripts/oracle/mine_stats_lines.py` (section `-` when there is none).
    #[must_use]
    pub fn canonical_line(&self) -> String {
        let section = self
            .section
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("-");
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            self.sheet,
            self.cell,
            self.view.as_str(),
            self.period,
            self.site_raw,
            self.site,
            self.label,
            section,
            self.value.kind(),
            self.value.canonical_token()
        )
    }

    /// True for a numeric zero (`Number` whose value is 0).
    #[must_use]
    pub fn is_numeric_zero(&self) -> bool {
        matches!(self.value, MineStatsCell::Number { value, .. } if value == 0.0)
    }
}

/// A cell, block header, or workbook whose content the reader could not recognize.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellRefusal {
    /// `<quarter>:<sheet>!<cell>`, or the source workbook path for an empty-coverage refusal.
    pub locator: String,
    pub reason: String,
}

/// Everything read from one Mine Statistics workbook.
#[derive(Debug, Clone, PartialEq)]
pub struct MineStatsRead {
    pub quarter: String,
    /// Blocks located (`For the …` headers with a known period), summary and `Minestats*` together.
    pub blocks: usize,
    pub values: Vec<MineStatsValue>,
    pub refusals: Vec<CellRefusal>,
    /// Hidden sheets of the workbook. They are not read; they are named here so they are never skipped silently.
    pub hidden_sheets: Vec<String>,
    /// The column-A locator of the first row of each `Minestats*` label printed twice in one block (the second is
    /// refused): its values are read, and a reader that pairs them must not take them as the label's only print.
    pub repeated: Vec<String>,
}

impl MineStatsRead {
    /// Values of one kind (`number`, `nil`, `na`, `missing`).
    #[must_use]
    pub fn count(&self, kind: &str) -> usize {
        self.values
            .iter()
            .filter(|v| v.value.kind() == kind)
            .count()
    }

    #[must_use]
    pub fn numeric_zeros(&self) -> usize {
        self.values.iter().filter(|v| v.is_numeric_zero()).count()
    }

    /// Every value's canonical line, sorted.
    #[must_use]
    pub fn canonical_lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .values
            .iter()
            .map(MineStatsValue::canonical_line)
            .collect();
        lines.sort();
        lines
    }

    /// SHA-256 over the sorted canonical lines, each followed by `\n`.
    #[must_use]
    pub fn digest(&self) -> Digest32 {
        let mut text = String::new();
        for line in self.canonical_lines() {
            text.push_str(&line);
            text.push('\n');
        }
        sha256(text.as_bytes())
    }
}

/// Rows that belong to the row above them (W1's list, matched on the lower-cased label without footnote).
const CHILD_ROWS: &[&str] = &[
    "open pit ore",
    "open pit waste",
    "underground",
    "open pit",
    "oxide mill",
    "roasters",
    "autoclave",
    "heap leach",
    "open pit mined",
    "underground mined",
    "processed",
    "royalties",
    "depreciation",
    "total cash costs",
    "all-in sustaining costs",
    "minesite sustaining",
    "projects",
    "c1 cash costs",
];

/// The registered `Minestats*` row labels as `(section, label)` (`[[mine_stats_label]]` in the issuer registry).
pub type LabelVocabulary = BTreeSet<(Option<String>, String)>;

/// Reads every `QTD`, `YTD` and `Minestats*` sheet of `workbook`, registered for `quarter` (`YYYYQn`).
///
/// With a `vocabulary`, a `Minestats*` data row whose `(section, label)` is not registered is refused by
/// locator and not emitted, so a label first seen in a later vintage is named instead of read silently. Without
/// one, every label is read. A workbook with no recognized visible sheets, no reporting blocks, or
/// no typed observations retains its empty counts and a document-level [`CellRefusal`]. This also
/// makes a title-only source explicit; a zero, nil or missing value is still a typed observation.
/// A recognized block with no readable columns is refused at its header even when another block
/// supplies values. Empty blocks with usable column headers remain valid layout context.
/// A four-digit text year under a site is named as an unsupported column header, never coerced.
///
/// # Errors
/// Refuses (`FMINE-REF-506`, a registered input that cannot be read) when `quarter` is not `YYYYQn`: the
/// quarter digit is part of every quarterly
/// period code. Cell-level problems never fail the read; they are listed in [`MineStatsRead::refusals`].
pub fn read_mine_stats(
    workbook: &Workbook,
    quarter: &str,
    vocabulary: Option<&LabelVocabulary>,
) -> Result<MineStatsRead, Refusal> {
    let fq = quarter
        .split_once('Q')
        .filter(|(y, q)| {
            y.len() == 4
                && y.bytes().all(|b| b.is_ascii_digit())
                && matches!(*q, "1" | "2" | "3" | "4")
        })
        .and_then(|(_, q)| q.parse::<u8>().ok())
        .ok_or_else(|| {
            crate::input_refusal(format!(
                "Mine Statistics workbook {} registered for quarter {quarter:?}, not YYYYQn",
                workbook.artifact_path
            ))
        })?;
    let mut read = MineStatsRead {
        quarter: quarter.to_string(),
        blocks: 0,
        values: Vec::new(),
        refusals: Vec::new(),
        hidden_sheets: workbook
            .quarantined
            .iter()
            .filter_map(|q| match q {
                QuarantineItem::HiddenSheet { sheet_name, .. } => Some(sheet_name.clone()),
                QuarantineItem::FormulaErrorCell { .. } => None,
            })
            .collect(),
        repeated: Vec::new(),
    };
    let mut recognized_sheet = false;
    for sheet in &workbook.sheets {
        let name = sheet.name.as_str();
        if matches!(name, "QTD" | "YTD") || (fq == 1 && name == "Summary QTD") {
            recognized_sheet = true;
            read_summary(sheet, fq, &mut read);
        } else if name.starts_with("Minestats") {
            recognized_sheet = true;
            read_minestats(sheet, fq, vocabulary, &mut read);
        }
    }
    // DESIGN: a digest-valid but unrecognized layout cannot masquerade as a successful empty read.
    // Keep the missing denominator explicit without inventing cells or reading quarantined sheets.
    let coverage_refusal = if !recognized_sheet {
        Some("no recognized visible QTD, YTD or Minestats worksheet")
    } else if read.blocks == 0 {
        Some("recognized Mine Stats worksheets contain no reporting blocks")
    } else if read.values.is_empty() {
        Some("recognized Mine Stats reporting blocks contain no typed observations")
    } else {
        None
    };
    if let Some(reason) = coverage_refusal {
        read.refusals.push(CellRefusal {
            locator: workbook.artifact_path.clone(),
            reason: reason.to_string(),
        });
    }
    Ok(read)
}

fn read_summary(sheet: &Sheet, fq: u8, read: &mut MineStatsRead) {
    let cells = &sheet.cells_by_coord;
    for &(r, _) in cells.keys().filter(|(_, c)| *c == 1) {
        let Some((period_label, months)) = block_header(sheet, r, read) else {
            continue;
        };
        read.blocks += 1;
        let Some(mut rr) = r.checked_add(2) else {
            refuse(
                read,
                sheet,
                r,
                1,
                "summary block exceeds worksheet coordinates".into(),
            );
            continue;
        };
        let header_row = rr - 1;
        let mut fields = Vec::new();
        let mut year = None;
        let mut previous: u32 = 0;
        // A year supports only its contiguous header group. A gap or a new, malformed year cannot borrow
        // the previous group's year; explicit adjacent year anchors need no separator column.
        for (&(_, c), _) in cells.range((header_row, 2)..=(header_row, u32::MAX)) {
            if previous.checked_add(1) != Some(c)
                || py_str(sheet, r, c).is_some_and(|s| !py_strip(&s).is_empty())
            {
                year = integer_text(sheet, r, c)
                    .filter(|y| y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()));
            }
            previous = c;
            let Some(header) = py_str(sheet, header_row, c).filter(|s| !py_strip(s).is_empty())
            else {
                year = None;
                continue;
            };
            let field = summary_field(&header)
                .and_then(|id| {
                    id.ok_or_else(|| format!("summary header {header:?} names no known field"))
                })
                .and_then(|id| {
                    if fields
                        .iter()
                        .any(|(_, seen, _, y)| seen == &id && Some(y) == year.as_ref())
                    {
                        year = None;
                    }
                    let y = year
                        .clone()
                        .ok_or("summary field lacks an unambiguous four-digit year")?;
                    Ok((c, id, header, y))
                });
            match field {
                Ok(field) => fields.push(field),
                Err(reason) => refuse(read, sheet, header_row, c, reason),
            }
        }
        if fields.is_empty() {
            refuse(
                read,
                sheet,
                r,
                1,
                "summary block has no readable metric columns with an unambiguous four-digit year"
                    .into(),
            );
        }
        while let Some(site_cell) = py_str(sheet, rr, 1) {
            if footnote_line(&site_cell) || site_cell.starts_with("For the") {
                break;
            }
            for (c, id, header, year) in &fields {
                push_value(
                    read,
                    sheet,
                    (rr, *c),
                    View::Summary,
                    (months, period_code(year, months, fq), &period_label),
                    &site_cell,
                    (id.clone(), header.clone(), None, None),
                );
            }
            let Some(next) = rr.checked_add(1) else { break };
            rr = next;
        }
    }
}

fn read_minestats(
    sheet: &Sheet,
    fq: u8,
    vocabulary: Option<&LabelVocabulary>,
    read: &mut MineStatsRead,
) {
    // A sub-row is a label the registry lists under a section; W1's list stands in only when no vocabulary is
    // registered (test_child_rows_equal_the_registered_sections keeps the two equal).
    let children: BTreeSet<String> = match vocabulary {
        Some(v) => v
            .iter()
            .filter(|(section, _)| section.is_some())
            .map(|(_, label)| label.to_lowercase())
            .collect(),
        None => CHILD_ROWS.iter().map(|s| (*s).to_string()).collect(),
    };
    let cells = &sheet.cells_by_coord;
    let max_row = cells.keys().next_back().map_or(0, |(r, _)| *r);
    let mut r = 1;
    while r <= max_row {
        let Some((period_label, months)) = block_header(sheet, r, read) else {
            r += 1;
            continue;
        };
        if r == 1 {
            refuse(
                read,
                sheet,
                r,
                1,
                "block header on row 1 has no site row above it".to_string(),
            );
            r += 1;
            continue;
        }
        read.blocks += 1;
        let site_row = r - 1;
        let mut columns = Vec::new();
        for (&(_, c), _) in cells.range((r, 2)..=(r, u32::MAX)) {
            let Some(year) = integer_text(sheet, r, c) else {
                // A printed year under a site identifies a candidate column even when Excel stores
                // it as text. Naming that unsupported header keeps a neighboring valid column from
                // hiding lost observations; blanks, notes and stray formulas remain outside it.
                if sheet.cell(r, c).is_some_and(|cell| {
                    matches!(&cell.value, CellValue::Text(year)
                        if year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit()))
                }) && site_at_or_left(sheet, site_row, c).is_some()
                {
                    refuse(
                        read,
                        sheet,
                        r,
                        c,
                        "Minestats year is stored as text; a numeric integer year is required"
                            .into(),
                    );
                }
                continue;
            };
            match site_at_or_left(sheet, site_row, c) {
                Some(site) => columns.push((c, year, site)),
                None => refuse(
                    read,
                    sheet,
                    site_row,
                    c,
                    "no site name at or left of this cell".to_string(),
                ),
            }
        }
        if columns.is_empty() {
            refuse(
                read,
                sheet,
                r,
                1,
                "Minestats block has no readable numeric-year columns with a site name".into(),
            );
        }
        let mut parent: Option<String> = None;
        let mut seen: BTreeMap<(Option<String>, String), u32> = BTreeMap::new();
        let mut rr = r + 1;
        while rr <= max_row {
            let Some(cell_text) = py_str(sheet, rr, 1) else {
                rr += 1;
                continue;
            };
            let printed = py_strip(&cell_text);
            if footnote_line(printed)
                || printed.starts_with("BARRICK")
                || printed.starts_with("Mine Statistics")
                || printed.starts_with("For the")
            {
                break;
            }
            let (label, footnote) = strip_footnote(printed);
            let section = if parent.is_some() && children.contains(&label.to_lowercase()) {
                parent.clone()
            } else {
                parent = Some(label.clone());
                None
            };
            let has_data = columns.iter().any(|(c, _, _)| sheet.cell(rr, *c).is_some());
            let first = has_data
                .then(|| *seen.entry((section.clone(), label.clone())).or_insert(rr))
                .filter(|first| *first != rr);
            if let Some(first) = first {
                let at = format!("{}:{}!A{first}", read.quarter, sheet.name);
                if !read.repeated.contains(&at) {
                    read.repeated.push(at);
                }
                refuse(
                    read,
                    sheet,
                    rr,
                    1,
                    format!("label {label:?} appears twice in this block"),
                );
            } else if has_data
                && vocabulary.is_some_and(|v| !v.contains(&(section.clone(), label.clone())))
            {
                refuse(
                    read,
                    sheet,
                    rr,
                    1,
                    format!(
                        "label {label:?} (section {section:?}) is not in the registered Mine Stats \
                         vocabulary; add a [[mine_stats_label]] row once the label is understood"
                    ),
                );
            } else if has_data {
                for (c, year, site) in &columns {
                    push_value(
                        read,
                        sheet,
                        (rr, *c),
                        View::Minestats,
                        (months, period_code(year, months, fq), &period_label),
                        site,
                        (
                            label.clone(),
                            printed.to_string(),
                            footnote,
                            section.clone(),
                        ),
                    );
                }
            }
            rr += 1;
        }
        r = rr;
    }
}

/// `(label, label as printed, footnote, section)` of a value.
type LabelParts = (String, String, Option<u8>, Option<String>);

fn push_value(
    read: &mut MineStatsRead,
    sheet: &Sheet,
    (row, col): (u32, u32),
    view: View,
    (months, period, period_label): (u8, String, &str),
    site_cell: &str,
    (label, label_as_printed, footnote, section): LabelParts,
) {
    let value = match typed_cell(sheet, row, col) {
        Ok(v) => v,
        Err(reason) => {
            refuse(read, sheet, row, col, reason);
            return;
        }
    };
    let cell = format!("{}{row}", col_index_to_letters(col));
    read.values.push(MineStatsValue {
        locator: format!("{}:{}!{cell}", read.quarter, sheet.name),
        sheet: sheet.name.clone(),
        cell,
        view,
        months,
        period,
        period_label: period_label.to_string(),
        site_raw: py_strip(site_cell).to_string(),
        site: site_name(site_cell),
        printed_share: printed_share(site_cell).map(str::to_string),
        label,
        label_as_printed,
        footnote,
        section,
        value,
    });
}

fn refuse(read: &mut MineStatsRead, sheet: &Sheet, row: u32, col: u32, reason: String) {
    let column = col_index_to_letters(col);
    read.refusals.push(CellRefusal {
        locator: format!("{}:{}!{column}{row}", read.quarter, sheet.name),
        reason,
    });
}

/// The block header on row `r`, if column A starts with `For the`: the collapsed text and the period length.
/// A header that names no three/six/nine/twelve-month period is refused and is not a block.
fn block_header(sheet: &Sheet, r: u32, read: &mut MineStatsRead) -> Option<(String, u8)> {
    let text = match &sheet.cell(r, 1)?.value {
        CellValue::Text(s) | CellValue::Placeholder(s) | CellValue::FormulaError(s) => s,
        CellValue::Number(_) => return None,
    };
    if !py_strip(text).starts_with("For the") {
        return None;
    }
    let label = collapse(text);
    let lower = label.to_lowercase();
    let months = [("three", 3), ("six", 6), ("nine", 9), ("twelve", 12)]
        .into_iter()
        .find(|(word, _)| lower.contains(word))
        .map(|(_, m)| m);
    if months.is_none() {
        refuse(
            read,
            sheet,
            r,
            1,
            format!("block header {label:?} names no three, six, nine or twelve month period"),
        );
    }
    months.map(|m| (label, m))
}

fn period_code(year: &str, months: u8, fq: u8) -> String {
    match months {
        3 => format!("{year}Q{fq}"),
        6 => format!("{year}H1"),
        9 => format!("{year}9M"),
        _ => format!("{year}FY"),
    }
}

fn typed_cell(sheet: &Sheet, row: u32, col: u32) -> Result<MineStatsCell, String> {
    let Some(cell) = sheet.cell(row, col) else {
        return Ok(MineStatsCell::Missing);
    };
    match &cell.value {
        CellValue::Number(v) => Ok(MineStatsCell::Number {
            raw_text: cell.number_text.clone().unwrap_or_else(|| v.to_string()),
            value: *v,
        }),
        CellValue::Placeholder(t) | CellValue::Text(t) => match py_strip(t) {
            "—" => Ok(MineStatsCell::Nil { token: t.clone() }),
            "n/a" => Ok(MineStatsCell::NotApplicable { token: t.clone() }),
            _ => Err(format!(
                "token {t:?} is outside the set (a number, —, n/a, blank)"
            )),
        },
        CellValue::FormulaError(t) => Err(format!("formula error {t:?} in a data cell")),
    }
}

fn summary_numeric_note(text: &str) -> &str {
    let text = text.trim_start();
    if let Some(note) = text.strip_prefix('(')
        && let Some((digits, rest)) = note.split_once(')')
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        return rest.trim_start();
    }
    text.trim_start_matches(|c: char| c.is_ascii_digit())
        .trim_start()
}

/// Explicit denominators may only extend the standard sold-unit cost definition, never change its basis.
fn supported_sold_cost_header(raw: &str, field: &str, metal: &str) -> bool {
    let names: &[&str] = match field {
        "cos" => &["total cost of sales", "cost of sales"],
        "tcc" => &["total cash costs"],
        "c1" => &["c1 cash costs"],
        "aisc" => &["all-in sustaining costs"],
        _ => return false,
    };
    let (unit, sold) = if metal == "au" {
        ("($/oz)", ["per sold ounce", "per ounce sold"])
    } else {
        ("($/lb)", ["per sold pound", "per pound sold"])
    };
    names.iter().any(|name| {
        let Some(rest) = raw.strip_prefix(name) else {
            return false;
        };
        let Some(rest) = summary_numeric_note(rest).strip_prefix(unit) else {
            return false;
        };
        let rest = summary_numeric_note(rest);
        sold.iter().any(|suffix| {
            rest.strip_prefix(suffix)
                .is_some_and(|tail| summary_numeric_note(tail).is_empty())
        })
    })
}

/// The summary field id of a column header, or `None` for a column that is not read. A header that names a
/// field but no metal is refused (`Err`).
fn summary_field(header: &str) -> Result<Option<String>, String> {
    let raw = collapse(header).to_lowercase();
    let n: String = raw.chars().filter(|c| !c.is_ascii_digit()).collect();
    // A cost header can explicitly name its denominator ("per ounce sold"). It remains a rate,
    // provided the exact name, unit and denominator retain the field's standard cost definition.
    let field = if n.contains("cost of sales") {
        "cos"
    } else if n.contains("total cash costs") {
        "tcc"
    } else if n.contains("c cash costs") {
        "c1"
    } else if n.contains("all-in sustaining") {
        "aisc"
    } else if n.contains("produced") && raw.contains("100%") {
        "prod_100"
    } else if n.contains("produced") && n.contains("attributable") {
        "prod_attr"
    } else if n.contains("sold") {
        "sold_attr"
    } else {
        return Ok(None);
    };
    let metal = if n.contains("gold") || n.contains("$/oz") {
        "au"
    } else if n.contains("copper") || n.contains("$/lb") {
        "cu"
    } else {
        return Err(format!(
            "summary header {header:?} names field {field} but no metal (gold, copper, $/oz, $/lb)"
        ));
    };
    // The unit the field id promises must be the one printed: ounces in thousands, copper in kilotonnes, costs
    // per ounce or per pound. Any other unit is refused rather than emitted under a wrong unit.
    let quantity = matches!(field, "prod_100" | "prod_attr" | "sold_attr");
    // DESIGN (bd-m4cr). Keep the basis on the cited header. Copying its percentage
    // into diagnostic prose blocks even unrelated gold Claims at the citation gate.
    if quantity && metal == "cu" && raw.contains("(mlbs ") {
        return Err("copper summary quantity is in Mlbs but requires kt".into());
    }
    let spellings: &[&str] = match (quantity, metal) {
        (true, "au") => &["(000s oz"],
        (true, _) => &["(kt ", "(thousands of tonnes"],
        (false, "au") => &["($/oz)"],
        (false, _) => &["($/lb)"],
    };
    if !spellings.iter().any(|u| raw.contains(u)) {
        return Err(format!(
            "summary header {header:?} names field {field} but not its unit {:?}",
            spellings[0].trim_matches(|c| c == '(' || c == ')' || c == ' ')
        ));
    }
    if !quantity
        && (n.contains("sold") || n.contains("produced"))
        && !supported_sold_cost_header(&raw, field, metal)
    {
        return Err(format!(
            "summary header {header:?} changes or ambiguously qualifies the sold-unit cost definition"
        ));
    }
    Ok(Some(match (field, metal) {
        ("prod_100" | "prod_attr" | "sold_attr", "au") => format!("au_{field}_koz"),
        ("prod_100" | "prod_attr" | "sold_attr", _) => format!("cu_{field}_kt"),
        (_, "au") => format!("{field}_usd_per_oz"),
        _ => format!("{field}_usd_per_lb"),
    }))
}

/// The site name for column `col`: the site row's text at `col`, or the nearest non-empty cell to its left
/// (a merged header is stored in its first cell only), trimmed.
fn site_at_or_left(sheet: &Sheet, site_row: u32, col: u32) -> Option<String> {
    let mut c = col;
    while c >= 2 && sheet.cell(site_row, c).is_none() {
        c -= 1;
    }
    py_str(sheet, site_row, c).map(|s| py_strip(&s).to_string())
}

/// The text of an integer-typed number (stored without `.` or an exponent), as Python's `int` prints it.
fn integer_text(sheet: &Sheet, row: u32, col: u32) -> Option<String> {
    let text = sheet.cell(row, col)?.number_text.as_deref()?;
    if text.contains(['.', 'e', 'E']) {
        return None;
    }
    text.parse::<i128>().ok().map(|i| i.to_string())
}

/// `str(value)` of a cell as the reference reader sees it: text as stored; an integer-typed number as its
/// integer; a float-typed number in Rust's `{:?}` form, which equals Python's `repr` outside exponent notation.
fn py_str(sheet: &Sheet, row: u32, col: u32) -> Option<String> {
    let cell = sheet.cell(row, col)?;
    Some(match &cell.value {
        CellValue::Text(s) | CellValue::Placeholder(s) | CellValue::FormulaError(s) => s.clone(),
        CellValue::Number(v) => integer_text(sheet, row, col).unwrap_or_else(|| format!("{v:?}")),
    })
}

/// A footnote line under a table (`"1 Barrick's share …"`): leading digits followed by whitespace.
fn footnote_line(s: &str) -> bool {
    let t = s.trim_start_matches(py_space);
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && t[digits..].chars().next().is_some_and(py_space)
}

/// Python's `str.isspace`, which `\s` and `strip()` use in the reference reader: Unicode `White_Space` plus the
/// ASCII information separators U+001C–U+001F.
fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(py_space)
}

/// Whitespace runs collapsed to one space, ends trimmed (`re.sub(r'\s+', ' ', s).strip()`).
fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for part in s.split(py_space).filter(|p| !p.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(part);
    }
    out
}

/// A label without its trailing footnote number: `"Total cash costs3"` gives `("Total cash costs", Some(3))`.
/// Only a run of one or two digits directly after a character that is neither a digit nor a space counts
/// (`^(.*?[^\d\s])(\d{1,2})$`), so `"Q2 2026"` and `"Tonnes (000s)"` are unchanged. Whitespace is collapsed.
#[must_use]
pub fn strip_footnote(label: &str) -> (String, Option<u8>) {
    let s = collapse(label);
    let digits = s.bytes().rev().take_while(u8::is_ascii_digit).count();
    let cut = s.len() - digits;
    let before = s[..cut].chars().next_back();
    if (1..=2).contains(&digits)
        && before.is_some_and(|c| !py_space(c))
        && !s.ends_with("%)")
        && let Ok(n) = s[cut..].parse::<u8>()
    {
        return (py_strip(&s[..cut]).to_string(), Some(n));
    }
    (s, None)
}

/// Byte range of the first `(<digits and dots>%)` group in `s`.
fn share_span(s: &str) -> Option<(usize, usize)> {
    let b = s.as_bytes();
    (0..b.len()).find_map(|i| {
        if b[i] != b'(' {
            return None;
        }
        let digits = b[i + 1..]
            .iter()
            .take_while(|c| c.is_ascii_digit() || **c == b'.')
            .count();
        let end = i + 1 + digits;
        (digits > 0 && b.get(end) == Some(&b'%') && b.get(end + 1) == Some(&b')'))
            .then_some((i, end + 2))
    })
}

/// The ownership share printed in a site header (`"Carlin (61.5%)"` gives `"61.5"`), or `None`.
#[must_use]
pub fn printed_share(site: &str) -> Option<&str> {
    share_span(site).map(|(start, end)| &site[start + 1..end - 2])
}

/// A site header without footnote number or ownership share; `Copper - Total` reads as `Total Copper`.
#[must_use]
pub fn site_name(raw: &str) -> String {
    let (s, _) = strip_footnote(raw);
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some((start, end)) = share_span(rest) {
        out.push_str(rest[..start].trim_end_matches(py_space));
        rest = &rest[end..];
    }
    out.push_str(rest);
    match py_strip(&out) {
        "Copper - Total" => "Total Copper".to_string(),
        other => other.to_string(),
    }
}

/// Sites the M0 target-cell census excludes: region and metal totals, and the Nevada Gold Mines aggregate.
const AGGREGATES: &[&str] = &[
    "North America",
    "Latin America & Asia Pacific",
    "South America & Asia Pacific",
    "Africa & Middle East",
    "Rest of World",
    "Total Gold",
    "Total Copper",
    "Nevada Gold Mines LLC",
];

/// True for a cell of the M0 target-cell census (W1 §4): the five per-site fields of the current quarter.
/// Cost of sales, total cash costs or C1, and AISC come from the `QTD` sheet; processed grade and site recovery
/// from the three-month `Minestats*` blocks. Aggregates are excluded and `current_year` is the file's year.
#[must_use]
pub fn is_m0_target(v: &MineStatsValue, current_year: &str) -> bool {
    if !v.period.starts_with(current_year) || v.months != 3 || AGGREGATES.contains(&v.site.as_str())
    {
        return false;
    }
    match v.view {
        View::Summary => {
            v.sheet == "QTD"
                && matches!(
                    v.label.as_str(),
                    "cos_usd_per_oz"
                        | "tcc_usd_per_oz"
                        | "aisc_usd_per_oz"
                        | "cos_usd_per_lb"
                        | "c1_usd_per_lb"
                        | "aisc_usd_per_lb"
                )
        }
        View::Minestats => {
            (v.label == "Processed"
                && v.section
                    .as_deref()
                    .is_some_and(|s| s.starts_with("Average grade")))
                || (v.label == "Recovery rate (percent)" && v.section.is_none())
        }
    }
}

include!("../../xtask/testdata/public_mine_stats_unit_tests.rs");
