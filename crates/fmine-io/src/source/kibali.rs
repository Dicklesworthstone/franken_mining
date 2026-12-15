//! DESIGN (bd-xzvb.1). JV-sensitive printed gold quantities from the two registered
//! Kibali quarter layouts. Automated extraction supplies no independent transcription.
//! Determinism: Exact

use std::path::Path;

use fmine_core::{Digest32, anchor::SourceAnchor};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_registry::sources::{HtmlSourceRow, RegisteredSource, SourceKind, is_date};

use crate::{HTML_MAX_BYTES, HtmlDocument, xlsx::Workbook};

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

fn invalid(what: impl std::fmt::Display) -> Refusal {
    Refusal::new(
        RefusalCode::SourceCellUnusable208,
        format!("Kibali: {what}"),
    )
}

fn unique<T>(mut rows: impl Iterator<Item = T>, label: &str) -> Result<T, Refusal> {
    match (rows.next(), rows.next()) {
        (Some(row), None) => Ok(row),
        _ => Err(Refusal::new(
            RefusalCode::NonIdentifiableAttribution104,
            format!("expected exactly one Kibali {label}"),
        )),
    }
}

fn verified(
    root: &Path,
    path: &str,
    size: u64,
    hash: &str,
    limit: usize,
) -> Result<Vec<u8>, Refusal> {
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
    let (data, anchor) = super::read_bytes(&file, "Kibali", limit as u64)?;
    if data.len() as u64 != size || Digest32(anchor.artifact_sha256).to_hex() != hash {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            format!("registered size or SHA-256 differs for {path}"),
        ));
    }
    Ok(data)
}

/// Read only the selected quarter, checking both publication cuts before opening either file.
/// The profiles come from the public lane's checked issuer registries.
///
/// # Errors
/// Refuses unavailable or ambiguous releases, changed bytes, unsupported labels and non-whole prints.
pub fn quarter(
    root: &Path,
    dir: &str,
    workbooks: &[RegisteredSource],
    filings: &[HtmlSourceRow],
    release: &str,
    cut: &str,
    sold: bool,
) -> Result<Vec<Print>, Refusal> {
    let (month, end) = match release {
        "2025Q1" | "2026Q1" => ("March 31", "03-31"),
        "2025Q2" | "2026Q2" => ("June 30", "06-30"),
        "2025Q3" | "2026Q3" => ("September 30", "09-30"),
        "2025Q4" => ("December 31", "12-31"),
        _ => {
            return Err(Refusal::new(
                RefusalCode::NoClaimInDomain201,
                "expected 2025Q1–2026Q3",
            ));
        }
    };
    let year = &release[..4];
    let book = unique(
        workbooks
            .iter()
            .filter(|w| w.kind == SourceKind::MineStats && w.quarter == release),
        "Mine Stats release",
    )?;
    let filing = unique(
        filings
            .iter()
            .filter(|f| f.release == release && f.published_at_basis.starts_with("FACT: SEC 6-K ")),
        "operating statistics 6-K",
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
                "invalid cut or publication before quarter end",
            ));
        }
        if published > cut {
            return Err(Refusal::new(
                RefusalCode::AssayLookahead108,
                format!("{release} publication {published} follows {cut}"),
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
    let sheet = workbook
        .sheet("QTD")
        .ok_or_else(|| invalid("missing QTD"))?;
    let cell = |r, c| {
        sheet
            .cell(r, c)
            .ok_or_else(|| invalid(format!("missing QTD row {r} column {c}")))
    };
    let row = unique(sheet.find_rows_by_label("Kibali").into_iter(), "QTD row")?;
    let label = cell(row, 1)?;
    let span = cell(3, 1)?;
    let vintage = cell(3, 2)?;
    if label.value.as_text() != Some("Kibali (45%)")
        || span.value.as_text() != Some(&format!("For the three months ended {month},"))
        || vintage.number_text.as_deref() != Some(year)
    {
        return Err(invalid("QTD site, share or period changed"));
    }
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
            .and_then(Result::ok)
            .ok_or_else(|| invalid(&value.cell_ref))?
            .text();
        if header.value.as_text() != Some(heading) || value.number_text.as_ref() != Some(&displayed)
        {
            return Err(invalid(format!(
                "QTD column {col} basis or display changed"
            )));
        }
        prints.push(Print {
            issuer: "barrick",
            koz: displayed.parse().map_err(|_| invalid(&value.cell_ref))?,
            raw_token: displayed,
            project_basis: col == 2,
            source: workbook.make_anchor("QTD", &value.cell_ref),
            context: [span, vintage, header, label]
                .map(|c| workbook.make_anchor("QTD", &c.cell_ref))
                .into(),
            published_at: date.into(),
            published_at_basis: basis.clone(),
        });
    }

    let path = format!("{}/{}", filing.dir, filing.file);
    let raw =
        verified(root, &path, filing.bytes, &filing.sha256, HTML_MAX_BYTES).map_err(|cause| {
            Refusal::new(
                RefusalCode::StaleAnchor502,
                format!("{} ({}): {}", filing.file, cause.code, cause.what),
            )
        })?;
    // FACT (registries/sources/anglogold_ashanti.toml). The operating tables move by
    // one in two releases. Parse the full prefix through the named table. Later charts
    // contain hidden spacer cells. No chart is evidence, and the pin covers every byte.
    let production = if matches!(release, "2025Q2" | "2025Q3") {
        4
    } else {
        5
    };
    let n = production + if sold { 3 } else { 0 };
    let text = std::str::from_utf8(&raw).map_err(invalid)?;
    let (end, tag) = text
        .match_indices("</table>")
        .nth(n - 1)
        .ok_or_else(|| invalid("missing operating table"))?;
    let prefix = &text[..end + tag.len()];
    // FACT (AGA 2025Q1 6-K, tables 1, 3 and 6). The page headers end in an
    // empty hidden spacer. Admit only that literal suffix on those headers.
    // Never change a selected table, any nonempty cell or the file digest.
    let headers;
    let view = if release == "2025Q1" {
        const EMPTY: &str =
            r#"<td style="display: none;" rowspan="1" colspan="7"></td></tr></table>"#;
        headers = prefix
            .split_inclusive("</table>")
            .enumerate()
            .map(|(i, table)| {
                if matches!(i + 1, 1 | 3 | 6)
                    && let Some(start) = table.strip_suffix(EMPTY)
                {
                    return format!("{start}<td colspan=\"7\"></td></tr></table>");
                }
                table.to_owned()
            })
            .collect::<String>();
        &headers
    } else {
        prefix
    };
    let html = HtmlDocument::from_bytes(&path, view.as_bytes())?;
    if html.tables().len() != n {
        return Err(invalid("ambiguous operating table index"));
    }
    let table = &html.tables()[n - 1];
    let at = |r, c| {
        table
            .cell(r, c)
            .filter(|v| v.row() == r && v.column() == c)
            .ok_or_else(|| invalid(format!("Table{n} expected origin at row {r} column {c}")))
    };
    let site = unique(
        table
            .cells()
            .iter()
            .filter(|v| v.column() == 1 && v.text().starts_with("Kibali")),
        "6-K row",
    )?;
    let header: String = at(2, 1)?.text().split_whitespace().collect();
    let metric = if sold { "Goldsold" } else { "Goldproduction" };
    let amount = at(site.row(), 3)?;
    if !header.eq_ignore_ascii_case(&format!("{metric}(000ounces)"))
        || at(2, 3)?.text() != "Quarter"
        || at(3, 3)?.text() != "ended"
        || at(4, 3)?.text() != &month[..3]
        || at(5, 3)?.text() != year
        || site.text() != "Kibali - Attributable 45% (1)"
        || amount.number().is_none()
        || amount.column_span() != 1
        || amount.row_span() != 1
    {
        return Err(invalid(format!(
            "Table{n} quarter, gold unit, ownership or amount changed"
        )));
    }
    let digest = fmine_core::hash::sha256(&raw).0;
    let anchor = |r, c| {
        let locator = html
            .make_anchor(n - 1, r, c)
            .ok_or_else(|| invalid("missing citation"))?
            .locator;
        Ok(SourceAnchor::new(&path, digest, locator))
    };
    prints.push(Print {
        issuer: "anglogold_ashanti",
        koz: amount.text().parse().map_err(invalid)?,
        raw_token: amount.text().into(),
        project_basis: false,
        source: anchor(site.row(), 3)?,
        context: [(2, 1), (2, 3), (3, 3), (4, 3), (5, 3), (site.row(), 1)]
            .into_iter()
            .map(|(r, c)| anchor(r, c))
            .collect::<Result<_, Refusal>>()?,
        published_at: filing.published_at.clone(),
        published_at_basis: filing.published_at_basis.clone(),
    });
    Ok(prints)
}
