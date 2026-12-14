//! Headframe haulage (`fmine-ops`), drill-and-blast (`fmine-blast`), and Pushback refractory/stochastic
//! planning (`fmine-plan`) read-only CLI slices (`BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! No-claim boundary (`INV-002`, `INV-011`): evaluates submitted synthetic or worksheet inputs only.
//! Never drives ISA-95 Level 0–2 control systems, never clears blast exclusion zones, and never asserts
//! reserve classification, execution authorization, or regulatory compliance.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_blast::fragmentation::{KuzRamInput, SwebrecInput, evaluate_kuz_ram, evaluate_swebrec};
use fmine_blast::movement::{BlastMovementValueInput, evaluate_gb18_blast_movement_value};
use fmine_blast::mwd::{
    DevelopmentRoundInput, MwdHardnessInput, evaluate_development_round,
    evaluate_mwd_hardness_proxy,
};
use fmine_blast::vibration::{
    ChargeLimitInput, PpvObservation, PpvSiteLawInput, evaluate_charge_delay_limit,
    fit_ppv_site_law,
};
use fmine_evidence::Refusal;
use fmine_ops::depletion::{
    StopeDepletionInput, StopeDepletionReport, build_closed_box_solid,
    evaluate_stope_solid_depletion,
};
use fmine_ops::haul::{
    GmgTimeUsageInput, LoadHaulFleetConfig, OeeTimeBasis, evaluate_fleet_queue_bounds,
    evaluate_gmg_time_usage, run_load_and_haul_des,
};
use fmine_ops::ventilation::{
    AirwayBranch, FanCurve, FanCurvePoint, NodeExternalFlow, VentilationNetworkInput,
    VentilationNetworkReport, solve_ventilation_network,
};
use fmine_plan::refractory::{FourCornersInput, evaluate_four_corners_roaster};
use fmine_plan::routes::{PuebloViejoCostInput, SulfurBasis, evaluate_pueblo_viejo_float_pox_cost};
use fmine_plan::stochastic::{CandidateLomPlan, StochasticLomInput, evaluate_stochastic_lom};
use fmine_registry::toml_subset::TomlDoc;
use fmine_units::Qty;

use crate::geotech::{
    SliceInput, default_next_actions, evidence_class_str, fmt_f64, invalid_input, load_worksheet,
    parse_f64_csv, parse_slice_args, row_req_bool, row_req_f64, row_req_str, top_opt_str,
    top_req_bool, top_req_f64, top_req_str, top_req_u64,
};
use crate::{Envelope, json_string as js};

pub(super) const HAUL_VERB: &str = "ops haul";
pub(super) const HAUL_USAGE: &str =
    "ops haul (--synthetic [--ventilation] [--depletion] | --input <worksheet.toml>)";
pub(super) const HAUL_SCHEMA: &str = "fmine.ops-haul.v1";

pub(super) const BLAST_VERB: &str = "ops blast";
pub(super) const BLAST_USAGE: &str =
    "ops blast (--synthetic [--movement] [--mwd] | --input <worksheet.toml>)";
pub(super) const BLAST_SCHEMA: &str = "fmine.ops-blast.v1";

pub(super) const PLAN_VERB: &str = "plan refractory";
pub(super) const PLAN_USAGE: &str = "plan refractory (--synthetic | --input <worksheet.toml>)";
pub(super) const PLAN_SCHEMA: &str = "fmine.plan-refractory.v1";

const NO_CLAIM_OPS: &str = "Evaluates declared synthetic or worksheet Headframe operational, Atkinson ventilation, 3D LiDAR/CMS volcert solid-depletion, and drill-and-blast fragmentation/movement/MWD models only. Supplies no dispatch or OT fan/regulator command, zone clearance, reserve disclosure, geotechnical signoff, execution authorization, or regulatory compliance claim (INV-002, INV-011).";
const NO_CLAIM_PLAN: &str = "Evaluates declared synthetic or worksheet refractory recovery, flotation/POX cost, and stochastic LOM comparisons only. Supplies no mineral reserve disclosure, execution authorization, or regulatory compliance claim (INV-002).";

/// Parsed options for `fmine ops haul` (`BD-9VSU`, `NB-23.2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpsHaulOptions {
    pub input: SliceInput,
    pub include_ventilation: bool,
    pub include_depletion: bool,
}

pub(super) fn parse_haul(words: &[String]) -> Result<OpsHaulOptions, String> {
    let err = || format!("expected 'fmine {HAUL_USAGE}'");
    if words.first().map(String::as_str) != Some("ops")
        || words.get(1).map(String::as_str) != Some("haul")
    {
        return Err(err());
    }
    let mut input: Option<SliceInput> = None;
    let mut include_ventilation = false;
    let mut include_depletion = false;
    let mut i = 2usize;
    while i < words.len() {
        match words[i].as_str() {
            "--synthetic" => {
                if input.is_some() {
                    return Err(err());
                }
                input = Some(SliceInput::Synthetic);
                i += 1;
            }
            "--input" => {
                if input.is_some() {
                    return Err(err());
                }
                let path = words.get(i + 1).ok_or_else(err)?;
                if path.trim().is_empty() || path.starts_with("--") {
                    return Err(err());
                }
                input = Some(SliceInput::Worksheet(PathBuf::from(path)));
                i += 2;
            }
            "--ventilation" => {
                if include_ventilation {
                    return Err(err());
                }
                include_ventilation = true;
                i += 1;
            }
            "--depletion" => {
                if include_depletion {
                    return Err(err());
                }
                include_depletion = true;
                i += 1;
            }
            _ => return Err(err()),
        }
    }
    let input = input.ok_or_else(err)?;
    Ok(OpsHaulOptions {
        input,
        include_ventilation,
        include_depletion,
    })
}

/// Parsed options for `fmine ops blast` (`BD-9VSU`, `GB-18`, plan §16.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpsBlastOptions {
    pub input: SliceInput,
    pub include_movement: bool,
    pub include_mwd: bool,
}

pub(super) fn parse_blast(words: &[String]) -> Result<OpsBlastOptions, String> {
    let err = || format!("expected 'fmine {BLAST_USAGE}'");
    if words.first().map(String::as_str) != Some("ops")
        || words.get(1).map(String::as_str) != Some("blast")
    {
        return Err(err());
    }
    let mut input: Option<SliceInput> = None;
    let mut include_movement = false;
    let mut include_mwd = false;
    let mut i = 2usize;
    while i < words.len() {
        match words[i].as_str() {
            "--synthetic" => {
                if input.is_some() {
                    return Err(err());
                }
                input = Some(SliceInput::Synthetic);
                i += 1;
            }
            "--input" => {
                if input.is_some() {
                    return Err(err());
                }
                let path = words.get(i + 1).ok_or_else(err)?;
                if path.trim().is_empty() || path.starts_with("--") {
                    return Err(err());
                }
                input = Some(SliceInput::Worksheet(PathBuf::from(path)));
                i += 2;
            }
            "--movement" => {
                if include_movement {
                    return Err(err());
                }
                include_movement = true;
                i += 1;
            }
            "--mwd" => {
                if include_mwd {
                    return Err(err());
                }
                include_mwd = true;
                i += 1;
            }
            _ => return Err(err()),
        }
    }
    let input = input.ok_or_else(err)?;
    Ok(OpsBlastOptions {
        input,
        include_movement,
        include_mwd,
    })
}

pub(super) fn parse_plan(words: &[String]) -> Result<SliceInput, String> {
    parse_slice_args(words, "plan", "refractory", PLAN_USAGE)
}

fn synthetic_haul() -> (GmgTimeUsageInput, LoadHaulFleetConfig) {
    let gmg = GmgTimeUsageInput {
        fleet_id: "SYN-HAUL-793F".to_string(),
        oee_basis: OeeTimeBasis::CalendarTime,
        calendar_hours: Qty::new(720.0),
        available_hours: Qty::new(612.0),
        utilized_hours: Qty::new(520.0),
        productive_hours: Qty::new(468.0),
        performance_rate_factor: Qty::new(0.94),
        quality_factor: Qty::new(0.98),
    };
    let fleet = LoadHaulFleetConfig {
        fleet_id: "SYN-HAUL-793F".to_string(),
        num_trucks: 10,
        num_loaders: 1,
        mean_load_min: Qty::new(2.5),
        load_cv: Qty::new(0.25),
        mean_travel_min: Qty::new(22.5),
        travel_cv: Qty::new(0.25),
        payload_tonnes: Qty::new(220.0),
        shift_duration_min: Qty::new(600.0),
        warmup_min: Qty::new(60.0),
        num_shifts: 8,
        seed_root: 0x4841_554C_2026,
    };
    (gmg, fleet)
}

fn parse_haul_worksheet(
    doc: &TomlDoc,
) -> Result<(GmgTimeUsageInput, LoadHaulFleetConfig), Refusal> {
    let fleet_id = top_req_str(doc, "fleet_id")?.to_string();
    let oee_basis = match top_req_str(doc, "oee_basis")? {
        "calendar_time" => OeeTimeBasis::CalendarTime,
        "loading_time" => OeeTimeBasis::LoadingTime,
        "undeclared" => OeeTimeBasis::Undeclared,
        other => {
            return Err(invalid_input(format!(
                "unknown oee_basis '{other}' (expected calendar_time|loading_time|undeclared)"
            )));
        }
    };
    let gmg = GmgTimeUsageInput {
        fleet_id: fleet_id.clone(),
        oee_basis,
        calendar_hours: Qty::new(top_req_f64(doc, "calendar_hours")?),
        available_hours: Qty::new(top_req_f64(doc, "available_hours")?),
        utilized_hours: Qty::new(top_req_f64(doc, "utilized_hours")?),
        productive_hours: Qty::new(top_req_f64(doc, "productive_hours")?),
        performance_rate_factor: Qty::new(top_req_f64(doc, "performance_rate_factor")?),
        quality_factor: Qty::new(top_req_f64(doc, "quality_factor")?),
    };
    let num_trucks = usize::try_from(top_req_u64(doc, "num_trucks")?)
        .map_err(|_| invalid_input("num_trucks overflows usize"))?;
    let num_loaders = usize::try_from(top_req_u64(doc, "num_loaders")?)
        .map_err(|_| invalid_input("num_loaders overflows usize"))?;
    let num_shifts = usize::try_from(top_req_u64(doc, "num_shifts")?)
        .map_err(|_| invalid_input("num_shifts overflows usize"))?;
    if num_shifts > 128 {
        return Err(invalid_input(
            "num_shifts must be <= 128 for interactive CLI slices",
        ));
    }
    let fleet = LoadHaulFleetConfig {
        fleet_id,
        num_trucks,
        num_loaders,
        mean_load_min: Qty::new(top_req_f64(doc, "mean_load_min")?),
        load_cv: Qty::new(top_req_f64(doc, "load_cv")?),
        mean_travel_min: Qty::new(top_req_f64(doc, "mean_travel_min")?),
        travel_cv: Qty::new(top_req_f64(doc, "travel_cv")?),
        payload_tonnes: Qty::new(top_req_f64(doc, "payload_tonnes")?),
        shift_duration_min: Qty::new(top_req_f64(doc, "shift_duration_min")?),
        warmup_min: Qty::new(top_req_f64(doc, "warmup_min")?),
        num_shifts,
        seed_root: top_req_u64(doc, "seed_root")?,
    };
    Ok((gmg, fleet))
}

fn synthetic_ventilation(fleet_id: &str) -> VentilationNetworkInput {
    VentilationNetworkInput {
        network_id: format!("{fleet_id}-VENT-BRIDGE"),
        node_ids: vec!["SURF".into(), "IN-BTM".into(), "WEST".into(), "EAST".into()],
        branches: vec![
            AirwayBranch {
                branch_id: "MAIN-FAN".into(),
                from_node: "EAST".into(),
                to_node: "SURF".into(),
                resistance_atkinson: Qty::new(0.012),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(75.0),
                fan_curve: Some(FanCurve::PiecewiseLinear {
                    points: vec![
                        FanCurvePoint {
                            flow_m3_per_s: Qty::new(0.0),
                            pressure_pa: Qty::new(3000.0),
                        },
                        FanCurvePoint {
                            flow_m3_per_s: Qty::new(150.0),
                            pressure_pa: Qty::new(2100.0),
                        },
                        FanCurvePoint {
                            flow_m3_per_s: Qty::new(300.0),
                            pressure_pa: Qty::new(400.0),
                        },
                    ],
                }),
            },
            AirwayBranch {
                branch_id: "INTAKE".into(),
                from_node: "SURF".into(),
                to_node: "IN-BTM".into(),
                resistance_atkinson: Qty::new(0.014),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: None,
            },
            AirwayBranch {
                branch_id: "WEST-DRIFT".into(),
                from_node: "IN-BTM".into(),
                to_node: "WEST".into(),
                resistance_atkinson: Qty::new(0.045),
                regulator_resistance_atkinson: Qty::new(0.010),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: None,
            },
            AirwayBranch {
                branch_id: "EAST-DRIFT".into(),
                from_node: "IN-BTM".into(),
                to_node: "EAST".into(),
                resistance_atkinson: Qty::new(0.032),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: None,
            },
            AirwayBranch {
                branch_id: "CROSSCUT".into(),
                from_node: "WEST".into(),
                to_node: "EAST".into(),
                resistance_atkinson: Qty::new(0.080),
                regulator_resistance_atkinson: Qty::new(0.0),
                natural_vent_pressure_pa: Qty::new(0.0),
                fan_curve: None,
            },
        ],
        external_flows: Vec::<NodeExternalFlow>::new(),
    }
}

fn synthetic_depletion(fleet_id: &str) -> StopeDepletionInput {
    let x0 = 540_000.0;
    let y0 = 4_540_000.0;
    let z0 = 1_200.0;
    let planned = build_closed_box_solid(
        "PLANNED-ST-800",
        [Qty::new(x0), Qty::new(y0), Qty::new(z0)],
        [
            Qty::new(x0 + 20.0),
            Qty::new(y0 + 10.0),
            Qty::new(z0 + 30.0),
        ],
    );
    let as_built = build_closed_box_solid(
        "ASBUILT-ST-800",
        [Qty::new(x0 + 2.0), Qty::new(y0), Qty::new(z0)],
        [
            Qty::new(x0 + 22.0),
            Qty::new(y0 + 10.0),
            Qty::new(z0 + 30.0),
        ],
    );
    StopeDepletionInput {
        stope_id: format!("{fleet_id}-ST-800"),
        planned_stope: planned,
        asbuilt_cavity: as_built,
        ore_bank_density_t_per_bcm: Qty::new(2.75),
        ore_density_sigma_t_per_bcm: Qty::new(0.05),
        waste_bank_density_t_per_bcm: Qty::new(2.60),
        waste_density_sigma_t_per_bcm: Qty::new(0.05),
        swell_factor_lcm_per_bcm: Qty::new(1.35),
        swell_factor_sigma: Qty::new(0.03),
        grid_counts: [11, 2, 2],
        refinement_depth: 1,
    }
}

fn format_ventilation_json(v: &VentilationNetworkReport) -> String {
    let branches = v
        .branches
        .iter()
        .map(|b| {
            format!(
                "{{\"branch_id\":{},\"from_node\":{},\"to_node\":{},\"flow_m3_per_s\":{},\"friction_pressure_drop_pa\":{},\"fan_pressure_pa\":{},\"fan_air_power_kw\":{},\"self_resistance_sensitivity\":{}}}",
                js(&b.branch_id),
                js(&b.from_node),
                js(&b.to_node),
                fmt_f64(b.flow_m3_per_s.value()),
                fmt_f64(b.friction_pressure_drop_pa.value()),
                fmt_f64(b.fan_pressure_pa.value()),
                fmt_f64(b.fan_air_power_kw.value()),
                fmt_f64(b.self_resistance_sensitivity.value()),
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"network_id\":{},\"evidence_class\":\"modelled_uncalibrated\",\"synthetic_fixture\":true,\"node_count\":{},\"branch_count\":{},\"fundamental_cycle_count\":{},\"iterations\":{},\"co_content_watts\":{},\"max_kirchhoff_node_residual_m3_per_s\":{},\"max_kirchhoff_loop_residual_pa\":{},\"total_fan_air_power_kw\":{},\"execution_authorized\":{},\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{},\"digest_hex\":{},\"branches\":[{branches}]}}",
        js(&v.network_id),
        v.node_count,
        v.branch_count,
        v.fundamental_cycle_count,
        v.iterations,
        fmt_f64(v.co_content_watts.value()),
        fmt_f64(v.max_kirchhoff_node_residual_m3_per_s.value()),
        fmt_f64(v.max_kirchhoff_loop_residual_pa.value()),
        fmt_f64(v.total_fan_air_power_kw.value()),
        v.execution_authorized,
        v.geotechnical_signoff,
        v.regulatory_compliance_claim,
        js(&v.digest_hex),
    )
}

fn format_depletion_json(d: &StopeDepletionReport) -> String {
    format!(
        "{{\"stope_id\":{},\"evidence_class\":\"modelled_uncalibrated\",\"synthetic_fixture\":true,\"planned_volume_lo_m3\":{},\"planned_volume_m3\":{},\"planned_volume_hi_m3\":{},\"asbuilt_volume_lo_m3\":{},\"asbuilt_volume_m3\":{},\"asbuilt_volume_hi_m3\":{},\"mined_planned_lo_m3\":{},\"mined_planned_volume_m3\":{},\"mined_planned_hi_m3\":{},\"overbreak_dilution_lo_m3\":{},\"overbreak_dilution_volume_m3\":{},\"overbreak_dilution_hi_m3\":{},\"underbreak_ore_loss_lo_m3\":{},\"underbreak_ore_loss_volume_m3\":{},\"underbreak_ore_loss_hi_m3\":{},\"overbreak_dilution_fraction\":{},\"stope_recovery_fraction\":{},\"mined_ore_dry_tonnes\":{},\"overbreak_waste_dry_tonnes\":{},\"total_broken_dry_tonnes\":{},\"total_broken_dry_tonnes_sigma\":{},\"loose_bulked_volume_lcm\":{},\"loose_dry_density_t_per_lcm\":{},\"mass_conservation_rel_residual\":{},\"reserve_disclosure_claim\":{},\"execution_authorized\":{},\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{},\"digest_hex\":{}}}",
        js(&d.stope_id),
        fmt_f64(d.planned_volume.lo_m3.value()),
        fmt_f64(d.planned_volume.nominal_m3.value()),
        fmt_f64(d.planned_volume.hi_m3.value()),
        fmt_f64(d.asbuilt_volume.lo_m3.value()),
        fmt_f64(d.asbuilt_volume.nominal_m3.value()),
        fmt_f64(d.asbuilt_volume.hi_m3.value()),
        fmt_f64(d.mined_planned_volume.lo_m3.value()),
        fmt_f64(d.mined_planned_volume.nominal_m3.value()),
        fmt_f64(d.mined_planned_volume.hi_m3.value()),
        fmt_f64(d.overbreak_dilution_volume.lo_m3.value()),
        fmt_f64(d.overbreak_dilution_volume.nominal_m3.value()),
        fmt_f64(d.overbreak_dilution_volume.hi_m3.value()),
        fmt_f64(d.underbreak_ore_loss_volume.lo_m3.value()),
        fmt_f64(d.underbreak_ore_loss_volume.nominal_m3.value()),
        fmt_f64(d.underbreak_ore_loss_volume.hi_m3.value()),
        fmt_f64(d.overbreak_dilution_fraction.value()),
        fmt_f64(d.stope_recovery_fraction.value()),
        fmt_f64(d.mined_ore_dry_tonnes.value()),
        fmt_f64(d.overbreak_waste_dry_tonnes.value()),
        fmt_f64(d.total_broken_dry_tonnes.value()),
        fmt_f64(d.total_broken_dry_tonnes_sigma.value()),
        fmt_f64(d.loose_bulked_volume_lcm.value()),
        fmt_f64(d.loose_dry_density_t_per_lcm.value()),
        fmt_f64(d.mass_conservation_rel_residual.value()),
        d.reserve_disclosure_claim,
        d.execution_authorized,
        d.geotechnical_signoff,
        d.regulatory_compliance_claim,
        js(&d.digest_hex),
    )
}

pub(super) fn execute_haul(opts: &OpsHaulOptions, root: &Path) -> Envelope {
    if matches!(opts.input, SliceInput::Worksheet(_))
        && (opts.include_ventilation || opts.include_depletion)
    {
        let mut env = Envelope::refused(
            HAUL_VERB,
            invalid_input(
                "ops haul --ventilation and --depletion require --synthetic (never silently substitute synthetic fixtures into a worksheet run)",
            ),
            default_next_actions(),
        );
        env.no_claim = Some(NO_CLAIM_OPS);
        return env;
    }
    let (mode, source_json, gmg_in, fleet_in) = match &opts.input {
        SliceInput::Synthetic => {
            let (g, f) = synthetic_haul();
            ("synthetic", "null".to_string(), g, f)
        }
        SliceInput::Worksheet(path) => {
            match load_worksheet(root, path, "ops haul worksheet", HAUL_SCHEMA)
                .and_then(|(doc, src)| parse_haul_worksheet(&doc).map(|(g, f)| (src, g, f)))
            {
                Ok((src, g, f)) => ("worksheet", src, g, f),
                Err(r) => return Envelope::refused(HAUL_VERB, r, default_next_actions()),
            }
        }
    };

    let gmg = match evaluate_gmg_time_usage(&gmg_in) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(HAUL_VERB, r, default_next_actions()),
    };
    let bounds = match evaluate_fleet_queue_bounds(&fleet_in) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(HAUL_VERB, r, default_next_actions()),
    };
    let des = match run_load_and_haul_des(&fleet_in) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(HAUL_VERB, r, default_next_actions()),
    };
    let vent = if opts.include_ventilation {
        match solve_ventilation_network(&synthetic_ventilation(&gmg.fleet_id)) {
            Ok(v) => Some(v),
            Err(r) => return Envelope::refused(HAUL_VERB, r, default_next_actions()),
        }
    } else {
        None
    };
    let dep = if opts.include_depletion {
        match evaluate_stope_solid_depletion(&synthetic_depletion(&gmg.fleet_id)) {
            Ok(d) => Some(d),
            Err(r) => return Envelope::refused(HAUL_VERB, r, default_next_actions()),
        }
    } else {
        None
    };

    let mut extra_json = String::new();
    if let Some(v) = &vent {
        let _ = write!(
            extra_json,
            ",\"ventilation\":{}",
            format_ventilation_json(v)
        );
    }
    if let Some(d) = &dep {
        let _ = write!(extra_json, ",\"depletion\":{}", format_depletion_json(d));
    }
    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"gmg_time_usage\":{{\"fleet_id\":{},\"availability\":{},\"use_of_availability\":{},\"asset_utilization_of_calendar\":{},\"effective_utilization_of_calendar\":{},\"calendar_oee\":{}}},\"queue_bounds\":{{\"match_factor\":{},\"deterministic_loads_per_hour\":{},\"deterministic_shift_tonnes\":{},\"finite_source_loader_utilization\":{},\"finite_source_loads_per_hour\":{},\"finite_source_mean_queue_min\":{},\"finite_source_shift_tonnes\":{}}},\"des\":{{\"num_shifts\":{},\"scored_loads\":{},\"des_loads_per_hour\":{},\"des_mean_queue_min\":{},\"shift_tonnes_p10\":{},\"shift_tonnes_p50\":{},\"shift_tonnes_p90\":{},\"shift_tonnes_mean\":{},\"evidence_class\":{},\"digest_hex\":{}}}{extra_json}}}",
        js(HAUL_SCHEMA),
        js(mode),
        js(&gmg.fleet_id),
        fmt_f64(gmg.availability.value()),
        fmt_f64(gmg.use_of_availability.value()),
        fmt_f64(gmg.asset_utilization_of_calendar.value()),
        fmt_f64(gmg.effective_utilization_of_calendar.value()),
        fmt_f64(gmg.calendar_oee.value()),
        fmt_f64(bounds.match_factor.value()),
        fmt_f64(bounds.deterministic_loads_per_hour.value()),
        fmt_f64(bounds.deterministic_shift_tonnes.value()),
        fmt_f64(bounds.finite_source_loader_utilization.value()),
        fmt_f64(bounds.finite_source_loads_per_hour.value()),
        fmt_f64(bounds.finite_source_mean_queue_min.value()),
        fmt_f64(bounds.finite_source_shift_tonnes.value()),
        des.num_shifts,
        des.scored_loads,
        fmt_f64(des.des_loads_per_hour.value()),
        fmt_f64(des.des_mean_queue_min.value()),
        fmt_f64(des.shift_tonnes_p10.value()),
        fmt_f64(des.shift_tonnes_p50.value()),
        fmt_f64(des.shift_tonnes_p90.value()),
        fmt_f64(des.shift_tonnes_mean.value()),
        js(evidence_class_str(des.evidence_class)),
        js(&des.digest_hex),
    );
    let mut md = format!(
        "# Headframe Load & Haul (`{}`)\n\n- Mode: `{mode}`\n- Calendar OEE: `{}`\n- Match factor: `{}` | Finite-source shift tonnes: `{}`\n- DES shift tonnes p10/p50/p90: `{}` / `{}` / `{}` (digest `{}`)\n",
        gmg.fleet_id,
        fmt_f64(gmg.calendar_oee.value()),
        fmt_f64(bounds.match_factor.value()),
        fmt_f64(bounds.finite_source_shift_tonnes.value()),
        fmt_f64(des.shift_tonnes_p10.value()),
        fmt_f64(des.shift_tonnes_p50.value()),
        fmt_f64(des.shift_tonnes_p90.value()),
        des.digest_hex,
    );
    if let Some(v) = &vent {
        let _ = writeln!(
            md,
            "- Atkinson ventilation (`{}`): `{} kW` fan air power, max node residual `{}` m³/s, max loop residual `{}` Pa (digest `{}`)",
            v.network_id,
            fmt_f64(v.total_fan_air_power_kw.value()),
            fmt_f64(v.max_kirchhoff_node_residual_m3_per_s.value()),
            fmt_f64(v.max_kirchhoff_loop_residual_pa.value()),
            v.digest_hex,
        );
    }
    if let Some(d) = &dep {
        let _ = writeln!(
            md,
            "- 3D LiDAR/CMS volcert depletion (`{}`): mined `{}` m³, overbreak `{}` m³, underbreak `{}` m³, broken dry `{}` t (mass rel residual `{}`, digest `{}`)",
            d.stope_id,
            fmt_f64(d.mined_planned_volume.nominal_m3.value()),
            fmt_f64(d.overbreak_dilution_volume.nominal_m3.value()),
            fmt_f64(d.underbreak_ore_loss_volume.nominal_m3.value()),
            fmt_f64(d.total_broken_dry_tonnes.value()),
            fmt_f64(d.mass_conservation_rel_residual.value()),
            d.digest_hex,
        );
    }
    let _ = writeln!(md, "\n{NO_CLAIM_OPS}");
    let mut env = Envelope::ok(HAUL_VERB, payload, default_next_actions());
    env.certificate = Some(des.digest_hex);
    env.no_claim = Some(NO_CLAIM_OPS);
    env.rendered_markdown = Some(md);
    env
}

struct BlastInputs {
    kuz_ram: KuzRamInput,
    x_max_mm: f64,
    undulation_b: f64,
    eval_sizes_mm: Vec<f64>,
    site_law: PpvSiteLawInput,
    receptor_id: String,
    policy_label: String,
    receptor_distance_m: f64,
    ppv_limit_mm_per_s: f64,
    upper_quantile_z: f64,
}

fn synthetic_blast() -> BlastInputs {
    BlastInputs {
        kuz_ram: KuzRamInput {
            domain_id: "SYN-SILICIFIED-01".to_string(),
            rock_factor_a: Qty::new(7.0),
            powder_factor_kg_per_m3: Qty::new(0.68),
            charge_mass_kg: Qty::new(320.0),
            rws_anfo_100: Qty::new(100.0),
            burden_m: Qty::new(5.5),
            spacing_m: Qty::new(6.5),
            hole_diameter_mm: Qty::new(229.0),
            drilling_accuracy_sd_m: Qty::new(0.25),
            charge_length_m: Qty::new(9.0),
            bench_height_m: Qty::new(12.0),
            staggered_pattern: true,
            domain_calibrated: false,
        },
        x_max_mm: 900.0,
        undulation_b: 2.4,
        eval_sizes_mm: vec![25.0, 50.0, 100.0, 200.0, 400.0],
        site_law: PpvSiteLawInput {
            monitor_id: "SYN-GEO-01".to_string(),
            observations: vec![
                PpvObservation {
                    blast_id: "B-001".to_string(),
                    distance_m: Qty::new(120.0),
                    charge_per_delay_kg: Qty::new(250.0),
                    ppv_mm_per_s: Qty::new(42.0),
                },
                PpvObservation {
                    blast_id: "B-002".to_string(),
                    distance_m: Qty::new(220.0),
                    charge_per_delay_kg: Qty::new(250.0),
                    ppv_mm_per_s: Qty::new(16.5),
                },
                PpvObservation {
                    blast_id: "B-003".to_string(),
                    distance_m: Qty::new(380.0),
                    charge_per_delay_kg: Qty::new(250.0),
                    ppv_mm_per_s: Qty::new(6.8),
                },
                PpvObservation {
                    blast_id: "B-004".to_string(),
                    distance_m: Qty::new(540.0),
                    charge_per_delay_kg: Qty::new(300.0),
                    ppv_mm_per_s: Qty::new(4.3),
                },
            ],
        },
        receptor_id: "SYN-REC-PITCREST".to_string(),
        policy_label: "USBM-RI8507-ILLUSTRATIVE".to_string(),
        receptor_distance_m: 350.0,
        ppv_limit_mm_per_s: 12.5,
        upper_quantile_z: 1.64485,
    }
}

fn parse_blast_worksheet(doc: &TomlDoc) -> Result<BlastInputs, Refusal> {
    let mut observations = Vec::new();
    for row in doc.rows_of("ppv_obs") {
        observations.push(PpvObservation {
            blast_id: row_req_str(row, "blast_id")?.to_string(),
            distance_m: Qty::new(row_req_f64(row, "distance_m")?),
            charge_per_delay_kg: Qty::new(row_req_f64(row, "charge_per_delay_kg")?),
            ppv_mm_per_s: Qty::new(row_req_f64(row, "ppv_mm_per_s")?),
        });
    }
    Ok(BlastInputs {
        kuz_ram: KuzRamInput {
            domain_id: top_req_str(doc, "domain_id")?.to_string(),
            rock_factor_a: Qty::new(top_req_f64(doc, "rock_factor_a")?),
            powder_factor_kg_per_m3: Qty::new(top_req_f64(doc, "powder_factor_kg_per_m3")?),
            charge_mass_kg: Qty::new(top_req_f64(doc, "charge_mass_kg")?),
            rws_anfo_100: Qty::new(top_req_f64(doc, "rws_anfo_100")?),
            burden_m: Qty::new(top_req_f64(doc, "burden_m")?),
            spacing_m: Qty::new(top_req_f64(doc, "spacing_m")?),
            hole_diameter_mm: Qty::new(top_req_f64(doc, "hole_diameter_mm")?),
            drilling_accuracy_sd_m: Qty::new(top_req_f64(doc, "drilling_accuracy_sd_m")?),
            charge_length_m: Qty::new(top_req_f64(doc, "charge_length_m")?),
            bench_height_m: Qty::new(top_req_f64(doc, "bench_height_m")?),
            staggered_pattern: top_req_bool(doc, "staggered_pattern")?,
            domain_calibrated: top_req_bool(doc, "domain_calibrated")?,
        },
        x_max_mm: top_req_f64(doc, "x_max_mm")?,
        undulation_b: top_req_f64(doc, "undulation_b")?,
        eval_sizes_mm: parse_f64_csv(top_req_str(doc, "eval_sizes_mm_csv")?, "eval_sizes_mm_csv")?,
        site_law: PpvSiteLawInput {
            monitor_id: top_req_str(doc, "monitor_id")?.to_string(),
            observations,
        },
        receptor_id: top_req_str(doc, "receptor_id")?.to_string(),
        policy_label: top_opt_str(doc, "policy_standard_label")?
            .unwrap_or("DECLARED-SITE-LIMIT")
            .to_string(),
        receptor_distance_m: top_req_f64(doc, "receptor_distance_m")?,
        ppv_limit_mm_per_s: top_req_f64(doc, "ppv_limit_mm_per_s")?,
        upper_quantile_z: top_req_f64(doc, "upper_quantile_z")?,
    })
}

fn synthetic_blast_movement(domain_id: &str) -> BlastMovementValueInput {
    BlastMovementValueInput {
        blast_id: format!("{domain_id}-BMM-01"),
        ore_width_m: Qty::new(15.0),
        strike_length_m: Qty::new(60.0),
        bench_height_m: Qty::new(12.0),
        dry_density_t_per_m3: Qty::new(2.70),
        horizontal_movement_m: Qty::new(3.0),
        ore_grade_gpt: Qty::new(2.8),
        waste_grade_gpt: Qty::new(0.15),
        metallurgical_recovery: Qty::new(0.88),
        metal_price_usd_per_oz: Qty::new(2400.0),
        processing_cost_usd_per_t: Qty::new(28.0),
        shift_recoverable_fraction: Qty::new(0.70),
        monitoring_cost_usd: Qty::new(6_500.0),
    }
}

fn synthetic_blast_mwd(domain_id: &str) -> (MwdHardnessInput, DevelopmentRoundInput) {
    let hardness = MwdHardnessInput {
        blasthole_id: format!("{domain_id}-BH-014"),
        rig_id: "RIG-PV271-02".to_string(),
        bit_type: "TRICONE-229MM".to_string(),
        bit_diameter_mm: Qty::new(229.0),
        pulldown_force_kn: Qty::new(240.0),
        rotary_rpm: Qty::new(85.0),
        rotary_torque_knm: Qty::new(12.5),
        penetration_rate_m_per_min: Qty::new(0.55),
        sed_to_ucs_slope: Qty::new(0.35),
        rig_bit_bias_mpa: Qty::new(-4.5),
        card_calibrated: false,
    };
    let round = DevelopmentRoundInput {
        heading_id: format!("{domain_id}-HDG-420"),
        round_id: "RND-2026-108".to_string(),
        drilled_hole_depth_m: Qty::new(4.2),
        surveyed_advance_m: Qty::new(3.95),
        design_profile_area_m2: Qty::new(25.0),
        scanned_profile_area_m2: Qty::new(27.0),
        max_allowed_overbreak_fraction: Qty::new(0.10),
    };
    (hardness, round)
}

pub(super) fn execute_blast(opts: &OpsBlastOptions, root: &Path) -> Envelope {
    if matches!(opts.input, SliceInput::Worksheet(_)) && (opts.include_movement || opts.include_mwd)
    {
        let mut env = Envelope::refused(
            BLAST_VERB,
            invalid_input(
                "ops blast --movement and --mwd require --synthetic (never silently substitute synthetic fixtures into a worksheet run)",
            ),
            default_next_actions(),
        );
        env.no_claim = Some(NO_CLAIM_OPS);
        return env;
    }
    let (mode, source_json, bi) = match &opts.input {
        SliceInput::Synthetic => ("synthetic", "null".to_string(), synthetic_blast()),
        SliceInput::Worksheet(path) => {
            match load_worksheet(root, path, "ops blast worksheet", BLAST_SCHEMA)
                .and_then(|(doc, src)| parse_blast_worksheet(&doc).map(|b| (src, b)))
            {
                Ok((src, b)) => ("worksheet", src, b),
                Err(r) => return Envelope::refused(BLAST_VERB, r, default_next_actions()),
            }
        }
    };

    let kr = match evaluate_kuz_ram(&bi.kuz_ram) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(BLAST_VERB, r, default_next_actions()),
    };
    let sw = match evaluate_swebrec(&SwebrecInput {
        domain_id: bi.kuz_ram.domain_id.clone(),
        x50_mm: kr.x50_mm,
        x_max_mm: Qty::new(bi.x_max_mm),
        undulation_b: Qty::new(bi.undulation_b),
        eval_sizes_mm: bi.eval_sizes_mm.into_iter().map(Qty::new).collect(),
        domain_calibrated: bi.kuz_ram.domain_calibrated,
    }) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(BLAST_VERB, r, default_next_actions()),
    };
    let law = match fit_ppv_site_law(&bi.site_law) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(BLAST_VERB, r, default_next_actions()),
    };
    let charge = match evaluate_charge_delay_limit(&ChargeLimitInput {
        receptor_id: bi.receptor_id,
        policy_standard_label: bi.policy_label,
        distance_m: Qty::new(bi.receptor_distance_m),
        ppv_limit_mm_per_s: Qty::new(bi.ppv_limit_mm_per_s),
        site_law: law.clone(),
        upper_quantile_z: Qty::new(bi.upper_quantile_z),
    }) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(BLAST_VERB, r, default_next_actions()),
    };
    let mov = if opts.include_movement {
        match evaluate_gb18_blast_movement_value(&synthetic_blast_movement(&kr.domain_id)) {
            Ok(r) => Some(r),
            Err(r) => return Envelope::refused(BLAST_VERB, r, default_next_actions()),
        }
    } else {
        None
    };
    let mwd = if opts.include_mwd {
        let (h_in, r_in) = synthetic_blast_mwd(&kr.domain_id);
        let h = match evaluate_mwd_hardness_proxy(&h_in) {
            Ok(v) => v,
            Err(r) => return Envelope::refused(BLAST_VERB, r, default_next_actions()),
        };
        let d = match evaluate_development_round(&r_in) {
            Ok(v) => v,
            Err(r) => return Envelope::refused(BLAST_VERB, r, default_next_actions()),
        };
        Some((h, d))
    } else {
        None
    };

    let curve_json = sw
        .passing_curve
        .iter()
        .map(|&(sz, p)| {
            format!(
                "{{\"size_mm\":{},\"fraction_passing\":{}}}",
                fmt_f64(sz.value()),
                fmt_f64(p.value())
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mov_json = match &mov {
        Some(m) => format!(
            "{{\"blast_id\":{},\"synthetic_fixture\":true,\"evidence_class\":\"modelled_uncalibrated\",\"ore_zone_tonnes\":{},\"misallocated_tonnes_per_side\":{},\"movement_to_width_ratio\":{},\"lost_ore_contained_oz\":{},\"ore_loss_net_usd\":{},\"waste_dilution_net_usd\":{},\"total_unshifted_leak_usd\":{},\"shift_recoverable_value_usd\":{},\"irrecoverable_mixing_loss_usd\":{},\"net_bmm_value_usd\":{},\"bmm_roi_multiple\":{},\"reserve_disclosure_claim\":false,\"execution_authorized\":{},\"geotechnical_signoff\":false,\"regulatory_compliance_claim\":{},\"digest_hex\":{}}}",
            js(&m.blast_id),
            fmt_f64(m.ore_zone_tonnes.value()),
            fmt_f64(m.misallocated_tonnes_per_side.value()),
            fmt_f64(m.movement_to_width_ratio.value()),
            fmt_f64(m.lost_ore_contained_oz.value()),
            fmt_f64(m.ore_loss_net_usd.value()),
            fmt_f64(m.waste_dilution_net_usd.value()),
            fmt_f64(m.total_unshifted_leak_usd.value()),
            fmt_f64(m.shift_recoverable_value_usd.value()),
            fmt_f64(m.irrecoverable_mixing_loss_usd.value()),
            fmt_f64(m.net_bmm_value_usd.value()),
            fmt_f64(m.bmm_roi_multiple.value()),
            m.execution_authorized,
            m.regulatory_compliance_claim,
            js(&m.digest_hex),
        ),
        None => "null".to_string(),
    };
    let mwd_json = match &mwd {
        Some((h, d)) => format!(
            "{{\"synthetic_fixture\":true,\"hardness_proxy\":{{\"blasthole_id\":{},\"rig_id\":{},\"bit_type\":{},\"bit_area_m2\":{},\"thrust_sed_mpa\":{},\"rotary_sed_mpa\":{},\"total_sed_mpa\":{},\"ucs_proxy_mpa\":{},\"evidence_class\":{},\"reserve_disclosure_claim\":false,\"execution_authorized\":{},\"geotechnical_signoff\":false,\"regulatory_compliance_claim\":{}}},\"development_round\":{{\"heading_id\":{},\"round_id\":{},\"pull_fraction\":{},\"profile_deviation_fraction\":{},\"overbreak_exceeds_policy\":{},\"reserve_disclosure_claim\":false,\"execution_authorized\":{},\"geotechnical_signoff\":false,\"regulatory_compliance_claim\":{}}}}}",
            js(&h.blasthole_id),
            js(&h.rig_id),
            js(&h.bit_type),
            fmt_f64(h.bit_area_m2.value()),
            fmt_f64(h.thrust_sed_mpa.value()),
            fmt_f64(h.rotary_sed_mpa.value()),
            fmt_f64(h.total_sed_mpa.value()),
            fmt_f64(h.ucs_proxy_mpa.value()),
            js(evidence_class_str(h.evidence_class)),
            h.execution_authorized,
            h.regulatory_compliance_claim,
            js(&d.heading_id),
            js(&d.round_id),
            fmt_f64(d.pull_fraction.value()),
            fmt_f64(d.profile_deviation_fraction.value()),
            d.overbreak_exceeds_policy,
            d.execution_authorized,
            d.regulatory_compliance_claim,
        ),
        None => "null".to_string(),
    };
    let payload = format!(
        "{{\"schema\":{},{},\"mode\":{},\"source\":{source_json},\"kuz_ram\":{{\"domain_id\":{},\"x50_cm\":{},\"x50_mm\":{},\"uniformity_index_n\":{},\"evidence_class\":{},\"digest_hex\":{}}},\"swebrec\":{{\"p20_mm\":{},\"p50_mm\":{},\"p80_mm\":{},\"passing_curve\":[{curve_json}],\"digest_hex\":{}}},\"ppv_site_law\":{{\"monitor_id\":{},\"sample_count\":{},\"site_constant_k\":{},\"attenuation_beta\":{},\"log_residual_sd\":{},\"r_squared_log\":{}}},\"charge_limit\":{{\"receptor_id\":{},\"policy_standard_label\":{},\"max_charge_per_delay_kg\":{},\"predicted_median_ppv_mm_per_s\":{},\"predicted_upper_ppv_mm_per_s\":{}}},\"movement\":{mov_json},\"mwd\":{mwd_json}}}",
        js(BLAST_SCHEMA),
        crate::authority_fields_json(),
        js(mode),
        js(&kr.domain_id),
        fmt_f64(kr.x50_cm.value()),
        fmt_f64(kr.x50_mm.value()),
        fmt_f64(kr.uniformity_index_n.value()),
        js(evidence_class_str(kr.evidence_class)),
        js(&kr.digest_hex),
        fmt_f64(sw.p20_mm.value()),
        fmt_f64(sw.p50_mm.value()),
        fmt_f64(sw.p80_mm.value()),
        js(&sw.digest_hex),
        js(&law.monitor_id),
        law.sample_count,
        fmt_f64(law.site_constant_k.value()),
        fmt_f64(law.attenuation_beta.value()),
        fmt_f64(law.log_residual_sd.value()),
        fmt_f64(law.r_squared_log.value()),
        js(&charge.receptor_id),
        js(&charge.policy_standard_label),
        fmt_f64(charge.max_charge_per_delay_kg.value()),
        fmt_f64(charge.predicted_median_ppv_at_max_charge_mm_per_s.value()),
        fmt_f64(charge.predicted_upper_ppv_at_max_charge_mm_per_s.value()),
    );
    let mut md = format!(
        "# Drill & Blast Fragmentation / PPV (`{}`)\n\n- Mode: `{mode}`\n- Kuz-Ram `x50`: `{} mm` (`n = {}`)\n- Swebrec P20/P50/P80: `{}` / `{}` / `{} mm`\n- PPV receptor `{}` max charge/delay: `{} kg` (digest `{}`)\n",
        kr.domain_id,
        fmt_f64(kr.x50_mm.value()),
        fmt_f64(kr.uniformity_index_n.value()),
        fmt_f64(sw.p20_mm.value()),
        fmt_f64(sw.p50_mm.value()),
        fmt_f64(sw.p80_mm.value()),
        charge.receptor_id,
        fmt_f64(charge.max_charge_per_delay_kg.value()),
        kr.digest_hex,
    );
    if let Some(m) = &mov {
        let _ = writeln!(
            md,
            "- GB-18 blast movement (`{}`): shift-recoverable `${}`, net BMM value `${}`, ROI `{}x` (digest `{}`)",
            m.blast_id,
            fmt_f64(m.shift_recoverable_value_usd.value()),
            fmt_f64(m.net_bmm_value_usd.value()),
            fmt_f64(m.bmm_roi_multiple.value()),
            m.digest_hex,
        );
    }
    if let Some((h, d)) = &mwd {
        let _ = writeln!(
            md,
            "- MWD hardness (`{}`): SED `{} MPa` -> UCS proxy `{} MPa` | UG round `{}` pull `{}` / dev `{}`",
            h.blasthole_id,
            fmt_f64(h.total_sed_mpa.value()),
            fmt_f64(h.ucs_proxy_mpa.value()),
            d.round_id,
            fmt_f64(d.pull_fraction.value()),
            fmt_f64(d.profile_deviation_fraction.value()),
        );
    }
    let _ = writeln!(md, "\n{NO_CLAIM_OPS}");
    let mut env = Envelope::ok(BLAST_VERB, payload, default_next_actions());
    env.certificate = Some(kr.digest_hex);
    env.no_claim = Some(NO_CLAIM_OPS);
    env.rendered_markdown = Some(md);
    env
}

fn synthetic_plan() -> (FourCornersInput, PuebloViejoCostInput, StochasticLomInput) {
    let roaster = FourCornersInput {
        block_id: "SYN-CARLIN-BLK-01".to_string(),
        grade_opt: Qty::new(0.145),
        arsenic_ppm: Qty::new(420.0),
    };
    let pv = PuebloViejoCostInput {
        parcel_id: "SYN-PV-PARCEL-01".to_string(),
        total_sulfur_value: Qty::new(0.0904),
        sulfur_basis: SulfurBasis::MassFraction,
        power_price_usd_per_kwh: Qty::new(0.07912),
        ore_mining_cost_usd_per_t: Qty::new(3.20),
        waste_mining_cost_usd_per_t: Qty::new(3.68),
        ore_tsf_sustaining_usd_per_t: Qty::new(5.96),
        waste_tsf_sustaining_usd_per_t: Qty::new(2.25),
    };
    let lom = StochasticLomInput {
        study_id: "SYN-LOM-VSS-01".to_string(),
        discount_rate: Qty::new(0.08),
        reconciliation_calibrated: false,
        candidate_plans: vec![
            CandidateLomPlan {
                plan_id: "DET-MEAN".to_string(),
                is_deterministic_mean_plan: true,
                realization_period_cashflows_usd: vec![
                    vec![Qty::new(100.0e6), Qty::new(95.0e6), Qty::new(80.0e6)],
                    vec![Qty::new(70.0e6), Qty::new(65.0e6), Qty::new(55.0e6)],
                    vec![Qty::new(115.0e6), Qty::new(105.0e6), Qty::new(90.0e6)],
                    vec![Qty::new(62.0e6), Qty::new(58.0e6), Qty::new(50.0e6)],
                ],
            },
            CandidateLomPlan {
                plan_id: "STOCH-ROBUST".to_string(),
                is_deterministic_mean_plan: false,
                realization_period_cashflows_usd: vec![
                    vec![Qty::new(102.0e6), Qty::new(98.0e6), Qty::new(86.0e6)],
                    vec![Qty::new(84.0e6), Qty::new(80.0e6), Qty::new(70.0e6)],
                    vec![Qty::new(112.0e6), Qty::new(106.0e6), Qty::new(94.0e6)],
                    vec![Qty::new(78.0e6), Qty::new(74.0e6), Qty::new(65.0e6)],
                ],
            },
        ],
    };
    (roaster, pv, lom)
}

fn parse_plan_worksheet(
    doc: &TomlDoc,
) -> Result<
    (
        FourCornersInput,
        PuebloViejoCostInput,
        Option<StochasticLomInput>,
    ),
    Refusal,
> {
    let roaster = FourCornersInput {
        block_id: top_req_str(doc, "block_id")?.to_string(),
        grade_opt: Qty::new(top_req_f64(doc, "grade_opt")?),
        arsenic_ppm: Qty::new(top_req_f64(doc, "arsenic_ppm")?),
    };
    let sulfur_basis = match top_req_str(doc, "sulfur_basis")? {
        "mass_fraction" => SulfurBasis::MassFraction,
        "weight_percent" => SulfurBasis::WeightPercent,
        other => {
            return Err(invalid_input(format!(
                "unknown sulfur_basis '{other}' (expected mass_fraction|weight_percent)"
            )));
        }
    };
    let pv = PuebloViejoCostInput {
        parcel_id: top_req_str(doc, "parcel_id")?.to_string(),
        total_sulfur_value: Qty::new(top_req_f64(doc, "total_sulfur_value")?),
        sulfur_basis,
        power_price_usd_per_kwh: Qty::new(top_req_f64(doc, "power_price_usd_per_kwh")?),
        ore_mining_cost_usd_per_t: Qty::new(top_req_f64(doc, "ore_mining_cost_usd_per_t")?),
        waste_mining_cost_usd_per_t: Qty::new(top_req_f64(doc, "waste_mining_cost_usd_per_t")?),
        ore_tsf_sustaining_usd_per_t: Qty::new(top_req_f64(doc, "ore_tsf_sustaining_usd_per_t")?),
        waste_tsf_sustaining_usd_per_t: Qty::new(top_req_f64(
            doc,
            "waste_tsf_sustaining_usd_per_t",
        )?),
    };
    let plan_rows: Vec<_> = doc.rows_of("candidate_plan").collect();
    if plan_rows.is_empty() {
        return Ok((roaster, pv, None));
    }
    if top_req_bool(doc, "reconciliation_calibrated")? {
        return Err(Refusal::new(
            fmine_evidence::RefusalCode::CalibrationRequired205,
            "plan worksheets carry no reconciliation evidence. Set reconciliation_calibrated = \"false\" for a descriptive comparison",
        ));
    }
    let mut plans = Vec::with_capacity(plan_rows.len());
    for row in plan_rows {
        let raw_cf = row_req_str(row, "realizations_semicolon_csv")?;
        let mut mat = Vec::new();
        for (i, seg) in raw_cf.split(';').enumerate() {
            if seg.trim().is_empty() {
                return Err(invalid_input(format!(
                    "empty realization {i} in candidate plan at line {}",
                    row.line
                )));
            }
            mat.push(
                parse_f64_csv(seg, "realizations_semicolon_csv")?
                    .into_iter()
                    .map(Qty::new)
                    .collect(),
            );
        }
        plans.push(CandidateLomPlan {
            plan_id: row_req_str(row, "plan_id")?.to_string(),
            is_deterministic_mean_plan: row_req_bool(row, "is_deterministic_mean_plan")?,
            realization_period_cashflows_usd: mat,
        });
    }
    Ok((
        roaster,
        pv,
        Some(StochasticLomInput {
            study_id: top_req_str(doc, "study_id")?.to_string(),
            discount_rate: Qty::new(top_req_f64(doc, "discount_rate")?),
            reconciliation_calibrated: false,
            candidate_plans: plans,
        }),
    ))
}

pub(super) fn execute_plan(input: &SliceInput, root: &Path) -> Envelope {
    let (mode, source_json, roaster_in, pv_in, lom_in) = match input {
        SliceInput::Synthetic => {
            let (r, p, l) = synthetic_plan();
            ("synthetic", "null".to_string(), r, p, Some(l))
        }
        SliceInput::Worksheet(path) => {
            match load_worksheet(root, path, "plan refractory worksheet", PLAN_SCHEMA)
                .and_then(|(doc, src)| parse_plan_worksheet(&doc).map(|(r, p, l)| (src, r, p, l)))
            {
                Ok((src, r, p, l)) => ("worksheet", src, r, p, l),
                Err(r) => return Envelope::refused(PLAN_VERB, r, default_next_actions()),
            }
        }
    };

    let roaster = match evaluate_four_corners_roaster(&roaster_in) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(PLAN_VERB, r, default_next_actions()),
    };
    let pv = match evaluate_pueblo_viejo_float_pox_cost(&pv_in) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(PLAN_VERB, r, default_next_actions()),
    };
    let lom = match lom_in {
        Some(ref l) => match evaluate_stochastic_lom(l) {
            Ok(r) => Some(r),
            Err(r) => return Envelope::refused(PLAN_VERB, r, default_next_actions()),
        },
        None => None,
    };

    let lom_json = match &lom {
        Some(l) => format!(
            "{{\"study_id\":{},\"realization_count\":{},\"comparison_scope\":\"in_sample_descriptive\",\"pairing\":\"by_row_position\",\"deterministic_plan_id\":{},\"best_stochastic_plan_id\":{},\"eev_usd\":{},\"rp_usd\":{},\"ws_usd\":{},\"vss_mean_usd\":{},\"vss_ci95_low_usd\":{},\"vss_ci95_high_usd\":{},\"evpi_mean_usd\":{},\"vss_statistically_positive_95\":{},\"evidence_class\":{},\"digest_hex\":{}}}",
            js(&l.study_id),
            l.realization_count,
            js(&l.deterministic_plan_id),
            js(&l.best_stochastic_plan_id),
            fmt_f64(l.eev_usd.value()),
            fmt_f64(l.rp_usd.value()),
            fmt_f64(l.ws_usd.value()),
            fmt_f64(l.vss.mean_usd.value()),
            fmt_f64(l.vss.ci95_low_usd.value()),
            fmt_f64(l.vss.ci95_high_usd.value()),
            fmt_f64(l.evpi.mean_usd.value()),
            l.vss_statistically_positive_95,
            js(evidence_class_str(l.evidence_class)),
            js(&l.digest_hex),
        ),
        None => "null".to_string(),
    };
    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"four_corners_roaster\":{{\"block_id\":{},\"tail_grade_opt\":{},\"recovered_grade_opt\":{},\"recovered_grade_gpt\":{},\"recovery_fraction\":{}}},\"pueblo_viejo_float_pox\":{{\"parcel_id\":{},\"sulfur_mass_fraction\":{},\"plant_variable_cost_usd_per_t\":{},\"specific_power_kwh_per_t\":{},\"power_variable_cost_usd_per_t\":{},\"total_float_pox_variable_cost_usd_per_t\":{},\"incremental_ore_mining_cost_usd_per_t\":{},\"incremental_tsf_sustaining_usd_per_t\":{}}},\"stochastic_lom\":{lom_json}}}",
        js(PLAN_SCHEMA),
        js(mode),
        js(&roaster.block_id),
        fmt_f64(roaster.tail_grade_opt.value()),
        fmt_f64(roaster.recovered_grade_opt.value()),
        fmt_f64(roaster.recovered_grade_gpt.value()),
        fmt_f64(roaster.recovery_fraction.value()),
        js(&pv.parcel_id),
        fmt_f64(pv.sulfur_mass_fraction.value()),
        fmt_f64(pv.plant_variable_cost_usd_per_t.value()),
        fmt_f64(pv.specific_power_kwh_per_t.value()),
        fmt_f64(pv.power_variable_cost_usd_per_t.value()),
        fmt_f64(pv.total_float_pox_variable_cost_usd_per_t.value()),
        fmt_f64(pv.incremental_ore_mining_cost_usd_per_t.value()),
        fmt_f64(pv.incremental_tsf_sustaining_usd_per_t.value()),
    );
    let mut md = format!(
        "# Refractory Routes & Stochastic LOM (`{}` / `{}`)\n\n- Mode: `{mode}`\n- Four Corners roaster recovery: `{}` (`{} g/t` recovered)\n- PV Float+POX variable cost: `${}/t` (at `S = {}` mass fraction)\n",
        roaster.block_id,
        pv.parcel_id,
        fmt_f64(roaster.recovery_fraction.value()),
        fmt_f64(roaster.recovered_grade_gpt.value()),
        fmt_f64(pv.total_float_pox_variable_cost_usd_per_t.value()),
        fmt_f64(pv.sulfur_mass_fraction.value()),
    );
    if let Some(l) = &lom {
        let _ = writeln!(
            md,
            "- Stochastic LOM `{}` selected `{}` on the same {} rows used to estimate VSS of `${}`. The interval is descriptive. Row positions define pairs. Digest `{}`.",
            l.study_id,
            l.best_stochastic_plan_id,
            l.realization_count,
            fmt_f64(l.vss.mean_usd.value()),
            l.digest_hex,
        );
    }
    let _ = writeln!(md, "\n{NO_CLAIM_PLAN}");

    let mut env = Envelope::ok(PLAN_VERB, payload, default_next_actions());
    env.certificate = lom.map(|l| l.digest_hex);
    env.no_claim = Some(NO_CLAIM_PLAN);
    env.rendered_markdown = Some(md);
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_string()).collect()
    }

    #[test]
    fn plan_worksheet_preserves_draw_positions_and_cannot_assert_calibration() {
        let parse = |rows: &str, calibrated: bool| {
            let text = format!(
                r#"
schema = "fmine.plan-refractory.v1"
block_id = "block"
grade_opt = "0.145"
arsenic_ppm = 420
parcel_id = "parcel"
sulfur_basis = "mass_fraction"
total_sulfur_value = "0.09"
power_price_usd_per_kwh = "0.08"
ore_mining_cost_usd_per_t = 3
waste_mining_cost_usd_per_t = 2
ore_tsf_sustaining_usd_per_t = 1
waste_tsf_sustaining_usd_per_t = 0
study_id = "sample"
discount_rate = 0
reconciliation_calibrated = "{calibrated}"
[[candidate_plan]]
plan_id = "base"
is_deterministic_mean_plan = "true"
realizations_semicolon_csv = "3,4;5,6"
[[candidate_plan]]
plan_id = "other"
is_deterministic_mean_plan = "false"
realizations_semicolon_csv = "{rows}"
"#
            );
            let doc = fmine_registry::toml_subset::parse_subset(&text).unwrap();
            let (_, _, input) = parse_plan_worksheet(&doc)?;
            evaluate_stochastic_lom(&input.unwrap())
        };
        let comparison = parse("5,6;7,8", false).unwrap();
        assert_eq!(comparison.realization_count, 2);
        assert_eq!(comparison.vss.mean_usd.value(), 4.0);
        for rows in ["5,6; ;7,8", ";5,6;7,8", "5,6;7,8;"] {
            assert_eq!(parse(rows, false).unwrap_err().code, "FMINE-REF-105");
        }
        assert_eq!(parse("5,6;7", false).unwrap_err().code, "FMINE-REF-109");
        assert_eq!(parse("5,6;7,8", true).unwrap_err().code, "FMINE-REF-205");
        let report = execute_plan(&SliceInput::Synthetic, Path::new("."));
        assert_eq!(report.status, "ok");
        assert!(
            report
                .payload_json
                .contains("\"comparison_scope\":\"in_sample_descriptive\"")
        );
        assert!(report.rendered_markdown.unwrap().contains("same 4 rows"));
    }

    #[test]
    fn parse_haul_handles_ventilation_and_depletion_flags_strictly() {
        let base = parse_haul(&s(&["ops", "haul", "--synthetic"])).expect("base");
        assert_eq!(base.input, SliceInput::Synthetic);
        assert!(!base.include_ventilation && !base.include_depletion);

        let both = parse_haul(&s(&[
            "ops",
            "haul",
            "--depletion",
            "--synthetic",
            "--ventilation",
        ]))
        .expect("both flags any order");
        assert!(both.include_ventilation && both.include_depletion);

        // Duplicate flags, unknown flags, and missing input source refuse cleanly.
        assert!(
            parse_haul(&s(&[
                "ops",
                "haul",
                "--synthetic",
                "--ventilation",
                "--ventilation"
            ]))
            .is_err()
        );
        assert!(
            parse_haul(&s(&[
                "ops",
                "haul",
                "--synthetic",
                "--depletion",
                "--depletion"
            ]))
            .is_err()
        );
        assert!(parse_haul(&s(&["ops", "haul", "--ventilation"])).is_err());
        assert!(parse_haul(&s(&["ops", "haul", "--synthetic", "--bogus"])).is_err());

        // Never silently substitute synthetic ventilation/depletion fixtures into a worksheet run.
        for flag in ["--ventilation", "--depletion"] {
            let ws_flag =
                parse_haul(&s(&["ops", "haul", "--input", "site.toml", flag])).expect("parse");
            let ref_env = execute_haul(&ws_flag, Path::new("."));
            assert_eq!(ref_env.status, "refused");
            assert_eq!(
                ref_env.refusal.as_ref().map(|r| r.code),
                Some("FMINE-REF-105")
            );
        }

        let syn_env = execute_haul(&both, Path::new("."));
        assert_eq!(syn_env.status, "ok");
        assert!(syn_env.payload_json.contains("\"synthetic_fixture\":true"));
        assert!(
            syn_env
                .payload_json
                .contains("\"overbreak_dilution_lo_m3\":")
        );
        assert!(
            syn_env
                .payload_json
                .contains("\"overbreak_dilution_hi_m3\":")
        );
    }

    #[test]
    fn parse_blast_handles_movement_and_mwd_flags_strictly() {
        let base = parse_blast(&s(&["ops", "blast", "--synthetic"])).expect("base blast");
        assert!(!base.include_movement && !base.include_mwd);
        let b_env = execute_blast(&base, Path::new("."));
        assert_eq!(b_env.status, "ok");
        assert!(b_env.payload_json.contains("\"movement\":null"));
        assert!(b_env.payload_json.contains("\"mwd\":null"));

        let both =
            parse_blast(&s(&["ops", "blast", "--mwd", "--synthetic", "--movement"])).expect("both");
        assert!(both.include_movement && both.include_mwd);
        assert!(parse_blast(&s(&["ops", "blast", "--synthetic", "--mwd", "--mwd"])).is_err());
        assert!(parse_blast(&s(&["ops", "blast", "--movement"])).is_err());

        let e1 = execute_blast(&both, Path::new("."));
        let e2 = execute_blast(&both, Path::new("."));
        assert_eq!(e1.status, "ok");
        assert_eq!(e1.payload_json, e2.payload_json);
        assert!(e1.payload_json.contains("\"bmm_roi_multiple\":"));
        assert!(e1.payload_json.contains("\"ucs_proxy_mpa\":"));
        assert!(e1.payload_json.contains("\"pull_fraction\":"));
        assert!(e1.payload_json.contains("\"synthetic_fixture\":true"));
        assert!(e1.payload_json.contains("\"execution_authorized\":false"));

        for flag in ["--movement", "--mwd"] {
            let ws_flag =
                parse_blast(&s(&["ops", "blast", "--input", "site_blast.toml", flag])).expect("ws");
            let ref_env = execute_blast(&ws_flag, Path::new("."));
            assert_eq!(ref_env.status, "refused");
            assert_eq!(
                ref_env.refusal.as_ref().map(|r| r.code),
                Some("FMINE-REF-105")
            );
            assert_eq!(ref_env.no_claim, Some(NO_CLAIM_OPS));
        }
    }
}
