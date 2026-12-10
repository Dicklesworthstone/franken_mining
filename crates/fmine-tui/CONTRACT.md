# CONTRACT.md — `fmine-tui`

## 1. Purpose
Adit inline-mode operations console and `INT-FTUI-001` gate (`BD-245`, plan §30.3, §34). Displays live and snapshot operational state across the five plan §30.3 telemetry surfaces—per-cell sync lag (`fmine-sync::version_vector`), telemetry ingest utilization `ρ` and continuity receipts (`fmine-telemetry::backpressure`), durable obligation queues (`fmine-runtime::obligations`), read-only posting slot states (`OB-POST` / §21.3), and typed refusal feeds (`fmine-evidence::CATALOG`)—talking to `<node>/fmined.sock` strictly through `fmine-service::socket::FminedClient`. Enforces inline scrollback-preserving rendering, colour-blind-safe palettes with explicit text status badges, terminal ANSI-escape sanitization, `INV-002` all-false no-claim footers, `INV-007` wall clearance, and zero authority write paths (`INT-FTUI-001`).

- **Crate:** `fmine-tui`
- **Layer:** U
- **Subsystem:** Adit
- **LOC budget:** 15,000 planned / 17,000 ceiling
- **Allowed Module Families:** `["snapshot", "app", "render", "daemon", "gate"]`

## 2. Inputs
- Live `fmined` node state via `fmine_service::node::FminedNode` or `<node>/fmined.sock` (`{"op":"status"}` through `fmine_service::socket::FminedClient`), or an explicit JSON/in-memory [`OpsSnapshot`].
- Per-cell [`fmine_sync::version_vector::LagReport`] / [`fmine_sync::version_vector::VersionVector`], [`fmine_telemetry::backpressure::ContinuityReceipt`]s, [`fmine_runtime::obligations::ObligationRegistry`], read-only posting slot rows, and [`fmine_evidence::Refusal`] feeds.
- Session [`fmine_claim::Confidentiality`] clearance (`INV-007`) and interactive navigation actions ([`TuiAction`], strictly read-only).
- Workspace `registries/verbs.toml` for `INT-FTUI-001` read-only verb verification.
- Dependencies: `fmine-core`, `fmine-evidence`, `fmine-claim`, `fmine-runtime`, `fmine-sync`, `fmine-telemetry`, `fmine-service` (`U -> V/S1/S0`, strictly downward per `L-1`; Unix socket I/O confined strictly to `fmine-service` per `BD-073` / `THREAT-MODEL-M0 T4`).

## 3. Outputs
- [`OpsSnapshot`] with canonical `TUI0` v1 BLAKE3 `snapshot_digest` (`INV-010`).
- Deterministic inline-mode [`FrameBuffer`] (`PlainText` and `InlineAnsi`) with `TUIF` v1 BLAKE3 `frame_digest`, preserving terminal scrollback (never entering alternate screen) and carrying the permanent `INV-002` no-claim footer.
- [`TuiGateReport`] (`INT-FTUI-001-STD-FALLBACK`, `frankentui_linked: false` while running on the pure-`std` inline backend; `NB-19.2`, Plan §34.2) with structured violations and canonical `TUIG` v1 BLAKE3 `gate_digest`.

## 4. Invariants
- `INT-FTUI-001` inline mode: Rendered ANSI output NEVER emits alternate-screen enter/exit escapes (`\x1b[?1049h`, `\x1b[?47h`, `\x1b[?1047h`).
- `INT-FTUI-001` zero authority write path: `fmine-tui` exposes ZERO authority-mutating actions and references ZERO write verbs outside `registries/verbs.toml` (all referenced CLI helper commands must be registered and `mutates_authority = false`).
- `INV-002`: Every snapshot and every rendered frame carries all four authority flags fixed to `false` (`reserve_disclosure_claim`, `execution_authorized`, `geotechnical_signoff`, `regulatory_compliance_claim`).
- `INV-007`: Session confidentiality clearance is verified before rendering any frame (`FMINE-REF-301` / `FMINE-REF-302`).
- `INV-010`: Bitwise-identical snapshots, frame renders, digests, and gate reports for identical inputs and virtual timestamps (`BTreeMap` ordering, fixed-point `rho_bps`, zero ambient clock reads inside library modules).
- Terminal hygiene: Control bytes and ANSI escape sequences in untrusted node/cell/refusal strings are stripped/escaped before rendering so terminal escape injection cannot occur.
- Conservation & catalogue integrity: Continuity receipts are verified via `ContinuityReceipt::verify()` (`FMINE-REF-505` on tamper) and all refusal codes are verified against `fmine_evidence::CATALOG` (`FMINE-REF-207` on unknown code).

## 5. Refusals
- `FMINE-REF-109` (exit 3): invalid viewport dimensions, malformed snapshot JSON, empty node/site identifier, or invalid panel/filter parameters.
- `FMINE-REF-207` (exit 3): `INT-FTUI-001` gate failure, unregistered refusal code in snapshot/posting rows, or `INV-002` flag violation in `fmined` status payload.
- `FMINE-REF-301` (exit 7): caller session lacks required MNPI wall clearance to inspect snapshot (`INV-007`).
- `FMINE-REF-302` (exit 7): caller session lacks required venture clearance to inspect snapshot (`INV-007`).
- `FMINE-REF-505` (exit 8): tampered or conservation-violating telemetry `ContinuityReceipt` digest.
- `FMINE-REF-506` (exit 5): unreadable `<node>/fmined.sock`, snapshot file, or `registries/verbs.toml`.

## 6. Determinism class
- `src/lib.rs`, `src/snapshot.rs`, `src/app.rs`, `src/render.rs`, `src/daemon.rs`, `src/gate.rs`, `src/main.rs`: `BitwisePortable` for all model construction, state transitions, fixed-point `ρ` calculations, inline frame rendering, ANSI sanitization, and `INT-FTUI-001` verification (live `fmined` socket polling reflects the daemon's current ledger state at the explicitly supplied timestamp).

## 7. Evidence class of outputs
- Rendered ops views and `INT-FTUI-001` gate reports are `Derived` read-only operational telemetry; `--demo` mode explicitly tags every header and frame as `SYNTHETIC` and never upgrades evidence (`INV-006`).

## 8. Validity domain
- Viewports `40..=320` columns by `12..=120` rows, UTF-8 snapshots up to `4 MiB`, live `<node>/fmined.sock` status endpoints (`fmine.fmined.status.v1`), and valid `registries/verbs.toml` (schema version 1). Authority mutations and control-system commands are permanently outside scope (`INV-002`, `INV-011`).

## 9. Oracles
- Live `FminedNode` + `FminedServer` Unix-socket end-to-end tests (`tests/bd_245_tui_ops_console.rs`) proving live polling of leases, running regions, read-only degraded mode (exit 4), sync lag via `fmine-sync::version_vector::detect_lag`, telemetry `ρ` & continuity receipts via `fmine-telemetry::backpressure`, durable obligations via `fmine-runtime::obligations`, posting slot states, and refusal catalogues.
- Planted `INT-FTUI-001` mutant tests (alternate-screen escape injection, missing `INV-002` footer, unregistered refusal code, mutating verb leak, ANSI escape injection in cell IDs, unauthorized MNPI/venture wall access) that MUST fail closed.

## 10. Known gaps
- `frankentui` (`ftui =0.9.0` in `franken-stack.lock`, `0.11.1` locally, `FD-FTUI-00`) is not linked in `Cargo.lock` pending `asupersync =0.6.2` convergence (`bd-s7mp.5`). `fmine-tui` implements the Elm-architecture (`Model`/`Msg`/`update`/`view`) inline-mode terminal ops console directly in pure std Rust over `fmine-service`/`fmine-sync`/`fmine-telemetry`/`fmine-runtime` and honestly reports `"gate":"INT-FTUI-001-STD-FALLBACK"`, `"frankentui_linked":false`, `"mode":"std_inline_fallback"` on `--check-gate` (`NB-19.2`, `bd-c36z.2`).
- Full raw-termios async keystroke polling over an `asupersync` terminal subscription loop will attach cleanly on top of [`OpsApp::update`] and [`render_frame`] once `FD-FTUI-00` lands.

## 11. Public API
- `snapshot`: `TUI_NO_CLAIM`, `Severity`, `SyncCellRow`, `IngestSiteRow`, `ObligationItem`, `ObligationQueueSummary`, `PostingSlotState`, `PostingSlotRow`, `RefusalRow`, `OpsSnapshot`
- `app`: `TuiPanel`, `RenderMode`, `PaletteMode`, `TuiAction`, `UpdateOutcome`, `OpsApp`, `parse_key_bytes`
- `render`: `MIN_COLS`, `MAX_COLS`, `MIN_ROWS`, `MAX_ROWS`, `FrameBuffer`, `sanitize_terminal_text`, `render_frame`, `render_inline_update`
- `daemon`: `snapshot_from_fmined_node`, `parse_fmined_status_json`, `parse_fmined_live_ipc_json`, `poll_fmined_socket` (`#[cfg(unix)]`), `demo_synthetic_snapshot`
- `gate`: `GATE_ID_STD_FALLBACK`, `RENDER_BACKEND_MODE`, `FRANKENTUI_LINKED`, `GateViolation`, `TuiGateReport`, `verify_int_ftui_001`, `verify_workspace_int_ftui_001`

## 12. Proof obligations
- `BD-245`, `INT-FTUI-001`: all 5 plan §30.3 ops panels (`SyncLag`, `IngestRho`, `Obligations`, `PostingSlots`, `Refusals`) plus `Overview` render deterministically in inline mode with zero alternate-screen escapes, permanent `INV-002` footer, `CATALOG` refusal parity, `ContinuityReceipt` tamper refusal (`FMINE-REF-505`), `INV-007` MNPI/venture wall refusal (`FMINE-REF-301`/`302`), terminal escape neutralization, zero write verbs outside `registries/verbs.toml`, live `FminedServer` Unix-socket polling, and live `fmine-tui` binary `--check-gate` / `--demo --once` execution.
