//! Determinism: BitwisePortable
//! B6 Brenner pass discriminating experiments (`T6-1` AHS token DES vs smooth staffed haulage;
//! `T6-2` 8-tank CSTR RTD deconvolution vs shift-paired regression), guards (`G-CRUC-6`,
//! `G-FREE-11`, `G-MUST-6`), and Galaxy-Brain reference cards (`GB-40`..`GB-43`)
//! (`BD-246`, plan §16.11, §17.5, §17.10, §18.3, §18.6, §18.8, §19.5, §19.9, §36.4).
//!
//! Hard boundaries:
//! - Synthetic & discriminating-harness outputs carry explicit synthetic/illustrative framing and
//!   never claim operational calibration or regulatory sign-off (`INV-002`, `INV-006`).
//! - `GB-42` never emits `"safe"` or `geotechnical_signoff = true` (`G-FREE-1`, `INV-002`) and
//!   refuses stale/missing piezometer telemetry with `FMINE-REF-404` (`G-FREE-2`).
//! - `G-CRUC-6` refuses tautological shared-flowmeter tonnage-bias claims with `FMINE-REF-104`.
//! - `G-FREE-11` refuses closure-completeness pass with `FMINE-REF-201` when any registered
//!   `HazardousByproduct` inventory or engineered structure lacks a mapped ARO activity line.
//! - `G-MUST-6` flags tick-and-flick CCV suppression as `Conflicted(TickAndFlickSuppressionAlarm)`
//!   with an open `InvestigationCase` and never renders conflicted streams as `VerifiedCurrent`.

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::anchor::SourceAnchor;
use fmine_core::codec::Encoder;
use fmine_core::det::{exp, ln, sin_cos};
use fmine_core::hash::{blake3_hash, sha256};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, Refusal, RefusalCode};
use fmine_plant::flowsheet::{ElementKey, FlowsheetScope, MaterialAmounts};
use fmine_plant::measurements::sampler::{
    McfCheckInOutInput, McfCheckInOutReport, evaluate_mcf_check_in_out,
};
use fmine_plant::reconciliation::Kilograms;
use fmine_plant::rtd::{
    self, CubicMetres, CubicMetresPerSecond, MaterialChannel, RtdFeed, RtdModel, RtdOpening,
    recovery::{RecoveryDeclaration, TailObservation, compare_recovery},
};
use fmine_time::ValidTime;
use fmine_units::ExactQty;

use crate::sbc::{reg_incomplete_beta, sample_gamma};

const SECOND_NS: i64 = 1_000_000_000;
const HOUR_NS: i64 = 3_600 * SECOND_NS;
const G_WATER_KPA_PER_M: f64 = 9.81;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos_finite(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "b6_brenner: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

fn check_nonneg_finite(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "b6_brenner: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

fn check_prob(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
        return Err(domain_err(format!(
            "b6_brenner: {field} ({v}) must lie in [0, 1]"
        )));
    }
    Ok(())
}

fn beta_quantile(p: f64, a: f64, b: f64) -> f64 {
    if p <= 0.0 {
        return 0.0;
    }
    if p >= 1.0 {
        return 1.0;
    }
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if reg_incomplete_beta(mid, a, b) < p {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

fn percentile_sorted(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let pos = (q.clamp(0.0, 1.0)) * ((sorted.len() - 1) as f64);
    let lo = (pos.floor() as usize).min(sorted.len() - 1);
    let hi = (lo + 1).min(sorted.len() - 1);
    let frac = pos - (lo as f64);
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

// ---------------------------------------------------------------------------
// 1. T6-1 & GB-40: AHS intersection tokens & geo-fence DES vs staffed haulage
// ---------------------------------------------------------------------------

/// Configuration for `T6-1` and `GB-40` (plan §16.11): Carlin-scale autonomous haulage
/// intersection-token queues and manned light-vehicle geo-fence stops vs smooth staffed haulage.
#[derive(Debug, Clone, PartialEq)]
pub struct AhsTokenHaulConfig {
    /// Fleet size `N` (e.g. `40` autonomous 930E-5 trucks).
    pub fleet_trucks: usize,
    /// Baseline free-flow cycle time `T` in minutes (e.g. `24.0`).
    pub base_cycle_min: f64,
    /// Number of token-locked points per cycle `m` (e.g. `2` single-lane switchback/dump points).
    pub token_points_per_cycle: usize,
    /// Parallel server lanes/tokens per intersection `c` (`1` single-lane, `2` widened flip).
    pub lanes_per_point: usize,
    /// Mean intersection token service time `s = tau_clear + v0/(2*a_brake) + tau_comms` (minutes).
    pub token_service_min: f64,
    /// Squared coefficient of variation `C_s^2` of token service time (e.g. `0.25`).
    pub service_cv2: f64,
    /// Manned light-vehicle / grader zone intrusion rate `nu_LV` (intrusions per minute).
    pub lv_rate_per_min: f64,
    /// Probability `p_overlap` that a given LV intrusion overlaps a truck's safety bubble.
    pub lv_overlap_prob: f64,
    /// Geo-fence stop duration `tau_stop` per overlapping intrusion (minutes).
    pub lv_stop_min: f64,
    /// Baseline annual pit haulage capacity in Mt/yr (e.g. `55.0`).
    pub baseline_annual_mt: f64,
    /// Nominal truck payload in dry tonnes per cycle (used for shift-tonnage DES reporting).
    pub payload_tonnes: f64,
    /// Leg transit-time coefficient of variation in closed-loop DES (e.g. `0.15`).
    pub leg_transit_cv: f64,
    /// Shift duration in minutes for DES comparison (e.g. `720.0` for 12-hour shifts).
    pub shift_duration_min: f64,
    /// Warmup duration in minutes discarded before shift scoring.
    pub warmup_min: f64,
    /// Number of shifts simulated in `T6-1` DES.
    pub num_shifts: usize,
    /// Deterministic Philox root seed (`ADR-RNG-01`).
    pub seed_root: u64,
}

impl AhsTokenHaulConfig {
    /// Compute exact token service time `s = tau_clear + v0/(2*a_brake) + tau_comms` in minutes.
    pub fn token_service_from_kinematics(
        tau_clear_min: f64,
        v0_m_per_s: f64,
        a_brake_m_per_s2: f64,
        tau_comms_min: f64,
    ) -> Result<f64, Refusal> {
        check_nonneg_finite(tau_clear_min, "tau_clear_min")?;
        check_nonneg_finite(v0_m_per_s, "v0_m_per_s")?;
        check_pos_finite(a_brake_m_per_s2, "a_brake_m_per_s2")?;
        check_nonneg_finite(tau_comms_min, "tau_comms_min")?;
        let brake_min = (v0_m_per_s / (2.0 * a_brake_m_per_s2)) / 60.0;
        let s = tau_clear_min + brake_min + tau_comms_min;
        check_pos_finite(s, "token_service_min")?;
        Ok(s)
    }

    /// Canonical `GB-40` Carlin 40-truck single-lane AHS fixture (plan §16.11).
    /// Uses `s = 11/30 min` (`22 s ≈ 0.367 min`, e.g. `15 s` clear + `5 s` brake + `2 s` comms).
    #[must_use]
    pub fn gb40_carlin_single_lane(seed_root: u64) -> Self {
        Self {
            fleet_trucks: 40,
            base_cycle_min: 24.0,
            token_points_per_cycle: 2,
            lanes_per_point: 1,
            token_service_min: 11.0 / 30.0,
            service_cv2: 0.25,
            lv_rate_per_min: 0.05,
            lv_overlap_prob: 0.25,
            lv_stop_min: 3.5,
            baseline_annual_mt: 55.0,
            payload_tonnes: 290.0,
            leg_transit_cv: 0.15,
            shift_duration_min: 720.0,
            warmup_min: 120.0,
            num_shifts: 100,
            seed_root,
        }
    }

    /// Canonical `GB-40` flip: second lane (`c = 2` tokens) plus scheduled grader/LV windows
    /// cutting unscheduled LV intrusion rate by 80% (`0.05 -> 0.01 / min`).
    #[must_use]
    pub fn gb40_carlin_widened_flip(seed_root: u64) -> Self {
        let mut cfg = Self::gb40_carlin_single_lane(seed_root);
        cfg.lanes_per_point = 2;
        cfg.lv_rate_per_min = 0.01;
        cfg
    }
}

/// Analytic Pollaczek–Khinchine (`c = 1`) / Lee–Longton M/G/c (`c >= 2`) bound for `GB-40`.
#[derive(Debug, Clone, PartialEq)]
pub struct AhsAnalyticBound {
    pub arrival_rate_per_min: f64,
    pub per_lane_utilization: f64,
    pub wait_per_pass_min: f64,
    pub wait_per_cycle_min: f64,
    pub lv_delay_per_cycle_min: f64,
    pub effective_cycle_min: f64,
    pub capacity_change_fraction: f64,
    pub annual_loss_mt: f64,
    pub smooth_staffed_cycle_min: f64,
    pub smooth_staffed_delay_min: f64,
}

/// Summary of the `T6-1` discrete-event simulation vs smooth staffed haulage baseline.
#[derive(Debug, Clone, PartialEq)]
pub struct AhsDesComparison {
    pub analytic: AhsAnalyticBound,
    pub num_shifts: usize,
    pub smooth_shift_tonnes: f64,
    pub ahs_shift_tonnes_p10: f64,
    pub ahs_shift_tonnes_p50: f64,
    pub ahs_shift_tonnes_p90: f64,
    pub ahs_mean_shift_tonnes: f64,
    pub ahs_mean_cycle_min: f64,
    pub ahs_mean_token_wait_per_cycle_min: f64,
    pub ahs_mean_lv_delay_per_cycle_min: f64,
    pub des_capacity_change_fraction: f64,
    pub smooth_overprediction_fraction: f64,
    pub digest_hex: String,
}

fn validate_ahs_config(cfg: &AhsTokenHaulConfig) -> Result<(), Refusal> {
    if cfg.fleet_trucks == 0 || cfg.fleet_trucks > 500 {
        return Err(domain_err("b6_brenner: fleet_trucks must lie in 1..=500"));
    }
    if cfg.token_points_per_cycle == 0 || cfg.token_points_per_cycle > 16 {
        return Err(domain_err(
            "b6_brenner: token_points_per_cycle must lie in 1..=16",
        ));
    }
    if cfg.lanes_per_point == 0 || cfg.lanes_per_point > 8 {
        return Err(domain_err("b6_brenner: lanes_per_point must lie in 1..=8"));
    }
    if cfg.num_shifts == 0 || cfg.num_shifts > 2_000 {
        return Err(domain_err("b6_brenner: num_shifts must lie in 1..=2000"));
    }
    check_pos_finite(cfg.base_cycle_min, "base_cycle_min")?;
    check_pos_finite(cfg.token_service_min, "token_service_min")?;
    check_nonneg_finite(cfg.service_cv2, "service_cv2")?;
    check_nonneg_finite(cfg.lv_rate_per_min, "lv_rate_per_min")?;
    check_prob(cfg.lv_overlap_prob, "lv_overlap_prob")?;
    check_nonneg_finite(cfg.lv_stop_min, "lv_stop_min")?;
    check_pos_finite(cfg.baseline_annual_mt, "baseline_annual_mt")?;
    check_pos_finite(cfg.payload_tonnes, "payload_tonnes")?;
    check_nonneg_finite(cfg.leg_transit_cv, "leg_transit_cv")?;
    check_pos_finite(cfg.shift_duration_min, "shift_duration_min")?;
    check_nonneg_finite(cfg.warmup_min, "warmup_min")?;
    let total_token_service = (cfg.token_points_per_cycle as f64) * cfg.token_service_min;
    if total_token_service >= cfg.base_cycle_min {
        return Err(domain_err(
            "b6_brenner: m * token_service_min must be strictly less than base_cycle_min",
        ));
    }
    Ok(())
}

/// Evaluate exact `GB-40` Pollaczek–Khinchine (`c = 1`) or Lee–Longton M/G/c (`c >= 2`) bound.
pub fn evaluate_ahs_analytic(cfg: &AhsTokenHaulConfig) -> Result<AhsAnalyticBound, Refusal> {
    validate_ahs_config(cfg)?;
    let lambda = (cfg.fleet_trucks as f64) / cfg.base_cycle_min;
    let c = cfg.lanes_per_point;
    let offered = lambda * cfg.token_service_min;
    let rho = offered / (c as f64);
    if rho >= 1.0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("AHS intersection is unstable: utilization rho = {rho:.4} >= 1.0"),
        ));
    }
    let wait_per_pass_min = if c == 1 {
        rho * cfg.token_service_min * (1.0 + cfg.service_cv2) / (2.0 * (1.0 - rho))
    } else {
        // Exact Erlang-C probability of waiting for M/M/c scaled by Lee–Longton (1 + C_s^2)/2.
        let mut sum = 0.0_f64;
        let mut term = 1.0_f64;
        for k in 0..c {
            if k > 0 {
                term *= offered / (k as f64);
            }
            sum += term;
        }
        let tail = (term * offered / (c as f64)) / (1.0 - rho);
        let p_wait = tail / (sum + tail);
        let w_mmc = p_wait * cfg.token_service_min / ((c as f64) * (1.0 - rho));
        0.5 * (1.0 + cfg.service_cv2) * w_mmc
    };
    let wait_per_cycle_min = (cfg.token_points_per_cycle as f64) * wait_per_pass_min;
    let lv_delay_per_cycle_min =
        cfg.lv_rate_per_min * cfg.lv_overlap_prob * cfg.lv_stop_min * cfg.base_cycle_min;
    let effective_cycle_min = cfg.base_cycle_min + wait_per_cycle_min + lv_delay_per_cycle_min;
    let capacity_change_fraction = cfg.base_cycle_min / effective_cycle_min - 1.0;
    let annual_loss_mt = cfg.baseline_annual_mt * (-capacity_change_fraction);
    Ok(AhsAnalyticBound {
        arrival_rate_per_min: lambda,
        per_lane_utilization: rho,
        wait_per_pass_min,
        wait_per_cycle_min,
        lv_delay_per_cycle_min,
        effective_cycle_min,
        capacity_change_fraction,
        annual_loss_mt,
        smooth_staffed_cycle_min: cfg.base_cycle_min,
        smooth_staffed_delay_min: 0.0,
    })
}

fn draw_positive_gamma(rng: &mut PhiloxStream, mean: f64, cv2: f64) -> Result<f64, Refusal> {
    if cv2 <= 0.0 {
        return Ok(mean);
    }
    let shape = 1.0 / cv2;
    let rate = shape / mean;
    sample_gamma(rng, shape, rate).map_err(|e| domain_err(e.to_string()))
}

/// Run `T6-1` closed-loop discrete-event simulation of AHS intersection token locks and
/// Poisson manned light-vehicle geo-fence intrusions against the smooth staffed-haulage model.
pub fn run_t6_1_ahs_des(cfg: &AhsTokenHaulConfig) -> Result<AhsDesComparison, Refusal> {
    let analytic = evaluate_ahs_analytic(cfg)?;
    let n = cfg.fleet_trucks;
    let m = cfg.token_points_per_cycle;
    let c = cfg.lanes_per_point;
    let total_horizon = cfg.warmup_min + (cfg.num_shifts as f64) * cfg.shift_duration_min;
    let leg_free_mean = cfg.base_cycle_min / (m as f64) - cfg.token_service_min;
    let leg_cv2 = cfg.leg_transit_cv * cfg.leg_transit_cv;

    let mut rng_lv = PhiloxStream::new(RngKey {
        seed_root: cfg.seed_root,
        partition: 0x4236_0001,
        domain: 1,
        var_group: 1,
        realization: 0,
        brick: 0,
    });
    let mut rng_ops = PhiloxStream::new(RngKey {
        seed_root: cfg.seed_root,
        partition: 0x4236_0001,
        domain: 1,
        var_group: 2,
        realization: 0,
        brick: 0,
    });

    // Generate Poisson light-vehicle zone intrusion times across the full horizon.
    let mut lv_times: Vec<f64> = Vec::new();
    if cfg.lv_rate_per_min > 0.0 && cfg.lv_overlap_prob > 0.0 && cfg.lv_stop_min > 0.0 {
        let mut t = 0.0_f64;
        while t < total_horizon {
            let u = rng_lv.next_f64_open01();
            let dt = -ln(u) / cfg.lv_rate_per_min;
            t += dt;
            if t < total_horizon {
                lv_times.push(t);
            }
        }
    }

    // Per-truck event state: staggered uniformly around [0, base_cycle_min) at t = 0.
    #[derive(Clone, Copy)]
    struct TruckState {
        next_arrival: f64,
        next_point: usize,
        cycle_start: f64,
        cycle_wait: f64,
        cycle_lv: f64,
        lv_cursor: usize,
    }

    let mut trucks: Vec<TruckState> = (0..n)
        .map(|i| {
            let t0 = ((i as f64) / (n as f64)) * cfg.base_cycle_min;
            let lv_cursor = lv_times.partition_point(|&lt| lt < t0);
            TruckState {
                next_arrival: t0,
                next_point: 0,
                cycle_start: t0,
                cycle_wait: 0.0,
                cycle_lv: 0.0,
                lv_cursor,
            }
        })
        .collect();

    // Token server lanes: `server_free[point][lane]`.
    let mut server_free = vec![vec![0.0_f64; c]; m];

    let mut shift_cycles = vec![0u64; cfg.num_shifts];
    let mut scored_cycles = 0u64;
    let mut sum_cycle_min = 0.0_f64;
    let mut sum_wait_min = 0.0_f64;
    let mut sum_lv_min = 0.0_f64;

    // Event loop: deterministic earliest-arrival tie-breaking by lowest truck index.
    loop {
        let mut best_idx: Option<usize> = None;
        let mut best_t = total_horizon;
        for (idx, tr) in trucks.iter().enumerate() {
            if tr.next_arrival < best_t {
                best_t = tr.next_arrival;
                best_idx = Some(idx);
            }
        }
        let Some(idx) = best_idx else {
            break;
        };

        let tr = &mut trucks[idx];
        let arr_t = tr.next_arrival;
        let pt = tr.next_point;

        // Acquire earliest-free reservation token at intersection `pt`.
        let mut lane_idx = 0usize;
        let mut lane_free = server_free[pt][0];
        for (l, &ft) in server_free[pt].iter().enumerate().skip(1) {
            if ft < lane_free {
                lane_free = ft;
                lane_idx = l;
            }
        }
        let start = if arr_t > lane_free { arr_t } else { lane_free };
        let wait = start - arr_t;
        let service = draw_positive_gamma(&mut rng_ops, cfg.token_service_min, cfg.service_cv2)?;
        let depart = start + service;
        server_free[pt][lane_idx] = depart;

        // Free-flow leg transit to the next token point, plus any overlapping LV geo-fence stops.
        let leg_drive = draw_positive_gamma(&mut rng_ops, leg_free_mean, leg_cv2)?;
        let nominal_end = depart + leg_drive;
        let mut lv_added = 0.0_f64;
        while tr.lv_cursor < lv_times.len() && lv_times[tr.lv_cursor] < nominal_end {
            tr.lv_cursor += 1;
            if rng_ops.next_f64_open01() < cfg.lv_overlap_prob {
                lv_added += cfg.lv_stop_min;
            }
        }
        let next_t = nominal_end + lv_added;
        tr.cycle_wait += wait;
        tr.cycle_lv += lv_added;

        if pt + 1 == m {
            if next_t >= cfg.warmup_min && next_t < total_horizon {
                let shift_idx = ((next_t - cfg.warmup_min) / cfg.shift_duration_min) as usize;
                if shift_idx < cfg.num_shifts {
                    shift_cycles[shift_idx] += 1;
                }
                if tr.cycle_start >= cfg.warmup_min {
                    scored_cycles += 1;
                    sum_cycle_min += next_t - tr.cycle_start;
                    sum_wait_min += tr.cycle_wait;
                    sum_lv_min += tr.cycle_lv;
                }
            }
            tr.next_point = 0;
            tr.cycle_start = next_t;
            tr.cycle_wait = 0.0;
            tr.cycle_lv = 0.0;
        } else {
            tr.next_point = pt + 1;
        }
        tr.next_arrival = next_t;
    }

    if scored_cycles == 0 {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "T6-1 AHS DES produced zero completed cycles within the scoring horizon",
        ));
    }

    let mut shift_tonnes: Vec<f64> = shift_cycles
        .iter()
        .map(|&cyc| (cyc as f64) * cfg.payload_tonnes)
        .collect();
    let ahs_mean_shift_tonnes = shift_tonnes.iter().sum::<f64>() / (shift_tonnes.len() as f64);
    shift_tonnes.sort_by(f64::total_cmp);
    let ahs_shift_tonnes_p10 = percentile_sorted(&shift_tonnes, 0.10);
    let ahs_shift_tonnes_p50 = percentile_sorted(&shift_tonnes, 0.50);
    let ahs_shift_tonnes_p90 = percentile_sorted(&shift_tonnes, 0.90);

    let smooth_shift_tonnes = (cfg.fleet_trucks as f64)
        * (cfg.shift_duration_min / cfg.base_cycle_min)
        * cfg.payload_tonnes;
    let ahs_mean_cycle_min = sum_cycle_min / (scored_cycles as f64);
    let ahs_mean_token_wait_per_cycle_min = sum_wait_min / (scored_cycles as f64);
    let ahs_mean_lv_delay_per_cycle_min = sum_lv_min / (scored_cycles as f64);
    let des_capacity_change_fraction = ahs_mean_shift_tonnes / smooth_shift_tonnes - 1.0;
    let smooth_overprediction_fraction = smooth_shift_tonnes / ahs_mean_shift_tonnes - 1.0;

    let mut enc = Encoder::new_frame(*b"B6T1", 1);
    enc.put_u64(cfg.seed_root);
    enc.put_u64(cfg.fleet_trucks as u64);
    enc.put_u64(cfg.lanes_per_point as u64);
    enc.put_u64(scored_cycles);
    enc.put_u64(ahs_mean_shift_tonnes.to_bits());
    enc.put_u64(ahs_mean_cycle_min.to_bits());
    enc.put_u64(ahs_mean_token_wait_per_cycle_min.to_bits());
    enc.put_u64(ahs_mean_lv_delay_per_cycle_min.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(AhsDesComparison {
        analytic,
        num_shifts: cfg.num_shifts,
        smooth_shift_tonnes,
        ahs_shift_tonnes_p10,
        ahs_shift_tonnes_p50,
        ahs_shift_tonnes_p90,
        ahs_mean_shift_tonnes,
        ahs_mean_cycle_min,
        ahs_mean_token_wait_per_cycle_min,
        ahs_mean_lv_delay_per_cycle_min,
        des_capacity_change_fraction,
        smooth_overprediction_fraction,
        digest_hex,
    })
}

// ---------------------------------------------------------------------------
// 2. T6-2, GB-41 & G-CRUC-6: Live 8-tank CSTR RTD deconvolution & MCF guard
// ---------------------------------------------------------------------------

/// Summary of `T6-2` / `GB-41`: live `fmine-plant::rtd` 8-tank CSTR deconvolution vs naive
/// shift-paired recovery and spurious OLS grade-recovery slope.
#[derive(Debug, Clone, PartialEq)]
pub struct RtdPulseComparisonReport {
    /// Exact Erlang-8 impulse exit probability within the first 12 h (`1 - sum_{j=0..7} 4^j e^-4/j!`).
    pub impulse_exit_12h_prob: f64,
    /// Exact Erlang-8 impulse exit probability between 12 h and 36 h (`F(12) - F(4)`).
    pub impulse_exit_12h_to_36h_prob: f64,
    /// Mean tail grades (g/t) in each shift produced by the 8-tank CSTR cascade.
    pub shift_tail_grades_gpt: Vec<f64>,
    /// Naive same-shift recovery `1 - g_tail,k / g_feed,k` computed by live `fmine_plant::rtd`.
    pub shift_paired_recoveries: Vec<f64>,
    /// Lag-aligned RTD-deconvolved recovery computed by live `fmine_plant::rtd::recovery`.
    pub rtd_deconvolved_recoveries: Vec<f64>,
    /// Spurious OLS slope of naive shift-paired recovery against shift feed grade (per g/t).
    pub shift_paired_ols_slope: f64,
    /// OLS slope of RTD-deconvolved recovery against shift feed grade (near zero for flat truth).
    pub rtd_deconvolved_ols_slope: f64,
    /// Root-mean-square recovery error of naive shift pairing vs true flat recovery.
    pub shift_paired_rmse: f64,
    /// Root-mean-square recovery error of RTD deconvolution vs true flat recovery.
    pub rtd_deconvolved_rmse: f64,
    /// Monthly-aggregation (`30 d >> 24 h`) boundary recovery error demonstrating the `GB-41` flip.
    pub monthly_aggregate_recovery_error: f64,
    pub digest_hex: String,
}

fn erlang_cdf(n: usize, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    let mut term = 1.0_f64;
    for j in 0..n {
        if j > 0 {
            term *= x / (j as f64);
        }
        sum += term;
    }
    (1.0 - exp(-x) * sum).clamp(0.0, 1.0)
}

fn ols_slope(xs: &[f64], ys: &[f64]) -> f64 {
    if xs.len() != ys.len() || xs.len() < 2 {
        return 0.0;
    }
    let n = xs.len() as f64;
    let mx = xs.iter().sum::<f64>() / n;
    let my = ys.iter().sum::<f64>() / n;
    let mut num = 0.0_f64;
    let mut den = 0.0_f64;
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        let dx = x - mx;
        num += dx * (y - my);
        den += dx * dx;
    }
    if den == 0.0 { 0.0 } else { num / den }
}

fn qty_from_str(s: &str) -> Result<ExactQty, Refusal> {
    ExactQty::from_decimal_str(s).map_err(|e| domain_err(format!("ExactQty parse '{s}': {e}")))
}

fn mk_b6_claim<T>(metric: &str, value: T, tag: &str, additivity: AdditivityClass) -> Claim<T> {
    Claim::new(
        metric,
        value,
        tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        additivity,
        EvidenceClass::Assumed,
        EpistemicStatus::KnownKnown,
        KnowledgeState::Known,
        Confidentiality::public(),
        Vec::new(),
        Vec::new(),
        vec![SourceAnchor::new(
            "crates/fmine-gen/src/b6_brenner.rs",
            sha256(b"b6-brenner-t6-2-gb41-synthetic-fixture").0,
            format!("B6 T6-2/GB-41 synthetic fixture {tag}"),
        )],
    )
}

/// Execute `T6-2` / `GB-41` through live `fmine_plant::rtd::propagate` and
/// `fmine_plant::rtd::recovery::compare_recovery` (8-tank CSTR, `tau_bar = 24 h`, true flat 88%
/// recovery, 3.0 g/t base feed + 12 h 9.0 g/t pulse, plus 30-day monthly-aggregation flip).
pub fn run_t6_2_rtd_vs_shift_pairing() -> Result<RtdPulseComparisonReport, Refusal> {
    const BOUNDARY: &str = "b6-t6-2-gb41-8tank-cstr/v1";
    const TRUE_RECOVERY: f64 = 0.88;
    // Independent 21-digit Erlang-8 integrated tail metal (kg Au per 1,000 kg dry-solids shift)
    // for 88% flat recovery on the GB-41 12 h rectangular pulse (3 -> 9 -> 3 g/t).
    const GB41_INDEPENDENT_TAIL_KG: [&str; 4] = [
        "0.000366052857708152889",
        "0.000548898890592553796",
        "0.000713953938260800525",
        "0.000504046296833828816",
    ];

    let au = ElementKey {
        element: "Au".to_string(),
        measurand: "total-Au/all-phases".to_string(),
    };
    let gold = MaterialChannel::Element(au.clone());
    let mk_amounts = |dry: &str, water: &str, metal: &str| -> Result<MaterialAmounts, Refusal> {
        Ok(MaterialAmounts {
            dry_solids_kg: qty_from_str(dry)?,
            water_kg: qty_from_str(water)?,
            elements_kg: BTreeMap::from([(au.clone(), qty_from_str(metal)?)]),
        })
    };
    let mk_scope = |start_ns: i64, end_ns: i64| FlowsheetScope {
        boundary: BOUNDARY.to_string(),
        interval: ValidTime { start_ns, end_ns },
    };

    let model_val = RtdModel {
        scope: mk_scope(0, 48 * HOUR_NS),
        elements: BTreeSet::from([au.clone()]),
        tanks: 8,
        volume_m3: CubicMetres::new(24.0),
        bypass_fraction: 0.0,
        dead_fraction: 0.0,
        total_flow_domain_m3_per_s: [
            CubicMetresPerSecond::new(0.0),
            CubicMetresPerSecond::new(1000.0),
        ],
        common_conservative_transport: true,
        piecewise_constant_feed_per_volume: true,
        closure_tolerances_kg: BTreeMap::from([
            (MaterialChannel::DrySolids, Kilograms::new(1e-8)),
            (MaterialChannel::Water, Kilograms::new(1e-8)),
            (gold, Kilograms::new(1e-12)),
        ]),
        max_kernel_steps: 1024,
    };
    let model_tag = model_val.canonical_tag();
    let model_claim = mk_b6_claim(
        rtd::MODEL_METRIC,
        model_val,
        &model_tag,
        AdditivityClass::NonAdditive,
    );

    let opening_val = RtdOpening {
        boundary: BOUNDARY.to_string(),
        at_ns: 0,
        tanks: vec![mk_amounts("250", "500", "0.00075")?; 8],
        dead: mk_amounts("0", "0", "0")?,
    };
    let opening_tag = opening_val.canonical_tag();
    let opening_claim = mk_b6_claim(
        rtd::OPENING_METRIC,
        opening_val,
        &opening_tag,
        AdditivityClass::ExtensiveAdditive,
    );

    let feed_grades_gpt = [9.0_f64, 3.0, 3.0, 3.0];
    let mut feed_claims = Vec::with_capacity(4);
    for (k, &grade) in feed_grades_gpt.iter().enumerate() {
        let metal_str = if k == 0 { "0.009" } else { "0.003" };
        let val = RtdFeed {
            scope: mk_scope((k as i64) * 12 * HOUR_NS, ((k + 1) as i64) * 12 * HOUR_NS),
            slurry_volume_m3: CubicMetres::new(12.0),
            amounts: mk_amounts("1000", "2000", metal_str)?,
        };
        let tag = format!("{}-g{grade:.1}", val.canonical_tag());
        feed_claims.push(mk_b6_claim(
            rtd::FEED_METRIC,
            val,
            &tag,
            AdditivityClass::ExtensiveAdditive,
        ));
    }

    let transport = rtd::propagate(&model_claim, &opening_claim, &feed_claims, || false)?;

    let decl_val = RecoveryDeclaration {
        transport_claim: transport.claim().claim_id,
        element: au.clone(),
        delay_then_separation: true,
        complete_tail_population: true,
        all_non_tail_element_is_recovered: true,
    };
    let decl_tag = decl_val.canonical_tag();
    let decl_claim = mk_b6_claim(
        rtd::recovery::DECLARATION_METRIC,
        decl_val,
        &decl_tag,
        AdditivityClass::NonAdditive,
    );

    let mut tail_claims = Vec::with_capacity(4);
    for (f, tail_str) in feed_claims.iter().zip(GB41_INDEPENDENT_TAIL_KG) {
        let val = TailObservation {
            scope: f.value.scope.clone(),
            element: au.clone(),
            tail_element_kg: qty_from_str(tail_str)?,
        };
        let tag = val.canonical_tag();
        tail_claims.push(mk_b6_claim(
            rtd::recovery::TAIL_METRIC,
            val,
            &tag,
            AdditivityClass::ExtensiveAdditive,
        ));
    }

    let compared = compare_recovery(&transport, &decl_claim, &tail_claims)?;

    let mut shift_tail_grades_gpt = Vec::with_capacity(4);
    let mut shift_paired_recoveries = Vec::with_capacity(4);
    let mut rtd_deconvolved_recoveries = Vec::with_capacity(4);
    for row in &compared.claim().value.intervals {
        // 1,000 kg dry solids = 1.0 tonne -> kg Au * 1,000 = g/t.
        shift_tail_grades_gpt.push(row.tail_element_kg.value() * 1_000.0);
        let naive = row.same_interval_recovery.ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "missing same-interval recovery in GB-41 pulse",
            )
        })?;
        let decon = row.lag_aligned_recovery.ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "missing lag-aligned recovery in GB-41 pulse",
            )
        })?;
        shift_paired_recoveries.push(naive);
        rtd_deconvolved_recoveries.push(decon);
    }

    let rmse = |vals: &[f64]| -> f64 {
        let mse = vals
            .iter()
            .map(|&v| {
                let d = v - TRUE_RECOVERY;
                d * d
            })
            .sum::<f64>()
            / (vals.len() as f64);
        fmine_core::det::sqrt(mse)
    };
    let shift_paired_rmse = rmse(&shift_paired_recoveries);
    let rtd_deconvolved_rmse = rmse(&rtd_deconvolved_recoveries);
    let shift_paired_ols_slope = ols_slope(&feed_grades_gpt, &shift_paired_recoveries);
    let rtd_deconvolved_ols_slope = ols_slope(&feed_grades_gpt, &rtd_deconvolved_recoveries);

    // Exact Erlang-8 impulse exit fractions: x = N * t / tau_bar -> 12h: x=4, 36h: x=12.
    let impulse_exit_12h_prob = erlang_cdf(8, 4.0);
    let impulse_exit_12h_to_36h_prob = erlang_cdf(8, 12.0) - impulse_exit_12h_prob;

    // GB-41 flip: 30-day monthly aggregation (60 shifts of 12h, one 9 g/t pulse + 59 baseline
    // 3 g/t shifts) where boundary inventory smearing is small compared to monthly throughput.
    let mut month_feeds = Vec::with_capacity(60);
    for k in 0..60usize {
        let metal_str = if k == 0 { "0.009" } else { "0.003" };
        let val = RtdFeed {
            scope: mk_scope((k as i64) * 12 * HOUR_NS, ((k + 1) as i64) * 12 * HOUR_NS),
            slurry_volume_m3: CubicMetres::new(12.0),
            amounts: mk_amounts("1000", "2000", metal_str)?,
        };
        let tag = format!("m{k}-{}", val.canonical_tag());
        month_feeds.push(mk_b6_claim(
            rtd::FEED_METRIC,
            val,
            &tag,
            AdditivityClass::ExtensiveAdditive,
        ));
    }
    let mut month_model = model_claim.value.clone();
    month_model.scope = mk_scope(0, 60 * 12 * HOUR_NS);
    let m_tag = format!("month-{}", month_model.canonical_tag());
    let month_model_claim = mk_b6_claim(
        rtd::MODEL_METRIC,
        month_model,
        &m_tag,
        AdditivityClass::NonAdditive,
    );
    let month_transport =
        rtd::propagate(&month_model_claim, &opening_claim, &month_feeds, || false)?;
    let month_feed_kg = 0.009 + 59.0 * 0.003;
    let month_outflow_kg: f64 = month_transport
        .summary()
        .intervals
        .iter()
        .map(|row| row.total_outflow_kg[&MaterialChannel::Element(au.clone())].value())
        .sum();
    let month_tail_kg = (1.0 - TRUE_RECOVERY) * month_outflow_kg;
    let month_naive_recovery = 1.0 - month_tail_kg / month_feed_kg;
    let monthly_aggregate_recovery_error = (month_naive_recovery - TRUE_RECOVERY).abs();

    let mut enc = Encoder::new_frame(*b"B6T2", 1);
    enc.put_u64(impulse_exit_12h_prob.to_bits());
    enc.put_u64(impulse_exit_12h_to_36h_prob.to_bits());
    for &v in &shift_paired_recoveries {
        enc.put_u64(v.to_bits());
    }
    for &v in &rtd_deconvolved_recoveries {
        enc.put_u64(v.to_bits());
    }
    enc.put_u64(monthly_aggregate_recovery_error.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(RtdPulseComparisonReport {
        impulse_exit_12h_prob,
        impulse_exit_12h_to_36h_prob,
        shift_tail_grades_gpt,
        shift_paired_recoveries,
        rtd_deconvolved_recoveries,
        shift_paired_ols_slope,
        rtd_deconvolved_ols_slope,
        shift_paired_rmse,
        rtd_deconvolved_rmse,
        monthly_aggregate_recovery_error,
        digest_hex,
    })
}

/// Guard `G-CRUC-6` (`TautologicalTonnageMcf`, plan §17.5): delegates to live
/// `fmine_plant::measurements::sampler::evaluate_mcf_check_in_out`, and REFUSES with
/// `FMINE-REF-104` when a caller requests an identified tonnage-bias claim from a shared
/// flowmeter/weightometer stream (Loulo `C3 §3.12`).
pub fn enforce_g_cruc_6_tonnage_mcf(
    input: &McfCheckInOutInput,
    claim_tonnage_bias_identified: bool,
) -> Result<McfCheckInOutReport, Refusal> {
    let report = evaluate_mcf_check_in_out(input)?;
    if claim_tonnage_bias_identified && report.shared_flowmeter_bias_blind {
        return Err(Refusal::new(
            RefusalCode::NonIdentifiableAttribution104,
            format!(
                "G-CRUC-6 TautologicalTonnageMcf: site '{}' uses shared flowmeter '{}' for both \
                 plant feed and tonnage MCF denominator; cannot detect flowmeter bias (C3 §3.12)",
                report.site_id, input.plant_feed_flowmeter_id
            ),
        ));
    }
    Ok(report)
}

// ---------------------------------------------------------------------------
// 3. GB-42 & G-FREE-11: Contractive TSF B-bar raise & closure inventory guard
// ---------------------------------------------------------------------------

/// Input for `GB-42` (plan §18.8): pore-pressure ratio `B_bar = Δu / Δσ_v` on a TSF raise over
/// contractive slimes (`ψ > -0.05` from CPTu).
#[derive(Debug, Clone, PartialEq)]
pub struct TsfBbarRaiseInput {
    pub facility_id: String,
    /// Initial vertical effective stress `σ'_v0` (kPa, > 0).
    pub sigma_v0_eff_kpa: f64,
    /// Effective friction angle `φ'` in degrees (`0 < φ' < 60`).
    pub phi_prime_deg: f64,
    /// Mobilized driving shear stress `τ` after raise (kPa, > 0).
    pub driving_shear_kpa: f64,
    /// Raise lift height `ΔH` (m, > 0).
    pub raise_height_m: f64,
    /// Unit weight of raise fill `γ` (kN/m³, > 0).
    pub fill_unit_weight_kn_m3: f64,
    /// Measured excess pore-pressure ratio `B_bar = Δu / Δσ_v` (`None` refuses with `FMINE-REF-404`).
    pub measured_b_bar: Option<f64>,
    /// Age of the vibrating-wire piezometer reading in hours (stale refuses with `FMINE-REF-404`).
    pub piezometer_age_hours: f64,
    /// Maximum allowed piezometer freshness window in hours.
    pub max_piezometer_age_hours: f64,
    /// Illustrative scenario fraction of the slip surface liquefied (`0..=1`; scenario, not prediction).
    pub scenario_liquefied_fraction: f64,
    /// Post-trigger liquefied strength ratio `s_u(liq) / σ'_v0` (Olson & Stark 2002: `0.05..=0.12`).
    pub liquefied_su_ratio: f64,
    /// Reference stability criterion (e.g. `1.50`), used for diagnostic comparison only (`INV-002`).
    pub reference_fos_criterion: f64,
}

impl TsfBbarRaiseInput {
    /// Canonical `GB-42` contractive slimes raise fixture (plan §18.8).
    #[must_use]
    pub fn gb42_measured_raise() -> Self {
        Self {
            facility_id: "SYNTH-TSF-GB42".to_string(),
            sigma_v0_eff_kpa: 275.0,
            phi_prime_deg: 28.0,
            driving_shear_kpa: 112.0,
            raise_height_m: 5.0,
            fill_unit_weight_kn_m3: 18.0,
            measured_b_bar: Some(0.72),
            piezometer_age_hours: 1.0,
            max_piezometer_age_hours: 24.0,
            scenario_liquefied_fraction: 0.40,
            liquefied_su_ratio: 0.08,
            reference_fos_criterion: 1.50,
        }
    }

    /// Canonical `GB-42` flip: slowed rate of rise maintaining `B_bar = 0.25`.
    #[must_use]
    pub fn gb42_slowed_raise_flip() -> Self {
        let mut s = Self::gb42_measured_raise();
        s.measured_b_bar = Some(0.25);
        s
    }
}

/// Three-valued TARP state for rate-of-rise `B_bar` evaluation (`PO-FREE-1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TsfBbarTarpState {
    NotTriggered,
    Triggered,
    Indeterminate,
}

/// Output of `GB-42` effective-stress raise evaluation (`INV-002` & `G-FREE-1` compliant).
#[derive(Debug, Clone, PartialEq)]
pub struct TsfBbarRaiseReport {
    pub facility_id: String,
    pub delta_sigma_v_kpa: f64,
    pub drained_sigma_v_eff_kpa: f64,
    pub drained_tau_f_kpa: f64,
    pub drained_fos: f64,
    pub measured_b_bar: f64,
    pub delta_u_kpa: f64,
    pub excess_head_m: f64,
    pub undrained_sigma_v_eff_kpa: f64,
    pub undrained_tau_f_kpa: f64,
    pub undrained_fos: f64,
    pub liquefied_su_kpa: f64,
    pub scenario_liquefied_fos: f64,
    /// Permanently `false`: scenario fraction is illustrative, never a liquefaction triggering prediction.
    pub is_liquefaction_prediction: bool,
    pub tarp_state: TsfBbarTarpState,
    /// Permanently `false` (`INV-002`, `NONGOAL-007`).
    pub geotechnical_signoff: bool,
    /// Permanently `false` (`INV-002`).
    pub regulatory_compliance_claim: bool,
    pub digest_hex: String,
}

/// Evaluate `GB-42` pore-pressure ratio `B_bar` vs drained assumption on a contractive TSF raise.
/// Refuses missing or stale piezometer telemetry with `FMINE-REF-404` (`G-FREE-2`).
pub fn evaluate_gb42_tsf_bbar_raise(
    input: &TsfBbarRaiseInput,
) -> Result<TsfBbarRaiseReport, Refusal> {
    if input.facility_id.trim().is_empty() {
        return Err(domain_err("b6_brenner: facility_id must be non-empty"));
    }
    check_pos_finite(input.sigma_v0_eff_kpa, "sigma_v0_eff_kpa")?;
    if !input.phi_prime_deg.is_finite() || input.phi_prime_deg <= 0.0 || input.phi_prime_deg >= 60.0
    {
        return Err(domain_err("b6_brenner: phi_prime_deg must lie in (0, 60)"));
    }
    check_pos_finite(input.driving_shear_kpa, "driving_shear_kpa")?;
    check_pos_finite(input.raise_height_m, "raise_height_m")?;
    check_pos_finite(input.fill_unit_weight_kn_m3, "fill_unit_weight_kn_m3")?;
    check_nonneg_finite(input.piezometer_age_hours, "piezometer_age_hours")?;
    check_pos_finite(input.max_piezometer_age_hours, "max_piezometer_age_hours")?;
    check_prob(
        input.scenario_liquefied_fraction,
        "scenario_liquefied_fraction",
    )?;
    check_pos_finite(input.liquefied_su_ratio, "liquefied_su_ratio")?;
    check_pos_finite(input.reference_fos_criterion, "reference_fos_criterion")?;

    if input.piezometer_age_hours > input.max_piezometer_age_hours {
        return Err(Refusal::new(
            RefusalCode::StaleTsfInstrumentation404,
            format!(
                "G-FREE-2: facility '{}' piezometer age {:.2} h exceeds staleness limit {:.2} h; \
                 no stability or within-TARP statement emitted",
                input.facility_id, input.piezometer_age_hours, input.max_piezometer_age_hours
            ),
        ));
    }
    let Some(b_bar) = input.measured_b_bar else {
        return Err(Refusal::new(
            RefusalCode::StaleTsfInstrumentation404,
            format!(
                "G-FREE-2: facility '{}' missing measured B_bar piezometer telemetry; \
                 refusing drained fallback",
                input.facility_id
            ),
        ));
    };
    if !b_bar.is_finite() || !(0.0..=1.5).contains(&b_bar) {
        return Err(domain_err(format!(
            "b6_brenner: measured_b_bar ({b_bar}) must lie in [0, 1.5]"
        )));
    }

    let phi_rad = input.phi_prime_deg * (core::f64::consts::PI / 180.0);
    let (sin_p, cos_p) = sin_cos(phi_rad);
    let tan_phi = sin_p / cos_p;

    let delta_sigma_v_kpa = input.fill_unit_weight_kn_m3 * input.raise_height_m;
    let drained_sigma_v_eff_kpa = input.sigma_v0_eff_kpa + delta_sigma_v_kpa;
    let drained_tau_f_kpa = drained_sigma_v_eff_kpa * tan_phi;
    let drained_fos = drained_tau_f_kpa / input.driving_shear_kpa;

    let delta_u_kpa = b_bar * delta_sigma_v_kpa;
    let excess_head_m = delta_u_kpa / G_WATER_KPA_PER_M;
    let undrained_sigma_v_eff_kpa =
        (input.sigma_v0_eff_kpa + (1.0 - b_bar) * delta_sigma_v_kpa).max(0.0);
    let undrained_tau_f_kpa = undrained_sigma_v_eff_kpa * tan_phi;
    let undrained_fos = undrained_tau_f_kpa / input.driving_shear_kpa;

    let liquefied_su_kpa = input.liquefied_su_ratio * input.sigma_v0_eff_kpa;
    let f = input.scenario_liquefied_fraction;
    let scenario_liquefied_fos =
        (f * liquefied_su_kpa + (1.0 - f) * undrained_tau_f_kpa) / input.driving_shear_kpa;

    let tarp_state = if undrained_fos < input.reference_fos_criterion {
        TsfBbarTarpState::Triggered
    } else {
        TsfBbarTarpState::NotTriggered
    };

    let mut enc = Encoder::new_frame(*b"GB42", 1);
    enc.put_str(&input.facility_id);
    enc.put_u64(drained_fos.to_bits());
    enc.put_u64(b_bar.to_bits());
    enc.put_u64(undrained_fos.to_bits());
    enc.put_u64(scenario_liquefied_fos.to_bits());
    enc.put_u8(match tarp_state {
        TsfBbarTarpState::NotTriggered => 0,
        TsfBbarTarpState::Triggered => 1,
        TsfBbarTarpState::Indeterminate => 2,
    });
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(TsfBbarRaiseReport {
        facility_id: input.facility_id.clone(),
        delta_sigma_v_kpa,
        drained_sigma_v_eff_kpa,
        drained_tau_f_kpa,
        drained_fos,
        measured_b_bar: b_bar,
        delta_u_kpa,
        excess_head_m,
        undrained_sigma_v_eff_kpa,
        undrained_tau_f_kpa,
        undrained_fos,
        liquefied_su_kpa,
        scenario_liquefied_fos,
        is_liquefaction_prediction: false,
        tarp_state,
        geotechnical_signoff: false,
        regulatory_compliance_claim: false,
        digest_hex,
    })
}

/// Kind of physical inventory node or engineered structure requiring an ARO/closure line (`G-FREE-11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ClosureInventoryKind {
    HazardousByproduct,
    EngineeredStructure,
}

/// Registered physical inventory node or structure on site (e.g. Veladero flasked Hg, `E285`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosureInventoryNode {
    pub node_id: String,
    pub kind: ClosureInventoryKind,
    pub substance_or_structure: String,
    pub source_citation: String,
}

/// Mapped ARO / closure activity line covering one registered physical inventory node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosureActivityLine {
    pub line_id: String,
    pub covered_node_id: String,
    pub activity_description: String,
}

/// Completeness receipt returned only when every registered inventory node has a mapped ARO line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosureCompletenessReceipt {
    pub site_id: String,
    pub mapped_node_count: usize,
    pub regulatory_compliance_claim: bool,
    pub geotechnical_signoff: bool,
    pub digest_hex: String,
}

/// Guard `G-FREE-11` (`UnmappedClosureInventory`, plan §18.6): refuses closure-completeness pass
/// with `FMINE-REF-201` if any registered `HazardousByproduct` inventory (e.g. Veladero flasked
/// mercury `E285`) or `EngineeredStructure` has no mapped ARO/closure activity line.
pub fn enforce_g_free_11_closure_completeness(
    site_id: &str,
    inventory: &[ClosureInventoryNode],
    aro_lines: &[ClosureActivityLine],
) -> Result<ClosureCompletenessReceipt, Refusal> {
    if site_id.trim().is_empty() {
        return Err(domain_err("b6_brenner: site_id must be non-empty"));
    }
    let covered: BTreeSet<&str> = aro_lines
        .iter()
        .map(|line| line.covered_node_id.as_str())
        .collect();
    let mut unmapped: Vec<&ClosureInventoryNode> = inventory
        .iter()
        .filter(|node| !covered.contains(node.node_id.as_str()))
        .collect();
    unmapped.sort_by(|a, b| a.node_id.cmp(&b.node_id));
    if !unmapped.is_empty() {
        let summary: Vec<String> = unmapped
            .iter()
            .map(|n| {
                format!(
                    "{} ({}, {})",
                    n.node_id, n.substance_or_structure, n.source_citation
                )
            })
            .collect();
        return Err(Refusal::new(
            RefusalCode::NoClaimInDomain201,
            format!(
                "G-FREE-11 UnmappedClosureInventory: site '{site_id}' has {} unmapped closure \
                 inventory node(s) missing ARO activity lines: [{}]; surface unmapped liability \
                 on the Closure DecisionCard",
                unmapped.len(),
                summary.join("; ")
            ),
        ));
    }

    let mut ids: Vec<&str> = inventory.iter().map(|n| n.node_id.as_str()).collect();
    ids.sort_unstable();
    let mut enc = Encoder::new_frame(*b"GF11", 1);
    enc.put_str(site_id);
    enc.put_u64(ids.len() as u64);
    for id in ids {
        enc.put_str(id);
    }
    Ok(ClosureCompletenessReceipt {
        site_id: site_id.to_string(),
        mapped_node_count: inventory.len(),
        regulatory_compliance_claim: false,
        geotechnical_signoff: false,
        digest_hex: blake3_hash(&enc.finish()).to_hex(),
    })
}

// ---------------------------------------------------------------------------
// 4. GB-43 & G-MUST-6: Anti-Goodhart CCV Beta-binomial / e-process audit
// ---------------------------------------------------------------------------

/// Input for `GB-43` and `G-MUST-6` (plan §19.5, §19.9): routine CCV campaign audited against an
/// independent random verification sample plus checklist answer-entropy and timestamp checks.
#[derive(Debug, Clone, PartialEq)]
pub struct CcvAuditInput {
    pub site_id: String,
    pub mue_id: String,
    /// Number of routine CCV checks `n` (e.g. `300`).
    pub routine_checks_n: u64,
    /// Non-conformances reported in the routine CCV campaign `X` (e.g. `0`).
    pub routine_defects_x: u64,
    /// Independent random audit sample size `m` (e.g. `30`, flip `50`).
    pub audit_checks_m: u64,
    /// Defects observed in the independent random audit `k` (e.g. `3`, flip `0`).
    pub audit_defects_k: u64,
    /// Significance threshold `alpha` (e.g. `0.05` -> Ville threshold `1/alpha = 20.0`).
    pub alpha: f64,
    /// Credible interval significance for Jeffreys Beta posterior (e.g. `0.10` for 90% CI).
    pub jeffreys_ci_alpha: f64,
    /// Alternative detection fraction `q_1` tested in e-process likelihood ratio (e.g. `0.10`).
    pub suppression_alt_q1: f64,
    /// Observed checklist answer-pattern counts across distinct response signatures.
    pub answer_signature_counts: Vec<u64>,
    /// Minimum Shannon answer entropy in bits below which answer-entropy collapse fires.
    pub min_entropy_bits: f64,
    /// Whether checklist photo/geolocation timestamp checks passed.
    pub photo_timestamps_valid: bool,
}

impl CcvAuditInput {
    /// Canonical `GB-43` suppression fixture: `n = 300, X = 0` vs audit `m = 30, k = 3`.
    #[must_use]
    pub fn gb43_suppressed_campaign() -> Self {
        Self {
            site_id: "SYNTH-SITE-GB43".to_string(),
            mue_id: "MUE-FALL-OF-GROUND".to_string(),
            routine_checks_n: 300,
            routine_defects_x: 0,
            audit_checks_m: 30,
            audit_defects_k: 3,
            alpha: 0.05,
            jeffreys_ci_alpha: 0.10,
            suppression_alt_q1: 0.10,
            answer_signature_counts: vec![120, 80, 60, 40],
            min_entropy_bits: 0.5,
            photo_timestamps_valid: true,
        }
    }

    /// Canonical `GB-43` flip: independent audit `m = 50, k = 0` plus healthy entropy & timestamps.
    #[must_use]
    pub fn gb43_corroborated_flip() -> Self {
        Self {
            audit_checks_m: 50,
            audit_defects_k: 0,
            ..Self::gb43_suppressed_campaign()
        }
    }
}

/// Specific reason `G-MUST-6` flagged a CCV stream as conflicted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuppressionAlarm {
    TickAndFlickSuppressionAlarm,
}

/// Evidence state of a CCV verification campaign (`G-MUST-6` never renders conflicted as `VerifiedCurrent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CcvEvidenceState {
    Corroborated,
    Conflicted(SuppressionAlarm),
}

/// Opened investigation case when `G-MUST-6` detects CCV suppression or entropy collapse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CcvInvestigationCase {
    pub case_id: String,
    pub site_id: String,
    pub mue_id: String,
    pub reasons: Vec<String>,
}

/// Output of `GB-43` / `G-MUST-6` anti-Goodhart CCV audit.
#[derive(Debug, Clone, PartialEq)]
pub struct CcvAuditReport {
    pub site_id: String,
    pub mue_id: String,
    pub audit_mle_p: f64,
    pub jeffreys_ci_lo: f64,
    pub jeffreys_ci_hi: f64,
    /// `P(X = 0 | p = jeffreys_ci_lo) = (1 - p_lo)^n`.
    pub p_zero_at_lower_bound: f64,
    /// `P(X = 0 | p = audit_mle_p) = (1 - p_hat)^n`.
    pub p_zero_at_mle: f64,
    /// Conservative e-value `E = ((1 - q_1 p_lo)/(1 - p_lo))^n` (or general binomial LR for `X > 0`).
    pub e_value_conservative: f64,
    pub ville_threshold: f64,
    /// Exact 95% upper bound on effective detection rate `qp` (`1 - 0.05^(1/n)` when `X = 0`).
    pub qp_upper_95: f64,
    /// Upper bound on detection fraction `q` at the audit MLE (`None` if `audit_defects_k == 0`).
    pub q_upper_at_mle: Option<f64>,
    /// Upper bound on detection fraction `q` at the Jeffreys lower bound.
    pub q_upper_at_lower_bound: Option<f64>,
    pub answer_entropy_bits: f64,
    pub evidence_state: CcvEvidenceState,
    /// Explicitly `false` whenever conflicted (`G-MUST-6` forbids `verified-current`).
    pub verified_current: bool,
    pub investigation_case: Option<CcvInvestigationCase>,
    pub regulatory_compliance_claim: bool,
    pub digest_hex: String,
}

fn shannon_entropy_bits(counts: &[u64]) -> f64 {
    let total: u64 = counts.iter().sum();
    if total == 0 {
        return 0.0;
    }
    let inv_ln2 = 1.0 / core::f64::consts::LN_2;
    let total_f = total as f64;
    let mut h = 0.0_f64;
    for &c in counts {
        if c > 0 {
            let p = (c as f64) / total_f;
            h -= p * ln(p) * inv_ln2;
        }
    }
    h.max(0.0)
}

/// Evaluate `GB-43` and enforce `G-MUST-6` (`TickAndFlickSuppressionAlarm`).
pub fn evaluate_gb43_g_must_6_ccv_audit(input: &CcvAuditInput) -> Result<CcvAuditReport, Refusal> {
    if input.site_id.trim().is_empty() || input.mue_id.trim().is_empty() {
        return Err(domain_err(
            "b6_brenner: site_id and mue_id must be non-empty",
        ));
    }
    if input.routine_checks_n == 0 || input.routine_defects_x > input.routine_checks_n {
        return Err(domain_err(
            "b6_brenner: routine_checks_n must be > 0 and routine_defects_x <= routine_checks_n",
        ));
    }
    if input.audit_checks_m == 0 || input.audit_defects_k > input.audit_checks_m {
        return Err(domain_err(
            "b6_brenner: audit_checks_m must be > 0 and audit_defects_k <= audit_checks_m",
        ));
    }
    if !(input.alpha.is_finite() && input.alpha > 0.0 && input.alpha < 1.0) {
        return Err(domain_err("b6_brenner: alpha must lie in (0, 1)"));
    }
    if !(input.jeffreys_ci_alpha.is_finite()
        && input.jeffreys_ci_alpha > 0.0
        && input.jeffreys_ci_alpha < 1.0)
    {
        return Err(domain_err(
            "b6_brenner: jeffreys_ci_alpha must lie in (0, 1)",
        ));
    }
    if !(input.suppression_alt_q1.is_finite()
        && input.suppression_alt_q1 > 0.0
        && input.suppression_alt_q1 < 1.0)
    {
        return Err(domain_err(
            "b6_brenner: suppression_alt_q1 must lie in (0, 1)",
        ));
    }
    check_nonneg_finite(input.min_entropy_bits, "min_entropy_bits")?;

    let n = input.routine_checks_n as f64;
    let x = input.routine_defects_x as f64;
    let m = input.audit_checks_m as f64;
    let k = input.audit_defects_k as f64;
    let audit_mle_p = k / m;

    // Jeffreys Beta(k + 0.5, m - k + 0.5) equal-tailed credible interval.
    let a = k + 0.5;
    let b = (m - k) + 0.5;
    let half = 0.5 * input.jeffreys_ci_alpha;
    let jeffreys_ci_lo = beta_quantile(half, a, b);
    let jeffreys_ci_hi = beta_quantile(1.0 - half, a, b);

    let p_zero_at_lower_bound = exp(n * ln(1.0 - jeffreys_ci_lo));
    let p_zero_at_mle = if input.audit_defects_k == input.audit_checks_m {
        0.0
    } else {
        exp(n * ln(1.0 - audit_mle_p))
    };

    // Exact binomial likelihood ratio E = P(X | q_1 p_lo) / P(X | p_lo) evaluated at p_lo.
    let q1 = input.suppression_alt_q1;
    let log_e = if input.routine_defects_x == 0 {
        n * (ln(1.0 - q1 * jeffreys_ci_lo) - ln(1.0 - jeffreys_ci_lo))
    } else {
        x * ln(q1) + (n - x) * (ln(1.0 - q1 * jeffreys_ci_lo) - ln(1.0 - jeffreys_ci_lo))
    };
    let e_value_conservative = exp(log_e);
    let ville_threshold = 1.0 / input.alpha;

    // One-sided 95% Clopper–Pearson upper bound on effective reported defect rate `qp`:
    // P(Bin(n, u) <= x) = 0.05 -> 1 - I_u(x + 1, n - x) = 0.05 -> I_u(x + 1, n - x) = 0.95.
    let qp_upper_95 = if input.routine_defects_x == 0 {
        1.0 - exp(ln(0.05) / n)
    } else if input.routine_defects_x == input.routine_checks_n {
        1.0
    } else {
        beta_quantile(0.95, x + 1.0, n - x)
    };
    let q_upper_at_mle = (audit_mle_p > 0.0).then_some(qp_upper_95 / audit_mle_p);
    let q_upper_at_lower_bound = (jeffreys_ci_lo > 0.0).then_some(qp_upper_95 / jeffreys_ci_lo);

    let answer_entropy_bits = shannon_entropy_bits(&input.answer_signature_counts);

    let mut reasons = Vec::new();
    if input.routine_defects_x == 0 && p_zero_at_lower_bound < input.alpha {
        reasons.push(format!(
            "zero-defect streak improbable at audit lower bound p_lo={jeffreys_ci_lo:.4}: \
             P(X=0)={p_zero_at_lower_bound:.3e} < alpha={:.3}",
            input.alpha
        ));
    }
    if e_value_conservative >= ville_threshold {
        reasons.push(format!(
            "anti-Goodhart e-process crossed Ville threshold: E={e_value_conservative:.2e} >= {ville_threshold:.1}"
        ));
    }
    if answer_entropy_bits < input.min_entropy_bits {
        reasons.push(format!(
            "checklist answer entropy collapsed: H={answer_entropy_bits:.3} bits < {:.3} bits",
            input.min_entropy_bits
        ));
    }
    if !input.photo_timestamps_valid {
        reasons.push("checklist photo/geolocation timestamp verification failed".to_string());
    }

    let conflicted = !reasons.is_empty();
    let evidence_state = if conflicted {
        CcvEvidenceState::Conflicted(SuppressionAlarm::TickAndFlickSuppressionAlarm)
    } else {
        CcvEvidenceState::Corroborated
    };

    let mut enc = Encoder::new_frame(*b"GB43", 1);
    enc.put_str(&input.site_id);
    enc.put_str(&input.mue_id);
    enc.put_u64(input.routine_checks_n);
    enc.put_u64(input.routine_defects_x);
    enc.put_u64(input.audit_checks_m);
    enc.put_u64(input.audit_defects_k);
    enc.put_u64(jeffreys_ci_lo.to_bits());
    enc.put_u64(jeffreys_ci_hi.to_bits());
    enc.put_u64(e_value_conservative.to_bits());
    enc.put_u8(u8::from(conflicted));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    let investigation_case = if conflicted {
        Some(CcvInvestigationCase {
            case_id: format!("INV-CCV-{}", &digest_hex[..12]),
            site_id: input.site_id.clone(),
            mue_id: input.mue_id.clone(),
            reasons,
        })
    } else {
        None
    };

    Ok(CcvAuditReport {
        site_id: input.site_id.clone(),
        mue_id: input.mue_id.clone(),
        audit_mle_p,
        jeffreys_ci_lo,
        jeffreys_ci_hi,
        p_zero_at_lower_bound,
        p_zero_at_mle,
        e_value_conservative,
        ville_threshold,
        qp_upper_95,
        q_upper_at_mle,
        q_upper_at_lower_bound,
        answer_entropy_bits,
        evidence_state,
        verified_current: false,
        investigation_case,
        regulatory_compliance_claim: false,
        digest_hex,
    })
}

// ---------------------------------------------------------------------------
// 5. B6 Brenner Verdict Register (17 hypotheses across B6-SQ1..B6-SQ4)
// ---------------------------------------------------------------------------

/// Adopted/killed verdict recorded for each B6 hypothesis (`planning/brenner/B6_*.md`, plan App. B).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrennerVerdict {
    Kill,
    DowngradeToParity,
    SurviveAdopted,
    SurviveMerged,
}

/// One row of the B6 Brenner Verdict Register (`17` hypotheses across 4 sub-questions).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct B6VerdictRow {
    pub sub_question: &'static str,
    pub hypothesis_id: &'static str,
    pub verdict: BrennerVerdict,
    pub anchor: &'static str,
}

/// Complete 17-row B6 Brenner Verdict Register (`planning/brenner/B6_operations_plant_tailings_workforce.md`).
pub const B6_VERDICT_REGISTER: [B6VerdictRow; 17] = [
    B6VerdictRow {
        sub_question: "B6-SQ1",
        hypothesis_id: "H1-a",
        verdict: BrennerVerdict::Kill,
        anchor: "INV-011 / NONGOAL-002",
    },
    B6VerdictRow {
        sub_question: "B6-SQ1",
        hypothesis_id: "H1-b",
        verdict: BrennerVerdict::Kill,
        anchor: "E007 / E010",
    },
    B6VerdictRow {
        sub_question: "B6-SQ1",
        hypothesis_id: "H1-c",
        verdict: BrennerVerdict::DowngradeToParity,
        anchor: "G-HEAD-2 / R0",
    },
    B6VerdictRow {
        sub_question: "B6-SQ1",
        hypothesis_id: "H1-d",
        verdict: BrennerVerdict::SurviveAdopted,
        anchor: "T6-1 / GB-40",
    },
    B6VerdictRow {
        sub_question: "B6-SQ1",
        hypothesis_id: "H1-e",
        verdict: BrennerVerdict::SurviveMerged,
        anchor: "GATE-HEAD-03",
    },
    B6VerdictRow {
        sub_question: "B6-SQ2",
        hypothesis_id: "H2-a",
        verdict: BrennerVerdict::Kill,
        anchor: "E170 / E172 / E181",
    },
    B6VerdictRow {
        sub_question: "B6-SQ2",
        hypothesis_id: "H2-b",
        verdict: BrennerVerdict::Kill,
        anchor: "B5 W9",
    },
    B6VerdictRow {
        sub_question: "B6-SQ2",
        hypothesis_id: "H2-c",
        verdict: BrennerVerdict::SurviveAdopted,
        anchor: "T6-2 / GB-41",
    },
    B6VerdictRow {
        sub_question: "B6-SQ2",
        hypothesis_id: "H2-d",
        verdict: BrennerVerdict::SurviveMerged,
        anchor: "G-CRUC-6 / E210",
    },
    B6VerdictRow {
        sub_question: "B6-SQ3",
        hypothesis_id: "H3-a",
        verdict: BrennerVerdict::Kill,
        anchor: "INV-002 / G-FREE-1 / E031",
    },
    B6VerdictRow {
        sub_question: "B6-SQ3",
        hypothesis_id: "H3-b",
        verdict: BrennerVerdict::Kill,
        anchor: "E322-E337",
    },
    B6VerdictRow {
        sub_question: "B6-SQ3",
        hypothesis_id: "H3-c",
        verdict: BrennerVerdict::SurviveAdopted,
        anchor: "GB-42 / PO-FREE-1",
    },
    B6VerdictRow {
        sub_question: "B6-SQ3",
        hypothesis_id: "H3-d",
        verdict: BrennerVerdict::SurviveMerged,
        anchor: "G-FREE-11 / E188 / E285",
    },
    B6VerdictRow {
        sub_question: "B6-SQ4",
        hypothesis_id: "H4-a",
        verdict: BrennerVerdict::Kill,
        anchor: "G-MUST-1 / G-MUST-2 / G-MUST-5",
    },
    B6VerdictRow {
        sub_question: "B6-SQ4",
        hypothesis_id: "H4-b",
        verdict: BrennerVerdict::Kill,
        anchor: "G-MUST-4 / GB-23",
    },
    B6VerdictRow {
        sub_question: "B6-SQ4",
        hypothesis_id: "H4-c",
        verdict: BrennerVerdict::SurviveAdopted,
        anchor: "PO-MUST-1 / E348",
    },
    B6VerdictRow {
        sub_question: "B6-SQ4",
        hypothesis_id: "H4-d",
        verdict: BrennerVerdict::SurviveMerged,
        anchor: "G-MUST-6 / GB-43 / E601",
    },
];
