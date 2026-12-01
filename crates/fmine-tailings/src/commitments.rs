//! Determinism: BitwisePortable
//! Generalized `RequirementSet` beyond GISTM, `EsCommitment` register, `OB-COMMIT` obligation
//! engine, and guards `G-FREE-7`..`G-FREE-10` (`BD-301`, plan §18.2, §18.7, `E304`, `E331`,
//! `E332`, `E337`, `E338`, `RISK-29`).

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{KnowledgeState, Refusal, RefusalCode};

use crate::gistm::DocApproval;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Generalized requirement-set taxonomy beyond GISTM (`BD-301`, plan §18.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RequirementSetKind {
    Gistm,
    Esmp,
    PermitCondition,
    IfcPs,
    Ep4,
    LocalContentAgreement,
}

/// Exact document locator (`doc_no`, `revision`, `page`, `table_or_row`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocLocator {
    pub doc_no: String,
    pub revision: String,
    pub page: String,
    pub table_or_row: String,
}

/// Commitment language firmness (`BD-301`, §18.2, `G-FREE-10`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitmentFirmness {
    Will,
    Hedged { phrase: String },
    ToBeDefined,
}

/// Project phase ordering for `G-FREE-10` (`ToBeDefined` past phase start -> `Missing`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProjectPhase {
    Design = 0,
    Construction = 1,
    Operations = 2,
    Closure = 3,
}

/// One registered ESIA / permit / ESMP commitment (`EsCommitment`, `BD-301`, §18.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EsCommitment {
    pub commitment_id: String,
    pub set_kind: RequirementSetKind,
    pub locator: DocLocator,
    pub approval: DocApproval,
    pub verbatim_text: String,
    pub firmness: CommitmentFirmness,
    pub mitigated_impacts: Vec<String>,
    /// Stakeholder concern IDs this commitment responds to (`G-FREE-7`).
    pub responds_to_concerns: Vec<String>,
    pub owner_role: String,
    pub start_phase: ProjectPhase,
    /// True if this commitment monitors a parameter with a limit or receptor (`G-FREE-9`).
    pub has_monitored_limit_or_receptor: bool,
    /// Registered TARP/action trigger; `None` renders `"no TARP registered"`, NEVER `"compliant"`.
    pub registered_trigger: Option<String>,
    /// Due cadence in days for `OB-COMMIT` obligation generation (`None` if one-off).
    pub cadence_days: Option<u32>,
}

/// One recorded stakeholder concern (`G-FREE-7`, `E331`, `E332`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StakeholderConcern {
    pub concern_id: String,
    pub topic: String,
    pub source_locator: DocLocator,
    /// Explicit attested reason if deliberately not addressed (`None` requires a commitment!).
    pub attested_not_addressed_reason: Option<String>,
}

/// Ordinal rating level (1..=5) used for ESIA impact-significance matrix recomputation (`G-FREE-8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RatingLevel {
    Negligible = 1,
    Low = 2,
    Moderate = 3,
    High = 4,
    Critical = 5,
}

/// Reported ESIA impact significance row checked against the document's own rating matrix (`E337`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImpactSignificanceRow {
    pub impact_id: String,
    pub likelihood: RatingLevel,
    pub consequence: RatingLevel,
    pub reported_significance: RatingLevel,
    /// Fixed sign: positive vs adverse; a sign flip must be registered as a new Impact (`E338`).
    pub is_adverse: bool,
}

/// Input bundle for evaluating an ESIA/ESMP commitments register (`BD-301`, `G-FREE-7`..`G-FREE-10`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitmentsRegisterInput {
    pub site_id: String,
    pub current_phase: ProjectPhase,
    pub commitments: Vec<EsCommitment>,
    pub stakeholder_concerns: Vec<StakeholderConcern>,
    pub impact_rows: Vec<ImpactSignificanceRow>,
    /// Document's own `(likelihood, consequence) -> expected_significance` lookup table (`G-FREE-8`).
    pub rating_matrix: BTreeMap<(RatingLevel, RatingLevel), RatingLevel>,
}

/// One `OB-COMMIT` obligation or guard finding emitted by the commitments register (`BD-301`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitmentAuditFinding {
    pub guard: &'static str,
    pub target_id: String,
    pub state: KnowledgeState,
    pub detail: String,
}

/// Periodic `OB-COMMIT` obligation generated from a commitment with a due cadence (§18.2, §26).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObCommitObligation {
    pub obligation_id: String,
    pub commitment_id: String,
    pub owner_role: String,
    pub cadence_days: u32,
}

/// Full commitments-register audit report (`BD-301`, `G-FREE-7`..`G-FREE-10`, `INV-002`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitmentsRegisterReport {
    pub site_id: String,
    pub commitment_count: usize,
    pub concern_count: usize,
    pub obligations: Vec<ObCommitObligation>,
    pub findings: Vec<CommitmentAuditFinding>,
    pub g_free_7_unmapped_concerns: usize,
    pub g_free_8_matrix_conflicts: usize,
    pub g_free_9_missing_triggers: usize,
    pub g_free_10_overdue_tbd: usize,
    pub regulatory_compliance_claim: bool,
    pub execution_authorized: bool,
    pub digest_hex: String,
}

/// Evaluate an ESIA/ESMP `EsCommitment` register and enforce `G-FREE-7`, `G-FREE-8`, `G-FREE-9`,
/// `G-FREE-10`, and `RISK-29` `Draft` capping (`BD-301`).
pub fn evaluate_commitments_register(
    input: &CommitmentsRegisterInput,
) -> Result<CommitmentsRegisterReport, Refusal> {
    if input.site_id.trim().is_empty() {
        return Err(domain_err("commitments: site_id must be non-empty"));
    }

    let mut seen_commitments = BTreeSet::new();
    let mut addressed_concerns = BTreeSet::new();
    let mut obligations = Vec::new();
    let mut findings = Vec::new();
    let mut g7 = 0usize;
    let mut g8 = 0usize;
    let mut g9 = 0usize;
    let mut g10 = 0usize;

    for c in &input.commitments {
        if c.commitment_id.trim().is_empty() || !seen_commitments.insert(c.commitment_id.clone()) {
            return Err(domain_err(format!(
                "commitments: empty or duplicate commitment_id '{}'",
                c.commitment_id
            )));
        }
        for cid in &c.responds_to_concerns {
            addressed_concerns.insert(cid.clone());
        }
        // RISK-29: Draft source document caps at Stale.
        if c.approval == DocApproval::Draft {
            findings.push(CommitmentAuditFinding {
                guard: "RISK-29",
                target_id: c.commitment_id.clone(),
                state: KnowledgeState::Stale,
                detail: "commitment sourced from Draft document capped at Stale".to_string(),
            });
        }
        // G-FREE-9: monitored parameter with a limit/receptor and no trigger -> "no TARP registered".
        if c.has_monitored_limit_or_receptor
            && c.registered_trigger
                .as_deref()
                .is_none_or(|t| t.trim().is_empty())
        {
            g9 += 1;
            findings.push(CommitmentAuditFinding {
                guard: "G-FREE-9",
                target_id: c.commitment_id.clone(),
                state: KnowledgeState::Unknown,
                detail: "no TARP registered for monitored limit/receptor; never rendered compliant"
                    .to_string(),
            });
        }
        // G-FREE-10: ToBeDefined commitment past its phase start -> Missing (`Unknown`).
        if c.firmness == CommitmentFirmness::ToBeDefined && input.current_phase >= c.start_phase {
            g10 += 1;
            findings.push(CommitmentAuditFinding {
                guard: "G-FREE-10",
                target_id: c.commitment_id.clone(),
                state: KnowledgeState::Unknown,
                detail: format!(
                    "commitment firmness is ToBeDefined at/past start phase {:?}",
                    c.start_phase
                ),
            });
        }
        if let Some(days) = c.cadence_days {
            if days == 0 {
                return Err(domain_err("commitments: cadence_days must be > 0"));
            }
            let mut oe = Encoder::new_frame(*b"OBCM", 1);
            oe.put_str(&input.site_id);
            oe.put_str(&c.commitment_id);
            oe.put_u64(u64::from(days));
            let oh = blake3_hash(&oe.finish()).to_hex();
            obligations.push(ObCommitObligation {
                obligation_id: format!("OB-COMMIT-{}", &oh[..12]),
                commitment_id: c.commitment_id.clone(),
                owner_role: c.owner_role.clone(),
                cadence_days: days,
            });
        }
    }

    // G-FREE-7: every recorded stakeholder concern must map to a commitment or attested not_addressed.
    for concern in &input.stakeholder_concerns {
        if concern.concern_id.trim().is_empty() {
            return Err(domain_err("commitments: concern_id must be non-empty"));
        }
        let has_commitment = addressed_concerns.contains(&concern.concern_id);
        let has_attested_exclusion = concern
            .attested_not_addressed_reason
            .as_deref()
            .is_some_and(|r| !r.trim().is_empty());
        if !has_commitment && !has_attested_exclusion {
            g7 += 1;
            findings.push(CommitmentAuditFinding {
                guard: "G-FREE-7",
                target_id: concern.concern_id.clone(),
                state: KnowledgeState::Unknown,
                detail: format!(
                    "stakeholder concern '{}' ({}) has no responds_to commitment and no attested \
                     not_addressed reason (E331/E332)",
                    concern.concern_id, concern.topic
                ),
            });
        }
    }

    // G-FREE-8: recompute significance from the document's own rating matrix (E337).
    for row in &input.impact_rows {
        if row.impact_id.trim().is_empty() {
            return Err(domain_err("commitments: impact_id must be non-empty"));
        }
        if let Some(&expected) = input.rating_matrix.get(&(row.likelihood, row.consequence))
            && row.reported_significance != expected
        {
            g8 += 1;
            findings.push(CommitmentAuditFinding {
                guard: "G-FREE-8",
                target_id: row.impact_id.clone(),
                state: KnowledgeState::Conflicted,
                detail: format!(
                    "reported significance {:?} conflicts with matrix({:?}, {:?}) = {:?} (E337)",
                    row.reported_significance, row.likelihood, row.consequence, expected
                ),
            });
        }
    }

    let mut enc = Encoder::new_frame(*b"ESCM", 1);
    enc.put_str(&input.site_id);
    enc.put_u64(input.commitments.len() as u64);
    enc.put_u64(findings.len() as u64);
    enc.put_u64(obligations.len() as u64);
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(CommitmentsRegisterReport {
        site_id: input.site_id.clone(),
        commitment_count: input.commitments.len(),
        concern_count: input.stakeholder_concerns.len(),
        obligations,
        findings,
        g_free_7_unmapped_concerns: g7,
        g_free_8_matrix_conflicts: g8,
        g_free_9_missing_triggers: g9,
        g_free_10_overdue_tbd: g10,
        regulatory_compliance_claim: false,
        execution_authorized: false,
        digest_hex,
    })
}
