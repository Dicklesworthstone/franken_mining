# CONTRACT.md — `fmine-workforce`

## 1. Purpose
Muster workforce and critical-control kernel crate implementing Critical Control Verification (CCV) evidence state tracking across `>= 3` Material Unwanted Events (MUEs) with site-attested freshness policies and anti-Goodhart `G-MUST-6` suppression monitoring (`ccv`, `BD-249`, `GATE-MUST-02`) plus deterministic hard competency, statutory-appointment, and hours-of-work roster feasibility checking (`roster`, `PO-MUST-1`, `G-MUST-3`, `G-MUST-4`) (plan §19).

- **Crate:** `fmine-workforce`
- **Layer:** K2
- **Subsystem:** Muster
- **LOC budget:** 16,000 planned / 18,000 ceiling
- **Allowed Module Families:** `["ccv", "eb_shrinkage", "productivity", "roster"]`

## 2. Inputs
- Site-attested MUE freshness policies, pseudonymous CCV verification records, independent random audit samples, and checklist answer-signature distributions (`MueCcvPortfolioInput`, `MueCcvStream`).
- Pseudonymous shift seat requirements, role competency validity windows, statutory appointments (including deputies), and agreement hours-of-work/rest hard envelopes (`ShiftRosterFeasibilityInput`). No personal names or PII enter any input (`G-MUST-1`, `G-MUST-5`).
- Dependencies: `fmine-core`, `fmine-units`, `fmine-time`, `fmine-evidence`, `fmine-claim`, `fmine-numerics`, `fmine-calib` (downward-only `K2 → K0/S0`, zero I/O, zero bare `f64` parameters in `pub fn` signatures per `L-6`).

## 3. Outputs
- `MueCcvPortfolioReport` resolving each MUE's critical controls to `{VerifiedCurrent, Stale, Unverified, Conflicted(TickAndFlickSuppressionAlarm)}`, verifying `GATE-MUST-02` (`>= 3` MUEs with site-attested freshness policies), reporting detection-fraction upper bounds alongside completion counts, and opening `InvestigationCase`s when `G-MUST-6` fires.
- `ShiftRosterFeasibilityReport` classifying every shift strictly as `Feasible` or `InfeasibleLabour` (`G-MUST-3`, `PO-MUST-1`) without trading statutory hours/rest/fatigue against production dollars (`G-MUST-4`). All outputs permanently carry `regulatory_compliance_claim = false` and `execution_authorized = false` (`INV-002`).

## 4. Invariants
- **G-MUST-1 & G-MUST-5 (privacy & no individual leaderboards):** All workforce entities are pseudonymous role/seat tokens; no personal names or individual operator disciplinary rankings exist anywhere in this crate.
- **G-MUST-3 & G-MUST-4 (`PO-MUST-1`):** Missing competency, expired ticket, unstaffed statutory appointment, or hours/rest/consecutive-night exceedance ALWAYS marks the schedule `InfeasibleLabour` (hard constraint, never a soft dollar penalty).
- **G-MUST-6 (`TickAndFlickSuppressionAlarm`):** When a routine CCV campaign reports zero defects while a blinded random audit gives `P(X = 0) = (1 - p_lo)^n < alpha`, or checklist answer entropy collapses, or photo/timestamps fail, the control evaluates to `Conflicted(TickAndFlickSuppressionAlarm)` with an open `InvestigationCase` and NEVER renders as `VerifiedCurrent`.
- **Site-attested freshness (`GATE-MUST-02`):** Freshness windows require an explicit safety-function attestation reference; unattested policies refuse with `FMINE-REF-201`.

## 5. Refusals
- `FMINE-REF-109` (`OutsidePhysicalDomain109`): invalid counts, non-positive shift/window bounds, out-of-range significance `alpha`, or `G-MUST-1` PII token detected (email, personal name, phone, SSN).
- `FMINE-REF-201` (`NoClaimInDomain201`): missing safety-function freshness attestation reference on an MUE CCV policy.
- `FMINE-REF-202` (`NotObservable202`): missing pre-treatment baseline periods, unbalanced panel, or `< 2` crews / `< 2` shifts per crew in Empirical-Bayes / Callaway–Sant'Anna estimators (`NB-23.3`).
- `FMINE-REF-203` (`OutsideAoa203`): propensity overlap/positivity violation in Callaway–Sant'Anna doubly-robust DiD (`NB-23.3`).
- `FMINE-REF-207` (`NumericalCertificateFailed207`): collinear control covariates in outcome regression (`NB-23.3`).

## 6. Determinism class
`BitwisePortable` (plan §29.2): pure `fmine_core::det::{exp, ln}` Beta-quantile bisection, fixed-order `BTreeMap` reductions, and canonical BLAKE3 digest framing.

## 7. Evidence class of outputs
Operational verification evidence state (`EvidenceClass::Assumed` / `ModelledUncalibrated` for synthetic/audit checks); never asserts regulatory compliance (`INV-002`).

## 8. Validity domain
- **DESIGN (bd-k0zp, NS-19).** `roster::shortfall::review` compares a frozen `Plan` with
  aggregate `Availability` before the decision. The same scenario column applies to every
  pool and shift. A pool can supply at most its available count, even with several tickets.
  Remove groups outside hours limits and role edges expiring before shift end. For every
  subset of roles, subtract the distinct available supply eligible for any of them from
  their combined demand. The largest positive deficit equals the minimum unfilled seats
  by Hall's marriage theorem. All seats of a role share the same neighbours. One extra
  specialist closes a gap exactly when the gap is one and the role belongs to every
  maximally deficient subset. Zero short cases does not authorize a roster.
- **DESIGN.** One request covers 1–256 ordered shifts with 1–12 roles each, up to 4,096
  pools, 1–1,024 joint scenarios and at most 20 million subset comparisons. Require positive
  demand and pool sizes up to one million. Caps or inconsistent shapes refuse with
  FMINE-REF-109. Missing or stale support refuses with FMINE-REF-202 and late inputs with
  FMINE-REF-206. The CLI checks the plan digest, aggregate-only shape and review reference.
  Upstream owns disjoint membership, appointment validity at start, duty history and privacy
  review. These scenario counts carry no calibrated probability (FMINE-REF-205).
- Critical Control Verification freshness and capture-recapture audit diagnostics across registered MUEs.
- Deterministic shift-level feasibility checks against registered statutory/agreement envelopes.

## 9. Oracles
- `GB-43` exact Jeffreys 90% Beta CI (`3.7%–21.7%`), `P(X=0) ≈ 1.2e-5`, `E ≈ 2.7e4 >> 20`, `qp_upper_95 ≈ 1.0%`, and `m = 50, k = 0` corroborated flip; `>= 3` MUE live evidence portfolio (`GATE-MUST-02`); hard statutory/competency/fatigue feasibility truth table (`PO-MUST-1`).

## 10. Known gaps
- Multi-site hierarchical longitudinal Bayesian splines and continuous-treatment dose-response estimators remain outside the discrete staggered-rollout DiD + Empirical-Bayes shrinkage Muster kernel (`NB-23.3` closed Callaway & Sant'Anna 2021 staggered-rollout `ATT(g, t)` with uniform multiplier bootstrap and covariate-adjusted Empirical-Bayes crew productivity shrinkage).

## 11. Public API
- `ccv::{GATE_MUST_02_MIN_MUES, CcvSuppressionAlarm, CcvControlState, MueFreshnessPolicy, MueCcvStream, MueCcvPortfolioInput, MueCcvEvaluation, MueCcvPortfolioReport, evaluate_mue_ccv_portfolio}`
- `eb_shrinkage::{CrewShiftObservation, CrewProductivityInput, CrewEbEstimate, CrewProductivityReport, evaluate_crew_eb_productivity}`
- `productivity::{MAX_BOOTSTRAP_REPLICATES, ControlGroup, PanelObservation, StaggeredDidInput, GroupTimeAttEstimate, StaggeredDidReport, enforce_pseudonymous_token, estimate_callaway_santanna_did}`
- `roster::{CompetencyStatus, StatutoryRoleRequirement, ShiftSeatAssignment, FatigueEnvelopePolicy, ShiftRosterFeasibilityInput, RosterFeasibilityState, ShiftRosterFeasibilityReport, evaluate_shift_roster_feasibility}`

## 12. Proof obligations
- **DESIGN (bd-k0zp).** `roster::shortfall::tests` checks exact shortages and relief against
  exhaustive individual assignments for 512 synthetic qualification matrices and all eight
  presence patterns each. `xtask/tests/domain_slices_e2e.rs` checks the executable, hashes,
  lost shifts, privacy, shared cases and authority flags against `repro/muster/`.
- `BD-249` / `GATE-MUST-02` & `G-MUST-6` (CCV evidence state across `>= 3` MUEs with attested freshness policies, stale detection, tick-and-flick suppression alarm vs corroborated flip, unattested freshness refusal): `tests/wp18_muster.rs`.
- `PO-MUST-1` / `G-MUST-3` / `G-MUST-4` (deterministic competency, statutory appointment, max shift hours, consecutive night limit, and minimum rest hard feasibility): `tests/wp18_muster.rs`.
- `NB-23.3` / `bd-s7mp.3` (Callaway–Sant'Anna staggered-rollout `ATT(g, t)` recovering true heterogeneous effects where naive TWFE flips negative, 200-replicate simultaneous 90% uniform multiplier bootstrap coverage, closed-form balanced Empirical-Bayes shrinkage + covariate recovery, `G-MUST-1` zero-PII & `FMINE-REF-202`/`203` refusals): `productivity::tests::*`, `eb_shrinkage::tests::*`, `tests/staggered_did_eb_e2e.rs`.
