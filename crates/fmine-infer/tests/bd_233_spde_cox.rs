//! Comprehensive proof-obligation, known-answer, metamorphic, differential, and `GATE-LODE-P6`
//! scale tests for `BD-233` (2D SPDE–Matérn($\nu = 1$) GMRF thinned marked Cox process).

use std::time::Instant;

use fmine_core::det;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_crs::CrsId;
use fmine_evidence::RefusalCode;
use fmine_explore::model::{CoverageConfidence, Ingredient};
use fmine_infer::{
    DetectionHypothesis, DiagnosticThresholds, EconomicMarkFilter, GradeTonnageMarkModel,
    IngredientProxy, LaplaceBackend, LaplaceConfig, MineralSystemsPrior, NegativeDrillSpec,
    NodeObservation, NutsConfig, Polygon2D, PolygonQueryConfig, Qty, Real, RegularMesh2D, Scalar,
    SearchMode, SpdeParams, SplicedLognormalGpd, ThinnedCoxModel, TierOneDefinition,
    apply_k_matrix_free, apply_negative_drill_update, apply_q_matrix_free, assemble_k_csr,
    assemble_q_plus_diag_csr, detection_probability_from_hazard, diag_q_exact, fit_cox_laplace,
    fit_cox_nuts, half_quadratic_form_q, query_polygon, sample_spde_prior_direct,
    sample_spde_prior_pcg, solve_hessian_pcg, solve_k_pcg,
};
use fmine_numerics::sparse::direct::{DirectOrdering, Inertia, LdltOptions, SymbolicLdlt};

#[inline]
const fn r(v: f64) -> Real {
    Real::new(Qty::new(v))
}

fn qs_vec(xs: &[f64]) -> Vec<Qty<Scalar>> {
    xs.iter().copied().map(Qty::new).collect()
}

fn rng_key(seed_root: u64, partition: u32) -> RngKey {
    RngKey {
        seed_root,
        partition,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    }
}

/// Exact Matérn($\nu = 1$) correlation function $(\kappa d) K_1(\kappa d)$ computed via direct
/// numerical quadrature of the integral representation $K_1(x) = \int_0^\infty e^{-x \cosh t} \cosh t \, dt$
/// (`x > 0`), with $x K_1(x) \to 1$ as $x \to 0^+$.
fn matern_nu1_corr(kappa_d: f64) -> f64 {
    if kappa_d <= 1.0e-12 {
        return 1.0;
    }
    // Trapezoidal rule on exponentially decaying integrand in t in [0, t_max].
    let t_max = 8.0_f64;
    let steps = 4000usize;
    let dt = t_max / (steps as f64);
    let mut sum = 0.5 * (-kappa_d).exp();
    for i in 1..steps {
        let t = (i as f64) * dt;
        let ch = t.cosh();
        let arg = kappa_d * ch;
        if arg > 700.0 {
            break;
        }
        sum += (-arg).exp() * ch;
    }
    kappa_d * sum * dt
}

#[test]
fn test_spde_matern_interior_covariance_and_operator_identities() {
    let mesh = RegularMesh2D::new(CrsId::NGM_UTM11N, r(0.0), r(0.0), 33, 33, r(1.0), r(1.0))
        .expect("valid planar mesh");
    let params = SpdeParams::new(r(6.0), r(1.5)).expect("valid SPDE params");
    let n = mesh.n_nodes();

    // 1. Exact mass conservation: sum(C_ii) == total_area.
    let areas = mesh.lump_mass_diag();
    let area_sum: f64 = areas.iter().map(|a| a.value()).sum();
    assert!((area_sum - mesh.total_area().value()).abs() < 1.0e-12);

    // 2. Neumann nullspace of stiffness G: K * 1 == kappa^2 * C * 1.
    let k_csr = assemble_k_csr(&mesh, &params).expect("assemble K");
    let ones = vec![1.0; n];
    let mut k_ones = vec![0.0; n];
    k_csr.spmv(&ones, &mut k_ones).expect("K * 1");
    let kappa = params.kappa().value();
    let kappa_sq = kappa * kappa;
    for i in 0..n {
        assert!(
            (k_ones[i] - kappa_sq * areas[i].value()).abs() < 1.0e-12,
            "Neumann row-sum mismatch at {i}"
        );
    }

    // 3. CSR Q * x == matrix-free apply_q_matrix_free(x), diag_q_exact == diag(Q),
    //    and half_quadratic_form_q(x) == 0.5 * x^T Q x.
    let q_csr = assemble_q_plus_diag_csr(&mesh, &params, None).expect("assemble Q");
    let mut rng = PhiloxStream::new(rng_key(42, 1));
    let x: Vec<f64> = (0..n)
        .map(|_| ((rng.next_u64() >> 11) as f64) / ((1u64 << 53) as f64) - 0.5)
        .collect();
    let x_q = qs_vec(&x);
    let mut qx_csr = vec![0.0; n];
    q_csr.spmv(&x, &mut qx_csr).expect("Q * x");
    let mut tmp = vec![Qty::new(0.0); n];
    let mut qx_mf = vec![Qty::new(0.0); n];
    apply_q_matrix_free(&mesh, &params, &x_q, &mut tmp, &mut qx_mf).expect("apply Q matrix-free");
    for i in 0..n {
        assert!(
            (qx_csr[i] - qx_mf[i].value()).abs() < 1.0e-12,
            "Q spmv vs matrix-free mismatch at {i}: {} vs {}",
            qx_csr[i],
            qx_mf[i].value()
        );
    }

    let q_diag = diag_q_exact(&mesh, &params);
    for (i, di) in q_diag.iter().enumerate() {
        let csr_di = q_csr.get(i, i).expect("Q diagonal present");
        assert!(
            (di.value() - csr_di).abs() < 1.0e-12,
            "diag_q_exact mismatch at {i}: {} vs {csr_di}",
            di.value()
        );
    }

    let hq_mf = half_quadratic_form_q(&mesh, &params, &x_q, &mut tmp)
        .expect("quadratic form")
        .value();
    let hq_csr = 0.5 * x.iter().zip(qx_csr.iter()).map(|(a, b)| a * b).sum::<f64>();
    assert!((hq_mf - hq_csr).abs() < 1.0e-11);

    // 4. Lindgren-Rue-Lindstrom Matérn(nu=1) interior covariance parity + O(h^2) convergence:
    //    Solve Q * col = e_center on h=1.0 (33x33) and h=0.5 (65x65, same [0,32]^2 domain),
    //    checking both exact O(h^2) convergence to continuous sigma^2 * (kappa*d) * K_1(kappa*d)
    //    and <0.5% match to the exact 2D infinite-lattice Fourier Green's function at h=1.0.
    let sym = SymbolicLdlt::analyze(&q_csr, DirectOrdering::Amd).expect("analyze Q");
    let fac = sym
        .factor(&q_csr, &LdltOptions::default())
        .expect("factor Q");
    assert_eq!(
        fac.inertia(),
        Inertia {
            positive: n,
            negative: 0
        }
    );
    let center = mesh.node_index(16, 16);
    let mut e_c = vec![0.0; n];
    e_c[center] = 1.0;
    let cov_col = fac.solve(&e_c).expect("solve Q c = e_center");
    let sd = params.marginal_sd.value();
    let sigma_sq = sd * sd;
    let coarse_err_0 = (cov_col[center] - sigma_sq).abs() / sigma_sq;
    assert!(
        coarse_err_0 < 0.09,
        "coarse h=1.0 SPDE variance error {coarse_err_0:.4} exceeds 9%"
    );

    // Exact 2D infinite-lattice Fourier integral for the discrete 5-point SPDE at h=1.0:
    // C_lat(dx) = (1 / tau^2) * (1 / M^2) * sum_{kx,ky} cos(2*pi*kx*dx/M) / (kappa^2 + 4 - 2cos - 2cos)^2.
    let m_fft = 128usize;
    let inv_tau_sq = 1.0 / params.tau_sq().value();
    let k2 = kappa * kappa;
    for dx in 0..=4usize {
        let mut lat_sum = 0.0_f64;
        for ky in 0..m_fft {
            let ty = 2.0 * core::f64::consts::PI * (ky as f64) / (m_fft as f64);
            let ly = 2.0 - 2.0 * ty.cos();
            for kx in 0..m_fft {
                let tx = 2.0 * core::f64::consts::PI * (kx as f64) / (m_fft as f64);
                let denom = k2 + (2.0 - 2.0 * tx.cos()) + ly;
                lat_sum += ((dx as f64) * tx).cos() / (denom * denom);
            }
        }
        let lattice_exact = inv_tau_sq * lat_sum / ((m_fft * m_fft) as f64);
        let actual = cov_col[mesh.node_index(16 + dx, 16)];
        let rel = (actual - lattice_exact).abs() / lattice_exact;
        assert!(
            rel < 0.005,
            "discrete lattice Green's function mismatch at dx={dx}: actual={actual:.6}, lattice={lattice_exact:.6}, rel={rel:.5}"
        );
    }

    // Refine h -> 0.5 on the same [0, 32] x [0, 32] domain (65x65 mesh): discretization bias
    // must drop by ~4x (O(h^2)) and match continuous Matern(nu=1) within <3% across d in [0, 6].
    let fine_mesh = RegularMesh2D::new(CrsId::NGM_UTM11N, r(0.0), r(0.0), 65, 65, r(0.5), r(0.5))
        .expect("65x65 fine mesh");
    let q_fine = assemble_q_plus_diag_csr(&fine_mesh, &params, None).expect("assemble fine Q");
    let sym_f = SymbolicLdlt::analyze(&q_fine, DirectOrdering::Amd).expect("analyze fine Q");
    let fac_f = sym_f
        .factor(&q_fine, &LdltOptions::default())
        .expect("factor fine Q");
    let fine_center = fine_mesh.node_index(32, 32);
    let mut e_cf = vec![0.0; fine_mesh.n_nodes()];
    e_cf[fine_center] = 1.0;
    let fine_cov = fac_f.solve(&e_cf).expect("solve fine Q");
    let fine_err_0 = (fine_cov[fine_center] - sigma_sq).abs() / sigma_sq;
    assert!(
        fine_err_0 < coarse_err_0 * 0.45,
        "expected O(h^2 log(1/h)) variance error drop: coarse={coarse_err_0:.4}, fine={fine_err_0:.4}"
    );
    for d_int in 0..=6usize {
        let j = fine_mesh.node_index(32 + 2 * d_int, 32);
        let d = d_int as f64;
        let expected = sigma_sq * matern_nu1_corr(kappa * d);
        let actual = fine_cov[j];
        let rel_err = (actual - expected).abs() / expected;
        assert!(
            rel_err < 0.035,
            "fine h=0.5 SPDE Matern(nu=1) mismatch at d={d}: actual={actual:.5}, expected={expected:.5}, rel_err={rel_err:.4}"
        );
    }

    // 5. Prior sampler direct vs PCG parity + empirical variance recovery on 9x9 grid.
    let small = RegularMesh2D::new(
        CrsId::MineGrid { grid_code: 7 },
        r(0.0),
        r(0.0),
        9,
        9,
        r(1.0),
        r(1.0),
    )
    .expect("small mesh");
    let small_params = SpdeParams::new(r(3.0), r(1.2)).expect("params");
    let w_dir = sample_spde_prior_direct(&small, &small_params, 12345, 0).expect("prior direct");
    let w_pcg =
        sample_spde_prior_pcg(&small, &small_params, 12345, 0, r(1e-11), 1000).expect("prior pcg");
    for i in 0..small.n_nodes() {
        assert!((w_dir[i].value() - w_pcg[i].value()).abs() < 1.0e-8);
    }
}

#[test]
fn test_po_lode_4_laplace_direct_vs_pcg_vs_nuts_and_perturb_map_cov() {
    // 1. Differential parity: DirectLdlt (with Sylvester inertia) vs MatrixFreePcg on an 8x8 grid.
    let mesh = RegularMesh2D::new(CrsId::NGM_UTM11N, r(0.0), r(0.0), 8, 8, r(1.0), r(1.0))
        .expect("8x8 mesh");
    let n = mesh.n_nodes();
    let spde = SpdeParams::new(r(3.5), r(0.8)).expect("spde");
    let prior = MineralSystemsPrior::constant(r(-1.2)).expect("prior");
    let mut obs = Vec::with_capacity(n);
    for iy in 0..mesh.ny {
        for ix in 0..mesh.nx {
            let hazard = if ix < 4 { 1.4 } else { 0.3 };
            let count = if (ix == 2 && iy == 3) || (ix == 5 && iy == 5) {
                2
            } else if ix == 1 && iy == 6 {
                1
            } else {
                0
            };
            obs.push(NodeObservation {
                cumulative_hazard: Qty::new(hazard),
                coverage: CoverageConfidence::High,
                manski_era_pi_max: Qty::new(0.0),
                observed_deposits: count,
            });
        }
    }
    let model = ThinnedCoxModel {
        mesh: mesh.clone(),
        spde,
        prior,
        observations: obs,
    };

    let cfg_direct = LaplaceConfig {
        backend: LaplaceBackend::DirectLdlt,
        grad_inf_tol: Qty::new(1.0e-10),
        ..LaplaceConfig::default()
    };
    let cfg_pcg = LaplaceConfig {
        backend: LaplaceBackend::MatrixFreePcg,
        grad_inf_tol: Qty::new(1.0e-10),
        pcg_rel_tol: Qty::new(1.0e-11),
        ..LaplaceConfig::default()
    };

    let fit_direct = fit_cox_laplace(&model, &cfg_direct).expect("direct Laplace fit");
    let fit_pcg = fit_cox_laplace(&model, &cfg_pcg).expect("PCG Laplace fit");

    // PO-LODE-4 certification assertions.
    fit_direct
        .certificate
        .require_certified(r(1.0e-10))
        .expect("direct certified");
    fit_pcg
        .certificate
        .require_certified(r(1.0e-10))
        .expect("pcg certified");
    assert_eq!(fit_direct.certificate.ldlt_inertia, Some((n, 0)));
    assert!(fit_direct.certificate.all_pivots_positive);
    assert!(fit_direct.certificate.grad_inf_norm.value() < 1.0e-10);
    assert!(fit_pcg.certificate.grad_inf_norm.value() < 1.0e-10);

    // Direct vs MatrixFreePcg agreement.
    for i in 0..n {
        assert!(
            (fit_direct.mode_w[i].value() - fit_pcg.mode_w[i].value()).abs() < 1.0e-8,
            "mode mismatch at {i}: {} vs {}",
            fit_direct.mode_w[i].value(),
            fit_pcg.mode_w[i].value()
        );
    }
    assert!(
        (fit_direct.certificate.log_posterior_at_mode.value()
            - fit_pcg.certificate.log_posterior_at_mode.value())
        .abs()
            < 1.0e-10
    );

    // Bitwise determinism across reruns (INV-010).
    let fit_direct_2 = fit_cox_laplace(&model, &cfg_direct).expect("rerun direct");
    assert_eq!(
        fit_direct.certificate.certificate_digest,
        fit_direct_2.certificate.certificate_digest
    );

    // 2. Exact Perturb-and-Map empirical posterior mean & variance vs H^{-1} at center node.
    let h_csr =
        assemble_q_plus_diag_csr(&mesh, &spde, Some(&fit_direct.hessian_diag_add)).expect("H");
    let sym = SymbolicLdlt::analyze(&h_csr, DirectOrdering::Amd).expect("analyze H");
    let fac = sym
        .factor(&h_csr, &LdltOptions::default())
        .expect("factor H");
    let center = mesh.node_index(3, 3);
    let mut e_c = vec![0.0; n];
    e_c[center] = 1.0;
    let exact_var = fac.solve(&e_c).expect("H^{-1} e_c")[center];

    let n_draws = 1500usize;
    let mut mean_c = 0.0_f64;
    let mut m2_c = 0.0_f64;
    for r_idx in 0..n_draws {
        let draw = fit_direct
            .sample_latent_posterior(999, r_idx as u64)
            .expect("posterior draw");
        let val = draw[center].value();
        let delta = val - mean_c;
        mean_c += delta / ((r_idx + 1) as f64);
        m2_c += delta * (val - mean_c);
    }
    let emp_var = m2_c / ((n_draws - 1) as f64);
    let se_mean = (exact_var / (n_draws as f64)).sqrt();
    assert!(
        (mean_c - fit_direct.mode_w[center].value()).abs() < 4.0 * se_mean,
        "Perturb-and-Map mean {mean_c} drifted from mode {} (se={se_mean})",
        fit_direct.mode_w[center].value()
    );
    let rel_var_err = (emp_var - exact_var).abs() / exact_var;
    assert!(
        rel_var_err < 0.12,
        "Perturb-and-Map variance {emp_var:.5} vs exact H^-1 {exact_var:.5} (rel_err={rel_var_err:.3})"
    );

    // 3. Independent NUTS district-scale MCMC fallback agreement on a 3x3 mesh (9 parameters).
    let tiny_mesh = RegularMesh2D::new(CrsId::NGM_UTM11N, r(0.0), r(0.0), 3, 3, r(1.0), r(1.0))
        .expect("3x3 mesh");
    let tiny_n = tiny_mesh.n_nodes();
    let tiny_obs: Vec<NodeObservation> = (0..tiny_n)
        .map(|i| NodeObservation {
            cumulative_hazard: Qty::new(0.8),
            coverage: CoverageConfidence::High,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: u64::from(i == 4),
        })
        .collect();
    let tiny_model = ThinnedCoxModel {
        mesh: tiny_mesh,
        spde: SpdeParams::new(r(2.0), r(0.5)).expect("spde"),
        prior: MineralSystemsPrior::constant(r(-0.8)).expect("prior"),
        observations: tiny_obs,
    };
    let lap = fit_cox_laplace(&tiny_model, &LaplaceConfig::default()).expect("tiny laplace");
    let init = vec![
        lap.mode_w.clone(),
        lap.mode_w
            .iter()
            .map(|v| Qty::new(v.value() + 0.05))
            .collect(),
        lap.mode_w
            .iter()
            .map(|v| Qty::new(v.value() - 0.05))
            .collect(),
        lap.mode_w
            .iter()
            .map(|v| Qty::new(v.value() + 0.02))
            .collect(),
    ];
    let nuts_cfg = NutsConfig {
        seed_root: 0x2026_0233,
        num_warmup: 300,
        num_draws: 400,
        thresholds: DiagnosticThresholds {
            max_rhat: Qty::new(1.02),
            min_bulk_ess: Qty::new(200.0),
            min_tail_ess: Qty::new(200.0),
            ..DiagnosticThresholds::default()
        },
        ..NutsConfig::default()
    };
    let nuts = fit_cox_nuts(&tiny_model, &init, &nuts_cfg).expect("NUTS district fallback");
    nuts.certificate
        .require_certified()
        .expect("NUTS Rhat/ESS certificate passes");
    // Center node posterior mean from exact NUTS agrees closely with Laplace mode.
    let nuts_center_mean = nuts.certificate.parameters[4].mean.value();
    assert!(
        (nuts_center_mean - lap.mode_w[4].value()).abs() < 0.15,
        "NUTS center mean {nuts_center_mean:.4} vs Laplace mode {:.4}",
        lap.mode_w[4].value()
    );
}

#[test]
fn test_po_lode_1_effort_monotonicity_gb01_cover_thinning_and_gate_p4() {
    // 1. GB-01 exact numerical check (plan §11.9):
    //    400 km^2 cell (20x20 km), prior = 0.5 deposits per 1,000 km^2 -> Lambda = 0.2 total
    //    (0.1 shallow half with H=1.0, 0.1 deep-cover half with soil A1 q=0 and mag+aircore H=0.25).
    //    Use a 21x21 grid with hx=hy=1.0 km (total area = 400 km^2), constant log-intensity ln(0.0005),
    //    very tight SPDE sigma=1e-4 so w* ≈ 0 (isolating pure GB-01 thinning integral).
    let mesh = RegularMesh2D::new(CrsId::NGM_UTM11N, r(0.0), r(0.0), 21, 21, r(1.0), r(1.0))
        .expect("400 km^2 mesh");
    let prior = MineralSystemsPrior::constant(r(det::ln(0.0005))).expect("prior 0.5/1000 km2");
    let spde = SpdeParams::new(r(5.0), r(1.0e-4)).expect("tight prior");
    let mut obs = Vec::with_capacity(mesh.n_nodes());
    for _iy in 0..mesh.ny {
        for ix in 0..mesh.nx {
            // Shallow half x < 10 (H = 1.0), deep half x > 10 (H = 0.25), boundary x = 10 gets average.
            let h = if ix < 10 {
                1.0
            } else if ix > 10 {
                0.25
            } else {
                // Exact hazard whose pi = 0.5 * (pi(1.0) + pi(0.25)) so boundary column splits evenly.
                let pi_mid = 0.5
                    * (detection_probability_from_hazard(r(1.0))
                        .expect("pi1")
                        .value()
                        + detection_probability_from_hazard(r(0.25))
                            .expect("pi2")
                            .value());
                -det::ln(1.0 - pi_mid)
            };
            obs.push(NodeObservation {
                cumulative_hazard: Qty::new(h),
                coverage: CoverageConfidence::High,
                manski_era_pi_max: Qty::new(0.0),
                observed_deposits: 0,
            });
        }
    }
    let model = ThinnedCoxModel {
        mesh: mesh.clone(),
        spde,
        prior: prior.clone(),
        observations: obs,
    };
    let fit = fit_cox_laplace(&model, &LaplaceConfig::default()).expect("GB-01 fit");
    let full_rect =
        Polygon2D::rect(CrsId::NGM_UTM11N, r(0.0), r(0.0), r(20.0), r(20.0)).expect("full rect");
    let rep = query_polygon(&fit, &full_rect, &PolygonQueryConfig::default()).expect("GB-01 query");
    // Expected GB-01 values: Lambda_undisc = 0.1*e^-1 + 0.1*e^-0.25 = 0.03679 + 0.07788 = 0.11467
    // P(>=1) = 1 - e^-0.11467 = 0.10834 ("0.108" in GB-01!).
    assert!(
        (rep.expected_n_undisc_at_mode.value() - 0.11467).abs() < 1.0e-3,
        "GB-01 Lambda_undisc = {:.5}, expected 0.11467",
        rep.expected_n_undisc_at_mode.value()
    );
    assert!(
        (rep.prob_at_least_one_undisc.value() - 0.10834).abs() < 1.0e-3,
        "GB-01 P(>=1) = {:.5}, expected 0.10834",
        rep.prob_at_least_one_undisc.value()
    );
    let deep_rect =
        Polygon2D::rect(CrsId::NGM_UTM11N, r(10.0), r(0.0), r(20.0), r(20.0)).expect("deep rect");
    let rep_deep =
        query_polygon(&fit, &deep_rect, &PolygonQueryConfig::default()).expect("deep query");
    let deep_share =
        rep_deep.expected_n_undisc_at_mode.value() / rep.expected_n_undisc_at_mode.value();
    assert!(
        (deep_share - 0.679).abs() < 0.02,
        "GB-01 deep-cover share = {deep_share:.3}, expected ~0.68"
    );

    // 2. PO-LODE-1 metamorphic property test: adding effort with zero new discoveries never
    //    increases undiscovered intensity at added-effort cells and strictly reduces total
    //    expected undiscovered deposits across 20 seeded perturbations.
    let small_mesh =
        RegularMesh2D::new(CrsId::NGM_UTM11N, r(0.0), r(0.0), 7, 7, r(1.0), r(1.0)).expect("7x7");
    let small_n = small_mesh.n_nodes();
    let base_obs: Vec<NodeObservation> = (0..small_n)
        .map(|i| NodeObservation {
            cumulative_hazard: Qty::new(0.4),
            coverage: CoverageConfidence::High,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: u64::from(i == 10 || i == 36),
        })
        .collect();
    let base_model = ThinnedCoxModel {
        mesh: small_mesh.clone(),
        spde: SpdeParams::new(r(2.5), r(0.7)).expect("spde"),
        prior: MineralSystemsPrior::constant(r(-1.0)).expect("prior"),
        observations: base_obs.clone(),
    };
    let base_fit = fit_cox_laplace(&base_model, &LaplaceConfig::default()).expect("base fit");
    let base_undisc = base_fit.mode_undiscovered_intensity();
    let base_full =
        Polygon2D::rect(CrsId::NGM_UTM11N, r(0.0), r(0.0), r(6.0), r(6.0)).expect("6x6 rect");
    let base_rep =
        query_polygon(&base_fit, &base_full, &PolygonQueryConfig::default()).expect("base rep");

    let mut rng = PhiloxStream::new(rng_key(777, 1));
    for _trial in 0..20 {
        let mut perturbed = base_obs.clone();
        let mut bumped_cells = Vec::new();
        for (i, cell) in perturbed.iter_mut().enumerate() {
            if rng.next_u64().is_multiple_of(3) {
                let add_h = 0.2 + ((rng.next_u64() % 100) as f64) * 0.02;
                cell.cumulative_hazard = Qty::new(cell.cumulative_hazard.value() + add_h);
                bumped_cells.push(i);
            }
        }
        assert!(!bumped_cells.is_empty());
        let pert_model = ThinnedCoxModel {
            observations: perturbed,
            ..base_model.clone()
        };
        let pert_fit = fit_cox_laplace(&pert_model, &LaplaceConfig::default()).expect("pert fit");
        let pert_undisc = pert_fit.mode_undiscovered_intensity();
        for &c in &bumped_cells {
            assert!(
                pert_undisc[c].value() <= base_undisc[c].value() + 1.0e-12,
                "PO-LODE-1 violated at bumped cell {c}: {} > {}",
                pert_undisc[c].value(),
                base_undisc[c].value()
            );
        }
        let pert_rep =
            query_polygon(&pert_fit, &base_full, &PolygonQueryConfig::default()).expect("pert rep");
        assert!(
            pert_rep.expected_n_undisc_at_mode.value() < base_rep.expected_n_undisc_at_mode.value(),
            "PO-LODE-1 total E[N_undisc] did not decrease: {} vs {}",
            pert_rep.expected_n_undisc_at_mode.value(),
            base_rep.expected_n_undisc_at_mode.value()
        );
    }

    // 3. GATE-LODE-P4 refusal & Manski bounds when >40% of domain has Low/Unknown effort coverage.
    let mut low_cov_obs = base_obs;
    for cell in low_cov_obs.iter_mut().take(35) {
        cell.coverage = CoverageConfidence::Low;
        cell.manski_era_pi_max = Qty::new(0.45);
    }
    let low_cov_model = ThinnedCoxModel {
        observations: low_cov_obs,
        ..base_model
    };
    let low_fit = fit_cox_laplace(&low_cov_model, &LaplaceConfig::default()).expect("low cov fit");
    assert!(low_fit.digitized_effort_fraction.value() < 0.60);
    let err = query_polygon(
        &low_fit,
        &base_full,
        &PolygonQueryConfig {
            enforce_gate_lode_p4: true,
            ..PolygonQueryConfig::default()
        },
    )
    .expect_err("GATE-LODE-P4 must refuse unguarded absolute probability below 60% coverage");
    assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());

    let manski_rep = query_polygon(
        &low_fit,
        &base_full,
        &PolygonQueryConfig {
            enforce_gate_lode_p4: false,
            n_posterior_draws: 64,
            ..PolygonQueryConfig::default()
        },
    )
    .expect("Manski bounds allowed when P4 gate not forcing absolute point claim");
    assert!(!manski_rep.gate_lode_p4_passed);
    let (p_lo, p_hi) = manski_rep
        .manski_prob_bounds
        .expect("Manski bounds must be emitted for A4 ground");
    assert!(p_lo.value() < p_hi.value() && p_lo.value() >= 0.0 && p_hi.value() <= 1.0);
}

#[test]
fn test_po_lode_2_identity_po_lode_3_mesh_refinement_and_gb03_jensen() {
    // 3-level refinement ladder: 17x17 (h=1.0), 33x33 (h=0.5), 65x65 (h=0.25) on [0, 16] x [0, 16].
    let rect = Polygon2D::rect(CrsId::NGM_UTM11N, r(3.0), r(4.0), r(11.0), r(12.0)).expect("rect");
    let diamond = Polygon2D::simple(
        CrsId::NGM_UTM11N,
        vec![
            (Qty::new(8.0), Qty::new(3.0)),
            (Qty::new(13.0), Qty::new(8.0)),
            (Qty::new(8.0), Qty::new(13.0)),
            (Qty::new(3.0), Qty::new(8.0)),
        ],
    )
    .expect("diamond");

    let mut rect_totals = Vec::new();
    let mut diamond_totals = Vec::new();
    for &steps in &[16usize, 32, 64] {
        let h = 16.0 / (steps as f64);
        let mesh = RegularMesh2D::new(
            CrsId::NGM_UTM11N,
            r(0.0),
            r(0.0),
            steps + 1,
            steps + 1,
            r(h),
            r(h),
        )
        .expect("ladder mesh");
        let n = mesh.n_nodes();
        let mut source_odds = Vec::with_capacity(n);
        let mut trap_odds = Vec::with_capacity(n);
        let mut obs = Vec::with_capacity(n);
        for iy in 0..mesh.ny {
            for ix in 0..mesh.nx {
                let (x, y) = mesh.node_coord(ix, iy);
                // Smooth spatially varying mineral-systems proxies where Trap is strictly weaker
                // than Source everywhere in the query polygon.
                source_odds.push(Qty::new(1.5 + 0.05 * (x.value() - 8.0)));
                trap_odds.push(Qty::new(-0.6 + 0.04 * (y.value() - 8.0)));
                let haz = 0.3 + 0.03 * x.value();
                obs.push(NodeObservation {
                    cumulative_hazard: Qty::new(haz),
                    coverage: CoverageConfidence::High,
                    manski_era_pi_max: Qty::new(0.0),
                    observed_deposits: 0,
                });
            }
        }
        let prior = MineralSystemsPrior::with_ingredients(
            r(-2.0),
            vec![
                IngredientProxy {
                    ingredient: Ingredient::Source,
                    log_odds_per_node: source_odds,
                },
                IngredientProxy {
                    ingredient: Ingredient::Trap,
                    log_odds_per_node: trap_odds,
                },
            ],
        )
        .expect("mineral systems prior");
        let model = ThinnedCoxModel {
            mesh,
            spde: SpdeParams::new(r(4.0), r(0.25)).expect("spde"),
            prior,
            observations: obs,
        };
        let cfg = LaplaceConfig {
            backend: LaplaceBackend::MatrixFreePcg,
            grad_inf_tol: Qty::new(1.0e-7),
            pcg_rel_tol: Qty::new(1.0e-9),
            ..LaplaceConfig::default()
        };
        let fit = fit_cox_laplace(&model, &cfg).expect("ladder fit");

        let r_rep = query_polygon(&fit, &rect, &PolygonQueryConfig::default()).expect("rect query");
        let d_rep =
            query_polygon(&fit, &diamond, &PolygonQueryConfig::default()).expect("diamond query");

        // PO-LODE-2 exact identity: E[N_obs(A)] + E[N_undisc(A)] == E[N(A)] within 1e-12 relative.
        let rect_rel = ((r_rep.expected_n_obs_at_mode.value()
            + r_rep.expected_n_undisc_at_mode.value())
            - r_rep.expected_n_total_at_mode.value())
        .abs()
            / r_rep.expected_n_total_at_mode.value();
        assert!(rect_rel < 1.0e-12, "PO-LODE-2 rect rel error = {rect_rel}");
        let diam_rel = ((d_rep.expected_n_obs_at_mode.value()
            + d_rep.expected_n_undisc_at_mode.value())
            - d_rep.expected_n_total_at_mode.value())
        .abs()
            / d_rep.expected_n_total_at_mode.value();
        assert!(
            diam_rel < 1.0e-12,
            "PO-LODE-2 diamond rel error = {diam_rel}"
        );

        // Limiting ingredient attribution (§11.5(A)).
        assert_eq!(r_rep.limiting_ingredient, Some(Ingredient::Trap));
        assert_eq!(d_rep.limiting_ingredient, Some(Ingredient::Trap));

        rect_totals.push(r_rep.expected_n_undisc_at_mode.value());
        diamond_totals.push(d_rep.expected_n_undisc_at_mode.value());
    }

    // PO-LODE-3 mesh refinement invariance within 2% between coarse/medium and medium/fine.
    let rect_diff_coarse_fine = (rect_totals[0] - rect_totals[2]).abs() / rect_totals[2];
    let rect_diff_med_fine = (rect_totals[1] - rect_totals[2]).abs() / rect_totals[2];
    assert!(
        rect_diff_coarse_fine < 0.02 && rect_diff_med_fine < 0.005,
        "PO-LODE-3 rect refinement drift: coarse-fine={rect_diff_coarse_fine:.4}, med-fine={rect_diff_med_fine:.4}"
    );
    let diam_diff_med_fine = (diamond_totals[1] - diamond_totals[2]).abs() / diamond_totals[2];
    assert!(
        diam_diff_med_fine < 0.02,
        "PO-LODE-3 diamond refinement drift: med-fine={diam_diff_med_fine:.4}"
    );

    // GB-03 Jensen's inequality check: 1 - E[exp(-Lambda)] < 1 - exp(-E[Lambda]) strictly when
    // latent posterior has non-zero variance.
    let j_mesh =
        RegularMesh2D::new(CrsId::NGM_UTM11N, r(0.0), r(0.0), 6, 6, r(1.0), r(1.0)).expect("6x6");
    let j_obs = vec![
        NodeObservation {
            cumulative_hazard: Qty::new(0.2),
            coverage: CoverageConfidence::High,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: 0,
        };
        j_mesh.n_nodes()
    ];
    let j_model = ThinnedCoxModel {
        mesh: j_mesh,
        spde: SpdeParams::new(r(3.0), r(1.2)).expect("high variance spde"),
        prior: MineralSystemsPrior::constant(r(-2.5)).expect("prior"),
        observations: j_obs,
    };
    let j_fit = fit_cox_laplace(&j_model, &LaplaceConfig::default()).expect("jensen fit");
    let j_rect =
        Polygon2D::rect(CrsId::NGM_UTM11N, r(0.0), r(0.0), r(5.0), r(5.0)).expect("5x5 rect");
    let draws = 400usize;
    let q_rep = query_polygon(
        &j_fit,
        &j_rect,
        &PolygonQueryConfig {
            n_posterior_draws: draws,
            seed_root: 0x6B03,
            ..PolygonQueryConfig::default()
        },
    )
    .expect("GB-03 query");
    // Recompute mean(Lambda) over the exact same draws to verify strict Jensen gap.
    let weights = j_fit.mesh.polygon_node_weights(&j_rect).expect("weights");
    let mut sum_lam = 0.0_f64;
    for r_idx in 0..draws {
        let w = j_fit
            .sample_latent_posterior(0x6B03, r_idx as u64)
            .expect("draw");
        let lam: f64 = weights
            .iter()
            .map(|&(idx, a)| {
                a.value()
                    * det::exp(j_fit.prior_offset[idx].value() + w[idx].value())
                    * (1.0 - j_fit.pi_lo[idx].value())
            })
            .sum();
        sum_lam += lam;
    }
    let mean_lam = sum_lam / (draws as f64);
    let plug_in_naive = 1.0 - det::exp(-mean_lam);
    assert!(
        q_rep.prob_at_least_one_undisc.value() < plug_in_naive - 1.0e-3,
        "GB-03 Jensen gap expected: outside={:.5} vs naive inside={:.5}",
        q_rep.prob_at_least_one_undisc.value(),
        plug_in_naive
    );
    assert!(
        q_rep.prob_p10.value() <= q_rep.prob_p50.value()
            && q_rep.prob_p50.value() <= q_rep.prob_p90.value()
    );
}

#[test]
fn test_gb05_spliced_lognormal_gpd_marks_and_compound_cox() {
    let dist = SplicedLognormalGpd::new(r(det::ln(40.0)), r(1.2), r(200.0), r(0.25), r(120.0))
        .expect("valid spliced lognormal-GPD");

    // Refuses xi >= 1 (infinite mean).
    let bad = SplicedLognormalGpd::new(r(det::ln(40.0)), r(1.2), r(200.0), r(1.0), r(120.0))
        .expect_err("xi >= 1 must refuse");
    assert_eq!(bad.code, RefusalCode::OutsidePhysicalDomain109.as_str());

    let analytic_mean = dist.exact_mean_tonnes().value();
    let median = dist.quantile(r(0.5)).expect("median").value();
    // GB-05: heavy-tailed mean strictly dominates median.
    assert!(
        analytic_mean > 1.8 * median,
        "expected mean ({analytic_mean:.2}) >> median ({median:.2})"
    );

    // Monte Carlo cross-check of inverse CDF against closed-form exact_mean_tonnes().
    let mut rng = PhiloxStream::new(rng_key(0x6B05, 1));
    let n_mc = 40_000usize;
    let mut sum = 0.0_f64;
    for _ in 0..n_mc {
        let u = ((rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
        sum += dist.quantile(r(u)).expect("quantile").value();
    }
    let mc_mean = sum / (n_mc as f64);
    let rel_err = (mc_mean - analytic_mean).abs() / analytic_mean;
    assert!(
        rel_err < 0.03,
        "spliced lognormal-GPD MC mean {mc_mean:.2} vs exact {analytic_mean:.2} (rel={rel_err:.4})"
    );

    // Compound Cox contained-metal query retains explicit deck_id and tier_one_definition_id.
    let mesh =
        RegularMesh2D::new(CrsId::NGM_UTM11N, r(0.0), r(0.0), 5, 5, r(1.0), r(1.0)).expect("5x5");
    let model = ThinnedCoxModel {
        mesh: mesh.clone(),
        spde: SpdeParams::new(r(2.5), r(0.4)).expect("spde"),
        prior: MineralSystemsPrior::constant(r(-1.5)).expect("prior"),
        observations: vec![
            NodeObservation {
                cumulative_hazard: Qty::new(0.2),
                coverage: CoverageConfidence::High,
                manski_era_pi_max: Qty::new(0.0),
                observed_deposits: 0,
            };
            mesh.n_nodes()
        ],
    };
    let fit = fit_cox_laplace(&model, &LaplaceConfig::default()).expect("fit");
    let rect = Polygon2D::rect(CrsId::NGM_UTM11N, r(0.0), r(0.0), r(4.0), r(4.0)).expect("rect");
    let mark = GradeTonnageMarkModel {
        tonnage: dist,
        log_grade_mean: Qty::new(det::ln(2.0)),
        log_grade_sd: Qty::new(0.35),
        grade_tonnage_corr: Qty::new(-0.2),
        max_depth_m: Qty::new(600.0),
        post_discovery_growth: Qty::new(1.5),
    };
    let filter = EconomicMarkFilter {
        deck_id: "deck-2026-base-v1".into(),
        min_contained_metal: Qty::new(50.0),
        min_grade: Qty::new(0.8),
        max_depth_m: Qty::new(500.0),
    };
    let t1 = TierOneDefinition {
        definition_id: "industry_5moz_equiv".into(),
        min_contained_metal: Qty::new(500.0),
    };
    let rep = query_polygon(
        &fit,
        &rect,
        &PolygonQueryConfig {
            n_posterior_draws: 120,
            seed_root: 0xC0C0,
            mark_model: Some(mark),
            economic_filter: Some(filter),
            tier_one: Some(t1),
            ..PolygonQueryConfig::default()
        },
    )
    .expect("compound Cox query");
    let cm = rep
        .contained_metal
        .expect("contained_metal summary present");
    assert_eq!(cm.deck_id, "deck-2026-base-v1");
    assert_eq!(
        cm.tier_one_definition_id.as_deref(),
        Some("industry_5moz_equiv")
    );
    assert!(cm.mean_contained_metal.value() > 0.0);
    assert!(cm.p10_contained_metal.value() <= cm.p50_contained_metal.value());
    assert!(cm.p50_contained_metal.value() <= cm.p90_contained_metal.value());
    let p_t1 = cm
        .prob_at_least_one_tier_one
        .expect("tier one prob")
        .value();
    assert!((0.0..=1.0).contains(&p_t1));
}

#[test]
fn test_po_lode_6_and_gb02_bayesian_search_cox_vs_single_target_and_af447() {
    // GB-02 exact worked example (plan §11.9):
    // Prior P(>= 1) = 0.20 => Lambda = -ln(0.80) = 0.22314355.
    // 3 dry holes, d_h = 0.35 => miss = 0.65^3 = 0.274625, D = 0.725375.
    let lam0 = -det::ln(0.80);
    let spec_35 = NegativeDrillSpec {
        target_cell: 0,
        dry_hole_count: 3,
        detection_hypotheses: vec![DetectionHypothesis {
            weight: Qty::new(1.0),
            hole_detection_prob: Qty::new(0.35),
        }],
    };

    // 1. Cox mode: Lambda' = 0.06128, P' = 0.05944 ("0.059"), elsewhere strictly unchanged.
    let cox_before = qs_vec(&[lam0, 0.30, 0.15]);
    let cox_upd =
        apply_negative_drill_update(SearchMode::Cox, &cox_before, &spec_35).expect("Cox update");
    assert!((cox_upd.target_prob_before.value() - 0.20).abs() < 1.0e-12);
    assert!(
        (cox_upd.target_prob_after.value() - 0.059_441).abs() < 1.0e-4,
        "GB-02 Cox P' = {:.6}",
        cox_upd.target_prob_after.value()
    );
    assert_eq!(cox_upd.mass_moved_elsewhere.value(), 0.0);
    assert_eq!(cox_upd.after[1], cox_before[1]);
    assert_eq!(cox_upd.after[2], cox_before[2]);

    // 2. Single-target Koopman mode (PO-LODE-6): p' = 0.06425 ("0.064"), others x1.1697 ("x1.17"),
    //    exact total mass conservation sum(after) == 1.0.
    let st_before = qs_vec(&[0.20, 0.50, 0.30]);
    let st_upd = apply_negative_drill_update(
        SearchMode::SingleTarget {
            anomaly_exists_prob: Qty::new(1.0),
        },
        &st_before,
        &spec_35,
    )
    .expect("SingleTarget update");
    assert!(
        (st_upd.target_prob_after.value() - 0.064_245).abs() < 1.0e-4,
        "GB-02 SingleTarget p' = {:.6}",
        st_upd.target_prob_after.value()
    );
    let scale_other = st_upd.after[1].value() / st_before[1].value();
    assert!(
        (scale_other - 1.169_69).abs() < 1.0e-3,
        "GB-02 SingleTarget scale = {scale_other:.5}"
    );
    let mass_sum: f64 = st_upd.after.iter().map(|v| v.value()).sum();
    assert!(
        (mass_sum - 1.0).abs() < 1.0e-14,
        "PO-LODE-6 mass conservation failed"
    );
    assert!(st_upd.mass_moved_elsewhere.value() > 0.13);

    // 3. AF447 hierarchical detection check: 50/50 on {0.35, 0.15} prevents over-clearing.
    let spec_af447 = NegativeDrillSpec {
        target_cell: 0,
        dry_hole_count: 3,
        detection_hypotheses: vec![
            DetectionHypothesis {
                weight: Qty::new(0.5),
                hole_detection_prob: Qty::new(0.35),
            },
            DetectionHypothesis {
                weight: Qty::new(0.5),
                hole_detection_prob: Qty::new(0.15),
            },
        ],
    };
    let af_upd = apply_negative_drill_update(SearchMode::Cox, &cox_before, &spec_af447)
        .expect("AF447 update");
    assert!(
        (af_upd.target_prob_after.value() - 0.095_05).abs() < 1.0e-3,
        "GB-02 AF447 posterior P' = {:.5}",
        af_upd.target_prob_after.value()
    );
    // Dry holes shift posterior belief slightly toward the lower-detection hypothesis (d = 0.15).
    assert!(af_upd.detection_posterior_weights[1].value() > 0.5);

    // 4. Hard refusals: detection == 1.0 ("Detection is never 1") and CRS errors (G-CRS-1).
    let bad_det = NegativeDrillSpec {
        target_cell: 0,
        dry_hole_count: 1,
        detection_hypotheses: vec![DetectionHypothesis {
            weight: Qty::new(1.0),
            hole_detection_prob: Qty::new(1.0),
        }],
    };
    let det_err = apply_negative_drill_update(SearchMode::Cox, &cox_before, &bad_det)
        .expect_err("d_h == 1.0 must refuse");
    assert_eq!(det_err.code, RefusalCode::OutsidePhysicalDomain109.as_str());

    let crs_err = RegularMesh2D::new(CrsId::Epsg4326, r(0.0), r(0.0), 4, 4, r(1.0), r(1.0))
        .expect_err("Epsg4326 geographic CRS must refuse");
    assert_eq!(
        crs_err.code,
        RefusalCode::CrsUnregisteredOrIncompatible106.as_str()
    );

    let utm_mesh = RegularMesh2D::new(CrsId::NGM_UTM11N, r(0.0), r(0.0), 4, 4, r(1.0), r(1.0))
        .expect("utm11n");
    let wrong_poly =
        Polygon2D::rect(CrsId::REKO_DIQ_UTM41N, r(0.0), r(0.0), r(2.0), r(2.0)).expect("utm41n");
    let mismatch = utm_mesh
        .polygon_node_weights(&wrong_poly)
        .expect_err("CRS mismatch must refuse");
    assert_eq!(
        mismatch.code,
        RefusalCode::CrsUnregisteredOrIncompatible106.as_str()
    );

    // 5. Fresh-eyes hardening regressions:
    //    (a) Cox negative-drill log-sum-exp survives extreme lam0=5000 without underflow/NaN.
    let extreme_cox =
        apply_negative_drill_update(SearchMode::Cox, &qs_vec(&[5000.0, 1.0]), &spec_af447)
            .expect("log-sum-exp Cox survives lam0=5000");
    assert!(extreme_cox.target_prob_after.value().is_finite());
    assert!(
        extreme_cox
            .detection_posterior_weights
            .iter()
            .all(|w| w.value().is_finite())
    );
    //    (b) SingleTarget with p_t=1.0 and underflowing (1-0.9)^1000 refuses with 207 instead of NaN.
    let underflow_spec = NegativeDrillSpec {
        target_cell: 0,
        dry_hole_count: 1000,
        detection_hypotheses: vec![DetectionHypothesis {
            weight: Qty::new(1.0),
            hole_detection_prob: Qty::new(0.9),
        }],
    };
    let uf_err = apply_negative_drill_update(
        SearchMode::SingleTarget {
            anomaly_exists_prob: Qty::new(1.0),
        },
        &qs_vec(&[1.0, 0.0]),
        &underflow_spec,
    )
    .expect_err("SingleTarget likelihood underflow must refuse with 207");
    assert_eq!(
        uf_err.code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );
    //    (c) Duplicate mineral-systems ingredients refuse with 109.
    let dup_prior = MineralSystemsPrior::with_ingredients(
        r(0.0),
        vec![
            IngredientProxy {
                ingredient: Ingredient::Trap,
                log_odds_per_node: vec![Qty::new(0.0); 16],
            },
            IngredientProxy {
                ingredient: Ingredient::Trap,
                log_odds_per_node: vec![Qty::new(0.0); 16],
            },
        ],
    )
    .expect("construct");
    let dup_err = dup_prior
        .evaluate_log_offset(16)
        .expect_err("duplicate ingredient must refuse");
    assert_eq!(dup_err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
}

#[test]
fn test_matrix_free_pcg_10k_nodes_scale_and_subsecond_polygon_query() {
    let mesh = RegularMesh2D::new(CrsId::NGM_UTM11N, r(0.0), r(0.0), 100, 100, r(1.0), r(1.0))
        .expect("100x100 mesh");
    let n = mesh.n_nodes();
    let mut obs = vec![
        NodeObservation {
            cumulative_hazard: Qty::new(0.5),
            coverage: CoverageConfidence::High,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: 0,
        };
        n
    ];
    for &(ix, iy) in &[(20, 30), (50, 50), (75, 25), (35, 80), (60, 70)] {
        obs[mesh.node_index(ix, iy)].observed_deposits = 1;
    }
    let model = ThinnedCoxModel {
        mesh: mesh.clone(),
        spde: SpdeParams::new(r(4.0), r(0.6)).expect("spde"),
        prior: MineralSystemsPrior::constant(r(-7.5)).expect("prior"),
        observations: obs,
    };
    let fit = fit_cox_laplace(&model, &LaplaceConfig::matrix_free_large_scale()).expect("10k fit");
    fit.certificate
        .require_certified(r(1.0e-6))
        .expect("10k certified");

    let poly =
        Polygon2D::rect(CrsId::NGM_UTM11N, r(15.0), r(20.0), r(65.0), r(75.0)).expect("poly");
    let t0 = Instant::now();
    let rep = query_polygon(&fit, &poly, &PolygonQueryConfig::default()).expect("10k query");
    let elapsed = t0.elapsed();
    assert!(
        elapsed.as_secs_f64() < 1.0,
        "10k polygon query took {elapsed:?}"
    );
    let rel = ((rep.expected_n_obs_at_mode.value() + rep.expected_n_undisc_at_mode.value())
        - rep.expected_n_total_at_mode.value())
    .abs()
        / rep.expected_n_total_at_mode.value();
    assert!(rel < 1.0e-12);
}

#[test]
#[ignore = "GATE-LODE-P6 1,000,000-node release benchmark; run with cargo test --release -p fmine-infer --test bd_233_spde_cox -- --ignored --nocapture"]
fn test_gate_lode_p6_one_million_nodes_laplace_and_polygon_query() {
    let mesh = RegularMesh2D::new(
        CrsId::NGM_UTM11N,
        r(0.0),
        r(0.0),
        1000,
        1000,
        r(1.0),
        r(1.0),
    )
    .expect("1000x1000 (1,000,000-node) mesh");
    let n = mesh.n_nodes();
    assert_eq!(n, 1_000_000);
    let mut obs = vec![
        NodeObservation {
            cumulative_hazard: Qty::new(0.4),
            coverage: CoverageConfidence::High,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: 0,
        };
        n
    ];
    for k in 0..25usize {
        let ix = 50 + (k * 37) % 900;
        let iy = 50 + (k * 73) % 900;
        obs[mesh.node_index(ix, iy)].observed_deposits = 1;
    }
    let model = ThinnedCoxModel {
        mesh,
        spde: SpdeParams::new(r(4.0), r(0.5)).expect("spde"),
        prior: MineralSystemsPrior::constant(r(-10.5)).expect("prior"),
        observations: obs,
    };

    let t_fit = Instant::now();
    let fit = fit_cox_laplace(&model, &LaplaceConfig::matrix_free_large_scale())
        .expect("1M-node Laplace fit");
    let fit_secs = t_fit.elapsed().as_secs_f64();
    fit.certificate
        .require_certified(r(1.0e-6))
        .expect("1M-node PO-LODE-4 certified");

    let poly = Polygon2D::rect(CrsId::NGM_UTM11N, r(100.0), r(100.0), r(450.0), r(450.0))
        .expect("1M-node query polygon");
    let t_query = Instant::now();
    let rep = query_polygon(&fit, &poly, &PolygonQueryConfig::default()).expect("1M-node query");
    let query_secs = t_query.elapsed().as_secs_f64();

    eprintln!(
        "GATE-LODE-P6 benchmark: n_nodes={}, newton_iters={}, grad_inf={:.3e}, fit_secs={:.3}s (<3600s), polygon_query_secs={:.6}s (<1.0s), E[N_undisc]={:.4}",
        n,
        fit.certificate.iterations,
        fit.certificate.grad_inf_norm.value(),
        fit_secs,
        query_secs,
        rep.expected_n_undisc_at_mode.value()
    );
    assert!(
        fit_secs < 3600.0,
        "GATE-LODE-P6 fit exceeded 1h: {fit_secs:.2}s"
    );
    assert!(
        query_secs < 1.0,
        "GATE-LODE-P6 polygon query exceeded 1s: {query_secs:.4}s"
    );
}

#[test]
fn test_fresh_eyes_regressions_struct_bypass_partial_marks_overflow_and_digests() {
    // 1. Struct-literal bypass of RegularMesh2D, SpdeParams, and SplicedLognormalGpd must refuse.
    let bad_mesh = RegularMesh2D {
        crs: CrsId::NGM_UTM11N,
        origin_x: Qty::new(0.0),
        origin_y: Qty::new(0.0),
        nx: 0,
        ny: 4,
        hx: Qty::new(1.0),
        hy: Qty::new(1.0),
    };
    let good_spde = SpdeParams::new(r(3.0), r(0.5)).expect("valid spde");
    assert_eq!(
        assemble_k_csr(&bad_mesh, &good_spde)
            .expect_err("nx=0 must refuse")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    let good_mesh = RegularMesh2D::new(CrsId::NGM_UTM11N, r(0.0), r(0.0), 4, 4, r(1.0), r(1.0))
        .expect("4x4 mesh");
    let bad_spde = SpdeParams {
        range_m: Qty::new(-2.0),
        marginal_sd: Qty::new(0.5),
    };
    assert_eq!(
        assemble_q_plus_diag_csr(&good_mesh, &bad_spde, None)
            .expect_err("range_m<=0 must refuse")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    let mut out = vec![Qty::new(0.0); good_mesh.n_nodes()];
    assert_eq!(
        apply_k_matrix_free(&good_mesh, &bad_spde, &out.clone(), &mut out)
            .expect_err("apply_k_matrix_free must refuse invalid spde")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // 2. Huge finite rhs causing L2 norm overflow in PCG must refuse (never fake rel=0.0).
    let huge_rhs = vec![Qty::new(1.0e200); good_mesh.n_nodes()];
    assert_eq!(
        solve_k_pcg(&good_mesh, &good_spde, &huge_rhs, r(1.0e-8), 20)
            .expect_err("overflowing rhs norm must refuse")
            .code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );
    let q_diag = diag_q_exact(&good_mesh, &good_spde);
    let zero_d = vec![Qty::new(0.0); good_mesh.n_nodes()];
    assert_eq!(
        solve_hessian_pcg(
            &good_mesh,
            &good_spde,
            &zero_d,
            &q_diag,
            &huge_rhs,
            r(1.0e-8),
            20
        )
        .expect_err("overflowing hessian rhs norm must refuse")
        .code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );

    // 3. Struct-literal SplicedLognormalGpd with xi >= 1 must refuse in quantile() and validate().
    let bad_tonnage = SplicedLognormalGpd {
        mu_log_tonnes: Qty::new(3.0),
        sigma_log_tonnes: Qty::new(0.8),
        splice_threshold_tonnes: Qty::new(100.0),
        gpd_xi: Qty::new(1.2),
        gpd_beta: Qty::new(50.0),
    };
    assert_eq!(
        bad_tonnage
            .quantile(r(0.5))
            .expect_err("xi>=1 struct literal must refuse")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // 4. Partial mark config or n_posterior_draws == 0 with mark_model must refuse;
    //    PGQR digest must commit deck_id and contained_metal summary.
    let model = ThinnedCoxModel {
        mesh: good_mesh.clone(),
        spde: good_spde,
        prior: MineralSystemsPrior::constant(r(-1.5)).expect("prior"),
        observations: vec![
            NodeObservation {
                cumulative_hazard: Qty::new(0.25),
                coverage: CoverageConfidence::High,
                manski_era_pi_max: Qty::new(0.0),
                observed_deposits: 0,
            };
            good_mesh.n_nodes()
        ],
    };
    let fit = fit_cox_laplace(&model, &LaplaceConfig::default()).expect("fit");
    let poly = Polygon2D::rect(CrsId::NGM_UTM11N, r(0.0), r(0.0), r(3.0), r(3.0)).expect("poly");
    let valid_tonnage =
        SplicedLognormalGpd::new(r(det::ln(30.0)), r(0.9), r(120.0), r(0.2), r(60.0))
            .expect("valid tonnage");
    let mark = GradeTonnageMarkModel {
        tonnage: valid_tonnage,
        log_grade_mean: Qty::new(det::ln(2.0)),
        log_grade_sd: Qty::new(0.3),
        grade_tonnage_corr: Qty::new(-0.1),
        max_depth_m: Qty::new(500.0),
        post_discovery_growth: Qty::new(1.0),
    };
    let filter_a = EconomicMarkFilter {
        deck_id: "DECK-A".to_string(),
        min_contained_metal: Qty::new(10.0),
        min_grade: Qty::new(0.5),
        max_depth_m: Qty::new(500.0),
    };
    let filter_b = EconomicMarkFilter {
        deck_id: "DECK-B".to_string(),
        ..filter_a.clone()
    };

    // Partial: mark_model without economic_filter
    assert_eq!(
        query_polygon(
            &fit,
            &poly,
            &PolygonQueryConfig {
                n_posterior_draws: 16,
                mark_model: Some(mark),
                economic_filter: None,
                ..PolygonQueryConfig::default()
            }
        )
        .expect_err("mark_model without economic_filter must refuse")
        .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    // Partial: tier_one without mark_model
    assert_eq!(
        query_polygon(
            &fit,
            &poly,
            &PolygonQueryConfig {
                n_posterior_draws: 16,
                tier_one: Some(TierOneDefinition {
                    definition_id: "T1".to_string(),
                    min_contained_metal: Qty::new(500.0),
                }),
                ..PolygonQueryConfig::default()
            }
        )
        .expect_err("tier_one without mark_model must refuse")
        .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    // Degenerate: mark_model with n_posterior_draws == 0
    assert_eq!(
        query_polygon(
            &fit,
            &poly,
            &PolygonQueryConfig {
                n_posterior_draws: 0,
                mark_model: Some(mark),
                economic_filter: Some(filter_a.clone()),
                ..PolygonQueryConfig::default()
            }
        )
        .expect_err("mark_model with n_posterior_draws==0 must refuse")
        .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // PGQR digest sensitivity to deck_id & contained_metal payload.
    let rep_a = query_polygon(
        &fit,
        &poly,
        &PolygonQueryConfig {
            n_posterior_draws: 32,
            seed_root: 0xFACE,
            mark_model: Some(mark),
            economic_filter: Some(filter_a),
            ..PolygonQueryConfig::default()
        },
    )
    .expect("rep_a");
    let rep_b = query_polygon(
        &fit,
        &poly,
        &PolygonQueryConfig {
            n_posterior_draws: 32,
            seed_root: 0xFACE,
            mark_model: Some(mark),
            economic_filter: Some(filter_b),
            ..PolygonQueryConfig::default()
        },
    )
    .expect("rep_b");
    assert_ne!(
        rep_a.report_digest, rep_b.report_digest,
        "PGQR digest must commit deck_id and contained_metal"
    );

    // 5. SRCH digest sensitivity to detection hypotheses even when dry_hole_count == 0
    //    (where before/after/probs are identical, so digest MUST still commit hypotheses).
    let before = qs_vec(&[0.4, 0.6]);
    let spec_1 = NegativeDrillSpec {
        target_cell: 0,
        dry_hole_count: 0,
        detection_hypotheses: vec![DetectionHypothesis {
            weight: Qty::new(1.0),
            hole_detection_prob: Qty::new(0.25),
        }],
    };
    let spec_2 = NegativeDrillSpec {
        target_cell: 0,
        dry_hole_count: 0,
        detection_hypotheses: vec![DetectionHypothesis {
            weight: Qty::new(1.0),
            hole_detection_prob: Qty::new(0.50),
        }],
    };
    let u1 = apply_negative_drill_update(SearchMode::Cox, &before, &spec_1).expect("u1");
    let u2 = apply_negative_drill_update(SearchMode::Cox, &before, &spec_2).expect("u2");
    assert_ne!(
        u1.update_digest, u2.update_digest,
        "SRCH digest must commit detection hypotheses and posterior weights"
    );
}
