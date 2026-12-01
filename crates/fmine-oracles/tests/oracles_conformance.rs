#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-T cross-crate verification of `fmine-oracles` (known answers, metamorphic relations,
//! bitwise replay determinism `INV-010`, and workspace-wide `INV-002`/`006`/`011` conformance).

use fmine_oracles::conformance::run_non_claim_conformance_suite;
use fmine_oracles::known_answers::run_known_answer_suite;
use fmine_oracles::metamorphic::run_metamorphic_suite;

#[test]
fn test_fmine_oracles_known_answers_metamorphic_and_conformance_suites() {
    let ka1 = run_known_answer_suite().expect("known answers run");
    let ka2 = run_known_answer_suite().expect("known answers replay");
    assert!(ka1.all_passed, "failed oracles: {:?}", ka1.rows);
    assert_eq!(ka1.rows.len(), 10);
    assert_eq!(ka1.digest_hex, ka2.digest_hex);

    let m1 = run_metamorphic_suite().expect("metamorphic run");
    let m2 = run_metamorphic_suite().expect("metamorphic replay");
    assert!(m1.all_passed, "failed metamorphic relations: {:?}", m1.rows);
    assert_eq!(m1.rows.len(), 6);
    assert_eq!(m1.digest_hex, m2.digest_hex);

    let c1 = run_non_claim_conformance_suite().expect("conformance run");
    let c2 = run_non_claim_conformance_suite().expect("conformance replay");
    assert!(c1.all_passed, "failed conformance checks: {:?}", c1.rows);
    assert_eq!(c1.rows.len(), 8);
    assert_eq!(c1.digest_hex, c2.digest_hex);
}
