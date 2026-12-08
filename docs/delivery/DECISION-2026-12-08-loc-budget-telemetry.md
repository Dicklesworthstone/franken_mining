# Decision: Retire Hard LOC-Budget Gating to Non-Blocking Telemetry

- **Decision ID:** `decision:LOC-TELEMETRY-2026-12-08`
- **Date:** 2026-12-08
- **Status:** Adopted (Rule 0 owner directive)
- **Prior authorization:** `docs/delivery/BUDGET-AMEND-017-fmine-cli.md` (2026-11-25 standing owner waiver: *"yeah that's fine, I don't care at all about LoC budgets, they are dumb"*).
- **Direct authorization:** On 2026-12-08T17:53:21-05:00, following the end-to-end reality check audit at `4ede4a6a`, the project owner authorized converting hard LOC-budget amendment gating to non-blocking telemetry (`"do ALL of that stuff as per your recommendations"`).

## Observed Defect Class (AGENTS.md Rule 0.1)

FACT (`4ede4a6a`). Enforcing per-crate LOC ceilings as a hard `GATE-LAYERS-00` failure after the 2026-11-25 owner waiver produced two forms of pure ceremony without improving correctness:

1. **38 amendment boilerplate files** (`docs/delivery/BUDGET-AMEND-001`..`038`) plus recurring manual total-sum bumps in `registries/loc_budget.toml` and `crates/xtask/src/lib.rs` (including drift where commit `948ed325` updated `if` guards to `1,235,200 / 1,398,200` while leaving TOML header keys and error literals at `1,234,800 / 1,397,800`, tracked as `NB-15` / `bd-d3op`).
2. **31,709 lines of unit tests exiled via 67 `include!()` / `#[path]` directives** into `crates/xtask/testdata/` (`fmine-cli` 15,746L, `fmine-metrics` 7,101L, `fmine-public` 5,485L, `fmine-plant` 2,161L, `fmine-registry` 1,216L) solely to stay under per-crate line counts rather than co-locating tests with their owning modules.

## Decision

DESIGN.

1. `xtask::check_all` (`GATE-LAYERS-00`) **continues** to verify `registries/loc_budget.toml` structural integrity via `check_loc_budget` (all 59 crates present, `program_planned_loc == sum(planned_loc)`, `program_ceiling_loc == sum(ceiling_loc)`).
2. `xtask::check_all` **no longer fails** when `xtask::loc::check_amend` returns ceiling/plan overrun errors. Instead, `cargo run -p xtask -- check-all` emits non-blocking telemetry (`WARN [check-amend] (telemetry, non-blocking): ...`) alongside the `check-amend` and `check-loc-includes` JSON lines.
3. The standalone `xtask::loc::check_amend` library function and `cargo run -p xtask -- check-amend` CLI subcommand remain intact and tested (`test_synthetic_overrun_blocks_a_merge` continues to pass unchanged) so operators can still query budget deltas explicitly at any time.
4. Historical `BUDGET-AMEND-001`..`038` files are retained verbatim for auditability (no file deletion, `AGENTS.md` Rule 1).
5. Gradual fold-back of the 31,709 lines of external `include!()` tests is tracked separately under `bd-qrnz` (`NB-18`).

## Scope & Retirement

- **Concrete consumer:** `crates/xtask/src/lib.rs::check_all` and `crates/xtask/src/main.rs` (`check-all`).
- **Retirement condition:** Only if the project owner explicitly reinstates hard per-crate LOC blocking in a superseding decision document.
