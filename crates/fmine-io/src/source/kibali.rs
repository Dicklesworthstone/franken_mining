//! DESIGN (bd-xzvb.1). JV-sensitive printed gold quantities from the two registered
//! Kibali quarter layouts. Automated extraction supplies no independent transcription.
//! Determinism: Exact

use super::jv::{Print, invalid, unique};
use crate::HtmlDocument;
use fmine_core::anchor::SourceAnchor;
use fmine_evidence::Refusal;
use fmine_registry::sources::HtmlSourceRow;

pub(super) fn operating(
    path: &str,
    raw: &[u8],
    filing: &HtmlSourceRow,
    month: &str,
    sold: bool,
) -> Result<Print, Refusal> {
    let release = filing.release.as_str();
    let year = &release[..4];
    // FACT (registries/sources/anglogold_ashanti.toml). The operating tables move by
    // one in two releases. Parse the full prefix through the named table. Later charts
    // contain hidden spacer cells. No chart is evidence, and the pin covers every byte.
    let production = if matches!(release, "2025Q2" | "2025Q3") {
        4
    } else {
        5
    };
    let n = production + if sold { 3 } else { 0 };
    let text = std::str::from_utf8(raw).map_err(invalid)?;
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
    let html = HtmlDocument::from_bytes(path, view.as_bytes())?;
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
        // FACT. Filed 6-Ks split the footnote into its own inline run, so spacing is not evidence.
        || site.text().split_whitespace().collect::<String>() != "Kibali-Attributable45%(1)"
        || amount.number().is_none()
        || amount.column_span() != 1
        || amount.row_span() != 1
    {
        return Err(invalid(format!(
            "Table{n} quarter, gold unit, ownership or amount changed"
        )));
    }
    let digest = fmine_core::hash::sha256(raw).0;
    let anchor = |r, c| {
        let locator = html
            .make_anchor(n - 1, r, c)
            .ok_or_else(|| invalid("missing citation"))?
            .locator;
        Ok(SourceAnchor::new(path, digest, locator))
    };
    Ok(Print {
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
    })
}
