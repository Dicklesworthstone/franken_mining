# GATE-PIN-06: Coordinated `asupersync` 0.6.x Suite-Wide Bump Record

Verdict: **CONDITIONAL — WORKSPACE BUMPED TO `asupersync =0.6.2` WITH SINGLE-ID PASS; UNLINKED UPSTREAM SIBLINGS PENDING (`bd-s7mp.5`)**

- **Plan specification:** §27.5, §31.4 (`GATE-PIN-06`, `OPEN-B4-02`, `RISK-18`)
- **Date recorded:** 2026-12-10 (`bd-c36z.3` / `NB-19.3`)
- **Claim type (§33.1):** `Parity` (single-package-ID Cargo closure and pin alignment across linked foundations)

## Current State (`FACT`)

- **Linked foundations (`2/15` `franken-stack.lock` entries in `Cargo.lock`):**
  1. `asupersync =0.6.2` (`git_rev = "a5d23e8dd2c8d776bd02e2da8e38e6296600e84c"`, `FD-AS-00`) — pinned in `franken-stack.lock` and `[patch.crates-io]` in root `Cargo.toml`.
  2. `fsqlite =0.5.1` (`FD-FSQL-00`) — brings in `asupersync`, patched cleanly to the single `=0.6.2` package ID.
- **Closure & live protocol verification:**
  - `xtask check-int-as-001a` (`INT-AS-001a`) PASS: single `asupersync` package ID across all native targets, absent from `wasm32-unknown-unknown`, zero banned runtimes (`tokio`, `async-std`, `smol`, `futures-executor`, `actix-rt`). See [`INT-AS-001.md`](./INT-AS-001.md).
  - Live `asupersync =0.6.2` criteria 1–8 matrix PASS (24,000 `LabRuntime` runs + production parity). See [`INT-AS-001b.md`](./INT-AS-001b.md).
- **Non-blocking siblings:**
  - `frankengraphdb` (`FD-FGDB-00`) was retired via `KILL-2` ([`INT-FGDB-001.md`](./INT-FGDB-001.md)).
  - `franken_accounting` (`FD-FA-00`) runs strictly as an out-of-process subprocess (`L-4`, [`INT-FA-001.md`](./INT-FA-001.md)).
  - `frankensim` (`FD-FSIM-00`) is permanently lift-only via `KILL-3` ([`INT-FSIM-001.md`](./INT-FSIM-001.md)).

## Remaining Open Clause (`OPEN`)

- Nine `posture = "consume"` siblings (`fastmcp-rust`, `frankentui`, `frankensearch`, `franken_markdown`/`frankenmermaid`, `frankenscipy`, `frankenpandas`, `frankenjax`, `franken_networkx`) remain **unlinked** in `Cargo.lock` pending upstream `asupersync =0.6.2` + license-rider alignment. Re-admission is gated one sibling at a time under `bd-s7mp.5` (`NB-23.5`) and policed by `xtask check-int-honesty` (`bd-c36z.2`).
