//! Determinism: BitwisePortable
//! Freeboard tailings & closure kernel (`fmine-tailings`, Layer K2, plan §18; `BD-247`, `BD-304`, `BD-318`):
//! - `gistm`: GISTM facility × requirement evidence matrix (`GATE-FREE-01`, `RISK-29` `Draft`
//!   document capping, nullable `ConsequenceClass`, zero compliance claims `INV-002`).
//! - `closure`: three distinct closure measurands side by side (`RegulatorBond`,
//!   `IfrsProvisionIas37`, `StochasticClosureEstimate`; Carlin `E188`, Pueblo Viejo `E271`),
//!   hazardous-inventory completeness guard `G-FREE-11` (Veladero flasked Hg `E285`), and
//!   tailings volumetric capacity runway.
//! - `codisposal`: rate-of-rise excess pore-pressure ratio `B_bar_k = Δu_k / Δσ_v,k` TARP
//!   (`FMINE-REF-404` on stale/missing piezometers) and Pueblo Viejo Naranjo sub-aqueous PAG
//!   waste co-disposal storage balance (`E667`, `>= 10 m` tailings submergence cover).

/// Phantom dimension marker for monetary amounts in USD millions (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsdMillions;

/// Phantom dimension marker for unit volumetric cost or shadow price in USD / m^3 (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsdPerM3;

/// Phantom dimension marker for settled dry tailings density in t / m^3 (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DryDensity;

/// Phantom dimension marker for duration or calendar-year runway in years (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Years;

/// Phantom dimension marker for annual dry tailings mass rate in Mt / yr (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MassRateMtPerYr;

/// Phantom dimension marker for annual tailings volume rate in Mm^3 / yr (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeRateMm3PerYr;

/// Phantom dimension marker for aqueous concentration in mg / L (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MgPerLitre;

/// Phantom dimension marker for volumetric water flow rate in m^3 / day (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CubicMetresPerDay;

/// Phantom dimension marker for pore-water pressure or stress increment in kPa (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PressureKpa;

/// Phantom dimension marker for bulk unit weight in kN / m^3 (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitWeightKnM3;

/// Phantom dimension marker for plan-view impoundment area in Mm^2 = km^2 (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AreaMm2;

/// Phantom dimension marker for slope FoS pore-pressure sensitivity in 1 / kPa (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FosPerKpa;

/// Phantom dimension marker for slope Factor of Safety or linearized delta FoS (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactorOfSafety;

pub mod closure;
pub mod codisposal;
pub mod commitments;
pub mod facility;
pub mod gistm;
pub mod water;
