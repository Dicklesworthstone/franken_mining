# CONTRACT.md — `fmine-geotech`

## 1. Purpose
Highwall geotechnical kernel crate implementing rock-mass classification and empirical strength cards (`cards`), site-registered Design Acceptance Criteria policy evaluation (`policy`), 2D limit-equilibrium slope stability with exact implicit pore-pressure sensitivity Jacobian $\mathbf{J}_u = [\partial \text{FoS}_s / \partial u_k]$ (`lem`), and the three-valued TARP + coupled VWP/radar inverse-velocity hazard automaton (`tarp`) (`BD-248`, `BD-305`, `BD-318`, plan §14).

- **Crate:** `fmine-geotech`
- **Layer:** K2
- **Subsystem:** Highwall
- **LOC budget:** 22,000 planned / 25,000 ceiling
- **Allowed Module Families:** `["cards", "policy", "lem", "tarp"]`

## 2. Inputs
- Typed rock-mass card inputs (`StrengthCardInput`, `QCardInput`, `UcsFromIs50Input`, `ModelCurrencyInput`) with explicit `WaterBasis`, `ExcavationDomain`, calibration status, and review timestamps.
- Site acceptance policy data (`HighwallAcceptancePolicy` with `dac_basis ∈ {FoS, PoF, FoSAndPoF}` and nullable `pof_threshold`) plus sector stability evidence (`SectorStabilityInput`).
- 2D slice geometry, Mohr–Coulomb strength, explicit `PorePressureProvenance`, and piezometer interpolation weights (`LemSectionInput`, `SliceSpec`).
- TARP policy thresholds, instrument observations with staleness bounds, antecedent rainfall windows (`E394`, `E395`), and coupled VWP + radar inverse-velocity series (`TarpEvaluationInput`, `CoupledHazardInput`).
- Dependencies: `fmine-core`, `fmine-units`, `fmine-time`, `fmine-evidence`, `fmine-claim`, `fmine-numerics`, `fmine-calib` (downward-only `K2 → K0/S0`, zero I/O, zero bare `f64` parameters in `pub fn` signatures per `L-6`).

## 3. Outputs
- Typed card evaluations (`QCardReport`, `UcsFromIs50Report`, `ModelCurrencyReport`) retaining ordinal `NonAdditive` additivity and explicit `EvidenceClass`.
- `AcceptanceEvaluationReport` reporting pass/margin on the site's declared `dac_basis`, showing calibrated PoF beside FoS-only criteria as evidence only, or suppressing uncalibrated PoF to an explicit UU flip margin (`G-HIGH-2`).
- `LemSolveReport` carrying converged `FoS` (Bishop simplified, Janbu simplified, Fellenius, or exact planar), exact implicit pore-pressure sensitivity Jacobian $\mathbf{J}_u$, linearized VWP delta propagation (`requires_full_resolve` when $|\Delta\text{FoS}| > 0.02$), and drain-hole/piezometer VOI rankings $|J_{u,k}| \cdot \sigma_{u,k}$.
- `TarpEvaluationReport` and `CoupledHazardReport` emitting three-valued `TarpState ∈ {NotTriggered, Triggered, Indeterminate}`, `OB-TARP` obligations, and registered hydro-mechanical precursor alerts. All outputs permanently carry `geotechnical_signoff = false`, `regulatory_compliance_claim = false`, and `execution_authorized = false` (`INV-002`).

## 4. Invariants
- **Water counted once (`BD-305`, `E392`):** An LEM run with explicit pore pressure accepts only `WaterBasis::DryNormalised` (`Jw = 1.0`) strength cards; `WaterBasis::AsLogged` or non-unit `Jw` refuses with `FMINE-REF-105` (`"water double-counted"`).
- **Planar-slide metamorphic invariant (`GATE-HIGH-01`, `E393`):** On any single planar slip surface, Bishop simplified, Janbu simplified, and exact closed-form planar agree to `< 1e-10` with $\text{FoS} = (c' A + (W \cos\alpha - U)\tan\phi')/(W \sin\alpha)$.
- **Implicit sensitivity exactness (`BD-318`, §14.5):** Analytical Bishop $\mathbf{J}_u$ includes the implicit $m_\alpha(F)$ denominator term and matches central finite differences to `< 1e-6` relative.
- **Three-valued TARP safety (`PO-HIGH-1`, `GATE-HIGH-02`, `G-HIGH-5`):** Stale, missing, or conflicted instruments evaluate to `TarpState::Indeterminate` and escalate notifications and `OB-TARP` obligations identically to `Triggered`; `Indeterminate` never maps silently to `NotTriggered`.
- **No sign-off / no "safe" language (`INV-002`, `NONGOAL-007`):** FrankenMining supplies evidence for the geotechnical engineer; it never signs a slope or declares an excavation safe.

## 5. Refusals
- `FMINE-REF-105` (`BasisMismatch105`): water double-counted in LEM when index-derived strength is not `DryNormalised`.
- `FMINE-REF-109` (`OutsidePhysicalDomain109`): non-finite or physically invalid slice weights, angles, friction angles, cohesion, or staleness bounds.
- `FMINE-REF-202` (`NotObservable202`): `G-HIGH-1` missing pore-pressure provenance on slope FoS/PoF request.
- `FMINE-REF-203` (`OutsideAoa203`): `G-HIGH-3` card evaluated outside its validity domain (e.g., tunnel-support `Q` applied to open-pit slopes without site calibration, or `Is50` outside domain bounds).
- `FMINE-REF-205` (`CalibrationRequired205`): `G-HIGH-4` inverse-velocity time-of-failure forecast requested without a calibration track record.
- `FMINE-REF-207` (`NumericalCertificateFailed207`): LEM fixed-point iteration failed to converge or encountered non-positive $m_\alpha$.
- `FMINE-REF-404` (`StaleTsfInstrumentation404`): `G-HIGH-5` stale or missing instrument telemetry when evaluating TARP / coupled hazard.

## 6. Determinism class
`BitwisePortable` (plan §29.2): all trigonometric and transcendental evaluations use `fmine_core::det::*`, fixed-order slice/node reductions, and deterministic BLAKE3 digest framing (`Encoder::new_frame`).

## 7. Evidence class of outputs
Modelled uncalibrated (`EvidenceClass::ModelledUncalibrated`) or `EvidenceClass::Assumed` (e.g., textbook `UCS(Is50)` prior $k \approx 20$), never `Measured`; empirical calibration requires registered prospective scoring (`INV-006`).

## 8. Validity domain
- 2D rigid-slice limit equilibrium (circular or planar slip surfaces with valid $m_\alpha > 0.2$ and non-zero driving moment).
- Rock-mass empirical cards strictly within their registered validity boxes (`Q` tunnel support unless site-calibrated; `UCS(Is50)` within domain `Is50` bounds).
- Inverse-velocity trend forecasts strictly as scored hypotheses with explicit calibration records, never deterministic failure clocks (`G-HIGH-4`).

## 9. Oracles
- Exact planar-slide analytical identity (`GATE-HIGH-01`, `E393`), central finite-difference verification of implicit Bishop $\mathbf{J}_u$ to `< 1e-6` relative (`BD-318`), and exhaustive synthetic three-valued TARP truth-table / scenario suite (`GATE-HIGH-02`, `PO-HIGH-1`).

## 10. Known gaps
- 3D stereographic kinematic Monte Carlo, Spencer / Morgenstern–Price full interslice-force iteration, and ACADS benchmark suite fixtures follow in subsequent Highwall slices.

## 11. Public API
- `cards::{WaterBasis, ExcavationDomain, StrengthCardInput, QCardInput, QCardReport, UcsFromIs50Input, UcsFromIs50Report, ModelCurrencyInput, ModelCurrencyStatus, ModelCurrencyReport, lint_water_basis_for_lem, evaluate_q_card, evaluate_ucs_from_is50, evaluate_model_currency}`
- `policy::{DacBasis, HighwallAcceptancePolicy, SectorStabilityInput, AcceptanceVerdict, AcceptanceEvaluationReport, evaluate_acceptance_policy}`
- `lem::{PorePressureProvenance, LemMethod, SliceSpec, LemSectionInput, LemSolveReport, VwpDeltaInput, VwpDeltaPropagation, PiezometerUncertainty, DrainVoiRank, solve_lem_section, solve_planar_closed_form, propagate_vwp_deltas, rank_drain_and_piezometer_voi}`
- `tarp::{TarpState, TarpLevel, StreamReadingState, TarpStreamObservation, AntecedentRainfallObservation, CreepDecelerationClaim, TarpEvaluationInput, TarpObligation, TarpEvaluationReport, CalibrationTrackRecord, RadarVelocityPoint, CoupledHazardInput, CoupledHazardState, CoupledHazardReport, evaluate_tarp, evaluate_coupled_vwp_radar_hazard}`

## 12. Proof obligations
- `PO-HIGH-1` / `GATE-HIGH-02` (three-valued TARP automaton, stale/missing/conflicted -> `Indeterminate` escalates like `Triggered`, antecedent rainfall triggers, anti-Vaiont deceleration guard): `tarp::tests::*`, `tests/wp18_highwall.rs`.
- `GATE-HIGH-01` metamorphic planar-slide invariant & `BD-305` card/policy rules (water double-count lint, Q floor & open-pit `OutsideAoa203`, `UCS(Is50)` assumed prior, `dac_basis` & `G-HIGH-2`): `cards::tests::*`, `policy::tests::*`, `lem::tests::*`, `tests/wp18_highwall.rs`.
- `BD-318` (implicit Bishop $\mathbf{J}_u$ matches central finite differences to `< 1e-6` relative, VWP delta `|ΔFoS| > 0.02` trigger, drain VOI ranking, joint VWP + radar inverse-velocity hazard automaton & `G-HIGH-4`): `lem::tests::*`, `tarp::tests::*`, `tests/wp18_highwall.rs`.
