//! DESIGN: finite-population testwork coverage at one fixed SMU support (BD-300/351).
//! Percentiles count equal-support SMUs; physical tonnes and contained grams remain separate.
//! A sample covers one declared percentile band, not an inferred joint or calibrated domain.
//! Determinism: Exact

use super::{CardVersion, InputUnit, RecoveryScope};
use crate::{inventory, reconciliation::Metadata};
use fmine_claim::{AdditivityClass, Claim, SpatialSupport, origin::OriginId};
use fmine_core::{codec::Encoder, hash::blake3_hash};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_time::ValidTime;
use fmine_units::{ExactQty, UnitsError};
use std::collections::{BTreeMap, BTreeSet};

mod guard;
pub use guard::CoverageRecoveryReceipt;
#[cfg(test)]
mod tests;
pub mod worksheet;

type Result<T> = std::result::Result<T, Refusal>;
const ZERO: ExactQty = ExactQty::from_integer(0);
pub const MAX_SMUS: usize = 4096;
pub const MAX_SAMPLES: usize = 1024;
pub const INPUT_METRIC: &str = "plant.geomet.coverage_inputs/1";
pub const OUTPUT_METRIC: &str = "plant.geomet.coverage/1";
pub const BASIS: &str = "equal_count_fixed_support";
pub const NO_CLAIM: &str = "Coverage of one selected primary coordinate in a declared complete, fixed-support SMU point population. Percentiles count SMUs equally; tonnes and contained metal are separate physical totals. Sample origins, completeness, applicability and recovery bounds remain supplied declarations. Band membership establishes neither representative sampling, joint-variable coverage, sample-to-SMU recovery transfer, probability calibration, geological validity nor operating authority.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    pub lower: ExactQty,
    pub upper: ExactQty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Smu {
    pub id: String,
    pub primary: ExactQty,
    pub dry_tonnes: ExactQty,
    pub grade_g_per_t: ExactQty,
}

/// Multiple readings of the same physical origin must agree on all physical values and support.
/// Their publication availability may differ; every supplied reading must be available at the cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestworkSample {
    pub id: String,
    pub origin_id: String,
    pub primary: ExactQty,
    pub recovery: Interval,
    pub available_ns: i64,
    pub support: SpatialSupport,
}

/// All rows describe this one domain, route, coordinate and unit. The outer source Claim is a
/// deterministic, nonadditive period-aggregate declaration; physical supports remain explicit here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageInput {
    pub population: CardVersion,
    pub test_work: CardVersion,
    pub scope: RecoveryScope,
    pub route: String,
    pub coordinate: String,
    pub measurand: String,
    pub unit: InputUnit,
    pub smu_support: SpatialSupport,
    pub population_available_ns: i64,
    pub as_of_ns: i64,
    pub valid_time: ValidTime,
    pub completeness_basis: String,
    pub smus: Vec<Smu>,
    pub samples: Vec<TestworkSample>,
}

impl CoverageInput {
    pub fn canonical_tag(&self) -> String {
        let mut enc = Encoder::new_frame(*b"GCVI", 1);
        enc.put_str(BASIS);
        super::put_version(&mut enc, &self.population);
        super::put_version(&mut enc, &self.test_work);
        super::put_scope(&mut enc, &self.scope);
        for text in [
            &self.route,
            &self.coordinate,
            &self.measurand,
            &self.completeness_basis,
        ] {
            enc.put_str(text);
        }
        enc.put_u8(self.unit.tag());
        put_support(&mut enc, self.smu_support);
        enc.put_i64(self.population_available_ns);
        enc.put_i64(self.as_of_ns);
        super::put_time(&mut enc, self.valid_time);
        let mut smus: Vec<_> = self.smus.iter().collect();
        smus.sort_by(|a, b| a.id.cmp(&b.id));
        enc.put_u64(smus.len() as u64);
        for smu in smus {
            enc.put_str(&smu.id);
            for value in [smu.primary, smu.dry_tonnes, smu.grade_g_per_t] {
                super::put_exact(&mut enc, value);
            }
        }
        let mut samples: Vec<_> = self.samples.iter().collect();
        samples.sort_by(|a, b| a.id.cmp(&b.id));
        enc.put_u64(samples.len() as u64);
        for sample in samples {
            enc.put_str(&sample.id);
            enc.put_str(&sample.origin_id);
            for value in [sample.primary, sample.recovery.lower, sample.recovery.upper] {
                super::put_exact(&mut enc, value);
            }
            enc.put_i64(sample.available_ns);
            put_support(&mut enc, sample.support);
        }
        blake3_hash(&enc.finish()).to_hex()
    }
}

/// Inverse empirical-CDF cuts at 5,10,...,100 percent. Repeated cut values coalesce and retain
/// every target. The first band is [minimum, upper]; later bands are (previous upper, upper].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageBand {
    pub index: usize,
    pub target_percentiles: Vec<u8>,
    pub lower: ExactQty,
    pub upper: ExactQty,
    pub lower_inclusive: bool,
    pub smu_ids: Vec<String>,
    pub sample_origins: Vec<String>,
    pub dry_tonnes: ExactQty,
    pub contained_grams: ExactQty,
    pub covered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageReport {
    pub total_smus: usize,
    pub covered_smus: usize,
    pub uncovered_smus: usize,
    pub unique_test_origins: usize,
    pub target_percentiles: Vec<u8>,
    pub bands: Vec<CoverageBand>,
    pub total_dry_tonnes: ExactQty,
    pub covered_dry_tonnes: ExactQty,
    pub uncovered_dry_tonnes: ExactQty,
    pub total_contained_grams: ExactQty,
    pub covered_contained_grams: ExactQty,
    pub uncovered_contained_grams: ExactQty,
    /// Hull of distinct admitted origins, not a mean, standard error or transfer certificate.
    pub tested_recovery: Option<Interval>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CoverageReceipt {
    inputs: Claim<CoverageInput>,
    claim: Claim<CoverageReport>,
    digest: String,
}

impl CoverageReceipt {
    pub fn inputs(&self) -> &Claim<CoverageInput> {
        &self.inputs
    }
    pub fn report(&self) -> &CoverageReport {
        &self.claim.value
    }
    pub fn claim(&self) -> &Claim<CoverageReport> {
        &self.claim
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
}

fn bad(code: RefusalCode, message: impl Into<String>) -> Refusal {
    Refusal::new(code, format!("geomet coverage: {}", message.into()))
}

fn exact<T>(value: std::result::Result<T, UnitsError>) -> Result<T> {
    value.map_err(|_| {
        bad(
            RefusalCode::NumericalCertificateFailed207,
            "exact arithmetic capacity exceeded",
        )
    })
}

fn label(text: &str) -> bool {
    super::named(text) && text.len() <= 256
}

fn put_support(enc: &mut Encoder, support: SpatialSupport) {
    match support {
        SpatialSupport::PointCore => enc.put_u8(0),
        SpatialSupport::Composite { length_mm } => {
            enc.put_u8(1);
            enc.put_u32(length_mm);
        }
        SpatialSupport::SmuBlock {
            dx_cm,
            dy_cm,
            dz_cm,
        } => {
            enc.put_u8(2);
            enc.put_u32(dx_cm);
            enc.put_u32(dy_cm);
            enc.put_u32(dz_cm);
        }
        SpatialSupport::MiningPolygon => enc.put_u8(3),
        SpatialSupport::PlantLot => enc.put_u8(4),
        SpatialSupport::PeriodAggregate => enc.put_u8(5),
    }
}

fn admit(input: &Claim<CoverageInput>) -> Result<BTreeMap<&str, &TestworkSample>> {
    let value = &input.value;
    if value.smus.is_empty() || value.smus.len() > MAX_SMUS || value.samples.len() > MAX_SAMPLES {
        return Err(bad(
            RefusalCode::NoClaimInDomain201,
            "requires 1..4096 SMUs and at most 1024 testwork readings",
        ));
    }
    inventory::admit_source(
        input,
        INPUT_METRIC,
        &value.canonical_tag(),
        AdditivityClass::NonAdditive,
    )?;
    super::version(&value.population)?;
    super::version(&value.test_work)?;
    super::scope(&value.scope)?;
    super::interval(value.valid_time)?;
    if !super::identifier(&value.coordinate)
        || !label(&value.route)
        || !label(&value.measurand)
        || !super::named(&value.completeness_basis)
        || value.completeness_basis.len() > 4096
    {
        return Err(bad(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "name one coordinate, route, measurand and completeness basis",
        ));
    }
    if !matches!(value.smu_support, SpatialSupport::SmuBlock { dx_cm, dy_cm, dz_cm } if dx_cm > 0 && dy_cm > 0 && dz_cm > 0)
    {
        return Err(bad(
            RefusalCode::SupportMismatch102,
            "population requires one positive fixed SMU block support",
        ));
    }
    if value.population_available_ns > value.as_of_ns {
        return Err(bad(
            RefusalCode::StaleAnchor502,
            "population is not available at the coverage evidence cut",
        ));
    }
    let mut ids = BTreeSet::new();
    for smu in &value.smus {
        if !label(&smu.id) || !ids.insert(&smu.id) {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "SMU identities must be distinct and nonempty",
            ));
        }
        if smu.dry_tonnes.signum() <= 0 {
            return Err(bad(
                RefusalCode::OutsidePhysicalDomain109,
                format!("SMU {} needs positive dry metric tonnes", smu.id),
            ));
        }
        super::physical_coordinate(smu.primary, value.unit)?;
        super::physical_coordinate(smu.grade_g_per_t, InputUnit::GramsPerDryMetricTonne)?;
    }
    let mut readings = BTreeSet::new();
    let mut origins: BTreeMap<&str, &TestworkSample> = BTreeMap::new();
    for sample in &value.samples {
        if !label(&sample.id) || !readings.insert(&sample.id) {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "testwork reading identities must be distinct and nonempty",
            ));
        }
        OriginId::parse(&sample.origin_id)?;
        if !matches!(
            sample.support,
            SpatialSupport::PointCore | SpatialSupport::Composite { length_mm: 1.. }
        ) {
            return Err(bad(
                RefusalCode::SupportMismatch102,
                "testwork requires explicit point-core or positive composite support",
            ));
        }
        if sample.available_ns > value.as_of_ns {
            return Err(bad(
                RefusalCode::StaleAnchor502,
                format!("testwork {} postdates the coverage evidence cut", sample.id),
            ));
        }
        super::physical_coordinate(sample.primary, value.unit)?;
        super::physical_coordinate(sample.recovery.lower, InputUnit::DryMassFraction)?;
        super::physical_coordinate(sample.recovery.upper, InputUnit::DryMassFraction)?;
        if exact(sample.recovery.lower.checked_cmp(sample.recovery.upper))?.is_gt() {
            return Err(bad(
                RefusalCode::OutsidePhysicalDomain109,
                "inverted testwork recovery range",
            ));
        }
        if let Some(previous) = origins.get(sample.origin_id.as_str()) {
            if previous.primary != sample.primary
                || previous.recovery != sample.recovery
                || previous.support != sample.support
            {
                return Err(bad(
                    RefusalCode::BasisMismatch105,
                    format!(
                        "conflicting physical observation for origin {}",
                        sample.origin_id
                    ),
                ));
            }
        } else {
            origins.insert(&sample.origin_id, sample);
        }
    }
    Ok(origins)
}

fn band_index(bands: &[CoverageBand], coordinate: ExactQty) -> Result<usize> {
    let first = bands
        .first()
        .ok_or_else(|| bad(RefusalCode::NoClaimInDomain201, "empty coverage population"))?;
    if exact(coordinate.checked_cmp(first.lower))?.is_lt() {
        return Err(bad(
            RefusalCode::OutsideAoa203,
            "coordinate is below the declared population minimum",
        ));
    }
    for band in bands {
        if !exact(coordinate.checked_cmp(band.upper))?.is_gt() {
            return Ok(band.index);
        }
    }
    Err(bad(
        RefusalCode::OutsideAoa203,
        "coordinate exceeds the declared population maximum",
    ))
}

fn bands(input: &CoverageInput) -> Result<Vec<CoverageBand>> {
    let mut ordered: Vec<_> = input.smus.iter().collect();
    ordered.sort_by(|a, b| a.id.cmp(&b.id));
    // Bounded fallible insertion sort: exact comparisons can refuse instead of handing sort_by
    // a guessed or inconsistent comparator. Stable sorting keeps every equal value together.
    for i in 1..ordered.len() {
        let row = ordered[i];
        let mut j = i;
        while j > 0 && exact(row.primary.checked_cmp(ordered[j - 1].primary))?.is_lt() {
            ordered[j] = ordered[j - 1];
            j -= 1;
        }
        ordered[j] = row;
    }
    let mut bands: Vec<CoverageBand> = Vec::new();
    for target in (5_u8..=100).step_by(5) {
        let rank = (ordered.len() * usize::from(target)).div_ceil(100) - 1;
        let upper = ordered[rank].primary;
        if let Some(previous) = bands.last_mut()
            && previous.upper == upper
        {
            previous.target_percentiles.push(target);
        } else {
            bands.push(CoverageBand {
                index: bands.len(),
                target_percentiles: vec![target],
                lower: bands.last().map_or(ordered[0].primary, |band| band.upper),
                upper,
                lower_inclusive: bands.is_empty(),
                smu_ids: Vec::new(),
                sample_origins: Vec::new(),
                dry_tonnes: ZERO,
                contained_grams: ZERO,
                covered: false,
            });
        }
    }
    for smu in ordered {
        let index = band_index(&bands, smu.primary)?;
        let band = &mut bands[index];
        band.smu_ids.push(smu.id.clone());
        band.dry_tonnes = exact(band.dry_tonnes.checked_add(smu.dry_tonnes))?;
        let grams = exact(smu.dry_tonnes.checked_mul(smu.grade_g_per_t))?;
        band.contained_grams = exact(band.contained_grams.checked_add(grams))?;
    }
    for band in &mut bands {
        band.smu_ids.sort();
    }
    Ok(bands)
}

impl CoverageReport {
    fn encode(&self, enc: &mut Encoder) {
        for count in [
            self.total_smus,
            self.covered_smus,
            self.uncovered_smus,
            self.unique_test_origins,
        ] {
            enc.put_u64(count as u64);
        }
        put_targets(enc, &self.target_percentiles);
        for value in [
            self.total_dry_tonnes,
            self.covered_dry_tonnes,
            self.uncovered_dry_tonnes,
            self.total_contained_grams,
            self.covered_contained_grams,
            self.uncovered_contained_grams,
        ] {
            super::put_exact(enc, value);
        }
        enc.put_u8(u8::from(self.tested_recovery.is_some()));
        if let Some(recovery) = self.tested_recovery {
            super::put_exact(enc, recovery.lower);
            super::put_exact(enc, recovery.upper);
        }
        enc.put_u64(self.bands.len() as u64);
        for band in &self.bands {
            enc.put_u64(band.index as u64);
            put_targets(enc, &band.target_percentiles);
            for value in [
                band.lower,
                band.upper,
                band.dry_tonnes,
                band.contained_grams,
            ] {
                super::put_exact(enc, value);
            }
            enc.put_u8(u8::from(band.lower_inclusive));
            enc.put_u8(u8::from(band.covered));
            for members in [&band.smu_ids, &band.sample_origins] {
                enc.put_u64(members.len() as u64);
                for member in members {
                    enc.put_str(member);
                }
            }
        }
    }
}

fn put_targets(enc: &mut Encoder, targets: &[u8]) {
    enc.put_u64(targets.len() as u64);
    for target in targets {
        enc.put_u8(*target);
    }
}

/// Assess the complete supplied population. No row is silently removed, imputed or normalized.
pub fn evaluate(inputs: &Claim<CoverageInput>) -> Result<CoverageReceipt> {
    let origins = admit(inputs)?;
    let mut bands = bands(&inputs.value)?;
    let mut recovery: Option<Interval> = None;
    for (origin, sample) in &origins {
        let index = band_index(&bands, sample.primary)?;
        bands[index].covered = true;
        bands[index].sample_origins.push((*origin).to_string());
        recovery = Some(match recovery {
            None => sample.recovery,
            Some(previous) => Interval {
                lower: if exact(sample.recovery.lower.checked_cmp(previous.lower))?.is_lt() {
                    sample.recovery.lower
                } else {
                    previous.lower
                },
                upper: if exact(sample.recovery.upper.checked_cmp(previous.upper))?.is_gt() {
                    sample.recovery.upper
                } else {
                    previous.upper
                },
            },
        });
    }
    let mut report = CoverageReport {
        total_smus: inputs.value.smus.len(),
        covered_smus: 0,
        uncovered_smus: 0,
        unique_test_origins: origins.len(),
        target_percentiles: if origins.len() < 10 {
            vec![5, 25, 50, 75, 95]
        } else {
            (5_u8..100).step_by(5).collect()
        },
        bands,
        total_dry_tonnes: ZERO,
        covered_dry_tonnes: ZERO,
        uncovered_dry_tonnes: ZERO,
        total_contained_grams: ZERO,
        covered_contained_grams: ZERO,
        uncovered_contained_grams: ZERO,
        tested_recovery: recovery,
    };
    for band in &report.bands {
        report.total_dry_tonnes = exact(report.total_dry_tonnes.checked_add(band.dry_tonnes))?;
        report.total_contained_grams = exact(
            report
                .total_contained_grams
                .checked_add(band.contained_grams),
        )?;
        if band.covered {
            report.covered_smus += band.smu_ids.len();
            report.covered_dry_tonnes =
                exact(report.covered_dry_tonnes.checked_add(band.dry_tonnes))?;
            report.covered_contained_grams = exact(
                report
                    .covered_contained_grams
                    .checked_add(band.contained_grams),
            )?;
        } else {
            report.uncovered_smus += band.smu_ids.len();
            report.uncovered_dry_tonnes =
                exact(report.uncovered_dry_tonnes.checked_add(band.dry_tonnes))?;
            report.uncovered_contained_grams = exact(
                report
                    .uncovered_contained_grams
                    .checked_add(band.contained_grams),
            )?;
        }
    }
    let mut enc = Encoder::new_frame(*b"GCVR", 1);
    enc.put_str(&inputs.value.canonical_tag());
    inventory::put_source_envelope(&mut enc, inputs, 0);
    report.encode(&mut enc);
    let digest = blake3_hash(&enc.finish()).to_hex();
    let mut metadata = Metadata::new();
    metadata.include(inputs)?;
    metadata.evidence = metadata.evidence.meet(EvidenceClass::ModelledUncalibrated);
    let claim = metadata.into_claim(OUTPUT_METRIC, report, &digest);
    Ok(CoverageReceipt {
        inputs: inputs.clone(),
        claim,
        digest,
    })
}
