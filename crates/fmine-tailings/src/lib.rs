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

pub mod closure;
pub mod codisposal;
pub mod commitments;
pub mod facility;
pub mod gistm;
pub mod water;
