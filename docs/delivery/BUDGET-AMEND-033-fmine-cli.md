# BUDGET-AMEND-033 for `fmine-cli` (renumbered from unpushed `030-fmine-cli.md` on merge of `9d14e6b8`)

- **Crate:** `fmine-cli`
- **Planned / ceiling before:** 74000 / 74000 (`BUDGET-AMEND-032-fmine-cli.md` on `origin/main`; prior local merge record `030` had 74200 / 74200).
- **Actual:** 74157 nonblank Rust lines after merging `origin/main` (`9d14e6b8`: `assure_tables.rs`, `BD-070/BD-071` replay composition, `BD-345.S4` copper sales, `BD-330.S1` report hooks) with local `main` (`ca932dfa`: `assure_figures`, `bd-sjrh.1` count formats, `bd-8vsj` streaming `--ndjson`, `bd-ichd` shrunk model).
- **New planned:** 74400
- **New ceiling:** 74400
- **New scope:** Combines local `assure_figures` / `bd-sjrh.1` / `bd-8vsj` / `bd-ichd` CLI surface with upstream `assure_tables.rs` and `32d1fa9a..9d14e6b8` CLI paths without shuffling tests into `crates/xtask/testdata/`.
- **Gate served:** `GATE-BULL-01` and `GATE-LAYERS-00` (`xtask check-amend`).
- **Approval:** approved by project owner via standing waiver recorded in BUDGET-AMEND-017, 2026-11-25
- **Authorization:** Applies the previously recorded owner standing waiver in `docs/delivery/BUDGET-AMEND-017-fmine-cli.md` (same basis as `BUDGET-AMEND-027..032`); records no new independent owner signature beyond the standing rule.
