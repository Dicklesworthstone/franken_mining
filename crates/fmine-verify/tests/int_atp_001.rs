//! `INT-ATP-001` (`BD-110`, plan §26.7, §31.4 S3(d)–(e), §34.2) end-to-end ATP admission test.
//!
//! Verifies all three in-tree `INT-ATP-001` criteria together in one pipeline:
//! 1. **QUIC/TLS 1.3 only (`S3(d)`, `BD-105`)**: `PlaintextTcp`, `PlaintextUdp`,
//!    `UnauthenticatedTls`, TLS < 1.3, missing mTLS, zero-sig macaroon (`S3(b)`), wrong ALPN,
//!    expired token, and wrong-site token all refuse before any bytes move.
//! 2. **Pre-transfer residency gate (`BD-107`, `FMINE-REF-303`)**: loaded directly from live
//!    workspace `registries/residency.toml`; disallowed raw cross-border export (`PK -> CA`)
//!    refuses before bytes move, while permitted aggregate export passes.
//! 3. **Chunk-receipt resume without 0.6.0 ATP journaling (`S3(e)`, `BD-106`, `PO-BED-3`)**:
//!    `WantHaveManifest` anti-entropy (`GB-36`), durable `OB-SEAL` receipt (`FMNE`+`OBSR`),
//!    mid-drain crash + corrupted chunk rejection + zero premature root publication + resume
//!    without re-transferring verified chunks + `QuiescenceProof` + `SyncCert` (`PO-BED-2`).

use std::collections::BTreeSet;
use std::path::PathBuf;

use fmine_authz::macaroon::{Caveat, FmKeyRing, KeyId, PrincipalKind, SecretKey};
use fmine_authz::residency::{DataClass, ResidencyRegistry};
use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::RefusalCode;
use fmine_ledger::mmr::Mmr;
use fmine_object::cas::{CasManifest, chunk_bytes};
use fmine_object::store::CasStore;
use fmine_sync::SyncError;
use fmine_sync::manifest::{WantHaveManifest, diff_manifest, measure_gb36_comparison};
use fmine_sync::receipt::{ResumableTransfer, TransferPhase};
use fmine_sync::residency_plan::{SyncTransferItem, plan_residency_filtered_sync};
use fmine_sync::sync_cert::{ReplicaLogState, SyncApplyOutcome, SyncCert};
use fmine_sync::transport::{
    ATP_ALPN_V1, AuthenticatedSyncSession, TlsPeerIdentity, TransportScheme,
};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn test_int_atp_001_end_to_end_quic_only_residency_ob_seal_resume_and_sync_cert() {
    let root = workspace_root();

    // 1. S3(d) QUIC/TLS 1.3 + mTLS + first-party Macaroon transport gate.
    let active_key = SecretKey::from_bytes([0x42; 32], "atp-active").expect("active key");
    let ring = FmKeyRing::with_derived_retired(
        KeyId::new("atp-k1").expect("kid"),
        active_key,
        b"int-atp-001-retired-seed",
    )
    .expect("keyring");
    let token = ring
        .mint(
            "tok-atp-reko-diq-001",
            "fmine-sync://reko_diq",
            vec![
                Caveat::Principal {
                    kind: PrincipalKind::Service,
                    id: "site-edge-reko-diq".to_string(),
                },
                Caveat::Scope("sync".to_string()),
                Caveat::Site("reko_diq".to_string()),
                Caveat::IssuedAtNs(1_000),
                Caveat::ExpiresAtNs(10_000),
            ],
        )
        .expect("mint macaroon");
    let peer = TlsPeerIdentity {
        peer_node_id: "site-edge-reko-diq".to_string(),
        tls_version_1_3: true,
        mtls_verified: true,
        peer_cert_sha256: sha256(b"reko-diq-mtls-cert-v1"),
        alpn: ATP_ALPN_V1.to_string(),
    };

    for banned in [TransportScheme::PlaintextTcp, TransportScheme::PlaintextUdp] {
        let err =
            AuthenticatedSyncSession::establish(banned, &peer, &token, &ring, "reko_diq", 2_000)
                .expect_err("plaintext ATP transport must refuse");
        assert!(matches!(err, SyncError::PlaintextBanned { .. }));
    }
    assert!(matches!(
        AuthenticatedSyncSession::establish(
            TransportScheme::UnauthenticatedTls,
            &peer,
            &token,
            &ring,
            "reko_diq",
            2_000,
        ),
        Err(SyncError::TlsPolicyViolation { .. })
    ));

    // TLS < 1.3, missing mTLS, wrong ALPN, expired macaroon, and wrong-site macaroon must refuse.
    let mut tls12_peer = peer.clone();
    tls12_peer.tls_version_1_3 = false;
    assert!(matches!(
        AuthenticatedSyncSession::establish(
            TransportScheme::QuicTls13Atp,
            &tls12_peer,
            &token,
            &ring,
            "reko_diq",
            2_000,
        ),
        Err(SyncError::TlsPolicyViolation { .. })
    ));

    let mut no_mtls_peer = peer.clone();
    no_mtls_peer.mtls_verified = false;
    assert!(matches!(
        AuthenticatedSyncSession::establish(
            TransportScheme::QuicTls13Atp,
            &no_mtls_peer,
            &token,
            &ring,
            "reko_diq",
            2_000,
        ),
        Err(SyncError::TlsPolicyViolation { .. })
    ));

    let mut wrong_alpn_peer = peer.clone();
    wrong_alpn_peer.alpn = "http/1.1".to_string();
    assert!(matches!(
        AuthenticatedSyncSession::establish(
            TransportScheme::QuicTls13Atp,
            &wrong_alpn_peer,
            &token,
            &ring,
            "reko_diq",
            2_000,
        ),
        Err(SyncError::TlsPolicyViolation { .. })
    ));

    assert!(matches!(
        AuthenticatedSyncSession::establish(
            TransportScheme::QuicTls13Atp,
            &peer,
            &token,
            &ring,
            "reko_diq",
            10_001,
        ),
        Err(SyncError::TlsPolicyViolation { .. })
    ));

    assert!(matches!(
        AuthenticatedSyncSession::establish(
            TransportScheme::QuicTls13Atp,
            &peer,
            &token,
            &ring,
            "lumwana",
            2_000,
        ),
        Err(SyncError::TlsPolicyViolation { .. })
    ));

    let mut zero_sig = token.clone();
    zero_sig.signature = [0u8; 32];
    assert!(matches!(
        AuthenticatedSyncSession::establish(
            TransportScheme::QuicTls13Atp,
            &peer,
            &zero_sig,
            &ring,
            "reko_diq",
            2_000,
        ),
        Err(SyncError::Authz(_))
    ));

    let session = AuthenticatedSyncSession::establish(
        TransportScheme::QuicTls13Atp,
        &peer,
        &token,
        &ring,
        "reko_diq",
        2_000,
    )
    .expect("valid QUIC/TLS 1.3 + mTLS + Macaroon session established");
    assert_eq!(session.site, "reko_diq");

    // 2. BD-107 pre-transfer residency gate against live registries/residency.toml.
    let residency =
        ResidencyRegistry::load_from_root(&root).expect("load workspace registries/residency.toml");
    let instruments = BTreeSet::new();

    // Raw geoscience export PK -> CA is disallowed (FMINE-REF-303, exit 7) before any bytes move.
    let disallowed_raw = vec![SyncTransferItem {
        cell_id: "CELL-SITE(reko_diq)".to_string(),
        origin_country: "PK".to_string(),
        destination_country: "CA".to_string(),
        data_class: DataClass::Geoscience,
        is_aggregate: false,
        payload_bytes: 16_384,
    }];
    let res_err = plan_residency_filtered_sync(&residency, &disallowed_raw, &instruments)
        .expect_err("raw PK->CA geoscience export must refuse with FMINE-REF-303");
    let res_ref = res_err.to_refusal();
    assert_eq!(res_ref.code, RefusalCode::Residency303.as_str());
    assert_eq!(res_ref.exit_code, 7);

    // Aggregate production export PK -> CA is allowed by registries/residency.toml.
    let allowed_agg = vec![SyncTransferItem {
        cell_id: "CELL-SITE(reko_diq)".to_string(),
        origin_country: "PK".to_string(),
        destination_country: "CA".to_string(),
        data_class: DataClass::Production,
        is_aggregate: true,
        payload_bytes: 16_384,
    }];
    let plan = plan_residency_filtered_sync(&residency, &allowed_agg, &instruments)
        .expect("aggregate PK->CA production rollup allowed");
    assert_eq!(plan.transfers.len(), 1);
    assert_eq!(plan.total_planned_bytes, 16_384);

    // 3. BD-104 GB-36 plain WantHaveManifest vs Merkle set-diff sizing + S3(e) OB-SEAL resume.
    let gb36_chunk_size: u32 = 4 * 1024 * 1024;
    let gb36_chunks: Vec<(Digest32, u32)> = (0u32..2_048)
        .map(|i| (sha256(&i.to_le_bytes()), gb36_chunk_size))
        .collect();
    let gb36_manifest = WantHaveManifest::from_chunk_digests(gb36_chunk_size, gb36_chunks)
        .expect("build GB-36 2,048-chunk manifest");
    let gb36 = measure_gb36_comparison(&gb36_manifest, 614, 12, 24);
    assert!(
        gb36.plain_manifest_wins,
        "GB-36: plain manifest ({}) must beat Merkle set-diff ({})",
        gb36.encoded_manifest_bytes, gb36.merkle_diff_bytes
    );
    assert_eq!(gb36.raw_manifest_bytes, 65_536);
    assert_eq!(gb36.merkle_diff_bytes, 943_104);

    let payload: Vec<u8> = (0u32..16_384).map(|i| ((i * 31 + 7) % 251) as u8).collect();
    let chunked = chunk_bytes(&payload, 4_096).expect("chunk 16 KiB payload into 4x 4 KiB");
    assert_eq!(chunked.len(), 4);
    let chunk_refs = chunked.iter().map(|(r, _)| *r).collect();
    let manifest = CasManifest::from_chunks("application/vnd.fmine.rollup.v1", 4_096, chunk_refs)
        .expect("build FMT-CAS-1 manifest");

    let want_have = WantHaveManifest::from_cas_manifest(&manifest).expect("build WantHaveManifest");
    let mut local_have = BTreeSet::new();
    // Simulate enterprise already holding chunk 0 from an earlier sync.
    local_have.insert(chunked[0].0.sha256);
    let want = diff_manifest(&want_have, &local_have);
    assert_eq!(want.already_have_chunks, 1);
    assert_eq!(want.missing_chunks.len(), 3);
    assert_eq!(want.missing_bytes, 3 * 4_096);

    let tmp_guard = TempDirGuard(
        std::env::temp_dir().join(format!("fmine_int_atp_001_{}", std::process::id())),
    );
    let tmp = &tmp_guard.0;
    let _ = std::fs::remove_dir_all(tmp);
    std::fs::create_dir_all(tmp).expect("create temp dir");
    let store = CasStore::open(tmp.join("cas")).expect("open CasStore");
    let receipt_path = tmp.join("ob_seal.obsr");

    // Request -> Drain chunks 0..2 -> Reject corrupt chunk 2 -> Simulate crash (drop ResumableTransfer).
    {
        let mut xfer = ResumableTransfer::start_request(
            "xfer-atp-001",
            "lease-reko-diq-e1",
            manifest.clone(),
            &receipt_path,
        )
        .expect("start_request");
        assert_eq!(xfer.receipt().phase, TransferPhase::Requested);
        xfer.drain_chunk(&store, chunked[0].0.sha256, chunked[0].1, &receipt_path)
            .expect("drain chunk 0");
        xfer.drain_chunk(&store, chunked[1].0.sha256, chunked[1].1, &receipt_path)
            .expect("drain chunk 1");

        // Tampered chunk bytes MUST refuse regardless of transport (S3(d) end-to-end verification).
        let mut corrupt = chunked[2].1.to_vec();
        corrupt[0] ^= 0xFF;
        let corrupt_err = xfer
            .drain_chunk(&store, chunked[2].0.sha256, &corrupt, &receipt_path)
            .expect_err("corrupted chunk bytes must refuse");
        assert_eq!(
            corrupt_err.to_refusal().code,
            RefusalCode::DigestMismatch505.as_str()
        );

        // Premature finalize before all chunks verify MUST refuse (PO-BED-3).
        assert!(matches!(
            xfer.finalize(&store, &receipt_path),
            Err(SyncError::IncompleteTransfer { missing_chunks: 2 })
        ));
        assert!(!store.has_manifest(&manifest.root_digest));
    }

    // Resume directly from durable OB-SEAL receipt (no 0.6.0 ATP journal needed, S3(e)).
    let mut resumed =
        ResumableTransfer::resume_from_receipt(&receipt_path).expect("resume from OB-SEAL receipt");
    assert_eq!(resumed.receipt().phase, TransferPhase::Draining);
    let remaining = resumed.receipt().remaining_chunks();
    assert_eq!(
        remaining.len(),
        2,
        "verified chunks 0 & 1 are NOT re-requested"
    );
    assert!(!store.has_manifest(&manifest.root_digest));

    for cref in remaining {
        let (_, bytes) = chunked
            .iter()
            .find(|(r, _)| r.sha256 == cref.sha256)
            .expect("chunk bytes");
        resumed
            .drain_chunk(&store, cref.sha256, bytes, &receipt_path)
            .expect("drain resumed chunk");
    }
    let quiescence = resumed
        .finalize(&store, &receipt_path)
        .expect("finalize after 100% verified chunks");
    assert_eq!(quiescence.published_root, manifest.root_digest);
    assert_eq!(quiescence.total_chunks, 4);
    assert!(store.has_manifest(&manifest.root_digest));
    assert_eq!(
        store
            .read_object(&manifest.root_digest)
            .expect("read published object"),
        payload
    );

    // 4. PO-BED-2 SyncCert RFC 6962 prefix-consistency proof verified across the synced batches.
    let mut mmr = Mmr::new();
    let b1 = sha256(b"atp-batch-1");
    let b2 = sha256(b"atp-batch-2");
    let b3 = sha256(b"atp-batch-3");
    mmr.push(b1.as_bytes()).expect("push batch 1");
    let root_1 = mmr.root();
    mmr.push(b2.as_bytes()).expect("push batch 2");
    mmr.push(b3.as_bytes()).expect("push batch 3");
    let cert = SyncCert::build_from_mmr("CELL-SITE(reko_diq)", 1, &mmr, 1, 3)
        .expect("build SyncCert from MMR");

    let mut replica = ReplicaLogState {
        cell_id: "CELL-SITE(reko_diq)".to_string(),
        highest_epoch: 1,
        committed_seq: 1,
        mmr_root: root_1,
        stale: false,
    };
    let outcome = replica
        .verify_and_apply(&cert)
        .expect("apply valid SyncCert");
    assert_eq!(
        outcome,
        SyncApplyOutcome::Advanced {
            new_seq: 3,
            new_root: mmr.root(),
        }
    );
    assert_eq!(replica.committed_seq, 3);
    assert_eq!(replica.mmr_root, mmr.root());
    assert!(!replica.stale);

    // Exact retransmission is idempotent.
    assert_eq!(
        replica.verify_and_apply(&cert).expect("idempotent replay"),
        SyncApplyOutcome::AlreadyApplied
    );

    // Offline verification of the wire SyncCert bytes succeeds, and one-byte tamper fails.
    let wire = cert.to_bytes();
    let parsed = SyncCert::from_bytes(&wire).expect("decode wire SyncCert");
    assert_eq!(parsed, cert);
    let mut tampered_wire = wire;
    if let Some(last) = tampered_wire.last_mut() {
        *last ^= 0x01;
    }
    assert!(SyncCert::from_bytes(&tampered_wire).is_err());

    // Diverged prefix / tampered consistency proof marks replica stale without advancing seq (PO-BED-2).
    let mut forged = cert;
    forged.from_seq = 3;
    forged.to_seq = 4;
    forged.mmr_root_before = sha256(b"forged-divergent-prefix");
    let err = replica
        .verify_and_apply(&forged)
        .expect_err("diverged SyncCert must refuse");
    assert!(matches!(
        err,
        SyncError::SyncCertInvalid { .. } | SyncError::Mmr(_)
    ));
    assert!(replica.stale);
    assert_eq!(replica.committed_seq, 3);
}
