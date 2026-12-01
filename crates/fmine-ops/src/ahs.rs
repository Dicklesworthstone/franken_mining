//! Determinism: BitwisePortable
//! Komatsu FrontRunner Autonomous Haulage System (AHS) safety-bubble kinematics,
//! Pollaczek–Khinchine / Lee–Longton analytic bounds, and closed-loop intersection-token +
//! manned light-vehicle geo-fence discrete-event simulation (`BD-320`, plan §16.4, §16.11 `GB-40`).
//!
//! Hard boundaries:
//! - `execution_authorized` and `regulatory_compliance_claim` are permanently `false`
//!   (`INV-002`, `INV-011`, `G-HEAD-1`). This crate emits evidence and simulation reports; it
//!   never dispatches trucks, releases intersection tokens, or clears geo-fences.
//! - Uses exclusively `fmine_core::det::{exp, ln, sin_cos, sqrt}` and `PhiloxStream` for
//!   cross-platform `BitwisePortable` determinism (`ADR-RNG-01`).

use fmine_core::codec::Encoder;
use fmine_core::det::{exp, ln, sin_cos, sqrt};
use fmine_core::hash::blake3_hash;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::{Refusal, RefusalCode};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos_finite(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "fmine-ops::ahs: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

fn check_nonneg_finite(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "fmine-ops::ahs: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

fn check_prob(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
        return Err(domain_err(format!(
            "fmine-ops::ahs: {field} ({v}) must lie in [0, 1]"
        )));
    }
    Ok(())
}

/// Kinematic inputs for FrontRunner longitudinal safety-bubble and intersection-token service time.
#[derive(Debug, Clone, PartialEq)]
pub struct AhsSafetyBubbleInput {
    pub cruise_speed_m_per_s: f64,
    pub braking_decel_m_per_s2: f64,
    pub comms_latency_s: f64,
    pub intersection_clearance_s: f64,
    pub static_buffer_m: f64,
}

/// Computed longitudinal safety-bubble envelope and exact token service time
/// `s = tau_clear + v0 / (2 * a_brake) + tau_comms` (plan §16.11 `GB-40`).
#[derive(Debug, Clone, PartialEq)]
pub struct AhsSafetyBubbleReport {
    pub stopping_distance_m: f64,
    pub comms_travel_m: f64,
    pub min_safety_bubble_m: f64,
    pub braking_time_s: f64,
    pub token_service_min: f64,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Compute FrontRunner safety-bubble spacing and intersection-token service time.
pub fn evaluate_safety_bubble(
    input: &AhsSafetyBubbleInput,
) -> Result<AhsSafetyBubbleReport, Refusal> {
    check_nonneg_finite(input.cruise_speed_m_per_s, "cruise_speed_m_per_s")?;
    check_pos_finite(input.braking_decel_m_per_s2, "braking_decel_m_per_s2")?;
    check_nonneg_finite(input.comms_latency_s, "comms_latency_s")?;
    check_nonneg_finite(input.intersection_clearance_s, "intersection_clearance_s")?;
    check_nonneg_finite(input.static_buffer_m, "static_buffer_m")?;

    let v0 = input.cruise_speed_m_per_s;
    let a = input.braking_decel_m_per_s2;
    // DESIGN (bd-38jh): divide before multiplying to avoid squaring the speed, and
    // halve the ratio when doubling the deceleration would overflow.
    let braking_time_s = if a > f64::MAX / 2.0 {
        (v0 / a) / 2.0
    } else {
        v0 / (2.0 * a)
    };
    let stopping_distance_m = v0 * braking_time_s;
    let comms_travel_m = v0 * input.comms_latency_s;
    let min_safety_bubble_m = stopping_distance_m + comms_travel_m + input.static_buffer_m;
    if !min_safety_bubble_m.is_finite()
        || (v0 > 0.0
            && (braking_time_s == 0.0
                || stopping_distance_m == 0.0
                || (input.comms_latency_s > 0.0 && comms_travel_m == 0.0)))
    {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "fmine-ops::ahs: safety-bubble spacing is outside the representable range",
        ));
    }
    let token_service_s = input.intersection_clearance_s + braking_time_s + input.comms_latency_s;
    let token_service_min = token_service_s / 60.0;
    check_pos_finite(token_service_min, "token_service_min")?;

    Ok(AhsSafetyBubbleReport {
        stopping_distance_m,
        comms_travel_m,
        min_safety_bubble_m,
        braking_time_s,
        token_service_min,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Configuration for closed-loop AHS intersection-token and LV geo-fence simulation (`BD-320`).
#[derive(Debug, Clone, PartialEq)]
pub struct AhsTokenHaulConfig {
    pub site_id: String,
    pub fleet_trucks: usize,
    pub base_cycle_min: f64,
    pub token_points_per_cycle: usize,
    pub lanes_per_point: usize,
    pub token_service_min: f64,
    pub service_cv2: f64,
    pub lv_rate_per_min: f64,
    pub lv_overlap_prob: f64,
    pub lv_stop_min: f64,
    pub baseline_annual_mt: f64,
    pub payload_tonnes: f64,
    pub leg_transit_cv: f64,
    pub shift_duration_min: f64,
    pub warmup_min: f64,
    pub num_shifts: usize,
    pub seed_root: u64,
}

impl AhsTokenHaulConfig {
    /// Canonical Carlin 40-truck single-lane AHS fixture (plan §16.11 `GB-40`, `E619`).
    #[must_use]
    pub fn carlin_single_lane(seed_root: u64) -> Self {
        Self {
            site_id: "CARLIN-AHS-SINGLE-LANE".to_string(),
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
            num_shifts: 80,
            seed_root,
        }
    }

    /// Carlin widened flip (`c = 2` lanes + scheduled LV windows reducing intrusions by 80%).
    #[must_use]
    pub fn carlin_widened_flip(seed_root: u64) -> Self {
        let mut cfg = Self::carlin_single_lane(seed_root);
        cfg.site_id = "CARLIN-AHS-WIDENED-C2".to_string();
        cfg.lanes_per_point = 2;
        cfg.lv_rate_per_min = 0.01;
        cfg
    }

    /// Cortez steep-ramp single-lane AHS fixture (smaller fleet, longer switchback token service).
    #[must_use]
    pub fn cortez_ramp_single_lane(seed_root: u64) -> Self {
        Self {
            site_id: "CORTEZ-AHS-RAMP-SINGLE".to_string(),
            fleet_trucks: 28,
            base_cycle_min: 26.0,
            token_points_per_cycle: 3,
            lanes_per_point: 1,
            token_service_min: 0.50,
            service_cv2: 0.30,
            lv_rate_per_min: 0.04,
            lv_overlap_prob: 0.25,
            lv_stop_min: 3.0,
            baseline_annual_mt: 36.0,
            payload_tonnes: 290.0,
            leg_transit_cv: 0.15,
            shift_duration_min: 720.0,
            warmup_min: 120.0,
            num_shifts: 80,
            seed_root,
        }
    }

    /// Cortez ramp passing-bay flip (`c = 2` tokens + scheduled grader window).
    #[must_use]
    pub fn cortez_ramp_widened_flip(seed_root: u64) -> Self {
        let mut cfg = Self::cortez_ramp_single_lane(seed_root);
        cfg.site_id = "CORTEZ-AHS-RAMP-WIDENED".to_string();
        cfg.lanes_per_point = 2;
        cfg.lv_rate_per_min = 0.008;
        cfg
    }
}

/// Analytic Pollaczek–Khinchine (`c = 1`) / Lee–Longton M/G/c (`c >= 2`) bound.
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
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Closed-loop AHS DES output comparing token/geo-fence mechanics vs smooth staffed haulage.
#[derive(Debug, Clone, PartialEq)]
pub struct AhsDesReport {
    pub site_id: String,
    pub analytic: AhsAnalyticBound,
    pub num_shifts: usize,
    pub scored_cycles: u64,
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
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

fn validate_config(cfg: &AhsTokenHaulConfig) -> Result<(), Refusal> {
    if cfg.site_id.trim().is_empty() {
        return Err(domain_err("fmine-ops::ahs: site_id must be non-empty"));
    }
    if cfg.fleet_trucks == 0 || cfg.fleet_trucks > 500 {
        return Err(domain_err(
            "fmine-ops::ahs: fleet_trucks must lie in 1..=500",
        ));
    }
    if cfg.token_points_per_cycle == 0 || cfg.token_points_per_cycle > 16 {
        return Err(domain_err(
            "fmine-ops::ahs: token_points_per_cycle must lie in 1..=16",
        ));
    }
    if cfg.lanes_per_point == 0 || cfg.lanes_per_point > 8 {
        return Err(domain_err(
            "fmine-ops::ahs: lanes_per_point must lie in 1..=8",
        ));
    }
    if cfg.num_shifts == 0 || cfg.num_shifts > 2_000 {
        return Err(domain_err(
            "fmine-ops::ahs: num_shifts must lie in 1..=2000",
        ));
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
            "fmine-ops::ahs: m * token_service_min must be strictly less than base_cycle_min",
        ));
    }
    Ok(())
}

/// Evaluate the Pollaczek–Khinchine (`c = 1`) / Lee–Longton M/G/c (`c >= 2`) bound.
pub fn evaluate_ahs_analytic(cfg: &AhsTokenHaulConfig) -> Result<AhsAnalyticBound, Refusal> {
    validate_config(cfg)?;
    let lambda = (cfg.fleet_trucks as f64) / cfg.base_cycle_min;
    let c = cfg.lanes_per_point;
    let offered = lambda * cfg.token_service_min;
    let rho = offered / (c as f64);
    if rho >= 1.0 {
        return Err(domain_err(format!(
            "fmine-ops::ahs: intersection unstable (per-lane utilization rho = {rho:.4} >= 1.0)"
        )));
    }
    let wait_per_pass_min = if c == 1 {
        rho * cfg.token_service_min * (1.0 + cfg.service_cv2) / (2.0 * (1.0 - rho))
    } else {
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
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

fn draw_standard_normal(rng: &mut PhiloxStream) -> f64 {
    let u1 = rng.next_f64_open01();
    let u2 = rng.next_f64_open01();
    let r = sqrt(-2.0 * ln(u1));
    let (_, c) = sin_cos(2.0 * core::f64::consts::PI * u2);
    r * c
}

/// Portable Marsaglia–Tsang Gamma(shape, rate) using only `fmine_core::det` primitives.
fn draw_gamma(rng: &mut PhiloxStream, shape: f64, rate: f64) -> Result<f64, Refusal> {
    if !shape.is_finite() || shape <= 0.0 || !rate.is_finite() || rate <= 0.0 {
        return Err(domain_err("fmine-ops::ahs: invalid gamma parameters"));
    }
    if shape < 1.0 {
        let g = draw_gamma(rng, shape + 1.0, 1.0)?;
        let u = rng.next_f64_open01();
        return Ok(g * exp(ln(u) / shape) / rate);
    }
    let d = shape - 1.0 / 3.0;
    let c = 1.0 / sqrt(9.0 * d);
    for _ in 0..10_000 {
        let x = draw_standard_normal(rng);
        let v_root = 1.0 + c * x;
        if v_root <= 0.0 {
            continue;
        }
        let v = v_root * v_root * v_root;
        let u = rng.next_f64_open01();
        let x2 = x * x;
        if u < 1.0 - 0.0331 * x2 * x2 {
            return Ok(d * v / rate);
        }
        if ln(u) < 0.5 * x2 + d * (1.0 - v + ln(v)) {
            return Ok(d * v / rate);
        }
    }
    Err(Refusal::new(
        RefusalCode::NumericalCertificateFailed207,
        "fmine-ops::ahs: gamma sampler exceeded rejection budget",
    ))
}

fn draw_positive_gamma(rng: &mut PhiloxStream, mean: f64, cv2: f64) -> Result<f64, Refusal> {
    if cv2 <= 0.0 {
        return Ok(mean);
    }
    let shape = 1.0 / cv2;
    let rate = shape / mean;
    draw_gamma(rng, shape, rate)
}

fn percentile_sorted(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let pos = q.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
    let lo = (pos.floor() as usize).min(sorted.len() - 1);
    let hi = (lo + 1).min(sorted.len() - 1);
    let frac = pos - (lo as f64);
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

/// Run the closed-loop FrontRunner AHS intersection-token and LV geo-fence DES (`BD-320`).
pub fn run_ahs_token_des(cfg: &AhsTokenHaulConfig) -> Result<AhsDesReport, Refusal> {
    let analytic = evaluate_ahs_analytic(cfg)?;
    let n = cfg.fleet_trucks;
    let m = cfg.token_points_per_cycle;
    let c = cfg.lanes_per_point;
    let total_horizon = cfg.warmup_min + (cfg.num_shifts as f64) * cfg.shift_duration_min;
    let leg_free_mean = cfg.base_cycle_min / (m as f64) - cfg.token_service_min;
    let leg_cv2 = cfg.leg_transit_cv * cfg.leg_transit_cv;

    let mut rng_lv = PhiloxStream::new(RngKey {
        seed_root: cfg.seed_root,
        partition: 0x4148_5301,
        domain: 1,
        var_group: 1,
        realization: 0,
        brick: 0,
    });
    let mut rng_ops = PhiloxStream::new(RngKey {
        seed_root: cfg.seed_root,
        partition: 0x4148_5301,
        domain: 1,
        var_group: 2,
        realization: 0,
        brick: 0,
    });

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

    let mut server_free = vec![vec![0.0_f64; c]; m];
    let mut shift_cycles = vec![0u64; cfg.num_shifts];
    let mut scored_cycles = 0u64;
    let mut sum_cycle_min = 0.0_f64;
    let mut sum_wait_min = 0.0_f64;
    let mut sum_lv_min = 0.0_f64;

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
            "fmine-ops::ahs: DES produced zero completed cycles within scoring horizon",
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

    let mut enc = Encoder::new_frame(*b"AHS1", 1);
    enc.put_str(&cfg.site_id);
    enc.put_u64(cfg.seed_root);
    enc.put_u64(cfg.fleet_trucks as u64);
    enc.put_u64(cfg.lanes_per_point as u64);
    enc.put_u64(scored_cycles);
    enc.put_u64(ahs_mean_shift_tonnes.to_bits());
    enc.put_u64(ahs_mean_cycle_min.to_bits());
    enc.put_u64(ahs_mean_token_wait_per_cycle_min.to_bits());
    enc.put_u64(ahs_mean_lv_delay_per_cycle_min.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(AhsDesReport {
        site_id: cfg.site_id.clone(),
        analytic,
        num_shifts: cfg.num_shifts,
        scored_cycles,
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
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
