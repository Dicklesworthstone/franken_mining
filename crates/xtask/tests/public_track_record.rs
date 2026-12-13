//! Independent source-selection controls for BD-341's descriptive public guidance track record.
#![cfg(test)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_calib::guidance_scores::Side;
use fmine_claim::{AdditivityClass, Claim};
use fmine_core::hash::sha256;
use fmine_evidence::RefusalCode;
use fmine_io::xlsx::{MinimalCell, MinimalSheet, build_minimal_xlsx};
use fmine_numerics::exact_feas::Rat;
use fmine_public::guidance::track_record::{self, TrackRecordReport};
use fmine_public::key::{
    KeyedCell, OwnershipBasis, PublicValue, Scope, StatusKind, SubjectStatus, canonical_value_tag,
};
use fmine_public::sources::{DocumentRow, IssuerProfile, RegisteredSource, SourceKind};
use fmine_public::transcribe::TranscriptionReport;
use fmine_registry::transcriptions::{Agreement, parse_token};

const CUT: &str = "2032-02-01";

fn fixture() -> (IssuerProfile, TranscriptionReport, Vec<KeyedCell>) {
    let report = track_record::synthetic().expect("invented evidence through the real adapter");
    let mut profile = fmine_public::synthetic::synthetic_profile();
    profile.retrieved_utc = format!("{CUT}T00:00:00Z");
    let mut documents = BTreeMap::new();
    let mut sources = BTreeMap::new();
    let mut cells = BTreeMap::new();
    let mut accepted = Vec::new();
    for row in &report.rows {
        documents.insert(row.document.file.clone(), row.document.clone());
        accepted.push(row.guidance.clone());
        for c in row
            .first_published
            .sources
            .iter()
            .chain(&row.latest_registered.sources)
        {
            let name = c.locator.split_once(':').unwrap().0.to_string();
            sources.insert(
                name.clone(),
                RegisteredSource {
                    retrieved_utc: None,
                    published_at: None,
                    published_at_basis: None,
                    file_name: name,
                    kind: SourceKind::MineStats,
                    quarter: c.key.reporting_vintage.release.clone(),
                    url: "https://example.invalid/synthetic.xlsx".into(),
                    url_basis: "synthetic".into(),
                    bytes: 1,
                    sha256_hex: c.key.reporting_vintage.file_sha256.clone(),
                },
            );
            cells.insert(c.locator.clone(), c.clone());
        }
    }
    profile.sources = sources.into_values().collect();
    profile.documents = documents
        .values()
        .map(|d| DocumentRow {
            file: d.file.clone(),
            dir: "invented".into(),
            kind: d.kind.clone(),
            url: "https://example.invalid/synthetic.pdf".into(),
            url_basis: "synthetic".into(),
            published_at: d.published_at.clone(),
            published_at_basis: d.published_at_basis.clone(),
            pages: 1,
            bytes: 1,
            sha256: d.sha256.clone(),
        })
        .collect();
    let transcriptions = TranscriptionReport {
        registry: "synthetic:independently-reassembled-test-inputs".into(),
        documents: documents.into_values().collect(),
        entries: accepted.len() * 2,
        agreement: Agreement {
            accepted,
            ..Agreement::default()
        },
        tie: None,
    };
    (profile, transcriptions, cells.into_values().collect())
}

fn run(p: &IssuerProfile, t: &TranscriptionReport, c: &[KeyedCell]) -> TrackRecordReport {
    track_record::assess(p, t, c, None, CUT).expect("evidence selection")
}

#[test]
fn printed_guidance_site_and_share_are_checked_even_without_an_outcome() {
    let (profile, mut t, cells) = fixture();
    let rows = &t.agreement.accepted;
    let i = rows
        .iter()
        .position(|a| a.locator.row == "Example Mine")
        .unwrap();
    t.agreement.accepted[i].locator.table = "Operating Division Guidance".into();
    t.agreement.accepted[i].locator.row = "Example Mine (80%)c".into();
    assert_eq!(run(&profile, &t, &[]).rows.len(), 2);
    let report = run(&profile, &t, &cells);
    assert!(report.rows[0].first_published.score.is_some());
    for label in [
        "Another Mine",
        "Example Mine",
        "Another Mine (80%)",
        "Example Mine (81%)",
        "Example Mine (80%)cd",
    ] {
        t.agreement.accepted[i].locator.row = label.into();
        for c in [&[][..], cells.as_slice()] {
            assert!(
                track_record::assess(&profile, &t, c, None, CUT).is_err(),
                "{label}"
            );
        }
    }
    t.agreement.accepted[i].basis = "100%".into();
    t.agreement.accepted[i].locator.table = " Operating Division Guidance ".into();
    t.agreement.accepted[i].locator.row = "Example Mine".into();
    assert_eq!(run(&profile, &t, &[]).rows.len(), 2);
    t.agreement.accepted[i].locator.row = "Another Mine".into();
    assert!(track_record::assess(&profile, &t, &[], None, CUT).is_err());
}

#[test]
fn declared_publication_cut_preserves_originals_without_future_comparative_leakage() {
    let (mut profile, transcripts, cells) = fixture();
    profile.retrieved_utc = "2033-01-01T00:00:00Z".into();
    for source in &mut profile.sources {
        source.published_at = Some(
            if source.quarter == "2030Q4" {
                "2031-01-15"
            } else {
                "2032-03-01"
            }
            .into(),
        );
        source.published_at_basis = Some("FACT: invented source release".into());
    }
    let report = run(&profile, &transcripts, &cells);
    assert_eq!(
        report.rows[0].latest_registered.status,
        "original_annual_release"
    );
    assert_eq!(
        report.rows[0].first_published.score,
        report.rows[0].latest_registered.score
    );
    assert!(report.rows[0].first_published.score.is_some());
    assert_eq!(report.summaries[0].scores.n_members, 2);
    assert_eq!(
        report.availability.available_by.as_deref(),
        Some("2031-01-15")
    );
    assert!(report.to_json().contains("registered_publication"));
    assert!(report.to_json().contains("\"eligible\":false"));
    let mut reordered = profile.clone();
    reordered.sources.reverse();
    assert_eq!(
        report.to_json(),
        run(&reordered, &transcripts, &cells).to_json()
    );
    profile.sources[0].published_at_basis = Some("FACT: another invented citation".into());
    assert_ne!(report.digest, run(&profile, &transcripts, &cells).digest);
}

#[test]
fn future_registration_does_not_conceal_forged_or_unregistered_outcome_claims() {
    let (mut profile, transcripts, cells) = fixture();
    for source in &mut profile.sources {
        source.published_at = Some(
            if source.quarter == "2030Q4" {
                "2031-01-15"
            } else {
                "2032-03-01"
            }
            .into(),
        );
        source.published_at_basis = Some("FACT: invented source release".into());
    }
    let later = cells
        .iter()
        .position(|c| c.key.reporting_vintage.release != "2030Q4")
        .unwrap();
    let mut altered = cells.clone();
    altered[later].key.unit = "kt".into();
    let report = run(&profile, &transcripts, &altered);
    assert_eq!(report.rows[0].latest_registered.status, "unusable_outcome");
    assert_eq!(
        report.rows[0]
            .latest_registered
            .refusal
            .as_ref()
            .unwrap()
            .code,
        RefusalCode::FrozenRecordMutation507.as_str()
    );
    profile.sources.retain(|s| s.quarter == "2030Q4");
    let report = run(&profile, &transcripts, &cells);
    assert_eq!(report.rows[0].latest_registered.status, "unusable_outcome");
    assert_eq!(
        report.rows[0]
            .latest_registered
            .refusal
            .as_ref()
            .unwrap()
            .code,
        RefusalCode::DigestMismatch505.as_str()
    );
}

#[test]
fn undated_workbooks_use_retrieval_and_an_empty_cut_keeps_every_guidance_member() {
    let (mut profile, transcripts, cells) = fixture();
    profile.retrieved_utc = "2032-02-02T00:00:00Z".into();
    let report = run(&profile, &transcripts, &cells);
    assert!(report.availability.available_by.is_none());
    assert_eq!(report.rows.len(), 2);
    for summary in &report.summaries {
        assert_eq!(summary.scores.n_members, 2);
        assert_eq!(summary.scores.n_resolved, 0);
        assert_eq!(summary.scores.n_unresolved, 2);
    }
    assert!(report.to_json().contains("\"workbooks_available_by\":null"));
    assert!(report.to_json().contains("verified_retrieval_upper_bound"));
    profile.retrieved_utc = format!("{CUT}T23:59:59Z");
    assert!(
        run(&profile, &transcripts, &cells).rows[0]
            .latest_registered
            .score
            .is_some()
    );
}

#[test]
fn original_and_restatement_have_separate_exact_scores_and_keep_missing_member() {
    let r = track_record::synthetic().unwrap();
    assert_eq!(r.rows.len(), 2);
    let row = &r.rows[0];
    assert_eq!(row.site, "example-mine");
    let first = row.first_published.score.unwrap();
    assert_eq!(first.z, Some(Rat::new(3, 2).unwrap()));
    assert_eq!(first.side, Side::Above);
    assert_eq!(
        row.latest_registered.score.unwrap().z,
        Some(Rat::new(1, 2).unwrap())
    );
    assert_eq!(row.latest_registered.status, "later_comparative");
    assert_eq!(r.rows[1].site, "missing-mine");
    assert!(r.rows[1].first_published.score.is_none());
    let first = &r
        .summaries
        .iter()
        .find(|s| s.selector == "first_published")
        .unwrap()
        .scores;
    let latest = &r
        .summaries
        .iter()
        .find(|s| s.selector == "latest_registered")
        .unwrap()
        .scores;
    assert_eq!(
        (
            first.n_members,
            first.n_resolved,
            first.n_unresolved,
            first.inside
        ),
        (2, 1, 1, 0)
    );
    assert_eq!(
        (
            latest.n_members,
            latest.n_resolved,
            latest.n_unresolved,
            latest.inside
        ),
        (2, 1, 1, 1)
    );
    assert_eq!(
        first.whole_cohort_hit_bounds.unwrap().lo,
        Rat::from_integer(0)
    );
    assert_eq!(
        first.whole_cohort_hit_bounds.unwrap().hi,
        Rat::new(1, 2).unwrap()
    );
    assert_eq!(
        latest.whole_cohort_hit_bounds.unwrap().lo,
        Rat::new(1, 2).unwrap()
    );
    assert_eq!(
        latest.whole_cohort_hit_bounds.unwrap().hi,
        Rat::from_integer(1)
    );
    assert_eq!(r.to_json(), track_record::synthetic().unwrap().to_json());
    assert!(r.to_json().contains("\"lane\":\"synthetic\""));
    assert!(
        r.to_json()
            .contains("Effective sample size is not estimated")
    );
    assert!(
        r.to_json()
            .contains("no retrospective forecast registration")
    );
    let md = r.to_markdown();
    assert!(md.find("| missing-mine |").unwrap() < md.find("## Sources").unwrap());
    assert!(md.contains("125; above; z 3/2"));
}

#[test]
fn later_comparative_never_fills_missing_original_release() {
    let (p, t, mut c) = fixture();
    c.retain(|c| c.key.reporting_vintage.release != "2030Q4");
    let r = run(&p, &t, &c);
    assert!(r.rows[0].first_published.score.is_none());
    assert_eq!(
        r.rows[0].latest_registered.status,
        "comparative_only_original_missing"
    );
    assert!(r.rows[0].latest_registered.score.is_some());
    assert_eq!(
        (
            r.summaries[0].scores.n_members,
            r.summaries[0].scores.n_resolved
        ),
        (2, 0)
    );
}

#[test]
fn stale_original_and_wrong_basis_stay_unresolved_without_changing_denominator() {
    let (p, t, c) = fixture();
    let mut stale = c.clone();
    stale[0].claim.stale = true;
    let r = run(&p, &t, &stale);
    assert_eq!(
        r.rows[0].first_published.refusal.as_ref().unwrap().code,
        RefusalCode::StaleAnchor502.as_str()
    );
    assert!(r.rows[0].latest_registered.score.is_some());
    assert_eq!(r.summaries[0].scores.n_members, 2);

    let mut wrong = c;
    wrong[0].key.ownership_basis = OwnershipBasis::Consolidated100;
    refresh_claim(&mut wrong[0]);
    let r = run(&p, &t, &wrong);
    assert_eq!(
        r.rows[0].first_published.refusal.as_ref().unwrap().code,
        RefusalCode::BasisMismatch105.as_str()
    );
    assert_eq!(r.rows[0].first_published.sources.len(), 1);
    assert_eq!(r.summaries[0].scores.n_members, 2);
}

fn refresh_claim(c: &mut KeyedCell) {
    let metric = c.key.line.label.clone();
    refresh_claim_as(c, &metric);
}

fn refresh_claim_as(c: &mut KeyedCell, metric: &str) {
    let old = &c.claim;
    c.claim = Claim::new(
        metric,
        old.value.clone(),
        &canonical_value_tag(&c.key, &old.value),
        old.representation.clone(),
        old.support,
        old.additivity,
        old.evidence,
        old.epistemic,
        old.state,
        old.confidentiality().clone(),
        old.uu_terms.clone(),
        old.parents.clone(),
        old.anchors.clone(),
    );
}

fn add_guidance(
    p: &mut IssuerProfile,
    t: &mut TranscriptionReport,
    file: &str,
    date: &str,
    token: &str,
    basis: &str,
) {
    let mut document = p.documents[0].clone();
    document.file = file.into();
    document.published_at = date.into();
    document.sha256 = sha256(format!("invented document {file}|{token}").as_bytes()).to_hex();
    p.documents.push(document.clone());
    let mut checked = t.documents[0].clone();
    checked.file = file.into();
    checked.published_at = date.into();
    checked.sha256 = document.sha256.clone();
    t.documents.push(checked);
    let mut a = t
        .agreement
        .accepted
        .iter()
        .find(|a| a.quantity.contains("example_mine"))
        .unwrap()
        .clone();
    a.locator.doc = file.into();
    a.token = token.into();
    a.value = parse_token(token).unwrap();
    a.doc_sha256 = document.sha256;
    a.basis = basis.into();
    t.agreement.accepted.push(a);
}

#[test]
fn revisions_are_visible_but_cannot_cherry_pick_the_default_score_or_duplicate_members() {
    let (mut p, mut t, c) = fixture();
    add_guidance(
        &mut p,
        &mut t,
        "revised.txt",
        "2030-10-01",
        "120 - 130",
        "attributable:8/10",
    );
    let r = run(&p, &t, &c);
    let revisions: Vec<_> = r.rows.iter().filter(|r| r.site == "example-mine").collect();
    assert_eq!(revisions.len(), 2);
    assert_eq!(
        revisions.iter().filter(|r| r.earliest_registered).count(),
        1
    );
    assert_eq!(
        revisions
            .iter()
            .find(|r| !r.earliest_registered)
            .unwrap()
            .first_published
            .score
            .unwrap()
            .side,
        Side::Inside
    );
    assert_eq!(
        (
            r.summaries[0].scores.n_members,
            r.summaries[0].scores.inside
        ),
        (2, 0)
    );
    t.agreement.accepted.reverse();
    p.documents.reverse();
    t.documents.reverse();
    let mut reversed = c;
    reversed.reverse();
    assert_eq!(r.to_json(), run(&p, &t, &reversed).to_json());
}

#[test]
fn same_date_guidance_and_duplicate_outcomes_are_explicit_ambiguities() {
    let (mut p, mut t, mut c) = fixture();
    add_guidance(
        &mut p,
        &mut t,
        "same-date.txt",
        "2030-01-15",
        "120 - 130",
        "attributable:4/5",
    );
    let r = run(&p, &t, &c);
    assert_eq!(r.rows.iter().filter(|r| r.ambiguous_earliest).count(), 2);
    assert_eq!(
        (
            r.summaries[0].scores.n_members,
            r.summaries[0].scores.n_resolved
        ),
        (2, 0)
    );
    c.push(c[0].clone());
    let r = run(&p, &t, &c);
    assert_eq!(
        r.rows
            .iter()
            .find(|r| r.site == "example-mine")
            .unwrap()
            .first_published
            .status,
        "ambiguous_outcome"
    );
}

#[test]
fn cluster_projection_retains_tied_guidance_without_arbitrarily_choosing_its_range() {
    use fmine_public::guidance::track_record::clusters::{self, Axis};
    let (mut profile, mut transcriptions, cells) = fixture();
    add_guidance(
        &mut profile,
        &mut transcriptions,
        "same-date.txt",
        "2030-01-15",
        "120 - 130",
        "attributable:4/5",
    );
    let source = run(&profile, &transcriptions, &cells);
    let projected = clusters::assess(source.clone(), Axis::Year).unwrap();
    assert_eq!(projected.source().to_json(), source.to_json());
    for group in projected.groups() {
        assert_eq!(group.assessment.n_members, 2);
        assert_eq!(group.assessment.n_unresolved, 2);
        assert_eq!(group.assessment.years[0].unknown_guidance, 1);
        assert_eq!(
            group.assessment.bias.unavailable,
            Some("unresolved_members")
        );
        assert!(
            group
                .sources
                .iter()
                .any(|s| s.guidance.len() == 2 && s.status == "ambiguous_earliest_guidance")
        );
    }
    transcriptions.agreement.accepted.reverse();
    profile.documents.reverse();
    transcriptions.documents.reverse();
    assert_eq!(
        projected.to_json(),
        clusters::assess(run(&profile, &transcriptions, &cells), Axis::Year)
            .unwrap()
            .to_json()
    );
}

fn crossed_source_panel(
    omit_first_cell: bool,
) -> (IssuerProfile, TranscriptionReport, Vec<KeyedCell>) {
    // Synthetic, canonically bound source projections through the real dated adapter;
    // no invented workbook is represented as an authenticated issuer document.
    let (mut profile, mut transcripts, templates) = fixture();
    let document = profile.documents[0].clone();
    let checked = transcripts.documents[0].clone();
    let guidance = transcripts
        .agreement
        .accepted
        .iter()
        .find(|a| a.quantity.contains("example_mine"))
        .unwrap()
        .clone();
    let template = &templates[0];
    profile.sources.clear();
    profile.documents.clear();
    transcripts.documents.clear();
    transcripts.agreement.accepted.clear();
    let mut cells = Vec::new();
    for year in 2010_u16..2030 {
        let mut doc = document.clone();
        doc.file = format!("Synthetic_guidance_{year}.txt");
        doc.published_at = format!("{year}-01-15");
        doc.sha256 = sha256(doc.file.as_bytes()).to_hex();
        let mut verified = checked.clone();
        verified.file = doc.file.clone();
        verified.published_at = doc.published_at.clone();
        verified.sha256 = doc.sha256.clone();
        transcripts.documents.push(verified);
        for site in 0..20 {
            if omit_first_cell && year == 2010 && site == 0 {
                continue;
            }
            let mut row = guidance.clone();
            row.locator.doc = doc.file.clone();
            row.locator.row = format!("Site {site}");
            row.quantity = format!("guidance_site{site}_production_koz");
            row.period = format!("{year}FY");
            row.doc_sha256 = doc.sha256.clone();
            transcripts.agreement.accepted.push(row);
        }
        profile.documents.push(doc);
        for latest in [false, true] {
            let release = format!("{}Q4", year + u16::from(latest));
            let file = format!("Synthetic_panel_{year}_{latest}.xlsx");
            let digest = sha256(file.as_bytes());
            profile.sources.push(RegisteredSource {
                retrieved_utc: None,
                published_at: None,
                published_at_basis: None,
                file_name: file.clone(),
                kind: SourceKind::MineStats,
                quarter: release.clone(),
                url: "https://example.invalid/crossed-synthetic.xlsx".into(),
                url_basis: "synthetic".into(),
                bytes: 1,
                sha256_hex: digest.to_hex(),
            });
            for site in 0..20 {
                if omit_first_cell && year == 2010 && site == 0 {
                    continue;
                }
                let value = 110
                    + if year < 2020 { -20 } else { 20 }
                    + if site < 10 { -20 } else { 20 }
                    + if latest { 5 } else { 0 };
                let mut c = template.clone();
                c.key.subject = format!("Site{site}");
                c.key.valid_period.year = year;
                c.key.reporting_vintage.release = release.clone();
                c.key.reporting_vintage.file_sha256 = digest.to_hex();
                let locator = format!("YTD!C{}", site + 4);
                c.locator = format!("{file}:{locator}");
                let public_value = PublicValue::Number {
                    stored: value.to_string(),
                    displayed: Ok(value.to_string()),
                    under_status: None,
                };
                let old = &c.claim;
                c.claim = Claim::new(
                    &c.key.line.label,
                    public_value.clone(),
                    &canonical_value_tag(&c.key, &public_value),
                    old.representation.clone(),
                    old.support,
                    old.additivity,
                    old.evidence,
                    old.epistemic,
                    old.state,
                    old.confidentiality().clone(),
                    old.uu_terms.clone(),
                    old.parents.clone(),
                    vec![fmine_core::anchor::SourceAnchor::new(
                        &file, digest.0, &locator,
                    )],
                );
                cells.push(c);
            }
        }
    }
    transcripts.entries = transcripts.agreement.accepted.len() * 2;
    (profile, transcripts, cells)
}

#[test]
fn crossed_complete_synthetic_source_panel_emits_intervals_for_both_bound_vintages() {
    use fmine_public::guidance::track_record::clusters::{self, Axis};

    let (profile, mut transcripts, mut cells) = crossed_source_panel(false);
    let source = run(&profile, &transcripts, &cells);
    assert!(source.synthetic);
    assert_eq!(source.rows.len(), 400);
    let bytes = source.to_json();
    let source_digest = source.digest;
    let projection = clusters::assess(source, Axis::Crossed).unwrap();
    assert_eq!(projection.source().to_json(), bytes);
    assert_eq!(projection.source().digest, source_digest);
    assert_eq!(projection.groups().len(), 2);
    for group in projection.groups() {
        assert_eq!(group.assessment.n_members, 400);
        assert_eq!(group.assessment.n_unresolved, 0);
        assert_eq!(group.assessment.years.len(), 20);
        assert_eq!(group.assessment.sites.len(), 20);
        assert!(group.assessment.hit.interval_90.is_some());
        assert!(group.assessment.bias.interval_90.is_some());
        assert!(
            group
                .assessment
                .bias
                .interval_90_rounding_enclosure
                .is_some()
        );
        assert_eq!(
            group.assessment.bias.point,
            Some(if group.selector == "first_published" {
                Rat::from_integer(0)
            } else {
                Rat::new(1, 2).unwrap()
            })
        );
        assert!(group.sources.iter().all(|s| s.guidance.len() == 1
            && s.outcomes.len() == 1
            && s.outcome_claims.len() == 1));
    }
    let json = projection.to_json();
    assert!(json.contains("\"lane\":\"synthetic\""));
    assert!(json.contains("\"complete_site_year_panel\":true"));
    assert!(json.contains("\"n_unrepresented_cells\":0"));
    assert!(json.contains("\"nominal_90_percentile_interval\":{\"lo\":"));
    assert!(json.contains("\"equal_cell_point\":\"1/2\""));
    let markdown = projection.to_markdown();
    assert!(markdown.contains("Equal-cell mean"));
    assert!(markdown.contains("first_published") && markdown.contains("latest_registered"));
    cells.reverse();
    transcripts.agreement.accepted.reverse();
    assert_eq!(
        json,
        clusters::assess(run(&profile, &transcripts, &cells), Axis::Crossed)
            .unwrap()
            .to_json()
    );
}

#[test]
fn crossed_observed_panel_keeps_structural_absence_separate_from_unresolved_sources() {
    use fmine_public::guidance::track_record::clusters::{self, Axis};

    let (mut profile, mut transcripts, mut cells) = crossed_source_panel(true);
    let source = run(&profile, &transcripts, &cells);
    assert!(source.synthetic);
    assert_eq!(source.rows.len(), 399);
    let bytes = source.to_json();
    let complete_policy = clusters::assess(source.clone(), Axis::Crossed).unwrap();
    for group in complete_policy.groups() {
        assert_eq!(
            group.assessment.hit.unavailable,
            Some("incomplete_site_year_panel")
        );
        assert!(group.assessment.hit.interval_90.is_none());
    }
    let report = clusters::assess(source, Axis::CrossedObserved).unwrap();
    assert_eq!(report.source().to_json(), bytes);
    assert_eq!(report.groups().len(), 2);
    assert_ne!(report.digest(), complete_policy.digest());
    for group in report.groups() {
        let a = &group.assessment;
        assert_eq!((a.n_members, a.n_unresolved), (399, 0));
        assert_eq!((a.years.len(), a.sites.len()), (20, 20));
        assert_eq!(a.hit.point, Some(Rat::new(200, 399).unwrap()));
        // DESIGN: independent arithmetic. Removing the original z=-4 cell leaves
        // sum z=4; the latest vintage adds exactly 1/2 to each of 399 remaining cells.
        assert_eq!(
            a.bias.point,
            Some(if group.selector == "first_published" {
                Rat::new(4, 399).unwrap()
            } else {
                Rat::new(407, 798).unwrap()
            })
        );
        for p in [&a.hit, &a.bias] {
            assert_eq!(p.unavailable, None);
            assert_eq!(p.zero_weight_replicates, Some(0));
            assert!(p.interval_90.is_some());
            assert!(p.interval_90_rounding_enclosure.is_some());
        }
        assert_eq!(group.sources.len(), 399);
        assert!(group.sources.iter().all(|s| s.guidance.len() == 1
            && s.outcomes.len() == 1
            && s.outcome_claims.len() == 1));
    }
    let json = report.to_json();
    assert!(json.contains("\"schema\":\"fmine.guidance.track-record.clusters.v3\""));
    assert!(json.contains("\"n_unrepresented_cells\":1"));
    assert!(json.contains("\"complete_site_year_panel\":false"));
    assert!(json.contains("\"zero_weight_replicates\":0"));
    assert!(json.contains("\"bootstrap_replicates_attempted\":1999"));
    assert!(json.contains("\"lane\":\"synthetic\""));
    assert!(report.to_markdown().contains("first_published"));
    assert!(report.to_markdown().contains("latest_registered"));
    profile.sources.reverse();
    profile.documents.reverse();
    transcripts.documents.reverse();
    transcripts.agreement.accepted.reverse();
    cells.reverse();
    assert_eq!(
        json,
        clusters::assess(run(&profile, &transcripts, &cells), Axis::CrossedObserved)
            .unwrap()
            .to_json()
    );

    // A declared site/year with no usable outcome is still in the denominator.
    // It cannot be treated as another structural absence to obtain an interval.
    cells.retain(|c| !(c.key.subject == "Site0" && c.key.valid_period.year == 2011));
    let unresolved =
        clusters::assess(run(&profile, &transcripts, &cells), Axis::CrossedObserved).unwrap();
    for group in unresolved.groups() {
        assert_eq!(
            (group.assessment.n_members, group.assessment.n_unresolved),
            (399, 1)
        );
        assert_eq!(group.sources.len(), 399);
        for p in [&group.assessment.hit, &group.assessment.bias] {
            assert_eq!(p.unavailable, Some("unresolved_members"));
            assert!(p.interval_90.is_none());
            assert_eq!(p.zero_weight_replicates, None);
        }
    }
    assert!(unresolved.to_json().contains("\"n_unrepresented_cells\":1"));
    assert_ne!(unresolved.digest(), report.digest());
}

#[test]
fn altered_projection_unregistered_digest_and_pending_reading_cannot_score() {
    let (p, mut t, c) = fixture();
    let mut altered = c.clone();
    altered[0].key.unit = "kt".into();
    let r = run(&p, &t, &altered);
    assert_eq!(
        r.rows[0].first_published.refusal.as_ref().unwrap().code,
        RefusalCode::FrozenRecordMutation507.as_str()
    );
    for value in [
        PublicValue::Number {
            stored: "125".into(),
            displayed: Ok("110".into()),
            under_status: None,
        },
        PublicValue::Number {
            stored: "125".into(),
            displayed: Ok("125".into()),
            under_status: Some(StatusKind::Withheld),
        },
    ] {
        let mut altered = c.clone();
        altered[0].claim.value = value;
        assert_eq!(
            run(&p, &t, &altered).rows[0]
                .first_published
                .refusal
                .as_ref()
                .unwrap()
                .code,
            RefusalCode::FrozenRecordMutation507.as_str(),
        );
    }
    let mut altered = c.clone();
    altered[0].locator = altered[0].locator.replace("C4", "C5");
    assert_eq!(
        run(&p, &t, &altered).rows[0]
            .first_published
            .refusal
            .as_ref()
            .unwrap()
            .code,
        RefusalCode::DigestMismatch505.as_str(),
    );
    let mut altered = p.clone();
    altered.sources[0].sha256_hex = sha256(b"different source").to_hex();
    assert_eq!(
        run(&altered, &t, &c).rows[0]
            .first_published
            .refusal
            .as_ref()
            .unwrap()
            .code,
        RefusalCode::DigestMismatch505.as_str()
    );
    t.agreement.single_reader.push((
        t.agreement.accepted[0].locator.clone(),
        "pending-role".into(),
    ));
    assert_eq!(
        track_record::assess(&p, &t, &c, None, CUT)
            .unwrap_err()
            .code,
        RefusalCode::NotObservable202.as_str()
    );
}

#[test]
fn late_guidance_and_future_outcomes_cannot_become_historical_successes() {
    let (mut p, mut t, c) = fixture();
    for date in ["2030-12-31", "2031-02-01"] {
        p.documents[0].published_at = date.into();
        t.documents[0].published_at = date.into();
        let r = run(&p, &t, &c);
        assert!(r.rows.iter().all(|r| r.first_published.score.is_none()));
        assert!(r.rows.iter().all(|r| r.latest_registered.score.is_none()));
        assert_eq!(r.rows[0].first_published.status, "guidance_timing_unproven");
    }
    let (mut p, t, c) = fixture();
    p.retrieved_utc = "2030-06-30T00:00:00Z".into();
    let r = track_record::assess(&p, &t, &c, None, "2030-07-01").unwrap();
    assert!(r.rows.iter().all(|r| r.latest_registered.score.is_none()));
    let mut regional = c;
    regional[0].key.scope = Scope::Company;
    refresh_claim(&mut regional[0]);
    assert!(
        run(&p, &t, &regional).rows[0]
            .first_published
            .score
            .is_none()
    );
}

#[test]
fn dated_public_projection_scores_one_sided_guidance_without_range_statistics() {
    for (token, side, inside) in [
        ("at least 125", Side::Inside, true),
        ("<= 120", Side::Above, false),
    ] {
        let (p, mut t, c) = fixture();
        for row in &mut t.agreement.accepted {
            row.token = token.into();
            row.value = parse_token(token).unwrap();
        }
        let report = run(&p, &t, &c);
        let score = report.rows[0].first_published.score.unwrap();
        assert_eq!(score.side, side);
        assert_eq!(score.possibly_inside, inside);
        assert!(score.z.is_none());
        assert!(score.half_width.is_none());
        assert!(score.above_midpoint.is_none());
        assert_eq!(report.summaries[0].scores.n_members, 2);
        assert_eq!(report.summaries[0].scores.n_unresolved, 1);
        assert_eq!(report.summaries[0].scores.n_ranges, 0);
        assert!(report.to_json().contains(token));
    }
}

#[test]
fn production_and_cost_metrics_require_their_own_units_and_sold_definitions() {
    for (metric, unit, line, definition) in [
        ("production_kt", "kt", "cu_prod_attr_kt", ""),
        (
            "cos_usd_per_oz",
            "usd_per_oz",
            "cos_usd_per_oz",
            ";cos=issuer-reported-per-sold-oz",
        ),
        (
            "cos_usd_per_lb",
            "usd_per_lb",
            "cos_usd_per_lb",
            ";cos=issuer-reported-per-sold-lb",
        ),
        (
            "aisc_usd_per_oz",
            "usd_per_oz",
            "aisc_usd_per_oz",
            ";aisc=issuer-reported-per-sold-oz",
        ),
        (
            "aisc_usd_per_lb",
            "usd_per_lb",
            "aisc_usd_per_lb",
            ";aisc=issuer-reported-per-sold-lb",
        ),
        (
            "tcc_usd_per_oz",
            "usd_per_oz",
            "tcc_usd_per_oz",
            ";tcc=issuer-reported-per-sold-oz",
        ),
        (
            "c1_usd_per_lb",
            "usd_per_lb",
            "c1_usd_per_lb",
            ";c1=issuer-reported-per-sold-lb",
        ),
    ] {
        let (p, mut t, mut c) = fixture();
        for a in &mut t.agreement.accepted {
            a.quantity = a.quantity.replace("production_koz", metric);
            a.unit = unit.into();
            a.basis.push_str(definition);
        }
        for cell in &mut c {
            cell.key.unit = unit.into();
            cell.key.line.label = format!("summary:{line}");
            if !definition.is_empty() {
                cell.claim.additivity = AdditivityClass::IntensiveWeighted;
            }
            refresh_claim(cell);
        }
        let r = run(&p, &t, &c);
        assert_eq!(
            r.rows[0].first_published.score.unwrap().z,
            Some(Rat::new(3, 2).unwrap())
        );
        assert_eq!(r.summaries[0].scores.n_members, 2);
        if !definition.is_empty() {
            for a in &mut t.agreement.accepted {
                a.basis = a.basis.replace("per-sold", "per-produced");
            }
            let r = run(&p, &t, &c);
            assert_eq!(r.rows[0].first_published.status, "basis_unresolved");
            assert_eq!(r.summaries[0].scores.n_unresolved, 2);
        }
    }
}

#[test]
fn copper_mlb_uses_native_site_production_and_keeps_the_original_missing() {
    let (p, mut t, mut cells) = fixture();
    for a in &mut t.agreement.accepted {
        a.quantity = a.quantity.replace("production_koz", "production_mlb");
        a.unit = "Mlb".into();
    }
    for cell in &mut cells {
        cell.key.line.label = "site::production (millions of pounds)".into();
        cell.key.unit = "Mlb".into();
        refresh_claim(cell);
    }
    let r = run(&p, &t, &cells);
    assert_eq!(r.rows.len(), 2);
    assert_eq!(
        r.rows[0].first_published.score.unwrap().z,
        Some(Rat::new(3, 2).unwrap())
    );
    let original = &r.rows[0].first_published.sources[0];
    let later = &r.rows[0].latest_registered.sources[0];
    let mut mislabeled = original.clone();
    refresh_claim_as(&mut mislabeled, "site::sales (millions of pounds)");
    mislabeled.claim.check_id().unwrap();
    let disputed = run(&p, &t, &[mislabeled, later.clone()]);
    let first = &disputed.rows[0].first_published;
    assert!(first.score.is_none());
    assert_eq!(
        first.refusal.as_ref().unwrap().code,
        RefusalCode::FrozenRecordMutation507.as_str()
    );
    assert!(disputed.rows[0].latest_registered.score.is_some());
    let absent = run(&p, &t, std::slice::from_ref(later));
    assert!(absent.rows[0].first_published.score.is_none());
    assert_eq!(
        absent.rows[0].latest_registered.status,
        "comparative_only_original_missing"
    );
    for (unit, line) in [
        ("kt", "site::production (millions of pounds)"),
        ("kt", "summary:cu_prod_attr_kt"),
        ("Mlb", "site::sales (millions of pounds)"),
    ] {
        let mut wrong = original.clone();
        wrong.key.unit = unit.into();
        wrong.key.line.label = line.into();
        refresh_claim(&mut wrong);
        let r = run(&p, &t, &[wrong]);
        assert!(r.rows[0].first_published.score.is_none());
        assert_eq!(r.summaries[0].scores.n_unresolved, 2);
    }
}

#[test]
fn negative_production_is_unresolved_while_cost_credits_remain_scorable() {
    for (guidance, actual, cost) in [
        ("-10 - 120", "125", false),
        ("100 - 120", "-1", false),
        ("-20 - 0", "-10", true),
    ] {
        let (p, mut t, mut c) = fixture();
        for row in &mut t.agreement.accepted {
            row.token = guidance.into();
            row.value = parse_token(guidance).unwrap();
            if cost {
                row.quantity = row.quantity.replace("production_koz", "aisc_usd_per_oz");
                row.unit = "usd_per_oz".into();
                row.basis.push_str(";aisc=issuer-reported-per-sold-oz");
            }
        }
        c[0].claim.value = PublicValue::Number {
            stored: actual.into(),
            displayed: Ok(actual.into()),
            under_status: None,
        };
        for cell in &mut c {
            if cost {
                cell.key.unit = "usd_per_oz".into();
                cell.key.line.label = "summary:aisc_usd_per_oz".into();
                cell.claim.additivity = AdditivityClass::IntensiveWeighted;
            }
            refresh_claim(cell);
        }
        let r = run(&p, &t, &c);
        let first = &r.rows[0].first_published;
        assert_eq!(r.summaries[0].scores.n_members, 2);
        assert_eq!(first.sources.len(), 1);
        if cost {
            assert_eq!(first.score.unwrap().side, Side::Inside);
            assert_eq!(first.score.unwrap().z, Some(Rat::from_integer(0)));
            assert_eq!(r.summaries[0].scores.n_unresolved, 1);
        } else {
            assert!(first.score.is_none());
            assert_eq!(
                first.refusal.as_ref().unwrap().code,
                RefusalCode::OutsidePhysicalDomain109.as_str()
            );
            assert_eq!(r.summaries[0].scores.n_unresolved, 2);
        }
    }
}

#[test]
fn printed_zaldivar_accent_matches_ascii_transcription_and_site_queries() {
    let (p, mut t, mut c) = fixture();
    for row in &mut t.agreement.accepted {
        if row.quantity.contains("example_mine") {
            row.quantity = row.quantity.replace("example_mine", "zaldivar");
            row.locator.row = "Zaldívar (80%)".into();
        }
    }
    for cell in &mut c {
        cell.key.subject = "Zaldívar".into();
        refresh_claim(cell);
    }
    let ascii = track_record::assess(&p, &t, &c, Some("ZALDIVAR"), CUT).unwrap();
    let accented = track_record::assess(&p, &t, &c, Some("ZALDÍVAR"), CUT).unwrap();
    assert_eq!(ascii.to_json(), accented.to_json());
    assert_eq!(ascii.rows.len(), 1);
    assert_eq!(ascii.rows[0].site, "zaldivar");
    assert_eq!(
        ascii.rows[0].first_published.score.unwrap().z,
        Some(Rat::new(3, 2).unwrap())
    );
}

#[test]
fn future_disposal_cannot_change_a_report_before_annual_evidence_arrives() {
    let (p, t, c) = fixture();
    let earlier = |profile: &IssuerProfile, cut| {
        track_record::assess(profile, &t, &c, Some("Example Mine"), cut).unwrap()
    };
    let mut disposed = p.clone();
    disposed.subject_statuses = vec![SubjectStatus::from_date(
        "Example Mine",
        StatusKind::Disposed,
        (2030, 12, 1),
        "later disposal evidence",
    )];
    for cut in ["2030-07-01", "2031-01-01"] {
        let reference = earlier(&p, cut);
        let report = earlier(&disposed, cut);
        assert_eq!(
            report.rows[0].first_published.status,
            "not_published_or_not_registered"
        );
        assert_eq!(report.to_json(), reference.to_json());
        assert_eq!(report.to_markdown(), reference.to_markdown());
    }
    let latest: Vec<_> = c
        .into_iter()
        .filter(|cell| cell.key.reporting_vintage.release != "2030Q4")
        .collect();
    let report = run(&disposed, &t, &latest);
    assert_eq!(
        report.rows[0].first_published.status,
        "not_published_or_not_registered"
    );
    assert_eq!(
        report.rows[0].latest_registered.status,
        "definition_changed"
    );
    assert!(report.rows[0].latest_registered.score.is_none());
}

#[test]
fn annual_stub_disposals_and_partial_withholding_keep_members_unresolved() {
    let (mut p, t, c) = fixture();
    for status in [
        SubjectStatus::from_date(
            "Example Mine",
            StatusKind::Disposed,
            (2030, 11, 26),
            "synthetic disposal source",
        ),
        SubjectStatus::from_date(
            "Example Mine",
            StatusKind::Disposed,
            (2030, 12, 1),
            "synthetic December disposal source",
        ),
        SubjectStatus {
            subject: "Example Mine".into(),
            kind: StatusKind::Withheld,
            first: (2030, 1),
            last: Some((2030, 9)),
            evidence: "synthetic withheld source".into(),
        },
    ] {
        let expected = if status.kind == StatusKind::Disposed {
            "definition_changed"
        } else {
            "withheld_target"
        };
        p.subject_statuses = vec![status];
        let r = run(&p, &t, &c);
        for outcome in [&r.rows[0].first_published, &r.rows[0].latest_registered] {
            assert_eq!(outcome.status, expected);
            assert!(outcome.score.is_none());
            assert!(
                outcome
                    .refusal
                    .as_ref()
                    .unwrap()
                    .what
                    .contains("evidence: synthetic")
            );
            assert!(matches!(
                outcome.sources[0].claim.value,
                PublicValue::Number {
                    under_status: None,
                    ..
                }
            ));
        }
        assert_eq!(r.summaries[0].scores.n_members, 2);
        assert_eq!(r.summaries[0].scores.n_unresolved, 2);
    }
    p.subject_statuses = vec![SubjectStatus::from_date(
        "Example Mine",
        StatusKind::Disposed,
        (2031, 12, 1),
        "synthetic later disposal",
    )];
    assert!(run(&p, &t, &c).rows[0].first_published.score.is_some());
    p.subject_statuses = vec![SubjectStatus {
        subject: "Example Mine".into(),
        kind: StatusKind::CareAndMaintenance,
        first: (2030, 1),
        last: None,
        evidence: "synthetic maintenance".into(),
    }];
    assert!(run(&p, &t, &c).rows[0].first_published.score.is_some());
}

static TEMP: AtomicUsize = AtomicUsize::new(0);
fn workspace() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "fmine-track-record-{}-{}",
        std::process::id(),
        TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("corpus")).unwrap();
    std::fs::create_dir_all(root.join("registries/sources")).unwrap();
    std::fs::create_dir_all(root.join("registries/transcriptions")).unwrap();
    let text = |s: &str| MinimalCell::Text(s.into());
    let bytes = build_minimal_xlsx(&[MinimalSheet {
        name: "YTD".into(),
        hidden: false,
        cells: vec![
            ("A1".into(), text("Summary of Operations")),
            (
                "A3".into(),
                text("For the twelve months ended December 31,"),
            ),
            ("B3".into(), MinimalCell::Number(2030.0)),
            ("B4".into(), text("Gold produced (000s oz) (100%)")),
            (
                "C4".into(),
                text("Gold produced (000s oz) (attributable basis)"),
            ),
            ("A5".into(), text("Example Mine (80%)")),
            ("B5".into(), MinimalCell::Number(156.0)),
            ("C5".into(), MinimalCell::Number(125.0)),
            ("A6".into(), text("Missing Mine (80%)")),
            ("B6".into(), text("—")),
            ("C6".into(), text("—")),
        ],
    }]);
    std::fs::write(root.join("corpus/Original.xlsx"), &bytes).unwrap();
    let doc = b"synthetic issuer guidance, 100 - 120; invented fixture, not a public filing";
    std::fs::write(root.join("corpus/Guidance.pdf"), doc).unwrap();
    let sha = sha256(doc).to_hex();
    let registry = format!(
        r#"schema = "fmine.sources.v1"
issuer = "synthetic"
corpus_dir = "corpus"
retrieved_utc = "2031-02-01T00:00:00Z"
url_prefix = "https://example.invalid/"

[[source]]
file = "Original.xlsx"
kind = "mine_stats"
quarter = "2030Q4"
path = "Original.xlsx"
url_basis = "W1 table"
bytes = {}
sha256 = "{}"

[[document]]
file = "Guidance.pdf"
dir = "corpus"
kind = "mda"
url = "https://example.invalid/Guidance.pdf"
url_basis = "W1 table"
published_at = "2030-01-15"
published_at_basis = "FACT: synthetic invented fixture"
pages = 1
bytes = {}
sha256 = "{sha}"

[[subject]]
name = "Example Mine"

[[subject]]
name = "Missing Mine"
"#,
        bytes.len(),
        sha256(&bytes).to_hex(),
        doc.len()
    );
    std::fs::write(root.join("registries/sources/synthetic.toml"), registry).unwrap();
    let mut rows = String::from("schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n");
    for (site, key) in [
        ("Example Mine", "example_mine"),
        ("Missing Mine", "missing_mine"),
    ] {
        for reader in ["reader-a", "reader-b"] {
            writeln!(rows,"\n[[entry]]\ndoc = \"Guidance.pdf\"\ndoc_sha256 = \"{sha}\"\npage = 1\ntable = \"Invented guidance\"\nrow = \"{site}\"\ncol = \"Production\"\ntoken = \"100 - 120\"\nquantity = \"guidance_{key}_production_koz\"\nunit = \"koz\"\nbasis = \"attributable:4/5\"\nperiod = \"2030FY\"\nreader = \"{reader}\"").unwrap();
        }
    }
    std::fs::write(root.join("registries/transcriptions/synthetic.toml"), rows).unwrap();
    root
}

#[test]
fn registered_file_path_verifies_bytes_and_retains_placeholder_outcome() {
    let root = workspace();
    let r = track_record::run(&root, "synthetic", None, "2031-02-02").unwrap();
    // Reserved synthetic input remains Unknown; loading it must not promote an invented source to Known.
    assert!(r.rows[0].first_published.score.is_none());
    assert_eq!(
        r.rows[0].first_published.refusal.as_ref().unwrap().code,
        RefusalCode::NotObservable202.as_str()
    );
    assert!(matches!(&r.rows[0].first_published.sources[0].claim.value,
        PublicValue::Number { displayed: Ok(value), .. } if value == "125"));
    assert_eq!(r.summaries[0].scores.n_members, 2);
    assert_eq!(r.summaries[0].scores.n_unresolved, 2);
    assert!(matches!(
        r.rows[1].first_published.sources[0].claim.value,
        PublicValue::Nil { .. }
    ));
    assert_eq!(
        track_record::run(&root, "synthetic", Some("Example Mine"), "2031-02-02")
            .unwrap()
            .rows
            .len(),
        1
    );
    std::fs::write(
        root.join("corpus/Guidance.pdf"),
        b"altered invented fixture",
    )
    .unwrap();
    assert_eq!(
        track_record::run(&root, "synthetic", None, "2031-02-02")
            .unwrap_err()
            .code,
        RefusalCode::DigestMismatch505.as_str()
    );
}

#[test]
fn registered_historical_run_reads_only_eligible_mine_stats_and_keeps_an_empty_denominator() {
    // Invented bytes use a separate test issuer to exercise the same positive registered path as a filing.
    let root = workspace();
    let mut registry = std::fs::read_to_string(root.join("registries/sources/synthetic.toml")).unwrap()
        .replace("issuer = \"synthetic\"", "issuer = \"invented\"")
        .replace("2031-02-01T00:00:00Z", "2033-01-01T00:00:00Z")
        .replace("\n[[document]]", "\npublished_at = \"2031-01-15\"\npublished_at_basis = \"FACT: invented original release\"\n\n[[document]]");
    for (file, kind, hash, publication) in [
        ("Unrelated.xlsx", "aisc_reconciliation", "b", ""),
        (
            "Future.xlsx",
            "mine_stats",
            "c",
            "published_at = \"2031-03-01\"\npublished_at_basis = \"FACT: invented future release\"\n",
        ),
    ] {
        writeln!(registry, "\n[[source]]\nfile = \"{file}\"\nkind = \"{kind}\"\nquarter = \"2030Q4\"\npath = \"{file}\"\nurl_basis = \"W1 table\"\nbytes = 1\nsha256 = \"{}\"\n{publication}", hash.repeat(64)).unwrap();
    }
    std::fs::write(root.join("registries/sources/invented.toml"), registry).unwrap();
    let readings = std::fs::read_to_string(root.join("registries/transcriptions/synthetic.toml"))
        .unwrap()
        .replace("issuer = \"synthetic\"", "issuer = \"invented\"");
    std::fs::write(
        root.join("registries/transcriptions/invented.toml"),
        readings,
    )
    .unwrap();

    let report = track_record::run(&root, "invented", None, "2031-01-31").unwrap();
    assert_eq!(
        report.rows[0].first_published.score.unwrap().z,
        Some(Rat::new(3, 2).unwrap())
    );
    assert_eq!(report.summaries[0].scores.n_members, 2);
    assert_eq!(report.summaries[0].scores.n_unresolved, 1);
    assert_eq!(report.availability.sources.len(), 2); // The unrelated AISC workbook is outside this read.
    assert_eq!(
        report.availability.available_by.as_deref(),
        Some("2031-01-15")
    );
    let cli =
        fmine_cli::track_record_binding::run(&root, "invented", None, None, "2031-01-31").unwrap();
    assert_eq!(cli.rows.len(), 2);
    assert!(cli.rows[0].original.score.is_some());
    assert!(cli.to_json().contains("FACT: invented original release"));
    let args: Vec<String> = [
        "track-record",
        "--issuer",
        "invented",
        "--cohort-as-of",
        "2031-01-31",
        "--json",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let (rendered, status) = fmine_cli::run(&args, &root);
    assert_eq!(status, 0, "{rendered}");
    assert!(rendered.contains("\"source_availability\""));

    std::fs::write(
        root.join("corpus/Original.xlsx"),
        b"altered invented fixture",
    )
    .unwrap();
    let empty = track_record::run(&root, "invented", None, "2031-01-14").unwrap();
    assert!(empty.availability.available_by.is_none());
    assert_eq!(empty.summaries[0].scores.n_members, 2);
    assert_eq!(empty.summaries[0].scores.n_unresolved, 2);
    assert!(
        empty
            .rows
            .iter()
            .all(|r| r.first_published.sources.is_empty())
    );
    let cli =
        fmine_cli::track_record_binding::run(&root, "invented", None, None, "2031-01-14").unwrap();
    assert_eq!(cli.rows.len(), 2);
    assert!(cli.rows.iter().all(|r| r.original.score.is_none()));
    assert!(cli.to_json().contains("\"available_by\":null"));
    assert_eq!(
        track_record::run(&root, "invented", None, "2031-01-31")
            .unwrap_err()
            .code,
        RefusalCode::DigestMismatch505.as_str()
    );
    assert_eq!(
        fmine_cli::track_record_binding::run(&root, "invented", None, None, "2031-01-31")
            .unwrap_err()
            .code,
        RefusalCode::DigestMismatch505.as_str()
    );
}
