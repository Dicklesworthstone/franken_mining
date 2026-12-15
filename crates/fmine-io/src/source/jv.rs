//! DESIGN (bd-xzvb.1). JV-sensitive gold prints from paired public releases.
//! The registry pins original bytes. Human transcription remains separate.
//! Determinism: Exact

use std::path::Path;

use fmine_core::{Digest32, anchor::SourceAnchor};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_registry::sources::{HtmlSourceRow, RegisteredSource, SourceKind, is_date};

use crate::{HTML_MAX_BYTES, HtmlSourceCell, HtmlSourceTable, xlsx::Workbook};

type Result<T> = std::result::Result<T, Refusal>;

/// One whole-koz print and the cells declaring its period, unit and interest.
pub struct Print {
    pub issuer: &'static str,
    pub koz: u32,
    pub raw_token: String,
    pub project_basis: bool,
    pub source: SourceAnchor,
    pub context: Vec<SourceAnchor>,
    pub published_at: String,
    pub published_at_basis: String,
}

pub struct Comparison {
    pub name: &'static str,
    pub scope: String,
    pub prints: Vec<Print>,
    /// Tenths of one percent, in Barrick then partner order (E457, E672, E560).
    pub interests: [i128; 2],
}

pub struct Request<'a> {
    pub asset: &'a str,
    pub period: &'a str,
    pub cut: &'a str,
    pub sold: bool,
}

pub(super) fn invalid(what: impl std::fmt::Display) -> Refusal {
    Refusal::new(RefusalCode::SourceCellUnusable208, format!("JV: {what}"))
}

fn unavailable(what: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NoClaimInDomain201, what.into())
}

pub(super) fn unique<T>(mut rows: impl Iterator<Item = T>, label: &str) -> Result<T> {
    match (rows.next(), rows.next()) {
        (Some(row), None) => Ok(row),
        _ => Err(Refusal::new(
            RefusalCode::NonIdentifiableAttribution104,
            format!("expected exactly one {label}"),
        )),
    }
}

fn verified(root: &Path, path: &str, size: u64, hash: &str, limit: usize) -> Result<Vec<u8>> {
    let missing = |e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("{path}: {e}"),
        )
    };
    let file = root.join(path).canonicalize().map_err(missing)?;
    if !file.starts_with(root.canonicalize().map_err(missing)?) {
        return Err(invalid("registered file outside the workspace"));
    }
    let (data, anchor) = super::read_bytes(&file, "JV filing", limit as u64)?;
    if data.len() as u64 != size || Digest32(anchor.artifact_sha256).to_hex() != hash {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            format!("registered size or SHA-256 differs for {path}"),
        ));
    }
    Ok(data)
}

/// Check the publication dates of both originals before opening either file.
///
/// # Errors
/// Refuses missing releases, ambiguous or changed bytes, unsupported labels and non-whole prints.
pub fn read(
    root: &Path,
    dir: &str,
    workbooks: &[RegisteredSource],
    filings: &[HtmlSourceRow],
    request: Request<'_>,
) -> Result<Comparison> {
    let Request {
        asset,
        period,
        cut,
        sold,
    } = request;
    let (month, end) = match period {
        "2025Q1" | "2026Q1" => ("March 31", "03-31"),
        "2025Q2" | "2026Q2" => ("June 30", "06-30"),
        "2025Q3" | "2026Q3" => ("September 30", "09-30"),
        "2025Q4" if asset != "kibali" => return Err(unavailable("no standalone Newmont Q4 10-Q")),
        "2025Q4" | "2023FY" | "2024FY" | "2025FY" => ("December 31", "12-31"),
        _ => return Err(unavailable("expected FY2023–FY2025 or 2025Q1–2026Q3")),
    };
    let year = &period[..4];
    let annual = period.ends_with("FY");
    let release = period.replace("FY", "Q4");
    let (name, label, interests) = match asset {
        "ngm" => (
            "Nevada Gold Mines",
            "Nevada Gold Mines LLC (61.5%)",
            [615, 385],
        ),
        "pueblo_viejo" => ("Pueblo Viejo", "Pueblo Viejo (60%)", [600, 400]),
        "kibali" => ("Kibali", "Kibali (45%)", [450, 450]),
        _ => return Err(unavailable("unknown JV asset")),
    };
    let form = match (asset, annual) {
        ("kibali", true) => "20-F",
        ("kibali", false) => "6-K",
        (_, true) => "10-K",
        (_, false) => "10-Q",
    };
    let prefix = format!("FACT: SEC {form} ");
    let mut candidates = filings
        .iter()
        .filter(|f| f.release == release && f.published_at_basis.starts_with(&prefix))
        .peekable();
    if candidates.peek().is_none() {
        return Err(unavailable(format!("no registered {form} for {period}")));
    }
    let filing = unique(candidates, form)?;
    let book = unique(
        workbooks
            .iter()
            .filter(|w| w.kind == SourceKind::MineStats && w.quarter == release),
        &format!("{release} Mine Stats workbook"),
    )?;
    let date = book
        .published_at
        .as_deref()
        .ok_or_else(|| invalid("missing workbook date"))?;
    let basis = book
        .published_at_basis
        .as_ref()
        .ok_or_else(|| invalid("missing workbook date basis"))?;
    for published in [date, &filing.published_at] {
        if !is_date(cut) || !is_date(published) || published < format!("{year}-{end}").as_str() {
            return Err(Refusal::new(
                RefusalCode::SupportMismatch102,
                "invalid cut or publication before period end",
            ));
        }
        if published > cut {
            return Err(Refusal::new(
                RefusalCode::AssayLookahead108,
                format!("{period} publication {published} follows {cut}"),
            ));
        }
    }
    let path = format!("{dir}/{}", book.file_name);
    let bytes = verified(
        root,
        &path,
        book.bytes,
        &book.sha256_hex,
        crate::zip_inflate::MAX_ARCHIVE_BYTES,
    )?;
    let workbook = Workbook::from_bytes(path, &bytes).map_err(invalid)?;
    let (tab, months) = if annual {
        ("YTD", "twelve")
    } else {
        ("QTD", "three")
    };
    let sheet = workbook
        .sheet(tab)
        .ok_or_else(|| invalid(format!("missing {tab}")))?;
    let cell = |r, c| {
        sheet
            .cell(r, c)
            .ok_or_else(|| invalid(format!("missing {tab} row {r} column {c}")))
    };
    let row = unique(
        sheet.find_rows_by_label(name).into_iter().filter(|&r| {
            sheet
                .cell(r, 1)
                .and_then(|c| c.value.as_text())
                .is_some_and(|text| text.starts_with(name))
        }),
        &format!("{name} {tab} row"),
    )?;
    let site = cell(row, 1)?;
    let span = cell(3, 1)?;
    let vintage = cell(3, 2)?;
    let suffix = site
        .value
        .as_text()
        .and_then(|s| s.strip_prefix(label))
        .ok_or_else(|| invalid(label))?;
    if span.value.as_text() != Some(&format!("For the {months} months ended {month},"))
        || vintage.number_text.as_deref() != Some(year)
        || (asset != "ngm" && !suffix.is_empty())
    {
        return Err(invalid(format!("{tab} site, share or period changed")));
    }
    let mut extra = Vec::new();
    let scope = if asset == "ngm" {
        if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid("missing NGM scope marker"));
        }
        let marker = format!("{suffix} ");
        let (note, text) = unique(
            sheet.cells_by_coord.values().filter_map(|c| {
                let s = c.value.as_text()?;
                (s.starts_with(&marker) && s.contains("61.5% interest in Carlin")).then_some((c, s))
            }),
            "NGM operating scope note",
        )?;
        if !["Cortez", "Turquoise Ridge", "Phoenix"]
            .iter()
            .all(|n| text.contains(n))
        {
            return Err(invalid("NGM operations changed"));
        }
        extra.push(workbook.make_anchor(tab, &note.cell_ref));
        format!(
            "Conditional on equal operating scope. Confirm Long Canyon treatment before attributing a difference. Barrick {tab}!{} reads “{}”",
            note.cell_ref,
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        )
    } else if asset == "kibali" {
        "SOKIMO's 10% is outside this comparison (E560).".into()
    } else {
        "Newmont reports attributable production under equity method investments.".into()
    };
    let mut prints = Vec::new();
    for (col, heading) in [
        (2, "Gold produced (000s ozs 100% basis)"),
        (3, "Gold produced (000s ozs attributable share)"),
        (4, "Gold sold (000s ozs attributable share)"),
    ] {
        if (col == 4) != sold {
            continue;
        }
        let header = cell(4, col)?;
        let value = cell(row, col)?;
        let displayed = value
            .displayed()
            .and_then(std::result::Result::ok)
            .ok_or_else(|| invalid(&value.cell_ref))?
            .text();
        if header.value.as_text() != Some(heading) || value.number_text.as_ref() != Some(&displayed)
        {
            return Err(invalid(format!(
                "{tab} column {col} basis or display changed"
            )));
        }
        prints.push(Print {
            issuer: "barrick",
            koz: displayed.parse().map_err(|_| invalid(&value.cell_ref))?,
            raw_token: displayed,
            project_basis: col == 2,
            source: workbook.make_anchor(tab, &value.cell_ref),
            context: [span, vintage, header, site]
                .map(|c| workbook.make_anchor(tab, &c.cell_ref))
                .into_iter()
                .chain(extra.iter().cloned())
                .collect(),
            published_at: date.into(),
            published_at_basis: basis.clone(),
        });
    }
    let path = format!("{}/{}", filing.dir, filing.file);
    let limit = if annual {
        32 * 1024 * 1024
    } else {
        HTML_MAX_BYTES
    };
    let raw = verified(root, &path, filing.bytes, &filing.sha256, limit).map_err(|cause| {
        Refusal::new(
            RefusalCode::StaleAnchor502,
            format!("{} ({}): {}", filing.file, cause.code, cause.what),
        )
    })?;
    let partner = if form == "6-K" {
        super::kibali::operating(&path, &raw, filing, month, sold)?
    } else {
        let mut sec = Filing {
            path: &path,
            text: std::str::from_utf8(&raw).map_err(invalid)?,
            digest: fmine_core::hash::sha256(&raw).0,
            context: Vec::new(),
        };
        let (issuer, amount) = if asset == "kibali" {
            ("anglogold_ashanti", sec.anglogold(year, sold)?)
        } else {
            ("newmont", sec.newmont(period, month, asset, sold)?)
        };
        Print {
            issuer,
            koz: amount.1.replace(',', "").parse().map_err(invalid)?,
            raw_token: amount.1,
            project_basis: false,
            source: amount.0,
            context: sec.context,
            published_at: filing.published_at.clone(),
            published_at_basis: filing.published_at_basis.clone(),
        }
    };
    prints.push(partner);
    Ok(Comparison {
        name,
        scope,
        prints,
        interests,
    })
}

type Amount = (SourceAnchor, String);

struct Filing<'a> {
    path: &'a str,
    text: &'a str,
    digest: [u8; 32],
    context: Vec<SourceAnchor>,
}

// DESIGN. Table numbers and cell ordinals refer to the original, unexpanded
// XHTML. Empty cells count once. A colspan cannot duplicate a printed amount.
struct Table {
    n: usize,
    grid: HtmlSourceTable,
}

fn compact(s: &str) -> String {
    s.split_whitespace().collect()
}

impl Table {
    fn cell(&self, r: usize, c: usize) -> Result<&HtmlSourceCell> {
        self.grid
            .cells()
            .iter()
            .filter(|x| x.row() == r)
            .nth(c - 1)
            .ok_or_else(|| invalid(format!("missing t{} r{r} c{c}", self.n)))
    }

    fn row(&self, label: &str) -> Result<usize> {
        let wanted = compact(label);
        let cell = unique(
            self.grid
                .cells()
                .iter()
                .filter(|x| x.column() == 1 && compact(x.text()) == wanted),
            &format!("{label} in table {}", self.n),
        )?;
        Ok(cell.row())
    }
}

impl Filing<'_> {
    fn anchor(&self, locator: String) -> SourceAnchor {
        SourceAnchor::new(self.path, self.digest, locator)
    }

    fn table(&self, n: usize) -> Result<Table> {
        // FACT (registries/sources). Annual originals exceed the HTML document
        // limit. Bind the whole file above and parse only the pinned table.
        let start = self
            .text
            .match_indices("<table")
            .nth(n - 1)
            .map(|(i, _)| i)
            .ok_or_else(|| invalid(format!("missing table {n}")))?;
        let tail = &self.text[start..];
        let end = tail
            .find("</table>")
            .ok_or_else(|| invalid("unclosed SEC table"))?
            + 8;
        if end > HTML_MAX_BYTES || self.text[..start].matches("</table>").count() != n - 1 {
            return Err(invalid(format!("unbounded or ambiguous table {n}")));
        }
        let grid = unique(
            crate::html_tables(&tail[..end], true)?.into_iter(),
            "SEC table",
        )?;
        Ok(Table { n, grid })
    }

    fn cite(&mut self, t: &Table, r: usize, c: usize) -> Result<String> {
        let text = t.cell(r, c)?.text();
        self.context
            .push(self.anchor(format!("t{} r{r} c{c}", t.n)));
        Ok(compact(text))
    }

    fn check(&mut self, t: &Table, cells: &[(usize, usize, &str)]) -> Result<()> {
        for &(r, c, wanted) in cells {
            if self.cite(t, r, c)? != compact(wanted) {
                return Err(invalid(format!(
                    "{} t{} r{r} c{c} expected {wanted}",
                    self.path, t.n
                )));
            }
        }
        Ok(())
    }

    fn amount(&self, t: &Table, r: usize, c: usize) -> Result<Amount> {
        let cell = t.cell(r, c)?;
        let at = format!("t{} r{r} c{c}", t.n);
        let token = cell.text();
        let mut groups = token.split(',');
        let first = groups.next().unwrap_or_default();
        if cell.number().is_none()
            || cell.row_span() != 1
            || first.is_empty()
            || !first.bytes().all(|b| b.is_ascii_digit())
            || (token.contains(',') && first.len() > 3)
            || groups.any(|g| g.len() != 3 || !g.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(invalid(format!("{} {at} expected whole koz", self.path)));
        }
        Ok((self.anchor(at), token.into()))
    }

    fn note(&mut self, after: usize, phrase: &str) -> Result<()> {
        let between = self
            .text
            .split("</table>")
            .nth(after)
            .and_then(|s| s.split("<table").next())
            .unwrap_or_default();
        if between.matches(phrase).count() != 1 {
            return Err(invalid(format!("expected {phrase} after table {after}")));
        }
        self.context
            .push(self.anchor(format!("after t{after}: {phrase}")));
        Ok(())
    }

    fn anglogold(&mut self, year: &str, sold: bool) -> Result<Amount> {
        let production = self.table(27)?;
        let r = production.row("Kibali (Attr. 45%)")?;
        let title = if year == "2023" {
            "Attributable gold production(000oz)"
        } else {
            "Gold production(000oz)"
        };
        self.check(&production, &[(2, 2, title), (r, 1, "Kibali (Attr. 45%)")])?;
        let sales = self.table(match year {
            "2023" => 67,
            "2024" => 74,
            _ => 84,
        })?;
        self.check(
            &sales,
            &[
                (3, 1, &format!("For the year ended 31 December {year}")),
                (7, 3, "Kibali"),
            ],
        )?;
        if sold {
            let label = if year == "2023" {
                "Gold sold - oz (000)(2)"
            } else {
                "Gold sold - oz (000)"
            };
            let row = sales.row(label)?;
            self.cite(&sales, row, 1)?;
            self.amount(&sales, row, 3)
        } else {
            self.amount(&production, r, 2)
        }
    }

    fn newmont(&mut self, period: &str, month: &str, asset: &str, sold: bool) -> Result<Amount> {
        // FACT. Original SEC tables, counted from one (repro/barrick/jv_review.py).
        // The second column below names the property table for a 10-K, the
        // ounces-sold reconciliation for a 10-Q.
        let (prod, detail) = match period {
            "2023FY" => (80, 24),
            "2024FY" => (81, 22),
            "2025FY" => (74, 23),
            "2025Q1" => (63, 76),
            "2025Q2" => (71, 85),
            "2025Q3" => (70, 84),
            "2026Q1" => (60, 69),
            "2026Q2" | "2026Q3" => (65, 75),
            _ => return Err(unavailable("missing Newmont release")),
        };
        let annual = period.ends_with("FY");
        let year = &period[..4];
        let span = if annual { "Year" } else { "Three Months" };
        let results = self.table(prod)?;
        self.check(
            &results,
            &[
                (2, 2, "Gold or Other Metals Produced"),
                (3, 1, &format!("{span} Ended {month},")),
                (3, 2, year),
                (4, 1, "Gold"),
                (4, 2, "(ounces in thousands)"),
            ],
        )?;
        if asset == "pueblo_viejo" {
            let row = results.row("Pueblo Viejo (40%)")?;
            self.cite(&results, row, 1)?;
            if !self
                .cite(&results, row - 1, 1)?
                .starts_with("Attributablegoldfromequitymethodinvestments")
            {
                return Err(invalid("Pueblo Viejo equity method heading"));
            }
            self.check(&results, &[(row - 1, 2, "(ounces in thousands)")])?;
            if sold {
                let n = if annual && year != "2025" { 13 } else { 14 };
                self.note(n,"Attributable gold ounces sold excludes ounces related to the Pueblo Viejo mine")?;
                return Err(unavailable(format!(
                    "{} after t{n} ({}) excludes Pueblo Viejo from attributable sales. Supply separate ounces sold.",
                    self.path,
                    Digest32(self.digest).to_hex()
                )));
            }
            return self.amount(&results, row, 2);
        }
        let r = results.row("NGM")?;
        self.cite(&results, r, 1)?;
        let produced = self.amount(&results, r, 2)?;
        if annual {
            let properties = self.table(detail)?;
            let note = self.cite(&properties, 2, 1)?;
            if !note.starts_with("NGM,Nevada,U.S.(38.5%owned)")
                || ![
                    "proportionateconsolidation",
                    "Carlin",
                    "Cortez",
                    "TurquoiseRidge",
                    "Phoenix",
                    "LongCanyon",
                ]
                .iter()
                .all(|s| note.contains(s))
            {
                return Err(invalid("NGM ownership or property scope"));
            }
            let mining = self.table(25)?;
            let row = mining.row("NGM")?;
            let col = match year {
                "2023" => 34,
                "2024" => 33,
                _ => 31,
            };
            self.check(
                &mining,
                &[
                    (2, 2, "Mining and Production Detail (1)"),
                    (3, 1, &format!("Year Ended December 31, {year}")),
                    (3, 10, "Ounces Produced"),
                    (3, 12, "Ounces Sold"),
                    (4, if year == "2025" { 20 } else { 22 }, "Consolidated"),
                    (row, 1, "NGM"),
                ],
            )?;
            self.note(
                25,
                "All amounts are reported in thousands unless otherwise noted.",
            )?;
            let corroboration = self.amount(&mining, row, 28)?;
            if corroboration.1 != produced.1 {
                return Err(invalid("NGM production differs across Newmont tables"));
            }
            self.context.push(corroboration.0);
            if sold {
                return self.amount(&mining, row, col);
            }
        } else {
            let phrase = "38.5% interest in NGM";
            let (start, _) = unique(self.text.match_indices(phrase), phrase)?;
            self.note(self.text[..start].matches("</table>").count(), phrase)?;
            if sold {
                let sales = self.table(detail)?;
                let row = sales.row("NGM")?;
                self.check(
                    &sales,
                    &[
                        (2, 1, &format!("Three Months Ended {month}, {year}")),
                        (2, 18, "Ounces (000) Sold"),
                        (3, 1, "Gold"),
                        (row, 1, "NGM"),
                    ],
                )?;
                return self.amount(&sales, row, 26);
            }
        }
        Ok(produced)
    }
}
