# CONTRACT.md — `fmine-sync`

## 1. Purpose
Bedrock's S1 offline-first site-to-enterprise replication and anti-entropy layer (plan §26.3, §26.7, §26.9, §26.13 GB-36; `BD-102`–`BD-108`):
- `manifest` (`BD-104`): plain chunk want/have manifest anti-entropy (`FMNE` + `SYNM`) and exact `GB-36` wire-size measurement vs Merkle set-diff;
- `transport` (`BD-105`): QUIC/TLS 1.3 transport policy over ATP with unconditional plaintext ban (`S3(d)`) and first-party macaroon authentication;
- `version_vector` (`BD-102`): per-cell watermarks (`FMNE` + `VVER`) and lag/staleness detection (`F1`);
- `sync_cert` (`BD-103`): RFC 6962 MMR prefix-consistency certificates (`FMNE` + `SCER`, `PO-BED-2`);
- `residency_plan` (`BD-107`): pre-transfer residency planner refusing disallowed exports with `FMINE-REF-303` before any bytes move;
- `gluing` (`BD-108`): cross-cell anchor gluing gate (`INV-012`, `F12`) blocking publication on dangling references;
- `receipt` (`BD-106`): durable `OB-SEAL` chunk receipts (`FMNE` + `OBSR`) enforcing request -> drain -> finalize and hard-kill resumability without ATP 0.6.0 journaling (`S3(e)`).
- `catchup` (`BD-267`, `GATE-SYNC-02`): multi-site (`>= 2` sites) 7-day partition catch-up verifier replaying real `Mmr`, `VersionVector`, `WantHaveManifest`, and RFC 6962 `SyncCert` wire round-trips under exact integer `10 Mbit/s` / `50%` availability link-window accounting (`<= 7,200 s` budget).

- **Crate:** `fmine-sync`
- **Layer:** S1
- **Subsystem:** Bedrock
- **LOC budget:** 16,000 planned / 18,000 ceiling
- **Allowed Module Families:** `["manifest", "transport", "version_vector", "sync_cert", "residency_plan", "gluing", "receipt", "catchup"]`

## 2. Inputs
- `CasManifest` and `CasStore` from `fmine-object` (`FMT-CAS-1`).
- `FmKeyRing`, `Macaroon`, and `ResidencyRegistry` from `fmine-authz`.
- `Mmr`, `DeltaBatch`, and cross-cell digest tables from `fmine-ledger`.
- Explicit caller-supplied timestamps (`now_ns: i64`; no ambient clock reads).

## 3. Outputs
- `WantHaveManifest`, `WantRequest`, `Gb36SizeReport` (`manifest.rs`).
- `AuthenticatedSyncSession` bound to mTLS 1.3 + verified first-party macaroon (`transport.rs`).
- `VersionVector`, `CellWatermark`, `LagReport` (`version_vector.rs`).
- `SyncCert` and `SyncApplyOutcome` (`sync_cert.rs`).
- `ResidencySyncPlan` (`residency_plan.rs`).
- `GluingGateDecision` (`gluing.rs`).
- `ObSealReceipt`, `ResumableTransfer`, and `QuiescenceProof` (`receipt.rs`).
- `IntermittentLinkProfile`, `MultiSiteCatchupInput`, `MultiSiteCatchupReport` (`catchup.rs`, `BD-267`, `GATE-SYNC-02`).

## 4. Invariants
- **GB-36 plain manifest superiority & hostile-wire hardening (`BD-104`):** `WantHaveManifest` encodes a 2,048-chunk (8 GiB block model) manifest in ~64 KiB against a ~0.94 MB Merkle set-diff at 30% change rate, and 12-cell version-vector anti-entropy in ~9.5 KB (`test_chunk_want_have_anti_entropy_and_gb36_wire_sizes`). `WantHaveManifest::from_bytes` and `SyncCert::from_bytes` enforce `1..=MAX_CHUNK_BYTES` (`chunk_size`), `1..=chunk_size` (`chunk.len`), and check serialized entry bytes against `Decoder::remaining()` before `Vec::with_capacity` to refuse pre-allocation OOM frames (`test_want_have_manifest_from_bytes_rejects_oom_count_and_invalid_chunk_size`).
- **Plaintext transport banned (`BD-105`, `S3(d)`):** any non-QUIC/TLS-1.3 transport scheme, non-TLS-1.3 handshake, zero peer certificate, wrong ALPN, or invalid/expired/wrong-site macaroon is refused before session establishment (`test_quic_tls_atp_transport_refuses_plaintext_and_verifies_macaroon`).
- **Per-cell version vectors (`BD-102`, `F1`):** lag detection identifies behind, ahead, epoch-diverged, and stale-partitioned cells without silently merging conflicting epochs (`test_version_vector_lag_detection_and_stale_partition_f1`).
- **Prefix consistency (`BD-103`, `PO-BED-2`):** every `SyncCert` is verified against `fmine_ledger::mmr::verify_consistency`; tampered roots or forged proofs refuse without mutating replica state (`test_sync_cert_po_bed_2_verifies_prefix_and_refuses_forged_history`).
- **Residency before bytes move (`BD-107`):** any cross-border transfer item failing `ResidencyRegistry::evaluate_transfer` aborts the entire transfer plan with `FMINE-REF-303` and schedules zero bytes (`test_residency_planner_refuses_disallowed_transfer_before_bytes_move_fmine_ref_303`).
- **Anchor gluing (`BD-108`, `INV-012`):** dangling cross-cell references block anchor publication with `NotObservable` or `Stale` (`test_gluing_gate_blocks_anchor_publish_on_dangling_cross_cell_ref`).
- **OB-SEAL hard-kill resume (`BD-106`, `PO-BED-3`, `S3(e)`):** mid-drain crash leaves `CasStore` root unpublished and resumes cleanly from the durable `ObSealReceipt`, publishing only after all chunks verify (`test_ob_seal_chunk_receipts_resume_after_hard_kill_request_drain_finalize`).

## 5. Refusals
`SyncError` maps via `SyncError::to_refusal()` to:
- `FMINE-REF-303` (`Residency303`, exit 7): cross-border transfer disallowed by `registries/residency.toml`.
- `FMINE-REF-301`/`302`/`304`/`505`: relayed from `fmine-authz::AuthzError`.
- `FMINE-REF-502` (`StaleAnchor502`, exit 6): stale partition, epoch divergence, or dangling cross-cell reference (`INV-012`).
- `FMINE-REF-505` (`DigestMismatch505`, exit 8): plaintext transport attempt (`S3(d)`), TLS policy violation, invalid `SyncCert`, codec/CRC corruption, or chunk mismatch.
- `FMINE-REF-506` (`InputMissingOrUnreadable506`, exit 5): CAS missing chunk or storage I/O refusal.

## 6. Determinism class
- `src/lib.rs`, `src/manifest.rs`, `src/transport.rs`, `src/version_vector.rs`, `src/sync_cert.rs`, `src/residency_plan.rs`, `src/gluing.rs`, `src/catchup.rs`: `BitwisePortable`.
- `src/receipt.rs`: `Exact` (interacts with `CasStore` filesystem persistence).

## 7. Evidence class of outputs
Replication manifests, sync certificates, residency plans, and transfer receipts are Bedrock authority/integrity artifacts, not physical `Claim`s; they never upgrade `EvidenceClass` (`INV-006`).

## 8. Validity domain
- Up to `1,048,576` chunk digests per `WantHaveManifest`, `1..=16 MiB` chunk size.
- QUIC/TLS 1.3 with ALPN `"fmine-atp/1"` and first-party HMAC-SHA256 macaroons (`FmKeyRing`).
- RFC 6962 MMR consistency proofs for non-empty prefix extensions (`1 <= from_seq <= to_seq`).

## 9. Oracles
- `test_chunk_want_have_anti_entropy_and_gb36_wire_sizes` (`src/manifest.rs`).
- `test_quic_tls_atp_transport_refuses_plaintext_and_verifies_macaroon` (`src/transport.rs`).
- `test_version_vector_lag_detection_and_stale_partition_f1` (`src/version_vector.rs`).
- `test_sync_cert_po_bed_2_verifies_prefix_and_refuses_forged_history` (`src/sync_cert.rs`).
- `test_residency_planner_refuses_disallowed_transfer_before_bytes_move_fmine_ref_303` (`src/residency_plan.rs`).
- `test_gluing_gate_blocks_anchor_publish_on_dangling_cross_cell_ref` (`src/gluing.rs`).
- `test_ob_seal_chunk_receipts_resume_after_hard_kill_request_drain_finalize` (`src/receipt.rs`).

## 10. Known gaps
- Live network socket / ATP 0.6.0 wire adapter waits on `INT-ATP-001` (`BD-110`) and `asupersync` 0.5.0 linkage (`BD-099`).
- 1,000-seed LabRuntime partition & crash chaos matrix belongs to `GATE-SYNC-01` (`BD-109`).
- `fuzz/fuzz_targets/sync_wire.rs` exercises all four wire decoders (`SYNM`, `VVER`, `SCER`, `OBSR`) with canonical round-trip assertions (10 s release+debug-assertions smoke run: `1,081,286` executions, `cov 517`, `ft 828`, `29 MiB` peak RSS, `0` findings); 24 h `PO-PORT-1` soak remains open under `bd-197`.
- Self-verified only; no independent review or multi-ISA CI run yet.

## 11. Public API
- `SyncError` (`to_refusal`)
- `manifest::{TAG_SYNC_MANIFEST, WantHaveManifest, WantRequest, Gb36SizeReport, diff_manifest, measure_gb36_comparison}`
- `transport::{ATP_ALPN_V1, TransportScheme, TlsPeerIdentity, AuthenticatedSyncSession}`
- `version_vector::{TAG_VERSION_VECTOR, CellWatermark, VersionVector, CellLagStatus, LagReport, detect_lag}`
- `sync_cert::{TAG_SYNC_CERT, SyncCert, ReplicaLogState, SyncApplyOutcome}`
- `residency_plan::{SyncTransferItem, PlannedTransfer, ResidencySyncPlan, plan_residency_filtered_sync}`
- `gluing::{GluingGateDecision, check_anchor_publish_gluing}`
- `receipt::{TAG_OB_SEAL_RECEIPT, TransferPhase, ObSealReceipt, QuiescenceProof, ResumableTransfer}`
- `catchup::{GATE_SYNC_02_MAX_SECONDS, GATE_SYNC_02_PARTITION_DAYS, GATE_SYNC_02_NOMINAL_BPS, IntermittentLinkProfile, SiteCellPartitionWorkload, SitePartitionWorkload, MultiSiteCatchupInput, CellCatchupReport, SiteCatchupReport, MultiSiteCatchupReport, run_multi_site_catchup}` (`BD-267`)

## 12. Proof obligations
- `BD-104` (`GB-36` wire sizes): `test_chunk_want_have_anti_entropy_and_gb36_wire_sizes` (`src/manifest.rs`).
- `BD-105` (`S3(d)` plaintext ban): `test_quic_tls_atp_transport_refuses_plaintext_and_verifies_macaroon` (`src/transport.rs`).
- `PO-BED-2` (`BD-103`): `test_sync_cert_po_bed_2_verifies_prefix_and_refuses_forged_history` (`src/sync_cert.rs`).
- `BD-107` (`FMINE-REF-303`): `test_residency_planner_refuses_disallowed_transfer_before_bytes_move_fmine_ref_303` (`src/residency_plan.rs`).
- `INV-012` (`BD-108`): `test_gluing_gate_blocks_anchor_publish_on_dangling_cross_cell_ref` (`src/gluing.rs`).
- `PO-BED-3` / `S3(e)` (`BD-106`): `test_ob_seal_chunk_receipts_resume_after_hard_kill_request_drain_finalize` (`src/receipt.rs`).
- `BD-267` (`GATE-SYNC-02` 2-site 7-day catch-up at 10 Mbit/s & 50% availability, honest overload failure, single-site & F6 epoch-divergence refusals): `catchup::tests::test_gate_sync_02_two_sites_7day_partition_catchup_under_2h_at_10mbit_50pct`, `catchup::tests::test_gate_sync_02_honestly_fails_when_backlog_exceeds_2h_physics_envelope`, `catchup::tests::test_gate_sync_02_refuses_single_site_and_epoch_divergence`.
