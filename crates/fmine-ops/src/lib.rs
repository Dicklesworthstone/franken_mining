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
pub mod energy;
pub mod haul;
pub mod hoist;
