//! Authorized, anchor-verified historical claim lineage read (`bd-sa9g`, plan §26.1, §27.4, §31).
//!
//! Exposes a single high-value read query over [`LineageStore::lineage_as_of_seq`]: the directed
//! lineage subgraph rooted at `root_id` strictly as known at `as_of_seq` under an independently
//! pinned historical anchor `(cell_id, anchor_applied, anchor_head)`.
//!
//! Fail-closed barrier order (never bypassed by raw sequence numbers or stale projections):
//! 1. Validate identifier syntax (`cell_id`, `root_id`).
//! 2. Verify `cell_id` is explicitly admitted and verify `Confidentiality::refusal_over` against
//!    `caller_clearance` **before** touching the authority ledger, projector, or `root_id`
//!    (`INV-007`, `PO-SEC-1`: cross-wall requests reveal zero IDs, counts, or existence).
//! 3. Verify the caller's retained anchor `(anchor_applied, anchor_head)` matches the exact
//!    verified batch-digest prefix of `authority_ledger` (`L0Ledger`, read-only, zero writes)
//!    and `as_of_seq < anchor_applied`.
//! 4. Verify the `Projection<LineageStore>` barrier: persisted marks equal in-memory marks,
//!    cell status is not `Diverged`, and `mark.applied >= anchor_applied`.
//! 5. Run [`LineageStore::lineage_as_of_seq`], enforce the response node bound, compute true
//!    zero-parent `leaf_ancestry`, surface explicit `missing_parents`, and return the same
//!    verified retained anchor so earlier answers stay bit-for-bit invariant after supersession.
//!
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::Confidentiality;
use fmine_core::hash::Digest32;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_ledger::l0::L0Ledger;

use crate::lineage::{
    HistoricalNodeView, LineageNodeKind, LineageStatus, LineageStore, LineageStoreError,
};
use crate::mark::Status;
use crate::projection::{Projection, Projector};

/// Canonical schema identifier for pinned historical claim-trace responses (`bd-sa9g`).
pub const HISTORICAL_TRACE_SCHEMA: &str = "fmine.claim.trace.historical.v1";

/// Hard upper bound on nodes returned in one bounded historical lineage response.
pub const MAX_HISTORICAL_TRACE_NODES: usize = 10_000;

const MAX_CELL_ID_BYTES: usize = 128;
const MAX_ROOT_ID_BYTES: usize = 256;

/// Constant non-leaking refusal text for unadmitted or cross-wall cells (`INV-007`, `PO-SEC-1`).
/// Emitted identically whether a node exists or not so cross-wall callers cannot probe existence.
pub const WALL_DENIED_DETAIL: &str =
    "requested cell is not admitted or outside caller confidentiality clearance (INV-007)";

/// Server-held admission record binding one authorized authority cell to its confidentiality label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmittedCellPolicy {
    pub cell_id: String,
    pub confidentiality: Confidentiality,
}

/// Caller request for a pinned historical lineage read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoricalTraceQuery {
    pub cell_id: String,
    pub root_id: String,
    pub as_of_seq: u64,
    pub anchor_applied: u64,
    pub anchor_head: Digest32,
}

/// Retained authority anchor verified against the cell's hash-chained ledger prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedAnchor {
    pub cell_id: String,
    pub applied: u64,
    pub head: Digest32,
}

/// Bounded, canonical, supersession-invariant historical lineage response (`bd-sa9g`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoricalTraceResponse {
    pub cell_id: String,
    pub root_id: String,
    pub as_of_seq: u64,
    pub anchor: VerifiedAnchor,
    pub nodes: BTreeMap<String, HistoricalNodeView>,
    /// Canonical declared parent IDs for each node in `nodes` strictly at `as_of_seq`
    /// (includes parents later listed in `missing_parents`, so `parents.is_empty()` matches
    /// `leaf_ancestry` membership exactly).
    pub node_parents: BTreeMap<String, Vec<String>>,
    pub edges: BTreeSet<(String, String)>,
    /// True zero-parent leaf ancestor node IDs present in `nodes` at `as_of_seq`.
    pub leaf_ancestry: BTreeSet<String>,
    /// Parent IDs referenced by reachable nodes at `as_of_seq` that did not exist at `as_of_seq`.
    pub missing_parents: BTreeSet<String>,
    /// Certified BLAKE3 subgraph digest from [`LineageStore::lineage_as_of_seq`].
    pub lineage_digest: Digest32,
}

impl HistoricalTraceResponse {
    /// Renders the canonical deterministic JSON payload (zero whitespace variance, sorted keys).
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut nodes_json = Vec::with_capacity(self.nodes.len());
        for (node_id, view) in &self.nodes {
            let parents: Vec<String> = self
                .node_parents
                .get(node_id)
                .map(|ps| {
                    ps.iter()
                        .map(|parent| format!("\"{}\"", escape_json(parent)))
                        .collect()
                })
                .unwrap_or_default();
            nodes_json.push(format!(
                "{{\"node_id\":\"{}\",\"kind\":\"{}\",\"revision_seq\":{},\"available_at_ns\":{},\
                 \"status\":\"{}\",\"parents\":[{}]}}",
                escape_json(node_id),
                kind_name(view.kind),
                view.seq,
                view.available_at_ns,
                status_name(view.status),
                parents.join(","),
            ));
        }

        let edges_json: Vec<String> = self
            .edges
            .iter()
            .map(|(c, p)| format!("[\"{}\",\"{}\"]", escape_json(c), escape_json(p)))
            .collect();

        let leaves_json: Vec<String> = self
            .leaf_ancestry
            .iter()
            .map(|id| format!("\"{}\"", escape_json(id)))
            .collect();

        let missing_json: Vec<String> = self
            .missing_parents
            .iter()
            .map(|id| format!("\"{}\"", escape_json(id)))
            .collect();

        format!(
            "{{\"schema\":\"{HISTORICAL_TRACE_SCHEMA}\",\"mode\":\"pinned_historical_lineage\",\
             \"cell_id\":\"{}\",\"root_id\":\"{}\",\"as_of_seq\":{},\
             \"anchor\":{{\"cell_id\":\"{}\",\"applied\":{},\"head\":\"{}\"}},\
             \"node_count\":{},\"nodes\":[{}],\"edges\":[{}],\
             \"leaf_ancestry\":[{}],\"missing_parents\":[{}],\
             \"lineage_digest\":\"{}\"}}",
            escape_json(&self.cell_id),
            escape_json(&self.root_id),
            self.as_of_seq,
            escape_json(&self.anchor.cell_id),
            self.anchor.applied,
            self.anchor.head.to_hex(),
            self.nodes.len(),
            nodes_json.join(","),
            edges_json.join(","),
            leaves_json.join(","),
            missing_json.join(","),
            self.lineage_digest.to_hex(),
        )
    }
}

/// Executes a read-only, wall-authorized, anchor-verified historical claim lineage query.
///
/// Takes immutable references to `authority_ledger` and `projection`, structurally guaranteeing
/// zero authority writes and zero projection mutations.
pub fn execute_historical_trace(
    admitted_cells: &BTreeMap<String, AdmittedCellPolicy>,
    caller_clearance: &Confidentiality,
    authority_ledger: &L0Ledger,
    projection: &Projection<LineageStore>,
    query: &HistoricalTraceQuery,
) -> Result<HistoricalTraceResponse, Refusal> {
    // 1. Validate identifier syntax before any lookup.
    validate_id(&query.cell_id, MAX_CELL_ID_BYTES, "cell_id")?;
    validate_id(&query.root_id, MAX_ROOT_ID_BYTES, "root_id")?;

    // 2. Enforce cell admission and confidentiality wall BEFORE touching ledger, projector, or root_id
    //    so unauthorized / cross-wall callers receive identical refusals with zero existence leakage.
    let Some(policy) = admitted_cells.get(&query.cell_id) else {
        return Err(Refusal::new(RefusalCode::MnpiWall301, WALL_DENIED_DETAIL));
    };
    if policy.cell_id != query.cell_id {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "admitted cell policy key does not match policy cell_id",
        ));
    }
    if let Some(code) = policy.confidentiality.refusal_over(caller_clearance) {
        return Err(Refusal::new(code, WALL_DENIED_DETAIL));
    }

    // 3. Verify retained anchor against the authoritative L0 ledger prefix (read-only).
    if query.anchor_applied == 0 {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            "retained anchor applied count must be >= 1",
        ));
    }
    if query.as_of_seq >= query.anchor_applied {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            format!(
                "requested as_of_seq {} is outside retained anchor applied={}",
                query.as_of_seq, query.anchor_applied
            ),
        ));
    }

    let committed = authority_ledger
        .committed_count(&query.cell_id)
        .map_err(|e| {
            Refusal::new(
                RefusalCode::StaleAnchor502,
                format!("authority read failed: {e}"),
            )
        })?;
    if query.anchor_applied > committed {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            format!(
                "retained anchor applied={} exceeds verified authority prefix length {committed}",
                query.anchor_applied
            ),
        ));
    }
    let actual_anchor_head = authority_ledger
        .prev_hash_at(&query.cell_id, query.anchor_applied)
        .map_err(|e| {
            Refusal::new(
                RefusalCode::StaleAnchor502,
                format!("authority anchor lookup failed: {e}"),
            )
        })?;
    if actual_anchor_head != query.anchor_head {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "retained anchor head digest does not match verified authority ledger prefix",
        ));
    }

    // 4. Projection barrier: persisted marks must match in-memory marks, cell must not be
    //    Diverged against the authority prefix, and projected mark must cover the retained anchor.
    let persisted_marks = projection
        .projector()
        .stored_marks()
        .map_err(|e| Refusal::new(RefusalCode::InputMissingOrUnreadable506, e.to_string()))?;
    let mem_mark = projection.anchor().marks.get(&query.cell_id);
    let stored_mark = persisted_marks.get(&query.cell_id);
    if mem_mark != stored_mark {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "projection persisted mark diverges from open projection mark",
        ));
    }

    let status = projection
        .status(authority_ledger, &query.cell_id)
        .map_err(|e| e.to_refusal())?;
    if status == Status::Diverged {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "lineage projection mark has diverged from authority ledger",
        ));
    }
    let Some(mark) = stored_mark else {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            "authority cell has not been projected into LineageStore",
        ));
    };
    if mark.applied < query.anchor_applied {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            format!(
                "lineage projection mark applied={} is behind retained anchor applied={}",
                mark.applied, query.anchor_applied
            ),
        ));
    }

    // 5. Execute Q3 (`lineage_as_of_seq`), enforce node bound, record declared parents, and compute
    //    true zero-parent leaf ancestry.
    let report = projection
        .projector()
        .lineage_as_of_seq(&query.cell_id, &query.root_id, query.as_of_seq)
        .map_err(map_lineage_error)?;

    if report.nodes.len() > MAX_HISTORICAL_TRACE_NODES {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!(
                "historical lineage subgraph has {} nodes, exceeding response cap {MAX_HISTORICAL_TRACE_NODES}",
                report.nodes.len()
            ),
        ));
    }

    let mut node_parents = BTreeMap::new();
    let mut leaf_ancestry = BTreeSet::new();
    for node_id in report.nodes.keys() {
        let parents = projection
            .projector()
            .node_parents_at(&query.cell_id, node_id, query.as_of_seq)
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        if parents.is_empty() {
            leaf_ancestry.insert(node_id.clone());
        }
        node_parents.insert(node_id.clone(), parents);
    }

    Ok(HistoricalTraceResponse {
        cell_id: report.cell_id,
        root_id: report.root_id,
        as_of_seq: report.as_of_seq,
        anchor: VerifiedAnchor {
            cell_id: query.cell_id.clone(),
            applied: query.anchor_applied,
            head: query.anchor_head,
        },
        nodes: report.nodes,
        node_parents,
        edges: report.edges,
        leaf_ancestry,
        missing_parents: report.missing_parents,
        lineage_digest: report.subgraph_digest,
    })
}

fn validate_id(value: &str, max_len: usize, label: &str) -> Result<(), Refusal> {
    if value.is_empty()
        || value.len() > max_len
        || value.contains("..")
        || value.contains('/')
        || value.contains('\\')
        || !value.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "malformed {label}: must be 1..={max_len} printable ASCII bytes without path separators"
            ),
        ));
    }
    Ok(())
}

fn map_lineage_error(err: LineageStoreError) -> Refusal {
    match err {
        LineageStoreError::UnknownNode { .. } => {
            Refusal::new(RefusalCode::NoClaimInDomain201, err.to_string())
        }
        LineageStoreError::SeqNotApplied { .. } => {
            Refusal::new(RefusalCode::StaleAnchor502, err.to_string())
        }
        LineageStoreError::Sql { .. }
        | LineageStoreError::Schema { .. }
        | LineageStoreError::Record { .. }
        | LineageStoreError::Range { .. } => {
            Refusal::new(RefusalCode::InputMissingOrUnreadable506, err.to_string())
        }
    }
}

const fn kind_name(kind: LineageNodeKind) -> &'static str {
    match kind {
        LineageNodeKind::Observation => "Observation",
        LineageNodeKind::Assay => "Assay",
        LineageNodeKind::Model => "Model",
        LineageNodeKind::Claim => "Claim",
        LineageNodeKind::Forecast => "Forecast",
        LineageNodeKind::Decision => "Decision",
        LineageNodeKind::Recipe => "Recipe",
    }
}

const fn status_name(status: LineageStatus) -> &'static str {
    match status {
        LineageStatus::Active => "Active",
        LineageStatus::Superseded => "Superseded",
        LineageStatus::Recalled => "Recalled",
    }
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(&mut out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// Parses a 64-character hex string into a [`Digest32`].
pub fn parse_digest32_hex(hex: &str) -> Result<Digest32, Refusal> {
    let trimmed = hex.trim();
    if trimmed.len() != 64 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "anchor head digest must be 64 hex chars, got {}",
                trimmed.len()
            ),
        ));
    }
    let bytes = trimmed.as_bytes();
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = decode_nibble(bytes[2 * i])?;
        let lo = decode_nibble(bytes[2 * i + 1])?;
        *slot = (hi << 4) | lo;
    }
    Ok(Digest32(out))
}

fn decode_nibble(b: u8) -> Result<u8, Refusal> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "anchor head digest contains non-hexadecimal character",
        )),
    }
}
