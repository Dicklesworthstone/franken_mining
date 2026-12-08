# BUDGET-AMEND-035 for `fmine-public` (merge reconciliation of `029`/`031` + `bd-sjrh.1` + `bd-8vsj`)

- **Crate:** `fmine-public`
- **Planned / ceiling before:** 31000 / 31000 (`BUDGET-AMEND-034-fmine-public.md` on `origin/main`; prior unpushed local `035` had 31800 / 31800).
- **Actual:** 31811 nonblank Rust lines after merging `origin/main` (`25d4940c`: `BD-330.S1` native copper HTML & workbook comparisons, `BD-064/BD-333` cumulative/annual cost waterfalls) with local `main` (`7514be12`: `bd-sjrh.1`, `bd-8vsj`, and nested `company_figures` PDF scope fix).
- **New planned:** 32200
- **New ceiling:** 32200
- **New scope:** Combined `fmine-public` public-assurance surface (`figures.rs`, `figures/workbook.rs`, comparative transcriptions, `bd-sjrh.1` citation audits, and bounded O(1)-memory `citation/stream.rs`) without shuffling production or test files into `crates/xtask/testdata/`.
- **Gate served:** `GATE-BULL-01` and `GATE-LAYERS-00` (`xtask check-amend`).
- **Approval:** approved by project owner via standing waiver recorded in BUDGET-AMEND-017, 2026-11-25
- **Authorization:** Applies the previously recorded owner standing waiver in `docs/delivery/BUDGET-AMEND-017-fmine-cli.md` (same basis as `BUDGET-AMEND-027..032`); records no new independent owner signature beyond the standing rule. Also supersedes our unpushed pre-merge `BUDGET-AMEND-029` (`29600`) after restoring `origin/main`'s published `BUDGET-AMEND-029` (`28500`).
