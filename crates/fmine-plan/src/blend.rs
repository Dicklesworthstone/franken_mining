//! Determinism: BitwisePortable
//! Pushback blend windows (`PerBlockLinearizedPenalty` vs `HardScheduleCap`), deleterious-attribute
//! preserving dilution (`TRUG`), and Carlin two-sided refractory stoichiometric feed windows
//! (`Tables 13-7..13-10`, `E172`, `E180`, `BD-306`, `BD-319`, plan §15.6).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_nonneg(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "fmine-plan::blend: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

fn check_pos(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "fmine-plan::blend: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

/// Registered form in which a blend window enters optimization (recorded on `PlanCertificate`, `BD-306`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendWindowForm {
    /// Linearised per-block penalty/credit used in pit optimisation (e.g. Turquoise Ridge CO3 `E180`).
    PerBlockLinearizedPenalty,
    /// Hard period-level schedule cap `L * sum(x) <= sum(a * x) <= U * sum(x)`.
    HardScheduleCap,
}

/// Deleterious and stoichiometric chemistry carried by both ore AND dilution material (`BD-306`, `BD-319`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeleteriousAttributes {
    /// Sulfide sulfur (`SS`, wt%).
    pub sulfide_sulfur_pct: f64,
    /// Carbonate (`CO3`, wt%).
    pub co3_pct: f64,
    /// Total carbonaceous matter (`TCM`, wt%).
    pub tcm_pct: f64,
    /// Arsenic (`As`, ppm).
    pub arsenic_ppm: f64,
    /// Mercury (`Hg`, ppm).
    pub mercury_ppm: f64,
    /// Preg-robbing index (`PRI`, dimensionless or % Au adsorbed).
    pub preg_rob_index: f64,
}

fn validate_attrs(a: &DeleteriousAttributes, prefix: &str) -> Result<(), Refusal> {
    check_nonneg(
        a.sulfide_sulfur_pct,
        &format!("{prefix}.sulfide_sulfur_pct"),
    )?;
    check_nonneg(a.co3_pct, &format!("{prefix}.co3_pct"))?;
    check_nonneg(a.tcm_pct, &format!("{prefix}.tcm_pct"))?;
    check_nonneg(a.arsenic_ppm, &format!("{prefix}.arsenic_ppm"))?;
    check_nonneg(a.mercury_ppm, &format!("{prefix}.mercury_ppm"))?;
    check_nonneg(a.preg_rob_index, &format!("{prefix}.preg_rob_index"))?;
    Ok(())
}

/// Input to combine in-situ ore with unplanned/planned waste or backfill dilution carrying its own attributes.
#[derive(Debug, Clone, PartialEq)]
pub struct DilutionMixInput {
    pub parcel_id: String,
    pub ore_tonnes: f64,
    pub ore_au_gpt: f64,
    pub ore_attrs: DeleteriousAttributes,
    pub dilution_tonnes: f64,
    pub dilution_au_gpt: f64,
    pub dilution_attrs: DeleteriousAttributes,
}

/// Mass-conserved diluted parcel report preserving every deleterious attribute (`BD-306`, `INV-005`).
#[derive(Debug, Clone, PartialEq)]
pub struct DilutedParcelReport {
    pub parcel_id: String,
    pub total_tonnes: f64,
    pub dilution_fraction: f64,
    pub diluted_au_gpt: f64,
    pub diluted_attrs: DeleteriousAttributes,
    /// Absolute shift in CO3 (wt%) caused by attribute-carrying dilution vs zero-attribute dilution.
    pub co3_shift_pct: f64,
    pub arsenic_shift_ppm: f64,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Mix ore and dilution while strictly conserving mass of metal AND every deleterious attribute.
pub fn apply_dilution_preserving_attributes(
    input: &DilutionMixInput,
) -> Result<DilutedParcelReport, Refusal> {
    if input.parcel_id.trim().is_empty() {
        return Err(domain_err("fmine-plan::blend: parcel_id must be non-empty"));
    }
    check_pos(input.ore_tonnes, "ore_tonnes")?;
    check_nonneg(input.ore_au_gpt, "ore_au_gpt")?;
    check_nonneg(input.dilution_tonnes, "dilution_tonnes")?;
    check_nonneg(input.dilution_au_gpt, "dilution_au_gpt")?;
    validate_attrs(&input.ore_attrs, "ore_attrs")?;
    validate_attrs(&input.dilution_attrs, "dilution_attrs")?;

    let total = input.ore_tonnes + input.dilution_tonnes;
    let w_ore = input.ore_tonnes / total;
    let w_dil = input.dilution_tonnes / total;
    let blend = |o: f64, d: f64| w_ore * o + w_dil * d;

    let diluted_attrs = DeleteriousAttributes {
        sulfide_sulfur_pct: blend(
            input.ore_attrs.sulfide_sulfur_pct,
            input.dilution_attrs.sulfide_sulfur_pct,
        ),
        co3_pct: blend(input.ore_attrs.co3_pct, input.dilution_attrs.co3_pct),
        tcm_pct: blend(input.ore_attrs.tcm_pct, input.dilution_attrs.tcm_pct),
        arsenic_ppm: blend(
            input.ore_attrs.arsenic_ppm,
            input.dilution_attrs.arsenic_ppm,
        ),
        mercury_ppm: blend(
            input.ore_attrs.mercury_ppm,
            input.dilution_attrs.mercury_ppm,
        ),
        preg_rob_index: blend(
            input.ore_attrs.preg_rob_index,
            input.dilution_attrs.preg_rob_index,
        ),
    };

    let co3_shift_pct = diluted_attrs.co3_pct - input.ore_attrs.co3_pct;
    let arsenic_shift_ppm = diluted_attrs.arsenic_ppm - input.ore_attrs.arsenic_ppm;

    Ok(DilutedParcelReport {
        parcel_id: input.parcel_id.clone(),
        total_tonnes: total,
        dilution_fraction: w_dil,
        diluted_au_gpt: blend(input.ore_au_gpt, input.dilution_au_gpt),
        diluted_attrs,
        co3_shift_pct,
        arsenic_shift_ppm,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Turquoise Ridge (`E180`) linearised per-block CO3 acid penalty/credit inputs (`BD-306`).
#[derive(Debug, Clone, PartialEq)]
pub struct TrugCo3PenaltyInput {
    pub block_id: String,
    pub co3_pct: f64,
    /// Lower credit threshold (`3.7%` per `E180`, mirroring `3.5–4.3%` feed window).
    pub credit_below_co3_pct: f64,
    /// Upper acid-cost threshold (`4.3%` per `E180`).
    pub penalty_above_co3_pct: f64,
    /// Acid cost per 1% CO3 above `penalty_above_co3_pct` (USD/t per % CO3).
    pub acid_cost_usd_per_t_per_pct: f64,
    /// Credit per 1% CO3 below `credit_below_co3_pct` (USD/t per % CO3).
    pub acid_credit_usd_per_t_per_pct: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrugCo3PenaltyReport {
    pub block_id: String,
    pub blend_form: BlendWindowForm,
    pub co3_pct: f64,
    /// Signed cost adjustment in USD/t (`> 0` = acid cost penalty, `< 0` = credit, `0` = deadband).
    pub signed_cost_adjustment_usd_per_t: f64,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Evaluate Turquoise Ridge per-block CO3 linearised penalty/credit (`E180`, `BD-306`).
pub fn evaluate_trug_co3_penalty(
    input: &TrugCo3PenaltyInput,
) -> Result<TrugCo3PenaltyReport, Refusal> {
    if input.block_id.trim().is_empty() {
        return Err(domain_err("fmine-plan::blend: block_id must be non-empty"));
    }
    check_nonneg(input.co3_pct, "co3_pct")?;
    check_nonneg(input.credit_below_co3_pct, "credit_below_co3_pct")?;
    check_nonneg(input.penalty_above_co3_pct, "penalty_above_co3_pct")?;
    if input.credit_below_co3_pct > input.penalty_above_co3_pct {
        return Err(domain_err(
            "fmine-plan::blend: credit_below_co3_pct must be <= penalty_above_co3_pct",
        ));
    }
    check_nonneg(
        input.acid_cost_usd_per_t_per_pct,
        "acid_cost_usd_per_t_per_pct",
    )?;
    check_nonneg(
        input.acid_credit_usd_per_t_per_pct,
        "acid_credit_usd_per_t_per_pct",
    )?;

    let signed_cost_adjustment_usd_per_t = if input.co3_pct > input.penalty_above_co3_pct {
        (input.co3_pct - input.penalty_above_co3_pct) * input.acid_cost_usd_per_t_per_pct
    } else if input.co3_pct < input.credit_below_co3_pct {
        -((input.credit_below_co3_pct - input.co3_pct) * input.acid_credit_usd_per_t_per_pct)
    } else {
        0.0
    };

    Ok(TrugCo3PenaltyReport {
        block_id: input.block_id.clone(),
        blend_form: BlendWindowForm::PerBlockLinearizedPenalty,
        co3_pct: input.co3_pct,
        signed_cost_adjustment_usd_per_t,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Two-sided stoichiometric feed constraint `L * sum(x) <= sum(a * x) <= U * sum(x)`.
#[derive(Debug, Clone, PartialEq)]
pub struct ElementWindowSpec {
    pub element: String,
    pub unit: String,
    pub min_inclusive: Option<f64>,
    pub max_inclusive: Option<f64>,
}

/// Parcel sent to a refractory circuit in a period.
#[derive(Debug, Clone, PartialEq)]
pub struct RefractoryFeedParcel {
    pub parcel_id: String,
    pub tonnes: f64,
    pub attrs: DeleteriousAttributes,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TwoSidedBlendInput {
    pub circuit_id: String,
    pub blend_form: BlendWindowForm,
    pub parcels: Vec<RefractoryFeedParcel>,
    pub windows: Vec<ElementWindowSpec>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ElementBlendStatus {
    pub element: String,
    pub unit: String,
    pub blended_value: f64,
    pub min_inclusive: Option<f64>,
    pub max_inclusive: Option<f64>,
    pub within_window: bool,
    pub lower_slack: Option<f64>,
    pub upper_slack: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TwoSidedBlendReport {
    pub circuit_id: String,
    pub blend_form: BlendWindowForm,
    pub total_tonnes: f64,
    pub all_windows_satisfied: bool,
    pub element_statuses: Vec<ElementBlendStatus>,
    pub digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

impl ElementWindowSpec {
    /// Canonical Carlin Goldstrike Roaster windows (Table 13-7, `E172`).
    #[must_use]
    pub fn carlin_goldstrike_roaster_windows() -> Vec<Self> {
        vec![
            Self {
                element: "SS".to_string(),
                unit: "wt%".to_string(),
                min_inclusive: Some(0.8),
                max_inclusive: Some(1.8),
            },
            Self {
                element: "CO3".to_string(),
                unit: "wt%".to_string(),
                min_inclusive: Some(14.0),
                max_inclusive: None,
            },
            Self {
                element: "TCM".to_string(),
                unit: "wt%".to_string(),
                min_inclusive: Some(0.8),
                max_inclusive: Some(1.2),
            },
            Self {
                element: "As".to_string(),
                unit: "ppm".to_string(),
                min_inclusive: None,
                max_inclusive: Some(1_800.0),
            },
        ]
    }

    /// Canonical Carlin Gold Quarry Roaster windows (Table 13-8, `E172`).
    #[must_use]
    pub fn carlin_gold_quarry_roaster_windows() -> Vec<Self> {
        vec![
            Self {
                element: "SS".to_string(),
                unit: "wt%".to_string(),
                min_inclusive: Some(1.4),
                max_inclusive: Some(2.5),
            },
            Self {
                element: "CO3".to_string(),
                unit: "wt%".to_string(),
                min_inclusive: Some(10.0),
                max_inclusive: Some(18.0),
            },
            Self {
                element: "TCM".to_string(),
                unit: "wt%".to_string(),
                min_inclusive: Some(0.4),
                max_inclusive: Some(0.75),
            },
            Self {
                element: "As".to_string(),
                unit: "ppm".to_string(),
                min_inclusive: None,
                max_inclusive: Some(1_800.0),
            },
            Self {
                element: "Hg".to_string(),
                unit: "ppm".to_string(),
                min_inclusive: None,
                max_inclusive: Some(25.0),
            },
        ]
    }
}

fn attr_value(a: &DeleteriousAttributes, element: &str) -> Result<f64, Refusal> {
    match element {
        "SS" => Ok(a.sulfide_sulfur_pct),
        "CO3" => Ok(a.co3_pct),
        "TCM" => Ok(a.tcm_pct),
        "As" => Ok(a.arsenic_ppm),
        "Hg" => Ok(a.mercury_ppm),
        "PRI" => Ok(a.preg_rob_index),
        other => Err(domain_err(format!(
            "fmine-plan::blend: unsupported stoichiometric element '{other}'"
        ))),
    }
}

/// Evaluate two-sided stoichiometric blend windows over a parcel feed (`BD-319`, §15.6).
pub fn evaluate_two_sided_blend_window(
    input: &TwoSidedBlendInput,
) -> Result<TwoSidedBlendReport, Refusal> {
    if input.circuit_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-plan::blend: circuit_id must be non-empty",
        ));
    }
    if input.parcels.is_empty() || input.windows.is_empty() {
        return Err(domain_err(
            "fmine-plan::blend: parcels and windows must be non-empty",
        ));
    }
    let mut total_tonnes = 0.0_f64;
    for p in &input.parcels {
        check_nonneg(p.tonnes, "parcel.tonnes")?;
        validate_attrs(&p.attrs, &p.parcel_id)?;
        total_tonnes += p.tonnes;
    }
    if total_tonnes <= 0.0 {
        return Err(domain_err(
            "fmine-plan::blend: total parcel tonnage must be strictly positive",
        ));
    }

    let mut element_statuses = Vec::with_capacity(input.windows.len());
    let mut all_ok = true;
    for w in &input.windows {
        if let Some(lo) = w.min_inclusive {
            check_nonneg(lo, "min_inclusive")?;
        }
        if let Some(hi) = w.max_inclusive {
            check_nonneg(hi, "max_inclusive")?;
        }
        if let (Some(lo), Some(hi)) = (w.min_inclusive, w.max_inclusive)
            && lo > hi
        {
            return Err(domain_err(format!(
                "fmine-plan::blend: window {} has min ({lo}) > max ({hi})",
                w.element
            )));
        }

        let mut weighted_sum = 0.0_f64;
        for p in &input.parcels {
            let val = attr_value(&p.attrs, &w.element)?;
            weighted_sum += p.tonnes * val;
        }
        let blended = weighted_sum / total_tonnes;
        let lower_slack = w.min_inclusive.map(|lo| blended - lo);
        let upper_slack = w.max_inclusive.map(|hi| hi - blended);
        let lo_ok = lower_slack.is_none_or(|s| s >= -1e-12);
        let hi_ok = upper_slack.is_none_or(|s| s >= -1e-12);
        let within_window = lo_ok && hi_ok;
        if !within_window {
            all_ok = false;
        }
        element_statuses.push(ElementBlendStatus {
            element: w.element.clone(),
            unit: w.unit.clone(),
            blended_value: blended,
            min_inclusive: w.min_inclusive,
            max_inclusive: w.max_inclusive,
            within_window,
            lower_slack,
            upper_slack,
        });
    }

    let mut enc = Encoder::new_frame(*b"BLND", 1);
    enc.put_str(&input.circuit_id);
    enc.put_u64(total_tonnes.to_bits());
    enc.put_u8(u8::from(all_ok));
    for st in &element_statuses {
        enc.put_str(&st.element);
        enc.put_u64(st.blended_value.to_bits());
        enc.put_u8(u8::from(st.within_window));
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(TwoSidedBlendReport {
        circuit_id: input.circuit_id.clone(),
        blend_form: input.blend_form,
        total_tonnes,
        all_windows_satisfied: all_ok,
        element_statuses,
        digest_hex,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
