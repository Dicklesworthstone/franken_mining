//! Determinism: BitwisePortable
//! TSF undrained excess pore-pressure ratio `B_bar_k = Δu_k / Δσ_v,k` rate-of-rise TARP and
//! Pueblo Viejo Naranjo sub-aqueous PAG waste co-disposal storage twin (`BD-318`, plan §18.3,
//! `E665`, `E667`, `G-FREE-1`, `G-FREE-2`, `INV-002`, `INV-005`).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Length, Neutral, Qty, Volume};

use crate::{
    AreaMm2, FactorOfSafety, FosPerKpa, PressureKpa, UnitWeightKnM3, UsdMillions, UsdPerM3,
};

/// Minimum final tailings cover thickness above submerged PAG waste rock (`E667`: `>= 10 m`).
pub const NARANJO_MIN_SUBMERGENCE_COVER_M: f64 = 10.0;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos_finite(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "codisposal: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

fn check_nonneg_finite(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "codisposal: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

/// One foundation or contractive-slimes vibrating-wire piezometer reading during a TSF raise lift.
#[derive(Debug, Clone, PartialEq)]
pub struct PiezometerBbarReading {
    pub piezometer_id: String,
    /// Measured excess pore-pressure increment `Δu_k` (kPa); `None` refuses with `FMINE-REF-404`.
    pub delta_u_kpa: Option<Qty<PressureKpa>>,
    pub age_seconds: u64,
    pub max_staleness_seconds: u64,
    /// EoR-set site threshold `B_bar_crit` from CPTu state-parameter screening (`0 < B_bar_crit <= 1`).
    pub b_bar_crit: Qty<Neutral>,
    /// Optional FoS pore-pressure sensitivity `J_{u,k} = ∂FoS/∂u_k` linked from Highwall (§14.5).
    pub linked_fos_jacobian_per_kpa: Option<Qty<FosPerKpa>>,
}

/// Input for multi-piezometer `B_bar_k = Δu_k / Δσ_v` rate-of-rise TARP evaluation (`BD-318`).
#[derive(Debug, Clone, PartialEq)]
pub struct BbarTarpInput {
    pub facility_id: String,
    /// Raise lift height `ΔH` in metres (> 0).
    pub raise_height_m: Qty<Length>,
    /// Raise fill bulk unit weight `γ` in kN/m³ (> 0).
    pub fill_unit_weight_kn_m3: Qty<UnitWeightKnM3>,
    pub piezometers: Vec<PiezometerBbarReading>,
}

/// Per-piezometer evaluated `B_bar_k` status.
#[derive(Debug, Clone, PartialEq)]
pub struct BbarPiezometerStatus {
    pub piezometer_id: String,
    pub b_bar: Qty<Neutral>,
    pub b_bar_crit: Qty<Neutral>,
    pub exceeded: bool,
    pub linearized_delta_fos: Option<Qty<FactorOfSafety>>,
}

/// Three-valued rate-of-rise `B_bar` TARP outcome (`PO-FREE-1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BbarTarpState {
    NotTriggered,
    Triggered,
    Indeterminate,
}

/// Output of `B_bar` rate-of-rise TARP (`BD-318`, §18.3, `NONGOAL-007`).
#[derive(Debug, Clone, PartialEq)]
pub struct BbarTarpReport {
    pub facility_id: String,
    pub delta_sigma_v_kpa: Qty<PressureKpa>,
    pub max_b_bar: Qty<Neutral>,
    pub state: BbarTarpState,
    pub escalates_notification: bool,
    pub total_linearized_delta_fos: Option<Qty<FactorOfSafety>>,
    pub piezometers: Vec<BbarPiezometerStatus>,
    /// Permanently `false` (`NONGOAL-007`: `B_bar` is an indicator, not a liquefaction criterion).
    pub is_liquefaction_criterion: bool,
    pub geotechnical_signoff: bool,
    pub regulatory_compliance_claim: bool,
    pub digest_hex: String,
}

/// Evaluate `B_bar_k = Δu_k / (γ ΔH)` across all foundation/slimes piezometers (`BD-318`, §18.3).
/// Refuses missing or stale telemetry with `FMINE-REF-404` (`G-FREE-2`).
pub fn evaluate_bbar_rate_of_rise_tarp(input: &BbarTarpInput) -> Result<BbarTarpReport, Refusal> {
    if input.facility_id.trim().is_empty() {
        return Err(domain_err("B_bar TARP: facility_id must be non-empty"));
    }
    let raise_height_m = input.raise_height_m.value();
    let fill_unit_weight_kn_m3 = input.fill_unit_weight_kn_m3.value();
    check_pos_finite(raise_height_m, "raise_height_m")?;
    check_pos_finite(fill_unit_weight_kn_m3, "fill_unit_weight_kn_m3")?;
    if input.piezometers.is_empty() {
        return Err(Refusal::new(
            RefusalCode::StaleTsfInstrumentation404,
            "G-FREE-2: B_bar rate-of-rise TARP requires at least one fresh piezometer",
        ));
    }

    let delta_sigma_v_kpa = fill_unit_weight_kn_m3 * raise_height_m;
    let mut statuses = Vec::with_capacity(input.piezometers.len());
    let mut max_b_bar = 0.0_f64;
    let mut any_exceeded = false;
    let mut sum_dfos = 0.0_f64;
    let mut any_dfos = false;

    for p in &input.piezometers {
        if p.piezometer_id.trim().is_empty() {
            return Err(domain_err("B_bar TARP: piezometer_id must be non-empty"));
        }
        let b_bar_crit = p.b_bar_crit.value();
        if !b_bar_crit.is_finite() || b_bar_crit <= 0.0 || b_bar_crit > 1.5 {
            return Err(domain_err("B_bar TARP: b_bar_crit must lie in (0, 1.5]"));
        }
        if p.age_seconds > p.max_staleness_seconds {
            return Err(Refusal::new(
                RefusalCode::StaleTsfInstrumentation404,
                format!(
                    "G-FREE-2: piezometer '{}' stale ({}s > {}s) during B_bar evaluation",
                    p.piezometer_id, p.age_seconds, p.max_staleness_seconds
                ),
            ));
        }
        let Some(du_qty) = p.delta_u_kpa else {
            return Err(Refusal::new(
                RefusalCode::StaleTsfInstrumentation404,
                format!(
                    "G-FREE-2: piezometer '{}' missing Δu_k telemetry during B_bar evaluation",
                    p.piezometer_id
                ),
            ));
        };
        let du = du_qty.value();
        if !du.is_finite() || du < 0.0 {
            return Err(domain_err(
                "B_bar TARP: delta_u_kpa must be finite and >= 0",
            ));
        }
        let b_bar = du / delta_sigma_v_kpa;
        if b_bar > max_b_bar {
            max_b_bar = b_bar;
        }
        let exceeded = b_bar >= b_bar_crit;
        if exceeded {
            any_exceeded = true;
        }
        let linearized_delta_fos = p.linked_fos_jacobian_per_kpa.map(|j| j.value() * du);
        if let Some(df) = linearized_delta_fos {
            if !df.is_finite() {
                return Err(domain_err(
                    "B_bar TARP: linked_fos_jacobian_per_kpa must be finite",
                ));
            }
            sum_dfos += df;
            any_dfos = true;
        }
        statuses.push(BbarPiezometerStatus {
            piezometer_id: p.piezometer_id.clone(),
            b_bar: Qty::new(b_bar),
            b_bar_crit: p.b_bar_crit,
            exceeded,
            linearized_delta_fos: linearized_delta_fos.map(Qty::new),
        });
    }

    let state = if any_exceeded {
        BbarTarpState::Triggered
    } else {
        BbarTarpState::NotTriggered
    };

    let mut enc = Encoder::new_frame(*b"BBAR", 1);
    enc.put_str(&input.facility_id);
    enc.put_u64(delta_sigma_v_kpa.to_bits());
    enc.put_u64(max_b_bar.to_bits());
    enc.put_u8(u8::from(any_exceeded));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(BbarTarpReport {
        facility_id: input.facility_id.clone(),
        delta_sigma_v_kpa: Qty::new(delta_sigma_v_kpa),
        max_b_bar: Qty::new(max_b_bar),
        state,
        escalates_notification: any_exceeded,
        total_linearized_delta_fos: any_dfos.then_some(Qty::new(sum_dfos)),
        piezometers: statuses,
        is_liquefaction_criterion: false,
        geotechnical_signoff: false,
        regulatory_compliance_claim: false,
        digest_hex,
    })
}

/// Annual co-disposal schedule entry for Pueblo Viejo Naranjo-style sub-aqueous PAG waste
/// co-disposal (`BD-318`, §18.3, `E665`, `E667`).
#[derive(Debug, Clone, PartialEq)]
pub struct CoDisposalYearPlan {
    pub year: u16,
    /// Annual tailings volume deposited into the impoundment (Mm³ >= 0).
    pub tailings_added_mm3: Qty<Volume>,
    /// Annual PAG waste rock placed directly inside the impoundment (Mm³ >= 0).
    pub pag_direct_added_mm3: Qty<Volume>,
    /// Annual PAG waste rock placed into temporary external dumps prior to TSF readiness (Mm³ >= 0).
    pub pag_temp_dump_added_mm3: Qty<Volume>,
    /// Annual PAG waste rock rehandled from temporary dumps into the impoundment (Mm³ >= 0).
    pub pag_rehandled_in_mm3: Qty<Volume>,
    /// Minimum required operational pond + storm water volume `V_water,min(t)` (Mm³ >= 0).
    pub min_water_volume_mm3: Qty<Volume>,
    /// Cumulative permitted impoundment storage capacity `V_permitted(t)` in this year (Mm³ >= 0).
    pub permitted_volume_mm3: Qty<Volume>,
}

/// Input specification for Pueblo Viejo Naranjo sub-aqueous PAG waste co-disposal balance (`E667`).
#[derive(Debug, Clone, PartialEq)]
pub struct NaranjoCoDisposalInput {
    pub facility_id: String,
    /// Impoundment plan-view footprint area over the submerged PAG dump (Mm² = km², > 0), used
    /// to verify end-of-mine tailings submergence cover thickness `>= 10 m` (`E667`).
    pub pag_submergence_footprint_mm2: Qty<AreaMm2>,
    /// Post-PAG-placement tailings volume dedicated to the final submergence cap (Mm³ >= 0).
    pub final_submergence_tailings_cap_mm3: Qty<Volume>,
    /// Sustaining-capital marginal storage cost prior in USD/m³ (`E665`), feeding Pushback duals.
    pub marginal_storage_cost_usd_per_m3: Qty<UsdPerM3>,
    /// Unit PAG rehandle cost in USD/m³ (>= 0) for temporary-dump transfers prior to Naranjo start.
    pub pag_rehandle_cost_usd_per_m3: Qty<UsdPerM3>,
    pub years: Vec<CoDisposalYearPlan>,
}

/// Per-year volumetric conservation balance row (`INV-005`).
#[derive(Debug, Clone, PartialEq)]
pub struct CoDisposalYearBalance {
    pub year: u16,
    pub cum_tailings_mm3: Qty<Volume>,
    pub cum_pag_in_tsf_mm3: Qty<Volume>,
    pub temp_pag_stockpile_mm3: Qty<Volume>,
    pub total_occupied_mm3: Qty<Volume>,
    pub permitted_volume_mm3: Qty<Volume>,
    pub headroom_mm3: Qty<Volume>,
}

/// Verified sub-aqueous PAG waste co-disposal balance & shadow-price output (`BD-318`, `E667`).
#[derive(Debug, Clone, PartialEq)]
pub struct NaranjoCoDisposalReport {
    pub facility_id: String,
    pub final_cum_tailings_mm3: Qty<Volume>,
    pub final_cum_pag_in_tsf_mm3: Qty<Volume>,
    pub un_rehandled_temp_pag_mm3: Qty<Volume>,
    pub min_headroom_mm3: Qty<Volume>,
    pub final_tailings_cover_thickness_m: Qty<Length>,
    pub meets_10m_submergence_cover: bool,
    pub storage_shadow_price_usd_per_m3: Qty<UsdPerM3>,
    pub total_rehandle_cost_usd_m: Qty<UsdMillions>,
    pub yearly: Vec<CoDisposalYearBalance>,
    pub geotechnical_signoff: bool,
    pub regulatory_compliance_claim: bool,
    pub digest_hex: String,
}

/// Evaluate coupled tailings + sub-aqueous PAG waste + pond-water storage balance (`BD-318`,
/// plan §18.3, `E667`). Enforces `V_tailings(t) + V_PAG(t) + V_water,min(t) <= V_permitted(t)`,
/// temporary-dump rehandle mass conservation, and `>= 10 m` end-of-mine tailings cover (`INV-005`).
pub fn evaluate_naranjo_pag_codisposal(
    input: &NaranjoCoDisposalInput,
) -> Result<NaranjoCoDisposalReport, Refusal> {
    if input.facility_id.trim().is_empty() {
        return Err(domain_err("codisposal: facility_id must be non-empty"));
    }
    let pag_submergence_footprint_mm2 = input.pag_submergence_footprint_mm2.value();
    let final_submergence_tailings_cap_mm3 = input.final_submergence_tailings_cap_mm3.value();
    let marginal_storage_cost_usd_per_m3 = input.marginal_storage_cost_usd_per_m3.value();
    let pag_rehandle_cost_usd_per_m3 = input.pag_rehandle_cost_usd_per_m3.value();
    check_pos_finite(
        pag_submergence_footprint_mm2,
        "pag_submergence_footprint_mm2",
    )?;
    check_nonneg_finite(
        final_submergence_tailings_cap_mm3,
        "final_submergence_tailings_cap_mm3",
    )?;
    check_nonneg_finite(
        marginal_storage_cost_usd_per_m3,
        "marginal_storage_cost_usd_per_m3",
    )?;
    check_nonneg_finite(pag_rehandle_cost_usd_per_m3, "pag_rehandle_cost_usd_per_m3")?;
    if input.years.is_empty() {
        return Err(domain_err("codisposal: years schedule must be non-empty"));
    }

    let mut cum_tailings = 0.0_f64;
    let mut cum_pag_in_tsf = 0.0_f64;
    let mut temp_pag_stock = 0.0_f64;
    let mut total_rehandled = 0.0_f64;
    let mut min_headroom = f64::INFINITY;
    let mut yearly = Vec::with_capacity(input.years.len());
    let mut prev_year: Option<u16> = None;

    for row in &input.years {
        if let Some(py) = prev_year
            && row.year <= py
        {
            return Err(domain_err(
                "codisposal: schedule years must be strictly increasing",
            ));
        }
        prev_year = Some(row.year);
        let tailings_added_mm3 = row.tailings_added_mm3.value();
        let pag_direct_added_mm3 = row.pag_direct_added_mm3.value();
        let pag_temp_dump_added_mm3 = row.pag_temp_dump_added_mm3.value();
        let pag_rehandled_in_mm3 = row.pag_rehandled_in_mm3.value();
        let min_water_volume_mm3 = row.min_water_volume_mm3.value();
        let permitted_volume_mm3 = row.permitted_volume_mm3.value();
        check_nonneg_finite(tailings_added_mm3, "tailings_added_mm3")?;
        check_nonneg_finite(pag_direct_added_mm3, "pag_direct_added_mm3")?;
        check_nonneg_finite(pag_temp_dump_added_mm3, "pag_temp_dump_added_mm3")?;
        check_nonneg_finite(pag_rehandled_in_mm3, "pag_rehandled_in_mm3")?;
        check_nonneg_finite(min_water_volume_mm3, "min_water_volume_mm3")?;
        check_nonneg_finite(permitted_volume_mm3, "permitted_volume_mm3")?;

        temp_pag_stock += pag_temp_dump_added_mm3;
        if pag_rehandled_in_mm3 > temp_pag_stock + 1e-9 {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "INV-005 conservation failure in year {}: rehandled PAG ({:.3} Mm³) exceeds \
                     temporary PAG dump stock ({:.3} Mm³)",
                    row.year, pag_rehandled_in_mm3, temp_pag_stock
                ),
            ));
        }
        temp_pag_stock = (temp_pag_stock - pag_rehandled_in_mm3).max(0.0);
        total_rehandled += pag_rehandled_in_mm3;
        cum_tailings += tailings_added_mm3;
        cum_pag_in_tsf += pag_direct_added_mm3 + pag_rehandled_in_mm3;

        let total_occupied = cum_tailings + cum_pag_in_tsf + min_water_volume_mm3;
        let headroom = permitted_volume_mm3 - total_occupied;
        if headroom < -1e-9 {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "INV-005 storage balance exceeded in year {}: V_tailings ({cum_tailings:.3}) + \
                     V_PAG ({cum_pag_in_tsf:.3}) + V_water_min ({:.3}) = {total_occupied:.3} Mm³ > \
                     V_permitted ({:.3} Mm³)",
                    row.year, min_water_volume_mm3, permitted_volume_mm3
                ),
            ));
        }
        if headroom < min_headroom {
            min_headroom = headroom;
        }
        yearly.push(CoDisposalYearBalance {
            year: row.year,
            cum_tailings_mm3: Qty::new(cum_tailings),
            cum_pag_in_tsf_mm3: Qty::new(cum_pag_in_tsf),
            temp_pag_stockpile_mm3: Qty::new(temp_pag_stock),
            total_occupied_mm3: Qty::new(total_occupied),
            permitted_volume_mm3: row.permitted_volume_mm3,
            headroom_mm3: Qty::new(headroom),
        });
    }

    if final_submergence_tailings_cap_mm3 > cum_tailings + 1e-9 {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            "final_submergence_tailings_cap_mm3 cannot exceed total deposited tailings volume",
        ));
    }
    // 1 Mm³ / 1 Mm² = 1 m exactly.
    let final_tailings_cover_thickness_m =
        final_submergence_tailings_cap_mm3 / pag_submergence_footprint_mm2;
    let meets_10m_submergence_cover =
        final_tailings_cover_thickness_m + 1e-9 >= NARANJO_MIN_SUBMERGENCE_COVER_M;
    if !meets_10m_submergence_cover {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            format!(
                "E667 sub-aqueous PAG cover deficit: final tailings cover {:.2} m < {:.1} m minimum",
                final_tailings_cover_thickness_m, NARANJO_MIN_SUBMERGENCE_COVER_M
            ),
        ));
    }

    // Total rehandle cost: Mm³ * ($/m³) = USD millions!
    let total_rehandle_cost_usd_m = total_rehandled * pag_rehandle_cost_usd_per_m3;

    let mut enc = Encoder::new_frame(*b"NRNJ", 1);
    enc.put_str(&input.facility_id);
    enc.put_u64(cum_tailings.to_bits());
    enc.put_u64(cum_pag_in_tsf.to_bits());
    enc.put_u64(min_headroom.to_bits());
    enc.put_u64(final_tailings_cover_thickness_m.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(NaranjoCoDisposalReport {
        facility_id: input.facility_id.clone(),
        final_cum_tailings_mm3: Qty::new(cum_tailings),
        final_cum_pag_in_tsf_mm3: Qty::new(cum_pag_in_tsf),
        un_rehandled_temp_pag_mm3: Qty::new(temp_pag_stock),
        min_headroom_mm3: Qty::new(min_headroom),
        final_tailings_cover_thickness_m: Qty::new(final_tailings_cover_thickness_m),
        meets_10m_submergence_cover,
        storage_shadow_price_usd_per_m3: input.marginal_storage_cost_usd_per_m3,
        total_rehandle_cost_usd_m: Qty::new(total_rehandle_cost_usd_m),
        yearly,
        geotechnical_signoff: false,
        regulatory_compliance_claim: false,
        digest_hex,
    })
}
