//! Determinism: BitwisePortable
//! Headframe operations-twin kernel (`fmine-ops`, Layer K3, plan §16; `BD-307`, `BD-320`):
//! - `ahs`: Komatsu FrontRunner safety-bubble kinematics, Pollaczek–Khinchine / Lee–Longton
//!   analytic bounds, and closed-loop intersection-token + LV geo-fence DES (`E619`, `GB-40`).
//! - `backfill`: non-monotone `FillStrength(t)` cure + sulphate-attack degradation (`E233–E234`),
//!   `G-HEAD-7` uncured/degraded fill refusal (`FMINE-REF-504`), `DilutionMatrix` (`E235`), and
//!   `G-HEAD-5` reactive-ground ANFO refusal (`FMINE-REF-401`).
//! - `hoist`: shaft hoisting availability/utilisation/fill-factor decomposition (`E231–E232`),
//!   upgrade-dependency flagging, and jurisdiction-separate `adopted_standard` ventilation (`E237–E238`).
//! - `energy`: `EnergyEnvelope` piecewise-linear active/reactive (`MW / MVAr`) power stack &
//!   curtailment co-optimizer (Lumwana `E668` + Kibali `E669`).

pub mod ahs;
pub mod backfill;
pub mod energy;
pub mod hoist;
