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
