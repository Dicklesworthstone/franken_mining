//! DESIGN: coverage-to-bounds wiring (BD-351.S2, plan §17.4).
//! Bridges Crucible's SMU-support geometallurgical [`CoverageReport`] (`BD-300`) and
//! evidence-origin accounting (`BD-352`) onto S1's exact two-stratum recovery bounds kernel.
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use fmine_claim::origin::{OriginId, OriginRelation, RelationStatus};
use fmine_claim::{
    AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport, UuTerm,
};
use fmine_core::anchor::SourceAnchor;
use fmine_evidence::{
    EpistemicStatus, EvidenceClass, KnowledgeState, KuKind, Refusal, RefusalCode,
};
use fmine_plant::cards::coverage::{CoverageReport, DomainCoverage, DomainId, ExactInterval};

use crate::card::render::{js, rq};

use super::{
    BoundCard, INPUT_METRIC, Interval, ONE, Rat, RecoveryBoundModel, Stability, TestCondition,
    WeightBasis, ZERO, bad, evaluate, exact, interval, max, min, positive_metal_share,
};

type CoverageResult<T> = std::result::Result<T, Refusal>;

/// One metallurgical recovery testwork record with `BD-352` evidence-origin identity and relation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestworkSample {
    /// Sample identifier matching `CoverageBand::tested_sample_ids`.
    pub sample_id: String,
    /// Canonical evidence-origin identity (`BD-352`).
    pub origin_id: OriginId,
    /// Typed statistical dependence relation (`BD-352`).
    pub relation: OriginRelation,
    /// Manual review gate on `relation` (`BD-352`).
    pub relation_status: RelationStatus,
    /// Exact closed recovery fraction interval `[lower, upper]` in `[0, 1]`.
    pub recovery: Interval,
    /// Evidence class of this testwork record (never upgraded by derivation).
    pub evidence_class: EvidenceClass,
    /// QuadTemporal `availability_time` in nanoseconds (checked against report `as_of_ns`, INV-013).
    pub available_at_ns: i64,
    /// Provenance source anchor for this testwork record.
    pub anchor: SourceAnchor,
}

/// Optional cited narrower recovery bound for the untested stratum `U`.
/// Defaults to physical `[0, 1]` classed `EvidenceClass::Assumed` when omitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UntestedRecoveryBound {
    pub recovery: Interval,
    pub evidence_class: EvidenceClass,
    pub basis: String,
    pub anchor: SourceAnchor,
}

/// Collection of metallurgical recovery testwork records for a domain (`BD-351.S2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestworkSet {
    pub samples: Vec<TestworkSample>,
    pub untested_bound: Option<UntestedRecoveryBound>,
}

/// Exact two-stratum representation mapped from a domain's [`CoverageReport`] (`BD-351.S2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwoStrata {
    pub domain_id: DomainId,
    pub bands_tested: Vec<String>,
    pub bands_untested: Vec<String>,
    untested_band_metal: Vec<(String, Interval)>,
    pub tested_contained_metal_grams: Interval,
    pub untested_contained_metal_grams: Interval,
    /// Contained-metal share of `U` (NEVER a dry-tonne share).
    pub untested_metal_fraction: Interval,
    /// True when point inputs yield a degenerate point interval `lower == upper`.
    pub point_weight_degenerate: bool,
    /// The inactive physical interval [0, 1] when there are no covered bands.
    pub tested_recovery: Interval,
    pub tested_evidence: EvidenceClass,
    pub untested_recovery: Interval,
    pub untested_evidence: EvidenceClass,
    pub untested_bound_basis: String,
    pub raw_sample_count: usize,
    pub canonical_origin_count: usize,
    pub deduplicated_copy_count: usize,
    pub anchors: Vec<SourceAnchor>,
    pub coverage_digest: String,
}

/// Decision specification for evaluating one domain from a [`CoverageReport`].
#[derive(Debug, Clone, PartialEq)]
pub struct DomainDecisionSpec {
    pub domain_id: DomainId,
    pub model_key: String,
    pub question: String,
    pub route: String,
    pub metal: String,
    pub additivity_basis: String,
    pub threshold: Rat,
    pub confidentiality: Confidentiality,
    pub uu_term: UuTerm,
}

/// Conditional testwork choices. Only the source-bound evaluation can construct a plan.
#[derive(Debug, Clone, PartialEq)]
pub struct BandTestPlan(pub(super) Claim<BandTests>);

#[derive(Debug, Clone, PartialEq)]
pub(super) struct BandTests {
    pub basis: String,
    pub coverage_digest: String,
    pub card_digest: String,
    pub singles: Vec<BandChoice>,
    pub meet: BandMinimum,
    pub miss: BandMinimum,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum BandMinimum {
    AlreadyStable,
    Impossible,
    Selected {
        ids: Vec<String>,
        grams: Rat,
        condition: TestCondition,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct BandChoice {
    pub id: String,
    pub grams: Rat,
    pub share: Rat,
    pub proceed: TestCondition,
    pub stop: TestCondition,
}

// DESIGN. Apply the original decisive condition a second time, inside U.
// Unselected metal retains the entire declared range. The tested group
// must establish a bound on its metal-weighted recovery, not one assay.
fn band_condition(
    aggregate: &TestCondition,
    share: Rat,
    range: Interval,
) -> CoverageResult<TestCondition> {
    let weight = Interval {
        lower: share,
        upper: share,
    };
    match aggregate {
        TestCondition::RecoveryLowerAtLeast(bound) => {
            super::condition(weight, range.lower, range, *bound, true)
        }
        TestCondition::RecoveryUpperBelow(bound) => {
            super::condition(weight, range.upper, range, *bound, false)
        }
        other => Ok(other.clone()),
    }
}

// DESIGN (bd-zpu6.8). Each selected gram can move the adverse endpoint by
// the same amount, U.upper - U.lower. The heaviest k bands therefore give
// the largest possible change for k tests. A strict miss must cross the
// threshold even when some other k-band set could reach equality.
fn minimum_bands(
    card: &BoundCard,
    ranked: &[BandChoice],
    total: Rat,
    proceed: bool,
) -> CoverageResult<BandMinimum> {
    let overall = if proceed {
        &card.summary().proceed_condition
    } else {
        &card.summary().stop_condition
    };
    match overall {
        TestCondition::AlreadyStable => return Ok(BandMinimum::AlreadyStable),
        TestCondition::Impossible { .. } => return Ok(BandMinimum::Impossible),
        _ => {}
    }
    let mut ids = Vec::new();
    let mut grams = ZERO;
    for band in ranked {
        ids.push(band.id.clone());
        grams = exact(grams.checked_add(band.grams))?;
        let condition = band_condition(
            overall,
            exact(grams.checked_div(total))?,
            card.inputs().value.untested_recovery,
        )?;
        if !matches!(condition, TestCondition::Impossible { .. }) {
            return Ok(BandMinimum::Selected {
                ids,
                grams,
                condition,
            });
        }
    }
    Err(bad(
        RefusalCode::NumericalCertificateFailed207,
        "all bands failed to reproduce the aggregate test condition",
    ))
}

/// Outcome of evaluating one domain in a multi-domain coverage batch.
#[derive(Debug, Clone, PartialEq)]
pub enum DomainBoundOutcome {
    Evaluated {
        domain_id: DomainId,
        strata: Box<TwoStrata>,
        card: Box<BoundCard>,
    },
    Refused {
        domain_id: DomainId,
        refusal: Refusal,
    },
}

/// Multi-domain coverage-to-bounds evaluation batch with canonical structured JSON logging.
#[derive(Debug, Clone, PartialEq)]
pub struct CoverageBoundsBatch {
    pub outcomes: Vec<DomainBoundOutcome>,
}

impl TwoStrata {
    /// Construct a validated `Claim<RecoveryBoundModel>` ready for `bounds::evaluate` (S1).
    #[allow(clippy::too_many_arguments)]
    pub fn to_recovery_bound_claim(
        &self,
        model_key: impl Into<String>,
        question: impl Into<String>,
        route: impl Into<String>,
        metal: impl Into<String>,
        additivity_basis: impl Into<String>,
        threshold: Rat,
        confidentiality: Confidentiality,
        uu_term: UuTerm,
    ) -> CoverageResult<Claim<RecoveryBoundModel>> {
        let mut untested_bound_basis = if self.point_weight_degenerate {
            format!(
                "{} [point weights rendered as degenerate contained-metal interval {}/{}]",
                self.untested_bound_basis,
                self.untested_metal_fraction.lower.num(),
                self.untested_metal_fraction.lower.den()
            )
        } else {
            self.untested_bound_basis.clone()
        };
        if self.bands_tested.is_empty() {
            untested_bound_basis.push_str(
                ". The tested stratum is inactive. Its physical interval has zero contained-metal weight.",
            );
        }
        let model = RecoveryBoundModel {
            model_key: model_key.into(),
            question: question.into(),
            route: route.into(),
            metal: metal.into(),
            additivity_basis: additivity_basis.into(),
            untested_bound_basis,
            weights: WeightBasis::ContainedMetal {
                untested_fraction: self.untested_metal_fraction,
            },
            tested_recovery: self.tested_recovery,
            untested_recovery: self.untested_recovery,
            threshold,
            partial_holdbacks: BTreeSet::new(),
            interactions: Vec::new(),
        };
        let tag = model.canonical_tag();
        let evidence = self.tested_evidence.meet(self.untested_evidence);
        Ok(Claim::new(
            INPUT_METRIC,
            model,
            &tag,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            AdditivityClass::NonAdditive,
            evidence,
            EpistemicStatus::KnownUnknown(KuKind::Parametric),
            KnowledgeState::Estimated,
            confidentiality,
            vec![uu_term],
            Vec::new(),
            self.anchors.clone(),
        ))
    }

    /// Build the input Claim and evaluate it directly through S1's exact [`evaluate`] kernel.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_card(
        &self,
        model_key: impl Into<String>,
        question: impl Into<String>,
        route: impl Into<String>,
        metal: impl Into<String>,
        additivity_basis: impl Into<String>,
        threshold: Rat,
        confidentiality: Confidentiality,
        uu_term: UuTerm,
    ) -> CoverageResult<BoundCard> {
        let claim = self.to_recovery_bound_claim(
            model_key,
            question,
            route,
            metal,
            additivity_basis,
            threshold,
            confidentiality,
            uu_term,
        )?;
        evaluate(&claim)
    }

    /// DESIGN (bd-zpu6.7). An aggregate bound alone does not constrain every band.
    /// Require a separate transfer assumption before inverting it for test design.
    pub fn evaluate_policy(
        &self,
        spec: &DomainDecisionSpec,
        band_basis: Option<&str>,
    ) -> CoverageResult<(BoundCard, Option<BandTestPlan>)> {
        if spec.domain_id != self.domain_id {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "decision domain differs from coverage",
            ));
        }
        let card = self.evaluate_card(
            &spec.model_key,
            &spec.question,
            &spec.route,
            &spec.metal,
            &spec.additivity_basis,
            spec.threshold,
            spec.confidentiality.clone(),
            spec.uu_term.clone(),
        )?;
        let Some(basis) = band_basis else {
            return Ok((card, None));
        };
        if basis.trim().is_empty() || basis.trim() != basis || basis.chars().any(char::is_control) {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "missing band transfer basis",
            ));
        }
        let total = self.untested_contained_metal_grams;
        if total.lower != total.upper {
            return Err(bad(
                RefusalCode::NotObservable202,
                "band test design requires point contained-metal masses for untested bands",
            ));
        }
        let mut singles: Vec<BandChoice> = Vec::new();
        for (id, mass) in &self.untested_band_metal {
            if mass.upper != ZERO {
                let share = exact(mass.upper.checked_div(total.upper))?;
                let solve = |bound| band_condition(bound, share, self.untested_recovery);
                let candidate = BandChoice {
                    id: id.clone(),
                    grams: mass.upper,
                    share,
                    proceed: solve(&card.summary().proceed_condition)?,
                    stop: solve(&card.summary().stop_condition)?,
                };
                // At most 100 bands. Preserve checked rational comparison, including overflow refusal.
                let mut index = 0;
                for other in &singles {
                    let order = exact(candidate.grams.checked_cmp(other.grams))?;
                    if order.is_gt() || (order.is_eq() && candidate.id < other.id) {
                        break;
                    }
                    index += 1;
                }
                singles.insert(index, candidate);
            }
        }
        let tests = BandTests {
            basis: basis.into(),
            coverage_digest: self.coverage_digest.clone(),
            card_digest: card.digest().into(),
            meet: minimum_bands(&card, &singles, total.upper, true)?,
            miss: minimum_bands(&card, &singles, total.upper, false)?,
            singles,
        };
        let digest = fmine_core::hash::sha256(tests.json().as_bytes());
        let parent = card.claim();
        let plan = BandTestPlan(Claim::new(
            "decision.untested-ore.band-tests/1",
            tests,
            &format!("band-tests/v1:{digest}"),
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            AdditivityClass::NonAdditive,
            parent.evidence.meet(EvidenceClass::Assumed),
            parent.epistemic,
            KnowledgeState::Estimated,
            parent.confidentiality().clone(),
            parent.uu_terms.clone(),
            vec![parent.claim_id],
            parent.anchors.clone(),
        ));
        Ok((card, Some(plan)))
    }
}

/// Map a domain's [`CoverageReport`] (`BD-300`) and [`TestworkSet`] (`BD-352`) onto S1's
/// two-stratum contained-metal recovery bounds inputs (`BD-351.S2`).
///
/// Rules enforced:
/// - `T` is the union of covered bands; `U` is the union of all uncovered bands (one stratum).
/// - `w_U` is the exact contained-metal share of `U` (never a tonne share). Point inputs yield
///   a degenerate interval (`point_weight_degenerate = true`).
/// - Without covered bands, `w_U = 1` on positive-metal feed and only the untested interval matters.
/// - Duplicate/reprinted/repeated-reading/replicate samples follow `BD-352` origin accounting
///   and NEVER narrow `R_T`.
/// - `R_U` defaults to physical `[0, 1]` (`EvidenceClass::Assumed`) unless a cited bound is supplied.
/// - Refuses missing band metal (`FMINE-REF-202` naming the band), declared blending interactions
///   (`FMINE-REF-103`), and coverage reports older than the testwork (`FMINE-REF-502`, INV-013).
pub fn strata_from_coverage(
    report: &CoverageReport,
    domain: &DomainId,
    tested: &TestworkSet,
) -> CoverageResult<TwoStrata> {
    let domain_cov = report.domain(domain).ok_or_else(|| {
        bad(
            RefusalCode::NoClaimInDomain201,
            format!(
                "domain {} is absent from coverage report {}",
                domain, report.report_id
            ),
        )
    })?;

    // INV-013 staleness guard: refuse when the coverage report predates any testwork record.
    if let Some(latest_avail) = tested.samples.iter().map(|s| s.available_at_ns).max()
        && (report.as_of_ns < latest_avail || domain_cov.as_of_ns < latest_avail)
    {
        return Err(bad(
            RefusalCode::StaleAnchor502,
            format!(
                "coverage report for domain {} (report as_of_ns={}, domain as_of_ns={}) is older than testwork availability ({latest_avail})",
                domain, report.as_of_ns, domain_cov.as_of_ns
            ),
        ));
    }

    // S1 validity condition: declared blending interactions invalidate additive recovery averaging.
    if !domain_cov.declared_interactions.is_empty() {
        return Err(bad(
            RefusalCode::NonAdditiveAverage103,
            format!(
                "domain {} carries declared blending interactions ({:?}) that invalidate additive recovery bounds",
                domain, domain_cov.declared_interactions
            ),
        ));
    }

    let (bands_tested, untested_band_metal, tested_metal, untested_metal, referenced_sample_ids) =
        partition_bands_and_metal(domain_cov)?;

    let untested_metal_fraction = positive_metal_share(tested_metal, untested_metal)?;
    let point_weight_degenerate = untested_metal_fraction.lower == untested_metal_fraction.upper;

    let origin_agg = aggregate_tested_recovery(&referenced_sample_ids, &tested.samples)?;

    let (untested_recovery, untested_evidence, untested_bound_basis, extra_anchor) = match &tested
        .untested_bound
    {
        None => (
            Interval {
                lower: ZERO,
                upper: ONE,
            },
            EvidenceClass::Assumed,
            "physical [0, 1] recovery bound (Assumed; no untested-stratum bound registered)"
                .to_string(),
            None,
        ),
        Some(bound) => {
            interval(bound.recovery, true)?;
            if bound.basis.is_empty()
                || bound.basis.trim() != bound.basis
                || bound.basis.chars().any(char::is_control)
            {
                return Err(bad(
                    RefusalCode::BasisMismatch105,
                    "untested recovery bound requires a non-empty trimmed basis description",
                ));
            }
            if !matches!(
                bound.evidence_class,
                EvidenceClass::Assumed
                    | EvidenceClass::Elicited
                    | EvidenceClass::Transferred { .. }
            ) {
                return Err(bad(
                    RefusalCode::BasisMismatch105,
                    format!(
                        "untested recovery bound evidence class {:?} cannot be Measured or Modelled",
                        bound.evidence_class
                    ),
                ));
            }
            validate_anchor(&bound.anchor, "untested_bound")?;
            (
                bound.recovery,
                bound.evidence_class,
                bound.basis.clone(),
                Some(bound.anchor.clone()),
            )
        }
    };

    let mut anchors = origin_agg.anchors;
    if let Some(a) = extra_anchor {
        anchors.push(a);
    }
    dedup_anchors(&mut anchors);

    Ok(TwoStrata {
        domain_id: domain.clone(),
        bands_tested,
        bands_untested: untested_band_metal
            .iter()
            .map(|(id, _)| id.clone())
            .collect(),
        untested_band_metal,
        tested_contained_metal_grams: tested_metal,
        untested_contained_metal_grams: untested_metal,
        untested_metal_fraction,
        point_weight_degenerate,
        tested_recovery: origin_agg.recovery,
        tested_evidence: origin_agg.evidence,
        untested_recovery,
        untested_evidence,
        untested_bound_basis,
        raw_sample_count: origin_agg.raw_sample_count,
        canonical_origin_count: origin_agg.canonical_origin_count,
        deduplicated_copy_count: origin_agg.deduplicated_copy_count,
        anchors,
        coverage_digest: report.digest().to_string(),
    })
}

/// Evaluate a multi-domain batch from one [`CoverageReport`] and emit per-domain outcomes
/// (including typed refusals for individual invalid domains without hiding failures).
#[must_use]
pub fn evaluate_coverage_batch(
    report: &CoverageReport,
    testwork_by_domain: &BTreeMap<DomainId, TestworkSet>,
    specs: &[DomainDecisionSpec],
) -> CoverageBoundsBatch {
    let mut outcomes = Vec::with_capacity(specs.len());
    for spec in specs {
        let Some(testwork) = testwork_by_domain.get(&spec.domain_id) else {
            outcomes.push(DomainBoundOutcome::Refused {
                domain_id: spec.domain_id.clone(),
                refusal: bad(
                    RefusalCode::NotObservable202,
                    format!("missing testwork set for domain {}", spec.domain_id),
                ),
            });
            continue;
        };
        match strata_from_coverage(report, &spec.domain_id, testwork).and_then(|strata| {
            let (card, _) = strata.evaluate_policy(spec, None)?;
            Ok((strata, card))
        }) {
            Ok((strata, card)) => outcomes.push(DomainBoundOutcome::Evaluated {
                domain_id: spec.domain_id.clone(),
                strata: Box::new(strata),
                card: Box::new(card),
            }),
            Err(refusal) => outcomes.push(DomainBoundOutcome::Refused {
                domain_id: spec.domain_id.clone(),
                refusal,
            }),
        }
    }
    CoverageBoundsBatch { outcomes }
}

impl CoverageBoundsBatch {
    /// Emit structured NDJSON records matching the `BD-351.S2` contract:
    /// - One `geomet_bound` record per domain
    /// - One final `geomet_bound_summary` record
    #[must_use]
    pub fn to_ndjson_events(&self) -> Vec<String> {
        let mut events = Vec::with_capacity(self.outcomes.len() + 1);
        let mut stable = 0usize;
        let mut unstable = 0usize;
        let mut refused = 0usize;

        for outcome in &self.outcomes {
            match outcome {
                DomainBoundOutcome::Evaluated {
                    domain_id,
                    strata,
                    card,
                } => {
                    let s = card.summary();
                    match s.stability {
                        Stability::StableProceed | Stability::StableStop => stable += 1,
                        Stability::Unstable => unstable += 1,
                    }
                    let bands_tested = strata
                        .bands_tested
                        .iter()
                        .map(|b| js(b))
                        .collect::<Vec<_>>()
                        .join(",");
                    let mut line = String::new();
                    let _ = write!(
                        line,
                        "{{\"event\":\"geomet_bound\",\"domain\":{},\"bands_tested\":[{}],\"w\":{{\"lower\":{},\"upper\":{},\"point_degenerate\":{}}},\"r_t\":{{\"lower\":{},\"upper\":{}}},\"r_u\":{{\"lower\":{},\"upper\":{}}},\"r_star\":{},\"bounds\":{{\"lower\":{},\"upper\":{}}},\"verdict\":{},\"decisive_bound\":{{\"proceed\":{},\"stop\":{}}}}}",
                        js(domain_id.as_str()),
                        bands_tested,
                        rq(s.untested_metal_fraction.lower),
                        rq(s.untested_metal_fraction.upper),
                        strata.point_weight_degenerate,
                        rq(strata.tested_recovery.lower),
                        rq(strata.tested_recovery.upper),
                        rq(strata.untested_recovery.lower),
                        rq(strata.untested_recovery.upper),
                        rq(s.threshold),
                        rq(s.recovery.lower),
                        rq(s.recovery.upper),
                        js(s.stability.as_str()),
                        condition_json(&s.proceed_condition),
                        condition_json(&s.stop_condition),
                    );
                    events.push(line);
                }
                DomainBoundOutcome::Refused { domain_id, refusal } => {
                    refused += 1;
                    let line = format!(
                        "{{\"event\":\"geomet_bound\",\"domain\":{},\"bands_tested\":[],\"w\":null,\"r_t\":null,\"r_u\":null,\"r_star\":null,\"bounds\":null,\"verdict\":\"refused\",\"decisive_bound\":null,\"refusal\":{{\"code\":{},\"what\":{},\"fix\":{}}}}}",
                        js(domain_id.as_str()),
                        js(refusal.code),
                        js(&refusal.what),
                        js(refusal.fix),
                    );
                    events.push(line);
                }
            }
        }

        events.push(format!(
            "{{\"event\":\"geomet_bound_summary\",\"domains\":{},\"stable\":{},\"unstable\":{},\"refused\":{}}}",
            self.outcomes.len(),
            stable,
            unstable,
            refused
        ));
        events
    }
}

fn condition_json(cond: &TestCondition) -> String {
    match cond {
        TestCondition::AlreadyStable => r#"{"kind":"already_stable"}"#.to_string(),
        TestCondition::RecoveryLowerAtLeast(r) => {
            format!(r#"{{"kind":"recovery_lower_at_least","value":{}}}"#, rq(*r))
        }
        TestCondition::RecoveryUpperBelow(r) => {
            format!(r#"{{"kind":"recovery_upper_below","value":{}}}"#, rq(*r))
        }
        TestCondition::Impossible { reason } => {
            format!(r#"{{"kind":"impossible","reason":{}}}"#, js(reason))
        }
    }
}

fn to_interval(iv: ExactInterval) -> Interval {
    Interval {
        lower: iv.lower,
        upper: iv.upper,
    }
}

fn add_interval(a: Interval, b: Interval) -> CoverageResult<Interval> {
    Ok(Interval {
        lower: exact(a.lower.checked_add(b.lower))?,
        upper: exact(a.upper.checked_add(b.upper))?,
    })
}

type PartitionedBands = (
    Vec<String>,
    Vec<(String, Interval)>,
    Interval,
    Interval,
    BTreeSet<String>,
);

fn partition_bands_and_metal(domain_cov: &DomainCoverage) -> CoverageResult<PartitionedBands> {
    let mut bands_tested = Vec::new();
    let mut bands_untested = Vec::new();
    let mut tested_metal = Interval {
        lower: ZERO,
        upper: ZERO,
    };
    let mut untested_metal = Interval {
        lower: ZERO,
        upper: ZERO,
    };
    let mut referenced_samples = BTreeSet::new();

    for band in &domain_cov.bands {
        let metal = to_interval(band.contained_metal()?);
        if band.is_covered() {
            bands_tested.push(band.band_id.clone());
            tested_metal = add_interval(tested_metal, metal)?;
            for sid in &band.tested_sample_ids {
                referenced_samples.insert(sid.clone());
            }
        } else {
            bands_untested.push((band.band_id.clone(), metal));
            untested_metal = add_interval(untested_metal, metal)?;
        }
    }

    Ok((
        bands_tested,
        bands_untested,
        tested_metal,
        untested_metal,
        referenced_samples,
    ))
}

struct OriginAggregation {
    recovery: Interval,
    evidence: EvidenceClass,
    raw_sample_count: usize,
    canonical_origin_count: usize,
    deduplicated_copy_count: usize,
    anchors: Vec<SourceAnchor>,
}

/// Aggregate `R_T` over tested samples while enforcing `BD-352` evidence-origin accounting so
/// duplicating, reprinting (`PublicationCopy`), repeatedly reading (`RepeatedReading`), or
/// adding `TechnicalReplicate` rows NEVER narrows `R_T`.
fn aggregate_tested_recovery(
    referenced_sample_ids: &BTreeSet<String>,
    all_samples: &[TestworkSample],
) -> CoverageResult<OriginAggregation> {
    let mut by_sample_id: BTreeMap<&str, Vec<&OriginId>> = BTreeMap::new();
    let mut links: BTreeMap<&OriginId, Vec<&OriginId>> = BTreeMap::new();
    let mut preparations = BTreeMap::new();
    for sample in all_samples {
        interval(sample.recovery, true)?;
        validate_anchor(&sample.anchor, &sample.sample_id)?;
        by_sample_id
            .entry(sample.sample_id.as_str())
            .or_default()
            .push(&sample.origin_id);
        // A preparation links its analytical replicates, even when the band names only
        // one reading. A shared systematic error alone does not establish the same sample.
        let linked = match &sample.relation {
            OriginRelation::TechnicalReplicate { sample_id }
                if matches!(sample.relation_status, RelationStatus::Reviewed { .. }) =>
            {
                preparations.insert(sample_id, &sample.origin_id)
            }
            OriginRelation::PublicationCopy { of_origin }
            | OriginRelation::RepeatedReading { of_origin } => Some(of_origin),
            OriginRelation::SupersedingPublication { supersedes, .. } => Some(supersedes),
            _ => None,
        };
        if let Some(other) = linked {
            links.entry(other).or_default().push(&sample.origin_id);
            links.entry(&sample.origin_id).or_default().push(other);
        }
    }

    if referenced_sample_ids.is_empty() {
        return Ok(OriginAggregation {
            recovery: Interval {
                lower: ZERO,
                upper: ONE,
            },
            evidence: EvidenceClass::Assumed,
            raw_sample_count: 0,
            canonical_origin_count: 0,
            deduplicated_copy_count: 0,
            anchors: Vec::new(),
        });
    }

    // Collect every sample directly referenced by a covered band, plus any origin-linked copy,
    // repeated reading, superseding publication, or replicate referencing those origins.
    let mut pending = Vec::new();
    for sid in referenced_sample_ids {
        let rows = by_sample_id.get(sid.as_str()).ok_or_else(|| {
            bad(
                RefusalCode::NotObservable202,
                format!("covered band references tested sample '{sid}' missing from TestworkSet"),
            )
        })?;
        pending.extend_from_slice(rows);
    }

    let mut selected = BTreeSet::new();
    while let Some(origin) = pending.pop() {
        if selected.insert(origin)
            && let Some(neighbours) = links.get(origin)
        {
            pending.extend_from_slice(neighbours);
        }
    }
    let relevant: Vec<_> = all_samples
        .iter()
        .filter(|sample| selected.contains(&sample.origin_id))
        .collect();

    // A reviewed edge affects every row of an origin. Never let a conflicting row
    // silently replace an original reading or select a parent by insertion order.
    // Every row of a reviewed replacement must be available at or after every
    // reading it supersedes. Keep both endpoints even for duplicate origins.
    let mut availability = BTreeMap::new();
    for sample in &relevant {
        let at = sample.available_at_ns;
        let (first, last) = availability.entry(&sample.origin_id).or_insert((at, at));
        *first = (*first).min(at);
        *last = (*last).max(at);
    }
    let mut lineage = BTreeMap::new();
    let mut prep_for_origin = BTreeMap::new();
    for sample in &relevant {
        if let RelationStatus::Reviewed { reviewer_role } = &sample.relation_status {
            if reviewer_role.trim().is_empty() {
                return Err(bad(
                    RefusalCode::MissingHumanToken304,
                    format!("missing reviewer role for origin {}", sample.origin_id),
                ));
            }
            if let OriginRelation::TechnicalReplicate { sample_id } = &sample.relation
                && let Some(prior) = prep_for_origin.insert(&sample.origin_id, sample_id)
                && prior != sample_id
            {
                return Err(bad(
                    RefusalCode::NoClaimInDomain201,
                    format!("conflicting preparations for origin {}", sample.origin_id),
                ));
            }
        }
        let edge = match &sample.relation {
            OriginRelation::PublicationCopy { of_origin }
            | OriginRelation::RepeatedReading { of_origin } => Some((of_origin, None)),
            OriginRelation::SupersedingPublication {
                supersedes,
                vintage_rank,
            } => Some((supersedes, Some(*vintage_rank))),
            _ => None,
        };
        if let Some((target, _)) = edge
            && (target == &sample.origin_id || !availability.contains_key(target))
        {
            return Err(bad(
                RefusalCode::NoClaimInDomain201,
                format!(
                    "sample {} has an absent or self-referential origin {target}",
                    sample.sample_id
                ),
            ));
        }
        let reviewed =
            edge.filter(|_| matches!(sample.relation_status, RelationStatus::Reviewed { .. }));
        if let Some(previous) = lineage.insert(&sample.origin_id, reviewed)
            && previous != reviewed
        {
            return Err(bad(
                RefusalCode::NoClaimInDomain201,
                format!(
                    "conflicting testwork lineage for origin {}",
                    sample.origin_id
                ),
            ));
        }
    }

    // Resolve copies and corrections together. Competing branches replace the same
    // original reading, even when the later correction names an intermediate vintage.
    let mut resolved: BTreeMap<&OriginId, (&OriginId, Option<u64>, i64)> = BTreeMap::new();
    let mut latest: BTreeMap<&OriginId, u64> = BTreeMap::new();
    for &start in lineage.keys() {
        let mut cur = start;
        let mut seen = BTreeSet::new();
        let mut chain = Vec::new();
        while !resolved.contains_key(cur)
            && let Some(&Some((next, rank))) = lineage.get(cur)
        {
            if !seen.insert(cur) {
                return Err(bad(
                    RefusalCode::NoClaimInDomain201,
                    format!("cyclic testwork lineage at origin {cur}"),
                ));
            }
            chain.push((cur, rank));
            cur = next;
        }
        // All targets were checked above. A copy carries its ancestors' latest
        // availability along its own path, never into a sibling branch.
        let (root, mut prior, mut available_at) =
            *resolved
                .entry(cur)
                .or_insert((cur, None, availability[cur].1));
        for (origin, rank) in chain.into_iter().rev() {
            let (first, last) = availability[origin];
            if let Some(rank) = rank {
                if rank == 0 {
                    return Err(bad(
                        RefusalCode::UndeclaredUnitBasisOrTz107,
                        format!("correction {origin} requires a positive vintage rank"),
                    ));
                }
                if first < available_at {
                    return Err(bad(
                        RefusalCode::StaleAnchor502,
                        format!(
                            "correction {origin} at {first} ns predates its target history at {available_at} ns"
                        ),
                    ));
                }
                if prior.is_some_and(|p| rank <= p) {
                    return Err(bad(
                        RefusalCode::StaleAnchor502,
                        format!("correction {origin} does not advance its target vintage"),
                    ));
                }
                let newest = latest.entry(root).or_default();
                *newest = (*newest).max(rank);
                prior = Some(rank);
            }
            available_at = available_at.max(last);
            resolved.insert(origin, (root, prior, available_at));
        }
    }

    let mut canonical_groups: BTreeMap<String, Vec<&TestworkSample>> = BTreeMap::new();
    let mut deduplicated_copy_count = 0usize;
    let mut anchors = Vec::new();

    for sample in &relevant {
        anchors.push(sample.anchor.clone());
        let Some(&(root, rank, _)) = resolved.get(&sample.origin_id) else {
            return Err(bad(
                RefusalCode::NoClaimInDomain201,
                "unresolved testwork origin",
            ));
        };
        let copy = matches!(lineage.get(&sample.origin_id), Some(Some((_, None))));
        if copy || rank.as_ref() != latest.get(root) {
            deduplicated_copy_count += 1;
            continue;
        }

        // Equally recent alternatives retain their conservative hull, but cannot
        // increase the number of tested preparations or independent observations.
        let group_key = match prep_for_origin.get(root) {
            Some(sample_id) => format!("replicate:{}", sample_id.as_str()),
            None => format!("origin:{}", root.as_str()),
        };
        canonical_groups.entry(group_key).or_default().push(sample);
    }

    if canonical_groups.is_empty() {
        return Err(bad(
            RefusalCode::NotObservable202,
            "no active canonical testwork origins remained after origin accounting",
        ));
    }

    // Conservative hull across all active canonical origins: adding copies, repeated readings,
    // replicates, or duplicate rows can NEVER narrow R_T.
    let mut r_lo: Option<Rat> = None;
    let mut r_hi: Option<Rat> = None;
    let mut evidence: Option<EvidenceClass> = None;

    for group in canonical_groups.values() {
        for sample in group {
            r_lo = Some(match r_lo {
                None => sample.recovery.lower,
                Some(cur) => min(cur, sample.recovery.lower)?,
            });
            r_hi = Some(match r_hi {
                None => sample.recovery.upper,
                Some(cur) => max(cur, sample.recovery.upper)?,
            });
            evidence = Some(match evidence {
                None => sample.evidence_class,
                Some(cur) => cur.meet(sample.evidence_class),
            });
        }
    }

    let (Some(lower), Some(upper), Some(evidence)) = (r_lo, r_hi, evidence) else {
        return Err(bad(
            RefusalCode::NotObservable202,
            "failed to aggregate active testwork recovery bounds",
        ));
    };

    dedup_anchors(&mut anchors);

    Ok(OriginAggregation {
        recovery: Interval { lower, upper },
        evidence,
        raw_sample_count: relevant.len(),
        canonical_origin_count: canonical_groups.len(),
        deduplicated_copy_count,
        anchors,
    })
}

fn validate_anchor(anchor: &SourceAnchor, label: &str) -> CoverageResult<()> {
    if anchor.artifact_path.trim().is_empty() || anchor.locator.trim().is_empty() {
        return Err(bad(
            RefusalCode::NoClaimInDomain201,
            format!(
                "testwork record '{label}' requires a non-empty source anchor path and locator"
            ),
        ));
    }
    Ok(())
}

fn dedup_anchors(anchors: &mut Vec<SourceAnchor>) {
    anchors.sort_by(|a, b| {
        a.artifact_path
            .cmp(&b.artifact_path)
            .then_with(|| a.locator.cmp(&b.locator))
            .then_with(|| a.artifact_sha256.cmp(&b.artifact_sha256))
    });
    anchors.dedup();
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_claim::origin::BatchGroupId;
    use fmine_core::hash::sha256;
    use fmine_plant::cards::coverage::{
        CardCoverageVerdict, CoverageBand, DomainCoverageSpec, evaluate_card_against_coverage,
    };
    use fmine_plant::cards::{
        CORRECTION_METRIC, CardVersion, INPUT_METRIC as PLANT_INPUT_METRIC, InputRequirement,
        InputUnit, InputValue, OutputScale, ROUTE_METRIC, RecoveryCorrection, RecoveryInputs,
        RecoveryModel, RecoveryScope, RouteAssumption, TEST_WORK_METRIC, TestWorkCard,
    };
    use fmine_time::ValidTime;
    use fmine_units::ExactQty;

    fn q(n: i128, d: i128) -> Rat {
        Rat::new(n, d).unwrap()
    }

    fn iv(a: i128, b: i128, d: i128) -> Interval {
        Interval {
            lower: q(a, d),
            upper: q(b, d),
        }
    }

    fn eiv(a: i128, b: i128, d: i128) -> ExactInterval {
        ExactInterval::new(q(a, d), q(b, d)).unwrap()
    }

    fn anchor(tag: &str) -> SourceAnchor {
        SourceAnchor::new(
            format!("synthetic/{tag}.csv"),
            sha256(tag.as_bytes()).0,
            format!("row:{tag}"),
        )
    }

    fn sample(
        id: &str,
        origin: &str,
        rel: OriginRelation,
        rec: Interval,
        avail_ns: i64,
    ) -> TestworkSample {
        TestworkSample {
            sample_id: id.into(),
            origin_id: OriginId::parse(origin).unwrap(),
            relation: rel,
            relation_status: RelationStatus::Reviewed {
                reviewer_role: "chief_metallurgist".into(),
            },
            recovery: rec,
            evidence_class: EvidenceClass::Measured,
            available_at_ns: avail_ns,
            anchor: anchor(id),
        }
    }

    fn uu() -> UuTerm {
        UuTerm {
            scenario_id: "untested-geomet-tail".into(),
            description: "Untested SMU band recovery may fall below tested bands".into(),
            downside_exposure_usd_m: 12.5,
            trigger_indicator: "targeted bottle-roll test on uncovered high-grade band".into(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn make_band(
        id: &str,
        lo_p: u8,
        hi_p: u8,
        val_lo: i128,
        val_hi: i128,
        tonnes: Option<ExactInterval>,
        grade: Option<ExactInterval>,
        samples: &[&str],
    ) -> CoverageBand {
        CoverageBand {
            band_id: id.into(),
            lower_percentile: lo_p,
            upper_percentile: hi_p,
            value_bounds: eiv(val_lo, val_hi, 1),
            lower_inclusive: lo_p == 0,
            upper_inclusive: true,
            dry_tonnes: tonnes,
            grade_g_per_t: grade,
            contained_metal_grams: None,
            tested_sample_ids: samples.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    #[test]
    fn test_strata_from_coverage_union_of_covered_bands() {
        let dom = DomainId::parse("oxide-main").unwrap();
        // 4 bands: B1 (covered), B2 (uncovered), B3 (covered), B4 (uncovered) ->
        // T = B1 U B3, U = B2 U B4 (collapsed into ONE untested stratum).
        let report = CoverageReport::from_domain_bands(
            "cov-union",
            10_000,
            vec![DomainCoverageSpec {
                domain_id: dom.clone(),
                variable_name: "Au".into(),
                unit: InputUnit::GramsPerDryMetricTonne,
                as_of_ns: 10_000,
                bands: vec![
                    make_band(
                        "B1",
                        0,
                        25,
                        0,
                        1,
                        Some(eiv(30, 30, 1)),
                        Some(eiv(1, 1, 1)),
                        &["S1"],
                    ),
                    make_band(
                        "B2",
                        25,
                        50,
                        1,
                        2,
                        Some(eiv(10, 10, 1)),
                        Some(eiv(2, 2, 1)),
                        &[],
                    ),
                    make_band(
                        "B3",
                        50,
                        75,
                        2,
                        3,
                        Some(eiv(20, 20, 1)),
                        Some(eiv(2, 2, 1)),
                        &["S2"],
                    ),
                    make_band(
                        "B4",
                        75,
                        100,
                        3,
                        5,
                        Some(eiv(10, 10, 1)),
                        Some(eiv(1, 1, 1)),
                        &[],
                    ),
                ],
                out_of_smu_range_sample_ids: BTreeSet::new(),
                declared_interactions: vec![],
            }],
        )
        .unwrap();
        let testwork = TestworkSet {
            samples: vec![
                sample(
                    "S1",
                    "orig-s1",
                    OriginRelation::NewObservation,
                    iv(88, 90, 100),
                    5_000,
                ),
                sample(
                    "S2",
                    "orig-s2",
                    OriginRelation::NewObservation,
                    iv(90, 92, 100),
                    6_000,
                ),
            ],
            untested_bound: None,
        };
        let strata = strata_from_coverage(&report, &dom, &testwork).unwrap();
        assert_eq!(strata.bands_tested, vec!["B1", "B3"]);
        assert_eq!(strata.bands_untested, vec!["B2", "B4"]);
        // M_T = 30*1 + 20*2 = 70 g; M_U = 10*2 + 10*1 = 30 g -> w_U = 30/100 = 3/10.
        assert_eq!(strata.tested_contained_metal_grams, iv(70, 70, 1));
        assert_eq!(strata.untested_contained_metal_grams, iv(30, 30, 1));
        assert_eq!(strata.untested_metal_fraction, iv(3, 3, 10));
        // Hull of [88/100, 90/100] and [90/100, 92/100] = [88/100, 92/100].
        assert_eq!(strata.tested_recovery, iv(88, 92, 100));
        // Default untested recovery is physical [0, 1] Assumed.
        assert_eq!(strata.untested_recovery, iv(0, 1, 1));
        assert_eq!(strata.untested_evidence, EvidenceClass::Assumed);
    }

    #[test]
    fn test_metal_weight_from_band_tonnes_and_grade_not_tonnes() {
        // Exact BD-351 tonne-trap known answer:
        // 80% tonnes @ 1.0 g/t tested + 20% tonnes @ 3.0 g/t untested ->
        // w_U = 60 / (80 + 60) = 3/7 (NOT 1/5!), R_T = 9/10, R_U in [4/10, 9/10] ->
        // aggregate recovery bounds = [24/35, 9/10] (matches S1 exactly!).
        let dom = DomainId::parse("tonne-trap").unwrap();
        let report = CoverageReport::from_domain_bands(
            "cov-tonne-trap",
            10_000,
            vec![DomainCoverageSpec {
                domain_id: dom.clone(),
                variable_name: "Au".into(),
                unit: InputUnit::GramsPerDryMetricTonne,
                as_of_ns: 10_000,
                bands: vec![
                    make_band(
                        "P00-P80",
                        0,
                        80,
                        0,
                        2,
                        Some(eiv(80, 80, 1)),
                        Some(eiv(1, 1, 1)),
                        &["S-LOW"],
                    ),
                    make_band(
                        "P80-P100",
                        80,
                        100,
                        2,
                        5,
                        Some(eiv(20, 20, 1)),
                        Some(eiv(3, 3, 1)),
                        &[],
                    ),
                ],
                out_of_smu_range_sample_ids: BTreeSet::new(),
                declared_interactions: vec![],
            }],
        )
        .unwrap();
        let testwork = TestworkSet {
            samples: vec![sample(
                "S-LOW",
                "orig-low",
                OriginRelation::NewObservation,
                iv(90, 90, 100),
                5_000,
            )],
            untested_bound: Some(UntestedRecoveryBound {
                recovery: iv(40, 90, 100),
                evidence_class: EvidenceClass::Elicited,
                basis: "elicited sulfide refractory range for uncovered high-grade band".into(),
                anchor: anchor("elicited-ru"),
            }),
        };
        let strata = strata_from_coverage(&report, &dom, &testwork).unwrap();
        assert_eq!(strata.untested_metal_fraction, iv(3, 3, 7));
        let card = strata
            .evaluate_card(
                "tonne-trap-from-coverage",
                "Does every completion meet 85% recovery?",
                "CIL",
                "Au",
                "two-stratum additive feed without blend interaction",
                q(85, 100),
                Confidentiality::internal(),
                uu(),
            )
            .unwrap();
        assert_eq!(card.summary().untested_metal_fraction, iv(3, 3, 7));
        assert_eq!(
            card.summary().recovery,
            Interval {
                lower: q(24, 35),
                upper: q(9, 10),
            }
        );
        assert_ne!(card.summary().recovery.lower, q(4, 5));
        assert_eq!(card.summary().stability, Stability::Unstable);
    }

    #[test]
    fn test_point_weights_render_as_degenerate_interval() {
        let dom = DomainId::parse("point-dom").unwrap();
        let report = CoverageReport::from_domain_bands(
            "cov-point",
            10_000,
            vec![DomainCoverageSpec {
                domain_id: dom.clone(),
                variable_name: "Au".into(),
                unit: InputUnit::GramsPerDryMetricTonne,
                as_of_ns: 10_000,
                bands: vec![
                    make_band(
                        "T-BAND",
                        0,
                        60,
                        0,
                        2,
                        Some(eiv(60, 60, 1)),
                        Some(eiv(2, 2, 1)),
                        &["S1"],
                    ),
                    make_band(
                        "U-BAND",
                        60,
                        100,
                        2,
                        4,
                        Some(eiv(40, 40, 1)),
                        Some(eiv(2, 2, 1)),
                        &[],
                    ),
                ],
                out_of_smu_range_sample_ids: BTreeSet::new(),
                declared_interactions: vec![],
            }],
        )
        .unwrap();
        let testwork = TestworkSet {
            samples: vec![sample(
                "S1",
                "orig-1",
                OriginRelation::NewObservation,
                iv(90, 90, 100),
                5_000,
            )],
            untested_bound: None,
        };
        let strata = strata_from_coverage(&report, &dom, &testwork).unwrap();
        assert!(strata.point_weight_degenerate);
        assert_eq!(
            strata.untested_metal_fraction.lower,
            strata.untested_metal_fraction.upper
        );
        assert_eq!(strata.untested_metal_fraction, iv(2, 2, 5));

        let card = strata
            .evaluate_card(
                "point-card",
                "Check point-weight rendering",
                "CIL",
                "Au",
                "additive parcels",
                q(85, 100),
                Confidentiality::internal(),
                uu(),
            )
            .unwrap();
        assert!(
            card.to_markdown()
                .contains("degenerate contained-metal interval 2/5")
        );
        assert!(
            card.to_json()
                .contains("degenerate contained-metal interval 2/5")
        );
    }

    #[test]
    fn reviewed_lineage_cannot_erase_a_wide_original_or_hide_a_mixed_cycle() {
        let ids = BTreeSet::from(["A".to_owned()]);
        let original = sample("A", "wide", OriginRelation::NewObservation, iv(4, 9, 10), 1);
        let narrow = sample(
            "B",
            "other",
            OriginRelation::NewObservation,
            iv(8, 8, 10),
            1,
        );
        let copy = sample(
            "copy",
            "wide",
            OriginRelation::PublicationCopy {
                of_origin: narrow.origin_id.clone(),
            },
            narrow.recovery,
            2,
        );
        let mut rows = [original, narrow, copy];
        for _ in 0..2 {
            assert!(matches!(
                aggregate_tested_recovery(&ids, &rows),
                Err(r) if r.code == "FMINE-REF-201"
            ));
            rows.reverse();
        }
        rows[1].relation = OriginRelation::SupersedingPublication {
            supersedes: rows[0].origin_id.clone(),
            vintage_rank: 2,
        };
        rows[2].sample_id = "A".into();
        assert!(matches!(
            aggregate_tested_recovery(&ids, &rows[1..]),
            Err(r) if r.code == "FMINE-REF-201"
        ));
    }

    #[test]
    fn only_reviewed_corrections_replace_recovery_and_preserve_history() {
        let ids = BTreeSet::from(["A".to_owned()]);
        let original = sample("A", "old", OriginRelation::NewObservation, iv(4, 9, 10), 1);
        let correction = |id, rank, recovery| {
            sample(
                id,
                id,
                OriginRelation::SupersedingPublication {
                    supersedes: original.origin_id.clone(),
                    vintage_rank: rank,
                },
                recovery,
                2,
            )
        };
        let mut rows = [
            correction("B", 2, iv(6, 8, 10)),
            correction("C", 3, iv(7, 8, 10)),
            original,
        ];
        let current = aggregate_tested_recovery(&ids, &rows).unwrap();
        assert_eq!(current.recovery, iv(7, 8, 10));
        assert_eq!(current.anchors, [anchor("A"), anchor("B"), anchor("C")]);
        assert_eq!(current.canonical_origin_count, 1);
        rows[0].relation_status = RelationStatus::ProposedAssertion;
        rows[1].relation_status = RelationStatus::ProposedAssertion;
        let proposed = aggregate_tested_recovery(&ids, &rows).unwrap();
        assert_eq!(proposed.recovery, iv(4, 9, 10));
        assert_eq!(proposed.canonical_origin_count, 3);
        assert_eq!(proposed.anchors, current.anchors);
    }

    #[test]
    fn current_recovery_follows_the_newest_branch_and_keeps_its_preparation() {
        let ids = BTreeSet::from(["first".to_owned()]);
        let prep = OriginRelation::TechnicalReplicate {
            sample_id: BatchGroupId::parse("prep").unwrap(),
        };
        let correction = |id, target, rank, value| {
            sample(
                id,
                id,
                OriginRelation::SupersedingPublication {
                    supersedes: OriginId::parse(target).unwrap(),
                    vintage_rank: rank,
                },
                iv(value, value, 10),
                10,
            )
        };
        let mut rows = [
            sample("first", "A", prep.clone(), iv(1, 9, 10), 1),
            sample("second", "B", prep, iv(7, 7, 10), 2),
            correction("C", "A", 2, 3),
            correction("D", "A", 3, 4),
            correction("E", "C", 4, 8),
        ];
        for _ in 0..2 {
            let got = aggregate_tested_recovery(&ids, &rows).unwrap();
            assert_eq!(got.recovery, iv(7, 8, 10));
            assert_eq!(got.canonical_origin_count, 1);
            assert_eq!(got.anchors.len(), 5);
            assert_eq!(got.deduplicated_copy_count, 3);
            rows.reverse();
        }
        rows[3] = correction("D", "A", 4, 4);
        let tied = aggregate_tested_recovery(&ids, &rows).unwrap();
        assert_eq!(tied.recovery, iv(4, 8, 10));
        assert_eq!(tied.canonical_origin_count, 1);
        assert_eq!(tied.deduplicated_copy_count, 2);
        rows[1].origin_id = rows[0].origin_id.clone();
        rows[1].relation = OriginRelation::TechnicalReplicate {
            sample_id: BatchGroupId::parse("other").unwrap(),
        };
        assert!(matches!(
            aggregate_tested_recovery(&ids, &rows),
            Err(r) if r.code == "FMINE-REF-201"
        ));
    }

    #[test]
    fn empty_review_and_stale_correction_cannot_override_an_observation() {
        let ids = BTreeSet::from(["A".to_owned()]);
        let mut rows = [
            sample("A", "A", OriginRelation::NewObservation, iv(1, 9, 10), 1),
            sample(
                "B",
                "B",
                OriginRelation::SupersedingPublication {
                    supersedes: OriginId::parse("A").unwrap(),
                    vintage_rank: 3,
                },
                iv(4, 8, 10),
                2,
            ),
            sample(
                "C",
                "C",
                OriginRelation::SupersedingPublication {
                    supersedes: OriginId::parse("B").unwrap(),
                    vintage_rank: 2,
                },
                iv(8, 8, 10),
                3,
            ),
        ];
        assert!(matches!(
            aggregate_tested_recovery(&ids, &rows),
            Err(r) if r.code == "FMINE-REF-502"
        ));
        let valid = aggregate_tested_recovery(&ids, &rows[..2]).unwrap();
        assert_eq!(valid.recovery, iv(4, 8, 10));
        let mut unranked = rows.clone();
        unranked[1].relation = OriginRelation::SupersedingPublication {
            supersedes: rows[0].origin_id.clone(),
            vintage_rank: 0,
        };
        assert!(matches!(
            aggregate_tested_recovery(&ids, &unranked[..2]),
            Err(r) if r.code == "FMINE-REF-107"
        ));
        rows[1].relation_status = RelationStatus::Reviewed {
            reviewer_role: "  ".into(),
        };
        assert!(matches!(
            aggregate_tested_recovery(&ids, &rows[..2]),
            Err(r) if r.code == "FMINE-REF-304"
        ));
    }

    #[test]
    fn a_correction_must_cover_every_target_reading_even_through_a_copy() {
        let ids = BTreeSet::from(["base".to_owned()]);
        let original = OriginId::parse("original").unwrap();
        let copy = sample(
            "copy",
            "link",
            OriginRelation::PublicationCopy {
                of_origin: original.clone(),
            },
            iv(4, 8, 10),
            6,
        );
        for target in [original, copy.origin_id.clone()] {
            let via_copy = target == copy.origin_id;
            let mut rows = [
                sample(
                    "base",
                    "original",
                    OriginRelation::NewObservation,
                    iv(4, 8, 10),
                    5,
                ),
                sample(
                    "later",
                    "original",
                    OriginRelation::NewObservation,
                    iv(1, 9, 10),
                    7,
                ),
                copy.clone(),
                sample(
                    "update",
                    "correction",
                    OriginRelation::SupersedingPublication {
                        supersedes: target,
                        vintage_rank: 1,
                    },
                    iv(7, 8, 10),
                    6,
                ),
            ];
            for _ in 0..2 {
                assert!(matches!(
                    aggregate_tested_recovery(&ids, &rows),
                    Err(r) if r.code == "FMINE-REF-502" && r.what.contains("correction")
                ));
                rows.reverse();
            }
            rows[3].available_at_ns = 7;
            let result = aggregate_tested_recovery(&ids, &rows).unwrap();
            assert_eq!(result.recovery, iv(7, 8, 10));
            assert_eq!(result.canonical_origin_count, 1);
            assert_eq!(result.anchors.len(), 4);
            rows[2].available_at_ns = 8;
            if via_copy {
                assert!(
                    matches!(aggregate_tested_recovery(&ids, &rows), Err(r) if r.code == "FMINE-REF-502")
                );
            } else {
                assert_eq!(
                    aggregate_tested_recovery(&ids, &rows).unwrap().recovery,
                    result.recovery
                );
            }
        }
    }

    #[test]
    fn same_sample_replicates_contribute_their_full_hull_and_sources() {
        let ids = BTreeSet::from(["A".to_owned()]);
        let replicate = OriginRelation::TechnicalReplicate {
            sample_id: BatchGroupId::parse("prep-1").unwrap(),
        };
        let mut rows = [
            sample("A", "first", replicate.clone(), iv(8, 9, 10), 1),
            sample("B", "second", replicate, iv(4, 7, 10), 2),
            sample(
                "C",
                "unrelated",
                OriginRelation::NewObservation,
                iv(0, 1, 1),
                3,
            ),
        ];
        rows[1].evidence_class = EvidenceClass::Assumed;
        for _ in 0..2 {
            let got = aggregate_tested_recovery(&ids, &rows).unwrap();
            assert_eq!(got.recovery, iv(4, 9, 10));
            assert_eq!(got.evidence, EvidenceClass::Assumed);
            assert_eq!(got.raw_sample_count, 2);
            assert_eq!(got.canonical_origin_count, 1);
            assert_eq!(got.anchors, [anchor("A"), anchor("B")]);
            rows.reverse();
        }
    }

    #[test]
    fn test_duplicate_tested_sample_never_narrows_bounds() {
        let dom = DomainId::parse("dup-dom").unwrap();
        let report = CoverageReport::from_domain_bands(
            "cov-dup",
            10_000,
            vec![DomainCoverageSpec {
                domain_id: dom.clone(),
                variable_name: "Au".into(),
                unit: InputUnit::GramsPerDryMetricTonne,
                as_of_ns: 10_000,
                bands: vec![
                    make_band(
                        "B1",
                        0,
                        70,
                        0,
                        2,
                        Some(eiv(70, 70, 1)),
                        Some(eiv(1, 1, 1)),
                        &["S1"],
                    ),
                    make_band(
                        "B2",
                        70,
                        100,
                        2,
                        5,
                        Some(eiv(30, 30, 1)),
                        Some(eiv(2, 2, 1)),
                        &[],
                    ),
                ],
                out_of_smu_range_sample_ids: BTreeSet::new(),
                declared_interactions: vec![],
            }],
        )
        .unwrap();

        let base = TestworkSet {
            samples: vec![sample(
                "S1",
                "orig-s1",
                OriginRelation::NewObservation,
                iv(86, 92, 100),
                4_000,
            )],
            untested_bound: None,
        };
        let base_strata = strata_from_coverage(&report, &dom, &base).unwrap();
        let base_card = base_strata
            .evaluate_card(
                "dup-check",
                "Check duplicate invariance",
                "CIL",
                "Au",
                "additive",
                q(80, 100),
                Confidentiality::internal(),
                uu(),
            )
            .unwrap();

        // Add PublicationCopy, RepeatedReading, TechnicalReplicate (with narrower [89, 89]),
        // AND an exact duplicate row of orig-s1 — none may narrow R_T or the aggregate bounds!
        let mut with_dups = base.clone();
        with_dups.samples.push(sample(
            "S1-reprint",
            "orig-s1-copy",
            OriginRelation::PublicationCopy {
                of_origin: OriginId::parse("orig-s1").unwrap(),
            },
            iv(89, 89, 100),
            4_500,
        ));
        with_dups.samples.push(sample(
            "S1-reread",
            "orig-s1-reread",
            OriginRelation::RepeatedReading {
                of_origin: OriginId::parse("orig-s1").unwrap(),
            },
            iv(90, 90, 100),
            4_600,
        ));
        with_dups.samples.push(sample(
            "S1-rep",
            "orig-s1-rep",
            OriginRelation::TechnicalReplicate {
                sample_id: BatchGroupId::parse("sample-s1").unwrap(),
            },
            iv(89, 90, 100),
            4_700,
        ));
        with_dups.samples.push(sample(
            "S1",
            "orig-s1",
            OriginRelation::NewObservation,
            iv(88, 90, 100),
            4_800,
        ));

        // Also add all duplicated/reprinted/replicate sample IDs directly into the covered band so
        // every BD-352 relation enters the active testwork set and still cannot narrow R_T.
        let report_with_dups = CoverageReport::from_domain_bands(
            "cov-dup-expanded",
            10_000,
            vec![DomainCoverageSpec {
                domain_id: dom.clone(),
                variable_name: "Au".into(),
                unit: InputUnit::GramsPerDryMetricTonne,
                as_of_ns: 10_000,
                bands: vec![
                    make_band(
                        "B1",
                        0,
                        70,
                        0,
                        2,
                        Some(eiv(70, 70, 1)),
                        Some(eiv(1, 1, 1)),
                        &["S1", "S1-reprint", "S1-reread", "S1-rep"],
                    ),
                    make_band(
                        "B2",
                        70,
                        100,
                        2,
                        5,
                        Some(eiv(30, 30, 1)),
                        Some(eiv(2, 2, 1)),
                        &[],
                    ),
                ],
                out_of_smu_range_sample_ids: BTreeSet::new(),
                declared_interactions: vec![],
            }],
        )
        .unwrap();

        let dup_strata = strata_from_coverage(&report_with_dups, &dom, &with_dups).unwrap();
        let dup_card = dup_strata
            .evaluate_card(
                "dup-check",
                "Check duplicate invariance",
                "CIL",
                "Au",
                "additive",
                q(80, 100),
                Confidentiality::internal(),
                uu(),
            )
            .unwrap();

        assert_eq!(dup_strata.raw_sample_count, 5);
        assert_eq!(dup_strata.deduplicated_copy_count, 2);
        assert_eq!(dup_strata.tested_recovery, base_strata.tested_recovery);
        assert_eq!(dup_card.summary().recovery, base_card.summary().recovery);
        assert_eq!(dup_card.summary().stability, base_card.summary().stability);
    }

    #[test]
    fn test_interval_band_tonnes_and_grade_propagate_to_weight_interval() {
        let dom = DomainId::parse("uncertain-mass").unwrap();
        // T: tonnes in [75, 85], grade in [1, 1] -> M_T in [75, 85].
        // U: tonnes in [15, 25], grade in [2, 3] -> M_U in [30, 75].
        // w_U = [30/(30+85), 75/(75+75)] = [30/115, 75/150] = [6/23, 1/2].
        let report = CoverageReport::from_domain_bands(
            "cov-interval-mass",
            10_000,
            vec![DomainCoverageSpec {
                domain_id: dom.clone(),
                variable_name: "Au".into(),
                unit: InputUnit::GramsPerDryMetricTonne,
                as_of_ns: 10_000,
                bands: vec![
                    make_band(
                        "T1",
                        0,
                        80,
                        0,
                        2,
                        Some(eiv(75, 85, 1)),
                        Some(eiv(1, 1, 1)),
                        &["S1"],
                    ),
                    make_band(
                        "U1",
                        80,
                        100,
                        2,
                        4,
                        Some(eiv(15, 25, 1)),
                        Some(eiv(2, 3, 1)),
                        &[],
                    ),
                ],
                out_of_smu_range_sample_ids: BTreeSet::new(),
                declared_interactions: vec![],
            }],
        )
        .unwrap();
        let testwork = TestworkSet {
            samples: vec![sample(
                "S1",
                "orig-s1",
                OriginRelation::NewObservation,
                iv(90, 90, 100),
                5_000,
            )],
            untested_bound: None,
        };
        let strata = strata_from_coverage(&report, &dom, &testwork).unwrap();
        assert!(!strata.point_weight_degenerate);
        assert_eq!(strata.tested_contained_metal_grams, iv(75, 85, 1));
        assert_eq!(strata.untested_contained_metal_grams, iv(30, 75, 1));
        assert_eq!(
            strata.untested_metal_fraction,
            Interval {
                lower: q(6, 23),
                upper: q(1, 2),
            }
        );
        let mut spec = DomainDecisionSpec {
            domain_id: dom,
            model_key: "interval-mass".into(),
            question: "Can recovery reach the target?".into(),
            route: "synthetic".into(),
            metal: "Au".into(),
            additivity_basis: "Additive synthetic feed".into(),
            threshold: q(85, 100),
            confidentiality: Confidentiality::internal(),
            uu_term: uu(),
        };
        let (aggregate, plan) = strata.evaluate_policy(&spec, None).unwrap();
        assert!(plan.is_none());
        assert_eq!(
            aggregate.summary().untested_metal_fraction,
            strata.untested_metal_fraction
        );
        let error = strata
            .evaluate_policy(&spec, Some("Per-band transfer"))
            .unwrap_err();
        assert_eq!(error.code, RefusalCode::NotObservable202.spec().code);
        spec.domain_id = DomainId::parse("other").unwrap();
        let error = strata.evaluate_policy(&spec, None).unwrap_err();
        assert_eq!(error.code, RefusalCode::BasisMismatch105.spec().code);
    }

    #[test]
    fn test_outside_validity_cards_unchanged() {
        let dom = DomainId::parse("oxide-gap").unwrap();
        let report = CoverageReport::from_domain_bands(
            "cov-outside",
            10_000,
            vec![DomainCoverageSpec {
                domain_id: dom.clone(),
                variable_name: "Au".into(),
                unit: InputUnit::GramsPerDryMetricTonne,
                as_of_ns: 10_000,
                bands: vec![
                    make_band(
                        "P00-P70",
                        0,
                        70,
                        0,
                        3,
                        Some(eiv(70, 70, 1)),
                        Some(eiv(1, 1, 1)),
                        &["S1"],
                    ),
                    make_band(
                        "P70-P100",
                        70,
                        100,
                        3,
                        10,
                        Some(eiv(30, 30, 1)),
                        Some(eiv(4, 4, 1)),
                        &[],
                    ),
                ],
                out_of_smu_range_sample_ids: BTreeSet::new(),
                declared_interactions: vec![],
            }],
        )
        .unwrap();

        // Build a real Crucible RecoveryModel (BD-176) whose box admits Au in [0, 12] g/t.
        let scope = RecoveryScope {
            circuit: "cil".into(),
            material_domain: dom.as_str().into(),
            dry_basis: "matched-total-dry-matter/v1".into(),
            element: "Au".into(),
        };
        fn make_claim<T>(metric: &str, value: T, tag: String) -> Claim<T> {
            Claim::new(
                metric,
                value,
                &tag,
                Representation::Deterministic,
                SpatialSupport::PeriodAggregate,
                AdditivityClass::NonAdditive,
                EvidenceClass::Assumed,
                EpistemicStatus::KnownKnown,
                KnowledgeState::Known,
                Confidentiality::public(),
                vec![],
                vec![],
                vec![anchor("plant-card")],
            )
        }
        let tw = TestWorkCard {
            version: CardVersion {
                id: "tw".into(),
                revision: "v1".into(),
            },
            scope: scope.clone(),
            valid_time: ValidTime {
                start_ns: 0,
                end_ns: 1_000,
            },
            input_units: BTreeMap::from([(
                "Au".into(),
                InputRequirement {
                    measurand: "total-Au/dry".into(),
                    unit: InputUnit::GramsPerDryMetricTonne,
                    lower: ExactQty::from_integer(0),
                    upper: ExactQty::from_integer(12),
                    lower_inclusive: true,
                    upper_inclusive: true,
                },
            )]),
            formula: "0.85 + 0.004 * Au".into(),
            output_scale: OutputScale::Fraction,
        };
        let tw_tag = tw.canonical_tag();
        let tw_claim = make_claim(TEST_WORK_METRIC, tw, tw_tag);
        let corr = RecoveryCorrection {
            version: CardVersion {
                id: "c".into(),
                revision: "v1".into(),
            },
            test_work: tw_claim.claim_id,
            additive_fraction: ExactQty::from_integer(0),
            upper_cap_fraction: None,
            fit_validity: None,
        };
        let corr_tag = corr.canonical_tag();
        let corr_claim = make_claim(CORRECTION_METRIC, corr, corr_tag);
        let route = RouteAssumption {
            version: CardVersion {
                id: "r".into(),
                revision: "v1".into(),
            },
            test_work: tw_claim.claim_id,
            route: "CIL".into(),
        };
        let route_tag = route.canonical_tag();
        let route_claim = make_claim(ROUTE_METRIC, route, route_tag);
        let model = RecoveryModel::compile(&tw_claim, &[], &corr_claim, &route_claim).unwrap();

        let query = RecoveryInputs {
            scope,
            interval: ValidTime {
                start_ns: 10,
                end_ns: 20,
            },
            values: BTreeMap::from([(
                "Au".into(),
                InputValue {
                    measurand: "total-Au/dry".into(),
                    unit: InputUnit::GramsPerDryMetricTonne,
                    value: ExactQty::from_integer(7),
                },
            )]),
        };
        let q_tag = query.canonical_tag();
        let q_claim = make_claim(PLANT_INPUT_METRIC, query, q_tag);

        // Before wiring bounds: card evaluated at 7 g/t renders OutsideValidity.
        let before = evaluate_card_against_coverage(&model, &q_claim, &report, &dom).unwrap();
        assert!(before.is_outside_validity());

        // Wire coverage into two-stratum decision bounds beside the card.
        let testwork = TestworkSet {
            samples: vec![sample(
                "S1",
                "orig-s1",
                OriginRelation::NewObservation,
                iv(88, 92, 100),
                5_000,
            )],
            untested_bound: None,
        };
        let strata = strata_from_coverage(&report, &dom, &testwork).unwrap();
        let _bound_card = strata
            .evaluate_card(
                "gap-bound",
                "Does the gap flip the decision?",
                "CIL",
                "Au",
                "additive",
                q(80, 100),
                Confidentiality::internal(),
                uu(),
            )
            .unwrap();

        // After wiring bounds: the Out-of-Validity card is bit-for-bit unchanged!
        let after = evaluate_card_against_coverage(&model, &q_claim, &report, &dom).unwrap();
        assert_eq!(before, after);
        assert!(matches!(
            after,
            CardCoverageVerdict::OutsideValidity {
                untested_band_id: Some(ref id),
                ..
            } if id == "P70-P100"
        ));
    }

    #[test]
    fn test_missing_band_metal_refuses() {
        let dom = DomainId::parse("no-metal").unwrap();
        let report = CoverageReport::from_domain_bands(
            "cov-missing-metal",
            10_000,
            vec![DomainCoverageSpec {
                domain_id: dom.clone(),
                variable_name: "Au".into(),
                unit: InputUnit::GramsPerDryMetricTonne,
                as_of_ns: 10_000,
                bands: vec![
                    make_band(
                        "BAND-OK",
                        0,
                        50,
                        0,
                        2,
                        Some(eiv(50, 50, 1)),
                        Some(eiv(1, 1, 1)),
                        &["S1"],
                    ),
                    make_band(
                        "BAND-GAP-NO-GRADE",
                        50,
                        100,
                        2,
                        5,
                        Some(eiv(50, 50, 1)),
                        None,
                        &[],
                    ),
                ],
                out_of_smu_range_sample_ids: BTreeSet::new(),
                declared_interactions: vec![],
            }],
        )
        .unwrap();
        let testwork = TestworkSet {
            samples: vec![sample(
                "S1",
                "orig-s1",
                OriginRelation::NewObservation,
                iv(90, 90, 100),
                5_000,
            )],
            untested_bound: None,
        };
        let err = strata_from_coverage(&report, &dom, &testwork).unwrap_err();
        assert_eq!(err.code, RefusalCode::NotObservable202.spec().code);
        assert!(err.what.contains("BAND-GAP-NO-GRADE"));
    }

    #[test]
    fn test_stale_coverage_report_refuses() {
        let dom = DomainId::parse("stale-dom").unwrap();
        let report = CoverageReport::from_domain_bands(
            "cov-stale",
            5_000,
            vec![DomainCoverageSpec {
                domain_id: dom.clone(),
                variable_name: "Au".into(),
                unit: InputUnit::GramsPerDryMetricTonne,
                as_of_ns: 5_000,
                bands: vec![
                    make_band(
                        "B1",
                        0,
                        50,
                        0,
                        2,
                        Some(eiv(50, 50, 1)),
                        Some(eiv(1, 1, 1)),
                        &["S1"],
                    ),
                    make_band(
                        "B2",
                        50,
                        100,
                        2,
                        4,
                        Some(eiv(50, 50, 1)),
                        Some(eiv(2, 2, 1)),
                        &[],
                    ),
                ],
                out_of_smu_range_sample_ids: BTreeSet::new(),
                declared_interactions: vec![],
            }],
        )
        .unwrap();
        // Testwork became available at t = 9_000 > report as_of_ns = 5_000 -> INV-013 refusal!
        let testwork = TestworkSet {
            samples: vec![sample(
                "S1",
                "orig-s1",
                OriginRelation::NewObservation,
                iv(90, 90, 100),
                9_000,
            )],
            untested_bound: None,
        };
        let err = strata_from_coverage(&report, &dom, &testwork).unwrap_err();
        assert_eq!(err.code, RefusalCode::StaleAnchor502.spec().code);
    }

    #[test]
    fn test_declared_blending_interaction_refuses() {
        let dom = DomainId::parse("preg-rob").unwrap();
        let report = CoverageReport::from_domain_bands(
            "cov-interaction",
            10_000,
            vec![DomainCoverageSpec {
                domain_id: dom.clone(),
                variable_name: "Au".into(),
                unit: InputUnit::GramsPerDryMetricTonne,
                as_of_ns: 10_000,
                bands: vec![
                    make_band(
                        "B1",
                        0,
                        50,
                        0,
                        2,
                        Some(eiv(50, 50, 1)),
                        Some(eiv(1, 1, 1)),
                        &["S1"],
                    ),
                    make_band(
                        "B2",
                        50,
                        100,
                        2,
                        4,
                        Some(eiv(50, 50, 1)),
                        Some(eiv(2, 2, 1)),
                        &[],
                    ),
                ],
                out_of_smu_range_sample_ids: BTreeSet::new(),
                declared_interactions: vec!["carbonaceous_preg_robbing_blend".into()],
            }],
        )
        .unwrap();
        let testwork = TestworkSet {
            samples: vec![sample(
                "S1",
                "orig-s1",
                OriginRelation::NewObservation,
                iv(90, 90, 100),
                5_000,
            )],
            untested_bound: None,
        };
        let err = strata_from_coverage(&report, &dom, &testwork).unwrap_err();
        assert_eq!(err.code, RefusalCode::NonAdditiveAverage103.spec().code);
    }

    #[test]
    fn test_two_domain_coverage_e2e_emits_structured_events() {
        let dom_stable = DomainId::parse("oxide-upper").unwrap();
        let dom_unstable = DomainId::parse("sulfide-deep").unwrap();
        let report = CoverageReport::from_domain_bands(
            "cov-two-domains",
            20_000,
            vec![
                DomainCoverageSpec {
                    domain_id: dom_stable.clone(),
                    variable_name: "Au".into(),
                    unit: InputUnit::GramsPerDryMetricTonne,
                    as_of_ns: 20_000,
                    bands: vec![
                        make_band(
                            "OX-T",
                            0,
                            95,
                            0,
                            3,
                            Some(eiv(95, 95, 1)),
                            Some(eiv(2, 2, 1)),
                            &["OX1"],
                        ),
                        make_band(
                            "OX-U",
                            95,
                            100,
                            3,
                            4,
                            Some(eiv(5, 5, 1)),
                            Some(eiv(2, 2, 1)),
                            &[],
                        ),
                    ],
                    out_of_smu_range_sample_ids: BTreeSet::new(),
                    declared_interactions: vec![],
                },
                DomainCoverageSpec {
                    domain_id: dom_unstable.clone(),
                    variable_name: "Au".into(),
                    unit: InputUnit::GramsPerDryMetricTonne,
                    as_of_ns: 20_000,
                    bands: vec![
                        make_band(
                            "SU-T",
                            0,
                            80,
                            0,
                            2,
                            Some(eiv(80, 80, 1)),
                            Some(eiv(1, 1, 1)),
                            &["SU1"],
                        ),
                        make_band(
                            "SU-U",
                            80,
                            100,
                            2,
                            6,
                            Some(eiv(20, 20, 1)),
                            Some(eiv(3, 3, 1)),
                            &[],
                        ),
                    ],
                    out_of_smu_range_sample_ids: BTreeSet::new(),
                    declared_interactions: vec![],
                },
            ],
        )
        .unwrap();

        let mut testwork = BTreeMap::new();
        testwork.insert(
            dom_stable.clone(),
            TestworkSet {
                samples: vec![sample(
                    "OX1",
                    "orig-ox1",
                    OriginRelation::NewObservation,
                    iv(92, 95, 100),
                    10_000,
                )],
                untested_bound: None,
            },
        );
        testwork.insert(
            dom_unstable.clone(),
            TestworkSet {
                samples: vec![sample(
                    "SU1",
                    "orig-su1",
                    OriginRelation::NewObservation,
                    iv(90, 90, 100),
                    10_000,
                )],
                untested_bound: Some(UntestedRecoveryBound {
                    recovery: iv(40, 90, 100),
                    evidence_class: EvidenceClass::Elicited,
                    basis: "elicited sulfide recovery bounds".into(),
                    anchor: anchor("su-ru"),
                }),
            },
        );

        let specs = vec![
            DomainDecisionSpec {
                domain_id: dom_stable,
                model_key: "oxide-upper-card".into(),
                question: "Proceed with oxide-upper feed?".into(),
                route: "CIL".into(),
                metal: "Au".into(),
                additivity_basis: "additive oxide parcels".into(),
                threshold: q(85, 100),
                confidentiality: Confidentiality::internal(),
                uu_term: uu(),
            },
            DomainDecisionSpec {
                domain_id: dom_unstable,
                model_key: "sulfide-deep-card".into(),
                question: "Proceed with sulfide-deep feed?".into(),
                route: "CIL".into(),
                metal: "Au".into(),
                additivity_basis: "additive sulfide parcels".into(),
                threshold: q(85, 100),
                confidentiality: Confidentiality::internal(),
                uu_term: uu(),
            },
        ];

        let batch = evaluate_coverage_batch(&report, &testwork, &specs);
        let events = batch.to_ndjson_events();
        assert_eq!(events.len(), 3);
        // Domain 1: w_U = 1/20, R_T = [92/100, 95/100], R_U = [0, 1] ->
        // R_min = 19/20 * 92/100 = 874/1000 >= 850/1000 -> stable_proceed!
        assert!(events[0].contains(r#""event":"geomet_bound""#));
        assert!(events[0].contains(r#""domain":"oxide-upper""#));
        assert!(events[0].contains(r#""bands_tested":["OX-T"]"#));
        assert!(events[0].contains(r#""verdict":"stable_proceed""#));
        assert!(events[0].contains(r#""decisive_bound":"#));
        // Domain 2: exact tonne-trap -> w_U = 3/7, bounds = [24/35, 9/10], unstable!
        assert!(events[1].contains(r#""event":"geomet_bound""#));
        assert!(events[1].contains(r#""domain":"sulfide-deep""#));
        assert!(events[1].contains(r#""w":{"lower":"3/7","upper":"3/7","point_degenerate":true}"#));
        assert!(events[1].contains(r#""bounds":{"lower":"24/35","upper":"9/10"}"#));
        assert!(events[1].contains(r#""verdict":"unstable""#));
        // Summary line matches exact schema.
        assert_eq!(
            events[2],
            r#"{"event":"geomet_bound_summary","domains":2,"stable":1,"unstable":1,"refused":0}"#
        );
    }
}
