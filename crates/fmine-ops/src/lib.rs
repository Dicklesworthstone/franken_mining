//! Determinism: BitwisePortable
//! Headframe operations-twin kernel (`fmine-ops`, Layer K3, plan §16; `BD-307`, `BD-320`):
//! - `ahs`: Komatsu FrontRunner safety-bubble kinematics, Pollaczek–Khinchine / Lee–Longton
//!   analytic bounds, and closed-loop intersection-token + LV geo-fence DES (`E619`, `GB-40`).
//! - `asbuilt`: as-built DTM survey epochs, surface-to-surface cut/fill volumes with interval
//!   enclosures, watertight closed-mesh divergence-theorem volume, and uncertain swell/bulking
//!   (`BD-254`, plan §16.2).
//! - `backfill`: non-monotone `FillStrength(t)` cure + sulphate-attack degradation (`E233–E234`),
//!   `G-HEAD-7` uncured/degraded fill refusal (`FMINE-REF-504`), `DilutionMatrix` (`E235`), and
//!   `G-HEAD-5` reactive-ground ANFO refusal (`FMINE-REF-401`).
//! - `energy`: `EnergyEnvelope` piecewise-linear active/reactive (`MW / MVAr`) power stack &
//!   curtailment co-optimizer (Lumwana `E668` + Kibali `E669`).
//! - `haul`: load-and-haul closed-loop Philox DES, `GB-17` Match Factor vs finite-source M/M/c//N
//!   queueing bounds, `G-HEAD-2` GMG calendar-time OEE guard, and `GATE-HEAD-02` calibration
//!   (`BD-255`, plan §16.4, §16.11).
//! - `hoist`: shaft hoisting availability/utilisation/fill-factor decomposition (`E231–E232`),
//!   upgrade-dependency flagging, and jurisdiction-separate `adopted_standard` ventilation (`E237–E238`).

pub mod ahs;
pub mod asbuilt;
pub mod backfill;
pub mod depletion;
pub mod energy;
pub mod haul;
pub mod hoist;
pub mod ventilation;

/// Zero-sized velocity marker (`m/s`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MetresPerSec;

/// Zero-sized acceleration/deceleration marker (`m/s^2`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MetresPerSec2;

/// Zero-sized duration marker (`seconds`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Seconds;

/// Zero-sized duration marker (`minutes`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Minutes;

/// Zero-sized duration marker (`hours`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hours;

/// Zero-sized duration marker (`days`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Days;

/// Zero-sized event arrival rate marker (`1/min`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RatePerMin;

/// Zero-sized cycle/load rate marker (`1/hr`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RatePerHour;

/// Zero-sized dimensionless fraction/ratio marker (`[0, 1]` or relative change, L-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fraction;

/// Zero-sized percentage marker (`%`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Percent;

/// Zero-sized annual mass throughput marker (`Mt/yr`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MegatonnesPerYear;

/// Zero-sized surface area marker (`m^2`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AreaM2;

/// Zero-sized loose/bulked volume marker (`LCM`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LooseVolume;

/// Zero-sized in-situ bank volume marker (`BCM`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BankVolume;

/// Zero-sized dry bank density marker (`t/bcm`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BankDensity;

/// Zero-sized loose dry density marker (`t/lcm`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LooseDensity;

/// Zero-sized compressive stress/strength marker (`MPa`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Megapascals;

/// Zero-sized temperature marker (`deg C`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Celsius;

/// Zero-sized active electric power marker (`MW`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Megawatts;

/// Zero-sized electric/mechanical power marker (`kW`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Kilowatts;

/// Zero-sized reactive electric power marker (`MVAr`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Megavars;

/// Zero-sized apparent electric power marker (`MVA`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MegavoltAmps;

/// Zero-sized electrical energy marker (`MWh`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MegawattHours;

/// Zero-sized US-dollar monetary marker (`USD`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Usd;

/// Zero-sized marginal power cost marker (`USD/MWh`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UsdPerMwh;

/// Zero-sized emissions intensity marker (`kg CO2e / MWh`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KgPerMwh;

/// Zero-sized volumetric airflow marker (`m^3/s`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AirflowM3PerSec;

/// Zero-sized diesel-dilution ventilation rate marker (`(m^3/s)/kW`, L-6 typed quantity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AirflowPerKw;

/// Zero-sized Atkinson airway resistance marker (`N·s^2 / m^8` = `Pa·s^2 / m^6`, L-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AtkinsonResistance;

/// Zero-sized gauge/differential air pressure marker (`Pa`, L-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PressurePa;

/// Zero-sized linear fan-curve slope marker (`Pa / (m^3/s)`, L-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FanLinearSlope;

/// Zero-sized quadratic fan-curve curvature marker (`Pa / (m^3/s)^2`, L-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FanQuadraticCoeff;

/// Zero-sized ventilation co-content energy functional marker (`W` = `Pa·m^3/s`, L-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CoContentWatts;

/// Zero-sized airway flow-to-resistance sensitivity marker (`(m^3/s) / (Pa·s^2/m^6)`, L-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FlowResistanceSens;
