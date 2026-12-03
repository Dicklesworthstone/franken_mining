//! Determinism: BitwisePortable
//!
//! Public-lane M0 assurance report builder (`BD-072`, `BD-123`, `BD-124`, `BD-265`):
//! converts a verified [`PublicAssuranceReport`] (`fmine-public`) into a [`ReportSpec`] and
//! renders + self-verifies a deterministic plain-Markdown report carrying every verified workbook
//! anchor, the `M0AS` state-root certificate, checked summary `Claim` rows, `NO_CLAIM_BANNER`,
//! and all four `INV-002` authority flags unconditionally `false`.

use fmine_claim::render::ClaimRenderInput;
use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::anchor::SourceAnchor;
use fmine_core::hash::Digest32;
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, Refusal};
use fmine_public::{Lane, PublicAssuranceReport};

use crate::{
    RenderedReport, ReportAnchorRef, ReportCertificateRef, ReportClaimEntry, ReportSection,
    ReportSpec, render_report, verify_rendered_report,
};

/// Converts a verified [`PublicAssuranceReport`] (`fmine-public`) into a canonical [`ReportSpec`]
/// carrying every source workbook anchor, the `M0AS` state-root certificate, and checked summary
/// `Claim` rows (`BD-072`, `BD-123`).
pub fn build_m0_report_spec(report: &PublicAssuranceReport) -> Result<ReportSpec, Refusal> {
    let public = Confidentiality::public();
    let mut anchors: Vec<ReportAnchorRef> = Vec::with_capacity(report.sources.len().max(1));
    let mut primary_source_anchor: Option<SourceAnchor> = None;

    for (idx, src) in report.sources.iter().enumerate() {
        let sha = Digest32(src.workbook.sha256);
        let sha_hex = sha.to_hex();
        let locator = format!(
            "{}:{} ({} numeric cells, {} visible sheets)",
            src.quarter,
            src.kind.as_str(),
            src.census.numeric_cells,
            src.census.visible_sheets
        );
        if primary_source_anchor.is_none() {
            primary_source_anchor = Some(SourceAnchor::new(&src.file_name, sha.0, &locator));
        }
        anchors.push(ReportAnchorRef {
            label: src.file_name.clone(),
            anchor_id: format!("anc_{}_{:02}", src.quarter, idx + 1),
            sha256_hex: sha_hex,
            locator,
        });
    }
    let fallback_anchor = primary_source_anchor.unwrap_or_else(|| {
        SourceAnchor::new(
            format!("m0:{}:state_root", report.issuer),
            report.ledger_anchor.state_root.0,
            report.ledger_anchor.anchor_id().to_string(),
        )
    });
    if anchors.is_empty() {
        anchors.push(ReportAnchorRef {
            label: format!("m0-{}", report.issuer),
            anchor_id: report.ledger_anchor.anchor_id().to_string(),
            sha256_hex: report.ledger_anchor.state_root.to_hex(),
            locator: format!("lane:{}", report.lane.as_str()),
        });
    }

    let certificates = vec![ReportCertificateRef {
        label: "m0-public-assurance".to_string(),
        cert_id: report.ledger_anchor.anchor_id().to_string(),
        digest_hex: report.ledger_anchor.state_root.to_hex(),
        determinism_class: "Exact".to_string(),
    }];

    let mk_entry = |key: &str,
                    count: usize,
                    unit: &str,
                    state: KnowledgeState|
     -> Result<ReportClaimEntry, Refusal> {
        let val = count.to_string();
        let claim = Claim::new(
            key,
            val.clone(),
            &val,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            AdditivityClass::ExtensiveAdditive,
            EvidenceClass::Derived,
            EpistemicStatus::KnownKnown,
            state,
            public.clone(),
            Vec::new(),
            Vec::new(),
            vec![fallback_anchor.clone()],
        );
        ReportClaimEntry::from_claim(
            &ClaimRenderInput {
                claim: &claim,
                value_range_text: &val,
                unit,
                calibration_summary: None,
                flip_margin: None,
            },
            &public,
        )
    };

    let n_total = report.instances.len();
    let n_i = report.count_state("i");
    let n_ii = report.count_state("ii");
    let n_iii = report.count_state("iii");
    let n_iv = report.count_state("iv");
    let n_v = report.count_state("v");
    let n_np = report.count_state("np");

    let entries = vec![
        mk_entry(
            &format!("{}.m0.aisc_instances_total", report.issuer),
            n_total,
            "identity instances",
            KnowledgeState::Known,
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_i_consistent", report.issuer),
            n_i,
            "state (i) consistent",
            KnowledgeState::Known,
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_ii_explained", report.issuer),
            n_ii,
            "state (ii) explained",
            KnowledgeState::Known,
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_iii_discrepancy", report.issuer),
            n_iii,
            "state (iii) issuer discrepancies",
            if n_iii > 0 {
                KnowledgeState::Conflicted
            } else {
                KnowledgeState::Known
            },
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_iv_undecidable", report.issuer),
            n_iv,
            "state (iv) undecidable",
            if n_iv > 0 {
                KnowledgeState::Indeterminate
            } else {
                KnowledgeState::Known
            },
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_v_refused", report.issuer),
            n_v,
            "state (v) refused",
            KnowledgeState::Known,
        )?,
        mk_entry(
            &format!("{}.m0.aisc_not_published", report.issuer),
            n_np,
            "not-published (np)",
            KnowledgeState::Known,
        )?,
    ];

    let (lane_label, disclaimer) = match report.lane {
        Lane::Public => (
            "public".to_string(),
            "Built strictly from registered public filings; no affiliation with any issuer is implied."
                .to_string(),
        ),
        Lane::Synthetic => (
            "synthetic".to_string(),
            "Synthetic public-lane verification run; not real issuer data; not gate-eligible; no affiliation implied."
                .to_string(),
        ),
    };

    let subtitle = match &report.through {
        Some(bound) => format!(
            "Issuer '{}' through {} | Anchor {} | Gate-eligible: {}",
            report.issuer,
            bound,
            report.ledger_anchor.anchor_id(),
            report.gate_eligible()
        ),
        None => format!(
            "Issuer '{}' | Anchor {} | Gate-eligible: {}",
            report.issuer,
            report.ledger_anchor.anchor_id(),
            report.gate_eligible()
        ),
    };

    let notes = vec![
        format!("Verified sources: {} workbooks", report.sources.len()),
        format!(
            "Visible AISC tables: {}; relaxation-only checks: {}",
            report.aisc_tables,
            report.relaxation_only()
        ),
        format!(
            "Mine Stats ledger instances: {}; infeasible joint components: {}",
            report.mine_ledger.instances.len(),
            report.mine_ledger.infeasible.len()
        ),
    ];

    Ok(ReportSpec {
        title: format!("M0 Public-Lane Assurance Report ({})", report.issuer),
        subtitle: Some(subtitle),
        lane_label,
        issuer_disclaimer: Some(disclaimer),
        reader_clearance: public,
        anchors,
        certificates,
        sections: vec![ReportSection {
            heading: "Five-State Identity Ledger Summary".to_string(),
            summary: "Exact counts over visible AISC identity instances bound to verified source workbooks; consistency never proves an issuer assertion true.".to_string(),
            entries,
            notes,
        }],
    })
}

/// Builds, renders, and self-verifies an M0 public-lane Markdown report (`BD-072`, `BD-124`).
pub fn render_public_m0_report(report: &PublicAssuranceReport) -> Result<RenderedReport, Refusal> {
    let spec = build_m0_report_spec(report)?;
    let rendered = render_report(&spec)?;
    verify_rendered_report(&rendered)?;
    Ok(rendered)
}

/// Renders deterministic JSON payload combining `render_report_metadata_json` and escaped Markdown
/// for `fmine report public --json` (`BD-072`, `BD-123`).
#[must_use]
pub fn render_public_m0_payload_json(rendered: &RenderedReport) -> String {
    let meta = crate::render_report_metadata_json(rendered);
    let mut md = String::with_capacity(rendered.markdown.len() + 16);
    for ch in rendered.markdown.chars() {
        match ch {
            '"' => md.push_str("\\\""),
            '\\' => md.push_str("\\\\"),
            '\n' => md.push_str("\\n"),
            '\r' => md.push_str("\\r"),
            '\t' => md.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(md, "\\u{:04x}", c as u32);
            }
            c => md.push(c),
        }
    }
    format!(
        "{{\"schema\":\"fmine.report-public-m0.v1\",\"metadata\":{meta},\"markdown\":\"{md}\"}}"
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::{REPORT_NO_CLAIM_BANNER, render_report_metadata_json};
    use fmine_evidence::RefusalCode;
    use fmine_public::run_synthetic_assurance;

    #[test]
    fn synthetic_public_m0_report_renders_byte_identically_and_rejects_tamper() {
        let assurance = run_synthetic_assurance(&[]).expect("synthetic assurance");
        let r1 = render_public_m0_report(&assurance).expect("first render");
        let r2 = render_public_m0_report(&assurance).expect("second render");
        assert_eq!(r1.markdown, r2.markdown);
        assert_eq!(r1.markdown_sha256, r2.markdown_sha256);
        assert_eq!(r1.markdown_blake3, r2.markdown_blake3);
        assert_eq!(r1.canonical_inputs_digest, r2.canonical_inputs_digest);
        assert!(r1.markdown.contains(REPORT_NO_CLAIM_BANNER));
        assert!(
            r1.markdown
                .contains(&assurance.ledger_anchor.state_root.to_hex())
        );
        assert!(!r1.authority_flags.reserve_disclosure_claim());
        assert!(!r1.authority_flags.execution_authorized());
        assert!(!r1.authority_flags.geotechnical_signoff());
        assert!(!r1.authority_flags.regulatory_compliance_claim());

        let meta = render_report_metadata_json(&r1);
        assert!(meta.contains("\"reserve_disclosure_claim\":false"));

        // Planted negative: single-byte tamper must refuse with FMINE-REF-505.
        let mut tampered = r1;
        tampered.markdown.push(' ');
        let err = verify_rendered_report(&tampered).expect_err("tampered report must refuse");
        assert_eq!(err.code, RefusalCode::DigestMismatch505.spec().code);
    }
}
