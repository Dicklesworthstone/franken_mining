//! Determinism: BitwisePortable
//!
//! Pure-function Hallmark table renderers and exact rational rounding (`BD-293`, `PO-HALL-1`,
//! `G-HALL-2`, `G-HALL-3`, `G-HALL-4`, `G-HALL-5`, plan §24.3, §24.6, §24.9).
//!
//! All scaling, grade derivation, summation, and significant-digit / fixed-decimal rounding execute
//! in exact [`ExactRatio`] / `u128` arithmetic (zero `f64` per `L-6`). Subtotals and grand totals
//! are ALWAYS summed from unrounded internal rows FIRST and rounded only on final display.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash};

use crate::register::{
    ClassificationLabel, CompetentPersonAct, DateYmd, EstimateStatement, ExactQuantity, ExactRatio,
    Item22Treatment, MetalStage, MetalUnit, PointOfReference, ProcessInventoryInclusion,
    ProcessRoute, QpRelationship, ResourceClass, ResourceInclusion, SourceKind, StatementKind,
    check_id, gcd_u128, guard_public_render, put_date, put_ratio, verify_statement_cp_coverage,
};
use crate::{RESERVE_DISCLOSURE_CLAIM, ReservesError};

/// Inner frame tag for canonical [`RenderedTable`] digest (`FMNE` `RDTB` v1).
pub const RENDERED_TABLE_TAG: [u8; 4] = *b"RDTB";
/// Frame version for `RDTB`.
pub const RENDERED_TABLE_VERSION: u16 = 1;
/// Mandatory `G-HALL-2` banner text for reporting codes not yet in force.
pub const DRAFT_STANDARD_BANNER: &str = "DRAFT STANDARD — NOT YET IN FORCE";

/// Exact tie-breaking mode for decimal/significant-digit rounding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoundingMode {
    /// Round ties (exact `.5`) to the nearest even digit.
    HalfToEven,
    /// Round ties (exact `.5`) away from zero (standard published reserve-table convention).
    HalfAwayFromZero,
}

impl RoundingMode {
    const fn tag(self) -> u8 {
        match self {
            Self::HalfToEven => 1,
            Self::HalfAwayFromZero => 2,
        }
    }
}

/// Exact rounding policy for a rendered numeric column (plan §24.3, §24.6, E262).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NumberRounding {
    /// Render exact rational string without rounding.
    Exact,
    /// Round to `sig_figs` significant digits (`1..=18`).
    SignificantDigits { sig_figs: u8, mode: RoundingMode },
    /// Round to `places` fixed decimal places (`0..=12`).
    DecimalPlaces { places: u8, mode: RoundingMode },
}

impl NumberRounding {
    pub fn validate(self) -> Result<(), ReservesError> {
        match self {
            Self::Exact => Ok(()),
            Self::SignificantDigits { sig_figs, .. } => {
                if !(1..=18).contains(&sig_figs) {
                    return Err(ReservesError::invalid(
                        "rounding.sig_figs",
                        format!("sig_figs must lie in 1..=18, got {sig_figs}"),
                    ));
                }
                Ok(())
            }
            Self::DecimalPlaces { places, .. } => {
                if places > 12 {
                    return Err(ReservesError::invalid(
                        "rounding.places",
                        format!("decimal places must lie in 0..=12, got {places}"),
                    ));
                }
                Ok(())
            }
        }
    }
}

/// Complete table scaling and rounding policy (plan §24.3, E262).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableRoundingRule {
    /// Divisor applied to dry tonnes before rounding (e.g., `1_000_000` for Mt, `1_000` for kt).
    pub tonnes_scale: ExactRatio,
    /// Rounding rule for displayed tonnes.
    pub tonnes_rounding: NumberRounding,
    /// Divisor applied to metal quantities before rounding (e.g., `1_000_000` for Moz, `1_000` for koz).
    pub metal_scale: ExactRatio,
    /// Rounding rule for displayed metal quantities.
    pub metal_rounding: NumberRounding,
    /// Rounding rule for non-Inferred grades (`g/t`).
    pub grade_rounding: NumberRounding,
    /// Rounding rule for Inferred Resource grades (`g/t`, E262: 1 decimal place at Pueblo Viejo).
    pub inferred_grade_rounding: NumberRounding,
}

impl TableRoundingRule {
    /// Pueblo Viejo February 2026 technical-report rounding convention (FACT, E262, PV TR p.208/p.213):
    /// Mt and Moz rounded to 2 significant digits across all categories; grades rounded to 2 decimal
    /// places for Reserves / M&I and 1 decimal place for Inferred.
    #[must_use]
    pub const fn pueblo_viejo_2026() -> Self {
        Self {
            tonnes_scale: ExactRatio::from_i64(1_000_000),
            tonnes_rounding: NumberRounding::SignificantDigits {
                sig_figs: 2,
                mode: RoundingMode::HalfAwayFromZero,
            },
            metal_scale: ExactRatio::from_i64(1_000_000),
            metal_rounding: NumberRounding::SignificantDigits {
                sig_figs: 2,
                mode: RoundingMode::HalfAwayFromZero,
            },
            grade_rounding: NumberRounding::DecimalPlaces {
                places: 2,
                mode: RoundingMode::HalfAwayFromZero,
            },
            inferred_grade_rounding: NumberRounding::DecimalPlaces {
                places: 1,
                mode: RoundingMode::HalfAwayFromZero,
            },
        }
    }

    pub fn validate(&self) -> Result<(), ReservesError> {
        if !self.tonnes_scale.is_positive() {
            return Err(ReservesError::invalid(
                "rounding.tonnes_scale",
                "tonnes_scale must be strictly positive",
            ));
        }
        if !self.metal_scale.is_positive() {
            return Err(ReservesError::invalid(
                "rounding.metal_scale",
                "metal_scale must be strictly positive",
            ));
        }
        self.tonnes_rounding.validate()?;
        self.metal_rounding.validate()?;
        self.grade_rounding.validate()?;
        self.inferred_grade_rounding.validate()
    }
}

/// Reporting code version targeted by a pure-function Hallmark renderer (plan §24.2, §24.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DisclosureCode {
    Jorc2012,
    Jorc2026Draft,
    Crirsco2024,
    Ni43101Current,
    Ni43101Proposed,
    Sk1300,
}

impl DisclosureCode {
    /// Returns `true` for reporting standards not yet in force (`G-HALL-2`: requires draft banner).
    #[must_use]
    pub const fn is_draft(self) -> bool {
        matches!(self, Self::Jorc2026Draft | Self::Ni43101Proposed)
    }

    #[must_use]
    pub const fn tag(self) -> u8 {
        match self {
            Self::Jorc2012 => 1,
            Self::Jorc2026Draft => 2,
            Self::Crirsco2024 => 3,
            Self::Ni43101Current => 4,
            Self::Ni43101Proposed => 5,
            Self::Sk1300 => 6,
        }
    }

    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Jorc2012 => "JORC-2012",
            Self::Jorc2026Draft => "JORC-2026-DRAFT",
            Self::Crirsco2024 => "CRIRSCO-2024",
            Self::Ni43101Current => "NI-43-101",
            Self::Ni43101Proposed => "NI-43-101-PROPOSED",
            Self::Sk1300 => "SEC-S-K-1300",
        }
    }
}

/// Output lane for a table render (`G-HALL-5`: `Public` enforces MNPI & sensitivity walls).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderLane {
    Public,
    Internal,
}

/// Ownership presentation basis when rendering a table (100% project basis vs attributable share).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OwnershipBasis {
    /// Render full 100% project figures as recorded in the statement rows.
    Project100,
    /// Multiply tonnes and metal quantities by `statement.ownership_share` before rounding
    /// (preserves grades identically; catches Carlin 61.5% attributable errors, E153/E193).
    Attributable,
}

/// Pure input specification for [`render_statement_table`] (`PO-HALL-1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRenderSpec {
    pub code: DisclosureCode,
    pub lane: RenderLane,
    pub ownership_basis: OwnershipBasis,
    pub contains_internal_sensitivity: bool,
    /// Ordered list of `(metal, unit)` columns to render.
    pub metals: Vec<(String, MetalUnit)>,
    pub rounding: TableRoundingRule,
}

/// One metal column rendered on a row or subtotal (unrounded exact values + rounded strings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedMetalCell {
    pub metal: String,
    pub unit: MetalUnit,
    /// Exact unrounded scaled metal quantity (`None` if metal absent on this row).
    pub exact_scaled_amount: Option<ExactRatio>,
    /// Rounded display string (`"—"` if metal absent on this row).
    pub rounded_amount: String,
    /// Exact unrounded derived grade in `g/t` (`None` if absent or `tonnes` is `None`/zero).
    pub exact_grade_gpt: Option<ExactRatio>,
    /// Rounded display grade string (`"—"` if absent or no tonnes).
    pub rounded_grade_gpt: String,
}

/// One rendered row preserving per-row `source`, `route`, `point_of_reference`, and `metal_stage`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedRow {
    pub row_id: String,
    pub domain: String,
    pub source: SourceKind,
    pub route: Option<ProcessRoute>,
    pub point_of_reference: PointOfReference,
    pub metal_stage: MetalStage,
    pub class: ClassificationLabel,
    pub exact_scaled_tonnes: Option<ExactRatio>,
    pub rounded_tonnes: String,
    pub metals: Vec<RenderedMetalCell>,
}

/// One rendered subtotal (by class or combined group such as `M&I` or `Total P&P`) computed from
/// unrounded internal rows FIRST and rounded only on final display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedSubtotal {
    pub label: String,
    pub exact_scaled_tonnes: ExactRatio,
    pub rounded_tonnes: String,
    pub metals: Vec<RenderedMetalCell>,
}

/// Pure, deterministic rendered Hallmark disclosure draft (`PO-HALL-1`, `BD-293`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedTable {
    pub statement_id: String,
    pub deposit_id: String,
    pub effective_date: DateYmd,
    pub kind: StatementKind,
    pub code: DisclosureCode,
    pub lane: RenderLane,
    pub ownership_basis: OwnershipBasis,
    /// Present and mandatory whenever `code.is_draft()` (`G-HALL-2`).
    pub draft_banner: Option<String>,
    pub process_inventory: ProcessInventoryInclusion,
    pub resource_inclusion: ResourceInclusion,
    pub price_deck_ref: String,
    pub ownership_share: ExactRatio,
    pub qp_relationship: QpRelationship,
    pub item22: Item22Treatment,
    pub rows: Vec<RenderedRow>,
    /// Per-class subtotals in canonical class order.
    pub class_subtotals: Vec<RenderedSubtotal>,
    /// Combined M&I subtotal for `StatementKind::Resource` (excluding Inferred per CRIRSCO/NI 43-101)
    /// or `Total P&P` for `StatementKind::Reserve`.
    pub primary_total: RenderedSubtotal,
    /// Canonical `FMNE` `RDTB` v1 BLAKE3 digest (`PO-HALL-1`).
    pub digest: Digest32,
}

impl RenderedTable {
    /// Hard-wired `false` (`INV-002`, `NONGOAL-003`): a rendered draft is NEVER a filing or claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        RESERVE_DISCLOSURE_CLAIM
    }
}

/// Rounds an exact rational `value` to `sig_figs` (`1..=18`) significant digits in pure integer
/// arithmetic (zero `f64`).
pub fn format_exact_sig_figs(
    value: ExactRatio,
    sig_figs: u8,
    mode: RoundingMode,
) -> Result<String, ReservesError> {
    if !(1..=18).contains(&sig_figs) {
        return Err(ReservesError::invalid(
            "rounding.sig_figs",
            format!("sig_figs must lie in 1..=18, got {sig_figs}"),
        ));
    }
    if value.is_zero() {
        return Ok("0".to_string());
    }
    let neg = value.is_negative();
    let num = value.num().unsigned_abs();
    let den = value.den().unsigned_abs();

    let mut exp = exact_floor_log10(num, den)?;
    let shift = i32::from(sig_figs) - 1 - exp;
    let (sn, sd) = scale_pow10(num, den, shift)?;
    let mut mantissa = round_u128_ratio(sn, sd, mode);

    let ten_s = 10_u128.pow(u32::from(sig_figs));
    if mantissa >= ten_s {
        mantissa /= 10;
        exp += 1;
    }

    let digits = mantissa.to_string();
    let s = usize::from(sig_figs);
    let mut formatted = String::new();
    if neg {
        formatted.push('-');
    }
    if exp >= 0 {
        let int_digits = (exp + 1) as usize;
        if int_digits >= s {
            formatted.push_str(&digits);
            for _ in 0..(int_digits - s) {
                formatted.push('0');
            }
        } else {
            formatted.push_str(&digits[..int_digits]);
            formatted.push('.');
            formatted.push_str(&digits[int_digits..]);
        }
    } else {
        formatted.push_str("0.");
        let leading_zeros = (-exp - 1) as usize;
        for _ in 0..leading_zeros {
            formatted.push('0');
        }
        formatted.push_str(&digits);
    }
    Ok(formatted)
}

/// Rounds an exact rational `value` to `places` (`0..=12`) fixed decimal places in pure integer
/// arithmetic (zero `f64`).
pub fn format_exact_decimals(
    value: ExactRatio,
    places: u8,
    mode: RoundingMode,
) -> Result<String, ReservesError> {
    if places > 12 {
        return Err(ReservesError::invalid(
            "rounding.places",
            format!("decimal places must lie in 0..=12, got {places}"),
        ));
    }
    let neg = value.is_negative();
    let num = value.num().unsigned_abs();
    let den = value.den().unsigned_abs();

    // Split integer and fractional parts BEFORE scaling by 10^places so large integers up to
    // i128::MAX never spuriously overflow u128 during fractional rounding.
    let mut int_part = num / den;
    let rem = num % den;
    let scale = 10_u128.pow(u32::from(places));
    let (sn, sd) = scale_pow10(rem, den, i32::from(places))?;
    let mut frac_part = round_u128_ratio(sn, sd, mode);
    if frac_part >= scale {
        int_part = int_part
            .checked_add(1)
            .ok_or_else(|| ReservesError::invalid("rounding", "integer carry overflow"))?;
        frac_part -= scale;
    }

    let mut out = String::new();
    if neg && (int_part != 0 || frac_part != 0) {
        out.push('-');
    }
    if places == 0 {
        out.push_str(&int_part.to_string());
        return Ok(out);
    }
    let frac_width = usize::from(places);
    out.push_str(&format!("{int_part}.{frac_part:0frac_width$}"));
    Ok(out)
}

/// Formats an [`ExactRatio`] according to a [`NumberRounding`] rule.
pub fn format_exact_number(
    value: ExactRatio,
    rule: NumberRounding,
) -> Result<String, ReservesError> {
    match rule {
        NumberRounding::Exact => Ok(value.to_string()),
        NumberRounding::SignificantDigits { sig_figs, mode } => {
            format_exact_sig_figs(value, sig_figs, mode)
        }
        NumberRounding::DecimalPlaces { places, mode } => {
            format_exact_decimals(value, places, mode)
        }
    }
}

/// Renders an [`EstimateStatement`] into a pure, deterministic [`RenderedTable`] (`PO-HALL-1`, `BD-293`).
///
/// Enforces:
/// - `G-HALL-3`: every classified row covered by recorded [`CompetentPersonAct`]s (`FMINE-REF-304`).
/// - `G-HALL-5`: non-public statements or internal sensitivity refused on `RenderLane::Public` (`FMINE-REF-301`).
/// - `G-HALL-4`: `DisclosureCode::Sk1300` refuses empty `cutoffs` (`FMINE-REF-109`).
/// - `G-HALL-2`: draft reporting codes carry mandatory `DRAFT_STANDARD_BANNER`.
/// - Sums unrounded internal rows FIRST, then applies rounding ONLY on display.
pub fn render_statement_table(
    statement: &EstimateStatement,
    acts: &BTreeMap<String, CompetentPersonAct>,
    spec: &TableRenderSpec,
) -> Result<RenderedTable, ReservesError> {
    // G-HALL-3: validate statement and CP coverage before rendering anything.
    verify_statement_cp_coverage(statement, acts)?;
    spec.rounding.validate()?;

    // G-HALL-5: refuse non-public statement or internal sensitivity on public renderer.
    if spec.lane == RenderLane::Public {
        guard_public_render(statement, spec.contains_internal_sensitivity)?;
    }

    // G-HALL-4: S-K 1300 requires disclosed cut-off grades (and price deck, already validated non-empty).
    if spec.code == DisclosureCode::Sk1300 && statement.cutoffs.is_empty() {
        return Err(ReservesError::invalid(
            "statement.cutoffs",
            "G-HALL-4: S-K 1300 render requires at least one declared CutoffSpec",
        ));
    }

    if spec.metals.is_empty() {
        return Err(ReservesError::invalid(
            "render_spec.metals",
            "at least one metal column must be specified",
        ));
    }
    let mut seen_metals = BTreeSet::new();
    for (metal, _) in &spec.metals {
        check_id("render_spec.metals", metal)?;
        if !seen_metals.insert(metal.as_str()) {
            return Err(ReservesError::invalid(
                "render_spec.metals",
                format!("duplicate metal column '{metal}'"),
            ));
        }
        // Validate stage homogeneity across rows for each requested metal.
        let _ = statement.metal_stage_is_contained(metal)?;
    }

    let factor = match spec.ownership_basis {
        OwnershipBasis::Project100 => ExactRatio::one(),
        OwnershipBasis::Attributable => statement.ownership_share,
    };

    let mut rendered_rows = Vec::with_capacity(statement.rows.len());
    let mut by_class: BTreeMap<ClassificationLabel, Vec<&crate::register::StatementRow>> =
        BTreeMap::new();

    for row in &statement.rows {
        by_class.entry(row.class).or_default().push(row);

        let is_inferred = matches!(
            row.class,
            ClassificationLabel::Resource(ResourceClass::Inferred)
        );
        let grade_rule = if is_inferred {
            spec.rounding.inferred_grade_rounding
        } else {
            spec.rounding.grade_rounding
        };

        let (exact_scaled_tonnes, rounded_tonnes) = match row.tonnes {
            None => (None, "—".to_string()),
            Some(t) => {
                let adj = t.0.checked_mul(factor)?;
                let scaled = adj.checked_div(spec.rounding.tonnes_scale)?;
                let text = format_exact_number(scaled, spec.rounding.tonnes_rounding)?;
                (Some(scaled), text)
            }
        };

        let mut metal_cells = Vec::with_capacity(spec.metals.len());
        for &(ref metal, unit) in &spec.metals {
            let cell = match row.metal_quantity(metal) {
                None => RenderedMetalCell {
                    metal: metal.clone(),
                    unit,
                    exact_scaled_amount: None,
                    rounded_amount: "—".to_string(),
                    exact_grade_gpt: None,
                    rounded_grade_gpt: "—".to_string(),
                },
                Some(qty) => {
                    if qty.unit != unit {
                        return Err(ReservesError::BasisMismatch {
                            detail: format!(
                                "row '{}' metal '{metal}' uses {}, render requested {}",
                                row.row_id,
                                qty.unit.code(),
                                unit.code()
                            ),
                        });
                    }
                    let adj_amt = qty.amount.checked_mul(factor)?;
                    let scaled_amt = adj_amt.checked_div(spec.rounding.metal_scale)?;
                    let rounded_amount =
                        format_exact_number(scaled_amt, spec.rounding.metal_rounding)?;
                    // Grade is intensive: invariant to ownership share factor!
                    let exact_grade_gpt = row.grade_gpt(metal)?;
                    let rounded_grade_gpt = match exact_grade_gpt {
                        None => "—".to_string(),
                        Some(g) => format_exact_number(g, grade_rule)?,
                    };
                    RenderedMetalCell {
                        metal: metal.clone(),
                        unit,
                        exact_scaled_amount: Some(scaled_amt),
                        rounded_amount,
                        exact_grade_gpt,
                        rounded_grade_gpt,
                    }
                }
            };
            metal_cells.push(cell);
        }

        rendered_rows.push(RenderedRow {
            row_id: row.row_id.clone(),
            domain: row.domain.clone(),
            source: row.source,
            route: row.route.clone(),
            point_of_reference: row.point_of_reference,
            metal_stage: row.metal_stage.clone(),
            class: row.class,
            exact_scaled_tonnes,
            rounded_tonnes,
            metals: metal_cells,
        });
    }

    let mut class_subtotals = Vec::with_capacity(by_class.len());
    for (class, class_rows) in &by_class {
        let is_inferred = matches!(
            class,
            ClassificationLabel::Resource(ResourceClass::Inferred)
        );
        let label = class_display_name(*class).to_string();
        class_subtotals.push(build_subtotal(
            &label,
            class_rows,
            factor,
            &spec.metals,
            &spec.rounding,
            is_inferred,
        )?);
    }

    // Primary total: for Reserve => Total P&P (Proved + Probable);
    // for Resource => Total M&I (Measured + Indicated, NEVER adding Inferred per CRIRSCO/NI 43-101!).
    let (primary_label, primary_rows): (&str, Vec<&crate::register::StatementRow>) =
        match statement.kind {
            StatementKind::Reserve => ("Total P&P", statement.rows.iter().collect()),
            StatementKind::Resource => (
                "Total M&I",
                statement
                    .rows
                    .iter()
                    .filter(|r| {
                        !matches!(
                            r.class,
                            ClassificationLabel::Resource(ResourceClass::Inferred)
                        )
                    })
                    .collect(),
            ),
        };
    let primary_total = build_subtotal(
        primary_label,
        &primary_rows,
        factor,
        &spec.metals,
        &spec.rounding,
        false,
    )?;

    let draft_banner = if spec.code.is_draft() {
        Some(DRAFT_STANDARD_BANNER.to_string())
    } else {
        None
    };

    // Canonical PO-HALL-1 digest over source statement digest, code version, rounding rules, and every rendered cell.
    let stmt_digest = statement.content_digest()?;
    let mut enc = Encoder::new_frame(RENDERED_TABLE_TAG, RENDERED_TABLE_VERSION);
    enc.put_fixed(&stmt_digest.0);
    enc.put_u8(spec.code.tag());
    enc.put_u8(match spec.lane {
        RenderLane::Public => 1,
        RenderLane::Internal => 2,
    });
    enc.put_u8(match spec.ownership_basis {
        OwnershipBasis::Project100 => 1,
        OwnershipBasis::Attributable => 2,
    });
    put_ratio(&mut enc, spec.rounding.tonnes_scale);
    encode_number_rounding(&mut enc, spec.rounding.tonnes_rounding);
    put_ratio(&mut enc, spec.rounding.metal_scale);
    encode_number_rounding(&mut enc, spec.rounding.metal_rounding);
    encode_number_rounding(&mut enc, spec.rounding.grade_rounding);
    encode_number_rounding(&mut enc, spec.rounding.inferred_grade_rounding);
    enc.put_str(draft_banner.as_deref().unwrap_or(""));
    put_date(&mut enc, statement.effective_date);
    enc.put_u32(rendered_rows.len() as u32);
    for r in &rendered_rows {
        enc.put_str(&r.row_id);
        enc.put_str(&r.rounded_tonnes);
        enc.put_u32(r.metals.len() as u32);
        for m in &r.metals {
            enc.put_str(&m.metal);
            enc.put_u8(m.unit.tag());
            enc.put_str(&m.rounded_amount);
            enc.put_str(&m.rounded_grade_gpt);
        }
    }
    enc.put_u32(class_subtotals.len() as u32);
    for sub in &class_subtotals {
        encode_subtotal(&mut enc, sub);
    }
    encode_subtotal(&mut enc, &primary_total);
    enc.put_u8(u8::from(RESERVE_DISCLOSURE_CLAIM));
    let digest = blake3_hash(&enc.finish());

    Ok(RenderedTable {
        statement_id: statement.statement_id.clone(),
        deposit_id: statement.deposit_id.clone(),
        effective_date: statement.effective_date,
        kind: statement.kind,
        code: spec.code,
        lane: spec.lane,
        ownership_basis: spec.ownership_basis,
        draft_banner,
        process_inventory: statement.process_inventory,
        resource_inclusion: statement.resource_inclusion,
        price_deck_ref: statement.price_deck_ref.clone(),
        ownership_share: statement.ownership_share,
        qp_relationship: statement.qp_relationship,
        item22: statement.item22,
        rows: rendered_rows,
        class_subtotals,
        primary_total,
        digest,
    })
}

fn build_subtotal(
    label: &str,
    rows: &[&crate::register::StatementRow],
    factor: ExactRatio,
    metals: &[(String, MetalUnit)],
    rounding: &TableRoundingRule,
    is_inferred: bool,
) -> Result<RenderedSubtotal, ReservesError> {
    let grade_rule = if is_inferred {
        rounding.inferred_grade_rounding
    } else {
        rounding.grade_rounding
    };

    let mut total_tonnes = ExactRatio::zero();
    for r in rows {
        if let Some(t) = r.tonnes {
            total_tonnes = total_tonnes.checked_add(t.0)?;
        }
    }
    let adj_tonnes = total_tonnes.checked_mul(factor)?;
    let exact_scaled_tonnes = adj_tonnes.checked_div(rounding.tonnes_scale)?;
    let rounded_tonnes = format_exact_number(exact_scaled_tonnes, rounding.tonnes_rounding)?;

    let mut metal_cells = Vec::with_capacity(metals.len());
    for &(ref metal, unit) in metals {
        let mut metal_sum = ExactQuantity::zero(unit);
        let mut metal_tonnes = ExactRatio::zero();
        let mut any_row = false;
        for r in rows {
            if let Some(qty) = r.metal_quantity(metal) {
                any_row = true;
                metal_sum = metal_sum.checked_add(qty)?;
                if let Some(t) = r.tonnes {
                    metal_tonnes = metal_tonnes.checked_add(t.0)?;
                }
            }
        }
        if !any_row {
            metal_cells.push(RenderedMetalCell {
                metal: metal.clone(),
                unit,
                exact_scaled_amount: None,
                rounded_amount: "—".to_string(),
                exact_grade_gpt: None,
                rounded_grade_gpt: "—".to_string(),
            });
            continue;
        }
        let adj_metal = metal_sum.amount.checked_mul(factor)?;
        let exact_scaled_amount = adj_metal.checked_div(rounding.metal_scale)?;
        let rounded_amount = format_exact_number(exact_scaled_amount, rounding.metal_rounding)?;
        let exact_grade_gpt = if metal_tonnes.is_positive() {
            let grams = metal_sum.amount.checked_mul(unit.grams_per_unit()?)?;
            Some(grams.checked_div(metal_tonnes)?)
        } else {
            None
        };
        let rounded_grade_gpt = match exact_grade_gpt {
            None => "—".to_string(),
            Some(g) => format_exact_number(g, grade_rule)?,
        };
        metal_cells.push(RenderedMetalCell {
            metal: metal.clone(),
            unit,
            exact_scaled_amount: Some(exact_scaled_amount),
            rounded_amount,
            exact_grade_gpt,
            rounded_grade_gpt,
        });
    }

    Ok(RenderedSubtotal {
        label: label.to_string(),
        exact_scaled_tonnes,
        rounded_tonnes,
        metals: metal_cells,
    })
}

fn encode_number_rounding(enc: &mut Encoder, rule: NumberRounding) {
    match rule {
        NumberRounding::Exact => enc.put_u8(1),
        NumberRounding::SignificantDigits { sig_figs, mode } => {
            enc.put_u8(2);
            enc.put_u8(sig_figs);
            enc.put_u8(mode.tag());
        }
        NumberRounding::DecimalPlaces { places, mode } => {
            enc.put_u8(3);
            enc.put_u8(places);
            enc.put_u8(mode.tag());
        }
    }
}

fn encode_subtotal(enc: &mut Encoder, sub: &RenderedSubtotal) {
    enc.put_str(&sub.label);
    put_ratio(enc, sub.exact_scaled_tonnes);
    enc.put_str(&sub.rounded_tonnes);
    enc.put_u32(sub.metals.len() as u32);
    for m in &sub.metals {
        enc.put_str(&m.metal);
        enc.put_u8(m.unit.tag());
        enc.put_str(&m.rounded_amount);
        enc.put_str(&m.rounded_grade_gpt);
    }
}

const fn class_display_name(class: ClassificationLabel) -> &'static str {
    match class {
        ClassificationLabel::Resource(ResourceClass::Measured) => "Measured",
        ClassificationLabel::Resource(ResourceClass::Indicated) => "Indicated",
        ClassificationLabel::Resource(ResourceClass::Inferred) => "Inferred",
        ClassificationLabel::Reserve(crate::register::ReserveClass::Proved) => "Proved",
        ClassificationLabel::Reserve(crate::register::ReserveClass::Probable) => "Probable",
    }
}

/// Computes exact `floor(log10(num / den))` for positive `num, den` without floating point.
fn exact_floor_log10(num: u128, den: u128) -> Result<i32, ReservesError> {
    let q = num / den;
    if q >= 1 {
        let mut t = q;
        let mut exp = 0_i32;
        while t >= 10 {
            t /= 10;
            exp += 1;
        }
        return Ok(exp);
    }
    let mut n = num;
    let mut d = den;
    let mut exp = 0_i32;
    while n < d {
        let g = gcd_u128(10, d);
        d /= g;
        let mult = 10 / g;
        n = n.checked_mul(mult).ok_or_else(|| {
            ReservesError::invalid("rounding", "value too small for exact decimal scaling")
        })?;
        exp -= 1;
        if exp < -36 {
            return Err(ReservesError::invalid(
                "rounding",
                "value below 1e-36 exact decimal scaling bound",
            ));
        }
    }
    Ok(exp)
}

/// Multiplies `num / den` by `10^shift` (or divides if `shift < 0`) with step-wise GCD reduction.
fn scale_pow10(mut num: u128, mut den: u128, shift: i32) -> Result<(u128, u128), ReservesError> {
    if shift > 0 {
        for _ in 0..shift {
            let g = gcd_u128(10, den);
            den /= g;
            let mult = 10 / g;
            num = num.checked_mul(mult).ok_or_else(|| {
                ReservesError::invalid("rounding", "numerator overflow during decimal scaling")
            })?;
        }
    } else if shift < 0 {
        for _ in 0..(-shift) {
            let g = gcd_u128(10, num);
            num /= g;
            let mult = 10 / g;
            den = den.checked_mul(mult).ok_or_else(|| {
                ReservesError::invalid("rounding", "denominator overflow during decimal scaling")
            })?;
        }
    }
    let g = gcd_u128(num, den);
    Ok((num / g, den / g))
}

/// Exact overflow-free integer rounding of `num / den` (`den > 0`).
fn round_u128_ratio(num: u128, den: u128, mode: RoundingMode) -> u128 {
    let q = num / den;
    let r = num % den;
    if r == 0 {
        return q;
    }
    // Compare `2 * r` vs `den` safely via `r` vs `den - r` (zero overflow risk).
    match r.cmp(&(den - r)) {
        Ordering::Less => q,
        Ordering::Greater => q + 1,
        Ordering::Equal => match mode {
            RoundingMode::HalfAwayFromZero => q + 1,
            RoundingMode::HalfToEven => {
                if q.is_multiple_of(2) {
                    q
                } else {
                    q + 1
                }
            }
        },
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn test_exact_sig_figs_and_decimals_edge_cases() {
        // Carry across power-of-10 boundaries: 99.6 -> "100", 0.996 -> "1.0", 9.96 -> "10".
        assert_eq!(
            format_exact_sig_figs(
                ExactRatio::new(996, 10).expect("r"),
                2,
                RoundingMode::HalfAwayFromZero
            )
            .expect("fmt"),
            "100"
        );
        assert_eq!(
            format_exact_sig_figs(
                ExactRatio::new(996, 1000).expect("r"),
                2,
                RoundingMode::HalfAwayFromZero
            )
            .expect("fmt"),
            "1.0"
        );
        assert_eq!(
            format_exact_sig_figs(
                ExactRatio::new(996, 100).expect("r"),
                2,
                RoundingMode::HalfAwayFromZero
            )
            .expect("fmt"),
            "10"
        );
        // Trailing significant zero preserved: 6.00 -> "6.0", 0.050 -> "0.050".
        assert_eq!(
            format_exact_sig_figs(ExactRatio::from_i64(6), 2, RoundingMode::HalfAwayFromZero)
                .expect("fmt"),
            "6.0"
        );
        assert_eq!(
            format_exact_sig_figs(
                ExactRatio::new(5, 100).expect("r"),
                2,
                RoundingMode::HalfAwayFromZero
            )
            .expect("fmt"),
            "0.050"
        );
        // Exact halfway tie-breaking: 2.5 -> "2" (HalfToEven) vs "3" (HalfAwayFromZero).
        assert_eq!(
            format_exact_sig_figs(
                ExactRatio::new(5, 2).expect("r"),
                1,
                RoundingMode::HalfToEven
            )
            .expect("fmt"),
            "2"
        );
        assert_eq!(
            format_exact_sig_figs(
                ExactRatio::new(5, 2).expect("r"),
                1,
                RoundingMode::HalfAwayFromZero
            )
            .expect("fmt"),
            "3"
        );
        // Zero and negative rounding never emit "-0".
        assert_eq!(
            format_exact_decimals(
                ExactRatio::new(-1, 1000).expect("r"),
                2,
                RoundingMode::HalfAwayFromZero
            )
            .expect("fmt"),
            "0.00"
        );
        // Large integer up to i128::MAX never spuriously overflows u128 in format_exact_decimals!
        let big = ExactRatio::from_int(i128::MAX).expect("big");
        assert_eq!(
            format_exact_decimals(big, 12, RoundingMode::HalfAwayFromZero).expect("big fmt"),
            format!("{}.000000000000", i128::MAX)
        );
        // Carry from fractional rounding increments integer part cleanly: 9.999 -> "10.00".
        assert_eq!(
            format_exact_decimals(
                ExactRatio::new(9999, 1000).expect("r"),
                2,
                RoundingMode::HalfAwayFromZero
            )
            .expect("carry"),
            "10.00"
        );
    }
}
