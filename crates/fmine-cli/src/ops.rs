//! Headframe haulage (`fmine-ops`), drill-and-blast (`fmine-blast`), and Pushback refractory/stochastic
//! planning (`fmine-plan`) read-only CLI slices (`BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! No-claim boundary (`INV-002`, `INV-011`): evaluates submitted synthetic or worksheet inputs only.
//! Never drives ISA-95 Level 0–2 control systems, never clears blast exclusion zones, and never asserts
//! reserve classification, execution authorization, or regulatory compliance.

use std::fmt::Write as _;
use std::path::Path;

use fmine_blast::fragmentation::{KuzRamInput, SwebrecInput, evaluate_kuz_ram, evaluate_swebrec};
use fmine_blast::vibration::{
    ChargeLimitInput, PpvObservation, PpvSiteLawInput, evaluate_charge_delay_limit,
    fit_ppv_site_law,
};
use fmine_evidence::Refusal;
use fmine_ops::haul::{
    GmgTimeUsageInput, LoadHaulFleetConfig, OeeTimeBasis, evaluate_fleet_queue_bounds,
    evaluate_gmg_time_usage, run_load_and_haul_des,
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
pub(super) const HAUL_USAGE: &str = "ops haul (--synthetic | --input <worksheet.toml>)";
pub(super) const HAUL_SCHEMA: &str = "fmine.ops-haul.v1";

pub(super) const BLAST_VERB: &str = "ops blast";
pub(super) const BLAST_USAGE: &str = "ops blast (--synthetic | --input <worksheet.toml>)";
pub(super) const BLAST_SCHEMA: &str = "fmine.ops-blast.v1";

pub(super) const PLAN_VERB: &str = "plan refractory";
pub(super) const PLAN_USAGE: &str = "plan refractory (--synthetic | --input <worksheet.toml>)";
pub(super) const PLAN_SCHEMA: &str = "fmine.plan-refractory.v1";

const NO_CLAIM_OPS: &str = "Evaluates declared synthetic or worksheet Headframe operational models only. Supplies no dispatch command, zone clearance, execution authorization, or regulatory compliance claim (INV-002, INV-011).";
const NO_CLAIM_PLAN: &str = "Evaluates declared synthetic or worksheet refractory recovery, flotation/POX cost, and stochastic LOM comparisons only. Supplies no mineral reserve disclosure, execution authorization, or regulatory compliance claim (INV-002).";

pub(super) fn parse_haul(words: &[String]) -> Result<SliceInput, String> {
    parse_slice_args(words, "ops", "haul", HAUL_USAGE)
}

pub(super) fn parse_blast(words: &[String]) -> Result<SliceInput, String> {
    parse_slice_args(words, "ops", "blast", BLAST_USAGE)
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

pub(super) fn execute_haul(input: &SliceInput, root: &Path) -> Envelope {
    let (mode, source_json, gmg_in, fleet_in) = match input {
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

    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"gmg_time_usage\":{{\"fleet_id\":{},\"availability\":{},\"use_of_availability\":{},\"asset_utilization_of_calendar\":{},\"effective_utilization_of_calendar\":{},\"calendar_oee\":{}}},\"queue_bounds\":{{\"match_factor\":{},\"deterministic_loads_per_hour\":{},\"deterministic_shift_tonnes\":{},\"finite_source_loader_utilization\":{},\"finite_source_loads_per_hour\":{},\"finite_source_mean_queue_min\":{},\"finite_source_shift_tonnes\":{}}},\"des\":{{\"num_shifts\":{},\"scored_loads\":{},\"des_loads_per_hour\":{},\"des_mean_queue_min\":{},\"shift_tonnes_p10\":{},\"shift_tonnes_p50\":{},\"shift_tonnes_p90\":{},\"shift_tonnes_mean\":{},\"evidence_class\":{},\"digest_hex\":{}}}}}",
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
    let md = format!(
        "# Headframe Load & Haul (`{}`)\n\n- Mode: `{mode}`\n- Calendar OEE: `{}`\n- Match factor: `{}` | Finite-source shift tonnes: `{}`\n- DES shift tonnes p10/p50/p90: `{}` / `{}` / `{}` (digest `{}`)\n\n{NO_CLAIM_OPS}\n",
        gmg.fleet_id,
        fmt_f64(gmg.calendar_oee.value()),
        fmt_f64(bounds.match_factor.value()),
        fmt_f64(bounds.finite_source_shift_tonnes.value()),
        fmt_f64(des.shift_tonnes_p10.value()),
        fmt_f64(des.shift_tonnes_p50.value()),
        fmt_f64(des.shift_tonnes_p90.value()),
        des.digest_hex,
    );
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

pub(super) fn execute_blast(input: &SliceInput, root: &Path) -> Envelope {
    let (mode, source_json, bi) = match input {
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
    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"kuz_ram\":{{\"domain_id\":{},\"x50_cm\":{},\"x50_mm\":{},\"uniformity_index_n\":{},\"evidence_class\":{},\"digest_hex\":{}}},\"swebrec\":{{\"p20_mm\":{},\"p50_mm\":{},\"p80_mm\":{},\"passing_curve\":[{curve_json}],\"digest_hex\":{}}},\"ppv_site_law\":{{\"monitor_id\":{},\"sample_count\":{},\"site_constant_k\":{},\"attenuation_beta\":{},\"log_residual_sd\":{},\"r_squared_log\":{}}},\"charge_limit\":{{\"receptor_id\":{},\"policy_standard_label\":{},\"max_charge_per_delay_kg\":{},\"predicted_median_ppv_mm_per_s\":{},\"predicted_upper_ppv_mm_per_s\":{}}}}}",
        js(BLAST_SCHEMA),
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
    let md = format!(
        "# Drill & Blast Fragmentation / PPV (`{}`)\n\n- Mode: `{mode}`\n- Kuz-Ram `x50`: `{} mm` (`n = {}`)\n- Swebrec P20/P50/P80: `{}` / `{}` / `{} mm`\n- PPV receptor `{}` max charge/delay: `{} kg` (digest `{}`)\n\n{NO_CLAIM_OPS}\n",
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
    let mut plans = Vec::with_capacity(plan_rows.len());
    for row in plan_rows {
        let raw_cf = row_req_str(row, "realizations_semicolon_csv")?;
        let mut mat = Vec::new();
        for seg in raw_cf.split(';') {
            let trimmed = seg.trim();
            if !trimmed.is_empty() {
                mat.push(
                    parse_f64_csv(trimmed, "realizations_semicolon_csv")?
                        .into_iter()
                        .map(Qty::new)
                        .collect(),
                );
            }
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
            reconciliation_calibrated: top_req_bool(doc, "reconciliation_calibrated")?,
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
            "{{\"study_id\":{},\"realization_count\":{},\"deterministic_plan_id\":{},\"best_stochastic_plan_id\":{},\"eev_usd\":{},\"rp_usd\":{},\"ws_usd\":{},\"vss_mean_usd\":{},\"vss_ci95_low_usd\":{},\"vss_ci95_high_usd\":{},\"evpi_mean_usd\":{},\"vss_statistically_positive_95\":{},\"evidence_class\":{},\"digest_hex\":{}}}",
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
            "- Stochastic LOM (`{}`): best `{}`, VSS `${}` (digest `{}`)",
            l.study_id,
            l.best_stochastic_plan_id,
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
