# BUDGET-AMEND-032: declared tables in the assurance report

- **Crate:** `fmine-cli`
- **Planned / ceiling now:** 73500 / 73500
- **Actual:** 73649 nonblank Rust lines after composition and replay integration.
- **New planned:** 74000
- **New ceiling:** 74000
- **New scope:** BD-070/BD-071/BD-335 explicit declared-table assessment in the main assurance
  report, with matching replay, retained source findings and separate certificate scope.
- **Alternatives:** A new evaluator would duplicate existing checked arithmetic. The small composition
  adapter reuses `check tables` and the normal assurance command; no new crate or dependency.
- **Gate served:** Plan §28.4.3 and `xtask check-amend`; registered ceilings and exact totals remain enforced.
- **Approval:** approved by project owner via standing waiver recorded in BUDGET-AMEND-017, 2026-11-25
- **Authorization:** Applies the existing owner instruction, "yeah that's fine, I don't care at all
  about LoC budgets, they are dumb". BUDGET-AMEND-016 records its continued application until the owner
  changes the rule. This records no new owner approval. Retire this scope record if that rule changes.
