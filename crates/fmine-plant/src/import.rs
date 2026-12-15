//! Determinism: Exact
//!
//! Recovery-led GATE-DATA-03 metallurgical-balance and sampler record types and exact monthly
//! parity engine (`BD-336` / `bd-chwo`, plan §17.5, §34.4, §37.3).
//!
//! Pure K2 kernel: zero IO, zero bare `f64`, exact `ExactQty` rational arithmetic throughout.
//! Every imported record carries a validated [`QuadTemporalStamp`]. Parity compares recomputed
//! mass-measured and two-product recoveries against the site's printed recovery on its exact
//! half-ULP rounding interval — never adding an unstated site tolerance.
//!
//! NO-CLAIM: Parity with a site's published metallurgical balance reproduces arithmetic under the
//! site's own numbers (including any head-sampler or weightometer bias); parity is never truth.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_time::QuadTemporalStamp;
use fmine_units::ExactQty;

/// Mandatory epistemic boundary statement attached to every monthly parity verdict.
pub const MET_IMPORT_PARITY_NO_CLAIM: &str = "Parity checks arithmetic reproduction against the site's own printed metallurgical balance on its exact printed rounding interval without adding unstated tolerances. Parity with a biased site statement is not physical truth and does not attest sampling accuracy or regulatory compliance.";

/// Machine-readable documentation block for `fmine robot-docs` (`plant met-import`).
pub const ROBOT_DOCS_JSON: &str = concat!(
    r#"{"verb":"plant met-import","usage":"plant met-import --cas <dir> --balance <csv> [--sampler <csv>] [--assay <csv>] [--shipment <csv> [--provisional-shipment <csv>] [--concentrate-stock <toml> [--next-stock <toml> <settled-csv>]... [--quarterly-review-usd <amount>]]] [--feed-tag <csv>] [--strip-personal]","#,
    r#""quarterly_review":"--quarterly-review-usd sets a positive absolute closing cost difference for a stock review. At each UTC quarter start use the latest available worksheet. Compare with the subsequent three-month close. Require contiguous full YYYY-MM UTC stock periods. Partial quarters, absent history and pending outcomes stay unscored.","#,
    r#""concentrate_stock":"With --shipment, supply a single project-total Cu stock worksheet ending in [[custody]]. Bind the exact balance and settled CSV hashes. Each issue ID is a whole settled lot, receipts come from plant:<period>. See tests/plant/concentrate_close.toml. Cost uses book movements only.","#,
    r#""following_periods":"Repeat --next-stock <toml> <settled-csv> in chronological order with the same balance export. Opening quantities and costs must match the previous book exactly. settlement_sensitivity replays final dry tonnes and Cu at dispatch without changing the book. --provisional-shipment applies to the first export only.","#,
    r#""dialects":["met_balance_month_v1","met_sampler_record_v1","met_assay_record_v1","met_shipment_v1","met_feed_tag_v1"],"determinism":"Exact","#,
    r#""composite_review":"COMPOSITE_SAMPLE_ID on each balance stream links to SAMPLE_ID in sampler and assay files. Only matching whole-period composites available at statement close qualify.","#,
    r#""shipment_restatement":"Provide --provisional-shipment and --shipment for earlier and later records. Both use SETTLEMENT_CU_PCT on declared dry tonnes. Exact lot and physical interval identify matches.","#,
    r#""invoice_columns":["CU_PAYABLE_FRACTION","PRICE_USD_PER_PAYABLE_CU_T","TC_USD_PER_DRY_T","RC_USD_PER_PAYABLE_CU_T","OTHER_DEDUCTIONS_USD","NET_INVOICE_USD"],"#,
    r#""invoice_review":"Any invoice column requests all six fields per supplied shipment row. Results in shipment_restatement.lots[].invoice use exact USD at 100% project basis. Check status on every lot. A missing counterpart has no change. No payment or plant-to-shipment link is inferred.","#,
    r#""personal_data_default":"refuse (FMINE-REF-303; --strip-personal excludes declared personal columns)","no_claim":"Parity reproduces arithmetic on exact printed rounding intervals without unstated site tolerances; parity with a biased statement is not physical truth."}"#
);

/// Physical stream role in a monthly metallurgical balance (`BD-336`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StreamRole {
    Feed,
    Concentrate,
    Tail,
    Other,
}

impl StreamRole {
    pub fn parse(raw: &str) -> Result<Self, Refusal> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "feed" | "head" | "mill_feed" => Ok(Self::Feed),
            "concentrate" | "conc" | "product" => Ok(Self::Concentrate),
            "tail" | "tails" | "tailing" | "tailings" => Ok(Self::Tail),
            "other" => Ok(Self::Other),
            other => Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                format!("unknown metallurgical balance stream role '{other}'"),
            )),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Feed => "Feed",
            Self::Concentrate => "Concentrate",
            Self::Tail => "Tail",
            Self::Other => "Other",
        }
    }
}

/// Chemical species tracked in metallurgical balance and assay records (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Species {
    CuT,
    CuAs,
    Au,
    Ag,
    Other(String),
}

impl Species {
    pub fn parse(raw: &str) -> Result<Self, Refusal> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                "empty chemical species identifier",
            ));
        }
        match trimmed.to_ascii_lowercase().as_str() {
            "cut" | "cu_t" | "cu" | "total_cu" => Ok(Self::CuT),
            "cuas" | "cu_as" | "as_cu" | "acid_soluble_cu" => Ok(Self::CuAs),
            "au" => Ok(Self::Au),
            "ag" => Ok(Self::Ag),
            _ => Ok(Self::Other(trimmed.to_string())),
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::CuT => "CuT",
            Self::CuAs => "CuAS",
            Self::Au => "Au",
            Self::Ag => "Ag",
            Self::Other(s) => s.as_str(),
        }
    }
}

/// Explicit grade unit on a stream row (`wt_pct` or `g_per_t` — never converted implicitly).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GradeUnit {
    /// Weight percent (`1 wt_pct = 1/100` mass fraction).
    WtPct,
    /// Grams per metric tonne (`1 g_per_t = 1/1_000_000` mass fraction).
    GramsPerTonne,
}

impl GradeUnit {
    pub fn parse(raw: &str) -> Result<Self, Refusal> {
        match raw.trim() {
            "wt_pct" => Ok(Self::WtPct),
            "g_per_t" => Ok(Self::GramsPerTonne),
            other => Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                format!("unsupported grade unit '{other}' (expected 'wt_pct' or 'g_per_t')"),
            )),
        }
    }

    /// Converts a non-negative grade value into an exact dimensionless mass fraction in `[0, 1]`.
    pub fn to_mass_fraction(self, value: ExactQty) -> Result<ExactQty, Refusal> {
        if value.num() < 0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("negative grade value {}", fmt_qty(value)),
            ));
        }
        let scale = match self {
            Self::WtPct => ExactQty::new(1, 100),
            Self::GramsPerTonne => ExactQty::new(1, 1_000_000),
        }
        .map_err(|e| Refusal::new(RefusalCode::NumericalCertificateFailed207, e.to_string()))?;
        let frac = exact_mul(value, scale)?;
        if frac.num() > frac.den() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("grade mass fraction {} exceeds 1", fmt_qty(frac)),
            ));
        }
        Ok(frac)
    }
}

/// Explicit mass unit on dry/wet tonnage inputs (`t` or `kt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TonneUnit {
    Tonnes,
    Kilotonnes,
}

impl TonneUnit {
    pub fn parse(raw: &str) -> Result<Self, Refusal> {
        match raw.trim() {
            "t" => Ok(Self::Tonnes),
            "kt" => Ok(Self::Kilotonnes),
            other => Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                format!("unsupported mass unit '{other}' (expected 't' or 'kt')"),
            )),
        }
    }

    /// Converts a non-negative mass value to exact dry metric tonnes (`t`).
    pub fn to_tonnes(self, value: ExactQty) -> Result<ExactQty, Refusal> {
        if value.num() < 0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("negative tonnage {}", fmt_qty(value)),
            ));
        }
        match self {
            Self::Tonnes => Ok(value),
            Self::Kilotonnes => exact_mul(value, ExactQty::from_integer(1_000)),
        }
    }
}

/// How a balance row's masses/grades were obtained by the site (`BD-336`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RowMethod {
    Measured,
    Calculated,
    Reconciled,
}

impl RowMethod {
    pub fn parse(raw: &str) -> Result<Self, Refusal> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "measured" => Ok(Self::Measured),
            "calculated" => Ok(Self::Calculated),
            "reconciled" => Ok(Self::Reconciled),
            other => Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                format!("unknown stream row method '{other}'"),
            )),
        }
    }
}

/// Recovery formula declared (or omitted) on the site's monthly recovery statement (`BD-336`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RecoveryMethodLabel {
    MassMeasured,
    TwoProduct,
    Reconciled,
    Unstated,
}

impl RecoveryMethodLabel {
    pub fn parse(raw: &str) -> Result<Self, Refusal> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "mass_measured" | "mass" | "actual" | "check_in" => Ok(Self::MassMeasured),
            "two_product" | "two-product" | "assay" | "theoretical" => Ok(Self::TwoProduct),
            "reconciled" => Ok(Self::Reconciled),
            "" | "unstated" | "none" | "unknown" => Ok(Self::Unstated),
            other => Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                format!("unknown stated recovery method '{other}'"),
            )),
        }
    }
}

/// Specific formula identified in a monthly recovery parity verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RecoveryFormula {
    MassMeasured,
    TwoProduct,
}

impl RecoveryFormula {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MassMeasured => "mass_measured",
            Self::TwoProduct => "two_product",
        }
    }
}

/// Stated monthly recovery figure with verbatim raw token and exact printed precision (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintedRecovery {
    pub raw_token: String,
    /// Printed recovery in percentage points (e.g., `91.9` for `91.9%`).
    pub value_pct: ExactQty,
    /// Number of decimal digits after the decimal point (`"91.9"` -> `1`, `"91.67"` -> `2`, `"92"` -> `0`).
    pub printed_precision: u32,
    pub method_label: RecoveryMethodLabel,
}

impl PrintedRecovery {
    /// Exact closed half-ULP rounding interval `[value - 1/(2*10^p), value + 1/(2*10^p)]` in `%`.
    pub fn rounding_interval_pct(&self) -> Result<(ExactQty, ExactQty), Refusal> {
        if self.value_pct.num() < 0
            || cmp_exact(self.value_pct, ExactQty::from_integer(100))?
                == std::cmp::Ordering::Greater
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "stated recovery {}% outside [0, 100]",
                    fmt_qty(self.value_pct)
                ),
            ));
        }
        if self.printed_precision > 12 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "printed precision {} exceeds supported bound 12",
                    self.printed_precision
                ),
            ));
        }
        let scale = 10_i128
            .checked_pow(self.printed_precision)
            .and_then(|p| p.checked_mul(2))
            .ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "printed rounding half-step overflow",
                )
            })?;
        let half_ulp = ExactQty::new(1, scale)
            .map_err(|e| Refusal::new(RefusalCode::NumericalCertificateFailed207, e.to_string()))?;
        let lo = exact_sub(self.value_pct, half_ulp)?;
        let hi = exact_add(self.value_pct, half_ulp)?;
        Ok((lo, hi))
    }
}

/// One species grade reading attached to a stream row (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GradeReading {
    pub species: Species,
    pub value: ExactQty,
    pub unit: GradeUnit,
    pub raw_token: String,
}

/// One stream row in a monthly metallurgical balance (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamRow {
    pub stream: StreamRole,
    /// Dry mass in exact metric tonnes (`t`).
    pub dry_tonnes: ExactQty,
    pub wet_tonnes: Option<ExactQty>,
    pub moisture_fraction: Option<ExactQty>,
    pub grades: Vec<GradeReading>,
    /// Optional stated contained metal in exact metric tonnes (`t`).
    pub stated_contained_t: Option<ExactQty>,
    pub method: RowMethod,
    pub raw_dry_token: String,
    pub stamp: QuadTemporalStamp,
}

/// One monthly metallurgical balance record (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetBalanceMonth {
    pub period: String,
    pub species: Species,
    pub streams: Vec<StreamRow>,
    pub stated_recovery: PrintedRecovery,
    pub source_sha256: String,
    pub source_cas_root: Digest32,
}

/// Sampler record imported from `met_sampler_record_v1` (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplerRecord {
    pub sampler_id: String,
    pub stream: StreamRole,
    pub lot: String,
    pub increments: u64,
    pub cut_interval_s: u64,
    pub stamp: QuadTemporalStamp,
}

/// Laboratory assay record imported from `met_assay_record_v1` (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssayRecord {
    pub sample_id: String,
    pub lab: String,
    pub method: String,
    pub batch: String,
    pub certificate: String,
    pub crm_results: String,
    pub species: Species,
    pub value_mass_fraction: ExactQty,
    pub detection_limit_fraction: ExactQty,
    pub raw_token: String,
    pub stamp: QuadTemporalStamp,
}

/// Seller, buyer, and optional umpire assays on one concentrate shipment (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShipmentAssays {
    pub seller_fraction: ExactQty,
    pub buyer_fraction: ExactQty,
    pub umpire_fraction: Option<ExactQty>,
}

/// Concentrate shipment record imported from `met_shipment_v1` (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shipment {
    pub lot: String,
    pub wet_tonnes: ExactQty,
    pub moisture_fraction: ExactQty,
    pub dry_tonnes: ExactQty,
    pub assays: ShipmentAssays,
    pub settlement_fraction: ExactQty,
    pub stamp: QuadTemporalStamp,
}

/// Fresh vs transitional ore feed tag imported from `met_feed_tag_v1` (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedTag {
    pub period_or_lot: String,
    pub fresh_fraction: ExactQty,
    pub transitional_fraction: ExactQty,
    pub stamp: QuadTemporalStamp,
}

/// Exact wet-to-dry conversion `dry = wet * (1 - moisture_fraction)` (`FMINE-REF-109` if out of domain).
pub fn dry_tonnes_from_wet_and_moisture(
    wet_tonnes: ExactQty,
    moisture_fraction: ExactQty,
) -> Result<ExactQty, Refusal> {
    if wet_tonnes.num() < 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("negative wet tonnes {}", fmt_qty(wet_tonnes)),
        ));
    }
    if moisture_fraction.num() < 0 || moisture_fraction.num() >= moisture_fraction.den() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "moisture fraction {} outside [0, 1)",
                fmt_qty(moisture_fraction)
            ),
        ));
    }
    let dry_factor = exact_sub(ExactQty::from_integer(1), moisture_fraction)?;
    exact_mul(wet_tonnes, dry_factor)
}

/// Validates a [`Shipment`] record's exact wet-to-dry mass conservation (`FMINE-REF-101` on mismatch)
/// and domain bounds on assays (`FMINE-REF-109`).
pub fn validate_shipment(shipment: &Shipment) -> Result<(), Refusal> {
    let expected_dry =
        dry_tonnes_from_wet_and_moisture(shipment.wet_tonnes, shipment.moisture_fraction)?;
    if expected_dry != shipment.dry_tonnes {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            format!(
                "shipment '{}' dry_tonnes ({}) disagrees with wet_tonnes * (1 - moisture) ({})",
                shipment.lot,
                fmt_qty(shipment.dry_tonnes),
                fmt_qty(expected_dry)
            ),
        ));
    }
    for (label, frac) in [
        ("seller", Some(shipment.assays.seller_fraction)),
        ("buyer", Some(shipment.assays.buyer_fraction)),
        ("umpire", shipment.assays.umpire_fraction),
        ("settlement", Some(shipment.settlement_fraction)),
    ] {
        if let Some(v) = frac
            && (v.num() < 0 || v.num() > v.den())
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "shipment '{}' {label} assay fraction {} outside [0, 1]",
                    shipment.lot,
                    fmt_qty(v)
                ),
            ));
        }
    }
    Ok(())
}

/// Validates a [`FeedTag`] record (`0 <= fresh, transitional`, `fresh + transitional <= 1`).
pub fn validate_feed_tag(tag: &FeedTag) -> Result<(), Refusal> {
    if tag.fresh_fraction.num() < 0 || tag.transitional_fraction.num() < 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("feed tag '{}' has negative fraction", tag.period_or_lot),
        ));
    }
    let sum = exact_add(tag.fresh_fraction, tag.transitional_fraction)?;
    if sum.num() > sum.den() {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            format!(
                "feed tag '{}' fresh + transitional ({}) exceeds 1",
                tag.period_or_lot,
                fmt_qty(sum)
            ),
        ));
    }
    Ok(())
}

/// Separate check-in vs check-out Metal Call Factor diagnostics (§17.5, `BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McfSplit {
    pub feed_metal_t: ExactQty,
    pub conc_metal_t: ExactQty,
    pub tail_metal_t: ExactQty,
    pub accounted_out_t: ExactQty,
    /// `feed_metal_t - (conc_metal_t + tail_metal_t)` (positive => unaccounted metal loss).
    pub unaccounted_t: ExactQty,
    /// Check-in ratio `feed / (conc + tail)` when `conc + tail > 0`.
    pub mcf_check_in: Option<ExactQty>,
    /// Check-out ratio `(conc + tail) / feed` when `feed > 0`.
    pub mcf_check_out: Option<ExactQty>,
}

/// Result of computing the two-product formula `R = c(f - t) / (f(c - t))` in exact rationals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TwoProductResult {
    Solved {
        recovery_pct: ExactQty,
        mass_pull: ExactQty,
    },
    Infeasible {
        reason: String,
    },
}

/// Four-state monthly metallurgical-balance parity classification (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParityState {
    /// Declared method reproduced within the statement's exact printed rounding interval.
    StateIReproduced { formula: RecoveryFormula },
    /// No method declared and exactly one formula reproduces within the printed rounding interval.
    StateIiReconstructed { formula: RecoveryFormula },
    /// Declared method fails, neither formula reproduces, or physical grade ordering is violated
    /// (e.g. concentrate and tailings grades swapped); carries an explicit infeasibility certificate.
    StateIiiDiscrepancy {
        certificate: String,
        closing_document: String,
    },
    /// Ambiguous (both formulas reproduce with no method declared) or reconciled assertion without
    /// raw-record closure; never silently chooses a formula.
    StateIvUnresolved {
        matched_formulas: Vec<RecoveryFormula>,
        closing_document: String,
    },
}

impl ParityState {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::StateIReproduced { .. } => "state_i_reproduced",
            Self::StateIiReconstructed { .. } => "state_ii_reconstructed",
            Self::StateIiiDiscrepancy { .. } => "state_iii_discrepancy",
            Self::StateIvUnresolved { .. } => "state_iv_unresolved",
        }
    }
}

/// Complete monthly recovery parity verdict for one `(period, species)` balance (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthParityVerdict {
    pub period: String,
    pub species: Species,
    pub stated_recovery: PrintedRecovery,
    pub stated_interval_pct: (ExactQty, ExactQty),
    pub mass_measured_recovery_pct: ExactQty,
    pub two_product: TwoProductResult,
    pub mcf: McfSplit,
    pub reconciled_assertion_only: bool,
    pub state: ParityState,
    pub source_sha256: String,
    pub source_cas_root: Digest32,
    pub no_claim: &'static str,
}

impl MonthParityVerdict {
    /// Renders one deterministic structured NDJSON log line (`BD-336` e2e log contract).
    #[must_use]
    pub fn to_log_json(&self) -> String {
        let formula = match &self.state {
            ParityState::StateIReproduced { formula }
            | ParityState::StateIiReconstructed { formula } => formula.as_str(),
            ParityState::StateIiiDiscrepancy { .. } => "none",
            ParityState::StateIvUnresolved { .. } => "ambiguous",
        };
        let mut out = String::new();
        out.push_str("{\"event\":\"met_parity_month\",\"period\":\"");
        push_json_escaped(&mut out, &self.period);
        out.push_str("\",\"species\":\"");
        push_json_escaped(&mut out, self.species.as_str());
        out.push_str("\",\"state\":\"");
        out.push_str(self.state.code());
        out.push_str("\",\"formula\":\"");
        out.push_str(formula);
        let _ = write!(
            out,
            "\",\"interval\":[\"{}\",\"{}\"],\"mass_recovery_pct\":\"{}\",\"unaccounted_t\":\"{}\",\"reconciled_assertion_only\":{}}}",
            fmt_qty(self.stated_interval_pct.0),
            fmt_qty(self.stated_interval_pct.1),
            fmt_qty(self.mass_measured_recovery_pct),
            fmt_qty(self.mcf.unaccounted_t),
            self.reconciled_assertion_only
        );
        out
    }
}

/// Deterministic multi-month parity table with canonical SHA-256 digest (`BD-336`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParityTable {
    pub verdicts: Vec<MonthParityVerdict>,
    pub table_digest: Digest32,
}

/// Evaluates exact monthly metallurgical-balance parity on one [`MetBalanceMonth`] (`BD-336`).
pub fn evaluate_month_parity(month: &MetBalanceMonth) -> Result<MonthParityVerdict, Refusal> {
    if month.period.trim().is_empty() {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "empty period label in MetBalanceMonth",
        ));
    }
    let interval = month.stated_recovery.rounding_interval_pct()?;

    // Locate unique Feed, Concentrate, and Tail streams (order-independent!), validating
    // non-negative dry mass and wet-to-dry conservation on EVERY row including `Other`.
    let mut by_role: BTreeMap<StreamRole, &StreamRow> = BTreeMap::new();
    for row in &month.streams {
        if row.dry_tonnes.num() < 0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "period '{}' {:?} dry_tonnes ({}) must be non-negative",
                    month.period,
                    row.stream,
                    fmt_qty(row.dry_tonnes)
                ),
            ));
        }
        if let Some(wet) = row.wet_tonnes
            && wet.num() < 0
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "period '{}' {:?} negative wet_tonnes {}",
                    month.period,
                    row.stream,
                    fmt_qty(wet)
                ),
            ));
        }
        if let Some(moist) = row.moisture_fraction
            && (moist.num() < 0 || moist.num() >= moist.den())
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "period '{}' {:?} moisture {} outside [0, 1)",
                    month.period,
                    row.stream,
                    fmt_qty(moist)
                ),
            ));
        }
        if let (Some(wet), Some(moist)) = (row.wet_tonnes, row.moisture_fraction) {
            let expected_dry = dry_tonnes_from_wet_and_moisture(wet, moist)?;
            if expected_dry != row.dry_tonnes {
                return Err(Refusal::new(
                    RefusalCode::Conservation101,
                    format!(
                        "period '{}' {:?} dry_tonnes ({}) != wet * (1 - moisture) ({})",
                        month.period,
                        row.stream,
                        fmt_qty(row.dry_tonnes),
                        fmt_qty(expected_dry)
                    ),
                ));
            }
        }
        if row.stream == StreamRole::Other {
            // The two-product boundary has no direction or recovery role for this flow.
            if row.dry_tonnes.num() != 0 || row.stated_contained_t.is_some_and(|q| q.num() != 0) {
                return Err(Refusal::new(
                    RefusalCode::NotObservable202,
                    format!(
                        "period '{}' has a nonzero Other stream outside the feed/concentrate/tail balance; declare its role and balance boundary",
                        month.period
                    ),
                ));
            }
            continue;
        }
        if by_role.insert(row.stream, row).is_some() {
            return Err(Refusal::new(
                RefusalCode::FrozenRecordMutation507,
                format!(
                    "duplicate {:?} stream row in period '{}'",
                    row.stream, month.period
                ),
            ));
        }
    }

    let feed = *by_role.get(&StreamRole::Feed).ok_or_else(|| {
        Refusal::new(
            RefusalCode::NotObservable202,
            format!("period '{}' missing Feed stream row", month.period),
        )
    })?;
    let conc = *by_role.get(&StreamRole::Concentrate).ok_or_else(|| {
        Refusal::new(
            RefusalCode::NotObservable202,
            format!("period '{}' missing Concentrate stream row", month.period),
        )
    })?;
    let tail = *by_role.get(&StreamRole::Tail).ok_or_else(|| {
        Refusal::new(
            RefusalCode::NotObservable202,
            format!("period '{}' missing Tail stream row", month.period),
        )
    })?;

    for outlet in [conc, tail] {
        if outlet.stamp.physical_valid_time() != feed.stamp.physical_valid_time() {
            return Err(Refusal::new(
                RefusalCode::SupportMismatch102,
                format!(
                    "period '{}' {:?} physical interval {:?} differs from Feed interval {:?}",
                    month.period,
                    outlet.stream,
                    outlet.stamp.physical_valid_time(),
                    feed.stamp.physical_valid_time()
                ),
            ));
        }
    }

    let f_grade = extract_species_mass_fraction(feed, &month.species, &month.period)?;
    let c_grade = extract_species_mass_fraction(conc, &month.species, &month.period)?;
    let t_grade = extract_species_mass_fraction(tail, &month.species, &month.period)?;

    let feed_metal = exact_mul(feed.dry_tonnes, f_grade)?;
    let conc_metal = exact_mul(conc.dry_tonnes, c_grade)?;
    let tail_metal = exact_mul(tail.dry_tonnes, t_grade)?;
    if feed.dry_tonnes.num() <= 0 || feed_metal.num() <= 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "period '{}' feed dry tonnes and contained metal must be positive",
                month.period
            ),
        ));
    }

    // Check internal stream arithmetic whenever the site explicitly printed contained tonnes.
    let mut contained_mismatch: Option<String> = None;
    for (row, recomputed) in [(feed, feed_metal), (conc, conc_metal), (tail, tail_metal)] {
        if let Some(stated_c) = row.stated_contained_t
            && stated_c != recomputed
        {
            contained_mismatch = Some(format!(
                "CERT-MET-CONTAINED-MISMATCH: period='{}' stream={:?} dry*grade={} t != stated_contained={} t",
                month.period,
                row.stream,
                fmt_qty(recomputed),
                fmt_qty(stated_c)
            ));
            break;
        }
    }

    let accounted_out = exact_add(conc_metal, tail_metal)?;
    let unaccounted = exact_sub(feed_metal, accounted_out)?;
    let mcf_check_in = if accounted_out.num() > 0 {
        Some(exact_div(feed_metal, accounted_out)?)
    } else {
        None
    };
    let mcf_check_out = Some(exact_div(accounted_out, feed_metal)?);
    let mcf = McfSplit {
        feed_metal_t: feed_metal,
        conc_metal_t: conc_metal,
        tail_metal_t: tail_metal,
        accounted_out_t: accounted_out,
        unaccounted_t: unaccounted,
        mcf_check_in,
        mcf_check_out,
    };

    let hundred = ExactQty::from_integer(100);
    let mass_rec_pct = exact_mul(exact_div(conc_metal, feed_metal)?, hundred)?;

    let two_product = compute_two_product_exact(f_grade, c_grade, t_grade)?;

    let mass_hits = in_closed_interval(mass_rec_pct, interval)?;
    let tp_hits = match &two_product {
        TwoProductResult::Solved { recovery_pct, .. } => {
            in_closed_interval(*recovery_pct, interval)?
        }
        TwoProductResult::Infeasible { .. } => false,
    };

    let reconciled_assertion_only = month.stated_recovery.method_label
        == RecoveryMethodLabel::Reconciled
        || [feed, conc, tail]
            .iter()
            .any(|r| r.method == RowMethod::Reconciled);

    let state = if let Some(cert) = contained_mismatch {
        ParityState::StateIiiDiscrepancy {
            certificate: cert,
            closing_document:
                "Site monthly metallurgical balance spreadsheet showing dry-tonnes x grade calculation"
                    .to_string(),
        }
    } else {
        match (&two_product, month.stated_recovery.method_label) {
            // Swapped conc/tail or non-physical grade ordering is ALWAYS a certified state iii discrepancy!
            (TwoProductResult::Infeasible { reason }, _) => ParityState::StateIiiDiscrepancy {
                certificate: format!(
                    "CERT-MET-GRADE-ORDER: period='{}' species='{}' {reason} (feed_frac={}, conc_frac={}, tail_frac={})",
                    month.period,
                    month.species.as_str(),
                    fmt_qty(f_grade),
                    fmt_qty(c_grade),
                    fmt_qty(t_grade)
                ),
                closing_document: "Site monthly metallurgical lab assay certificate and stream mapping confirmation".to_string(),
            },
            (_, RecoveryMethodLabel::MassMeasured) => {
                if mass_hits {
                    ParityState::StateIReproduced {
                        formula: RecoveryFormula::MassMeasured,
                    }
                } else {
                    ParityState::StateIiiDiscrepancy {
                        certificate: format!(
                            "CERT-MET-MASS-MISMATCH: period='{}' mass_measured={}% outside stated [{}, {}]%",
                            month.period,
                            fmt_qty(mass_rec_pct),
                            fmt_qty(interval.0),
                            fmt_qty(interval.1)
                        ),
                        closing_document: "Monthly weightometer calibration and concentrate weighbridge reconciliation memo".to_string(),
                    }
                }
            }
            (_, RecoveryMethodLabel::TwoProduct) => {
                if tp_hits {
                    ParityState::StateIReproduced {
                        formula: RecoveryFormula::TwoProduct,
                    }
                } else {
                    let tp_val = match &two_product {
                        TwoProductResult::Solved { recovery_pct, .. } => fmt_qty(*recovery_pct),
                        TwoProductResult::Infeasible { reason } => reason.clone(),
                    };
                    ParityState::StateIiiDiscrepancy {
                        certificate: format!(
                            "CERT-MET-TWOPROD-MISMATCH: period='{}' two_product={tp_val}% outside stated [{}, {}]%",
                            month.period,
                            fmt_qty(interval.0),
                            fmt_qty(interval.1)
                        ),
                        closing_document: "Monthly head/concentrate/tailings composite assay and formula definition note".to_string(),
                    }
                }
            }
            (_, RecoveryMethodLabel::Reconciled) => {
                // The adjustment ledger and its algorithm are absent from this dialect.
                // A matching candidate is evidence about the printed rate only.
                let mut matched_formulas = Vec::new();
                if mass_hits {
                    matched_formulas.push(RecoveryFormula::MassMeasured);
                }
                if tp_hits {
                    matched_formulas.push(RecoveryFormula::TwoProduct);
                }
                ParityState::StateIvUnresolved {
                    matched_formulas,
                    closing_document: "Site reconciled metallurgical balance workbook and raw-to-reconciled adjustment log".to_string(),
                }
            }
            (_, RecoveryMethodLabel::Unstated) => match (mass_hits, tp_hits) {
                (true, false) => ParityState::StateIiReconstructed {
                    formula: RecoveryFormula::MassMeasured,
                },
                (false, true) => ParityState::StateIiReconstructed {
                    formula: RecoveryFormula::TwoProduct,
                },
                (true, true) => ParityState::StateIvUnresolved {
                    matched_formulas: vec![RecoveryFormula::MassMeasured, RecoveryFormula::TwoProduct],
                    closing_document: "Site recovery formula basis declaration (mass-measured vs two-product assay)".to_string(),
                },
                (false, false) => ParityState::StateIiiDiscrepancy {
                    certificate: format!(
                        "CERT-MET-NEITHER-FORMULA: period='{}' neither mass_measured ({}%) nor two_product lies inside stated [{}, {}]%",
                        month.period,
                        fmt_qty(mass_rec_pct),
                        fmt_qty(interval.0),
                        fmt_qty(interval.1)
                    ),
                    closing_document: "Site monthly metallurgical balance reconciliation pack and circuit inventory change ledger".to_string(),
                },
            },
        }
    };

    Ok(MonthParityVerdict {
        period: month.period.clone(),
        species: month.species.clone(),
        stated_recovery: month.stated_recovery.clone(),
        stated_interval_pct: interval,
        mass_measured_recovery_pct: mass_rec_pct,
        two_product,
        mcf,
        reconciled_assertion_only,
        state,
        source_sha256: month.source_sha256.clone(),
        source_cas_root: month.source_cas_root,
        no_claim: MET_IMPORT_PARITY_NO_CLAIM,
    })
}

/// Evaluates an arbitrary-order slice of monthly balances and returns a canonically sorted
/// [`ParityTable`] whose `table_digest` is invariant to input row/file permutation (`BD-336`).
pub fn evaluate_parity_table(months: &[MetBalanceMonth]) -> Result<ParityTable, Refusal> {
    let mut verdicts = Vec::with_capacity(months.len());
    for month in months {
        verdicts.push(evaluate_month_parity(month)?);
    }
    verdicts.sort_by(|a, b| {
        a.period
            .cmp(&b.period)
            .then_with(|| a.species.cmp(&b.species))
    });
    for win in verdicts.windows(2) {
        if win[0].period == win[1].period && win[0].species == win[1].species {
            return Err(Refusal::new(
                RefusalCode::FrozenRecordMutation507,
                format!(
                    "duplicate monthly balance for period '{}' species '{}'",
                    win[0].period,
                    win[0].species.as_str()
                ),
            ));
        }
    }
    let mut canonical = String::new();
    for v in &verdicts {
        v.push_canonical_digest_record(&mut canonical);
        canonical.push('\n');
    }
    let table_digest = sha256(canonical.as_bytes());
    Ok(ParityTable {
        verdicts,
        table_digest,
    })
}

impl MonthParityVerdict {
    /// Canonical semantic digest record (permutation/unit-relabel invariant, collision-free).
    fn push_canonical_digest_record(&self, out: &mut String) {
        let method_tag = match self.stated_recovery.method_label {
            RecoveryMethodLabel::MassMeasured => "mass",
            RecoveryMethodLabel::TwoProduct => "tp",
            RecoveryMethodLabel::Reconciled => "rec",
            RecoveryMethodLabel::Unstated => "none",
        };
        let tp_tag = match &self.two_product {
            TwoProductResult::Solved {
                recovery_pct,
                mass_pull,
            } => {
                format!("ok:{}:{}", fmt_qty(*recovery_pct), fmt_qty(*mass_pull))
            }
            TwoProductResult::Infeasible { reason } => format!("inf:{reason}"),
        };
        let state_detail = match &self.state {
            ParityState::StateIReproduced { formula } => format!("i:{}", formula.as_str()),
            ParityState::StateIiReconstructed { formula } => format!("ii:{}", formula.as_str()),
            ParityState::StateIiiDiscrepancy {
                certificate,
                closing_document,
            } => {
                format!("iii:{certificate}|{closing_document}")
            }
            ParityState::StateIvUnresolved {
                matched_formulas,
                closing_document,
            } => {
                let fs: Vec<&str> = matched_formulas.iter().map(|f| f.as_str()).collect();
                format!("iv:{}|{closing_document}", fs.join(","))
            }
        };
        let mcf_in = self.mcf.mcf_check_in.map_or_else(|| "none".into(), fmt_qty);
        let mcf_out = self
            .mcf
            .mcf_check_out
            .map_or_else(|| "none".into(), fmt_qty);
        let _ = write!(
            out,
            "{}|{}|{}|[{}..{}]|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.period,
            self.species.as_str(),
            method_tag,
            fmt_qty(self.stated_interval_pct.0),
            fmt_qty(self.stated_interval_pct.1),
            fmt_qty(self.mass_measured_recovery_pct),
            tp_tag,
            fmt_qty(self.mcf.feed_metal_t),
            fmt_qty(self.mcf.conc_metal_t),
            fmt_qty(self.mcf.tail_metal_t),
            fmt_qty(self.mcf.accounted_out_t),
            fmt_qty(self.mcf.unaccounted_t),
            mcf_in,
            mcf_out,
            self.reconciled_assertion_only,
            state_detail
        );
    }
}

fn extract_species_mass_fraction(
    row: &StreamRow,
    species: &Species,
    period: &str,
) -> Result<ExactQty, Refusal> {
    let mut found: Option<ExactQty> = None;
    for g in &row.grades {
        if &g.species == species {
            let frac = g.unit.to_mass_fraction(g.value)?;
            if found.replace(frac).is_some() {
                return Err(Refusal::new(
                    RefusalCode::FrozenRecordMutation507,
                    format!(
                        "duplicate grade reading for species '{}' on {:?} in period '{period}'",
                        species.as_str(),
                        row.stream
                    ),
                ));
            }
        }
    }
    found.ok_or_else(|| {
        Refusal::new(
            RefusalCode::NotObservable202,
            format!(
                "missing grade reading for species '{}' on {:?} in period '{period}'",
                species.as_str(),
                row.stream
            ),
        )
    })
}

fn compute_two_product_exact(
    f: ExactQty,
    c: ExactQty,
    t: ExactQty,
) -> Result<TwoProductResult, Refusal> {
    let ord_c_f = cmp_exact(c, f)?;
    let ord_f_t = cmp_exact(f, t)?;
    let ord_c_t = cmp_exact(c, t)?;
    if f.num() <= 0
        || ord_c_t != std::cmp::Ordering::Greater
        || ord_c_f != std::cmp::Ordering::Greater
        || ord_f_t != std::cmp::Ordering::Greater
    {
        return Ok(TwoProductResult::Infeasible {
            reason: "two-product physical grade ordering violated (require 0 <= tail < feed < concentrate)".to_string(),
        });
    }
    let f_minus_t = exact_sub(f, t)?;
    let c_minus_t = exact_sub(c, t)?;
    let mass_pull = exact_div(f_minus_t, c_minus_t)?;
    let rec_frac = exact_div(exact_mul(c, f_minus_t)?, exact_mul(f, c_minus_t)?)?;
    let recovery_pct = exact_mul(rec_frac, ExactQty::from_integer(100))?;
    Ok(TwoProductResult::Solved {
        recovery_pct,
        mass_pull,
    })
}

fn in_closed_interval(x: ExactQty, (lo, hi): (ExactQty, ExactQty)) -> Result<bool, Refusal> {
    let ge_lo = cmp_exact(x, lo)? != std::cmp::Ordering::Less;
    let le_hi = cmp_exact(x, hi)? != std::cmp::Ordering::Greater;
    Ok(ge_lo && le_hi)
}

fn cmp_exact(a: ExactQty, b: ExactQty) -> Result<std::cmp::Ordering, Refusal> {
    a.checked_cmp(b)
        .map_err(|e| Refusal::new(RefusalCode::NumericalCertificateFailed207, e.to_string()))
}

fn exact_add(a: ExactQty, b: ExactQty) -> Result<ExactQty, Refusal> {
    a.checked_add(b)
        .map_err(|e| Refusal::new(RefusalCode::NumericalCertificateFailed207, e.to_string()))
}

fn exact_sub(a: ExactQty, b: ExactQty) -> Result<ExactQty, Refusal> {
    a.checked_sub(b)
        .map_err(|e| Refusal::new(RefusalCode::NumericalCertificateFailed207, e.to_string()))
}

fn exact_mul(a: ExactQty, b: ExactQty) -> Result<ExactQty, Refusal> {
    a.checked_mul(b)
        .map_err(|e| Refusal::new(RefusalCode::NumericalCertificateFailed207, e.to_string()))
}

fn exact_div(a: ExactQty, b: ExactQty) -> Result<ExactQty, Refusal> {
    a.checked_div(b)
        .map_err(|e| Refusal::new(RefusalCode::NumericalCertificateFailed207, e.to_string()))
}

fn fmt_qty(q: ExactQty) -> String {
    if q.den() == 1 {
        format!("{}", q.num())
    } else {
        format!("{}/{}", q.num(), q.den())
    }
}

fn push_json_escaped(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}
