//! Structured `fsqlite` drillhole sub-tables (`samples`, `assays`, `dispatches`, `certificates`,
//! `qaqc_flags`, `embargoes`) enforcing bitemporal `as_of_decision(availability_time)` (`INV-016`,
//! `FMINE-REF-108`) and fail-closed public `ResultEmbargo` filtering (`PO-CORE-5`, `NB-20.3`).
//! Determinism: BitwisePortable answers (ordered SQL queries, integer nanosecond timestamps,
//! `fsqlite::blocking::Connection` strictly confined to Layer `V` per `L-4`).

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use fmine_core::hash::Digest32;
use fmine_drill::records::{
    AssayValue, CertificateRef, DrillRecord, EmbargoStatus, RecordKind, decode_version,
};
use fmine_drill::store::parse_key;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_ledger::batch::{DeltaBatch, DeltaKind};
use fsqlite::blocking::{Connection, Error as SqlError, params};

use crate::mark::{Anchor, HighWaterMark};
use crate::projection::Projector;

/// Schema version recorded in `projection_meta` for [`DrillSubTableStore`].
pub const SUBTABLE_SCHEMA: &str = "fmine.projection.drill_subtables.v1";

const SUBTABLE_DDL: &str = "
CREATE TABLE IF NOT EXISTS projection_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS projection_mark(cell_id TEXT PRIMARY KEY, applied INTEGER NOT NULL, head BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS drill_interval_map(
  cell_id TEXT NOT NULL,
  interval_id TEXT NOT NULL,
  hole_id TEXT NOT NULL,
  PRIMARY KEY(cell_id, interval_id)
);
CREATE TABLE IF NOT EXISTS drill_samples(
  cell_id TEXT NOT NULL,
  sample_id TEXT NOT NULL,
  hole_id TEXT,
  first_interval_id TEXT,
  sample_type TEXT NOT NULL,
  mass_g REAL,
  splitter TEXT NOT NULL,
  physical_valid_ns INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  PRIMARY KEY(cell_id, sample_id)
);
CREATE INDEX IF NOT EXISTS drill_samples_hole ON drill_samples(cell_id, hole_id);
CREATE TABLE IF NOT EXISTS drill_assays(
  cell_id TEXT NOT NULL,
  result_id TEXT NOT NULL,
  sample_id TEXT NOT NULL,
  hole_id TEXT,
  dispatch_id TEXT NOT NULL,
  analyte TEXT NOT NULL,
  method TEXT NOT NULL,
  value_kind TEXT NOT NULL,
  value_mf REAL NOT NULL,
  lab TEXT NOT NULL,
  lab_batch TEXT NOT NULL,
  certificate_id TEXT,
  qaqc_regime TEXT NOT NULL,
  physical_valid_ns INTEGER NOT NULL,
  availability_ns INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  PRIMARY KEY(cell_id, result_id)
);
CREATE INDEX IF NOT EXISTS drill_assays_bitemporal
  ON drill_assays(cell_id, hole_id, availability_ns, physical_valid_ns);
CREATE TABLE IF NOT EXISTS drill_dispatches(
  cell_id TEXT NOT NULL,
  dispatch_id TEXT NOT NULL,
  lab TEXT NOT NULL,
  dispatched_at_ns INTEGER NOT NULL,
  sample_count INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  PRIMARY KEY(cell_id, dispatch_id)
);
CREATE TABLE IF NOT EXISTS drill_certificates(
  cell_id TEXT NOT NULL,
  certificate_id TEXT NOT NULL,
  lab TEXT NOT NULL,
  original_sha256 BLOB NOT NULL,
  cas_root BLOB NOT NULL,
  media_type TEXT NOT NULL,
  issued_at_ns INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  PRIMARY KEY(cell_id, certificate_id)
);
CREATE TABLE IF NOT EXISTS drill_qaqc_flags(
  cell_id TEXT NOT NULL,
  flag_id TEXT NOT NULL,
  lab TEXT NOT NULL,
  lab_batch TEXT NOT NULL,
  finding TEXT NOT NULL,
  flagged_at_ns INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  PRIMARY KEY(cell_id, flag_id)
);
CREATE TABLE IF NOT EXISTS drill_embargoes(
  cell_id TEXT NOT NULL,
  result_id TEXT NOT NULL,
  status TEXT NOT NULL,
  wall_id TEXT NOT NULL,
  since_ns INTEGER NOT NULL,
  released_at_ns INTEGER,
  public_ref TEXT,
  seq INTEGER NOT NULL,
  PRIMARY KEY(cell_id, result_id)
);
";

/// Errors raised by [`DrillSubTableStore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubTableError {
    Sql { what: &'static str, detail: String },
    Record { key: String, detail: String },
    Schema { found: String },
}

impl SubTableError {
    #[must_use]
    pub fn to_refusal(&self) -> Refusal {
        Refusal::new(RefusalCode::InputMissingOrUnreadable506, self.to_string())
    }
}

impl fmt::Display for SubTableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sql { what, detail } => write!(f, "drill sub-tables: {what}: {detail}"),
            Self::Record { key, detail } => write!(f, "drill sub-tables: '{key}': {detail}"),
            Self::Schema { found } => write!(
                f,
                "drill sub-tables: found schema '{found}', expected '{SUBTABLE_SCHEMA}'"
            ),
        }
    }
}

impl std::error::Error for SubTableError {}

fn sql_err(what: &'static str) -> impl FnOnce(SqlError) -> SubTableError {
    move |e| SubTableError::Sql {
        what,
        detail: e.to_string(),
    }
}

/// Projected row from `drill_assays`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedAssayRow {
    pub cell_id: String,
    pub result_id: String,
    pub sample_id: String,
    pub hole_id: Option<String>,
    pub dispatch_id: String,
    pub analyte: String,
    pub method: String,
    pub value_kind: String,
    pub value_mf: f64,
    pub lab: String,
    pub lab_batch: String,
    pub certificate_id: Option<String>,
    pub qaqc_regime: String,
    pub physical_valid_ns: i64,
    pub availability_ns: i64,
    pub seq: u64,
}

/// Projected row from `drill_samples`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedSampleRow {
    pub cell_id: String,
    pub sample_id: String,
    pub hole_id: Option<String>,
    pub first_interval_id: Option<String>,
    pub sample_type: String,
    pub mass_g: Option<f64>,
    pub splitter: String,
    pub seq: u64,
}

/// Projected row from `drill_dispatches`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedDispatchRow {
    pub cell_id: String,
    pub dispatch_id: String,
    pub lab: String,
    pub dispatched_at_ns: i64,
    pub sample_count: u64,
    pub seq: u64,
}

/// Projected row from `drill_certificates`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedCertificateRow {
    pub cell_id: String,
    pub certificate_id: String,
    pub lab: String,
    pub original_sha256: Digest32,
    pub cas_root: Digest32,
    pub media_type: String,
    pub issued_at_ns: i64,
    pub seq: u64,
}

/// Projected row from `drill_qaqc_flags`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedQaqcFlagRow {
    pub cell_id: String,
    pub flag_id: String,
    pub lab: String,
    pub lab_batch: String,
    pub finding: String,
    pub flagged_at_ns: i64,
    pub seq: u64,
}

/// Bitemporal `as_of_decision` query response envelope over `drill_assays` (`INV-016`, `PO-CORE-5`).
#[derive(Debug, Clone, PartialEq)]
pub struct AssayQueryEnvelope {
    pub rows: Vec<ProjectedAssayRow>,
    pub anchor: Anchor,
    pub decision_time_ns: i64,
    pub public_only: bool,
    pub excluded_future_count: u64,
    pub excluded_embargo_count: u64,
}

impl AssayQueryEnvelope {
    /// INV-002: projection query envelopes never make a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: projection query envelopes never authorize operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: projection query envelopes never constitute geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: projection query envelopes never assert regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Relational `fsqlite` store projecting `samples`, `assays`, `dispatches`, `certificates`,
/// `qaqc_flags`, and `embargoes` with exact bitemporal indexing.
pub struct DrillSubTableStore {
    conn: Connection,
}

impl DrillSubTableStore {
    /// Opens or creates an on-disk sub-table projection store.
    ///
    /// # Errors
    /// Returns [`SubTableError::Sql`] or [`SubTableError::Schema`].
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SubTableError> {
        let conn = Connection::open(path).map_err(sql_err("open sub-table store"))?;
        Self::init(conn)
    }

    /// Creates an in-memory sub-table projection store.
    ///
    /// # Errors
    /// Returns [`SubTableError::Sql`].
    pub fn open_in_memory() -> Result<Self, SubTableError> {
        let conn =
            Connection::open_in_memory().map_err(sql_err("open in-memory sub-table store"))?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, SubTableError> {
        conn.execute_batch("PRAGMA synchronous = NORMAL")
            .map_err(sql_err("set synchronous"))?;
        conn.execute_batch(SUBTABLE_DDL)
            .map_err(sql_err("initialize sub-table schema"))?;
        let existing: Option<String> = match conn.query_row(
            "SELECT value FROM projection_meta WHERE key = 'schema'",
            params![],
            |r| r.get(0),
        ) {
            Ok(v) => Some(v),
            Err(SqlError::QueryReturnedNoRows) => None,
            Err(e) => return Err(sql_err("read sub-table schema")(e)),
        };
        match existing {
            Some(found) if found != SUBTABLE_SCHEMA => {
                return Err(SubTableError::Schema { found });
            }
            Some(_) => {}
            None => {
                conn.execute(
                    "INSERT INTO projection_meta(key, value) VALUES ('schema', ?1)",
                    params![SUBTABLE_SCHEMA],
                )
                .map_err(sql_err("write sub-table schema"))?;
            }
        }
        Ok(Self { conn })
    }

    /// Returns all assays available at `decision_time_ns` (`availability_ns <= decision_time_ns`,
    /// `INV-016`). When `public_only` is `true`, fails closed on `drill_embargoes` (`PO-CORE-5`):
    /// excludes unlabelled assays, embargoed assays, and assays released strictly after
    /// `decision_time_ns`.
    ///
    /// # Errors
    /// Returns `FMINE-REF-506` on SQLite read failures.
    pub fn assays_as_of_decision(
        &self,
        cell_id: &str,
        hole_id: Option<&str>,
        decision_time_ns: i64,
        public_only: bool,
    ) -> Result<AssayQueryEnvelope, Refusal> {
        let marks = self.stored_marks().map_err(|e| e.to_refusal())?;
        let all_rows = self
            .load_assays_filtered(cell_id, hole_id)
            .map_err(|e| e.to_refusal())?;

        let mut rows = Vec::new();
        let mut excluded_future_count = 0u64;
        let mut excluded_embargo_count = 0u64;

        for row in all_rows {
            if row.availability_ns > decision_time_ns {
                excluded_future_count += 1;
                continue;
            }
            if public_only
                && !self.is_public_released_at(cell_id, &row.result_id, decision_time_ns)?
            {
                excluded_embargo_count += 1;
                continue;
            }
            rows.push(row);
        }

        Ok(AssayQueryEnvelope {
            rows,
            anchor: Anchor { marks },
            decision_time_ns,
            public_only,
            excluded_future_count,
            excluded_embargo_count,
        })
    }

    /// Fetches a specific assay result `result_id` strictly as of `decision_time_ns`.
    ///
    /// Explicitly refuses with **`FMINE-REF-108`** (`RefusalCode::AssayLookahead108`) if the
    /// assay exists but `availability_ns > decision_time_ns` (`INV-016`), and refuses with
    /// **`FMINE-REF-301`** (`RefusalCode::MnpiWall301`) when `public_only` is `true` and the
    /// assay is embargoed or not yet publicly released (`PO-CORE-5`).
    ///
    /// # Errors
    /// Returns `FMINE-REF-108`, `FMINE-REF-301`, or `FMINE-REF-506`.
    pub fn assay_at_decision(
        &self,
        cell_id: &str,
        result_id: &str,
        decision_time_ns: i64,
        public_only: bool,
    ) -> Result<ProjectedAssayRow, Refusal> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT cell_id, result_id, sample_id, hole_id, dispatch_id, analyte, method, \
                 value_kind, value_mf, lab, lab_batch, certificate_id, qaqc_regime, \
                 physical_valid_ns, availability_ns, seq \
                 FROM drill_assays WHERE cell_id = ?1 AND result_id = ?2",
            )
            .map_err(|e| sql_err("prepare assay_at_decision")(e).to_refusal())?;
        let row = match st.query_row(params![cell_id, result_id], row_to_assay) {
            Ok(r) => r,
            Err(SqlError::QueryReturnedNoRows) => {
                return Err(Refusal::new(
                    RefusalCode::InputMissingOrUnreadable506,
                    format!("assay '{result_id}' not found in cell '{cell_id}'"),
                ));
            }
            Err(e) => return Err(sql_err("query assay_at_decision")(e).to_refusal()),
        };

        if row.availability_ns > decision_time_ns {
            return Err(Refusal::new(
                RefusalCode::AssayLookahead108,
                format!(
                    "assay '{result_id}' availability_ns {} exceeds decision_time_ns {decision_time_ns}",
                    row.availability_ns
                ),
            ));
        }
        if public_only && !self.is_public_released_at(cell_id, result_id, decision_time_ns)? {
            return Err(Refusal::new(
                RefusalCode::MnpiWall301,
                format!(
                    "assay '{result_id}' is embargoed or unreleased for public basis at {decision_time_ns}"
                ),
            ));
        }
        Ok(row)
    }

    /// Lists projected samples in `cell_id`, sorted by `sample_id`.
    ///
    /// # Errors
    /// Returns `FMINE-REF-506` on SQLite read failures.
    pub fn samples(&self, cell_id: &str) -> Result<Vec<ProjectedSampleRow>, Refusal> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT cell_id, sample_id, hole_id, first_interval_id, sample_type, mass_g, \
                 splitter, seq FROM drill_samples WHERE cell_id = ?1 ORDER BY sample_id",
            )
            .map_err(|e| sql_err("prepare samples")(e).to_refusal())?;
        st.query_map(params![cell_id], |r| {
            Ok(ProjectedSampleRow {
                cell_id: r.get(0)?,
                sample_id: r.get(1)?,
                hole_id: r.get(2)?,
                first_interval_id: r.get(3)?,
                sample_type: r.get(4)?,
                mass_g: r.get(5)?,
                splitter: r.get(6)?,
                seq: r.get::<_, i64>(7)?.unsigned_abs(),
            })
        })
        .map_err(|e| sql_err("query samples")(e).to_refusal())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| sql_err("collect samples")(e).to_refusal())
    }

    /// Lists projected dispatches in `cell_id`, sorted by `dispatch_id`.
    ///
    /// # Errors
    /// Returns `FMINE-REF-506` on SQLite read failures.
    pub fn dispatches(&self, cell_id: &str) -> Result<Vec<ProjectedDispatchRow>, Refusal> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT cell_id, dispatch_id, lab, dispatched_at_ns, sample_count, seq \
                 FROM drill_dispatches WHERE cell_id = ?1 ORDER BY dispatch_id",
            )
            .map_err(|e| sql_err("prepare dispatches")(e).to_refusal())?;
        st.query_map(params![cell_id], |r| {
            Ok(ProjectedDispatchRow {
                cell_id: r.get(0)?,
                dispatch_id: r.get(1)?,
                lab: r.get(2)?,
                dispatched_at_ns: r.get(3)?,
                sample_count: r.get::<_, i64>(4)?.unsigned_abs(),
                seq: r.get::<_, i64>(5)?.unsigned_abs(),
            })
        })
        .map_err(|e| sql_err("query dispatches")(e).to_refusal())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| sql_err("collect dispatches")(e).to_refusal())
    }

    /// Lists projected lab certificates in `cell_id`, sorted by `certificate_id`.
    ///
    /// # Errors
    /// Returns `FMINE-REF-506` on SQLite read failures.
    pub fn certificates(&self, cell_id: &str) -> Result<Vec<ProjectedCertificateRow>, Refusal> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT cell_id, certificate_id, lab, original_sha256, cas_root, media_type, \
                 issued_at_ns, seq FROM drill_certificates WHERE cell_id = ?1 ORDER BY certificate_id",
            )
            .map_err(|e| sql_err("prepare certificates")(e).to_refusal())?;
        let raw = st
            .query_map(params![cell_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?.unsigned_abs(),
                ))
            })
            .map_err(|e| sql_err("query certificates")(e).to_refusal())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| sql_err("collect certificates")(e).to_refusal())?;
        let mut out = Vec::with_capacity(raw.len());
        for (cell_id, certificate_id, lab, sha, cas, media_type, issued_at_ns, seq) in raw {
            let sha_arr: [u8; 32] = sha.try_into().map_err(|_| {
                Refusal::new(
                    RefusalCode::DigestMismatch505,
                    "stored certificate original_sha256 is not 32 bytes",
                )
            })?;
            let cas_arr: [u8; 32] = cas.try_into().map_err(|_| {
                Refusal::new(
                    RefusalCode::DigestMismatch505,
                    "stored certificate cas_root is not 32 bytes",
                )
            })?;
            out.push(ProjectedCertificateRow {
                cell_id,
                certificate_id,
                lab,
                original_sha256: Digest32(sha_arr),
                cas_root: Digest32(cas_arr),
                media_type,
                issued_at_ns,
                seq,
            });
        }
        Ok(out)
    }

    /// Lists projected QA/QC batch flags in `cell_id`, sorted by `flag_id`.
    ///
    /// # Errors
    /// Returns `FMINE-REF-506` on SQLite read failures.
    pub fn qaqc_flags(&self, cell_id: &str) -> Result<Vec<ProjectedQaqcFlagRow>, Refusal> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT cell_id, flag_id, lab, lab_batch, finding, flagged_at_ns, seq \
                 FROM drill_qaqc_flags WHERE cell_id = ?1 ORDER BY flag_id",
            )
            .map_err(|e| sql_err("prepare qaqc_flags")(e).to_refusal())?;
        st.query_map(params![cell_id], |r| {
            Ok(ProjectedQaqcFlagRow {
                cell_id: r.get(0)?,
                flag_id: r.get(1)?,
                lab: r.get(2)?,
                lab_batch: r.get(3)?,
                finding: r.get(4)?,
                flagged_at_ns: r.get(5)?,
                seq: r.get::<_, i64>(6)?.unsigned_abs(),
            })
        })
        .map_err(|e| sql_err("query qaqc_flags")(e).to_refusal())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| sql_err("collect qaqc_flags")(e).to_refusal())
    }

    fn load_assays_filtered(
        &self,
        cell_id: &str,
        hole_id: Option<&str>,
    ) -> Result<Vec<ProjectedAssayRow>, SubTableError> {
        if let Some(hid) = hole_id {
            let mut st = self
                .conn
                .prepare_cached(
                    "SELECT cell_id, result_id, sample_id, hole_id, dispatch_id, analyte, method, \
                     value_kind, value_mf, lab, lab_batch, certificate_id, qaqc_regime, \
                     physical_valid_ns, availability_ns, seq \
                     FROM drill_assays WHERE cell_id = ?1 AND hole_id = ?2 \
                     ORDER BY availability_ns, result_id",
                )
                .map_err(sql_err("prepare hole assays"))?;
            st.query_map(params![cell_id, hid], row_to_assay)
                .map_err(sql_err("query hole assays"))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(sql_err("collect hole assays"))
        } else {
            let mut st = self
                .conn
                .prepare_cached(
                    "SELECT cell_id, result_id, sample_id, hole_id, dispatch_id, analyte, method, \
                     value_kind, value_mf, lab, lab_batch, certificate_id, qaqc_regime, \
                     physical_valid_ns, availability_ns, seq \
                     FROM drill_assays WHERE cell_id = ?1 \
                     ORDER BY availability_ns, result_id",
                )
                .map_err(sql_err("prepare all assays"))?;
            st.query_map(params![cell_id], row_to_assay)
                .map_err(sql_err("query all assays"))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(sql_err("collect all assays"))
        }
    }

    fn is_public_released_at(
        &self,
        cell_id: &str,
        result_id: &str,
        decision_time_ns: i64,
    ) -> Result<bool, Refusal> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT status, released_at_ns FROM drill_embargoes \
                 WHERE cell_id = ?1 AND result_id = ?2",
            )
            .map_err(|e| sql_err("prepare embargo lookup")(e).to_refusal())?;
        match st.query_row(params![cell_id, result_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
        }) {
            Ok((status, Some(released_at_ns))) if status == "released" => {
                Ok(released_at_ns <= decision_time_ns)
            }
            Ok(_) | Err(SqlError::QueryReturnedNoRows) => Ok(false),
            Err(e) => Err(sql_err("query embargo lookup")(e).to_refusal()),
        }
    }

    fn lookup_interval_hole(
        &self,
        cell_id: &str,
        interval_id: &str,
    ) -> Result<Option<String>, SubTableError> {
        match self.conn.query_row(
            "SELECT hole_id FROM drill_interval_map WHERE cell_id = ?1 AND interval_id = ?2",
            params![cell_id, interval_id],
            |r| r.get(0),
        ) {
            Ok(h) => Ok(Some(h)),
            Err(SqlError::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(sql_err("lookup interval hole")(e)),
        }
    }

    fn lookup_sample_hole_and_valid(
        &self,
        cell_id: &str,
        sample_id: &str,
    ) -> Result<(Option<String>, Option<i64>), SubTableError> {
        match self.conn.query_row(
            "SELECT hole_id, physical_valid_ns FROM drill_samples WHERE cell_id = ?1 AND sample_id = ?2",
            params![cell_id, sample_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ) {
            Ok(v) => Ok(v),
            Err(SqlError::QueryReturnedNoRows) => Ok((None, None)),
            Err(e) => Err(sql_err("lookup sample hole")(e)),
        }
    }
}

fn row_to_assay(r: &fsqlite::blocking::Row<'_>) -> Result<ProjectedAssayRow, SqlError> {
    Ok(ProjectedAssayRow {
        cell_id: r.get(0)?,
        result_id: r.get(1)?,
        sample_id: r.get(2)?,
        hole_id: r.get(3)?,
        dispatch_id: r.get(4)?,
        analyte: r.get(5)?,
        method: r.get(6)?,
        value_kind: r.get(7)?,
        value_mf: r.get(8)?,
        lab: r.get(9)?,
        lab_batch: r.get(10)?,
        certificate_id: r.get(11)?,
        qaqc_regime: r.get(12)?,
        physical_valid_ns: r.get(13)?,
        availability_ns: r.get(14)?,
        seq: r.get::<_, i64>(15)?.unsigned_abs(),
    })
}

impl Projector for DrillSubTableStore {
    type Error = SubTableError;

    fn apply(&mut self, batch: &DeltaBatch, mark: &HighWaterMark) -> Result<(), Self::Error> {
        self.conn.execute_batch("BEGIN").map_err(sql_err("begin"))?;
        let res = (|| -> Result<(), SubTableError> {
            let cell_id = batch.cell_id.as_str();
            let seq = i64::try_from(batch.seq).map_err(|_| SubTableError::Sql {
                what: "batch seq range",
                detail: format!("seq {} exceeds i64", batch.seq),
            })?;

            // Decode all drill records in this batch and apply them in parent-before-child order
            // (`Interval` -> `Sample` -> `AssayResult` & siblings) because canonical ledger delta
            // keys are sorted alphabetically (`result` precedes `sample` within a batch).
            let mut decoded = Vec::new();
            for op in &batch.deltas {
                if !matches!(op.kind, DeltaKind::Put | DeltaKind::Supersede) {
                    continue;
                }
                let Some((expected_kind, _)) = parse_key(&op.key) else {
                    continue;
                };
                let version = decode_version(&op.payload).map_err(|e| SubTableError::Record {
                    key: op.key.clone(),
                    detail: e.to_string(),
                })?;
                if version.record.kind() != expected_kind {
                    return Err(SubTableError::Record {
                        key: op.key.clone(),
                        detail: format!(
                            "payload kind '{}' != key kind '{}'",
                            version.record.kind().code(),
                            expected_kind.code()
                        ),
                    });
                }
                let tier: u8 = match version.record.kind() {
                    RecordKind::Interval => 0,
                    RecordKind::Sample => 1,
                    RecordKind::AssayResult => 2,
                    _ => 3,
                };
                decoded.push((tier, version.record));
            }
            decoded.sort_by_key(|(tier, _)| *tier);

            for (_, record) in decoded {
                match record {
                    DrillRecord::Interval(iv) => {
                        self.conn
                            .execute(
                                "INSERT OR REPLACE INTO drill_interval_map(cell_id, interval_id, hole_id) \
                                 VALUES (?1, ?2, ?3)",
                                params![cell_id, iv.interval_id, iv.hole_id],
                            )
                            .map_err(sql_err("upsert interval map"))?;
                        self.conn
                            .execute(
                                "UPDATE drill_samples SET hole_id = ?3 \
                                 WHERE cell_id = ?1 AND first_interval_id = ?2",
                                params![cell_id, iv.interval_id, iv.hole_id],
                            )
                            .map_err(sql_err("propagate interval hole to samples"))?;
                        self.conn
                            .execute(
                                "UPDATE drill_assays SET hole_id = ?3 \
                                 WHERE cell_id = ?1 AND sample_id IN (\
                                     SELECT sample_id FROM drill_samples \
                                     WHERE cell_id = ?1 AND first_interval_id = ?2\
                                 )",
                                params![cell_id, iv.interval_id, iv.hole_id],
                            )
                            .map_err(sql_err("propagate interval hole to assays"))?;
                    }
                    DrillRecord::Sample(s) => {
                        let first_iv = s.interval_ids.first().cloned();
                        let hole_id = match first_iv.as_deref() {
                            Some(iv_id) => self.lookup_interval_hole(cell_id, iv_id)?,
                            None => None,
                        };
                        let phys_ns = s.custody.first().map_or(0, |c| c.at_ns);
                        let mass_g = s.mass_g.map(|m| m.value());
                        self.conn
                            .execute(
                                "INSERT OR REPLACE INTO drill_samples(cell_id, sample_id, hole_id, \
                                 first_interval_id, sample_type, mass_g, splitter, physical_valid_ns, seq) \
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                                params![
                                    cell_id,
                                    s.sample_id,
                                    hole_id,
                                    first_iv,
                                    s.sample_type.code(),
                                    mass_g,
                                    s.splitter,
                                    phys_ns,
                                    seq
                                ],
                            )
                            .map_err(sql_err("upsert drill_samples"))?;
                        self.conn
                            .execute(
                                "UPDATE drill_assays SET hole_id = ?3, physical_valid_ns = ?4 \
                                 WHERE cell_id = ?1 AND sample_id = ?2",
                                params![cell_id, s.sample_id, hole_id, phys_ns],
                            )
                            .map_err(sql_err("propagate sample hole to assays"))?;
                    }
                    DrillRecord::AssayResult(a) => {
                        let (hole_id, sample_phys_ns) =
                            self.lookup_sample_hole_and_valid(cell_id, &a.sample_id)?;
                        let physical_valid_ns = sample_phys_ns.unwrap_or(a.received_at_ns);
                        let (value_kind, value_mf) = match a.value {
                            AssayValue::Measured { mass_fraction } => {
                                ("measured", mass_fraction.value())
                            }
                            AssayValue::BelowDetection { limit } => {
                                ("below_detection", limit.value())
                            }
                            AssayValue::AboveUpper { limit } => ("above_upper", limit.value()),
                        };
                        let cert_id = match a.certificate {
                            CertificateRef::Certificate { certificate_id } => Some(certificate_id),
                            CertificateRef::LimsDirectNoCertificate => None,
                        };
                        self.conn
                            .execute(
                                "INSERT OR REPLACE INTO drill_assays(cell_id, result_id, sample_id, \
                                 hole_id, dispatch_id, analyte, method, value_kind, value_mf, lab, \
                                 lab_batch, certificate_id, qaqc_regime, physical_valid_ns, \
                                 availability_ns, seq) \
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                                params![
                                    cell_id,
                                    a.result_id,
                                    a.sample_id,
                                    hole_id,
                                    a.dispatch_id,
                                    a.analyte,
                                    a.method.code(),
                                    value_kind,
                                    value_mf,
                                    a.lab,
                                    a.lab_batch,
                                    cert_id,
                                    a.qaqc_regime.code(),
                                    physical_valid_ns,
                                    a.received_at_ns,
                                    seq
                                ],
                            )
                            .map_err(sql_err("upsert drill_assays"))?;
                    }
                    DrillRecord::Dispatch(d) => {
                        let count = i64::try_from(d.sample_ids.len()).unwrap_or(i64::MAX);
                        self.conn
                            .execute(
                                "INSERT OR REPLACE INTO drill_dispatches(cell_id, dispatch_id, lab, \
                                 dispatched_at_ns, sample_count, seq) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                                params![
                                    cell_id,
                                    d.dispatch_id,
                                    d.lab,
                                    d.dispatched_at_ns,
                                    count,
                                    seq
                                ],
                            )
                            .map_err(sql_err("upsert drill_dispatches"))?;
                    }
                    DrillRecord::LabCertificate(c) => {
                        self.conn
                            .execute(
                                "INSERT OR REPLACE INTO drill_certificates(cell_id, certificate_id, \
                                 lab, original_sha256, cas_root, media_type, issued_at_ns, seq) \
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                                params![
                                    cell_id,
                                    c.certificate_id,
                                    c.lab,
                                    c.original_sha256.0.as_slice(),
                                    c.cas_root.0.as_slice(),
                                    c.media_type,
                                    c.issued_at_ns,
                                    seq
                                ],
                            )
                            .map_err(sql_err("upsert drill_certificates"))?;
                    }
                    DrillRecord::BatchFlag(f) => {
                        self.conn
                            .execute(
                                "INSERT OR REPLACE INTO drill_qaqc_flags(cell_id, flag_id, lab, \
                                 lab_batch, finding, flagged_at_ns, seq) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                                params![
                                    cell_id,
                                    f.flag_id,
                                    f.lab,
                                    f.lab_batch,
                                    f.finding,
                                    f.flagged_at_ns,
                                    seq
                                ],
                            )
                            .map_err(sql_err("upsert drill_qaqc_flags"))?;
                    }
                    DrillRecord::ResultEmbargo(e) => {
                        let (status, wall_id, since_ns, released_at_ns, public_ref) = match e.state
                        {
                            EmbargoStatus::Embargoed { wall_id, since_ns } => {
                                ("embargoed", wall_id, since_ns, None, None)
                            }
                            EmbargoStatus::Released {
                                wall_id,
                                since_ns,
                                public_ref,
                                released_at_ns,
                                ..
                            } => (
                                "released",
                                wall_id,
                                since_ns,
                                Some(released_at_ns),
                                Some(public_ref),
                            ),
                        };
                        self.conn
                            .execute(
                                "INSERT OR REPLACE INTO drill_embargoes(cell_id, result_id, status, \
                                 wall_id, since_ns, released_at_ns, public_ref, seq) \
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                                params![
                                    cell_id,
                                    e.result_id,
                                    status,
                                    wall_id,
                                    since_ns,
                                    released_at_ns,
                                    public_ref,
                                    seq
                                ],
                            )
                            .map_err(sql_err("upsert drill_embargoes"))?;
                    }
                    _ => {
                        let _ = RecordKind::Collar;
                    }
                }
            }

            let applied = i64::try_from(mark.applied).map_err(|_| SubTableError::Sql {
                what: "mark applied range",
                detail: format!("applied {} exceeds i64", mark.applied),
            })?;
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO projection_mark(cell_id, applied, head) VALUES (?1, ?2, ?3)",
                    params![cell_id, applied, mark.head.0.as_slice()],
                )
                .map_err(sql_err("record projection_mark"))?;
            Ok(())
        })();

        match res {
            Ok(()) => self.conn.execute_batch("COMMIT").map_err(sql_err("commit")),
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    fn stored_marks(&self) -> Result<BTreeMap<String, HighWaterMark>, Self::Error> {
        let mut st = self
            .conn
            .prepare_cached("SELECT cell_id, applied, head FROM projection_mark")
            .map_err(sql_err("prepare stored_marks"))?;
        let rows = st
            .query_map(params![], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })
            .map_err(sql_err("query stored_marks"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql_err("collect stored_marks"))?;
        let mut out = BTreeMap::new();
        for (cell_id, applied, head) in rows {
            let head_arr: [u8; 32] = head.try_into().map_err(|_| SubTableError::Sql {
                what: "stored mark digest",
                detail: "head digest is not 32 bytes".to_string(),
            })?;
            out.insert(
                cell_id,
                HighWaterMark {
                    applied: applied.unsigned_abs(),
                    head: Digest32(head_arr),
                },
            );
        }
        Ok(out)
    }
}
