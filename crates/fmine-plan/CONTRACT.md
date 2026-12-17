# CONTRACT.md — `fmine-plan`

## 1. Purpose
Pushback planning kernel crate implementing registered blend-window forms (linearised per-block penalties vs hard schedule caps) and deleterious-attribute-carrying dilution (`blend`), fixed-point cut-off grades with grade-dependent recovery `R(g)` and Lane's three cut-offs (`cutoff`), Carlin refractory two-sided stoichiometric feed windows, Goldstrike autoclave alkaline/acidic campaign DP, Four Corners affine `(g, As)` recovery, and 2nd-order Jensen curvature corrections (`refractory`), plus Pueblo Viejo `Table 15-4` quartic sulfur variable costs, dynamic `Direct POX` vs `Flotation + POX` sulfur-constrained route splitting, and inter-complex haulage & JV shadow-tolling arcs (`routes`) (`BD-306`, `BD-319`, plan §15.6).

- **Crate:** `fmine-plan`
- **Layer:** K3
- **Subsystem:** Pushback
- **LOC budget:** 30,000 planned / 35,000 ceiling
- **Allowed Module Families:** `["blend", "cutoff", "refractory", "routes", "stochastic"]`

## 2. Inputs
- DESIGN (bd-uxg1). `stochastic::compliance` accepts a declared schedule at its decision cut,
  one complete observation period, remaining block inventories and dated, cited extraction movements.
  Every quantity uses dry metric tonnes, contained grams of one of Au/Cu/Ag/Sn and 100%-project ownership.
  Each remaining block is wholly current, opening backlog or unscheduled; obligations cannot overlap.
  Face availability is a fixed declaration for the entire period. Listed predecessors must finish
  strictly before extraction; already completed predecessors are omitted from the remaining inventory.
- DESIGN (bd-uxg1). `stochastic::execution` evaluates candidate block orders against the same named
  conditional scenarios. Inputs share remaining inventories, opening backlog, predecessors, declared
  adjacent alternatives, role requirements and proportional whole-inventory USD net values. Each plan
  has an approval/availability cut and at least one new current obligation; exactly one is the baseline.
  Scenario declarations available by the decision cut specify blocked faces, unavailable crew roles
  and a common extractable fraction per original inventory. They are assumptions, not fitted draws.
- DESIGN (bd-uxg1, §15.8 and §19.3). `stochastic::execution::crew::compare` accepts one dated
  fixed-fee offer for extra hours of a single bottleneck role during that period. The caller declares
  qualified hours available after other commitments, with one positive full-inventory hour requirement
  for every block using that role. Regular hours and fee are nonnegative. Extra hours are positive.
  Other roles keep their binary availability. No personnel records enter the comparison.
- Ore and waste/dilution parcel grades + deleterious attributes (`SS`, `CO3`, `TCM`, `As`, `Hg`, `PRI`), Turquoise Ridge CO3 penalty windows (`E180`), and Carlin roaster/autoclave two-sided stoichiometric windows (`Tables 13-7..13-10`, `E172`).
- Mining/processing/G&A costs in declared `MassBasis::{MetricTonne, ShortTon}` (`E182–E184`), metal prices, royalties, and grade-dependent recovery curves `R(g)`.
- Four Corners roaster `(g_opt, As_ppm)` feeds (`Table 13-16`, `E661`), Goldstrike roaster exponential recovery moments `(g_hat, sigma_g)` (`Table 13-12`, `E660`), and multi-period Goldstrike autoclave campaign feeds + switching cost (`Tables 13-9..13-14`, `E659`).
- Pueblo Viejo sulfur grade in explicit `SulfurBasis` (`G-UNIT-4`), power price (`Table 15-4`, `E664`), mining/TSF unit costs (`Tables 15-2, 15-5`, `E665`), autoclave sulfur capacity, and inter-complex haulage/ownership parameters (`E658`, `E663`).
- Dependencies: `fmine-core`, `fmine-units`, `fmine-time`, `fmine-evidence`, `fmine-claim`, `fmine-numerics`, `fmine-calib` (downward-only `K3 → K0/S0`, zero I/O, zero bare `f64` parameters, return types, or public struct/enum fields via `fmine_units::Qty` per `L-6` and `INV-001`).

## 3. Outputs
- `stochastic::compliance::ComplianceReport` keeps spatial, volume, metal and sequence compliance
  distinct, including explicit absent ratios for zero metal/no-work denominators. It retains opening,
  cleared, new and closing debt, the stripping-debt subset, per-block residual inventories, unavailable
  face and sequence findings, the canonical input declarations and every source anchor.
- `stochastic::execution::ExecutionReport` retains every candidate/scenario pair, hypothetical
  compliance accounting, binding face/role/predecessor findings and exact nominal/executed USD deltas
  to the same-scenario baseline. `brittle` requires a strict nominal gain and strict executed loss.
  It emits neither a probability nor an average winner across the named scenarios.
- The crew comparison replays the entire allocation under both hour limits. For each plan the gross
  gain is the change in its executed contribution. The fee ceiling instead subtracts the highest
  regular contribution in that scenario from the expanded gross. A negative ceiling is unavailable,
  zero allows a free tie. Equal regular contributions use the first canonical plan ID for display.
  The fixed fee is excluded from block values and deducted once per expanded alternative, even when
  no extra work occurs. The conditional benchmarks grant no ability to switch after seeing an outcome.
- `DilutedParcelReport`, `TrugCo3PenaltyReport`, `TwoSidedBlendReport` (carrying explicit `BlendWindowForm` for `PlanCertificate`).
- `FixedPointCutoffReport` and `LaneCutoffReport`.
- `FourCornersRecoveryReport`, `CurvatureCorrectionReport`, and `AutoclaveCampaignPlanReport`.
- `PuebloViejoFloatPoxCostReport`, `PoxRouteSplitReport` (with exact sulfur-capacity shadow price), and `InterComplexArcReport` (separating 100%-project and attributable margins).
- All outputs permanently carry `reserve_disclosure_claim = false`, `execution_authorized = false`, and `regulatory_compliance_claim = false` (`INV-002`).

## 4. Invariants
- DESIGN (bd-uxg1). Compliance uses checked exact arithmetic on each input `Qty`'s shortest round-trip
  decimal representation. Decimal depletion such as 0.1 + 0.2 = 0.3 is exact, and any actual over-extraction
  refuses rather than clipping compliance to one. Inputs, support, all time cuts, availability, precedence
  and citations are committed by the `SCOM` v1 digest. Same-time movements never establish precedence
  through ID ordering. Blocks, movements and predecessor lists are canonicalized; source records and
  movement IDs are unique. Closing debt = opening debt − cleared backlog + unmined current obligations.
- Execution resets the shared physical inventory for each candidate/scenario. Each target is attempted
  once in the declared order; unmet mass may use its ordered adjacent alternatives. Predecessors must
  be completely depleted before any successor extraction. A replacement keeps its own grade and value;
  it never erases the target's debt. Shared replacements and later scheduled obligations cannot be
  mined twice. Exact decimal tonnes, metal, value and deltas must remain representable at the output
  boundary. `SEXC` v1 binds all assumptions, priorities, source anchors and hypothetical accounting.
- Regular and expanded runs each reset the role's hours once per candidate and scenario. After hard
  availability and precedence checks, an actual block consumes its full requirement times the share
  mined. Shortfalls can trigger the next adjacent substitute. An unavailable role remains unavailable
  under both rosters. `SEXC` v2 also binds the offer, rates, source and roster. `SCOV` v1 binds both
  roster digests. The paired comparison splits the case-block, retained graph/allocation and text
  budgets equally between its runs. Unquoted execution keeps the original digest and limits.
- DESIGN (bd-l66s). The descriptive LOM comparison pairs complete rows by position on a single common
  period horizon. SLOM v2 commits every ordered cash flow, candidate identity, baseline flag, discount
  rate, input calibration state and interval bounds. Non-finite reductions refuse with FMINE-REF-207.
  Selection and estimation share the sample. No held-out value or recommendation follows from this route.
- **Unit-basis discipline (`G-UNIT-4`, `FMINE-REF-105`):** Total sulfur in Pueblo Viejo Table 15-4 must be a mass fraction in `[0, 1]` (`0.0904`, never `9.04`); weight-percent inputs are refused with `FMINE-REF-105`. Metric tonnes and short tons convert only via exact `0.90718474` t/st.
- **Conservation (`INV-005`):** Diluted parcel mass equals ore mass + dilution mass; every deleterious attribute is mass-conserved. Route-split direct + flotation + rejected tonnes equal parcel tonnes identically, and total autoclave sulfur never exceeds `Cap_S`.
- **Two-sided blend feasibility:** Every refractory window verifies both lower and upper inequalities `L * Σx <= Σ a_s x_s <= U * Σx`.
- **No false convergence:** Fixed-point cut-off refuses with `FMINE-REF-207` if iteration fails to converge within tolerance.

## 5. Refusals
- Compliance adds `FMINE-REF-101` for extraction exceeding remaining inventory; `102` for unknown block
  support or a movement outside the physical period; `108` for late schedule approval/availability or
  inadmissible observation times; `110` for an incomplete/inverted period; and `508` for missing source
  identity. `109` covers duplicate records, invalid/cyclic precedence, unsupported elements, physical
  values, missing current denominator and work limits; `207` covers exact arithmetic overflow.
- Execution reuses those compliance refusals. Unknown/duplicate alternatives, faces, roles or plans,
  multiple/missing baselines and unsupported populations refuse `109`; late scenario availability
  refuses `108`. An interval too short to assign distinct hypothetical movement instants refuses `110`.
- A late quote refuses `108`, invalid or incomplete block-hour coverage refuses `109`, and
  nonrepresentable physical, hour or monetary results refuse `207`.
- `FMINE-REF-105` (`BasisMismatch105`): sulfur passed as weight percent instead of mass fraction (`G-UNIT-4`), or incompatible mass/grade bases.
- `FMINE-REF-109` (`OutsidePhysicalDomain109`): negative/non-finite tonnages, grades, costs, ownership fractions outside `(0, 1]`, or invalid bounds (`L > U`).
- `FMINE-REF-207` (`NumericalCertificateFailed207`): non-convergent fixed-point cut-off or infeasible autoclave campaign schedule (no period mode satisfies feed window).

## 6. Determinism class
`BitwisePortable` (plan §29.2): uses exclusively `fmine_core::det::{exp, ln, sqrt}`, deterministic tie-breaking by parcel/period ID, and canonical BLAKE3 framing.

## 7. Evidence class of outputs
Compliance outputs remain `Assumed`, uncalibrated declarations. Source anchors bind submitted evidence;
they do not authenticate an approval, establish observation completeness or certify a site measurement.
No beta-binomial fit, forecast registration, calibration score or execution authorization follows.
Execution outputs also remain `Assumed`. Their scenario accounting records hypothetical movement order
and a hypothetical period-end review cut; no movement is presented as an observed site event. A dated
role declaration is not a competency certification. No trial count, distribution or scenario weight is inferred.
Modelled uncalibrated (`EvidenceClass::ModelledUncalibrated`) planning math (`INV-006`); never a reserve disclosure (`INV-002`).

## 8. Validity domain
- Compliance: at most 10,000 remaining blocks, 100,000 movements, 100,000 predecessor edges and
  1,000,000 predecessor checks. Quantities and all exact intermediate arithmetic must fit `ExactQty`'s
  checked i128 rational domain. Physical output quantities must round-trip through their typed decimal
  representation exactly or refuse `207`; dimensionless ratios are presentation approximations.
  Whole-block planned obligations allow partial observed extraction;
  intra-period availability changes, partial planned blocks and corrections/reversals are not represented.
- Execution: at most 2,048 shared blocks, 32 plans, 128 scenarios and 262,144 case/block pairs.
  Retained block/predecessor rows plus worst-case allocation/predecessor work across all cases must fit
  1,000,000 before case construction. A conservative 64 MiB retained-text estimate also bounds repeated
  source anchors, identifiers, predecessor lists and potential movement/blockage rows; this is not an
  exact serialized byte limit. Single-pass ordered allocation has no backtracking or rescheduling;
  a scenario fraction limits each original inventory, not the number of successful blocks. Substitution
  grade ratios follow the declared homogeneous inventories; no spatial adjacency verification, fleet
  throughput model, multi-role shift assignment, inferred competency, price model or accounting certificate is supplied.
  There must be at least one current obligation per candidate. All-backlog comparisons are outside this slice.
- Within fitted metallurgical curve ranges (Carlin Tables 13-7..13-16, Pueblo Viejo Tables 15-2..15-8, Turquoise Ridge E180/E182, Cortez E183).

## 9. Oracles
- Compliance synthetic known answers cover exact/no-work outcomes, decimal depletion, backlog recovery,
  substitution with different metal, stripping debt and strict same-time precedence. Source/timing
  mutations and over-extraction are negative controls; input permutations preserve the entire report.
- Execution synthetic known answers cover a nominal USD 2,000 plan falling to USD 500 against a USD 1,000
  baseline when its required role is unavailable and lower-grade adjacent ore is used; exact negative
  waste values, carried stripping debt, incomplete predecessors, shared replacements, no work and
  paired inventory resets. Timing/source/identity controls and nonrepresentable metal or money refuse.
- Pueblo Viejo `Table 15-4` / `Table 15-8` (`E664`): at `S = 0.0904` and `P = $0.07912/kWh`, plant `$7.30` + power `$7.45` = `$14.76/t` (`$14.7571/t`).
- Turquoise Ridge underground fixed-point cut-off (`E182`): `5.665 g/t` at `R = 79.6%`; `CO3` penalty window `3.5–4.3%` (`E180`).
- Goldstrike roaster curvature inflection (`Table 13-12`, `E660`): `g* = 2 / 12.94 = 0.15456 opt ≈ 5.30 g/t` (convex below, concave above); `a - b/g` gives identically zero curvature.
- Four Corners roaster affine recovery (`Table 13-16`, `E661`) and Goldstrike autoclave alkaline vs acidic `+8.09` pp recovery uplift (`E659`).

## 10. Known gaps
- bd-uxg1 remains partial: descriptive compliance and paired conditional execution/reversal accounting
  and a one-role shift-capacity comparison are available. Hierarchical beta-binomial fitting, covariate effects, prospective
  registration/PIT/coverage, drift monitoring and calibrated execution sampling remain future slices.
- Multi-period block-precedence scheduling with `fmine-plan::blend` two-sided stoichiometric windows, `toposort::greedy`/`search::improve`, global Lagrangian dual bounds, and `FMT-PCERT-1` sealing is wired in `fmine-optimize::toposort::plan_blend` (`crates/xtask/tests/pushback_plan_optimize.rs`), and Bienstock–Zuckerberg partition-refinement decomposition over certified `pitflow` with TopoSort primal polishing and optional `fmine-plan::blend` auditing is wired in `fmine-optimize::{bz, polish}` (`NB-22.2`). Joint stockpile McCormick envelopes over multi-period precedence graphs remain a downstream Pushback slice.

## 11. Public API
- `stochastic::compliance::{BlockDue, PlannedBlock, BlockMovement, ComplianceInput, BlockCompliance,
  SequenceViolation, ComplianceReport, evaluate_compliance}`
- `stochastic::execution::{ExecutionBlock, ExecutionPlan, ExecutionScenario, ExecutionInput,
  ExecutionBlockage, ExecutionCase, ExecutionReport, evaluate_execution}`
- `stochastic::execution::crew::{CrewHours, Offer, Usage, Comparison, Report, compare}`
- `blend::{BlendWindowForm, DeleteriousAttributes, DilutionMixInput, DilutedParcelReport, TrugCo3PenaltyInput, TrugCo3PenaltyReport, ElementWindowSpec, RefractoryFeedParcel, TwoSidedBlendInput, ElementBlendStatus, TwoSidedBlendReport, apply_dilution_preserving_attributes, evaluate_trug_co3_penalty, evaluate_two_sided_blend_window}`
- `cutoff::{MassBasis, RecoveryCurveModel, FixedPointCutoffInput, FixedPointCutoffReport, LaneCutoffInput, LaneCutoffReport, solve_fixed_point_cutoff, evaluate_lane_cutoffs}`
- `refractory::{FourCornersInput, FourCornersRecoveryReport, GradeMomentsOpt, CurvatureCorrectionInput, CurvatureCorrectionReport, AutoclaveMode, AutoclavePeriodFeed, AutoclaveCampaignInput, AutoclavePeriodDecision, AutoclaveCampaignPlanReport, evaluate_four_corners_roaster, evaluate_roaster_curvature_correction, optimize_autoclave_campaign_modes}`
- `routes::{SulfurBasis, PuebloViejoCostInput, PuebloViejoFloatPoxCostReport, PoxRouteParcel, PoxRouteSplitInput, PoxParcelAllocation, PoxRouteSplitReport, InterComplexArcInput, InterComplexArcReport, evaluate_pueblo_viejo_float_pox_cost, optimize_pueblo_viejo_pox_route_split, evaluate_inter_complex_arc}`
- `stochastic::{CandidateLomPlan, StochasticLomInput, PlanNpvDistribution, PairedCi95, StochasticLomReport, evaluate_stochastic_lom}`

## 12. Proof obligations
- `BD-270` (Multi-realization stochastic LOM evaluation over Strata realizations: exact Birge–Louveaux inequalities `EEV <= RP <= WS`, statistically positive paired-CI `VSS > 0`, `EVPI >= 0`, and `INV-006` reconciliation calibration gating): `tests/wp19_pushback.rs`.
- `BD-306` (Turquoise Ridge `CO3` penalty vs hard cap form, `TRUG` dilution preserving deleterious attributes, fixed-point `5.665 g/t` cut-off `E182`, Cortez `$/t ↔ $/st` `E183`, Lane cut-offs): `tests/wp19_pushback.rs`.
- `BD-319` (Goldstrike & Gold Quarry roaster two-sided windows `Tables 13-7..13-8`, Goldstrike autoclave alkaline/acidic DP mode-switching `Tables 13-9..13-14`, Four Corners affine `(g, As)` recovery `Table 13-16`, Goldstrike `5.30 g/t` curvature sign flip `Table 13-12`, Pueblo Viejo `Table 15-4`/`15-8` `$14.76/t` + `G-UNIT-4` refusal + Direct-vs-Flotation POX split & sulfur shadow price, and Fourmile/Cortez inter-complex tolling arcs `E658`/`E663`): `tests/wp19_pushback.rs`.
