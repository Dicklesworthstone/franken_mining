//! `NB-21.3` (`bd-049v.3`) Layer-`T` End-to-End Verification Suite for Upgraded Strata:
//! - Verifies `verbs.toml` / `robot-docs` / `fmine-mcp` schema parity for `--octant-max`,
//!   `--per-hole-max`, `--vecchia-m`, `--cos-mode`, `--hermite-order`, and `--multivar`.
//! - Executes live `fmine strata krige` and `fmine strata estimate` (across `dgm`, `uc`, `luc`,
//!   `ilr`, `maf`, `ppmt`), validating `FMT-ENV-1`, `INV-002` all-false on every emitted envelope
//!   and nested diagnostic certificate, QP replay digest identity, and byte-identical reruns.
//! - Exercises a complete 5-element synthetic deposit (Cu, Au, S, Fe, gangue) through ILR/MAF/PPMT,
//!   `G-STRATA-11` physical-space regularization, Hermite DGM/UC/LUC + `E029` conditional-bias
//!   negative control, permutation invariance (`INV-010`), and negative-control refusals
//!   (`FMINE-REF-101`, `103`, `109`, `207`) with structured JSONL logs.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::time::Instant;

use fmine_core::det;
use fmine_core::hash::blake3_hash;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_geostat::Qty;
use fmine_geostat::cos::{
    DgmChangeOfSupport, HermiteAnamorphosis, LucDiagnosticInput, LucSmuRankInput, UcPanelInput,
    localize_uc, uniform_conditioning,
};
use fmine_geostat::multisupport::QuadratureOrder;
use fmine_geostat::multivar::{
    CensoredDetectionPolicy, IlrTransform, MafTransform, MultiElementSubCell, PpmtConfig,
    PpmtTransform, back_transform_ilr_and_regularize, gauss_legendre_subcell_volumes,
    regularize_multielement_subcells,
};
use fmine_geostat::sim::{OriginalValue, ValueSpace};
use fmine_geostat::validate::{GradeCutoff, RegressionSlopeThreshold};
use fmine_mcp::{JsonValue, parse_json, validate_fmt_env_1_json, verify_workspace_mcp_parity};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn log_e2e(case: &str, seed: u64, max_rel_err: f64, elapsed_ms: f64, digest: &str, verdict: &str) {
    println!(
        "{{\"case\":\"{case}\",\"seed\":{seed},\"max_rel_err\":{max_rel_err:.6e},\"elapsed_ms\":{elapsed_ms:.3},\"digest\":\"{digest}\",\"verdict\":\"{verdict}\"}}"
    );
}

fn assert_inv002_all_false(obj: &JsonValue, context: &str) {
    for flag in [
        "reserve_disclosure_claim",
        "execution_authorized",
        "geotechnical_signoff",
        "regulatory_compliance_claim",
    ] {
        assert_eq!(
            obj.get(flag).and_then(JsonValue::as_bool),
            Some(false),
            "{context}.{flag} must be false"
        );
    }
}

#[test]
fn nb21_3_live_strata_cli_mcp_parity_and_inv002_e2e() {
    let root = workspace_root();
    let t0 = Instant::now();

    // 1. Verify workspace MCP / verbs.toml parity and robot-docs coverage.
    let parity = verify_workspace_mcp_parity(&root).expect("verify workspace mcp parity");
    assert!(
        parity.violations.is_empty(),
        "MCP/verbs parity violations: {:?}",
        parity.violations
    );
    let (docs_out, docs_code) = fmine_cli::run(
        &[
            "--json".to_string(),
            "--workspace".to_string(),
            root.display().to_string(),
            "robot-docs".to_string(),
        ],
        &root,
    );
    assert_eq!(docs_code, 0, "robot-docs failed: {docs_out}");
    for token in [
        "--octant-max",
        "--per-hole-max",
        "--vecchia-m",
        "--cos-mode",
        "--hermite-order",
        "--multivar",
    ] {
        assert!(
            docs_out.contains(token),
            "robot-docs missing strata option {token}"
        );
    }

    // 2. Live `fmine strata krige` with Ball-Tree caps + Vecchia diagnostics + deterministic rerun.
    let krige_argv = [
        "--json".to_string(),
        "--workspace".to_string(),
        root.display().to_string(),
        "strata".to_string(),
        "krige".to_string(),
        "--synthetic".to_string(),
        "--octant-max".to_string(),
        "2".to_string(),
        "--per-hole-max".to_string(),
        "1".to_string(),
        "--vecchia-m".to_string(),
        "3".to_string(),
    ];
    let (k1, kc1) = fmine_cli::run(&krige_argv, &root);
    let (k2, kc2) = fmine_cli::run(&krige_argv, &root);
    assert_eq!(kc1, 0, "strata krige failed: {k1}");
    assert_eq!(kc2, 0);
    assert_eq!(
        k1, k2,
        "strata krige output must be byte-identical on rerun"
    );
    let k_env = parse_json(k1.trim()).expect("parse krige envelope");
    validate_fmt_env_1_json(&k_env).expect("valid FMT-ENV-1 on strata krige");
    let k_payload = k_env.get("payload").expect("krige payload");
    assert!(
        k_payload
            .get("search_constraints")
            .and_then(|s| s.get("ball_tree_nodes"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(0)
            > 0
    );
    assert!(
        k_payload
            .get("vecchia")
            .and_then(|v| v.get("conditioning_m"))
            .and_then(JsonValue::as_i64)
            == Some(3)
    );

    // 3. Live `fmine strata estimate` across DGM/UC/LUC & ILR/MAF/PPMT combinations.
    let mut combined_hash_input = Vec::new();
    for (cos_mode, mv_mode) in [("dgm", "ilr"), ("uc", "maf"), ("luc", "ppmt")] {
        let est_argv = [
            "--json".to_string(),
            "--workspace".to_string(),
            root.display().to_string(),
            "strata".to_string(),
            "estimate".to_string(),
            "--synthetic".to_string(),
            "--octant-max".to_string(),
            "3".to_string(),
            "--per-hole-max".to_string(),
            "2".to_string(),
            "--vecchia-m".to_string(),
            "8".to_string(),
            "--cos-mode".to_string(),
            cos_mode.to_string(),
            "--hermite-order".to_string(),
            "14".to_string(),
            "--multivar".to_string(),
            mv_mode.to_string(),
        ];
        let (e1, ec1) = fmine_cli::run(&est_argv, &root);
        let (e2, ec2) = fmine_cli::run(&est_argv, &root);
        assert_eq!(ec1, 0, "strata estimate {cos_mode}/{mv_mode} failed: {e1}");
        assert_eq!(ec2, 0);
        assert_eq!(e1, e2, "strata estimate must be byte-identical on rerun");
        combined_hash_input.extend_from_slice(e1.as_bytes());

        let env = parse_json(e1.trim()).expect("parse estimate envelope");
        validate_fmt_env_1_json(&env).expect("valid FMT-ENV-1 on strata estimate");
        let payload = env.get("payload").expect("estimate payload");
        let cos = payload.get("change_of_support").expect("change_of_support");
        assert_eq!(cos.get("mode").and_then(JsonValue::as_str), Some(cos_mode));
        assert_inv002_all_false(cos, cos_mode);
        if cos_mode == "luc" {
            let cb = cos
                .get("conditional_bias_certificate")
                .expect("LUC must attach conditional_bias_certificate");
            assert_inv002_all_false(cb, "conditional_bias_certificate");
        }
        let mv = payload.get("multivariate").expect("multivariate");
        assert_eq!(mv.get("mode").and_then(JsonValue::as_str), Some(mv_mode));
        assert_inv002_all_false(mv, mv_mode);
        let replay = payload.get("qp_replay").expect("qp_replay");
        assert_eq!(
            replay.get("digest_matches").and_then(JsonValue::as_bool),
            Some(true)
        );
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1e3;
    let digest = blake3_hash(&combined_hash_input).to_hex();
    log_e2e(
        "strata_cli_krige_estimate_cos_multivar_e2e",
        0x5354_5241_5441,
        0.0,
        elapsed_ms,
        &digest,
        "PASS",
    );
}

#[test]
fn nb21_3_five_element_deposit_e2e_conservation_e029_and_refusals() {
    let seed = 0x2103_E2E5_u64;
    let t0 = Instant::now();

    // 1. 5-element synthetic deposit (Cu, Au, S, Fe, gangue) through ILR + MAF + PPMT + G-STRATA-11.
    let ilr = IlrTransform::helmert(5, Qty::new(1.0), CensoredDetectionPolicy::Refuse).unwrap();
    let gl = gauss_legendre_subcell_volumes(
        [Qty::new(10.0), Qty::new(10.0), Qty::new(5.0)],
        QuadratureOrder::G3,
    )
    .unwrap();

    let mut rng = PhiloxStream::new(RngKey {
        seed_root: seed,
        partition: 1,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    });
    let mut comps_train = Vec::with_capacity(64);
    for _ in 0..64 {
        let g1 = rng.next_normal();
        let g2 = rng.next_normal();
        let cu = (0.005 * det::exp(0.45 * g1)).clamp(1e-4, 0.08);
        let au = (0.000_002 * det::exp(0.35 * g1 + 0.30 * g2)).clamp(1e-8, 5e-4);
        let s = (0.025 + 1.8 * cu + 0.005 * rng.next_f64_open01()).clamp(1e-4, 0.25);
        let fe = (0.045 + 1.1 * s + 0.008 * rng.next_f64_open01()).clamp(1e-4, 0.35);
        let gangue = 1.0 - (cu + au + s + fe);
        comps_train.push(vec![
            Qty::new(cu),
            Qty::new(au),
            Qty::new(s),
            Qty::new(fe),
            Qty::new(gangue),
        ]);
    }

    // ILR round-trip <= 1e-12 & permutation-invariant PPMT on 4D ILR scores.
    let mut max_ilr_err = 0.0_f64;
    let mut ilr_train: Vec<Vec<Qty<_>>> = Vec::with_capacity(comps_train.len());
    for comp in &comps_train {
        let z = ilr.forward(comp).unwrap();
        let back = ilr.inverse(&z).unwrap();
        for (a, b) in comp.iter().zip(back.iter()) {
            max_ilr_err = max_ilr_err.max((a.value() - b.value()).abs());
        }
        ilr_train.push(z.into_iter().map(|q| Qty::new(q.value())).collect());
    }
    assert!(max_ilr_err <= 1e-12);

    let ppmt_cfg = PpmtConfig::standard(RngKey {
        seed_root: seed,
        partition: 2,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    });
    let ppmt_a = PpmtTransform::fit(&ilr_train, ppmt_cfg).expect("PPMT on ILR scores");
    let mut ilr_train_rev = ilr_train.clone();
    ilr_train_rev.reverse();
    let ppmt_b = PpmtTransform::fit(&ilr_train_rev, ppmt_cfg).expect("PPMT reversed");
    assert_eq!(
        ppmt_a, ppmt_b,
        "PPMT must be bit-identical under row shuffle"
    );

    // MAF on lagged 4D ILR pairs: simultaneous diagonalization <= 1e-10 & permutation invariance.
    let mut pairs = Vec::with_capacity(32);
    for i in 0..32 {
        pairs.push((ilr_train[i].clone(), ilr_train[(i + 1) % 64].clone()));
    }
    let maf_a = MafTransform::fit_from_pairs(&pairs).expect("MAF pairs");
    let mut pairs_rev = pairs.clone();
    pairs_rev.reverse();
    let maf_b = MafTransform::fit_from_pairs(&pairs_rev).expect("MAF pairs rev");
    assert_eq!(maf_a, maf_b, "MAF must be bit-identical under pair shuffle");
    assert!(maf_a.lag0_diag_err().value() <= 1e-10);
    assert!(maf_a.lagh_offdiag_err().value() <= 1e-10);

    // G-STRATA-11 physical-space regularization of 27 Gauss-Legendre sub-cells.
    let mut vols = Vec::with_capacity(gl.len());
    let mut rhos = Vec::with_capacity(gl.len());
    let mut sub_ilr = Vec::with_capacity(gl.len());
    for (idx, &(_, vol)) in gl.iter().enumerate() {
        vols.push(vol);
        rhos.push(Qty::new(2.65 + 0.03 * (idx as f64)));
        let z = ilr.forward(&comps_train[idx]).unwrap();
        sub_ilr.push(z);
    }
    let reg = back_transform_ilr_and_regularize(&ilr, &vols, &rhos, &sub_ilr, Qty::new(1e-11))
        .expect("G-STRATA-11 regularization");
    let closure_err = reg.element_mass_closure_rel_err.unwrap().value();
    assert!(closure_err <= 1e-12);

    // Negative controls: FMINE-REF-109 (zero comp), FMINE-REF-103 (transformed average),
    // FMINE-REF-101 (broken closure), FMINE-REF-207 (non-SPD covariance).
    assert_eq!(
        ilr.forward(&[
            Qty::new(0.0),
            Qty::new(0.1),
            Qty::new(0.2),
            Qty::new(0.3),
            Qty::new(0.4)
        ])
        .unwrap_err()
        .to_refusal()
        .code,
        "FMINE-REF-109"
    );
    let bad_cell = MultiElementSubCell {
        volume_m3: Qty::new(10.0),
        dry_density_t_per_m3: Qty::new(2.7),
        concentrations: vec![Qty::new(0.4), Qty::new(0.4)],
    };
    assert_eq!(
        regularize_multielement_subcells(
            ValueSpace::Ilr,
            std::slice::from_ref(&bad_cell),
            Some(Qty::new(1.0)),
            Qty::new(1e-9),
        )
        .unwrap_err()
        .to_refusal()
        .code,
        "FMINE-REF-103"
    );
    assert_eq!(
        regularize_multielement_subcells(
            ValueSpace::Physical,
            &[bad_cell],
            Some(Qty::new(1.0)),
            Qty::new(1e-9),
        )
        .unwrap_err()
        .to_refusal()
        .code,
        "FMINE-REF-101"
    );
    assert_eq!(
        MafTransform::fit_from_covariances(
            &[Qty::new(0.0), Qty::new(0.0)],
            &[Qty::new(1.0), Qty::new(2.0), Qty::new(2.0), Qty::new(1.0)],
            &[Qty::new(0.5), Qty::new(0.1), Qty::new(0.1), Qty::new(0.5)],
        )
        .unwrap_err()
        .to_refusal()
        .code,
        "FMINE-REF-207"
    );

    // 2. Analytic lognormal DGM/UC/LUC + E029 conditional-bias alert firing.
    let ln_anam = HermiteAnamorphosis::fit_quadrature(24, 48, |y| {
        Ok(OriginalValue(Qty::new(det::exp(0.4 + 0.6 * y.0.value()))))
    })
    .unwrap();
    let smu_var = 0.65 * ln_anam.variance().value();
    let dgm = DgmChangeOfSupport::solve(&ln_anam, Qty::new(smu_var)).unwrap();
    assert!(dgm.cartier_max_abs_err.value() < 1e-8);

    let uc = uniform_conditioning(
        &dgm,
        &UcPanelInput {
            panel_estimator_variance: Qty::new(0.32 * ln_anam.variance().value()),
            panel_estimate: Qty::new(1.9),
            panel_tonnes: Qty::new(16_000.0),
            cutoffs: vec![GradeCutoff(Qty::new(1.0)), GradeCutoff(Qty::new(2.5))],
        },
    )
    .unwrap();
    let smus: Vec<LucSmuRankInput> = (0..16u32)
        .map(|i| LucSmuRankInput {
            smu_id: i + 1,
            mass_t: Qty::new(1_000.0),
            rank_score: Qty::new(0.7 + 0.14 * f64::from(i)),
        })
        .collect();
    let luc = localize_uc(
        &dgm,
        &uc,
        &smus,
        &LucDiagnosticInput {
            smu_kriging_variance: Qty::new(0.96 * smu_var),
            panel_true_variance: Qty::new(0.45 * ln_anam.variance().value()),
            local_correlation_override: None,
            min_regression_slope: RegressionSlopeThreshold::GB11_DEFAULT,
            min_kriging_efficiency: Qty::new(0.50),
        },
    )
    .unwrap();
    assert!(luc.conditional_bias.e029_conditional_bias_warning);
    assert!(luc.metal_conservation_rel_err.value() < 1e-9);
    assert!(!luc.reserve_disclosure_claim());

    let mut digest_bytes = Vec::new();
    for m in &reg.contained_metals {
        digest_bytes.extend_from_slice(&m.value().to_bits().to_le_bytes());
    }
    digest_bytes.extend_from_slice(&dgm.r_factor.value().to_bits().to_le_bytes());
    let digest = blake3_hash(&digest_bytes).to_hex();
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1e3;

    log_e2e(
        "five_element_ilr_maf_ppmt_gstrata11_dgm_uc_luc_e029",
        seed,
        max_ilr_err.max(closure_err),
        elapsed_ms,
        &digest,
        "PASS",
    );
}
