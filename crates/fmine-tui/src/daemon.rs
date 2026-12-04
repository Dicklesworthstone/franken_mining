//! Determinism: BitwisePortable
//!
//! Live `fmined` daemon adapter (`FminedNode` direct projection + `<node>/fmined.sock` Unix-socket
//! polling strictly via `fmine_service::socket::FminedClient` per `THREAT-MODEL-M0 T4`) plus an
//! explicitly labelled synthetic demo snapshot (`BD-245`, plan §30.3).

use std::collections::BTreeMap;
#[cfg(unix)]
use std::path::Path;

use fmine_claim::Confidentiality;
use fmine_core::hash::sha256;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_runtime::obligations::{ObligationKind, ObligationRegistry};
use fmine_runtime::region::{RegionKind, Role};
use fmine_service::node::{FminedNode, NodeMode, STATUS_SCHEMA};
#[cfg(unix)]
use fmine_service::socket::FminedClient;
use fmine_sync::version_vector::{CellWatermark, LagReport, VersionVector, detect_lag};
use fmine_telemetry::backpressure::{ContinuityReceipt, DropReason};

use crate::snapshot::{
    IngestSiteRow, ObligationQueueSummary, OpsSnapshot, PostingSlotRow, PostingSlotState,
    RefusalRow, Severity, SyncCellRow, short_hex,
};

/// Maximum JSON status payload size parsed from `fmined` (`256 KiB`).
const MAX_STATUS_JSON_BYTES: usize = 256 * 1024;
const MAX_STATUS_JSON_DEPTH: usize = 32;

const INV002_FLAGS: [&str; 4] = [
    "reserve_disclosure_claim",
    "execution_authorized",
    "geotechnical_signoff",
    "regulatory_compliance_claim",
];

fn role_str(role: Role) -> &'static str {
    match role {
        Role::Site => "site",
        Role::Regional => "regional",
        Role::Enterprise => "enterprise",
        Role::Relay => "relay",
    }
}

/// Build an [`OpsSnapshot`] directly from an in-process [`FminedNode`] plus optional sync lag,
/// telemetry ingest, obligation registry, posting slots, and refusal feed (`BD-245`).
#[allow(clippy::too_many_arguments)]
pub fn snapshot_from_fmined_node(
    node: &FminedNode,
    lag_pair: Option<(&LagReport, &VersionVector, &VersionVector)>,
    ingest_sites: Vec<IngestSiteRow>,
    obligations: Option<&ObligationRegistry>,
    posting_slots: Vec<PostingSlotRow>,
    refusals: Vec<RefusalRow>,
    now_ns: i64,
    overdue_threshold_ns: i64,
    confidentiality: Confidentiality,
) -> Result<OpsSnapshot, Refusal> {
    let read_only_degraded_cell = match node.mode() {
        NodeMode::ReadOnlyDegraded { failed_cell } => Some(failed_cell.clone()),
        _ => None,
    };
    let running_regions: Vec<String> = node
        .supervisor()
        .running()
        .iter()
        .map(|c| match (&c.key, &c.peer) {
            (Some(k), Some(p)) if c.region == RegionKind::Transfer => {
                format!("{:?}({k}@{p})", c.region)
            }
            (Some(k), _) => format!("{:?}({k})", c.region),
            (None, _) => format!("{:?}", c.region),
        })
        .collect();
    let stale_peers: Vec<String> = node
        .config()
        .peers
        .iter()
        .filter(|p| node.supervisor().is_stale(p))
        .cloned()
        .collect();

    let mut sync_cells = if let Some((lag, local, remote)) = lag_pair {
        let mut rows = SyncCellRow::from_lag_report(lag, local, remote);
        for row in &mut rows {
            if let Some(lease) = node.active_leases().get(&row.cell_id) {
                row.holder_id = lease.holder_id.clone();
            }
        }
        rows
    } else {
        let mut rows = Vec::new();
        for lease in node.active_leases().values() {
            let committed = node.ledger().committed_count(&lease.cell_id).unwrap_or(0);
            let mmr = node
                .ledger()
                .mmr_root(&lease.cell_id)
                .map(|d| short_hex(&d.to_hex()))
                .unwrap_or_else(|_| "-".to_string());
            let is_degraded_cell =
                read_only_degraded_cell.as_deref() == Some(lease.cell_id.as_str());
            let node_degraded = matches!(node.mode(), NodeMode::ReadOnlyDegraded { .. });
            rows.push(SyncCellRow {
                cell_id: lease.cell_id.clone(),
                epoch: lease.epoch,
                local_seq: committed,
                remote_seq: committed,
                missing_batches: 0,
                status_label: if is_degraded_cell {
                    "read_only_degraded".to_string()
                } else {
                    "local_leased".to_string()
                },
                stale_age_ms: None,
                mmr_root_short: mmr,
                holder_id: lease.holder_id.clone(),
                severity: if is_degraded_cell || node_degraded {
                    Severity::Critical
                } else {
                    Severity::Nominal
                },
            });
        }
        rows
    };

    // Ensure every active lease AND every ledger cell from version_vector (including unleased
    // stepped-down replica cells or degraded cells) stays visible in Panel 1.
    let node_degraded = matches!(node.mode(), NodeMode::ReadOnlyDegraded { .. });
    for lease in node.active_leases().values() {
        if !sync_cells.iter().any(|c| c.cell_id == lease.cell_id) {
            let committed = node.ledger().committed_count(&lease.cell_id).unwrap_or(0);
            let mmr = node
                .ledger()
                .mmr_root(&lease.cell_id)
                .map(|d| short_hex(&d.to_hex()))
                .unwrap_or_else(|_| "-".to_string());
            let is_degraded_cell =
                read_only_degraded_cell.as_deref() == Some(lease.cell_id.as_str());
            sync_cells.push(SyncCellRow {
                cell_id: lease.cell_id.clone(),
                epoch: lease.epoch,
                local_seq: committed,
                remote_seq: committed,
                missing_batches: 0,
                status_label: if is_degraded_cell {
                    "read_only_degraded".to_string()
                } else {
                    "local_leased".to_string()
                },
                stale_age_ms: None,
                mmr_root_short: mmr,
                holder_id: lease.holder_id.clone(),
                severity: if is_degraded_cell || node_degraded {
                    Severity::Critical
                } else {
                    Severity::Nominal
                },
            });
        }
    }
    let node_vv = node.version_vector(now_ns);
    for wm in node_vv.cells.values() {
        if !sync_cells.iter().any(|c| c.cell_id == wm.cell_id) {
            let is_degraded_cell = read_only_degraded_cell.as_deref() == Some(wm.cell_id.as_str());
            sync_cells.push(SyncCellRow {
                cell_id: wm.cell_id.clone(),
                epoch: wm.epoch,
                local_seq: wm.commit_seq,
                remote_seq: wm.commit_seq,
                missing_batches: 0,
                status_label: if is_degraded_cell {
                    "read_only_degraded".to_string()
                } else {
                    "replica_tracked".to_string()
                },
                stale_age_ms: None,
                mmr_root_short: short_hex(&wm.mmr_root.to_hex()),
                holder_id: String::new(),
                severity: if is_degraded_cell || node_degraded {
                    Severity::Critical
                } else {
                    Severity::Nominal
                },
            });
        }
    }

    let ingest_sites = if ingest_sites.is_empty() {
        let tel_doc = parse_json(&node.telemetry_status_json())?;
        parse_telemetry_object(tel_doc.as_object(), node.node_id())?
    } else {
        ingest_sites
    };

    let ob_summary = match obligations {
        Some(reg) => ObligationQueueSummary::from_registry(reg, now_ns, overdue_threshold_ns),
        None => {
            let mut live_obs = Vec::new();
            for cell_id in node_vv.cells.keys() {
                if let Ok(obs) = node.ledger().open_obligations(cell_id) {
                    for ob_id in obs {
                        live_obs.push((cell_id.clone(), ob_id.clone()));
                    }
                }
            }
            ObligationQueueSummary::from_live_ledger_obligations(&live_obs)?
        }
    };

    OpsSnapshot::build(
        node.node_id(),
        role_str(node.role()),
        node.mode().as_str(),
        read_only_degraded_cell,
        node.restarts_total(),
        running_regions,
        stale_peers,
        now_ns,
        false,
        confidentiality,
        sync_cells,
        ingest_sites,
        ob_summary,
        posting_slots,
        refusals,
    )
}

/// Poll a live `<node>/fmined.sock` daemon via `FminedClient::send_request` (`{"op":"status"}`
/// and `{"op":"version_vector"}`) and project leases, unleased ledger fencing epochs, and active
/// telemetry ingest counters into an [`OpsSnapshot`].
#[cfg(unix)]
pub fn poll_fmined_socket(socket_path: &Path, now_ns: i64) -> Result<OpsSnapshot, Refusal> {
    let status_raw = FminedClient::send_request(socket_path, "{\"op\":\"status\"}")
        .map_err(|e| e.to_refusal())?;
    let vv_raw = FminedClient::send_request(socket_path, "{\"op\":\"version_vector\"}")
        .map_err(|e| e.to_refusal())?;
    parse_fmined_live_ipc_json(&status_raw, Some(&vv_raw), now_ns)
}

/// Parse a `fmined` `{"op":"status"}` IPC reply OR a bare `fmine.fmined.status.v1` JSON object
/// into a validated [`OpsSnapshot`], verifying `INV-002` all-false authority flags (`FMINE-REF-207`)
/// and live telemetry conservation (`PO-BED-7`, `FMINE-REF-101`).
pub fn parse_fmined_status_json(raw: &str, now_ns: i64) -> Result<OpsSnapshot, Refusal> {
    parse_fmined_live_ipc_json(raw, None, now_ns)
}

/// Parse a `fmined` `{"op":"status"}` reply paired with an optional `{"op":"version_vector"}`
/// reply into a validated [`OpsSnapshot`], merging active leases with authoritative ledger fencing
/// epochs (so stepped-down or degraded cells never vanish from Panel 1) and live telemetry status
/// (Panel 2).
pub fn parse_fmined_live_ipc_json(
    raw: &str,
    version_vector_raw: Option<&str>,
    now_ns: i64,
) -> Result<OpsSnapshot, Refusal> {
    let doc = parse_json(raw)?;
    let is_ipc_wrapper = doc.get("ok").is_some() || doc.get("exit_code").is_some();
    let status_obj = if is_ipc_wrapper {
        let ok = doc.get("ok").and_then(Json::as_bool) == Some(true);
        let exit_ok = doc.get("exit_code").is_none_or(|v| v.as_u64() == Some(0));
        if !ok || !exit_ok {
            let msg = doc
                .get("error")
                .and_then(Json::as_str)
                .unwrap_or("fmined returned ok=false");
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("fmined status failed: {msg}"),
            ));
        }
        doc.get("status").and_then(Json::as_object).ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "fmined status reply missing \"status\" object",
            )
        })?
    } else if let Some(obj) = doc.as_object() {
        obj
    } else {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "fmined status JSON must be an object",
        ));
    };

    let schema = status_obj
        .get("schema")
        .and_then(Json::as_str)
        .unwrap_or("");
    if schema != STATUS_SCHEMA {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!("unexpected fmined status schema {schema:?} (expected {STATUS_SCHEMA:?})"),
        ));
    }

    // Enforce INV-002 all-false flags on live daemon status payloads.
    let flags = status_obj
        .get("flags")
        .and_then(Json::as_object)
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "fmined status missing flags object (INV-002)",
            )
        })?;
    for &flag in &INV002_FLAGS {
        if flags.get(flag).and_then(Json::as_bool) != Some(false) {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("INV-002 violation in fmined status: flag {flag:?} is not false"),
            ));
        }
    }

    let node_id = status_obj
        .get("node_id")
        .and_then(Json::as_str)
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "fmined status missing string node_id",
            )
        })?;
    let role = status_obj
        .get("role")
        .and_then(Json::as_str)
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "fmined status missing string role",
            )
        })?;
    let mode = status_obj
        .get("mode")
        .and_then(Json::as_str)
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "fmined status missing string mode",
            )
        })?;
    let read_only_degraded_cell = match status_obj.get("read_only_cell") {
        None | Some(Json::Null) => None,
        Some(Json::Str(s)) => Some(s.clone()),
        Some(_) => {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "fmined status read_only_cell must be string or null",
            ));
        }
    };
    let restarts_total = parse_nonneg_u64(status_obj.get("restarts_total"), "restarts_total")?;
    let running_regions = parse_string_array(status_obj.get("running_regions"), "running_regions")?;
    let stale_peers = parse_string_array(status_obj.get("stale_peers"), "stale_peers")?;

    let mut sync_cells = Vec::new();
    if let Some(raw_leases) = status_obj.get("leases") {
        let leases = raw_leases.as_array().ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "fmined status field \"leases\" must be an array",
            )
        })?;
        for item in leases {
            let l = item.as_object().ok_or_else(|| {
                Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "every element of fmined status \"leases\" must be an object",
                )
            })?;
            let cell_id = l
                .get("cell_id")
                .and_then(Json::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        "fmined status lease entry missing non-empty string cell_id",
                    )
                })?
                .to_string();
            let epoch = parse_req_nonneg_u64(l.get("epoch"), "leases[].epoch")?;
            let committed =
                parse_req_nonneg_u64(l.get("committed_count"), "leases[].committed_count")?;
            let holder_id = l
                .get("holder_id")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string();
            let mmr = l
                .get("mmr_root")
                .and_then(Json::as_str)
                .map(short_hex)
                .unwrap_or_else(|| "-".to_string());
            let is_degraded_cell = read_only_degraded_cell.as_deref() == Some(cell_id.as_str());
            sync_cells.push(SyncCellRow {
                cell_id,
                epoch,
                local_seq: committed,
                remote_seq: committed,
                missing_batches: 0,
                status_label: if is_degraded_cell {
                    "read_only_degraded".to_string()
                } else {
                    "leased".to_string()
                },
                stale_age_ms: None,
                mmr_root_short: mmr,
                holder_id,
                severity: if is_degraded_cell || mode == "read_only_degraded" {
                    Severity::Critical
                } else {
                    Severity::Nominal
                },
            });
        }
    }

    if let Some(vv_text) = version_vector_raw {
        merge_version_vector_json(
            vv_text,
            mode,
            read_only_degraded_cell.as_deref(),
            &mut sync_cells,
        )?;
    }

    let ingest_sites = match status_obj.get("telemetry") {
        None | Some(Json::Null) => Vec::new(),
        Some(val) => {
            let tel_obj = val.as_object().ok_or_else(|| {
                Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "fmined status field \"telemetry\" must be an object",
                )
            })?;
            parse_telemetry_object(Some(tel_obj), node_id)?
        }
    };

    let open_cnt_field = status_obj.get("open_obligations_count");
    let open_cnt = parse_nonneg_u64(open_cnt_field, "open_obligations_count")?;
    let obligations = match status_obj.get("open_obligations") {
        None | Some(Json::Null) => {
            let mut summary = ObligationQueueSummary::empty();
            summary.total_open = usize::try_from(open_cnt).unwrap_or(usize::MAX);
            summary
        }
        Some(val) => {
            let arr = val.as_array().ok_or_else(|| {
                Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "fmined status field \"open_obligations\" must be an array",
                )
            })?;
            let mut entries = Vec::with_capacity(arr.len());
            for item in arr {
                let obj = item.as_object().ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        "every element of fmined status \"open_obligations\" must be an object",
                    )
                })?;
                let cell_id = obj
                    .get("cell_id")
                    .and_then(Json::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        Refusal::new(
                            RefusalCode::OutsidePhysicalDomain109,
                            "fmined open_obligations entry missing non-empty string cell_id",
                        )
                    })?
                    .to_string();
                let obligation_id = obj
                    .get("obligation_id")
                    .and_then(Json::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        Refusal::new(
                            RefusalCode::OutsidePhysicalDomain109,
                            "fmined open_obligations entry missing non-empty string obligation_id",
                        )
                    })?
                    .to_string();
                entries.push((cell_id, obligation_id));
            }
            if open_cnt_field.is_some_and(|v| !matches!(v, Json::Null))
                && usize::try_from(open_cnt) != Ok(entries.len())
            {
                return Err(Refusal::new(
                    RefusalCode::Conservation101,
                    format!(
                        "fmined status open_obligations_count ({open_cnt}) != open_obligations.len() ({})",
                        entries.len()
                    ),
                ));
            }
            ObligationQueueSummary::from_live_ledger_obligations(&entries)?
        }
    };

    OpsSnapshot::build(
        node_id,
        role,
        mode,
        read_only_degraded_cell,
        restarts_total,
        running_regions,
        stale_peers,
        now_ns,
        false,
        Confidentiality::public(),
        sync_cells,
        ingest_sites,
        obligations,
        Vec::new(),
        Vec::new(),
    )
}

fn merge_version_vector_json(
    vv_text: &str,
    mode: &str,
    read_only_degraded_cell: Option<&str>,
    sync_cells: &mut Vec<SyncCellRow>,
) -> Result<(), Refusal> {
    let doc = parse_json(vv_text)?;
    let is_ipc_wrapper = doc.get("ok").is_some() || doc.get("exit_code").is_some();
    let vv_obj = if is_ipc_wrapper {
        let ok = doc.get("ok").and_then(Json::as_bool) == Some(true);
        let exit_zero = doc.get("exit_code").is_none_or(|v| v.as_u64() == Some(0));
        if !ok || !exit_zero {
            let msg = doc
                .get("error")
                .and_then(Json::as_str)
                .unwrap_or("fmined version_vector returned error");
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("fmined version_vector failed: {msg}"),
            ));
        }
        doc.get("version_vector")
            .and_then(Json::as_object)
            .ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "fmined version_vector reply missing \"version_vector\" object",
                )
            })?
    } else if let Some(obj) = doc.as_object() {
        obj
    } else {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "fmined version_vector JSON must be an object",
        ));
    };

    let Some(raw_cells) = vv_obj.get("cells") else {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "fmined version_vector object missing \"cells\" array",
        ));
    };
    let cells = raw_cells.as_array().ok_or_else(|| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "fmined version_vector field \"cells\" must be an array",
        )
    })?;
    for item in cells {
        let c = item.as_object().ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "every element of fmined version_vector \"cells\" must be an object",
            )
        })?;
        let cell_id = c
            .get("cell_id")
            .and_then(Json::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "fmined version_vector cell missing non-empty string cell_id",
                )
            })?
            .to_string();
        let epoch = parse_req_nonneg_u64(c.get("epoch"), "version_vector.cells[].epoch")?;
        let commit_seq =
            parse_req_nonneg_u64(c.get("commit_seq"), "version_vector.cells[].commit_seq")?;
        let mmr_opt = c
            .get("mmr_root")
            .and_then(Json::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(short_hex);
        let is_degraded_cell = read_only_degraded_cell == Some(cell_id.as_str());
        let node_degraded = mode == "read_only_degraded";
        if let Some(existing) = sync_cells.iter_mut().find(|r| r.cell_id == cell_id) {
            existing.epoch = epoch.max(existing.epoch);
            if commit_seq >= existing.local_seq {
                existing.local_seq = commit_seq;
                existing.remote_seq = commit_seq;
                if let Some(mmr) = mmr_opt {
                    existing.mmr_root_short = mmr;
                }
            }
            if is_degraded_cell {
                existing.status_label = "read_only_degraded".to_string();
            }
            if is_degraded_cell || node_degraded {
                existing.severity = Severity::Critical;
            }
        } else {
            sync_cells.push(SyncCellRow {
                cell_id,
                epoch,
                local_seq: commit_seq,
                remote_seq: commit_seq,
                missing_batches: 0,
                status_label: if is_degraded_cell {
                    "read_only_degraded".to_string()
                } else {
                    "replica_tracked".to_string()
                },
                stale_age_ms: None,
                mmr_root_short: mmr_opt.unwrap_or_else(|| "-".to_string()),
                holder_id: String::new(),
                severity: if is_degraded_cell || node_degraded {
                    Severity::Critical
                } else {
                    Severity::Nominal
                },
            });
        }
    }
    Ok(())
}

fn parse_telemetry_object(
    tel_obj: Option<&BTreeMap<String, Json>>,
    default_site_id: &str,
) -> Result<Vec<IngestSiteRow>, Refusal> {
    let Some(obj) = tel_obj else {
        return Ok(Vec::new());
    };
    let enabled = match obj.get("enabled") {
        None => {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "fmined telemetry object missing boolean field \"enabled\"",
            ));
        }
        Some(v) => v.as_bool().ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "fmined telemetry field \"enabled\" must be a boolean",
            )
        })?,
    };
    if !enabled {
        return Ok(Vec::new());
    }
    let site_id = match obj.get("site_id") {
        None | Some(Json::Null) => default_site_id.to_string(),
        Some(v) => v
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "fmined telemetry field \"site_id\" must be a non-empty string",
                )
            })?
            .to_string(),
    };
    let total_offered = parse_req_nonneg_u64(obj.get("total_offered"), "telemetry.total_offered")?;
    let total_admitted =
        parse_req_nonneg_u64(obj.get("total_admitted"), "telemetry.total_admitted")?;
    let total_dropped = parse_req_nonneg_u64(obj.get("total_dropped"), "telemetry.total_dropped")?;
    let receipts_u64 = parse_req_nonneg_u64(
        obj.get("continuity_receipts"),
        "telemetry.continuity_receipts",
    )?;
    let receipt_count = usize::try_from(receipts_u64).unwrap_or(usize::MAX);
    let raw_ring_len = parse_req_nonneg_u64(obj.get("raw_ring_len"), "telemetry.raw_ring_len")?;
    let explicit_last_batch = match obj.get("last_batch_offered") {
        None | Some(Json::Null) => None,
        Some(v) => Some(parse_req_nonneg_u64(
            Some(v),
            "telemetry.last_batch_offered",
        )?),
    };
    let capacity_samples = match obj.get("capacity_samples") {
        None | Some(Json::Null) => explicit_last_batch.unwrap_or(total_offered).max(1),
        Some(v) => parse_req_nonneg_u64(Some(v), "telemetry.capacity_samples")?,
    };
    let offered_in_window = match explicit_last_batch {
        Some(n) => n,
        None => {
            // Without `last_batch_offered`, cumulative `total_offered > capacity_samples` with
            // zero drops cannot be distinguished from N healthy batches; refuse with 109 rather
            // than fabricating `rho` or falsely raising a PO-BED-7 silent-drop violation (101).
            if total_dropped == 0 && total_offered > capacity_samples {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "fmined telemetry payload for site {site_id:?} has cumulative total_offered ({total_offered}) > capacity_samples ({capacity_samples}) with zero drops and omits last_batch_offered; cannot compute per-batch rho without fabrication"
                    ),
                ));
            }
            total_offered
        }
    };
    let raw_ring_capacity = match obj.get("raw_ring_capacity") {
        None | Some(Json::Null) => raw_ring_len,
        Some(v) => parse_req_nonneg_u64(Some(v), "telemetry.raw_ring_capacity")?,
    };
    let last_drop_reason = match obj.get("last_drop_reason") {
        None | Some(Json::Null) => None,
        Some(Json::Str(s)) => Some(s.clone()),
        Some(_) => {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "fmined telemetry field \"last_drop_reason\" must be string or null",
            ));
        }
    };
    let row = IngestSiteRow::from_live_counters(
        site_id,
        capacity_samples,
        offered_in_window,
        total_offered,
        total_admitted,
        total_dropped,
        receipt_count,
        raw_ring_len,
        raw_ring_capacity,
        last_drop_reason,
    )?;
    Ok(vec![row])
}

/// Deterministic, explicitly labelled `SYNTHETIC DEMO` operational snapshot exercising all 5
/// plan §30.3 ops panels with real `VersionVector`/`detect_lag`, verified `ContinuityReceipt`s,
/// `ObligationRegistry`, read-only posting slots, and compiled `Refusal`s.
pub fn demo_synthetic_snapshot(now_ns: i64) -> Result<OpsSnapshot, Refusal> {
    let mut local = VersionVector::new();
    let mut remote = VersionVector::new();
    let r1 = sha256(b"demo-cell-carlin-seq42");
    let r2_loc = sha256(b"demo-cell-cortez-seq18");
    let r2_rem = sha256(b"demo-cell-cortez-seq25");
    let r3 = sha256(b"demo-cell-kibali-seq9");

    local.upsert(CellWatermark {
        cell_id: "CELL-SITE(carlin)".to_string(),
        epoch: 3,
        commit_seq: 42,
        mmr_root: r1,
        last_contact_ns: now_ns.saturating_sub(2_000_000_000),
    });
    remote.upsert(CellWatermark {
        cell_id: "CELL-SITE(carlin)".to_string(),
        epoch: 3,
        commit_seq: 42,
        mmr_root: r1,
        last_contact_ns: now_ns.saturating_sub(2_000_000_000),
    });
    local.upsert(CellWatermark {
        cell_id: "CELL-SITE(cortez)".to_string(),
        epoch: 2,
        commit_seq: 18,
        mmr_root: r2_loc,
        last_contact_ns: now_ns.saturating_sub(5_000_000_000),
    });
    remote.upsert(CellWatermark {
        cell_id: "CELL-SITE(cortez)".to_string(),
        epoch: 2,
        commit_seq: 25,
        mmr_root: r2_rem,
        last_contact_ns: now_ns.saturating_sub(4_000_000_000),
    });
    local.upsert(CellWatermark {
        cell_id: "CELL-SITE(kibali)".to_string(),
        epoch: 1,
        commit_seq: 9,
        mmr_root: r3,
        last_contact_ns: now_ns.saturating_sub(900_000_000_000),
    });
    remote.upsert(CellWatermark {
        cell_id: "CELL-SITE(kibali)".to_string(),
        epoch: 1,
        commit_seq: 9,
        mmr_root: r3,
        last_contact_ns: now_ns.saturating_sub(900_000_000_000),
    });

    let lag = detect_lag(&local, &remote, now_ns, 300_000_000_000);
    let mut sync_cells = SyncCellRow::from_lag_report(&lag, &local, &remote);
    for c in &mut sync_cells {
        c.holder_id = "fmined-site-demo".to_string();
    }

    // Verified ContinuityReceipt for overloaded synthetic site (admitted + dropped == offered).
    let mut dropped_by_signal = BTreeMap::new();
    dropped_by_signal.insert(101u32, 320u64);
    let mut receipt = ContinuityReceipt {
        site_id: "cortez-mill".to_string(),
        receipt_seq: 1,
        early_sealed_segment_root: sha256(b"demo-early-seal-cortez"),
        window_start_ns: 1_000,
        window_end_ns: 61_000,
        total_offered: 640,
        admitted_count: 320,
        dropped_count: 320,
        downsample_stride: 2,
        drop_reason: DropReason::QueueOverloadDownsampled,
        ring_retained_count: 640,
        dropped_by_signal,
        receipt_digest: fmine_core::Digest32([0u8; 32]),
    };
    receipt.receipt_digest = receipt.compute_digest().map_err(|e| e.to_refusal())?;

    let ingest_sites = vec![
        IngestSiteRow::from_receipts("carlin-mill", 500, 310, &[], 500, 1000)?,
        IngestSiteRow::from_receipts("cortez-mill", 500, 640, &[receipt], 640, 1000)?,
    ];

    let mut reg = ObligationRegistry::new();
    let _ = reg.open(
        "ob-sync-cortez-25",
        ObligationKind::ObSyncAck,
        RegionKind::Sync,
        now_ns.saturating_sub(45_000_000_000),
    );
    let _ = reg.open(
        "ob-post-2026Q2-carlin",
        ObligationKind::ObPost,
        RegionKind::FinanceBridge,
        now_ns.saturating_sub(420_000_000_000),
    );
    let obligations = ObligationQueueSummary::from_registry(&reg, now_ns, 300_000_000_000);

    let posting_slots = vec![
        PostingSlotRow {
            slot_id: "SLOT-CARLIN-001".to_string(),
            site_id: "carlin".to_string(),
            period: "2026Q2".to_string(),
            state: PostingSlotState::Reconciled,
            ob_post_id: Some("ob-post-2026Q2-carlin".to_string()),
            entry_ref: Some("FA-ENT-2026Q2-001".to_string()),
            certificate_digest_short: Some(short_hex(&sha256(b"demo-post-cert-1").to_hex())),
            refusal_code: None,
        },
        PostingSlotRow {
            slot_id: "SLOT-CORTEZ-002".to_string(),
            site_id: "cortez".to_string(),
            period: "2026Q2".to_string(),
            state: PostingSlotState::Refused,
            ob_post_id: Some("ob-post-2026Q2-cortez".to_string()),
            entry_ref: None,
            certificate_digest_short: None,
            refusal_code: Some(RefusalCode::FaRefusalRelayed501.as_str().to_string()),
        },
    ];

    let refusals = vec![RefusalRow::from_refusal(
        1,
        now_ns.saturating_sub(10_000_000_000),
        "Bullion",
        &Refusal::new(
            RefusalCode::FaRefusalRelayed501,
            "synthetic demo: FA period 2026Q2 closed awaiting adjusting approval",
        ),
    )];

    OpsSnapshot::build(
        "node-enterprise-demo",
        "enterprise",
        "running",
        None,
        0,
        vec![
            "Process".to_string(),
            "Node".to_string(),
            "Authority".to_string(),
            "Sync".to_string(),
            "FinanceBridge".to_string(),
            "Operations".to_string(),
        ],
        vec!["peer-kibali-sat".to_string()],
        now_ns,
        true,
        Confidentiality::public(),
        sync_cells,
        ingest_sites,
        obligations,
        posting_slots,
        refusals,
    )
}

// ---------------------------------------------------------------------------
// Minimal strict bounded JSON parser for `fmine.fmined.status.v1` IPC replies
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Number,
    Str(String),
    Array(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

impl Json {
    fn as_object(&self) -> Option<&BTreeMap<String, Json>> {
        match self {
            Self::Object(m) => Some(m),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Self::Array(a) => Some(a),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Int(v) => u64::try_from(*v).ok(),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&Json> {
        self.as_object().and_then(|m| m.get(key))
    }
}

fn parse_req_nonneg_u64(val: Option<&Json>, field: &str) -> Result<u64, Refusal> {
    let Some(v) = val else {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("fmined status missing required non-negative integer field {field:?}"),
        ));
    };
    v.as_u64().ok_or_else(|| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("fmined status field {field:?} must be a non-negative integer"),
        )
    })
}

fn parse_nonneg_u64(val: Option<&Json>, field: &str) -> Result<u64, Refusal> {
    match val {
        None => Ok(0),
        Some(v) => v.as_u64().ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("fmined status field {field:?} must be a non-negative integer"),
            )
        }),
    }
}

fn parse_string_array(val: Option<&Json>, field: &str) -> Result<Vec<String>, Refusal> {
    let Some(v) = val else {
        return Ok(Vec::new());
    };
    let arr = v.as_array().ok_or_else(|| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("fmined status field {field:?} must be an array of strings"),
        )
    })?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item.as_str().ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("every element of fmined status field {field:?} must be a string"),
            )
        })?;
        out.push(s.to_string());
    }
    Ok(out)
}

fn json_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(
        RefusalCode::OutsidePhysicalDomain109,
        format!("fmine-tui status json: {}", msg.into()),
    )
}

fn parse_json(input: &str) -> Result<Json, Refusal> {
    if input.len() > MAX_STATUS_JSON_BYTES {
        return Err(json_err("status payload exceeds MAX_STATUS_JSON_BYTES"));
    }
    let mut p = JsonParser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    p.skip_ws();
    let v = p.parse_value(0)?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err(json_err("trailing content after status JSON"));
    }
    Ok(v)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next_byte(&mut self) -> Result<u8, Refusal> {
        let b = self
            .bytes
            .get(self.pos)
            .copied()
            .ok_or_else(|| json_err("unexpected EOF"))?;
        self.pos += 1;
        Ok(b)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn expect_lit(&mut self, lit: &[u8]) -> Result<(), Refusal> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(json_err("invalid JSON literal"))
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<Json, Refusal> {
        if depth > MAX_STATUS_JSON_DEPTH {
            return Err(json_err("JSON nesting depth exceeded"));
        }
        self.skip_ws();
        match self.peek().ok_or_else(|| json_err("unexpected EOF"))? {
            b'n' => {
                self.expect_lit(b"null")?;
                Ok(Json::Null)
            }
            b't' => {
                self.expect_lit(b"true")?;
                Ok(Json::Bool(true))
            }
            b'f' => {
                self.expect_lit(b"false")?;
                Ok(Json::Bool(false))
            }
            b'"' => self.parse_string().map(Json::Str),
            b'[' => self.parse_array(depth + 1),
            b'{' => self.parse_object(depth + 1),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(json_err("unexpected token")),
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, Refusal> {
        let mut acc = 0u16;
        for _ in 0..4 {
            let b = self.next_byte()?;
            let d = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => return Err(json_err("invalid \\uXXXX hex")),
            };
            acc = (acc << 4) | d;
        }
        Ok(acc)
    }

    fn parse_string(&mut self) -> Result<String, Refusal> {
        if self.next_byte()? != b'"' {
            return Err(json_err("expected '\"'"));
        }
        let mut out = String::new();
        loop {
            let b = self.next_byte()?;
            match b {
                b'"' => return Ok(out),
                b'\\' => match self.next_byte()? {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{08}'),
                    b'f' => out.push('\u{0C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.next_byte()? != b'\\' || self.next_byte()? != b'u' {
                                return Err(json_err("unpaired surrogate"));
                            }
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(json_err("invalid low surrogate"));
                            }
                            let cp = 0x1_0000
                                + ((u32::from(code) - 0xD800) << 10)
                                + (u32::from(low) - 0xDC00);
                            out.push(char::from_u32(cp).ok_or_else(|| json_err("invalid scalar"))?);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return Err(json_err("unexpected low surrogate"));
                        } else {
                            out.push(
                                char::from_u32(u32::from(code))
                                    .ok_or_else(|| json_err("invalid scalar"))?,
                            );
                        }
                    }
                    _ => return Err(json_err("invalid escape")),
                },
                c if c < 0x20 => return Err(json_err("unescaped control byte")),
                c if c < 0x80 => out.push(char::from(c)),
                _ => {
                    let start = self.pos - 1;
                    while self.pos < self.bytes.len() && (self.bytes[self.pos] & 0xC0) == 0x80 {
                        self.pos += 1;
                    }
                    let s = std::str::from_utf8(&self.bytes[start..self.pos])
                        .map_err(|_| json_err("invalid UTF-8"))?;
                    out.push_str(s);
                }
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<Json, Refusal> {
        if depth > MAX_STATUS_JSON_DEPTH {
            return Err(json_err("JSON nesting depth exceeded"));
        }
        let _ = self.next_byte()?;
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.parse_value(depth)?);
            self.skip_ws();
            match self.next_byte()? {
                b',' => continue,
                b']' => return Ok(Json::Array(items)),
                _ => return Err(json_err("expected ',' or ']'")),
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Json, Refusal> {
        if depth > MAX_STATUS_JSON_DEPTH {
            return Err(json_err("JSON nesting depth exceeded"));
        }
        let _ = self.next_byte()?;
        self.skip_ws();
        let mut map = BTreeMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Object(map));
        }
        loop {
            self.skip_ws();
            let k = self.parse_string()?;
            self.skip_ws();
            if self.next_byte()? != b':' {
                return Err(json_err("expected ':'"));
            }
            let v = self.parse_value(depth)?;
            if map.insert(k, v).is_some() {
                return Err(json_err("duplicate object key"));
            }
            self.skip_ws();
            match self.next_byte()? {
                b',' => continue,
                b'}' => return Ok(Json::Object(map)),
                _ => return Err(json_err("expected ',' or '}'")),
            }
        }
    }

    fn parse_number(&mut self) -> Result<Json, Refusal> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(json_err("malformed number")),
        }
        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(json_err("missing fraction digits"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(json_err("missing exponent digits"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let lex = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| json_err("invalid number utf8"))?;
        if !is_float && let Ok(v) = lex.parse::<i64>() {
            return Ok(Json::Int(v));
        }
        Ok(Json::Number)
    }
}
