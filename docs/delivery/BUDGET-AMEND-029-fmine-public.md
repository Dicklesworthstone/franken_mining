# BUDGET-AMEND-029: company quotations and copper disclosure arithmetic

- **Crate:** `fmine-public`
- **Planned / ceiling now:** 24000 / 28000 (`registries/loc_budget.toml`; BUDGET-AMEND-018 approved 27960).
- **Actual:** 27968 nonblank Rust lines with copper sales; the prepared company-quotation addition
  brings the working tree to 28466 lines, within the new allowance.
- **New planned:** 28500
- **New ceiling:** 28500
- **New scope:** BD-330.S1 company quotations from reader-agreed, hash-checked filed-page readings,
  with explicit labels, source bindings and a separate projection digest; copper sales quantities
  through the existing disclosure-lint and quarterly-arithmetic paths (BD-059/BD-345).
- **Alternatives:** These source adapters belong to the existing public-filings charter. Moving them
  below `fmine-public` would require new dependency interfaces; compressing unrelated code solely to
  reduce the line count would not improve the product. Tests remain in the existing T-layer suites.
- **Gate served:** Plan §28.4.3 and the measured `xtask check-amend`. The ceiling check, owner-approval
  check, exact program totals and crate-scope checks remain enforced. No new crate or dependency.
- **Approval:** approved by project owner via standing waiver recorded in BUDGET-AMEND-017, 2026-11-25
- **Authorization:** This applies the previously recorded owner instruction in
  `docs/delivery/BUDGET-AMEND-017-fmine-cli.md`: "yeah that's fine, I don't care at all about LoC budgets,
  they are dumb". It records no new approval by the owner for this change. BUDGET-AMEND-016 states
  that the standing instruction remains in effect until the owner changes the line-admission rule;
  BUDGET-AMEND-027 applies the same authorization to a crate ceiling increase.
