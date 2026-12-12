//! Source adapter contracts for the two descriptive Lumwana recovery models (bd-srqc).
//! Synthetic hand answer: h_i=.40+.04i, R_i=91+.4i, i=0..9 gives mean tails=.04044,
//! OLS intercept=.03232 and slope=.014. At h=.62, R=90, processed=6000 kt and produced=33 kt,
//! M-a's gap is 539/155 pp and M-b's is 105/31 pp. Real expectations below are derived outputs
//! from the frozen source-only recovery_census.py oracle; no real historical input tokens are embedded.
#![cfg(test)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fmine_claim::{Claim, Confidentiality, UuTerm};
use fmine_evidence::{EvidenceClass, KnowledgeState};
use fmine_numerics::exact_feas::Rat;
use fmine_public::key::{KeyedCell, OwnershipBasis, PublicValue};
use fmine_public::recovery::{self, RecoveryReport};
use fmine_public::sources::{DocumentRow, IssuerProfile, RegisteredSource, SourceKind};
use fmine_public::synthetic;
use fmine_public::transcribe::TranscriptionReport;
use fmine_registry::transcriptions::{Agreement, parse_token};

fn rat(n: i128, d: i128) -> Rat {
    Rat::new(n, d).expect("independent rational")
}

macro_rules! known {
    ($estimate:expr, $n:expr, $d:expr) => {{
        let e = $estimate;
        assert_eq!(e.point, rat($n, $d));
        assert!(e.interval.contains(e.point).expect("ordered bounds"));
        assert!(!e.interval.lo_strict && !e.interval.hi_strict);
    }};
}

/// Reconstruct only synthetic adapter metadata from its public fixture report, for refusal controls.
fn fixture() -> (IssuerProfile, TranscriptionReport, Vec<KeyedCell>) {
    let report = recovery::run_synthetic().expect("synthetic source adapter");
    let mut profile = synthetic::synthetic_profile();
    profile.documents = report
        .documents
        .iter()
        .map(|d| DocumentRow {
            file: d.file.clone(),
            dir: "invented".into(),
            kind: d.kind.clone(),
            url: "https://example.invalid/invented.pdf".into(),
            url_basis: "synthetic test metadata".into(),
            published_at: d.published_at.clone(),
            published_at_basis: d.published_at_basis.clone(),
            pages: 1,
            bytes: 1,
            sha256: d.sha256.clone(),
        })
        .collect();
    let cells = report.quarters[0].inputs.clone();
    let first = &cells[0];
    profile.sources = vec![RegisteredSource {
        retrieved_utc: None,
        published_at: None,
        published_at_basis: None,
        file_name: first.locator.split_once(':').expect("file:cell").0.into(),
        kind: SourceKind::MineStats,
        quarter: first.key.reporting_vintage.release.clone(),
        url: "https://example.invalid/invented.xlsx".into(),
        url_basis: "synthetic test metadata".into(),
        bytes: 1,
        sha256_hex: first.key.reporting_vintage.file_sha256.clone(),
    }];
    let mut accepted = report.transcriptions;
    accepted.push(report.ownership_source);
    accepted.sort_by(|a, b| a.locator.cmp(&b.locator));
    let transcriptions = TranscriptionReport {
        registry: "invented test readings".into(),
        documents: report.documents,
        entries: 42,
        agreement: Agreement {
            accepted,
            ..Agreement::default()
        },
        tie: None,
    };
    (profile, transcriptions, cells)
}

fn assessed(p: &IssuerProfile, t: &TranscriptionReport, cells: &[KeyedCell]) -> RecoveryReport {
    recovery::assess(p, Some(t), cells)
        .expect("source adapter")
        .expect("active model")
}

fn reissue_fixture_cell(cell: &mut KeyedCell, value: PublicValue) {
    let original = &cell.claim;
    let tag = fmine_public::key::canonical_value_tag(&cell.key, &value);
    cell.claim = Claim::new(
        &original.metric_key,
        value,
        &tag,
        original.representation.clone(),
        original.support,
        original.additivity,
        original.evidence,
        original.epistemic,
        original.state,
        original.confidentiality().clone(),
        original.uu_terms.clone(),
        original.parents.clone(),
        original.anchors.clone(),
    );
}

fn remember<T>(definitions: &mut BTreeMap<String, Vec<String>>, claim: &Claim<T>) {
    let mut parents: Vec<_> = claim.parents.iter().map(ToString::to_string).collect();
    parents.sort();
    assert!(
        definitions
            .insert(claim.claim_id.to_string(), parents)
            .is_none()
    );
}

/// Claim IDs contain only canonical ASCII; inspect their stable envelope fields without another JSON dependency.
fn assert_parent_definitions(report: &RecoveryReport) {
    let mut expected = BTreeMap::new();
    remember(&mut expected, &report.ownership);
    remember(&mut expected, &report.fit);
    for row in &report.training {
        remember(&mut expected, &row.head);
        remember(&mut expected, &row.recovery);
    }
    for quarter in &report.quarters {
        for source in &quarter.inputs {
            remember(&mut expected, &source.claim);
        }
        if let Some(row) = &quarter.operating {
            for claim in [&row.head, &row.recovery, &row.processed, &row.produced] {
                remember(&mut expected, claim);
            }
        }
        if let Ok(projection) = &quarter.outcome {
            remember(&mut expected, &projection.constant_tails);
            remember(&mut expected, &projection.grade_dependent_tails);
        }
    }
    let json = report.to_json();
    let mut actual = BTreeMap::new();
    for definition in json.split("\"claim_id\":\"").skip(1) {
        let (id, fields) = definition.split_once('"').expect("quoted Claim ID");
        assert!(id.starts_with("clm_"));
        let mut parents = fields
            .split_once("\"parents\":[")
            .map(|(_, values)| values.split_once(']').expect("closed parent array").0)
            .into_iter()
            .flat_map(|values| values.split(','))
            .filter(|s| !s.is_empty())
            .map(|s| {
                s.strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .expect("quoted parent ID")
                    .to_string()
            })
            .collect::<Vec<_>>();
        parents.sort();
        assert!(
            actual.insert(id.to_string(), parents).is_none(),
            "duplicate definition {id}"
        );
    }
    assert_eq!(
        actual, expected,
        "every typed and raw input must be defined with its parents"
    );
    for (child, parents) in &actual {
        for parent in parents {
            assert!(
                actual.contains_key(parent),
                "undefined {parent}, parent of {child}"
            );
        }
    }
}

#[test]
fn assurance_recovery_checks_rules_counts_and_exact_anchor_sets() {
    let recovery = recovery::run_synthetic().expect("sample recovery");
    let source = &recovery.quarters[0].inputs[0];
    let file = source.locator.split_once(':').expect("workbook").0;
    let data = format!(
        r#"{{"issuer":"synthetic","sources":[{{"file":"{file}","sha256":"{}"}}],"recovery":{}}}"#,
        source.key.reporting_vintage.file_sha256,
        recovery.to_json()
    );
    let audit = fmine_public::citation::uncited;
    let findings = audit(&data);
    assert!(findings.is_empty(), "{:?}", findings.first());
    for (from, to) in [
        ("recovery.ols_slope", "recovery.ols_intercept"),
        ("m0-recovery/1", "m0-recovery/0"),
        (r#""v":"539/155""#, r#""v":"539/0""#),
        (r#""computed":{"v":1"#, r#""computed":{"v":2"#),
        (r#""in":["#, r#""in":["out-of-scope.xlsx:s!A1","#),
        (r#""in":["#, r#""extra":123,"in":["#),
        ("Synthetic_Recovery.pdf:p1:", "Synthetic_Recovery.pdf:p2:"),
        (&source.key.reporting_vintage.file_sha256, &"0".repeat(64)),
    ] {
        let changed = data.replacen(from, to, 1);
        assert_ne!(changed, data, "{from}");
        assert!(!audit(&changed).is_empty(), "{from} -> {to}");
    }
}

#[test]
fn synthetic_exact_models_sources_and_descriptive_output() {
    let report = recovery::run_synthetic().expect("synthetic recovery");
    let fit = &report.fit.value;
    assert_eq!(fit.training_years, (2013..=2022).collect::<Vec<_>>());
    known!(fit.mean_head, 29, 50);
    known!(fit.constant_tails, 1011, 25000);
    known!(fit.intercept, 101, 3125);
    known!(fit.slope, 7, 500);
    assert_eq!(fit.residual_sample_variance_at_printed, rat(44, 29296875));
    assert_eq!(fit.regression_error_variance_at_printed, rat(33, 19531250));
    assert_eq!(report.fit.evidence, EvidenceClass::Assumed);
    assert!(!report.fit.uu_terms.is_empty());
    assert_eq!(report.quarters.len(), 1);
    let quarter = &report.quarters[0];
    assert_eq!(quarter.period.code(), "2025Q1");
    assert_eq!(quarter.release, "2025Q1");
    assert_eq!(quarter.inputs.len(), 4);
    assert!(
        quarter
            .inputs
            .iter()
            .all(|c| c.key.ownership_basis == OwnershipBasis::Unprinted)
    );
    let projection = quarter.outcome.as_ref().expect("both model projections");
    let (a, b) = (
        &projection.constant_tails.value,
        &projection.grade_dependent_tails.value,
    );
    known!(a.expected_recovery_percent, 14489, 155);
    known!(a.gap_pp, 539, 155);
    known!(a.copper_difference_kt, 1617, 1250);
    known!(a.fraction_of_reported_output, 49, 1250);
    known!(b.expected_recovery_percent, 2895, 31);
    known!(b.gap_pp, 105, 31);
    known!(b.copper_difference_kt, 63, 50);
    known!(b.fraction_of_reported_output, 21, 550);
    for model in [
        &projection.constant_tails,
        &projection.grade_dependent_tails,
    ] {
        assert_eq!(model.evidence, EvidenceClass::Assumed);
        assert!(model.parents.contains(&report.fit.claim_id));
        assert!(quarter.inputs.iter().all(|input| {
            input
                .claim
                .anchors
                .iter()
                .all(|a| model.anchors.contains(a))
        }));
        assert!(
            report
                .ownership
                .anchors
                .iter()
                .all(|a| model.anchors.contains(a))
        );
    }
    let json = report.to_json();
    assert_parent_definitions(&report);
    for text in [
        "fmine.recovery.gap.v1",
        "\"descriptive_only\":true",
        "\"identifying\":false",
        "uncalibrated_descriptive_model",
        "not confidence or prediction intervals",
        "monetary_downside\":\"unquantified",
        "\"in\":[",
        "\"sha256\":",
    ] {
        assert!(json.contains(text), "missing {text}");
    }
    let again = recovery::run_synthetic().expect("repeat");
    assert_eq!(report.digest(), again.digest());
    assert_eq!(json, again.to_json());
}

#[test]
fn missing_history_reader_or_source_evidence_refuses() {
    let (p, t, cells) = fixture();
    assert!(
        recovery::assess(&p, None, &cells)
            .expect("ordinary assurance remains usable")
            .is_none()
    );
    let target = t
        .agreement
        .accepted
        .iter()
        .position(|a| a.quantity.ends_with("2022_head_grade_pct"))
        .expect("annual row");
    let mut partial = t.clone();
    partial.agreement.accepted.remove(target);
    assert_eq!(
        recovery::assess(&p, Some(&partial), &cells)
            .expect_err("no partial training")
            .code,
        "FMINE-REF-202"
    );
    let mut single = t.clone();
    single.agreement.accepted[target].readers.truncate(1);
    assert_eq!(
        recovery::assess(&p, Some(&single), &cells)
            .expect_err("two readers required")
            .code,
        "FMINE-REF-201"
    );
    let mut digest = t.clone();
    digest.agreement.accepted[target].doc_sha256 = "f".repeat(64);
    assert_eq!(
        recovery::assess(&p, Some(&digest), &cells)
            .expect_err("checked source hash")
            .code,
        "FMINE-REF-505"
    );
    let mut unit = t.clone();
    unit.agreement.accepted[target].unit = "g/t".into();
    assert_eq!(
        recovery::assess(&p, Some(&unit), &cells)
            .expect_err("explicit annual percent unit")
            .code,
        "FMINE-REF-102"
    );
    let mut duplicate = t.clone();
    duplicate
        .agreement
        .accepted
        .push(t.agreement.accepted[target].clone());
    assert_eq!(
        recovery::assess(&p, Some(&duplicate), &cells)
            .expect_err("unique historical source")
            .code,
        "FMINE-REF-202"
    );
    let mut uncited = t.clone();
    uncited.agreement.accepted[target].locator.page = 0;
    assert_eq!(
        recovery::assess(&p, Some(&uncited), &cells)
            .expect_err("historical citation is required")
            .code,
        "FMINE-REF-201"
    );
    // A coherent changed reading must flow through fitting and the report commitment.
    let baseline = assessed(&p, &t, &cells);
    let mut changed = t.clone();
    changed.agreement.accepted[target].token = "0.77".into();
    changed.agreement.accepted[target].value =
        parse_token("0.77").expect("invented changed head grade");
    let changed = assessed(&p, &changed, &cells);
    assert_ne!(
        baseline.fit.value.intercept.point,
        changed.fit.value.intercept.point
    );
    assert_ne!(
        baseline.fit.value.slope.point,
        changed.fit.value.slope.point
    );
    assert_ne!(baseline.digest(), changed.digest());
}

#[test]
fn quarterly_refusals_preserve_population_and_first_release() {
    let (p, t, cells) = fixture();
    let head = cells
        .iter()
        .position(|c| c.key.line.label.ends_with(":processed"))
        .expect("head");
    let mut missing = cells.clone();
    missing.remove(head);
    let mut later = cells.clone();
    for cell in &mut later {
        cell.key.reporting_vintage.release = "2025Q2".into();
    }
    missing.extend(later);
    let out = assessed(&p, &t, &missing);
    assert_eq!(out.quarters.len(), 1);
    assert_eq!(out.quarters[0].release, "2025Q1");
    assert_eq!(out.quarters[0].inputs.len(), 3);
    let refusal = out.quarters[0]
        .outcome
        .as_ref()
        .expect_err("later comparison must not repair original");
    assert_eq!(refusal.code, "FMINE-REF-202");
    assert!(refusal.what.contains("HeadGradePercent"));
    let mut wrong_unit = cells.clone();
    wrong_unit[head].key.unit = "g/t".into();
    let grade = wrong_unit[head].claim.value.clone();
    reissue_fixture_cell(&mut wrong_unit[head], grade);
    assert_eq!(
        assessed(&p, &t, &wrong_unit).quarters[0]
            .outcome
            .as_ref()
            .expect_err("units")
            .code,
        "FMINE-REF-105"
    );
    let mut wrong_hash = cells.clone();
    wrong_hash[head].claim.anchors[0].artifact_sha256[0] ^= 1;
    assert_eq!(
        assessed(&p, &t, &wrong_hash).quarters[0]
            .outcome
            .as_ref()
            .expect_err("source hash")
            .code,
        "FMINE-REF-505"
    );
    let mut zero = cells.clone();
    reissue_fixture_cell(
        &mut zero[head],
        PublicValue::Number {
            stored: "0".into(),
            displayed: Ok("0.00".into()),
            under_status: None,
        },
    );
    assert_eq!(
        assessed(&p, &t, &zero).quarters[0]
            .outcome
            .as_ref()
            .expect_err("positive head grade")
            .code,
        "FMINE-REF-109"
    );
    assert_ne!(out.digest(), assessed(&p, &t, &cells).digest());
}

#[test]
fn recovery_rejects_edits_to_the_workbook_claim_and_key() {
    let (p, t, cells) = fixture();
    assert!(assessed(&p, &t, &cells).quarters[0].outcome.is_ok());
    let head = cells
        .iter()
        .position(|c| c.key.line.label.ends_with(":processed"))
        .expect("head grade");
    for (field, changed) in [
        ("stored", "0.61"),
        ("displayed", "0.63"),
        ("occurrence", "1"),
        ("metric", "different grade"),
    ] {
        let mut edited = cells.clone();
        let cell = &mut edited[head];
        let PublicValue::Number {
            stored, displayed, ..
        } = &mut cell.claim.value
        else {
            panic!("head grade fixture must be numeric");
        };
        match field {
            "stored" => *stored = changed.into(),
            "displayed" => *displayed = Ok(changed.into()),
            "occurrence" => cell.key.line.occurrence = 1,
            "metric" => cell.claim.metric_key = changed.into(),
            _ => unreachable!(),
        }
        let report = assessed(&p, &t, &edited);
        assert_eq!(report.quarters.len(), 1);
        let quarter = &report.quarters[0];
        assert_eq!(quarter.inputs.len(), 3);
        assert!(
            quarter.operating.is_none(),
            "{field}: edited source yielded operating Claims"
        );
        let refusal = quarter.outcome.as_ref().expect_err("edited workbook Claim");
        assert_eq!(refusal.code, "FMINE-REF-507", "{field}: {}", refusal.what);
    }
}

#[test]
fn recovery_keeps_nonpublic_workbook_claims_out_of_its_report() {
    let (p, t, mut cells) = fixture();
    let cell = cells
        .iter_mut()
        .find(|c| c.key.line.label.ends_with(":processed"))
        .expect("head grade");
    let internal = "0.734871234";
    reissue_fixture_cell(
        cell,
        PublicValue::Number {
            stored: internal.into(),
            displayed: Ok(internal.into()),
            under_status: None,
        },
    );
    cell.claim.taint(&Confidentiality::internal());
    let locator = cell.locator.clone();
    let report = assessed(&p, &t, &cells);
    let quarter = &report.quarters[0];
    assert_eq!(quarter.inputs.len(), 3);
    assert!(quarter.operating.is_none());
    assert_eq!(
        quarter.outcome.as_ref().expect_err("internal input").code,
        "FMINE-REF-208"
    );
    let public = report.to_json();
    assert!(!public.contains(internal));
    assert!(!public.contains(&locator));
}

#[test]
fn full_site_context_does_not_rewrite_source_keys_and_order_is_stable() {
    let (p, mut t, mut cells) = fixture();
    let original = cells.clone();
    let out = assessed(&p, &t, &cells);
    assert_eq!(out.quarters[0].inputs, original);
    assert!(
        out.quarters[0]
            .inputs
            .iter()
            .all(|c| c.printed_basis == OwnershipBasis::Unprinted)
    );
    t.agreement.accepted.reverse();
    cells.reverse();
    let reordered = assessed(&p, &t, &cells);
    assert_eq!(out.digest(), reordered.digest());
    assert_eq!(out.to_json(), reordered.to_json());
    let ownership = t
        .agreement
        .accepted
        .iter_mut()
        .find(|a| a.quantity == recovery::OWNERSHIP_QUANTITY)
        .expect("ownership context");
    ownership.locator.row = "Lumwana wholly owned".into();
    assert_eq!(
        recovery::assess(&p, Some(&t), &cells)
            .expect_err("printed numeric ownership required")
            .code,
        "FMINE-REF-107"
    );
}

#[test]
fn ownership_context_matches_exact_subject_table_and_column() {
    let (p, t, cells) = fixture();
    let target = t
        .agreement
        .accepted
        .iter()
        .position(|a| a.quantity == recovery::OWNERSHIP_QUANTITY)
        .expect("ownership context");
    for (field, value) in [
        ("row", "Not Lumwana (100%)"),
        ("row", "Lumwana (100%) elsewhere"),
        ("table", "Unrelated ownership table"),
        ("col", "Other interest (%)"),
    ] {
        let mut changed = t.clone();
        let locator = &mut changed.agreement.accepted[target].locator;
        match field {
            "row" => locator.row = value.into(),
            "table" => locator.table = value.into(),
            "col" => locator.col = value.into(),
            _ => unreachable!(),
        }
        assert_eq!(
            recovery::assess(&p, Some(&changed), &cells)
                .expect_err("exact ownership source labels")
                .code,
            "FMINE-REF-107",
            "{field}: {value}"
        );
    }
}

#[test]
fn barrick_recovery_requires_the_pinned_training_document_and_page() {
    let (mut profile, mut transcript, _) = fixture();
    profile.issuer = "barrick".into();
    let aif_file = "Barrick_AIF_2025.pdf";
    let alternative_aif = profile.documents[0].file.clone();
    profile.documents[0].file = aif_file.into();
    profile.documents[0].kind = "aif".into();
    profile.documents[0].pages = 39;
    transcript.documents[0].file = aif_file.into();
    transcript.documents[0].kind = "aif".into();
    let ownership = transcript
        .agreement
        .accepted
        .iter_mut()
        .find(|row| row.quantity == recovery::OWNERSHIP_QUANTITY)
        .expect("ownership reading");
    ownership.locator.doc = aif_file.into();
    ownership.locator.page = 38;
    ownership.locator.table = "Copper Mineral Reserves".into();
    ownership.locator.row = "Lumwana surface (100%)".into();
    ownership.locator.col = "Based on attributable tonnes".into();

    let deck_file = "Lumwana_Site_Visit_25092025.pdf";
    let mut deck = profile.documents[0].clone();
    deck.file = deck_file.into();
    deck.kind = "investor_deck".into();
    profile.documents.push(deck);
    let mut checked_deck = transcript.documents[0].clone();
    checked_deck.file = deck_file.into();
    checked_deck.kind = "investor_deck".into();
    transcript.documents.push(checked_deck);

    for (file, page) in [(aif_file, 39), (deck_file, 38), (deck_file, 39)] {
        for reading in &mut transcript.agreement.accepted {
            if reading.quantity != recovery::OWNERSHIP_QUANTITY {
                reading.locator.doc = file.into();
                reading.locator.page = page;
            }
        }
        let refusal = recovery::assess(&profile, Some(&transcript), &[])
            .expect_err("the fixture deliberately has no quarterly observations");
        if (file, page) == (deck_file, 39) {
            assert_eq!(refusal.code, "FMINE-REF-201");
            assert!(refusal.what.contains("no visible Lumwana quarter Claims"));
        } else {
            assert_eq!(refusal.code, "FMINE-REF-208");
            assert!(refusal.what.contains("Lumwana_Site_Visit_25092025.pdf:p39"));
        }
    }

    let mut other = profile.documents[0].clone();
    other.file.clone_from(&alternative_aif);
    other.sha256 = fmine_core::hash::sha256(b"invented alternate AIF").to_hex();
    let mut checked_other = transcript.documents[0].clone();
    checked_other.file.clone_from(&other.file);
    checked_other.sha256.clone_from(&other.sha256);
    let ownership = transcript
        .agreement
        .accepted
        .iter_mut()
        .find(|row| row.quantity == recovery::OWNERSHIP_QUANTITY)
        .expect("ownership reading");
    ownership.locator.doc.clone_from(&other.file);
    ownership.doc_sha256.clone_from(&other.sha256);
    profile.documents.push(other);
    transcript.documents.push(checked_other);
    let refusal = recovery::assess(&profile, Some(&transcript), &[])
        .expect_err("Barrick ownership requires its named filing");
    assert_eq!(refusal.code, "FMINE-REF-208");
    assert!(refusal.what.contains(aif_file));
}

#[test]
fn direct_api_rejects_malformed_through_before_corpus_io() {
    let unavailable =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("unavailable_recovery_workspace");
    let (mut p, t, cells) = fixture();
    for through in [
        "2026", "2026Q0", "2026Q5", "202AQ1", "2026Q1x", "2026q1", " 2026Q1", "2026Q1 ",
    ] {
        assert_eq!(
            recovery::run_public(&unavailable, "barrick", Some(through))
                .expect_err("syntax precedes source I/O")
                .code,
            "FMINE-REF-107",
            "{through:?}"
        );
        p.through = Some(through.into());
        assert_eq!(
            recovery::assess(&p, Some(&t), &cells)
                .expect_err("active direct profile bound")
                .code,
            "FMINE-REF-107",
            "{through:?}"
        );
        assert!(
            recovery::assess(&p, None, &cells)
                .expect("no registered recovery inputs")
                .is_none()
        );
    }
}

#[test]
fn inherited_quantified_uu_survives_model_and_json() {
    let (p, t, mut cells) = fixture();
    let risk = UuTerm {
        scenario_id: "synthetic-source-risk".into(),
        description: "Invented, explicitly quantified source downside".into(),
        downside_exposure_usd_m: 12.5,
        trigger_indicator: "Synthetic source scenario".into(),
    };
    cells[0].claim.uu_terms.push(risk.clone());
    let report = assessed(&p, &t, &cells);
    let projection = report.quarters[0].outcome.as_ref().expect("models");
    for model in [
        &projection.constant_tails,
        &projection.grade_dependent_tails,
    ] {
        assert!(model.uu_terms.contains(&risk));
    }
    let json = report.to_json();
    let occurrences = json
        .split("\"scenario_id\":\"synthetic-source-risk\"")
        .skip(1)
        .collect::<Vec<_>>();
    assert_eq!(
        occurrences.len(),
        3,
        "one operating Claim and both projections retain the inherited amount"
    );
    for tail in occurrences {
        let term = tail.split_once('}').expect("closed inherited amount").0;
        assert!(term.contains("\"monetary_downside\":\"source_estimate\""));
        assert!(term.contains("\"downside_exposure_usd_m\":{\"v\":12.5"));
        assert!(term.contains("\"rule\":\"recovery.inherited_uu\""));
        assert!(term.contains("\"rules_version\":\"public-recovery/1\""));
        assert!(term.contains("\"in\":["));
    }
    assert!(
        json.contains("\"monetary_downside\":\"unquantified\""),
        "the model's separate omitted-mechanism term remains unquantified"
    );
    assert_parent_definitions(&report);
}

const INSPECTION_ISSUER: &str = "invented_recovery";
const INSPECTION_PDF: &str = "Synthetic_Recovery.pdf";
const INSPECTION_WORKBOOK: &str = "Synthetic_Recovery_Stats.xlsx";

/// Registered public-source adapter over invented evidence. The reserved `synthetic` issuer deliberately
/// marks workbook values Unknown, so it cannot exercise positive operating-model projection admission.
fn inspection_workspace(doc: &str, file: &str) -> PathBuf {
    use fmine_io::xlsx::{MinimalCell, MinimalSheet, MinimalStyles, build_minimal_xlsx_styled};
    // The clock alone is not unique: macOS reports it in microseconds, so two tests starting together shared a
    // root, and one test's tampered document reached the other.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "fmine-recovery-inspection-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("test clock")
            .as_nanos()
    ));
    let registry = synthetic::write_issuer_workspace(&root).expect("registered fixture");
    let text = |value: &str| MinimalCell::Text(value.into());
    let numeric = |value: &str, xf| MinimalCell::Styled {
        raw: value.into(),
        xf,
    };
    let workbook = build_minimal_xlsx_styled(
        &[MinimalSheet {
            name: "Minestats4".into(),
            hidden: false,
            cells: vec![
                ("A1".into(), text("Mine Statistics (Copper)")),
                ("B2".into(), text("Lumwana")),
                ("A3".into(), text("For the three months ended March 31,")),
                ("B3".into(), MinimalCell::Number(2025.0)),
                ("A4".into(), text("Average grade (percent)")),
                ("A5".into(), text("Processed")),
                ("B5".into(), numeric("0.62", 0)),
                ("A6".into(), text("Recovery rate (percent)")),
                ("B6".into(), numeric("90", 1)),
                ("A7".into(), text("Tonnes processed (thousands)")),
                ("B7".into(), numeric("6000", 1)),
                ("A8".into(), text("Production (thousands of tonnes)")),
                ("B8".into(), numeric("33", 1)),
            ],
        }],
        Some(&MinimalStyles {
            num_fmts: vec![],
            xfs: vec![2, 1],
        }),
    );
    std::fs::write(root.join("corpus").join(file), &workbook).expect("workbook");
    let doc_bytes =
        b"Invented annual recovery history and full-site ownership context, not a public document.";
    let sha = fmine_core::hash::sha256(doc_bytes).to_hex();
    std::fs::write(root.join("corpus").join(doc), doc_bytes).expect("document");
    let mut sources = std::fs::read_to_string(&registry)
        .expect("source registry")
        .replace(
            "issuer = \"synthetic\"",
            &format!("issuer = \"{INSPECTION_ISSUER}\""),
        );
    sources.push_str(&format!("\n[[source]]\nfile = \"{file}\"\nkind = \"mine_stats\"\nquarter = \"2025Q1\"\npath = \"{file}\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\n\n[[subject]]\nname = \"Lumwana\"\n\n[[document]]\nfile = \"{doc}\"\nkind = \"aif\"\nurl = \"https://example.invalid/{doc}\"\nurl_basis = \"W1 table\"\npublished_at = \"2025-01-01\"\npublished_at_basis = \"FACT: invented fixture date\"\npages = 38\nbytes = {}\nsha256 = \"{sha}\"\n", workbook.len(), fmine_core::hash::sha256(&workbook).to_hex(), doc_bytes.len()));
    std::fs::write(
        root.join("registries/sources")
            .join(format!("{INSPECTION_ISSUER}.toml")),
        sources,
    )
    .expect("source metadata");
    let (_, readings, _) = fixture();
    let mut entries =
        format!("schema = \"fmine.transcriptions.v1\"\nissuer = \"{INSPECTION_ISSUER}\"\n");
    for mut reading in readings.agreement.accepted {
        if reading.quantity == recovery::OWNERSHIP_QUANTITY {
            reading.locator.page = 38;
            reading.locator.table = "Copper Mineral Reserves".into();
            reading.locator.row = "Lumwana surface (100%)".into();
            reading.locator.col = "Based on attributable tonnes".into();
        }
        let at = &reading.locator;
        for reader in ["synthetic-reader-a", "synthetic-reader-b"] {
            entries.push_str(&format!("\n[[entry]]\ndoc = \"{doc}\"\ndoc_sha256 = \"{sha}\"\npage = {}\ntable = \"{}\"\nrow = \"{}\"\ncol = \"{}\"\ntoken = \"{}\"\nquantity = \"{}\"\nunit = \"{}\"\nbasis = \"{}\"\nperiod = \"{}\"\nreader = \"{reader}\"\n", at.page, at.table, at.row, at.col, reading.token, reading.quantity, reading.unit, reading.basis, reading.period));
        }
    }
    std::fs::create_dir_all(root.join("registries/transcriptions")).expect("readings directory");
    std::fs::write(
        root.join("registries/transcriptions")
            .join(format!("{INSPECTION_ISSUER}.toml")),
        entries,
    )
    .expect("two readers");
    root
}

#[test]
fn registered_recovery_replays_the_values_and_periods_in_json_and_ndjson() {
    use fmine_public::citation::{audit_citations_ndjson_reader, audit_workbook_citations};
    let root = inspection_workspace("History_100%.pdf", INSPECTION_WORKBOOK);
    let profile = fmine_public::sources::load_issuer_profile(&root, INSPECTION_ISSUER).unwrap();
    let report = recovery::run_public(&root, INSPECTION_ISSUER, None).unwrap();
    let sha = &report.quarters[0].inputs[0]
        .key
        .reporting_vintage
        .file_sha256;
    let data = format!(
        r#"{{"issuer":"{INSPECTION_ISSUER}","sources":[{{"file":"{INSPECTION_WORKBOOK}","sha256":"{sha}"}}],"recovery":{}}}"#,
        report.to_json()
    );
    let audit = |s: &str| {
        audit_workbook_citations(s, profile.clone(), &root)
            .unwrap()
            .findings
    };
    assert_eq!(audit(&data), []);
    let period = data.replacen(r#""first_month":"1""#, r#""first_month":"2""#, 1);
    let variance = data.replacen(r#""v":"44/29296875""#, r#""v":"0""#, 1);
    for changed in [&period, &variance] {
        assert_ne!(changed, &data);
        let issues = audit(changed);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, "recovery_replay_mismatch");
    }
    let stream = format!("{data}\n{variance}\n{data}\n");
    let checked =
        audit_citations_ndjson_reader(stream.as_bytes(), Some((&profile, &root))).unwrap();
    assert_eq!(checked.records, 3);
    assert_eq!(checked.findings.len(), 1);
    assert_eq!(checked.findings[0].path, "line[2]:$.recovery");
}

#[test]
fn recovery_preserves_page_citations_when_pdf_filename_is_escaped() {
    let doc = "Synthetic_Recovery_100%.pdf";
    let root = inspection_workspace(doc, INSPECTION_WORKBOOK);
    let report =
        recovery::run_public(&root, INSPECTION_ISSUER, None).expect("source-bound recovery");
    assert!(report.quarters[0].outcome.is_ok());
    let [ownership] = report.ownership.anchors.as_slice() else {
        panic!("the ownership Claim should cite exactly one PDF location");
    };
    assert_eq!(ownership.artifact_path, doc);
    assert_eq!(
        ownership.locator,
        "p38:Copper Mineral Reserves:Lumwana surface (100%25)/Based on attributable tonnes"
    );
    assert!(report.training[0].head.anchors.iter().any(|source| {
        source.artifact_path == doc
            && source.locator.starts_with("p1:")
            && source.locator.ends_with(":2013/Head Grade (%25 Cu)")
    }));

    let payload = fmine_io::omf::json::parse(report.to_json().as_bytes()).expect("payload JSON");
    let source = payload.get("ownership_source").expect("ownership reading");
    let cited = source.get("at").expect("printed ownership location");
    let ownership_inputs = payload
        .get("ownership_claim")
        .and_then(|claim| claim.get("value"))
        .and_then(|value| value.get("in"))
        .and_then(fmine_io::omf::json::Json::as_array)
        .expect("ownership derivation sources");
    assert_eq!(ownership_inputs, std::slice::from_ref(cited));
}

#[cfg(unix)]
#[test]
fn recovery_reads_a_registered_workbook_with_a_colon_in_its_filename() {
    let file = "Synthetic_Recovery:Stats.xlsx";
    let root = inspection_workspace(INSPECTION_PDF, file);
    let report = recovery::run_public(&root, INSPECTION_ISSUER, None).expect("recovery report");
    assert_eq!(report.quarters.len(), 1);
    let quarter = &report.quarters[0];
    assert!(quarter.outcome.is_ok(), "{:?}", quarter.outcome);
    assert_eq!(quarter.inputs.len(), 4);
    assert!(quarter.inputs.iter().all(|c| c.locator.starts_with(file)));
}

#[test]
fn recovery_refuses_pending_competing_or_ownership_readings() {
    let root = inspection_workspace(INSPECTION_PDF, INSPECTION_WORKBOOK);
    let args = ["recovery", "gap", "--issuer", INSPECTION_ISSUER].map(str::to_owned);
    let baseline = fmine_cli::invoke(&args, &root).0;
    assert_eq!(baseline.exit_code, 0, "{}", baseline.to_json());
    assert!(baseline.payload_json.contains("\"computed\":{\"v\":1,"));

    let registry = root.join(format!(
        "registries/transcriptions/{INSPECTION_ISSUER}.toml"
    ));
    let entries = std::fs::read_to_string(&registry).expect("two-reader registry");
    let entry = |quantity: &str| {
        entries
            .split("\n[[entry]]\n")
            .find(|entry| {
                entry.contains(&format!("quantity = \"{quantity}\""))
                    && entry.contains("reader = \"synthetic-reader-a\"")
            })
            .expect("fixture quantity")
    };
    let quantity = "recovery_lumwana_2013_head_grade_pct";
    let competing = entry(quantity)
        .replace("row = \"2013\"", "row = \"2013 alternate\"")
        .replace("synthetic-reader-a", "synthetic-reader-c");
    let unrelated = competing.replace(quantity, "unrelated_grade");
    std::fs::write(&registry, format!("{entries}\n[[entry]]\n{unrelated}"))
        .expect("unrelated pending reading");
    assert_eq!(
        fmine_cli::invoke(&args, &root).0.to_json(),
        baseline.to_json()
    );

    let header = entries
        .split("\n[[entry]]\n")
        .next()
        .expect("registry header");
    for (body, location, reader) in [
        (
            format!("{entries}\n[[entry]]\n{competing}"),
            "2013 alternate",
            "synthetic-reader-c",
        ),
        (
            format!(
                "{header}\n[[entry]]\n{}",
                entry(recovery::OWNERSHIP_QUANTITY)
            ),
            "Lumwana surface (100%25)",
            "synthetic-reader-a",
        ),
    ] {
        std::fs::write(&registry, body).expect("pending recovery reading");
        let report = fmine_cli::invoke(&args, &root).0;
        let refusal = report.refusal.expect("recovery reading needs agreement");
        assert_eq!(refusal.code, "FMINE-REF-202");
        assert!(refusal.what.contains(location), "{}", refusal.what);
        assert!(refusal.what.contains(reader), "{}", refusal.what);
    }
}

#[test]
fn recovery_command_checks_only_selected_pdf_evidence() {
    let root = inspection_workspace(INSPECTION_PDF, INSPECTION_WORKBOOK);
    let args = ["recovery", "gap", "--issuer", INSPECTION_ISSUER].map(str::to_owned);
    let baseline = fmine_cli::invoke(&args, &root).0;
    assert_eq!(baseline.exit_code, 0, "{}", baseline.to_json());
    assert!(baseline.payload_json.contains("\"computed\":{\"v\":1,"));

    let sources = root.join(format!("registries/sources/{INSPECTION_ISSUER}.toml"));
    let registry = root.join(format!(
        "registries/transcriptions/{INSPECTION_ISSUER}.toml"
    ));
    let filename = "Unavailable_Reserve_Disclosure.pdf";
    let contents = b"invented unrelated disclosure";
    let sha = fmine_core::hash::sha256(contents).to_hex();
    let metadata = std::fs::read_to_string(&sources).expect("source metadata");
    std::fs::write(
        &sources,
        format!(
            r#"{metadata}
[[document]]
file = "{filename}"
kind = "aif"
url = "https://example.invalid/{filename}"
url_basis = "W1 table"
published_at = "2025-01-01"
published_at_basis = "FACT: invented fixture date"
pages = 1
bytes = {bytes}
sha256 = "{sha}"
"#,
            bytes = contents.len(),
        ),
    )
    .expect("register unrelated source");
    let entries = std::fs::read_to_string(&registry).expect("recovery readings");
    let with_unrelated = format!(
        r#"{entries}
[[entry]]
doc = "{filename}"
doc_sha256 = "{sha}"
page = 1
table = "Invented reserves"
row = "Total"
col = "2025"
token = "1"
quantity = "reserve_total"
unit = "Moz"
basis = "100%"
period = "2025FY"
reader = "synthetic-reader-a"
"#
    );
    std::fs::write(&registry, &with_unrelated).expect("unrelated reading");
    assert_eq!(
        fmine_cli::invoke(&args, &root).0.to_json(),
        baseline.to_json()
    );

    let profile = fmine_public::load_issuer_profile(&root, INSPECTION_ISSUER).expect("profile");
    assert_eq!(
        fmine_public::transcribe::load_transcription_report(&profile, &root)
            .expect_err("the full public transcription loader checks all cited PDFs")
            .code,
        "FMINE-REF-506"
    );

    let selected = entries
        .split("\n[[entry]]\n")
        .find(|entry| {
            entry.contains("quantity = \"recovery_lumwana_2013_head_grade_pct\"")
                && entry.contains("reader = \"synthetic-reader-a\"")
        })
        .expect("selected reading");
    let conflicting = selected
        .replace("recovery_lumwana_2013_head_grade_pct", "unrelated_quantity")
        .replace("synthetic-reader-a", "synthetic-reader-c");
    std::fs::write(
        &registry,
        format!("{with_unrelated}\n[[entry]]\n{conflicting}"),
    )
    .expect("conflicting reading at a selected locator");
    let refused = fmine_cli::invoke(&args, &root).0;
    let refusal = refused.refusal.expect("selected reader conflict");
    assert_eq!(refusal.code, "FMINE-REF-202");
    assert!(refusal.what.contains("synthetic-reader-c"));
    assert!(refusal.what.contains("quantity"));

    std::fs::write(&registry, &with_unrelated).expect("restore agreeing selected readings");
    let selected_pdf = root.join("corpus/Synthetic_Recovery.pdf");
    let mut tampered = std::fs::read(&selected_pdf).expect("selected PDF");
    tampered[0] ^= 1;
    std::fs::write(selected_pdf, tampered).expect("modify one selected PDF byte");
    let refused = fmine_cli::invoke(&args, &root).0;
    let refusal = refused.refusal.expect("selected evidence digest mismatch");
    assert_eq!(refusal.code, "FMINE-REF-505");
    assert!(refusal.what.contains("Synthetic_Recovery.pdf"));
}

fn inspected(root: &Path, view: &str, id: &str, synthetic: bool) -> fmine_cli::Envelope {
    let mut args = vec!["claim".into(), view.into(), id.into()];
    if synthetic {
        args.push("--synthetic".into());
    } else {
        args.extend(["--issuer".into(), INSPECTION_ISSUER.into()]);
    }
    args.extend([
        "--workspace".into(),
        root.display().to_string(),
        "--format".into(),
        "json".into(),
    ]);
    let (envelope, _) = fmine_cli::invoke(&args, Path::new("unavailable-default"));
    envelope
}

fn inspection_field<'a>(json: &'a str, key: &str) -> &'a str {
    json.split_once(&format!("\"{key}\":\""))
        .expect("named JSON scalar")
        .1
        .split('"')
        .next()
        .expect("quoted scalar")
}

fn inspection_body(json: &str) -> Vec<u8> {
    let body = inspection_field(json, "canonical_body_hex");
    (0..body.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&body[at..at + 2], 16).expect("hex body"))
        .collect()
}

#[test]
fn recovery_claim_inspection_resolves_every_category_and_transitive_sources() {
    use fmine_core::id::{ObjectId, PrefixKind};
    let root = inspection_workspace(INSPECTION_PDF, INSPECTION_WORKBOOK);
    let profile = fmine_public::load_issuer_profile(&root, INSPECTION_ISSUER).expect("profile");
    let source_report =
        fmine_public::run_public_assurance(&profile, &root).expect("verified report");
    let report = source_report
        .recovery
        .as_ref()
        .expect("recovery in assurance");
    let row = &report.quarters[0];
    let operating = row.operating.as_ref().expect("typed operating inputs");
    let models = row.outcome.as_ref().expect("derived projections");
    let selections = [
        (
            report.ownership.claim_id,
            report.ownership.canonical_body(),
            "ownership",
        ),
        (
            report.training[0].head.claim_id,
            report.training[0].head.canonical_body(),
            "training",
        ),
        (report.fit.claim_id, report.fit.canonical_body(), "fit"),
        (
            operating.head.claim_id,
            operating.head.canonical_body(),
            "operating",
        ),
        (
            models.constant_tails.claim_id,
            models.constant_tails.canonical_body(),
            "projection",
        ),
        (
            models.grade_dependent_tails.claim_id,
            models.grade_dependent_tails.canonical_body(),
            "projection",
        ),
    ];
    for (id, expected_body, category) in selections {
        for view in ["show", "why", "trace"] {
            let envelope = inspected(&root, view, &id.to_string(), false);
            assert_eq!(envelope.exit_code, 0, "{category} {view}: {envelope:?}");
            assert!(envelope.anchor_id.is_none());
            assert!(envelope.certificate.is_none());
            let json = &envelope.payload_json;
            assert_eq!(
                inspection_field(json, "recovery_digest"),
                report.digest().to_hex()
            );
            assert_eq!(
                inspection_field(json, "source_identity_state_root"),
                source_report.ledger_anchor.state_root.to_hex()
            );
            assert_eq!(
                inspection_field(json, "source_identity_anchor_id"),
                source_report.ledger_anchor.anchor_id().to_string()
            );
            assert!(json.contains("\"recovery_in_identity_certificate\":false"));
            assert!(json.contains("\"descriptive_only\":true"));
            assert_eq!(inspection_field(json, "category"), category);
            assert_eq!(inspection_field(json, "claim_id"), id.to_string());
            assert_eq!(inspection_body(json), expected_body);
            assert_eq!(
                ObjectId::from_canonical_bytes(PrefixKind::Claim, &inspection_body(json)),
                id
            );
            assert!(envelope.next_actions.iter().all(|action| {
                action
                    .command
                    .contains(&format!("--issuer {INSPECTION_ISSUER}"))
            }));
            for flag in [
                "reserve_disclosure_claim",
                "execution_authorized",
                "geotechnical_signoff",
                "regulatory_compliance_claim",
            ] {
                assert!(envelope.to_json().contains(&format!("\"{flag}\":false")));
            }
        }
    }
    let show = inspected(
        &root,
        "show",
        &models.constant_tails.claim_id.to_string(),
        false,
    );
    assert!(
        show.payload_json
            .contains("\"gap_pp\":{\"point\":\"539/155\"")
    );
    let why = inspected(&root, "why", &report.fit.claim_id.to_string(), false);
    assert!(why.payload_json.contains("\"assessment\":null"));
    assert!(why.payload_json.contains("\"decision_context\":null"));
    assert!(
        why.payload_json
            .contains("\"canonical_id_guard\":{\"status\":\"passed\"")
    );
    assert!(
        why.payload_json
            .contains("\"public_export_guard\":{\"status\":\"passed\"")
    );
    let source_why = inspected(&root, "why", &operating.head.claim_id.to_string(), false);
    assert!(
        source_why
            .payload_json
            .contains("\"color\":{\"status\":\"refused\""),
        "registered source assertions do not acquire a color: {}",
        source_why.payload_json
    );
    assert!(source_why.payload_json.contains("FMINE-REF-205"));
    let trace = inspected(
        &root,
        "trace",
        &models.constant_tails.claim_id.to_string(),
        false,
    );
    assert!(trace.payload_json.contains("\"complete_for_claim\":true"));
    assert!(trace.payload_json.contains("\"unresolved_parents\":[]"));
    assert!(trace.payload_json.contains("\"unanchored_leaves\":[]"));
    for id in [
        report.fit.claim_id,
        report.ownership.claim_id,
        report.training[0].head.claim_id,
        operating.head.claim_id,
        row.inputs[0].claim.claim_id,
    ] {
        assert!(
            trace
                .payload_json
                .contains(&format!("\"claim_id\":\"{id}\"")),
            "transitive ancestor {id}"
        );
    }
    for source in ["Synthetic_Recovery.pdf", "Synthetic_Recovery_Stats.xlsx"] {
        assert!(trace.payload_json.contains(source));
    }
    let original = &row.inputs[0];
    let workbook = inspected(&root, "show", &original.claim.claim_id.to_string(), false);
    assert_eq!(
        workbook.anchor_id,
        Some(source_report.ledger_anchor.anchor_id().to_string())
    );
    assert!(workbook.payload_json.contains(&original.to_json()));
    assert!(
        workbook
            .payload_json
            .contains("\"read_mode\":\"verified_source_projection\"")
    );
    let absent = inspected(&root, "show", &report.fit.claim_id.to_string(), true);
    assert_eq!(
        absent.refusal.expect("no cross-snapshot fallback").code,
        "FMINE-REF-201"
    );
}

#[test]
fn recovery_claim_inspection_refuses_changed_or_missing_registered_evidence() {
    let root = inspection_workspace(INSPECTION_PDF, INSPECTION_WORKBOOK);
    let profile = fmine_public::load_issuer_profile(&root, INSPECTION_ISSUER).expect("profile");
    let report = fmine_public::run_public_assurance(&profile, &root).expect("source report");
    let id = report.recovery.expect("recovery").fit.claim_id.to_string();
    for file in ["Synthetic_Recovery.pdf", "Synthetic_Recovery_Stats.xlsx"] {
        let path = root.join("corpus").join(file);
        let original = std::fs::read(&path).expect("original evidence");
        let mut changed = original.clone();
        changed[0] ^= 1;
        std::fs::write(&path, changed).expect("tampered evidence");
        for view in ["show", "why", "trace"] {
            let envelope = inspected(&root, view, &id, false);
            assert_eq!(
                envelope.refusal.expect("source hash refusal").code,
                "FMINE-REF-505"
            );
            assert_eq!(envelope.payload_json, "null");
        }
        std::fs::write(&path, original).expect("restore fixture evidence");
        let held = path.with_extension("held-for-test");
        std::fs::rename(&path, &held).expect("make fixture source unavailable");
        assert_eq!(
            inspected(&root, "show", &id, false)
                .refusal
                .expect("absent source")
                .code,
            "FMINE-REF-506"
        );
        std::fs::rename(&held, &path).expect("restore fixture source");
    }
}

#[test]
#[ignore = "requires the verified public PDFs/workbooks and local two-reader transcription registry"]
fn real_lumwana_matches_independent_source_oracle() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let report =
        recovery::run_public(&root, "barrick", Some("2026Q2")).expect("registered source inputs");
    assert!(!report.synthetic);
    assert_eq!(report.training.len(), 10);
    assert_eq!(report.transcriptions.len(), 20);
    assert_eq!(report.documents.len(), 2);
    assert_parent_definitions(&report);
    // NL-2 orders issuer assertions below modelled evidence: derivation cannot promote the inputs.
    // Estimated knowledge and the explicit calibration field retain the model interpretation.
    assert_eq!(report.fit.evidence, EvidenceClass::ISSUER);
    assert_eq!(report.fit.state, KnowledgeState::Estimated);
    assert!(report.to_json().contains("uncalibrated_descriptive_model"));
    known!(report.fit.value.mean_head, 11, 20);
    known!(report.fit.value.constant_tails, 9073, 250000);
    known!(report.fit.value.intercept, 1255041, 110500000);
    known!(report.fit.value.slope, 10019, 221000);
    let sse = rat(423083529, 5525000000000);
    assert_eq!(
        report.fit.value.residual_sample_variance_at_printed,
        sse.checked_div(rat(9, 1)).expect("n-1")
    );
    assert_eq!(
        report.fit.value.regression_error_variance_at_printed,
        sse.checked_div(rat(8, 1)).expect("n-2")
    );
    for (sd, independent) in [
        (
            report.fit.value.residual_sample_sd_at_printed,
            0.002_916_927_690_108_424,
        ),
        (
            report.fit.value.regression_error_sd_at_printed,
            0.003_093_869_024_859_718_5,
        ),
    ] {
        assert!((sd.approx.value() - independent).abs() < 1e-17);
        assert!(sd.enclosure[0].value() <= independent && independent <= sd.enclosure[1].value());
    }
    // These derived rational gaps were frozen from PDF + raw XLSX reads before inspecting Rust.
    let expected = [
        ("2023Q1", 3277, 950, 135297, 24700),
        ("2023Q2", -323, 1250, 107709, 552500),
        ("2023Q3", 3302, 1375, 3302, 1375),
        ("2023Q4", 8477, 1350, 140627, 22100),
        ("2024Q1", 3227, 1025, 1063832, 226525),
        ("2024Q2", 7802, 1125, 219413, 27625),
        ("2024Q3", 2852, 1325, 680387, 292825),
        ("2024Q4", 3352, 1775, 340032, 392275),
        ("2025Q1", 3752, 1425, 259699, 104975),
        ("2025Q2", 4327, 1675, 655697, 370175),
        ("2025Q3", 4127, 1650, 424363, 243100),
        ("2025Q4", 5552, 1625, 976517, 359125),
        ("2026Q1", 4202, 1475, 828452, 325975),
        ("2026Q2", 5327, 1600, 1903679, 707200),
    ];
    assert_eq!(report.quarters.len(), expected.len());
    let mut unknown_sign_a = Vec::new();
    let mut unknown_sign_b = Vec::new();
    for (quarter, (period, an, ad, bn, bd)) in report.quarters.iter().zip(expected) {
        assert_eq!(quarter.period.code(), period);
        assert_eq!(
            quarter.release,
            if period.starts_with("2023") {
                period.replacen("2023", "2024", 1)
            } else {
                period.into()
            }
        );
        assert_eq!(quarter.inputs.len(), 4);
        let projection = quarter.outcome.as_ref().expect("source-supported quarter");
        known!(projection.constant_tails.value.gap_pp, an, ad);
        known!(projection.grade_dependent_tails.value.gap_pp, bn, bd);
        for model in [
            &projection.constant_tails,
            &projection.grade_dependent_tails,
        ] {
            assert_eq!(model.evidence, EvidenceClass::ISSUER);
            assert_eq!(model.state, KnowledgeState::Estimated);
            assert!(report.fit.anchors.iter().all(|a| model.anchors.contains(a)));
            assert!(
                quarter.inputs.iter().all(|c| c
                    .claim
                    .anchors
                    .iter()
                    .all(|a| model.anchors.contains(a)))
            );
        }
        if projection
            .constant_tails
            .value
            .gap_pp
            .interval
            .contains(rat(0, 1))
            .expect("bounds")
        {
            unknown_sign_a.push(period);
        }
        if projection
            .grade_dependent_tails
            .value
            .gap_pp
            .interval
            .contains(rat(0, 1))
            .expect("bounds")
        {
            unknown_sign_b.push(period);
        }
    }
    assert_eq!(unknown_sign_a, ["2023Q2"]);
    assert_eq!(unknown_sign_b, ["2023Q2", "2024Q4"]);
    let last = &report
        .quarters
        .last()
        .expect("2026Q2")
        .outcome
        .as_ref()
        .expect("model")
        .grade_dependent_tails
        .value;
    known!(last.copper_difference_kt, 6611477167, 5525000000);
    known!(last.fraction_of_reported_output, 6611477167, 226525000000);
    let again = recovery::run_public(&root, "barrick", Some("2026Q2")).expect("repeat");
    assert_eq!(report.digest(), again.digest());
    assert_eq!(report.to_json(), again.to_json());
}

/// Public-API command contracts belong beside the source-adapter acceptance tests.
mod cli_contract {
    use std::path::PathBuf;

    use fmine_cli::{CliCommand, invoke, parse_args};
    use fmine_public::sources::registry_path;

    const FLAGS: &str = "{\"reserve_disclosure_claim\":false,\"execution_authorized\":false,\
                         \"geotechnical_signoff\":false,\"regulatory_compliance_claim\":false}";

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf()
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    fn no_corpus_workspace(tag: &str) -> PathBuf {
        let ws = std::env::temp_dir().join(format!("fmine-cli-{tag}-{}", std::process::id()));
        let reg = registry_path(&ws, "barrick");
        std::fs::create_dir_all(reg.parent().expect("dir")).expect("registry dir");
        std::fs::copy(registry_path(&workspace_root(), "barrick"), &reg).expect("copy registry");
        ws
    }

    #[test]
    fn test_recovery_command_preserves_models_citations_and_authority_boundary() {
        let query = args(&["recovery", "gap", "--synthetic"]);
        let (env, _) = invoke(&query, &workspace_root());
        assert_eq!((env.status, env.exit_code), ("ok", 0), "{}", env.to_json());
        assert_eq!(env.verb, "recovery gap");
        for required in [
            "\"schema\":\"fmine.recovery.gap.v1\"",
            "\"lane\":\"synthetic\"",
            "\"constant_tails\":{",
            "\"grade_dependent_tails\":{",
            "\"gap_pp\":{\"point\":{",
            "\"source_claims\":[{",
            "\"training_inputs\":[{",
            "\"anchors\":[{",
            "\"descriptive_only\":true",
            "\"identifying\":false",
            "\"calibration\":\"uncalibrated_descriptive_model\"",
            "conservative input-rounding enclosures, not confidence or prediction intervals",
            "\"monetary_downside\":\"unquantified\"",
        ] {
            assert!(env.payload_json.contains(required), "missing {required}");
        }
        assert!(env.anchor_id.is_none());
        assert!(env.certificate.is_none());
        assert_eq!(env.no_claim, Some(fmine_metrics::recovery::NO_CLAIM));
        assert!(env.to_json().contains(FLAGS));
        let digest = fmine_public::recovery::run_synthetic()
            .expect("synthetic recovery")
            .digest()
            .to_hex();
        assert!(
            env.payload_json
                .contains(&format!("\"digest\":\"{digest}\""))
        );
        assert_eq!(invoke(&query, &workspace_root()).0, env);
    }

    #[test]
    fn price_sensitivity_cli_matches_exact_fraction_oracle_and_preserves_sources() {
        let executable = std::env::current_exe().expect("test executable");
        let binary = std::env::var_os("FMINE_TEST_BINARY")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                executable
                    .ancestors()
                    .find(|p| p.file_name().is_some_and(|n| n == "deps" || n == "build"))
                    .and_then(std::path::Path::parent)
                    .expect("Cargo output directory")
                    .join(format!("fmine{}", std::env::consts::EXE_SUFFIX))
            });
        let oracle = r#"
import json, subprocess, sys
from fractions import Fraction as Q

def run(extra=(), code=0):
    p = subprocess.run([sys.argv[1], 'recovery', 'gap', '--synthetic', *extra, '--json'],
                       text=True, capture_output=True)
    assert p.returncode == code, (extra, p.returncode, p.stdout, p.stderr)
    e = json.loads(p.stdout)
    assert e['exit_code'] == code
    assert e['anchor_id'] is None and e['certificate'] is None
    assert e['flags'] == {name: False for name in (
        'reserve_disclosure_claim', 'execution_authorized',
        'geotechnical_signoff', 'regulatory_compliance_claim')}
    return p.stdout, e['payload']

base_raw, base = run()
options = ['--price', 'low=4.00', '--price', 'high=5.50']
raw, report = run(options)
assert report['schema'] == 'fmine.recovery.price-sensitivity.v1'
assert report['base_recovery_digest'] == base['digest']
assert report['recovery'] == base
start = base_raw.index('"payload":') + len('"payload":')
_, length = json.JSONDecoder().raw_decode(base_raw[start:])
assert base_raw[start:start + length] in raw  # Original source report bytes survive.
assert run(options) == (raw, report)
assert run(['--price', 'high=5.50', '--price', 'low=4.00']) == (raw, report)
_, changed = run(['--price', 'low=4.00', '--price', 'high=6.00'])
assert changed['digest'] != report['digest'] and changed['recovery'] == base

prices = {p['claim']['value']['scenario']: p['claim'] for p in report['prices']}
assert set(prices) == {'low', 'high'}
assert {p['declared_token'] for p in report['prices']} == {'4.00', '5.50'}
for name, amount in [('low', Q(4)), ('high', Q(11, 2))]:
    p = prices[name]
    assert Q(p['value']['value']) == amount and p['value']['unit'] == 'usd_per_lb'
    assert p['evidence'] == 'Assumed' and p['value']['market_observation'] is False
    assert p['parents'] == [] and p['anchors']

# Independently derive synthetic copper differences from processed=6000 kt,
# h=.62%, R=90%, mean tails=.04044%, and OLS tails=.03232+.014*h.
h, lost = Q('0.62'), Q(1, 10)
copper = {'constant_tails': 6000 * (h * lost - Q('0.04044')) / 100,
          'grade_dependent_tails': 6000 * (h * lost - Q('0.03232') - Q('0.014') * h) / 100}
assert copper == {'constant_tails': Q('1.2936'), 'grade_dependent_tails': Q('1.26')}
rows = report['results']
assert len(rows) == 4
assert {(r['quarter'], r['model'], r['scenario']) for r in rows} == {
    ('2025Q1', model, name) for model in copper for name in prices}
assert len({r['claim']['claim_id'] for r in rows}) == len(rows)
def anchors(claim):
    return {(a.get('artifact_path', a.get('file')), a['sha256'], a['locator'])
            for a in claim['anchors']}
for row in rows:
    assert row['status'] == 'computed' and row['refusal'] is None
    claim, source, price = row['claim'], base['quarters'][0][row['model']], prices[row['scenario']]
    value = claim['value']
    assert value['subject'] == base['subject']
    assert value['period'] == {'year': 2025, 'first_month': 1, 'last_month': 3}
    assert value['ownership'] == source['ownership_basis'] == {'kind': 'full'}
    assert value['model'] == row['model'] and value['price'] == price['value']
    assert set(claim['parents']) == {source['claim_id'], price['claim_id']}
    assert anchors(claim) == anchors(source) | anchors(price)
    assert claim['evidence'] == 'Assumed' and claim['canonical_body_hex']
    metal, usd = value['copper_difference_kt'], value['value_difference_usd_m']
    assert Q(metal['point']) == copper[row['model']]
    # 1 kt = 10^9 g, one lb = 453.59237 g, USD millions divide by 10^6.
    factor = Q(100000000, 45359237) * Q(price['value']['value'])
    for endpoint in ('point', 'lo', 'hi'):
        assert Q(metal[endpoint]) == Q(source['copper_difference_kt'][endpoint]['v'])
        assert Q(usd[endpoint]) == Q(metal[endpoint]) * factor
    assert Q(usd['lo']) <= Q(usd['point']) <= Q(usd['hi'])
    assert source['copper_difference_kt']['closed'] is True
    assert not any(e[k] for e in (metal, usd) for k in ('lo_strict', 'hi_strict'))
for bad in [
    ['--price'], ['--price', 'low=-4'], ['--price', 'low=NaN'], ['--price', 'low=4e0'],
    ['--price', 'bad name=4'], ['--price', 'low=4', '--price', 'low=5'],
    ['--price', 'low=4', 'extra'], ['--price', 'low=4', '--site', 'Lumwana'],
    ['--price', 'low=4', '--synthetic'],
    [item for i in range(17) for item in ('--price', f'p{i}=4')],
]:
    _, error = run(bad, code=2)
    assert 'error' in error
print('PASS: exact recovery price points, signed-bound scaling, source retention, parents, scenarios and strict CLI')
"#;
        let output = std::process::Command::new("python3")
            .args(["-I", "-c", oracle])
            .arg(binary)
            .output()
            .expect("Python independent rational oracle");
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn test_recovery_command_requires_evidence_and_unambiguous_selectors() {
        let ws = no_corpus_workspace("recovery-no-corpus");
        let (env, _) = invoke(&args(&["recovery", "gap", "--issuer", "barrick"]), &ws);
        assert_eq!(env.status, "refused");
        assert_eq!(env.refusal.expect("missing source").code, "FMINE-REF-506");
        assert_eq!(env.payload_json, "null");
        assert!(env.anchor_id.is_none());
        assert!(env.certificate.is_none());
        let (command, _, _) = parse_args(
            &args(&[
                "recovery",
                "gap",
                "--issuer",
                "barrick",
                "--through",
                "2025Q4",
            ]),
            &workspace_root(),
        )
        .expect("retrospective workbook selection");
        assert_eq!(
            command,
            CliCommand::RecoveryGap {
                issuer: "barrick".into(),
                through: Some("2025Q4".into()),
            }
        );
        for bad in [
            vec!["recovery"],
            vec!["recovery", "gap"],
            vec!["recovery", "unknown", "--synthetic"],
            vec!["recovery", "gap", "--issuer", "unknown"],
            vec!["recovery", "gap", "--synthetic", "--issuer", "barrick"],
            vec!["recovery", "gap", "--synthetic", "--through", "2025Q4"],
            vec![
                "recovery",
                "gap",
                "--issuer",
                "barrick",
                "--through",
                "2025Q5",
            ],
            vec!["recovery", "gap", "--synthetic", "--site", "Lumwana"],
            vec!["recovery", "gap", "--synthetic", "--as-of", "2026-10-31"],
            vec!["recovery", "gap", "--synthetic", "extra"],
        ] {
            let (env, _) = invoke(&args(&bad), &workspace_root());
            assert_eq!(env.exit_code, 2, "{bad:?}: {}", env.to_json());
            assert!(env.payload_json.starts_with("{\"error\":"));
            assert!(env.anchor_id.is_none());
            assert!(env.certificate.is_none());
        }
    }
}
