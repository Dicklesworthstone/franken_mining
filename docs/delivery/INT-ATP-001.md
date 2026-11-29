# INT-ATP-001: ATP Transfer Policy, Resumable Chunk Receipts, and Partition Matrix (`BD-110`)

Verdict: **PASS (in-tree policy, `OB-SEAL` resume, residency, and 1,000-seed lab partition matrix; live QUIC wire throughput belongs to `GATE-SYNC-02` / `BD-267`)**

- **Bead:** `BD-110` (`bd-110`, WP-05 Sync and lab)
- **Date:** 2026-11-29
- **Foundation row:** `FD-AS-00` (`franken-stack.lock`): `asupersync =0.6.2` (`git_rev = "a5d23e8dd2c8d776bd02e2da8e38e6296600e84c"`, tag `v0.6.2`). ATP is the QUIC/RaptorQ transfer subsystem under `FD-AS-00` (plan §31.4, §34.2, Appendix F.1), not a separate crate in `Cargo.lock`.
- **Tracked `Cargo.lock` (`FACT`, §34.2):**
  - `Cargo.lock` SHA-256: `76fee5d7a954ff23338010bfc0613e5373c2cb0e1ad5c645013be4e15f535932`
  - `asupersync =0.6.2` present in `Cargo.lock` (`git+https://github.com/Dicklesworthstone/asupersync?rev=a5d23e8dd2c8d776bd02e2da8e38e6296600e84c#a5d23e8dd2c8d776bd02e2da8e38e6296600e84c`), verified by `xtask check-all` (which executes `check-int-as-001a`, `check-deps`, `check-layers`, `check-caps`, `check-refusals`, and `THREAT-MODEL-M0 T4`).
- **Claim type (§33.1):** **Known answers** (deterministic policy refusal, crash-boundary `OB-SEAL` resume, `SyncCert` prefix-consistency proofs, and 1,000-seed partition/crash matrix with planted-fault negative controls). No live-network **Performance** claim is made here.
- **Plan specification:** §26.7 (`PO-BED-1`–`PO-BED-5`, `OB-SEAL`), §26.9 A2 (`SyncCert`), §26.12 (`GATE-SYNC-01`), §26.13 (`GB-36`), §31.4 S3(d)–(e), §34.2 (`INT-ATP-001`).

## Admission Criteria (`FACT`, plan §34.2)

| # | Criterion (plan §34.2) | Verdict | Evidence |
|---|---|---|---|
| 1 | **QUIC/TLS only (`S3(d)`, `BD-105`)** | PASS | `fmine-sync::transport::tests::test_quic_tls_atp_transport_refuses_plaintext_and_verifies_macaroon` and `fmine-verify::tests/int_atp_001::test_int_atp_001_end_to_end_quic_only_residency_ob_seal_resume_and_sync_cert` prove `PlaintextTcp`, `PlaintextUdp`, `UnauthenticatedTls`, TLS `< 1.3`, missing mTLS, wrong ALPN, expired macaroon, wrong-site macaroon, and zero-signature macaroon (`S3(b)`) all refuse before any bytes move. Static workspace gate `xtask check-all` (`THREAT-MODEL-M0 T4`) confirms zero `std::net` / `TcpStream` / `UdpSocket` usage in workspace production crates. |
| 2 | **Chunk-receipt resume without 0.6.0 ATP journaling (`S3(e)`, `BD-106`, `PO-BED-3`)** | PASS | `fmine-sync::receipt::tests::test_ob_seal_chunk_receipts_resume_after_hard_kill_request_drain_finalize` and `fmine-verify::tests/int_atp_001::test_int_atp_001_end_to_end_quic_only_residency_ob_seal_resume_and_sync_cert` prove `Request -> Drain -> Finalize` over `CasStore` + durable `OB-SEAL` receipt (`FMNE`+`OBSR`+CRC32C): tampered chunk bytes refuse with `FMINE-REF-505`, premature finalize refuses (`IncompleteTransfer`), mid-drain drop leaves no published CAS root, resume skips already-verified chunks, and finalize publishes the verified root and emits a `QuiescenceProof`. |
| 3 | **Lab partition matrix green (`GATE-SYNC-01`, `BD-109`)** | PASS | `docs/delivery/GATE-SYNC-01.md` (`crates/fmine-verify/tests/gate_sync_01.rs`): `1,000 / 1,000` seeded partition/link-drop/replay/lease-rotation/crash-at-boundary runs pass with `0` prefix divergences, `3,273 / 3,273` verified RFC 6962 `SyncCert`s, `1,000` `OB-SEAL` crash resumes across boundaries `0..=3`, `0` obligation leaks, and `5 / 5` planted-fault negative controls caught fail-closed (aggregate BLAKE3 digest `5a1441e591472ecd73e4b3c276a404af772b79387d522d435aa92e0e4bb71569`). |

## Supporting End-to-End Pipeline Checks (`FACT`)

- **Pre-transfer residency gate (`BD-107`, `FMINE-REF-303`):** `int_atp_001` loads the live workspace `registries/residency.toml` and verifies raw geoscience export (`PK -> CA`, `CELL-SITE(reko_diq)`) refuses before any bytes move with `FMINE-REF-303` (exit 7), while permitted aggregate production rollup plans cleanly (`16,384` bytes).
- **Plain `WantHaveManifest` anti-entropy (`BD-104`, `GB-36`):** `int_atp_001` reproduces the 2,048-chunk (8 GiB at 4 MiB/chunk) comparison at 30% churn (`614` changed chunks): raw digest table `65,536 B` (64 KiB) beats Merkle set-diff `943,104 B` (~0.94 MB).
- **RFC 6962 `SyncCert` verification (`BD-103`, `PO-BED-2`):** `int_atp_001` advances `ReplicaLogState` from `seq 1 -> 3`, verifies exact retransmission is idempotent (`SyncApplyOutcome::AlreadyApplied`), confirms single-byte wire tamper fails decode, and confirms a forged divergent prefix refuses and marks `replica.stale = true` without advancing `committed_seq`.

## Measured Verification Runs (`FACT`, 2026-11-29)

1. `cargo test -p fmine-sync --locked -j 4` (RCH worker `vmi1227854`, `x86_64-unknown-linux-gnu`, `rustc 1.100`): **`12 passed; 0 failed`** (`manifest`, `transport`, `version_vector`, `sync_cert`, `residency_plan`, `gluing`, `receipt` unit and contract suites).
2. `cargo clippy -p fmine-verify --test int_atp_001 --locked -j 4 -- -D warnings` (RCH worker `vmi1264463`): **PASS** (`6.9s` compile, zero warnings).
3. `cargo test -p fmine-verify --test int_atp_001 --locked -j 4 -- --nocapture` (RCH worker `vmi1149989`): **`1 passed; 0 failed`** (`0.10s` test execution).
4. `cargo run -p xtask --locked -j 4 -- check-all` (RCH worker `hz3`): **PASS** (exit `0`; includes `check-int-as-001a`, `check-layers`, `check-deps`, `check-caps`, `check-refusals`, `check-lifts`, `check-stack-lock`, and `THREAT-MODEL-M0 T4`).
5. `docs/delivery/GATE-SYNC-01.md` (`BD-109`, previously recorded): **`2 passed; 0 failed`** across `1,000` seeds + `5` planted faults, bit-identical across `vmi1153651` and `ovh-a`.

## Discrepancy & Open Scope Note (`OPEN` / Honesty Disclosure)

- **Exit code discrepancy on `SyncError::PlaintextBanned` (`OPEN`):** Plan §31.4 S3(d) writes *"Plaintext attempt → refusal (exit 7)"*, whereas `crates/fmine-sync/src/lib.rs:59-63` and `crates/fmine-sync/CONTRACT.md:48` (`BD-105`) map `PlaintextBanned` and `TlsPolicyViolation` to `RefusalCode::DigestMismatch505` (exit `8`) because `registries/refusals.toml` does not currently define a dedicated `3xx` plaintext-transport code. Both refuse fail-closed before any session is established; aligning the exit code to `7` requires adding a dedicated `3xx` refusal code in `registries/refusals.toml` (owner/registry change, `BD-328`).
- **Validity boundary:** This record covers the in-tree `fmine-sync` transport/residency/manifest/OB-SEAL/`SyncCert` protocols, static `xtask` network/dependency bans, and the 1,000-seed deterministic lab partition matrix (`GATE-SYNC-01`). Live QUIC/ATP wire socket transport, RaptorQ wire throughput, and 7-day multi-site catch-up timing are not executed here and remain gated on `GATE-SYNC-02` (`BD-267`).
