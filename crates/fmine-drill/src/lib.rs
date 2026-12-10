//! Corebox drillhole records on the authority ledger (`BD-163`, plan §12.1) and their desurvey (`BD-164`, §12.2).
//! Determinism: BitwisePortable (integer, byte and ordered-map operations; desurvey uses IEEE-754 arithmetic and
//! `fmine_core::det` trigonometry only).
//!
//! [`records`] defines the thirteen record types (collar, survey, interval, sample, dispatch, assay result, QC
//! insertion, lab certificate, sample loss, twin pair, twin acceptance, sample discard, batch flag), the checks
//! each must pass alone and their canonical bytes. [`store`] writes them to a ledger cell, where a correction
//! supersedes the version before it and every version stays readable, and runs the commit-time law that refuses a
//! record naming one that is not recorded. [`desurvey`] turns a collar and its survey stations into a
//! minimum-curvature trace, and [`survey_error`] propagates their stated accuracies under declared error terms to a
//! positional covariance at any depth. [`join`] finds the overlapping from/to spans of two interval sets, hole by
//! hole. [`composite`] cuts domain runs into length- or mass-weighted composites that conserve their inputs.
//! [`lab`] folds the cell's batches into `OB-LAB` obligations: every dispatched sample resolves to a received
//! result or a declared loss. [`twin`] measures a twin pair on the desurveyed traces, compares its matched grades,
//! guards twin-derived corrections (`G-TWIN`) and runs the RC smearing monitor. [`checks`] runs the campaign data
//! checks: recovery–grade bias, data-generation comparison, in/out survey runs, collar against DTM, `qaqc_regime`
//! per campaign, and the selection of `CommittedFlagged` results with their re-assay state.
//! [`qaqc`] evaluates fixed CRM batches on declared SD bases, CANMET and a conditional bias interval.

pub mod checks;
pub mod composite;
pub mod desurvey;
pub mod embargo;
pub mod join;
pub mod lab;
pub mod qaqc;
pub mod records;
mod stats;
pub mod store;
pub mod survey_error;
pub mod twin;

/// Phantom marker for angular measurements and uncertainties in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Degrees;

/// Phantom marker for core recovery percentage (`>= 0`, may exceed 100%).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryPercent;

/// Phantom marker for sample mass in grams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grams;

/// Phantom marker for dimensionless assay or CRM mass fraction in `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MassFraction;

/// Phantom marker for a dimensionless component of a unit direction vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitComponent;

/// Phantom marker for positional covariance or projected variance in square metres (`m²`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetresSquared;

/// Phantom marker for an ISCWSA error-term variance share in `(0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VarianceShare;

/// Phantom marker for a composited quantity value bound in the caller's declared unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompositeValue;

/// Phantom marker for a composite weight (sampled length in mm or sampled mass in kg).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompositeWeight;

/// Phantom marker for a dimensionless relative conservation error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelativeError;

/// Phantom marker for a CRM concentration, SD, bias, or limit in one caller-declared unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Concentration;

/// Phantom marker for a dimensionless sigma-limit multiplier (`k`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SigmaMultiple;

/// Phantom marker for a dimensionless probability, significance level, or confidence level in `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probability;

/// Phantom marker for a dimensionless test statistic (`t`, `z`, or critical value).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TestStatistic;

/// Phantom marker for a drill-interval grade or grade difference in one caller-declared unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GradeValue;

/// Phantom marker for a dimensionless percentage (e.g., `CV_AVR%`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Percent;

/// Phantom marker for a dimensionless reduced-major-axis slope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RmaSlope;

/// Phantom marker for a dimensionless rank correlation coefficient (`rho` in `[-1, 1]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Correlation;

/// Phantom marker for a dimensionless discrepancy-to-limit ratio (`|diff| / (k * sigma)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitRatio;

/// Phantom marker for dry bulk density in tonnes per cubic metre (`t/m³`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DryBulkDensity;

/// Phantom marker for bulk density in tonnes per cubic metre (`t/m³`), paired with an explicit
/// `DensityBasis` (`Wet` or `Dry`; `INV-014`, `FMINE-REF-105`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BulkDensity;

/// Phantom marker for comminution work index (`BWi` or `RWi`) in kilowatt-hours per tonne (`kWh/t`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkIndex;

/// Phantom marker for JK drop-weight breakage impact parameter `A × b` (dimensionless).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImpactParameter;

/// Phantom marker for non-additive geotechnical rock-mass indices (`Q`-system, `RMR`; `FMINE-REF-103`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RockMassIndex;

/// Phantom marker for Rock Quality Designation (`RQD`) percentage in `[0, 100]` (`FMINE-REF-103`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RqdPercent;

#[cfg(test)]
#[path = "../tests/common/fixtures.rs"]
mod fixtures;
