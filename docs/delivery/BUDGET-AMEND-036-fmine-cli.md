# BUDGET-AMEND-036 for `fmine-cli` (preserves unpushed pre-`4319a60a` local `033-fmine-cli.md` merge note)

- **Crate:** `fmine-cli`
- **Planned / ceiling before:** 75000 / 75000 (published upstream `BUDGET-AMEND-033-fmine-cli.md` in `4319a60a`; prior unpushed local merge note `033` had `74400 / 74400`, originally renumbered from unpushed `030`).
- **Actual:** 74572 nonblank Rust lines after merging `origin/main` (`4319a60a`: `assure_html.rs`, `assure_tables.rs`, `BD-330.S1`, `BD-063` comparative reserve replacement, `BD-070/BD-071`, `BD-345.S4`) with local `main` (`ca932dfa`: `assure_figures`, `bd-sjrh.1` count formats, `bd-8vsj` streaming `--ndjson`, `bd-ichd` shrunk model).
- **New planned:** 75000
- **New ceiling:** 75000
- **New scope:** Preserves the unpushed local `fmine-cli` merge-reconciliation record after restoring published upstream `BUDGET-AMEND-033-fmine-cli.md` (`75000 / 75000`). Merged actual LOC (`74572`) fits within upstream's `75000` ceiling with zero ceiling increase.
- **Gate served:** `GATE-BULL-01` and `GATE-LAYERS-00` (`xtask check-amend`).
- **Approval:** approved by project owner via standing waiver recorded in BUDGET-AMEND-017, 2026-11-25
- **Authorization:** Applies the previously recorded owner standing waiver in `docs/delivery/BUDGET-AMEND-017-fmine-cli.md` (same basis as `BUDGET-AMEND-027..033`); records no new independent owner signature beyond the standing rule.
