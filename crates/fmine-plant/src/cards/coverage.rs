//! DESIGN: geometallurgical coverage report against the SMU-support distribution
//! (plan §17.4, BD-300, E389). Lists which percentile bands of each domain's
//! SMU-support distribution of a primary variable are covered by tested samples
//! and renders `OutsideValidity` for recovery cards evaluated outside covered bands.
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};

use fmine_claim::Claim;
use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{ExactQty, UnitsError};

use super::{InputUnit, RecoveryInputs, RecoveryModel, RecoveryReceipt, put_exact};

/// Target percentiles when a domain has fewer than ten distinct tested samples (E389).
pub const FIVE_POINT_TARGETS: &[u8] = &[5, 25, 50, 75, 95];

/// Target percentiles when a domain has at least ten distinct tested samples (§17.4, E389).
pub const EVERY_FIFTH_TARGETS: &[u8] = &[
    5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90, 95,
];

/// Maximum distinct bands permitted per domain coverage report.
pub const MAX_BANDS_PER_DOMAIN: usize = 100;

/// Maximum SMU blocks admitted in a single empirical coverage build.
pub const MAX_SMU_BLOCKS: usize = 1_000_000;

const ZERO: ExactQty = ExactQty::from_integer(0);
const MAX_GRADE_G_PER_T: ExactQty = ExactQty::from_integer(1_000_000);

type CoverageResult<T> = std::result::Result<T, Refusal>;

fn err(code: RefusalCode, what: impl Into<String>) -> Refusal {
    Refusal::new(code, format!("geomet coverage: {}", what.into()))
}

fn exact<T>(r: std::result::Result<T, UnitsError>) -> CoverageResult<T> {
    r.map_err(|_| {
        err(
            RefusalCode::NumericalCertificateFailed207,
            "exact rational arithmetic overflowed",
        )
    })
}

fn validate_label(raw: &str, field: &str) -> CoverageResult<()> {
    if raw.is_empty() || raw.trim() != raw || raw.len() > 128 || raw.chars().any(char::is_control) {
        return Err(err(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!("{field} must be a trimmed non-empty label of at most 128 non-control bytes"),
        ));
    }
    Ok(())
}

fn validate_coordinate(
    value: ExactQty,
    unit: InputUnit,
    location: &str,
    id: &str,
) -> CoverageResult<()> {
    super::physical_coordinate(value, unit).map_err(|mut refusal| {
        refusal
            .what
            .push_str(&format!(" (coverage {location} {id})"));
        refusal
    })
}

/// Validated metallurgical domain identifier (`BD-300`, `BD-351.S2`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DomainId(String);

impl DomainId {
    /// Validate and construct a [`DomainId`].
    pub fn parse(raw: &str) -> CoverageResult<Self> {
        let trimmed = raw.trim();
        if trimmed != raw
            || trimmed.is_empty()
            || trimmed.len() > 128
            || trimmed.bytes().any(|b| !(0x21..=0x7E).contains(&b))
        {
            return Err(err(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                format!(
                    "invalid DomainId {raw:?}: must be 1..=128 printable non-whitespace ASCII bytes"
                ),
            ));
        }
        Ok(Self(trimmed.to_string()))
    }

    /// Underlying string representation.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DomainId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Exact closed rational interval `[lower, upper]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExactInterval {
    pub lower: ExactQty,
    pub upper: ExactQty,
}

impl ExactInterval {
    /// Construct a validated ordered interval (`lower <= upper`).
    pub fn new(lower: ExactQty, upper: ExactQty) -> CoverageResult<Self> {
        if exact(lower.checked_cmp(upper))?.is_gt() {
            return Err(err(
                RefusalCode::OutsidePhysicalDomain109,
                "interval lower bound exceeds upper bound",
            ));
        }
        Ok(Self { lower, upper })
    }

    /// Construct a validated nonnegative ordered interval (`0 <= lower <= upper`).
    pub fn nonneg(lower: ExactQty, upper: ExactQty) -> CoverageResult<Self> {
        if lower.signum() < 0 {
            return Err(err(
                RefusalCode::OutsidePhysicalDomain109,
                "physical interval lower bound must be nonnegative",
            ));
        }
        Self::new(lower, upper)
    }

    /// Construct a degenerate point interval `[v, v]`.
    #[must_use]
    pub const fn point(v: ExactQty) -> Self {
        Self { lower: v, upper: v }
    }

    /// True if `lower == upper`.
    #[must_use]
    pub fn is_point(&self) -> bool {
        self.lower == self.upper
    }

    /// Exact interval sum `[a.lo + b.lo, a.hi + b.hi]`.
    pub fn checked_add(self, rhs: Self) -> CoverageResult<Self> {
        Ok(Self {
            lower: exact(self.lower.checked_add(rhs.lower))?,
            upper: exact(self.upper.checked_add(rhs.upper))?,
        })
    }

    /// Exact product of two nonnegative intervals `[a.lo * b.lo, a.hi * b.hi]`.
    pub fn checked_mul_nonneg(self, rhs: Self) -> CoverageResult<Self> {
        if self.lower.signum() < 0 || rhs.lower.signum() < 0 {
            return Err(err(
                RefusalCode::OutsidePhysicalDomain109,
                "nonnegative interval multiplication received a negative bound",
            ));
        }
        Ok(Self {
            lower: exact(self.lower.checked_mul(rhs.lower))?,
            upper: exact(self.upper.checked_mul(rhs.upper))?,
        })
    }
}

/// Target percentile grid selected by tested sample count (plan §17.4, E389).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageTargetMode {
    /// Fewer than ten distinct tested samples: at least the 5th, 25th, 50th, 75th, and 95th percentiles.
    FivePointCore,
    /// Ten or more distinct tested samples: every 5th percentile (5, 10, ..., 95).
    EveryFifthPercentile,
}

impl CoverageTargetMode {
    /// Select the E389 target mode from the number of distinct tested samples in the domain.
    #[must_use]
    pub const fn for_sample_count(distinct_tested_samples: usize) -> Self {
        if distinct_tested_samples < 10 {
            Self::FivePointCore
        } else {
            Self::EveryFifthPercentile
        }
    }

    /// Canonical list of target percentiles required under this mode.
    #[must_use]
    pub const fn target_percentiles(self) -> &'static [u8] {
        match self {
            Self::FivePointCore => FIVE_POINT_TARGETS,
            Self::EveryFifthPercentile => EVERY_FIFTH_TARGETS,
        }
    }

    /// Canonical string identifier for reports and structured logs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FivePointCore => "five_point_core",
            Self::EveryFifthPercentile => "every_fifth_percentile",
        }
    }
}

/// One SMU-support block datum used to construct empirical percentile coverage bands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmuBlockDatum {
    pub block_id: String,
    pub variable_value: ExactQty,
    pub dry_tonnes: ExactInterval,
    pub grade_g_per_t: ExactInterval,
}

/// Tested geometallurgical sample coordinate placed on the domain's primary variable axis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestedCoordinate {
    pub sample_id: String,
    pub value: ExactQty,
}

/// One contiguous percentile band of a domain's SMU-support distribution (`BD-300`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageBand {
    pub band_id: String,
    pub lower_percentile: u8,
    pub upper_percentile: u8,
    pub value_bounds: ExactInterval,
    pub lower_inclusive: bool,
    pub upper_inclusive: bool,
    pub dry_tonnes: Option<ExactInterval>,
    pub grade_g_per_t: Option<ExactInterval>,
    pub contained_metal_grams: Option<ExactInterval>,
    pub tested_sample_ids: BTreeSet<String>,
}

impl CoverageBand {
    /// True when at least one tested sample covers this band.
    #[must_use]
    pub fn is_covered(&self) -> bool {
        !self.tested_sample_ids.is_empty()
    }

    /// True when `value` lies within this band's exact primary-variable interval.
    pub fn contains_value(&self, value: ExactQty) -> CoverageResult<bool> {
        let lo = exact(value.checked_cmp(self.value_bounds.lower))?;
        let hi = exact(value.checked_cmp(self.value_bounds.upper))?;
        let above_lo = lo.is_gt() || (lo.is_eq() && self.lower_inclusive);
        let below_hi = hi.is_lt() || (hi.is_eq() && self.upper_inclusive);
        Ok(above_lo && below_hi)
    }

    /// True when target percentile `p` in `(0, 100]` maps to this band `(lower, upper]`.
    #[must_use]
    pub const fn covers_target_percentile(&self, percentile: u8) -> bool {
        self.lower_percentile < percentile && percentile <= self.upper_percentile
    }

    /// Exact contained-metal mass in grams for this band (explicit metal interval, or
    /// `dry_tonnes * grade_g_per_t`). Refuses with `FMINE-REF-202` naming the band when missing.
    pub fn contained_metal(&self) -> CoverageResult<ExactInterval> {
        if let Some(metal) = self.contained_metal_grams {
            return ExactInterval::nonneg(metal.lower, metal.upper);
        }
        match (self.dry_tonnes, self.grade_g_per_t) {
            (Some(tonnes), Some(grade)) => {
                let t = ExactInterval::nonneg(tonnes.lower, tonnes.upper)?;
                let g = ExactInterval::nonneg(grade.lower, grade.upper)?;
                if exact(g.upper.checked_cmp(MAX_GRADE_G_PER_T))?.is_gt() {
                    return Err(err(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!(
                            "band {} grade exceeds 1,000,000 g per dry tonne",
                            self.band_id
                        ),
                    ));
                }
                t.checked_mul_nonneg(g)
            }
            _ => Err(err(
                RefusalCode::NotObservable202,
                format!(
                    "band {} is missing contained metal (supply contained_metal_grams or both dry_tonnes and grade_g_per_t)",
                    self.band_id
                ),
            )),
        }
    }
}

/// Unvalidated specification for one domain's percentile bands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainCoverageSpec {
    pub domain_id: DomainId,
    pub variable_name: String,
    pub unit: InputUnit,
    pub as_of_ns: i64,
    pub bands: Vec<CoverageBand>,
    pub out_of_smu_range_sample_ids: BTreeSet<String>,
    pub declared_interactions: Vec<String>,
}

/// Validated geometallurgical coverage report for a single metallurgical domain (`BD-300`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainCoverage {
    pub domain_id: DomainId,
    pub variable_name: String,
    pub unit: InputUnit,
    pub as_of_ns: i64,
    pub target_mode: CoverageTargetMode,
    pub target_percentiles: Vec<u8>,
    pub bands: Vec<CoverageBand>,
    pub covered_target_percentiles: Vec<u8>,
    pub missing_target_percentiles: Vec<u8>,
    pub distinct_tested_samples: usize,
    pub out_of_smu_range_sample_ids: BTreeSet<String>,
    pub declared_interactions: Vec<String>,
}

/// Outcome of checking one primary-variable coordinate against a domain's covered bands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueCoverageStatus {
    Covered {
        band_id: String,
        lower_percentile: u8,
        upper_percentile: u8,
    },
    OutsideValidity {
        query_value: ExactQty,
        untested_band_id: Option<String>,
        reason: String,
    },
}

/// Outcome of evaluating a compiled `RecoveryModel` against a `CoverageReport` (`BD-300`).
#[derive(Debug, Clone, PartialEq)]
pub enum CardCoverageVerdict {
    /// Coordinate lies inside a covered percentile band and inside the card's validity box.
    InsideCoveredBands {
        domain_id: DomainId,
        variable_name: String,
        matched_band_id: String,
        receipt: Box<RecoveryReceipt>,
    },
    /// Coordinate lies outside covered SMU bands (or outside the card's own validity box):
    /// renders `OutsideValidity` without extrapolating a nominal recovery (`BD-300`, §17.4).
    OutsideValidity {
        domain_id: DomainId,
        variable_name: String,
        query_value: ExactQty,
        untested_band_id: Option<String>,
        reason: String,
    },
}

impl CardCoverageVerdict {
    /// True when the card rendered `OutsideValidity`.
    #[must_use]
    pub fn is_outside_validity(&self) -> bool {
        matches!(self, Self::OutsideValidity { .. })
    }
}

impl DomainCoverage {
    /// Check whether a coordinate value lies inside a covered percentile band of this domain.
    pub fn check_value_coverage(
        &self,
        query_value: ExactQty,
    ) -> CoverageResult<ValueCoverageStatus> {
        let mut matched_untested: Option<&CoverageBand> = None;
        for band in &self.bands {
            if band.contains_value(query_value)? {
                if band.is_covered() {
                    return Ok(ValueCoverageStatus::Covered {
                        band_id: band.band_id.clone(),
                        lower_percentile: band.lower_percentile,
                        upper_percentile: band.upper_percentile,
                    });
                }
                if matched_untested.is_none() {
                    matched_untested = Some(band);
                }
            }
        }
        if let Some(band) = matched_untested {
            Ok(ValueCoverageStatus::OutsideValidity {
                query_value,
                untested_band_id: Some(band.band_id.clone()),
                reason: format!(
                    "query {}={} falls in uncovered SMU percentile band {} (P{}–P{}) of domain {}",
                    self.variable_name,
                    format_exact(query_value),
                    band.band_id,
                    band.lower_percentile,
                    band.upper_percentile,
                    self.domain_id
                ),
            })
        } else {
            Ok(ValueCoverageStatus::OutsideValidity {
                query_value,
                untested_band_id: None,
                reason: format!(
                    "query {}={} falls outside all SMU percentile bands of domain {}",
                    self.variable_name,
                    format_exact(query_value),
                    self.domain_id
                ),
            })
        }
    }

    /// True when every target percentile for `self.target_mode` is covered by at least one tested sample.
    #[must_use]
    pub fn meets_target_coverage(&self) -> bool {
        self.missing_target_percentiles.is_empty()
    }
}

/// Multi-domain geometallurgical coverage report against SMU-support distributions (`BD-300`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageReport {
    pub report_id: String,
    pub as_of_ns: i64,
    pub domains: BTreeMap<DomainId, DomainCoverage>,
    digest: String,
}

impl CoverageReport {
    /// Construct and validate a [`CoverageReport`] from explicitly partitioned domain band specs.
    pub fn from_domain_bands(
        report_id: impl Into<String>,
        as_of_ns: i64,
        specs: Vec<DomainCoverageSpec>,
    ) -> CoverageResult<Self> {
        let report_id = report_id.into();
        validate_label(&report_id, "report_id")?;
        if specs.is_empty() {
            return Err(err(
                RefusalCode::NoClaimInDomain201,
                "coverage report requires at least one metallurgical domain",
            ));
        }
        let mut domains = BTreeMap::new();
        for spec in specs {
            let domain = validate_domain_spec(spec)?;
            if domains.contains_key(&domain.domain_id) {
                return Err(err(
                    RefusalCode::BasisMismatch105,
                    format!("duplicate domain {} in coverage report", domain.domain_id),
                ));
            }
            domains.insert(domain.domain_id.clone(), domain);
        }
        let digest = compute_report_digest(&report_id, as_of_ns, &domains);
        Ok(Self {
            report_id,
            as_of_ns,
            domains,
            digest,
        })
    }

    /// Build a single-domain [`CoverageReport`] directly from an empirical SMU-support block
    /// population (`BD-240` / Strata SMU blocks) and a set of tested geometallurgical sample
    /// coordinates (`BD-300`, §17.4, E389).
    ///
    /// When `smu_blocks.len() >= 20`, partitions the sorted SMU support into the canonical twenty
    /// 5th-percentile bands `P00-P05`, `P05-P10`, ..., `P95-P100`. For `5 <= smu_blocks.len() < 20`,
    /// uses five 20%-percentile bands `P00-P20`, ..., `P80-P100`. Tied cuts are merged.
    #[allow(clippy::too_many_arguments)]
    pub fn from_smu_distribution(
        report_id: impl Into<String>,
        domain_id: DomainId,
        variable_name: impl Into<String>,
        unit: InputUnit,
        as_of_ns: i64,
        smu_blocks: &[SmuBlockDatum],
        tested_samples: &[TestedCoordinate],
        declared_interactions: Vec<String>,
    ) -> CoverageResult<Self> {
        let variable_name = variable_name.into();
        validate_label(&variable_name, "variable_name")?;
        if smu_blocks.len() < 5 || smu_blocks.len() > MAX_SMU_BLOCKS {
            return Err(err(
                RefusalCode::NoClaimInDomain201,
                format!(
                    "SMU distribution requires 5..={MAX_SMU_BLOCKS} blocks, got {}",
                    smu_blocks.len()
                ),
            ));
        }
        let mut seen_blocks = BTreeSet::new();
        let mut sorted: Vec<&SmuBlockDatum> = Vec::with_capacity(smu_blocks.len());
        for blk in smu_blocks {
            validate_label(&blk.block_id, "block_id")?;
            if !seen_blocks.insert(blk.block_id.as_str()) {
                return Err(err(
                    RefusalCode::BasisMismatch105,
                    format!("duplicate SMU block_id {}", blk.block_id),
                ));
            }
            validate_coordinate(blk.variable_value, unit, "SMU", &blk.block_id)?;
            ExactInterval::nonneg(blk.dry_tonnes.lower, blk.dry_tonnes.upper)?;
            let grade = ExactInterval::nonneg(blk.grade_g_per_t.lower, blk.grade_g_per_t.upper)?;
            if exact(grade.upper.checked_cmp(MAX_GRADE_G_PER_T))?.is_gt() {
                return Err(err(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("SMU block {} grade exceeds 1,000,000 g/t", blk.block_id),
                ));
            }
            sorted.push(blk);
        }
        // Deterministic merge sort with checked rational comparisons (overflow refuses cleanly).
        let sorted = sort_smu_blocks(sorted)?;

        let n = sorted.len();
        let num_bands: usize = if n >= 20 { 20 } else { 5 };
        let mut bands = Vec::with_capacity(num_bands);
        let (mut start, mut lower_p) = (0, 0);
        let mut lower_coordinate = sorted[0].variable_value;
        let mut split = 1;
        while split <= num_bands {
            let mut end = (split * n).div_ceil(num_bands);
            let upper_coordinate = sorted[end - 1].variable_value;
            // DESIGN: keep every SMU with the cut coordinate on the inclusive side. Coalesce
            // equivalent percentile cuts without including the next distinct coordinate.
            while end < n && upper_coordinate == sorted[end].variable_value {
                end += 1;
            }
            while split < num_bands && ((split + 1) * n).div_ceil(num_bands) <= end {
                split += 1;
            }
            let upper_p = (split * 100 / num_bands) as u8;
            let value_bounds = ExactInterval::new(lower_coordinate, upper_coordinate)?;

            let mut total_tonnes = ExactInterval::point(ZERO);
            let mut total_metal = ExactInterval::point(ZERO);
            for blk in &sorted[start..end] {
                total_tonnes = total_tonnes.checked_add(blk.dry_tonnes)?;
                let blk_metal = blk.dry_tonnes.checked_mul_nonneg(blk.grade_g_per_t)?;
                total_metal = total_metal.checked_add(blk_metal)?;
            }

            bands.push(CoverageBand {
                band_id: format!("P{lower_p:02}-P{upper_p:02}"),
                lower_percentile: lower_p,
                upper_percentile: upper_p,
                value_bounds,
                lower_inclusive: start == 0,
                upper_inclusive: true,
                dry_tonnes: Some(total_tonnes),
                grade_g_per_t: None,
                contained_metal_grams: Some(total_metal),
                tested_sample_ids: BTreeSet::new(),
            });
            start = end;
            lower_p = upper_p;
            lower_coordinate = upper_coordinate;
            split += 1;
        }

        let mut seen_samples = BTreeSet::new();
        let mut out_of_range = BTreeSet::new();
        for sample in tested_samples {
            validate_label(&sample.sample_id, "sample_id")?;
            if !seen_samples.insert(sample.sample_id.as_str()) {
                return Err(err(
                    RefusalCode::BasisMismatch105,
                    format!("duplicate tested sample_id {}", sample.sample_id),
                ));
            }
            validate_coordinate(sample.value, unit, "test origin", &sample.sample_id)?;
            let mut matched = false;
            for band in &mut bands {
                if band.contains_value(sample.value)? {
                    band.tested_sample_ids.insert(sample.sample_id.clone());
                    matched = true;
                }
            }
            if !matched {
                out_of_range.insert(sample.sample_id.clone());
            }
        }

        Self::from_domain_bands(
            report_id,
            as_of_ns,
            vec![DomainCoverageSpec {
                domain_id,
                variable_name,
                unit,
                as_of_ns,
                bands,
                out_of_smu_range_sample_ids: out_of_range,
                declared_interactions,
            }],
        )
    }

    /// Look up one domain's coverage report.
    #[must_use]
    pub fn domain(&self, id: &DomainId) -> Option<&DomainCoverage> {
        self.domains.get(id)
    }

    /// Canonical BLAKE3 hex digest binding all domains, bands, timestamps, and tested sample IDs.
    #[must_use]
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// Render the coverage report as deterministic Markdown showing all percentile bands,
    /// E389 target percentiles, and uncovered gaps (`BD-300`).
    #[must_use]
    pub fn render_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "# Geometallurgical Coverage Report: {}",
            self.report_id
        );
        let _ = writeln!(out, "- `as_of_ns`: `{}`", self.as_of_ns);
        let _ = writeln!(out, "- `digest`: `{}`", self.digest);
        for domain in self.domains.values() {
            let _ = writeln!(out);
            let _ = writeln!(
                out,
                "## Domain `{}` — variable `{}` ({})",
                domain.domain_id,
                domain.variable_name,
                unit_label(domain.unit)
            );
            let _ = writeln!(
                out,
                "- Target mode: `{}` ({} distinct tested samples)",
                domain.target_mode.as_str(),
                domain.distinct_tested_samples
            );
            let _ = writeln!(out, "- Target percentiles: {:?}", domain.target_percentiles);
            let _ = writeln!(
                out,
                "- Covered target percentiles: {:?}",
                domain.covered_target_percentiles
            );
            let _ = writeln!(
                out,
                "- Missing target percentiles: {:?}",
                domain.missing_target_percentiles
            );
            if !domain.declared_interactions.is_empty() {
                let _ = writeln!(
                    out,
                    "- Declared blending interactions: {:?}",
                    domain.declared_interactions
                );
            }
            let _ = writeln!(out);
            let _ = writeln!(
                out,
                "| Band | Percentile | Value Range | Status | Tested Samples |"
            );
            let _ = writeln!(out, "| --- | --- | --- | --- | --- |");
            for band in &domain.bands {
                let lo_bracket = if band.lower_inclusive { '[' } else { '(' };
                let hi_bracket = if band.upper_inclusive { ']' } else { ')' };
                let status = if band.is_covered() {
                    "Covered"
                } else {
                    "Uncovered (OutsideValidity)"
                };
                let samples = if band.tested_sample_ids.is_empty() {
                    "-".to_string()
                } else {
                    band.tested_sample_ids
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let _ = writeln!(
                    out,
                    "| `{}` | P{}–P{} | `{}{}, {}{}` | {} | {} |",
                    band.band_id,
                    band.lower_percentile,
                    band.upper_percentile,
                    lo_bracket,
                    format_exact(band.value_bounds.lower),
                    format_exact(band.value_bounds.upper),
                    hi_bracket,
                    status,
                    samples
                );
            }
        }
        out
    }

    /// Render the coverage report as deterministic canonical JSON (`BD-300`).
    #[must_use]
    pub fn render_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"report_id\":");
        push_json_str(&mut out, &self.report_id);
        let _ = write!(out, ",\"as_of_ns\":{},\"digest\":", self.as_of_ns);
        push_json_str(&mut out, &self.digest);
        out.push_str(",\"domains\":[");
        for (di, domain) in self.domains.values().enumerate() {
            if di > 0 {
                out.push(',');
            }
            out.push_str("{\"domain_id\":");
            push_json_str(&mut out, domain.domain_id.as_str());
            out.push_str(",\"variable_name\":");
            push_json_str(&mut out, &domain.variable_name);
            out.push_str(",\"unit\":");
            push_json_str(&mut out, unit_label(domain.unit));
            let _ = write!(out, ",\"as_of_ns\":{},\"target_mode\":", domain.as_of_ns);
            push_json_str(&mut out, domain.target_mode.as_str());
            let _ = write!(
                out,
                ",\"distinct_tested_samples\":{},\"target_percentiles\":",
                domain.distinct_tested_samples
            );
            push_u8_array(&mut out, &domain.target_percentiles);
            out.push_str(",\"covered_target_percentiles\":");
            push_u8_array(&mut out, &domain.covered_target_percentiles);
            out.push_str(",\"missing_target_percentiles\":");
            push_u8_array(&mut out, &domain.missing_target_percentiles);
            out.push_str(",\"out_of_smu_range_sample_ids\":");
            push_strings(&mut out, domain.out_of_smu_range_sample_ids.iter());
            out.push_str(",\"declared_interactions\":");
            push_strings(&mut out, domain.declared_interactions.iter());
            out.push_str(",\"bands\":[");
            for (bi, band) in domain.bands.iter().enumerate() {
                if bi > 0 {
                    out.push(',');
                }
                out.push_str("{\"band_id\":");
                push_json_str(&mut out, &band.band_id);
                let _ = write!(
                    out,
                    ",\"lower_percentile\":{},\"upper_percentile\":{},\"value_lower\":",
                    band.lower_percentile, band.upper_percentile
                );
                push_json_str(&mut out, &format_exact(band.value_bounds.lower));
                out.push_str(",\"value_upper\":");
                push_json_str(&mut out, &format_exact(band.value_bounds.upper));
                let _ = write!(
                    out,
                    ",\"lower_inclusive\":{},\"upper_inclusive\":{},\"covered\":{},\"dry_tonnes\":",
                    band.lower_inclusive,
                    band.upper_inclusive,
                    band.is_covered(),
                );
                push_interval(&mut out, band.dry_tonnes);
                out.push_str(",\"grade_g_per_t\":");
                push_interval(&mut out, band.grade_g_per_t);
                out.push_str(",\"contained_metal_grams\":");
                push_interval(&mut out, band.contained_metal_grams);
                out.push_str(",\"tested_sample_ids\":");
                push_strings(&mut out, band.tested_sample_ids.iter());
                out.push('}');
            }
            out.push_str("]}");
        }
        out.push_str("]}");
        out
    }
}

/// Evaluate a compiled Crucible `RecoveryModel` against a `CoverageReport` (`BD-300`, §17.4).
///
/// Any card evaluated at a primary-variable value outside the domain's covered percentile bands
/// renders [`CardCoverageVerdict::OutsideValidity`] without promoting an extrapolated recovery.
/// Inside covered bands, delegates to [`RecoveryModel::evaluate`]; a card's own validity-box
/// refusal (`FMINE-REF-203`) also renders `OutsideValidity`, while all structural/integrity/unit
/// refusals are propagated verbatim.
pub fn evaluate_card_against_coverage(
    model: &RecoveryModel,
    inputs: &Claim<RecoveryInputs>,
    report: &CoverageReport,
    domain_id: &DomainId,
) -> CoverageResult<CardCoverageVerdict> {
    // Admit input claim integrity, staleness, interval, and scope BEFORE checking coverage bands,
    // so forged, stale, or mismatched claims never hide behind OutsideValidity.
    super::admit(inputs, super::INPUT_METRIC, &inputs.value.canonical_tag())?;
    super::interval(inputs.value.interval)?;
    if inputs.value.scope != model.test_work().value.scope {
        return Err(err(
            RefusalCode::SupportMismatch102,
            "card circuit/domain/dry basis/element differs from inputs",
        ));
    }
    let domain = report.domain(domain_id).ok_or_else(|| {
        err(
            RefusalCode::NoClaimInDomain201,
            format!(
                "domain {domain_id} is absent from coverage report {}",
                report.report_id
            ),
        )
    })?;
    if inputs.value.scope.material_domain != domain_id.as_str() {
        return Err(err(
            RefusalCode::SupportMismatch102,
            format!(
                "card input domain '{}' does not match coverage domain '{}'",
                inputs.value.scope.material_domain, domain_id
            ),
        ));
    }
    let coord = inputs
        .value
        .values
        .get(&domain.variable_name)
        .ok_or_else(|| {
            err(
                RefusalCode::NoClaimInDomain201,
                format!(
                    "card inputs are missing coverage primary variable '{}'",
                    domain.variable_name
                ),
            )
        })?;
    if coord.unit != domain.unit {
        return Err(err(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!(
                "coordinate '{}' unit differs from coverage report unit",
                domain.variable_name
            ),
        ));
    }
    match domain.check_value_coverage(coord.value)? {
        ValueCoverageStatus::OutsideValidity {
            query_value,
            untested_band_id,
            reason,
        } => Ok(CardCoverageVerdict::OutsideValidity {
            domain_id: domain_id.clone(),
            variable_name: domain.variable_name.clone(),
            query_value,
            untested_band_id,
            reason,
        }),
        ValueCoverageStatus::Covered { band_id, .. } => match model.evaluate(inputs) {
            Ok(receipt) => Ok(CardCoverageVerdict::InsideCoveredBands {
                domain_id: domain_id.clone(),
                variable_name: domain.variable_name.clone(),
                matched_band_id: band_id,
                receipt: Box::new(receipt),
            }),
            Err(refusal) if refusal.code == RefusalCode::OutsideAoa203.spec().code => {
                Ok(CardCoverageVerdict::OutsideValidity {
                    domain_id: domain_id.clone(),
                    variable_name: domain.variable_name.clone(),
                    query_value: coord.value,
                    untested_band_id: None,
                    reason: refusal.what,
                })
            }
            Err(other) => Err(other),
        },
    }
}

fn validate_domain_spec(spec: DomainCoverageSpec) -> CoverageResult<DomainCoverage> {
    validate_label(&spec.variable_name, "variable_name")?;
    if spec.bands.is_empty() || spec.bands.len() > MAX_BANDS_PER_DOMAIN {
        return Err(err(
            RefusalCode::NoClaimInDomain201,
            format!(
                "domain {} requires 1..={MAX_BANDS_PER_DOMAIN} coverage bands",
                spec.domain_id
            ),
        ));
    }
    for interaction in &spec.declared_interactions {
        validate_label(interaction, "declared_interaction")?;
    }
    for sid in &spec.out_of_smu_range_sample_ids {
        validate_label(sid, "out_of_smu_range_sample_id")?;
    }
    let mut seen_band_ids = BTreeSet::new();
    let mut distinct_samples = BTreeSet::new();
    let mut expected_lo: u8 = 0;
    let mut prev_val_hi: Option<ExactQty> = None;

    for band in &spec.bands {
        validate_label(&band.band_id, "band_id")?;
        if !seen_band_ids.insert(band.band_id.as_str()) {
            return Err(err(
                RefusalCode::BasisMismatch105,
                format!(
                    "duplicate band_id {} in domain {}",
                    band.band_id, spec.domain_id
                ),
            ));
        }
        if band.lower_percentile != expected_lo
            || band.lower_percentile >= band.upper_percentile
            || band.upper_percentile > 100
        {
            return Err(err(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "band {} has invalid or non-contiguous percentile range P{}-P{} (expected lower P{})",
                    band.band_id, band.lower_percentile, band.upper_percentile, expected_lo
                ),
            ));
        }
        expected_lo = band.upper_percentile;

        ExactInterval::new(band.value_bounds.lower, band.value_bounds.upper)?;
        validate_coordinate(
            band.value_bounds.lower,
            spec.unit,
            "band lower bound",
            &band.band_id,
        )?;
        validate_coordinate(
            band.value_bounds.upper,
            spec.unit,
            "band upper bound",
            &band.band_id,
        )?;
        if band.value_bounds.is_point() && (!band.lower_inclusive || !band.upper_inclusive) {
            return Err(err(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "degenerate point band {} must be closed at both endpoints",
                    band.band_id
                ),
            ));
        }
        if let Some(prev) = prev_val_hi
            && exact(prev.checked_cmp(band.value_bounds.lower))?.is_gt()
        {
            return Err(err(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "band {} value_bounds lower falls below prior band upper in domain {}",
                    band.band_id, spec.domain_id
                ),
            ));
        }
        prev_val_hi = Some(band.value_bounds.upper);

        if let Some(t) = band.dry_tonnes {
            ExactInterval::nonneg(t.lower, t.upper)?;
        }
        if let Some(g) = band.grade_g_per_t {
            let g = ExactInterval::nonneg(g.lower, g.upper)?;
            if exact(g.upper.checked_cmp(MAX_GRADE_G_PER_T))?.is_gt() {
                return Err(err(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("band {} grade exceeds 1,000,000 g/t", band.band_id),
                ));
            }
        }
        if let Some(m) = band.contained_metal_grams {
            let m = ExactInterval::nonneg(m.lower, m.upper)?;
            if let (Some(t), Some(g)) = (band.dry_tonnes, band.grade_g_per_t) {
                let implied = t.checked_mul_nonneg(g)?;
                if exact(m.upper.checked_cmp(implied.lower))?.is_lt()
                    || exact(m.lower.checked_cmp(implied.upper))?.is_gt()
                {
                    return Err(err(
                        RefusalCode::Conservation101,
                        format!(
                            "band {} contained_metal_grams contradicts dry_tonnes * grade_g_per_t",
                            band.band_id
                        ),
                    ));
                }
            }
        }
        for sid in &band.tested_sample_ids {
            validate_label(sid, "tested_sample_id")?;
            distinct_samples.insert(sid.clone());
        }
    }
    if expected_lo != 100 {
        return Err(err(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "domain {} coverage bands must partition P0..P100 (ended at P{expected_lo})",
                spec.domain_id
            ),
        ));
    }

    let distinct_tested_samples = distinct_samples.len();
    let target_mode = CoverageTargetMode::for_sample_count(distinct_tested_samples);
    let target_percentiles = target_mode.target_percentiles().to_vec();
    let mut covered_target_percentiles = Vec::new();
    let mut missing_target_percentiles = Vec::new();
    for &p in &target_percentiles {
        let covered = spec
            .bands
            .iter()
            .any(|b| b.covers_target_percentile(p) && b.is_covered());
        if covered {
            covered_target_percentiles.push(p);
        } else {
            missing_target_percentiles.push(p);
        }
    }

    Ok(DomainCoverage {
        domain_id: spec.domain_id,
        variable_name: spec.variable_name,
        unit: spec.unit,
        as_of_ns: spec.as_of_ns,
        target_mode,
        target_percentiles,
        bands: spec.bands,
        covered_target_percentiles,
        missing_target_percentiles,
        distinct_tested_samples,
        out_of_smu_range_sample_ids: spec.out_of_smu_range_sample_ids,
        declared_interactions: spec.declared_interactions,
    })
}

/// Deterministic merge sort over `SmuBlockDatum` using checked exact comparison so rational
/// cross-multiplication overflow returns a typed `FMINE-REF-207` refusal instead of panicking.
fn sort_smu_blocks(mut items: Vec<&SmuBlockDatum>) -> CoverageResult<Vec<&SmuBlockDatum>> {
    let n = items.len();
    if n <= 1 {
        return Ok(items);
    }
    let mut width = 1usize;
    let mut scratch = Vec::with_capacity(n);
    while width < n {
        scratch.clear();
        let mut start = 0usize;
        while start < n {
            let mid = (start + width).min(n);
            let end = (start + 2 * width).min(n);
            let mut i = start;
            let mut j = mid;
            while i < mid && j < end {
                let cmp = exact(items[i].variable_value.checked_cmp(items[j].variable_value))?
                    .then_with(|| items[i].block_id.cmp(&items[j].block_id));
                if cmp.is_le() {
                    scratch.push(items[i]);
                    i += 1;
                } else {
                    scratch.push(items[j]);
                    j += 1;
                }
            }
            while i < mid {
                scratch.push(items[i]);
                i += 1;
            }
            while j < end {
                scratch.push(items[j]);
                j += 1;
            }
            start = end;
        }
        std::mem::swap(&mut items, &mut scratch);
        width = width.saturating_mul(2);
    }
    Ok(items)
}

fn compute_report_digest(
    report_id: &str,
    as_of_ns: i64,
    domains: &BTreeMap<DomainId, DomainCoverage>,
) -> String {
    let mut enc = Encoder::new_frame(*b"GCOV", 1);
    enc.put_str(report_id);
    enc.put_i64(as_of_ns);
    enc.put_u64(domains.len() as u64);
    for domain in domains.values() {
        enc.put_str(domain.domain_id.as_str());
        enc.put_str(&domain.variable_name);
        enc.put_u8(domain.unit.tag());
        enc.put_i64(domain.as_of_ns);
        enc.put_str(domain.target_mode.as_str());
        enc.put_u64(domain.bands.len() as u64);
        for band in &domain.bands {
            enc.put_str(&band.band_id);
            enc.put_u8(band.lower_percentile);
            enc.put_u8(band.upper_percentile);
            put_exact(&mut enc, band.value_bounds.lower);
            put_exact(&mut enc, band.value_bounds.upper);
            enc.put_u8(u8::from(band.lower_inclusive));
            enc.put_u8(u8::from(band.upper_inclusive));
            put_opt_interval(&mut enc, band.dry_tonnes);
            put_opt_interval(&mut enc, band.grade_g_per_t);
            put_opt_interval(&mut enc, band.contained_metal_grams);
            enc.put_u64(band.tested_sample_ids.len() as u64);
            for sid in &band.tested_sample_ids {
                enc.put_str(sid);
            }
        }
        enc.put_u64(domain.out_of_smu_range_sample_ids.len() as u64);
        for sid in &domain.out_of_smu_range_sample_ids {
            enc.put_str(sid);
        }
        enc.put_u64(domain.declared_interactions.len() as u64);
        for inter in &domain.declared_interactions {
            enc.put_str(inter);
        }
    }
    blake3_hash(&enc.finish()).to_hex()
}

fn put_opt_interval(enc: &mut Encoder, opt: Option<ExactInterval>) {
    match opt {
        None => enc.put_u8(0),
        Some(iv) => {
            enc.put_u8(1);
            put_exact(enc, iv.lower);
            put_exact(enc, iv.upper);
        }
    }
}

fn unit_label(u: InputUnit) -> &'static str {
    match u {
        InputUnit::GramsPerDryMetricTonne => "g/t_dry",
        InputUnit::TroyOuncesPerDryShortTon => "oz_t/st_dry",
        InputUnit::DryMassPercent => "pct_dry",
        InputUnit::DryMassFraction => "frac_dry",
        InputUnit::PartsPerMillionDryMass => "ppm_dry",
        InputUnit::SpikeTestPercent => "spike_pct",
        InputUnit::Micrometres => "um",
        InputUnit::Hours => "h",
    }
}

fn format_exact(v: ExactQty) -> String {
    format!("{}/{}", v.num(), v.den())
}

fn push_u8_array(out: &mut String, items: &[u8]) {
    out.push('[');
    for (i, &v) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "{v}");
    }
    out.push(']');
}

fn push_interval(out: &mut String, interval: Option<ExactInterval>) {
    if let Some(interval) = interval {
        let _ = write!(
            out,
            "{{\"lower\":\"{}\",\"upper\":\"{}\"}}",
            format_exact(interval.lower),
            format_exact(interval.upper)
        );
    } else {
        out.push_str("null");
    }
}

fn push_strings<'a>(out: &mut String, items: impl Iterator<Item = &'a String>) {
    out.push('[');
    for (index, item) in items.enumerate() {
        if index != 0 {
            out.push(',');
        }
        push_json_str(out, item);
    }
    out.push(']');
}

fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::{
        CardVersion, InputRequirement, InputValue, OutputScale, RecoveryCorrection, RecoveryScope,
        RouteAssumption, TEST_WORK_METRIC, TestWorkCard,
    };
    use fmine_claim::{AdditivityClass, Confidentiality, Representation, SpatialSupport};
    use fmine_core::anchor::SourceAnchor;
    use fmine_core::hash::sha256;
    use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState};
    use fmine_time::ValidTime;

    fn q(s: &str) -> ExactQty {
        ExactQty::from_decimal_str(s).unwrap()
    }

    fn make_source<T>(metric: &str, value: T, tag: &str) -> Claim<T> {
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
            Confidentiality::public(),
            vec![],
            vec![],
            vec![SourceAnchor::new(
                "crates/fmine-plant/src/cards/coverage.rs",
                sha256(b"geomet-coverage-test-anchor").0,
                "synthetic geomet coverage test",
            )],
        )
    }

    fn make_recovery_model(domain: &str) -> RecoveryModel {
        let scope = RecoveryScope {
            circuit: "cil-main".into(),
            material_domain: domain.into(),
            dry_basis: "matched-total-dry-matter/v1".into(),
            element: "Au".into(),
        };
        let card = TestWorkCard {
            version: CardVersion {
                id: "tw-1".into(),
                revision: "v1".into(),
            },
            scope,
            valid_time: ValidTime {
                start_ns: 0,
                end_ns: 1_000,
            },
            input_units: BTreeMap::from([(
                "Au".into(),
                InputRequirement {
                    measurand: "total-Au/dry".into(),
                    unit: InputUnit::GramsPerDryMetricTonne,
                    lower: q("0"),
                    upper: q("25"),
                    lower_inclusive: true,
                    upper_inclusive: true,
                },
            )]),
            formula: "0.80 + 0.005 * Au".into(),
            output_scale: OutputScale::Fraction,
        };
        let card_tag = card.canonical_tag();
        let card_claim = make_source(TEST_WORK_METRIC, card, &card_tag);
        let corr = RecoveryCorrection {
            version: CardVersion {
                id: "corr-1".into(),
                revision: "v1".into(),
            },
            test_work: card_claim.claim_id,
            additive_fraction: q("0"),
            upper_cap_fraction: None,
            fit_validity: None,
        };
        let corr_tag = corr.canonical_tag();
        let corr_claim = make_source(crate::cards::CORRECTION_METRIC, corr, &corr_tag);
        let route = RouteAssumption {
            version: CardVersion {
                id: "route-1".into(),
                revision: "v1".into(),
            },
            test_work: card_claim.claim_id,
            route: "CIL".into(),
        };
        let route_tag = route.canonical_tag();
        let route_claim = make_source(crate::cards::ROUTE_METRIC, route, &route_tag);
        RecoveryModel::compile(&card_claim, &[], &corr_claim, &route_claim).unwrap()
    }

    fn make_inputs(model: &RecoveryModel, grade: ExactQty) -> Claim<RecoveryInputs> {
        let inp = RecoveryInputs {
            scope: model.test_work().value.scope.clone(),
            interval: ValidTime {
                start_ns: 10,
                end_ns: 20,
            },
            values: BTreeMap::from([(
                "Au".into(),
                InputValue {
                    measurand: "total-Au/dry".into(),
                    unit: InputUnit::GramsPerDryMetricTonne,
                    value: grade,
                },
            )]),
        };
        let tag = inp.canonical_tag();
        make_source(crate::cards::INPUT_METRIC, inp, &tag)
    }

    fn synthetic_smu_20() -> Vec<SmuBlockDatum> {
        // 20 SMU blocks with head grades 1.0, 2.0, ..., 20.0 g/t (100 t each).
        (1..=20)
            .map(|i| {
                let g = ExactQty::from_integer(i);
                SmuBlockDatum {
                    block_id: format!("smu-{i:02}"),
                    variable_value: g,
                    dry_tonnes: ExactInterval::point(ExactQty::from_integer(100)),
                    grade_g_per_t: ExactInterval::point(g),
                }
            })
            .collect()
    }

    #[test]
    fn smu_coverage_switches_target_mode_at_ten_samples_and_renders_bands() {
        let blocks = synthetic_smu_20();
        let dom = DomainId::parse("oxide-north").unwrap();

        // Fewer than 10 tested samples -> FivePointCore [5, 25, 50, 75, 95] (E389).
        let five_samples = vec![
            TestedCoordinate {
                sample_id: "s05".into(),
                value: q("1"),
            },
            TestedCoordinate {
                sample_id: "s25".into(),
                value: q("5"),
            },
            TestedCoordinate {
                sample_id: "s50".into(),
                value: q("10"),
            },
            TestedCoordinate {
                sample_id: "s75".into(),
                value: q("15"),
            },
        ];
        let rep5 = CoverageReport::from_smu_distribution(
            "cov-e389-small",
            dom.clone(),
            "Au",
            InputUnit::GramsPerDryMetricTonne,
            1_000,
            &blocks,
            &five_samples,
            vec![],
        )
        .unwrap();
        let d5 = rep5.domain(&dom).unwrap();
        assert_eq!(d5.target_mode, CoverageTargetMode::FivePointCore);
        assert_eq!(d5.target_percentiles, FIVE_POINT_TARGETS);
        assert_eq!(d5.covered_target_percentiles, vec![5, 25, 50, 75]);
        assert_eq!(d5.missing_target_percentiles, vec![95]);
        assert!(!d5.meets_target_coverage());

        let md = rep5.render_markdown();
        assert!(md.contains("five_point_core"));
        assert!(md.contains("P00-P05"));
        assert!(md.contains("Uncovered (OutsideValidity)"));
        let json = rep5.render_json();
        assert!(json.contains("\"target_mode\":\"five_point_core\""));
        assert!(json.contains("\"missing_target_percentiles\":[95]"));

        // 10 distinct samples -> EveryFifthPercentile [5, 10, ..., 95].
        let ten_samples: Vec<_> = (1..=10)
            .map(|i| TestedCoordinate {
                sample_id: format!("s-{i:02}"),
                value: ExactQty::from_integer(i),
            })
            .collect();
        let rep10 = CoverageReport::from_smu_distribution(
            "cov-e389-full",
            dom.clone(),
            "Au",
            InputUnit::GramsPerDryMetricTonne,
            1_000,
            &blocks,
            &ten_samples,
            vec![],
        )
        .unwrap();
        let d10 = rep10.domain(&dom).unwrap();
        assert_eq!(d10.target_mode, CoverageTargetMode::EveryFifthPercentile);
        assert_eq!(d10.target_percentiles, EVERY_FIFTH_TARGETS);
        assert_eq!(
            d10.covered_target_percentiles,
            vec![5, 10, 15, 20, 25, 30, 35, 40, 45, 50]
        );
        assert_eq!(
            d10.missing_target_percentiles,
            vec![55, 60, 65, 70, 75, 80, 85, 90, 95]
        );
    }

    #[test]
    fn card_outside_covered_bands_renders_outside_validity_even_inside_card_box() {
        let blocks = synthetic_smu_20();
        let dom = DomainId::parse("oxide-north").unwrap();
        // Only test P00-P05 (grade 1) and P45-P50 (grade 10).
        let samples = vec![
            TestedCoordinate {
                sample_id: "s-low".into(),
                value: q("1"),
            },
            TestedCoordinate {
                sample_id: "s-mid".into(),
                value: q("10"),
            },
        ];
        let report = CoverageReport::from_smu_distribution(
            "cov-card-gate",
            dom.clone(),
            "Au",
            InputUnit::GramsPerDryMetricTonne,
            5_000,
            &blocks,
            &samples,
            vec![],
        )
        .unwrap();
        let model = make_recovery_model(dom.as_str());

        // Grade 10.0 g/t lies in covered band P45-P50 -> InsideCoveredBands with receipt.
        let in_inputs = make_inputs(&model, q("10"));
        let in_verdict = evaluate_card_against_coverage(&model, &in_inputs, &report, &dom).unwrap();
        match in_verdict {
            CardCoverageVerdict::InsideCoveredBands {
                matched_band_id,
                receipt,
                ..
            } => {
                assert_eq!(matched_band_id, "P45-P50");
                assert!((receipt.claim().value.recovery_fraction.value() - 0.85).abs() < 1e-12);
            }
            other => panic!("expected InsideCoveredBands, got {other:?}"),
        }

        // Grade 18.0 g/t is inside the card's [0, 25] validity box, BUT in uncovered band P85-P90
        // -> MUST render OutsideValidity!
        let out_inputs = make_inputs(&model, q("18"));
        assert!(model.evaluate(&out_inputs).is_ok());
        let out_verdict =
            evaluate_card_against_coverage(&model, &out_inputs, &report, &dom).unwrap();
        assert!(out_verdict.is_outside_validity());
        match out_verdict {
            CardCoverageVerdict::OutsideValidity {
                untested_band_id,
                query_value,
                ..
            } => {
                assert_eq!(untested_band_id.as_deref(), Some("P85-P90"));
                assert_eq!(query_value, q("18"));
            }
            other => panic!("expected OutsideValidity, got {other:?}"),
        }
    }

    #[test]
    fn band_missing_metal_refuses_naming_band() {
        let dom = DomainId::parse("sulfide-west").unwrap();
        let report = CoverageReport::from_domain_bands(
            "cov-missing-metal",
            1_000,
            vec![DomainCoverageSpec {
                domain_id: dom.clone(),
                variable_name: "Au".into(),
                unit: InputUnit::GramsPerDryMetricTonne,
                as_of_ns: 1_000,
                bands: vec![CoverageBand {
                    band_id: "B-MISSING".into(),
                    lower_percentile: 0,
                    upper_percentile: 100,
                    value_bounds: ExactInterval::new(q("0"), q("10")).unwrap(),
                    lower_inclusive: true,
                    upper_inclusive: true,
                    dry_tonnes: Some(ExactInterval::point(q("100"))),
                    grade_g_per_t: None,
                    contained_metal_grams: None,
                    tested_sample_ids: BTreeSet::new(),
                }],
                out_of_smu_range_sample_ids: BTreeSet::new(),
                declared_interactions: vec![],
            }],
        )
        .unwrap();
        let err = report.domain(&dom).unwrap().bands[0]
            .contained_metal()
            .unwrap_err();
        assert_eq!(err.code, RefusalCode::NotObservable202.spec().code);
        assert!(err.what.contains("B-MISSING"));
    }
}
