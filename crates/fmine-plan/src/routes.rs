//! Determinism: BitwisePortable
//! Pueblo Viejo `Table 15-4` quartic sulfur cost (`G-UNIT-4`, `E664`, `E665`), dynamic
//! `Direct POX` vs `Flotation + POX` sulfur-constrained route-split optimizer, and inter-complex
//! haulage & JV shadow-tolling arcs (`E658`, `E663`, `BD-319`, plan §15.6).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};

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
    pub total_sulfur_value: f64,
    pub sulfur_basis: SulfurBasis,
    /// Power tariff `P` (USD/kWh; Table 15-4 default `0.07912`).
    pub power_price_usd_per_kwh: f64,
    /// Ore mining unit cost (USD/t; Table 15-2: `3.20`).
    pub ore_mining_cost_usd_per_t: f64,
    /// Waste mining + rehandle/co-disposal cost (USD/t; Table 15-2: `3.68`).
    pub waste_mining_cost_usd_per_t: f64,
    /// TSF sustaining capital per ore tonne (`5.96` per Table 15-5, `E665`).
    pub ore_tsf_sustaining_usd_per_t: f64,
    /// TSF sustaining capital per waste tonne (`2.25` per Table 15-5, `E665`).
    pub waste_tsf_sustaining_usd_per_t: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PuebloViejoFloatPoxCostReport {
    pub parcel_id: String,
    pub sulfur_mass_fraction: f64,
    /// Table 15-4 quartic plant variable cost (USD/t).
    pub plant_variable_cost_usd_per_t: f64,
    /// Table 15-4 specific power consumption `(794.9833 * S + 22.3323)` (kWh/t).
    pub specific_power_kwh_per_t: f64,
    /// Table 15-4 power variable cost (USD/t).
    pub power_variable_cost_usd_per_t: f64,
    /// Total Flotation + POX variable cost (`plant + power`, `$14.76/t` at `S = 0.0904`, Table 15-8).
    pub total_float_pox_variable_cost_usd_per_t: f64,
    /// Incremental ore mining cost `ore_mining - waste_mining` (`-0.48 USD/t`, Table 15-2).
    pub incremental_ore_mining_cost_usd_per_t: f64,
    /// Incremental TSF sustaining capital `ore_tsf - waste_tsf` (`+3.71 USD/t`, Table 15-5).
    pub incremental_tsf_sustaining_usd_per_t: f64,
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
    if !input.total_sulfur_value.is_finite() || !(0.0..=1.0).contains(&input.total_sulfur_value) {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            format!(
                "G-UNIT-4: total_sulfur_value ({}) must be a mass fraction in [0, 1]",
                input.total_sulfur_value
            ),
        ));
    }
    check_nonneg(input.power_price_usd_per_kwh, "power_price_usd_per_kwh")?;
    check_nonneg(input.ore_mining_cost_usd_per_t, "ore_mining_cost_usd_per_t")?;
    check_nonneg(
        input.waste_mining_cost_usd_per_t,
        "waste_mining_cost_usd_per_t",
    )?;
    check_nonneg(
        input.ore_tsf_sustaining_usd_per_t,
        "ore_tsf_sustaining_usd_per_t",
    )?;
    check_nonneg(
        input.waste_tsf_sustaining_usd_per_t,
        "waste_tsf_sustaining_usd_per_t",
    )?;

    let s = input.total_sulfur_value;
    let s2 = s * s;
    let s3 = s2 * s;
    let s4 = s2 * s2;
    let plant_variable_cost_usd_per_t =
        -1911.2 * s4 + 857.27 * s3 - 128.24 * s2 + 11.236 * s + 6.8302;
    let specific_power_kwh_per_t = 794.9833 * s + 22.3323;
    let power_variable_cost_usd_per_t = specific_power_kwh_per_t * input.power_price_usd_per_kwh;
    let total_float_pox_variable_cost_usd_per_t =
        plant_variable_cost_usd_per_t + power_variable_cost_usd_per_t;
    let incremental_ore_mining_cost_usd_per_t =
        input.ore_mining_cost_usd_per_t - input.waste_mining_cost_usd_per_t;
    let incremental_tsf_sustaining_usd_per_t =
        input.ore_tsf_sustaining_usd_per_t - input.waste_tsf_sustaining_usd_per_t;

    Ok(PuebloViejoFloatPoxCostReport {
        parcel_id: input.parcel_id.clone(),
        sulfur_mass_fraction: s,
        plant_variable_cost_usd_per_t,
        specific_power_kwh_per_t,
        power_variable_cost_usd_per_t,
        total_float_pox_variable_cost_usd_per_t,
        incremental_ore_mining_cost_usd_per_t,
        incremental_tsf_sustaining_usd_per_t,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Parcel eligible for Pueblo Viejo `Direct POX` vs `Flotation + POX` routing under autoclave S cap.
#[derive(Debug, Clone, PartialEq)]
pub struct PoxRouteParcel {
    pub parcel_id: String,
    pub tonnes: f64,
    /// Total sulfur mass fraction `S_s ∈ (0, 1]`.
    pub sulfur_fraction: f64,
    /// Fraction `eta_S ∈ (0, 1]` of ROM sulfur reporting to flotation concentrate entering POX.
    pub float_sulfur_reporting_fraction: f64,
    /// Net margin (USD/t ROM) via `Direct POX`.
    pub direct_pox_margin_usd_per_t: f64,
    /// Net margin (USD/t ROM) via `Flotation + POX`.
    pub float_pox_margin_usd_per_t: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PoxRouteSplitInput {
    pub period_id: String,
    /// Period autoclave sulfur capacity `Cap_S,t` (tonnes of sulfur).
    pub autoclave_sulfur_capacity_tonnes: f64,
    pub parcels: Vec<PoxRouteParcel>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PoxParcelAllocation {
    pub parcel_id: String,
    pub direct_pox_tonnes: f64,
    pub float_pox_tonnes: f64,
    pub rejected_tonnes: f64,
    pub sulfur_consumed_tonnes: f64,
    pub margin_usd: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PoxRouteSplitReport {
    pub period_id: String,
    pub total_margin_usd: f64,
    pub float_only_baseline_margin_usd: f64,
    /// NPV uplift of dynamic `Direct POX` + `Flotation + POX` split vs conservative float-only assumption (`E265`).
    pub dynamic_split_uplift_usd: f64,
    pub total_sulfur_used_tonnes: f64,
    pub autoclave_sulfur_capacity_tonnes: f64,
    /// Exact KKT shadow price of autoclave sulfur capacity (`USD / tonne S`).
    pub sulfur_shadow_price_usd_per_t_s: f64,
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
    check_nonneg(
        input.autoclave_sulfur_capacity_tonnes,
        "autoclave_sulfur_capacity_tonnes",
    )?;
    for p in &input.parcels {
        if p.parcel_id.trim().is_empty() {
            return Err(domain_err(
                "fmine-plan::routes: parcel_id must be non-empty",
            ));
        }
        check_pos(p.tonnes, "parcel.tonnes")?;
        if !p.sulfur_fraction.is_finite() || p.sulfur_fraction <= 0.0 || p.sulfur_fraction > 1.0 {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                format!(
                    "G-UNIT-4: parcel '{}' sulfur_fraction ({}) must lie in (0, 1]",
                    p.parcel_id, p.sulfur_fraction
                ),
            ));
        }
        if !p.float_sulfur_reporting_fraction.is_finite()
            || p.float_sulfur_reporting_fraction <= 0.0
            || p.float_sulfur_reporting_fraction > 1.0
        {
            return Err(domain_err(
                "fmine-plan::routes: float_sulfur_reporting_fraction must lie in (0, 1]",
            ));
        }
        if !p.direct_pox_margin_usd_per_t.is_finite() || !p.float_pox_margin_usd_per_t.is_finite() {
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
            let mut pts = vec![
                HullPoint {
                    s_per_t: 0.0,
                    v_per_t: 0.0,
                    kind: 0,
                },
                HullPoint {
                    s_per_t: p.sulfur_fraction * p.float_sulfur_reporting_fraction,
                    v_per_t: p.float_pox_margin_usd_per_t,
                    kind: 1,
                },
            ];
            if allow_direct {
                pts.push(HullPoint {
                    s_per_t: p.sulfur_fraction,
                    v_per_t: p.direct_pox_margin_usd_per_t,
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
                        max_sulfur_tonnes: p.tonnes * ds,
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
        let mut alloc: Vec<(f64, f64, f64)> =
            input.parcels.iter().map(|p| (0.0, 0.0, p.tonnes)).collect();
        let mut rem_s = input.autoclave_sulfur_capacity_tonnes;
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
            total_margin +=
                dir * p.direct_pox_margin_usd_per_t + flt * p.float_pox_margin_usd_per_t;
            total_s += p.sulfur_fraction * (dir + p.float_sulfur_reporting_fraction * flt);
        }
        (total_margin, total_s, shadow_price, alloc)
    };

    let (total_margin_usd, total_sulfur_used_tonnes, sulfur_shadow_price_usd_per_t_s, alloc) =
        solve_for_candidates(true);
    let (float_only_baseline_margin_usd, _, _, _) = solve_for_candidates(false);

    let mut allocations = Vec::with_capacity(input.parcels.len());
    for (p, &(dir, flt, rej)) in input.parcels.iter().zip(alloc.iter()) {
        let s_used = p.sulfur_fraction * (dir + p.float_sulfur_reporting_fraction * flt);
        let margin = dir * p.direct_pox_margin_usd_per_t + flt * p.float_pox_margin_usd_per_t;
        allocations.push(PoxParcelAllocation {
            parcel_id: p.parcel_id.clone(),
            direct_pox_tonnes: dir,
            float_pox_tonnes: flt,
            rejected_tonnes: rej,
            sulfur_consumed_tonnes: s_used,
            margin_usd: margin,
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
        total_margin_usd,
        float_only_baseline_margin_usd,
        dynamic_split_uplift_usd: total_margin_usd - float_only_baseline_margin_usd,
        total_sulfur_used_tonnes,
        autoclave_sulfur_capacity_tonnes: input.autoclave_sulfur_capacity_tonnes,
        sulfur_shadow_price_usd_per_t_s,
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
    pub haul_distance_km: f64,
    pub haul_cost_usd_per_t_km: f64,
    pub tonnes: f64,
    /// Gross plant NSR minus processing cost before haulage/tolling (USD/t, 100% project basis).
    pub plant_net_value_usd_per_t: f64,
    /// Owner's equity share in the ore source (e.g. `1.0` for 100% Barrick Fourmile).
    pub source_ownership_fraction: f64,
    /// Owner's equity share in the destination plant (e.g. `0.615` for NGM Goldstrike JV).
    pub destination_ownership_fraction: f64,
    /// Contractual or shadow toll paid to the JV mill (USD/t, `tau_{s->p}`).
    pub shadow_toll_usd_per_t: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InterComplexArcReport {
    pub arc_id: String,
    pub haul_cost_usd_per_t: f64,
    pub ownership_boundary_crossed: bool,
    /// Net margin on 100% project basis (after haulage, before internal JV toll).
    pub project_100pct_margin_usd: f64,
    /// Attributable margin to the source owner after haulage and net JV toll leakage
    /// `(1 - dest_ownership) * shadow_toll` (never conflating 100% and attributable bases!).
    pub owner_attributable_margin_usd: f64,
    pub net_jv_toll_transfer_usd: f64,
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
    check_nonneg(input.haul_distance_km, "haul_distance_km")?;
    check_nonneg(input.haul_cost_usd_per_t_km, "haul_cost_usd_per_t_km")?;
    check_pos(input.tonnes, "tonnes")?;
    if !input.plant_net_value_usd_per_t.is_finite() {
        return Err(domain_err(
            "fmine-plan::routes: plant_net_value_usd_per_t must be finite",
        ));
    }
    if !input.source_ownership_fraction.is_finite()
        || input.source_ownership_fraction <= 0.0
        || input.source_ownership_fraction > 1.0
    {
        return Err(domain_err(
            "fmine-plan::routes: source_ownership_fraction must lie in (0, 1]",
        ));
    }
    if !input.destination_ownership_fraction.is_finite()
        || input.destination_ownership_fraction <= 0.0
        || input.destination_ownership_fraction > 1.0
    {
        return Err(domain_err(
            "fmine-plan::routes: destination_ownership_fraction must lie in (0, 1]",
        ));
    }
    check_nonneg(input.shadow_toll_usd_per_t, "shadow_toll_usd_per_t")?;

    let haul_cost_usd_per_t = input.haul_distance_km * input.haul_cost_usd_per_t_km;
    let project_100pct_margin_usd =
        input.tonnes * (input.plant_net_value_usd_per_t - haul_cost_usd_per_t);
    let ownership_boundary_crossed =
        (input.source_ownership_fraction - input.destination_ownership_fraction).abs() > 1e-9;
    // Owner pays `source_ownership * toll` as ore owner and receives `dest_ownership * toll` as plant co-owner.
    let net_jv_toll_transfer_usd = input.tonnes
        * input.shadow_toll_usd_per_t
        * (input.source_ownership_fraction - input.destination_ownership_fraction);
    let owner_attributable_margin_usd =
        input.source_ownership_fraction * project_100pct_margin_usd - net_jv_toll_transfer_usd;

    Ok(InterComplexArcReport {
        arc_id: input.arc_id.clone(),
        haul_cost_usd_per_t,
        ownership_boundary_crossed,
        project_100pct_margin_usd,
        owner_attributable_margin_usd,
        net_jv_toll_transfer_usd,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
