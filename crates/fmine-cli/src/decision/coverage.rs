//! DESIGN (BD-351.S2): compose dated testwork and the declared SMU population through
//! the existing exact recovery-bound engine. The policy supplies no weight overrides.
//! Determinism: Exact

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use fmine_claim::UuTerm;
use fmine_claim::origin::{OriginId, OriginRelation, RelationStatus};
use fmine_core::anchor::SourceAnchor;
use fmine_decide::bounds::coverage::BandTestPlan;
use fmine_decide::bounds::{self, Interval, TestworkSample, TestworkSet, UntestedRecoveryBound};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_plant::cards::coverage::DomainId;
use fmine_registry::toml_subset::{TomlField, parse_subset};
use fmine_units::ExactQty;

use crate::plant::coverage::{self, fields, integer, quantity, text};
use crate::{Envelope, NextAction, json_string as js, worksheet_input};

pub(crate) const VERB: &str = "decide coverage-bounds";
pub(crate) const USAGE: &str =
    "decide coverage-bounds --coverage <smu-worksheet.toml> --input <policy.toml>";
const SCHEMA: &str = "fmine.coverage-bounds.v1";
const NO_CLAIM: &str = "Conditional exact recovery bounds for one declared domain, element and route. The policy assumes that the hull of the declared tested intervals applies to the covered bands and that recovery is additive on contained metal. Coverage gives neither recovery measurements of those bands nor evidence of representative sampling, calibrated probabilities, disclosure eligibility or operating authority.";
pub(crate) const ROBOT_DOCS_JSON: &str = concat!(
    r#"{"command":"decide coverage-bounds --coverage <smu-worksheet.toml> --input <policy.toml>","schema":"fmine.coverage-bounds.v1","coverage":"Same finite SMU worksheet admitted by plant coverage. The policy must name its population ID, revision, domain, route and element.","#,
    r#""header":["schema","model_key","question","coverage_id","coverage_revision","domain","route","metal","transfer_basis","additivity_basis","untested_bound_basis","untested_lower","untested_upper","threshold"],"testwork":["origin_id","lower","upper","available_ns"],"correction":["origin_id","lower","upper","available_ns","supersedes","vintage_rank","reviewer_role"],"uu":["id","description","trigger","downside_usd_m"],"#,
    r#""rule":"Recovery fractions and the threshold are quoted exact decimals or n/d. Dates are signed integer UTC Unix nanoseconds. Each used origin must have a declared interval available by the coverage cut. Copies share one origin and cannot tighten its hull. Out-of-range origins supply no tested recovery.","#,
    r#""correction_rule":"Each [[correction]] has a unique new ID and supersedes a covered [[testwork]] origin or a correction of that origin. Rows may appear in any order. Positive ranks must increase along a chain, with availability at or after each target and no later than the cut. Take the hull of all highest-ranked corrections per original. A declared reviewer role grants no authority.","#,
    r#""band_tests":"Optional [[band_tests]] with quoted basis for applying the untested range to every uncovered band and transferring a test interval to its entire band. Conditions use contained metal and keep the remaining bands uncertain. minimum_to_meet and minimum_to_miss give the fewest bands and a required bound on their combined recovery. No tests are executed.","#,
    r#""output":"Contains both source worksheets and digests, covered and uncovered bands, and the existing exact recovery card with stable/unstable verdict and decisive test condition. Weights come from contained metal with no manual override.","example":"tests/decisions/geomet_coverage_bounds.toml"}"#,
);

pub(crate) fn parse(words: &[String]) -> Result<(PathBuf, PathBuf), String> {
    let [verb, mode, first_flag, first_path, second_flag, second_path] = words else {
        return Err(USAGE.into());
    };
    if verb != "decide"
        || mode != "coverage-bounds"
        || [first_path, second_path]
            .iter()
            .any(|path| path.trim().is_empty() || path.starts_with("--"))
    {
        return Err(USAGE.into());
    }
    match (first_flag.as_str(), second_flag.as_str()) {
        ("--coverage", "--input") => Ok((first_path.into(), second_path.into())),
        ("--input", "--coverage") => Ok((second_path.into(), first_path.into())),
        _ => Err(USAGE.into()),
    }
}

fn bad(code: RefusalCode, reason: impl Into<String>) -> Refusal {
    Refusal::new(code, format!("coverage decision policy: {}", reason.into()))
}

fn actions() -> Vec<NextAction> {
    vec![NextAction::new(
        "fmine robot-docs",
        "inspect coverage policy fields, testwork dates and required scope",
    )]
}

fn fraction(fields: &[TomlField], key: &str) -> Result<ExactQty, Refusal> {
    let Some((n, d)) = text(fields, key)?.split_once('/') else {
        return quantity(fields, key);
    };
    n.parse::<i128>()
        .ok()
        .zip(
            d.parse::<i128>()
                .ok()
                .filter(|&denominator| denominator > 0),
        )
        .and_then(|(n, d)| ExactQty::new(n, d).ok())
        .ok_or_else(|| {
            bad(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                format!("{key} requires an exact fraction with positive denominator"),
            )
        })
}

fn load_card(
    coverage: &coverage::Worksheet,
    policy: &str,
    source: &SourceAnchor,
) -> Result<(bounds::TwoStrata, bounds::BoundCard, Option<BandTestPlan>), Refusal> {
    let doc = parse_subset(policy)
        .map_err(|error| bad(RefusalCode::InputMissingOrUnreadable506, error.to_string()))?;
    let header = &doc.top;
    fields(
        header,
        &[
            "schema",
            "model_key",
            "question",
            "coverage_id",
            "coverage_revision",
            "domain",
            "route",
            "metal",
            "transfer_basis",
            "additivity_basis",
            "untested_bound_basis",
            "untested_lower",
            "untested_upper",
            "threshold",
        ],
        1,
    )?;
    if text(header, "schema")? != SCHEMA {
        return Err(bad(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "unsupported schema",
        ));
    }
    let domain_id = DomainId::parse(text(header, "domain")?)?;
    let report = &coverage.claim.value;
    if text(header, "coverage_id")? != coverage.population
        || text(header, "coverage_revision")? != coverage.revision
        || text(header, "route")? != coverage.route
        || text(header, "metal")? != coverage.element
    {
        return Err(bad(
            RefusalCode::BasisMismatch105,
            "population revision, route and metal must match the coverage worksheet",
        ));
    }
    let domain = report.domain(&domain_id).ok_or_else(|| {
        bad(
            RefusalCode::BasisMismatch105,
            format!("domain {domain_id} is absent from the coverage worksheet"),
        )
    })?;
    let covered: BTreeSet<_> = domain
        .bands
        .iter()
        .flat_map(|band| band.tested_sample_ids.iter().map(String::as_str))
        .collect();
    let physical =
        |id: &str| covered.contains(id) || domain.out_of_smu_range_sample_ids.contains(id);
    let mut corrections = BTreeSet::new();
    let mut samples = Vec::new();
    let mut unknown = None;
    let mut band_basis = None;
    for row in &doc.rows {
        let f = &row.fields;
        match row.table.as_str() {
            "band_tests" => {
                fields(f, &["basis"], row.line)?;
                if band_basis.replace(text(f, "basis")?).is_some() {
                    return Err(bad(
                        RefusalCode::BasisMismatch105,
                        "duplicate band_tests policy",
                    ));
                }
            }
            "testwork" | "correction" => {
                let origin = text(f, "origin_id")?;
                let available_at_ns = integer(f, "available_ns")?;
                let (relation, relation_status) = if row.table == "correction" {
                    let reviewer_role = text(f, "reviewer_role").map_err(|_| {
                        bad(
                            RefusalCode::MissingHumanToken304,
                            "correction requires a reviewer role",
                        )
                    })?;
                    fields(
                        f,
                        &[
                            "origin_id",
                            "lower",
                            "upper",
                            "available_ns",
                            "supersedes",
                            "vintage_rank",
                            "reviewer_role",
                        ],
                        row.line,
                    )?;
                    let target = text(f, "supersedes")?;
                    if physical(origin) || !corrections.insert(origin) {
                        return Err(bad(
                            RefusalCode::BasisMismatch105,
                            format!("correction {origin} needs a distinct nonphysical ID"),
                        ));
                    }
                    let vintage_rank = u64::try_from(integer(f, "vintage_rank")?)
                        .ok()
                        .filter(|rank| *rank > 0)
                        .ok_or_else(|| {
                            bad(
                                RefusalCode::UndeclaredUnitBasisOrTz107,
                                "vintage_rank must be positive",
                            )
                        })?;
                    (
                        OriginRelation::SupersedingPublication {
                            supersedes: OriginId::parse(target)?,
                            vintage_rank,
                        },
                        RelationStatus::Reviewed {
                            reviewer_role: reviewer_role.into(),
                        },
                    )
                } else {
                    fields(
                        f,
                        &["origin_id", "lower", "upper", "available_ns"],
                        row.line,
                    )?;
                    if !physical(origin) {
                        return Err(bad(
                            RefusalCode::BasisMismatch105,
                            format!(
                                "testwork origin {origin} is absent from the selected coverage"
                            ),
                        ));
                    }
                    (
                        OriginRelation::UnknownDependence,
                        RelationStatus::ProposedAssertion,
                    )
                };
                samples.push(TestworkSample {
                    sample_id: origin.into(),
                    origin_id: OriginId::parse(origin)?,
                    relation,
                    relation_status,
                    recovery: Interval {
                        lower: fraction(f, "lower")?,
                        upper: fraction(f, "upper")?,
                    },
                    evidence_class: EvidenceClass::Assumed,
                    available_at_ns,
                    anchor: SourceAnchor::new(
                        &source.artifact_path,
                        source.artifact_sha256,
                        format!("testwork origin {origin}, line {}", row.line),
                    ),
                });
            }
            "uu" if unknown.is_none() => {
                fields(
                    f,
                    &["id", "description", "trigger", "downside_usd_m"],
                    row.line,
                )?;
                let exposure = quantity(f, "downside_usd_m")?.to_f64();
                if !exposure.is_finite() || exposure <= 0.0 {
                    return Err(bad(
                        RefusalCode::UnbudgetedUnknowns204,
                        "declare a positive finite downside_usd_m",
                    ));
                }
                unknown = Some(UuTerm {
                    scenario_id: text(f, "id")?.into(),
                    description: text(f, "description")?.into(),
                    trigger_indicator: text(f, "trigger")?.into(),
                    downside_exposure_usd_m: exposure,
                });
            }
            "uu" => {
                return Err(bad(
                    RefusalCode::UnbudgetedUnknowns204,
                    "exactly one UU term is required",
                ));
            }
            table => {
                return Err(bad(
                    RefusalCode::UndeclaredUnitBasisOrTz107,
                    format!("unsupported table {table} at line {}", row.line),
                ));
            }
        }
    }
    let unknown =
        unknown.ok_or_else(|| bad(RefusalCode::UnbudgetedUnknowns204, "missing UU term"))?;
    // DESIGN (bd-8s5j). Only covered readings and corrections belong to the
    // selected graph. Physical rows have no outgoing links and every correction
    // has a unique ID and one target. A detached chain must not silently disappear.
    let expected_rows = corrections.len()
        + samples
            .iter()
            .filter(|s| covered.contains(s.sample_id.as_str()))
            .count();
    let mut strata = bounds::strata_from_coverage(
        report,
        &domain_id,
        &TestworkSet {
            samples,
            untested_bound: Some(UntestedRecoveryBound {
                recovery: Interval {
                    lower: fraction(header, "untested_lower")?,
                    upper: fraction(header, "untested_upper")?,
                },
                evidence_class: EvidenceClass::Assumed,
                basis: text(header, "untested_bound_basis")?.into(),
                anchor: source.clone(),
            }),
        },
    )?;
    if strata.raw_sample_count != expected_rows {
        return Err(bad(
            RefusalCode::BasisMismatch105,
            "every correction chain must end at a covered testwork origin",
        ));
    }
    strata.anchors.push(coverage.source.clone());
    let additivity = format!(
        "{}. Tested-band recovery transfer assumption: {}",
        text(header, "additivity_basis")?,
        text(header, "transfer_basis")?,
    );
    let spec = bounds::DomainDecisionSpec {
        domain_id,
        model_key: text(header, "model_key")?.into(),
        question: text(header, "question")?.into(),
        route: coverage.route.clone(),
        metal: coverage.element.clone(),
        additivity_basis: additivity,
        threshold: fraction(header, "threshold")?,
        confidentiality: coverage.claim.confidentiality().clone(),
        uu_term: unknown,
    };
    let (card, tests) = strata.evaluate_policy(&spec, band_basis)?;
    Ok((strata, card, tests))
}

fn run(coverage: &Path, input: &Path, root: &Path) -> Result<Envelope, Refusal> {
    let coverage = coverage::load(coverage, root)?;
    let (policy, source) = worksheet_input::read_model(
        &root.join(input),
        "coverage decision policy",
        "complete declared coverage decision policy",
    )?;
    let (strata, card, tests) = load_card(&coverage, &policy, &source)?;
    let extra = tests.as_ref().map_or_else(String::new, |plan| {
        format!(",\"band_tests\":{}", plan.to_json())
    });
    let bands = |ids: &[String]| ids.iter().map(|id| js(id)).collect::<Vec<_>>().join(",");
    let payload = format!(
        "{{\"schema\":\"fmine.coverage-bounds-result.v1\",\"coverage\":{},\"policy_source\":{},\"submitted_policy\":{},\"tested_bands\":[{}],\"untested_bands\":[{}],\"canonical_test_origins\":{},\"card\":{}{extra}}}",
        coverage.to_json(),
        worksheet_input::source_json(&source, policy.len()),
        js(&policy),
        bands(&strata.bands_tested),
        bands(&strata.bands_untested),
        strata.canonical_origin_count,
        card.to_json(),
    );
    let mut envelope = Envelope::ok(VERB, payload, actions());
    envelope.no_claim = Some(NO_CLAIM);
    let mut brief = card.to_markdown();
    if let Some(plan) = tests {
        brief.push_str(&plan.to_markdown());
        brief.push('\n');
        brief.push_str(&coverage.to_markdown());
        brief.push('\n');
    } else {
        brief.push_str(&format!(
            "\n\nCoverage worksheet SHA-256 `{}`. ",
            fmine_core::Digest32(coverage.source.artifact_sha256)
        ));
    }
    brief.push_str(&format!(
        "Decision policy SHA-256 `{}`.\n",
        fmine_core::Digest32(source.artifact_sha256)
    ));
    envelope.rendered_markdown = Some(brief);
    Ok(envelope)
}

pub(crate) fn execute(coverage: &Path, input: &Path, root: &Path) -> Envelope {
    run(coverage, input, root).unwrap_or_else(|error| Envelope::refused(VERB, error, actions()))
}
