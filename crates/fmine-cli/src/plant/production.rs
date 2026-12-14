//! DESIGN: bounded source IO for a complete coupled plant calculation (BD-176/181).
//! All model admission and numerical work stay with the existing plant owners.

use std::path::Path;

use fmine_acctpack::stockpile::Shift;
use fmine_core::anchor::SourceAnchor;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_plant::{
    cards, grinding,
    production::{ProductionReceipt, worksheet},
};

use crate::{Envelope, json_string as quoted, worksheet_input};

pub(crate) struct LoadedProduction {
    pub(crate) shift: Option<Shift>,
    result: worksheet::WorksheetResult,
    grinding_text: String,
    grinding_source: SourceAnchor,
    recovery_text: String,
    recovery_source: SourceAnchor,
}

impl LoadedProduction {
    pub(crate) fn receipt(&self) -> &ProductionReceipt {
        self.result.receipt()
    }

    /// Exact source snapshots plus the admitted joined receipt. Parent digests and
    /// Claims in the result bind the computations without repeating every source row.
    pub(crate) fn to_json(&self) -> String {
        let source = |text: &str, anchor: &SourceAnchor| {
            format!(
                "{{\"source\":{},\"locator\":{},\"submitted_worksheet\":{}}}",
                worksheet_input::source_json(anchor, text.len()),
                quoted(&anchor.locator),
                quoted(text),
            )
        };
        format!(
            "{{\"schema\":\"fmine.plant-production-command.v1\",\"sources\":{{\"grinding\":{},\"recovery\":{}}},\"production\":{}{}}}",
            source(&self.grinding_text, &self.grinding_source),
            source(&self.recovery_text, &self.recovery_source),
            self.result.to_json(),
            self.shift
                .as_ref()
                .map_or_else(String::new, Shift::json_field),
        )
    }

    pub(crate) fn to_markdown(&self) -> String {
        self.result.to_markdown()
            + &self
                .shift
                .as_ref()
                .map_or_else(String::new, Shift::markdown)
    }
}

pub(crate) fn load(
    input: &Path,
    grinding: &Path,
    recovery: &Path,
    root: &Path,
) -> Result<LoadedProduction, Refusal> {
    let (grinding_text, grinding_source) = worksheet_input::read(
        &root.join(grinding),
        "plant grinding worksheet",
        grinding::worksheet::MAX_BYTES,
    )?;
    let (recovery_text, recovery_source) = worksheet_input::read(
        &root.join(recovery),
        "plant recovery worksheet",
        cards::worksheet::MAX_BYTES,
    )?;
    let input = worksheet_input::read(
        &root.join(input),
        "plant production worksheet",
        worksheet::MAX_BYTES,
    )?;
    from_snapshots(
        input,
        (grinding_text, grinding_source),
        (recovery_text, recovery_source),
    )
}

/// DESIGN: admission and explicit offline verification use the same pure owners. Source paths are
/// provenance here; no retained path is opened when recomputing a saved calculation.
pub(crate) fn from_snapshots(
    (text, source): (String, SourceAnchor),
    (grinding_text, grinding_source): (String, SourceAnchor),
    (recovery_text, recovery_source): (String, SourceAnchor),
) -> Result<LoadedProduction, Refusal> {
    let grinding_result = grinding::worksheet::evaluate(&grinding_text, &grinding_source)?;
    let recovery_result = cards::worksheet::evaluate(&recovery_text, &recovery_source)?;
    if let Some(refusal) = recovery_result.refusal() {
        return Err(refusal.clone());
    }
    let ensemble = recovery_result.ensemble_receipt().ok_or_else(|| {
        Refusal::new(
            RefusalCode::NoClaimInDomain201,
            "plant production requires a complete declared recovery scenario population",
        )
    })?;
    let mut shift = None;
    let result = worksheet::evaluate_with_stockpile(
        &text,
        &source,
        grinding_result.receipt(),
        ensemble,
        |rows, inputs, supply| {
            shift = Some(Shift::for_supply(rows, inputs, supply)?);
            Ok(())
        },
    )?;
    Ok(LoadedProduction {
        shift,
        result,
        grinding_text,
        grinding_source,
        recovery_text,
        recovery_source,
    })
}

pub(super) fn execute(input: &Path, grinding: &Path, recovery: &Path, root: &Path) -> Envelope {
    let mut envelope = match load(input, grinding, recovery, root) {
        Ok(result) => {
            let mut envelope = Envelope::ok("plant production", result.to_json(), vec![]);
            envelope.rendered_markdown = Some(result.to_markdown());
            envelope
        }
        Err(refusal) => Envelope::refused("plant production", refusal, super::actions()),
    };
    envelope.no_claim = Some(worksheet::NO_CLAIM);
    envelope
}
