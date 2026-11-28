//! DESIGN (BD-264, GATE-CRUC-03). Match modeled heap stock to the monthly book.
//! Determinism: DeterministicPerIsa

use std::fmt;

use fmine_claim::{AdditivityClass, Claim, SpatialSupport};
use fmine_core::{codec::Encoder, hash::blake3_hash};
use fmine_evidence::{EvidenceClass, KnowledgeState, Refusal, RefusalCode};
use fmine_plant::{
    cards::heap_inventory::{
        HeapInventoryInput, HeapOwnership, Probability,
        book::{BookPeriodBalance, HeapBookInput, roll_forward_heap_book},
        estimate_heap_inventory,
        panel::{PanelHeapInventoryInput, estimate_heap_inventory_from_panels},
    },
    reconciliation::Kilograms,
};
use fmine_time::{CivilDate, NS_PER_DAY, days_in_month};
use fmine_units::ExactQty;

use super::{ZERO, arithmetic, exact, merge_uu};

pub const OUTPUT_METRIC: &str = "bullion.monthly_heap_comparison/1";

/// Select the declared book quantity used for the comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum BookReference {
    CarriedClose = 1,
    ReportedClose = 2,
}

/// A calendar month bounded by UTC midnight cuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UtcMonth {
    pub year: i32,
    pub month: u8,
}

impl UtcMonth {
    fn bounds(self) -> Result<(i64, i64), Refusal> {
        let invalid = || {
            Refusal::new(
                RefusalCode::SupportMismatch102,
                "require a valid UTC month representable in nanoseconds",
            )
        };
        let first = CivilDate::new(self.year, self.month, 1)
            .map_err(|_| invalid())?
            .to_epoch_days();
        let last = first + i64::from(days_in_month(self.year, self.month));
        Ok((
            first.checked_mul(NS_PER_DAY).ok_or_else(invalid)?,
            last.checked_mul(NS_PER_DAY).ok_or_else(invalid)?,
        ))
    }
}

/// Recompute the chosen posterior from its anchored input.
pub enum HeapModel<'a> {
    Lift(&'a Claim<HeapInventoryInput>),
    Panel(&'a Claim<PanelHeapInventoryInput>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct MonthlyHeapReport {
    pub month: UtcMonth,
    pub pad: String,
    pub element: String,
    pub ownership: HeapOwnership,
    pub book: BookPeriodBalance,
    pub reference: BookReference,
    pub book_threshold_kg: ExactQty,
    pub p10_kg: Kilograms,
    pub p50_kg: Kilograms,
    pub p90_kg: Kilograms,
    pub observation_count: usize,
    pub probability_below_book: Probability,
    pub probability_calibrated: bool,
}

impl fmt::Display for MonthlyHeapReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reference = match self.reference {
            BookReference::CarriedClose => "Carried book close",
            BookReference::ReportedClose => "Reported book close",
        };
        let percent = 100.0 * self.probability_below_book.value();
        let probability = if percent > 0.0 && percent < 0.001 {
            format!("{percent:.3e}%")
        } else {
            format!("{percent}%")
        };
        writeln!(
            f,
            "Heap {} ({}) · {:04}-{:02} UTC\n{reference}: {:.3} kg\nPosterior P10/P50/P90: {:.3} / {:.3} / {:.3} kg\nConditional model probability below book (uncalibrated): {probability}",
            self.pad,
            self.element,
            self.month.year,
            self.month.month,
            self.book_threshold_kg.to_f64(),
            self.p10_kg.value(),
            self.p50_kg.value(),
            self.p90_kg.value(),
        )?;
        match self.ownership {
            HeapOwnership::ProjectTotal => writeln!(f, "Ownership basis is project total")?,
            HeapOwnership::Attributable { interest } => writeln!(
                f,
                "Ownership basis is attributable at {}/{}",
                interest.num(),
                interest.den()
            )?,
        }
        if let Some(comparison) = &self.book.comparison
            && !comparison.within_tolerance
        {
            writeln!(
                f,
                "Reported minus carried close exceeds tolerance: {:.3} troy oz",
                comparison.residual_oz_t.to_f64(),
            )?;
        }
        Ok(())
    }
}

/// Reconcile recoverable stock with the selected book close on the same cut.
/// Book history ends at that cut. The returned Claim retains both sources.
pub fn monthly_heap_report(
    month: UtcMonth,
    model: HeapModel<'_>,
    book: &Claim<HeapBookInput>,
    reference: BookReference,
) -> Result<Claim<MonthlyHeapReport>, Refusal> {
    let (start_ns, end_ns) = month.bounds()?;
    let (posterior, model_source) = match model {
        HeapModel::Lift(input) => (estimate_heap_inventory(input)?, input.claim_id),
        HeapModel::Panel(input) => (estimate_heap_inventory_from_panels(input)?, input.claim_id),
    };
    let estimate = &posterior.value;
    let rolled = roll_forward_heap_book(book)?;
    let balances = &rolled.value;
    if estimate.pad != balances.pad
        || estimate.element != balances.element
        || estimate.as_of_ns != end_ns
    {
        return Err(Refusal::new(
            RefusalCode::SupportMismatch102,
            "heap posterior and book must name the same pad, element and month-end cut",
        ));
    }
    if estimate.ownership != balances.ownership {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            "heap posterior and book must use the same ownership basis",
        ));
    }
    let period = balances
        .periods
        .last()
        .filter(|period| (period.start_ns, period.end_ns) == (start_ns, end_ns))
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::SupportMismatch102,
                "book snapshot must end with the exact requested UTC month",
            )
        })?;
    let threshold_oz = match reference {
        BookReference::CarriedClose => period.closing,
        BookReference::ReportedClose => {
            period
                .comparison
                .as_ref()
                .ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::NotObservable202,
                        "requested reported book close is absent",
                    )
                })?
                .reported
        }
    };
    let threshold_kg = threshold_oz
        .value()
        .troy_oz_to_grams()
        .and_then(|grams| grams.checked_div(ExactQty::from_integer(1_000)))
        .map_err(arithmetic)?;
    let mut below = 0.0;
    let mut total = 0.0;
    for member in estimate.members.values() {
        let Some(lifts) = &member.remaining_by_lift_kg else {
            continue;
        };
        let remaining = lifts
            .values()
            .try_fold(ZERO, |sum, &kg| sum.checked_add(kg))
            .map_err(arithmetic)?;
        let weight = member.weight.value();
        total += weight;
        if remaining
            .checked_cmp(threshold_kg)
            .map_err(arithmetic)?
            .is_lt()
        {
            below += weight;
        }
    }
    if !total.is_finite() || total <= 0.0 {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "heap posterior has no finite positive mass",
        ));
    }
    let probability = below / total;
    let mut enc = Encoder::new_frame(*b"HMRP", 1);
    enc.put_str(&posterior.claim_id.to_string());
    enc.put_str(&rolled.claim_id.to_string());
    enc.put_i64(start_ns);
    enc.put_i64(end_ns);
    enc.put_u8(reference as u8);
    exact(&mut enc, threshold_kg);
    enc.put_u64(probability.to_bits());
    let summary = MonthlyHeapReport {
        month,
        pad: estimate.pad.clone(),
        element: estimate.element.clone(),
        ownership: estimate.ownership,
        book: period.clone(),
        reference,
        book_threshold_kg: threshold_kg,
        p10_kg: estimate.p10_kg,
        p50_kg: estimate.p50_kg,
        p90_kg: estimate.p90_kg,
        observation_count: estimate.observation_count,
        probability_below_book: Probability::new(probability),
        probability_calibrated: false,
    };
    Ok(Claim::new(
        OUTPUT_METRIC,
        summary,
        &blake3_hash(&enc.finish()).to_hex(),
        posterior.representation.clone(),
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        posterior
            .evidence
            .meet(rolled.evidence)
            .meet(EvidenceClass::ModelledUncalibrated),
        posterior.epistemic.and(rolled.epistemic),
        posterior
            .state
            .and(rolled.state)
            .and(KnowledgeState::Estimated),
        posterior.confidentiality().join(rolled.confidentiality()),
        merge_uu(&posterior.uu_terms, &rolled.uu_terms)?,
        vec![model_source, book.claim_id],
        posterior
            .anchors
            .iter()
            .chain(&rolled.anchors)
            .cloned()
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use fmine_claim::{Confidentiality, Representation};
    use fmine_core::anchor::SourceAnchor;
    use fmine_evidence::EpistemicStatus;
    use fmine_plant::cards::heap_inventory::{
        HeapLift, HeapScenario, LeachCurve,
        book::{BookPeriod, TroyOunces},
        panel::{ApplicationPeriod, HeapPanel, PanelHydraulics, PanelSolutionObservation},
    };
    use fmine_units::Recoverable;

    use super::*;

    const JANUARY: UtcMonth = UtcMonth {
        year: 2026,
        month: 1,
    };
    const FEBRUARY: UtcMonth = UtcMonth {
        year: 2026,
        month: 2,
    };

    fn qty(decimal: &str) -> ExactQty {
        ExactQty::from_decimal_str(decimal).unwrap()
    }

    fn source<T>(metric: &str, value: T, tag: &str, label: Confidentiality) -> Claim<T> {
        Claim::new(
            metric,
            value,
            tag,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            AdditivityClass::NonAdditive,
            EvidenceClass::Assumed,
            EpistemicStatus::KnownKnown,
            KnowledgeState::Known,
            label,
            vec![],
            vec![],
            vec![SourceAnchor::new(
                "synthetic-heap-month",
                fmine_core::hash::sha256(tag.as_bytes()).0,
                metric,
            )],
        )
    }

    fn heap(month: UtcMonth) -> HeapInventoryInput {
        let (start, _) = JANUARY.bounds().unwrap();
        let (_, end) = month.bounds().unwrap();
        let members = [("low", "0.4"), ("high", "0.8")];
        HeapInventoryInput {
            pad: "synthetic-pad".into(),
            element: "Au".into(),
            ownership: HeapOwnership::ProjectTotal,
            as_of_ns: end,
            lifts: BTreeMap::from([(
                "lift-1".into(),
                HeapLift {
                    irrigated_at_ns: start,
                    contained_kg: qty("100"),
                    recovered_kg: ZERO,
                    lost_kg: ZERO,
                    observation: None,
                },
            )]),
            scenarios: members
                .into_iter()
                .map(|(key, recovery)| {
                    (
                        key.into(),
                        HeapScenario {
                            weight: 1,
                            curves: BTreeMap::from([(
                                "lift-1".into(),
                                LeachCurve {
                                    ultimate_fraction: qty(recovery),
                                    rate_per_day: qty("0.6931471805599453"),
                                },
                            )]),
                        },
                    )
                })
                .collect(),
        }
    }

    fn lift_source(value: HeapInventoryInput) -> Claim<HeapInventoryInput> {
        let tag = value.canonical_tag();
        source(
            fmine_plant::cards::heap_inventory::INPUT_METRIC,
            value,
            &tag,
            Confidentiality::public(),
        )
    }

    fn panel_source() -> Claim<PanelHeapInventoryInput> {
        let heap = heap(FEBRUARY);
        let start = heap.lifts["lift-1"].irrigated_at_ns;
        let hydraulics = heap
            .scenarios
            .keys()
            .map(|id| {
                (
                    id.clone(),
                    BTreeMap::from([(
                        "panel-1".into(),
                        PanelHydraulics {
                            mobile_water_fraction: qty("1"),
                            channelled_fraction: ZERO,
                        },
                    )]),
                )
            })
            .collect();
        let value = PanelHeapInventoryInput {
            panels: BTreeMap::from([(
                "panel-1".into(),
                HeapPanel {
                    lift: "lift-1".into(),
                    contained_kg: qty("100"),
                    drainage_depth_m: ZERO,
                    application: vec![ApplicationPeriod {
                        end_ns: heap.as_of_ns,
                        litres_per_m2_hour: qty("10"),
                    }],
                    observation: Some(PanelSolutionObservation {
                        start_ns: start,
                        end_ns: start + NS_PER_DAY,
                        available_at_ns: heap.as_of_ns,
                        pregnant_litres: qty("1000000"),
                        pregnant_mg_per_litre: qty("40"),
                        barren_litres: ZERO,
                        barren_mg_per_litre: ZERO,
                        standard_deviation_kg: qty("1"),
                    }),
                },
            )]),
            heap,
            hydraulics,
        };
        let tag = value.canonical_tag();
        source(
            fmine_plant::cards::heap_inventory::panel::INPUT_METRIC,
            value,
            &tag,
            Confidentiality::public(),
        )
    }

    fn oz_from_grams(grams: &str) -> TroyOunces<Recoverable> {
        TroyOunces::new(qty(grams).grams_to_troy_oz().unwrap())
    }

    fn book_through(month: UtcMonth) -> HeapBookInput {
        let periods = [JANUARY, FEBRUARY]
            .into_iter()
            .take(usize::from(month.month))
            .map(|row| BookPeriod {
                end_ns: row.bounds().unwrap().1,
                placements: BTreeMap::new(),
                produced: TroyOunces::new(ZERO),
                reported_close: Some(oz_from_grams("40000")),
            })
            .collect();
        HeapBookInput {
            pad: "synthetic-pad".into(),
            element: "Au".into(),
            ownership: HeapOwnership::ProjectTotal,
            opening_at_ns: JANUARY.bounds().unwrap().0,
            opening: oz_from_grams("60000"),
            periods,
            comparison_tolerance_oz_t: qty("1"),
        }
    }

    fn book_source(value: HeapBookInput) -> Claim<HeapBookInput> {
        let tag = value.canonical_tag();
        source(
            fmine_plant::cards::heap_inventory::book::INPUT_METRIC,
            value,
            &tag,
            Confidentiality::internal(),
        )
    }

    #[test]
    fn test_monthly_heap_report_narrows_after_panel_evidence() {
        let january_model = lift_source(heap(JANUARY));
        let january_book = book_source(book_through(JANUARY));
        let january = monthly_heap_report(
            JANUARY,
            HeapModel::Lift(&january_model),
            &january_book,
            BookReference::CarriedClose,
        )
        .unwrap();
        assert_eq!(january.value.book_threshold_kg, qty("60"));
        assert_eq!(january.value.probability_below_book.value(), 0.5);
        assert_eq!(
            (january.value.p10_kg.value(), january.value.p90_kg.value()),
            (40.0, 80.0)
        );

        let february_model = panel_source();
        let february_book = book_source(book_through(FEBRUARY));
        let february = monthly_heap_report(
            FEBRUARY,
            HeapModel::Panel(&february_model),
            &february_book,
            BookReference::CarriedClose,
        )
        .unwrap();
        // One day at ln(2)/day mobilizes half the ultimate stock. The 40 kg
        // collection agrees with 80 kg ultimate, 20 standard deviations from 40 kg ultimate.
        assert_eq!(
            (february.value.p10_kg.value(), february.value.p90_kg.value()),
            (80.0, 80.0)
        );
        assert!(february.value.probability_below_book.value() < 1e-12);
        assert_eq!(february.value.observation_count, 1);
        assert!(!february.value.probability_calibrated);
        assert_eq!(
            february.parents,
            [february_model.claim_id, february_book.claim_id]
        );
        assert_eq!(february.anchors.len(), 2);
        assert_eq!(february.confidentiality(), february_book.confidentiality());
        let report = february.value.to_string();
        assert!(report.contains("2026-02 UTC"));
        assert!(report.contains("uncalibrated"));
        assert!(
            report
                .lines()
                .any(|line| line.contains("uncalibrated") && line.contains("e-"))
        );
        assert!(report.contains("exceeds tolerance"));
    }

    #[test]
    fn test_reported_reference_counts_only_exactly_less_and_requires_a_source_value() {
        let model = lift_source(heap(JANUARY));
        let observed = book_source(book_through(JANUARY));
        let report = monthly_heap_report(
            JANUARY,
            HeapModel::Lift(&model),
            &observed,
            BookReference::ReportedClose,
        )
        .unwrap();
        assert_eq!(report.value.book_threshold_kg, qty("40"));
        assert_eq!(report.value.probability_below_book.value(), 0.0);
        assert!(
            !report
                .value
                .book
                .comparison
                .as_ref()
                .unwrap()
                .within_tolerance
        );
        let mut no_report = book_through(JANUARY);
        no_report.periods[0].reported_close = None;
        let missing = book_source(no_report);
        assert_eq!(
            monthly_heap_report(
                JANUARY,
                HeapModel::Lift(&model),
                &missing,
                BookReference::ReportedClose
            )
            .unwrap_err()
            .code,
            "FMINE-REF-202",
        );
    }

    #[test]
    fn test_heap_report_refuses_unmatched_basis_period_and_book_vintage() {
        let january = lift_source(heap(JANUARY));
        let january_book = book_source(book_through(JANUARY));
        let later_book = book_source(book_through(FEBRUARY));
        let mut wrong_basis = heap(JANUARY);
        wrong_basis.ownership = HeapOwnership::Attributable {
            interest: qty("0.5"),
        };
        let wrong_basis = lift_source(wrong_basis);
        assert_eq!(
            monthly_heap_report(
                JANUARY,
                HeapModel::Lift(&wrong_basis),
                &january_book,
                BookReference::CarriedClose
            )
            .unwrap_err()
            .code,
            "FMINE-REF-105",
        );
        let mut wrong_pad = heap(JANUARY);
        wrong_pad.pad = "other-pad".into();
        let wrong_pad = lift_source(wrong_pad);
        assert_eq!(
            monthly_heap_report(
                JANUARY,
                HeapModel::Lift(&wrong_pad),
                &january_book,
                BookReference::CarriedClose
            )
            .unwrap_err()
            .code,
            "FMINE-REF-102",
        );
        for (month, book) in [(JANUARY, &later_book), (FEBRUARY, &january_book)] {
            assert_eq!(
                monthly_heap_report(
                    month,
                    HeapModel::Lift(&january),
                    book,
                    BookReference::CarriedClose
                )
                .unwrap_err()
                .code,
                "FMINE-REF-102",
            );
        }
    }
}
