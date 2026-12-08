# BUDGET-AMEND-029 for `fmine-public`

- **Crate:** `fmine-public`
- **Planned / ceiling before:** 29300 / 29300 (`registries/loc_budget.toml`)
- **Actual:** 29344 nonblank Rust lines after merging `origin/main` (`32d1fa9a`, 23 commits) into `main` (`5aa20b04`, 84 commits).
- **New planned:** 29600
- **New ceiling:** 29600
- **New scope:** Combines `bd-sjrh.1` full-envelope citation population audits with `origin/main` literal workbook locator resolution (`bd-504e`) and HTML filing basis checks, plus headroom for streaming citation checks without moving unit tests into `crates/xtask/testdata/`.
- **Gate served:** `GATE-BULL-01` and `GATE-LAYERS-00` (`xtask check-amend`).
- **Note:** Broader policy choice between test-inclusive ceilings (42,882 lines currently routed via `include!()` / `#[path]` into `crates/xtask/testdata/`) vs separate production/test budgets remains tracked under `NB-3` and is surfaced explicitly by `xtask check-loc`.
- **Approval:** approved by project owner directive during 2026-12-07 reality-check remediation (standing waiver in BUDGET-AMEND-017 also cited by base), 2026-12-07
