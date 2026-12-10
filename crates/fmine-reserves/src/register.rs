//! Determinism: BitwisePortable
//!
//! Hallmark reserves register data model (`BD-222`, plan §24.3): exact rational quantities
//! (`ExactRatio`, zero bare `f64` per `L-6`), [`CompetentPersonAct`], [`EstimateStatement`],
//! distinct public-lane [`IssuerReserveRow`], canonical `FMNE` framing, and guards `G-HALL-1`,
//! `G-HALL-3`, and `G-HALL-5`.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use fmine_claim::Confidentiality;
use fmine_core::codec::{Decoder, Encoder};
use fmine_core::hash::{Digest32, blake3_hash};

use crate::{RESERVE_DISCLOSURE_CLAIM, ReservesError};

/// Inner frame tag for canonical [`CompetentPersonAct`] encoding (`FMNE` + `CPAC` + CRC32C).
pub const CP_ACT_TAG: [u8; 4] = *b"CPAC";
/// Inner frame tag for canonical [`EstimateStatement`] encoding (`FMNE` + `ESTM` + CRC32C).
pub const STATEMENT_TAG: [u8; 4] = *b"ESTM";
/// Canonical frame version for `CPAC` and `ESTM`.
pub const REGISTER_FRAME_VERSION: u16 = 1;
/// Maximum identifier length in bytes.
pub const MAX_ID_BYTES: usize = 128;
/// Maximum free-text field length in bytes.
pub const MAX_TEXT_BYTES: usize = 4096;
/// Maximum collection items in one record.
pub const MAX_ITEMS: usize = 4096;

/// Exact reduced rational number `num / den` (`den > 0`, `gcd(|num|, den) == 1`) used throughout
/// Hallmark for zero-drift conservation (`PO-HALL-2`) and `L-6` compliance (zero bare `f64`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExactRatio {
    num: i128,
    den: i128,
}

impl ExactRatio {
    /// Exact zero (`0 / 1`).
    #[must_use]
    pub const fn zero() -> Self {
        Self { num: 0, den: 1 }
    }

    /// Exact one (`1 / 1`).
    #[must_use]
    pub const fn one() -> Self {
        Self { num: 1, den: 1 }
    }

    /// Exact integer `n / 1` from `i64` (infallible; guaranteed never `i128::MIN`).
    #[must_use]
    pub const fn from_i64(n: i64) -> Self {
        Self {
            num: n as i128,
            den: 1,
        }
    }

    /// Exact integer `n / 1` from `i128`, refusing `i128::MIN` so every constructible
    /// [`ExactRatio`] is closed under negation and canonical wire round-tripping.
    pub fn from_int(n: i128) -> Result<Self, ReservesError> {
        Self::new(n, 1)
    }

    /// Constructs a reduced rational `num / den`, refusing `den == 0` or `i128::MIN` negation overflow.
    pub fn new(num: i128, den: i128) -> Result<Self, ReservesError> {
        if den == 0 {
            return Err(ReservesError::invalid(
                "exact_ratio.den",
                "denominator must be non-zero",
            ));
        }
        if num == i128::MIN || den == i128::MIN {
            return Err(ReservesError::invalid(
                "exact_ratio",
                "i128::MIN out of representable exact rational range",
            ));
        }
        let (n, d) = if den < 0 { (-num, -den) } else { (num, den) };
        if n == 0 {
            return Ok(Self::zero());
        }
        let g = gcd_u128(n.unsigned_abs(), d.unsigned_abs()) as i128;
        Ok(Self {
            num: n / g,
            den: d / g,
        })
    }

    #[must_use]
    pub const fn num(self) -> i128 {
        self.num
    }

    #[must_use]
    pub const fn den(self) -> i128 {
        self.den
    }

    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.num == 0
    }

    #[must_use]
    pub const fn is_positive(self) -> bool {
        self.num > 0
    }

    #[must_use]
    pub const fn is_negative(self) -> bool {
        self.num < 0
    }

    /// Exact negation, refusing overflow.
    pub fn checked_neg(self) -> Result<Self, ReservesError> {
        let n = self
            .num
            .checked_neg()
            .ok_or_else(|| ReservesError::invalid("exact_ratio", "negation overflow"))?;
        Self::new(n, self.den)
    }

    /// Exact addition `self + rhs` with pre-reduction to minimize intermediate growth.
    pub fn checked_add(self, rhs: Self) -> Result<Self, ReservesError> {
        let g = gcd_u128(self.den.unsigned_abs(), rhs.den.unsigned_abs()) as i128;
        let a = self
            .num
            .checked_mul(rhs.den / g)
            .ok_or_else(|| ReservesError::invalid("exact_ratio", "addition overflow"))?;
        let b = rhs
            .num
            .checked_mul(self.den / g)
            .ok_or_else(|| ReservesError::invalid("exact_ratio", "addition overflow"))?;
        let num = a
            .checked_add(b)
            .ok_or_else(|| ReservesError::invalid("exact_ratio", "addition overflow"))?;
        let den = (self.den / g)
            .checked_mul(rhs.den)
            .ok_or_else(|| ReservesError::invalid("exact_ratio", "denominator overflow"))?;
        Self::new(num, den)
    }

    /// Exact subtraction `self - rhs`.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, ReservesError> {
        self.checked_add(rhs.checked_neg()?)
    }

    /// Exact multiplication `self * rhs` with cross-cancellation.
    pub fn checked_mul(self, rhs: Self) -> Result<Self, ReservesError> {
        if self.is_zero() || rhs.is_zero() {
            return Ok(Self::zero());
        }
        let g1 = gcd_u128(self.num.unsigned_abs(), rhs.den.unsigned_abs()) as i128;
        let g2 = gcd_u128(rhs.num.unsigned_abs(), self.den.unsigned_abs()) as i128;
        let num = (self.num / g1)
            .checked_mul(rhs.num / g2)
            .ok_or_else(|| ReservesError::invalid("exact_ratio", "multiplication overflow"))?;
        let den = (self.den / g2)
            .checked_mul(rhs.den / g1)
            .ok_or_else(|| ReservesError::invalid("exact_ratio", "denominator overflow"))?;
        Self::new(num, den)
    }

    /// Exact division `self / rhs`, refusing division by zero.
    pub fn checked_div(self, rhs: Self) -> Result<Self, ReservesError> {
        if rhs.is_zero() {
            return Err(ReservesError::invalid(
                "exact_ratio",
                "division by zero in exact rational arithmetic",
            ));
        }
        let inv = Self::new(rhs.den, rhs.num)?;
        self.checked_mul(inv)
    }
}

impl Ord for ExactRatio {
    fn cmp(&self, other: &Self) -> Ordering {
        // Exact comparison without overflow via sign check + cross-product in i128 when small,
        // falling back to continued-fraction-free integer division decomposition.
        match (self.num.cmp(&0), other.num.cmp(&0)) {
            (Ordering::Less, Ordering::Equal | Ordering::Greater) => return Ordering::Less,
            (Ordering::Equal | Ordering::Greater, Ordering::Less) => return Ordering::Greater,
            (Ordering::Equal, Ordering::Equal) => return Ordering::Equal,
            _ => {}
        }
        if let (Some(lhs), Some(rhs)) = (
            self.num.checked_mul(other.den),
            other.num.checked_mul(self.den),
        ) {
            return lhs.cmp(&rhs);
        }
        // Fallback: split into quotient + remainder (always exact for positive denominators).
        let (q1, r1) = (self.num.div_euclid(self.den), self.num.rem_euclid(self.den));
        let (q2, r2) = (
            other.num.div_euclid(other.den),
            other.num.rem_euclid(other.den),
        );
        match q1.cmp(&q2) {
            Ordering::Equal => {
                // Compare r1/d1 vs r2/d2 where 0 <= r < d using wide 256-bit product via u128 halves.
                cmp_u128_prod(r1 as u128, other.den as u128, r2 as u128, self.den as u128)
            }
            ord => ord,
        }
    }
}

impl PartialOrd for ExactRatio {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for ExactRatio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

pub(crate) fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn mul_u128_wide(a: u128, b: u128) -> (u128, u128) {
    let a_lo = a as u64 as u128;
    let a_hi = a >> 64;
    let b_lo = b as u64 as u128;
    let b_hi = b >> 64;

    let lo_lo = a_lo * b_lo;
    let hi_lo = a_hi * b_lo;
    let lo_hi = a_lo * b_hi;
    let hi_hi = a_hi * b_hi;

    let mid = (lo_lo >> 64) + (hi_lo as u64 as u128) + (lo_hi as u64 as u128);
    let lo = (lo_lo & u128::from(u64::MAX)) | ((mid & u128::from(u64::MAX)) << 64);
    let hi = hi_hi + (hi_lo >> 64) + (lo_hi >> 64) + (mid >> 64);
    (hi, lo)
}

fn cmp_u128_prod(a: u128, b: u128, c: u128, d: u128) -> Ordering {
    mul_u128_wide(a, b).cmp(&mul_u128_wide(c, d))
}

/// Physical metal mass unit (explicit; units never convert implicitly).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MetalUnit {
    TroyOz,
    Kilogram,
    Tonne,
    Pound,
}

impl MetalUnit {
    #[must_use]
    pub const fn tag(self) -> u8 {
        match self {
            Self::TroyOz => 1,
            Self::Kilogram => 2,
            Self::Tonne => 3,
            Self::Pound => 4,
        }
    }

    pub fn from_tag(tag: u8) -> Result<Self, ReservesError> {
        match tag {
            1 => Ok(Self::TroyOz),
            2 => Ok(Self::Kilogram),
            3 => Ok(Self::Tonne),
            4 => Ok(Self::Pound),
            other => Err(ReservesError::corrupt(format!(
                "unknown MetalUnit tag {other}"
            ))),
        }
    }

    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::TroyOz => "toz",
            Self::Kilogram => "kg",
            Self::Tonne => "t",
            Self::Pound => "lb",
        }
    }

    /// Exact grams per unit by international SI / 1959 Yard-and-Pound definition (`L-6`, zero `f64`).
    pub fn grams_per_unit(self) -> Result<ExactRatio, ReservesError> {
        match self {
            Self::TroyOz => ExactRatio::new(311_034_768, 10_000_000),
            Self::Kilogram => Ok(ExactRatio::from_i64(1_000)),
            Self::Tonne => Ok(ExactRatio::from_i64(1_000_000)),
            Self::Pound => ExactRatio::new(45_359_237, 100_000),
        }
    }
}

/// Exact metal quantity carrying its explicit [`MetalUnit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExactQuantity {
    pub amount: ExactRatio,
    pub unit: MetalUnit,
}

impl ExactQuantity {
    #[must_use]
    pub const fn new(amount: ExactRatio, unit: MetalUnit) -> Self {
        Self { amount, unit }
    }

    #[must_use]
    pub const fn zero(unit: MetalUnit) -> Self {
        Self {
            amount: ExactRatio::zero(),
            unit,
        }
    }

    /// Exact addition; refuses mismatched units (`FMINE-REF-105`).
    pub fn checked_add(self, rhs: Self) -> Result<Self, ReservesError> {
        if self.unit != rhs.unit {
            return Err(ReservesError::BasisMismatch {
                detail: format!(
                    "cannot add metal quantities in {} and {} without explicit conversion",
                    self.unit.code(),
                    rhs.unit.code()
                ),
            });
        }
        Ok(Self {
            amount: self.amount.checked_add(rhs.amount)?,
            unit: self.unit,
        })
    }

    /// Exact subtraction; refuses mismatched units (`FMINE-REF-105`).
    pub fn checked_sub(self, rhs: Self) -> Result<Self, ReservesError> {
        if self.unit != rhs.unit {
            return Err(ReservesError::BasisMismatch {
                detail: format!(
                    "cannot subtract metal quantities in {} and {} without explicit conversion",
                    self.unit.code(),
                    rhs.unit.code()
                ),
            });
        }
        Ok(Self {
            amount: self.amount.checked_sub(rhs.amount)?,
            unit: self.unit,
        })
    }
}

/// Exact non-negative dry metric tonnes (wet and dry tonnes never mix).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DryTonnes(pub ExactRatio);

impl DryTonnes {
    pub fn new(amount: ExactRatio) -> Result<Self, ReservesError> {
        if amount.is_negative() {
            return Err(ReservesError::invalid(
                "dry_tonnes",
                format!("dry tonnes must be non-negative, got {amount}"),
            ));
        }
        Ok(Self(amount))
    }

    #[must_use]
    pub const fn zero() -> Self {
        Self(ExactRatio::zero())
    }
}

/// Validated Gregorian calendar date (YYYY-MM-DD), avoiding direct `chrono`/`time` dependencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateYmd {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl DateYmd {
    pub fn new(year: u16, month: u8, day: u8) -> Result<Self, ReservesError> {
        let d = Self { year, month, day };
        d.validate()?;
        Ok(d)
    }

    pub fn validate(&self) -> Result<(), ReservesError> {
        if !(1900..=2200).contains(&self.year) {
            return Err(ReservesError::invalid(
                "date.year",
                format!("year {} outside [1900, 2200]", self.year),
            ));
        }
        if !(1..=12).contains(&self.month) {
            return Err(ReservesError::invalid(
                "date.month",
                format!("month {} outside 1..=12", self.month),
            ));
        }
        let max_day = days_in_month(self.year, self.month);
        if self.day < 1 || self.day > max_day {
            return Err(ReservesError::invalid(
                "date.day",
                format!(
                    "day {} invalid for {:04}-{:02}",
                    self.day, self.year, self.month
                ),
            ));
        }
        Ok(())
    }
}

impl fmt::Display for DateYmd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

const fn is_leap_year(year: u16) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

const fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Snapshot triple anchoring an [`EstimateStatement`] to reproducible inputs (plan §13.2, §24.3, `G-HALL-3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotTriple {
    /// Content digest of the authority-ledger evidence cut.
    pub evidence_cut: Digest32,
    /// Content digest of the declared estimation / modifying-factor specification.
    pub spec_hash: Digest32,
    /// Ordered content digests of the projection receipts consumed.
    pub projection_receipt_hashes: Vec<Digest32>,
}

impl SnapshotTriple {
    pub fn validate(&self) -> Result<(), ReservesError> {
        if self.evidence_cut.0 == [0u8; 32] {
            return Err(ReservesError::MissingCompetentPersonAct {
                detail: "snapshot.evidence_cut cannot be all-zero (G-HALL-3)".to_string(),
            });
        }
        if self.spec_hash.0 == [0u8; 32] {
            return Err(ReservesError::MissingCompetentPersonAct {
                detail: "snapshot.spec_hash cannot be all-zero (G-HALL-3)".to_string(),
            });
        }
        if self.projection_receipt_hashes.is_empty()
            || self.projection_receipt_hashes.len() > MAX_ITEMS
        {
            return Err(ReservesError::MissingCompetentPersonAct {
                detail: format!(
                    "snapshot.projection_receipt_hashes must have 1..={MAX_ITEMS} entries (G-HALL-3)"
                ),
            });
        }
        if self
            .projection_receipt_hashes
            .iter()
            .any(|h| h.0 == [0u8; 32])
        {
            return Err(ReservesError::MissingCompetentPersonAct {
                detail:
                    "snapshot.projection_receipt_hashes cannot contain all-zero digest (G-HALL-3)"
                        .to_string(),
            });
        }
        Ok(())
    }
}

/// Whether an [`EstimateStatement`] reports Mineral Resources or Mineral Reserves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StatementKind {
    Resource,
    Reserve,
}

impl StatementKind {
    #[must_use]
    pub const fn tag(self) -> u8 {
        match self {
            Self::Resource => 1,
            Self::Reserve => 2,
        }
    }

    pub fn from_tag(tag: u8) -> Result<Self, ReservesError> {
        match tag {
            1 => Ok(Self::Resource),
            2 => Ok(Self::Reserve),
            other => Err(ReservesError::corrupt(format!(
                "unknown StatementKind tag {other}"
            ))),
        }
    }
}

/// Human-assigned Mineral Resource confidence class (NEVER generated by software; `G-HALL-1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResourceClass {
    Measured,
    Indicated,
    Inferred,
}

/// Human-assigned Mineral Reserve confidence class (NEVER generated by software; `G-HALL-1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReserveClass {
    Proved,
    Probable,
}

/// Human-assigned classification label recorded in a [`CompetentPersonAct`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassificationLabel {
    Resource(ResourceClass),
    Reserve(ReserveClass),
}

impl ClassificationLabel {
    #[must_use]
    pub const fn statement_kind(self) -> StatementKind {
        match self {
            Self::Resource(_) => StatementKind::Resource,
            Self::Reserve(_) => StatementKind::Reserve,
        }
    }

    #[must_use]
    pub const fn tag(self) -> u8 {
        match self {
            Self::Resource(ResourceClass::Measured) => 1,
            Self::Resource(ResourceClass::Indicated) => 2,
            Self::Resource(ResourceClass::Inferred) => 3,
            Self::Reserve(ReserveClass::Proved) => 4,
            Self::Reserve(ReserveClass::Probable) => 5,
        }
    }

    pub fn from_tag(tag: u8) -> Result<Self, ReservesError> {
        match tag {
            1 => Ok(Self::Resource(ResourceClass::Measured)),
            2 => Ok(Self::Resource(ResourceClass::Indicated)),
            3 => Ok(Self::Resource(ResourceClass::Inferred)),
            4 => Ok(Self::Reserve(ReserveClass::Proved)),
            5 => Ok(Self::Reserve(ReserveClass::Probable)),
            other => Err(ReservesError::corrupt(format!(
                "unknown ClassificationLabel tag {other}"
            ))),
        }
    }
}

/// Source material category for a [`StatementRow`] (plan §24.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SourceKind {
    InSituOpenPit,
    InSituUnderground,
    Stockpile,
    ProcessInventory,
}

impl SourceKind {
    const fn tag(self) -> u8 {
        match self {
            Self::InSituOpenPit => 1,
            Self::InSituUnderground => 2,
            Self::Stockpile => 3,
            Self::ProcessInventory => 4,
        }
    }

    fn from_tag(tag: u8) -> Result<Self, ReservesError> {
        match tag {
            1 => Ok(Self::InSituOpenPit),
            2 => Ok(Self::InSituUnderground),
            3 => Ok(Self::Stockpile),
            4 => Ok(Self::ProcessInventory),
            other => Err(ReservesError::corrupt(format!(
                "unknown SourceKind tag {other}"
            ))),
        }
    }
}

/// Metallurgical processing route for a [`StatementRow`] (plan §24.3, E288).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProcessRoute {
    HeapLeach,
    DumpLeach,
    Mill,
    FlotationPox,
    Autoclave,
    Roaster,
    Other(String),
}

/// Per-row point of reference (plan §24.3, C4 P2, E261).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PointOfReference {
    InSitu,
    RomAtCrusher,
    PlantFeed,
    Product,
}

impl PointOfReference {
    const fn tag(self) -> u8 {
        match self {
            Self::InSitu => 1,
            Self::RomAtCrusher => 2,
            Self::PlantFeed => 3,
            Self::Product => 4,
        }
    }

    fn from_tag(tag: u8) -> Result<Self, ReservesError> {
        match tag {
            1 => Ok(Self::InSitu),
            2 => Ok(Self::RomAtCrusher),
            3 => Ok(Self::PlantFeed),
            4 => Ok(Self::Product),
            other => Err(ReservesError::corrupt(format!(
                "unknown PointOfReference tag {other}"
            ))),
        }
    }
}

/// Metal accounting stage for a [`StatementRow`] (plan §24.3, §25.2).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MetalStage {
    Contained,
    Recoverable { card_ref: String },
}

/// Whether process inventory is included in the statement (Pueblo Viejo excludes; Veladero/Porgera include).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessInventoryInclusion {
    Included,
    Excluded,
}

/// Whether Mineral Resources are reported inclusive or exclusive of Mineral Reserves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceInclusion {
    Inclusive,
    Exclusive,
}

/// QP/CP independence status (plan §24.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QpRelationship {
    Independent,
    Employee,
}

/// NI 43-101 Item 22 economic-analysis treatment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item22Treatment {
    Included,
    ProducingIssuerExemption,
}

/// Additional co-product / by-product metal carried on the same [`StatementRow`] dry tonnes
/// (`BD-293`, plan §24.3 — e.g. Pueblo Viejo Au + Ag on the same ROM tonnes without double-counting).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoMetalEntry {
    pub metal: String,
    pub metal_qty: ExactQuantity,
}

/// Cut-off grade / value specification declared on an [`EstimateStatement`] (`BD-293`, `G-HALL-4`, §24.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutoffSpec {
    pub domain: String,
    pub metal: String,
    pub value: ExactRatio,
    pub unit: String,
    pub basis_note: String,
}

impl CutoffSpec {
    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("cutoff.domain", &self.domain)?;
        check_id("cutoff.metal", &self.metal)?;
        if self.value.is_negative() {
            return Err(ReservesError::invalid(
                "cutoff.value",
                format!("cut-off value must be non-negative, got {}", self.value),
            ));
        }
        if self.unit.trim().is_empty()
            || self.unit.len() > 64
            || self.unit.chars().any(char::is_control)
        {
            return Err(ReservesError::invalid(
                "cutoff.unit",
                "cut-off unit must be 1..=64 printable bytes (e.g. 'g/t', '%', 'USD/t')",
            ));
        }
        check_text("cutoff.basis_note", &self.basis_note)
    }
}

/// One row of an [`EstimateStatement`] (plan §24.3, `BD-293`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementRow {
    pub row_id: String,
    pub domain: String,
    pub source: SourceKind,
    pub route: Option<ProcessRoute>,
    pub point_of_reference: PointOfReference,
    pub metal_stage: MetalStage,
    /// `None` is permitted ONLY for [`SourceKind::ProcessInventory`] (plan §24.3, Porgera 102 koz).
    pub tonnes: Option<DryTonnes>,
    pub class: ClassificationLabel,
    pub metal: String,
    pub metal_qty: ExactQuantity,
    /// Optional additional metals (e.g. Ag alongside Au) sharing `self.tonnes` without double-counting.
    pub co_metals: Vec<CoMetalEntry>,
}

impl StatementRow {
    /// Returns the exact quantity for `metal` on this row (checking primary `metal` and `co_metals`).
    #[must_use]
    pub fn metal_quantity(&self, metal: &str) -> Option<ExactQuantity> {
        if self.metal == metal {
            return Some(self.metal_qty);
        }
        self.co_metals
            .iter()
            .find(|c| c.metal == metal)
            .map(|c| c.metal_qty)
    }

    /// Computes exact derived grade in grams per dry metric tonne (`g/t`) from unrounded `metal`
    /// quantity and `tonnes`. Returns `Ok(None)` when `metal` is absent, `tonnes` is `None`
    /// (`ProcessInventory`), or `tonnes` is zero.
    pub fn grade_gpt(&self, metal: &str) -> Result<Option<ExactRatio>, ReservesError> {
        let Some(qty) = self.metal_quantity(metal) else {
            return Ok(None);
        };
        let Some(tonnes) = self.tonnes else {
            return Ok(None);
        };
        if tonnes.0.is_zero() {
            return Ok(None);
        }
        let grams = qty.amount.checked_mul(qty.unit.grams_per_unit()?)?;
        Ok(Some(grams.checked_div(tonnes.0)?))
    }

    pub fn validate(
        &self,
        statement_kind: StatementKind,
        process_inventory: ProcessInventoryInclusion,
    ) -> Result<(), ReservesError> {
        check_id("row.row_id", &self.row_id)?;
        check_id("row.domain", &self.domain)?;
        check_id("row.metal", &self.metal)?;
        if let Some(ProcessRoute::Other(name)) = &self.route {
            check_text("row.route", name)?;
        }
        if let MetalStage::Recoverable { card_ref } = &self.metal_stage {
            check_id("row.metal_stage.card_ref", card_ref)?;
        }
        if self.class.statement_kind() != statement_kind {
            return Err(ReservesError::invalid(
                "row.class",
                format!(
                    "row '{}' class {:?} does not match statement kind {:?}",
                    self.row_id, self.class, statement_kind
                ),
            ));
        }
        if self.source == SourceKind::ProcessInventory
            && process_inventory == ProcessInventoryInclusion::Excluded
        {
            return Err(ReservesError::invalid(
                "row.source",
                format!(
                    "row '{}' is ProcessInventory but statement declares ProcessInventoryInclusion::Excluded",
                    self.row_id
                ),
            ));
        }
        if self.tonnes.is_none() && self.source != SourceKind::ProcessInventory {
            return Err(ReservesError::invalid(
                "row.tonnes",
                format!(
                    "row '{}' ({:?}) requires dry tonnes; None is permitted only for ProcessInventory",
                    self.row_id, self.source
                ),
            ));
        }
        if let Some(t) = self.tonnes
            && t.0.is_negative()
        {
            return Err(ReservesError::invalid(
                "row.tonnes",
                format!("row '{}' dry tonnes must be non-negative", self.row_id),
            ));
        }
        if self.metal_qty.amount.is_negative() {
            return Err(ReservesError::invalid(
                "row.metal_qty",
                format!("row '{}' metal quantity must be non-negative", self.row_id),
            ));
        }
        if self.source != SourceKind::ProcessInventory
            && self.tonnes == Some(DryTonnes::zero())
            && self.metal_qty.amount.is_positive()
        {
            return Err(ReservesError::invalid(
                "row.tonnes",
                format!(
                    "row '{}' ({:?}) carries positive metal {} with zero dry tonnes",
                    self.row_id, self.source, self.metal_qty.amount
                ),
            ));
        }
        if self.co_metals.len() > MAX_ITEMS {
            return Err(ReservesError::invalid(
                "row.co_metals",
                format!("co_metals count exceeds {MAX_ITEMS}"),
            ));
        }
        let mut seen_metals = BTreeSet::new();
        seen_metals.insert(self.metal.as_str());
        for co in &self.co_metals {
            check_id("row.co_metals.metal", &co.metal)?;
            if !seen_metals.insert(co.metal.as_str()) {
                return Err(ReservesError::invalid(
                    "row.co_metals",
                    format!("row '{}' lists duplicate metal '{}'", self.row_id, co.metal),
                ));
            }
            if co.metal_qty.amount.is_negative() {
                return Err(ReservesError::invalid(
                    "row.co_metals",
                    format!(
                        "row '{}' co-metal '{}' quantity must be non-negative",
                        self.row_id, co.metal
                    ),
                ));
            }
            if self.source != SourceKind::ProcessInventory
                && self.tonnes == Some(DryTonnes::zero())
                && co.metal_qty.amount.is_positive()
            {
                return Err(ReservesError::invalid(
                    "row.tonnes",
                    format!(
                        "row '{}' ({:?}) carries positive co-metal '{}' with zero dry tonnes",
                        self.row_id, self.source, co.metal
                    ),
                ));
            }
        }
        Ok(())
    }
}

/// One human classification decision recorded inside a [`CompetentPersonAct`] (plan §24.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassificationDecision {
    pub domain: String,
    pub assigned_class: ClassificationLabel,
    pub rationale: String,
    pub support_pack_ref: String,
}

impl ClassificationDecision {
    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("cp_act.decision.domain", &self.domain)?;
        check_text("cp_act.decision.rationale", &self.rationale)?;
        check_id("cp_act.decision.support_pack_ref", &self.support_pack_ref)
    }
}

/// Signed, versioned human classification act (`BD-222`, plan §24.1, §24.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompetentPersonAct {
    pub act_id: String,
    pub person_ref: String,
    pub rpo_membership: String,
    pub relevant_experience_doc: String,
    pub scope_deposit_id: String,
    pub decisions: Vec<ClassificationDecision>,
    pub support_pack_ref: String,
    pub signature_digest: Digest32,
    pub date: DateYmd,
}

impl CompetentPersonAct {
    /// Hard-wired `false` (`INV-002`): recording a CP act never constitutes a software disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        RESERVE_DISCLOSURE_CLAIM
    }

    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("cp_act.act_id", &self.act_id)?;
        check_id("cp_act.person_ref", &self.person_ref)?;
        check_text("cp_act.rpo_membership", &self.rpo_membership)?;
        check_id(
            "cp_act.relevant_experience_doc",
            &self.relevant_experience_doc,
        )?;
        check_id("cp_act.scope_deposit_id", &self.scope_deposit_id)?;
        check_id("cp_act.support_pack_ref", &self.support_pack_ref)?;
        self.date.validate()?;
        if self.signature_digest.0 == [0u8; 32] {
            return Err(ReservesError::MissingCompetentPersonAct {
                detail: format!("cp_act '{}' has all-zero signature_digest", self.act_id),
            });
        }
        if self.decisions.is_empty() || self.decisions.len() > MAX_ITEMS {
            return Err(ReservesError::invalid(
                "cp_act.decisions",
                format!(
                    "expected 1..={MAX_ITEMS} decisions, got {}",
                    self.decisions.len()
                ),
            ));
        }
        let mut seen = BTreeSet::new();
        for d in &self.decisions {
            d.validate()?;
            if !seen.insert((d.domain.as_str(), d.assigned_class)) {
                return Err(ReservesError::invalid(
                    "cp_act.decisions",
                    format!(
                        "duplicate decision for domain '{}' class {:?}",
                        d.domain, d.assigned_class
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Canonical `FMNE` `CPAC` v1 bytes.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, ReservesError> {
        self.validate()?;
        let mut enc = Encoder::new_frame(CP_ACT_TAG, REGISTER_FRAME_VERSION);
        enc.put_str(&self.act_id);
        enc.put_str(&self.person_ref);
        enc.put_str(&self.rpo_membership);
        enc.put_str(&self.relevant_experience_doc);
        enc.put_str(&self.scope_deposit_id);
        enc.put_u32(self.decisions.len() as u32);
        for d in &self.decisions {
            enc.put_str(&d.domain);
            enc.put_u8(d.assigned_class.tag());
            enc.put_str(&d.rationale);
            enc.put_str(&d.support_pack_ref);
        }
        enc.put_str(&self.support_pack_ref);
        enc.put_fixed(&self.signature_digest.0);
        put_date(&mut enc, self.date);
        enc.put_u8(u8::from(RESERVE_DISCLOSURE_CLAIM));
        Ok(enc.finish())
    }

    /// Decodes canonical `FMNE` `CPAC` v1 bytes and verifies byte-for-byte canonicality.
    pub fn decode_canonical(bytes: &[u8]) -> Result<Self, ReservesError> {
        let mut dec = Decoder::open_frame(
            bytes,
            CP_ACT_TAG,
            REGISTER_FRAME_VERSION,
            REGISTER_FRAME_VERSION,
        )
        .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let act_id = get_str(&mut dec, MAX_ID_BYTES)?;
        let person_ref = get_str(&mut dec, MAX_ID_BYTES)?;
        let rpo_membership = get_str(&mut dec, MAX_TEXT_BYTES)?;
        let relevant_experience_doc = get_str(&mut dec, MAX_ID_BYTES)?;
        let scope_deposit_id = get_str(&mut dec, MAX_ID_BYTES)?;
        let n = dec
            .get_u32()
            .map_err(|e| ReservesError::corrupt(e.to_string()))? as usize;
        if n > MAX_ITEMS {
            return Err(ReservesError::corrupt("decision count exceeds MAX_ITEMS"));
        }
        let mut decisions = Vec::with_capacity(n.min(dec.remaining() / 16));
        for _ in 0..n {
            let domain = get_str(&mut dec, MAX_ID_BYTES)?;
            let assigned_class = ClassificationLabel::from_tag(get_u8(&mut dec)?)?;
            let rationale = get_str(&mut dec, MAX_TEXT_BYTES)?;
            let support_pack_ref = get_str(&mut dec, MAX_ID_BYTES)?;
            decisions.push(ClassificationDecision {
                domain,
                assigned_class,
                rationale,
                support_pack_ref,
            });
        }
        let support_pack_ref = get_str(&mut dec, MAX_ID_BYTES)?;
        let sig = dec
            .get_fixed::<32>()
            .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let date = get_date(&mut dec)?;
        let claim_flag = get_u8(&mut dec)?;
        if claim_flag != 0 {
            return Err(ReservesError::corrupt(
                "INV-002 violation: reserve_disclosure_claim byte must be 0",
            ));
        }
        dec.finish()
            .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let act = Self {
            act_id,
            person_ref,
            rpo_membership,
            relevant_experience_doc,
            scope_deposit_id,
            decisions,
            support_pack_ref,
            signature_digest: Digest32(sig),
            date,
        };
        if act.canonical_bytes()? != bytes {
            return Err(ReservesError::corrupt(
                "CPAC bytes are not canonical encoding",
            ));
        }
        Ok(act)
    }

    pub fn content_digest(&self) -> Result<Digest32, ReservesError> {
        Ok(blake3_hash(&self.canonical_bytes()?))
    }
}

/// Authoritative Mineral Resource or Reserve statement in the Hallmark register (`BD-222`, §24.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstimateStatement {
    pub statement_id: String,
    pub deposit_id: String,
    pub effective_date: DateYmd,
    pub kind: StatementKind,
    pub snapshot: SnapshotTriple,
    pub process_inventory: ProcessInventoryInclusion,
    pub price_deck_ref: String,
    /// Declared cut-off specifications (required by S-K 1300 `G-HALL-4`, plan §24.3).
    pub cutoffs: Vec<CutoffSpec>,
    /// Attributable ownership fraction in `(0, 1]` (exact rational, e.g. `615/1000` for NGM Barrick).
    pub ownership_share: ExactRatio,
    pub resource_inclusion: ResourceInclusion,
    pub qp_relationship: QpRelationship,
    pub item22: Item22Treatment,
    pub rows: Vec<StatementRow>,
    /// Sorted unique [`CompetentPersonAct::act_id`] references covering all classified rows (`G-HALL-3`).
    pub cp_acts: Vec<String>,
    /// Confidentiality / MNPI label (`G-HALL-5`).
    pub mnpi: Confidentiality,
    /// Optional prior `statement_id` superseded by this statement (`INV-003`).
    pub supersedes: Option<String>,
}

impl EstimateStatement {
    /// Hard-wired `false` (`INV-002`, `NONGOAL-003`).
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        RESERVE_DISCLOSURE_CLAIM
    }

    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("statement.statement_id", &self.statement_id)?;
        check_id("statement.deposit_id", &self.deposit_id)?;
        self.effective_date.validate()?;
        self.snapshot.validate()?;
        check_id("statement.price_deck_ref", &self.price_deck_ref)?;
        if self.cutoffs.len() > MAX_ITEMS {
            return Err(ReservesError::invalid(
                "statement.cutoffs",
                format!("cutoffs count exceeds {MAX_ITEMS}"),
            ));
        }
        for c in &self.cutoffs {
            c.validate()?;
        }
        if !self.ownership_share.is_positive() || self.ownership_share > ExactRatio::one() {
            return Err(ReservesError::invalid(
                "statement.ownership_share",
                format!(
                    "ownership share must lie in (0, 1], got {}",
                    self.ownership_share
                ),
            ));
        }
        if self.rows.is_empty() || self.rows.len() > MAX_ITEMS {
            return Err(ReservesError::invalid(
                "statement.rows",
                format!("expected 1..={MAX_ITEMS} rows, got {}", self.rows.len()),
            ));
        }
        let mut seen_rows = BTreeSet::new();
        for row in &self.rows {
            row.validate(self.kind, self.process_inventory)?;
            if !seen_rows.insert(row.row_id.as_str()) {
                return Err(ReservesError::invalid(
                    "statement.rows",
                    format!("duplicate row_id '{}'", row.row_id),
                ));
            }
        }
        if self.cp_acts.is_empty() || self.cp_acts.len() > MAX_ITEMS {
            return Err(ReservesError::MissingCompetentPersonAct {
                detail: format!(
                    "statement '{}' requires at least one CompetentPersonAct (G-HALL-3)",
                    self.statement_id
                ),
            });
        }
        for id in &self.cp_acts {
            check_id("statement.cp_acts", id)?;
        }
        if self.cp_acts.windows(2).any(|w| w[0] >= w[1]) {
            return Err(ReservesError::invalid(
                "statement.cp_acts",
                "cp_acts must be strictly ascending without duplicates",
            ));
        }
        if let Some(prev) = &self.supersedes {
            check_id("statement.supersedes", prev)?;
            if prev == &self.statement_id {
                return Err(ReservesError::invalid(
                    "statement.supersedes",
                    "statement cannot supersede itself",
                ));
            }
        }
        Ok(())
    }

    /// Returns `Some(true)` if every row for `metal` is `Contained`, `Some(false)` if every row
    /// is `Recoverable`, `None` if no row matches `metal`, or refuses (`FMINE-REF-105`) if the
    /// statement mixes contained and recoverable rows for the same metal.
    pub(crate) fn metal_stage_is_contained(
        &self,
        metal: &str,
    ) -> Result<Option<bool>, ReservesError> {
        let mut stage: Option<bool> = None;
        for row in &self.rows {
            if row.metal_quantity(metal).is_none() {
                continue;
            }
            let is_contained = matches!(row.metal_stage, MetalStage::Contained);
            match stage {
                None => stage = Some(is_contained),
                Some(prev) if prev != is_contained => {
                    return Err(ReservesError::BasisMismatch {
                        detail: format!(
                            "statement '{}' mixes Contained and Recoverable rows for metal '{metal}'",
                            self.statement_id
                        ),
                    });
                }
                Some(_) => {}
            }
        }
        Ok(stage)
    }

    /// Exact total metal across all rows matching `metal` (primary or co-metal) in explicit `unit`.
    /// Refuses (`FMINE-REF-105`) if matching rows mix [`MetalUnit`]s or mix `Contained` and
    /// `Recoverable` metal stages.
    pub fn total_metal(
        &self,
        metal: &str,
        unit: MetalUnit,
    ) -> Result<ExactQuantity, ReservesError> {
        let _ = self.metal_stage_is_contained(metal)?;
        let mut acc = ExactQuantity::zero(unit);
        for row in &self.rows {
            if let Some(qty) = row.metal_quantity(metal) {
                acc = acc.checked_add(qty)?;
            }
        }
        Ok(acc)
    }

    /// Exact total dry tonnes across all rows carrying tonnes (`ProcessInventory` rows with `None` contribute 0).
    pub fn total_tonnes(&self) -> Result<DryTonnes, ReservesError> {
        let mut acc = ExactRatio::zero();
        for row in &self.rows {
            if let Some(t) = row.tonnes {
                acc = acc.checked_add(t.0)?;
            }
        }
        DryTonnes::new(acc)
    }

    /// Canonical `FMNE` `ESTM` v1 bytes.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, ReservesError> {
        self.validate()?;
        let mut enc = Encoder::new_frame(STATEMENT_TAG, REGISTER_FRAME_VERSION);
        enc.put_str(&self.statement_id);
        enc.put_str(&self.deposit_id);
        put_date(&mut enc, self.effective_date);
        enc.put_u8(self.kind.tag());
        enc.put_fixed(&self.snapshot.evidence_cut.0);
        enc.put_fixed(&self.snapshot.spec_hash.0);
        enc.put_u32(self.snapshot.projection_receipt_hashes.len() as u32);
        for h in &self.snapshot.projection_receipt_hashes {
            enc.put_fixed(&h.0);
        }
        enc.put_u8(match self.process_inventory {
            ProcessInventoryInclusion::Included => 1,
            ProcessInventoryInclusion::Excluded => 2,
        });
        enc.put_str(&self.price_deck_ref);
        enc.put_u32(self.cutoffs.len() as u32);
        for c in &self.cutoffs {
            enc.put_str(&c.domain);
            enc.put_str(&c.metal);
            put_ratio(&mut enc, c.value);
            enc.put_str(&c.unit);
            enc.put_str(&c.basis_note);
        }
        put_ratio(&mut enc, self.ownership_share);
        enc.put_u8(match self.resource_inclusion {
            ResourceInclusion::Inclusive => 1,
            ResourceInclusion::Exclusive => 2,
        });
        enc.put_u8(match self.qp_relationship {
            QpRelationship::Independent => 1,
            QpRelationship::Employee => 2,
        });
        enc.put_u8(match self.item22 {
            Item22Treatment::Included => 1,
            Item22Treatment::ProducingIssuerExemption => 2,
        });
        enc.put_u32(self.rows.len() as u32);
        for row in &self.rows {
            enc.put_str(&row.row_id);
            enc.put_str(&row.domain);
            enc.put_u8(row.source.tag());
            match &row.route {
                None => enc.put_u8(0),
                Some(ProcessRoute::HeapLeach) => enc.put_u8(1),
                Some(ProcessRoute::DumpLeach) => enc.put_u8(2),
                Some(ProcessRoute::Mill) => enc.put_u8(3),
                Some(ProcessRoute::FlotationPox) => enc.put_u8(4),
                Some(ProcessRoute::Autoclave) => enc.put_u8(5),
                Some(ProcessRoute::Roaster) => enc.put_u8(6),
                Some(ProcessRoute::Other(s)) => {
                    enc.put_u8(7);
                    enc.put_str(s);
                }
            }
            enc.put_u8(row.point_of_reference.tag());
            match &row.metal_stage {
                MetalStage::Contained => enc.put_u8(1),
                MetalStage::Recoverable { card_ref } => {
                    enc.put_u8(2);
                    enc.put_str(card_ref);
                }
            }
            match row.tonnes {
                None => enc.put_u8(0),
                Some(t) => {
                    enc.put_u8(1);
                    put_ratio(&mut enc, t.0);
                }
            }
            enc.put_u8(row.class.tag());
            enc.put_str(&row.metal);
            put_ratio(&mut enc, row.metal_qty.amount);
            enc.put_u8(row.metal_qty.unit.tag());
            enc.put_u32(row.co_metals.len() as u32);
            for co in &row.co_metals {
                enc.put_str(&co.metal);
                put_ratio(&mut enc, co.metal_qty.amount);
                enc.put_u8(co.metal_qty.unit.tag());
            }
        }
        enc.put_u32(self.cp_acts.len() as u32);
        for id in &self.cp_acts {
            enc.put_str(id);
        }
        // Encode Confidentiality structurally (tag 0 = Public, 1 = Internal/Venture/Mnpi + lists).
        if self.mnpi.is_public() {
            enc.put_u8(0);
        } else {
            enc.put_u8(1);
            let ventures: Vec<&str> = self.mnpi.ventures().map(|v| v.as_str()).collect();
            enc.put_u32(ventures.len() as u32);
            for v in ventures {
                enc.put_str(v);
            }
            let walls: Vec<&str> = self.mnpi.walls().map(|w| w.as_str()).collect();
            enc.put_u32(walls.len() as u32);
            for w in walls {
                enc.put_str(w);
            }
        }
        match &self.supersedes {
            None => enc.put_u8(0),
            Some(prev) => {
                enc.put_u8(1);
                enc.put_str(prev);
            }
        }
        enc.put_u8(u8::from(RESERVE_DISCLOSURE_CLAIM));
        Ok(enc.finish())
    }

    /// Decodes canonical `FMNE` `ESTM` v1 bytes, verifying canonicality.
    pub fn decode_canonical(bytes: &[u8]) -> Result<Self, ReservesError> {
        let mut dec = Decoder::open_frame(
            bytes,
            STATEMENT_TAG,
            REGISTER_FRAME_VERSION,
            REGISTER_FRAME_VERSION,
        )
        .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let statement_id = get_str(&mut dec, MAX_ID_BYTES)?;
        let deposit_id = get_str(&mut dec, MAX_ID_BYTES)?;
        let effective_date = get_date(&mut dec)?;
        let kind = StatementKind::from_tag(get_u8(&mut dec)?)?;
        let evidence_cut = Digest32(
            dec.get_fixed::<32>()
                .map_err(|e| ReservesError::corrupt(e.to_string()))?,
        );
        let spec_hash = Digest32(
            dec.get_fixed::<32>()
                .map_err(|e| ReservesError::corrupt(e.to_string()))?,
        );
        let nh = dec
            .get_u32()
            .map_err(|e| ReservesError::corrupt(e.to_string()))? as usize;
        if nh > MAX_ITEMS {
            return Err(ReservesError::corrupt("projection_receipt_hashes overflow"));
        }
        let mut projection_receipt_hashes = Vec::with_capacity(nh.min(dec.remaining() / 32));
        for _ in 0..nh {
            projection_receipt_hashes.push(Digest32(
                dec.get_fixed::<32>()
                    .map_err(|e| ReservesError::corrupt(e.to_string()))?,
            ));
        }
        let process_inventory = match get_u8(&mut dec)? {
            1 => ProcessInventoryInclusion::Included,
            2 => ProcessInventoryInclusion::Excluded,
            other => {
                return Err(ReservesError::corrupt(format!(
                    "unknown ProcessInventoryInclusion tag {other}"
                )));
            }
        };
        let price_deck_ref = get_str(&mut dec, MAX_ID_BYTES)?;
        let n_cut = dec
            .get_u32()
            .map_err(|e| ReservesError::corrupt(e.to_string()))? as usize;
        if n_cut > MAX_ITEMS {
            return Err(ReservesError::corrupt("cutoffs count overflow"));
        }
        let mut cutoffs = Vec::with_capacity(n_cut.min(dec.remaining() / 16));
        for _ in 0..n_cut {
            let domain = get_str(&mut dec, MAX_ID_BYTES)?;
            let metal = get_str(&mut dec, MAX_ID_BYTES)?;
            let value = get_ratio(&mut dec)?;
            let unit = get_str(&mut dec, MAX_ID_BYTES)?;
            let basis_note = get_str(&mut dec, MAX_TEXT_BYTES)?;
            cutoffs.push(CutoffSpec {
                domain,
                metal,
                value,
                unit,
                basis_note,
            });
        }
        let ownership_share = get_ratio(&mut dec)?;
        let resource_inclusion = match get_u8(&mut dec)? {
            1 => ResourceInclusion::Inclusive,
            2 => ResourceInclusion::Exclusive,
            other => {
                return Err(ReservesError::corrupt(format!(
                    "unknown ResourceInclusion tag {other}"
                )));
            }
        };
        let qp_relationship = match get_u8(&mut dec)? {
            1 => QpRelationship::Independent,
            2 => QpRelationship::Employee,
            other => {
                return Err(ReservesError::corrupt(format!(
                    "unknown QpRelationship tag {other}"
                )));
            }
        };
        let item22 = match get_u8(&mut dec)? {
            1 => Item22Treatment::Included,
            2 => Item22Treatment::ProducingIssuerExemption,
            other => {
                return Err(ReservesError::corrupt(format!(
                    "unknown Item22Treatment tag {other}"
                )));
            }
        };
        let nr = dec
            .get_u32()
            .map_err(|e| ReservesError::corrupt(e.to_string()))? as usize;
        if nr > MAX_ITEMS {
            return Err(ReservesError::corrupt("statement row count overflow"));
        }
        let mut rows = Vec::with_capacity(nr.min(dec.remaining() / 32));
        for _ in 0..nr {
            let row_id = get_str(&mut dec, MAX_ID_BYTES)?;
            let domain = get_str(&mut dec, MAX_ID_BYTES)?;
            let source = SourceKind::from_tag(get_u8(&mut dec)?)?;
            let route = match get_u8(&mut dec)? {
                0 => None,
                1 => Some(ProcessRoute::HeapLeach),
                2 => Some(ProcessRoute::DumpLeach),
                3 => Some(ProcessRoute::Mill),
                4 => Some(ProcessRoute::FlotationPox),
                5 => Some(ProcessRoute::Autoclave),
                6 => Some(ProcessRoute::Roaster),
                7 => Some(ProcessRoute::Other(get_str(&mut dec, MAX_TEXT_BYTES)?)),
                other => {
                    return Err(ReservesError::corrupt(format!(
                        "unknown ProcessRoute tag {other}"
                    )));
                }
            };
            let point_of_reference = PointOfReference::from_tag(get_u8(&mut dec)?)?;
            let metal_stage = match get_u8(&mut dec)? {
                1 => MetalStage::Contained,
                2 => MetalStage::Recoverable {
                    card_ref: get_str(&mut dec, MAX_ID_BYTES)?,
                },
                other => {
                    return Err(ReservesError::corrupt(format!(
                        "unknown MetalStage tag {other}"
                    )));
                }
            };
            let tonnes = match get_u8(&mut dec)? {
                0 => None,
                1 => Some(DryTonnes::new(get_ratio(&mut dec)?)?),
                other => return Err(ReservesError::corrupt(format!("tonnes tag {other}"))),
            };
            let class = ClassificationLabel::from_tag(get_u8(&mut dec)?)?;
            let metal = get_str(&mut dec, MAX_ID_BYTES)?;
            let amount = get_ratio(&mut dec)?;
            let unit = MetalUnit::from_tag(get_u8(&mut dec)?)?;
            let n_co =
                dec.get_u32()
                    .map_err(|e| ReservesError::corrupt(e.to_string()))? as usize;
            if n_co > MAX_ITEMS {
                return Err(ReservesError::corrupt("co_metals count overflow"));
            }
            let mut co_metals = Vec::with_capacity(n_co.min(dec.remaining() / 16));
            for _ in 0..n_co {
                let cm_metal = get_str(&mut dec, MAX_ID_BYTES)?;
                let cm_amount = get_ratio(&mut dec)?;
                let cm_unit = MetalUnit::from_tag(get_u8(&mut dec)?)?;
                co_metals.push(CoMetalEntry {
                    metal: cm_metal,
                    metal_qty: ExactQuantity::new(cm_amount, cm_unit),
                });
            }
            rows.push(StatementRow {
                row_id,
                domain,
                source,
                route,
                point_of_reference,
                metal_stage,
                tonnes,
                class,
                metal,
                metal_qty: ExactQuantity::new(amount, unit),
                co_metals,
            });
        }
        let nc = dec
            .get_u32()
            .map_err(|e| ReservesError::corrupt(e.to_string()))? as usize;
        if nc > MAX_ITEMS {
            return Err(ReservesError::corrupt("cp_acts count overflow"));
        }
        let mut cp_acts = Vec::with_capacity(nc);
        for _ in 0..nc {
            cp_acts.push(get_str(&mut dec, MAX_ID_BYTES)?);
        }
        let mnpi = decode_confidentiality(&mut dec)?;
        let supersedes = match get_u8(&mut dec)? {
            0 => None,
            1 => Some(get_str(&mut dec, MAX_ID_BYTES)?),
            other => return Err(ReservesError::corrupt(format!("supersedes tag {other}"))),
        };
        let claim_flag = get_u8(&mut dec)?;
        if claim_flag != 0 {
            return Err(ReservesError::corrupt(
                "INV-002 violation: reserve_disclosure_claim byte must be 0",
            ));
        }
        dec.finish()
            .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let stmt = Self {
            statement_id,
            deposit_id,
            effective_date,
            kind,
            snapshot: SnapshotTriple {
                evidence_cut,
                spec_hash,
                projection_receipt_hashes,
            },
            process_inventory,
            price_deck_ref,
            cutoffs,
            ownership_share,
            resource_inclusion,
            qp_relationship,
            item22,
            rows,
            cp_acts,
            mnpi,
            supersedes,
        };
        if stmt.canonical_bytes()? != bytes {
            return Err(ReservesError::corrupt(
                "ESTM bytes are not canonical encoding",
            ));
        }
        Ok(stmt)
    }

    pub fn content_digest(&self) -> Result<Digest32, ReservesError> {
        Ok(blake3_hash(&self.canonical_bytes()?))
    }
}

/// Public-lane imported issuer reserve assertion (plan §24.3, B7).
/// Kept type-separate from [`EstimateStatement`] so unattested public filing rows can never
/// enter the authoritative register (`G-HALL-3`, `BD-335`).
///
/// An `IssuerReserveRow` has no conversion into [`EstimateStatement`]:
///
/// ```compile_fail,E0277
/// use fmine_core::hash::Digest32;
/// use fmine_reserves::register::{
///     DateYmd, EstimateStatement, ExactQuantity, ExactRatio, IssuerReserveRow, MetalUnit,
/// };
///
/// let row = IssuerReserveRow {
///     issuer: "synthetic-issuer".to_string(),
///     deposit_id: "dep-1".to_string(),
///     filing_vintage: "2025-Q4".to_string(),
///     price_deck_ref: "deck-2025".to_string(),
///     effective_date: DateYmd { year: 2025, month: 12, day: 31 },
///     metal: "Au".to_string(),
///     quantity: ExactQuantity::new(ExactRatio::from_i64(100), MetalUnit::TroyOz),
///     source_sha256: Digest32([7u8; 32]),
///     locator: "MDA.pdf#p71".to_string(),
/// };
/// let _stmt: EstimateStatement = row.into();
/// ```
///
/// Nor can an `IssuerReserveRow` be passed to authoritative `EstimateStatement` guards or renderers:
///
/// ```compile_fail,E0308
/// use std::collections::BTreeMap;
/// use fmine_core::hash::Digest32;
/// use fmine_reserves::register::{
///     DateYmd, ExactQuantity, ExactRatio, IssuerReserveRow, MetalUnit,
///     verify_statement_cp_coverage,
/// };
///
/// let row = IssuerReserveRow {
///     issuer: "synthetic-issuer".to_string(),
///     deposit_id: "dep-1".to_string(),
///     filing_vintage: "2025-Q4".to_string(),
///     price_deck_ref: "deck-2025".to_string(),
///     effective_date: DateYmd { year: 2025, month: 12, day: 31 },
///     metal: "Au".to_string(),
///     quantity: ExactQuantity::new(ExactRatio::from_i64(100), MetalUnit::TroyOz),
///     source_sha256: Digest32([7u8; 32]),
///     locator: "MDA.pdf#p71".to_string(),
/// };
/// let acts = BTreeMap::new();
/// let _ = verify_statement_cp_coverage(&row, &acts);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuerReserveRow {
    pub issuer: String,
    pub deposit_id: String,
    pub filing_vintage: String,
    pub price_deck_ref: String,
    pub effective_date: DateYmd,
    pub metal: String,
    pub quantity: ExactQuantity,
    pub source_sha256: Digest32,
    pub locator: String,
}

impl IssuerReserveRow {
    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("issuer_row.issuer", &self.issuer)?;
        check_id("issuer_row.deposit_id", &self.deposit_id)?;
        check_id("issuer_row.filing_vintage", &self.filing_vintage)?;
        check_id("issuer_row.price_deck_ref", &self.price_deck_ref)?;
        self.effective_date.validate()?;
        check_id("issuer_row.metal", &self.metal)?;
        if self.quantity.amount.is_negative() {
            return Err(ReservesError::invalid(
                "issuer_row.quantity",
                "issuer reserve quantity must be non-negative",
            ));
        }
        if self.source_sha256.0 == [0u8; 32] {
            return Err(ReservesError::invalid(
                "issuer_row.source_sha256",
                "source_sha256 cannot be all-zero",
            ));
        }
        check_text("issuer_row.locator", &self.locator)
    }
}

/// Guard `G-HALL-3` (plan §24.9): verifies that every `cp_act` referenced by `statement` exists in
/// `acts`, targets `statement.deposit_id`, is valid, and together the cited acts explicitly cover
/// every `(domain, class)` pair present in `statement.rows`.
pub fn verify_statement_cp_coverage(
    statement: &EstimateStatement,
    acts: &BTreeMap<String, CompetentPersonAct>,
) -> Result<(), ReservesError> {
    statement.validate()?;
    let mut covered: BTreeSet<(&str, ClassificationLabel)> = BTreeSet::new();
    for act_id in &statement.cp_acts {
        let act = acts
            .get(act_id)
            .ok_or_else(|| ReservesError::MissingCompetentPersonAct {
                detail: format!(
                    "statement '{}' cites unrecorded CompetentPersonAct '{act_id}'",
                    statement.statement_id
                ),
            })?;
        act.validate()?;
        if act.scope_deposit_id != statement.deposit_id {
            return Err(ReservesError::MissingCompetentPersonAct {
                detail: format!(
                    "CompetentPersonAct '{act_id}' scopes deposit '{}', not statement deposit '{}'",
                    act.scope_deposit_id, statement.deposit_id
                ),
            });
        }
        for d in &act.decisions {
            covered.insert((d.domain.as_str(), d.assigned_class));
        }
    }
    for row in &statement.rows {
        if !covered.contains(&(row.domain.as_str(), row.class)) {
            return Err(ReservesError::MissingCompetentPersonAct {
                detail: format!(
                    "statement '{}' row '{}' (domain '{}', class {:?}) is not covered by any cited CompetentPersonAct",
                    statement.statement_id, row.row_id, row.domain, row.class
                ),
            });
        }
    }
    Ok(())
}

/// Guard `G-HALL-5` (plan §24.9, §31.1): refuses non-public statements or internal sensitivity
/// content from crossing into a public renderer (`FMINE-REF-301`, exit 7).
pub fn guard_public_render(
    statement: &EstimateStatement,
    contains_internal_sensitivity: bool,
) -> Result<(), ReservesError> {
    if !statement.mnpi.is_public() {
        return Err(ReservesError::MnpiWall {
            detail: format!(
                "statement '{}' carries non-public confidentiality label and cannot reach a public renderer",
                statement.statement_id
            ),
        });
    }
    if contains_internal_sensitivity {
        return Err(ReservesError::MnpiWall {
            detail: format!(
                "statement '{}' carries internal sensitivity content refused at public renderer boundary",
                statement.statement_id
            ),
        });
    }
    Ok(())
}

/// Guard `G-HALL-1` (plan §24.9, E023, E031): explicit refusal for any software attempt to assign,
/// suggest, or threshold metrics into resource/reserve class labels.
#[must_use]
pub fn guard_no_software_classification(context: &str) -> ReservesError {
    ReservesError::ClassifierForbidden {
        detail: format!(
            "software classification is forbidden ({context}); resource/reserve classes require a signed human CompetentPersonAct"
        ),
    }
}

pub(crate) fn check_id(field: &str, id: &str) -> Result<(), ReservesError> {
    if id.is_empty() || id.len() > MAX_ID_BYTES {
        return Err(ReservesError::invalid(
            field,
            format!("id must be 1..={MAX_ID_BYTES} bytes, got {}", id.len()),
        ));
    }
    if let Some(c) = id.chars().find(|&c| !c.is_ascii_graphic() || c == '/') {
        return Err(ReservesError::invalid(
            field,
            format!("id must be printable ASCII without '/', found {c:?}"),
        ));
    }
    Ok(())
}

pub(crate) fn check_text(field: &str, text: &str) -> Result<(), ReservesError> {
    if text.trim().is_empty() || text.len() > MAX_TEXT_BYTES || text.chars().any(char::is_control) {
        return Err(ReservesError::invalid(
            field,
            format!("text must be non-empty, <= {MAX_TEXT_BYTES} bytes, without control chars"),
        ));
    }
    Ok(())
}

pub(crate) fn put_date(enc: &mut Encoder, date: DateYmd) {
    enc.put_u16(date.year);
    enc.put_u8(date.month);
    enc.put_u8(date.day);
}

fn get_date(dec: &mut Decoder<'_>) -> Result<DateYmd, ReservesError> {
    let year = dec
        .get_u16()
        .map_err(|e| ReservesError::corrupt(e.to_string()))?;
    let month = get_u8(dec)?;
    let day = get_u8(dec)?;
    DateYmd::new(year, month, day)
}

pub(crate) fn put_ratio(enc: &mut Encoder, r: ExactRatio) {
    enc.put_fixed(&r.num().to_le_bytes());
    enc.put_fixed(&r.den().to_le_bytes());
}

fn get_ratio(dec: &mut Decoder<'_>) -> Result<ExactRatio, ReservesError> {
    let num = i128::from_le_bytes(
        dec.get_fixed::<16>()
            .map_err(|e| ReservesError::corrupt(e.to_string()))?,
    );
    let den = i128::from_le_bytes(
        dec.get_fixed::<16>()
            .map_err(|e| ReservesError::corrupt(e.to_string()))?,
    );
    ExactRatio::new(num, den)
}

fn get_u8(dec: &mut Decoder<'_>) -> Result<u8, ReservesError> {
    dec.get_u8()
        .map_err(|e| ReservesError::corrupt(e.to_string()))
}

fn get_str(dec: &mut Decoder<'_>, max_bytes: usize) -> Result<String, ReservesError> {
    dec.get_str(max_bytes)
        .map(str::to_string)
        .map_err(|e| ReservesError::corrupt(e.to_string()))
}

/// Decodes a structurally encoded [`Confidentiality`] label from `dec`.
fn decode_confidentiality(dec: &mut Decoder<'_>) -> Result<Confidentiality, ReservesError> {
    match get_u8(dec)? {
        0 => Ok(Confidentiality::public()),
        1 => {
            let nv = dec
                .get_u32()
                .map_err(|e| ReservesError::corrupt(e.to_string()))? as usize;
            if nv > MAX_ITEMS {
                return Err(ReservesError::corrupt(
                    "confidentiality venture count overflow",
                ));
            }
            let mut ventures = Vec::with_capacity(nv);
            for _ in 0..nv {
                ventures.push(get_str(dec, MAX_ID_BYTES)?);
            }
            let nw = dec
                .get_u32()
                .map_err(|e| ReservesError::corrupt(e.to_string()))? as usize;
            if nw > MAX_ITEMS {
                return Err(ReservesError::corrupt(
                    "confidentiality wall count overflow",
                ));
            }
            let mut walls = Vec::with_capacity(nw);
            for _ in 0..nw {
                walls.push(get_str(dec, MAX_ID_BYTES)?);
            }
            if ventures.is_empty() && walls.is_empty() {
                return Ok(Confidentiality::internal());
            }
            let reg = fmine_claim::LabelRegistry::new(
                ventures.iter().map(String::as_str),
                walls.iter().map(String::as_str),
            )
            .map_err(|e| ReservesError::corrupt(format!("invalid Confidentiality label: {e:?}")))?;
            let mut label = Confidentiality::internal();
            for v in &ventures {
                let vid = reg
                    .venture(v)
                    .map_err(|e| ReservesError::corrupt(format!("{e:?}")))?;
                label = label.join(&Confidentiality::venture(vid));
            }
            for w in &walls {
                let wid = reg
                    .wall(w)
                    .map_err(|e| ReservesError::corrupt(format!("{e:?}")))?;
                label = label.join(&Confidentiality::mnpi(wid));
            }
            Ok(label)
        }
        other => Err(ReservesError::corrupt(format!(
            "invalid Confidentiality tag {other}"
        ))),
    }
}

// =========================================================================
// Shared declarative TOML worksheet parsing helpers (used by `rollforward` and `render`).
// =========================================================================

pub const WORKSHEET_NO_CLAIM: &str = "Hallmark reserve register & roll-forward computation from declared inputs. Not a resource/reserve disclosure claim, not an investment recommendation, and never classifies resources or reserves; humans sign (INV-002, G-HALL-1).";

pub(crate) fn escape_md_cell(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' | '|' | '`' => {
                out.push('\\');
                out.push(ch);
            }
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn parse_cp_act_id_list(field: &str, raw: &str) -> Result<Vec<String>, ReservesError> {
    let mut set = BTreeSet::new();
    for part in raw.split(',') {
        let id = part.trim();
        if id.is_empty() {
            return Err(ReservesError::invalid(
                field,
                format!("empty CP act id in list '{raw}'"),
            ));
        }
        check_id(field, id)?;
        if !set.insert(id.to_string()) {
            return Err(ReservesError::invalid(
                field,
                format!("duplicate CP act id '{id}' in list"),
            ));
        }
    }
    Ok(set.into_iter().collect())
}

pub(crate) fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn check_allowed_fields(
    context: &str,
    fields: &[fmine_registry::toml_subset::TomlField],
    allowed: &[&str],
) -> Result<(), ReservesError> {
    for f in fields {
        if !allowed.contains(&f.key.as_str()) {
            return Err(ReservesError::invalid(
                context,
                format!("unknown field '{}' at line {}", f.key, f.line),
            ));
        }
    }
    Ok(())
}

pub(crate) fn check_allowed_tables(
    doc: &fmine_registry::toml_subset::TomlDoc,
    allowed: &[&str],
) -> Result<(), ReservesError> {
    for row in &doc.rows {
        if !allowed.contains(&row.table.as_str()) {
            return Err(ReservesError::invalid(
                "worksheet.table",
                format!("unknown table [[{}]] at line {}", row.table, row.line),
            ));
        }
    }
    Ok(())
}

pub(crate) fn req_str<'a>(
    fields: &'a [fmine_registry::toml_subset::TomlField],
    context: &str,
    key: &str,
) -> Result<&'a str, ReservesError> {
    let f = fields.iter().find(|f| f.key == key).ok_or_else(|| {
        ReservesError::invalid(context, format!("missing required field '{key}'"))
    })?;
    match &f.value {
        fmine_registry::toml_subset::TomlValue::Str(s) => Ok(s.as_str()),
        fmine_registry::toml_subset::TomlValue::Int(_) => Err(ReservesError::invalid(
            context,
            format!("field '{key}' at line {} must be a string", f.line),
        )),
    }
}

pub(crate) fn opt_str<'a>(
    fields: &'a [fmine_registry::toml_subset::TomlField],
    context: &str,
    key: &str,
) -> Result<Option<&'a str>, ReservesError> {
    let Some(f) = fields.iter().find(|f| f.key == key) else {
        return Ok(None);
    };
    match &f.value {
        fmine_registry::toml_subset::TomlValue::Str(s) => Ok(Some(s.as_str())),
        fmine_registry::toml_subset::TomlValue::Int(_) => Err(ReservesError::invalid(
            context,
            format!("field '{key}' at line {} must be a string", f.line),
        )),
    }
}

pub(crate) fn req_int(
    fields: &[fmine_registry::toml_subset::TomlField],
    context: &str,
    key: &str,
) -> Result<i64, ReservesError> {
    let f = fields.iter().find(|f| f.key == key).ok_or_else(|| {
        ReservesError::invalid(context, format!("missing required field '{key}'"))
    })?;
    match &f.value {
        fmine_registry::toml_subset::TomlValue::Int(n) => Ok(*n),
        fmine_registry::toml_subset::TomlValue::Str(_) => Err(ReservesError::invalid(
            context,
            format!("field '{key}' at line {} must be an integer", f.line),
        )),
    }
}

pub(crate) fn opt_int(
    fields: &[fmine_registry::toml_subset::TomlField],
    context: &str,
    key: &str,
) -> Result<Option<i64>, ReservesError> {
    let Some(f) = fields.iter().find(|f| f.key == key) else {
        return Ok(None);
    };
    match &f.value {
        fmine_registry::toml_subset::TomlValue::Int(n) => Ok(Some(*n)),
        fmine_registry::toml_subset::TomlValue::Str(_) => Err(ReservesError::invalid(
            context,
            format!("field '{key}' at line {} must be an integer", f.line),
        )),
    }
}

/// Parses an exact rational (`"num/den"`) or exact decimal (`"-?digits(.digits)?"`) into `ExactRatio`
/// with zero floating-point conversion.
pub(crate) fn parse_exact_ratio(field: &str, raw: &str) -> Result<ExactRatio, ReservesError> {
    let s = raw.trim();
    if s.is_empty() || s != raw {
        return Err(ReservesError::invalid(
            field,
            format!("invalid exact number '{raw}' (no leading/trailing whitespace)"),
        ));
    }
    if let Some((num_s, den_s)) = s.split_once('/') {
        let num_digits = num_s.strip_prefix('-').unwrap_or(num_s);
        if num_digits.is_empty()
            || !num_digits.bytes().all(|b| b.is_ascii_digit())
            || den_s.is_empty()
            || !den_s.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(ReservesError::invalid(
                field,
                format!("invalid rational '{raw}' (expected '-?digits/digits')"),
            ));
        }
        let num = num_s
            .parse::<i128>()
            .map_err(|_| ReservesError::invalid(field, format!("invalid numerator '{raw}'")))?;
        let den = den_s
            .parse::<i128>()
            .map_err(|_| ReservesError::invalid(field, format!("invalid denominator '{raw}'")))?;
        if den <= 0 {
            return Err(ReservesError::invalid(
                field,
                format!("rational denominator must be positive in '{raw}'"),
            ));
        }
        return ExactRatio::new(num, den);
    }
    let (neg, body) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    if body.is_empty() {
        return Err(ReservesError::invalid(
            field,
            format!("invalid exact number '{raw}'"),
        ));
    }
    let (int_part, frac_part) = match body.split_once('.') {
        Some((i, f)) => {
            if i.is_empty() || f.is_empty() || f.contains('.') {
                return Err(ReservesError::invalid(
                    field,
                    format!("invalid decimal '{raw}'"),
                ));
            }
            (i, f)
        }
        None => (body, ""),
    };
    if !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(ReservesError::invalid(
            field,
            format!("non-digit character in exact number '{raw}'"),
        ));
    }
    let mut digits = String::with_capacity(int_part.len() + frac_part.len());
    digits.push_str(int_part);
    digits.push_str(frac_part);
    let unsigned = digits
        .parse::<i128>()
        .map_err(|_| ReservesError::invalid(field, format!("exact number overflow '{raw}'")))?;
    let signed = if neg {
        unsigned.checked_neg().ok_or_else(|| {
            ReservesError::invalid(field, format!("exact number overflow '{raw}'"))
        })?
    } else {
        unsigned
    };
    let frac_len = u32::try_from(frac_part.len())
        .map_err(|_| ReservesError::invalid(field, format!("fraction too long in '{raw}'")))?;
    let den = 10_i128
        .checked_pow(frac_len)
        .ok_or_else(|| ReservesError::invalid(field, format!("scale overflow in '{raw}'")))?;
    ExactRatio::new(signed, den)
}

pub(crate) fn parse_date_ymd(field: &str, raw: &str) -> Result<DateYmd, ReservesError> {
    let b = raw.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return Err(ReservesError::invalid(
            field,
            format!("expected YYYY-MM-DD date, got '{raw}'"),
        ));
    }
    let y = raw[0..4]
        .parse::<u16>()
        .map_err(|_| ReservesError::invalid(field, format!("invalid year in '{raw}'")))?;
    let m = raw[5..7]
        .parse::<u8>()
        .map_err(|_| ReservesError::invalid(field, format!("invalid month in '{raw}'")))?;
    let d = raw[8..10]
        .parse::<u8>()
        .map_err(|_| ReservesError::invalid(field, format!("invalid day in '{raw}'")))?;
    DateYmd::new(y, m, d)
}

pub(crate) fn parse_digest32_hex(field: &str, raw: &str) -> Result<Digest32, ReservesError> {
    let bytes = raw.as_bytes();
    if bytes.len() != 64 {
        return Err(ReservesError::invalid(
            field,
            format!(
                "expected 64-character lowercase hex digest, got {} bytes",
                bytes.len()
            ),
        ));
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = hex_nibble(bytes[i * 2]).ok_or_else(|| {
            ReservesError::invalid(field, format!("non-lowercase-hex digest '{raw}'"))
        })?;
        let lo = hex_nibble(bytes[i * 2 + 1]).ok_or_else(|| {
            ReservesError::invalid(field, format!("non-lowercase-hex digest '{raw}'"))
        })?;
        out[i] = (hi << 4) | lo;
    }
    Ok(Digest32(out))
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

pub(crate) fn parse_bool_str(field: &str, raw: &str) -> Result<bool, ReservesError> {
    match raw {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(ReservesError::invalid(
            field,
            format!("expected 'true' or 'false', got '{other}'"),
        )),
    }
}

pub(crate) fn parse_metal_unit(field: &str, raw: &str) -> Result<MetalUnit, ReservesError> {
    match raw {
        "toz" | "oz" => Ok(MetalUnit::TroyOz),
        "kg" => Ok(MetalUnit::Kilogram),
        "t" => Ok(MetalUnit::Tonne),
        "lb" => Ok(MetalUnit::Pound),
        other => Err(ReservesError::invalid(
            field,
            format!("unsupported metal unit '{other}' (expected toz, kg, t, or lb)"),
        )),
    }
}

pub(crate) fn parse_statement_kind(field: &str, raw: &str) -> Result<StatementKind, ReservesError> {
    match raw {
        "reserve" => Ok(StatementKind::Reserve),
        "resource" => Ok(StatementKind::Resource),
        other => Err(ReservesError::invalid(
            field,
            format!("unsupported statement kind '{other}' (expected 'reserve' or 'resource')"),
        )),
    }
}

pub(crate) fn parse_class_label(
    field: &str,
    raw: &str,
) -> Result<ClassificationLabel, ReservesError> {
    match raw {
        "measured" => Ok(ClassificationLabel::Resource(ResourceClass::Measured)),
        "indicated" => Ok(ClassificationLabel::Resource(ResourceClass::Indicated)),
        "inferred" => Ok(ClassificationLabel::Resource(ResourceClass::Inferred)),
        "proved" | "proven" => Ok(ClassificationLabel::Reserve(ReserveClass::Proved)),
        "probable" => Ok(ClassificationLabel::Reserve(ReserveClass::Probable)),
        other => Err(ReservesError::invalid(
            field,
            format!("unsupported classification '{other}'"),
        )),
    }
}

pub(crate) fn class_label_code(label: ClassificationLabel) -> &'static str {
    match label {
        ClassificationLabel::Resource(ResourceClass::Measured) => "measured",
        ClassificationLabel::Resource(ResourceClass::Indicated) => "indicated",
        ClassificationLabel::Resource(ResourceClass::Inferred) => "inferred",
        ClassificationLabel::Reserve(ReserveClass::Proved) => "proved",
        ClassificationLabel::Reserve(ReserveClass::Probable) => "probable",
    }
}

pub(crate) fn parse_source_kind(field: &str, raw: &str) -> Result<SourceKind, ReservesError> {
    match raw {
        "in_situ_open_pit" => Ok(SourceKind::InSituOpenPit),
        "in_situ_underground" => Ok(SourceKind::InSituUnderground),
        "stockpile" => Ok(SourceKind::Stockpile),
        "process_inventory" => Ok(SourceKind::ProcessInventory),
        other => Err(ReservesError::invalid(
            field,
            format!("unsupported source kind '{other}'"),
        )),
    }
}

pub(crate) fn parse_process_route(raw: &str) -> ProcessRoute {
    match raw {
        "heap_leach" => ProcessRoute::HeapLeach,
        "dump_leach" => ProcessRoute::DumpLeach,
        "mill" => ProcessRoute::Mill,
        "flotation_pox" => ProcessRoute::FlotationPox,
        "autoclave" => ProcessRoute::Autoclave,
        "roaster" => ProcessRoute::Roaster,
        other => ProcessRoute::Other(other.to_string()),
    }
}

pub(crate) fn parse_point_of_reference(
    field: &str,
    raw: &str,
) -> Result<PointOfReference, ReservesError> {
    match raw {
        "in_situ" => Ok(PointOfReference::InSitu),
        "rom_at_crusher" => Ok(PointOfReference::RomAtCrusher),
        "plant_feed" => Ok(PointOfReference::PlantFeed),
        "product" => Ok(PointOfReference::Product),
        other => Err(ReservesError::invalid(
            field,
            format!("unsupported point_of_reference '{other}'"),
        )),
    }
}

pub(crate) fn parse_metal_stage(field: &str, raw: &str) -> Result<MetalStage, ReservesError> {
    if raw == "contained" {
        return Ok(MetalStage::Contained);
    }
    if let Some(card_ref) = raw.strip_prefix("recoverable:")
        && !card_ref.trim().is_empty()
    {
        return Ok(MetalStage::Recoverable {
            card_ref: card_ref.to_string(),
        });
    }
    Err(ReservesError::invalid(
        field,
        format!(
            "unsupported metal_stage '{raw}' (expected 'contained' or 'recoverable:<card_ref>')"
        ),
    ))
}

pub(crate) fn parse_process_inventory(
    field: &str,
    raw: &str,
) -> Result<ProcessInventoryInclusion, ReservesError> {
    match raw {
        "included" => Ok(ProcessInventoryInclusion::Included),
        "excluded" => Ok(ProcessInventoryInclusion::Excluded),
        other => Err(ReservesError::invalid(
            field,
            format!("unsupported process_inventory '{other}'"),
        )),
    }
}

pub(crate) fn parse_resource_inclusion(
    field: &str,
    raw: &str,
) -> Result<ResourceInclusion, ReservesError> {
    match raw {
        "inclusive" => Ok(ResourceInclusion::Inclusive),
        "exclusive" => Ok(ResourceInclusion::Exclusive),
        other => Err(ReservesError::invalid(
            field,
            format!("unsupported resource_inclusion '{other}'"),
        )),
    }
}

pub(crate) fn parse_qp_relationship(
    field: &str,
    raw: &str,
) -> Result<QpRelationship, ReservesError> {
    match raw {
        "independent" => Ok(QpRelationship::Independent),
        "employee" => Ok(QpRelationship::Employee),
        other => Err(ReservesError::invalid(
            field,
            format!("unsupported qp_relationship '{other}'"),
        )),
    }
}

pub(crate) fn parse_item22(field: &str, raw: &str) -> Result<Item22Treatment, ReservesError> {
    match raw {
        "included" => Ok(Item22Treatment::Included),
        "producing_issuer_exemption" => Ok(Item22Treatment::ProducingIssuerExemption),
        other => Err(ReservesError::invalid(
            field,
            format!("unsupported item22 '{other}'"),
        )),
    }
}

pub(crate) fn parse_confidentiality_str(
    field: &str,
    raw: &str,
) -> Result<Confidentiality, ReservesError> {
    if raw == "public" {
        return Ok(Confidentiality::public());
    }
    if raw == "internal" {
        return Ok(Confidentiality::internal());
    }
    if let Some(wall) = raw.strip_prefix("mnpi:")
        && !wall.trim().is_empty()
    {
        let reg =
            fmine_claim::LabelRegistry::new(std::iter::empty::<&str>(), [wall]).map_err(|e| {
                ReservesError::invalid(field, format!("invalid MNPI wall '{wall}': {e:?}"))
            })?;
        let wid = reg
            .wall(wall)
            .map_err(|e| ReservesError::invalid(field, format!("{e:?}")))?;
        return Ok(Confidentiality::mnpi(wid));
    }
    if let Some(venture) = raw.strip_prefix("venture:")
        && !venture.trim().is_empty()
    {
        let reg = fmine_claim::LabelRegistry::new([venture], std::iter::empty::<&str>()).map_err(
            |e| ReservesError::invalid(field, format!("invalid venture label '{venture}': {e:?}")),
        )?;
        let vid = reg
            .venture(venture)
            .map_err(|e| ReservesError::invalid(field, format!("{e:?}")))?;
        return Ok(Confidentiality::venture(vid));
    }
    Err(ReservesError::invalid(
        field,
        format!(
            "unsupported confidentiality '{raw}' (expected 'public', 'internal', 'mnpi:<wall>', or 'venture:<name>')"
        ),
    ))
}

pub(crate) fn parse_cp_acts_from_doc(
    doc: &fmine_registry::toml_subset::TomlDoc,
    default_deposit: &str,
) -> Result<std::collections::BTreeMap<String, CompetentPersonAct>, ReservesError> {
    let mut decisions_by_act: std::collections::BTreeMap<String, Vec<ClassificationDecision>> =
        std::collections::BTreeMap::new();
    for row in doc.rows_of("cp_decision") {
        check_allowed_fields(
            "cp_decision",
            &row.fields,
            &["act_id", "domain", "class", "rationale", "support_pack_ref"],
        )?;
        let act_id = req_str(&row.fields, "cp_decision", "act_id")?.to_string();
        let domain = req_str(&row.fields, "cp_decision", "domain")?.to_string();
        let assigned_class = parse_class_label(
            "cp_decision.class",
            req_str(&row.fields, "cp_decision", "class")?,
        )?;
        let rationale = req_str(&row.fields, "cp_decision", "rationale")?.to_string();
        let support_pack_ref = req_str(&row.fields, "cp_decision", "support_pack_ref")?.to_string();
        decisions_by_act
            .entry(act_id)
            .or_default()
            .push(ClassificationDecision {
                domain,
                assigned_class,
                rationale,
                support_pack_ref,
            });
    }

    let mut acts = std::collections::BTreeMap::new();
    for row in doc.rows_of("cp_act") {
        check_allowed_fields(
            "cp_act",
            &row.fields,
            &[
                "act_id",
                "person_ref",
                "rpo_membership",
                "relevant_experience_doc",
                "scope_deposit_id",
                "support_pack_ref",
                "signature_digest",
                "date",
            ],
        )?;
        let act_id = req_str(&row.fields, "cp_act", "act_id")?.to_string();
        let decisions = decisions_by_act.remove(&act_id).unwrap_or_default();
        let act = CompetentPersonAct {
            act_id: act_id.clone(),
            person_ref: req_str(&row.fields, "cp_act", "person_ref")?.to_string(),
            rpo_membership: req_str(&row.fields, "cp_act", "rpo_membership")?.to_string(),
            relevant_experience_doc: req_str(&row.fields, "cp_act", "relevant_experience_doc")?
                .to_string(),
            scope_deposit_id: opt_str(&row.fields, "cp_act", "scope_deposit_id")?
                .unwrap_or(default_deposit)
                .to_string(),
            decisions,
            support_pack_ref: req_str(&row.fields, "cp_act", "support_pack_ref")?.to_string(),
            signature_digest: parse_digest32_hex(
                "cp_act.signature_digest",
                req_str(&row.fields, "cp_act", "signature_digest")?,
            )?,
            date: parse_date_ymd("cp_act.date", req_str(&row.fields, "cp_act", "date")?)?,
        };
        if acts.insert(act_id.clone(), act).is_some() {
            return Err(ReservesError::invalid(
                "cp_act.act_id",
                format!("duplicate cp_act '{act_id}'"),
            ));
        }
    }
    if let Some((orphan, _)) = decisions_by_act.into_iter().next() {
        return Err(ReservesError::invalid(
            "cp_decision.act_id",
            format!("cp_decision cites undeclared cp_act '{orphan}'"),
        ));
    }
    Ok(acts)
}

pub(crate) fn parse_statement_row(
    row: &fmine_registry::toml_subset::TomlRow,
    table_name: &str,
    default_metal: Option<&str>,
    default_unit: Option<MetalUnit>,
    co_metals: Vec<CoMetalEntry>,
) -> Result<StatementRow, ReservesError> {
    check_allowed_fields(
        table_name,
        &row.fields,
        &[
            "row_id",
            "domain",
            "class",
            "source",
            "route",
            "point_of_reference",
            "metal_stage",
            "tonnes",
            "metal",
            "unit",
            "metal_qty",
        ],
    )?;
    let row_id = req_str(&row.fields, table_name, "row_id")?.to_string();
    let domain = req_str(&row.fields, table_name, "domain")?.to_string();
    let class = parse_class_label(table_name, req_str(&row.fields, table_name, "class")?)?;
    let source = parse_source_kind(table_name, req_str(&row.fields, table_name, "source")?)?;
    let route = opt_str(&row.fields, table_name, "route")?.map(parse_process_route);
    let point_of_reference = parse_point_of_reference(
        table_name,
        req_str(&row.fields, table_name, "point_of_reference")?,
    )?;
    let metal_stage = match opt_str(&row.fields, table_name, "metal_stage")? {
        Some(raw) => parse_metal_stage(table_name, raw)?,
        None => MetalStage::Contained,
    };
    let tonnes = match opt_str(&row.fields, table_name, "tonnes")? {
        Some(raw) => Some(DryTonnes::new(parse_exact_ratio("row.tonnes", raw)?)?),
        None => None,
    };
    let metal = match opt_str(&row.fields, table_name, "metal")? {
        Some(m) => m.to_string(),
        None => default_metal
            .ok_or_else(|| ReservesError::invalid(table_name, "missing required field 'metal'"))?
            .to_string(),
    };
    let unit = match opt_str(&row.fields, table_name, "unit")? {
        Some(u) => parse_metal_unit("row.unit", u)?,
        None => default_unit
            .ok_or_else(|| ReservesError::invalid(table_name, "missing required field 'unit'"))?,
    };
    let amount = parse_exact_ratio(
        "row.metal_qty",
        req_str(&row.fields, table_name, "metal_qty")?,
    )?;
    Ok(StatementRow {
        row_id,
        domain,
        source,
        route,
        point_of_reference,
        metal_stage,
        tonnes,
        class,
        metal,
        metal_qty: ExactQuantity::new(amount, unit),
        co_metals,
    })
}
