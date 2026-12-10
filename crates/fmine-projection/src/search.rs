//! Physically isolated, wall-scoped `fsqlite` FTS5 document search projection (`BD-262`,
//! `INT-FSEARCH-001` fallback, plan §27.4 & §31.1–§31.2).
//!
//! Each distinct [`Confidentiality`] scope (`Public`, `Internal`, `Venture(v)`, `Mnpi(w)`, or any
//! join thereof) owns its **own physically separate `fsqlite` FTS5 database** (`wall_<blake3>.db` on
//! disk or a separate in-memory connection). No FTS5 virtual table ever mixes tokens across
//! confidentiality walls, eliminating cross-wall BM25/IDF score leakage and existence side channels
//! (`PO-SEC-1`, `PO-SEC-2`, `INV-007`).
//!
//! - **Atomic marks & metadata.** A root `meta.db` holds `projection_meta`, `projection_mark`,
//!   `search_wall`, and `search_doc` (including the CRC32C-checked `FMNE` `SRCD` payload).
//! - **Per-wall row cap.** Each wall enforces [`TEXT_INDEX_MAX_ROWS`] (10⁵ rows by default, matching
//!   `INT-FSQL-001`'s measured safe `fsqlite =0.5.1` FTS5 bound). If one wall overflows or encounters
//!   an FTS5 engine write error, only that wall turns `Withheld` / `Failed` (`FMINE-REF-502`), while
//!   other walls—especially lower-clearance walls—observe zero side effects.
//! - **No banned dependencies (`L-5`).** Uses `fsqlite::blocking::Connection` only (`INT-FSQL-001`
//!   criterion 10); brings zero `ort`, `fastembed`, `tantivy`, or `rayon` crates into the closure.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::codec::{Decoder, Encoder};
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_ledger::batch::{DeltaBatch, DeltaKind};
use fsqlite::blocking::{Connection, Error as SqlError, params};

use crate::mark::HighWaterMark;
use crate::projection::Projector;

/// Schema version stored in `projection_meta`.
pub const SCHEMA: &str = "fmine.projection.wall_search.v1";

/// Ledger key prefix projected by [`WallSearchStore`].
pub const KEY_PREFIX: &str = "search/doc/";

/// Default per-wall FTS5 row ceiling matching `INT-FSQL-001`'s measured safe `fsqlite 0.5.1` bound.
pub const TEXT_INDEX_MAX_ROWS: u64 = 100_000;

const FRAME_TAG: [u8; 4] = *b"SRCD";
const FRAME_VERSION: u16 = 1;
const SCOPE_TAG: [u8; 4] = *b"SRSC";
const SCOPE_VERSION: u16 = 1;
const MAX_ID_LEN: usize = 256;
const MAX_TITLE_LEN: usize = 4_096;
const MAX_BODY_LEN: usize = 2 * 1024 * 1024;
const MAX_LABELS_PER_DOC: usize = 64;

const META_DDL: &str =
    "CREATE TABLE IF NOT EXISTS projection_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)";

const ROOT_DDL: &str = "
CREATE TABLE IF NOT EXISTS projection_mark(cell_id TEXT PRIMARY KEY, applied INTEGER NOT NULL, head BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS search_wall(
  scope_key TEXT PRIMARY KEY,
  db_name TEXT NOT NULL,
  next_tid INTEGER NOT NULL,
  active_rows INTEGER NOT NULL,
  index_state TEXT NOT NULL,
  scope_payload BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS search_doc(
  cell_id TEXT NOT NULL,
  doc_id TEXT NOT NULL,
  scope_key TEXT NOT NULL,
  tid INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  deleted INTEGER NOT NULL,
  title TEXT NOT NULL,
  payload BLOB NOT NULL,
  PRIMARY KEY(cell_id, doc_id)
);
CREATE INDEX IF NOT EXISTS search_doc_scope_tid ON search_doc(scope_key, tid);
";

const WALL_FTS_DDL: &str = "CREATE VIRTUAL TABLE IF NOT EXISTS wall_fts USING fts5(body)";

/// Builds the canonical ledger key for a searchable document.
#[must_use]
pub fn doc_key(doc_id: &str) -> String {
    format!("{KEY_PREFIX}{doc_id}")
}

/// Pre-flight guard refusing legacy `fsqlite 0.5.1` FTS5 loads past `max_rows` (`FMINE-REF-503`)
/// so callers route high-scale or low-vocabulary workloads to
/// [`crate::posting_index::WallPostingIndex`] instead of hitting the FTS5 segment-leaf crash cliff.
///
/// # Errors
/// Returns `FMINE-REF-503` (`SiblingUnavailable503`) when `planned_rows > max_rows`.
pub fn preflight_fts5_capacity(planned_rows: u64, max_rows: u64) -> Result<(), Refusal> {
    if planned_rows > max_rows {
        return Err(Refusal::new(
            RefusalCode::SiblingUnavailable503,
            format!(
                "fsqlite 0.5.1 FTS5 pre-flight refused {planned_rows} rows (ceiling {max_rows}); \
                 delegate to fmine_projection::posting_index::WallPostingIndex (FMT-POSTIDX-1)"
            ),
        ));
    }
    Ok(())
}

/// Canonical searchable document payload stored under `search/doc/<doc_id>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchDocSpec {
    pub doc_id: String,
    pub scope: Confidentiality,
    pub title: String,
    pub body: String,
    pub deleted: bool,
}

fn encode_scope(scope: &Confidentiality) -> Vec<u8> {
    let mut enc = Encoder::new_frame(SCOPE_TAG, SCOPE_VERSION);
    let internal = u8::from(!scope.is_public());
    let ventures: Vec<&str> = scope.ventures().map(|v| v.as_str()).collect();
    let walls: Vec<&str> = scope.walls().map(|w| w.as_str()).collect();
    enc.put_u8(internal);
    enc.put_u32(u32::try_from(ventures.len()).unwrap_or(u32::MAX));
    for v in ventures {
        enc.put_str(v);
    }
    enc.put_u32(u32::try_from(walls.len()).unwrap_or(u32::MAX));
    for w in walls {
        enc.put_str(w);
    }
    enc.finish()
}

fn decode_scope(
    bytes: &[u8],
    registry: &LabelRegistry,
    key_ctx: &str,
) -> Result<Confidentiality, WallSearchError> {
    let mut dec =
        Decoder::open_frame(bytes, SCOPE_TAG, SCOPE_VERSION, SCOPE_VERSION).map_err(|e| {
            WallSearchError::Record {
                key: key_ctx.to_string(),
                detail: e.to_string(),
            }
        })?;
    let internal = dec.get_u8().map_err(|e| WallSearchError::Record {
        key: key_ctx.to_string(),
        detail: e.to_string(),
    })?;
    if internal > 1 {
        return Err(WallSearchError::Record {
            key: key_ctx.to_string(),
            detail: format!("invalid internal flag {internal}"),
        });
    }
    let n_ventures = dec.get_u32().map_err(|e| WallSearchError::Record {
        key: key_ctx.to_string(),
        detail: e.to_string(),
    })? as usize;
    if n_ventures > MAX_LABELS_PER_DOC {
        return Err(WallSearchError::Record {
            key: key_ctx.to_string(),
            detail: format!("venture count {n_ventures} exceeds {MAX_LABELS_PER_DOC}"),
        });
    }
    let mut label = if internal == 1 {
        Confidentiality::internal()
    } else {
        Confidentiality::public()
    };
    for _ in 0..n_ventures {
        let v = dec
            .get_str(MAX_ID_LEN)
            .map_err(|e| WallSearchError::Record {
                key: key_ctx.to_string(),
                detail: e.to_string(),
            })?;
        let vid = registry.venture(v).map_err(|e| WallSearchError::Record {
            key: key_ctx.to_string(),
            detail: format!("unregistered venture '{v}': {e:?}"),
        })?;
        label = label.join(&Confidentiality::venture(vid));
    }
    let n_walls = dec.get_u32().map_err(|e| WallSearchError::Record {
        key: key_ctx.to_string(),
        detail: e.to_string(),
    })? as usize;
    if n_walls > MAX_LABELS_PER_DOC {
        return Err(WallSearchError::Record {
            key: key_ctx.to_string(),
            detail: format!("wall count {n_walls} exceeds {MAX_LABELS_PER_DOC}"),
        });
    }
    for _ in 0..n_walls {
        let w = dec
            .get_str(MAX_ID_LEN)
            .map_err(|e| WallSearchError::Record {
                key: key_ctx.to_string(),
                detail: e.to_string(),
            })?;
        let wid = registry.wall(w).map_err(|e| WallSearchError::Record {
            key: key_ctx.to_string(),
            detail: format!("unregistered wall '{w}': {e:?}"),
        })?;
        label = label.join(&Confidentiality::mnpi(wid));
    }
    dec.finish().map_err(|e| WallSearchError::Record {
        key: key_ctx.to_string(),
        detail: e.to_string(),
    })?;
    if internal == 0 && (n_ventures > 0 || n_walls > 0) {
        return Err(WallSearchError::Record {
            key: key_ctx.to_string(),
            detail: "public scope cannot carry venture or wall labels".to_string(),
        });
    }
    Ok(label)
}

/// Encodes a [`SearchDocSpec`] into a canonical CRC32C-checked `FMNE` (`SRCD` v1) frame.
#[must_use]
pub fn encode_doc(spec: &SearchDocSpec) -> Vec<u8> {
    let scope_bytes = encode_scope(&spec.scope);
    let mut enc = Encoder::new_frame(FRAME_TAG, FRAME_VERSION);
    enc.put_str(&spec.doc_id);
    enc.put_bytes(&scope_bytes);
    enc.put_str(&spec.title);
    enc.put_str(&spec.body);
    enc.put_u8(u8::from(spec.deleted));
    enc.finish()
}

/// Decodes a canonical `FMNE` (`SRCD` v1) document frame and validates its confidentiality labels
/// against `registry`.
///
/// # Errors
/// Returns [`WallSearchError::Record`] on framing, CRC, length, or unregistered label failures.
pub fn decode_doc(
    bytes: &[u8],
    registry: &LabelRegistry,
) -> Result<SearchDocSpec, WallSearchError> {
    let mut dec =
        Decoder::open_frame(bytes, FRAME_TAG, FRAME_VERSION, FRAME_VERSION).map_err(|e| {
            WallSearchError::Record {
                key: String::new(),
                detail: e.to_string(),
            }
        })?;
    let doc_id = dec
        .get_str(MAX_ID_LEN)
        .map_err(|e| WallSearchError::Record {
            key: String::new(),
            detail: e.to_string(),
        })?
        .to_string();
    if doc_id.is_empty() {
        return Err(WallSearchError::Record {
            key: String::new(),
            detail: "empty doc_id".to_string(),
        });
    }
    let scope_bytes = dec
        .get_bytes(16_384)
        .map_err(|e| WallSearchError::Record {
            key: doc_id.clone(),
            detail: e.to_string(),
        })?
        .to_vec();
    let scope = decode_scope(&scope_bytes, registry, &doc_id)?;
    let title = dec
        .get_str(MAX_TITLE_LEN)
        .map_err(|e| WallSearchError::Record {
            key: doc_id.clone(),
            detail: e.to_string(),
        })?
        .to_string();
    let body = dec
        .get_str(MAX_BODY_LEN)
        .map_err(|e| WallSearchError::Record {
            key: doc_id.clone(),
            detail: e.to_string(),
        })?
        .to_string();
    let deleted_byte = dec.get_u8().map_err(|e| WallSearchError::Record {
        key: doc_id.clone(),
        detail: e.to_string(),
    })?;
    if deleted_byte > 1 {
        return Err(WallSearchError::Record {
            key: doc_id,
            detail: format!("invalid deleted flag {deleted_byte}"),
        });
    }
    dec.finish().map_err(|e| WallSearchError::Record {
        key: doc_id.clone(),
        detail: e.to_string(),
    })?;
    Ok(SearchDocSpec {
        doc_id,
        scope,
        title,
        body,
        deleted: deleted_byte == 1,
    })
}

/// Health state of one physically isolated wall FTS5 index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WallIndexState {
    Current,
    Withheld(String),
    Failed(String),
}

impl WallIndexState {
    fn encode(&self) -> String {
        match self {
            Self::Current => "current".to_string(),
            Self::Withheld(msg) => format!("withheld:{msg}"),
            Self::Failed(msg) => format!("failed:{msg}"),
        }
    }

    fn decode(raw: &str) -> Result<Self, WallSearchError> {
        if raw == "current" {
            Ok(Self::Current)
        } else if let Some(msg) = raw.strip_prefix("withheld:") {
            Ok(Self::Withheld(msg.to_string()))
        } else if let Some(msg) = raw.strip_prefix("failed:") {
            Ok(Self::Failed(msg.to_string()))
        } else {
            Err(WallSearchError::Record {
                key: "search_wall.index_state".to_string(),
                detail: format!("unknown index_state '{raw}'"),
            })
        }
    }
}

/// One matching document returned from a wall-scoped FTS5 search.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SearchHit {
    pub scope_key: String,
    pub cell_id: String,
    pub doc_id: String,
    pub title: String,
}

/// Complete certified search response carrying the exact walls queried and a canonical digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WallSearchReport {
    pub query: String,
    /// Exact wall scope keys opened/queried (always a subset of `{w : w.scope.leq(clearance)}`).
    pub walls_queried: BTreeSet<String>,
    pub hits: Vec<SearchHit>,
    pub digest: Digest32,
}

/// Typed errors and refusals raised by [`WallSearchStore`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WallSearchError {
    Sql {
        what: &'static str,
        error: String,
    },
    Io {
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
    Query {
        detail: String,
    },
    /// Caller lacks clearance for the explicitly requested wall scope (`FMINE-REF-301` or `-302`).
    WallRefused {
        code: RefusalCode,
        scope: String,
    },
    /// One authorized wall index is `Withheld` (past `TEXT_INDEX_MAX_ROWS`) or `Failed` (`FMINE-REF-502`).
    WallIndexUnavailable {
        scope: String,
        state: WallIndexState,
    },
    Range {
        what: &'static str,
        value: u64,
    },
}

impl WallSearchError {
    /// Maps this error to a registered FrankenMining refusal.
    #[must_use]
    pub fn to_refusal(&self) -> Refusal {
        match self {
            Self::WallRefused { code, .. } => Refusal::new(*code, self.to_string()),
            Self::WallIndexUnavailable { .. } => {
                Refusal::new(RefusalCode::StaleAnchor502, self.to_string())
            }
            Self::Sql { .. }
            | Self::Io { .. }
            | Self::Schema { .. }
            | Self::Record { .. }
            | Self::Query { .. }
            | Self::Range { .. } => {
                Refusal::new(RefusalCode::InputMissingOrUnreadable506, self.to_string())
            }
        }
    }
}

impl fmt::Display for WallSearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sql { what, error } => write!(f, "wall search projection: {what}: {error}"),
            Self::Io { what, error } => write!(f, "wall search projection: {what}: {error}"),
            Self::Schema { found } => write!(
                f,
                "wall search projection: schema '{found}' does not match '{SCHEMA}'"
            ),
            Self::Record { key, detail } => {
                write!(
                    f,
                    "wall search projection: invalid record '{key}': {detail}"
                )
            }
            Self::Query { detail } => write!(f, "wall search projection: invalid query: {detail}"),
            Self::WallRefused { code, scope } => write!(
                f,
                "wall search projection: clearance refused ({}) for scope '{scope}'",
                code.as_str()
            ),
            Self::WallIndexUnavailable { scope, state } => write!(
                f,
                "wall search projection: index for scope '{scope}' is unavailable ({state:?}; see INT-FSEARCH-001)"
            ),
            Self::Range { what, value } => {
                write!(
                    f,
                    "wall search projection: {what} {value} exceeds SQLite i64"
                )
            }
        }
    }
}

impl std::error::Error for WallSearchError {}

fn sql(what: &'static str) -> impl FnOnce(SqlError) -> WallSearchError {
    move |e| WallSearchError::Sql {
        what,
        error: e.to_string(),
    }
}

fn int(what: &'static str, value: u64) -> Result<i64, WallSearchError> {
    i64::try_from(value).map_err(|_| WallSearchError::Range { what, value })
}

fn nat(what: &'static str, value: i64) -> Result<u64, WallSearchError> {
    u64::try_from(value).map_err(|_| WallSearchError::Sql {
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

fn wall_db_filename(scope_key: &str) -> String {
    let h = blake3_hash(scope_key.as_bytes()).to_hex();
    format!("wall_{}.db", &h[..16])
}

fn fts_body(title: &str, body: &str) -> String {
    if title.is_empty() {
        body.to_string()
    } else if body.is_empty() {
        title.to_string()
    } else {
        format!("{title}\n{body}")
    }
}

struct WallPartition {
    scope: Confidentiality,
    db_name: String,
    next_tid: u64,
    active_rows: u64,
    state: WallIndexState,
    conn: Connection,
    /// Active `(tid -> (cell_id, doc_id, title))` map so superseded/deleted FTS5 rows never answer.
    active_by_tid: BTreeMap<i64, (String, String, String)>,
}

/// Physically wall-isolated `fsqlite` FTS5 document search projector (`BD-262` / `INT-FSEARCH-001`).
pub struct WallSearchStore {
    root_dir: Option<PathBuf>,
    registry: LabelRegistry,
    max_rows_per_wall: u64,
    meta_conn: Connection,
    walls: BTreeMap<String, WallPartition>,
    /// Current `(cell_id, doc_id) -> (scope_key, active_tid, deleted)`.
    doc_index: BTreeMap<(String, String), (String, i64, bool)>,
}

impl fmt::Debug for WallSearchStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WallSearchStore")
            .field("root_dir", &self.root_dir)
            .field("walls", &self.walls.len())
            .field("docs", &self.doc_index.len())
            .finish_non_exhaustive()
    }
}

impl WallSearchStore {
    /// Opens or creates a durable wall-scoped search store rooted at `dir`.
    ///
    /// Root metadata lives in `dir/meta.db`; each distinct confidentiality scope owns its own
    /// physically separate SQLite file `dir/wall_<hash>.db`.
    ///
    /// # Errors
    /// Returns [`WallSearchError`] on I/O, schema mismatch, SQL failure, or payload tamper.
    pub fn open(dir: impl AsRef<Path>, registry: LabelRegistry) -> Result<Self, WallSearchError> {
        let dir = dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&dir).map_err(|e| WallSearchError::Io {
            what: "create wall search directory",
            error: e.to_string(),
        })?;
        let meta_path = dir.join("meta.db");
        let meta_conn = Connection::open(&meta_path).map_err(sql("open meta.db"))?;
        Self::init(Some(dir), registry, meta_conn)
    }

    /// Opens an in-memory wall-scoped search store (each wall still owns a separate `Connection`).
    ///
    /// # Errors
    /// Returns [`WallSearchError::Sql`] on engine failure.
    pub fn open_in_memory(registry: LabelRegistry) -> Result<Self, WallSearchError> {
        let meta_conn = Connection::open_in_memory().map_err(sql("open in-memory meta"))?;
        Self::init(None, registry, meta_conn)
    }

    /// Overrides the per-wall FTS5 row ceiling (defaults to [`TEXT_INDEX_MAX_ROWS`] = 100,000).
    #[must_use]
    pub const fn with_max_rows_per_wall(mut self, max_rows: u64) -> Self {
        self.max_rows_per_wall = max_rows;
        self
    }

    /// Pre-flight capacity guard preventing callers from hitting `fsqlite 0.5.1`'s low-vocabulary
    /// FTS5 crash cliff (`NB-20.3`): returns `FMINE-REF-503` (`SiblingUnavailable503`) when the
    /// planned wall document count exceeds `self.max_rows_per_wall`, directing high-scale workloads
    /// to [`crate::posting_index::WallPostingIndex`].
    ///
    /// # Errors
    /// Returns `FMINE-REF-503` when `planned_rows > self.max_rows_per_wall`.
    pub fn preflight_fts5_capacity(&self, planned_rows: u64) -> Result<(), Refusal> {
        preflight_fts5_capacity(planned_rows, self.max_rows_per_wall)
    }

    fn init(
        root_dir: Option<PathBuf>,
        registry: LabelRegistry,
        meta_conn: Connection,
    ) -> Result<Self, WallSearchError> {
        meta_conn
            .execute_batch("PRAGMA synchronous = NORMAL")
            .map_err(sql("set synchronous"))?;
        meta_conn
            .execute_batch(META_DDL)
            .map_err(sql("create projection_meta"))?;
        let found = optional(meta_conn.query_row(
            "SELECT value FROM projection_meta WHERE key = 'schema'",
            params![],
            |r| r.get::<_, String>(0),
        ))
        .map_err(sql("read schema"))?;
        match found {
            Some(found) if found != SCHEMA => return Err(WallSearchError::Schema { found }),
            Some(_) => {}
            None => {
                meta_conn
                    .execute_batch("BEGIN")
                    .map_err(sql("begin meta init"))?;
                let created = meta_conn
                    .execute_batch(ROOT_DDL)
                    .map_err(sql("create root tables"))
                    .and_then(|()| {
                        meta_conn
                            .execute(
                                "INSERT INTO projection_meta(key, value) VALUES ('schema', ?1)",
                                params![SCHEMA],
                            )
                            .map_err(sql("record schema"))
                            .map(|_| ())
                    });
                match created {
                    Ok(()) => meta_conn
                        .execute_batch("COMMIT")
                        .map_err(sql("commit meta init"))?,
                    Err(e) => {
                        let _ = meta_conn.execute_batch("ROLLBACK");
                        return Err(e);
                    }
                }
            }
        }

        let mut store = Self {
            root_dir,
            registry,
            max_rows_per_wall: TEXT_INDEX_MAX_ROWS,
            meta_conn,
            walls: BTreeMap::new(),
            doc_index: BTreeMap::new(),
        };
        store.hydrate_from_sql()?;
        Ok(store)
    }

    fn open_wall_connection(
        root_dir: Option<&Path>,
        db_name: &str,
    ) -> Result<Connection, WallSearchError> {
        let conn = match root_dir {
            Some(dir) => Connection::open(dir.join(db_name)).map_err(sql("open wall fts db"))?,
            None => Connection::open_in_memory().map_err(sql("open in-memory wall fts db"))?,
        };
        conn.execute_batch("PRAGMA synchronous = NORMAL")
            .map_err(sql("set wall synchronous"))?;
        conn.execute_batch(WALL_FTS_DDL)
            .map_err(sql("create wall_fts"))?;
        Ok(conn)
    }

    fn hydrate_from_sql(&mut self) -> Result<(), WallSearchError> {
        let mut wst = self
            .meta_conn
            .prepare_cached(
                "SELECT scope_key, db_name, next_tid, active_rows, index_state, scope_payload \
                 FROM search_wall ORDER BY scope_key",
            )
            .map_err(sql("prepare wall hydration"))?;
        let wall_rows = wst
            .query_map(params![], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Vec<u8>>(5)?,
                ))
            })
            .map_err(sql("query walls"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql("read walls"))?;

        for (scope_key, db_name, next_tid_raw, active_rows_raw, state_raw, scope_payload) in
            wall_rows
        {
            let scope = decode_scope(&scope_payload, &self.registry, &scope_key)?;
            if scope.to_string() != scope_key {
                return Err(WallSearchError::Record {
                    key: scope_key,
                    detail: format!("stored scope_key disagrees with payload '{}'", scope),
                });
            }
            let expected_db = wall_db_filename(&scope_key);
            if db_name != expected_db {
                return Err(WallSearchError::Record {
                    key: scope_key,
                    detail: format!(
                        "unexpected wall db_name '{db_name}', expected '{expected_db}'"
                    ),
                });
            }
            let conn = Self::open_wall_connection(self.root_dir.as_deref(), &db_name)?;
            self.walls.insert(
                scope_key,
                WallPartition {
                    scope,
                    db_name,
                    next_tid: nat("next_tid", next_tid_raw)?,
                    active_rows: nat("active_rows", active_rows_raw)?,
                    state: WallIndexState::decode(&state_raw)?,
                    conn,
                    active_by_tid: BTreeMap::new(),
                },
            );
        }

        let mut dst = self
            .meta_conn
            .prepare_cached(
                "SELECT cell_id, doc_id, scope_key, tid, deleted, title, payload \
                 FROM search_doc ORDER BY cell_id, doc_id",
            )
            .map_err(sql("prepare doc hydration"))?;
        let doc_rows = dst
            .query_map(params![], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Vec<u8>>(6)?,
                ))
            })
            .map_err(sql("query docs"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql("read docs"))?;

        for (cell_id, doc_id, scope_key, tid, deleted_raw, title, payload) in doc_rows {
            let deleted = match deleted_raw {
                0 => false,
                1 => true,
                other => {
                    return Err(WallSearchError::Record {
                        key: doc_id,
                        detail: format!("invalid deleted flag {other}"),
                    });
                }
            };
            let decoded = decode_doc(&payload, &self.registry)?;
            if decoded.doc_id != doc_id
                || decoded.scope.to_string() != scope_key
                || decoded.deleted != deleted
                || decoded.title != title
            {
                return Err(WallSearchError::Record {
                    key: doc_id,
                    detail: "stored search_doc columns disagree with CRC-verified FMNE payload"
                        .to_string(),
                });
            }
            let wall = self
                .walls
                .get_mut(&scope_key)
                .ok_or_else(|| WallSearchError::Record {
                    key: doc_id.clone(),
                    detail: format!("doc references missing wall '{scope_key}'"),
                })?;
            if !deleted {
                wall.active_by_tid
                    .insert(tid, (cell_id.clone(), doc_id.clone(), title));
            }
            self.doc_index
                .insert((cell_id, doc_id), (scope_key, tid, deleted));
        }

        Ok(())
    }

    /// Physical database file path for `scope` if this store is disk-backed and `scope` has been created.
    #[must_use]
    pub fn wall_db_path(&self, scope: &Confidentiality) -> Option<PathBuf> {
        let dir = self.root_dir.as_ref()?;
        let part = self.walls.get(&scope.to_string())?;
        Some(dir.join(&part.db_name))
    }

    /// Current health states of every wall partition, keyed by canonical scope string.
    #[must_use]
    pub fn wall_states(&self) -> BTreeMap<String, WallIndexState> {
        self.walls
            .iter()
            .map(|(k, w)| (k.clone(), w.state.clone()))
            .collect()
    }

    /// Searches ONLY the physically isolated wall FTS5 partitions subsumed by `clearance`
    /// (`wall.scope.leq(clearance)`). Walls outside `clearance` are never opened, checked, or queried.
    ///
    /// # Errors
    /// Returns [`WallSearchError::Query`] on blank/invalid FTS5 query, or
    /// [`WallSearchError::WallIndexUnavailable`] (`FMINE-REF-502`) if an **authorized** wall index
    /// is `Withheld` or `Failed`.
    pub fn search(
        &self,
        clearance: &Confidentiality,
        query: &str,
    ) -> Result<WallSearchReport, WallSearchError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Err(WallSearchError::Query {
                detail: "query must be non-empty".to_string(),
            });
        }

        let mut walls_queried = BTreeSet::new();
        let mut hits = Vec::new();

        for (scope_key, part) in &self.walls {
            // Strict PO-SEC-1 boundary: never touch or inspect status of walls outside clearance.
            if !part.scope.leq(clearance) {
                continue;
            }
            if part.state != WallIndexState::Current {
                return Err(WallSearchError::WallIndexUnavailable {
                    scope: scope_key.clone(),
                    state: part.state.clone(),
                });
            }
            walls_queried.insert(scope_key.clone());
            Self::query_wall_into(scope_key, part, trimmed, &mut hits)?;
        }

        hits.sort();
        let digest = digest_search_report(trimmed, &walls_queried, &hits);
        Ok(WallSearchReport {
            query: trimmed.to_string(),
            walls_queried,
            hits,
            digest,
        })
    }

    /// Searches one explicitly named wall scope after checking `target_scope.refusal_over(clearance)`.
    ///
    /// # Errors
    /// Returns [`WallSearchError::WallRefused`] (`FMINE-REF-301` MNPI/internal or `FMINE-REF-302`
    /// venture wall) before touching any SQLite table if `clearance` does not dominate `target_scope`.
    pub fn search_in_scope(
        &self,
        clearance: &Confidentiality,
        target_scope: &Confidentiality,
        query: &str,
    ) -> Result<WallSearchReport, WallSearchError> {
        if let Some(code) = target_scope.refusal_over(clearance) {
            return Err(WallSearchError::WallRefused {
                code,
                scope: target_scope.to_string(),
            });
        }
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Err(WallSearchError::Query {
                detail: "query must be non-empty".to_string(),
            });
        }

        let scope_key = target_scope.to_string();
        let mut walls_queried = BTreeSet::new();
        let mut hits = Vec::new();
        if let Some(part) = self.walls.get(&scope_key) {
            if part.state != WallIndexState::Current {
                return Err(WallSearchError::WallIndexUnavailable {
                    scope: scope_key,
                    state: part.state.clone(),
                });
            }
            walls_queried.insert(scope_key.clone());
            Self::query_wall_into(&scope_key, part, trimmed, &mut hits)?;
        }
        hits.sort();
        let digest = digest_search_report(trimmed, &walls_queried, &hits);
        Ok(WallSearchReport {
            query: trimmed.to_string(),
            walls_queried,
            hits,
            digest,
        })
    }

    fn query_wall_into(
        scope_key: &str,
        part: &WallPartition,
        query: &str,
        out: &mut Vec<SearchHit>,
    ) -> Result<(), WallSearchError> {
        let mut st = part
            .conn
            .prepare_cached("SELECT rowid FROM wall_fts WHERE wall_fts MATCH ?1")
            .map_err(|e| WallSearchError::Query {
                detail: e.to_string(),
            })?;
        let tids = st
            .query_map(params![query], |r| r.get::<_, i64>(0))
            .map_err(|e| WallSearchError::Query {
                detail: e.to_string(),
            })?
            .collect::<Result<Vec<i64>, _>>()
            .map_err(|e| WallSearchError::Query {
                detail: e.to_string(),
            })?;
        for tid in tids {
            // Only currently active tids in this wall answer; superseded/reclassified/deleted tids are ignored.
            if let Some((cell_id, doc_id, title)) = part.active_by_tid.get(&tid) {
                out.push(SearchHit {
                    scope_key: scope_key.to_string(),
                    cell_id: cell_id.clone(),
                    doc_id: doc_id.clone(),
                    title: title.clone(),
                });
            }
        }
        Ok(())
    }

    /// Rebuilds the physically isolated FTS5 index for `scope` from stored `search_doc` payloads,
    /// compacting superseded/deleted rows and restoring `Current` if `active_rows <= max_rows_per_wall`.
    ///
    /// # Errors
    /// Returns [`WallSearchError`] on SQL or payload decode error.
    pub fn rebuild_wall_index(
        &mut self,
        scope: &Confidentiality,
    ) -> Result<WallIndexState, WallSearchError> {
        let scope_key = scope.to_string();
        let Some(part) = self.walls.get_mut(&scope_key) else {
            return Ok(WallIndexState::Current);
        };

        // Gather all active documents currently belonging to this wall.
        let mut st = self
            .meta_conn
            .prepare_cached(
                "SELECT tid, payload FROM search_doc WHERE scope_key = ?1 AND deleted = 0 ORDER BY tid",
            )
            .map_err(sql("prepare wall rebuild scan"))?;
        let rows = st
            .query_map(params![scope_key.as_str()], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .map_err(sql("scan wall docs for rebuild"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql("read wall docs for rebuild"))?;

        let active_rows = rows.len() as u64;
        part.active_rows = active_rows;

        // Drop and recreate the isolated FTS5 table in separate transactions (fsqlite 0.5.1 requirement).
        part.conn
            .execute_batch("DROP TABLE IF EXISTS wall_fts")
            .map_err(sql("drop wall_fts"))?;
        part.conn
            .execute_batch(WALL_FTS_DDL)
            .map_err(sql("recreate wall_fts"))?;

        let new_state = if active_rows > self.max_rows_per_wall {
            WallIndexState::Withheld(format!(
                "{active_rows} active docs exceed per-wall limit {}",
                self.max_rows_per_wall
            ))
        } else {
            let mut load_err: Option<String> = None;
            part.conn
                .execute_batch("BEGIN")
                .map_err(sql("begin wall rebuild"))?;
            for (tid, payload) in &rows {
                let spec = decode_doc(payload, &self.registry)?;
                let text = fts_body(&spec.title, &spec.body);
                if let Err(e) = part.conn.execute(
                    "INSERT INTO wall_fts(rowid, body) VALUES (?1, ?2)",
                    params![*tid, text.as_str()],
                ) {
                    load_err = Some(e.to_string());
                    break;
                }
            }
            if let Some(msg) = load_err {
                let _ = part.conn.execute_batch("ROLLBACK");
                WallIndexState::Failed(msg)
            } else {
                part.conn
                    .execute_batch("COMMIT")
                    .map_err(sql("commit wall rebuild"))?;
                WallIndexState::Current
            }
        };

        part.state = new_state.clone();
        self.meta_conn
            .execute(
                "UPDATE search_wall SET active_rows = ?1, index_state = ?2 WHERE scope_key = ?3",
                params![
                    int("active_rows", active_rows)?,
                    new_state.encode(),
                    scope_key.as_str()
                ],
            )
            .map_err(sql("persist rebuilt wall state"))?;
        Ok(new_state)
    }
}

impl Projector for WallSearchStore {
    type Error = WallSearchError;

    fn apply(&mut self, batch: &DeltaBatch, mark: &HighWaterMark) -> Result<(), Self::Error> {
        let seq_i64 = int("batch.seq", batch.seq)?;
        let applied_i64 = int("mark.applied", mark.applied)?;

        // 1. Validate every search/doc/ op BEFORE modifying any wall DB or meta.db.
        let mut staged: Vec<(SearchDocSpec, Vec<u8>)> = Vec::new();
        let mut seen_ids: BTreeSet<String> = BTreeSet::new();
        for op in &batch.deltas {
            let Some(suffix) = op.key.strip_prefix(KEY_PREFIX) else {
                continue;
            };
            if !matches!(op.kind, DeltaKind::Put | DeltaKind::Supersede) {
                continue;
            }
            let spec =
                decode_doc(&op.payload, &self.registry).map_err(|e| WallSearchError::Record {
                    key: op.key.clone(),
                    detail: e.to_string(),
                })?;
            if spec.doc_id != suffix {
                return Err(WallSearchError::Record {
                    key: op.key.clone(),
                    detail: format!(
                        "key suffix '{suffix}' disagrees with payload doc_id '{}'",
                        spec.doc_id
                    ),
                });
            }
            if !seen_ids.insert(spec.doc_id.clone()) {
                return Err(WallSearchError::Record {
                    key: op.key.clone(),
                    detail: format!(
                        "duplicate search doc_id '{}' in batch seq {}",
                        spec.doc_id, batch.seq
                    ),
                });
            }
            staged.push((spec, op.payload.clone()));
        }

        // 2. Plan wall-partition mutations & allocate monotonically increasing tids per wall.
        struct PlannedDoc {
            spec: SearchDocSpec,
            payload: Vec<u8>,
            scope_key: String,
            tid: i64,
            prev_location: Option<(String, i64, bool)>,
        }

        let mut planned_docs: Vec<PlannedDoc> = Vec::with_capacity(staged.len());
        let mut wall_deltas: BTreeMap<String, i64> = BTreeMap::new();
        let mut wall_next_tid: BTreeMap<String, u64> = BTreeMap::new();
        let mut new_wall_scopes: BTreeMap<String, Confidentiality> = BTreeMap::new();

        for (spec, payload) in staged {
            let scope_key = spec.scope.to_string();
            if !self.walls.contains_key(&scope_key) {
                new_wall_scopes
                    .entry(scope_key.clone())
                    .or_insert_with(|| spec.scope.clone());
            }
            let prev = self
                .doc_index
                .get(&(batch.cell_id.clone(), spec.doc_id.clone()))
                .cloned();
            if let Some((ref old_scope, _, old_deleted)) = prev
                && !old_deleted
            {
                *wall_deltas.entry(old_scope.clone()).or_insert(0) -= 1;
            }
            let tid = if spec.deleted {
                0_i64
            } else {
                *wall_deltas.entry(scope_key.clone()).or_insert(0) += 1;
                let base_next = self.walls.get(&scope_key).map_or(1, |w| w.next_tid);
                let next_entry = wall_next_tid.entry(scope_key.clone()).or_insert(base_next);
                let allocated = int("tid", *next_entry)?;
                *next_entry = next_entry.saturating_add(1);
                allocated
            };
            planned_docs.push(PlannedDoc {
                spec,
                payload,
                scope_key,
                tid,
                prev_location: prev,
            });
        }

        // Ensure every newly referenced wall partition exists with its own isolated SQLite file.
        let mut created_walls: Vec<String> = Vec::with_capacity(new_wall_scopes.len());
        for (scope_key, scope) in new_wall_scopes {
            let db_name = wall_db_filename(&scope_key);
            let conn = Self::open_wall_connection(self.root_dir.as_deref(), &db_name)?;
            created_walls.push(scope_key.clone());
            self.walls.insert(
                scope_key,
                WallPartition {
                    scope,
                    db_name,
                    next_tid: 1,
                    active_rows: 0,
                    state: WallIndexState::Current,
                    conn,
                    active_by_tid: BTreeMap::new(),
                },
            );
        }

        // 3. Compute post-batch active counts & write append-only FTS5 rows per touched wall.
        let mut wall_new_states: BTreeMap<String, (u64, u64, WallIndexState)> = BTreeMap::new();
        let mut writes_by_wall: BTreeMap<String, Vec<(i64, String)>> = BTreeMap::new();
        for p in &planned_docs {
            if !p.spec.deleted {
                writes_by_wall
                    .entry(p.scope_key.clone())
                    .or_default()
                    .push((p.tid, fts_body(&p.spec.title, &p.spec.body)));
            }
        }

        let touched_walls: BTreeSet<String> = wall_deltas
            .keys()
            .chain(wall_next_tid.keys())
            .chain(planned_docs.iter().map(|p| &p.scope_key))
            .cloned()
            .collect();

        for scope_key in &touched_walls {
            let Some(part) = self.walls.get_mut(scope_key) else {
                continue;
            };
            let delta = wall_deltas.get(scope_key).copied().unwrap_or(0);
            let new_active = if delta >= 0 {
                part.active_rows.saturating_add(delta as u64)
            } else {
                part.active_rows.saturating_sub(delta.unsigned_abs())
            };
            let new_next_tid = wall_next_tid
                .get(scope_key)
                .copied()
                .unwrap_or(part.next_tid);

            let new_state = if part.state != WallIndexState::Current {
                part.state.clone()
            } else if new_active > self.max_rows_per_wall {
                WallIndexState::Withheld(format!(
                    "{new_active} active docs exceed per-wall limit {}",
                    self.max_rows_per_wall
                ))
            } else if let Some(fts_rows) = writes_by_wall.get(scope_key) {
                let mut write_err: Option<String> = None;
                part.conn
                    .execute_batch("BEGIN")
                    .map_err(sql("begin wall fts batch"))?;
                for (tid, text) in fts_rows {
                    if let Err(e) = part.conn.execute(
                        "INSERT INTO wall_fts(rowid, body) VALUES (?1, ?2)",
                        params![*tid, text.as_str()],
                    ) {
                        write_err = Some(e.to_string());
                        break;
                    }
                }
                if let Some(msg) = write_err {
                    let _ = part.conn.execute_batch("ROLLBACK");
                    WallIndexState::Failed(msg)
                } else {
                    part.conn
                        .execute_batch("COMMIT")
                        .map_err(sql("commit wall fts batch"))?;
                    WallIndexState::Current
                }
            } else {
                WallIndexState::Current
            };

            wall_new_states.insert(scope_key.clone(), (new_next_tid, new_active, new_state));
        }

        // 4. Commit metadata + document pointers + high-water mark atomically in meta.db.
        self.meta_conn
            .execute_batch("BEGIN")
            .map_err(sql("begin meta batch"))?;
        let meta_res = (|| -> Result<(), WallSearchError> {
            for (scope_key, (next_tid, active_rows, state)) in &wall_new_states {
                let Some(part) = self.walls.get(scope_key) else {
                    continue;
                };
                let scope_payload = encode_scope(&part.scope);
                self.meta_conn
                    .execute(
                        "INSERT OR REPLACE INTO search_wall \
                         (scope_key, db_name, next_tid, active_rows, index_state, scope_payload) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![
                            scope_key.as_str(),
                            part.db_name.as_str(),
                            int("next_tid", *next_tid)?,
                            int("active_rows", *active_rows)?,
                            state.encode(),
                            scope_payload.as_slice(),
                        ],
                    )
                    .map_err(sql("upsert search_wall"))?;
            }

            for p in &planned_docs {
                self.meta_conn
                    .execute(
                        "INSERT OR REPLACE INTO search_doc \
                         (cell_id, doc_id, scope_key, tid, seq, deleted, title, payload) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        params![
                            batch.cell_id.as_str(),
                            p.spec.doc_id.as_str(),
                            p.scope_key.as_str(),
                            p.tid,
                            seq_i64,
                            i64::from(u8::from(p.spec.deleted)),
                            p.spec.title.as_str(),
                            p.payload.as_slice(),
                        ],
                    )
                    .map_err(sql("upsert search_doc"))?;
            }

            self.meta_conn
                .execute(
                    "INSERT OR REPLACE INTO projection_mark(cell_id, applied, head) \
                     VALUES (?1, ?2, ?3)",
                    params![batch.cell_id.as_str(), applied_i64, mark.head.0.as_slice()],
                )
                .map_err(sql("record wall search high-water mark"))?;
            Ok(())
        })();

        match meta_res {
            Ok(()) => {
                self.meta_conn
                    .execute_batch("COMMIT")
                    .map_err(sql("commit meta batch"))?;
            }
            Err(e) => {
                let _ = self.meta_conn.execute_batch("ROLLBACK");
                for key in created_walls {
                    self.walls.remove(&key);
                }
                return Err(e);
            }
        }

        // 5. Commit succeeded: update in-memory pointers and active_by_tid maps.
        for (scope_key, (next_tid, active_rows, state)) in wall_new_states {
            if let Some(part) = self.walls.get_mut(&scope_key) {
                part.next_tid = next_tid;
                part.active_rows = active_rows;
                part.state = state;
            }
        }
        for p in planned_docs {
            if let Some((old_scope, old_tid, old_deleted)) = p.prev_location
                && !old_deleted
                && let Some(old_part) = self.walls.get_mut(&old_scope)
            {
                old_part.active_by_tid.remove(&old_tid);
            }
            if !p.spec.deleted
                && let Some(part) = self.walls.get_mut(&p.scope_key)
            {
                part.active_by_tid.insert(
                    p.tid,
                    (
                        batch.cell_id.clone(),
                        p.spec.doc_id.clone(),
                        p.spec.title.clone(),
                    ),
                );
            }
            self.doc_index.insert(
                (batch.cell_id.clone(), p.spec.doc_id),
                (p.scope_key, p.tid, p.spec.deleted),
            );
        }

        Ok(())
    }

    fn stored_marks(&self) -> Result<BTreeMap<String, HighWaterMark>, Self::Error> {
        let mut st = self
            .meta_conn
            .prepare_cached("SELECT cell_id, applied, head FROM projection_mark")
            .map_err(sql("prepare wall search mark listing"))?;
        let rows = st
            .query_map(params![], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })
            .map_err(sql("list wall search marks"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql("read wall search marks"))?;
        let mut marks = BTreeMap::new();
        for (cell, applied, head) in rows {
            let head: [u8; 32] = head.try_into().map_err(|h: Vec<u8>| WallSearchError::Sql {
                what: "read wall search mark",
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

fn digest_search_report(
    query: &str,
    walls_queried: &BTreeSet<String>,
    hits: &[SearchHit],
) -> Digest32 {
    let mut buf = Vec::with_capacity(256);
    buf.extend_from_slice(b"fmine:wall-search:v1\0");
    put_len_str(&mut buf, query);
    buf.extend_from_slice(&(u32::try_from(walls_queried.len()).unwrap_or(u32::MAX)).to_le_bytes());
    for w in walls_queried {
        put_len_str(&mut buf, w);
    }
    buf.extend_from_slice(&(u32::try_from(hits.len()).unwrap_or(u32::MAX)).to_le_bytes());
    for h in hits {
        put_len_str(&mut buf, &h.scope_key);
        put_len_str(&mut buf, &h.cell_id);
        put_len_str(&mut buf, &h.doc_id);
        put_len_str(&mut buf, &h.title);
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
    use fmine_ledger::cell::CellLease;
    use fmine_ledger::l0::L0Ledger;

    fn test_registry() -> LabelRegistry {
        LabelRegistry::new(["ngm", "kibali"], ["W-fourmile", "W-reko"]).unwrap()
    }

    fn commit_docs(
        ledger: &mut L0Ledger,
        lease: &CellLease,
        seq: u64,
        prev_hash: Digest32,
        docs: &[(&SearchDocSpec, DeltaKind)],
    ) -> Digest32 {
        let mut deltas: Vec<DeltaOp> = docs
            .iter()
            .map(|(d, k)| DeltaOp::new(doc_key(&d.doc_id), *k, encode_doc(d)))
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
                state_root: sha256(format!("search:{seq}").as_bytes()),
            },
            deltas,
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        ledger.commit(lease, batch).expect("commit search batch")
    }

    #[test]
    fn test_wall_scoped_search_non_interference_reclassification_and_overflow_isolation() {
        let reg = test_registry();
        let pub_scope = Confidentiality::public();
        let ngm_scope = Confidentiality::venture(reg.venture("ngm").unwrap());
        let fourmile_scope = Confidentiality::mnpi(reg.wall("W-fourmile").unwrap());
        let combined_scope = ngm_scope.join(&fourmile_scope);

        let mut ledger = L0Ledger::new();
        let lease = ledger.create_cell("CELL-DOCS", "steward-1").unwrap();

        let d_pub = SearchDocSpec {
            doc_id: "doc-pub-1".to_string(),
            scope: pub_scope.clone(),
            title: "Nevada Gold Mines Q2".to_string(),
            body: "published refractory gold recovery summary".to_string(),
            deleted: false,
        };
        let h0 = commit_docs(
            &mut ledger,
            &lease,
            0,
            GENESIS_PREV_HASH,
            &[(&d_pub, DeltaKind::Put)],
        );

        let store = WallSearchStore::open_in_memory(reg.clone())
            .unwrap()
            .with_max_rows_per_wall(2);
        let mut proj = Projection::open(store).unwrap();
        proj.catch_up_with(&ledger, "CELL-DOCS").unwrap();

        let baseline_pub = proj.projector().search(&pub_scope, "refractory").unwrap();
        assert_eq!(baseline_pub.hits.len(), 1);
        assert_eq!(
            baseline_pub.walls_queried,
            BTreeSet::from(["Public".to_string()])
        );

        // Batch 1: add venture + MNPI + combined docs carrying the EXACT same search term "refractory",
        // plus overflow the Mnpi(W-fourmile) wall past max_rows_per_wall=2!
        let d_ngm = SearchDocSpec {
            doc_id: "doc-ngm-1".to_string(),
            scope: ngm_scope.clone(),
            title: "NGM JV Model".to_string(),
            body: "confidential refractory gold autoclave feed".to_string(),
            deleted: false,
        };
        let d_mnpi1 = SearchDocSpec {
            doc_id: "doc-fm-1".to_string(),
            scope: fourmile_scope.clone(),
            title: "Fourmile Core 1".to_string(),
            body: "embargoed refractory breccia intercept".to_string(),
            deleted: false,
        };
        let d_mnpi2 = SearchDocSpec {
            doc_id: "doc-fm-2".to_string(),
            scope: fourmile_scope.clone(),
            title: "Fourmile Core 2".to_string(),
            body: "embargoed refractory breccia stepout".to_string(),
            deleted: false,
        };
        let d_mnpi3 = SearchDocSpec {
            doc_id: "doc-fm-3".to_string(),
            scope: fourmile_scope.clone(),
            title: "Fourmile Core 3".to_string(),
            body: "embargoed refractory breccia deep".to_string(),
            deleted: false,
        };
        let d_combo = SearchDocSpec {
            doc_id: "doc-combo-1".to_string(),
            scope: combined_scope.clone(),
            title: "NGM Fourmile Joint".to_string(),
            body: "refractory joint evaluation".to_string(),
            deleted: false,
        };
        let h1 = commit_docs(
            &mut ledger,
            &lease,
            1,
            h0,
            &[
                (&d_ngm, DeltaKind::Put),
                (&d_mnpi1, DeltaKind::Put),
                (&d_mnpi2, DeltaKind::Put),
                (&d_mnpi3, DeltaKind::Put),
                (&d_combo, DeltaKind::Put),
            ],
        );
        proj.catch_up_with(&ledger, "CELL-DOCS").unwrap();

        // PO-SEC-1: Public search MUST remain BIT-IDENTICAL even though Mnpi(W-fourmile) overflowed!
        let after_pub = proj.projector().search(&pub_scope, "refractory").unwrap();
        assert_eq!(after_pub, baseline_pub);

        // Venture(ngm) clearance sees Public + Venture(ngm), NOT Mnpi(W-fourmile) or combined!
        let ngm_res = proj.projector().search(&ngm_scope, "refractory").unwrap();
        assert_eq!(ngm_res.hits.len(), 2);
        assert!(
            ngm_res
                .hits
                .iter()
                .all(|h| h.doc_id != "doc-combo-1" && !h.doc_id.starts_with("doc-fm"))
        );

        // Explicit cross-wall scope requests MUST fail closed with exact FMINE-REF-301 / FMINE-REF-302.
        let err301 = proj
            .projector()
            .search_in_scope(&ngm_scope, &fourmile_scope, "refractory")
            .unwrap_err();
        assert_eq!(err301.to_refusal().code, RefusalCode::MnpiWall301.as_str());
        let err302 = proj
            .projector()
            .search_in_scope(&Confidentiality::internal(), &ngm_scope, "refractory")
            .unwrap_err();
        assert_eq!(
            err302.to_refusal().code,
            RefusalCode::VentureWall302.as_str()
        );

        // Mnpi(W-fourmile) overflowed its 2-row cap -> ONLY Mnpi(W-fourmile) refuses with FMINE-REF-502.
        let err502 = proj
            .projector()
            .search(&fourmile_scope, "refractory")
            .unwrap_err();
        assert_eq!(
            err502.to_refusal().code,
            RefusalCode::StaleAnchor502.as_str()
        );

        // Batch 2: reclassify doc-ngm-1 up to combined_scope AND tombstone doc-pub-1.
        let d_ngm_promoted = SearchDocSpec {
            doc_id: "doc-ngm-1".to_string(),
            scope: combined_scope.clone(),
            title: "NGM JV Model (Promoted)".to_string(),
            body: "confidential refractory gold autoclave feed".to_string(),
            deleted: false,
        };
        let d_pub_deleted = SearchDocSpec {
            doc_id: "doc-pub-1".to_string(),
            scope: pub_scope.clone(),
            title: "Nevada Gold Mines Q2".to_string(),
            body: String::new(),
            deleted: true,
        };
        let _h2 = commit_docs(
            &mut ledger,
            &lease,
            2,
            h1,
            &[
                (&d_ngm_promoted, DeltaKind::Supersede),
                (&d_pub_deleted, DeltaKind::Supersede),
            ],
        );
        proj.catch_up_with(&ledger, "CELL-DOCS").unwrap();

        // Neither doc-pub-1 nor promoted doc-ngm-1 answers under ngm_scope now!
        let ngm_after = proj.projector().search(&ngm_scope, "refractory").unwrap();
        assert!(ngm_after.hits.is_empty());

        // Combined clearance sees both promoted doc-ngm-1 and doc-combo-1 in its own scope!
        let combo_only = proj
            .projector()
            .search_in_scope(&combined_scope, &combined_scope, "refractory")
            .unwrap();
        assert_eq!(combo_only.hits.len(), 2);
    }
}
