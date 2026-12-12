//! Source-located findings for the M0 executive report.
//! Determinism: BitwisePortable

use std::collections::BTreeMap;

use fmine_public::PublicAssuranceReport;
use fmine_public::aisc::{ExplanationBasis, IdentityInstance, IdentityState};
use fmine_public::mine_ledger::State;

use crate::{ReportSection, assure_markdown::text};

fn operand_locations(instance: &IdentityInstance) -> String {
    instance
        .operands
        .iter()
        .map(|operand| {
            let role = operand.role.as_str();
            if operand.file == instance.file && operand.sheet == instance.sheet {
                format!("{role} {}", operand.cell)
            } else {
                format!("{role} {}:{}!{}", operand.file, operand.sheet, operand.cell)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn append(sections: &mut Vec<ReportSection>, heading: &str, summary: &str, mut rows: Vec<String>) {
    if rows.is_empty() {
        return;
    }
    rows.sort();
    sections.push(ReportSection {
        heading: heading.into(),
        summary: summary.into(),
        entries: Vec::new(),
        notes: rows.iter().map(|row| text(row)).collect(),
    });
}

pub(super) fn sections(report: &PublicAssuranceReport) -> Vec<ReportSection> {
    let mut discrepancies = Vec::new();
    let mut explanations = Vec::new();
    let mut undecidable = Vec::new();
    let mut coverage = BTreeMap::<(&str, &str, &str, &str, String), Vec<String>>::new();
    for instance in &report.instances {
        let state = &instance.state;
        let at = format!("{}:{}!{}", instance.file, instance.sheet, instance.cell);
        let finding = format!(
            "{} / {} at {at}",
            instance.subject,
            instance.family.as_str()
        );
        match state {
            IdentityState::Consistent { .. } => {}
            IdentityState::Explained { rule, basis, .. } => {
                let review = match basis {
                    ExplanationBasis::Stated { .. } => "Issuer statement cited",
                    ExplanationBasis::Reconstructed => "OPEN for issuer confirmation of the reconstructed rule",
                };
                explanations.push(format!(
                    "{finding} — {}. Rule: {rule}. {}. Operands: {}. {review}.",
                    state.label(),
                    state.detail(),
                    operand_locations(instance)
                ));
            }
            IdentityState::IssuerDiscrepancy(cert) => discrepancies.push(format!(
                "OPEN — {finding} — {}. Component cells: {}. Alternate construction consistent: {}. \
                 Request a corrected reconciliation or an issuer explanation of this total and its component lines.",
                state.detail(),
                cert.line_cells.join(", "),
                cert.alternate_consistent
            )),
            IdentityState::Undecidable { why, missing_fact, closing_document } => {
                let request = closing_document.as_deref().unwrap_or("the issuer calculation supporting this rate");
                undecidable.push(format!(
                    "OPEN — {finding} — {}. Request {request} to establish {missing_fact}. Operands: {}.",
                    why.text(),
                    operand_locations(instance)
                ));
            }
            IdentityState::Refused { .. }
            | IdentityState::RefusedAt { .. }
            | IdentityState::NotPublished { .. } => {
                let mut reason = state.detail();
                if !matches!(state, IdentityState::NotPublished { .. }) {
                    reason.push_str(". OPEN pending a source schedule that resolves the refusal");
                }
                if let Some(status) = report.public_claims.all_zero_status(instance) {
                    use std::fmt::Write as _;
                    let _ = write!(
                        reason,
                        ". Registered status {} for {} ({})",
                        status.row.kind.as_str(),
                        status.period.code(),
                        status.row.evidence
                    );
                }
                let key = (
                    instance.file.as_str(),
                    instance.sheet.as_str(),
                    instance.subject.as_str(),
                    state.label(),
                    reason,
                );
                coverage.entry(key).or_default().push(format!(
                    "{} at {}",
                    instance.family.as_str(),
                    instance.cell
                ));
            }
        }
    }
    let mut sections = Vec::new();
    append(
        &mut sections,
        "AISC discrepancies",
        "Visible identities where the printed quantities disagree under the declared construction. Each workbook locator refers to the file digest in the source inventory.",
        discrepancies,
    );
    append(
        &mut sections,
        "AISC undecidable identities",
        "Each request identifies missing evidence. A requested document does not establish a resolution.",
        undecidable,
    );
    append(
        &mut sections,
        "AISC explained identities",
        "Each entry preserves the ledger’s distinction between a stated explanation and a registered reconstruction.",
        explanations,
    );
    let exclusions = coverage
        .into_iter()
        .map(|((file, sheet, subject, state, reason), mut cells)| {
            cells.sort();
            format!(
                "{file} / {sheet} / {subject} / {state} — {reason}. {}",
                cells.join(", ")
            )
        })
        .collect();
    append(
        &mut sections,
        "AISC refusals and unpublished identities",
        "Refusals and publication exclusions are grouped by workbook, sheet and subject. Each family and cell identifies a separate instance.",
        exclusions,
    );

    let mut omissions: Vec<_> = report
        .table_refusals
        .iter()
        .map(|table| {
            format!(
                "{}:{} — table refused. {}",
                table.file, table.sheet, table.reason
            )
        })
        .collect();
    omissions.extend(report.unregistered_headers.iter().map(|header| {
        format!(
            "{}:{}!{} — unregistered subject header {}",
            header.file, header.sheet, header.cell, header.header
        )
    }));
    append(
        &mut sections,
        "AISC extraction gaps",
        "These visible tables or headers could not be assessed. They are separate from counted identity instances.",
        omissions,
    );
    append(
        &mut sections,
        "Mine Stats discrepancies and open questions",
        "Visible Mine Stats discrepancies, undecidable identities and joint findings. The full assurance ledger lists refused and unpublished Mine Stats instances.",
        mine_findings(report),
    );
    sections
}

fn mine_findings(report: &PublicAssuranceReport) -> Vec<String> {
    let mut rows = Vec::new();
    for instance in &report.mine_ledger.instances {
        let finding = match &instance.state {
            State::Discrepancy => {
                "OPEN — request an issuer reconciliation of the conflicting printed operands".into()
            }
            State::Unresolved(need) => format!(
                "OPEN — request a supporting calculation for {}",
                need.code()
            ),
            _ => continue,
        };
        let operands = instance
            .cells
            .iter()
            .map(|cell| cell.as_deref().unwrap_or("(absent row)"))
            .collect::<Vec<_>>()
            .join(", ");
        rows.push(format!(
            "{} / {} / {} / {} / {} at {} — {finding}. Operands: {operands}.",
            instance.subject,
            instance.field,
            instance.period.code(),
            instance.group.as_str(),
            instance.family.as_str(),
            instance.anchor
        ));
    }
    for component in &report.mine_ledger.infeasible {
        let scope = if component.joint_only {
            "each identity is feasible on its own"
        } else {
            "the component also contains an individually infeasible identity"
        };
        rows.push(format!(
            "OPEN — Joint conflict {} — {scope}. Request an issuer reconciliation across the connected identities. Component cells: {}.",
            component.id,
            component.cells.join(", ")
        ));
    }
    for (at, reason) in &report.mine_ledger.indeterminate {
        rows.push(format!("OPEN — Joint assessment unresolved at {at} — {reason}. Review the source schedule and calculation limits."));
    }
    rows
}
