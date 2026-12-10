//! Determinism: BitwisePortable
//!
//! Strictly read-only operational snapshot model for `fmine-tui` (`BD-245`, plan §30.3):
//! wires directly to `fmine-sync::version_vector`, `fmine-telemetry::backpressure`,
//! `fmine-runtime::obligations`, read-only posting slots (`OB-POST`), and `fmine-evidence::CATALOG`.
//! Carries mandatory `INV-002` all-false authority flags, `INV-007` confidentiality wall label,
//! and canonical `TUI0` v1 BLAKE3 `snapshot_digest` (`INV-010`).

use std::collections::BTreeMap;

use fmine_claim::Confidentiality;
use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_evidence::{CATALOG, Refusal, RefusalCode};
use fmine_runtime::obligations::{
    ObligationJournalEvent, ObligationKind, ObligationRegistry, ObligationState,
};
use fmine_runtime::region::RegionKind;
use fmine_sync::version_vector::{CellLagStatus, LagReport, VersionVector};
use fmine_telemetry::backpressure::{ContinuityReceipt, DropReason};

/// Mandatory no-claim notice rendered permanently in every `fmine-tui` frame (`INV-002`, §30.3).
pub const TUI_NO_CLAIM: &str = "READ-ONLY OPS CONSOLE | NO AUTHORITY PATH | reserve_disclosure_claim=false execution_authorized=false geotechnical_signoff=false regulatory_compliance_claim=false";

/// Fixed-point denominator for ingest utilization `ρ` (`10_000` bps = `ρ = 1.0000`).
pub const RHO_BPS_SCALE: u32 = 10_000;

/// Visual + textual severity level (never conveyed by colour alone per plan §30.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Nominal,
    Warning,
    Critical,
}

impl Severity {
    #[must_use]
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Nominal => "[OK]",
            Self::Warning => "[WARN]",
            Self::Critical => "[CRIT]",
        }
    }

    #[must_use]
    const fn tag(self) -> u8 {
        match self {
            Self::Nominal => 0,
            Self::Warning => 1,
            Self::Critical => 2,
        }
    }
}

/// Panel 1 row: per-cell sync lag derived from `fmine-sync::version_vector` and `fmined` leases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncCellRow {
    pub cell_id: String,
    pub epoch: u64,
    pub local_seq: u64,
    pub remote_seq: u64,
    pub missing_batches: u64,
    pub status_label: String,
    pub stale_age_ms: Option<i64>,
    pub mmr_root_short: String,
    pub holder_id: String,
    pub severity: Severity,
}

impl SyncCellRow {
    /// Project a deterministic sorted list of [`SyncCellRow`]s directly from a real
    /// [`LagReport`] and local/remote [`VersionVector`]s (`fmine-sync::version_vector`).
    #[must_use]
    pub fn from_lag_report(
        report: &LagReport,
        local: &VersionVector,
        remote: &VersionVector,
    ) -> Vec<Self> {
        let mut rows = Vec::with_capacity(report.per_cell.len());
        for (cell_id, lag) in &report.per_cell {
            let loc = local.cells.get(cell_id);
            let rem = remote.cells.get(cell_id);
            let epoch = loc
                .map(|w| w.epoch)
                .or_else(|| rem.map(|w| w.epoch))
                .unwrap_or(0);
            let local_seq = loc.map_or(0, |w| w.commit_seq);
            let remote_seq = rem.map_or(0, |w| w.commit_seq);
            let mmr_root_short = loc
                .or(rem)
                .map(|w| short_hex(&w.mmr_root.to_hex()))
                .unwrap_or_else(|| "-".to_string());
            let (missing_batches, status_label, stale_age_ms, severity) = match lag {
                CellLagStatus::InSync => (0, "in_sync".to_string(), None, Severity::Nominal),
                CellLagStatus::Behind {
                    missing_batches, ..
                } => (
                    *missing_batches,
                    format!("behind(-{missing_batches})"),
                    None,
                    if *missing_batches >= 100 {
                        Severity::Critical
                    } else {
                        Severity::Warning
                    },
                ),
                CellLagStatus::Ahead {
                    local_seq: ls,
                    remote_seq: rs,
                } => (
                    0,
                    format!("ahead(+{})", ls.saturating_sub(*rs)),
                    None,
                    Severity::Warning,
                ),
                CellLagStatus::Stale { age_ns } => {
                    let age_ms = age_ns / 1_000_000;
                    (
                        0,
                        format!("stale({age_ms}ms)"),
                        Some(age_ms),
                        Severity::Critical,
                    )
                }
                CellLagStatus::Diverged {
                    local_epoch,
                    remote_epoch,
                    detail,
                } => (
                    0,
                    format!("diverged(e{local_epoch}!=e{remote_epoch}:{detail})"),
                    None,
                    Severity::Critical,
                ),
            };
            rows.push(Self {
                cell_id: cell_id.clone(),
                epoch,
                local_seq,
                remote_seq,
                missing_batches,
                status_label,
                stale_age_ms,
                mmr_root_short,
                holder_id: String::new(),
                severity,
            });
        }
        rows
    }
}

/// Panel 2 row: site telemetry ingest utilization `ρ` and verified `ContinuityReceipt` accounting
/// (`fmine-telemetry::backpressure`, `PO-BED-7`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestSiteRow {
    pub site_id: String,
    /// Fixed-point utilization `ρ` in basis points (`10_000` = `1.0000`, saturating at `u32::MAX`).
    pub rho_bps: u32,
    pub capacity_samples: u64,
    pub total_offered: u64,
    pub total_admitted: u64,
    pub total_dropped: u64,
    pub receipt_count: usize,
    pub ring_retained: u64,
    pub ring_capacity: u64,
    pub last_drop_reason: Option<String>,
    pub severity: Severity,
}

impl IngestSiteRow {
    /// Construct and verify a site ingest row from offered/capacity counters and real
    /// [`ContinuityReceipt`]s. Refuses any tampered or non-conserving receipt with `FMINE-REF-505`
    /// and any zero capacity or blank `site_id` with `FMINE-REF-109`.
    pub fn from_receipts(
        site_id: impl Into<String>,
        capacity_samples: u64,
        offered_in_window: u64,
        receipts: &[ContinuityReceipt],
        ring_retained: u64,
        ring_capacity: u64,
    ) -> Result<Self, Refusal> {
        let site_id = site_id.into();
        if site_id.trim().is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "ingest site_id must be non-empty",
            ));
        }
        if capacity_samples == 0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("ingest site {site_id:?} capacity_samples must be > 0"),
            ));
        }
        if ring_retained > ring_capacity {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "ingest site {site_id:?} ring_retained ({ring_retained}) exceeds ring_capacity ({ring_capacity})"
                ),
            ));
        }
        let mut total_offered = 0u64;
        let mut total_admitted = 0u64;
        let mut total_dropped = 0u64;
        let mut last_drop_reason = None;
        for receipt in receipts {
            receipt.verify().map_err(|e| e.to_refusal())?;
            if receipt.site_id != site_id {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "continuity receipt site {:?} does not match row site {site_id:?}",
                        receipt.site_id
                    ),
                ));
            }
            total_offered = total_offered.saturating_add(receipt.total_offered);
            total_admitted = total_admitted.saturating_add(receipt.admitted_count);
            total_dropped = total_dropped.saturating_add(receipt.dropped_count);
            last_drop_reason = Some(match receipt.drop_reason {
                DropReason::QueueOverloadDownsampled => "overload_downsampled".to_string(),
                DropReason::QueueHardLimitRejected => "hard_limit_rejected".to_string(),
            });
        }
        if receipts.is_empty() {
            if offered_in_window > capacity_samples {
                return Err(Refusal::new(
                    RefusalCode::Conservation101,
                    format!(
                        "PO-BED-7 silent-drop violation for site {site_id:?}: offered ({offered_in_window}) > capacity ({capacity_samples}) with zero ContinuityReceipts"
                    ),
                ));
            }
            total_offered = offered_in_window;
            total_admitted = offered_in_window;
        }
        let rho_bps = compute_rho_bps(offered_in_window, capacity_samples);
        let severity = if rho_bps >= RHO_BPS_SCALE || total_dropped > 0 {
            Severity::Critical
        } else if rho_bps >= 8_000 {
            Severity::Warning
        } else {
            Severity::Nominal
        };
        Ok(Self {
            site_id,
            rho_bps,
            capacity_samples,
            total_offered,
            total_admitted,
            total_dropped,
            receipt_count: receipts.len(),
            ring_retained,
            ring_capacity,
            last_drop_reason,
            severity,
        })
    }

    /// Construct and verify a site ingest row from live `fmined` telemetry status counters
    /// (`{"op":"status"}` / `{"op":"telemetry_status"}`), enforcing exact `PO-BED-7` conservation
    /// (`total_admitted + total_dropped == total_offered`, `offered_in_window <= total_offered`)
    /// and refusing silent drops (`total_dropped > 0 && receipt_count == 0` or
    /// `offered_in_window > capacity_samples && receipt_count == 0`, `FMINE-REF-101`).
    ///
    /// `rho_bps` is computed from the per-batch/window load (`offered_in_window / capacity_samples`)
    /// so cumulative healthy batches never trigger false overload alarms, while any historical drop
    /// (`total_dropped > 0`) still holds `Severity::Critical`.
    #[allow(
        clippy::too_many_arguments,
        reason = "explicit live telemetry status counters"
    )]
    pub fn from_live_counters(
        site_id: impl Into<String>,
        capacity_samples: u64,
        offered_in_window: u64,
        total_offered: u64,
        total_admitted: u64,
        total_dropped: u64,
        receipt_count: usize,
        ring_retained: u64,
        ring_capacity: u64,
        last_drop_reason: Option<String>,
    ) -> Result<Self, Refusal> {
        let site_id = site_id.into();
        if site_id.trim().is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "ingest site_id must be non-empty",
            ));
        }
        if capacity_samples == 0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("ingest site {site_id:?} capacity_samples must be > 0"),
            ));
        }
        if ring_retained > ring_capacity {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "ingest site {site_id:?} ring_retained ({ring_retained}) exceeds ring_capacity ({ring_capacity})"
                ),
            ));
        }
        if offered_in_window > total_offered {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "PO-BED-7 telemetry conservation failure for site {site_id:?}: last_batch_offered ({offered_in_window}) exceeds total_offered ({total_offered})"
                ),
            ));
        }
        if total_admitted.checked_add(total_dropped) != Some(total_offered) {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "PO-BED-7 telemetry conservation failure for site {site_id:?}: admitted ({total_admitted}) + dropped ({total_dropped}) != offered ({total_offered})"
                ),
            ));
        }
        if total_dropped > 0 && receipt_count == 0 {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "PO-BED-7 silent-drop violation for site {site_id:?}: dropped ({total_dropped}) samples with zero ContinuityReceipts"
                ),
            ));
        }
        if offered_in_window > capacity_samples && receipt_count == 0 {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "PO-BED-7 silent-drop violation for site {site_id:?}: batch offered ({offered_in_window}) > capacity ({capacity_samples}) with zero ContinuityReceipts"
                ),
            ));
        }
        let rho_bps = compute_rho_bps(offered_in_window, capacity_samples);
        let severity = if rho_bps >= RHO_BPS_SCALE || total_dropped > 0 {
            Severity::Critical
        } else if rho_bps >= 8_000 {
            Severity::Warning
        } else {
            Severity::Nominal
        };
        Ok(Self {
            site_id,
            rho_bps,
            capacity_samples,
            total_offered,
            total_admitted,
            total_dropped,
            receipt_count,
            ring_retained,
            ring_capacity,
            last_drop_reason,
            severity,
        })
    }

    /// Format `ρ` deterministically as `X.XX` (e.g., `0.85`, `1.42`).
    #[must_use]
    pub fn rho_display(&self) -> String {
        let whole = self.rho_bps / RHO_BPS_SCALE;
        let hundredths = (self.rho_bps % RHO_BPS_SCALE) / 100;
        format!("{whole}.{hundredths:02}")
    }
}

/// Exact integer `floor(offered * 10_000 / capacity)` clamped to `u32::MAX` (never `f64`).
#[must_use]
pub fn compute_rho_bps(offered: u64, capacity: u64) -> u32 {
    if capacity == 0 {
        return u32::MAX;
    }
    let scaled = u128::from(offered) * u128::from(RHO_BPS_SCALE);
    let q = scaled / u128::from(capacity);
    u32::try_from(q).unwrap_or(u32::MAX)
}

/// One open or tracked obligation entry for Panel 3 (`fmine-runtime::obligations`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObligationItem {
    pub obligation_id: String,
    pub kind_code: String,
    pub owner_region: String,
    pub state: String,
    pub age_ms: i64,
    pub overdue: bool,
    pub severity: Severity,
}

/// Panel 3 summary: durable obligation queues across all 8 plan §26.7 families (`OB-*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObligationQueueSummary {
    pub open_by_kind: BTreeMap<String, usize>,
    pub total_open: usize,
    pub total_resolved: usize,
    pub total_aborted: usize,
    pub overdue_count: usize,
    pub oldest_open_age_ms: i64,
    pub open_items: Vec<ObligationItem>,
}

impl ObligationQueueSummary {
    #[must_use]
    pub fn empty() -> Self {
        let mut open_by_kind = BTreeMap::new();
        for kind in ObligationKind::ALL {
            open_by_kind.insert(kind.code().to_string(), 0);
        }
        Self {
            open_by_kind,
            total_open: 0,
            total_resolved: 0,
            total_aborted: 0,
            overdue_count: 0,
            oldest_open_age_ms: 0,
            open_items: Vec::new(),
        }
    }

    /// Build a deterministic queue summary directly from a live [`ObligationRegistry`] at
    /// explicit virtual time `now_ns`.
    #[must_use]
    pub fn from_registry(
        registry: &ObligationRegistry,
        now_ns: i64,
        overdue_threshold_ns: i64,
    ) -> Self {
        let mut open_by_kind = BTreeMap::new();
        for kind in ObligationKind::ALL {
            open_by_kind.insert(kind.code().to_string(), 0);
        }
        let mut total_resolved = 0usize;
        let mut total_aborted = 0usize;
        for ev in registry.journal() {
            match ev {
                ObligationJournalEvent::Resolved { .. } => total_resolved += 1,
                ObligationJournalEvent::Aborted { .. } => total_aborted += 1,
                ObligationJournalEvent::Opened { .. }
                | ObligationJournalEvent::Indeterminate { .. } => {}
            }
        }
        let mut open_items = Vec::new();
        let mut overdue_count = 0usize;
        let mut oldest_open_age_ms = 0i64;
        for rec in registry.open_obligations() {
            let code = rec.kind.code().to_string();
            *open_by_kind.entry(code.clone()).or_insert(0) += 1;
            let age_ns = now_ns.saturating_sub(rec.opened_at_ns).max(0);
            let age_ms = age_ns / 1_000_000;
            if age_ms > oldest_open_age_ms {
                oldest_open_age_ms = age_ms;
            }
            let overdue = age_ns > overdue_threshold_ns;
            if overdue {
                overdue_count += 1;
            }
            let severity = if overdue || rec.kind == ObligationKind::ObTarp {
                Severity::Critical
            } else {
                Severity::Warning
            };
            open_items.push(ObligationItem {
                obligation_id: rec.obligation_id.clone(),
                kind_code: code,
                owner_region: region_label(rec.owner_region).to_string(),
                state: obligation_state_str(rec.state).to_string(),
                age_ms,
                overdue,
                severity,
            });
        }
        open_items.sort_by(|a, b| a.obligation_id.cmp(&b.obligation_id));
        Self {
            open_by_kind,
            total_open: open_items.len(),
            total_resolved,
            total_aborted,
            overdue_count,
            oldest_open_age_ms,
            open_items,
        }
    }

    /// Build a deterministic queue summary from live `(cell_id, obligation_id)` entries persisted
    /// in an `fmined` L0 ledger (`status.open_obligations`).
    pub fn from_live_ledger_obligations(entries: &[(String, String)]) -> Result<Self, Refusal> {
        let mut open_by_kind = BTreeMap::new();
        for kind in ObligationKind::ALL {
            open_by_kind.insert(kind.code().to_string(), 0);
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut open_items = Vec::with_capacity(entries.len());
        for (cell_id, ob_id) in entries {
            if cell_id.trim().is_empty() || ob_id.trim().is_empty() {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "live ledger obligation requires non-empty cell_id and obligation_id",
                ));
            }
            if !seen.insert((cell_id.as_str(), ob_id.as_str())) {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "duplicate live ledger obligation ({cell_id:?}, {ob_id:?}) in status payload"
                    ),
                ));
            }
            let kind_code = classify_live_obligation_kind(ob_id);
            *open_by_kind.entry(kind_code.to_string()).or_insert(0) += 1;
            let severity = if kind_code == ObligationKind::ObTarp.code() {
                Severity::Critical
            } else {
                Severity::Warning
            };
            open_items.push(ObligationItem {
                obligation_id: ob_id.clone(),
                kind_code: kind_code.to_string(),
                owner_region: cell_id.clone(),
                state: "open".to_string(),
                age_ms: 0,
                overdue: false,
                severity,
            });
        }
        open_items.sort_by(|a, b| {
            a.obligation_id
                .cmp(&b.obligation_id)
                .then_with(|| a.owner_region.cmp(&b.owner_region))
        });
        Ok(Self {
            open_by_kind,
            total_open: open_items.len(),
            total_resolved: 0,
            total_aborted: 0,
            overdue_count: 0,
            oldest_open_age_ms: 0,
            open_items,
        })
    }

    /// Aggregate severity across overdue obligations, critical open items (e.g. `OB-TARP`), and
    /// any remaining open durable obligations.
    #[must_use]
    pub fn severity(&self) -> Severity {
        if self.overdue_count > 0
            || self
                .open_items
                .iter()
                .any(|item| item.severity == Severity::Critical)
        {
            Severity::Critical
        } else if self.total_open > 0 {
            Severity::Warning
        } else {
            Severity::Nominal
        }
    }
}

fn classify_live_obligation_kind(ob_id: &str) -> &'static str {
    for kind in ObligationKind::ALL {
        let code = kind.code();
        if ob_id == code
            || ob_id.strip_prefix(code).is_some_and(|rest| {
                rest.starts_with('-') || rest.starts_with(':') || rest.starts_with('/')
            })
        {
            return code;
        }
    }
    "OB-LEDGER"
}

fn obligation_state_str(state: ObligationState) -> &'static str {
    match state {
        ObligationState::Open => "open",
        ObligationState::Resolved => "resolved",
        ObligationState::Aborted => "aborted",
        ObligationState::Indeterminate => "indeterminate",
    }
}

fn region_label(region: RegionKind) -> &'static str {
    match region {
        RegionKind::Process => "Process",
        RegionKind::Node => "Node",
        RegionKind::Authority => "Authority",
        RegionKind::LedgerWriter => "LedgerWriter",
        RegionKind::ObjectStore => "ObjectStore",
        RegionKind::Ingest => "Ingest",
        RegionKind::Telemetry => "Telemetry",
        RegionKind::ImportQuarantine => "ImportQuarantine",
        RegionKind::Compute => "Compute",
        RegionKind::EstimationRun => "EstimationRun",
        RegionKind::Law => "Law",
        RegionKind::Projection => "Projection",
        RegionKind::Sync => "Sync",
        RegionKind::PeerSession => "PeerSession",
        RegionKind::Transfer => "Transfer",
        RegionKind::FinanceBridge => "FinanceBridge",
        RegionKind::Effect => "Effect",
        RegionKind::Operations => "Operations",
    }
}

/// Read-only posting slot lifecycle state displayed in Panel 4 (plan §21.3, §30.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PostingSlotState {
    Planned,
    Prepared,
    DryRun,
    Committed,
    Reconciled,
    Refused,
}

impl PostingSlotState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Prepared => "prepared",
            Self::DryRun => "dry_run",
            Self::Committed => "committed",
            Self::Reconciled => "reconciled",
            Self::Refused => "refused",
        }
    }

    #[must_use]
    pub const fn severity(self) -> Severity {
        match self {
            Self::Committed | Self::Reconciled => Severity::Nominal,
            Self::Planned | Self::Prepared | Self::DryRun => Severity::Warning,
            Self::Refused => Severity::Critical,
        }
    }
}

/// Panel 4 row: strictly read-only posting slot status (`OB-POST`, zero mutation path).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostingSlotRow {
    pub slot_id: String,
    pub site_id: String,
    pub period: String,
    pub state: PostingSlotState,
    pub ob_post_id: Option<String>,
    pub entry_ref: Option<String>,
    pub certificate_digest_short: Option<String>,
    pub refusal_code: Option<String>,
}

impl PostingSlotRow {
    /// Validate that `slot_id`/`site_id`/`period` are non-empty and any attached `refusal_code`
    /// is registered in `fmine_evidence::CATALOG` (`FMINE-REF-207` on unknown code).
    pub fn validate(&self) -> Result<(), Refusal> {
        if self.slot_id.trim().is_empty()
            || self.site_id.trim().is_empty()
            || self.period.trim().is_empty()
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "posting slot requires non-empty slot_id, site_id, and period",
            ));
        }
        if let Some(ref code) = self.refusal_code
            && !is_registered_refusal(code)
        {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "posting slot {} carries unregistered refusal code {code:?}",
                    self.slot_id
                ),
            ));
        }
        if self.state == PostingSlotState::Refused && self.refusal_code.is_none() {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "refused posting slot {} must carry a registered refusal_code",
                    self.slot_id
                ),
            ));
        }
        Ok(())
    }
}

/// Panel 5 row: typed refusal feed item bound strictly to `fmine_evidence::CATALOG`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusalRow {
    pub seq: u64,
    pub occurred_at_ns: i64,
    pub subsystem: String,
    pub code: String,
    pub exit_code: u8,
    pub what: String,
    pub fix: String,
}

impl RefusalRow {
    /// Construct from a compiled [`Refusal`].
    #[must_use]
    pub fn from_refusal(
        seq: u64,
        occurred_at_ns: i64,
        subsystem: impl Into<String>,
        r: &Refusal,
    ) -> Self {
        Self {
            seq,
            occurred_at_ns,
            subsystem: subsystem.into(),
            code: r.code.to_string(),
            exit_code: r.exit_code,
            what: r.what.clone(),
            fix: r.fix.to_string(),
        }
    }

    /// Validate that `code` exists in `fmine_evidence::CATALOG` and `exit_code` matches its spec.
    pub fn validate(&self) -> Result<(), Refusal> {
        let Some(spec) = CATALOG.iter().find(|s| s.code == self.code) else {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "unregistered refusal code {:?} in TUI refusal feed",
                    self.code
                ),
            ));
        };
        if spec.exit_code != self.exit_code {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "refusal {} exit_code {} disagrees with CATALOG ({})",
                    self.code, self.exit_code, spec.exit_code
                ),
            ));
        }
        if self.what.trim().is_empty() || self.fix.trim().is_empty() {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "refusal {} must carry non-empty what and fix text",
                    self.code
                ),
            ));
        }
        Ok(())
    }
}

/// Complete, validated, read-only operational snapshot rendered by `fmine-tui`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpsSnapshot {
    pub node_id: String,
    pub role: String,
    pub mode: String,
    pub read_only_degraded_cell: Option<String>,
    pub restarts_total: u64,
    pub running_regions: Vec<String>,
    pub stale_peers: Vec<String>,
    pub captured_at_ns: i64,
    pub synthetic: bool,
    pub confidentiality: Confidentiality,
    pub sync_cells: Vec<SyncCellRow>,
    pub ingest_sites: Vec<IngestSiteRow>,
    pub obligations: ObligationQueueSummary,
    pub posting_slots: Vec<PostingSlotRow>,
    pub refusals: Vec<RefusalRow>,
    /// Mandatory `INV-002` authority flags (always `[false; 4]`).
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub geotechnical_signoff: bool,
    pub regulatory_compliance_claim: bool,
    pub snapshot_digest: Digest32,
}

impl OpsSnapshot {
    /// Validate every field (`INV-002`, `CATALOG` refusal parity, posting slot invariants), sort
    /// collections deterministically, and compute the canonical `TUI0` v1 BLAKE3 digest.
    #[allow(
        clippy::too_many_arguments,
        reason = "complete validated snapshot fields across all five ops panels"
    )]
    pub fn build(
        node_id: impl Into<String>,
        role: impl Into<String>,
        mode: impl Into<String>,
        read_only_degraded_cell: Option<String>,
        restarts_total: u64,
        mut running_regions: Vec<String>,
        mut stale_peers: Vec<String>,
        captured_at_ns: i64,
        synthetic: bool,
        confidentiality: Confidentiality,
        mut sync_cells: Vec<SyncCellRow>,
        mut ingest_sites: Vec<IngestSiteRow>,
        obligations: ObligationQueueSummary,
        mut posting_slots: Vec<PostingSlotRow>,
        mut refusals: Vec<RefusalRow>,
    ) -> Result<Self, Refusal> {
        let node_id = node_id.into();
        let role = role.into();
        let mode = mode.into();
        if node_id.trim().is_empty() || role.trim().is_empty() || mode.trim().is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "OpsSnapshot requires non-empty node_id, role, and mode",
            ));
        }
        for slot in &posting_slots {
            slot.validate()?;
        }
        for r in &refusals {
            r.validate()?;
        }

        running_regions.sort();
        stale_peers.sort();
        sync_cells.sort_by(|a, b| a.cell_id.cmp(&b.cell_id));
        ingest_sites.sort_by(|a, b| a.site_id.cmp(&b.site_id));
        posting_slots.sort_by(|a, b| {
            a.period
                .cmp(&b.period)
                .then_with(|| a.site_id.cmp(&b.site_id))
                .then_with(|| a.slot_id.cmp(&b.slot_id))
        });
        refusals.sort_by(|a, b| b.seq.cmp(&a.seq).then_with(|| a.code.cmp(&b.code)));

        let mut snap = Self {
            node_id,
            role,
            mode,
            read_only_degraded_cell,
            restarts_total,
            running_regions,
            stale_peers,
            captured_at_ns,
            synthetic,
            confidentiality,
            sync_cells,
            ingest_sites,
            obligations,
            posting_slots,
            refusals,
            reserve_disclosure_claim: false,
            execution_authorized: false,
            geotechnical_signoff: false,
            regulatory_compliance_claim: false,
            snapshot_digest: Digest32([0u8; 32]),
        };
        snap.snapshot_digest = snap.compute_digest();
        Ok(snap)
    }

    /// Enforce `INV-007` confidentiality wall clearance before displaying snapshot contents.
    pub fn check_clearance(&self, session_clearance: &Confidentiality) -> Result<(), Refusal> {
        if let Some(code) = self.confidentiality.refusal_over(session_clearance) {
            return Err(Refusal::new(
                code,
                "fmine-tui session clearance cannot inspect walled ops snapshot (INV-007)",
            ));
        }
        Ok(())
    }

    /// Verify `INV-002` all-false authority flags, structural invariants, and `CATALOG` refusal parity.
    pub fn verify_invariants(&self) -> Result<(), Refusal> {
        if self.node_id.trim().is_empty()
            || self.role.trim().is_empty()
            || self.mode.trim().is_empty()
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "OpsSnapshot requires non-empty node_id, role, and mode",
            ));
        }
        if self.reserve_disclosure_claim
            || self.execution_authorized
            || self.geotechnical_signoff
            || self.regulatory_compliance_claim
        {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "INV-002 violation: OpsSnapshot authority flag set to true",
            ));
        }
        for site in &self.ingest_sites {
            if site.site_id.trim().is_empty() || site.capacity_samples == 0 {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "OpsSnapshot ingest site has blank site_id or zero capacity",
                ));
            }
        }
        for slot in &self.posting_slots {
            slot.validate()?;
        }
        for r in &self.refusals {
            r.validate()?;
        }
        Ok(())
    }

    /// Overall worst severity across node mode and all 5 operational panels.
    #[must_use]
    pub fn overall_severity(&self) -> Severity {
        let mut worst = if self.mode == "read_only_degraded" || !self.stale_peers.is_empty() {
            Severity::Critical
        } else if self.mode != "running" {
            Severity::Warning
        } else {
            Severity::Nominal
        };
        for c in &self.sync_cells {
            worst = worst.max(c.severity);
        }
        for s in &self.ingest_sites {
            worst = worst.max(s.severity);
        }
        worst = worst.max(self.obligations.severity());
        for p in &self.posting_slots {
            worst = worst.max(p.state.severity());
        }
        if !self.refusals.is_empty() {
            worst = worst.max(Severity::Critical);
        }
        worst
    }

    #[must_use]
    pub fn compute_digest(&self) -> Digest32 {
        let mut enc = Encoder::new_frame(*b"TUI0", 1);
        enc.put_str(&self.node_id);
        enc.put_str(&self.role);
        enc.put_str(&self.mode);
        enc.put_str(self.read_only_degraded_cell.as_deref().unwrap_or(""));
        enc.put_u64(self.restarts_total);
        enc.put_i64(self.captured_at_ns);
        enc.put_u8(u8::from(self.synthetic));
        enc.put_str(&format!("{:?}", self.confidentiality));
        enc.put_u64(self.running_regions.len() as u64);
        for r in &self.running_regions {
            enc.put_str(r);
        }
        enc.put_u64(self.stale_peers.len() as u64);
        for p in &self.stale_peers {
            enc.put_str(p);
        }
        enc.put_u64(self.sync_cells.len() as u64);
        for c in &self.sync_cells {
            enc.put_str(&c.cell_id);
            enc.put_u64(c.epoch);
            enc.put_u64(c.local_seq);
            enc.put_u64(c.remote_seq);
            enc.put_u64(c.missing_batches);
            enc.put_str(&c.status_label);
            enc.put_i64(c.stale_age_ms.unwrap_or(-1));
            enc.put_str(&c.mmr_root_short);
            enc.put_str(&c.holder_id);
            enc.put_u8(c.severity.tag());
        }
        enc.put_u64(self.ingest_sites.len() as u64);
        for s in &self.ingest_sites {
            enc.put_str(&s.site_id);
            enc.put_u32(s.rho_bps);
            enc.put_u64(s.capacity_samples);
            enc.put_u64(s.total_offered);
            enc.put_u64(s.total_admitted);
            enc.put_u64(s.total_dropped);
            enc.put_u64(s.receipt_count as u64);
            enc.put_u64(s.ring_retained);
            enc.put_u64(s.ring_capacity);
            enc.put_str(s.last_drop_reason.as_deref().unwrap_or(""));
            enc.put_u8(s.severity.tag());
        }
        enc.put_u64(self.obligations.total_open as u64);
        enc.put_u64(self.obligations.total_resolved as u64);
        enc.put_u64(self.obligations.total_aborted as u64);
        enc.put_u64(self.obligations.overdue_count as u64);
        enc.put_i64(self.obligations.oldest_open_age_ms);
        enc.put_u64(self.obligations.open_by_kind.len() as u64);
        for (k, &v) in &self.obligations.open_by_kind {
            enc.put_str(k);
            enc.put_u64(v as u64);
        }
        enc.put_u64(self.obligations.open_items.len() as u64);
        for it in &self.obligations.open_items {
            enc.put_str(&it.obligation_id);
            enc.put_str(&it.kind_code);
            enc.put_str(&it.owner_region);
            enc.put_str(&it.state);
            enc.put_i64(it.age_ms);
            enc.put_u8(u8::from(it.overdue));
            enc.put_u8(it.severity.tag());
        }
        enc.put_u64(self.posting_slots.len() as u64);
        for p in &self.posting_slots {
            enc.put_str(&p.slot_id);
            enc.put_str(&p.site_id);
            enc.put_str(&p.period);
            enc.put_str(p.state.as_str());
            enc.put_str(p.ob_post_id.as_deref().unwrap_or(""));
            enc.put_str(p.entry_ref.as_deref().unwrap_or(""));
            enc.put_str(p.certificate_digest_short.as_deref().unwrap_or(""));
            enc.put_str(p.refusal_code.as_deref().unwrap_or(""));
        }
        enc.put_u64(self.refusals.len() as u64);
        for r in &self.refusals {
            enc.put_u64(r.seq);
            enc.put_i64(r.occurred_at_ns);
            enc.put_str(&r.subsystem);
            enc.put_str(&r.code);
            enc.put_u8(r.exit_code);
            enc.put_str(&r.what);
            enc.put_str(&r.fix);
        }
        enc.put_u8(u8::from(self.reserve_disclosure_claim));
        enc.put_u8(u8::from(self.execution_authorized));
        enc.put_u8(u8::from(self.geotechnical_signoff));
        enc.put_u8(u8::from(self.regulatory_compliance_claim));
        blake3_hash(&enc.finish())
    }
}

/// Returns `true` iff `code` exists in the compiled `fmine_evidence::CATALOG`.
#[must_use]
pub fn is_registered_refusal(code: &str) -> bool {
    CATALOG.iter().any(|s| s.code == code)
}

#[must_use]
pub(crate) fn short_hex(hex: &str) -> String {
    hex.chars().take(12).collect()
}
