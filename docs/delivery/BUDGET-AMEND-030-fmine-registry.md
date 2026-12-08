# BUDGET-AMEND-030: comparative document periods

- **Crate:** `fmine-registry`
- **Planned / ceiling now:** 8000 / 9000
- **Actual:** 8725 nonblank Rust lines after the comparative-period admission implementation.
- **New planned:** 9000
- **New ceiling:** 9000
- **New scope:** BD-070/BD-071 full-period transcription admission and agreement for comparative
  reserve columns, with unchanged per-locator reader checks and within-period quantity uniqueness.
- **Alternatives:** Discarding table rows from main assurance would remove evidence; weakening the
  existing unscoped parser would change unrelated consumers. The opt-in path reuses the current parser.
- **Gate served:** Plan §28.4.3 and `xtask check-amend`; no new crate, dependency or module family.
- **Approval:** approved by project owner via standing waiver recorded in BUDGET-AMEND-017, 2026-11-25
- **Authorization:** Applies the existing owner instruction, "yeah that's fine, I don't care at all
  about LoC budgets, they are dumb". BUDGET-AMEND-016 records its continued application until the owner
  changes the rule. This records no new owner approval. Retire this scope record if that rule changes.
