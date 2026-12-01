//! Determinism: BitwisePortable
//!
//! Multi-site 7-day partition catch-up protocol verifier (`BD-267` / `GATE-SYNC-02`, plan §26, §39 WP-17).
//!
//! Exercises the real Bedrock S1 replication primitives end-to-end across `>= 2` sites after a
//! multi-day WAN partition:
//! 1. Per-cell [`VersionVector`] serialization & [`detect_lag`] (F1 split-brain/divergence guard);
//! 2. [`WantHaveManifest`] wire framing & [`diff_manifest`] CAS chunk deduplication (`GB-36`);
//! 3. Real [`Mmr`] commit replay, RFC 6962 [`SyncCert`] wire round-trip (`FMNE`+`SCER`), and
//!    [`ReplicaLogState::verify_and_apply`] prefix-consistency enforcement (`PO-BED-2`);
//! 4. Exact integer transfer-time accounting over an intermittent link (`10 Mbit/s`, `50%`
//!    availability duty cycle, explicit QUIC/TLS 1.3 + ATP framing overhead and per-outage
//!    reconnect cost, assuming `OB-SEAL` chunk-level durability across outages so verified chunks
//!    are never retransmitted).
//!
//! Pure integer (`u64`/`u128`) arithmetic; zero floating-point, zero ambient clocks, zero I/O.

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_ledger::mmr::Mmr;

use crate::SyncError;
use crate::manifest::{WantHaveManifest, diff_manifest};
use crate::sync_cert::{ReplicaLogState, SyncApplyOutcome, SyncCert};
use crate::version_vector::{CellLagStatus, CellWatermark, VersionVector, detect_lag};

/// Canonical `GATE-SYNC-02` wall-clock budget: 2 hours = 7,200 seconds.
pub const GATE_SYNC_02_MAX_SECONDS: u64 = 7_200;

/// Canonical `GATE-SYNC-02` partition length: 7 days.
pub const GATE_SYNC_02_PARTITION_DAYS: u32 = 7;

/// Canonical `GATE-SYNC-02` nominal link rate: 10 Mbit/s.
pub const GATE_SYNC_02_NOMINAL_BPS: u64 = 10_000_000;

/// Intermittent WAN link parameters for `GATE-SYNC-02` (`10 Mbit/s`, `50%` availability).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntermittentLinkProfile {
    /// Nominal line rate in bits per second (e.g. `10_000_000` for 10 Mbit/s).
    pub nominal_bps: u64,
    /// Protocol framing overhead in basis points (`0..=5_000`, e.g. `500` = 5% QUIC/TLS+ATP overhead).
    pub protocol_overhead_bps: u32,
    /// Duration of each continuous up window in seconds (e.g. `120` s).
    pub window_up_sec: u64,
    /// Duration of each continuous outage window in seconds (e.g. `120` s -> 50% duty cycle).
    pub window_down_sec: u64,
    /// QUIC/TLS 1.3 + macaroon reconnect time consumed at the start of each up window after an outage.
    pub rehandshake_cost_sec: u64,
    /// If `true`, all sites contend for one shared enterprise ingress link; if `false`, each site
    /// uses an independent link of this profile so wall-clock is the max across sites.
    pub shared_enterprise_link: bool,
}

impl IntermittentLinkProfile {
    /// Validate link parameters and return `(effective_payload_bytes_per_sec, usable_sec_per_up_window)`.
    pub fn validate_and_rates(&self) -> Result<(u64, u64), SyncError> {
        if self.nominal_bps < 8_000 {
            return Err(SyncError::InvalidField {
                field: "nominal_bps",
                detail: "nominal_bps must be >= 8_000 bps".to_string(),
            });
        }
        if self.protocol_overhead_bps > 5_000 {
            return Err(SyncError::InvalidField {
                field: "protocol_overhead_bps",
                detail: "protocol_overhead_bps must lie in 0..=5_000".to_string(),
            });
        }
        if self.window_up_sec == 0 {
            return Err(SyncError::InvalidField {
                field: "window_up_sec",
                detail: "window_up_sec must be >= 1".to_string(),
            });
        }
        if self.rehandshake_cost_sec >= self.window_up_sec {
            return Err(SyncError::InvalidField {
                field: "rehandshake_cost_sec",
                detail: "rehandshake_cost_sec must be strictly less than window_up_sec".to_string(),
            });
        }
        // Nominal bytes/s = nominal_bps / 8. Inflate payload by (10_000 + overhead) / 10_000,
        // equivalently effective goodput bytes/s = floor((nominal_bps / 8) * 10_000 / (10_000 + overhead)).
        let raw_bytes_per_sec = u128::from(self.nominal_bps) / 8;
        let denom = 10_000_u128 + u128::from(self.protocol_overhead_bps);
        let eff_bytes_per_sec = ((raw_bytes_per_sec * 10_000_u128) / denom) as u64;
        if eff_bytes_per_sec == 0 {
            return Err(SyncError::InvalidField {
                field: "nominal_bps",
                detail: "effective goodput is zero bytes/s".to_string(),
            });
        }
        let usable_up_sec = self.window_up_sec - self.rehandshake_cost_sec;
        Ok((eff_bytes_per_sec, usable_up_sec))
    }

    /// Availability in basis points (`window_up_sec / (window_up_sec + window_down_sec) * 10_000`).
    #[must_use]
    pub fn availability_bps(&self) -> u32 {
        let cycle = u128::from(self.window_up_sec) + u128::from(self.window_down_sec);
        if cycle == 0 {
            return 0;
        }
        ((u128::from(self.window_up_sec) * 10_000_u128) / cycle) as u32
    }

    /// Exact integer wall-clock seconds to transfer `payload_bytes` across this intermittent link
    /// with `OB-SEAL` chunk durability across outages (zero lost completed chunks on reconnect).
    pub fn transfer_wall_seconds(&self, payload_bytes: u64) -> Result<(u64, u64), SyncError> {
        let (eff_bps, usable_up_sec) = self.validate_and_rates()?;
        if payload_bytes == 0 {
            return Ok((0, 0));
        }
        // Bytes delivered per complete up window (after paying rehandshake_cost_sec):
        let bytes_per_window = u128::from(eff_bps) * u128::from(usable_up_sec);
        let total = u128::from(payload_bytes);
        let full_windows = total / bytes_per_window;
        let rem_bytes = total % bytes_per_window;

        let cycle_sec = u128::from(self.window_up_sec) + u128::from(self.window_down_sec);
        let (elapsed_sec, outages) = if rem_bytes == 0 {
            // Finishes exactly at the end of window `full_windows` (no trailing outage window!).
            let prior_cycles = full_windows.saturating_sub(1);
            let elapsed = prior_cycles * cycle_sec + u128::from(self.window_up_sec);
            (elapsed, prior_cycles)
        } else {
            // Needs `full_windows` complete cycles plus rehandshake + ceiling(rem_bytes / eff_bps)
            // in the final up window.
            let rem_sec = rem_bytes.div_ceil(u128::from(eff_bps));
            let elapsed =
                full_windows * cycle_sec + u128::from(self.rehandshake_cost_sec) + rem_sec;
            (elapsed, full_windows)
        };

        let elapsed_u64 = u64::try_from(elapsed_sec).map_err(|_| SyncError::InvalidField {
            field: "payload_bytes",
            detail: "elapsed seconds overflowed u64".to_string(),
        })?;
        let outages_u64 = u64::try_from(outages).map_err(|_| SyncError::InvalidField {
            field: "payload_bytes",
            detail: "outage count overflowed u64".to_string(),
        })?;
        Ok((elapsed_u64, outages_u64))
    }
}

/// One authority cell's 7-day offline delta workload at a single mine site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteCellPartitionWorkload {
    pub cell_id: String,
    pub epoch: u64,
    /// Optional simulated epoch divergence (if `enterprise_epoch != epoch`, catch-up must refuse!).
    pub enterprise_epoch: u64,
    /// Commits already synced to enterprise before the partition began (`>= 1`).
    pub pre_partition_seq: u64,
    /// Offline commits produced during the partition (`>= 1`).
    pub offline_commits: u64,
    /// Serialized `DeltaBatch` ledger bytes produced during the partition.
    pub delta_batch_bytes: u64,
    /// Real CAS [`WantHaveManifest`] for the site's post-partition object snapshot.
    pub cas_manifest: WantHaveManifest,
    /// Chunk digests the enterprise replica already holds before partition catch-up.
    pub enterprise_have_chunks: BTreeSet<Digest32>,
}

/// Partition workload for one mine site (`>= 1` cells).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SitePartitionWorkload {
    pub site_id: String,
    pub partition_days: u32,
    pub cells: Vec<SiteCellPartitionWorkload>,
}

/// Request to execute `GATE-SYNC-02` multi-site partition catch-up verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiSiteCatchupInput {
    pub run_id: String,
    pub link: IntermittentLinkProfile,
    /// Maximum allowed wall-clock catch-up duration in seconds (default `7_200` = 2 hours).
    pub budget_seconds: u64,
    /// Explicit evaluation timestamp (nanoseconds; no ambient clock reads).
    pub now_ns: i64,
    /// Staleness threshold for `detect_lag` (nanoseconds).
    pub stale_threshold_ns: i64,
    /// At least 2 mine sites participating in partition catch-up.
    pub sites: Vec<SitePartitionWorkload>,
}

/// Per-cell verified catch-up accounting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellCatchupReport {
    pub cell_id: String,
    pub from_seq: u64,
    pub to_seq: u64,
    pub sync_cert_wire_bytes: usize,
    pub manifest_wire_bytes: usize,
    pub missing_cas_chunks: usize,
    pub already_have_cas_chunks: usize,
    pub missing_cas_bytes: u64,
    pub delta_batch_bytes: u64,
    pub total_cell_wire_bytes: u64,
    pub new_mmr_root: Digest32,
}

/// Per-site verified catch-up accounting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteCatchupReport {
    pub site_id: String,
    pub partition_days: u32,
    pub version_vector_wire_bytes: usize,
    pub total_site_wire_bytes: u64,
    pub standalone_wall_seconds: u64,
    pub standalone_outages_survived: u64,
    pub cells: Vec<CellCatchupReport>,
}

/// Complete `GATE-SYNC-02` multi-site partition catch-up verification certificate (`BD-267`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiSiteCatchupReport {
    pub run_id: String,
    pub site_count: usize,
    pub total_wire_bytes: u64,
    pub effective_goodput_bytes_per_sec: u64,
    pub link_availability_bps: u32,
    pub aggregate_wall_seconds: u64,
    pub outages_survived: u64,
    pub budget_seconds: u64,
    /// `true` iff every cell's RFC 6962 `SyncCert` verified, zero cells diverged, and
    /// `aggregate_wall_seconds <= budget_seconds`.
    pub gate_passed: bool,
    pub sites: Vec<SiteCatchupReport>,
    /// Canonical BLAKE3 digest of `FMNE`+`GSC2` v1 frame over all verified site & cell roots.
    pub certificate_digest_hex: String,
}

/// Execute `GATE-SYNC-02` multi-site partition catch-up verification across `>= 2` sites (`BD-267`).
///
/// Replays real per-cell MMRs, verifies `VersionVector` lag (refusing split-brain divergence),
/// deduplicates CAS chunks via `WantHaveManifest`/`diff_manifest`, verifies RFC 6962 `SyncCert`
/// wire round-trips via `ReplicaLogState::verify_and_apply`, and computes exact integer wall-clock
/// catch-up duration across intermittent link availability windows.
pub fn run_multi_site_catchup(
    input: &MultiSiteCatchupInput,
) -> Result<MultiSiteCatchupReport, SyncError> {
    if input.run_id.trim().is_empty() {
        return Err(SyncError::InvalidField {
            field: "run_id",
            detail: "run_id must be non-empty".to_string(),
        });
    }
    if input.sites.len() < 2 {
        return Err(SyncError::InvalidField {
            field: "sites",
            detail: format!(
                "GATE-SYNC-02 requires >= 2 sites, got {}",
                input.sites.len()
            ),
        });
    }
    if input.budget_seconds == 0 {
        return Err(SyncError::InvalidField {
            field: "budget_seconds",
            detail: "budget_seconds must be >= 1".to_string(),
        });
    }
    if input.stale_threshold_ns <= 0 {
        return Err(SyncError::InvalidField {
            field: "stale_threshold_ns",
            detail: "stale_threshold_ns must be > 0".to_string(),
        });
    }

    let (eff_bps, _) = input.link.validate_and_rates()?;

    let mut seen_sites = BTreeSet::new();
    let mut site_reports = Vec::with_capacity(input.sites.len());
    let mut total_wire_bytes = 0u64;
    let mut max_site_wall_sec = 0u64;
    let mut max_site_outages = 0u64;

    let mut enc = Encoder::new_frame(*b"GSC2", 1);
    enc.put_str(&input.run_id);
    enc.put_u64(input.link.nominal_bps);
    enc.put_u32(input.link.availability_bps());
    enc.put_u64(input.budget_seconds);
    enc.put_u32(input.sites.len() as u32);

    for site in &input.sites {
        if site.site_id.trim().is_empty() || !seen_sites.insert(site.site_id.clone()) {
            return Err(SyncError::InvalidField {
                field: "site_id",
                detail: format!("site_id '{}' is empty or duplicated", site.site_id),
            });
        }
        if site.partition_days == 0 || site.cells.is_empty() {
            return Err(SyncError::InvalidField {
                field: "site_workload",
                detail: format!(
                    "site '{}' must have partition_days >= 1 and >= 1 cell",
                    site.site_id
                ),
            });
        }

        let mut enterprise_vv = VersionVector::new();
        let mut site_vv = VersionVector::new();
        let mut cell_mmrs: BTreeMap<String, (Mmr, ReplicaLogState, &SiteCellPartitionWorkload)> =
            BTreeMap::new();

        for cell in &site.cells {
            if cell.cell_id.trim().is_empty() || cell_mmrs.contains_key(&cell.cell_id) {
                return Err(SyncError::InvalidField {
                    field: "cell_id",
                    detail: format!(
                        "cell_id '{}' is empty or duplicated in site '{}'",
                        cell.cell_id, site.site_id
                    ),
                });
            }
            if cell.epoch == 0 || cell.enterprise_epoch == 0 {
                return Err(SyncError::InvalidField {
                    field: "epoch",
                    detail: format!("cell '{}' epochs must be >= 1", cell.cell_id),
                });
            }
            if cell.pre_partition_seq == 0 || cell.offline_commits == 0 {
                return Err(SyncError::InvalidField {
                    field: "commits",
                    detail: format!(
                        "cell '{}' requires pre_partition_seq >= 1 and offline_commits >= 1",
                        cell.cell_id
                    ),
                });
            }
            let mut mmr = Mmr::new();
            for seq in 1..=cell.pre_partition_seq {
                let entry = format!("{}:{}:pre:{}", site.site_id, cell.cell_id, seq);
                mmr.push(entry.as_bytes())?;
            }
            let pre_root = mmr.root_at(cell.pre_partition_seq)?;
            let replica = ReplicaLogState {
                cell_id: cell.cell_id.clone(),
                highest_epoch: cell.enterprise_epoch,
                committed_seq: cell.pre_partition_seq,
                mmr_root: pre_root,
                stale: false,
            };
            enterprise_vv.upsert(CellWatermark {
                cell_id: cell.cell_id.clone(),
                epoch: cell.enterprise_epoch,
                commit_seq: cell.pre_partition_seq,
                mmr_root: pre_root,
                last_contact_ns: input.now_ns,
            });

            let to_seq = cell
                .pre_partition_seq
                .checked_add(cell.offline_commits)
                .ok_or_else(|| SyncError::InvalidField {
                    field: "offline_commits",
                    detail: "commit sequence overflow".to_string(),
                })?;
            for seq in (cell.pre_partition_seq + 1)..=to_seq {
                let entry = format!("{}:{}:offline:{}", site.site_id, cell.cell_id, seq);
                mmr.push(entry.as_bytes())?;
            }
            let post_root = mmr.root_at(to_seq)?;
            site_vv.upsert(CellWatermark {
                cell_id: cell.cell_id.clone(),
                epoch: cell.epoch,
                commit_seq: to_seq,
                mmr_root: post_root,
                last_contact_ns: input.now_ns,
            });

            cell_mmrs.insert(cell.cell_id.clone(), (mmr, replica, cell));
        }

        // Round-trip VersionVector wire framing and check lag / divergence (F1).
        let vv_bytes = site_vv.to_bytes();
        let decoded_site_vv = VersionVector::from_bytes(&vv_bytes)?;
        let lag = detect_lag(
            &enterprise_vv,
            &decoded_site_vv,
            input.now_ns,
            input.stale_threshold_ns,
        );
        for (cell_id, status) in &lag.per_cell {
            if let CellLagStatus::Diverged { .. } = status {
                return Err(SyncError::StaleOrDiverged {
                    cell_id: cell_id.clone(),
                    detail: format!(
                        "site '{}' cell '{}' diverged during partition (F6 split-brain)",
                        site.site_id, cell_id
                    ),
                });
            }
        }

        let mut site_wire_bytes = vv_bytes.len() as u64;
        let mut cell_reports = Vec::with_capacity(cell_mmrs.len());

        enc.put_str(&site.site_id);
        enc.put_u32(site.partition_days);
        enc.put_u32(cell_mmrs.len() as u32);

        for (cell_id, (mmr, mut replica, cell)) in cell_mmrs {
            let to_seq = cell.pre_partition_seq + cell.offline_commits;
            // Real SyncCert generation, canonical wire round-trip, and PO-BED-2 verification.
            let cert = SyncCert::build_from_mmr(
                &cell_id,
                cell.epoch,
                &mmr,
                cell.pre_partition_seq,
                to_seq,
            )?;
            let cert_wire = cert.to_bytes();
            let decoded_cert = SyncCert::from_bytes(&cert_wire)?;
            let outcome = replica.verify_and_apply(&decoded_cert)?;
            let new_mmr_root = match outcome {
                SyncApplyOutcome::Advanced { new_root, .. } => new_root,
                SyncApplyOutcome::AlreadyApplied => replica.mmr_root,
            };

            // Real WantHaveManifest wire round-trip and deduplicated CAS chunk diff (GB-36).
            let manifest_wire = cell.cas_manifest.to_bytes();
            let decoded_manifest = WantHaveManifest::from_bytes(&manifest_wire)?;
            let want = diff_manifest(&decoded_manifest, &cell.enterprise_have_chunks);
            let want_req_wire_bytes = (want.missing_chunks.len() * 32) as u64;

            let total_cell_wire = (cert_wire.len() as u64)
                .saturating_add(manifest_wire.len() as u64)
                .saturating_add(want_req_wire_bytes)
                .saturating_add(cell.delta_batch_bytes)
                .saturating_add(want.missing_bytes);
            site_wire_bytes = site_wire_bytes.saturating_add(total_cell_wire);

            enc.put_str(&cell_id);
            enc.put_u64(to_seq);
            enc.put_fixed(new_mmr_root.as_bytes());
            enc.put_u64(total_cell_wire);

            cell_reports.push(CellCatchupReport {
                cell_id,
                from_seq: cell.pre_partition_seq,
                to_seq,
                sync_cert_wire_bytes: cert_wire.len(),
                manifest_wire_bytes: manifest_wire.len(),
                missing_cas_chunks: want.missing_chunks.len(),
                already_have_cas_chunks: want.already_have_chunks,
                missing_cas_bytes: want.missing_bytes,
                delta_batch_bytes: cell.delta_batch_bytes,
                total_cell_wire_bytes: total_cell_wire,
                new_mmr_root,
            });
        }

        let (site_wall_sec, site_outages) = input.link.transfer_wall_seconds(site_wire_bytes)?;
        total_wire_bytes = total_wire_bytes.saturating_add(site_wire_bytes);
        if site_wall_sec > max_site_wall_sec {
            max_site_wall_sec = site_wall_sec;
            max_site_outages = site_outages;
        }

        site_reports.push(SiteCatchupReport {
            site_id: site.site_id.clone(),
            partition_days: site.partition_days,
            version_vector_wire_bytes: vv_bytes.len(),
            total_site_wire_bytes: site_wire_bytes,
            standalone_wall_seconds: site_wall_sec,
            standalone_outages_survived: site_outages,
            cells: cell_reports,
        });
    }

    let (aggregate_wall_seconds, outages_survived) = if input.link.shared_enterprise_link {
        input.link.transfer_wall_seconds(total_wire_bytes)?
    } else {
        (max_site_wall_sec, max_site_outages)
    };
    let gate_passed = aggregate_wall_seconds <= input.budget_seconds;

    enc.put_u64(total_wire_bytes);
    enc.put_u64(aggregate_wall_seconds);
    enc.put_u8(u8::from(gate_passed));
    let certificate_digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(MultiSiteCatchupReport {
        run_id: input.run_id.clone(),
        site_count: site_reports.len(),
        total_wire_bytes,
        effective_goodput_bytes_per_sec: eff_bps,
        link_availability_bps: input.link.availability_bps(),
        aggregate_wall_seconds,
        outages_survived,
        budget_seconds: input.budget_seconds,
        gate_passed,
        sites: site_reports,
        certificate_digest_hex,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_core::hash::sha256;

    fn build_manifest_with_overlap(
        site_tag: &str,
        total_chunks: usize,
        changed_chunks: usize,
        chunk_bytes: u32,
    ) -> (WantHaveManifest, BTreeSet<Digest32>) {
        let mut chunks = Vec::with_capacity(total_chunks);
        let mut have = BTreeSet::new();
        for i in 0..total_chunks {
            let label = if i < changed_chunks {
                format!("{site_tag}:new-chunk:{i}")
            } else {
                format!("{site_tag}:unchanged-chunk:{i}")
            };
            let d = sha256(label.as_bytes());
            if i >= changed_chunks {
                have.insert(d);
            }
            chunks.push((d, chunk_bytes));
        }
        let manifest =
            WantHaveManifest::from_chunk_digests(chunk_bytes, chunks).expect("valid test manifest");
        (manifest, have)
    }

    fn standard_10mbit_50pct_link(shared: bool) -> IntermittentLinkProfile {
        IntermittentLinkProfile {
            nominal_bps: GATE_SYNC_02_NOMINAL_BPS, // 10 Mbit/s
            protocol_overhead_bps: 500,            // 5% QUIC/TLS 1.3 + ATP overhead
            window_up_sec: 120,                    // 120s up
            window_down_sec: 120,                  // 120s down -> exact 50.00% availability
            rehandshake_cost_sec: 2,               // 2s QUIC/TLS resume per reconnect
            shared_enterprise_link: shared,
        }
    }

    #[test]
    fn test_gate_sync_02_two_sites_7day_partition_catchup_under_2h_at_10mbit_50pct() {
        // Two mine sites partitioned for 7 days:
        // Each site has 2 cells (operations telemetry + subsurface belief bricks):
        // - ops cell: 168 hourly offline commits (7 days), 64 MB delta batches, 300/1000 changed 1 MiB CAS chunks (~300 MB)
        // - strata cell: 28 shift offline commits (7 days), 32 MB delta batches, 600/2048 changed 1 MiB CAS chunks (~600 MB)
        // Total across BOTH sites on a SHARED 10 Mbit/s 50%-available WAN: ~2.00 GB -> ~3,450 s (< 7,200 s = 2 h)!
        let (cortez_ops_m, cortez_ops_have) =
            build_manifest_with_overlap("cortez-ops", 1_000, 300, 1_048_576);
        let (cortez_str_m, cortez_str_have) =
            build_manifest_with_overlap("cortez-strata", 2_048, 600, 1_048_576);
        let (pv_ops_m, pv_ops_have) = build_manifest_with_overlap("pv-ops", 1_000, 300, 1_048_576);
        let (pv_str_m, pv_str_have) =
            build_manifest_with_overlap("pv-strata", 2_048, 600, 1_048_576);

        let input = MultiSiteCatchupInput {
            run_id: "GATE-SYNC-02-2SITE-7D".to_string(),
            link: standard_10mbit_50pct_link(true),
            budget_seconds: GATE_SYNC_02_MAX_SECONDS,
            now_ns: 1_780_000_000_000_000_000,
            stale_threshold_ns: 86_400_000_000_000 * 14,
            sites: vec![
                SitePartitionWorkload {
                    site_id: "NGM-CORTEZ".to_string(),
                    partition_days: GATE_SYNC_02_PARTITION_DAYS,
                    cells: vec![
                        SiteCellPartitionWorkload {
                            cell_id: "CELL-CORTEZ-OPS".to_string(),
                            epoch: 1,
                            enterprise_epoch: 1,
                            pre_partition_seq: 64,
                            offline_commits: 168,
                            delta_batch_bytes: 64 * 1_048_576,
                            cas_manifest: cortez_ops_m,
                            enterprise_have_chunks: cortez_ops_have,
                        },
                        SiteCellPartitionWorkload {
                            cell_id: "CELL-CORTEZ-STRATA".to_string(),
                            epoch: 1,
                            enterprise_epoch: 1,
                            pre_partition_seq: 32,
                            offline_commits: 28,
                            delta_batch_bytes: 32 * 1_048_576,
                            cas_manifest: cortez_str_m,
                            enterprise_have_chunks: cortez_str_have,
                        },
                    ],
                },
                SitePartitionWorkload {
                    site_id: "PUEBLO-VIEJO".to_string(),
                    partition_days: GATE_SYNC_02_PARTITION_DAYS,
                    cells: vec![
                        SiteCellPartitionWorkload {
                            cell_id: "CELL-PV-OPS".to_string(),
                            epoch: 2,
                            enterprise_epoch: 2,
                            pre_partition_seq: 64,
                            offline_commits: 168,
                            delta_batch_bytes: 64 * 1_048_576,
                            cas_manifest: pv_ops_m,
                            enterprise_have_chunks: pv_ops_have,
                        },
                        SiteCellPartitionWorkload {
                            cell_id: "CELL-PV-STRATA".to_string(),
                            epoch: 2,
                            enterprise_epoch: 2,
                            pre_partition_seq: 32,
                            offline_commits: 28,
                            delta_batch_bytes: 32 * 1_048_576,
                            cas_manifest: pv_str_m,
                            enterprise_have_chunks: pv_str_have,
                        },
                    ],
                },
            ],
        };

        let rep1 = run_multi_site_catchup(&input).expect("GATE-SYNC-02 catch-up succeeds");
        let rep2 = run_multi_site_catchup(&input).expect("deterministic replay");
        assert_eq!(
            rep1.certificate_digest_hex, rep2.certificate_digest_hex,
            "BitwisePortable replay must produce identical GSC2 digest"
        );
        assert_eq!(rep1.site_count, 2);
        assert_eq!(rep1.link_availability_bps, 5_000);
        assert!(
            rep1.gate_passed,
            "2-site 7-day catch-up ({} s) must finish within <= 7200 s",
            rep1.aggregate_wall_seconds
        );
        assert!(rep1.aggregate_wall_seconds > 3_000 && rep1.aggregate_wall_seconds < 4_500);
        assert!(
            rep1.outages_survived >= 10,
            "catch-up must cross multiple intermittent link outages via OB-SEAL chunk durability"
        );
        // Verify CAS deduplication saved all unchanged chunks.
        let cortez_strata = &rep1.sites[0].cells[1];
        assert_eq!(cortez_strata.missing_cas_chunks, 600);
        assert_eq!(cortez_strata.already_have_cas_chunks, 1_448);
    }

    #[test]
    fn test_gate_sync_02_honestly_fails_when_backlog_exceeds_2h_physics_envelope() {
        // 5.5 GiB across 2 sites on a shared 10 Mbit/s 50%-available link exceeds 7,200 s (~2h)!
        let (m1, h1) = build_manifest_with_overlap("site-a", 1_000, 1_000, 2_800_000);
        let (m2, h2) = build_manifest_with_overlap("site-b", 1_000, 1_000, 2_800_000);
        let input = MultiSiteCatchupInput {
            run_id: "GATE-SYNC-02-OVERLOAD".to_string(),
            link: standard_10mbit_50pct_link(true),
            budget_seconds: GATE_SYNC_02_MAX_SECONDS,
            now_ns: 1_780_000_000_000_000_000,
            stale_threshold_ns: 86_400_000_000_000 * 14,
            sites: vec![
                SitePartitionWorkload {
                    site_id: "SITE-A".to_string(),
                    partition_days: 7,
                    cells: vec![SiteCellPartitionWorkload {
                        cell_id: "CELL-A".to_string(),
                        epoch: 1,
                        enterprise_epoch: 1,
                        pre_partition_seq: 16,
                        offline_commits: 50,
                        delta_batch_bytes: 100_000_000,
                        cas_manifest: m1,
                        enterprise_have_chunks: h1,
                    }],
                },
                SitePartitionWorkload {
                    site_id: "SITE-B".to_string(),
                    partition_days: 7,
                    cells: vec![SiteCellPartitionWorkload {
                        cell_id: "CELL-B".to_string(),
                        epoch: 1,
                        enterprise_epoch: 1,
                        pre_partition_seq: 16,
                        offline_commits: 50,
                        delta_batch_bytes: 100_000_000,
                        cas_manifest: m2,
                        enterprise_have_chunks: h2,
                    }],
                },
            ],
        };
        let rep = run_multi_site_catchup(&input).expect("report computes cleanly");
        assert!(
            !rep.gate_passed,
            "5.8 GB over shared 10 Mbit/s 50% link ({} s) must honestly fail <= 7200 s gate",
            rep.aggregate_wall_seconds
        );
        assert!(rep.aggregate_wall_seconds > GATE_SYNC_02_MAX_SECONDS);
    }

    #[test]
    fn test_gate_sync_02_refuses_single_site_and_epoch_divergence() {
        let (m, h) = build_manifest_with_overlap("solo", 10, 4, 65_536);
        let single_site = MultiSiteCatchupInput {
            run_id: "GATE-SYNC-02-ONE-SITE".to_string(),
            link: standard_10mbit_50pct_link(true),
            budget_seconds: GATE_SYNC_02_MAX_SECONDS,
            now_ns: 1_780_000_000_000_000_000,
            stale_threshold_ns: 86_400_000_000_000,
            sites: vec![SitePartitionWorkload {
                site_id: "SOLO".to_string(),
                partition_days: 7,
                cells: vec![SiteCellPartitionWorkload {
                    cell_id: "CELL-1".to_string(),
                    epoch: 1,
                    enterprise_epoch: 1,
                    pre_partition_seq: 4,
                    offline_commits: 8,
                    delta_batch_bytes: 10_000,
                    cas_manifest: m.clone(),
                    enterprise_have_chunks: h.clone(),
                }],
            }],
        };
        let err_one = run_multi_site_catchup(&single_site).expect_err("< 2 sites must refuse");
        assert!(matches!(
            err_one,
            SyncError::InvalidField { field: "sites", .. }
        ));

        // Epoch regression (site epoch 1 < enterprise epoch 3) triggers F6 divergence refusal!
        let diverged = MultiSiteCatchupInput {
            run_id: "GATE-SYNC-02-DIVERGED".to_string(),
            link: standard_10mbit_50pct_link(true),
            budget_seconds: GATE_SYNC_02_MAX_SECONDS,
            now_ns: 1_780_000_000_000_000_000,
            stale_threshold_ns: 86_400_000_000_000,
            sites: vec![
                SitePartitionWorkload {
                    site_id: "SITE-OK".to_string(),
                    partition_days: 7,
                    cells: vec![SiteCellPartitionWorkload {
                        cell_id: "CELL-OK".to_string(),
                        epoch: 2,
                        enterprise_epoch: 2,
                        pre_partition_seq: 4,
                        offline_commits: 8,
                        delta_batch_bytes: 10_000,
                        cas_manifest: m.clone(),
                        enterprise_have_chunks: h.clone(),
                    }],
                },
                SitePartitionWorkload {
                    site_id: "SITE-SPLIT".to_string(),
                    partition_days: 7,
                    cells: vec![SiteCellPartitionWorkload {
                        cell_id: "CELL-SPLIT".to_string(),
                        epoch: 1,
                        enterprise_epoch: 3, // epoch regression!
                        pre_partition_seq: 4,
                        offline_commits: 8,
                        delta_batch_bytes: 10_000,
                        cas_manifest: m,
                        enterprise_have_chunks: h,
                    }],
                },
            ],
        };
        let err_div = run_multi_site_catchup(&diverged).expect_err("diverged epoch must refuse");
        assert!(matches!(err_div, SyncError::StaleOrDiverged { .. }));
        assert_eq!(err_div.to_refusal().code, "FMINE-REF-502");
    }
}
