# ADR-RUNTIME-POSTURE-01: Synchronous `std` Production Posture and Unlinked Sibling Admission (`NB-9/10`)

- **Status:** Accepted (2026-12-07, `bd-1q0i`, M0–M2 posture; revisit at M5 `GATE-SYNC-02`)
- **Claim type:** DESIGN (with FACT measurements from `Cargo.lock` / `cargo metadata --locked --offline`)

## Context

`franken-stack.lock` pins 15 FrankenSuite foundations, while live `Cargo.lock` currently links **2** directly:
- `asupersync =0.6.2` (direct dep of `fmine-lab`, dev-dep of `fmine-verify`, transitive in `fsqlite =0.5.1`).
- `fsqlite =0.5.1` (direct dep of `fmine-projection`).

The remaining production crates (`fmine-cli`, `fmine-runtime`, `fmine-service`/`fmined`, `fmine-mcp`, `fmine-tui`) compile and run synchronously on Rust `std` (plus `lz4_flex =0.14.2` in `fmine-io`, `rustix =1.1.6` in `fmine-runtime`, and `ed25519-dalek =2.2.0` in `fmine-fa-bridge`).

## Decision

1. **Synchronous `std` for M0–M2 production binaries (DESIGN).** Keeping `fmine`, `fmine-verify`, `fmine-mcp`, `fmine-tui`, and single-node `fmined` synchronous and free of an async executor is an intentional M0–M2 auditability and minimal-closure posture (34 workspace crates + 2 direct crates.io deps in `fmine-cli`). `asupersync =0.6.2` continues to verify protocol determinism, cancellation, and region/obligation quiescence via `LabRuntime` in `fmine-lab` and `fmine-verify` (`INT-AS-001b`). Direct production wiring of `asupersync` into `fmined` / `fmine-runtime` is deferred until live multi-host QUIC/ATP replication (`GATE-SYNC-02`, M5).
2. **Honest status of unlinked `franken-stack.lock` siblings (FACT & OPEN).**
   - `franken_accounting`: subprocess-only by constitution (§1.5); never linked as a crate. Current status: `PARTIAL` (`docs/delivery/INT-FA-001.md`: `XAU_OZ` & `10^5` release scale pending).
   - `frankensim`: lift-only (`registries/lifts.toml`, verified by `xtask check-lifts`).
   - `frankengraph` / `frankensearch`: recorded `fsqlite` fallbacks (`INT-FGDB-001.md`, `INT-FSEARCH-001.md`).
   - `fastmcp-rust` (`bd-244` closed on `std` JSON-RPC stdio adapter) and `frankentui` (`bd-245` closed on `std` terminal adapter): **not linked in `Cargo.lock`**. Any future adoption of the upstream crates requires a new explicit admission bead under §34.2 without retroactively implying the earlier fallback close linked them.
   - `franken_markdown` / `frankenmermaid`: optional rendering adapters, currently implemented with deterministic `std` Markdown rendering in `fmine-report`.
   - Numerics suite (`fsci`, `fp`, `fnp`, `fj`, `fsym`, `fnx`): tracked under `docs/delivery/INT-NUM-001.md` (`PENDING`).

## Consequences

- `fmine-cli`'s M0 threat surface remains minimal and fully auditable without tokio or an embedded executor (`tokio 1.54.1` appears only in all-target `Cargo.lock` under an unset `emscripten` cfg of `wasm-bindgen-futures`, absent from native closures).
- Documentation (`INT-AS-001b.md`, `THREAT-MODEL-M0.md`, `README.md`) must never state or imply that unlinked siblings are compiled into `fmine` until `Cargo.lock` actually contains them (`xtask check-stack-lock` continues to enforce `franken-stack.lock` ↔ Appendix F.1 parity).
