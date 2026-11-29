//! Determinism: BitwisePortable
//!
//! Authority-ledger storage and commit-time law for Hallmark [`CompetentPersonAct`] and
//! [`EstimateStatement`] records (`BD-222`, `BD-084`, `INV-003`, `G-HALL-3`).
//!
//! Keys live at `reserves/cp_act/<act_id>` and `reserves/statement/<statement_id>`. Corrections
//! supersede with a non-empty reason; every version remains readable. [`reserves_law`] enforces
//! `G-HALL-3` at commit time: no [`EstimateStatement`] can commit without recorded/staged
//! [`CompetentPersonAct`]s covering every row's `(domain, class)` for the statement's deposit.

use std::collections::BTreeMap;

use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::codec::{Decoder, Encoder};
use fmine_core::hash::Digest32;
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2};
use fmine_ledger::cell::CellLease;
use fmine_ledger::l0::L0Ledger;

use crate::ReservesError;
use crate::register::{
    CompetentPersonAct, EstimateStatement, MAX_TEXT_BYTES, check_text, verify_statement_cp_coverage,
};

/// Ledger key prefix for Hallmark reserve records.
pub const KEY_PREFIX: &str = "reserves/";
/// Inner frame tag for one versioned reserves ledger entry.
pub const LEDGER_RECORD_TAG: [u8; 4] = *b"RSLG";
/// Frame version for `RSLG`.
pub const LEDGER_RECORD_VERSION: u16 = 1;

/// Record kind stored under `reserves/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReservesRecordKind {
    CompetentPersonAct,
    EstimateStatement,
}

impl ReservesRecordKind {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::CompetentPersonAct => "cp_act",
            Self::EstimateStatement => "statement",
        }
    }

    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "cp_act" => Some(Self::CompetentPersonAct),
            "statement" => Some(Self::EstimateStatement),
            _ => None,
        }
    }

    const fn tag(self) -> u8 {
        match self {
            Self::CompetentPersonAct => 1,
            Self::EstimateStatement => 2,
        }
    }

    fn from_tag(tag: u8) -> Result<Self, ReservesError> {
        match tag {
            1 => Ok(Self::CompetentPersonAct),
            2 => Ok(Self::EstimateStatement),
            other => Err(ReservesError::corrupt(format!(
                "unknown ReservesRecordKind tag {other}"
            ))),
        }
    }
}

/// Canonical ledger key `reserves/<kind>/<id>`.
#[must_use]
pub fn record_key(kind: ReservesRecordKind, id: &str) -> String {
    format!("{KEY_PREFIX}{}/{id}", kind.code())
}

/// Parses a `reserves/<kind>/<id>` ledger key.
#[must_use]
pub fn parse_key(key: &str) -> Option<(ReservesRecordKind, &str)> {
    let rest = key.strip_prefix(KEY_PREFIX)?;
    let (code, id) = rest.split_once('/')?;
    Some((ReservesRecordKind::from_code(code)?, id))
}

/// Any Hallmark record committed to the authority ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReservesRecord {
    CompetentPersonAct(CompetentPersonAct),
    EstimateStatement(EstimateStatement),
}

impl ReservesRecord {
    #[must_use]
    pub const fn kind(&self) -> ReservesRecordKind {
        match self {
            Self::CompetentPersonAct(_) => ReservesRecordKind::CompetentPersonAct,
            Self::EstimateStatement(_) => ReservesRecordKind::EstimateStatement,
        }
    }

    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::CompetentPersonAct(a) => &a.act_id,
            Self::EstimateStatement(s) => &s.statement_id,
        }
    }

    pub fn validate(&self) -> Result<(), ReservesError> {
        match self {
            Self::CompetentPersonAct(a) => a.validate(),
            Self::EstimateStatement(s) => s.validate(),
        }
    }
}

/// One decoded version of a Hallmark record from the ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReservesVersion {
    pub record: ReservesRecord,
    pub correction: Option<String>,
}

/// Encodes one ledger version into canonical `FMNE` `RSLG` v1 bytes.
pub fn encode_version(
    record: &ReservesRecord,
    correction: Option<&str>,
) -> Result<Vec<u8>, ReservesError> {
    record.validate()?;
    if let Some(reason) = correction {
        check_text("correction", reason)?;
    }
    let body = match record {
        ReservesRecord::CompetentPersonAct(a) => a.canonical_bytes()?,
        ReservesRecord::EstimateStatement(s) => s.canonical_bytes()?,
    };
    let mut enc = Encoder::new_frame(LEDGER_RECORD_TAG, LEDGER_RECORD_VERSION);
    enc.put_u8(record.kind().tag());
    enc.put_bytes(&body);
    match correction {
        None => enc.put_u8(0),
        Some(r) => {
            enc.put_u8(1);
            enc.put_str(r);
        }
    }
    Ok(enc.finish())
}

/// Decodes one `FMNE` `RSLG` v1 ledger version and verifies canonical round-trip.
pub fn decode_version(bytes: &[u8]) -> Result<ReservesVersion, ReservesError> {
    let mut dec = Decoder::open_frame(
        bytes,
        LEDGER_RECORD_TAG,
        LEDGER_RECORD_VERSION,
        LEDGER_RECORD_VERSION,
    )
    .map_err(|e| ReservesError::corrupt(e.to_string()))?;
    let kind = ReservesRecordKind::from_tag(
        dec.get_u8()
            .map_err(|e| ReservesError::corrupt(e.to_string()))?,
    )?;
    let body = dec
        .get_bytes(16 * 1024 * 1024)
        .map_err(|e| ReservesError::corrupt(e.to_string()))?;
    let record = match kind {
        ReservesRecordKind::CompetentPersonAct => {
            ReservesRecord::CompetentPersonAct(CompetentPersonAct::decode_canonical(body)?)
        }
        ReservesRecordKind::EstimateStatement => {
            ReservesRecord::EstimateStatement(EstimateStatement::decode_canonical(body)?)
        }
    };
    let correction = match dec
        .get_u8()
        .map_err(|e| ReservesError::corrupt(e.to_string()))?
    {
        0 => None,
        1 => Some(
            dec.get_str(MAX_TEXT_BYTES)
                .map_err(|e| ReservesError::corrupt(e.to_string()))?
                .to_string(),
        ),
        other => {
            return Err(ReservesError::corrupt(format!(
                "invalid correction flag {other}"
            )));
        }
    };
    dec.finish()
        .map_err(|e| ReservesError::corrupt(e.to_string()))?;
    if encode_version(&record, correction.as_deref())? != bytes {
        return Err(ReservesError::corrupt("RSLG bytes are not canonical"));
    }
    Ok(ReservesVersion { record, correction })
}

/// One change to the Hallmark authority register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReservesChange {
    Put(ReservesRecord),
    Supersede {
        record: ReservesRecord,
        reason: String,
    },
}

impl ReservesChange {
    #[must_use]
    pub const fn record(&self) -> &ReservesRecord {
        match self {
            Self::Put(r) | Self::Supersede { record: r, .. } => r,
        }
    }

    #[must_use]
    pub fn key(&self) -> String {
        let r = self.record();
        record_key(r.kind(), r.id())
    }

    pub fn to_op(&self) -> Result<DeltaOp, ReservesError> {
        let (kind, reason) = match self {
            Self::Put(_) => (DeltaKind::Put, None),
            Self::Supersede { reason, .. } => (DeltaKind::Supersede, Some(reason.as_str())),
        };
        Ok(DeltaOp::new(
            self.key(),
            kind,
            encode_version(self.record(), reason)?,
        ))
    }
}

/// Converts changes into sorted canonical [`DeltaOp`]s, refusing duplicate keys in one batch.
pub fn delta_ops(changes: &[ReservesChange]) -> Result<Vec<DeltaOp>, ReservesError> {
    let mut ops = Vec::with_capacity(changes.len());
    for c in changes {
        ops.push(c.to_op()?);
    }
    ops.sort();
    if let Some(w) = ops.windows(2).find(|w| w[0].key == w[1].key) {
        return Err(ReservesError::invalid(
            "batch",
            format!("two changes to '{}' in one batch", w[0].key),
        ));
    }
    Ok(ops)
}

/// Builds the next [`DeltaBatch`] for `cell_id` at `epoch`.
pub fn batch_for(
    ledger: &L0Ledger,
    cell_id: &str,
    epoch: u64,
    mut deltas: Vec<DeltaOp>,
) -> Result<DeltaBatch, ReservesError> {
    let seq = ledger.committed_count(cell_id)?;
    let prev_hash = ledger.head_hash(cell_id)?;
    deltas.sort();
    Ok(DeltaBatch {
        format_version: FMT_LEDGER_V2,
        cell_id: cell_id.to_string(),
        epoch,
        seq,
        prev_hash,
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: cell_id.to_string(),
            ledger_epoch: epoch,
            commit_sequence: seq,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: prev_hash,
        },
        deltas,
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    })
}

fn recorded(
    ledger: &L0Ledger,
    cell_id: &str,
    key: &str,
) -> Result<Option<ReservesVersion>, String> {
    let hist = ledger
        .key_history(cell_id, key)
        .map_err(|e| e.to_string())?;
    hist.last()
        .map(|v| decode_version(&v.payload).map_err(|e| format!("recorded '{key}': {e}")))
        .transpose()
}

/// Commit-time law for Hallmark reserve records (`INV-003`, `G-HALL-3`).
pub fn reserves_law(ledger: &L0Ledger, batch: &DeltaBatch) -> Result<(), String> {
    let cell_id = batch.cell_id.as_str();
    let mut staged: BTreeMap<&str, ReservesVersion> = BTreeMap::new();
    let mut staged_acts: BTreeMap<String, CompetentPersonAct> = BTreeMap::new();

    for op in &batch.deltas {
        let Some(rest) = op.key.strip_prefix(KEY_PREFIX) else {
            continue;
        };
        let Some((kind, id)) = parse_key(&op.key) else {
            return Err(format!(
                "'{}': unknown reserves record kind '{rest}'",
                op.key
            ));
        };
        let version = decode_version(&op.payload).map_err(|e| format!("'{}': {e}", op.key))?;
        if version.record.kind() != kind || version.record.id() != id {
            return Err(format!(
                "'{}' holds {} '{}'",
                op.key,
                version.record.kind().code(),
                version.record.id()
            ));
        }
        match (op.kind, &version.correction) {
            (DeltaKind::Put, None) | (DeltaKind::Supersede, Some(_)) => {}
            (DeltaKind::Put, Some(_)) => {
                return Err(format!("'{}': initial Put carries no correction", op.key));
            }
            (DeltaKind::Supersede, None) => {
                return Err(format!("'{}': Supersede requires a reason", op.key));
            }
            (other, _) => {
                return Err(format!(
                    "'{}': reserves record must use Put or Supersede, not {other:?}",
                    op.key
                ));
            }
        }
        if op.kind == DeltaKind::Supersede
            && let Some(old) = recorded(ledger, cell_id, &op.key)?
        {
            match (&old.record, &version.record) {
                (
                    ReservesRecord::EstimateStatement(old_s),
                    ReservesRecord::EstimateStatement(new_s),
                ) if old_s.deposit_id != new_s.deposit_id || old_s.kind != new_s.kind => {
                    return Err(format!(
                        "statement '{}': supersession cannot alter deposit_id or kind",
                        new_s.statement_id
                    ));
                }
                (
                    ReservesRecord::CompetentPersonAct(old_a),
                    ReservesRecord::CompetentPersonAct(new_a),
                ) => {
                    if old_a.scope_deposit_id != new_a.scope_deposit_id {
                        return Err(format!(
                            "cp_act '{}': supersession cannot alter scope_deposit_id",
                            new_a.act_id
                        ));
                    }
                    for prev_dec in &old_a.decisions {
                        let still_present = new_a.decisions.iter().any(|d| {
                            d.domain == prev_dec.domain
                                && d.assigned_class == prev_dec.assigned_class
                        });
                        if !still_present {
                            return Err(format!(
                                "cp_act '{}': supersession cannot drop signed classification ({}, {:?}); issue a new CompetentPersonAct instead",
                                new_a.act_id, prev_dec.domain, prev_dec.assigned_class
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
        if let ReservesRecord::CompetentPersonAct(act) = &version.record {
            staged_acts.insert(act.act_id.clone(), act.clone());
        }
        if staged.insert(op.key.as_str(), version).is_some() {
            return Err(format!("two versions of '{}' in one batch", op.key));
        }
    }

    for (key, version) in &staged {
        if let ReservesRecord::EstimateStatement(stmt) = &version.record {
            // Check supersedes target exists and matches deposit_id & kind if set.
            if let Some(prev_id) = &stmt.supersedes {
                let prev_key = record_key(ReservesRecordKind::EstimateStatement, prev_id);
                let prev_stmt = if let Some(v) = staged.get(prev_key.as_str()) {
                    match &v.record {
                        ReservesRecord::EstimateStatement(s) => Some(s.clone()),
                        _ => None,
                    }
                } else {
                    match recorded(ledger, cell_id, &prev_key)? {
                        Some(ReservesVersion {
                            record: ReservesRecord::EstimateStatement(s),
                            ..
                        }) => Some(s),
                        _ => None,
                    }
                };
                let Some(prev_s) = prev_stmt else {
                    return Err(format!(
                        "'{key}': supersedes statement '{prev_id}', which is not recorded"
                    ));
                };
                if prev_s.deposit_id != stmt.deposit_id || prev_s.kind != stmt.kind {
                    return Err(format!(
                        "'{key}': supersedes '{prev_id}' of deposit '{}' ({:?}), not '{}' ({:?})",
                        prev_s.deposit_id, prev_s.kind, stmt.deposit_id, stmt.kind
                    ));
                }
            }
            // Load all cited CompetentPersonActs from staged or recorded history and enforce G-HALL-3!
            let mut acts = BTreeMap::new();
            for act_id in &stmt.cp_acts {
                if let Some(a) = staged_acts.get(act_id) {
                    acts.insert(act_id.clone(), a.clone());
                } else {
                    let act_key = record_key(ReservesRecordKind::CompetentPersonAct, act_id);
                    if let Some(ReservesVersion {
                        record: ReservesRecord::CompetentPersonAct(a),
                        ..
                    }) = recorded(ledger, cell_id, &act_key)?
                    {
                        acts.insert(act_id.clone(), a);
                    }
                }
            }
            verify_statement_cp_coverage(stmt, &acts).map_err(|e| format!("'{key}': {e}"))?;
        }
    }

    Ok(())
}

/// Commits Hallmark changes under `lease` with [`reserves_law`].
pub fn commit(
    ledger: &mut L0Ledger,
    lease: &CellLease,
    changes: &[ReservesChange],
) -> Result<Digest32, ReservesError> {
    let batch = batch_for(ledger, &lease.cell_id, lease.epoch, delta_ops(changes)?)?;
    Ok(ledger.commit_with_conservation(lease, batch, reserves_law)?)
}

/// Returns the current [`EstimateStatement`] for `statement_id`, if recorded.
pub fn current_statement(
    ledger: &L0Ledger,
    cell_id: &str,
    statement_id: &str,
) -> Result<Option<EstimateStatement>, ReservesError> {
    let key = record_key(ReservesRecordKind::EstimateStatement, statement_id);
    let hist = ledger.key_history(cell_id, &key)?;
    let Some(last) = hist.last() else {
        return Ok(None);
    };
    match decode_version(&last.payload)?.record {
        ReservesRecord::EstimateStatement(s) => Ok(Some(s)),
        _ => Err(ReservesError::corrupt(format!(
            "key '{key}' does not hold EstimateStatement"
        ))),
    }
}

/// Returns the current [`CompetentPersonAct`] for `act_id`, if recorded.
pub fn current_cp_act(
    ledger: &L0Ledger,
    cell_id: &str,
    act_id: &str,
) -> Result<Option<CompetentPersonAct>, ReservesError> {
    let key = record_key(ReservesRecordKind::CompetentPersonAct, act_id);
    let hist = ledger.key_history(cell_id, &key)?;
    let Some(last) = hist.last() else {
        return Ok(None);
    };
    match decode_version(&last.payload)?.record {
        ReservesRecord::CompetentPersonAct(a) => Ok(Some(a)),
        _ => Err(ReservesError::corrupt(format!(
            "key '{key}' does not hold CompetentPersonAct"
        ))),
    }
}

/// Returns every stored version of `statement_id`, oldest first.
pub fn statement_history(
    ledger: &L0Ledger,
    cell_id: &str,
    statement_id: &str,
) -> Result<Vec<ReservesVersion>, ReservesError> {
    let key = record_key(ReservesRecordKind::EstimateStatement, statement_id);
    ledger
        .key_history(cell_id, &key)?
        .iter()
        .map(|v| decode_version(&v.payload))
        .collect()
}
