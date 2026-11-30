//! The `fsqlite` + in-memory evidence-lineage projection (`BD-126`, `KILL-2`, plan §26.1 and §27.4).
//!
//! Stores append-only per-`(cell_id, node_id, seq)` lineage revisions and directed child→parent edges in
//! `fsqlite` tables alongside each cell's [`HighWaterMark`] in one atomic transaction (`Projector::apply`),
//! and maintains a deterministic in-memory adjacency index hydrated on [`LineageStore::open`].
//!
//! Answers the three named `INT-FGDB-001` lineage queries with certified BLAKE3 digests:
//! 1. **Q1 (`ancestors_within_availability_cut`)**: transitive ancestors of a root node as of `max_seq`,
//!    detecting any temporal-cone violation (`available_at_ns > decision_ns`) with a deterministic shortest path.
//! 2. **Q2 (`downstream_blast_radius`)**: transitive downstream cascade from a failed, recalled, or superseded
//!    source node (`PO-CORE-4` / `INV-013`) as of `max_seq`, with exact minimum hop distances.
//! 3. **Q3 (`lineage_as_of_seq`)**: certified historical subgraph (`FOR SYSTEM_TIME AS OF SEQ`) strictly at
//!    ledger sequence `as_of_seq`, with zero hindsight leakage from later commits (`seq > as_of_seq`).
//!
//! Reads and writes use `fsqlite::blocking::Connection` only (`INT-FSQL-001` criterion 10).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::path::Path;

use fmine_core::codec::{Decoder, Encoder};
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_ledger::batch::{DeltaBatch, DeltaKind};
use fsqlite::blocking::{Connection, Error as SqlError, params};

use crate::mark::HighWaterMark;
use crate::projection::Projector;

/// Schema identifier recorded in `projection_meta`. A store with another schema is refused.
pub const SCHEMA: &str = "fmine.projection.lineage.v1";

/// Ledger key prefix projected by [`LineageStore`]. Other keys in a batch are ignored.
pub const KEY_PREFIX: &str = "lineage/node/";

const FRAME_TAG: [u8; 4] = *b"LNGN";
const FRAME_VERSION: u16 = 1;
const MAX_NODE_ID_LEN: usize = 256;
const MAX_PARENTS_PER_NODE: usize = 4_096;

const META_DDL: &str =
    "CREATE TABLE IF NOT EXISTS projection_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)";

const DDL: &str = "
CREATE TABLE IF NOT EXISTS projection_mark(cell_id TEXT PRIMARY KEY, applied INTEGER NOT NULL, head BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS lineage_revision(
  cell_id TEXT NOT NULL,
  node_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  kind INTEGER NOT NULL,
  available_at_ns INTEGER NOT NULL,
  status INTEGER NOT NULL,
  payload BLOB NOT NULL,
  PRIMARY KEY(cell_id, node_id, seq)
);
CREATE TABLE IF NOT EXISTS lineage_edge(
  cell_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  child_id TEXT NOT NULL,
  parent_id TEXT NOT NULL,
  PRIMARY KEY(cell_id, seq, child_id, parent_id)
);
CREATE INDEX IF NOT EXISTS lineage_edge_parent ON lineage_edge(cell_id, parent_id, seq);
";

/// Builds the canonical ledger key for a lineage node.
#[must_use]
pub fn node_key(node_id: &str) -> String {
    format!("{KEY_PREFIX}{node_id}")
}

/// Classification of a node in the mining evidence-lineage graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum LineageNodeKind {
    Observation = 0,
    Assay = 1,
    Model = 2,
    Claim = 3,
    Forecast = 4,
    Decision = 5,
    Recipe = 6,
}

impl LineageNodeKind {
    const fn to_u8(self) -> u8 {
        self as u8
    }

    fn from_u8(v: u8) -> Result<Self, LineageStoreError> {
        match v {
            0 => Ok(Self::Observation),
            1 => Ok(Self::Assay),
            2 => Ok(Self::Model),
            3 => Ok(Self::Claim),
            4 => Ok(Self::Forecast),
            5 => Ok(Self::Decision),
            6 => Ok(Self::Recipe),
            other => Err(LineageStoreError::Record {
                key: String::new(),
                detail: format!("unknown LineageNodeKind tag {other}"),
            }),
        }
    }
}

/// Lifecycle state of a lineage node revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum LineageStatus {
    Active = 0,
    Superseded = 1,
    Recalled = 2,
}

impl LineageStatus {
    const fn to_u8(self) -> u8 {
        self as u8
    }

    fn from_u8(v: u8) -> Result<Self, LineageStoreError> {
        match v {
            0 => Ok(Self::Active),
            1 => Ok(Self::Superseded),
            2 => Ok(Self::Recalled),
            other => Err(LineageStoreError::Record {
                key: String::new(),
                detail: format!("unknown LineageStatus tag {other}"),
            }),
        }
    }
}

/// Canonical payload stored under `lineage/node/<node_id>` in an L0 ledger batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineageNodeSpec {
    pub node_id: String,
    pub kind: LineageNodeKind,
    pub available_at_ns: i64,
    pub status: LineageStatus,
    pub parents: Vec<String>,
}

/// Encodes a [`LineageNodeSpec`] as a canonical `FMNE` (`LNGN` v1, CRC32C) frame.
/// Parent IDs are canonically sorted and deduplicated prior to encoding.
#[must_use]
pub fn encode_node(spec: &LineageNodeSpec) -> Vec<u8> {
    let canonical_parents: BTreeSet<&str> = spec.parents.iter().map(String::as_str).collect();
    let mut enc = Encoder::new_frame(FRAME_TAG, FRAME_VERSION);
    enc.put_str(&spec.node_id);
    enc.put_u8(spec.kind.to_u8());
    enc.put_i64(spec.available_at_ns);
    enc.put_u8(spec.status.to_u8());
    enc.put_u32(u32::try_from(canonical_parents.len()).unwrap_or(u32::MAX));
    for parent in canonical_parents {
        enc.put_str(parent);
    }
    enc.finish()
}

/// Decodes a canonical `FMNE` (`LNGN` v1) lineage node payload.
///
/// # Errors
/// Returns [`LineageStoreError::Record`] on framing, CRC, version, or field validation errors.
pub fn decode_node(bytes: &[u8]) -> Result<LineageNodeSpec, LineageStoreError> {
    let mut dec =
        Decoder::open_frame(bytes, FRAME_TAG, FRAME_VERSION, FRAME_VERSION).map_err(|e| {
            LineageStoreError::Record {
                key: String::new(),
                detail: e.to_string(),
            }
        })?;
    let node_id = dec
        .get_str(MAX_NODE_ID_LEN)
        .map_err(|e| LineageStoreError::Record {
            key: String::new(),
            detail: e.to_string(),
        })?
        .to_string();
    let kind = LineageNodeKind::from_u8(dec.get_u8().map_err(|e| LineageStoreError::Record {
        key: node_id.clone(),
        detail: e.to_string(),
    })?)?;
    let available_at_ns = dec.get_i64().map_err(|e| LineageStoreError::Record {
        key: node_id.clone(),
        detail: e.to_string(),
    })?;
    let status = LineageStatus::from_u8(dec.get_u8().map_err(|e| LineageStoreError::Record {
        key: node_id.clone(),
        detail: e.to_string(),
    })?)?;
    let n_parents = dec.get_u32().map_err(|e| LineageStoreError::Record {
        key: node_id.clone(),
        detail: e.to_string(),
    })? as usize;
    if n_parents > MAX_PARENTS_PER_NODE {
        return Err(LineageStoreError::Record {
            key: node_id,
            detail: format!("parent count {n_parents} exceeds {MAX_PARENTS_PER_NODE}"),
        });
    }
    let mut parents_set = BTreeSet::new();
    for _ in 0..n_parents {
        let p = dec
            .get_str(MAX_NODE_ID_LEN)
            .map_err(|e| LineageStoreError::Record {
                key: node_id.clone(),
                detail: e.to_string(),
            })?
            .to_string();
        if p.is_empty() {
            return Err(LineageStoreError::Record {
                key: node_id,
                detail: "empty parent_id in lineage node".to_string(),
            });
        }
        if p == node_id {
            return Err(LineageStoreError::Record {
                key: node_id,
                detail: "self-referential parent edge is forbidden".to_string(),
            });
        }
        parents_set.insert(p);
    }
    dec.finish().map_err(|e| LineageStoreError::Record {
        key: node_id.clone(),
        detail: e.to_string(),
    })?;
    if node_id.is_empty() {
        return Err(LineageStoreError::Record {
            key: String::new(),
            detail: "empty node_id in lineage node".to_string(),
        });
    }
    Ok(LineageNodeSpec {
        node_id,
        kind,
        available_at_ns,
        status,
        parents: parents_set.into_iter().collect(),
    })
}

/// Typed errors raised by [`LineageStore`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineageStoreError {
    Sql {
        what: &'static str,
        error: String,
    },
    Schema {
        found: String,
    },
    Record {
        key: String,
        detail: String,
    },
    UnknownNode {
        cell_id: String,
        node_id: String,
        seq: u64,
    },
    /// Requested `as_of_seq` / `max_seq` has not yet been applied to this projection (`FMINE-REF-502`).
    SeqNotApplied {
        cell_id: String,
        requested_seq: u64,
        applied: u64,
    },
    Range {
        what: &'static str,
        value: u64,
    },
}

impl LineageStoreError {
    /// Maps this error to a registered FrankenMining refusal.
    #[must_use]
    pub fn to_refusal(&self) -> Refusal {
        match self {
            Self::UnknownNode { .. } | Self::SeqNotApplied { .. } => {
                Refusal::new(RefusalCode::StaleAnchor502, self.to_string())
            }
            Self::Sql { .. } | Self::Schema { .. } | Self::Record { .. } | Self::Range { .. } => {
                Refusal::new(RefusalCode::InputMissingOrUnreadable506, self.to_string())
            }
        }
    }
}

impl fmt::Display for LineageStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sql { what, error } => write!(f, "lineage projection: {what}: {error}"),
            Self::Schema { found } => write!(
                f,
                "lineage projection: schema '{found}' does not match '{SCHEMA}'"
            ),
            Self::Record { key, detail } => {
                write!(f, "lineage projection: invalid record '{key}': {detail}")
            }
            Self::UnknownNode {
                cell_id,
                node_id,
                seq,
            } => write!(
                f,
                "lineage projection: node '{node_id}' does not exist in cell '{cell_id}' at seq <= {seq}"
            ),
            Self::SeqNotApplied {
                cell_id,
                requested_seq,
                applied,
            } => write!(
                f,
                "lineage projection: cell '{cell_id}' has applied {applied} batches; seq {requested_seq} is not yet projected"
            ),
            Self::Range { what, value } => {
                write!(f, "lineage projection: {what} {value} exceeds SQLite i64")
            }
        }
    }
}

impl std::error::Error for LineageStoreError {}

fn sql(what: &'static str) -> impl FnOnce(SqlError) -> LineageStoreError {
    move |e| LineageStoreError::Sql {
        what,
        error: e.to_string(),
    }
}

fn int(what: &'static str, value: u64) -> Result<i64, LineageStoreError> {
    i64::try_from(value).map_err(|_| LineageStoreError::Range { what, value })
}

fn nat(what: &'static str, value: i64) -> Result<u64, LineageStoreError> {
    u64::try_from(value).map_err(|_| LineageStoreError::Sql {
        what,
        error: format!("negative integer {value}"),
    })
}

fn optional<T>(r: Result<T, SqlError>) -> Result<Option<T>, SqlError> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(SqlError::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e),
    }
}

/// One temporal-cone violation detected by Query 1 (`ancestors_within_availability_cut`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailabilityViolation {
    pub node_id: String,
    pub kind: LineageNodeKind,
    pub available_at_ns: i64,
    pub path: Vec<String>,
}

/// Result of Query 1 (`ancestors_within_availability_cut`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailabilityCutReport {
    pub cell_id: String,
    pub root_id: String,
    pub decision_ns: i64,
    pub max_seq: u64,
    pub ancestors: BTreeSet<String>,
    pub max_available_at_ns: i64,
    pub violations: Vec<AvailabilityViolation>,
    pub missing_parents: BTreeSet<String>,
    pub digest: Digest32,
}

/// Result of Query 2 (`downstream_blast_radius`, `PO-CORE-4` / `INV-013` cascade).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlastRadiusReport {
    pub cell_id: String,
    pub source_id: String,
    pub max_seq: u64,
    /// Every transitively downstream node mapped to its minimum hop distance (`>= 1`).
    pub affected: BTreeMap<String, u32>,
    pub affected_claims: BTreeSet<String>,
    pub affected_forecasts: BTreeSet<String>,
    pub affected_decisions: BTreeSet<String>,
    pub digest: Digest32,
}

/// Snapshot of one node at a historical ledger sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoricalNodeView {
    pub seq: u64,
    pub kind: LineageNodeKind,
    pub available_at_ns: i64,
    pub status: LineageStatus,
}

/// Result of Query 3 (`lineage_as_of_seq`, `FOR SYSTEM_TIME AS OF SEQ`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoricalLineageReport {
    pub cell_id: String,
    pub root_id: String,
    pub as_of_seq: u64,
    pub nodes: BTreeMap<String, HistoricalNodeView>,
    /// Directed `(child_id, parent_id)` edges present strictly at `as_of_seq`.
    pub edges: BTreeSet<(String, String)>,
    /// Parent IDs referenced by reachable nodes at `as_of_seq` that did not exist at `as_of_seq`.
    pub missing_parents: BTreeSet<String>,
    pub subgraph_digest: Digest32,
}

#[derive(Clone, Debug)]
struct StoredRevision {
    seq: u64,
    kind: LineageNodeKind,
    available_at_ns: i64,
    status: LineageStatus,
    parents: Vec<String>,
}

#[derive(Default, Debug)]
struct CellLineageIndex {
    revisions: BTreeMap<String, Vec<StoredRevision>>,
    /// Candidate reverse edges (`parent_id -> BTreeSet<child_id>`) verified against `as_of(seq)` on read.
    reverse_candidates: BTreeMap<String, BTreeSet<String>>,
}

impl CellLineageIndex {
    fn insert_revision(&mut self, node_id: String, rev: StoredRevision) {
        for parent in &rev.parents {
            self.reverse_candidates
                .entry(parent.clone())
                .or_default()
                .insert(node_id.clone());
        }
        let history = self.revisions.entry(node_id).or_default();
        match history.binary_search_by_key(&rev.seq, |r| r.seq) {
            Ok(idx) => history[idx] = rev,
            Err(idx) => history.insert(idx, rev),
        }
    }

    fn effective_at(&self, node_id: &str, max_seq: u64) -> Option<&StoredRevision> {
        let history = self.revisions.get(node_id)?;
        let idx = history.partition_point(|r| r.seq <= max_seq);
        if idx == 0 {
            None
        } else {
            Some(&history[idx - 1])
        }
    }
}

/// `fsqlite`-backed + in-memory indexed evidence-lineage projector (`KILL-2` baseline).
pub struct LineageStore {
    conn: Connection,
    cells: BTreeMap<String, CellLineageIndex>,
    marks: BTreeMap<String, HighWaterMark>,
}

impl fmt::Debug for LineageStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LineageStore")
            .field("path", &self.conn.path())
            .field("cells", &self.cells.len())
            .finish_non_exhaustive()
    }
}

impl LineageStore {
    /// Opens (or creates) a durable lineage projection store at `path` and hydrates its in-memory index.
    ///
    /// # Errors
    /// Returns [`LineageStoreError::Schema`] on schema mismatch or [`LineageStoreError::Sql`] on I/O/SQL failure.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, LineageStoreError> {
        Self::init(Connection::open(path).map_err(sql("open lineage store"))?)
    }

    /// Opens an in-memory lineage projection store.
    ///
    /// # Errors
    /// Returns [`LineageStoreError::Sql`] if `fsqlite` initialization fails.
    pub fn open_in_memory() -> Result<Self, LineageStoreError> {
        Self::init(Connection::open_in_memory().map_err(sql("open in-memory lineage store"))?)
    }

    fn init(conn: Connection) -> Result<Self, LineageStoreError> {
        conn.execute_batch("PRAGMA synchronous = NORMAL")
            .map_err(sql("set synchronous"))?;
        conn.execute_batch(META_DDL)
            .map_err(sql("create projection_meta"))?;
        let found = optional(conn.query_row(
            "SELECT value FROM projection_meta WHERE key = 'schema'",
            params![],
            |r| r.get::<_, String>(0),
        ))
        .map_err(sql("read schema"))?;
        match found {
            Some(found) if found != SCHEMA => return Err(LineageStoreError::Schema { found }),
            Some(_) => {}
            None => {
                conn.execute_batch("BEGIN").map_err(sql("begin init"))?;
                let created = conn
                    .execute_batch(DDL)
                    .map_err(sql("create lineage tables"))
                    .and_then(|()| {
                        conn.execute(
                            "INSERT INTO projection_meta(key, value) VALUES ('schema', ?1)",
                            params![SCHEMA],
                        )
                        .map_err(sql("record schema"))
                        .map(|_| ())
                    });
                match created {
                    Ok(()) => conn.execute_batch("COMMIT").map_err(sql("commit init"))?,
                    Err(e) => {
                        let _ = conn.execute_batch("ROLLBACK");
                        return Err(e);
                    }
                }
            }
        }

        let mut store = Self {
            conn,
            cells: BTreeMap::new(),
            marks: BTreeMap::new(),
        };
        store.hydrate_from_sql()?;
        Ok(store)
    }

    fn check_seq_applied(
        &self,
        cell_id: &str,
        requested_seq: u64,
    ) -> Result<(), LineageStoreError> {
        let applied = self.marks.get(cell_id).map_or(0, |m| m.applied);
        if requested_seq >= applied {
            return Err(LineageStoreError::SeqNotApplied {
                cell_id: cell_id.to_string(),
                requested_seq,
                applied,
            });
        }
        Ok(())
    }

    fn hydrate_from_sql(&mut self) -> Result<(), LineageStoreError> {
        self.marks = self.stored_marks()?;

        let mut edge_stmt = self
            .conn
            .prepare_cached(
                "SELECT cell_id, seq, child_id, parent_id FROM lineage_edge \
                 ORDER BY cell_id, seq, child_id, parent_id",
            )
            .map_err(sql("prepare edge hydration"))?;
        let edge_rows = edge_stmt
            .query_map(params![], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(sql("query edges for hydration"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql("read edges for hydration"))?;

        let mut parents_by_rev: BTreeMap<(String, String, u64), Vec<String>> = BTreeMap::new();
        for (cell_id, seq_raw, child_id, parent_id) in edge_rows {
            let seq = nat("lineage_edge.seq", seq_raw)?;
            if child_id.is_empty() || parent_id.is_empty() || child_id == parent_id {
                return Err(LineageStoreError::Record {
                    key: child_id,
                    detail: format!("corrupt stored lineage_edge to '{parent_id}' at seq {seq}"),
                });
            }
            parents_by_rev
                .entry((cell_id, child_id, seq))
                .or_default()
                .push(parent_id);
        }

        let mut rev_stmt = self
            .conn
            .prepare_cached(
                "SELECT cell_id, node_id, seq, kind, available_at_ns, status, payload \
                 FROM lineage_revision ORDER BY cell_id, node_id, seq",
            )
            .map_err(sql("prepare revision hydration"))?;
        let rev_rows = rev_stmt
            .query_map(params![], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, Vec<u8>>(6)?,
                ))
            })
            .map_err(sql("query revisions for hydration"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql("read revisions for hydration"))?;

        for (cell_id, node_id, seq_raw, kind_raw, available_at_ns, status_raw, payload) in rev_rows
        {
            let seq = nat("lineage_revision.seq", seq_raw)?;
            let kind_u8 = u8::try_from(kind_raw).map_err(|_| LineageStoreError::Record {
                key: node_id.clone(),
                detail: format!("invalid stored kind {kind_raw}"),
            })?;
            let status_u8 = u8::try_from(status_raw).map_err(|_| LineageStoreError::Record {
                key: node_id.clone(),
                detail: format!("invalid stored status {status_raw}"),
            })?;
            let kind = LineageNodeKind::from_u8(kind_u8)?;
            let status = LineageStatus::from_u8(status_u8)?;
            let parents = parents_by_rev
                .remove(&(cell_id.clone(), node_id.clone(), seq))
                .unwrap_or_default();

            // Verify stored FMNE payload CRC and fields match the indexed SQL columns fail-closed.
            let decoded = decode_node(&payload).map_err(|e| LineageStoreError::Record {
                key: node_id.clone(),
                detail: format!("corrupt stored payload at seq {seq}: {e}"),
            })?;
            if decoded.node_id != node_id
                || decoded.kind != kind
                || decoded.available_at_ns != available_at_ns
                || decoded.status != status
                || decoded.parents != parents
            {
                return Err(LineageStoreError::Record {
                    key: node_id,
                    detail: format!(
                        "stored SQL columns/edges disagree with FMNE payload at seq {seq}"
                    ),
                });
            }

            self.cells.entry(cell_id).or_default().insert_revision(
                node_id,
                StoredRevision {
                    seq,
                    kind,
                    available_at_ns,
                    status,
                    parents,
                },
            );
        }

        if let Some(((cell_id, child_id, seq), _)) = parents_by_rev.into_iter().next() {
            return Err(LineageStoreError::Record {
                key: child_id,
                detail: format!(
                    "orphan lineage_edge without matching lineage_revision in cell '{cell_id}' at seq {seq}"
                ),
            });
        }
        Ok(())
    }

    /// Number of distinct lineage nodes indexed for `cell_id`.
    #[must_use]
    pub fn node_count(&self, cell_id: &str) -> usize {
        self.cells.get(cell_id).map_or(0, |idx| idx.revisions.len())
    }

    /// **Query 1 (`INT-FGDB-001`):** Transitive ancestors of `root_id` in `cell_id` as of `max_seq`,
    /// checking every ancestor against the availability cut `decision_ns`.
    ///
    /// # Errors
    /// Returns [`LineageStoreError::UnknownNode`] if `root_id` does not exist in `cell_id` at `seq <= max_seq`.
    pub fn ancestors_within_availability_cut(
        &self,
        cell_id: &str,
        root_id: &str,
        decision_ns: i64,
        max_seq: u64,
    ) -> Result<AvailabilityCutReport, LineageStoreError> {
        self.check_seq_applied(cell_id, max_seq)?;
        let cell = self
            .cells
            .get(cell_id)
            .ok_or_else(|| LineageStoreError::UnknownNode {
                cell_id: cell_id.to_string(),
                node_id: root_id.to_string(),
                seq: max_seq,
            })?;
        let root_rev =
            cell.effective_at(root_id, max_seq)
                .ok_or_else(|| LineageStoreError::UnknownNode {
                    cell_id: cell_id.to_string(),
                    node_id: root_id.to_string(),
                    seq: max_seq,
                })?;

        let mut ancestors = BTreeSet::new();
        let mut missing_parents = BTreeSet::new();
        let mut parent_backlink: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut queue = VecDeque::new();
        let mut max_available_at_ns = root_rev.available_at_ns;

        ancestors.insert(root_id.to_string());
        parent_backlink.insert(root_id.to_string(), None);
        queue.push_back(root_id.to_string());

        let mut violation_nodes: Vec<(String, LineageNodeKind, i64)> = Vec::new();
        if root_rev.available_at_ns > decision_ns {
            violation_nodes.push((root_id.to_string(), root_rev.kind, root_rev.available_at_ns));
        }

        while let Some(cur) = queue.pop_front() {
            let Some(rev) = cell.effective_at(&cur, max_seq) else {
                continue;
            };
            for parent in &rev.parents {
                if let Some(p_rev) = cell.effective_at(parent, max_seq) {
                    if ancestors.insert(parent.clone()) {
                        parent_backlink.insert(parent.clone(), Some(cur.clone()));
                        if p_rev.available_at_ns > max_available_at_ns {
                            max_available_at_ns = p_rev.available_at_ns;
                        }
                        if p_rev.available_at_ns > decision_ns {
                            violation_nodes.push((
                                parent.clone(),
                                p_rev.kind,
                                p_rev.available_at_ns,
                            ));
                        }
                        queue.push_back(parent.clone());
                    }
                } else {
                    missing_parents.insert(parent.clone());
                }
            }
        }

        violation_nodes.sort_by(|a, b| a.0.cmp(&b.0));
        let mut violations = Vec::with_capacity(violation_nodes.len());
        for (node_id, kind, available_at_ns) in violation_nodes {
            let mut path = Vec::new();
            let mut cursor = Some(node_id.clone());
            while let Some(id) = cursor {
                path.push(id.clone());
                cursor = parent_backlink.get(&id).cloned().flatten();
            }
            path.reverse();
            violations.push(AvailabilityViolation {
                node_id,
                kind,
                available_at_ns,
                path,
            });
        }

        let digest = digest_q1(
            cell_id,
            root_id,
            decision_ns,
            max_seq,
            &ancestors,
            &violations,
            &missing_parents,
        );
        Ok(AvailabilityCutReport {
            cell_id: cell_id.to_string(),
            root_id: root_id.to_string(),
            decision_ns,
            max_seq,
            ancestors,
            max_available_at_ns,
            violations,
            missing_parents,
            digest,
        })
    }

    /// **Query 2 (`INT-FGDB-001`):** Downstream blast radius (`PO-CORE-4` / `INV-013` cascade) of a failed,
    /// recalled, or superseded source node in `cell_id` as of `max_seq`.
    ///
    /// # Errors
    /// Returns [`LineageStoreError::UnknownNode`] if `source_id` does not exist in `cell_id` at `seq <= max_seq`.
    pub fn downstream_blast_radius(
        &self,
        cell_id: &str,
        source_id: &str,
        max_seq: u64,
    ) -> Result<BlastRadiusReport, LineageStoreError> {
        self.check_seq_applied(cell_id, max_seq)?;
        let cell = self
            .cells
            .get(cell_id)
            .ok_or_else(|| LineageStoreError::UnknownNode {
                cell_id: cell_id.to_string(),
                node_id: source_id.to_string(),
                seq: max_seq,
            })?;
        if cell.effective_at(source_id, max_seq).is_none() {
            return Err(LineageStoreError::UnknownNode {
                cell_id: cell_id.to_string(),
                node_id: source_id.to_string(),
                seq: max_seq,
            });
        }

        let mut affected: BTreeMap<String, u32> = BTreeMap::new();
        let mut affected_claims = BTreeSet::new();
        let mut affected_forecasts = BTreeSet::new();
        let mut affected_decisions = BTreeSet::new();
        let mut queue: VecDeque<(String, u32)> = VecDeque::new();
        queue.push_back((source_id.to_string(), 0));

        while let Some((cur, dist)) = queue.pop_front() {
            let Some(children) = cell.reverse_candidates.get(&cur) else {
                continue;
            };
            for child in children {
                if child == source_id || affected.contains_key(child) {
                    continue;
                }
                let Some(child_rev) = cell.effective_at(child, max_seq) else {
                    continue;
                };
                // Verify `cur` is genuinely a parent of `child` in `child`'s effective revision at `max_seq`.
                if child_rev.parents.binary_search(&cur).is_err() {
                    continue;
                }
                let hop = dist.saturating_add(1);
                affected.insert(child.clone(), hop);
                match child_rev.kind {
                    LineageNodeKind::Claim => {
                        affected_claims.insert(child.clone());
                    }
                    LineageNodeKind::Forecast => {
                        affected_forecasts.insert(child.clone());
                    }
                    LineageNodeKind::Decision => {
                        affected_decisions.insert(child.clone());
                    }
                    _ => {}
                }
                queue.push_back((child.clone(), hop));
            }
        }

        let digest = digest_q2(cell_id, source_id, max_seq, &affected);
        Ok(BlastRadiusReport {
            cell_id: cell_id.to_string(),
            source_id: source_id.to_string(),
            max_seq,
            affected,
            affected_claims,
            affected_forecasts,
            affected_decisions,
            digest,
        })
    }

    /// **Query 3 (`INT-FGDB-001`):** Certified historical lineage subgraph rooted at `root_id` strictly as
    /// known at ledger sequence `as_of_seq` (`FOR SYSTEM_TIME AS OF SEQ`).
    ///
    /// # Errors
    /// Returns [`LineageStoreError::UnknownNode`] if `root_id` did not exist in `cell_id` at `seq <= as_of_seq`.
    pub fn lineage_as_of_seq(
        &self,
        cell_id: &str,
        root_id: &str,
        as_of_seq: u64,
    ) -> Result<HistoricalLineageReport, LineageStoreError> {
        self.check_seq_applied(cell_id, as_of_seq)?;
        let cell = self
            .cells
            .get(cell_id)
            .ok_or_else(|| LineageStoreError::UnknownNode {
                cell_id: cell_id.to_string(),
                node_id: root_id.to_string(),
                seq: as_of_seq,
            })?;
        let root_rev = cell.effective_at(root_id, as_of_seq).ok_or_else(|| {
            LineageStoreError::UnknownNode {
                cell_id: cell_id.to_string(),
                node_id: root_id.to_string(),
                seq: as_of_seq,
            }
        })?;

        let mut nodes: BTreeMap<String, HistoricalNodeView> = BTreeMap::new();
        let mut edges: BTreeSet<(String, String)> = BTreeSet::new();
        let mut missing_parents: BTreeSet<String> = BTreeSet::new();
        let mut queue = VecDeque::new();

        nodes.insert(
            root_id.to_string(),
            HistoricalNodeView {
                seq: root_rev.seq,
                kind: root_rev.kind,
                available_at_ns: root_rev.available_at_ns,
                status: root_rev.status,
            },
        );
        queue.push_back(root_id.to_string());

        while let Some(cur) = queue.pop_front() {
            let Some(rev) = cell.effective_at(&cur, as_of_seq) else {
                continue;
            };
            for parent in &rev.parents {
                if let Some(p_rev) = cell.effective_at(parent, as_of_seq) {
                    edges.insert((cur.clone(), parent.clone()));
                    if !nodes.contains_key(parent) {
                        nodes.insert(
                            parent.clone(),
                            HistoricalNodeView {
                                seq: p_rev.seq,
                                kind: p_rev.kind,
                                available_at_ns: p_rev.available_at_ns,
                                status: p_rev.status,
                            },
                        );
                        queue.push_back(parent.clone());
                    }
                } else {
                    missing_parents.insert(parent.clone());
                }
            }
        }

        let subgraph_digest = digest_q3(
            cell_id,
            root_id,
            as_of_seq,
            &nodes,
            &edges,
            &missing_parents,
        );
        Ok(HistoricalLineageReport {
            cell_id: cell_id.to_string(),
            root_id: root_id.to_string(),
            as_of_seq,
            nodes,
            edges,
            missing_parents,
            subgraph_digest,
        })
    }

    /// Returns the canonically sorted parent IDs of `node_id` in `cell_id` as of `as_of_seq`,
    /// or `None` if no revision of `node_id` existed at `seq <= as_of_seq`.
    #[must_use]
    pub fn node_parents_at(
        &self,
        cell_id: &str,
        node_id: &str,
        as_of_seq: u64,
    ) -> Option<&[String]> {
        self.cells
            .get(cell_id)?
            .effective_at(node_id, as_of_seq)
            .map(|rev| rev.parents.as_slice())
    }

    /// Returns the canonically sorted (`node_id` order) latest projected [`LineageNodeSpec`]
    /// revisions in `cell_id` paired with their commit sequence (`BD-348` read-only snapshot).
    #[must_use]
    pub fn cell_latest_nodes(&self, cell_id: &str) -> Vec<(LineageNodeSpec, u64)> {
        let Some(idx) = self.cells.get(cell_id) else {
            return Vec::new();
        };
        idx.revisions
            .iter()
            .filter_map(|(node_id, history)| {
                history.last().map(|rev| {
                    (
                        LineageNodeSpec {
                            node_id: node_id.clone(),
                            kind: rev.kind,
                            available_at_ns: rev.available_at_ns,
                            status: rev.status,
                            parents: rev.parents.clone(),
                        },
                        rev.seq,
                    )
                })
            })
            .collect()
    }
}

impl Projector for LineageStore {
    type Error = LineageStoreError;

    fn apply(&mut self, batch: &DeltaBatch, mark: &HighWaterMark) -> Result<(), Self::Error> {
        let seq_i64 = int("batch.seq", batch.seq)?;
        let applied_i64 = int("mark.applied", mark.applied)?;

        // Stage and validate every lineage op BEFORE touching SQLite or the in-memory index.
        let mut staged: Vec<(LineageNodeSpec, Vec<u8>)> = Vec::new();
        let mut seen_ids: BTreeSet<String> = BTreeSet::new();
        for op in &batch.deltas {
            let Some(suffix) = op.key.strip_prefix(KEY_PREFIX) else {
                continue;
            };
            if !matches!(op.kind, DeltaKind::Put | DeltaKind::Supersede) {
                continue;
            }
            let spec = decode_node(&op.payload).map_err(|e| LineageStoreError::Record {
                key: op.key.clone(),
                detail: e.to_string(),
            })?;
            if spec.node_id != suffix {
                return Err(LineageStoreError::Record {
                    key: op.key.clone(),
                    detail: format!(
                        "key suffix '{suffix}' disagrees with payload node_id '{}'",
                        spec.node_id
                    ),
                });
            }
            if !seen_ids.insert(spec.node_id.clone()) {
                return Err(LineageStoreError::Record {
                    key: op.key.clone(),
                    detail: format!(
                        "duplicate lineage node '{}' in batch seq {}",
                        spec.node_id, batch.seq
                    ),
                });
            }
            staged.push((spec, op.payload.clone()));
        }

        self.conn
            .execute_batch("BEGIN")
            .map_err(sql("begin lineage batch"))?;

        let write_result = (|| -> Result<(), LineageStoreError> {
            for (spec, payload) in &staged {
                self.conn
                    .execute(
                        "DELETE FROM lineage_edge WHERE cell_id = ?1 AND seq = ?2 AND child_id = ?3",
                        params![batch.cell_id.as_str(), seq_i64, spec.node_id.as_str()],
                    )
                    .map_err(sql("clear prior lineage edges"))?;
                self.conn
                    .execute(
                        "INSERT OR REPLACE INTO lineage_revision \
                         (cell_id, node_id, seq, kind, available_at_ns, status, payload) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![
                            batch.cell_id.as_str(),
                            spec.node_id.as_str(),
                            seq_i64,
                            i64::from(spec.kind.to_u8()),
                            spec.available_at_ns,
                            i64::from(spec.status.to_u8()),
                            payload.as_slice(),
                        ],
                    )
                    .map_err(sql("insert lineage_revision"))?;
                for parent in &spec.parents {
                    self.conn
                        .execute(
                            "INSERT OR REPLACE INTO lineage_edge \
                             (cell_id, seq, child_id, parent_id) VALUES (?1, ?2, ?3, ?4)",
                            params![
                                batch.cell_id.as_str(),
                                seq_i64,
                                spec.node_id.as_str(),
                                parent.as_str(),
                            ],
                        )
                        .map_err(sql("insert lineage_edge"))?;
                }
            }

            self.conn
                .execute(
                    "INSERT OR REPLACE INTO projection_mark(cell_id, applied, head) \
                     VALUES (?1, ?2, ?3)",
                    params![batch.cell_id.as_str(), applied_i64, mark.head.0.as_slice()],
                )
                .map_err(sql("record lineage high-water mark"))?;
            Ok(())
        })();

        match write_result {
            Ok(()) => {
                self.conn
                    .execute_batch("COMMIT")
                    .map_err(sql("commit lineage batch"))?;
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                return Err(e);
            }
        }

        // Only update the in-memory adjacency index and high-water marks after SQLite COMMIT succeeded.
        self.marks.insert(batch.cell_id.clone(), *mark);
        let cell = self.cells.entry(batch.cell_id.clone()).or_default();
        for (spec, _) in staged {
            cell.insert_revision(
                spec.node_id,
                StoredRevision {
                    seq: batch.seq,
                    kind: spec.kind,
                    available_at_ns: spec.available_at_ns,
                    status: spec.status,
                    parents: spec.parents,
                },
            );
        }

        Ok(())
    }

    fn stored_marks(&self) -> Result<BTreeMap<String, HighWaterMark>, Self::Error> {
        let mut st = self
            .conn
            .prepare_cached("SELECT cell_id, applied, head FROM projection_mark")
            .map_err(sql("prepare lineage mark listing"))?;
        let rows = st
            .query_map(params![], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })
            .map_err(sql("list lineage marks"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql("read lineage marks"))?;
        let mut marks = BTreeMap::new();
        for (cell, applied, head) in rows {
            let head: [u8; 32] = head
                .try_into()
                .map_err(|h: Vec<u8>| LineageStoreError::Sql {
                    what: "read lineage mark",
                    error: format!("cell '{cell}' has a {}-byte head, not 32", h.len()),
                })?;
            marks.insert(
                cell,
                HighWaterMark {
                    applied: nat("applied", applied)?,
                    head: Digest32(head),
                },
            );
        }
        Ok(marks)
    }
}

fn put_len_str(buf: &mut Vec<u8>, s: &str) {
    let len = u32::try_from(s.len()).unwrap_or(u32::MAX);
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(s.as_bytes());
}

fn digest_q1(
    cell_id: &str,
    root_id: &str,
    decision_ns: i64,
    max_seq: u64,
    ancestors: &BTreeSet<String>,
    violations: &[AvailabilityViolation],
    missing_parents: &BTreeSet<String>,
) -> Digest32 {
    let mut buf = Vec::with_capacity(256);
    buf.extend_from_slice(b"fmine:lineage:q1:v1\0");
    put_len_str(&mut buf, cell_id);
    put_len_str(&mut buf, root_id);
    buf.extend_from_slice(&decision_ns.to_le_bytes());
    buf.extend_from_slice(&max_seq.to_le_bytes());
    buf.extend_from_slice(&(u32::try_from(ancestors.len()).unwrap_or(u32::MAX)).to_le_bytes());
    for a in ancestors {
        put_len_str(&mut buf, a);
    }
    buf.extend_from_slice(&(u32::try_from(violations.len()).unwrap_or(u32::MAX)).to_le_bytes());
    for v in violations {
        put_len_str(&mut buf, &v.node_id);
        buf.push(v.kind.to_u8());
        buf.extend_from_slice(&v.available_at_ns.to_le_bytes());
        buf.extend_from_slice(&(u32::try_from(v.path.len()).unwrap_or(u32::MAX)).to_le_bytes());
        for hop in &v.path {
            put_len_str(&mut buf, hop);
        }
    }
    buf.extend_from_slice(
        &(u32::try_from(missing_parents.len()).unwrap_or(u32::MAX)).to_le_bytes(),
    );
    for m in missing_parents {
        put_len_str(&mut buf, m);
    }
    blake3_hash(&buf)
}

fn digest_q2(
    cell_id: &str,
    source_id: &str,
    max_seq: u64,
    affected: &BTreeMap<String, u32>,
) -> Digest32 {
    let mut buf = Vec::with_capacity(256);
    buf.extend_from_slice(b"fmine:lineage:q2:v1\0");
    put_len_str(&mut buf, cell_id);
    put_len_str(&mut buf, source_id);
    buf.extend_from_slice(&max_seq.to_le_bytes());
    buf.extend_from_slice(&(u32::try_from(affected.len()).unwrap_or(u32::MAX)).to_le_bytes());
    for (node, dist) in affected {
        put_len_str(&mut buf, node);
        buf.extend_from_slice(&dist.to_le_bytes());
    }
    blake3_hash(&buf)
}

fn digest_q3(
    cell_id: &str,
    root_id: &str,
    as_of_seq: u64,
    nodes: &BTreeMap<String, HistoricalNodeView>,
    edges: &BTreeSet<(String, String)>,
    missing_parents: &BTreeSet<String>,
) -> Digest32 {
    let mut buf = Vec::with_capacity(256);
    buf.extend_from_slice(b"fmine:lineage:q3:v1\0");
    put_len_str(&mut buf, cell_id);
    put_len_str(&mut buf, root_id);
    buf.extend_from_slice(&as_of_seq.to_le_bytes());
    buf.extend_from_slice(&(u32::try_from(nodes.len()).unwrap_or(u32::MAX)).to_le_bytes());
    for (id, view) in nodes {
        put_len_str(&mut buf, id);
        buf.extend_from_slice(&view.seq.to_le_bytes());
        buf.push(view.kind.to_u8());
        buf.extend_from_slice(&view.available_at_ns.to_le_bytes());
        buf.push(view.status.to_u8());
    }
    buf.extend_from_slice(&(u32::try_from(edges.len()).unwrap_or(u32::MAX)).to_le_bytes());
    for (child, parent) in edges {
        put_len_str(&mut buf, child);
        put_len_str(&mut buf, parent);
    }
    buf.extend_from_slice(
        &(u32::try_from(missing_parents.len()).unwrap_or(u32::MAX)).to_le_bytes(),
    );
    for m in missing_parents {
        put_len_str(&mut buf, m);
    }
    blake3_hash(&buf)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::projection::Projection;
    use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
    use fmine_core::hash::sha256;
    use fmine_ledger::batch::{DeltaOp, FMT_LEDGER_V1, GENESIS_PREV_HASH};
    use fmine_ledger::l0::L0Ledger;

    fn commit_specs(
        ledger: &mut L0Ledger,
        lease: &fmine_ledger::cell::CellLease,
        seq: u64,
        prev_hash: Digest32,
        specs: &[(&LineageNodeSpec, DeltaKind)],
    ) -> Digest32 {
        let mut deltas: Vec<DeltaOp> = specs
            .iter()
            .map(|(s, kind)| DeltaOp::new(node_key(&s.node_id), *kind, encode_node(s)))
            .collect();
        deltas.sort_by(|a, b| a.key.cmp(&b.key));
        let batch = DeltaBatch {
            format_version: FMT_LEDGER_V1,
            cell_id: lease.cell_id.clone(),
            epoch: lease.epoch,
            seq,
            prev_hash,
            anchor: LedgerAnchor {
                format_version: FMT_ANCHOR_V1,
                cell_id: lease.cell_id.clone(),
                ledger_epoch: lease.epoch,
                commit_sequence: seq,
                adapter_registry_epoch: 1,
                schema_epoch: 1,
                policy_epoch: 1,
                privacy_epoch: 1,
                residency_epoch: 1,
                state_root: sha256(format!("lineage:{seq}").as_bytes()),
            },
            deltas,
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        ledger.commit(lease, batch).expect("commit lineage batch")
    }

    #[test]
    fn test_lineage_three_queries_as_of_supersession_and_rollback() {
        let mut ledger = L0Ledger::new();
        let lease = ledger.create_cell("CELL-LINEAGE", "steward-1").unwrap();

        // Batch 0: obs-1 (t=100) -> assay-1 (t=200) -> claim-1 (t=300) -> dec-1 (t=400)
        let b0 = [
            LineageNodeSpec {
                node_id: "obs-1".to_string(),
                kind: LineageNodeKind::Observation,
                available_at_ns: 100,
                status: LineageStatus::Active,
                parents: Vec::new(),
            },
            LineageNodeSpec {
                node_id: "assay-1".to_string(),
                kind: LineageNodeKind::Assay,
                available_at_ns: 200,
                status: LineageStatus::Active,
                parents: vec!["obs-1".to_string()],
            },
            LineageNodeSpec {
                node_id: "claim-1".to_string(),
                kind: LineageNodeKind::Claim,
                available_at_ns: 300,
                status: LineageStatus::Active,
                parents: vec!["assay-1".to_string()],
            },
            LineageNodeSpec {
                node_id: "dec-1".to_string(),
                kind: LineageNodeKind::Decision,
                available_at_ns: 400,
                status: LineageStatus::Active,
                parents: vec!["claim-1".to_string()],
            },
        ];
        let h0 = commit_specs(
            &mut ledger,
            &lease,
            0,
            GENESIS_PREV_HASH,
            &[
                (&b0[0], DeltaKind::Put),
                (&b0[1], DeltaKind::Put),
                (&b0[2], DeltaKind::Put),
                (&b0[3], DeltaKind::Put),
            ],
        );

        // Batch 1: new late assay-2 (Put, t=900) + Supersede claim-1 to depend on assay-2 instead of assay-1.
        let b1_assay2 = LineageNodeSpec {
            node_id: "assay-2".to_string(),
            kind: LineageNodeKind::Assay,
            available_at_ns: 900,
            status: LineageStatus::Active,
            parents: Vec::new(),
        };
        let b1_claim1 = LineageNodeSpec {
            node_id: "claim-1".to_string(),
            kind: LineageNodeKind::Claim,
            available_at_ns: 950,
            status: LineageStatus::Active,
            parents: vec!["assay-2".to_string()],
        };
        let _h1 = commit_specs(
            &mut ledger,
            &lease,
            1,
            h0,
            &[
                (&b1_assay2, DeltaKind::Put),
                (&b1_claim1, DeltaKind::Supersede),
            ],
        );

        let store = LineageStore::open_in_memory().unwrap();
        let mut proj = Projection::open(store).unwrap();
        proj.catch_up_with(&ledger, "CELL-LINEAGE").unwrap();

        // Q1 at seq=0 (cut=500): clean cone, zero violations, assay-2 absent.
        let q1_seq0 = proj
            .projector()
            .ancestors_within_availability_cut("CELL-LINEAGE", "dec-1", 500, 0)
            .unwrap();
        assert!(q1_seq0.violations.is_empty());
        assert_eq!(q1_seq0.ancestors.len(), 4);
        assert!(!q1_seq0.ancestors.contains("assay-2"));

        // Q1 at seq=1 (cut=500): claim-1 & assay-2 violate cut=500 with deterministic paths!
        let q1_seq1 = proj
            .projector()
            .ancestors_within_availability_cut("CELL-LINEAGE", "dec-1", 500, 1)
            .unwrap();
        assert_eq!(q1_seq1.violations.len(), 2);
        assert_eq!(q1_seq1.violations[0].node_id, "assay-2");
        assert_eq!(
            q1_seq1.violations[0].path,
            vec!["dec-1", "claim-1", "assay-2"]
        );

        // Q2 at seq=0 vs seq=1: assay-1 affected claim-1 & dec-1 at seq=0, but 0 nodes at seq=1 after supersede!
        let q2_seq0 = proj
            .projector()
            .downstream_blast_radius("CELL-LINEAGE", "assay-1", 0)
            .unwrap();
        assert_eq!(q2_seq0.affected.get("claim-1"), Some(&1));
        assert_eq!(q2_seq0.affected.get("dec-1"), Some(&2));
        assert!(q2_seq0.affected_decisions.contains("dec-1"));

        let q2_seq1 = proj
            .projector()
            .downstream_blast_radius("CELL-LINEAGE", "assay-1", 1)
            .unwrap();
        assert!(q2_seq1.affected.is_empty());

        // Q3 historical replay AS OF seq=0 sees zero hindsight from seq=1.
        let q3_seq0 = proj
            .projector()
            .lineage_as_of_seq("CELL-LINEAGE", "dec-1", 0)
            .unwrap();
        assert_eq!(q3_seq0.nodes.len(), 4);
        assert!(
            q3_seq0
                .edges
                .contains(&("claim-1".to_string(), "assay-1".to_string()))
        );
        assert!(!q3_seq0.nodes.contains_key("assay-2"));

        // Certified rebuild parity: rebuilding into a fresh store gives identical Q1/Q2/Q3 digests.
        let rebuilt =
            Projection::rebuild(&ledger, LineageStore::open_in_memory().unwrap()).unwrap();
        assert_eq!(
            rebuilt
                .projector()
                .lineage_as_of_seq("CELL-LINEAGE", "dec-1", 0)
                .unwrap()
                .subgraph_digest,
            q3_seq0.subgraph_digest
        );
        assert_eq!(
            rebuilt
                .projector()
                .ancestors_within_availability_cut("CELL-LINEAGE", "dec-1", 500, 1)
                .unwrap()
                .digest,
            q1_seq1.digest
        );

        // Negative control: unknown node before creation seq fails closed with FMINE-REF-502.
        let err = proj
            .projector()
            .lineage_as_of_seq("CELL-LINEAGE", "assay-2", 0)
            .expect_err("assay-2 did not exist at seq 0");
        assert_eq!(err.to_refusal().code, RefusalCode::StaleAnchor502.as_str());
    }

    #[test]
    fn test_fresh_eyes_future_seq_duplicate_key_dangling_parent_and_cycle_guards() {
        let mut ledger = L0Ledger::new();
        let lease = ledger.create_cell("CELL-FE", "steward-fe").unwrap();

        // Batch 0: cycle a <-> b, plus c -> missing-parent
        let specs = [
            LineageNodeSpec {
                node_id: "a".to_string(),
                kind: LineageNodeKind::Claim,
                available_at_ns: 100,
                status: LineageStatus::Active,
                parents: vec!["b".to_string()],
            },
            LineageNodeSpec {
                node_id: "b".to_string(),
                kind: LineageNodeKind::Claim,
                available_at_ns: 200,
                status: LineageStatus::Active,
                parents: vec!["a".to_string()],
            },
            LineageNodeSpec {
                node_id: "c".to_string(),
                kind: LineageNodeKind::Decision,
                available_at_ns: 300,
                status: LineageStatus::Active,
                parents: vec!["missing-parent".to_string()],
            },
        ];
        let h0 = commit_specs(
            &mut ledger,
            &lease,
            0,
            GENESIS_PREV_HASH,
            &[
                (&specs[0], DeltaKind::Put),
                (&specs[1], DeltaKind::Put),
                (&specs[2], DeltaKind::Put),
            ],
        );

        let mut proj = Projection::open(LineageStore::open_in_memory().unwrap()).unwrap();
        proj.catch_up_with(&ledger, "CELL-FE").unwrap();

        // 1. Future seq (>= applied=1) MUST refuse with SeqNotApplied (FMINE-REF-502) across Q1/Q2/Q3.
        for err in [
            proj.projector()
                .ancestors_within_availability_cut("CELL-FE", "a", 500, 1)
                .unwrap_err(),
            proj.projector()
                .downstream_blast_radius("CELL-FE", "a", 1)
                .unwrap_err(),
            proj.projector()
                .lineage_as_of_seq("CELL-FE", "a", 1)
                .unwrap_err(),
            proj.projector()
                .lineage_as_of_seq("CELL-FE", "a", 99)
                .unwrap_err(),
        ] {
            assert!(
                matches!(err, LineageStoreError::SeqNotApplied { applied: 1, .. }),
                "expected SeqNotApplied, got {err:?}"
            );
            assert_eq!(err.to_refusal().code, RefusalCode::StaleAnchor502.as_str());
        }

        // 2. Cyclic lineage (a <-> b) MUST terminate cleanly in Q1, Q2, and Q3.
        let q1_cycle = proj
            .projector()
            .ancestors_within_availability_cut("CELL-FE", "a", 500, 0)
            .unwrap();
        assert_eq!(q1_cycle.ancestors.len(), 2);
        let q2_cycle = proj
            .projector()
            .downstream_blast_radius("CELL-FE", "a", 0)
            .unwrap();
        assert_eq!(q2_cycle.affected.get("b"), Some(&1));
        assert!(!q2_cycle.affected.contains_key("a"));
        let q3_cycle = proj
            .projector()
            .lineage_as_of_seq("CELL-FE", "a", 0)
            .unwrap();
        assert_eq!(q3_cycle.nodes.len(), 2);
        assert_eq!(q3_cycle.edges.len(), 2);

        // 3. Dangling parent reference MUST surface in both Q1 and Q3 missing_parents.
        let q1_miss = proj
            .projector()
            .ancestors_within_availability_cut("CELL-FE", "c", 500, 0)
            .unwrap();
        assert!(q1_miss.missing_parents.contains("missing-parent"));
        let q3_miss = proj
            .projector()
            .lineage_as_of_seq("CELL-FE", "c", 0)
            .unwrap();
        assert!(q3_miss.missing_parents.contains("missing-parent"));

        // 4. Duplicate node_id in one batch MUST fail apply without advancing marks.
        let mut store = proj.into_projector();
        let marks_before = store.stored_marks().unwrap();
        let dup_spec = LineageNodeSpec {
            node_id: "dup-1".to_string(),
            kind: LineageNodeKind::Observation,
            available_at_ns: 400,
            status: LineageStatus::Active,
            parents: Vec::new(),
        };
        let dup_batch = DeltaBatch {
            format_version: FMT_LEDGER_V1,
            cell_id: "CELL-FE".to_string(),
            epoch: lease.epoch,
            seq: 1,
            prev_hash: h0,
            anchor: LedgerAnchor {
                format_version: FMT_ANCHOR_V1,
                cell_id: "CELL-FE".to_string(),
                ledger_epoch: lease.epoch,
                commit_sequence: 1,
                adapter_registry_epoch: 1,
                schema_epoch: 1,
                policy_epoch: 1,
                privacy_epoch: 1,
                residency_epoch: 1,
                state_root: sha256(b"dup"),
            },
            deltas: vec![
                DeltaOp::new(node_key("dup-1"), DeltaKind::Put, encode_node(&dup_spec)),
                DeltaOp::new(node_key("dup-1"), DeltaKind::Put, encode_node(&dup_spec)),
            ],
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        let dup_err = store
            .apply(
                &dup_batch,
                &HighWaterMark {
                    applied: 2,
                    head: sha256(b"dup-head"),
                },
            )
            .unwrap_err();
        assert_eq!(
            dup_err.to_refusal().code,
            RefusalCode::InputMissingOrUnreadable506.as_str()
        );
        assert_eq!(store.stored_marks().unwrap(), marks_before);
    }

    #[test]
    fn test_fresh_eyes_hydrate_detects_orphan_edge_and_sql_payload_tampering() {
        let dir = std::env::temp_dir().join(format!(
            "fmine_lineage_tamper_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let db_orphan = dir.join("orphan.db");
        let db_tamper = dir.join("tamper.db");

        // Build two valid stores with one node each.
        for path in [&db_orphan, &db_tamper] {
            let mut ledger = L0Ledger::new();
            let lease = ledger.create_cell("CELL-T", "steward-t").unwrap();
            let node = LineageNodeSpec {
                node_id: "obs-t".to_string(),
                kind: LineageNodeKind::Observation,
                available_at_ns: 10,
                status: LineageStatus::Active,
                parents: Vec::new(),
            };
            commit_specs(
                &mut ledger,
                &lease,
                0,
                GENESIS_PREV_HASH,
                &[(&node, DeltaKind::Put)],
            );
            let mut proj = Projection::open(LineageStore::open(path).unwrap()).unwrap();
            proj.catch_up_with(&ledger, "CELL-T").unwrap();
        }

        // Tamper 1: inject an orphan lineage_edge row without a matching lineage_revision.
        {
            let conn = Connection::open(&db_orphan).unwrap();
            conn.execute(
                "INSERT INTO lineage_edge(cell_id, seq, child_id, parent_id) \
                 VALUES ('CELL-T', 0, 'ghost-child', 'obs-t')",
                params![],
            )
            .unwrap();
        }
        let orphan_err = LineageStore::open(&db_orphan).unwrap_err();
        assert_eq!(
            orphan_err.to_refusal().code,
            RefusalCode::InputMissingOrUnreadable506.as_str()
        );

        // Tamper 2: alter SQL status column without changing the signed FMNE payload.
        {
            let conn = Connection::open(&db_tamper).unwrap();
            conn.execute(
                "UPDATE lineage_revision SET status = 2 WHERE cell_id = 'CELL-T' AND node_id = 'obs-t'",
                params![],
            )
            .unwrap();
        }
        let tamper_err = LineageStore::open(&db_tamper).unwrap_err();
        assert_eq!(
            tamper_err.to_refusal().code,
            RefusalCode::InputMissingOrUnreadable506.as_str()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
