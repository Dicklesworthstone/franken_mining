# GATE-GEN-01: Synthetic-Truth Sealed Isolation & Scoring Harness

Verdict: **PASS (solo-verified; compile-fail isolation + seeded recovery known-answer tests)**

- **Bead:** `BD-127` (`bd-127`, WP-07 Testpit) · recorded in `docs/delivery/` under `bd-c36z.3` (`NB-19.3`)
- **Date recorded:** 2026-12-10 (original implementation commit `1e2e958`, 2026-11-21)
- **Plan specification:** §33.3 (`GATE-GEN-01`), `GOAL-025`
- **Claim type (§33.1):** `Known answers` (seeded bias/coverage recovery) + compile-time isolation invariant

## Evidence (`FACT`)

- **Compile-time sealed-truth isolation (`crates/fmine-gen/src/seal.rs`):**
  - `SealedTruth<T>` exposes no public field or unkeyed getter (`compile_fail,E0616` doctest).
  - `SealKey` cannot be constructed outside `fmine-gen` (`compile_fail,E0451` doctest).
  - Opening a seal with a mismatched `SealKey` refuses with `SealError::InvalidKey`.
- **Seeded known-answer & isolation tests (`crates/fmine-gen/src/{harness,junior,mill_balance,district}.rs`):**
  - `fmine-gen::harness::tests::test_sealed_truth_isolation_and_deterministic_replay`
  - `fmine-gen::harness::tests::test_scoring_harness_recovers_seeded_biases_and_coverage`
  - `fmine-gen::junior::tests::test_engine_input_has_no_seed_labels`

## Honesty limits (`FACT`)

- Solo-verified by agent test execution; not independently reviewed by a second human.
- Synthetic known-answer recovery does not establish that real mineral deposits follow the generator's parametric assumptions (§33.1).
