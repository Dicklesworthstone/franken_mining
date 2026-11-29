//! MNPI embargo state enforcement, fail-closed public/unwalled projection, human-gated release,
//! and insider-list access logging on drillhole [`AssayResult`] records (`BD-170`, plan §12.1,
//! §31.1, `PO-CORE-5`).
//! Determinism: BitwisePortable (integer, byte, and ordered-map operations only; no IO or clock).
//!
//! ## Fail-Closed Rules (`PO-CORE-5`)
//! - An [`AssayResult`] with **no** recorded [`ResultEmbargo`], or with
//!   [`EmbargoStatus::Embargoed`], or with [`EmbargoStatus::Released`] whose
//!   `released_at_ns > as_of_ns`, NEVER appears in a [`ResultProjectionBasis::Public`] or
//!   [`ResultProjectionBasis::Unwalled`] projection, and NEVER enters public-basis composites via
//!   [`public_sample_inputs`].
//! - Only a [`PrincipalKind::Human`] principal carrying both `Caveat::MnpiRelease` and clearance
//!   for the embargo's wall may construct a release supersession via [`prepare_embargo_release`].
//! - Every walled read or public-export check records a hash-chained [`fmine_authz::wall::AccessEvent`]
//!   into the supplied [`AccessLog`] so insider lists per wall stay auditable.

use std::collections::{BTreeMap, BTreeSet};

use fmine_authz::macaroon::{FmKeyRing, Macaroon, PrincipalKind};
use fmine_authz::wall::{
    AccessAction, AccessDecision, AccessLog, CompiledClearance, compile_clearance,
};
use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_evidence::RefusalCode;
use fmine_ledger::l0::L0Ledger;

use crate::composite::{Input, sample_inputs};
use crate::records::{
    AssayResult, DrillError, DrillRecord, EmbargoStatus, Interval, RecordKind, ResultEmbargo,
    Sample, decode_version,
};
use crate::store::{Change, StoreError, parse_key};

/// Projection basis governing which [`AssayResult`] records are visible (`PO-CORE-5`).
#[derive(Clone, Copy, Debug)]
pub enum ResultProjectionBasis<'a> {
    /// Public disclosure / external basis at `as_of_ns`: strictly includes ONLY results with an
    /// explicit [`EmbargoStatus::Released`] record whose `released_at_ns <= as_of_ns`.
    Public {
        /// Evaluation timestamp, ns since Unix epoch, UTC.
        as_of_ns: i64,
    },
    /// Unwalled internal basis at `as_of_ns`: excludes all embargoed, pre-release, and unlabelled
    /// results (`PO-CORE-5` fail-closed non-interference for principals outside every MNPI wall).
    Unwalled {
        /// Evaluation timestamp, ns since Unix epoch, UTC.
        as_of_ns: i64,
    },
    /// Walled reader basis at `as_of_ns`: includes results whose effective confidentiality label at
    /// `as_of_ns` is dominated by `clearance.clearance`.
    Walled {
        /// Compiled principal clearance from a verified first-party macaroon.
        clearance: &'a CompiledClearance,
        /// Registered MNPI wall / venture label registry.
        registry: &'a LabelRegistry,
        /// Evaluation timestamp, ns since Unix epoch, UTC.
        as_of_ns: i64,
    },
}

/// Evaluates the effective [`Confidentiality`] label of one [`AssayResult`] from its optional
/// [`ResultEmbargo`] at `as_of_ns` (`PO-CORE-5` fail-closed).
///
/// - `None` (no embargo state recorded) → `Confidentiality::internal()` (never public).
/// - `Embargoed { wall_id, .. }` → `Confidentiality::mnpi(wall)` (refuses if `wall_id` is
///   unregistered in `registry`).
/// - `Released { wall_id, released_at_ns, .. }` with `as_of_ns < released_at_ns` →
///   `Confidentiality::mnpi(wall)` (remains behind its wall until valid release time).
/// - `Released { released_at_ns, .. }` with `as_of_ns >= released_at_ns` →
///   `Confidentiality::public()`.
///
/// # Errors
/// [`DrillError::MnpiEmbargoed`] if an active or pre-release `wall_id` is not registered in
/// `registry` (fail-closed).
pub fn effective_result_label(
    embargo: Option<&ResultEmbargo>,
    registry: &LabelRegistry,
    as_of_ns: i64,
) -> Result<Confidentiality, DrillError> {
    match embargo.map(|e| &e.state) {
        None => Ok(Confidentiality::internal()),
        Some(EmbargoStatus::Embargoed { wall_id, .. }) => {
            let wid = registry
                .wall(wall_id)
                .map_err(|_| DrillError::MnpiEmbargoed {
                    detail: "result embargo references an unregistered MNPI wall".to_string(),
                })?;
            Ok(Confidentiality::mnpi(wid))
        }
        Some(EmbargoStatus::Released {
            wall_id,
            released_at_ns,
            ..
        }) => {
            if as_of_ns >= *released_at_ns {
                Ok(Confidentiality::public())
            } else {
                let wid = registry
                    .wall(wall_id)
                    .map_err(|_| DrillError::MnpiEmbargoed {
                        detail: "pre-release result references an unregistered MNPI wall"
                            .to_string(),
                    })?;
                Ok(Confidentiality::mnpi(wid))
            }
        }
    }
}

/// Evaluates the effective [`Confidentiality`] label of assay result `result_id` from its optional
/// [`ResultEmbargo`] at `as_of_ns` (`PO-CORE-5` fail-closed), refusing any mismatched
/// `embargo.result_id != result_id` so a released embargo for one result can never authorize
/// another.
///
/// # Errors
/// [`DrillError::MnpiEmbargoed`] if `embargo.result_id != result_id` or if an active/pre-release
/// `wall_id` is not registered in `registry` (fail-closed).
pub fn effective_result_label_for(
    result_id: &str,
    embargo: Option<&ResultEmbargo>,
    registry: &LabelRegistry,
    as_of_ns: i64,
) -> Result<Confidentiality, DrillError> {
    if let Some(e) = embargo
        && e.result_id != result_id
    {
        return Err(DrillError::MnpiEmbargoed {
            detail: format!(
                "embargo record does not match assay result '{result_id}' (fail-closed)"
            ),
        });
    }
    effective_result_label(embargo, registry, as_of_ns)
}

/// Returns `true` iff `embargo` authorizes public/unwalled visibility at `as_of_ns`.
#[must_use]
pub const fn is_publicly_released_at(embargo: Option<&ResultEmbargo>, as_of_ns: i64) -> bool {
    match embargo {
        Some(ResultEmbargo {
            state: EmbargoStatus::Released { released_at_ns, .. },
            ..
        }) => as_of_ns >= *released_at_ns,
        _ => false,
    }
}

/// Returns `true` iff `embargo` matches `result_id` AND authorizes public/unwalled visibility at
/// `as_of_ns` (prevents confused-deputy reuse of one result's release record on another result).
#[must_use]
pub fn is_result_publicly_released_at(
    result_id: &str,
    embargo: Option<&ResultEmbargo>,
    as_of_ns: i64,
) -> bool {
    match embargo {
        Some(ResultEmbargo {
            result_id: emb_id,
            state: EmbargoStatus::Released { released_at_ns, .. },
        }) => emb_id == result_id && as_of_ns >= *released_at_ns,
        _ => false,
    }
}

/// Projects `results` under `basis`, enforcing `PO-CORE-5` fail-closed non-interference.
///
/// For `Public` and `Unwalled`, the output depends strictly on results with a matching
/// [`EmbargoStatus::Released`] record at `released_at_ns <= as_of_ns`; adding, removing, or
/// mutating embargoed, mismatched, or unlabelled results changes NOTHING in the returned vector.
/// For `Walled`, visible embargoed/pre-release reads are logged to `access_log` (if supplied) so
/// per-wall insider rosters stay complete and hash-chained.
pub fn project_results_for_basis(
    results: &[AssayResult],
    embargoes: &BTreeMap<String, ResultEmbargo>,
    basis: ResultProjectionBasis<'_>,
    access_log: Option<&mut AccessLog>,
) -> Vec<AssayResult> {
    match basis {
        ResultProjectionBasis::Public { as_of_ns }
        | ResultProjectionBasis::Unwalled { as_of_ns } => results
            .iter()
            .filter(|r| {
                is_result_publicly_released_at(&r.result_id, embargoes.get(&r.result_id), as_of_ns)
            })
            .cloned()
            .collect(),
        ResultProjectionBasis::Walled {
            clearance,
            registry,
            as_of_ns,
        } => {
            let mut visible = Vec::new();
            let mut touched_walls = BTreeSet::new();
            let mut touched_ventures = BTreeSet::new();
            for r in results {
                let Ok(eff) = effective_result_label_for(
                    &r.result_id,
                    embargoes.get(&r.result_id),
                    registry,
                    as_of_ns,
                ) else {
                    // Fail-closed: mismatched result_id or unregistered wall is never visible.
                    continue;
                };
                if eff.leq(&clearance.clearance) {
                    for w in eff.walls() {
                        touched_walls.insert(w.as_str().to_string());
                    }
                    for v in eff.ventures() {
                        touched_ventures.insert(v.as_str().to_string());
                    }
                    visible.push(r.clone());
                }
            }
            if let Some(log) = access_log {
                log.record(
                    as_of_ns,
                    clearance,
                    AccessAction::Query,
                    format!("drill:results:visible={}", visible.len()),
                    touched_walls.into_iter().collect(),
                    touched_ventures.into_iter().collect(),
                    AccessDecision::Allowed,
                );
            }
            visible
        }
    }
}

/// Collects the live [`AssayResult`] records from authority-ledger `cell_id` as of
/// `committed_count` committed batches (`seq < committed_count`, `INV-016`), filtered through
/// `basis` against the live [`ResultEmbargo`] state as of that exact prefix (`PO-CORE-5`).
///
/// Results are returned sorted canonically by `result_id`. Refuses any stored record whose key id
/// disagrees with its decoded payload id (`DrillError::Corrupt`).
///
/// # Errors
/// [`StoreError::Ledger`] for an unknown cell, or [`StoreError::Record`] if any stored drill
/// record version fails canonical decoding or key/payload identity matching.
pub fn collect_ledger_results_as_of_seq(
    ledger: &L0Ledger,
    cell_id: &str,
    committed_count: u64,
    basis: ResultProjectionBasis<'_>,
    access_log: Option<&mut AccessLog>,
) -> Result<Vec<AssayResult>, StoreError> {
    let mut live_results: BTreeMap<String, AssayResult> = BTreeMap::new();
    let mut live_embargoes: BTreeMap<String, ResultEmbargo> = BTreeMap::new();

    for batch in ledger.batches(cell_id)? {
        if batch.seq >= committed_count {
            break;
        }
        for op in &batch.deltas {
            let Some((kind, id)) = parse_key(&op.key) else {
                continue;
            };
            match kind {
                RecordKind::AssayResult => {
                    let version = decode_version(&op.payload)?;
                    match version.record {
                        DrillRecord::AssayResult(r) if r.result_id == id => {
                            live_results.insert(id.to_string(), r);
                        }
                        _ => {
                            return Err(StoreError::Record(DrillError::Corrupt {
                                detail: format!(
                                    "key '{}' does not match decoded AssayResult id",
                                    op.key
                                ),
                            }));
                        }
                    }
                }
                RecordKind::ResultEmbargo => {
                    let version = decode_version(&op.payload)?;
                    match version.record {
                        DrillRecord::ResultEmbargo(e) if e.result_id == id => {
                            live_embargoes.insert(id.to_string(), e);
                        }
                        _ => {
                            return Err(StoreError::Record(DrillError::Corrupt {
                                detail: format!(
                                    "key '{}' does not match decoded ResultEmbargo id",
                                    op.key
                                ),
                            }));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let ordered: Vec<AssayResult> = live_results.into_values().collect();
    Ok(project_results_for_basis(
        &ordered,
        &live_embargoes,
        basis,
        access_log,
    ))
}

/// Collects the live [`AssayResult`] records from authority-ledger `cell_id` at its current head,
/// filtered through `basis` against the live [`ResultEmbargo`] state (`PO-CORE-5`).
///
/// Results are returned sorted canonically by `result_id`.
///
/// # Errors
/// [`StoreError::Ledger`] for an unknown cell, or [`StoreError::Record`] if any stored drill
/// record version fails canonical decoding or key/payload identity matching.
pub fn collect_ledger_results_for_basis(
    ledger: &L0Ledger,
    cell_id: &str,
    basis: ResultProjectionBasis<'_>,
    access_log: Option<&mut AccessLog>,
) -> Result<Vec<AssayResult>, StoreError> {
    let head_count = ledger.committed_count(cell_id)?;
    collect_ledger_results_as_of_seq(ledger, cell_id, head_count, basis, access_log)
}

/// Builds compositing inputs for `hole` and `analyte` on the **Public** basis at `as_of_ns`
/// (`PO-CORE-5`): filters `results` through [`ResultProjectionBasis::Public`] BEFORE invoking
/// [`sample_inputs`], guaranteeing embargoed, pre-release, and unlabelled results never enter
/// public-basis composites.
///
/// # Errors
/// Any [`DrillError`] raised by [`sample_inputs`] on the publicly released subset.
pub fn public_sample_inputs(
    hole: &str,
    intervals: &[Interval],
    samples: &[Sample],
    results: &[AssayResult],
    embargoes: &BTreeMap<String, ResultEmbargo>,
    analyte: &str,
    as_of_ns: i64,
) -> Result<Vec<Input>, DrillError> {
    let public_results = project_results_for_basis(
        results,
        embargoes,
        ResultProjectionBasis::Public { as_of_ns },
        None,
    );
    sample_inputs(hole, intervals, samples, &public_results, analyte)
}

/// Verifies a human-held `mnpi_release` capability macaroon and constructs the ledger
/// [`Change::Supersede`] transitioning an embargoed [`ResultEmbargo`] to
/// [`EmbargoStatus::Released`] (`BD-170`, plan §31.1, §30.4).
///
/// Refuses (`FMINE-REF-301`, exit 7) if:
/// - token verification or clearance compilation fails;
/// - the principal is not [`PrincipalKind::Human`] or lacks `Caveat::MnpiRelease`;
/// - the principal lacks clearance for the embargo's MNPI wall.
///
/// # Errors
/// [`DrillError::MnpiEmbargoed`] on authorization failure, or [`DrillError::Invalid`] if
/// `current_embargo` is already released or `public_ref`/`released_at_ns`/`reason` is invalid.
#[allow(clippy::too_many_arguments)]
pub fn prepare_embargo_release(
    keyring: &FmKeyRing,
    token: &Macaroon,
    registry: &LabelRegistry,
    current_embargo: &ResultEmbargo,
    public_ref: &str,
    released_at_ns: i64,
    now_ns: i64,
    reason: &str,
) -> Result<Change, DrillError> {
    prepare_embargo_release_logged(
        keyring,
        token,
        registry,
        current_embargo,
        public_ref,
        released_at_ns,
        now_ns,
        reason,
        None,
    )
}

/// Like [`prepare_embargo_release`], and when `access_log` is `Some`, records a hash-chained
/// [`AccessAction::PublicExport`] audit event (both `Allowed` and `Refused`) for the release act.
///
/// # Errors
/// As [`prepare_embargo_release`].
#[allow(clippy::too_many_arguments)]
pub fn prepare_embargo_release_logged(
    keyring: &FmKeyRing,
    token: &Macaroon,
    registry: &LabelRegistry,
    current_embargo: &ResultEmbargo,
    public_ref: &str,
    released_at_ns: i64,
    now_ns: i64,
    reason: &str,
    mut access_log: Option<&mut AccessLog>,
) -> Result<Change, DrillError> {
    let clearance = compile_clearance(keyring, token, registry, now_ns).map_err(|_| {
        DrillError::MnpiEmbargoed {
            detail: "embargo release refused: invalid or unauthorized clearance token".to_string(),
        }
    })?;
    let EmbargoStatus::Embargoed { wall_id, since_ns } = &current_embargo.state else {
        return Err(DrillError::invalid(
            "embargo.state",
            format!("result '{}' is already released", current_embargo.result_id),
        ));
    };
    if clearance.principal_kind != PrincipalKind::Human || !clearance.can_release_mnpi {
        if let Some(log) = access_log.as_deref_mut() {
            log.record(
                now_ns,
                &clearance,
                AccessAction::PublicExport,
                format!("release:{}", current_embargo.result_id),
                vec![wall_id.clone()],
                Vec::new(),
                AccessDecision::Refused(RefusalCode::MnpiWall301),
            );
        }
        return Err(DrillError::MnpiEmbargoed {
            detail: "embargo release requires a human principal holding mnpi_release capability"
                .to_string(),
        });
    }
    let wid = registry.wall(wall_id).map_err(|_| {
        if let Some(log) = access_log.as_deref_mut() {
            log.record(
                now_ns,
                &clearance,
                AccessAction::PublicExport,
                format!("release:{}", current_embargo.result_id),
                Vec::new(),
                Vec::new(),
                AccessDecision::Refused(RefusalCode::MnpiWall301),
            );
        }
        DrillError::MnpiEmbargoed {
            detail: "embargo release refused: wall is not registered".to_string(),
        }
    })?;
    if !Confidentiality::mnpi(wid).leq(&clearance.clearance) {
        if let Some(log) = access_log.as_deref_mut() {
            log.record(
                now_ns,
                &clearance,
                AccessAction::PublicExport,
                format!("release:{}", current_embargo.result_id),
                vec![wall_id.clone()],
                Vec::new(),
                AccessDecision::Refused(RefusalCode::MnpiWall301),
            );
        }
        return Err(DrillError::MnpiEmbargoed {
            detail: "embargo release refused: principal lacks clearance for this MNPI wall"
                .to_string(),
        });
    }
    if reason.trim().is_empty() {
        return Err(DrillError::invalid("correction", "must not be empty"));
    }
    let released = ResultEmbargo {
        result_id: current_embargo.result_id.clone(),
        state: EmbargoStatus::Released {
            wall_id: wall_id.clone(),
            since_ns: *since_ns,
            public_ref: public_ref.to_string(),
            released_at_ns,
            released_by_human_id: clearance.principal_id.clone(),
        },
    };
    let record = DrillRecord::ResultEmbargo(released);
    record.validate()?;
    if let Some(log) = access_log {
        log.record(
            now_ns,
            &clearance,
            AccessAction::PublicExport,
            format!("release:{}", current_embargo.result_id),
            vec![wall_id.clone()],
            Vec::new(),
            AccessDecision::Allowed,
        );
    }
    Ok(Change::Supersede {
        record,
        reason: reason.to_string(),
    })
}

/// Guards direct public export of one [`AssayResult`] (`PO-CORE-5`, `PO-SEC-2`), recording a
/// hash-chained [`AccessAction::PublicExport`] event in `access_log`.
///
/// - Publicly released results whose embargo record matches `result.result_id` and satisfies
///   `released_at_ns <= now_ns` export cleanly.
/// - Mismatched `embargo.result_id != result.result_id` unconditionally refuses (`FMINE-REF-301`,
///   exit 7).
/// - Embargoed, pre-release, or unlabelled results refuse with `FMINE-REF-301` (`exit 7`) unless
///   `clearance` belongs to a [`PrincipalKind::Human`] with `can_release_mnpi` AND full clearance
///   for the result's effective confidentiality label.
/// - Unauthorized refusals NEVER leak hidden MNPI wall names.
///
/// # Errors
/// [`DrillError::MnpiEmbargoed`] (`FMINE-REF-301`, exit 7) when export is not authorized.
pub fn export_result_public<'a>(
    result: &'a AssayResult,
    embargo: Option<&ResultEmbargo>,
    clearance: &CompiledClearance,
    registry: &LabelRegistry,
    now_ns: i64,
    access_log: &mut AccessLog,
) -> Result<&'a AssayResult, DrillError> {
    if let Some(e) = embargo
        && e.result_id != result.result_id
    {
        access_log.record(
            now_ns,
            clearance,
            AccessAction::PublicExport,
            &result.result_id,
            Vec::new(),
            Vec::new(),
            AccessDecision::Refused(RefusalCode::MnpiWall301),
        );
        return Err(DrillError::MnpiEmbargoed {
            detail: format!(
                "embargo record does not match assay result '{}' and cannot authorize public export",
                result.result_id
            ),
        });
    }
    if is_result_publicly_released_at(&result.result_id, embargo, now_ns) {
        access_log.record(
            now_ns,
            clearance,
            AccessAction::PublicExport,
            &result.result_id,
            Vec::new(),
            Vec::new(),
            AccessDecision::Allowed,
        );
        return Ok(result);
    }

    let eff = match effective_result_label_for(&result.result_id, embargo, registry, now_ns) {
        Ok(lbl) => lbl,
        Err(err) => {
            access_log.record(
                now_ns,
                clearance,
                AccessAction::PublicExport,
                &result.result_id,
                Vec::new(),
                Vec::new(),
                AccessDecision::Refused(RefusalCode::MnpiWall301),
            );
            return Err(err);
        }
    };
    let walls: Vec<String> = eff.walls().map(|w| w.as_str().to_string()).collect();

    if !eff.leq(&clearance.clearance)
        || clearance.principal_kind != PrincipalKind::Human
        || !clearance.can_release_mnpi
    {
        access_log.record(
            now_ns,
            clearance,
            AccessAction::PublicExport,
            &result.result_id,
            walls,
            Vec::new(),
            AccessDecision::Refused(RefusalCode::MnpiWall301),
        );
        return Err(DrillError::MnpiEmbargoed {
            detail: format!(
                "result '{}' is embargoed or unlabelled and cannot cross into public export",
                result.result_id
            ),
        });
    }

    access_log.record(
        now_ns,
        clearance,
        AccessAction::PublicExport,
        &result.result_id,
        walls,
        Vec::new(),
        AccessDecision::Allowed,
    );
    Ok(result)
}
