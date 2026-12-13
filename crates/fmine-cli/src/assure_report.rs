//! Thin CLI facade delegating readable M0 public-ledger Markdown rendering to
//! [`fmine_report::assure_markdown`] while keeping consolidation and packet assembly in-crate
//! (`BD-072`).
//! Determinism: Exact

use fmine_evidence::Refusal;
use fmine_public::PublicAssuranceReport;

use crate::packet;

#[path = "assure_report/consolidation.rs"]
pub(super) mod consolidation;

#[allow(unused_imports)]
pub(super) use fmine_report::assure_markdown::{cross_vintage, row, subtotal_members, table, text};

pub(super) fn consolidation_json(report: &PublicAssuranceReport) -> String {
    consolidation::assess(report).to_json()
}

/// Typed comparison outputs, including their input Claim parents, for issued-output recall.
pub(super) fn consolidation_claims(
    report: &PublicAssuranceReport,
) -> Vec<fmine_claim::Claim<fmine_metrics::consolidation::Comparison>> {
    consolidation::assess(report).into_claims()
}

/// Render existing assessed values and packet evidence, without altering the report or its certificate.
pub(super) fn markdown(report: &PublicAssuranceReport) -> Result<String, Refusal> {
    markdown_and_packets(report).map(|(text, _)| text)
}

pub(super) fn markdown_and_packets(
    report: &PublicAssuranceReport,
) -> Result<(String, Vec<packet::ChallengePacket>), Refusal> {
    fmine_public::citation::validate_report(report)?;
    let packets = packet::packets_from_report(report)?;
    let packet_markdowns: Vec<String> = packets.iter().map(|p| p.to_markdown()).collect();
    let text = fmine_report::assure_markdown::render_markdown(
        report,
        &consolidation::assess(report).markdown(),
        packet::NO_AFFILIATION,
        &packet_markdowns,
    );
    Ok((text, packets))
}
