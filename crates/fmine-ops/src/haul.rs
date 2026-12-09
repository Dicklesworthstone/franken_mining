//! Determinism: BitwisePortable
//! Load-and-haul discrete-event simulation, `GB-17` Match Factor vs finite-source queueing
//! (machine-repair model), GMG time-usage KPI basis enforcement (`G-HEAD-2`), and `GATE-HEAD-02`
//! shift-production calibration audit (`BD-255`, plan §16.4, §16.11).
//!
//! Hard boundaries:
//! - `execution_authorized` and `regulatory_compliance_claim` are permanently `false`
//!   (`INV-002`, `INV-011`, `G-HEAD-1`).
//! - `G-HEAD-2` refuses OEE computed on `LoadingTime` (`FMINE-REF-105`) or without a declared
//!   time-category basis (`FMINE-REF-107`).
//! - `GATE-HEAD-02` marks DES outputs `EvidenceClass::ModelledCalibrated` ONLY when median error
//!   is within ±5% and empirical 80%-interval coverage meets the target band (`INV-006`).

use fmine_core::codec::Encoder;
use fmine_core::det::{exp, ln, sin_cos, sqrt};
use fmine_core::hash::blake3_hash;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_units::{Dry, Mass, Neutral, Qty};

use crate::{Fraction, Hours, Minutes, RatePerHour};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "fmine-ops::haul: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

fn check_nonneg(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "fmine-ops::haul: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

/// Declared GMG OEE denominator basis (`G-HEAD-2`, plan §16.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OeeTimeBasis {
    /// Required canonical basis: calendar time (plan §16.4, Elevli & Elevli 2010).
    CalendarTime,
    /// Rejected basis: loading-time OEE overstates performance (`FMINE-REF-105`).
    LoadingTime,
    /// Missing/undeclared time basis (`FMINE-REF-107`).
    Undeclared,
}

/// GMG time-usage KPI inputs (`calendar -> available -> utilized -> productive`, §16.4).
#[derive(Debug, Clone, PartialEq)]
pub struct GmgTimeUsageInput {
    pub fleet_id: String,
    pub oee_basis: OeeTimeBasis,
    pub calendar_hours: Qty<Hours>,
    pub available_hours: Qty<Hours>,
    pub utilized_hours: Qty<Hours>,
    pub productive_hours: Qty<Hours>,
    /// Actual vs nameplate rate factor (payload / cycle efficiency in `(0, 1.5]`).
    pub performance_rate_factor: Qty<Neutral>,
    /// Quality / valid-ore-delivery factor in `[0, 1]`.
    pub quality_factor: Qty<Fraction>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GmgTimeUsageReport {
    pub fleet_id: String,
    pub availability: Qty<Fraction>,
    pub use_of_availability: Qty<Fraction>,
    pub asset_utilization_of_calendar: Qty<Fraction>,
    pub effective_utilization_of_calendar: Qty<Fraction>,
    pub calendar_oee: Qty<Fraction>,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Evaluate GMG time-usage KPIs under `G-HEAD-2` (refuses `LoadingTime` or `Undeclared` OEE).
pub fn evaluate_gmg_time_usage(input: &GmgTimeUsageInput) -> Result<GmgTimeUsageReport, Refusal> {
    if input.fleet_id.trim().is_empty() {
        return Err(domain_err("fmine-ops::haul: fleet_id must be non-empty"));
    }
    match input.oee_basis {
        OeeTimeBasis::CalendarTime => {}
        OeeTimeBasis::LoadingTime => {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                "G-HEAD-2: OEE must be computed on CalendarTime, not LoadingTime (plan §16.4)",
            ));
        }
        OeeTimeBasis::Undeclared => {
            return Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                "G-HEAD-2: every time-usage KPI must declare its GMG category basis",
            ));
        }
    }
    let calendar_hours = input.calendar_hours.value();
    let available_hours = input.available_hours.value();
    let utilized_hours = input.utilized_hours.value();
    let productive_hours = input.productive_hours.value();
    let performance_rate_factor = input.performance_rate_factor.value();
    let quality_factor = input.quality_factor.value();
    check_pos(calendar_hours, "calendar_hours")?;
    check_nonneg(available_hours, "available_hours")?;
    check_nonneg(utilized_hours, "utilized_hours")?;
    check_nonneg(productive_hours, "productive_hours")?;
    if available_hours > calendar_hours + 1e-9
        || utilized_hours > available_hours + 1e-9
        || productive_hours > utilized_hours + 1e-9
    {
        return Err(domain_err(
            "fmine-ops::haul: GMG hierarchy requires productive <= utilized <= available <= calendar",
        ));
    }
    check_pos(performance_rate_factor, "performance_rate_factor")?;
    if !quality_factor.is_finite() || !(0.0..=1.0).contains(&quality_factor) {
        return Err(domain_err(
            "fmine-ops::haul: quality_factor must lie in [0, 1]",
        ));
    }

    let availability = available_hours / calendar_hours;
    let use_of_availability = if available_hours > 0.0 {
        utilized_hours / available_hours
    } else {
        0.0
    };
    let asset_utilization_of_calendar = utilized_hours / calendar_hours;
    let effective_utilization_of_calendar = productive_hours / calendar_hours;
    let calendar_oee = effective_utilization_of_calendar * performance_rate_factor * quality_factor;

    Ok(GmgTimeUsageReport {
        fleet_id: input.fleet_id.clone(),
        availability: Qty::new(availability),
        use_of_availability: Qty::new(use_of_availability),
        asset_utilization_of_calendar: Qty::new(asset_utilization_of_calendar),
        effective_utilization_of_calendar: Qty::new(effective_utilization_of_calendar),
        calendar_oee: Qty::new(calendar_oee),
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Inputs for `GB-17` Match Factor, finite-source machine-repair queue bound, and closed-loop DES.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadHaulFleetConfig {
    pub fleet_id: String,
    pub num_trucks: usize,
    pub num_loaders: usize,
    /// Mean shovel loading time `t_load` (minutes; `GB-17` = `2.5`).
    pub mean_load_min: Qty<Minutes>,
    /// Coefficient of variation of loading time (real mine `0.2–0.4`; exponential = `1.0`).
    pub load_cv: Qty<Neutral>,
    /// Mean haul + dump + return + spot time `t_travel` (minutes; `GB-17` = `22.5`).
    pub mean_travel_min: Qty<Minutes>,
    /// Coefficient of variation of travel cycle time (`0.2–0.4`).
    pub travel_cv: Qty<Neutral>,
    /// Nominal truck payload (dry tonnes per load).
    pub payload_tonnes: Qty<Mass, Dry>,
    /// Shift productive duration (minutes, e.g. `600.0` for 10 productive hours of a 12h shift).
    pub shift_duration_min: Qty<Minutes>,
    /// Warmup period discarded before shift scoring (minutes).
    pub warmup_min: Qty<Minutes>,
    pub num_shifts: usize,
    pub seed_root: u64,
}

impl LoadHaulFleetConfig {
    /// Canonical `GB-17` fixture (plan §16.11): 1 shovel, `t_load = 2.5 min`, `t_travel = 22.5 min`.
    #[must_use]
    pub fn gb17_single_shovel(num_trucks: usize, seed_root: u64) -> Self {
        Self {
            fleet_id: format!("GB17-SHOVEL-N{num_trucks}"),
            num_trucks,
            num_loaders: 1,
            mean_load_min: Qty::new(2.5),
            load_cv: Qty::new(0.25),
            mean_travel_min: Qty::new(22.5),
            travel_cv: Qty::new(0.25),
            payload_tonnes: Qty::new(290.0),
            shift_duration_min: Qty::new(600.0),
            warmup_min: Qty::new(120.0),
            num_shifts: 60,
            seed_root,
        }
    }
}

/// Analytic `GB-17` bounds: deterministic Match Factor ceiling AND exponential finite-source floor.
#[derive(Debug, Clone, PartialEq)]
pub struct FleetQueueBoundsReport {
    pub fleet_id: String,
    pub match_factor: Qty<Neutral>,
    pub deterministic_loads_per_hour: Qty<RatePerHour>,
    pub deterministic_shift_tonnes: Qty<Mass, Dry>,
    /// Finite-source M/M/c//N loader utilization `U = sum_busy / c`.
    pub finite_source_loader_utilization: Qty<Fraction>,
    pub finite_source_loads_per_hour: Qty<RatePerHour>,
    pub finite_source_loads_per_truck_hour: Qty<RatePerHour>,
    pub finite_source_mean_queue_min: Qty<Minutes>,
    pub finite_source_shift_tonnes: Qty<Mass, Dry>,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

fn validate_fleet_cfg(cfg: &LoadHaulFleetConfig) -> Result<(), Refusal> {
    if cfg.fleet_id.trim().is_empty() {
        return Err(domain_err("fmine-ops::haul: fleet_id must be non-empty"));
    }
    if cfg.num_trucks == 0 || cfg.num_trucks > 500 {
        return Err(domain_err(
            "fmine-ops::haul: num_trucks must lie in 1..=500",
        ));
    }
    if cfg.num_loaders == 0 || cfg.num_loaders > 32 {
        return Err(domain_err(
            "fmine-ops::haul: num_loaders must lie in 1..=32",
        ));
    }
    if cfg.num_shifts == 0 || cfg.num_shifts > 2_000 {
        return Err(domain_err(
            "fmine-ops::haul: num_shifts must lie in 1..=2000",
        ));
    }
    check_pos(cfg.mean_load_min.value(), "mean_load_min")?;
    check_nonneg(cfg.load_cv.value(), "load_cv")?;
    check_pos(cfg.mean_travel_min.value(), "mean_travel_min")?;
    check_nonneg(cfg.travel_cv.value(), "travel_cv")?;
    check_pos(cfg.payload_tonnes.value(), "payload_tonnes")?;
    check_pos(cfg.shift_duration_min.value(), "shift_duration_min")?;
    check_nonneg(cfg.warmup_min.value(), "warmup_min")?;
    Ok(())
}

/// Evaluate exact `GB-17` deterministic Match Factor ceiling AND finite-source M/M/c//N queue bound.
pub fn evaluate_fleet_queue_bounds(
    cfg: &LoadHaulFleetConfig,
) -> Result<FleetQueueBoundsReport, Refusal> {
    validate_fleet_cfg(cfg)?;
    let n = cfg.num_trucks;
    let c = cfg.num_loaders;
    let t_load = cfg.mean_load_min.value();
    let t_travel = cfg.mean_travel_min.value();
    let shift_duration_min = cfg.shift_duration_min.value();
    let payload_tonnes = cfg.payload_tonnes.value();
    let base_cycle = t_load + t_travel;
    let match_factor = ((n as f64) * t_load) / ((c as f64) * base_cycle);

    // Deterministic ceiling: bounded by either loaders (c / t_load) or trucks (N / base_cycle).
    let det_loads_per_min = ((c as f64) / t_load).min((n as f64) / base_cycle);
    let deterministic_loads_per_hour = det_loads_per_min * 60.0;
    let deterministic_shift_tonnes = det_loads_per_min * shift_duration_min * payload_tonnes;

    // Exact finite-source M/M/c//N birth-death equilibrium in log-sum-exp form (overflow-proof
    // for up to 500 trucks):
    // log(pi_k / pi_0) = sum_{j=1..=k} ln((N - j + 1) * r / min(j, c))
    let r = t_load / t_travel;
    let mut log_weights = vec![0.0_f64; n + 1];
    let mut max_log = 0.0_f64;
    for k in 1..=n {
        let rate_ratio = ((n - k + 1) as f64) * r / (k.min(c) as f64);
        log_weights[k] = log_weights[k - 1] + ln(rate_ratio);
        if log_weights[k] > max_log {
            max_log = log_weights[k];
        }
    }
    let mut weights = vec![0.0_f64; n + 1];
    let mut z = 0.0_f64;
    for (k, &lw) in log_weights.iter().enumerate() {
        let w = exp(lw - max_log);
        weights[k] = w;
        z += w;
    }
    let mut expected_busy = 0.0_f64;
    for (k, &w) in weights.iter().enumerate() {
        let pk = w / z;
        expected_busy += pk * (k.min(c) as f64);
    }
    let finite_source_loader_utilization = expected_busy / (c as f64);
    let fs_loads_per_min = expected_busy / t_load;
    let finite_source_loads_per_hour = fs_loads_per_min * 60.0;
    let finite_source_loads_per_truck_hour = finite_source_loads_per_hour / (n as f64);
    // Little's Law on closed network: T_eff = N / lambda => W_q = T_eff - (t_load + t_travel).
    let t_eff = (n as f64) / fs_loads_per_min;
    let finite_source_mean_queue_min = (t_eff - base_cycle).max(0.0);
    let finite_source_shift_tonnes = fs_loads_per_min * shift_duration_min * payload_tonnes;

    Ok(FleetQueueBoundsReport {
        fleet_id: cfg.fleet_id.clone(),
        match_factor: Qty::new(match_factor),
        deterministic_loads_per_hour: Qty::new(deterministic_loads_per_hour),
        deterministic_shift_tonnes: Qty::new(deterministic_shift_tonnes),
        finite_source_loader_utilization: Qty::new(finite_source_loader_utilization),
        finite_source_loads_per_hour: Qty::new(finite_source_loads_per_hour),
        finite_source_loads_per_truck_hour: Qty::new(finite_source_loads_per_truck_hour),
        finite_source_mean_queue_min: Qty::new(finite_source_mean_queue_min),
        finite_source_shift_tonnes: Qty::new(finite_source_shift_tonnes),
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

fn draw_gamma(rng: &mut PhiloxStream, shape: f64, rate: f64) -> Result<f64, Refusal> {
    if !shape.is_finite() || shape <= 0.0 || !rate.is_finite() || rate <= 0.0 {
        return Err(domain_err("fmine-ops::haul: invalid gamma parameters"));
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
        "fmine-ops::haul: gamma sampler exceeded rejection budget",
    ))
}

fn draw_duration(rng: &mut PhiloxStream, mean: f64, cv: f64) -> Result<f64, Refusal> {
    if cv <= 0.0 {
        return Ok(mean);
    }
    let cv2 = cv * cv;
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

/// Closed-loop load-and-haul DES output (`BD-255`, `GB-17`, plan §16.4).
#[derive(Debug, Clone, PartialEq)]
pub struct LoadHaulDesReport {
    pub fleet_id: String,
    pub bounds: FleetQueueBoundsReport,
    pub num_shifts: usize,
    pub scored_loads: u64,
    pub des_loads_per_hour: Qty<RatePerHour>,
    pub des_mean_queue_min: Qty<Minutes>,
    pub shift_tonnes_p10: Qty<Mass, Dry>,
    pub shift_tonnes_p50: Qty<Mass, Dry>,
    pub shift_tonnes_p90: Qty<Mass, Dry>,
    pub shift_tonnes_mean: Qty<Mass, Dry>,
    pub evidence_class: EvidenceClass,
    pub digest_hex: String,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Run deterministic closed-loop load-and-haul DES over `N` trucks and `c` loaders (`BD-255`).
pub fn run_load_and_haul_des(cfg: &LoadHaulFleetConfig) -> Result<LoadHaulDesReport, Refusal> {
    let bounds = evaluate_fleet_queue_bounds(cfg)?;
    let n = cfg.num_trucks;
    let c = cfg.num_loaders;
    let mean_load_min = cfg.mean_load_min.value();
    let load_cv = cfg.load_cv.value();
    let mean_travel_min = cfg.mean_travel_min.value();
    let travel_cv = cfg.travel_cv.value();
    let payload_tonnes = cfg.payload_tonnes.value();
    let shift_duration_min = cfg.shift_duration_min.value();
    let warmup_min = cfg.warmup_min.value();
    let total_horizon = warmup_min + (cfg.num_shifts as f64) * shift_duration_min;
    let base_cycle = mean_load_min + mean_travel_min;

    let mut rng = PhiloxStream::new(RngKey {
        seed_root: cfg.seed_root,
        partition: 0x4841_554C,
        domain: 1,
        var_group: 1,
        realization: 0,
        brick: 0,
    });

    // Stagger trucks evenly across the cycle at t = 0.
    let mut truck_arrival: Vec<f64> = (0..n)
        .map(|i| ((i as f64) / (n as f64)) * base_cycle)
        .collect();
    let mut loader_free = vec![0.0_f64; c];
    let mut shift_loads = vec![0u64; cfg.num_shifts];
    let mut scored_loads = 0u64;
    let mut sum_queue_min = 0.0_f64;

    loop {
        let mut best_idx: Option<usize> = None;
        let mut best_t = total_horizon;
        for (idx, &t) in truck_arrival.iter().enumerate() {
            if t < best_t {
                best_t = t;
                best_idx = Some(idx);
            }
        }
        let Some(idx) = best_idx else {
            break;
        };

        // Pick earliest-free loader (tie-break by lowest loader index).
        let mut l_idx = 0usize;
        let mut l_free = loader_free[0];
        for (k, &ft) in loader_free.iter().enumerate().skip(1) {
            if ft < l_free {
                l_free = ft;
                l_idx = k;
            }
        }

        let start_load = if best_t > l_free { best_t } else { l_free };
        let queue_wait = start_load - best_t;
        let load_dur = draw_duration(&mut rng, mean_load_min, load_cv)?;
        let depart_load = start_load + load_dur;
        loader_free[l_idx] = depart_load;

        if depart_load >= warmup_min && depart_load < total_horizon {
            let shift_idx = ((depart_load - warmup_min) / shift_duration_min) as usize;
            if shift_idx < cfg.num_shifts {
                shift_loads[shift_idx] += 1;
            }
            scored_loads += 1;
            sum_queue_min += queue_wait;
        }

        let travel_dur = draw_duration(&mut rng, mean_travel_min, travel_cv)?;
        truck_arrival[idx] = depart_load + travel_dur;
    }

    if scored_loads == 0 {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "fmine-ops::haul: DES produced zero loads within the scoring horizon",
        ));
    }

    let mut shift_tonnes: Vec<f64> = shift_loads
        .iter()
        .map(|&l| (l as f64) * payload_tonnes)
        .collect();
    let shift_tonnes_mean = shift_tonnes.iter().sum::<f64>() / (shift_tonnes.len() as f64);
    shift_tonnes.sort_by(f64::total_cmp);
    let shift_tonnes_p10 = percentile_sorted(&shift_tonnes, 0.10);
    let shift_tonnes_p50 = percentile_sorted(&shift_tonnes, 0.50);
    let shift_tonnes_p90 = percentile_sorted(&shift_tonnes, 0.90);

    let total_scored_hours = ((cfg.num_shifts as f64) * shift_duration_min) / 60.0;
    let des_loads_per_hour = (scored_loads as f64) / total_scored_hours;
    let des_mean_queue_min = sum_queue_min / (scored_loads as f64);

    let mut enc = Encoder::new_frame(*b"HAUL", 1);
    enc.put_str(&cfg.fleet_id);
    enc.put_u64(cfg.seed_root);
    enc.put_u64(scored_loads);
    enc.put_u64(shift_tonnes_p50.to_bits());
    enc.put_u64(des_loads_per_hour.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(LoadHaulDesReport {
        fleet_id: cfg.fleet_id.clone(),
        bounds,
        num_shifts: cfg.num_shifts,
        scored_loads,
        des_loads_per_hour: Qty::new(des_loads_per_hour),
        des_mean_queue_min: Qty::new(des_mean_queue_min),
        shift_tonnes_p10: Qty::new(shift_tonnes_p10),
        shift_tonnes_p50: Qty::new(shift_tonnes_p50),
        shift_tonnes_p90: Qty::new(shift_tonnes_p90),
        shift_tonnes_mean: Qty::new(shift_tonnes_mean),
        // Uncalibrated until scored against actual shift production in `evaluate_gate_head_02_calibration`!
        evidence_class: EvidenceClass::ModelledUncalibrated,
        digest_hex,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Calibration check for `GATE-HEAD-02` (plan §16.10): DES median within ±5% of actual shift
/// production and empirical 80% interval (`[p10, p90]`) covering target band `[0.70, 0.90]`.
#[derive(Debug, Clone, PartialEq)]
pub struct GateHead02CalibrationInput {
    pub fleet_id: String,
    pub des_report: LoadHaulDesReport,
    /// Observed actual shift dry tonnes across the evaluation window (e.g. 12 months of shifts).
    pub observed_shift_tonnes: Vec<Qty<Mass, Dry>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GateHead02CalibrationReport {
    pub fleet_id: String,
    pub observed_shift_count: usize,
    pub observed_median_tonnes: Qty<Mass, Dry>,
    pub des_median_tonnes: Qty<Mass, Dry>,
    pub median_relative_error: Qty<Fraction>,
    pub covered_shift_count: usize,
    pub empirical_80pct_coverage: Qty<Fraction>,
    pub gate_head_02_passed: bool,
    pub resulting_evidence_class: EvidenceClass,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Score a load-and-haul DES against actual shift production for `GATE-HEAD-02` (`BD-255`).
pub fn evaluate_gate_head_02_calibration(
    input: &GateHead02CalibrationInput,
) -> Result<GateHead02CalibrationReport, Refusal> {
    if input.fleet_id.trim().is_empty() {
        return Err(domain_err("fmine-ops::haul: fleet_id must be non-empty"));
    }
    if input.observed_shift_tonnes.len() < 12 {
        return Err(domain_err(
            "fmine-ops::haul: GATE-HEAD-02 requires at least 12 observed shifts",
        ));
    }
    let mut obs: Vec<f64> = input
        .observed_shift_tonnes
        .iter()
        .map(|q| q.value())
        .collect();
    for &t in &obs {
        check_pos(t, "observed_shift_tonnes")?;
    }
    obs.sort_by(f64::total_cmp);
    let observed_median_tonnes = percentile_sorted(&obs, 0.50);
    let des_median_tonnes = input.des_report.shift_tonnes_p50.value();
    let median_relative_error =
        (des_median_tonnes - observed_median_tonnes) / observed_median_tonnes;

    let lo = input.des_report.shift_tonnes_p10.value();
    let hi = input.des_report.shift_tonnes_p90.value();
    let covered_shift_count = obs.iter().filter(|&&v| v >= lo && v <= hi).count();
    let empirical_80pct_coverage = (covered_shift_count as f64) / (obs.len() as f64);

    let gate_head_02_passed =
        median_relative_error.abs() <= 0.05 && (0.70..=0.90).contains(&empirical_80pct_coverage);
    let resulting_evidence_class = if gate_head_02_passed {
        EvidenceClass::ModelledCalibrated
    } else {
        EvidenceClass::ModelledUncalibrated
    };

    Ok(GateHead02CalibrationReport {
        fleet_id: input.fleet_id.clone(),
        observed_shift_count: obs.len(),
        observed_median_tonnes: Qty::new(observed_median_tonnes),
        des_median_tonnes: Qty::new(des_median_tonnes),
        median_relative_error: Qty::new(median_relative_error),
        covered_shift_count,
        empirical_80pct_coverage: Qty::new(empirical_80pct_coverage),
        gate_head_02_passed,
        resulting_evidence_class,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
