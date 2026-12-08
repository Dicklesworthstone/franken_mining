//! Registered HTML disclosure checks and canonical-identity regression cases.
#![cfg(test)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn binary() -> PathBuf {
    if let Some(path) = std::env::var_os("FMINE_TEST_BINARY") {
        return path.into();
    }
    let executable = std::env::current_exe().expect("test executable");
    executable
        .ancestors()
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name == "deps" || name == "build")
        })
        .and_then(Path::parent)
        .expect("Cargo profile; set FMINE_TEST_BINARY")
        .join(format!("fmine{}", std::env::consts::EXE_SUFFIX))
}

fn oracle() -> Command {
    let mut command = Command::new("python3");
    command
        .arg("-I")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/html_lint_oracle.py"))
        .arg(binary());
    command
}

#[test]
fn html_disclosure_lint_passes_independent_source_and_draft_scenarios() {
    let output = oracle().output().expect("HTML lint oracle");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn html_metric_recognition_never_bypasses_canonical_claim_integrity() {
    let fixture = oracle()
        .arg("--fixture-only")
        .output()
        .expect("source fixture");
    assert!(
        fixture.status.success(),
        "{}",
        String::from_utf8_lossy(&fixture.stderr)
    );
    let root = PathBuf::from(String::from_utf8(fixture.stdout).unwrap().trim());
    let snapshot = fmine_public::html::run(&root, "html_test", Path::new("html-claims.toml"), None)
        .expect("HTML projection");
    let original = &snapshot
        .claims
        .iter()
        .find(|claim| claim.definition_id == "grade")
        .unwrap()
        .cell;
    let draft = format!(
        "Site A Q2 2025 100% basis processed grade is [2.50 g/t](fmine:{}).",
        original.claim.claim_id
    );
    let positive = fmine_public::lint::lint_cited(&draft, std::slice::from_ref(original));
    assert_eq!(
        positive.findings[0].verdict,
        fmine_public::lint::Verdict::Verified
    );
    let mut changed = original.clone();
    changed.key.unit = "percent".into();
    let refused = fmine_public::lint::lint_cited(&draft, &[changed]);
    assert_eq!(refused.findings[0].reason, "source_claim_identity_mismatch");
    let mut changed = original.clone();
    changed.claim.anchors[0].locator = "Table1!B7".into();
    let refused = fmine_public::lint::lint_cited(&draft, &[changed]);
    assert_eq!(refused.findings[0].reason, "source_claim_identity_mismatch");
}

#[test]
fn company_lint_requires_the_original_html_ownership_evidence() {
    use fmine_public::lint::{EqualityTargets, LintMode, Verdict, lint_cited, lint_html};

    let fixture = oracle()
        .arg("--company-fixture-only")
        .output()
        .expect("company source fixture");
    assert!(
        fixture.status.success(),
        "{}",
        String::from_utf8_lossy(&fixture.stderr)
    );
    let root = PathBuf::from(String::from_utf8(fixture.stdout).unwrap().trim());
    let snapshot = fmine_public::html::run(&root, "html_test", Path::new("html-claims.toml"), None)
        .expect("company HTML projection");
    let original = snapshot
        .claims
        .iter()
        .find(|claim| claim.definition_id == "rate_0_2")
        .unwrap();
    let amount = "US$120.00/oz";
    let draft = format!(
        "Total Gold FY2030 attributable AISC per ounce sold is [{amount}](fmine:{}).",
        original.cell.claim.claim_id
    );
    let source = std::slice::from_ref(original);
    assert_eq!(
        lint_html(&draft, source, LintMode::Cited).unwrap().findings[0].verdict,
        Verdict::Verified
    );
    // A company's name and an unprinted scalar key alone do not establish an attributable perimeter.
    assert_eq!(
        lint_cited(&draft, std::slice::from_ref(&original.cell)).findings[0].verdict,
        Verdict::BasisMismatch
    );
    let start = draft.find(amount).unwrap();
    let span = (start, start + amount.len());
    assert!(
        EqualityTargets::new(&draft)
            .get_html(span, original)
            .is_some()
    );
    assert!(
        EqualityTargets::new(&draft)
            .get(span, &original.cell)
            .is_none()
    );
    for mutation in 0..6 {
        let mut changed = original.clone();
        let owner = changed
            .interpretations
            .iter()
            .position(|i| i.role == "ownership")
            .unwrap();
        match mutation {
            0 => changed.interpretations[owner].source.text = "100%".into(),
            1 => changed.interpretations[owner].source.anchor.locator = "Table99!Z99".into(),
            2 => changed.interpretations[owner].value = "invented scalar interest".into(),
            3 => changed
                .interpretations
                .push(changed.interpretations[owner].clone()),
            4 => changed.mapping_source.locator = "claim:another_mapping:line:1".into(),
            _ => changed.cell.key.subject = "Total Copper".into(),
        }
        assert!(
            lint_html(&draft, &[changed.clone()], LintMode::Cited).is_err(),
            "mutation {mutation}"
        );
        assert!(
            EqualityTargets::new(&draft)
                .get_html(span, &changed)
                .is_none(),
            "mutation {mutation}"
        );
    }
}
