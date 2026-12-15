//! Compare two declared vintages of the same settlement-grade copper measurement on dry tonnes.
//! DESIGN (bd-waw3). Separate changes in dry weight from changes in settlement assay.
//! Determinism: Exact

use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{ExactQty, UnitsError};
use std::collections::BTreeMap;

/// Both vintages use the registered dry-tonne and settlement Cu mass-fraction basis.
#[derive(Debug, Clone)]
pub struct Observation {
    pub lot: String,
    pub start_ns: i64,
    pub end_ns: i64,
    pub availability_ns: i64,
    pub source_row: usize,
    pub dry_t: ExactQty,
    pub settlement_cu_fraction: ExactQty,
}

#[derive(Debug)]
pub struct Adjustment {
    pub provisional_cu_t: ExactQty,
    pub settled_cu_t: ExactQty,
    /// (settled dry tonnes - provisional dry tonnes) × provisional settlement grade.
    pub dry_weight_effect_t: ExactQty,
    /// Settled dry tonnes × (settled grade - provisional grade).
    pub assay_effect_t: ExactQty,
    pub total_change_t: ExactQty,
}

#[derive(Debug)]
pub enum Comparison<'a> {
    Matched(&'a Observation, &'a Observation, Adjustment),
    ProvisionalOnly(&'a Observation),
    SettledOnly(&'a Observation),
}

/// DESIGN (bd-7ehc). One copper-only invoice on the entire shipment.
/// All amounts are exact USD. Invoice net is signed and is never a balancing input.
#[derive(Debug, Clone, Copy)]
pub struct InvoiceTerms {
    pub payable_fraction: ExactQty,
    pub price_per_payable_t: ExactQty,
    pub treatment_per_dry_t: ExactQty,
    pub refining_per_payable_t: ExactQty,
    pub other_deductions: ExactQty,
    pub stated_net: ExactQty,
}

#[derive(Debug)]
pub struct Invoice {
    pub terms: InvoiceTerms,
    pub payable_cu_t: ExactQty,
    pub gross: ExactQty,
    pub treatment: ExactQty,
    pub refining: ExactQty,
    pub net: ExactQty,
    pub stated_minus_net: ExactQty,
}

#[derive(Debug)]
pub struct InvoiceChange {
    pub effects_usd: [(&'static str, ExactQty); 7],
    pub calculated: ExactQty,
    pub stated: ExactQty,
    pub unexplained: ExactQty,
}

#[derive(Debug)]
pub struct InvoiceReview {
    pub provisional: Option<Invoice>,
    pub settled: Option<Invoice>,
    /// Only matched physical observations have a change.
    pub change: Option<InvoiceChange>,
    pub refusals: Vec<(&'static str, Refusal)>,
}

fn invoice(row: &Observation, terms: InvoiceTerms) -> Result<Invoice, Refusal> {
    if terms.payable_fraction.num() > terms.payable_fraction.den()
        || [
            terms.payable_fraction,
            terms.price_per_payable_t,
            terms.treatment_per_dry_t,
            terms.refining_per_payable_t,
            terms.other_deductions,
        ]
        .iter()
        .any(|q| q.signum() < 0)
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "shipment row {} requires a payable fraction in [0,1] and nonnegative price, charges and deductions",
                row.source_row
            ),
        ));
    }
    let payable_cu_t = row
        .dry_t
        .checked_mul(row.settlement_cu_fraction)
        .and_then(|q| q.checked_mul(terms.payable_fraction))
        .map_err(arithmetic)?;
    let gross = payable_cu_t
        .checked_mul(terms.price_per_payable_t)
        .map_err(arithmetic)?;
    let treatment = row
        .dry_t
        .checked_mul(terms.treatment_per_dry_t)
        .map_err(arithmetic)?;
    let refining = payable_cu_t
        .checked_mul(terms.refining_per_payable_t)
        .map_err(arithmetic)?;
    let net = gross
        .checked_sub(treatment)
        .and_then(|q| q.checked_sub(refining))
        .and_then(|q| q.checked_sub(terms.other_deductions))
        .map_err(arithmetic)?;
    Ok(Invoice {
        terms,
        payable_cu_t,
        gross,
        treatment,
        refining,
        net,
        stated_minus_net: terms.stated_net.checked_sub(net).map_err(arithmetic)?,
    })
}

fn invoice_change(a: &Adjustment, p: &Invoice, s: &Invoice) -> Result<InvoiceChange, Refusal> {
    // Replace weight, grade, payability, then price. Each interaction belongs
    // to the later replacement. Charge effects are changes in total deductions.
    let at_prior = |cu: ExactQty| {
        cu.checked_mul(p.terms.payable_fraction)
            .and_then(|q| q.checked_mul(p.terms.price_per_payable_t))
    };
    let effects_usd = [
        (
            "dry_weight",
            at_prior(a.dry_weight_effect_t).map_err(arithmetic)?,
        ),
        (
            "settlement_assay",
            at_prior(a.assay_effect_t).map_err(arithmetic)?,
        ),
        (
            "payability",
            s.terms
                .payable_fraction
                .checked_sub(p.terms.payable_fraction)
                .and_then(|d| d.checked_mul(a.settled_cu_t))
                .and_then(|d| d.checked_mul(p.terms.price_per_payable_t))
                .map_err(arithmetic)?,
        ),
        (
            "price",
            s.terms
                .price_per_payable_t
                .checked_sub(p.terms.price_per_payable_t)
                .and_then(|d| d.checked_mul(s.payable_cu_t))
                .map_err(arithmetic)?,
        ),
        (
            "treatment",
            p.treatment.checked_sub(s.treatment).map_err(arithmetic)?,
        ),
        (
            "refining",
            p.refining.checked_sub(s.refining).map_err(arithmetic)?,
        ),
        (
            "other_deductions",
            p.terms
                .other_deductions
                .checked_sub(s.terms.other_deductions)
                .map_err(arithmetic)?,
        ),
    ];
    let calculated = s.net.checked_sub(p.net).map_err(arithmetic)?;
    let stated = s
        .terms
        .stated_net
        .checked_sub(p.terms.stated_net)
        .map_err(arithmetic)?;
    let unexplained = s
        .stated_minus_net
        .checked_sub(p.stated_minus_net)
        .map_err(arithmetic)?;
    let total = effects_usd
        .iter()
        .try_fold(ExactQty::from_integer(0), |sum, (_, amount)| {
            sum.checked_add(*amount)
        })
        .map_err(arithmetic)?;
    if total != calculated || total.checked_add(unexplained).map_err(arithmetic)? != stated {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            "shipment invoice effects do not close",
        ));
    }
    Ok(InvoiceChange {
        effects_usd,
        calculated,
        stated,
        unexplained,
    })
}

impl Comparison<'_> {
    /// Use the physical match that already enforced identity, support and
    /// chronology. Neither missing nor invalid terms suppress a valid
    /// counterpart. A change requires two independently priced observations.
    pub fn invoices(
        &self,
        prior: Option<Result<InvoiceTerms, Refusal>>,
        final_terms: Option<Result<InvoiceTerms, Refusal>>,
    ) -> InvoiceReview {
        let (before, after) = match self {
            Self::Matched(p, s, _) => (Some(*p), Some(*s)),
            Self::ProvisionalOnly(p) => (Some(*p), None),
            Self::SettledOnly(s) => (None, Some(*s)),
        };
        let mut refusals = Vec::new();
        let mut price =
            |name, row: Option<&Observation>, terms: Option<Result<InvoiceTerms, Refusal>>| {
                let result = match (row, terms) {
                    (None, None) => return None,
                    (Some(r), Some(t)) => t.and_then(|t| invoice(r, t)),
                    _ => Err(Refusal::new(
                        RefusalCode::SupportMismatch102,
                        "supply terms for exactly the observed shipment vintages",
                    )),
                };
                match result {
                    Ok(i) => Some(i),
                    Err(e) => {
                        refusals.push((name, e));
                        None
                    }
                }
            };
        let provisional = price("provisional", before, prior);
        let settled = price("settled", after, final_terms);
        let change = match (self, &provisional, &settled) {
            (Self::Matched(_, _, adjustment), Some(p), Some(s)) => {
                match invoice_change(adjustment, p, s) {
                    Ok(c) => Some(c),
                    Err(e) => {
                        refusals.push(("change", e));
                        None
                    }
                }
            }
            _ => None,
        };
        InvoiceReview {
            provisional,
            settled,
            change,
            refusals,
        }
    }
}

fn arithmetic(error: UnitsError) -> Refusal {
    Refusal::new(
        RefusalCode::NumericalCertificateFailed207,
        error.to_string(),
    )
}

fn adjust(before: &Observation, after: &Observation) -> Result<Adjustment, Refusal> {
    if after.availability_ns <= before.availability_ns {
        return Err(Refusal::new(
            RefusalCode::TemporalConeViolation110,
            format!(
                "lot '{}' settled row {} must become available after provisional row {}",
                before.lot, after.source_row, before.source_row
            ),
        ));
    }
    let q = before.settlement_cu_fraction;
    let r = after.settlement_cu_fraction;
    let provisional_cu_t = before.dry_t.checked_mul(q).map_err(arithmetic)?;
    let settled_cu_t = after.dry_t.checked_mul(r).map_err(arithmetic)?;
    let dry_weight_effect_t = after
        .dry_t
        .checked_sub(before.dry_t)
        .and_then(|d| d.checked_mul(q))
        .map_err(arithmetic)?;
    let assay_effect_t = r
        .checked_sub(q)
        .and_then(|d| after.dry_t.checked_mul(d))
        .map_err(arithmetic)?;
    let total_change_t = settled_cu_t
        .checked_sub(provisional_cu_t)
        .map_err(arithmetic)?;
    if dry_weight_effect_t
        .checked_add(assay_effect_t)
        .map_err(arithmetic)?
        != total_change_t
    {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            "shipment restatement effects do not close",
        ));
    }
    Ok(Adjustment {
        provisional_cu_t,
        settled_cu_t,
        dry_weight_effect_t,
        assay_effect_t,
        total_change_t,
    })
}

/// Match the exact lot and physical interval in each declared source population.
/// Retain observations appearing in one source only. Reject ambiguous same-vintage rows.
pub fn compare<'a>(
    provisional: &'a [Observation],
    settled: &'a [Observation],
) -> Result<Vec<Comparison<'a>>, Refusal> {
    let mut lots = BTreeMap::new();
    for (vintage, rows) in [("provisional", provisional), ("settled", settled)] {
        for row in rows {
            // ValidTime admits instants. Collection may occur while physical support is ongoing.
            if row.end_ns < row.start_ns || row.availability_ns < row.start_ns {
                return Err(Refusal::new(
                    RefusalCode::TemporalConeViolation110,
                    format!(
                        "invalid {vintage} physical support or availability at row {}",
                        row.source_row
                    ),
                ));
            }
            if row.lot.trim().is_empty()
                || row.dry_t.signum() < 0
                || row.settlement_cu_fraction.signum() < 0
                || row.settlement_cu_fraction.num() > row.settlement_cu_fraction.den()
            {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("invalid {vintage} shipment at row {}", row.source_row),
                ));
            }
            let pair = lots
                .entry((row.lot.as_str(), row.start_ns, row.end_ns))
                .or_insert((None, None));
            let slot = if vintage == "provisional" {
                &mut pair.0
            } else {
                &mut pair.1
            };
            if let Some(other) = slot.replace(row) {
                return Err(Refusal::new(
                    RefusalCode::FrozenRecordMutation507,
                    format!(
                        "duplicate {vintage} lot '{}' on the same physical interval at rows {} and {}",
                        row.lot, other.source_row, row.source_row
                    ),
                ));
            }
        }
    }
    lots.into_values()
        .map(|pair| match pair {
            (Some(before), Some(after)) => {
                Ok(Comparison::Matched(before, after, adjust(before, after)?))
            }
            (Some(before), None) => Ok(Comparison::ProvisionalOnly(before)),
            (None, Some(after)) => Ok(Comparison::SettledOnly(after)),
            (None, None) => Err(Refusal::new(
                RefusalCode::NotObservable202,
                "shipment pair has no source row",
            )),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(lot: &str, source_row: usize, available: i64, dry: i128, pct: i128) -> Observation {
        Observation {
            lot: lot.to_owned(),
            source_row,
            start_ns: 0,
            end_ns: 100,
            availability_ns: available,
            dry_t: ExactQty::new(dry, 1).expect("dry tonnes"),
            settlement_cu_fraction: ExactQty::new(pct, 100).expect("Cu fraction"),
        }
    }
    #[test]
    fn compare_preserves_two_sided_population_and_exactly_closes_each_change() {
        let before = [
            row("B", 2, 101, 100, 20),
            row("A", 3, 101, 50, 10),
            row("C", 4, 101, 10, 10),
        ];
        let after = [
            row("D", 2, 110, 50, 20),
            row("B", 3, 103, 90, 22),
            row("A", 4, 150, 50, 12),
        ];
        let changes = compare(&before, &after).expect("vintages");
        let [
            Comparison::Matched(a, _, first),
            Comparison::Matched(b, _, second),
            Comparison::ProvisionalOnly(c),
            Comparison::SettledOnly(d),
        ] = changes.as_slice()
        else {
            panic!("wrong population")
        };
        assert_eq!(
            [
                a.lot.as_str(),
                b.lot.as_str(),
                c.lot.as_str(),
                d.lot.as_str()
            ],
            ["A", "B", "C", "D"]
        );
        assert_eq!(first.total_change_t, ExactQty::new(1, 1).unwrap());
        assert_eq!(second.dry_weight_effect_t, ExactQty::new(-2, 1).unwrap());
        assert_eq!(second.assay_effect_t, ExactQty::new(9, 5).unwrap());
        assert_eq!(second.total_change_t, ExactQty::new(-1, 5).unwrap());
        assert_eq!(second.settled_cu_t, ExactQty::new(99, 5).unwrap());
    }

    #[test]
    fn instantaneous_physical_measurements_can_be_restated() {
        let mut original = row("A", 2, 0, 10, 5);
        original.end_ns = original.start_ns;
        let mut corrected = original.clone();
        corrected.availability_ns = 1;
        let prior = [original];
        let settled = [corrected];
        assert!(matches!(compare(&prior, &settled).unwrap().as_slice(),
            [Comparison::Matched(_,_,a)] if a.total_change_t.signum() == 0));
    }

    #[test]
    fn same_lot_different_support_does_not_join_and_ambiguous_vintages_refuse() {
        let before = [row("A", 2, 101, 50, 10)];
        let mut after = row("A", 2, 110, 50, 20);
        after.end_ns = 99;
        assert!(matches!(
            compare(&before, &[after]).unwrap().as_slice(),
            [Comparison::SettledOnly(_), Comparison::ProvisionalOnly(_)]
        ));
        for availability in [100, 101] {
            let retro = [row("A", 2, availability, 50, 20)];
            assert!(matches!(compare(&before,&retro), Err(e) if e.code == "FMINE-REF-110"));
        }
        assert!(
            matches!(compare(&[before[0].clone(),before[0].clone()],&[]), Err(e) if e.code == "FMINE-REF-507")
        );
    }
}
