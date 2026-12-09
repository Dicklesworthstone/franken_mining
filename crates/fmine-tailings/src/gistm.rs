//! Determinism: BitwisePortable
//! GISTM facility × requirement evidence matrix (`BD-247`, `GATE-FREE-01`, `BD-302`, `RISK-29`,
//! `INV-002`, plan §18.2).

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{KnowledgeState, Refusal, RefusalCode};
use fmine_units::{Neutral, Qty};

/// Standard count of Global Industry Standard on Tailings Management (GISTM 2020) requirements.
pub const GISTM_REQUIREMENT_COUNT: usize = 77;

/// `GATE-FREE-01` target minimum resolved-cell share (`>= 95%`).
pub const GATE_FREE_01_MIN_RESOLVED_RATIO: f64 = 0.95;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// GISTM consequence classification; `None` is explicitly allowed for facilities not yet classified
/// or non-dam disposal methods (`BD-302`, plan §18.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConsequenceClass {
    Low,
    Significant,
    High,
    VeryHigh,
    Extreme,
}

/// Document approval status (`RISK-29`): a `Draft` document can NEVER promote a GISTM matrix cell
/// to `KnowledgeState::Known` / current conformance evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocApproval {
    Draft,
    Approved,
}

/// Tailings facility registered in the GISTM evidence matrix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacilityProfile {
    pub facility_id: String,
    pub site_id: String,
    /// Nullable consequence class (`None` stays explicitly unpopulated rather than guessed).
    pub consequence_class: Option<ConsequenceClass>,
    /// True if facility is not yet constructed (`OPEN-FREE-4`: attested design-stage state).
    pub not_constructed_design_stage: bool,
}

/// Submitted evidence for one `(facility_id, requirement_id)` cell in the GISTM matrix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GistmCellEvidence {
    pub facility_id: String,
    /// Requirement index `1..=77` (or custom requirement set index >= 1).
    pub requirement_number: u16,
    pub document_ref: Option<String>,
    pub approval: DocApproval,
    /// True if multiple submitted sources contradict each other on this requirement.
    pub has_source_conflict: bool,
    /// True if the cited evidence is past its registered freshness/review window.
    pub is_stale: bool,
    /// True if facility-level attestation declares the requirement non-applicable (e.g. design stage).
    pub attested_not_applicable: bool,
}

/// Input bundle for assembling a company's GISTM facility × requirement evidence matrix (`BD-247`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GistmMatrixInput {
    pub company_id: String,
    /// Total requirements in the matrix (normally `77` for GISTM).
    pub requirement_count: u16,
    pub facilities: Vec<FacilityProfile>,
    pub cells: Vec<GistmCellEvidence>,
}

/// One resolved cell in the GISTM facility × requirement matrix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GistmResolvedCell {
    pub facility_id: String,
    pub requirement_number: u16,
    pub knowledge_state: KnowledgeState,
    pub draft_capped: bool,
    pub note: String,
}

/// Assembled GISTM facility × requirement evidence matrix (`GATE-FREE-01`).
#[derive(Debug, Clone, PartialEq)]
pub struct GistmMatrixReport {
    pub company_id: String,
    pub facility_count: usize,
    pub requirement_count: u16,
    pub total_cells: usize,
    pub resolved_cells: usize,
    pub unresolved_cells: usize,
    pub draft_capped_cells: usize,
    pub resolved_ratio: Qty<Neutral>,
    pub meets_gate_free_01_resolution_bar: bool,
    pub cells: Vec<GistmResolvedCell>,
    /// Permanently `false` (`INV-002`): FrankenMining assembles evidence, never asserts compliance.
    pub regulatory_compliance_claim: bool,
    pub geotechnical_signoff: bool,
    pub digest_hex: String,
}

/// Assemble and audit the GISTM facility × requirement matrix (`BD-247`, `GATE-FREE-01`, `RISK-29`).
pub fn evaluate_gistm_matrix(input: &GistmMatrixInput) -> Result<GistmMatrixReport, Refusal> {
    if input.company_id.trim().is_empty() {
        return Err(domain_err("GISTM matrix: company_id must be non-empty"));
    }
    if input.requirement_count == 0 || input.requirement_count > 500 {
        return Err(domain_err(
            "GISTM matrix: requirement_count must lie in 1..=500",
        ));
    }
    if input.facilities.is_empty() {
        return Err(domain_err(
            "GISTM matrix: at least one facility must be registered",
        ));
    }

    let mut facility_ids = BTreeSet::new();
    for f in &input.facilities {
        if f.facility_id.trim().is_empty() || !facility_ids.insert(f.facility_id.clone()) {
            return Err(domain_err(format!(
                "GISTM matrix: empty or duplicate facility_id '{}'",
                f.facility_id
            )));
        }
    }

    let mut evidence_map: BTreeMap<(String, u16), &GistmCellEvidence> = BTreeMap::new();
    for cell in &input.cells {
        if !facility_ids.contains(&cell.facility_id) {
            return Err(domain_err(format!(
                "GISTM matrix: cell references unknown facility '{}'",
                cell.facility_id
            )));
        }
        if cell.requirement_number == 0 || cell.requirement_number > input.requirement_count {
            return Err(domain_err(format!(
                "GISTM matrix: requirement_number {} outside 1..={}",
                cell.requirement_number, input.requirement_count
            )));
        }
        let key = (cell.facility_id.clone(), cell.requirement_number);
        if evidence_map.insert(key, cell).is_some() {
            return Err(domain_err(format!(
                "GISTM matrix: duplicate evidence entry for ({}, R{})",
                cell.facility_id, cell.requirement_number
            )));
        }
    }

    let mut resolved =
        Vec::with_capacity(facility_ids.len() * usize::from(input.requirement_count));
    let mut resolved_cells = 0usize;
    let mut unresolved_cells = 0usize;
    let mut draft_capped_cells = 0usize;

    for fid in &facility_ids {
        for req in 1..=input.requirement_count {
            let (state, draft_capped, note) = match evidence_map.get(&(fid.clone(), req)) {
                None => {
                    unresolved_cells += 1;
                    (
                        KnowledgeState::Unknown,
                        false,
                        "no evidence row supplied".to_string(),
                    )
                }
                Some(ev) => {
                    let has_doc = ev
                        .document_ref
                        .as_deref()
                        .is_some_and(|d| !d.trim().is_empty());
                    if ev.has_source_conflict {
                        resolved_cells += 1;
                        (
                            KnowledgeState::Conflicted,
                            false,
                            "conflicting source documents".to_string(),
                        )
                    } else if !has_doc && !ev.attested_not_applicable {
                        unresolved_cells += 1;
                        (
                            KnowledgeState::Unknown,
                            false,
                            "missing cited document".to_string(),
                        )
                    } else if ev.approval == DocApproval::Draft {
                        // RISK-29: unapproved/Draft source NEVER promotes to Known; capped at Stale.
                        resolved_cells += 1;
                        draft_capped_cells += 1;
                        (
                            KnowledgeState::Stale,
                            true,
                            "draft document capped at Stale pending approval (RISK-29)".to_string(),
                        )
                    } else if ev.is_stale {
                        resolved_cells += 1;
                        (
                            KnowledgeState::Stale,
                            false,
                            "cited document past review freshness bound".to_string(),
                        )
                    } else if ev.attested_not_applicable {
                        resolved_cells += 1;
                        (
                            KnowledgeState::Known,
                            false,
                            "attested not-applicable at current facility stage".to_string(),
                        )
                    } else {
                        resolved_cells += 1;
                        (
                            KnowledgeState::Known,
                            false,
                            "approved document citation recorded".to_string(),
                        )
                    }
                }
            };
            resolved.push(GistmResolvedCell {
                facility_id: fid.clone(),
                requirement_number: req,
                knowledge_state: state,
                draft_capped,
                note,
            });
        }
    }

    let total_cells = resolved.len();
    let resolved_ratio = (resolved_cells as f64) / (total_cells as f64);
    let meets_gate_free_01_resolution_bar = resolved_ratio >= GATE_FREE_01_MIN_RESOLVED_RATIO;

    let mut enc = Encoder::new_frame(*b"GSTM", 1);
    enc.put_str(&input.company_id);
    enc.put_u64(total_cells as u64);
    enc.put_u64(resolved_cells as u64);
    enc.put_u64(draft_capped_cells as u64);
    for c in &resolved {
        enc.put_str(&c.facility_id);
        enc.put_u64(u64::from(c.requirement_number));
        enc.put_u8(u8::from(c.draft_capped));
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(GistmMatrixReport {
        company_id: input.company_id.clone(),
        facility_count: facility_ids.len(),
        requirement_count: input.requirement_count,
        total_cells,
        resolved_cells,
        unresolved_cells,
        draft_capped_cells,
        resolved_ratio: Qty::new(resolved_ratio),
        meets_gate_free_01_resolution_bar,
        cells: resolved,
        regulatory_compliance_claim: false,
        geotechnical_signoff: false,
        digest_hex,
    })
}
