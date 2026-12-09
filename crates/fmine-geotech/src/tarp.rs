//! Determinism: BitwisePortable
//! Three-valued TARP obligation automaton (`BD-248`, `GATE-HIGH-02`, `PO-HIGH-1`, `PO-FREE-1`,
//! `G-HIGH-5`), antecedent-rainfall triggers (`BD-305`, `E394`, `E395`), and coupled VWP +
//! radar inverse-velocity hazard automaton (`BD-318`, §14.4, `G-HIGH-4`).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Neutral, Qty};

use crate::{Hours, InvVelocitySlope, Millimetres, PressureKpa, Probability, VelocityMmPerHr};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Three-valued TARP predicate state (`PO-HIGH-1` / `PO-FREE-1`): `Indeterminate` ALWAYS
/// escalates notification and opens an `OB-TARP` obligation identically to `Triggered`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TarpState {
    NotTriggered,
    Triggered,
    Indeterminate,
}

impl TarpState {
    /// Hard safety invariant (`PO-HIGH-1`): both `Triggered` and `Indeterminate` escalate.
    #[must_use]
    pub const fn escalates_notification(self) -> bool {
        !matches!(self, Self::NotTriggered)
    }
}

/// Site-registered TARP severity level (§14.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TarpLevel {
    Normal = 0,
    Level1 = 1,
    Level2 = 2,
    Level3 = 3,
}

/// Observation status for one monitored instrument stream, manual gate/valve, or piezometer.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamReadingState {
    /// Valid single reading observed at `age_seconds` ago.
    Observed {
        value: Qty<Neutral>,
        age_seconds: u64,
    },
    /// Sensor offline, coverage gap, or missing required baseline (`E333`).
    MissingOrOffline { reason: String },
    /// Multiple instruments or lab-vs-table readings disagree beyond tolerance.
    Conflicted {
        values: Vec<Qty<Neutral>>,
        detail: String,
    },
}

/// One monitored TARP stream evaluated against site-registered Level 1/2/3 thresholds.
#[derive(Debug, Clone, PartialEq)]
pub struct TarpStreamObservation {
    pub stream_id: String,
    pub max_staleness_seconds: u64,
    pub level1_threshold: Qty<Neutral>,
    pub level2_threshold: Qty<Neutral>,
    pub level3_threshold: Qty<Neutral>,
    /// When `true`, lower values trigger (e.g. horizontal drain flow drop or freeboard loss).
    pub trigger_below_threshold: bool,
    pub reading: StreamReadingState,
}

/// Registered antecedent-rainfall window trigger (`BD-305`, `E394`, `E395`, e.g. 60-day cumulative).
#[derive(Debug, Clone, PartialEq)]
pub struct AntecedentRainfallObservation {
    pub window_days: u32,
    pub cumulative_mm: Option<Qty<Millimetres>>,
    pub age_seconds: u64,
    pub max_staleness_seconds: u64,
    pub level1_mm: Qty<Millimetres>,
    pub level2_mm: Qty<Millimetres>,
    pub level3_mm: Qty<Millimetres>,
}

/// Anti-Vaiont guard (`E395`): any assumption that creep will decelerate must be an explicitly
/// registered, scored hypothesis — NEVER an implicit default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreepDecelerationClaim {
    pub assumed_deceleration: bool,
    pub registered_forecast_id: Option<String>,
}

/// Full TARP evaluation request for one monitored slope sector or TSF domain (`BD-248`).
#[derive(Debug, Clone, PartialEq)]
pub struct TarpEvaluationInput {
    pub domain_id: String,
    pub streams: Vec<TarpStreamObservation>,
    pub antecedent_rainfall: Option<AntecedentRainfallObservation>,
    pub creep_claim: Option<CreepDecelerationClaim>,
}

/// Action obligation (`OB-TARP`) emitted whenever state is `Triggered` or `Indeterminate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TarpObligation {
    pub obligation_id: String,
    pub domain_id: String,
    pub state: TarpState,
    pub level: TarpLevel,
    pub reasons: Vec<String>,
    pub refusal_code: Option<&'static str>,
}

/// Result of three-valued TARP automaton evaluation (`GATE-HIGH-02`, `PO-HIGH-1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TarpEvaluationReport {
    pub domain_id: String,
    pub state: TarpState,
    pub level: TarpLevel,
    pub escalates_notification: bool,
    pub stale_or_missing_streams: Vec<String>,
    pub conflicted_streams: Vec<String>,
    pub triggered_streams: Vec<String>,
    pub obligation: Option<TarpObligation>,
    /// Permanently `false` (`INV-002`: system opens obligations, humans execute responses).
    pub execution_authorized: bool,
    pub geotechnical_signoff: bool,
    pub regulatory_compliance_claim: bool,
    pub digest_hex: String,
}

fn classify_threshold_level(
    val: f64,
    l1: f64,
    l2: f64,
    l3: f64,
    below: bool,
) -> Result<TarpLevel, Refusal> {
    if !(val.is_finite() && l1.is_finite() && l2.is_finite() && l3.is_finite()) {
        return Err(domain_err("TARP value and thresholds must be finite"));
    }
    if below {
        if !(l3 <= l2 && l2 <= l1) {
            return Err(domain_err(
                "trigger_below_threshold requires level3 <= level2 <= level1",
            ));
        }
        if val <= l3 {
            Ok(TarpLevel::Level3)
        } else if val <= l2 {
            Ok(TarpLevel::Level2)
        } else if val <= l1 {
            Ok(TarpLevel::Level1)
        } else {
            Ok(TarpLevel::Normal)
        }
    } else {
        if !(l1 <= l2 && l2 <= l3) {
            return Err(domain_err(
                "TARP thresholds require level1 <= level2 <= level3",
            ));
        }
        if val >= l3 {
            Ok(TarpLevel::Level3)
        } else if val >= l2 {
            Ok(TarpLevel::Level2)
        } else if val >= l1 {
            Ok(TarpLevel::Level1)
        } else {
            Ok(TarpLevel::Normal)
        }
    }
}

/// Evaluate the three-valued TARP automaton (`BD-248`, `GATE-HIGH-02`, `PO-HIGH-1`, `G-HIGH-5`).
///
/// Guarantees:
/// - Any stale (`age > max_staleness_seconds`), missing, or conflicted stream produces
///   `Indeterminate` (never silently `NotTriggered`) and opens an `OB-TARP` obligation carrying
///   `FMINE-REF-404` alongside any triggered stream escalations.
/// - An unregistered `"creep will stabilise"` assumption (`E395`) is refused with `FMINE-REF-205`.
pub fn evaluate_tarp(input: &TarpEvaluationInput) -> Result<TarpEvaluationReport, Refusal> {
    if input.domain_id.trim().is_empty() {
        return Err(domain_err("TARP: domain_id must be non-empty"));
    }
    if input.streams.is_empty() && input.antecedent_rainfall.is_none() {
        return Err(Refusal::new(
            RefusalCode::StaleTsfInstrumentation404,
            "G-HIGH-5 / PO-HIGH-1: TARP evaluation with zero monitored streams cannot emit NotTriggered",
        ));
    }
    if let Some(creep) = &input.creep_claim
        && creep.assumed_deceleration
        && creep
            .registered_forecast_id
            .as_deref()
            .is_none_or(|id| id.trim().is_empty())
    {
        return Err(Refusal::new(
            RefusalCode::CalibrationRequired205,
            "Vaiont guard (E395): creep deceleration cannot be assumed as a default without a \
             registered, scored forecast_id",
        ));
    }

    let mut max_level = TarpLevel::Normal;
    let mut stale_or_missing = Vec::new();
    let mut conflicted = Vec::new();
    let mut triggered = Vec::new();
    let mut reasons = Vec::new();

    for st in &input.streams {
        if st.stream_id.trim().is_empty() {
            return Err(domain_err("TARP stream_id must be non-empty"));
        }
        match &st.reading {
            StreamReadingState::MissingOrOffline { reason } => {
                stale_or_missing.push(st.stream_id.clone());
                reasons.push(format!(
                    "stream '{}' missing/offline ({reason}) -> Indeterminate (FMINE-REF-404)",
                    st.stream_id
                ));
            }
            StreamReadingState::Conflicted { detail, .. } => {
                conflicted.push(st.stream_id.clone());
                reasons.push(format!(
                    "stream '{}' conflicted ({detail}) -> Indeterminate (FMINE-REF-404)",
                    st.stream_id
                ));
            }
            StreamReadingState::Observed { value, age_seconds } => {
                if *age_seconds > st.max_staleness_seconds {
                    stale_or_missing.push(st.stream_id.clone());
                    reasons.push(format!(
                        "stream '{}' stale ({age_seconds}s > {}s) -> Indeterminate (FMINE-REF-404)",
                        st.stream_id, st.max_staleness_seconds
                    ));
                } else {
                    let v = value.value();
                    let lvl = classify_threshold_level(
                        v,
                        st.level1_threshold.value(),
                        st.level2_threshold.value(),
                        st.level3_threshold.value(),
                        st.trigger_below_threshold,
                    )?;
                    if lvl > TarpLevel::Normal {
                        triggered.push(st.stream_id.clone());
                        reasons.push(format!(
                            "stream '{}' value {v:.4} reached {lvl:?}",
                            st.stream_id
                        ));
                        if lvl > max_level {
                            max_level = lvl;
                        }
                    }
                }
            }
        }
    }

    if let Some(rain) = &input.antecedent_rainfall {
        if rain.window_days == 0 {
            return Err(domain_err("antecedent_rainfall window_days must be > 0"));
        }
        let label = format!("antecedent_rainfall_{}d", rain.window_days);
        match rain.cumulative_mm.map(Qty::value) {
            None => {
                stale_or_missing.push(label.clone());
                reasons.push(format!("{label} missing -> Indeterminate (FMINE-REF-404)"));
            }
            Some(_) if rain.age_seconds > rain.max_staleness_seconds => {
                stale_or_missing.push(label.clone());
                reasons.push(format!(
                    "{label} stale ({}s > {}s) -> Indeterminate (FMINE-REF-404)",
                    rain.age_seconds, rain.max_staleness_seconds
                ));
            }
            Some(mm) => {
                if mm < 0.0 {
                    return Err(domain_err("antecedent_rainfall cumulative_mm must be >= 0"));
                }
                let lvl = classify_threshold_level(
                    mm,
                    rain.level1_mm.value(),
                    rain.level2_mm.value(),
                    rain.level3_mm.value(),
                    false,
                )?;
                if lvl > TarpLevel::Normal {
                    triggered.push(label.clone());
                    reasons.push(format!(
                        "{label} cumulative {mm:.1} mm reached {lvl:?} (E394)"
                    ));
                    if lvl > max_level {
                        max_level = lvl;
                    }
                }
            }
        }
    }

    let has_indeterminate = !stale_or_missing.is_empty() || !conflicted.is_empty();
    let has_triggered = !triggered.is_empty();

    // Three-valued lattice: Triggered takes precedence if an active threshold breach is observed
    // (while keeping indeterminate streams recorded); if no active breach is observed and any
    // stream is stale/missing/conflicted, state is Indeterminate and escalates identically!
    let (state, level, refusal_code) = if has_triggered {
        let code = has_indeterminate.then_some(RefusalCode::StaleTsfInstrumentation404.as_str());
        (TarpState::Triggered, max_level, code)
    } else if has_indeterminate {
        (
            TarpState::Indeterminate,
            TarpLevel::Level1,
            Some(RefusalCode::StaleTsfInstrumentation404.as_str()),
        )
    } else {
        (TarpState::NotTriggered, TarpLevel::Normal, None)
    };

    let mut enc = Encoder::new_frame(*b"HTRP", 1);
    enc.put_str(&input.domain_id);
    enc.put_u8(match state {
        TarpState::NotTriggered => 0,
        TarpState::Triggered => 1,
        TarpState::Indeterminate => 2,
    });
    enc.put_u8(level as u8);
    enc.put_u64(reasons.len() as u64);
    for r in &reasons {
        enc.put_str(r);
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    let escalates_notification = state.escalates_notification();
    let obligation = escalates_notification.then(|| TarpObligation {
        obligation_id: format!("OB-TARP-{}", &digest_hex[..12]),
        domain_id: input.domain_id.clone(),
        state,
        level,
        reasons,
        refusal_code,
    });

    Ok(TarpEvaluationReport {
        domain_id: input.domain_id.clone(),
        state,
        level,
        escalates_notification,
        stale_or_missing_streams: stale_or_missing,
        conflicted_streams: conflicted,
        triggered_streams: triggered,
        obligation,
        execution_authorized: false,
        geotechnical_signoff: false,
        regulatory_compliance_claim: false,
        digest_hex,
    })
}

/// Calibration track record required before rendering an inverse-velocity time-of-failure forecast
/// (`G-HIGH-4`, §14.4).
#[derive(Debug, Clone, PartialEq)]
pub struct CalibrationTrackRecord {
    pub ledger_cohort_id: String,
    pub scored_events: u32,
    pub empirical_coverage_80: Qty<Probability>,
}

/// One slope-stability radar velocity sample `(time_hours, velocity_mm_per_hour)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RadarVelocityPoint {
    pub time_hours: Qty<Hours>,
    pub velocity_mm_per_hr: Qty<VelocityMmPerHr>,
}

/// Inputs for the Joint VWP + Radar Inverse-Velocity Hazard Automaton (`BD-318`, §14.4).
#[derive(Debug, Clone, PartialEq)]
pub struct CoupledHazardInput {
    pub sector_id: String,
    /// VWP pore-pressure rise step `Δu` (kPa) over the monitoring window (`None` -> `Indeterminate`).
    pub vwp_delta_u_kpa: Option<Qty<PressureKpa>>,
    pub vwp_age_seconds: u64,
    pub vwp_max_staleness_seconds: u64,
    /// Site-registered VWP TARP rise step threshold (kPa, > 0).
    pub vwp_tarp_step_kpa: Qty<PressureKpa>,
    /// Optional horizontal-drain flow drop fraction in `[0, 1]` (e.g. `0.35` = 35% drop).
    pub drain_flow_drop_fraction: Option<Qty<Neutral>>,
    /// Optional drain-drop trigger threshold in `(0, 1]`.
    pub drain_drop_threshold: Option<Qty<Neutral>>,
    /// Chronological radar velocity points (`>= 2` fresh points for acceleration & `1/v` fit).
    pub radar_points: Vec<RadarVelocityPoint>,
    pub radar_age_seconds: u64,
    pub radar_max_staleness_seconds: u64,
    /// Whether the caller requests rendering an inverse-velocity time-of-failure projection.
    pub emit_inverse_velocity_tof: bool,
    /// Required when `emit_inverse_velocity_tof == true` (`G-HIGH-4`).
    pub calibration_record: Option<CalibrationTrackRecord>,
}

/// Joint hydro-mechanical hazard state (`BD-318`, §14.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoupledHazardState {
    Normal,
    HydroMechanicalPrecursorAlert,
    SingleSensorAdvisory,
    IndeterminateStaleOrMissing,
}

/// Output of the Joint VWP + Radar Inverse-Velocity Hazard Automaton (`BD-318`).
#[derive(Debug, Clone, PartialEq)]
pub struct CoupledHazardReport {
    pub sector_id: String,
    pub state: CoupledHazardState,
    pub escalates_notification: bool,
    pub vwp_or_drain_triggered: bool,
    pub radar_accelerating: bool,
    /// OLS slope of inverse velocity `d(1/v)/dt` (hr/mm per hr); negative means accelerating.
    pub inv_velocity_slope: Option<Qty<InvVelocitySlope>>,
    /// Projected horizon to `1/v = 0` in hours from the latest radar sample (ONLY emitted when
    /// accelerating AND `calibration_record` is attached per `G-HIGH-4`).
    pub projected_tof_horizon_hours: Option<Qty<Hours>>,
    pub calibration_record: Option<CalibrationTrackRecord>,
    pub refusal_code: Option<&'static str>,
    pub execution_authorized: bool,
    pub geotechnical_signoff: bool,
    pub digest_hex: String,
}

/// Evaluate the Joint VWP + Radar Inverse-Velocity Hazard Automaton (`BD-318`, §14.4, `G-HIGH-4`).
pub fn evaluate_coupled_vwp_radar_hazard(
    input: &CoupledHazardInput,
) -> Result<CoupledHazardReport, Refusal> {
    if input.sector_id.trim().is_empty() {
        return Err(domain_err("coupled hazard: sector_id must be non-empty"));
    }
    let vwp_tarp_step_kpa = input.vwp_tarp_step_kpa.value();
    if !vwp_tarp_step_kpa.is_finite() || vwp_tarp_step_kpa <= 0.0 {
        return Err(domain_err(
            "coupled hazard: vwp_tarp_step_kpa must be finite and > 0",
        ));
    }
    if input.emit_inverse_velocity_tof {
        let valid_cal = input
            .calibration_record
            .as_ref()
            .is_some_and(|c| !c.ledger_cohort_id.trim().is_empty() && c.scored_events > 0);
        if !valid_cal {
            return Err(Refusal::new(
                RefusalCode::CalibrationRequired205,
                "G-HIGH-4: inverse-velocity time-of-failure forecast requires a non-empty \
                 calibration track record from the calibration ledger",
            ));
        }
    }

    if let Some(du) = input.vwp_delta_u_kpa.map(Qty::value)
        && !du.is_finite()
    {
        return Err(domain_err("coupled hazard: vwp_delta_u_kpa must be finite"));
    }
    if let Some(drop_f) = input.drain_flow_drop_fraction.map(Qty::value)
        && (!drop_f.is_finite() || !(0.0..=1.0).contains(&drop_f))
    {
        return Err(domain_err(
            "coupled hazard: drain_flow_drop_fraction must lie in [0, 1]",
        ));
    }
    if let Some(thr) = input.drain_drop_threshold.map(Qty::value)
        && (!thr.is_finite() || thr <= 0.0 || thr > 1.0)
    {
        return Err(domain_err(
            "coupled hazard: drain_drop_threshold must lie in (0, 1]",
        ));
    }

    let vwp_stale =
        input.vwp_delta_u_kpa.is_none() || input.vwp_age_seconds > input.vwp_max_staleness_seconds;
    let radar_stale =
        input.radar_points.len() < 2 || input.radar_age_seconds > input.radar_max_staleness_seconds;

    if vwp_stale || radar_stale {
        let mut enc = Encoder::new_frame(*b"HCHZ", 1);
        enc.put_str(&input.sector_id);
        enc.put_u8(3);
        let digest_hex = blake3_hash(&enc.finish()).to_hex();
        return Ok(CoupledHazardReport {
            sector_id: input.sector_id.clone(),
            state: CoupledHazardState::IndeterminateStaleOrMissing,
            escalates_notification: true,
            vwp_or_drain_triggered: false,
            radar_accelerating: false,
            inv_velocity_slope: None,
            projected_tof_horizon_hours: None,
            calibration_record: input.calibration_record.clone(),
            refusal_code: Some(RefusalCode::StaleTsfInstrumentation404.as_str()),
            execution_authorized: false,
            geotechnical_signoff: false,
            digest_hex,
        });
    }

    let vwp_du = input.vwp_delta_u_kpa.map_or(0.0, Qty::value);
    if !vwp_du.is_finite() {
        return Err(domain_err("coupled hazard: vwp_delta_u_kpa must be finite"));
    }
    let drain_triggered = match (input.drain_flow_drop_fraction, input.drain_drop_threshold) {
        (Some(drop_q), Some(thr_q)) => {
            let drop_f = drop_q.value();
            let thr = thr_q.value();
            if !drop_f.is_finite() || !thr.is_finite() {
                return Err(domain_err(
                    "coupled hazard: drain drop values must be finite",
                ));
            }
            drop_f >= thr
        }
        _ => false,
    };
    let vwp_or_drain_triggered = vwp_du >= vwp_tarp_step_kpa || drain_triggered;

    // Fit OLS line to (t_i, y_i = 1 / v_i) across strictly increasing timestamps.
    let n = input.radar_points.len() as f64;
    let mut prev_t = f64::NEG_INFINITY;
    let mut ts = Vec::with_capacity(input.radar_points.len());
    let mut inv_vs = Vec::with_capacity(input.radar_points.len());
    for pt in &input.radar_points {
        let t_hr = pt.time_hours.value();
        let vel = pt.velocity_mm_per_hr.value();
        if !t_hr.is_finite() || !vel.is_finite() || vel <= 0.0 || t_hr <= prev_t {
            return Err(domain_err(
                "coupled hazard: radar_points require strictly increasing finite time_hours and velocity > 0",
            ));
        }
        prev_t = t_hr;
        ts.push(t_hr);
        inv_vs.push(1.0 / vel);
    }
    let mt = ts.iter().sum::<f64>() / n;
    let my = inv_vs.iter().sum::<f64>() / n;
    let mut num = 0.0_f64;
    let mut den = 0.0_f64;
    for (&t, &y) in ts.iter().zip(inv_vs.iter()) {
        let dt = t - mt;
        num += dt * (y - my);
        den += dt * dt;
    }
    let slope = if den > 0.0 { num / den } else { 0.0 };
    let intercept = my - slope * mt;
    let radar_accelerating = slope < -1e-9;

    let last_t = ts[ts.len() - 1];
    let projected_tof_horizon_hours = if input.emit_inverse_velocity_tof && radar_accelerating {
        let t_zero = -intercept / slope;
        let horizon = t_zero - last_t;
        (horizon.is_finite() && horizon > 0.0).then_some(Qty::new(horizon))
    } else {
        None
    };

    let (state, escalates_notification) = if vwp_or_drain_triggered && radar_accelerating {
        (CoupledHazardState::HydroMechanicalPrecursorAlert, true)
    } else if vwp_or_drain_triggered || radar_accelerating {
        (CoupledHazardState::SingleSensorAdvisory, true)
    } else {
        (CoupledHazardState::Normal, false)
    };

    let mut enc = Encoder::new_frame(*b"HCHZ", 1);
    enc.put_str(&input.sector_id);
    enc.put_u8(match state {
        CoupledHazardState::Normal => 0,
        CoupledHazardState::HydroMechanicalPrecursorAlert => 1,
        CoupledHazardState::SingleSensorAdvisory => 2,
        CoupledHazardState::IndeterminateStaleOrMissing => 3,
    });
    enc.put_u64(slope.to_bits());
    enc.put_u64(vwp_du.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(CoupledHazardReport {
        sector_id: input.sector_id.clone(),
        state,
        escalates_notification,
        vwp_or_drain_triggered,
        radar_accelerating,
        inv_velocity_slope: Some(Qty::new(slope)),
        projected_tof_horizon_hours,
        calibration_record: input.calibration_record.clone(),
        refusal_code: None,
        execution_authorized: false,
        geotechnical_signoff: false,
        digest_hex,
    })
}
