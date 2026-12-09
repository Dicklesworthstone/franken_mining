//! Determinism: BitwisePortable
//! Pushback planning kernel (`fmine-plan`, Layer K3, plan §15.6; `BD-306`, `BD-319`):
//! - `blend`: registered blend-window forms (`PerBlockLinearizedPenalty` vs `HardScheduleCap`),
//!   deleterious-attribute-carrying dilution (`TRUG`), and Carlin two-sided refractory windows.
//! - `cutoff`: fixed-point cut-off with grade-dependent `R(g)` (`E182–E184`) and Lane's cut-offs.
//! - `refractory`: Four Corners affine `(g, As)` recovery (`Table 13-16`), Goldstrike autoclave
//!   alkaline/acidic campaign DP (`Tables 13-9..13-14`), and 2nd-order Jensen curvature correction
//!   (`Table 13-12`).
//! - `routes`: Pueblo Viejo `Table 15-4` quartic sulfur cost (`G-UNIT-4`), dynamic Direct POX vs
//!   Flotation+POX route-split LP, and inter-complex haulage/JV shadow-tolling arcs (`E658`, `E663`).
//! - `stochastic`: Multi-realization stochastic LOM evaluation computing `EEV`, `RP`, `WS`,
//!   Value of the Stochastic Solution (`VSS`) with paired 95% CIs, and `EVPI` (`BD-270`).

pub mod blend;
pub mod cutoff;
pub mod refractory;
pub mod routes;
pub mod stochastic;

/// Zero-sized percentage dimension marker (`wt%` or `%`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Percent;

/// Zero-sized parts-per-million dimension marker (`ppm`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ppm;

/// Zero-sized dimensionless fraction marker (`[0, 1]`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fraction;

/// Zero-sized grams-per-metric-tonne grade marker (`g/t`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GramsPerTonne;

/// Zero-sized troy-ounces-per-short-ton grade marker (`opt`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OuncesPerShortTon;

/// Zero-sized US-dollar monetary marker (`USD`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Usd;

/// Zero-sized USD-per-declared-mass-unit marker (`USD/t` or `USD/st` per `MassBasis`, L-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UsdPerMassUnit;

/// Zero-sized USD-per-metric-tonne unit cost/margin marker (`USD/t`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UsdPerTonne;

/// Zero-sized USD-per-short-ton unit cost marker (`USD/st`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UsdPerShortTon;

/// Zero-sized USD-per-tonne-per-percent penalty/credit slope marker (`USD/(t·%CO3)`, L-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UsdPerTonnePerPct;

/// Zero-sized USD-per-troy-ounce metal price/cost marker (`USD/oz`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UsdPerOz;

/// Zero-sized annual monetary flow marker (`USD/yr`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UsdPerYear;

/// Zero-sized annual rate marker (`1/yr`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RatePerYear;

/// Zero-sized annual mass throughput marker (`t/yr`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TonnesPerYear;

/// Zero-sized annual metal-ounce throughput marker (`oz/yr`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OuncesPerYear;

/// Zero-sized power tariff marker (`USD/kWh`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UsdPerKwh;

/// Zero-sized specific energy marker (`kWh/t`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KwhPerTonne;

/// Zero-sized haulage distance marker (`km`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Kilometres;

/// Zero-sized haulage unit-cost rate marker (`USD/(t·km)`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UsdPerTonneKm;
