//! Determinism: BitwisePortable
//! Headframe drill-and-blast kernel (`fmine-blast`, Layer K2, plan §16.3 & §16.11 `GB-18`):
//! - `fragmentation`: Kuz-Ram (`19/30` exponent), Swebrec fines-tail PSD, and image fines-bias cards.
//! - `movement`: `GB-18` blast-movement monitoring value and BMM dig-polygon translation + mixing.
//! - `vibration`: log-log site-law PPV regression, receptor charge-per-delay limit, and flyrock records.
//! - `mwd`: Teale rotary MWD specific-energy-of-drilling → UCS proxy card and UG round tracking.

/// Phantom dimension marker for fragment/hole size in millimetres (`mm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Millimetres;
/// Phantom dimension marker for fragment size in centimetres (`cm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Centimetres;
/// Phantom dimension marker for cross-sectional or profile area (`m²`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AreaM2;
/// Phantom dimension marker for explosive mass in kilograms (`kg`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MassKg;
/// Phantom dimension marker for powder factor (`kg/m³`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowderFactor;
/// Phantom dimension marker for dry rock bulk density (`t/m³`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DryDensity;
/// Phantom dimension marker for metal grade in grams per tonne (`g/t`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GramsPerTonne;
/// Phantom dimension marker for a bounded or unbounded dimensionless ratio/fraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fraction;
/// Phantom dimension marker for monetary amount in US dollars (`USD`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usd;
/// Phantom dimension marker for metal price (`USD/ozt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsdPerOz;
/// Phantom dimension marker for unit processing cost (`USD/t`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsdPerTonne;
/// Phantom dimension marker for pull-down thrust force (`kN`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kilonewtons;
/// Phantom dimension marker for drill rotary speed (`RPM`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rpm;
/// Phantom dimension marker for drill rotary torque (`kN·m`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KilonewtonMetres;
/// Phantom dimension marker for penetration rate (`m/min`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetresPerMin;
/// Phantom dimension marker for stress / specific energy (`MPa`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Megapascals;
/// Phantom dimension marker for peak particle velocity (`mm/s`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MmPerSec;

pub mod fragmentation;
pub mod movement;
pub mod mwd;
pub mod vibration;
