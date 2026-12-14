//! `OB-LAB` (`BD-172`, plan §12.4, §26.7): every dispatched sample resolves to a received result or to a loss
//! declared with its QA/QC finding, so a missing sample is never silent.
//! Determinism: BitwisePortable (integer timestamps, ordered maps and strings).
//!
//! A [`LabBook`] folds a drill cell's committed batches, in sequence order, into `OB-LAB` obligations in an
//! `fmine_runtime` [`ObligationRegistry`], owned by the ingest region ([`OWNER`]):
//!
//! - a dispatch opens one obligation per sample it lists, at its dispatch time, and a correction that adds a
//!   sample opens one for that sample;
//! - the first result for a dispatched sample resolves its obligation at the result's receipt time, and results
//!   for further analytes of the same sample change nothing;
//! - a [`SampleLoss`] aborts it at the declaration time, with the finding as the reason.
//!
//! The commit-time law ([`crate::store::drill_law`]) keeps these consistent: a result or a loss names a sample
//! its dispatch lists, is not dated before the dispatch, and a correction cannot move it to another sample or
//! dispatch. A loss declared after the sample's result arrived, a result for a sample already declared lost, or a
//! second loss for the same sample is kept as a [`LabConflict`]; the obligation stays as it first closed.
//!
//! The registry's journal is the replay record: [`ObligationRegistry::replay`] of it, a fold of the same batches
//! from another copy of the log, or the same transitions written to a `DurableObligationRegistry` and reopened
//! all give the same obligations.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use fmine_evidence::{Refusal, RefusalCode};
use fmine_ledger::batch::{DeltaBatch, DeltaKind};
use fmine_runtime::obligations::{
    ObligationError, ObligationJournalEvent, ObligationKind, ObligationRegistry, ObligationState,
};
use fmine_runtime::region::RegionKind;

use crate::records::{DrillError, DrillRecord, RecordQuadTimestamp, SampleLoss, decode_version};
use crate::store::{KEY_PREFIX, parse_key};

/// Nanoseconds in one hour, used for deterministic `OB-LAB` turnaround SLA deadlines (`L-3`).
pub const NS_PER_HOUR: i64 = 3_600_000_000_000;

/// The region that owns lab obligations: closing it with one open is refused (`PO-BED-5`).
pub const OWNER: RegionKind = RegionKind::Ingest;

/// The obligation id of `sample_id` sent in `dispatch_id`. Ids hold no `/`, so it names one pair.
#[must_use]
pub fn obligation_id(dispatch_id: &str, sample_id: &str) -> String {
    format!("OB-LAB/{dispatch_id}/{sample_id}")
}

/// Records that disagree about how a dispatched sample ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LabConflict {
    /// A loss declared for a sample whose result had arrived.
    LossAfterResult {
        /// The dispatch.
        dispatch_id: String,
        /// The sample.
        sample_id: String,
        /// The loss declaration.
        loss_id: String,
    },
    /// A result for a sample already declared lost.
    ResultAfterLoss {
        /// The dispatch.
        dispatch_id: String,
        /// The sample.
        sample_id: String,
        /// The result.
        result_id: String,
    },
    /// A second loss declaration for the same sample.
    RepeatedLoss {
        /// The dispatch.
        dispatch_id: String,
        /// The sample.
        sample_id: String,
        /// The later declaration.
        loss_id: String,
    },
}

impl LabConflict {
    /// Returns `(dispatch_id, sample_id)` identifying the conflicted sample obligation.
    #[must_use]
    pub fn sample_key(&self) -> (&str, &str) {
        match self {
            Self::LossAfterResult {
                dispatch_id,
                sample_id,
                ..
            }
            | Self::ResultAfterLoss {
                dispatch_id,
                sample_id,
                ..
            }
            | Self::RepeatedLoss {
                dispatch_id,
                sample_id,
                ..
            } => (dispatch_id.as_str(), sample_id.as_str()),
        }
    }

    /// Structured `FMINE-REF-507` refusal for a contradictory terminal transition on a closed sample.
    #[must_use]
    pub fn to_refusal(&self) -> Refusal {
        Refusal::new(RefusalCode::FrozenRecordMutation507, self.to_string())
    }
}

impl fmt::Display for LabConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LossAfterResult {
                dispatch_id,
                sample_id,
                loss_id,
            } => write!(
                f,
                "OB-LAB conflict ({dispatch_id}/{sample_id}): loss '{loss_id}' declared after assay result already closed obligation"
            ),
            Self::ResultAfterLoss {
                dispatch_id,
                sample_id,
                result_id,
            } => write!(
                f,
                "OB-LAB conflict ({dispatch_id}/{sample_id}): assay result '{result_id}' arrived after sample was declared lost"
            ),
            Self::RepeatedLoss {
                dispatch_id,
                sample_id,
                loss_id,
            } => write!(
                f,
                "OB-LAB conflict ({dispatch_id}/{sample_id}): repeated loss '{loss_id}' on already closed sample obligation"
            ),
        }
    }
}

/// Pure, clock-free turnaround SLA status for an `OB-LAB` obligation (`L-3`, `NB-23.6`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObLabSlaStatus {
    /// Obligation is still open and within the declared turnaround SLA.
    OnTime {
        /// Nanoseconds remaining before deadline (`>= 0`).
        remaining_ns: i64,
    },
    /// Obligation is still open past its turnaround SLA deadline.
    Overdue {
        /// Nanoseconds elapsed past deadline (`> 0`).
        overdue_ns: i64,
    },
    /// Obligation is resolved or aborted with recorded closure timestamp.
    Closed {
        /// Elapsed turnaround time from dispatch to closure (`>= 0`).
        turnaround_ns: i64,
        /// `true` when closure occurred strictly after the turnaround SLA deadline.
        breached_sla: bool,
    },
    /// Obligation entered `Indeterminate` state and requires reconciliation.
    Indeterminate,
}

/// Pure transition emitted by `LabBook::apply_strict` for V/U persistence into `DurableObligationRegistry`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObLabTransition {
    /// Open an `OB-LAB` obligation when a sample is dispatched.
    Open { obligation_id: String, at_ns: i64 },
    /// Resolve an `OB-LAB` obligation when the first assay result arrives.
    Resolve {
        obligation_id: String,
        at_ns: i64,
        note: String,
    },
    /// Abort an `OB-LAB` obligation when sample loss is declared.
    Abort {
        obligation_id: String,
        at_ns: i64,
        reason: String,
    },
}

impl ObLabTransition {
    /// Converts this pure K1 transition into an `fmine-runtime` [`ObligationJournalEvent`] owned by [`OWNER`].
    #[must_use]
    pub fn to_journal_event(&self) -> ObligationJournalEvent {
        match self {
            Self::Open {
                obligation_id,
                at_ns,
            } => ObligationJournalEvent::Opened {
                obligation_id: obligation_id.clone(),
                kind: ObligationKind::ObLab,
                owner_region: OWNER,
                at_ns: *at_ns,
            },
            Self::Resolve {
                obligation_id,
                at_ns,
                note,
            } => ObligationJournalEvent::Resolved {
                obligation_id: obligation_id.clone(),
                at_ns: *at_ns,
                note: note.clone(),
            },
            Self::Abort {
                obligation_id,
                at_ns,
                reason,
            } => ObligationJournalEvent::Aborted {
                obligation_id: obligation_id.clone(),
                at_ns: *at_ns,
                reason: reason.clone(),
            },
        }
    }
}

/// Pure K1 `OB-LAB` deadline and conflict evaluation for one dispatched sample (`L-3`, `NB-23.6`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObLabEvaluation {
    /// Canonical obligation id (`OB-LAB/<dispatch_id>/<sample_id>`).
    pub obligation_id: String,
    /// Dispatch id.
    pub dispatch_id: String,
    /// Sample id.
    pub sample_id: String,
    /// Dispatch timestamp (ns since Unix epoch, UTC).
    pub opened_at_ns: i64,
    /// SLA deadline (`opened_at_ns + turnaround_sla_hours * NS_PER_HOUR`).
    pub deadline_ns: i64,
    /// Caller-supplied evaluation timestamp (zero ambient clock per `L-3`).
    pub as_of_ns: i64,
    /// Current lifecycle state in the registry.
    pub state: ObligationState,
    /// Turnaround SLA status as of `as_of_ns`.
    pub status: ObLabSlaStatus,
    /// Most recent pure transition recorded for this sample, if any.
    pub transition: Option<ObLabTransition>,
    /// Indexed `FMINE-REF-507` conflict refusal if contradictory loss/result sequences were seen.
    pub conflict: Option<Refusal>,
}

/// Pure, clock-free evaluation of a single dispatch stamp against a turnaround SLA (`L-3`, `NB-23.6`).
///
/// # Errors
/// [`LabError::InvalidSla`] (`FMINE-REF-109`) when `turnaround_sla_hours == 0`, deadline overflows `i64`,
/// `dispatch_stamp` has invalid temporal ordering, or `as_of_ns < dispatch_stamp.collection_time_ns`.
pub fn evaluate_ob_lab_turnaround(
    dispatch_stamp: &RecordQuadTimestamp,
    turnaround_sla_hours: u32,
    as_of_ns: i64,
) -> Result<ObLabSlaStatus, LabError> {
    if turnaround_sla_hours == 0 {
        return Err(LabError::InvalidSla {
            detail: "turnaround_sla_hours must be >= 1".to_string(),
        });
    }
    if dispatch_stamp.physical_valid_end_ns < dispatch_stamp.physical_valid_start_ns
        || dispatch_stamp.collection_time_ns < dispatch_stamp.physical_valid_start_ns
        || dispatch_stamp.availability_time_ns < dispatch_stamp.collection_time_ns
        || dispatch_stamp.record_time_ns < dispatch_stamp.collection_time_ns
    {
        return Err(LabError::InvalidSla {
            detail: "dispatch quad-temporal stamp violates monotonic ordering".to_string(),
        });
    }
    if as_of_ns < dispatch_stamp.collection_time_ns {
        return Err(LabError::InvalidSla {
            detail: format!(
                "as_of_ns {as_of_ns} precedes dispatch collection_time_ns {}",
                dispatch_stamp.collection_time_ns
            ),
        });
    }
    let sla_ns = i64::from(turnaround_sla_hours)
        .checked_mul(NS_PER_HOUR)
        .ok_or_else(|| LabError::InvalidSla {
            detail: "turnaround SLA nanoseconds overflow".to_string(),
        })?;
    let deadline_ns = dispatch_stamp
        .collection_time_ns
        .checked_add(sla_ns)
        .ok_or_else(|| LabError::InvalidSla {
            detail: "turnaround deadline timestamp overflow".to_string(),
        })?;
    if as_of_ns > deadline_ns {
        Ok(ObLabSlaStatus::Overdue {
            overdue_ns: as_of_ns.saturating_sub(deadline_ns),
        })
    } else {
        Ok(ObLabSlaStatus::OnTime {
            remaining_ns: deadline_ns.saturating_sub(as_of_ns),
        })
    }
}

/// A batch the book cannot take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LabError {
    /// A batch of another cell (`FMINE-REF-109`).
    WrongCell {
        /// The book's cell.
        expected: String,
        /// The batch's.
        actual: String,
    },
    /// A batch out of sequence order (`FMINE-REF-502`).
    OutOfOrder {
        /// The sequence the book needs next.
        expected_seq: u64,
        /// The sequence offered.
        seq: u64,
    },
    /// A drill payload that does not decode (its own code).
    Record(DrillError),
    /// An obligation transition the registry refuses, for example a result for a sample no recorded dispatch
    /// sent, which the law would have refused (`FMINE-REF-505`).
    Obligation(ObligationError),
    /// Contradictory loss-after-result, result-after-loss, or repeated-loss transition refused by the
    /// by-sample conflict index (`FMINE-REF-507`).
    ConflictRefused(LabConflict),
    /// Invalid turnaround SLA parameter or clock ordering (`FMINE-REF-109`).
    InvalidSla {
        /// What parameter failed validation.
        detail: String,
    },
}

impl LabError {
    /// The refusal this error stands for.
    #[must_use]
    pub fn to_refusal(&self) -> Refusal {
        match self {
            Self::WrongCell { .. } | Self::InvalidSla { .. } => {
                Refusal::new(RefusalCode::OutsidePhysicalDomain109, self.to_string())
            }
            Self::OutOfOrder { .. } => Refusal::new(RefusalCode::StaleAnchor502, self.to_string()),
            Self::Record(e) => e.to_refusal(),
            Self::Obligation(_) => Refusal::new(RefusalCode::DigestMismatch505, self.to_string()),
            Self::ConflictRefused(conflict) => conflict.to_refusal(),
        }
    }
}

impl fmt::Display for LabError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongCell { expected, actual } => {
                write!(
                    f,
                    "OB-LAB: a batch of cell '{actual}' offered to the book of '{expected}'"
                )
            }
            Self::OutOfOrder { expected_seq, seq } => {
                write!(
                    f,
                    "OB-LAB: batch {seq} offered, batch {expected_seq} is next"
                )
            }
            Self::Record(e) => write!(f, "OB-LAB: {e}"),
            Self::Obligation(e) => write!(f, "OB-LAB: {e}"),
            Self::ConflictRefused(conflict) => write!(f, "{conflict}"),
            Self::InvalidSla { detail } => write!(f, "OB-LAB SLA: {detail}"),
        }
    }
}

impl std::error::Error for LabError {}

impl From<ObligationError> for LabError {
    fn from(e: ObligationError) -> Self {
        Self::Obligation(e)
    }
}

/// The `OB-LAB` obligations of one drill cell, folded from its batches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LabBook {
    cell_id: Option<String>,
    applied: u64,
    registry: ObligationRegistry,
    conflicts: Vec<LabConflict>,
    conflicts_by_sample: BTreeMap<(String, String), Vec<LabConflict>>,
}

impl LabBook {
    /// A book with nothing applied.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The book of `batches`, a cell's committed batches from sequence 0 in order.
    ///
    /// # Errors
    /// As [`LabBook::apply`].
    pub fn from_batches<'a>(
        batches: impl IntoIterator<Item = &'a DeltaBatch>,
    ) -> Result<Self, LabError> {
        let mut book = Self::new();
        for batch in batches {
            book.apply(batch)?;
        }
        Ok(book)
    }

    /// Apply the cell's next batch.
    ///
    /// # Errors
    /// [`LabError::WrongCell`], [`LabError::OutOfOrder`], [`LabError::Record`] for a drill payload that does not
    /// decode, or [`LabError::Obligation`]. A batch that errs may have applied part of its transitions.
    pub fn apply(&mut self, batch: &DeltaBatch) -> Result<(), LabError> {
        match &self.cell_id {
            Some(cell) if *cell != batch.cell_id => {
                return Err(LabError::WrongCell {
                    expected: cell.clone(),
                    actual: batch.cell_id.clone(),
                });
            }
            _ => {}
        }
        if batch.seq != self.applied {
            return Err(LabError::OutOfOrder {
                expected_seq: self.applied,
                seq: batch.seq,
            });
        }
        // Keys sort dispatch < loss < result, so a dispatch opens before a result or loss in the same batch
        // closes it.
        for op in &batch.deltas {
            if !op.key.starts_with(KEY_PREFIX) || parse_key(&op.key).is_none() {
                continue;
            }
            let version = decode_version(&op.payload).map_err(LabError::Record)?;
            let first = op.kind == DeltaKind::Put;
            match &version.record {
                DrillRecord::Dispatch(d) => {
                    for sample_id in &d.sample_ids {
                        let id = obligation_id(&d.dispatch_id, sample_id);
                        if self.registry.get(&id).is_none() {
                            self.registry.open(
                                id,
                                ObligationKind::ObLab,
                                OWNER,
                                d.dispatched_at_ns,
                            )?;
                        }
                    }
                }
                DrillRecord::AssayResult(r) if first => {
                    let id = obligation_id(&r.dispatch_id, &r.sample_id);
                    match self.registry.get(&id).map(|o| o.state) {
                        Some(ObligationState::Resolved) => {}
                        Some(ObligationState::Aborted) => {
                            self.record_conflict(LabConflict::ResultAfterLoss {
                                dispatch_id: r.dispatch_id.clone(),
                                sample_id: r.sample_id.clone(),
                                result_id: r.result_id.clone(),
                            });
                        }
                        Some(ObligationState::Open) | None => self.registry.resolve(
                            &id,
                            r.received_at_ns,
                            format!("result '{}' received", r.result_id),
                        )?,
                        // origin/main resolved Indeterminate like Open; local records ResultAfterLoss.
                        Some(ObligationState::Indeterminate) => {
                            self.record_conflict(LabConflict::ResultAfterLoss {
                                dispatch_id: r.dispatch_id.clone(),
                                sample_id: r.sample_id.clone(),
                                result_id: r.result_id.clone(),
                            });
                        }
                    }
                }
                DrillRecord::SampleLoss(l) if first => self.declare_lost(l)?,
                _ => {}
            }
        }
        self.cell_id = Some(batch.cell_id.clone());
        self.applied += 1;
        Ok(())
    }

    fn declare_lost(&mut self, l: &SampleLoss) -> Result<(), LabError> {
        let id = obligation_id(&l.dispatch_id, &l.sample_id);
        let (dispatch_id, sample_id, loss_id) = (
            l.dispatch_id.clone(),
            l.sample_id.clone(),
            l.loss_id.clone(),
        );
        match self.registry.get(&id).map(|o| o.state) {
            Some(ObligationState::Resolved) => {
                self.record_conflict(LabConflict::LossAfterResult {
                    dispatch_id,
                    sample_id,
                    loss_id,
                });
            }
            Some(ObligationState::Aborted) => {
                self.record_conflict(LabConflict::RepeatedLoss {
                    dispatch_id,
                    sample_id,
                    loss_id,
                });
            }
            Some(ObligationState::Open) | None => self.registry.abort(
                &id,
                l.declared_at_ns,
                format!("declared lost ('{loss_id}'): {}", l.finding),
            )?,
            // origin/main aborted Indeterminate like Open; local records RepeatedLoss.
            Some(ObligationState::Indeterminate) => {
                self.record_conflict(LabConflict::RepeatedLoss {
                    dispatch_id,
                    sample_id,
                    loss_id,
                });
            }
        }
        Ok(())
    }

    fn record_conflict(&mut self, conflict: LabConflict) {
        let (dispatch_id, sample_id) = conflict.sample_key();
        self.conflicts_by_sample
            .entry((dispatch_id.to_string(), sample_id.to_string()))
            .or_default()
            .push(conflict.clone());
        self.conflicts.push(conflict);
    }

    /// Apply the cell's next batch atomically under strict conflict enforcement (`NB-23.6`),
    /// refusing any loss-after-result, result-after-loss, or repeated-loss contradiction via the
    /// by-sample index with [`LabError::ConflictRefused`] (`FMINE-REF-507`) before mutating state.
    ///
    /// Returns the pure [`ObLabTransition`]s emitted by the batch so V/U callers can persist them
    /// into a `DurableObligationRegistry` or `RotatingObligationStore`.
    pub fn apply_strict(&mut self, batch: &DeltaBatch) -> Result<Vec<ObLabTransition>, LabError> {
        let mut staged = self.clone();
        let before_conflicts = staged.conflicts.len();
        let before_events = staged.registry.journal().len();
        staged.apply(batch)?;
        if let Some(first_conflict) = staged.conflicts.get(before_conflicts) {
            return Err(LabError::ConflictRefused(first_conflict.clone()));
        }
        let transitions = staged.registry.journal()[before_events..]
            .iter()
            .filter_map(|event| match event {
                ObligationJournalEvent::Opened {
                    obligation_id,
                    at_ns,
                    ..
                } => Some(ObLabTransition::Open {
                    obligation_id: obligation_id.clone(),
                    at_ns: *at_ns,
                }),
                ObligationJournalEvent::Resolved {
                    obligation_id,
                    at_ns,
                    note,
                } => Some(ObLabTransition::Resolve {
                    obligation_id: obligation_id.clone(),
                    at_ns: *at_ns,
                    note: note.clone(),
                }),
                ObligationJournalEvent::Aborted {
                    obligation_id,
                    at_ns,
                    reason,
                } => Some(ObLabTransition::Abort {
                    obligation_id: obligation_id.clone(),
                    at_ns: *at_ns,
                    reason: reason.clone(),
                }),
                ObligationJournalEvent::Indeterminate { .. } => None,
            })
            .collect();
        *self = staged;
        Ok(transitions)
    }

    /// Conflicts indexed for `(dispatch_id, sample_id)`, in arrival order.
    #[must_use]
    pub fn conflicts_for(&self, dispatch_id: &str, sample_id: &str) -> &[LabConflict] {
        self.conflicts_by_sample
            .get(&(dispatch_id.to_string(), sample_id.to_string()))
            .map_or(&[], Vec::as_slice)
    }

    /// Returns the structured `FMINE-REF-507` refusal for the first indexed conflict on
    /// `(dispatch_id, sample_id)`, if any.
    #[must_use]
    pub fn conflict_refusal(&self, dispatch_id: &str, sample_id: &str) -> Option<Refusal> {
        self.conflicts_for(dispatch_id, sample_id)
            .first()
            .map(LabConflict::to_refusal)
    }

    /// Evaluates every tracked `OB-LAB` obligation against `turnaround_sla_hours` at caller-supplied
    /// `as_of_ns` (strictly pure & clock-free per `L-3`).
    pub fn evaluate_turnaround_sla(
        &self,
        turnaround_sla_hours: u32,
        as_of_ns: i64,
    ) -> Result<Vec<ObLabEvaluation>, LabError> {
        if turnaround_sla_hours == 0 {
            return Err(LabError::InvalidSla {
                detail: "turnaround_sla_hours must be >= 1".to_string(),
            });
        }
        let sla_ns = i64::from(turnaround_sla_hours)
            .checked_mul(NS_PER_HOUR)
            .ok_or_else(|| LabError::InvalidSla {
                detail: "turnaround SLA nanoseconds overflow".to_string(),
            })?;

        let mut obligation_ids: BTreeSet<String> = BTreeSet::new();
        let mut last_transition: BTreeMap<String, ObLabTransition> = BTreeMap::new();
        for ev in self.registry.journal() {
            match ev {
                ObligationJournalEvent::Opened {
                    obligation_id,
                    kind: ObligationKind::ObLab,
                    at_ns,
                    ..
                } => {
                    obligation_ids.insert(obligation_id.clone());
                    last_transition.insert(
                        obligation_id.clone(),
                        ObLabTransition::Open {
                            obligation_id: obligation_id.clone(),
                            at_ns: *at_ns,
                        },
                    );
                }
                ObligationJournalEvent::Resolved {
                    obligation_id,
                    at_ns,
                    note,
                } => {
                    last_transition.insert(
                        obligation_id.clone(),
                        ObLabTransition::Resolve {
                            obligation_id: obligation_id.clone(),
                            at_ns: *at_ns,
                            note: note.clone(),
                        },
                    );
                }
                ObligationJournalEvent::Aborted {
                    obligation_id,
                    at_ns,
                    reason,
                } => {
                    last_transition.insert(
                        obligation_id.clone(),
                        ObLabTransition::Abort {
                            obligation_id: obligation_id.clone(),
                            at_ns: *at_ns,
                            reason: reason.clone(),
                        },
                    );
                }
                _ => {}
            }
        }

        let mut evaluations = Vec::with_capacity(obligation_ids.len());
        for ob_id in obligation_ids {
            let Some(rec) = self.registry.get(&ob_id) else {
                continue;
            };
            let Some(rest) = ob_id.strip_prefix("OB-LAB/") else {
                continue;
            };
            let Some((dispatch_id, sample_id)) = rest.split_once('/') else {
                continue;
            };
            let deadline_ns =
                rec.opened_at_ns
                    .checked_add(sla_ns)
                    .ok_or_else(|| LabError::InvalidSla {
                        detail: format!("deadline overflow for '{ob_id}'"),
                    })?;
            let status = match rec.state {
                ObligationState::Open => {
                    if as_of_ns > deadline_ns {
                        ObLabSlaStatus::Overdue {
                            overdue_ns: as_of_ns.saturating_sub(deadline_ns),
                        }
                    } else {
                        ObLabSlaStatus::OnTime {
                            remaining_ns: deadline_ns.saturating_sub(as_of_ns),
                        }
                    }
                }
                ObligationState::Resolved | ObligationState::Aborted => {
                    let closed_at = rec.closed_at_ns.unwrap_or(rec.opened_at_ns);
                    let turnaround_ns = closed_at.saturating_sub(rec.opened_at_ns);
                    ObLabSlaStatus::Closed {
                        turnaround_ns,
                        breached_sla: closed_at > deadline_ns,
                    }
                }
                ObligationState::Indeterminate => ObLabSlaStatus::Indeterminate,
            };
            evaluations.push(ObLabEvaluation {
                obligation_id: ob_id.clone(),
                dispatch_id: dispatch_id.to_string(),
                sample_id: sample_id.to_string(),
                opened_at_ns: rec.opened_at_ns,
                deadline_ns,
                as_of_ns,
                state: rec.state,
                status,
                transition: last_transition.get(&ob_id).cloned(),
                conflict: self.conflict_refusal(dispatch_id, sample_id),
            });
        }
        Ok(evaluations)
    }

    /// Returns only currently open `OB-LAB` obligations whose turnaround SLA deadline has passed
    /// as of `as_of_ns`, in canonical obligation-id order.
    pub fn overdue_obligations(
        &self,
        turnaround_sla_hours: u32,
        as_of_ns: i64,
    ) -> Result<Vec<ObLabEvaluation>, LabError> {
        let all = self.evaluate_turnaround_sla(turnaround_sla_hours, as_of_ns)?;
        Ok(all
            .into_iter()
            .filter(|e| matches!(e.status, ObLabSlaStatus::Overdue { .. }))
            .collect())
    }

    /// Batches applied.
    #[must_use]
    pub const fn applied(&self) -> u64 {
        self.applied
    }

    /// The obligations.
    #[must_use]
    pub const fn registry(&self) -> &ObligationRegistry {
        &self.registry
    }

    /// The transitions, in order: the replay record.
    #[must_use]
    pub fn journal(&self) -> &[ObligationJournalEvent] {
        self.registry.journal()
    }

    /// Dispatched samples with neither a result nor a declared loss, as `(dispatch, sample)`, in id order.
    #[must_use]
    pub fn outstanding(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .registry
            .open_obligations()
            .into_iter()
            .filter_map(|o| {
                let rest = o.obligation_id.strip_prefix("OB-LAB/")?;
                let (dispatch, sample) = rest.split_once('/')?;
                Some((dispatch.to_string(), sample.to_string()))
            })
            .collect();
        out.sort();
        out
    }

    /// Records that disagree about how a sample ended, in the order they were met.
    #[must_use]
    pub fn conflicts(&self) -> &[LabConflict] {
        &self.conflicts
    }
}
