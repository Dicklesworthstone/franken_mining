# BUDGET-AMEND-030 for `fmine-cli`

- **Crate:** `fmine-cli`
- **Planned / ceiling before:** 73500 / 73500 (`registries/loc_budget.toml`)
- **Actual:** 73755 nonblank Rust lines after merging `origin/main` (`32d1fa9a`, 23 commits) into `main` (`5aa20b04`, 84 commits).
- **New planned:** 74200
- **New ceiling:** 74200
- **New scope:** Combines local `assure_figures` / `bd-sjrh.1` saved-envelope auditing with `origin/main` cumulative cost, gold total cash cost basis, reconciliation posterior bounds, shipment settlement, capital ancestry hindcast, and BD-062 production GEO CLI paths, plus minimal headroom for immediate gap fixes without moving tests into `crates/xtask/testdata/`.
- **Gate served:** `GATE-BULL-01` and `GATE-LAYERS-00` (`xtask check-amend`).
- **Note:** Broader policy choice on the `include!()` / `#[path]` test files in `crates/xtask/testdata/` remains tracked under `NB-3`.
- **Approval:** approved by project owner directive during 2026-12-07 reality-check remediation (standing waiver in BUDGET-AMEND-017 also cited by base), 2026-12-07
