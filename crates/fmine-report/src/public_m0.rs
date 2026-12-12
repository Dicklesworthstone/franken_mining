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

mod findings;

/// Converts a verified [`PublicAssuranceReport`] (`fmine-public`) into a canonical [`ReportSpec`]
/// carrying every source workbook anchor, the `M0AS` state-root certificate, and checked summary
/// `Claim` rows (`BD-072`, `BD-123`).
pub fn build_m0_report_spec(report: &PublicAssuranceReport) -> Result<ReportSpec, Refusal> {
    let public = Confidentiality::public();
    let mut anchors: Vec<ReportAnchorRef> = Vec::with_capacity(report.sources.len().max(1));
    let mut source_anchors: Vec<SourceAnchor> = Vec::with_capacity(report.sources.len().max(1));

    for src in &report.sources {
        let sha = Digest32(src.workbook.sha256);
        let sha_hex = sha.to_hex();
        let locator = format!(
            "{}:{} ({} numeric cells, {} visible sheets)",
            src.quarter,
            src.kind.as_str(),
            src.census.numeric_cells,
            src.census.visible_sheets
        );
        // Content-derived anchor_id keeps rendered Markdown and claim_ids invariant to input order.
        let anchor_id = format!(
            "anc_{}_{}_{}",
            src.quarter,
            src.kind.as_str(),
            &sha_hex[..12]
        );
        source_anchors.push(SourceAnchor::new(&src.file_name, sha.0, &locator));
        anchors.push(ReportAnchorRef {
            label: src.file_name.clone(),
            anchor_id,
            sha256_hex: sha_hex,
            locator,
        });
    }
    source_anchors.sort();
    source_anchors.dedup();
    anchors.sort_by(|a, b| {
        (&a.anchor_id, &a.sha256_hex, &a.label, &a.locator).cmp(&(
            &b.anchor_id,
            &b.sha256_hex,
            &b.label,
            &b.locator,
        ))
    });
    anchors.dedup();
    if source_anchors.is_empty() {
        source_anchors.push(SourceAnchor::new(
            format!("m0:{}:state_root", report.issuer),
            report.ledger_anchor.state_root.0,
            report.ledger_anchor.anchor_id().to_string(),
        ));
    }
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

    // Summary ledger counts are exact derived integers (KnowledgeState::Known), so
    // G-EXEC never suppresses discrepancy or undecidable counts from executive or evidence tables.
    let mk_entry = |key: &str, count: usize, unit: &str| -> Result<ReportClaimEntry, Refusal> {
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
            KnowledgeState::Known,
            public.clone(),
            Vec::new(),
            Vec::new(),
            source_anchors.clone(),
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
            &format!("{}.m0.workbooks", report.issuer),
            report.sources.len(),
            "selected workbooks checked by digest",
        )?,
        mk_entry(
            &format!("{}.m0.mine_stats_instances", report.issuer),
            report.mine_ledger.instances.len(),
            "Mine Stats identity instances",
        )?,
        mk_entry(
            &format!("{}.m0.hidden_aisc_instances", report.issuer),
            report.hidden_scope.instances.len(),
            "hidden AISC identities excluded from the visible tally",
        )?,
        mk_entry(
            &format!("{}.m0.aisc_instances_total", report.issuer),
            n_total,
            "identity instances",
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_i_consistent", report.issuer),
            n_i,
            "state (i) consistent",
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_ii_explained", report.issuer),
            n_ii,
            "state (ii) explained",
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_iii_discrepancy", report.issuer),
            n_iii,
            "state (iii) issuer discrepancies",
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_iv_undecidable", report.issuer),
            n_iv,
            "state (iv) undecidable",
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_v_refused", report.issuer),
            n_v,
            "state (v) refused",
        )?,
        mk_entry(
            &format!("{}.m0.aisc_not_published", report.issuer),
            n_np,
            "not-published (np)",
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
            "Issuer '{}' through {} | Anchor {} | Public input lane = {} | No gate verdict",
            report.issuer,
            bound,
            report.ledger_anchor.anchor_id(),
            report.gate_eligible()
        ),
        None => format!(
            "Issuer '{}' | Anchor {} | Public input lane = {} | No gate verdict",
            report.issuer,
            report.ledger_anchor.anchor_id(),
            report.gate_eligible()
        ),
    };

    let mut notes = vec![
        "Workbook digests establish which files were read. Independent extraction checks and filed-page review are separate. This summary grants no approval for reserve disclosure or operating cut-offs.".to_owned(),
        format!("Verified sources: {} workbooks", report.sources.len()),
        format!(
            "Five-state ledger tally: (i) consistent={n_i}, (ii) explained={n_ii}, (iii) issuer discrepancies={n_iii}, (iv) undecidable={n_iv}, (v) refused={n_v}, not-published={n_np}"
        ),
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
    if let Some(row) = report
        .instances
        .iter()
        .filter(|row| !matches!(row.state.code(), "i" | "ii"))
        .min_by_key(|row| {
            (
                &row.file,
                &row.sheet,
                &row.cell,
                row.family.as_str(),
                row.state.code(),
            )
        })
    {
        notes.push(format!(
            "First visible AISC identity needing review is {}:{}!{} ({}, state {}).",
            crate::assure_markdown::text(&row.file),
            crate::assure_markdown::text(&row.sheet),
            crate::assure_markdown::text(&row.cell),
            row.family.as_str(),
            row.state.code()
        ));
    }
    if n_iii > 0 || n_iv > 0 || n_v > 0 {
        notes.push(format!(
            "Attention: {n_iii} state (iii) issuer discrepancy instance(s), {n_iv} state (iv) undecidable instance(s), and {n_v} state (v) refused instance(s) remain visible above and are never suppressed or excluded."
        ));
    }

    let mut sections = vec![ReportSection {
        heading: "Five-State Identity Ledger Summary".to_string(),
        summary: "Exact counts over visible AISC identity instances bound to verified source workbooks; consistency never proves an issuer assertion true.".to_string(),
        entries,
        notes,
    }];
    sections.extend(findings::sections(report));
    Ok(ReportSpec {
        title: format!("M0 Public-Lane Assurance Report ({})", report.issuer),
        subtitle: Some(subtitle),
        lane_label,
        issuer_disclaimer: Some(disclaimer),
        reader_clearance: public,
        anchors,
        certificates,
        sections,
    })
}

/// Builds, renders, and self-verifies an M0 public-lane Markdown report (`BD-072`, `BD-124`).
pub fn render_public_m0_report(report: &PublicAssuranceReport) -> Result<RenderedReport, Refusal> {
    render_public_m0_report_with_figures(report, Vec::new(), Vec::new())
}

/// Renders the assurance report with the checked quotations and citations of the same run.
pub fn render_public_m0_report_with_figures(
    report: &PublicAssuranceReport,
    entries: Vec<ReportClaimEntry>,
    anchors: Vec<ReportAnchorRef>,
) -> Result<RenderedReport, Refusal> {
    let mut spec = build_m0_report_spec(report)?;
    if entries.is_empty() {
        if let Some(summary) = spec.sections.first_mut() {
            summary
                .notes
                .push("This summary includes no filed company quotations.".into());
        }
    } else {
        spec.anchors.extend(anchors);
        spec.sections.push(ReportSection {
            heading: "Filed company figures".into(),
            summary: "Issuer quotations with their filed periods and reporting bases.".into(),
            entries,
            notes: Vec::new(),
        });
    }
    let rendered = render_report(&spec)?;
    verify_rendered_report(&rendered)?;
    Ok(rendered)
}

/// Renders the metadata and Markdown for `fmine report public --json` (`BD-072`, `BD-123`).
#[must_use]
pub fn render_public_m0_payload_json(rendered: &RenderedReport) -> String {
    render_public_m0_payload_json_with_figures(rendered, None)
}

/// Includes the same canonical company-figures JSON array already bound to the assurance root.
#[must_use]
pub fn render_public_m0_payload_json_with_figures(
    rendered: &RenderedReport,
    company_figures_json: Option<&str>,
) -> String {
    let meta = crate::render_report_metadata_json(rendered);
    let md = crate::escape_json_str(&rendered.markdown);
    let mut payload = format!(
        "{{\"schema\":\"fmine.report-public-m0.v1\",\"metadata\":{meta},\"markdown\":\"{md}\""
    );
    if let Some(figures) = company_figures_json {
        payload.push_str(",\"company_figures\":");
        payload.push_str(figures);
    }
    payload.push('}');
    payload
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
        let n_iii = assurance.count_state("iii");
        let n_iv = assurance.count_state("iv");
        assert!(
            n_iii > 0 && n_iv > 0,
            "synthetic fixture must exercise state (iii) and (iv) counts"
        );

        let r1 = render_public_m0_report(&assurance).expect("first render");
        let r2 = render_public_m0_report(&assurance).expect("second render");
        assert_eq!(r1.markdown, r2.markdown);
        assert!(r1.markdown.contains("Public input lane = false"));
        assert!(r1.markdown.contains("No gate verdict"));
        assert!(
            r1.markdown
                .contains("First visible AISC identity needing review")
        );
        assert!(r1.markdown.contains("hidden AISC identities excluded"));
        assert!(!r1.markdown.contains("Filed company figures"));
        assert!(!render_public_m0_payload_json(&r1).contains("company_figures"));
        assert_eq!(r1.markdown_sha256, r2.markdown_sha256);
        assert_eq!(r1.markdown_blake3, r2.markdown_blake3);
        assert_eq!(r1.canonical_inputs_digest, r2.canonical_inputs_digest);
        assert_eq!(
            r1.suppressed_claim_count, 0,
            "exact ledger count Claims must never be G-EXEC suppressed: {}",
            r1.markdown
        );
        assert!(
            !r1.markdown.contains("numeric value is suppressed"),
            "discrepancy and undecidable counts must remain visible: {}",
            r1.markdown
        );
        assert!(
            r1.markdown
                .contains(&format!("{n_iii} state (iii) issuer discrepancies")),
            "{}",
            r1.markdown
        );
        assert!(
            r1.markdown
                .contains(&format!("{n_iv} state (iv) undecidable")),
            "{}",
            r1.markdown
        );
        assert!(r1.markdown.contains(REPORT_NO_CLAIM_BANNER));
        assert!(
            r1.markdown
                .contains(&assurance.ledger_anchor.state_root.to_hex())
        );
        assert!(!r1.authority_flags.reserve_disclosure_claim());
        assert!(!r1.authority_flags.execution_authorized());
        assert!(!r1.authority_flags.geotechnical_signoff());
        assert!(!r1.authority_flags.regulatory_compliance_claim());

        // Every verified workbook must appear in anchors AND on the aggregate Claims.
        assert_eq!(r1.anchor_count, assurance.sources.len());
        let spec = build_m0_report_spec(&assurance).expect("spec");
        assert_eq!(spec.anchors.len(), assurance.sources.len());
        let section = |heading: &str| {
            spec.sections
                .iter()
                .find(|section| section.heading == heading)
                .expect("findings section")
        };
        assert_eq!(section("AISC discrepancies").notes.len(), n_iii);
        assert_eq!(section("AISC undecidable identities").notes.len(), n_iv);
        for heading in ["AISC discrepancies", "AISC undecidable identities"] {
            for row in &section(heading).notes {
                assert!(row.starts_with("OPEN") && row.contains("Request "), "{row}");
                assert!(!row.contains("closed by"), "{row}");
            }
        }
        let explained = &section("AISC explained identities").notes;
        assert!(
            explained
                .iter()
                .any(|r| r.contains("OPEN for issuer confirmation"))
        );
        assert!(
            explained
                .iter()
                .any(|r| r.contains("Issuer statement cited") && !r.contains("OPEN"))
        );
        for instance in &assurance.instances {
            let heading = match instance.state.code() {
                "iii" => "AISC discrepancies",
                "iv" => "AISC undecidable identities",
                "ii" => "AISC explained identities",
                "v" | "np" => "AISC refusals and unpublished identities",
                _ => continue,
            };
            let file = crate::assure_markdown::text(&instance.file);
            let family = crate::assure_markdown::text(instance.family.as_str());
            let subject = crate::assure_markdown::text(&instance.subject);
            assert!(section(heading).notes.iter().any(|row| {
                row.contains(&file)
                    && row.contains(&family)
                    && row.contains(&subject)
                    && row.contains(&instance.cell)
            }));
        }
        assert!(
            section("AISC extraction gaps")
                .notes
                .iter()
                .any(|row| row.contains("Mystery Mine"))
        );
        assert!(
            section("AISC undecidable identities")
                .notes
                .iter()
                .any(|row| {
                    row.contains("Site C")
                        && row.contains("the sustaining capital the synthetic issuer used")
                })
        );
        for src in &assurance.sources {
            assert!(
                r1.markdown.contains(&src.file_name),
                "missing workbook {} in rendered markdown",
                src.file_name
            );
        }

        // Permuting `assurance.sources` must produce byte-identical Markdown and digests (BD-124).
        let mut permuted = assurance.clone();
        assert!(
            permuted.sources.len() >= 2,
            "synthetic assurance should carry >=2 sources for permutation check"
        );
        permuted.sources.reverse();
        permuted.instances.reverse();
        let spec_perm = build_m0_report_spec(&permuted).expect("permuted spec");
        assert_eq!(spec.anchors, spec_perm.anchors);
        let r_perm = render_public_m0_report(&permuted).expect("permuted render");
        assert_eq!(r1.markdown, r_perm.markdown);
        assert_eq!(r1.markdown_sha256, r_perm.markdown_sha256);
        assert_eq!(r1.markdown_blake3, r_perm.markdown_blake3);
        assert_eq!(r1.canonical_inputs_digest, r_perm.canonical_inputs_digest);

        let meta = render_report_metadata_json(&r1);
        assert!(meta.contains("\"reserve_disclosure_claim\":false"));
        assert!(meta.contains("\"suppressed_claim_count\":0"));

        // Planted negative: single-byte tamper must refuse with FMINE-REF-505.
        let mut tampered = r1;
        tampered.markdown.push(' ');
        let err = verify_rendered_report(&tampered).expect_err("tampered report must refuse");
        assert_eq!(err.code, RefusalCode::DigestMismatch505.spec().code);
    }
}
