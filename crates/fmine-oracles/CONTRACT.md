# CONTRACT.md — `fmine-oracles`

## 1. Purpose
Testpit Layer-T oracle, metamorphic, and cross-subsystem conformance suite (`fmine-oracles`, plan §33). Verifies pinned known-answer analytical and public-filing oracles (`known_answers`), cross-domain metamorphic relations and bitwise replay determinism (`metamorphic`), and simultaneous workspace-wide `INV-002`/`INV-006`/`INV-011`/`INV-016` non-claim & anti-laundering conformance (`conformance`) across `fmine-geotech`, `fmine-tailings`, `fmine-workforce`, `fmine-blast`, `fmine-ops`, `fmine-plan`, `fmine-belief`, and `fmine-estimate`.

- **Crate:** `fmine-oracles`
- **Layer:** T
- **Subsystem:** Testpit
- **LOC budget:** 28,000 planned / 32,000 ceiling
- **Allowed Module Families:** `["conformance", "known_answers", "metamorphic"]`

## 2. Inputs
- Fixed deterministic oracle specs and metamorphic perturbation fixtures referencing downward `S0`, `K2`, `K3`, and `E` crates (`T -> E -> K -> S0`). Zero external crates; zero network or ambient clock access (`L-3`).

## 3. Outputs
- `OracleSuiteReport`, `MetamorphicSuiteReport`, and `ConformanceSuiteReport` — structured pass/fail check rows with exact residuals, tolerances, and canonical BLAKE3 digests. Never regenerates an oracle from a candidate (`AGENTS.md` honesty rule 1).

## 4. Invariants
- **No oracle regeneration:** Every oracle target is a pinned closed-form mathematical identity or cited public-filing figure (`E180`, `E182`, `E231`, `E233`, `E285`, `E660`, `E661`, `E664`, `E667`, `GB-17`, `GB-18`, `GB-40`), never generated from candidate code.
- **INV-002 / INV-011 conformance:** Every cross-subsystem envelope verifies `reserve_disclosure_claim == false`, `execution_authorized == false`, `geotechnical_signoff == false`, `regulatory_compliance_claim == false`, and `zone_cleared == false`.
- **INV-010 determinism:** Independent executions across identical seeds and inputs produce bit-identical BLAKE3 digests.

## 5. Refusals
- Propagates exact upstream typed `Refusal`s (`FMINE-REF-103`, `105`, `107`, `108`, `109`, `201`, `202`, `401`, `404`, `502`, `504`) and asserts expected refusal codes in negative conformance checks.

## 6. Determinism class
`BitwisePortable` (plan §29.2): deterministic fixed-order check execution and canonical BLAKE3 framing.

## 7. Evidence class of outputs
Testpit verification records (distinguishing **Parity**, **Known answers**, and **Conformance** claims per plan §33.1; never conflating them).

## 8. Validity domain
- Cross-crate regression and conformance verification across the Phase A–C operational, planning, and subsurface belief kernels.

## 9. Oracles
- Pinned closed-form and cited oracles enumerated in `known_answers::run_known_answer_suite`.

## 10. Known gaps
- External reference-tool lab harnesses (`kt3d` C binary, `MineFlow`, `MapMark4`) remain pinned in `xtask` / `fmine-verify` testdata.

## 11. Public API
- `known_answers::{OracleClaimKind, OracleCheckRow, OracleSuiteReport, run_known_answer_suite}`
- `metamorphic::{MetamorphicCheckRow, MetamorphicSuiteReport, run_metamorphic_suite}`
- `conformance::{ConformanceCheckRow, ConformanceSuiteReport, run_non_claim_conformance_suite}`

## 12. Proof obligations
- All 3 suites (`run_known_answer_suite`, `run_metamorphic_suite`, `run_non_claim_conformance_suite`) execute with zero failures and bit-identical replay digests: `tests/oracles_conformance.rs`.
