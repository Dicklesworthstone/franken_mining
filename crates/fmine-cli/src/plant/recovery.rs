//! DESIGN: bounded source IO and CLI envelopes for declared recovery cards (BD-176/287).
//! Admission, Claim construction and conditional evaluation belong to the plant owner.
//! Determinism: DeterministicPerIsa

use std::path::Path;

use fmine_evidence::Refusal;
use fmine_plant::cards::worksheet;

use crate::{Envelope, NextAction, worksheet_input};

pub(super) const ROBOT_DOCS_JSON: &str = worksheet::ROBOT_DOCS_JSON;

fn actions() -> Vec<NextAction> {
    vec![NextAction::new(
        "fmine robot-docs",
        "inspect declared recovery-card units, validity bounds and versioned layers",
    )]
}

pub(super) fn execute(input: &Path, coverage: Option<&Path>, root: &Path) -> Envelope {
    if let Some(coverage) = coverage {
        return execute_with_coverage(input, coverage, root);
    }
    let run = || -> Result<Envelope, Refusal> {
        let (text, source) = worksheet_input::read(
            &root.join(input),
            "plant recovery worksheet",
            worksheet::MAX_BYTES,
        )?;
        let result = worksheet::evaluate(&text, &source)?;
        let mut envelope = match result.refusal() {
            Some(refusal) => Envelope::refused("plant recovery", refusal.clone(), actions()),
            None => Envelope::ok("plant recovery", String::new(), vec![]),
        };
        envelope.payload_json = result.to_json();
        envelope.no_claim = Some(result.no_claim());
        Ok(envelope)
    };
    let mut envelope =
        run().unwrap_or_else(|refusal| Envelope::refused("plant recovery", refusal, actions()));
    envelope.no_claim.get_or_insert(worksheet::NO_CLAIM);
    envelope.warnings.push("Formula, applicability bounds, versioned layers, route and processing-support inputs are Assumed, Internal and uncalibrated; source-byte binding does not establish plant applicability or measurement accuracy.".into());
    envelope
}

fn execute_with_coverage(input: &Path, coverage: &Path, root: &Path) -> Envelope {
    use fmine_plant::cards::coverage::worksheet as coverage_worksheet;
    let run = || -> Result<Envelope, Refusal> {
        let (text, source) = worksheet_input::read(
            &root.join(input),
            "plant recovery worksheet",
            worksheet::MAX_BYTES,
        )?;
        let (coverage_text, coverage_source) = worksheet_input::read(
            &root.join(coverage),
            "geomet coverage worksheet",
            coverage_worksheet::MAX_BYTES,
        )?;
        let (coverage_json, evaluation, refusal) =
            match coverage_worksheet::evaluate(&coverage_text, &coverage_source) {
                Ok(coverage) => {
                    match worksheet::evaluate_with_coverage(&text, &source, coverage.receipt()) {
                        Ok(result) => (
                            coverage.to_json(),
                            result.to_json(),
                            result.refusal().cloned(),
                        ),
                        Err(refusal) => (coverage.to_json(), "null".into(), Some(refusal)),
                    }
                }
                Err(refusal) => (
                    coverage_worksheet::refusal_json(&coverage_text, &coverage_source, &refusal),
                    "null".into(),
                    Some(refusal),
                ),
            };
        let refusal_json = refusal.as_ref().map_or_else(
            || "null".into(),
            |r| {
                format!(
                    "{{\"code\":{},\"what\":{}}}",
                    crate::json_string(r.code),
                    crate::json_string(&r.what),
                )
            },
        );
        let payload = format!(
            "{{\"schema\":\"fmine.plant-recovery-coverage.v1\",\"coverage\":{coverage_json},\"recovery\":{{\"source\":{},\"submitted_worksheet\":{},\"evaluation\":{evaluation}}},\"refusal\":{refusal_json}}}",
            worksheet_input::source_json(&source, text.len()),
            crate::json_string(&text),
        );
        let mut envelope = match refusal {
            Some(refusal) => Envelope::refused("plant recovery", refusal, actions()),
            None => Envelope::ok("plant recovery", String::new(), vec![]),
        };
        envelope.payload_json = payload;
        Ok(envelope)
    };
    let mut envelope =
        run().unwrap_or_else(|refusal| Envelope::refused("plant recovery", refusal, actions()));
    envelope.no_claim = Some(coverage_worksheet::NO_CLAIM);
    envelope.warnings.push("The coverage gate checks one declared primary variable against the original test-work version and physical context; coverage does not establish recovery calibration or sample-to-blend transfer.".into());
    envelope
}
