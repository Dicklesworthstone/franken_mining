# BUDGET-AMEND-038 for `fmine-public` (`bd-sjrh.2` citation verification strengthening)

- **Crate:** `fmine-public`
- **Planned / ceiling before:** 32200 / 32200 (`BUDGET-AMEND-035-fmine-public.md`).
- **Actual:** 32339 nonblank Rust lines (`xtask loc`, adding `lo <= v <= hi` interval containment on waterfall bars and recomputed summary cross-checks for `waterfall.counts`, `published_cutoffs`, and `cross_vintage_ledger` in `citation/output.rs`, offset by deduplicating `WATERFALL_BAR_RULES` in `citation.rs`).
- **New planned:** 32600
- **New ceiling:** 32600
- **New scope:** Exact recomputed summary-count authentication (`count_mismatch` on tamper) and waterfall bar point-in-interval containment inside `crates/fmine-public/src/citation/output.rs` (`bd-sjrh.2`).
- **Gate served:** `GATE-BULL-01` and `GATE-LAYERS-00` (`xtask check-amend`).
- **Approval:** approved by project owner via standing waiver recorded in BUDGET-AMEND-017, 2026-11-25
- **Authorization:** Applies the previously recorded owner standing waiver in `docs/delivery/BUDGET-AMEND-017-fmine-cli.md` (same basis as `BUDGET-AMEND-027..037`) together with the 2026-12-08 Rule 0 owner approval (`docs/delivery/DECISION-2026-12-08-owner-gate-approvals.md`).
