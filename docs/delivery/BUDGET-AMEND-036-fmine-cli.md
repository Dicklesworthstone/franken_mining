# BUDGET-AMEND-036 for `fmine-cli` (preserves unpushed pre-`4319a60a` local `033-fmine-cli.md` merge note)

- **Crate:** `fmine-cli`
- **Planned / ceiling before:** 75000 / 75000 (published upstream `BUDGET-AMEND-033-fmine-cli.md` in `4319a60a`; prior unpushed local merge note `033` had `74400 / 74400`, originally renumbered from unpushed `030`).
- **Actual:** 74997 nonblank Rust lines after merging `origin/main` (`25d4940c`: `BD-347` issued table/HTML report supplements `reliance_binding/supplements.rs`, company evidence in issuance, `BD-064/BD-333` cumulative/annual waterfall CLI) with local `main` (`7514be12`).
- **New planned:** 75400
- **New ceiling:** 75400
- **New scope:** Combines published upstream `BUDGET-AMEND-033` (`75000`) plus `4319a60a..25d4940c` (`BD-347` supplements, `BD-064/BD-333` waterfalls) with local `assure_figures`, `bd-sjrh.1` count formats, `bd-8vsj` streaming `--ndjson`, and `bd-ichd` shrunk model, with modest headroom over 74,997 actual LOC.
- **Gate served:** `GATE-BULL-01` and `GATE-LAYERS-00` (`xtask check-amend`).
- **Approval:** approved by project owner via standing waiver recorded in BUDGET-AMEND-017, 2026-11-25
- **Authorization:** Applies the previously recorded owner standing waiver in `docs/delivery/BUDGET-AMEND-017-fmine-cli.md` (same basis as `BUDGET-AMEND-027..033`); records no new independent owner signature beyond the standing rule.
