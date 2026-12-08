# BUDGET-AMEND-034: Original-period public cost waterfalls

- **Crate:** `fmine-public`
- **Planned / ceiling now:** 30000 / 30000
- **Actual:** 30149 nonblank Rust lines after pinned formatting and a complete local recount.
- **New planned:** 31000
- **New ceiling:** 31000
- **New scope:** BD-064/BD-333 H1, nine-month and annual AISC/TCC bridges, original-release input
  binding, complete-period ownership and aggregate membership, preserving automatic quarterly output.
- **Alternatives:** Reuse the existing exact waterfall kernels and source/Claim readers rather than
  add a second arithmetic engine. No new crate, dependency or automatic assurance population.
- **Gate served:** Plan §28.4.3 and `xtask check-amend`; crate ceilings, exact program totals
  and module-family checks remain enforced.
- **Approval:** approved by project owner via standing waiver recorded in BUDGET-AMEND-017, 2026-11-25
- **Authorization:** Applies the existing owner instruction, "yeah that's fine, I don't care at all
  about LoC budgets, they are dumb". BUDGET-AMEND-016 records its continued application until the owner
  changes the rule. This records no new owner approval. Retire this scope record if that rule changes.
