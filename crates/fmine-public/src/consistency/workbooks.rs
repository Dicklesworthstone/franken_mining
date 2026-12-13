//! DESIGN (BD-504e): compare original-quarter gold figures in the two public workbook families.
//! Exact displayed values and closed half-step rounding enclosures describe agreement, not source truth.
//! Determinism: Exact
//! Missing, ambiguous, status-qualified and incompatible assertions remain visible.

use std::collections::BTreeMap;

use fmine_core::hash::{Digest32, blake3_hash};
use fmine_numerics::exact_feas::Rat;
use fmine_registry::sources::FiledReconciliation;
use fmine_registry::transcriptions::Token;

use crate::citation::{Sources, resolve, split_workbook_locator};
use crate::figures::workbook::summary_cell_labels;
use crate::js;
use crate::key::{KeyedCell, OwnershipBasis, PublicValue, Scope};
use crate::sources::{IssuerProfile, SourceKind};
use crate::transcribe::TranscriptionReport;
use crate::{LoadedSource, aisc};

pub const LIMITATION: &str = "Original-quarter gold cost-of-sales, total-cash-cost and AISC rates per ounce sold, and attributable ounces sold, compared between the AISC reconciliation and Mine Stats summary. Regional comparisons use the registered membership for that release and both attributable sales headings. No single regional percentage is implied. No comparative substitution, ownership conversion, true-source selection or causal claim. Closed half-displayed-step overlap is only a possible rounding explanation. Touching endpoints do not establish a rounding convention. Missing and ambiguous counterparts stay in the population. This separately digested projection does not change identity-ledger counts or its certificate.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkbookState {
    Equal,
    RoundingOverlap,
    Different,
    NotPublished,
    Unavailable,
}

impl WorkbookState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Equal => "equal",
            Self::RoundingOverlap => "rounding_overlap",
            Self::Different => "different",
            Self::NotPublished => "not_published",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Difference is reconciliation minus Mine Stats, in the unchanged source unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub point: Rat,
    pub lower: Rat,
    pub upper: Rat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasisCitation {
    pub at: String,
    pub sha256: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct WorkbookComparison {
    pub issuer: String,
    pub release: String,
    pub subject: String,
    pub metric: &'static str,
    pub reconciliation: Vec<KeyedCell>,
    pub mine_stats: Vec<KeyedCell>,
    pub state: WorkbookState,
    pub reason: Option<&'static str>,
    pub difference: Option<Difference>,
    /// Ownership supplied by the gold-table bridge or the corresponding filed operating disclosure.
    pub confirmed_share: Option<Rat>,
    pub basis_citations: Vec<BasisCitation>,
}

#[derive(Debug, Clone)]
pub struct WorkbookComparisons {
    pub rows: Vec<WorkbookComparison>,
    /// Keep the original map and bridge policy for citation replay before emission.
    profile: Box<IssuerProfile>,
}

fn metric(label: &str, reconciliation: bool) -> Option<&'static str> {
    match (reconciliation, label) {
        (true, "cost of sales per ounce") | (false, "summary:cos_usd_per_oz") => {
            Some("cos_usd_per_oz")
        }
        (true, "total cash costs per ounce") | (false, "summary:tcc_usd_per_oz") => {
            Some("tcc_usd_per_oz")
        }
        (true, "all-in sustaining costs per ounce") | (false, "summary:aisc_usd_per_oz") => {
            Some("aisc_usd_per_oz")
        }
        (true, "ounces sold") | (false, "summary:au_sold_attr_koz") => Some("au_sold_attr_koz"),
        _ => None,
    }
}

fn share(basis: OwnershipBasis) -> Option<Rat> {
    match basis {
        OwnershipBasis::Consolidated100 => Some(Rat::from_integer(1)),
        OwnershipBasis::Attributable { num, den, .. } if num > 0 && den > 0 && num <= den => {
            Rat::new(i128::from(num), i128::from(den)).ok()
        }
        _ => None,
    }
}

fn number(cell: &KeyedCell) -> Result<(Rat, Rat), &'static str> {
    let PublicValue::Number {
        displayed: Ok(text),
        under_status: None,
        ..
    } = &cell.claim.value
    else {
        return Err("unusable_numeric_assertion");
    };
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fractional) = digits.split_once('.').unwrap_or((digits, ""));
    let decimal = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !decimal(whole) || !decimal(fractional) {
        return Err("display_not_decimal");
    }
    let places = u32::try_from(fractional.len()).map_err(|_| "rounding_overflow")?;
    let denominator = 10_i128.checked_pow(places).ok_or("rounding_overflow")?;
    let point = Rat::from_decimal_str(text).map_err(|_| "display_not_decimal")?;
    let half_step = Rat::new(1, denominator.checked_mul(2).ok_or("rounding_overflow")?)
        .map_err(|_| "rounding_overflow")?;
    Ok((point, half_step))
}

// DESIGN (bd-504e.5). A regional rate uses its own row's original attributable gold
// sales column. A comparative, shorthand label or unregistered map supplies no basis.
fn regional_header(index: &Sources<'_>, stats: &[KeyedCell], b: &KeyedCell) -> Option<String> {
    let key = &b.key;
    let mut sold = stats.iter().filter(|s| {
        s.key.line.label == "summary:au_sold_attr_koz"
            && s.key.subject == key.subject
            && s.key.issuer == key.issuer
            && s.key.valid_period == key.valid_period
            && s.key.reporting_vintage.release == key.reporting_vintage.release
    });
    let s = sold.next().filter(|_| sold.next().is_none())?;
    let (source, sheet, row, _) = resolve(index, &b.locator, false).ok()?;
    let (other, panel, r, _) = resolve(index, &s.locator, false).ok()?;
    if source.kind != SourceKind::MineStats
        || source.quarter != key.reporting_vintage.release
        || (source.file_name.as_str(), &sheet.name, row)
            != (other.file_name.as_str(), &panel.name, r)
        || key.reporting_vintage != s.key.reporting_vintage
        || s.key.scope != key.scope
        || s.key.ownership_basis != OwnershipBasis::Unprinted
        || s.key.unit != "koz"
        || Digest32(source.workbook.sha256).to_hex() != key.reporting_vintage.file_sha256
    {
        return None;
    }
    let (_, _, cell) = split_workbook_locator(&s.locator)?;
    let (_, period, labels) =
        summary_cell_labels(source, &sheet.name, cell, "au_sold_attr_koz").ok()?;
    let header = labels.get(1)?;
    (period == key.valid_period && s.label_as_printed.as_ref() == Some(&header.text))
        .then(|| header.at.clone())
}

fn confirm_basis(
    profile: &IssuerProfile,
    sources: &[LoadedSource],
    stats: &[KeyedCell],
    row: &mut WorkbookComparison,
    filed: Option<BasisCitation>,
) {
    let ([a], [b]) = (row.reconciliation.as_slice(), row.mine_stats.as_slice()) else {
        return;
    };
    if a.key.ownership_basis != OwnershipBasis::Unprinted {
        return;
    }
    // The summary reader's sold field also accepts older shorthand. A comparison that recovers
    // ownership needs the attributable wording on this source, not just the canonical field id.
    if row.metric == "au_sold_attr_koz"
        && !b
            .label_as_printed
            .as_deref()
            .is_some_and(|label| label.to_lowercase().ends_with(" attributable share)"))
    {
        return;
    }
    let source_index: Sources<'_> = sources.iter().map(|s| (s.file_name.as_str(), s)).collect();
    if source_index.len() != sources.len() {
        return;
    }
    let confirmed = (|| {
        let (source, sheet, _, _) = resolve(&source_index, &a.locator, false).ok()?;
        if source.quarter != row.release
            || Digest32(source.workbook.sha256).to_hex() != a.key.reporting_vintage.file_sha256
        {
            return None;
        }
        let table = aisc::locate_table(sheet, &profile.subjects).ok()??;
        let (fraction, mut anchors) = if let Scope::Region { map_version } = &a.key.scope {
            if map_version.starts_with("unregistered:")
                || a.key.scope != b.key.scope
                || b.key.ownership_basis != OwnershipBasis::Unprinted
                || a.key.scope != crate::key::scope_for(profile, &row.subject, &row.release)
            {
                return None;
            }
            let mut evidence = aisc::attributable_bridge_anchors(source, sheet, &table).ok()?;
            evidence.push(regional_header(&source_index, stats, b)?);
            (None, evidence)
        } else if filed.is_some() {
            (
                Some(Rat::from_integer(1)),
                aisc::attributable_bridge_anchors(source, sheet, &table).ok()?,
            )
        } else {
            let basis = aisc::bridge_basis(
                profile,
                sources,
                source,
                sheet,
                &table,
                &row.subject,
                b.key.ownership_basis,
            )
            .ok()?;
            (Some(share(basis.basis)?), basis.evidence)
        };
        // The sold-ounce row proves the denominator. CoS also needs an explicit statement that
        // the numerator is attributable. The TCC/AISC bridges already cover the net numerators.
        if row.metric == "cos_usd_per_oz" {
            let footnote = aisc::find_share_footnote(sheet)?;
            anchors.push(format!("{}:{}!{footnote}", source.file_name, sheet.name));
        }
        let mut citations = anchors
            .iter()
            .map(|at| {
                let (source, sheet, r, c) = resolve(&source_index, at, false).ok()?;
                Some(BasisCitation {
                    at: at.clone(),
                    sha256: Digest32(source.workbook.sha256).to_hex(),
                    text: aisc::cell_text(sheet, r, c)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        if let Some(note) = filed {
            citations.insert(2, note);
        }
        Some((fraction, citations))
    })();
    if let Some((share, citations)) = confirmed {
        row.confirmed_share = share;
        row.basis_citations = citations;
    }
}

fn classify(row: &WorkbookComparison) -> Result<(WorkbookState, Option<Difference>), &'static str> {
    let (a, b) = match (&row.reconciliation[..], &row.mine_stats[..]) {
        ([a], [b]) => (a, b),
        ([], _) => return Err("reconciliation_counterpart_missing"),
        ([_], []) => return Err("mine_stats_counterpart_missing"),
        ([_], _) => return Err("ambiguous_mine_stats"),
        _ => return Err("ambiguous_reconciliation"),
    };
    for cell in [a, b] {
        if cell.claim.check_id().is_err()
            || cell.claim.value_tag()
                != crate::key::canonical_value_tag(&cell.key, &cell.claim.value)
            || cell.claim.metric_key != cell.key.line.label
        {
            return Err("noncanonical_claim");
        }
    }
    if a.key.scope != b.key.scope {
        return Err("scope_mismatch");
    }
    let unit = if row.metric == "au_sold_attr_koz" {
        "koz"
    } else {
        "usd_per_oz"
    };
    if a.key.unit != unit || b.key.unit != unit {
        return Err("unit_mismatch");
    }
    // Two absent observations are not numeric agreement, even where the ownership label is unprinted.
    use PublicValue::{Nil, NotApplicable};
    if matches!(
        (&a.claim.value, &b.claim.value),
        (Nil { .. }, Nil { .. }) | (NotApplicable { .. }, NotApplicable { .. })
    ) {
        return Ok((WorkbookState::NotPublished, None));
    }
    let ownership = |cell: &KeyedCell| share(cell.key.ownership_basis).or(row.confirmed_share);
    match (&a.key.scope, ownership(a), ownership(b)) {
        (Scope::Region { .. }, None, None) if !row.basis_citations.is_empty() => {}
        (Scope::Region { .. }, _, _) => return Err("ownership_unprinted"),
        (_, Some(x), Some(y)) if x == y => {}
        (_, Some(_), Some(_)) => return Err("ownership_mismatch"),
        _ => return Err("ownership_unprinted"),
    }
    let (a, ah) = number(a)?;
    let (b, bh) = number(b)?;
    let point = a.checked_sub(b).map_err(|_| "rounding_overflow")?;
    let width = ah.checked_add(bh).map_err(|_| "rounding_overflow")?;
    let lower = point.checked_sub(width).map_err(|_| "rounding_overflow")?;
    let upper = point.checked_add(width).map_err(|_| "rounding_overflow")?;
    let zero = Rat::from_integer(0);
    let state = if point == zero {
        WorkbookState::Equal
    } else if lower.signum() <= 0 && upper.signum() >= 0 {
        WorkbookState::RoundingOverlap
    } else {
        WorkbookState::Different
    };
    let difference = Difference {
        point,
        lower,
        upper,
    };
    Ok((state, Some(difference)))
}

impl WorkbookComparison {
    fn classify(&mut self) {
        (self.state, self.reason, self.difference) = match classify(self) {
            Ok((state, difference)) => (state, None, difference),
            Err(reason) => (WorkbookState::Unavailable, Some(reason), None),
        };
    }

    /// DESIGN (bd-504e): adjudicate a whole share from byte-checked operating evidence linked to
    /// this reconciliation. The two original Claims retain their printed basis.
    pub(crate) fn filed_citation(
        &self,
        filings: &BTreeMap<String, FiledReconciliation>,
        report: &TranscriptionReport,
    ) -> Option<BasisCitation> {
        let ([a], [b]) = (self.reconciliation.as_slice(), self.mine_stats.as_slice()) else {
            return None;
        };
        if [a, b].iter().any(|cell| {
            cell.key.scope != Scope::Site || cell.key.ownership_basis != OwnershipBasis::Unprinted
        }) {
            return None;
        }
        let (file, _, _) = split_workbook_locator(&a.locator)?;
        let filed = filings.get(file)?;
        let mut readings = report.agreement.accepted.iter().filter(|entry| {
            entry.quantity.starts_with("workbook_ownership_")
                && entry.locator.row == self.subject
                && entry.period == self.release
                && (entry.doc_sha256 == filed.pdf_sha256
                    || filed.operating_ownership_pdf_sha256.as_ref() == Some(&entry.doc_sha256))
        });
        let entry = readings.next().filter(|_| readings.next().is_none())?;
        let kind = if entry.doc_sha256 == filed.pdf_sha256 {
            matches!(
                entry.locator.table.as_str(),
                "Operating Performance" | "Operating Division Guidance – Divested Sites"
            )
            .then_some("mda")?
        } else {
            (entry.locator.table == "Production and Cost Summary - Gold (continued)")
                .then_some("results_release")?
        };
        if entry.unit != "percent"
            || entry.basis != "operating_site_ownership"
            || entry.locator.col != "Ownership"
            || !matches!(entry.value, Token::Point(_))
            || Rat::from_decimal_str(entry.token.trim().strip_suffix('%')?.trim_end()).ok()?
                != Rat::from_integer(100)
            || !report.documents.iter().any(|document| {
                document.file == entry.locator.doc
                    && document.kind == kind
                    && document.sha256 == entry.doc_sha256
            })
        {
            return None;
        }
        Some(BasisCitation {
            at: entry.locator.to_string(),
            sha256: entry.doc_sha256.clone(),
            text: entry.token.clone(),
        })
    }
}

/// Each input is the visible canonical Claim population for its named workbook family.
/// A candidate comes from either family; a missing or duplicate counterpart never disappears.
#[must_use]
pub fn compare(
    profile: &IssuerProfile,
    sources: &[LoadedSource],
    reconciliation: &[KeyedCell],
    mine_stats: &[KeyedCell],
) -> WorkbookComparisons {
    let mut groups = BTreeMap::new();
    for (is_reconciliation, cells) in [(true, reconciliation), (false, mine_stats)] {
        for cell in cells {
            let Some(metric) = metric(&cell.key.line.label, is_reconciliation) else {
                continue;
            };
            if cell.key.valid_period.code() != cell.key.reporting_vintage.release {
                continue;
            }
            let key = (
                cell.key.issuer.clone(),
                cell.key.reporting_vintage.release.clone(),
                cell.key.subject.clone(),
                metric,
            );
            let row = groups.entry(key).or_insert_with(|| WorkbookComparison {
                issuer: cell.key.issuer.clone(),
                release: cell.key.reporting_vintage.release.clone(),
                subject: cell.key.subject.clone(),
                metric,
                reconciliation: Vec::new(),
                mine_stats: Vec::new(),
                state: WorkbookState::Unavailable,
                reason: None,
                difference: None,
                confirmed_share: None,
                basis_citations: Vec::new(),
            });
            if is_reconciliation {
                row.reconciliation.push(cell.clone())
            } else {
                row.mine_stats.push(cell.clone())
            }
        }
    }
    let mut rows: Vec<_> = groups.into_values().collect();
    for row in &mut rows {
        for cells in [&mut row.reconciliation, &mut row.mine_stats] {
            cells.sort_by(|a, b| {
                (&a.key, &a.locator)
                    .cmp(&(&b.key, &b.locator))
                    .then_with(|| a.to_json().cmp(&b.to_json()))
            });
        }
        confirm_basis(profile, sources, mine_stats, row, None);
        row.classify();
    }
    WorkbookComparisons {
        rows,
        profile: Box::new(profile.clone()),
    }
}

impl WorkbookComparisons {
    pub(crate) fn replay(&self, report: &crate::PublicAssuranceReport) -> Option<Self> {
        let filings = &self.profile.workbook_filings;
        if report
            .sources
            .iter()
            .any(|s| filings.get(&s.file_name) != report.workbook_filings.get(&s.file_name))
        {
            return None;
        }
        let aisc: Vec<_> = report
            .public_claims
            .cells
            .values()
            .filter(|c| metric(&c.key.line.label, true).is_some())
            .cloned()
            .collect();
        let mut expected = compare(
            &self.profile,
            &report.sources,
            &aisc,
            &report.mine_stats_claims.claims,
        );
        if let Some(readings) = &report.transcriptions {
            expected.apply_filed_ownership(&self.profile, &report.sources, readings);
        }
        Some(expected)
    }

    pub(crate) fn apply_filed_ownership(
        &mut self,
        profile: &IssuerProfile,
        sources: &[LoadedSource],
        transcriptions: &TranscriptionReport,
    ) {
        for row in self
            .rows
            .iter_mut()
            .filter(|row| row.reason == Some("ownership_unprinted"))
        {
            if let Some(note) = row.filed_citation(&profile.workbook_filings, transcriptions) {
                confirm_basis(profile, sources, &[], row, Some(note));
                row.classify();
            }
        }
    }

    fn body_json(&self) -> String {
        let rows = self.rows.iter().map(|row| {
            let claims = |cells: &[KeyedCell]| cells.iter().map(KeyedCell::to_json).collect::<Vec<_>>().join(",");
            let difference = row.difference.as_ref().map_or_else(|| "null".into(), |d| {
                let rat = |r: Rat| js(&format!("{}/{}", r.num(), r.den()));
                format!("{{\"point\":{},\"lower\":{},\"upper\":{}}}", rat(d.point), rat(d.lower), rat(d.upper))
            });
            let share = row.confirmed_share.map_or_else(|| "null".into(), |s| js(&format!("{}/{}", s.num(), s.den())));
            let citations = row.basis_citations.iter().map(|c| format!("{{\"at\":{},\"sha256\":{},\"text\":{}}}", js(&c.at), js(&c.sha256), js(&c.text))).collect::<Vec<_>>().join(",");
            format!("{{\"issuer\":{},\"release\":{},\"period\":{},\"subject\":{},\"metric\":{},\"state\":{},\"reason\":{},\"difference\":{difference},\"confirmed_share\":{share},\"basis_citations\":[{citations}],\"reconciliation\":[{}],\"mine_stats\":[{}]}}",
                js(&row.issuer), js(&row.release), js(&row.release), js(&row.subject), js(row.metric), js(row.state.as_str()),
                row.reason.map_or_else(|| "null".into(), js), claims(&row.reconciliation), claims(&row.mine_stats))
        }).collect::<Vec<_>>().join(",");
        format!(
            "{{\"schema\":\"fmine.workbook-comparisons.v1\",\"rules_version\":\"original-quarter-gold-workbooks/2\",\"limitations\":{},\"rows\":[{rows}]}}",
            js(LIMITATION)
        )
    }

    /// Binds the complete compared population, original Claim keys and findings without changing M0AS.
    #[must_use]
    pub fn digest(&self) -> Digest32 {
        blake3_hash(self.body_json().as_bytes())
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        let mut body = self.body_json();
        let digest = blake3_hash(body.as_bytes()).to_hex();
        body.pop();
        format!("{body},\"digest\":{}}}", js(&digest))
    }
}
