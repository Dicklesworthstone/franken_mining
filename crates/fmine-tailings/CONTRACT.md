# CONTRACT.md — `fmine-tailings`

## 1. Purpose
Freeboard tailings, water-interface, and closure kernel crate implementing the GISTM facility × requirement evidence matrix (`gistm`, `BD-247`, `GATE-FREE-01`), three-measurand closure side-by-side comparison, hazardous-inventory completeness (`G-FREE-11`), and tailings capacity runway (`closure`, `BD-304`), plus the rate-of-rise excess pore-pressure ratio $\bar B_k = \Delta u_k / \Delta \sigma_{v,k}$ TARP and Pueblo Viejo Naranjo sub-aqueous PAG waste co-disposal storage twin (`codisposal`, `BD-318`) (plan §18).

- **Crate:** `fmine-tailings`
- **Layer:** K2
- **Subsystem:** Freeboard
- **LOC budget:** 18,000 planned / 21,000 ceiling
- **Allowed Module Families:** `["gistm", "closure", "codisposal", "commitments", "facility", "water"]`

## 2. Inputs
- Facility profiles (including explicit `Option<ConsequenceClass>` permitting `None` per `BD-302` and `DocApproval::{Draft, Approved}` capping unapproved sources per `RISK-29`) and GISTM requirement evidence cells (`GistmMatrixInput`).
- Three distinct closure measurands (`RegulatorBond`, `IfrsProvisionIas37`, `StochasticClosureEstimate`), registered `HazardousByproduct` & engineered structure inventory nodes (`G-FREE-11`), ARO activity lines, and permitted tailings storage capacity / annual deposition projections (`ClosureAuditInput`, `TailingsRunwayInput`).
- Raise lift increments (`ΔH`, `γ`), foundation/slimes piezometer pore-pressure telemetry (`Δu_k`, staleness bounds, EoR `B_bar_crit`), and multi-year coupled tailings + PAG waste rock + minimum pond water storage balances (`NaranjoCoDisposalInput`, `E667`).
- Dependencies: `fmine-core`, `fmine-units`, `fmine-time`, `fmine-evidence`, `fmine-claim`, `fmine-numerics`, `fmine-calib` (downward-only `K2 → K0/S0`, zero I/O, zero bare `f64` parameters in `pub fn` signatures per `L-6`).

## 3. Outputs
- `GistmMatrixReport` resolving facility × requirement cells to explicit `KnowledgeState`, tracking resolution rate (`>= 95%` target for `GATE-FREE-01`), capping `Draft` documents at `Conflicted`/`Stale`, and emitting zero compliance claims (`INV-002`).
- `ClosureAuditReport` holding all three closure measurands side by side without collapsing them (reporting bond-to-operator ratios such as Carlin `2.7×` `E188` and Pueblo Viejo `E271`), enforcing `G-FREE-11` (`UnmappedClosureInventory` for Veladero flasked Hg `E285`), and computing `TailingsRunwayReport` (years remaining and exhaustion year).
- `BbarTarpReport` and `NaranjoCoDisposalReport` enforcing $V_{\text{tailings}}(t) + V_{\text{PAG}}(t) + V_{\text{water,min}}(t) \le V_{\text{permitted}}(t)$, `>= 10 m` end-of-mine tailings submergence cover over PAG waste (`E667`), shadow-price marginal storage rate ($/m³), and `INV-002` permanently-false sign-off/compliance flags.

## 4. Invariants
- **G-FREE-1 & INV-002:** System-authored text never contains the word `"safe"`; `geotechnical_signoff`, `regulatory_compliance_claim`, and `execution_authorized` are permanently `false`.
- **G-FREE-2 (`FMINE-REF-404`):** Missing or stale piezometer telemetry in $\bar B_k$ evaluation refuses with `FMINE-REF-404` and never falls back to a drained assumption or `"within TARP"`.
- **RISK-29 (`DocApproval::Draft`):** An unapproved/draft document can never promote a GISTM matrix cell to `Known` / current conformance evidence.
- **Three-measurand separation (`§18.6`, `E188`, `E271`):** `RegulatorBond`, `IfrsProvisionIas37`, and `StochasticClosureEstimate` remain distinct typed measurands and are never merged or averaged.
- **G-FREE-11 (`UnmappedClosureInventory`, `E285`):** Every registered `HazardousByproduct` inventory node or engineered structure must map to an ARO/closure activity line or closure-completeness refuses with `FMINE-REF-201`.
- **Sub-aqueous PAG co-disposal conservation (`§18.3`, `E667`):** Annual storage balance enforces `V_tailings + V_PAG + V_water_min <= V_permitted` and minimum final tailings submergence thickness (`>= 10 m`), surfacing rehandle requirements before impoundment readiness.

## 5. Refusals
- `FMINE-REF-101` (`Conservation101`): storage balance violation (`V_tailings + V_PAG + V_water_min > V_permitted`) or insufficient final tailings submergence cover (`< 10 m`) on PAG co-disposal.
- `FMINE-REF-109` (`OutsidePhysicalDomain109`): non-finite or physically invalid volumes, densities, costs, or negative capacities.
- `FMINE-REF-201` (`NoClaimInDomain201`): `G-FREE-11` unmapped `HazardousByproduct` or engineered structure in closure inventory (`UnmappedClosureInventory`).
- `FMINE-REF-404` (`StaleTsfInstrumentation404`): `G-FREE-2` stale or missing piezometer telemetry on $\bar B_k$ rate-of-rise TARP.

## 6. Determinism class
`BitwisePortable` (plan §29.2): exact `ExactQty` / fixed-order reductions, `fmine_core::det::*`, and canonical BLAKE3 digest framing (`Encoder::new_frame`).

## 7. Evidence class of outputs
Modelled uncalibrated (`EvidenceClass::ModelledUncalibrated`) or document-cited evidence states; never promotes to regulatory compliance or EoR geotechnical sign-off (`INV-002`, `INV-006`).

## 8. Validity domain
- GISTM 77-requirement matrix and generalized document-evidence posture tracking.
- Closure measurand comparison, hazardous-inventory completeness audit, and volumetric tailings runway / PAG co-disposal storage balance.
- $\bar B_k$ is tracked strictly as a rate-of-rise pore-pressure indicator; static liquefaction triggering analysis stays with the Engineer of Record (`NONGOAL-007`).

## 9. Oracles
- Corpus fixtures for Carlin (`E188` 2.7× bond ratio), Pueblo Viejo (`E271` `$569M / $273M / $126M / $250M`, `E667` Naranjo 2028–2045 PAG co-disposal with `>= 10 m` tailings cover), Veladero (`E285` flasked mercury `G-FREE-11`), and synthetic GISTM 77-requirement matrix (`GATE-FREE-01`).

## 10. Known gaps
- Multi-climate GoldSim-style stochastic site water-balance Monte Carlo (`§18.4`), environmental lab-certificate chemical-basis reconciliation (`BD-303`), and full ESMP/IFC commitment registers (`BD-301`) follow in subsequent Freeboard slices.

## 11. Public API
- `gistm::{GISTM_REQUIREMENT_COUNT, ConsequenceClass, DocApproval, FacilityProfile, GistmCellEvidence, GistmMatrixInput, GistmResolvedCell, GistmMatrixReport, evaluate_gistm_matrix}`
- `closure::{ClosureMeasurandKind, ClosureMeasurandAmount, HazardousInventoryKind, ClosureInventoryItem, AroActivityLine, ClosureAuditInput, ClosureAuditReport, TailingsRunwayInput, TailingsRunwayReport, evaluate_closure_audit, evaluate_tailings_runway}`
- `codisposal::{PiezometerBbarReading, BbarTarpInput, BbarPiezometerStatus, BbarTarpState, BbarTarpReport, CoDisposalYearPlan, NaranjoCoDisposalInput, CoDisposalYearBalance, NaranjoCoDisposalReport, evaluate_bbar_rate_of_rise_tarp, evaluate_naranjo_pag_codisposal}`
- `commitments::{RequirementSetKind, DocLocator, CommitmentFirmness, ProjectPhase, EsCommitment, StakeholderConcern, RatingLevel, ImpactSignificanceRow, CommitmentsRegisterInput, CommitmentAuditFinding, ObCommitObligation, CommitmentsRegisterReport, evaluate_commitments_register}`
- `facility::{EmbankmentRaiseMethod, TailingsDisposalMethod, GateValvePosition, GateValveObservation, FacilityTriggerLimit, FacilityEvidenceInput, FacilityEvidenceState, ResolvedGateStatus, FacilityEvidenceReport, evaluate_facility_evidence}`
- `water::{NO3_N_TO_NO3_FACTOR, WaterChemBasis, AveragingWindow, ChemicalLimitCheckInput, ChemicalLimitCheckReport, LabCertificateSample, ReportedTableRow, CertificateDiscrepancyKind, CertificateDiscrepancy, CertificateReconciliationInput, CertificateReconciliationReport, AbstractionWaterNodeInput, AbstractionWaterNodeReport, check_chemical_basis_limit, reconcile_lab_certificate_to_table, evaluate_abstraction_water_node}`

## 12. Proof obligations
- `BD-301` (`RequirementSet`, `EsCommitment`, `OB-COMMIT`, `G-FREE-7`..`G-FREE-10`): `tests/wp18_freeboard.rs`.
- `BD-302` (`TailingsDisposalMethod` incl. `Riverine` `E297`, Veladero VLF trigger limits `E280–E281` & stale diversion-channel gate `E282`): `tests/wp18_freeboard.rs`.
- `BD-303` (lab-certificate reconciliation `E325–E328`, `NO3-N -> NO3` chemical-basis limits `E322–E324`, groundwater TARP data gate `E330–E333`, abstraction RO water-balance node `E312–E318`): `tests/wp18_freeboard.rs`.
- `BD-247` / `GATE-FREE-01` (GISTM facility × 77-requirement matrix resolution, `Draft` capping per `RISK-29`, nullable consequence class, `INV-002` false flags): `tests/wp18_freeboard.rs`.
- `BD-304` (Carlin `E188`, Pueblo Viejo `E271`, Veladero `E285` three-measurand closure fixtures, `G-FREE-11` refusal & positive control, tailings capacity runway): `tests/wp18_freeboard.rs`.
- `BD-318` ($\bar B_k$ rate-of-rise TARP with stale refusal `FMINE-REF-404`, Pueblo Viejo Naranjo `E667` 2028–2045 sub-aqueous PAG waste co-disposal storage balance, `>= 10 m` tailings cover invariant, shadow price $/m³): `tests/wp18_freeboard.rs`.
