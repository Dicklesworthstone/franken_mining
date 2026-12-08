# BUDGET-AMEND-035 for `fmine-public` (merge reconciliation of `029`/`031` + `bd-sjrh.1` + `bd-8vsj`)

- **Crate:** `fmine-public`
- **Planned / ceiling before:** 30000 / 30000 (`BUDGET-AMEND-031-fmine-public.md` on `origin/main`; local pre-merge `BUDGET-AMEND-029` had 29600 / 29600).
- **Actual:** 31494 nonblank Rust lines after merging `origin/main` (`4319a60a`: `BD-330.S1` company quotations, annual workbook Claims checks, registered HTML workbook comparisons `html/workbooks.rs`, `BD-345.S4` copper sales, `BD-070/BD-071` comparative periods) with local `main` (`ca932dfa`: `bd-sjrh.1` full-envelope citation population audits and `bd-8vsj` streaming NDJSON citation audit).
- **New planned:** 31800
- **New ceiling:** 31800
- **New scope:** Combined `fmine-public` public-assurance surface (`figures.rs`, `figures/workbook.rs`, comparative transcriptions, `bd-sjrh.1` citation audits, and bounded O(1)-memory `citation/stream.rs`) without shuffling production or test files into `crates/xtask/testdata/`.
- **Gate served:** `GATE-BULL-01` and `GATE-LAYERS-00` (`xtask check-amend`).
- **Approval:** approved by project owner via standing waiver recorded in BUDGET-AMEND-017, 2026-11-25
- **Authorization:** Applies the previously recorded owner standing waiver in `docs/delivery/BUDGET-AMEND-017-fmine-cli.md` (same basis as `BUDGET-AMEND-027..032`); records no new independent owner signature beyond the standing rule. Also supersedes our unpushed pre-merge `BUDGET-AMEND-029` (`29600`) after restoring `origin/main`'s published `BUDGET-AMEND-029` (`28500`).
