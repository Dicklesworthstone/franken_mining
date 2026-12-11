# CONTRACT.md — `fmine-ops`

## 1. Purpose
Headframe operations-twin kernel crate implementing non-monotone paste backfill strength curves, `G-HEAD-7` uncured/degraded fill blast-plan refusal (`FMINE-REF-504`), `G-HEAD-5` reactive-ground ANFO refusal (`FMINE-REF-401`), and `DilutionMatrix` (`backfill`); shaft hoist factor decomposition, upgrade dependency checks, and jurisdiction-vs-`adopted_standard` ventilation requirements (`hoist`); and the `EnergyEnvelope` piecewise-linear active/reactive power curtailment co-optimizer (`energy`) (`BD-307`, `BD-320`, plan §16).

- **Crate:** `fmine-ops`
- **Layer:** K3
- **Subsystem:** Headframe
- **LOC budget:** 35,000 planned / 40,000 ceiling
- **Allowed Module Families:** `["ahs", "asbuilt", "backfill", "depletion", "energy", "haul", "hoist", "ventilation"]`

## 2. Inputs
- Non-monotone paste/CRF `FillStrength(t)` cure-and-degradation curves (`E233`, `E234`), cylinder/binder QA state, stope exposure geometry, planned `DilutionMatrix` entries (`E235`), and reactive-ground classification + ground temperature (`SecondaryStopeBlastInput`, `ReactiveGroundInput`).
- Separate hoist capacity factors (`skip_payload`, `cycle_time`, `availability`, `utilisation`, `fill_factor`, `E231–E232`), planned underground tonnage demand, and ventilation `jurisdiction` + `adopted_standard` + diesel dilution basis (`E237–E238`).
- Piecewise-linear supply tiers (hydro, solar, grid/SAPP import, BESS, diesel) plus active/reactive demand (`MW / MVAr`), STATCOM/capacitor compensation, and BESS spinning-reserve rules (`EnergyEnvelopeInput`, Lumwana `E668`, Kibali `E669`).
- Dependencies: `fmine-core`, `fmine-units`, `fmine-time`, `fmine-evidence`, `fmine-claim`, `fmine-geom`, `fmine-numerics`, `fmine-calib` (downward-only `K3 → K0/S0`, zero I/O, zero bare `f64` parameters, return types, or public struct/enum fields via `fmine_units::Qty` per `L-6` and `INV-001`, zero OT write paths per `INV-011`).

## 3. Outputs
- `SecondaryStopeClearanceReport` (or `FMINE-REF-504` refusal), `DilutionLookupReport`, and `ReactiveGroundClearanceReport` (or `FMINE-REF-401` refusal).
- `ShaftHoistCapacityReport` (including implied effective factor and schedule upgrade dependency flag) and `VentilationEvidenceReport`.
- `EnergyEnvelopeReport` emitting merit-order tier dispatch, renewable energy share, marginal $/MWh price, reactive-power curtailment MW, apparent power MVA, and spinning-reserve generator savings. All outputs permanently carry `execution_authorized = false` and `regulatory_compliance_claim = false` (`INV-002`, `INV-011`).

## 4. Invariants
- **INV-011 / G-HEAD-1:** No write conduit to ISA-95 Levels 0–2; `execution_authorized` is permanently `false`.
- **G-HEAD-7 (`FMINE-REF-504`, `E233–E234`):** Secondary/tertiary stope blast planning is refused whenever `FillStrength(t) < UCS_design` (including late-age sulphate/pyrrhotite degradation) or cylinder/binder QA is missing or conflicted.
- **G-HEAD-5 (`FMINE-REF-401`):** ANFO/emulsion charge planning is refused whenever ground reactivity is `Unknown` or ground temperature exceeds site policy threshold.
- **Hoist factor separation (`E231–E232`):** Availability, utilisation, and fill factor are never silently merged into a single unattributed nameplate rate.
- **Energy conservation (`INV-005`):** Dispatched active MW + curtailed MW equals demanded active MW exactly; tier dispatch never exceeds tier capacity.

## 5. Refusals
- `FMINE-REF-107` (`UndeclaredUnitBasisOrTz107`): ventilation diesel dilution rate without declared unit basis (`E238`).
- `FMINE-REF-109` (`OutsidePhysicalDomain109`): invalid geometries, negative capacities, non-monotone age checkpoints, or non-finite parameters.
- DESIGN (bd-38jh): `evaluate_safety_bubble` refuses with `FMINE-REF-207` when its derived spacing overflows
  or loses a positive braking time or distance to underflow.
- `FMINE-REF-401` (`UnknownReactiveGround401`): `G-HEAD-5` unknown reactivity or over-temperature pyritic ground blocks ANFO/emulsion charge plans.
- `FMINE-REF-504` (`UncuredBackfill504`): `G-HEAD-7` adjacent paste/cemented backfill uncured, strength-degraded, or lacking validated QA blocks secondary stope blast plans.

## 6. Determinism class
`BitwisePortable` (plan §29.2): `fmine_core::det::sqrt` for apparent power MVA, deterministic merit-order sorting with tie-breaking by `tier_id`, and canonical BLAKE3 framing.

## 7. Evidence class of outputs
Modelled uncalibrated (`EvidenceClass::ModelledUncalibrated`) operational twin evidence; never regulatory compliance or physical actuation (`INV-002`, `INV-006`, `INV-011`).

## 8. Validity domain
- Underground paste/CRF cure & late-age degradation curves within attested cylinder-test bounds.
- Steady-state shaft skip hoisting, statutory ventilation dilution checks, and period-level active/reactive power merit-order dispatch.

## 9. Oracles
- Loulo 3.5% binder paste degradation (`2.65 MPa @ 56 d -> 1.10 MPa @ 112 d`, `E233`), Kibali planned paste-wall dilution (`2.0–2.5%`, `E235`), Kibali hoist effective factor (`3.97 Mt -> 3.2 Mtpa`, `0.806`, `E231–E232`), Kibali DRC/WA ventilation (`E237–E238`), Lumwana reactive-power loss (`E668`), and Kibali 3-hydro/solar/BESS/diesel stack (`E669`).

## 10. Known gaps
- Transient compressible-gas / fire-smoke ventilation advection and multi-epoch dynamic stope-ring sequencing remain outside the steady-state co-content + certified solid-depletion kernel (`NB-23.2` closed strictly convex Atkinson co-content underground ventilation with `∂Q/∂R_e` IFT sensitivity and 3D LiDAR/CMS `volcert` solid depletion).

## 11. Public API
- `ahs::{AhsSafetyBubbleInput, AhsSafetyBubbleReport, AhsTokenHaulConfig, AhsAnalyticBound, AhsDesReport, evaluate_safety_bubble, evaluate_ahs_analytic, run_ahs_token_des}`
- `asbuilt::{SurfaceDtmEpoch, SurfaceVolumeInput, SurfaceVolumeReport, Point3D, TriFace, ClosedMeshVolumeInput, ClosedMeshVolumeReport, SwellBulkingInput, SwellBulkingReport, evaluate_surface_to_surface_volume, evaluate_closed_mesh_volume, evaluate_swell_bulking_tonnes}`
- `backfill::{FillAgeStrengthPoint, FillStrengthCurve, BackfillQaState, SecondaryStopeBlastInput, SecondaryStopeClearanceReport, StopeType, SequenceStage, ExposedWallType, DilutionMatrixEntry, DilutionLookupRequest, DilutionLookupReport, GroundReactivityClass, ReactiveGroundInput, ReactiveGroundClearanceReport, evaluate_secondary_stope_blast_clearance, lookup_planned_dilution, evaluate_reactive_ground_charge_clearance}`
- `depletion::{MAX_DEPLETION_GRID_CELLS, MAX_DEPLETION_DEPTH, SurveySolidMesh, StopeDepletionInput, DepletionVolumeInterval, StopeDepletionReport, evaluate_stope_solid_depletion, build_closed_box_solid}`
- `energy::{PowerTierKind, PowerSupplyTier, EnergyEnvelopeInput, DispatchedTierRow, EnergyEnvelopeReport, evaluate_energy_envelope}`
- `haul::{OeeTimeBasis, GmgTimeUsageInput, GmgTimeUsageReport, LoadHaulFleetConfig, FleetQueueBoundsReport, LoadHaulDesReport, GateHead02CalibrationInput, GateHead02CalibrationReport, evaluate_gmg_time_usage, evaluate_fleet_queue_bounds, run_load_and_haul_des, evaluate_gate_head_02_calibration}`
- `hoist::{ShaftHoistCapacityInput, ShaftHoistCapacityReport, VentilationRequirementInput, VentilationEvidenceReport, evaluate_shaft_hoist_capacity, evaluate_ventilation_evidence}`
- `ventilation::{MAX_VENT_NODES, MAX_VENT_BRANCHES, MAX_VENT_ITERATIONS, FanCurvePoint, FanCurve, AirwayBranch, NodeExternalFlow, VentilationNetworkInput, AirwayFlowReport, VentilationNetworkReport, solve_ventilation_network}`

## 12. Proof obligations
- `BD-254` (DTM surface-to-surface cut/fill volumes with correlated interval enclosures, watertight closed-mesh divergence-theorem known-answer volumes & open-mesh refusal, and uncertain swell/bulking conversion): `tests/wp20_headframe.rs`.
- `BD-255` / `GATE-HEAD-02` (`GB-17` Match Factor vs finite-source M/M/c//N queue bounds at `N=10`/`N=12`, DES sandwich between deterministic ceiling & exponential floor, `G-HEAD-2` `LoadingTime`/`Undeclared` OEE refusals, and `GATE-HEAD-02` shift-production calibration): `tests/wp20_headframe.rs`.
- `BD-307` (Kibali hoist factor decomposition `0.806` & upgrade dependency `E231–E232`, non-monotone Loulo `FillStrength(t)` `E233`, Kibali `DilutionMatrix` `E235`, DRC/WA `adopted_standard` ventilation `E237–E238`): `tests/wp20_headframe.rs`.
- `BD-320` (Carlin & Cortez Komatsu FrontRunner safety-bubble kinematics + intersection-token & LV geo-fence DES `GB-40`, `G-HEAD-7` `FMINE-REF-504` uncured & late-age degraded fill refusal, `G-HEAD-5` `FMINE-REF-401` reactive-ground refusal, Lumwana `E668` STATCOM/BESS/SAPP reactive curtailment, and Kibali `E669` 3-hydro/solar/BESS/diesel merit-order dispatch): `tests/wp20_headframe.rs`.
- `NB-23.2` / `bd-s7mp.2` (strictly convex Atkinson co-content underground ventilation solver on parallel/series/Wheatstone/multi-fan loops with `<= 1e-12` Kirchhoff node residual & `<= 1e-10` loop residual, exact IFT `∂Q/∂R_e`, fan-stall `FMINE-REF-207` & disconnected `FMINE-REF-101` refusals; 3D LiDAR/CMS `volcert` UTM stope depletion + overbreak/underbreak conservation + open/inverted mesh `FMINE-REF-109` refusals): `ventilation::tests::*`, `depletion::tests::*`, `tests/ventilation_depletion_e2e.rs`.
