//! Integration test for `bd-ou9p` (plan §31.1–§31.2, `INV-007`):
//! Private site overlay built from an `fmine-gen` synthetic site, reviewed-patch taint gate,
//! single-line JSON audit log (`patch_digest`, `approval_id`, `refusals`), planted negatives
//! (exact + rescaled fitted constant `0.9115` vs `91.15`, site name, unseeded/unlocated CSV
//! fixture, missing approval ID), and clean patch round-trip onto a pinned core file snapshot.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use fmine_authz::overlay::{
    ApprovalRegister, OVERLAY_MANIFEST_SCHEMA, OverlayConstant, PatchApprovalRecord,
    PatchSubmission, SiteOverlayManifest, TaintFindingKind, audit_overlay_patch,
    prepare_public_handoff, validate_overlay_residency,
};
use fmine_authz::residency::{DataClass, ResidencyRegistry};
use fmine_core::hash::sha256;
use fmine_evidence::RefusalCode;
use fmine_gen::biases::parse_bias_registry;
use fmine_gen::harness::ScoringHarness;
use fmine_gen::mill_balance::MillBalanceConfig;

const PINNED_CORE_REV: &str = "4135478641354786413547864135478641354786";

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

/// Minimal single-hunk unified-diff applier used to prove the approved patch applies cleanly to
/// the pinned core file without touching the repository working tree.
fn apply_single_file_unified_diff(original: &str, diff: &str, target_file: &str) -> String {
    let orig_lines: Vec<&str> = original.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut in_target = false;
    let mut in_hunk = false;
    let mut orig_cursor = 0usize;

    for raw in diff.lines() {
        if raw.starts_with("diff --git ") || raw.starts_with("--- ") {
            in_target = false;
            in_hunk = false;
            continue;
        }
        if let Some(rest) = raw.strip_prefix("+++ ") {
            let p = rest.trim().strip_prefix("b/").unwrap_or(rest.trim());
            in_target = p == target_file;
            in_hunk = false;
            continue;
        }
        if !in_target {
            continue;
        }
        if raw.starts_with("@@ ") {
            let minus_part = raw
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.strip_prefix('-'))
                .expect("old hunk range");
            let start_1: usize = minus_part
                .split(',')
                .next()
                .expect("old start")
                .parse()
                .expect("usize");
            let target_idx = start_1.saturating_sub(1);
            while orig_cursor < target_idx {
                out.push(orig_lines[orig_cursor].to_string());
                orig_cursor += 1;
            }
            in_hunk = true;
            continue;
        }
        if !in_hunk {
            continue;
        }
        if let Some(ctx) = raw.strip_prefix(' ') {
            assert_eq!(orig_lines[orig_cursor], ctx, "context line mismatch");
            out.push(ctx.to_string());
            orig_cursor += 1;
        } else if let Some(del) = raw.strip_prefix('-') {
            assert_eq!(orig_lines[orig_cursor], del, "deleted line mismatch");
            orig_cursor += 1;
        } else if let Some(add) = raw.strip_prefix('+') {
            out.push(add.to_string());
        }
    }
    while orig_cursor < orig_lines.len() {
        out.push(orig_lines[orig_cursor].to_string());
        orig_cursor += 1;
    }
    out.join("\n") + "\n"
}

#[test]
fn synthetic_overlay_reviewed_patch_round_trip_and_all_planted_negatives() {
    let root = workspace_root();
    let biases_text =
        std::fs::read_to_string(root.join("registries/biases.toml")).expect("read biases.toml");
    let bias_reg = parse_bias_registry(&biases_text).expect("parse bias registry");

    // 1. Generate a synthetic site inside a private overlay using `fmine-gen` (`BD-133`).
    let mut cfg = MillBalanceConfig::standard();
    cfg.plant_id = "SYNTH-OVERLAY-COPPER-01".to_string();
    cfg.periods = 6;
    let harness = ScoringHarness::new(2_026, "bd-ou9p-overlay");
    let (obs, _sealed_truth) = harness
        .generate_mill_balance(909_001, &cfg, Some(&bias_reg))
        .expect("generate synthetic site mill balance");
    let mean_obs_rec_pct = (obs
        .periods
        .iter()
        .map(|p| p.obs_two_product_cu_recovery)
        .sum::<f64>()
        / obs.periods.len() as f64)
        * 100.0;
    let fitted_from_gen = format!("{mean_obs_rec_pct:.2}");

    let manifest = SiteOverlayManifest {
        schema: OVERLAY_MANIFEST_SCHEMA.to_string(),
        overlay_id: "overlay-synth-copper-01".to_string(),
        site_id: "synth_copper_pilot_zm".to_string(),
        origin_country: "ZM".to_string(),
        pinned_core_revision: PINNED_CORE_REV.to_string(),
        registry_files: BTreeSet::from([
            "registries/site_profile.toml".to_string(),
            "registries/ffactors.toml".to_string(),
            "registries/residency_local.toml".to_string(),
        ]),
        fitted_constants: vec![
            OverlayConstant {
                name: "site_fitted_recovery_pct".to_string(),
                raw_value: "91.15".to_string(),
                unit: Some("wt_pct".to_string()),
            },
            OverlayConstant {
                name: "gen_fitted_cu_recovery_pct".to_string(),
                raw_value: fitted_from_gen.clone(),
                unit: Some("wt_pct".to_string()),
            },
        ],
        deny_identifiers: BTreeSet::from(["ChibulumaWest".to_string(), "Mwansa Phiri".to_string()]),
        allowed_reviewers: BTreeSet::from(["issuer.reviewer.zm".to_string()]),
    };

    // Verify in-country residency on committed `registries/residency.toml` (Zambia DPA s.70 E514).
    let res_reg = ResidencyRegistry::load_from_root(&root).expect("load residency.toml");
    let no_instruments = BTreeSet::new();
    assert!(
        validate_overlay_residency(
            &manifest,
            "ZM",
            DataClass::Personal,
            &no_instruments,
            &res_reg,
        )
        .is_ok()
    );
    assert_eq!(
        validate_overlay_residency(
            &manifest,
            "GB",
            DataClass::Personal,
            &no_instruments,
            &res_reg,
        )
        .unwrap_err()
        .to_refusal()
        .code,
        RefusalCode::Residency303.as_str()
    );

    // 2. Positive round-trip: a general core bug fix reproduced with a seeded `fmine-gen` fixture.
    let core_file_before = concat!(
        "pub fn two_product_denominator(c: i128, t: i128) -> i128 {\n",
        "    c - t\n",
        "}\n",
    );
    let clean_patch = concat!(
        "diff --git a/crates/fmine-plant/src/two_product_guard.rs b/crates/fmine-plant/src/two_product_guard.rs\n",
        "--- a/crates/fmine-plant/src/two_product_guard.rs\n",
        "+++ b/crates/fmine-plant/src/two_product_guard.rs\n",
        "@@ -1,3 +1,6 @@\n",
        " pub fn two_product_denominator(c: i128, t: i128) -> i128 {\n",
        "-    c - t\n",
        "+    if c <= t {\n",
        "+        return 0;\n",
        "+    }\n",
        "+    c - t\n",
        " }\n",
        "diff --git a/tests/fixtures/two_product_synth.csv b/tests/fixtures/two_product_synth.csv\n",
        "--- /dev/null\n",
        "+++ b/tests/fixtures/two_product_synth.csv\n",
        "@@ -0,0 +1,3 @@\n",
        "+# synthetic fixture generated by fmine-gen, seed=770123\n",
        "+stream,dry_tonnes,cu_pct\n",
        "+feed,100000,0.50\n",
    );

    let mut approvals = ApprovalRegister::new();
    approvals
        .register(PatchApprovalRecord {
            approval_id: "ISSUER-APR-2026-101".to_string(),
            reviewer_id: "issuer.reviewer.zm".to_string(),
            overlay_id: manifest.overlay_id.clone(),
            core_revision: PINNED_CORE_REV.to_string(),
            patch_digest: sha256(clean_patch.as_bytes()),
            approved_at_utc: "2026-12-01T15:00:00Z".to_string(),
            revoked: false,
        })
        .expect("register clean approval");

    let handoff = prepare_public_handoff(
        &manifest,
        &approvals,
        &PatchSubmission {
            patch_bytes: clean_patch.as_bytes(),
            approval_id: Some("ISSUER-APR-2026-101"),
        },
    )
    .expect("valid manifest")
    .expect("clean patch must pass");

    assert_eq!(handoff.approval_id(), "ISSUER-APR-2026-101");
    assert_eq!(
        handoff.patch_digest(),
        sha256(clean_patch.as_bytes()).to_hex()
    );
    assert!(!handoff.audit_json().contains('\n'));
    assert!(handoff.audit_json().contains("\"approved\":true"));
    assert!(handoff.audit_json().contains("\"refusals\":[]"));

    // Apply approved patch cleanly to the pinned core file snapshot and verify exact output.
    let patched_core = apply_single_file_unified_diff(
        core_file_before,
        std::str::from_utf8(handoff.patch_bytes()).expect("utf8"),
        "crates/fmine-plant/src/two_product_guard.rs",
    );
    assert!(patched_core.contains("if c <= t {"));
    assert!(patched_core.contains("return 0;"));

    // 3. Planted negative (a1 + a2): fitted constant `91.15`, rescaled `0.9115`, and `fmine-gen`
    //    overlay fitted value rescaled by /100 are each refused naming exact line 2.
    let gen_frac = format!("{:.4}", fitted_from_gen.parse::<f64>().unwrap() / 100.0);
    for (label, value_literal) in [
        ("exact 91.15", "91.15"),
        ("rescaled 0.9115", "0.9115"),
        ("fmine-gen fitted rescaled fraction", gen_frac.as_str()),
    ] {
        let leaky_patch = format!(
            "diff --git a/crates/fmine-plant/src/guard.rs b/crates/fmine-plant/src/guard.rs\n\
             --- a/crates/fmine-plant/src/guard.rs\n\
             +++ b/crates/fmine-plant/src/guard.rs\n\
             @@ -1,2 +1,3 @@\n \
             pub fn default_target() -> &'static str {{\n\
             +    \"{value_literal}\"\n \
             }}\n"
        );
        let mut reg = ApprovalRegister::new();
        reg.register(PatchApprovalRecord {
            approval_id: "ISSUER-APR-NEG-A".to_string(),
            reviewer_id: "issuer.reviewer.zm".to_string(),
            overlay_id: manifest.overlay_id.clone(),
            core_revision: PINNED_CORE_REV.to_string(),
            patch_digest: sha256(leaky_patch.as_bytes()),
            approved_at_utc: "2026-12-01T15:05:00Z".to_string(),
            revoked: false,
        })
        .expect("register");
        let rejected = prepare_public_handoff(
            &manifest,
            &reg,
            &PatchSubmission {
                patch_bytes: leaky_patch.as_bytes(),
                approval_id: Some("ISSUER-APR-NEG-A"),
            },
        )
        .expect("valid manifest")
        .expect_err("fitted constant must be refused");
        assert!(!rejected.approved, "{label}");
        assert!(
            rejected
                .findings
                .iter()
                .any(|f| f.line == 2
                    && matches!(f.kind, TaintFindingKind::FittedConstantLeak { .. })),
            "{label}: expected line-2 FittedConstantLeak in {rejected:?}"
        );
        let json = rejected.to_json_line();
        assert!(json.contains("\"line\":2"), "{label}: {json}");
        assert!(json.contains("FMINE-REF-301"), "{label}: {json}");
    }

    // 4. Planted negative (b): site name on deny-list refused naming line 3.
    let site_name_patch = concat!(
        "diff --git a/crates/fmine-plant/src/guard.rs b/crates/fmine-plant/src/guard.rs\n",
        "--- a/crates/fmine-plant/src/guard.rs\n",
        "+++ b/crates/fmine-plant/src/guard.rs\n",
        "@@ -1,2 +1,3 @@\n",
        " pub fn ok() {}\n",
        " // line 2\n",
        "+// tuned from ChibulumaWest quarterly spreadsheet\n",
    );
    let mut reg_b = ApprovalRegister::new();
    reg_b
        .register(PatchApprovalRecord {
            approval_id: "ISSUER-APR-NEG-B".to_string(),
            reviewer_id: "issuer.reviewer.zm".to_string(),
            overlay_id: manifest.overlay_id.clone(),
            core_revision: PINNED_CORE_REV.to_string(),
            patch_digest: sha256(site_name_patch.as_bytes()),
            approved_at_utc: "2026-12-01T15:06:00Z".to_string(),
            revoked: false,
        })
        .expect("register");
    let rep_b = audit_overlay_patch(
        &manifest,
        &reg_b,
        &PatchSubmission {
            patch_bytes: site_name_patch.as_bytes(),
            approval_id: Some("ISSUER-APR-NEG-B"),
        },
    )
    .expect("audit");
    assert!(!rep_b.approved);
    assert!(
        rep_b.findings.iter().any(|f| {
            f.line == 3 && matches!(f.kind, TaintFindingKind::DenyIdentifierLeak { .. })
        })
    );

    // 5. Planted negative (c): CSV fixture with no seed or public locator refused naming line 1.
    let raw_csv_patch = concat!(
        "diff --git a/tests/fixtures/unseeded_site.csv b/tests/fixtures/unseeded_site.csv\n",
        "--- /dev/null\n",
        "+++ b/tests/fixtures/unseeded_site.csv\n",
        "@@ -0,0 +1,2 @@\n",
        "+stream,dry_tonnes,cu_pct\n",
        "+feed,150000,0.55\n",
    );
    let mut reg_c = ApprovalRegister::new();
    reg_c
        .register(PatchApprovalRecord {
            approval_id: "ISSUER-APR-NEG-C".to_string(),
            reviewer_id: "issuer.reviewer.zm".to_string(),
            overlay_id: manifest.overlay_id.clone(),
            core_revision: PINNED_CORE_REV.to_string(),
            patch_digest: sha256(raw_csv_patch.as_bytes()),
            approved_at_utc: "2026-12-01T15:07:00Z".to_string(),
            revoked: false,
        })
        .expect("register");
    let rep_c = audit_overlay_patch(
        &manifest,
        &reg_c,
        &PatchSubmission {
            patch_bytes: raw_csv_patch.as_bytes(),
            approval_id: Some("ISSUER-APR-NEG-C"),
        },
    )
    .expect("audit");
    assert!(!rep_c.approved);
    assert!(rep_c.findings.iter().any(|f| {
        f.file == "tests/fixtures/unseeded_site.csv"
            && f.line == 1
            && matches!(f.kind, TaintFindingKind::UnprovenancedFixture { .. })
    }));

    // 6. Acceptance criterion 3: clean patch WITHOUT approval_id is refused (`FMINE-REF-304`).
    let no_approval = prepare_public_handoff(
        &manifest,
        &approvals,
        &PatchSubmission {
            patch_bytes: clean_patch.as_bytes(),
            approval_id: None,
        },
    )
    .expect("valid manifest")
    .expect_err("no patch may cross without an approval id");
    assert!(!no_approval.approved);
    assert_eq!(no_approval.findings.len(), 1);
    assert_eq!(
        no_approval.findings[0].refusal.code,
        RefusalCode::MissingHumanToken304.as_str()
    );
}

#[test]
fn xtask_check_overlay_patch_cli_loader_residency_and_taint_gate_e2e() {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use xtask::overlay::{
        OverlayCheckOutcome, check_overlay_patch_files, parse_check_overlay_args,
    };

    static SEQ: AtomicU64 = AtomicU64::new(0);
    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!(
        "fmine-xtask-overlay-cli-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    let _guard = TempDir(dir.clone());

    let core_rev = "4f8a12bc9e7d6c5b4a3f2e1d0c9b8a7f6e5d4c3b";
    let manifest_toml = format!(
        r#"schema = "fmine.site-overlay.v1"
overlay_id = "ovl-zm-synth-01"
site_id = "site-zm-synth"
origin_country = "ZM"
pinned_core_revision = "{core_rev}"

[[registry_file]]
path = "registries/site_profile.toml"

[[fitted_constant]]
name = "plant_head_bias_pct"
raw_value = "91.15"
unit = "percent"

[[deny_identifier]]
value = "ChibulumaWest"

[[reviewer]]
id = "issuer.reviewer.zm"
"#
    );
    let clean_patch = concat!(
        "diff --git a/crates/fmine-plant/src/guard.rs b/crates/fmine-plant/src/guard.rs\n",
        "--- a/crates/fmine-plant/src/guard.rs\n",
        "+++ b/crates/fmine-plant/src/guard.rs\n",
        "@@ -1,2 +1,4 @@\n",
        " pub fn check(c: i128, t: i128) -> Option<i128> {\n",
        "-    Some(c - t)\n",
        "+    let d = c.checked_sub(t)?;\n",
        "+    (d != 0).then_some(d)\n",
        " }\n",
    );
    let leak_patch = concat!(
        "diff --git a/crates/fmine-plant/src/guard.rs b/crates/fmine-plant/src/guard.rs\n",
        "--- a/crates/fmine-plant/src/guard.rs\n",
        "+++ b/crates/fmine-plant/src/guard.rs\n",
        "@@ -1,2 +1,3 @@\n",
        " pub fn check(c: i128, t: i128) -> Option<i128> {\n",
        "+    const BIAS: f64 = .9115;\n",
        "     Some(c - t)\n",
        " }\n",
    );
    let smuggle_patch = concat!(
        "diff --git a/crates/fmine-plant/src/deleted.rs b/crates/fmine-plant/src/deleted.rs\n",
        "--- a/crates/fmine-plant/src/deleted.rs\n",
        "+++ /dev/null\n",
        "@@ -1,1 +0,0 @@\n",
        "-pub fn gone() {}\n",
        "+const SMUGGLED: f64 = 0.9115;\n",
    );

    let clean_digest = sha256(clean_patch.as_bytes()).to_hex();
    let leak_digest = sha256(leak_patch.as_bytes()).to_hex();
    let smuggle_digest = sha256(smuggle_patch.as_bytes()).to_hex();

    let approvals_toml = format!(
        r#"schema = "fmine.overlay-approvals.v1"

[[approval]]
approval_id = "APR-CLEAN"
reviewer_id = "issuer.reviewer.zm"
overlay_id = "ovl-zm-synth-01"
core_revision = "{core_rev}"
patch_digest = "{clean_digest}"
approved_at_utc = "2026-12-02T10:00:00Z"
revoked = "false"

[[approval]]
approval_id = "APR-REVOKED"
reviewer_id = "issuer.reviewer.zm"
overlay_id = "ovl-zm-synth-01"
core_revision = "{core_rev}"
patch_digest = "{clean_digest}"
approved_at_utc = "2026-12-02T10:01:00Z"
revoked = "true"

[[approval]]
approval_id = "APR-LEAK"
reviewer_id = "issuer.reviewer.zm"
overlay_id = "ovl-zm-synth-01"
core_revision = "{core_rev}"
patch_digest = "{leak_digest}"
approved_at_utc = "2026-12-02T10:02:00Z"

[[approval]]
approval_id = "APR-SMUGGLE"
reviewer_id = "issuer.reviewer.zm"
overlay_id = "ovl-zm-synth-01"
core_revision = "{core_rev}"
patch_digest = "{smuggle_digest}"
approved_at_utc = "2026-12-02T10:03:00Z"
"#
    );

    let manifest_p = dir.join("overlay.toml");
    let approvals_p = dir.join("approvals.toml");
    let clean_p = dir.join("clean.diff");
    let leak_p = dir.join("leak.diff");
    let smuggle_p = dir.join("smuggle.diff");
    fs::write(&manifest_p, &manifest_toml).unwrap();
    fs::write(&approvals_p, &approvals_toml).unwrap();
    fs::write(&clean_p, clean_patch).unwrap();
    fs::write(&leak_p, leak_patch).unwrap();
    fs::write(&smuggle_p, smuggle_patch).unwrap();

    let root = workspace_root();
    let run = |extra: &[&str]| {
        let mut argv = vec![
            "--manifest".to_string(),
            manifest_p.to_str().unwrap().to_string(),
            "--approvals".to_string(),
            approvals_p.to_str().unwrap().to_string(),
        ];
        argv.extend(extra.iter().map(|s| (*s).to_string()));
        let parsed = parse_check_overlay_args(&argv).expect("valid args");
        check_overlay_patch_files(&root, &parsed)
    };

    // 1. Clean patch hosted in-country (ZM) with valid approval passes cleanly.
    let ok = run(&[
        "--patch",
        clean_p.to_str().unwrap(),
        "--approval-id",
        "APR-CLEAN",
        "--host-country",
        "ZM",
        "--json",
    ])
    .expect("residency and parse pass");
    match ok {
        OverlayCheckOutcome::Approved(handoff) => {
            assert_eq!(handoff.approval_id(), "APR-CLEAN");
            assert_eq!(handoff.patch_digest(), clean_digest);
            assert!(handoff.audit_json().contains("\"approved\":true"));
        }
        OverlayCheckOutcome::Rejected(r) => panic!("expected approval, got {r:?}"),
    }

    // 2. Zambia DPA s.70 cross-border personal-data host (US) refuses with FMINE-REF-303.
    let res_err = run(&[
        "--patch",
        clean_p.to_str().unwrap(),
        "--approval-id",
        "APR-CLEAN",
        "--host-country",
        "US",
    ])
    .expect_err("ZM personal data on US host must refuse");
    assert_eq!(res_err.code, "FMINE-REF-303");
    assert!(
        res_err
            .to_json_line()
            .contains("\"code\":\"FMINE-REF-303\"")
    );

    // 3. Revoked approval refuses with FMINE-REF-304.
    let rev = run(&[
        "--patch",
        clean_p.to_str().unwrap(),
        "--approval-id",
        "APR-REVOKED",
    ])
    .expect("parse ok");
    match rev {
        OverlayCheckOutcome::Rejected(rep) => {
            assert!(!rep.approved);
            assert_eq!(rep.findings[0].refusal.code, "FMINE-REF-304");
        }
        OverlayCheckOutcome::Approved(_) => panic!("revoked approval must reject"),
    }

    // 4. Leading-dot fitted constant (.9115) refuses with FMINE-REF-301 naming line 2.
    let leak = run(&[
        "--patch",
        leak_p.to_str().unwrap(),
        "--approval-id",
        "APR-LEAK",
    ])
    .expect("parse ok");
    match leak {
        OverlayCheckOutcome::Rejected(rep) => {
            assert!(rep.findings.iter().any(|f| {
                f.line == 2
                    && f.refusal.code == "FMINE-REF-301"
                    && matches!(f.kind, TaintFindingKind::FittedConstantLeak { .. })
            }));
        }
        OverlayCheckOutcome::Approved(_) => panic!("fitted constant leak must reject"),
    }

    // 5. +++ /dev/null added-line smuggling refuses with FMINE-REF-505.
    let smug = run(&[
        "--patch",
        smuggle_p.to_str().unwrap(),
        "--approval-id",
        "APR-SMUGGLE",
    ])
    .expect("parse ok");
    match smug {
        OverlayCheckOutcome::Rejected(rep) => {
            assert!(rep.findings.iter().any(|f| {
                f.refusal.code == "FMINE-REF-505"
                    && matches!(f.kind, TaintFindingKind::MalformedPatch { .. })
            }));
        }
        OverlayCheckOutcome::Approved(_) => panic!("dev/null smuggling must reject"),
    }

    // 6. Unknown TOML field fails closed with FMINE-REF-109.
    let bad_manifest_p = dir.join("bad_overlay.toml");
    fs::write(
        &bad_manifest_p,
        format!("{manifest_toml}\nunknown_extra_key = \"oops\"\n"),
    )
    .unwrap();
    let parsed_bad = parse_check_overlay_args(&[
        "--manifest".into(),
        bad_manifest_p.to_str().unwrap().into(),
        "--approvals".into(),
        approvals_p.to_str().unwrap().into(),
        "--patch".into(),
        clean_p.to_str().unwrap().into(),
    ])
    .unwrap();
    let bad_err = check_overlay_patch_files(&root, &parsed_bad).expect_err("unknown key refuses");
    assert_eq!(bad_err.code, "FMINE-REF-109");

    // 7. Residency flags (--data-class / --instrument) without --host-country fail closed.
    let orphan_res_err = parse_check_overlay_args(&[
        "--manifest".into(),
        manifest_p.to_str().unwrap().into(),
        "--approvals".into(),
        approvals_p.to_str().unwrap().into(),
        "--patch".into(),
        clean_p.to_str().unwrap().into(),
        "--data-class".into(),
        "production".into(),
    ])
    .expect_err("--data-class without --host-country must fail closed");
    assert!(
        orphan_res_err.contains("--host-country"),
        "{orphan_res_err}"
    );
}
