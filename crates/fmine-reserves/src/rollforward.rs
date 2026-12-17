//! Determinism: BitwisePortable
//!
//! Exact, order-independent statement-to-statement reserve roll-forward reconciliation (`BD-222`,
//! `PO-HALL-2`, plan §24.7):
//! - Decomposes year-over-year changes across the seven canonical categories of §24.7
//!   (`Depletion`, `ModelUpdate`, `PriceDeckAndCost`, `CutoffChange`, `ClassConversion`,
//!   `AcquisitionDivestment`, `OwnershipChange`).
//! - Verifies exact conservation (`opening + Σ(drivers) == closing`) in reduced rational
//!   arithmetic ([`ExactRatio`]), refusing any non-zero closure gap with `FMINE-REF-101` (never
//!   inserts a plug row).
//! - Provides exact order-independent multi-factor Shapley attribution
//!   ([`shapley_decompose_factors`]) over `2^k` factor lattices (`1 <= k <= 4`), guaranteeing
//!   zero-residual exactness and complete invariance to factor ordering.

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash};

use crate::ReservesError;
use crate::register::{
    EstimateStatement, ExactQuantity, ExactRatio, MetalUnit, check_id, check_text, put_ratio,
};

/// Canonical roll-forward bridge driver categories (plan §24.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RollForwardDriverKind {
    Depletion,
    ModelUpdate,
    PriceDeckAndCost,
    CutoffChange,
    ClassConversion,
    AcquisitionDivestment,
    OwnershipChange,
}

impl RollForwardDriverKind {
    #[must_use]
    pub const fn tag(self) -> u8 {
        match self {
            Self::Depletion => 1,
            Self::ModelUpdate => 2,
            Self::PriceDeckAndCost => 3,
            Self::CutoffChange => 4,
            Self::ClassConversion => 5,
            Self::AcquisitionDivestment => 6,
            Self::OwnershipChange => 7,
        }
    }

    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Depletion => "depletion",
            Self::ModelUpdate => "model_update",
            Self::PriceDeckAndCost => "price_deck_and_cost",
            Self::CutoffChange => "cutoff_change",
            Self::ClassConversion => "class_conversion",
            Self::AcquisitionDivestment => "acquisition_divestment",
            Self::OwnershipChange => "ownership_change",
        }
    }
}

/// One cited driver in a statement-to-statement reserve roll-forward (`PO-HALL-2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollForwardDriver {
    pub driver_id: String,
    pub kind: RollForwardDriverKind,
    /// Signed exact metal change in the reconciliation's unit (negative for depletion).
    pub metal_delta: ExactQuantity,
    /// Optional signed exact dry-tonne change.
    pub tonnage_delta: Option<ExactRatio>,
    pub note: String,
    /// Content digest of the underlying evidence (as-mined volume, deck, cutoff, or Shapley lattice).
    pub evidence_digest: Digest32,
}

impl RollForwardDriver {
    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("driver.driver_id", &self.driver_id)?;
        check_text("driver.note", &self.note)?;
        if self.kind == RollForwardDriverKind::Depletion && self.metal_delta.amount.is_positive() {
            return Err(ReservesError::invalid(
                "driver.metal_delta",
                format!(
                    "depletion driver '{}' must be <= 0, got {}",
                    self.driver_id, self.metal_delta.amount
                ),
            ));
        }
        if self.evidence_digest.0 == [0u8; 32] {
            return Err(ReservesError::invalid(
                "driver.evidence_digest",
                format!(
                    "driver '{}' requires a non-zero evidence_digest",
                    self.driver_id
                ),
            ));
        }
        Ok(())
    }
}

/// Named reserve replacement ratio definitions (plan §21.6, §24.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReserveReplacementDef {
    /// `(net_change + |depletion|) / |depletion|` — net additions (including negative revisions) divided by depletion.
    NetAdditionsOverDepletion,
    /// Signed additions excluding acquisitions, divestments and changes of interest,
    /// divided by mined depletion on the same metal and ownership basis (§24.7).
    NetExcludingTransactionsOverDepletion,
    /// `(Σ positive non-depletion drivers) / |depletion|` — gross positive additions divided by depletion.
    GrossAdditionsOverDepletion,
}

/// Verified, canonical, order-independent statement-to-statement reconciliation (`PO-HALL-2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementReconciliation {
    pub deposit_id: String,
    pub opening_statement_id: String,
    pub closing_statement_id: String,
    pub metal: String,
    pub unit: MetalUnit,
    pub opening_metal: ExactQuantity,
    pub closing_metal: ExactQuantity,
    pub net_change: ExactQuantity,
    /// Drivers canonically sorted by `(kind, driver_id)` so output and digest are order-independent.
    pub drivers: Vec<RollForwardDriver>,
    /// Exact summed metal delta per [`RollForwardDriverKind`].
    pub by_kind: BTreeMap<RollForwardDriverKind, ExactRatio>,
    /// Exact closure residual (`closing - (opening + Σ drivers)`); ALWAYS zero on `Ok`.
    pub closure_gap: ExactRatio,
    /// Canonical BLAKE3 digest of the `FMNE` `RSRF` v1 reconciliation frame.
    pub digest: Digest32,
}

impl StatementReconciliation {
    /// Returns the exact total metal delta attributed to `kind` (zero if no driver of that kind).
    #[must_use]
    pub fn delta_for_kind(&self, kind: RollForwardDriverKind) -> ExactRatio {
        self.by_kind
            .get(&kind)
            .copied()
            .unwrap_or_else(ExactRatio::zero)
    }
}

/// Reconciles `opening` to `closing` for `metal` in `unit` against `drivers` (`PO-HALL-2`).
///
/// Guarantees:
/// - Validates both statements, deposit/kind equality, strict chronological progression
///   (`closing.effective_date > opening.effective_date`), unique `driver_id`s, and unit homogeneity.
/// - Sums drivers in canonical `(kind, driver_id)` order using exact [`ExactRatio`] arithmetic.
/// - Refuses (`FMINE-REF-101`, `ReservesError::Conservation`) if `opening + Σ(drivers) != closing`
///   (zero plug rows).
/// - Completely order-independent: permuting `drivers` yields an identical `StatementReconciliation`
///   and identical BLAKE3 `digest`.
pub fn reconcile_statements(
    opening: &EstimateStatement,
    closing: &EstimateStatement,
    metal: &str,
    unit: MetalUnit,
    drivers: &[RollForwardDriver],
) -> Result<StatementReconciliation, ReservesError> {
    opening.validate()?;
    closing.validate()?;
    check_id("reconcile.metal", metal)?;

    if opening.deposit_id != closing.deposit_id {
        return Err(ReservesError::BasisMismatch {
            detail: format!(
                "opening deposit '{}' != closing deposit '{}'",
                opening.deposit_id, closing.deposit_id
            ),
        });
    }
    if opening.kind != closing.kind {
        return Err(ReservesError::BasisMismatch {
            detail: format!(
                "opening kind {:?} != closing kind {:?}",
                opening.kind, closing.kind
            ),
        });
    }
    if closing.effective_date <= opening.effective_date {
        return Err(ReservesError::invalid(
            "closing.effective_date",
            format!(
                "closing date {} must strictly follow opening date {}",
                closing.effective_date, opening.effective_date
            ),
        ));
    }

    let open_stage = opening.metal_stage_is_contained(metal)?;
    let close_stage = closing.metal_stage_is_contained(metal)?;
    if let (Some(a), Some(b)) = (open_stage, close_stage)
        && a != b
    {
        return Err(ReservesError::BasisMismatch {
            detail: format!(
                "opening statement '{}' and closing statement '{}' disagree on Contained vs Recoverable metal stage for '{metal}'",
                opening.statement_id, closing.statement_id
            ),
        });
    }

    let opening_metal = opening.total_metal(metal, unit)?;
    let closing_metal = closing.total_metal(metal, unit)?;
    let net_change = closing_metal.checked_sub(opening_metal)?;

    let mut canonical_drivers: Vec<RollForwardDriver> = Vec::with_capacity(drivers.len());
    let mut seen_ids = BTreeSet::new();
    for d in drivers {
        d.validate()?;
        if d.metal_delta.unit != unit {
            return Err(ReservesError::BasisMismatch {
                detail: format!(
                    "driver '{}' uses unit {}, expected {}",
                    d.driver_id,
                    d.metal_delta.unit.code(),
                    unit.code()
                ),
            });
        }
        if !seen_ids.insert(d.driver_id.as_str()) {
            return Err(ReservesError::invalid(
                "drivers",
                format!("duplicate driver_id '{}'", d.driver_id),
            ));
        }
        canonical_drivers.push(d.clone());
    }
    canonical_drivers.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| a.driver_id.cmp(&b.driver_id))
    });

    let mut by_kind: BTreeMap<RollForwardDriverKind, ExactRatio> = BTreeMap::new();
    let mut driver_sum = ExactRatio::zero();
    for d in &canonical_drivers {
        driver_sum = driver_sum.checked_add(d.metal_delta.amount)?;
        let entry = by_kind.entry(d.kind).or_insert_with(ExactRatio::zero);
        *entry = entry.checked_add(d.metal_delta.amount)?;
    }

    let expected_closing = opening_metal.amount.checked_add(driver_sum)?;
    let closure_gap = closing_metal.amount.checked_sub(expected_closing)?;
    if !closure_gap.is_zero() {
        return Err(ReservesError::Conservation {
            detail: format!(
                "statement roll-forward '{}' -> '{}' ({metal} {}): opening {} + drivers {} = {}, closing {} (exact closure gap {})",
                opening.statement_id,
                closing.statement_id,
                unit.code(),
                opening_metal.amount,
                driver_sum,
                expected_closing,
                closing_metal.amount,
                closure_gap
            ),
        });
    }

    let opening_digest = opening.content_digest()?;
    let closing_digest = closing.content_digest()?;
    let mut enc = Encoder::new_frame(*b"RSRF", 1);
    enc.put_str(&opening.deposit_id);
    enc.put_str(&opening.statement_id);
    enc.put_fixed(&opening_digest.0);
    enc.put_str(&closing.statement_id);
    enc.put_fixed(&closing_digest.0);
    enc.put_str(metal);
    enc.put_u8(unit.tag());
    put_ratio(&mut enc, opening_metal.amount);
    put_ratio(&mut enc, closing_metal.amount);
    put_ratio(&mut enc, net_change.amount);
    enc.put_u32(canonical_drivers.len() as u32);
    for d in &canonical_drivers {
        enc.put_u8(d.kind.tag());
        enc.put_str(&d.driver_id);
        put_ratio(&mut enc, d.metal_delta.amount);
        match d.tonnage_delta {
            None => enc.put_u8(0),
            Some(t) => {
                enc.put_u8(1);
                put_ratio(&mut enc, t);
            }
        }
        enc.put_str(&d.note);
        enc.put_fixed(&d.evidence_digest.0);
    }
    let digest = blake3_hash(&enc.finish());

    Ok(StatementReconciliation {
        deposit_id: opening.deposit_id.clone(),
        opening_statement_id: opening.statement_id.clone(),
        closing_statement_id: closing.statement_id.clone(),
        metal: metal.to_string(),
        unit,
        opening_metal,
        closing_metal,
        net_change,
        drivers: canonical_drivers,
        by_kind,
        closure_gap,
        digest,
    })
}

/// Computes the exact reserve replacement ratio under a named definition (plan §21.6, §24.7).
/// Refuses (`FMINE-REF-109`) if mined depletion is zero or positive (cannot divide by zero depletion).
pub fn compute_reserve_replacement(
    rec: &StatementReconciliation,
    def: ReserveReplacementDef,
) -> Result<ExactRatio, ReservesError> {
    let depletion_signed = rec.delta_for_kind(RollForwardDriverKind::Depletion);
    let depletion_mag = depletion_signed.checked_neg()?;
    if !depletion_mag.is_positive() {
        return Err(ReservesError::invalid(
            "reconciliation.depletion",
            format!(
                "reserve replacement requires negative depletion delta, got {depletion_signed}"
            ),
        ));
    }
    let additions = match def {
        ReserveReplacementDef::NetAdditionsOverDepletion => {
            rec.net_change.amount.checked_add(depletion_mag)?
        }
        ReserveReplacementDef::NetExcludingTransactionsOverDepletion => rec
            .by_kind
            .iter()
            .filter(|(kind, _)| {
                !matches!(
                    kind,
                    RollForwardDriverKind::Depletion
                        | RollForwardDriverKind::AcquisitionDivestment
                        | RollForwardDriverKind::OwnershipChange
                )
            })
            .try_fold(ExactRatio::zero(), |sum, (_, delta)| {
                sum.checked_add(*delta)
            })?,
        ReserveReplacementDef::GrossAdditionsOverDepletion => {
            let mut gross = ExactRatio::zero();
            for d in &rec.drivers {
                if d.kind != RollForwardDriverKind::Depletion && d.metal_delta.amount.is_positive()
                {
                    gross = gross.checked_add(d.metal_delta.amount)?;
                }
            }
            gross
        }
    };
    additions.checked_div(depletion_mag)
}

/// Specification of one factor axis in a multi-factor order-independent Shapley decomposition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactorSpec {
    pub driver_id: String,
    pub kind: RollForwardDriverKind,
    pub note: String,
}

/// Exact order-independent Shapley decomposition over a `2^k` factor lattice (`1 <= k <= 4`,
/// plan §24.7, `PO-HALL-2`).
///
/// `state_values` maps every bitmask `mask ∈ 0..(1 << k)` (where bit `i` set means factor
/// `factors[i]` is switched from its opening setting to its closing setting) to the exact metal
/// quantity evaluated at that factor combination.
///
/// Guarantees:
/// - Exact zero-residual sum: `Σ φ_i == v((1 << k) - 1) - v(0)`.
/// - Complete permutation invariance: reordering `factors` (with correspondingly remapped bitmasks)
///   produces the exact same [`ExactRatio`] for each factor.
/// - Returned drivers are canonically sorted by `(kind, driver_id)` and carry a deterministic
///   `evidence_digest` committing to the sorted `(kind, mask_set, value)` lattice.
pub fn shapley_decompose_factors(
    factors: &[FactorSpec],
    state_values: &BTreeMap<u8, ExactQuantity>,
    unit: MetalUnit,
) -> Result<Vec<RollForwardDriver>, ReservesError> {
    let k = factors.len();
    if k == 0 || k > 4 {
        return Err(ReservesError::invalid(
            "shapley.factors",
            format!("expected 1..=4 orthogonal factors, got {k}"),
        ));
    }
    let mut seen_ids = BTreeSet::new();
    let mut seen_kinds = BTreeSet::new();
    for f in factors {
        check_id("shapley.factor.driver_id", &f.driver_id)?;
        check_text("shapley.factor.note", &f.note)?;
        if !seen_ids.insert(f.driver_id.as_str()) {
            return Err(ReservesError::invalid(
                "shapley.factors",
                format!("duplicate factor driver_id '{}'", f.driver_id),
            ));
        }
        if !seen_kinds.insert(f.kind) {
            return Err(ReservesError::invalid(
                "shapley.factors",
                format!("duplicate factor kind {:?} in one Shapley lattice", f.kind),
            ));
        }
    }

    let n_states = 1usize << k;
    if state_values.len() != n_states {
        return Err(ReservesError::BasisMismatch {
            detail: format!(
                "Shapley lattice for {k} factors requires exactly {n_states} state masks, got {}",
                state_values.len()
            ),
        });
    }
    for mask in 0..(n_states as u8) {
        let Some(q) = state_values.get(&mask) else {
            return Err(ReservesError::BasisMismatch {
                detail: format!("Shapley lattice missing bitmask {mask:#06b}"),
            });
        };
        if q.unit != unit {
            return Err(ReservesError::BasisMismatch {
                detail: format!(
                    "Shapley lattice mask {mask:#06b} uses unit {}, expected {}",
                    q.unit.code(),
                    unit.code()
                ),
            });
        }
    }

    // Build an order-independent evidence digest over subsets keyed by canonical sorted factor kinds.
    let mut canonical_lattice: Vec<(Vec<u8>, ExactRatio)> = Vec::with_capacity(n_states);
    for mask in 0..(n_states as u8) {
        let mut active_kinds: Vec<u8> = (0..k)
            .filter(|&i| (mask & (1u8 << i)) != 0)
            .map(|i| factors[i].kind.tag())
            .collect();
        active_kinds.sort_unstable();
        if let Some(q) = state_values.get(&mask) {
            canonical_lattice.push((active_kinds, q.amount));
        }
    }
    canonical_lattice.sort_by(|a, b| a.0.cmp(&b.0));

    let mut enc = Encoder::new_frame(*b"SHPL", 1);
    enc.put_u8(unit.tag());
    enc.put_u32(canonical_lattice.len() as u32);
    for (subset, val) in &canonical_lattice {
        enc.put_u32(subset.len() as u32);
        for &tag in subset {
            enc.put_u8(tag);
        }
        put_ratio(&mut enc, *val);
    }
    let lattice_digest = blake3_hash(&enc.finish());

    let k_fact = factorial(k);
    let mut out = Vec::with_capacity(k);
    for (i, factor) in factors.iter().enumerate() {
        let bit = 1u8 << i;
        let mut phi = ExactRatio::zero();
        for mask in 0..(n_states as u8) {
            if (mask & bit) != 0 {
                continue;
            }
            let s_size = mask.count_ones() as usize;
            let weight_num = factorial(s_size) * factorial(k - 1 - s_size);
            let weight = ExactRatio::new(weight_num, k_fact)?;
            let v_without = state_values
                .get(&mask)
                .ok_or_else(|| ReservesError::BasisMismatch {
                    detail: "missing Shapley mask".to_string(),
                })?
                .amount;
            let v_with = state_values
                .get(&(mask | bit))
                .ok_or_else(|| ReservesError::BasisMismatch {
                    detail: "missing Shapley mask".to_string(),
                })?
                .amount;
            let marginal = v_with.checked_sub(v_without)?;
            let term = weight.checked_mul(marginal)?;
            phi = phi.checked_add(term)?;
        }
        out.push(RollForwardDriver {
            driver_id: factor.driver_id.clone(),
            kind: factor.kind,
            metal_delta: ExactQuantity::new(phi, unit),
            tonnage_delta: None,
            note: factor.note.clone(),
            evidence_digest: lattice_digest,
        });
    }

    out.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| a.driver_id.cmp(&b.driver_id))
    });
    Ok(out)
}

const fn factorial(n: usize) -> i128 {
    match n {
        0 | 1 => 1,
        2 => 2,
        3 => 6,
        4 => 24,
        _ => 1,
    }
}

/// Declarative TOML schema identifier for `fmine reserves rollforward --worksheet <path>`.
pub const ROLLFORWARD_WORKSHEET_SCHEMA: &str = "fmine.reserves-rollforward.v1";

/// Verified output of evaluating a declarative reserve roll-forward TOML worksheet (`PO-HALL-2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollForwardWorksheetReport {
    pub reconciliation: StatementReconciliation,
    pub shapley_drivers: Vec<RollForwardDriver>,
    pub replacement_net: Option<ExactRatio>,
    pub replacement_gross: Option<ExactRatio>,
    pub replacement_net_excluding_transactions: Option<ExactRatio>,
    pub json: String,
    pub markdown: String,
}

impl RollForwardWorksheetReport {
    /// Hard-wired `false` (`INV-002`, `G-HALL-1`): never emits a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        crate::RESERVE_DISCLOSURE_CLAIM
    }
}

fn parse_driver_kind(field: &str, raw: &str) -> Result<RollForwardDriverKind, ReservesError> {
    match raw {
        "depletion" => Ok(RollForwardDriverKind::Depletion),
        "model_update" => Ok(RollForwardDriverKind::ModelUpdate),
        "price_deck_and_cost" => Ok(RollForwardDriverKind::PriceDeckAndCost),
        "cutoff_change" => Ok(RollForwardDriverKind::CutoffChange),
        "class_conversion" => Ok(RollForwardDriverKind::ClassConversion),
        "acquisition_divestment" => Ok(RollForwardDriverKind::AcquisitionDivestment),
        "ownership_change" => Ok(RollForwardDriverKind::OwnershipChange),
        other => Err(ReservesError::invalid(
            field,
            format!("unsupported roll-forward driver kind '{other}'"),
        )),
    }
}

/// Evaluates a strict-TOML reserve roll-forward worksheet (`PO-HALL-2`, `G-HALL-3`, `INV-002`,
/// `INV-005`), running exact `CompetentPersonAct` coverage checks, optional multi-factor Shapley
/// attribution (`1 <= k <= 4`), zero-plug exact statement reconciliation, and reserve-replacement
/// ratios.
pub fn evaluate_rollforward_worksheet(
    toml_text: &str,
) -> Result<RollForwardWorksheetReport, ReservesError> {
    use std::fmt::Write as _;

    use fmine_registry::toml_subset::parse_subset;

    use crate::register::{
        Item22Treatment, ProcessInventoryInclusion, QpRelationship, ResourceInclusion,
        SnapshotTriple, StatementKind, WORKSHEET_NO_CLAIM, check_allowed_fields,
        check_allowed_tables, escape_json, escape_md_cell, guard_public_render, opt_str,
        parse_bool_str, parse_confidentiality_str, parse_cp_act_id_list, parse_cp_acts_from_doc,
        parse_date_ymd, parse_digest32_hex, parse_exact_ratio, parse_metal_unit,
        parse_process_inventory, parse_statement_kind, parse_statement_row, req_int, req_str,
        verify_statement_cp_coverage,
    };

    let doc = parse_subset(toml_text)
        .map_err(|e| ReservesError::invalid("worksheet.toml", e.to_string()))?;
    check_allowed_fields(
        "rollforward.top",
        &doc.top,
        &[
            "schema",
            "deposit_id",
            "kind",
            "metal",
            "unit",
            "lane",
            "confidentiality",
            "contains_internal_sensitivity",
            "process_inventory",
            "opening_id",
            "ownership_basis",
            "opening_date",
            "opening_price_deck",
            "opening_ownership_share",
            "opening_evidence_cut",
            "opening_spec_hash",
            "opening_projection_receipt",
            "opening_cp_acts",
            "closing_id",
            "closing_date",
            "closing_price_deck",
            "closing_ownership_share",
            "closing_evidence_cut",
            "closing_spec_hash",
            "closing_projection_receipt",
            "closing_cp_acts",
        ],
    )?;
    check_allowed_tables(
        &doc,
        &[
            "cp_act",
            "cp_decision",
            "opening_row",
            "closing_row",
            "driver",
            "factor",
            "lattice",
        ],
    )?;

    let schema = req_str(&doc.top, "rollforward.top", "schema")?;
    if schema != ROLLFORWARD_WORKSHEET_SCHEMA {
        return Err(ReservesError::invalid(
            "rollforward.schema",
            format!("expected schema '{ROLLFORWARD_WORKSHEET_SCHEMA}', got '{schema}'"),
        ));
    }

    let deposit_id = req_str(&doc.top, "rollforward.top", "deposit_id")?;
    let kind = parse_statement_kind(
        "rollforward.kind",
        req_str(&doc.top, "rollforward.top", "kind")?,
    )?;
    let metal = req_str(&doc.top, "rollforward.top", "metal")?;
    let unit = parse_metal_unit(
        "rollforward.unit",
        req_str(&doc.top, "rollforward.top", "unit")?,
    )?;
    let process_inventory = match opt_str(&doc.top, "rollforward.top", "process_inventory")? {
        Some(raw) => parse_process_inventory("rollforward.process_inventory", raw)?,
        None => ProcessInventoryInclusion::Excluded,
    };
    let lane_is_public = match opt_str(&doc.top, "rollforward.top", "lane")?.unwrap_or("public") {
        "public" => true,
        "internal" => false,
        other => {
            return Err(ReservesError::invalid(
                "rollforward.lane",
                format!(
                    "unsupported roll-forward lane '{other}' (expected 'public' or 'internal')"
                ),
            ));
        }
    };
    let confidentiality = parse_confidentiality_str(
        "rollforward.confidentiality",
        opt_str(&doc.top, "rollforward.top", "confidentiality")?.unwrap_or("public"),
    )?;
    let contains_internal_sensitivity =
        match opt_str(&doc.top, "rollforward.top", "contains_internal_sensitivity")? {
            Some(s) => parse_bool_str("rollforward.contains_internal_sensitivity", s)?,
            None => false,
        };

    let cp_acts = parse_cp_acts_from_doc(&doc, deposit_id)?;
    let default_cp_ids: Vec<String> = cp_acts.keys().cloned().collect();
    let parse_cp_id_list = |key: &str| -> Result<Vec<String>, ReservesError> {
        match opt_str(&doc.top, "rollforward.top", key)? {
            Some(raw) => parse_cp_act_id_list(key, raw),
            None => Ok(default_cp_ids.clone()),
        }
    };

    let mut opening_rows = Vec::new();
    for row in doc.rows_of("opening_row") {
        opening_rows.push(parse_statement_row(
            row,
            "opening_row",
            Some(metal),
            Some(unit),
            Vec::new(),
        )?);
    }
    let mut closing_rows = Vec::new();
    for row in doc.rows_of("closing_row") {
        closing_rows.push(parse_statement_row(
            row,
            "closing_row",
            Some(metal),
            Some(unit),
            Vec::new(),
        )?);
    }

    // DESIGN (bd-m23m). Quantities are already on the declared basis. Applying
    // the interests to an attributable series again would count ownership twice.
    let basis = opt_str(&doc.top, "rollforward.top", "ownership_basis")?;
    if !matches!(basis, None | Some("project_100" | "attributable")) {
        return Err(ReservesError::BasisMismatch {
            detail: "use project_100 or attributable for both statements and drivers".into(),
        });
    }
    let share = |field| {
        opt_str(&doc.top, "rollforward.top", field)?
            .map(|raw| parse_exact_ratio(field, raw))
            .transpose()
    };
    let opening_share = share("opening_ownership_share")?;
    let closing_share = share("closing_ownership_share")?;
    if basis == Some("attributable") && (opening_share.is_none() || closing_share.is_none()) {
        return Err(ReservesError::BasisMismatch {
            detail: "attributable roll-forward requires both ownership shares".into(),
        });
    }

    let opening = EstimateStatement {
        statement_id: req_str(&doc.top, "rollforward.top", "opening_id")?.to_string(),
        deposit_id: deposit_id.to_string(),
        effective_date: parse_date_ymd(
            "opening_date",
            req_str(&doc.top, "rollforward.top", "opening_date")?,
        )?,
        kind,
        snapshot: SnapshotTriple {
            evidence_cut: parse_digest32_hex(
                "opening_evidence_cut",
                req_str(&doc.top, "rollforward.top", "opening_evidence_cut")?,
            )?,
            spec_hash: parse_digest32_hex(
                "opening_spec_hash",
                req_str(&doc.top, "rollforward.top", "opening_spec_hash")?,
            )?,
            projection_receipt_hashes: vec![parse_digest32_hex(
                "opening_projection_receipt",
                req_str(&doc.top, "rollforward.top", "opening_projection_receipt")?,
            )?],
        },
        process_inventory,
        price_deck_ref: req_str(&doc.top, "rollforward.top", "opening_price_deck")?.to_string(),
        cutoffs: Vec::new(),
        ownership_share: opening_share.unwrap_or_else(ExactRatio::one),
        resource_inclusion: ResourceInclusion::Exclusive,
        qp_relationship: QpRelationship::Employee,
        item22: Item22Treatment::ProducingIssuerExemption,
        rows: opening_rows,
        cp_acts: parse_cp_id_list("opening_cp_acts")?,
        mnpi: confidentiality.clone(),
        supersedes: None,
    };

    let closing = EstimateStatement {
        statement_id: req_str(&doc.top, "rollforward.top", "closing_id")?.to_string(),
        deposit_id: deposit_id.to_string(),
        effective_date: parse_date_ymd(
            "closing_date",
            req_str(&doc.top, "rollforward.top", "closing_date")?,
        )?,
        kind,
        snapshot: SnapshotTriple {
            evidence_cut: parse_digest32_hex(
                "closing_evidence_cut",
                req_str(&doc.top, "rollforward.top", "closing_evidence_cut")?,
            )?,
            spec_hash: parse_digest32_hex(
                "closing_spec_hash",
                req_str(&doc.top, "rollforward.top", "closing_spec_hash")?,
            )?,
            projection_receipt_hashes: vec![parse_digest32_hex(
                "closing_projection_receipt",
                req_str(&doc.top, "rollforward.top", "closing_projection_receipt")?,
            )?],
        },
        process_inventory,
        price_deck_ref: req_str(&doc.top, "rollforward.top", "closing_price_deck")?.to_string(),
        cutoffs: Vec::new(),
        ownership_share: closing_share.unwrap_or_else(ExactRatio::one),
        resource_inclusion: ResourceInclusion::Exclusive,
        qp_relationship: QpRelationship::Employee,
        item22: Item22Treatment::ProducingIssuerExemption,
        rows: closing_rows,
        cp_acts: parse_cp_id_list("closing_cp_acts")?,
        mnpi: confidentiality,
        supersedes: Some(opening.statement_id.clone()),
    };

    // Enforce G-HALL-3 human CompetentPersonAct coverage and G-HALL-5 MNPI wall before reconciling.
    verify_statement_cp_coverage(&opening, &cp_acts)?;
    verify_statement_cp_coverage(&closing, &cp_acts)?;
    if lane_is_public {
        guard_public_render(&opening, contains_internal_sensitivity)?;
        guard_public_render(&closing, contains_internal_sensitivity)?;
    }

    let mut drivers = Vec::new();
    for row in doc.rows_of("driver") {
        check_allowed_fields(
            "driver",
            &row.fields,
            &[
                "driver_id",
                "kind",
                "metal_delta",
                "tonnage_delta",
                "note",
                "evidence_digest",
            ],
        )?;
        let driver_id = req_str(&row.fields, "driver", "driver_id")?.to_string();
        let dkind = parse_driver_kind("driver.kind", req_str(&row.fields, "driver", "kind")?)?;
        let delta = parse_exact_ratio(
            "driver.metal_delta",
            req_str(&row.fields, "driver", "metal_delta")?,
        )?;
        let tonnage_delta = match opt_str(&row.fields, "driver", "tonnage_delta")? {
            Some(raw) => Some(parse_exact_ratio("driver.tonnage_delta", raw)?),
            None => None,
        };
        let note = req_str(&row.fields, "driver", "note")?.to_string();
        let evidence_digest = parse_digest32_hex(
            "driver.evidence_digest",
            req_str(&row.fields, "driver", "evidence_digest")?,
        )?;
        drivers.push(RollForwardDriver {
            driver_id,
            kind: dkind,
            metal_delta: ExactQuantity::new(delta, unit),
            tonnage_delta,
            note,
            evidence_digest,
        });
    }

    let mut factors = Vec::new();
    for row in doc.rows_of("factor") {
        check_allowed_fields("factor", &row.fields, &["driver_id", "kind", "note"])?;
        factors.push(FactorSpec {
            driver_id: req_str(&row.fields, "factor", "driver_id")?.to_string(),
            kind: parse_driver_kind("factor.kind", req_str(&row.fields, "factor", "kind")?)?,
            note: req_str(&row.fields, "factor", "note")?.to_string(),
        });
    }
    let mut lattice: BTreeMap<u8, ExactQuantity> = BTreeMap::new();
    for row in doc.rows_of("lattice") {
        check_allowed_fields("lattice", &row.fields, &["mask", "metal_qty"])?;
        let mask_i64 = req_int(&row.fields, "lattice", "mask")?;
        let mask = u8::try_from(mask_i64).map_err(|_| {
            ReservesError::invalid("lattice.mask", format!("mask {mask_i64} out of u8 range"))
        })?;
        let qty = parse_exact_ratio(
            "lattice.metal_qty",
            req_str(&row.fields, "lattice", "metal_qty")?,
        )?;
        if lattice
            .insert(mask, ExactQuantity::new(qty, unit))
            .is_some()
        {
            return Err(ReservesError::BasisMismatch {
                detail: format!("duplicate Shapley lattice mask {mask}"),
            });
        }
    }

    let shapley_drivers = if !factors.is_empty() || !lattice.is_empty() {
        let computed = shapley_decompose_factors(&factors, &lattice, unit)?;
        drivers.extend(computed.iter().cloned());
        computed
    } else {
        Vec::new()
    };

    let rec = reconcile_statements(&opening, &closing, metal, unit, &drivers)?;
    let ownership_driver = rec
        .by_kind
        .contains_key(&RollForwardDriverKind::OwnershipChange);
    if basis == Some("project_100") && ownership_driver {
        return Err(ReservesError::BasisMismatch {
            detail: "an ownership change cannot move full-project metal".into(),
        });
    }
    if basis == Some("attributable") && opening_share != closing_share && !ownership_driver {
        return Err(ReservesError::BasisMismatch {
            detail: "a changed interest needs a cited ownership_change driver".into(),
        });
    }
    let (replacement_net, replacement_gross) = if rec
        .delta_for_kind(RollForwardDriverKind::Depletion)
        .is_negative()
    {
        (
            Some(compute_reserve_replacement(
                &rec,
                ReserveReplacementDef::NetAdditionsOverDepletion,
            )?),
            Some(compute_reserve_replacement(
                &rec,
                ReserveReplacementDef::GrossAdditionsOverDepletion,
            )?),
        )
    } else {
        (None, None)
    };

    let replacement_net_excluding_transactions = if basis.is_some() && replacement_net.is_some() {
        Some(compute_reserve_replacement(
            &rec,
            ReserveReplacementDef::NetExcludingTransactionsOverDepletion,
        )?)
    } else {
        None
    };

    let by_kind_json: Vec<String> = rec
        .by_kind
        .iter()
        .map(|(k, v)| format!("\"{}\":\"{}\"", k.code(), v))
        .collect();
    let drivers_json: Vec<String> = rec
        .drivers
        .iter()
        .map(|d| {
            let ton_json = match d.tonnage_delta {
                Some(t) => format!("\"{t}\""),
                None => "null".to_string(),
            };
            format!(
                "{{\"driver_id\":\"{}\",\"kind\":\"{}\",\"metal_delta\":\"{}\",\"unit\":\"{}\",\"tonnage_delta\":{ton_json},\"note\":\"{}\",\"evidence_digest\":\"{}\"}}",
                escape_json(&d.driver_id),
                d.kind.code(),
                d.metal_delta.amount,
                d.metal_delta.unit.code(),
                escape_json(&d.note),
                d.evidence_digest,
            )
        })
        .collect();
    let shapley_ids_json: Vec<String> = shapley_drivers
        .iter()
        .map(|d| format!("\"{}\"", escape_json(&d.driver_id)))
        .collect();
    let ratio_json = |value: Option<ExactRatio>| {
        value.map_or_else(|| "null".to_string(), |r| format!("\"{r}\""))
    };
    let rep_net_json = ratio_json(replacement_net);
    let rep_gross_json = ratio_json(replacement_gross);
    let basis_label = basis.unwrap_or("undeclared");
    let context = format!(
        r#""kind":"{}","ownership_basis":"{basis_label}","opening_ownership_share":{},"closing_ownership_share":{},"opening_date":"{}","closing_date":"{}","opening_price_deck":"{}","closing_price_deck":"{}","replacement_net_excluding_transactions":{}"#,
        match kind {
            StatementKind::Reserve => "reserve",
            StatementKind::Resource => "resource",
        },
        ratio_json(opening_share),
        ratio_json(closing_share),
        opening.effective_date,
        closing.effective_date,
        escape_json(&opening.price_deck_ref),
        escape_json(&closing.price_deck_ref),
        ratio_json(replacement_net_excluding_transactions)
    );

    let json = format!(
        "{{\"schema\":\"{ROLLFORWARD_WORKSHEET_SCHEMA}\",{context},\"deposit_id\":\"{}\",\"opening_statement_id\":\"{}\",\"closing_statement_id\":\"{}\",\"metal\":\"{}\",\"unit\":\"{}\",\"opening_metal\":\"{}\",\"closing_metal\":\"{}\",\"net_change\":\"{}\",\"closure_gap\":\"{}\",\"by_kind\":{{{}}},\"drivers\":[{}],\"shapley_driver_ids\":[{}],\"replacement_net\":{rep_net_json},\"replacement_gross\":{rep_gross_json},\"rsrf_digest\":\"{}\",\"reserve_disclosure_claim\":false,\"no_claim\":\"{}\"}}",
        escape_json(&rec.deposit_id),
        escape_json(&rec.opening_statement_id),
        escape_json(&rec.closing_statement_id),
        escape_json(&rec.metal),
        rec.unit.code(),
        rec.opening_metal.amount,
        rec.closing_metal.amount,
        rec.net_change.amount,
        rec.closure_gap,
        by_kind_json.join(","),
        drivers_json.join(","),
        shapley_ids_json.join(","),
        rec.digest,
        escape_json(WORKSHEET_NO_CLAIM),
    );

    let kind_title = match kind {
        StatementKind::Reserve => "Reserve",
        StatementKind::Resource => "Resource",
    };
    let mut md = String::new();
    let _ = writeln!(
        md,
        "# Hallmark {kind_title} Roll-Forward ({})",
        escape_md_cell(&rec.deposit_id)
    );
    let _ = writeln!(
        md,
        "\n- Opening: `{}` (`{}` {}) | Closing: `{}` (`{}` {})",
        escape_md_cell(&rec.opening_statement_id),
        rec.opening_metal.amount,
        rec.unit.code(),
        escape_md_cell(&rec.closing_statement_id),
        rec.closing_metal.amount,
        rec.unit.code(),
    );
    let show_share = |value: Option<ExactRatio>| {
        value.map_or_else(|| "undeclared".to_string(), |r| r.to_string())
    };
    let _ = writeln!(
        md,
        "- {} · {basis_label} · interest {} → {}\n- {} · deck `{}` → {} · deck `{}`",
        escape_md_cell(metal),
        show_share(opening_share),
        show_share(closing_share),
        opening.effective_date,
        escape_md_cell(&opening.price_deck_ref),
        closing.effective_date,
        escape_md_cell(&closing.price_deck_ref),
    );
    let _ = writeln!(
        md,
        "- Net change: `{}` {} | Closure gap: `{}` | RSRF digest: `{}`",
        rec.net_change.amount,
        rec.unit.code(),
        rec.closure_gap,
        rec.digest,
    );
    if let (Some(net), Some(gross)) = (replacement_net, replacement_gross) {
        let _ = writeln!(
            md,
            "- {kind_title} replacement: net-over-depletion = `{net}`, gross-over-depletion = `{gross}`"
        );
        if let Some(ratio) = replacement_net_excluding_transactions {
            let _ = writeln!(
                md,
                "- Net additions excluding acquisitions, divestments and ownership changes / depletion = `{ratio}`"
            );
        } else {
            md.push_str(
                "- Declare ownership_basis to compare replacement excluding transactions.\n",
            );
        }
    } else {
        md.push_str("- Replacement ratios require positive mined depletion.\n");
    }
    let _ = writeln!(
        md,
        "\n| Driver ID | Category | Metal Delta ({}) | Evidence Digest | Note |",
        rec.unit.code()
    );
    let _ = writeln!(md, "|---|---|---:|---|---|");
    for d in &rec.drivers {
        let _ = writeln!(
            md,
            "| `{}` | `{}` | `{}` | `{}` | {} |",
            escape_md_cell(&d.driver_id),
            d.kind.code(),
            d.metal_delta.amount,
            d.evidence_digest,
            escape_md_cell(&d.note),
        );
    }
    let _ = writeln!(md, "\n> {WORKSHEET_NO_CLAIM}");

    Ok(RollForwardWorksheetReport {
        reconciliation: rec,
        shapley_drivers,
        replacement_net,
        replacement_gross,
        replacement_net_excluding_transactions,
        json,
        markdown: md,
    })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::register::parse_exact_ratio;

    fn hex64(ch: char) -> String {
        std::iter::repeat_n(ch, 64).collect()
    }

    fn base_rollforward_toml(extra_top: &str, depl_delta: &str, closing_oz: &str) -> String {
        let [h1, h2, h3, h4, h5, h6, h7, h8] = ['1', '2', '3', '4', '5', '6', '7', '8'].map(hex64);
        format!(
            "schema = \"fmine.reserves-rollforward.v1\"\ndeposit_id = \"demo_pit\"\nkind = \"reserve\"\n\
             metal = \"Au\"\nunit = \"toz\"\n{extra_top}\n\
             opening_id = \"STMT-2024\"\nopening_date = \"2024-12-31\"\nopening_price_deck = \"D24\"\n\
             opening_evidence_cut = \"{h1}\"\nopening_spec_hash = \"{h2}\"\nopening_projection_receipt = \"{h3}\"\n\
             closing_id = \"STMT-2025\"\nclosing_date = \"2025-12-31\"\nclosing_price_deck = \"D25\"\n\
             closing_evidence_cut = \"{h4}\"\nclosing_spec_hash = \"{h5}\"\nclosing_projection_receipt = \"{h6}\"\n\
             [[cp_act]]\nact_id = \"CPA-B\"\nperson_ref = \"QP-1\"\nrpo_membership = \"SME\"\n\
             relevant_experience_doc = \"EXP-1\"\nsupport_pack_ref = \"SPK-1\"\nsignature_digest = \"{h7}\"\ndate = \"2026-02-27\"\n\
             [[cp_act]]\nact_id = \"CPA-A\"\nperson_ref = \"QP-2\"\nrpo_membership = \"SME\"\n\
             relevant_experience_doc = \"EXP-2\"\nsupport_pack_ref = \"SPK-2\"\nsignature_digest = \"{h7}\"\ndate = \"2026-02-27\"\n\
             [[cp_decision]]\nact_id = \"CPA-A\"\ndomain = \"OX\"\nclass = \"proved\"\nrationale = \"r\"\nsupport_pack_ref = \"SPK-1\"\n\
             [[cp_decision]]\nact_id = \"CPA-B\"\ndomain = \"OX\"\nclass = \"probable\"\nrationale = \"r\"\nsupport_pack_ref = \"SPK-2\"\n\
             [[opening_row]]\nrow_id = \"OP-1\"\ndomain = \"OX\"\nclass = \"proved\"\nsource = \"in_situ_open_pit\"\n\
             point_of_reference = \"rom_at_crusher\"\ntonnes = \"1000\"\nmetal_qty = \"100\"\n\
             [[closing_row]]\nrow_id = \"CL-1\"\ndomain = \"OX\"\nclass = \"proved\"\nsource = \"in_situ_open_pit\"\n\
             point_of_reference = \"rom_at_crusher\"\ntonnes = \"900\"\nmetal_qty = \"{closing_oz}\"\n\
             [[driver]]\ndriver_id = \"DRV|1`x\"\nkind = \"depletion\"\nmetal_delta = \"{depl_delta}\"\n\
             note = \"mined | `2025`\"\nevidence_digest = \"{h8}\"\n"
        )
    }

    #[test]
    fn replacement_separates_signed_revisions_from_acquisitions_and_ownership() {
        let case = include_str!("../../../tests/decisions/reserve_replacement.toml");
        let original = evaluate_rollforward_worksheet(case).expect("attributed roll-forward");
        assert_eq!(original.reconciliation.closure_gap, ExactRatio::zero());
        // FACT (synthetic). Opening 100 less 10 mined plus 20 + 35 + 5 - 10 = 140.
        // Net additions are 50, gross additions 60 and non-transaction additions -5.
        assert_eq!(original.replacement_net, Some(ExactRatio::from_i64(5)));
        assert_eq!(original.replacement_gross, Some(ExactRatio::from_i64(6)));
        assert_eq!(
            original.replacement_net_excluding_transactions,
            Some(ExactRatio::new(-1, 2).expect("half"))
        );
        assert!(
            original
                .markdown
                .contains("attributable · interest 1/2 → 3/5")
        );
        assert!(original.markdown.contains("2025-12-31 · deck `D25`"));
        assert!(
            original
                .json
                .contains(r#""replacement_net_excluding_transactions":"-1/2""#)
        );
        for (from, to, key) in [
            ("3/5", "11/20", "closing_ownership_share"),
            ("D25", "D25-b", "closing_price_deck"),
        ] {
            let updated = evaluate_rollforward_worksheet(&case.replace(from, to)).expect("updated");
            assert_eq!(
                updated.reconciliation.closing_metal,
                original.reconciliation.closing_metal
            );
            assert_ne!(
                updated.reconciliation.digest,
                original.reconciliation.digest
            );
            assert!(updated.json.contains(&format!(r#""{key}":"{to}""#)));
        }
        assert_eq!(
            original,
            evaluate_rollforward_worksheet(case).expect("replay")
        );
        assert!(!original.reserve_disclosure_claim());
        let wrong = case.replace("attributable", "project_100");
        assert_eq!(
            evaluate_rollforward_worksheet(&wrong)
                .expect_err("double count")
                .to_refusal()
                .code,
            "FMINE-REF-105"
        );
    }

    #[test]
    fn replacement_withholds_unsupported_bases_and_zero_depletion() {
        for invalid in [
            "ownership_basis = \"attributable\"",
            "ownership_basis = \"other\"",
            "ownership_basis = \"attributable\"\nopening_ownership_share = \"1/2\"\nclosing_ownership_share = \"3/4\"",
        ] {
            let case = base_rollforward_toml(invalid, "-10", "90");
            assert_eq!(
                evaluate_rollforward_worksheet(&case)
                    .expect_err("basis")
                    .to_refusal()
                    .code,
                "FMINE-REF-105"
            );
        }
        let run = |top, mined, close| {
            evaluate_rollforward_worksheet(&base_rollforward_toml(top, mined, close)).expect("case")
        };
        let legacy = run("", "-10", "90");
        assert!(legacy.json.contains(r#""opening_ownership_share":null"#));
        assert_eq!(legacy.replacement_net_excluding_transactions, None);
        let project = "ownership_basis = \"project_100\"";
        let zero = run(project, "0", "100");
        assert!(zero.markdown.contains("require positive mined depletion"));
        assert_eq!(zero.replacement_net_excluding_transactions, None);
        assert_eq!(
            run(project, "-10", "90").replacement_net_excluding_transactions,
            Some(ExactRatio::zero())
        );
    }

    #[test]
    fn worksheet_refuses_positive_depletion_enforces_g_hall_5_sorts_cp_acts_and_escapes_md() {
        // 1. Positive depletion must refuse FMINE-REF-109 (never emit null replacement silently).
        let pos_err = evaluate_rollforward_worksheet(&base_rollforward_toml("", "10", "110"))
            .expect_err("positive depletion must refuse");
        assert_eq!(pos_err.to_refusal().code, "FMINE-REF-109");

        // 2. Unsorted cp_acts CSV canonicalizes cleanly; duplicate or empty tokens refuse.
        let ok = evaluate_rollforward_worksheet(&base_rollforward_toml(
            "opening_cp_acts = \"CPA-B, CPA-A\"\nclosing_cp_acts = \"CPA-B, CPA-A\"",
            "-10",
            "90",
        ))
        .expect("unsorted cp_acts should canonicalize");
        assert!(ok.markdown.contains("DRV\\|1\\`x"));
        assert!(ok.markdown.contains("mined \\| \\`2025\\`"));

        let dup = evaluate_rollforward_worksheet(&base_rollforward_toml(
            "opening_cp_acts = \"CPA-A, CPA-A\"",
            "-10",
            "90",
        ))
        .expect_err("duplicate cp_acts must refuse");
        assert_eq!(dup.to_refusal().code, "FMINE-REF-109");

        let empty_tok = evaluate_rollforward_worksheet(&base_rollforward_toml(
            "opening_cp_acts = \"CPA-A, , CPA-B\"",
            "-10",
            "90",
        ))
        .expect_err("empty cp_acts token must refuse");
        assert_eq!(empty_tok.to_refusal().code, "FMINE-REF-109");

        // 3. G-HALL-5: MNPI or internal sensitivity refused on public lane (FMINE-REF-301), admitted on internal.
        let mnpi_pub = evaluate_rollforward_worksheet(&base_rollforward_toml(
            "lane = \"public\"\nconfidentiality = \"mnpi:W-RF\"",
            "-10",
            "90",
        ))
        .expect_err("MNPI on public rollforward lane must refuse");
        assert_eq!(mnpi_pub.to_refusal().code, "FMINE-REF-301");

        let mnpi_int = evaluate_rollforward_worksheet(&base_rollforward_toml(
            "lane = \"internal\"\nconfidentiality = \"mnpi:W-RF\"",
            "-10",
            "90",
        ))
        .expect("MNPI on internal rollforward lane is admissible");
        assert!(!mnpi_int.reserve_disclosure_claim());

        // 4. Strict rational grammar rejects leading '+' in numerator or denominator.
        assert!(parse_exact_ratio("x", "+5/2").is_err());
        assert!(parse_exact_ratio("x", "5/+2").is_err());
        assert!(parse_exact_ratio("x", "+5").is_err());
        assert_eq!(
            parse_exact_ratio("x", "-5/2").expect("neg rational"),
            ExactRatio::new(-5, 2).expect("r")
        );

        // 5. Resource roll-forward uses "Resource" headings and escapes header/summary IDs.
        let res_toml = base_rollforward_toml("", "-10", "90")
            .replace("kind = \"reserve\"", "kind = \"resource\"")
            .replace("deposit_id = \"demo_pit\"", "deposit_id = \"demo`pit\"")
            .replace("opening_id = \"STMT-2024\"", "opening_id = \"STMT`2024\"")
            .replace("class = \"proved\"", "class = \"measured\"")
            .replace("class = \"probable\"", "class = \"indicated\"");
        let res_rep = evaluate_rollforward_worksheet(&res_toml).expect("resource rollforward");
        assert!(
            res_rep
                .markdown
                .starts_with("# Hallmark Resource Roll-Forward (demo\\`pit)")
        );
        assert!(res_rep.markdown.contains("STMT\\`2024"));
        assert!(res_rep.markdown.contains("- Resource replacement:"));
    }
}
