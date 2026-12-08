# BUDGET-AMEND-031: comparative assurance and company workbook evidence

- **Crate:** `fmine-public`
- **Planned / ceiling now:** 28500 / 28500
- **Actual:** 28531 nonblank Rust lines after full-period admission, before the company workbook bridge.
- **New planned:** 30000
- **New ceiling:** 30000
- **New scope:** BD-070/BD-071 comparative-period admission in the main assurance run and BD-330.S1
  company-quotation checks against original annual workbook Claims and printed semantic headers.
- **Alternatives:** Excluding comparative source rows would hide evidence. The workbook bridge belongs
  beside the existing source adapters; moving it into a new crate would add interfaces without a new
  responsibility. Tests remain in the T-layer.
- **Gate served:** Plan §28.4.3 and `xtask check-amend`; ceiling checks, approval checks and exact
  program totals remain enforced. No new crate or dependency.
- **Approval:** approved by project owner via standing waiver recorded in BUDGET-AMEND-017, 2026-11-25
- **Authorization:** Applies the existing owner instruction, "yeah that's fine, I don't care at all
  about LoC budgets, they are dumb". BUDGET-AMEND-016 records its continued application until the owner
  changes the rule. This records no new owner approval. Retire this scope record if that rule changes.
