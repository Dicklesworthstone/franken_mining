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
