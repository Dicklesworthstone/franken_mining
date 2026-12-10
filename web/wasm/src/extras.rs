//! Smaller kernels for the figures, each the crate's own function:
//! - `fmine-plant::grinding::evaluate`: Bond specific energy `E = 10 Wi (1/√P80 − 1/√F80)` and power-limited
//!   throughput over a hardness distribution, with moments taken after the model, never at averaged hardness;
//! - `fmine-numerics::voi`: EVPI and EVSI of a discrete decision;
//! - `fmine-numerics::risk::compute_cvar`: empirical VaR and CVaR.

#![forbid(unsafe_code)]

use crate::Output;
use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::anchor::SourceAnchor;
use fmine_core::det;
use fmine_core::hash::{blake3_hash, sha256};
use fmine_core::rand::{PhiloxStream, RngKey, philox4x32_10, sobol_owen_2d};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState};
use fmine_numerics::risk::compute_cvar;
use fmine_numerics::voi::VoiProblem;
use fmine_plant::grinding::{
    BondModel, Fraction, GrindingReceipt, GrindingScenario, GrindingScope, INPUT_METRIC, Kilowatts,
    KwhPerDryTonne, MODEL_METRIC, Micrometres, evaluate,
};
use fmine_time::ValidTime;
use fmine_units::ExactQty;

/// Scenario probabilities are exact fractions over this denominator unless all are equal (then exactly `1/n`).
const WEIGHT_DEN: i128 = 1_000_000_000;

fn scope() -> GrindingScope {
    GrindingScope {
        boundary: "frankenmining.com illustrative circuit".into(),
        circuit: "ball mill".into(),
        blend: "page-supplied hardness distribution".into(),
        interval: ValidTime {
            start_ns: 0,
            end_ns: 3_600_000_000_000,
        },
    }
}

/// The page's inputs as a source claim: stated, not measured (`EvidenceClass::Assumed`), anchored to a digest of
/// the inputs themselves.
fn source<T>(metric: &str, value: T, tag: String, inputs: &[f64]) -> Claim<T> {
    let bytes: Vec<u8> = inputs.iter().flat_map(|v| v.to_le_bytes()).collect();
    Claim::new(
        metric,
        value,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        EpistemicStatus::KnownKnown,
        KnowledgeState::Known,
        Confidentiality::public(),
        vec![],
        vec![],
        vec![SourceAnchor::new(
            "frankenmining.com/figure-inputs",
            sha256(&bytes).0,
            "illustrative inputs supplied by the page",
        )],
    )
}

fn model(inputs: &[f64]) -> Claim<BondModel> {
    let m = BondModel {
        scope: scope(),
        id: "frankenmining-com-bond".into(),
        version: "1".into(),
        work_index_test_basis:
            "illustrative metric Bond ball-mill work index; declared prepared feed".into(),
        validity_basis: "illustrative validity box for the website figure".into(),
        complete_joint_population: true,
        work_index_domain: [KwhPerDryTonne::new(1.0), KwhPerDryTonne::new(60.0)],
        feed_size_domain: [Micrometres::new(50.0), Micrometres::new(50_000.0)],
        product_size_domain: [Micrometres::new(5.0), Micrometres::new(5_000.0)],
        power_domain: [Kilowatts::new(0.0), Kilowatts::new(100_000.0)],
        utilization_domain: [Fraction::new(0.0), Fraction::new(1.0)],
    };
    let tag = m.canonical_tag();
    source(MODEL_METRIC, m, tag, inputs)
}

fn scenario(
    id: String,
    wi: f64,
    weight: ExactQty,
    sizes: [f64; 4],
    inputs: &[f64],
) -> Claim<GrindingScenario> {
    let [f80, p80, power, utilization] = sizes;
    let s = GrindingScenario {
        id,
        scope: scope(),
        weight,
        work_index: KwhPerDryTonne::new(wi),
        feed_size: Micrometres::new(f80),
        product_size: Micrometres::new(p80),
        installed_power: Kilowatts::new(power),
        utilization: Fraction::new(utilization),
    };
    let tag = s.canonical_tag();
    source(INPUT_METRIC, s, tag, inputs)
}

/// Exact probabilities summing to exactly one: `1/n` each when the weights are all equal (or all zero), otherwise
/// each rounded to `1/10⁹` (at least one unit), the remainder going to the heaviest.
fn exact_weights(weights: &[f64]) -> Result<Vec<ExactQty>, String> {
    let n = weights.len();
    let units = |e: fmine_units::UnitsError| e.to_string();
    if weights.iter().any(|w| !(w.is_finite() && *w >= 0.0)) {
        return Err("weights must be finite and non-negative".to_string());
    }
    let first = weights.first().copied().unwrap_or(0.0);
    if weights.iter().all(|&w| w == first) {
        let one = ExactQty::new(1, i128::try_from(n).map_err(|e| e.to_string())?).map_err(units)?;
        return Ok(vec![one; n]);
    }
    let total: f64 = weights.iter().sum();
    let mut nums: Vec<i128> = weights
        .iter()
        .map(|w| ((w / total * WEIGHT_DEN as f64).round() as i128).max(1))
        .collect();
    let heaviest = (0..n)
        .max_by(|&a, &b| weights[a].total_cmp(&weights[b]))
        .ok_or("no weights")?;
    let sum: i128 = nums.iter().sum();
    nums[heaviest] += WEIGHT_DEN - sum;
    if nums[heaviest] < 1 {
        return Err("too many scenarios for the exact weights".to_string());
    }
    nums.into_iter()
        .map(|k| ExactQty::new(k, WEIGHT_DEN).map_err(units))
        .collect()
}

fn summary_numbers(r: &GrindingReceipt) -> [f64; 13] {
    let s = r.summary();
    let (t, e) = (&s.throughput, &s.specific_energy);
    [
        t.mean.value(),
        t.minimum.value(),
        t.p10.value(),
        t.p50.value(),
        t.p90.value(),
        t.maximum.value(),
        e.mean.value(),
        e.minimum.value(),
        e.p10.value(),
        e.p50.value(),
        e.p90.value(),
        e.maximum.value(),
        s.shutdown_probability.to_f64(),
    ]
}

/// Bond throughput over a hardness distribution. Input: `n` work indices (kWh/t), then `n` weights (or none).
///
/// Output `f64s` = `[t mean, t min, t p10, t p50, t p90, t max, E mean, E min, E p10, E p50, E p90, E max,
/// shutdown probability, t at the mean Wi, E at the mean Wi, mean Wi]`, then each scenario's throughput (t/h)
/// and specific energy (kWh/t) in input order. "At the mean Wi" is the same `evaluate` on one scenario at the
/// weighted-mean hardness: the averaging the crate refuses to do for you.
pub fn grind(
    input: &[f64],
    n: usize,
    f80_um: f64,
    p80_um: f64,
    power_kw: f64,
    utilization: f64,
) -> Result<Output, String> {
    if n == 0 || (input.len() != n && input.len() != 2 * n) {
        return Err(format!(
            "{} numbers for {n} work indices and weights",
            input.len()
        ));
    }
    let wi = &input[..n];
    let weights = if input.len() == 2 * n {
        &input[n..]
    } else {
        &input[n..n]
    };
    let exact = if weights.is_empty() {
        exact_weights(&vec![1.0; n])?
    } else {
        exact_weights(weights)?
    };
    let sizes = [f80_um, p80_um, power_kw, utilization];
    let mut digest_inputs = input.to_vec();
    digest_inputs.extend(sizes);
    let model = model(&digest_inputs);
    let scenarios: Vec<_> = wi
        .iter()
        .zip(&exact)
        .enumerate()
        .map(|(i, (&w, &p))| scenario(format!("wi-{i:06}"), w, p, sizes, &digest_inputs))
        .collect();
    let receipt = evaluate(&model, &scenarios).map_err(|r| r.to_string())?;
    let mean_wi: f64 = wi.iter().zip(&exact).map(|(w, p)| w * p.to_f64()).sum();
    let at_mean = evaluate(
        &model,
        &[scenario(
            "mean-wi".into(),
            mean_wi,
            ExactQty::from_integer(1),
            sizes,
            &digest_inputs,
        )],
    )
    .map_err(|r| r.to_string())?;
    let mut f64s = summary_numbers(&receipt).to_vec();
    let point = at_mean.points().first().ok_or("no point at the mean")?;
    f64s.extend([
        point.throughput.value(),
        point.specific_energy.value(),
        mean_wi,
    ]);
    // Points come back sorted by id, which the zero-padded ids make input order.
    f64s.extend(receipt.points().iter().map(|p| p.throughput.value()));
    f64s.extend(receipt.points().iter().map(|p| p.specific_energy.value()));
    Ok(Output {
        f64s,
        i32s: Vec::new(),
        u8s: Vec::new(),
    })
}

/// EVPI, and EVSI when there are signals. Input: `states` priors, `states × actions` payoffs, `states × signals`
/// likelihoods `P(signal | state)`.
///
/// Output `f64s` = `[prior best action, prior expected value, perfect-information expected value, EVPI, EVSI,
/// net VOI]`; EVSI and net VOI are NaN with no signals.
pub fn voi(
    input: &[f64],
    states: usize,
    actions: usize,
    signals: usize,
    cost: f64,
) -> Result<Output, String> {
    if input.len() != states * (1 + actions + signals) {
        return Err(format!(
            "{} numbers for {states} states × (1 prior + {actions} payoffs + {signals} likelihoods)",
            input.len()
        ));
    }
    let (probs, rest) = input.split_at(states);
    let (pay, like) = rest.split_at(states * actions);
    let rows = |flat: &[f64], width: usize| -> Vec<Vec<f64>> {
        if width == 0 {
            vec![Vec::new(); states]
        } else {
            flat.chunks_exact(width).map(<[f64]>::to_vec).collect()
        }
    };
    let problem = VoiProblem {
        state_probs: probs.to_vec(),
        payoffs: rows(pay, actions),
    };
    let f64s = if signals == 0 {
        let (action, value, evpi) = problem.compute_evpi().map_err(|e| e.to_string())?;
        let perfect = value + evpi;
        vec![action as f64, value, perfect, evpi, f64::NAN, f64::NAN]
    } else {
        let s = problem
            .compute_evsi(&rows(like, signals), cost)
            .map_err(|e| e.to_string())?;
        vec![
            s.prior_best_action as f64,
            s.prior_expected_value,
            s.perfect_info_expected_value,
            s.evpi,
            s.evsi,
            s.net_voi,
        ]
    };
    Ok(Output {
        f64s,
        i32s: Vec::new(),
        u8s: Vec::new(),
    })
}

/// Empirical tail risk of `losses` (larger is worse). Output `f64s` = `[alpha, mean loss, VaR, CVaR]`.
pub fn cvar(losses: &[f64], alpha: f64) -> Result<Output, String> {
    let s = compute_cvar(losses, alpha).map_err(|e| e.to_string())?;
    Ok(Output {
        f64s: vec![s.alpha, s.mean_loss, s.var_alpha, s.cvar_alpha],
        i32s: Vec::new(),
        u8s: Vec::new(),
    })
}

/// `PO-NUM-2` third-target witness: `fmine_core::det::golden_digest_10k()` encoded as 64 lowercase ASCII hex bytes
/// in `Output::u8s`. Must match `x86_64-unknown-linux-gnu` and `aarch64-apple-darwin` bit-for-bit.
pub fn det_golden_digest_10k() -> Result<Output, String> {
    Ok(Output {
        f64s: Vec::new(),
        i32s: Vec::new(),
        u8s: det::golden_digest_10k().into_bytes(),
    })
}

/// `PO-NUM-2` / `PO-BED-9` third-target witness over `fmine_core::rand`: hashes the three Random123
/// `Philox4x32-10` reference outputs, 1,000 `PhiloxStream::next_normal()` draws (exercising BLAKE3 key
/// derivation, Philox, `det::sqrt`, `det::ln`, and `det::cos`), and 256 Owen-scrambled Sobol 2D points, returning
/// the 64-byte lowercase BLAKE3 hex digest in `Output::u8s`.
pub fn philox_golden_digest() -> Result<Output, String> {
    let mut bytes = Vec::with_capacity(3 * 16 + 1_000 * 8 + 256 * 16);
    let vectors: [([u32; 4], [u32; 2]); 3] = [
        ([0, 0, 0, 0], [0, 0]),
        ([0xffff_ffff; 4], [0xffff_ffff; 2]),
        (
            [0x243f_6a88, 0x85a3_08d3, 0x1319_8a2e, 0x0370_7344],
            [0xa409_3822, 0x299f_31d0],
        ),
    ];
    for (ctr, key) in vectors {
        for word in philox4x32_10(ctr, key) {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    }
    let mut stream = PhiloxStream::new(RngKey {
        seed_root: 0x464d_494e_4530_3031,
        partition: 1,
        domain: 2,
        var_group: 3,
        realization: 4,
        brick: 5,
    });
    for _ in 0..1_000 {
        bytes.extend_from_slice(&stream.next_normal().to_bits().to_le_bytes());
    }
    for i in 0..256u32 {
        let (u, v) = sobol_owen_2d(i, 42);
        bytes.extend_from_slice(&u.to_bits().to_le_bytes());
        bytes.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    Ok(Output {
        f64s: Vec::new(),
        i32s: Vec::new(),
        u8s: blake3_hash(&bytes).to_hex().into_bytes(),
    })
}

/// `PO-NUM-2` third-target witness over all seven downstream 10k `BitwisePortable` digests
/// (`INT-NUM-001.md`: `fmine-numerics`, `fmine-calib`, and `fmine-metrics::lmdi`), emitted as
/// `name=hex\n` ASCII lines in `Output::u8s`.
pub fn po_num_2_downstream_digests() -> Result<Output, String> {
    let entries = [
        (
            "numerics_norm_cdf_inv_10k",
            fmine_numerics::golden_digest_norm_cdf_inv_10k(),
        ),
        (
            "numerics_cholesky_brent_10k",
            fmine_numerics::golden_digest_cholesky_brent_10k(),
        ),
        (
            "calib_gaussian_crps_10k",
            fmine_calib::golden_digest_gaussian_crps_10k(),
        ),
        (
            "calib_gaussian_log_score_10k",
            fmine_calib::golden_digest_gaussian_log_score_10k(),
        ),
        (
            "calib_rest_10k",
            fmine_calib::golden_digest_calib_rest_10k(),
        ),
        (
            "metrics_log_mean_10k",
            fmine_metrics::lmdi::golden_digest_logarithmic_mean_10k(),
        ),
        (
            "metrics_aisc_lmdi_10k",
            fmine_metrics::lmdi::golden_digest_decompose_aisc_lmdi_10k(),
        ),
    ];
    let mut text = String::with_capacity(entries.len() * 100);
    for (name, hex) in entries {
        text.push_str(name);
        text.push('=');
        text.push_str(&hex);
        text.push('\n');
    }
    Ok(Output {
        f64s: Vec::new(),
        i32s: Vec::new(),
        u8s: text.into_bytes(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The crate README's example: Wi 5 and 20 at equal weight average 200 t/h; Wi 12.5 gives 128 t/h.
    #[test]
    fn grinding_averaging_trap() {
        let out = grind(&[5.0, 20.0], 2, 400.0, 100.0, 1000.0, 0.8).unwrap();
        assert!((out.f64s[0] - 200.0).abs() < 1e-9, "{:?}", out.f64s);
        assert!((out.f64s[13] - 128.0).abs() < 1e-9, "{:?}", out.f64s);
        assert!((out.f64s[16] - 320.0).abs() < 1e-9 && (out.f64s[17] - 80.0).abs() < 1e-9);
    }

    #[test]
    fn evpi_of_a_coin() {
        // Two equally likely states; action 0 pays 1 in state 0, action 1 pays 1 in state 1.
        let out = voi(&[0.5, 0.5, 1.0, 0.0, 0.0, 1.0], 2, 2, 0, 0.0).unwrap();
        assert!((out.f64s[3] - 0.5).abs() < 1e-12, "{:?}", out.f64s);
    }

    #[test]
    fn po_num_2_golden_digests_are_stable() {
        let det_out = det_golden_digest_10k().unwrap();
        assert_eq!(
            std::str::from_utf8(&det_out.u8s).unwrap(),
            "927a71067fdd069d69fbd77ae7d0de54f0fb1ddf10bde992638ffdf86faa1684"
        );
        let rng_out = philox_golden_digest().unwrap();
        assert_eq!(
            std::str::from_utf8(&rng_out.u8s).unwrap(),
            "817bcc16278b93bfd12b6a6bfd372570359834ab0b65bf00034553f12c244342"
        );
        let downstream = po_num_2_downstream_digests().unwrap();
        let body = std::str::from_utf8(&downstream.u8s).unwrap();
        assert_eq!(
            body,
            concat!(
                "numerics_norm_cdf_inv_10k=c597baa370caa8d34160bf165d9dc13aa6c6fee3c50d44541d6a01c2ab6a993a\n",
                "numerics_cholesky_brent_10k=b7e9a3f30c520bfcb6cf55e7c8306348252ee2753ac53a5440cddf34c96c63f0\n",
                "calib_gaussian_crps_10k=d3a20c177f23259db387f4451373c8662dbd4d3178ec2b24e6b0e05d05b75f65\n",
                "calib_gaussian_log_score_10k=b59d447a25e88d6a669ac00492a8bb883be9a28ac4db057865be3cf659a8b1a8\n",
                "calib_rest_10k=9b06b492532266132b0df763ea0937e90f56bde07ef230789678c7a36134aedd\n",
                "metrics_log_mean_10k=bf89571e2deb3f4510a7d1184f812376fa81e899443f9b25e9aab6d183f3e490\n",
                "metrics_aisc_lmdi_10k=ae31929c9609d83a39953010f652a8dbb4a64bbb905f01c3552be834f92d8656\n",
            )
        );
    }
}
