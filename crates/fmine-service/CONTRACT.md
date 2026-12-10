# CONTRACT.md — `fmine-service`

## 1. Purpose
Node composition crate producing the `fmined` daemon binary (`BD-119`, plan §26.6–§26.7, §30.3). One `fmined` runs per node in one of four explicit roles (`site`, `regional`, `enterprise`, `relay`), compiling its role `AppSpec` into `fmine_runtime::supervise::CompiledSupervisor`, holding single-writer cell leases with monotonic fencing epochs (`fmine-ledger`, `PO-BED-1`), optionally persisting `FMT-SEG-1` segments and `FMT-CAS-1` objects, enforcing read-only degraded mode (exit `4`) when a ledger writer escalates, isolating stale peers without halting local authority, and serving bounded local NDJSON IPC over `<node>/fmined.sock`.

- **Crate:** `fmine-service`
- **Layer:** V
- **Subsystem:** Adit
- **LOC budget:** 15,000 planned / 17,000 ceiling
- **Allowed Module Families:** `["config", "node", "socket"]`

## 2. Inputs
- CLI arguments / `config::NodeConfig`: `node_id`, `role` (`site | regional | enterprise | relay`), `data_dir`, optional `socket_path` (default `<data_dir>/fmined.sock`), initial local `cells`, initial `peers`, `persist_segments` toggle, optional `--clearance <path>` (`FMT-CLRN-1` recovery clearance verified at boot before clearing `ReadOnlyAuditRequired`), optional `--obligation-max-segment-bytes <bytes>` (rotating WAL threshold, default 16 MiB), and optional `Role::Site`-only `telemetry_policy` (`--telemetry-site`, `--telemetry-max-batch`, `--telemetry-ring-capacity`, `--telemetry-stride`).
- Explicit monotonic virtual timestamps (`now_ns: u64`) on `node::FminedNode` state transitions (so lab tests drive restart windows and escalations deterministically without ambient wall clocks).
- Bounded line-delimited JSON requests over `<node>/fmined.sock` (`ping`, `status`, `leases`, `version_vector`, `telemetry_status`, `ingest_telemetry`, `commit`, `reserve_obligation`, `resolve_obligation`, `open_durable_obligation`, `resolve_durable_obligation`, `abort_durable_obligation`, `obligation_status`, `claim_trace_historical`, `shutdown`; max 64 KiB per line).
- Dependencies: `fmine-authz`, `fmine-claim`, `fmine-core`, `fmine-evidence`, `fmine-ledger`, `fmine-object`, `fmine-projection`, `fmine-runtime`, `fmine-sync`, `fmine-telemetry` (`V -> S1 / S0` plus permitted V-layer DAG edge `fmine-service -> fmine-projection`). Dev-dependency: `fmine-lab` for `PO-BED-1` oracle verification in lab tests.

## 3. Outputs
- Binary `fmined` serving `<node>/fmined.sock` or emitting deterministic `--once-status` JSON (`fmine.fmined.status.v1`).
- `node::FminedNode` state transitions (`CellLease`, `CommitReceipt`, `Outcome`, deterministic `status_json`), on-disk `FMT-SEG-1` segments under `<data_dir>/segments/` when persistence is enabled, and structured `ServiceError` mapped to registered `FMINE-REF-*` refusal codes and §30.1 exit codes (including exit `4` for read-only degraded write refusals).
- Every status envelope sets all four `INV-002` authority flags (`reserve_disclosure_claim`, `execution_authorized`, `geotechnical_signoff`, `regulatory_compliance_claim`) to `false`.

## 4. Invariants
- **Role isolation (`BD-079`, §26.6):** `Ingest` runs only on `Role::Site`; `FinanceBridge` runs only on `Role::Enterprise`; `Role::Regional` and `Role::Relay` start neither (`daemon_lab::test_all_four_roles_compile_appspec_isolate_regions_and_enforce_inv_002`).
- **INV-002 (no authority claim):** all four authority flags are unconditionally `false` in every status payload.
- **PO-BED-1 (single-writer leases and fencing):** each local cell has at most one active writer lease per epoch; lease transfer monotonically increments the epoch; stale-epoch commits are refused (`FMINE-REF-502`) and lower-epoch replica batches are quarantined (`F6`) without mutating cell state (`daemon_lab::test_leases_fencing_epochs_and_po_bed_1_oracle`).
- **DESIGN (bd-119.1).** Persistent cells open and semantically replay the existing unsealed segment under its
  exclusive lock. The two synced restart grants advance both the epoch and acquisition point before serving
  writes. This fences earlier grants even when an old daemon issued a grant without saving it. A persisted
  `fmined/lease` names the node permitted to reopen the cell. Lease changes and admitted replica batches are
  synced before acknowledgment. An uncertain append fences writes on the node until a subsequent verified open.
- **Read-only degraded mode (`BD-079`, §26.7):** after `RESTARTS` (5) restarts within `WINDOW_NS` (60 s), the next `LedgerWriter` failure escalates to `Outcome::ReadOnly`, stops all ledger writers, revokes all active write leases, closes segment writer handles, and refuses all subsequent writes and writer restarts with exit `4` until a new process starts after `fmine doctor` verifies the hash chain (`daemon_lab::test_supervisor_restart_intensity_escalates_writer_to_read_only_exit_4_and_isolates_stale_peer`).
- **Live token time (`bd-sa9g`):** socket historical reads verify clearance against the daemon's host wall clock (`HostWallClock`). The caller's `now_ns` field remains syntactically paired with a token for wire compatibility but cannot change its validity window; clock errors refuse token-authorized reads (`FMINE-REF-506`) while token-free public reads remain available. The in-process `FminedNode` API retains explicit time for deterministic tests.
- **Peer-stale isolation:** `PeerSession` escalation marks only that peer stale while local authority writes and other peers remain healthy.
- **Sync version vectors & site telemetry backpressure (`BD-102`, `BD-242`, `PO-BED-7`):** `FminedNode::version_vector` and `sync_lag_report` expose live per-cell `fmine-sync` watermarks and lag/staleness classification; `enable_telemetry_ingest` / `ingest_telemetry_batch` wire `fmine-telemetry::backpressure::BoundedIngestEdge` strictly onto `Role::Site` with exact `admitted + dropped == offered` conservation and hashed `ContinuityReceipt`s (`daemon_lab::test_version_vector_sync_lag_and_site_telemetry_backpressure_over_ipc`).
- **Socket exclusivity & cleanup:** `socket::FminedServer` refuses to overwrite a live stream socket
  (`SocketInUse`). Stale recovery requires a refused connection and a matching filesystem socket identity.
  Shutdown removes the pathname only when it still names the observed bound socket
  (`daemon_lab::test_unix_socket_recovers_abandoned_stream_and_preserves_replacement_on_drop`).

## 5. Refusals
- `ServiceError::ReadOnlyDegraded` -> exit `4` (`FMINE-REF-502`): write, cell registration, or lease transfer attempted after ledger writer escalation (persisted across restart in `<data_dir>/read_only_audit_required.marker` until cleared by matching `--clearance`).
- `ServiceError::BudgetExhausted` -> exit `6` (`OnExhaust::RefuseBatch`, `FMINE-REF-502`) or exit `9` (`OnExhaust::Reconcile`), refusing before any authority mutation.
- `ServiceError::ClearanceInvalid` -> exit `8` (`FMINE-REF-505`): missing, corrupt, tampered, or head-mismatched `RecoveryClearance` on boot.
- `ServiceError::Obligation` -> exit `6` (`FMINE-REF-507`) on `PO-BED-5` region close leak, exit `8` (`FMINE-REF-505`) on rotating WAL corruption/torn-tail/gap.
- `ServiceError::Ledger` / `ServiceError::L0` -> preserves underlying `fmine-ledger` refusal codes (`FMINE-REF-502` on stale lease/epoch, `FMINE-REF-101` on conservation, `FMINE-REF-505` on chain/digest failure).
- `ServiceError::Supervisor` -> exit `4` (`FMINE-REF-502`) for `ReadOnly`, `FMINE-REF-502` for stopped/lifecycle conflicts, `FMINE-REF-107` for invalid role/region shape.
- `ServiceError::SocketInUse` / `ServiceError::Io` / `ServiceError::Protocol` -> `FMINE-REF-506` (foundation I/O) or `FMINE-REF-208` (malformed IPC request).
- CLI usage errors in `fmined` -> exit `2`.

## 6. Determinism class
`config` and `node` (`FminedNode` state machine) are `BitwisePortable` given identical inputs and explicit `now_ns` timestamps (ordered `BTreeMap`/`BTreeSet` state, zero ambient clocks or RNG). `socket` and `main` perform local OS socket/filesystem I/O and wall-clock stamping for live IPC requests.

## 7. Evidence class of outputs
Operational node status and ledger commit receipts; emits no domain `Claim`s and never elevates evidence classes (`INV-006`).

## 8. Validity domain
- Single-node local daemon serving `<node>/fmined.sock` over Unix domain sockets (`#[cfg(unix)]`).
- The socket address must fit the host's Unix pathname limit. For a deeply nested `--data-dir`, use
  `--socket` to select a shorter address. Invalid addresses are refused before creating their socket parent.
- Keep the socket directory under the daemon operator's control. Coordinate pathname changes with
  daemon startup and shutdown because the filesystem identity check and unlink are separate operations.
- Restart with the same `--data-dir`, `--cell` and recorded writer `--node-id`. A locked, torn, sealed or invalid
  segment refuses writable startup. Use the existing verifier and repair workflow for an interrupted append.
- Does not implement multi-host QUIC/ATP wire transport (`fmine-sync`), HTTP/MCP serving (`fmine-mcp`), or TUI rendering (`fmine-tui`).

## 9. Oracles
- `fmine_lab::oracles::check_po_bed_1_single_writer` verifying zero fencing violations over multi-transfer lease traces.
- `fmine_ledger::verify::verify_segment` verifying on-disk `FMT-SEG-1` segments written via live socket commits.
- Virtual-time supervisor lab suite and real `fmined` binary execution tests in `tests/daemon_lab.rs`.

## 10. Known gaps
- Live `RegionHost`, `BudgetMeter` (`commit_batch_metered`), rotating `RotatingObligationStore` (`<data_dir>/obligations/ob_NNNNNN.seg`), and persisted `ReadOnlyAuditMarker` + `--clearance` recovery gate are now wired (`NB-20.1`, `bd-87xv.1`).
- Live peer QUIC/ATP sync sessions and remote replication scheduling await `INT-ATP-001` (`BD-110`).
- Live `fmine-tui` streaming feed integration awaits downstream WP-17 beads (`BD-245`).

## 11. Public API
- `ServiceError`
- `config::{NodeConfig, CliArgs, parse_role, role_name, parse_cli_args}`
- `node::{STATUS_SCHEMA, NodeMode, CommitReceipt, WallCrossingLineageNode, FminedNode}`
- `socket::{MAX_IPC_LINE_BYTES, FminedServer, FminedClient}` (`#[cfg(unix)]`)
- Binary `fmined` (`--role`, `--node-id`, `--data-dir`, `--socket`, `--cell`, `--peer`, `--once-status`).

## 12. Proof obligations
- `BD-119` (`Daemon lab tests`, `tests/daemon_lab.rs`):
  - `daemon_lab::test_all_four_roles_compile_appspec_isolate_regions_and_enforce_inv_002`
  - `daemon_lab::test_supervisor_restart_intensity_escalates_writer_to_read_only_exit_4_and_isolates_stale_peer`
  - `daemon_lab::test_leases_fencing_epochs_and_po_bed_1_oracle`
  - `daemon_lab::test_unix_socket_ipc_persists_verified_fmt_seg_1_and_enforces_degraded_exit_4`
  - `daemon_lab::test_fmined_binary_once_status_across_roles`
- `bd-sa9g` (pinned read-only historical claim lineage IPC `claim_trace_historical` on `fmined.sock`, `fmined --ipc-send <socket>`, `node::FminedNode::{admit_lineage_cell, set_authz_keyring, attach_lineage_projection_at, catch_up_lineage_cell, query_historical_lineage}`):
  - `fmine-cli::tests/historical_lineage_cli::test_built_fmine_binary_reads_pinned_historical_lineage_and_stays_invariant_after_supersession`
  - `fmine-verify::tests/bd_sa9g_historical_lineage_client::test_bd_sa9g_historical_lineage_cli_mcp_supersession_walls_and_zero_writes`
- `bd-rxeb` (`BD-348` wall-crossing non-interference and `DisclosureCalendar` wired into `FminedNode::{set_disclosure_calendar, access_log_snapshot, verify_access_log_chain, evaluate_wall_crossing_lineage}`):
  - `fmine-verify::tests/bd_348_wall_non_interference::test_bd348_e2e_fmined_node_and_mcp_server_wall_crossing_boundaries`
- `fmine-sync` + `fmine-telemetry` live daemon integration (`FminedNode::{version_vector, sync_lag_report, enable_telemetry_ingest, ingest_telemetry_batch}` and `version_vector` / `telemetry_status` IPC):
  - `daemon_lab::test_version_vector_sync_lag_and_site_telemetry_backpressure_over_ipc`
