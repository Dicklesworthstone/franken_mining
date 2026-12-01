//! Compose finite-SMU testwork coverage with the exact two-stratum decision owner.
//! Physical contained-metal weights are derived from the retained population.
//! Determinism: Exact

mod model;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::hash::sha256;
use fmine_decide::bounds::{self, BoundCard, Interval, RecoveryBoundModel, WeightBasis};
use fmine_evidence::{
    EpistemicStatus, EvidenceClass, KnowledgeState, KuKind, Refusal, RefusalCode,
};
use fmine_plant::cards::coverage::{CoverageReceipt, worksheet};
use fmine_units::ExactQty;

use crate::{Envelope, NextAction, json_string, worksheet_input};

pub(crate) const USAGE: &str =
    "decide coverage-bounds --coverage <coverage.toml> --input <policy.toml>";
pub(crate) const ROBOT_DOCS_JSON: &str = concat!(
    "{\"schema\":\"fmine.coverage-bounds.v1\",",
    "\"command\":\"decide coverage-bounds --coverage <coverage.toml> --input <policy.toml>\",",
    "\"coverage\":\"The plant coverage worksheet supplies a complete finite fixed-support SMU population, one primary coordinate, distinct physical test origins, and exact recovery intervals. Equal-count SMU percentiles determine band membership; sum of each SMU's dry tonnes times elemental grade determines the decision weights.\",",
    "\"policy_fields\":[\"schema\",\"model_key\",\"question\",\"coverage_id\",\"coverage_revision\",\"route\",\"metal\",\"transfer_basis\",\"additivity_basis\",\"untested_bound_basis\",\"untested_lower\",\"untested_upper\",\"threshold\"],",
    "\"binding\":\"coverage_id/revision name the exact population version; route and metal must match coverage. Both source files, original numeric tokens, and the coverage Claim remain in the result provenance.\",",
    "\"tested_recovery\":\"The hull of admitted distinct-origin test intervals. transfer_basis explicitly assumes this range applies throughout the covered bands; coverage alone does not establish that transfer. Duplicating a test never narrows the hull.\",",
    "\"untested_recovery\":\"Explicit closed fractions; declare 0 and 1 for the physical range when no narrower bound is justified.\",",
    "\"decision\":\"Proceed if aggregate recovery >= threshold; stop is strictly below. Reports exact bounds, all endpoint witnesses, stable/unstable classification and attainable decisive test conditions. Point population quantities produce a degenerate contained-metal weight interval.\",",
    "\"tables\":{\"uu\":[\"id\",\"description\",\"trigger\",\"downside_usd_m\"],\"interaction\":[\"kind\"]},",
    "\"refusals\":\"Zero total contained metal, mismatched population version/route/metal, missing UU, or any declared blending interaction. Coverage-aware recovery cards retain OutsideValidity for uncovered bands.\",",
    "\"evidence\":\"Assumed, Internal, uncalibrated decision support. No spatial-model validation, joint multivariable coverage, measured aggregate recovery, disclosure or operating authority.\",",
    "\"example\":\"tests/decisions/geomet_coverage_bounds.toml\"}"
);

pub(crate) fn parse(words: &[String]) -> Result<(PathBuf, PathBuf), String> {
    if words.len() != 6 || words[0] != "decide" || words[1] != "coverage-bounds" {
        return Err(USAGE.into());
    }
    let mut paths = BTreeMap::new();
    for pair in words[2..].as_chunks::<2>().0 {
        if !matches!(pair[0].as_str(), "--input" | "--coverage")
            || pair[1].trim().is_empty()
            || pair[1].starts_with("--")
            || paths
                .insert(pair[0].as_str(), PathBuf::from(&pair[1]))
                .is_some()
        {
            return Err(USAGE.into());
        }
    }
    Ok((
        paths.remove("--input").ok_or(USAGE)?,
        paths.remove("--coverage").ok_or(USAGE)?,
    ))
}

fn exact<T>(result: Result<T, fmine_units::UnitsError>) -> Result<T, Refusal> {
    result.map_err(|_| {
        Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "coverage decision contained-metal arithmetic is unrepresentable",
        )
    })
}

fn derive(coverage: &CoverageReceipt, policy: &model::Policy) -> Result<BoundCard, Refusal> {
    let source = coverage.inputs();
    let input = &source.value;
    if policy.coverage_id != input.population.id
        || policy.coverage_revision != input.population.revision
        || policy.route != input.route
        || policy.metal != input.scope.element
    {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            "decision policy must name the coverage population version, processing route and element",
        ));
    }
    let report = coverage.report();
    if report.total_contained_grams.signum() <= 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "the complete SMU population has no contained metal; a recovery weight is undefined",
        ));
    }
    let weight = exact(
        report
            .uncovered_contained_grams
            .checked_div(report.total_contained_grams),
    )?;
    let tested_recovery = match report.tested_recovery {
        Some(value) => Interval {
            lower: value.lower,
            upper: value.upper,
        },
        None if report.covered_contained_grams.signum() == 0 => Interval {
            lower: ExactQty::from_integer(0),
            upper: ExactQty::from_integer(1),
        },
        None => {
            return Err(Refusal::new(
                RefusalCode::NoClaimInDomain201,
                "covered contained metal has no admitted testwork recovery interval",
            ));
        }
    };
    let inactive_tested = if report.tested_recovery.is_none() {
        "; No admitted testwork interval: the tested stratum has zero contained-metal weight and its [0,1] recovery interval is an inactive physical placeholder"
    } else {
        ""
    };
    let value = RecoveryBoundModel {
        model_key: policy.model_key.clone(),
        question: policy.question.clone(),
        route: policy.route.clone(),
        metal: policy.metal.clone(),
        additivity_basis: format!(
            "{}; Covered-band recovery transfer assumption: {}{inactive_tested}",
            policy.additivity_basis, policy.transfer_basis,
        ),
        untested_bound_basis: policy.untested_bound_basis.clone(),
        weights: WeightBasis::ContainedMetal {
            untested_fraction: Interval {
                lower: weight,
                upper: weight,
            },
        },
        tested_recovery,
        untested_recovery: policy.untested_recovery,
        threshold: policy.threshold,
        partial_holdbacks: BTreeSet::new(),
        interactions: policy.interactions.clone(),
    };
    let parent = coverage.claim();
    let mut unknowns = BTreeMap::new();
    for term in parent
        .uu_terms
        .iter()
        .chain(std::iter::once(&policy.unknown))
    {
        if let Some(previous) = unknowns.insert(term.scenario_id.clone(), term.clone())
            && previous != *term
        {
            return Err(Refusal::new(
                RefusalCode::UnbudgetedUnknowns204,
                "coverage and policy contain conflicting UU declarations",
            ));
        }
    }
    let mut anchors: BTreeSet<_> = parent.anchors.iter().cloned().collect();
    anchors.extend(policy.anchors.iter().cloned());
    let tag = value.canonical_tag();
    let claim = Claim::new(
        bounds::INPUT_METRIC,
        value,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        parent.evidence.meet(EvidenceClass::Assumed),
        parent
            .epistemic
            .and(EpistemicStatus::KnownUnknown(KuKind::Parametric)),
        parent.state.and(KnowledgeState::Estimated),
        parent.confidentiality().join(&Confidentiality::internal()),
        unknowns.into_values().collect(),
        vec![parent.claim_id],
        anchors.into_iter().collect(),
    );
    bounds::evaluate(&claim)
}

pub(crate) fn execute(policy_path: &Path, coverage_path: &Path, root: &Path) -> Envelope {
    let verb = "decide coverage-bounds";
    let run = || -> Result<Envelope, Refusal> {
        let (coverage_text, coverage_source) = worksheet_input::read(
            &root.join(coverage_path),
            "geomet coverage worksheet",
            worksheet::MAX_BYTES,
        )?;
        let coverage = worksheet::evaluate(&coverage_text, &coverage_source)?;
        let (policy_text, policy_source) = worksheet_input::read_model(
            &root.join(policy_path),
            "coverage decision policy",
            "declared coverage decision policy",
        )?;
        let policy = model::parse(&policy_text, &policy_source)?;
        let card = derive(coverage.receipt(), &policy)?;
        let card_json = card.to_json();
        let card_sha256 = sha256(card_json.as_bytes());
        let report = coverage.receipt().report();
        let tested_stratum_has_metal = report.covered_contained_grams.signum() > 0;
        let tested_recovery_basis = if report.tested_recovery.is_some() {
            "declared_test_interval_hull"
        } else {
            "inactive_physical_range_no_testwork"
        };
        let payload = format!(
            "{{\"mode\":\"coverage_recovery_bounds\",\"coverage_source\":{},\"policy_source\":{},\"submitted_policy\":{},\"transfer_basis\":{},\"weights_are_point_values\":true,\"tested_stratum_has_metal\":{tested_stratum_has_metal},\"tested_recovery_basis\":\"{tested_recovery_basis}\",\"coverage\":{},\"card_sha256\":\"{card_sha256}\",\"card\":{card_json}}}",
            worksheet_input::source_json(&coverage_source, coverage_text.len()),
            worksheet_input::source_json(&policy_source, policy_text.len()),
            json_string(&policy_text),
            json_string(&policy.transfer_basis),
            coverage.to_json(),
        );
        let mut envelope = Envelope::ok(verb, payload, Vec::new());
        envelope.no_claim = Some(bounds::NO_CLAIM);
        envelope.warnings.push("Testwork coverage and recovery transfer are declared assumptions. Exact contained-metal weighting does not validate the geological model, test selection or blending additivity.".into());
        envelope.rendered_markdown = Some(format!(
            "{}\n\n{}\n\nCovered-band recovery transfer assumption: {}.\n\nBoth the population and testwork are retained in the coverage source; the tested/untested weights are derived point values.\n\nDecision card SHA-256 `{card_sha256}`.\n",
            coverage.to_markdown(),
            card.to_markdown(),
            worksheet_input::markdown_cell(&policy.transfer_basis),
        ));
        Ok(envelope)
    };
    let mut envelope = run().unwrap_or_else(|refusal| {
        Envelope::refused(
            verb,
            refusal,
            vec![NextAction::new(
                "fmine robot-docs",
                "inspect the coverage and decision-policy requirements",
            )],
        )
    });
    envelope.no_claim.get_or_insert(bounds::NO_CLAIM);
    envelope
}
