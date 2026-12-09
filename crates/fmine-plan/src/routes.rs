//! Determinism: BitwisePortable
//! Pueblo Viejo `Table 15-4` quartic sulfur cost (`G-UNIT-4`, `E664`, `E665`), dynamic
//! `Direct POX` vs `Flotation + POX` sulfur-constrained route-split optimizer, and inter-complex
//! haulage & JV shadow-tolling arcs (`E658`, `E663`, `BD-319`, plan §15.6).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Dry, Mass, Neutral, Qty};

use crate::{Fraction, Kilometres, KwhPerTonne, Usd, UsdPerKwh, UsdPerTonne, UsdPerTonneKm};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_nonneg(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "fmine-plan::routes: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

fn check_pos(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "fmine-plan::routes: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

/// Explicit basis for total sulfur input (`G-UNIT-4`: fraction `0.0904`, never percent `9.04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SulfurBasis {
    /// Dimensionless mass fraction in `[0, 1]` (e.g. `0.0904` for 9.04% S).
    MassFraction,
    /// Weight percent (e.g. `9.04`) — REFUSED by Table 15-4 cost card with `FMINE-REF-105`.
    WeightPercent,
}

/// Pueblo Viejo `Table 15-4` / `15-2` / `15-5` unit cost card inputs (`E664`, `E665`).
#[derive(Debug, Clone, PartialEq)]
pub struct PuebloViejoCostInput {
    pub parcel_id: String,
    pub total_sulfur_value: Qty<Neutral>,
    pub sulfur_basis: SulfurBasis,
    /// Power tariff `P` (USD/kWh; Table 15-4 default `0.07912`).
    pub power_price_usd_per_kwh: Qty<UsdPerKwh>,
    /// Ore mining unit cost (USD/t; Table 15-2: `3.20`).
    pub ore_mining_cost_usd_per_t: Qty<UsdPerTonne>,
    /// Waste mining + rehandle/co-disposal cost (USD/t; Table 15-2: `3.68`).
    pub waste_mining_cost_usd_per_t: Qty<UsdPerTonne>,
    /// TSF sustaining capital per ore tonne (`5.96` per Table 15-5, `E665`).
    pub ore_tsf_sustaining_usd_per_t: Qty<UsdPerTonne>,
    /// TSF sustaining capital per waste tonne (`2.25` per Table 15-5, `E665`).
    pub waste_tsf_sustaining_usd_per_t: Qty<UsdPerTonne>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PuebloViejoFloatPoxCostReport {
    pub parcel_id: String,
    pub sulfur_mass_fraction: Qty<Fraction>,
    /// Table 15-4 quartic plant variable cost (USD/t).
    pub plant_variable_cost_usd_per_t: Qty<UsdPerTonne>,
    /// Table 15-4 specific power consumption `(794.9833 * S + 22.3323)` (kWh/t).
    pub specific_power_kwh_per_t: Qty<KwhPerTonne>,
    /// Table 15-4 power variable cost (USD/t).
    pub power_variable_cost_usd_per_t: Qty<UsdPerTonne>,
    /// Total Flotation + POX variable cost (`plant + power`, `$14.76/t` at `S = 0.0904`, Table 15-8).
    pub total_float_pox_variable_cost_usd_per_t: Qty<UsdPerTonne>,
    /// Incremental ore mining cost `ore_mining - waste_mining` (`-0.48 USD/t`, Table 15-2).
    pub incremental_ore_mining_cost_usd_per_t: Qty<UsdPerTonne>,
    /// Incremental TSF sustaining capital `ore_tsf - waste_tsf` (`+3.71 USD/t`, Table 15-5).
    pub incremental_tsf_sustaining_usd_per_t: Qty<UsdPerTonne>,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Evaluate Pueblo Viejo `Table 15-4` quartic sulfur plant + power variable cost (`E664`, `G-UNIT-4`).
pub fn evaluate_pueblo_viejo_float_pox_cost(
    input: &PuebloViejoCostInput,
) -> Result<PuebloViejoFloatPoxCostReport, Refusal> {
    if input.parcel_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-plan::routes: parcel_id must be non-empty",
        ));
    }
    if input.sulfur_basis != SulfurBasis::MassFraction {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            "G-UNIT-4: Pueblo Viejo Table 15-4 requires total sulfur as MassFraction (0.0904, never WeightPercent 9.04)",
        ));
    }
    let s = input.total_sulfur_value.value();
    if !s.is_finite() || !(0.0..=1.0).contains(&s) {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            format!("G-UNIT-4: total_sulfur_value ({s}) must be a mass fraction in [0, 1]"),
        ));
    }
    let power_price_usd_per_kwh = input.power_price_usd_per_kwh.value();
    let ore_mining_cost_usd_per_t = input.ore_mining_cost_usd_per_t.value();
    let waste_mining_cost_usd_per_t = input.waste_mining_cost_usd_per_t.value();
    let ore_tsf_sustaining_usd_per_t = input.ore_tsf_sustaining_usd_per_t.value();
    let waste_tsf_sustaining_usd_per_t = input.waste_tsf_sustaining_usd_per_t.value();
    check_nonneg(power_price_usd_per_kwh, "power_price_usd_per_kwh")?;
    check_nonneg(ore_mining_cost_usd_per_t, "ore_mining_cost_usd_per_t")?;
    check_nonneg(waste_mining_cost_usd_per_t, "waste_mining_cost_usd_per_t")?;
    check_nonneg(ore_tsf_sustaining_usd_per_t, "ore_tsf_sustaining_usd_per_t")?;
    check_nonneg(
        waste_tsf_sustaining_usd_per_t,
        "waste_tsf_sustaining_usd_per_t",
    )?;

    let s2 = s * s;
    let s3 = s2 * s;
    let s4 = s2 * s2;
    let plant_variable_cost_usd_per_t =
        -1911.2 * s4 + 857.27 * s3 - 128.24 * s2 + 11.236 * s + 6.8302;
    let specific_power_kwh_per_t = 794.9833 * s + 22.3323;
    let power_variable_cost_usd_per_t = specific_power_kwh_per_t * power_price_usd_per_kwh;
    let total_float_pox_variable_cost_usd_per_t =
        plant_variable_cost_usd_per_t + power_variable_cost_usd_per_t;
    let incremental_ore_mining_cost_usd_per_t =
        ore_mining_cost_usd_per_t - waste_mining_cost_usd_per_t;
    let incremental_tsf_sustaining_usd_per_t =
        ore_tsf_sustaining_usd_per_t - waste_tsf_sustaining_usd_per_t;

    Ok(PuebloViejoFloatPoxCostReport {
        parcel_id: input.parcel_id.clone(),
        sulfur_mass_fraction: Qty::new(s),
        plant_variable_cost_usd_per_t: Qty::new(plant_variable_cost_usd_per_t),
        specific_power_kwh_per_t: Qty::new(specific_power_kwh_per_t),
        power_variable_cost_usd_per_t: Qty::new(power_variable_cost_usd_per_t),
        total_float_pox_variable_cost_usd_per_t: Qty::new(total_float_pox_variable_cost_usd_per_t),
        incremental_ore_mining_cost_usd_per_t: Qty::new(incremental_ore_mining_cost_usd_per_t),
        incremental_tsf_sustaining_usd_per_t: Qty::new(incremental_tsf_sustaining_usd_per_t),
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Parcel eligible for Pueblo Viejo `Direct POX` vs `Flotation + POX` routing under autoclave S cap.
#[derive(Debug, Clone, PartialEq)]
pub struct PoxRouteParcel {
    pub parcel_id: String,
    pub tonnes: Qty<Mass, Dry>,
    /// Total sulfur mass fraction `S_s ∈ (0, 1]`.
    pub sulfur_fraction: Qty<Fraction>,
    /// Fraction `eta_S ∈ (0, 1]` of ROM sulfur reporting to flotation concentrate entering POX.
    pub float_sulfur_reporting_fraction: Qty<Fraction>,
    /// Net margin (USD/t ROM) via `Direct POX`.
    pub direct_pox_margin_usd_per_t: Qty<UsdPerTonne>,
    /// Net margin (USD/t ROM) via `Flotation + POX`.
    pub float_pox_margin_usd_per_t: Qty<UsdPerTonne>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PoxRouteSplitInput {
    pub period_id: String,
    /// Period autoclave sulfur capacity `Cap_S,t` (tonnes of sulfur).
    pub autoclave_sulfur_capacity_tonnes: Qty<Mass, Dry>,
    pub parcels: Vec<PoxRouteParcel>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PoxParcelAllocation {
    pub parcel_id: String,
    pub direct_pox_tonnes: Qty<Mass, Dry>,
    pub float_pox_tonnes: Qty<Mass, Dry>,
    pub rejected_tonnes: Qty<Mass, Dry>,
    pub sulfur_consumed_tonnes: Qty<Mass, Dry>,
    pub margin_usd: Qty<Usd>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PoxRouteSplitReport {
    pub period_id: String,
    pub total_margin_usd: Qty<Usd>,
    pub float_only_baseline_margin_usd: Qty<Usd>,
    /// NPV uplift of dynamic `Direct POX` + `Flotation + POX` split vs conservative float-only assumption (`E265`).
    pub dynamic_split_uplift_usd: Qty<Usd>,
    pub total_sulfur_used_tonnes: Qty<Mass, Dry>,
    pub autoclave_sulfur_capacity_tonnes: Qty<Mass, Dry>,
    /// Exact KKT shadow price of autoclave sulfur capacity (`USD / tonne S`).
    pub sulfur_shadow_price_usd_per_t_s: Qty<UsdPerTonne>,
    pub allocations: Vec<PoxParcelAllocation>,
    pub digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

#[derive(Clone, Copy)]
struct HullPoint {
    s_per_t: f64,
    v_per_t: f64,
    kind: u8, // 0 = reject, 1 = float, 2 = direct
}

#[derive(Clone, Copy)]
struct KnapsackSegment {
    parcel_idx: usize,
    from_kind: u8,
    to_kind: u8,
    slope_usd_per_t_s: f64,
    delta_s_per_t: f64,
    max_sulfur_tonnes: f64,
}

/// Exact globally optimal LP solver for `Direct POX` vs `Flotation + POX` under `Cap_S` (§15.6).
pub fn optimize_pueblo_viejo_pox_route_split(
    input: &PoxRouteSplitInput,
) -> Result<PoxRouteSplitReport, Refusal> {
    if input.period_id.trim().is_empty() || input.parcels.is_empty() {
        return Err(domain_err(
            "fmine-plan::routes: period_id and parcels must be non-empty",
        ));
    }
    let cap_s = input.autoclave_sulfur_capacity_tonnes.value();
    check_nonneg(cap_s, "autoclave_sulfur_capacity_tonnes")?;
    for p in &input.parcels {
        if p.parcel_id.trim().is_empty() {
            return Err(domain_err(
                "fmine-plan::routes: parcel_id must be non-empty",
            ));
        }
        check_pos(p.tonnes.value(), "parcel.tonnes")?;
        let s_frac = p.sulfur_fraction.value();
        if !s_frac.is_finite() || s_frac <= 0.0 || s_frac > 1.0 {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                format!(
                    "G-UNIT-4: parcel '{}' sulfur_fraction ({s_frac}) must lie in (0, 1]",
                    p.parcel_id
                ),
            ));
        }
        let float_s_rep = p.float_sulfur_reporting_fraction.value();
        if !float_s_rep.is_finite() || float_s_rep <= 0.0 || float_s_rep > 1.0 {
            return Err(domain_err(
                "fmine-plan::routes: float_sulfur_reporting_fraction must lie in (0, 1]",
            ));
        }
        if !p.direct_pox_margin_usd_per_t.value().is_finite()
            || !p.float_pox_margin_usd_per_t.value().is_finite()
        {
            return Err(domain_err(
                "fmine-plan::routes: parcel margins must be finite",
            ));
        }
    }

    // Helper: solve fractional multiple-choice knapsack given candidate points per parcel.
    let solve_for_candidates = |allow_direct: bool| -> (f64, f64, f64, Vec<(f64, f64, f64)>) {
        let n = input.parcels.len();
        let mut segments: Vec<KnapsackSegment> = Vec::with_capacity(2 * n);
        for (idx, p) in input.parcels.iter().enumerate() {
            let s_frac = p.sulfur_fraction.value();
            let float_s_rep = p.float_sulfur_reporting_fraction.value();
            let direct_margin = p.direct_pox_margin_usd_per_t.value();
            let float_margin = p.float_pox_margin_usd_per_t.value();
            let tonnes = p.tonnes.value();
            let mut pts = vec![
                HullPoint {
                    s_per_t: 0.0,
                    v_per_t: 0.0,
                    kind: 0,
                },
                HullPoint {
                    s_per_t: s_frac * float_s_rep,
                    v_per_t: float_margin,
                    kind: 1,
                },
            ];
            if allow_direct {
                pts.push(HullPoint {
                    s_per_t: s_frac,
                    v_per_t: direct_margin,
                    kind: 2,
                });
            }
            pts.sort_by(|a, b| {
                a.s_per_t
                    .total_cmp(&b.s_per_t)
                    .then(b.v_per_t.total_cmp(&a.v_per_t))
            });

            // Build upper concave hull with strictly increasing s_per_t and strictly increasing v_per_t.
            let mut hull: Vec<HullPoint> = Vec::with_capacity(3);
            for pt in pts {
                if let Some(last) = hull.last() {
                    if (pt.s_per_t - last.s_per_t).abs() <= 1e-15 {
                        continue; // dominated same-sulfur point
                    }
                    if pt.v_per_t <= last.v_per_t {
                        continue; // non-improving point
                    }
                }
                while hull.len() >= 2 {
                    let a = hull[hull.len() - 2];
                    let b = hull[hull.len() - 1];
                    let slope_ab = (b.v_per_t - a.v_per_t) / (b.s_per_t - a.s_per_t);
                    let slope_bc = (pt.v_per_t - b.v_per_t) / (pt.s_per_t - b.s_per_t);
                    if slope_bc >= slope_ab - 1e-15 {
                        hull.pop();
                    } else {
                        break;
                    }
                }
                hull.push(pt);
            }

            for pair in hull.windows(2) {
                let a = pair[0];
                let b = pair[1];
                let ds = b.s_per_t - a.s_per_t;
                let dv = b.v_per_t - a.v_per_t;
                if ds > 1e-15 && dv > 0.0 {
                    segments.push(KnapsackSegment {
                        parcel_idx: idx,
                        from_kind: a.kind,
                        to_kind: b.kind,
                        slope_usd_per_t_s: dv / ds,
                        delta_s_per_t: ds,
                        max_sulfur_tonnes: tonnes * ds,
                    });
                }
            }
        }

        segments.sort_by(|a, b| {
            b.slope_usd_per_t_s
                .total_cmp(&a.slope_usd_per_t_s)
                .then_with(|| {
                    input.parcels[a.parcel_idx]
                        .parcel_id
                        .cmp(&input.parcels[b.parcel_idx].parcel_id)
                })
                .then(a.from_kind.cmp(&b.from_kind))
        });

        // Track tonnes in each route: `(direct_t, float_t, reject_t)`.
        let mut alloc: Vec<(f64, f64, f64)> = input
            .parcels
            .iter()
            .map(|p| (0.0, 0.0, p.tonnes.value()))
            .collect();
        let mut rem_s = cap_s;
        let mut shadow_price = 0.0_f64;

        let seg_count = segments.len();
        for (seg_idx, seg) in segments.into_iter().enumerate() {
            if rem_s <= 1e-12 {
                break;
            }
            let take_s = seg.max_sulfur_tonnes.min(rem_s);
            let raw_shifted_t = take_s / seg.delta_s_per_t;
            let (dir, flt, rej) = &mut alloc[seg.parcel_idx];
            match (seg.from_kind, seg.to_kind) {
                (0, 1) => {
                    let shifted_t = raw_shifted_t.min(*rej);
                    *rej -= shifted_t;
                    *flt += shifted_t;
                }
                (0, 2) => {
                    let shifted_t = raw_shifted_t.min(*rej);
                    *rej -= shifted_t;
                    *dir += shifted_t;
                }
                (1, 2) => {
                    let shifted_t = raw_shifted_t.min(*flt);
                    *flt -= shifted_t;
                    *dir += shifted_t;
                }
                _ => {}
            }
            rem_s -= take_s;
            if rem_s <= 1e-12 {
                let strictly_partial = take_s < seg.max_sulfur_tonnes - 1e-12;
                let has_more_segments = seg_idx + 1 < seg_count;
                if strictly_partial || has_more_segments {
                    shadow_price = seg.slope_usd_per_t_s;
                }
                break;
            }
        }

        let mut total_margin = 0.0_f64;
        let mut total_s = 0.0_f64;
        for (p, &(dir, flt, _)) in input.parcels.iter().zip(alloc.iter()) {
            total_margin += dir * p.direct_pox_margin_usd_per_t.value()
                + flt * p.float_pox_margin_usd_per_t.value();
            total_s +=
                p.sulfur_fraction.value() * (dir + p.float_sulfur_reporting_fraction.value() * flt);
        }
        (total_margin, total_s, shadow_price, alloc)
    };

    let (total_margin_usd, total_sulfur_used_tonnes, sulfur_shadow_price_usd_per_t_s, alloc) =
        solve_for_candidates(true);
    let (float_only_baseline_margin_usd, _, _, _) = solve_for_candidates(false);

    let mut allocations = Vec::with_capacity(input.parcels.len());
    for (p, &(dir, flt, rej)) in input.parcels.iter().zip(alloc.iter()) {
        let s_used =
            p.sulfur_fraction.value() * (dir + p.float_sulfur_reporting_fraction.value() * flt);
        let margin = dir * p.direct_pox_margin_usd_per_t.value()
            + flt * p.float_pox_margin_usd_per_t.value();
        allocations.push(PoxParcelAllocation {
            parcel_id: p.parcel_id.clone(),
            direct_pox_tonnes: Qty::new(dir),
            float_pox_tonnes: Qty::new(flt),
            rejected_tonnes: Qty::new(rej),
            sulfur_consumed_tonnes: Qty::new(s_used),
            margin_usd: Qty::new(margin),
        });
    }

    let mut enc = Encoder::new_frame(*b"PVSP", 1);
    enc.put_str(&input.period_id);
    enc.put_u64(total_margin_usd.to_bits());
    enc.put_u64(total_sulfur_used_tonnes.to_bits());
    enc.put_u64(sulfur_shadow_price_usd_per_t_s.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(PoxRouteSplitReport {
        period_id: input.period_id.clone(),
        total_margin_usd: Qty::new(total_margin_usd),
        float_only_baseline_margin_usd: Qty::new(float_only_baseline_margin_usd),
        dynamic_split_uplift_usd: Qty::new(total_margin_usd - float_only_baseline_margin_usd),
        total_sulfur_used_tonnes: Qty::new(total_sulfur_used_tonnes),
        autoclave_sulfur_capacity_tonnes: input.autoclave_sulfur_capacity_tonnes,
        sulfur_shadow_price_usd_per_t_s: Qty::new(sulfur_shadow_price_usd_per_t_s),
        allocations,
        digest_hex,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Inter-complex haulage and JV shadow-tolling arc inputs (`E658`, `E663`, plan §15.6).
#[derive(Debug, Clone, PartialEq)]
pub struct InterComplexArcInput {
    pub arc_id: String,
    pub source_complex: String,
    pub destination_plant: String,
    pub haul_distance_km: Qty<Kilometres>,
    pub haul_cost_usd_per_t_km: Qty<UsdPerTonneKm>,
    pub tonnes: Qty<Mass, Dry>,
    /// Gross plant NSR minus processing cost before haulage/tolling (USD/t, 100% project basis).
    pub plant_net_value_usd_per_t: Qty<UsdPerTonne>,
    /// Owner's equity share in the ore source (e.g. `1.0` for 100% Barrick Fourmile).
    pub source_ownership_fraction: Qty<Fraction>,
    /// Owner's equity share in the destination plant (e.g. `0.615` for NGM Goldstrike JV).
    pub destination_ownership_fraction: Qty<Fraction>,
    /// Contractual or shadow toll paid to the JV mill (USD/t, `tau_{s->p}`).
    pub shadow_toll_usd_per_t: Qty<UsdPerTonne>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InterComplexArcReport {
    pub arc_id: String,
    pub haul_cost_usd_per_t: Qty<UsdPerTonne>,
    pub ownership_boundary_crossed: bool,
    /// Net margin on 100% project basis (after haulage, before internal JV toll).
    pub project_100pct_margin_usd: Qty<Usd>,
    /// Attributable margin to the source owner after haulage and net JV toll leakage
    /// `(1 - dest_ownership) * shadow_toll` (never conflating 100% and attributable bases!).
    pub owner_attributable_margin_usd: Qty<Usd>,
    pub net_jv_toll_transfer_usd: Qty<Usd>,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Evaluate inter-complex ore haulage and JV shadow-tolling economics (`E658`, `E663`).
pub fn evaluate_inter_complex_arc(
    input: &InterComplexArcInput,
) -> Result<InterComplexArcReport, Refusal> {
    if input.arc_id.trim().is_empty()
        || input.source_complex.trim().is_empty()
        || input.destination_plant.trim().is_empty()
    {
        return Err(domain_err(
            "fmine-plan::routes: arc_id, source_complex, and destination_plant must be non-empty",
        ));
    }
    let haul_distance_km = input.haul_distance_km.value();
    let haul_cost_usd_per_t_km = input.haul_cost_usd_per_t_km.value();
    let tonnes = input.tonnes.value();
    let plant_net_value_usd_per_t = input.plant_net_value_usd_per_t.value();
    let source_ownership_fraction = input.source_ownership_fraction.value();
    let destination_ownership_fraction = input.destination_ownership_fraction.value();
    let shadow_toll_usd_per_t = input.shadow_toll_usd_per_t.value();
    check_nonneg(haul_distance_km, "haul_distance_km")?;
    check_nonneg(haul_cost_usd_per_t_km, "haul_cost_usd_per_t_km")?;
    check_pos(tonnes, "tonnes")?;
    if !plant_net_value_usd_per_t.is_finite() {
        return Err(domain_err(
            "fmine-plan::routes: plant_net_value_usd_per_t must be finite",
        ));
    }
    if !source_ownership_fraction.is_finite()
        || source_ownership_fraction <= 0.0
        || source_ownership_fraction > 1.0
    {
        return Err(domain_err(
            "fmine-plan::routes: source_ownership_fraction must lie in (0, 1]",
        ));
    }
    if !destination_ownership_fraction.is_finite()
        || destination_ownership_fraction <= 0.0
        || destination_ownership_fraction > 1.0
    {
        return Err(domain_err(
            "fmine-plan::routes: destination_ownership_fraction must lie in (0, 1]",
        ));
    }
    check_nonneg(shadow_toll_usd_per_t, "shadow_toll_usd_per_t")?;

    let haul_cost_usd_per_t = haul_distance_km * haul_cost_usd_per_t_km;
    let project_100pct_margin_usd = tonnes * (plant_net_value_usd_per_t - haul_cost_usd_per_t);
    let ownership_boundary_crossed =
        (source_ownership_fraction - destination_ownership_fraction).abs() > 1e-9;
    // Owner pays `source_ownership * toll` as ore owner and receives `dest_ownership * toll` as plant co-owner.
    let net_jv_toll_transfer_usd = tonnes
        * shadow_toll_usd_per_t
        * (source_ownership_fraction - destination_ownership_fraction);
    let owner_attributable_margin_usd =
        source_ownership_fraction * project_100pct_margin_usd - net_jv_toll_transfer_usd;

    Ok(InterComplexArcReport {
        arc_id: input.arc_id.clone(),
        haul_cost_usd_per_t: Qty::new(haul_cost_usd_per_t),
        ownership_boundary_crossed,
        project_100pct_margin_usd: Qty::new(project_100pct_margin_usd),
        owner_attributable_margin_usd: Qty::new(owner_attributable_margin_usd),
        net_jv_toll_transfer_usd: Qty::new(net_jv_toll_transfer_usd),
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
