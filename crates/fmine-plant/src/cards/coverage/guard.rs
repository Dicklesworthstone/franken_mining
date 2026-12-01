//! DESIGN: a separately receipted coverage guard beside unchanged nominal recovery evaluation.
//! Determinism: DeterministicPerIsa

use super::*;
use crate::cards::{RecoveryEvaluation, RecoveryInputs, RecoveryModel, RecoveryReceipt};

pub const OUTPUT_METRIC: &str = "plant.recovery.coverage_evaluation/1";

#[derive(Debug, Clone, PartialEq)]
pub struct CoverageRecoveryReceipt {
    coverage: CoverageReceipt,
    nominal: RecoveryReceipt,
    claim: Claim<RecoveryEvaluation>,
    band_index: usize,
    digest: String,
}

impl CoverageRecoveryReceipt {
    pub fn coverage(&self) -> &CoverageReceipt {
        &self.coverage
    }
    pub fn nominal(&self) -> &RecoveryReceipt {
        &self.nominal
    }
    pub fn claim(&self) -> &Claim<RecoveryEvaluation> {
        &self.claim
    }
    pub fn band_index(&self) -> usize {
        self.band_index
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
}

impl RecoveryModel {
    /// This guard admits one selected primary variable only. It does not establish joint validity,
    /// representativeness or a sample-to-processing transfer, and never upgrades input evidence.
    pub fn evaluate_with_coverage(
        &self,
        inputs: &Claim<RecoveryInputs>,
        coverage: &CoverageReceipt,
    ) -> Result<CoverageRecoveryReceipt> {
        let source = &coverage.inputs().value;
        let card = &self.test_work().value;
        if card.input_units.len() != 1 || inputs.value.values.len() != 1 {
            return Err(bad(
                RefusalCode::OutsideAoa203,
                "one-coordinate coverage cannot admit a multivariable card or input",
            ));
        }
        if source.scope != card.scope || source.scope != inputs.value.scope {
            return Err(bad(
                RefusalCode::SupportMismatch102,
                "coverage circuit, domain, dry basis or element differs",
            ));
        }
        if source.test_work != card.version {
            return Err(bad(
                RefusalCode::StaleAnchor502,
                "coverage targets a different test-work card version",
            ));
        }
        if source.route != self.route().value.route {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "coverage and recovery card require the same route",
            ));
        }
        let requirement = card.input_units.get(&source.coordinate).ok_or_else(|| {
            bad(
                RefusalCode::OutsideAoa203,
                "coverage names a different card coordinate",
            )
        })?;
        let query = inputs.value.values.get(&source.coordinate).ok_or_else(|| {
            bad(
                RefusalCode::OutsideAoa203,
                "coverage coordinate is missing from the query",
            )
        })?;
        if requirement.unit != source.unit
            || query.unit != source.unit
            || requirement.measurand != source.measurand
            || query.measurand != source.measurand
        {
            return Err(bad(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                "coverage, card and query must have identical units and measurands",
            ));
        }
        let time = inputs.value.interval;
        if source.as_of_ns >= time.start_ns
            || time.start_ns < source.valid_time.start_ns
            || time.end_ns > source.valid_time.end_ns
        {
            return Err(bad(
                RefusalCode::OutsideAoa203,
                "coverage must be available strictly before processing and valid throughout its interval",
            ));
        }
        let index = band_index(&coverage.report().bands, query.value)?;
        if !coverage.report().bands[index].covered {
            return Err(bad(
                RefusalCode::OutsideAoa203,
                format!("primary coordinate is in untested coverage band {index}"),
            ));
        }
        let nominal = self.evaluate(inputs)?;
        let mut metadata = Metadata::new();
        metadata.include(coverage.claim())?;
        metadata.include(nominal.claim())?;
        metadata.evidence = metadata.evidence.meet(EvidenceClass::ModelledUncalibrated);
        let mut enc = Encoder::new_frame(*b"GCVE", 1);
        enc.put_str(coverage.digest());
        enc.put_str(nominal.digest());
        enc.put_u64(index as u64);
        inventory::put_source_envelope(&mut enc, coverage.claim(), 0);
        inventory::put_source_envelope(&mut enc, nominal.claim(), 1);
        let digest = blake3_hash(&enc.finish()).to_hex();
        let claim = metadata.into_claim(OUTPUT_METRIC, nominal.claim().value.clone(), &digest);
        Ok(CoverageRecoveryReceipt {
            coverage: coverage.clone(),
            nominal,
            claim,
            band_index: index,
            digest,
        })
    }
}
