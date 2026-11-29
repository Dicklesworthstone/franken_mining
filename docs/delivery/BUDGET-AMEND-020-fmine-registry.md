# BUDGET-AMEND-020: `fmine-registry`, FA books registry (`books.toml`)

- **Crate:** `fmine-registry`
- **Planned / ceiling now:** 8000 / 9000 (`registries/loc_budget.toml`; `BUDGET-AMEND-016` approved `New planned: 8400`)
- **Actual:** 8786 nonblank Rust lines with `bd-l7mc.1` (`crates/fmine-registry/src/books.rs` and workspace validation tests).
- **New planned:** 8900
- **New ceiling:** 9000 (unchanged)
- **New scope:** Strict TOML-subset loader and validator for `franken_accounting/registries/books.toml` (`bd-l7mc.1`, `ADR-ERP-MIRROR-01`, plan §21.3.2): `LedgerOfRecord` (`"fa"` | `"erp:[a-z0-9_-]+"`), unique `book_id`, at most one book per `(site, legal_entity, mode)`, structured `{"registry":"books.toml","rows":N,"fa":N,"erp":N}` log line, and negative/positive regression tests.
- **Gate served:** `GATE-LAYERS-00` (`xtask check-all` / `xtask check-amend`).
- **Approval:** approved by project owner via standing waiver (recorded in BUDGET-AMEND-016 and BUDGET-AMEND-017), 2026-11-29
- **Authorization:** Standing owner waiver recorded verbatim in `docs/delivery/BUDGET-AMEND-016-fmine-registry.md` and `docs/delivery/BUDGET-AMEND-017-fmine-cli.md`.
