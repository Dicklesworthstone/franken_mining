# CONTRACT.md — `fmine-blast`

## 1. Purpose
Headframe drill-and-blast kernel crate implementing Kuz-Ram (`19/30` exponent) and Swebrec fines-tail fragmentation cards (`fragmentation`), `GB-18` blast-movement dig-polygon shift and mixing-dilution economics (`movement`), site-law PPV vibration regression and flyrock exclusion records (`vibration`), and MWD specific-energy-of-drilling (SED) to UCS proxy correlation cards plus underground round advance/overbreak tracking (`mwd`) (plan §16.3, §16.11).

- **Crate:** `fmine-blast`
- **Layer:** K2
- **Subsystem:** Headframe
- **LOC budget:** 15,000 planned / 17,000 ceiling
- **Allowed Module Families:** `["fragmentation", "movement", "vibration", "mwd"]`

## 2. Inputs
- Blast design parameters (burden, spacing, hole diameter, bench height, charge mass `Q`, powder factor `K`, explosive `RWS`, rock factor `A`, Swebrec `x_max` and undulation `b`, camera fines cutoff).
- Ore/waste geometry, horizontal BMM heave vectors, recovery, metal price, processing cost, shift-recoverable fraction, mixing kernel width, and BMM monitoring cost (`GB-18`).
- Paired blast-monitoring distance `D`, charge-per-delay `W`, and measured peak particle velocity `PPV` observations, receptor limit, exceedance multiplier, and flyrock policy parameters.
- Rotary MWD telemetry (thrust `F`, RPM `N`, torque `T`, bit area `A`, penetration rate `ROP`, rig/bit hierarchical bias) and underground round design vs surveyed advance/profile.
- Dependencies: `fmine-core`, `fmine-units`, `fmine-time`, `fmine-evidence`, `fmine-claim`, `fmine-numerics`, `fmine-calib` (downward-only `K2 → K0/S0`, zero I/O, zero bare `f64` parameters, return types, or public struct/enum fields via `fmine_units::Qty` per `L-6` and `INV-001`, zero OT write paths per `INV-011`).

## 3. Outputs
- `KuzRamReport`, `SwebrecCurveReport`, and `ImageFinesBiasReport`.
- `BlastMovementValueReport` (`GB-18`), `ShiftedDigPolygonReport` (explicitly separating translation recovery from irrecoverable mixing dilution).
- `PpvSiteLawReport`, `ChargeDelayLimitReport`, and `FlyrockExclusionReport` (permanently carrying `zone_cleared = false`).
- `MwdHardnessProxyReport` and `DevelopmentRoundReport`.
- All outputs permanently carry `execution_authorized = false` and `regulatory_compliance_claim = false` (`INV-002`, `INV-011`), and never emit the word `"safe"`.

## 4. Invariants
- **Exact Kuz-Ram exponent (plan §16.3, Appendix G row 6):** Uses `19/30` (`(115 / RWS)^(19/30)`), never `19/20`.
- **Exact Swebrec calibration point:** `P(x50) = 0.5` identically, monotone in `x ∈ (0, x_max)`, with closed-form inverse quantiles (`P20`, `P50`, `P80`).
- **Mixing separation (`§16.3`, `GB-18`):** Polygon translation recovers only the declared shift-recoverable share; mixing dilution is reported separately and never claimed fully recoverable.
- **No zone clearance (`§16.3`, `INV-002`, `INV-011`):** `zone_cleared`, `execution_authorized`, and `regulatory_compliance_claim` are permanently `false`.

## 5. Refusals
- `FMINE-REF-109` (`OutsidePhysicalDomain109`): non-positive/non-finite geometry, explosive parameters, `x >= x_max`, `x50 >= x_max`, insufficient or degenerate PPV regression points (`< 3` or zero variance in `ln(D / sqrt(W))`), or invalid fractions outside `[0, 1]`.

## 6. Determinism class
`BitwisePortable` (plan §29.2): uses exclusively `fmine_core::det::{exp, ln, sqrt}` and deterministic BLAKE3 framing.

## 7. Evidence class of outputs
Modelled uncalibrated (`EvidenceClass::ModelledUncalibrated`) until linked to site calibration records (`INV-006`). Image fragmentation explicitly records fines under-counting bias.

## 8. Validity domain
- Open-pit bench blasting fragmentation (Kuz-Ram/Swebrec), uniform/layered BMM horizontal shift and edge mixing (`GB-18`), far-field scaled-distance PPV attenuation, rotary MWD Teale specific energy, and underground development round geometry.

## 9. Oracles
- Kuz-Ram `19/30` analytical identity and Swebrec exact `P(x50) = 0.5` + round-trip inverse `P(x_q) = q`.
- `GB-18` Carlin-scale 40 m × 100 m × 10 m bench ore blast (`108,000 t`, `8,100 t` per edge, `-$876.5k` ore loss, `-$107.9k` dilution, `~$590.6k` recoverable vs `$15k` BMM cost, flip at `< 0.5 m` movement).
- Exact noiseless PPV site-law parameter recovery (`k`, `β`, `W_max`).

## 10. Known gaps
- Full 3D muckpile discrete-element heave simulation and stochastic drill-deviation ray-tracing belong to later Headframe slices (3D LiDAR/CMS stope overbreak/underbreak solid depletion & swell conservation via `fmine-geom::volcert` now live in `fmine-ops::depletion`, `NB-23.2`).

## 11. Public API
- `fragmentation::{KuzRamInput, KuzRamReport, SwebrecInput, SwebrecCurveReport, ImageFinesBiasInput, ImageFinesBiasReport, evaluate_kuz_ram, evaluate_swebrec, evaluate_image_fines_bias}`
- `movement::{BlastMovementValueInput, BlastMovementValueReport, Vertex2D, DigPolygonShiftInput, ShiftedDigPolygonReport, evaluate_gb18_blast_movement_value, shift_dig_polygon}`
- `vibration::{PpvObservation, PpvSiteLawInput, PpvSiteLawReport, ChargeLimitInput, ChargeDelayLimitReport, FlyrockExclusionInput, FlyrockExclusionReport, fit_ppv_site_law, evaluate_charge_delay_limit, evaluate_flyrock_exclusion}`
- `mwd::{MwdHardnessInput, MwdHardnessProxyReport, DevelopmentRoundInput, DevelopmentRoundReport, evaluate_mwd_hardness_proxy, evaluate_development_round}`

## 12. Proof obligations
- Kuz-Ram `19/30` vs `19/20` regression, Swebrec fines tail & quantile round-trip, `GB-18` exact ore-loss/dilution/VOI & `< 0.5 m` flip, PPV log-log OLS recovery & charge-per-delay limit, flyrock non-clearance, and MWD SED → UCS hierarchical rig bias: `tests/blast_kernel.rs`.
