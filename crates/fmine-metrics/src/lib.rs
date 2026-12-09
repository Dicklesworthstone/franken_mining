//! Public assurance metric engine (`WP-03` & `WP-06`, layer `E`).
//! Determinism: DeterministicPerIsa (no cross-host digest test; plan §29.2, bd-hp2j.1).
//!
//! - `AiscConsolidationBridge` (`L_corp`, `L_JV`, `G-BULL-3`, `BD-273`)
//! - Versioned exact `PriceDeck` and `compute_geo` (`GB-27`, `BD-062`)
//! - Exact `ReserveReplacementBridge` (one stated basis per bridge; `E603–E604`, `BD-063`)
//! - Spend-based LMDI bridge with separate printed-rate reconciliation (`lmdi`, `GB-26`, `BD-064`, BD-333.S1)
//! - Cost per ounce and the sustaining test, read from the metric-definition registry (`definitions`, `BD-060`/`BD-061`)
//! - Fixed-point cut-off grade solver (`solve_cutoff_grade`, `BD-274`) and the published cut-offs reproduced from
//!   the reports' printed inputs (`cutoff`, E182–E184, `BD-274`)

pub mod capacity;
pub mod comparison;
pub mod consolidation;
pub mod cutoff;
pub mod definitions;
pub mod guidance;
pub mod lmdi;
pub mod mirror;
pub mod public_derivation;
pub mod recovery;
pub mod reserve_replacement;
pub mod reserves;
pub mod roll_forward;
pub mod valuation;

use fmine_core::anchor::SourceAnchor;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{ExactQty, Qty, UnitsError};

pub use lmdi::{
    HeadGrade, LmdiState, LmdiWaterfall, LogMeanValue, SpendAmount, decompose_aisc_lmdi,
    logarithmic_mean,
};

// --- Phantom Unit Markers for Public Metric Quantities (L-6) ---

/// Marker for monetary amounts denominated in USD millions (`$M`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsdMillion;

/// Marker for metal sales volume (`koz` for gold, `Mlb` for copper) on one declared basis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SalesVolume;

/// Marker for unit cost rates or cost-rate effects (`USD/oz` for gold, `USD/lb` for copper).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CostPerUnit;

/// Marker for floating-point cut-off grade, step, or fixed-point residual in the caller's grade unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CutoffGradeScalar;

/// Marker for dimensionless metallurgical recovery fraction in `(0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryRatio;

// --- Typed Exact Unit Wrappers (L-6 / PO-UNIT-2, bd-u56b) ---

/// Exact gold metal mass in thousands of troy ounces (`koz`) for GEO calculations (`BD-062`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GoldKoz(ExactQty);

impl GoldKoz {
    #[must_use]
    pub const fn new(qty: ExactQty) -> Self {
        Self(qty)
    }

    #[must_use]
    pub const fn qty(self) -> ExactQty {
        self.0
    }
}

/// Exact copper metal mass in millions of avoirdupois pounds (`Mlb`) for GEO calculations (`BD-062`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopperMlb(ExactQty);

impl CopperMlb {
    #[must_use]
    pub const fn new(qty: ExactQty) -> Self {
        Self(qty)
    }

    #[must_use]
    pub const fn qty(self) -> ExactQty {
        self.0
    }
}

/// Exact reserve mass movement in millions of troy ounces (`Moz`) on one stated basis (`BD-063`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReserveMoz(ExactQty);

impl ReserveMoz {
    #[must_use]
    pub const fn new(qty: ExactQty) -> Self {
        Self(qty)
    }

    #[must_use]
    pub const fn qty(self) -> ExactQty {
        self.0
    }
}

/// Exact processing plus G&A unit cost (`USD/t`) for cut-off grade solving (`BD-274`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitCostPerTonne(ExactQty);

impl UnitCostPerTonne {
    #[must_use]
    pub const fn new(qty: ExactQty) -> Self {
        Self(qty)
    }

    #[must_use]
    pub const fn qty(self) -> ExactQty {
        self.0
    }
}

/// Exact net realized metal price (`USD` per grade unit) for cut-off grade solving (`BD-274`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetMetalPrice(ExactQty);

impl NetMetalPrice {
    #[must_use]
    pub const fn new(qty: ExactQty) -> Self {
        Self(qty)
    }

    #[must_use]
    pub const fn qty(self) -> ExactQty {
        self.0
    }
}

/// Exact grade quantity (in the caller's stated grade unit, e.g. `g/t` or `oz/st`) (`BD-274`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CutoffGrade(ExactQty);

impl CutoffGrade {
    #[must_use]
    pub const fn new(qty: ExactQty) -> Self {
        Self(qty)
    }

    #[must_use]
    pub const fn qty(self) -> ExactQty {
        self.0
    }
}

fn exact_overflow(context: &str, err: UnitsError) -> Refusal {
    Refusal::new(
        RefusalCode::NumericalCertificateFailed207,
        format!("{context}: exact arithmetic failed ({err})"),
    )
}

// --- AISC Consolidation Bridge (L_corp & L_JV, G-BULL-3, BD-273) ---

/// Operating site row in a consolidated AISC disclosure table (`BD-273`).
#[derive(Debug, Clone, PartialEq)]
pub struct SiteAiscRow {
    pub site_name: String,
    pub aisc_numerator_usd_m: Qty<UsdMillion>,
    pub sales_volume_koz_or_mlb: Qty<SalesVolume>,
    pub reported_aisc_per_unit: Qty<CostPerUnit>,
    pub numerator_anchor: SourceAnchor,
}

/// Explicit corporate (`L_corp`) and JV equity (`L_JV`) consolidation bridge (`G-BULL-3`, `BD-273`).
#[derive(Debug, Clone, PartialEq)]
pub struct AiscConsolidationBridge {
    pub metal: String,
    pub period_label: String,
    pub site_rows: Vec<SiteAiscRow>,
    pub site_numerator_sum_usd_m: Qty<UsdMillion>,
    /// `L_corp`: Corporate sustaining capex + exploration + consolidation eliminations (`$M`).
    pub l_corp_numerator_adj_usd_m: Qty<UsdMillion>,
    pub consolidated_numerator_usd_m: Qty<UsdMillion>,
    pub site_sales_sum: Qty<SalesVolume>,
    /// `L_JV`: Equity/third-party sales volume reconciliation between site rows and consolidated denominator.
    pub l_jv_sales_adj: Qty<SalesVolume>,
    pub consolidated_sales: Qty<SalesVolume>,
    pub computed_consolidated_aisc: Qty<CostPerUnit>,
    pub reported_consolidated_aisc: Qty<CostPerUnit>,
    /// Sub-million rounding discrepancy (`reported_consolidated_aisc - computed_consolidated_aisc`).
    pub rounding_bridge_per_unit: Qty<CostPerUnit>,
    pub consolidated_anchor: SourceAnchor,
}

impl AiscConsolidationBridge {
    /// Checks whether `site_numerator_sum` (plus `l_corp_numerator_adj_usd_m` when `include_l_corp`
    /// is `true`) matches `consolidated_numerator_usd_m` within a fixed `0.5 $M` absolute tolerance
    /// (`G-BULL-3`). Refuses with `FMINE-REF-203` whenever the absolute gap exceeds `0.5 $M` (or is
    /// non-finite).
    pub fn verify_rollup(&self, include_l_corp: bool) -> Result<(), Refusal> {
        let gap = if include_l_corp {
            (self.site_numerator_sum_usd_m.value() + self.l_corp_numerator_adj_usd_m.value())
                - self.consolidated_numerator_usd_m.value()
        } else {
            self.site_numerator_sum_usd_m.value() - self.consolidated_numerator_usd_m.value()
        };
        if !gap.is_finite() || gap.abs() > 0.5 {
            return Err(Refusal::new(
                RefusalCode::OutsideAoa203,
                format!(
                    "{} {} site-sum (${:.1}M) != consolidated (${:.1}M) without L_corp=${:.1}M",
                    self.metal,
                    self.period_label,
                    self.site_numerator_sum_usd_m.value(),
                    self.consolidated_numerator_usd_m.value(),
                    self.l_corp_numerator_adj_usd_m.value()
                ),
            ));
        }
        Ok(())
    }
}

// --- Versioned PriceDeck & Gold-Equivalent Ounce (GEO) Engine (GB-27, BD-062) ---

/// Versioned exact commodity price deck for Gold-Equivalent Ounce (`GEO`) conversion (`GB-27`, `BD-062`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceDeck {
    pub deck_id: String,
    pub gold_usd_per_oz: ExactQty,
    pub copper_usd_per_lb: ExactQty,
    /// `None` when the cited source states no silver price.
    pub silver_usd_per_oz: Option<ExactQty>,
}

impl PriceDeck {
    /// Barrick's long-term mineral reserve prices for one reserve year, as printed in the 2026 Management
    /// Information Circular, p.86 GEO note (FACT, E606): 2025 $1,500/oz Au and $3.25/lb Cu; 2024 $1,400 and
    /// $3.00; 2023 $1,300 and $3.00. The note states no silver price. The rows live in `registries/metrics.toml`.
    ///
    /// Returns `Ok(None)` when `year` is not registered, and `Err(Refusal)` when the bundled registry
    /// fails to parse or holds a malformed/non-positive price (never silently conflating registry errors
    /// with an unregistered year).
    pub fn barrick_reserve(year: u16) -> Result<Option<Self>, Refusal> {
        let registry = definitions::bundled_registry().map_err(|err| {
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("metrics registry unreadable while loading reserve deck {year}: {err}"),
            )
        })?;
        let Some(deck) = registry
            .geo_decks
            .iter()
            .find(|d| d.year == i64::from(year))
        else {
            return Ok(None);
        };
        let parse_price = |label: &str, text: &str| -> Result<ExactQty, Refusal> {
            let qty = ExactQty::from_decimal_str(text).map_err(|err| {
                Refusal::new(
                    RefusalCode::InputMissingOrUnreadable506,
                    format!("malformed {label} price {text:?} in BARRICK-RESERVE-{year}: {err}"),
                )
            })?;
            if qty.signum() <= 0 {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("non-positive {label} price {text:?} in BARRICK-RESERVE-{year}"),
                ));
            }
            Ok(qty)
        };
        Ok(Some(Self {
            deck_id: format!("BARRICK-RESERVE-{year}"),
            gold_usd_per_oz: parse_price("gold", &deck.gold_usd_per_oz)?,
            copper_usd_per_lb: parse_price("copper", &deck.copper_usd_per_lb)?,
            silver_usd_per_oz: None,
        }))
    }
}

/// Exact Gold-Equivalent Ounce (`GEO`) breakdown tagged with its `PriceDeck` (`BD-062`, `GB-27`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeoBreakdown {
    pub deck_id: String,
    pub gold_koz: ExactQty,
    pub copper_mlb: ExactQty,
    pub copper_geo_koz: ExactQty,
    pub total_geo_koz: ExactQty,
}

/// Computes exact `GeoBreakdown` under an explicit `PriceDeck` (`GB-27`, `BD-062`).
///
/// Refuses an empty deck id (`FMINE-REF-104`), negative metal quantities or non-positive deck prices
/// (`FMINE-REF-109`), and exact rational overflow (`FMINE-REF-207`).
pub fn compute_geo(
    gold: GoldKoz,
    copper: CopperMlb,
    deck: &PriceDeck,
) -> Result<GeoBreakdown, Refusal> {
    if deck.deck_id.trim().is_empty() {
        return Err(Refusal::new(
            RefusalCode::NonIdentifiableAttribution104,
            "GEO price deck requires a non-empty deck_id",
        ));
    }
    if deck.gold_usd_per_oz.signum() <= 0 || deck.copper_usd_per_lb.signum() <= 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "GEO price deck {} requires strictly positive gold and copper prices",
                deck.deck_id
            ),
        ));
    }
    if let Some(silver) = deck.silver_usd_per_oz
        && silver.signum() <= 0
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "GEO price deck {} requires strictly positive silver price when stated",
                deck.deck_id
            ),
        ));
    }
    let gold_koz = gold.qty();
    let copper_mlb = copper.qty();
    if gold_koz.signum() < 0 || copper_mlb.signum() < 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "GEO gold koz and copper Mlb quantities must be non-negative",
        ));
    }
    let thousand = ExactQty::from_integer(1_000);
    let copper_geo_koz = copper_mlb
        .checked_mul(thousand)
        .and_then(|v| v.checked_mul(deck.copper_usd_per_lb))
        .and_then(|v| v.checked_div(deck.gold_usd_per_oz))
        .map_err(|err| exact_overflow("compute_geo copper_geo_koz", err))?;
    let total_geo_koz = gold_koz
        .checked_add(copper_geo_koz)
        .map_err(|err| exact_overflow("compute_geo total_geo_koz", err))?;
    Ok(GeoBreakdown {
        deck_id: deck.deck_id.clone(),
        gold_koz,
        copper_mlb,
        copper_geo_koz,
        total_geo_koz,
    })
}

// --- Reserve Replacement Bridge (BD-063) ---

/// Exact reserve replacement on one stated basis, split into organic additions and project conversions (`BD-063`).
///
/// Every input must be on the same metal basis and window. Barrick's 2026 Circular prints 2023–25 replacement
/// as ~190% of gold ounces and 504% of gold-equivalent ounces: the two figures differ by metal basis, not by
/// organic versus project additions (FACT, E603, E604), so each is computed on its own basis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReserveReplacementBridge {
    pub depletion_moz: ExactQty,
    pub organic_drilling_and_model_additions_moz: ExactQty,
    pub greenfield_project_conversions_moz: ExactQty,
    pub organic_replacement_pct: ExactQty,
    pub headline_replacement_pct: ExactQty,
}

impl ReserveReplacementBridge {
    /// Computes exact organic and headline replacement percentages on one stated basis (`BD-063`).
    ///
    /// Refuses non-positive depletion (`FMINE-REF-109`) and exact rational overflow (`FMINE-REF-207`);
    /// never clamps a zero or negative denominator.
    pub fn compute(
        depletion: ReserveMoz,
        organic_additions: ReserveMoz,
        greenfield_conversions: ReserveMoz,
    ) -> Result<Self, Refusal> {
        let depletion_moz = depletion.qty();
        let organic_moz = organic_additions.qty();
        let greenfield_moz = greenfield_conversions.qty();
        if depletion_moz.signum() <= 0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "reserve replacement depletion_moz must be strictly positive",
            ));
        }
        let hundred = ExactQty::from_integer(100);
        let organic_replacement_pct = hundred
            .checked_mul(organic_moz)
            .and_then(|v| v.checked_div(depletion_moz))
            .map_err(|err| {
                exact_overflow("ReserveReplacementBridge organic_replacement_pct", err)
            })?;
        let headline_replacement_pct = organic_moz
            .checked_add(greenfield_moz)
            .and_then(|total| hundred.checked_mul(total))
            .and_then(|v| v.checked_div(depletion_moz))
            .map_err(|err| {
                exact_overflow("ReserveReplacementBridge headline_replacement_pct", err)
            })?;
        Ok(Self {
            depletion_moz,
            organic_drilling_and_model_additions_moz: organic_moz,
            greenfield_project_conversions_moz: greenfield_moz,
            organic_replacement_pct,
            headline_replacement_pct,
        })
    }
}

// --- Fixed-Point Cut-Off Grade Solver (E182-E184, BD-274) ---

/// Iteration cap of [`solve_cutoff_grade`]; reaching it without convergence is a refusal, never a result.
pub const CUTOFF_MAX_ITER: usize = 100;
/// Convergence tolerance of [`solve_cutoff_grade`] on both step `|g_{n+1} − g_n|` and final residual (grade units).
pub const CUTOFF_TOL: f64 = 1e-10;

/// A converged break-even cut-off grade.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CutoffSolution {
    /// The cut-off grade `g` with `g = cost / (price · recovery(g))`.
    pub grade: Qty<CutoffGradeScalar>,
    /// Iterations used (at most [`CUTOFF_MAX_ITER`]).
    pub iterations: usize,
    /// `|g − cost / (price · recovery(g))|` evaluated at the returned grade (guaranteed `< CUTOFF_TOL`).
    pub residual: Qty<CutoffGradeScalar>,
}

/// Why [`solve_cutoff_grade`] refused. No input is floored or clamped into its domain (AGENTS rule 5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CutoffError {
    /// Processing plus G&A cost is not strictly positive (`<= 0`).
    NonPositiveCost(ExactQty),
    /// Net metal price is not strictly positive (`<= 0`).
    NonPositivePrice(ExactQty),
    /// The initial guess is not strictly positive (`<= 0`).
    NonPositiveGuess(ExactQty),
    /// A positive exact input overflowed or underflowed finite positive `f64` precision.
    NonRepresentableInput,
    /// The recovery function returned a value outside `(0, 1]` (or a non-finite value) at `at_grade`.
    RecoveryOutOfDomain {
        at_grade: Qty<CutoffGradeScalar>,
        value: Qty<RecoveryRatio>,
    },
    /// The iteration reached [`CUTOFF_MAX_ITER`] without step and fixed-point residual falling below [`CUTOFF_TOL`].
    NotConverged {
        iterations: usize,
        last_step: Qty<CutoffGradeScalar>,
    },
}

impl std::fmt::Display for CutoffError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonPositiveCost(c) => write!(
                f,
                "processing and G&A cost must be positive, got {}/{}",
                c.num(),
                c.den()
            ),
            Self::NonPositivePrice(p) => {
                write!(
                    f,
                    "net metal price must be positive, got {}/{}",
                    p.num(),
                    p.den()
                )
            }
            Self::NonPositiveGuess(g) => write!(
                f,
                "initial grade guess must be positive, got {}/{}",
                g.num(),
                g.den()
            ),
            Self::NonRepresentableInput => write!(
                f,
                "positive cut-off input cannot be represented as a finite positive f64"
            ),
            Self::RecoveryOutOfDomain { at_grade, value } => {
                write!(
                    f,
                    "recovery {} at grade {} is outside (0, 1]",
                    value.value(),
                    at_grade.value()
                )
            }
            Self::NotConverged {
                iterations,
                last_step,
            } => {
                write!(
                    f,
                    "no convergence after {iterations} iterations (last step {})",
                    last_step.value()
                )
            }
        }
    }
}

impl std::error::Error for CutoffError {}

/// Solves for the marginal break-even cut-off grade g_c* via damped fixed-point iteration (`BD-274`).
///
/// Refuses, rather than clamps, every out-of-domain input: a non-positive cost, price or guess, a recovery
/// outside `(0, 1]`, non-finite iterates, and non-convergence (both step and residual must fall below
/// [`CUTOFF_TOL`] within [`CUTOFF_MAX_ITER`] iterations).
pub fn solve_cutoff_grade<F>(
    processing_and_ga: UnitCostPerTonne,
    net_metal_price: NetMetalPrice,
    initial_guess: CutoffGrade,
    mut recovery_fn: F,
) -> Result<CutoffSolution, CutoffError>
where
    F: FnMut(f64) -> f64,
{
    let cost_exact = processing_and_ga.qty();
    if cost_exact.signum() <= 0 {
        return Err(CutoffError::NonPositiveCost(cost_exact));
    }
    let price_exact = net_metal_price.qty();
    if price_exact.signum() <= 0 {
        return Err(CutoffError::NonPositivePrice(price_exact));
    }
    let guess_exact = initial_guess.qty();
    if guess_exact.signum() <= 0 {
        return Err(CutoffError::NonPositiveGuess(guess_exact));
    }
    let cost = cost_exact.to_f64();
    let price = price_exact.to_f64();
    let mut g = guess_exact.to_f64();
    let positive_f64 = |x: f64| x.is_finite() && x > 0.0;
    if !positive_f64(cost) || !positive_f64(price) || !positive_f64(g) {
        return Err(CutoffError::NonRepresentableInput);
    }
    let mut recovery_at = |grade: f64| {
        let rec = recovery_fn(grade);
        if rec.is_finite() && rec > 0.0 && rec <= 1.0 {
            Ok(rec)
        } else {
            Err(CutoffError::RecoveryOutOfDomain {
                at_grade: Qty::new(grade),
                value: Qty::new(rec),
            })
        }
    };
    let image = |rec: f64| cost / (price * rec);
    let mut last_step = f64::INFINITY;
    for iter in 1..=CUTOFF_MAX_ITER {
        let next_g = image(recovery_at(g)?);
        if !positive_f64(next_g) {
            return Err(CutoffError::NotConverged {
                iterations: iter,
                last_step: Qty::new(f64::INFINITY),
            });
        }
        last_step = (next_g - g).abs();
        if last_step < CUTOFF_TOL {
            let check_g = image(recovery_at(next_g)?);
            if positive_f64(check_g) {
                let residual = (next_g - check_g).abs();
                if residual.is_finite() && residual < CUTOFF_TOL {
                    return Ok(CutoffSolution {
                        grade: Qty::new(next_g),
                        iterations: iter,
                        residual: Qty::new(residual),
                    });
                }
                last_step = if residual.is_finite() {
                    last_step.max(residual)
                } else {
                    f64::INFINITY
                };
            } else {
                last_step = f64::INFINITY;
            }
        }
        g = 0.5 * g + 0.5 * next_g;
    }
    Err(CutoffError::NotConverged {
        iterations: CUTOFF_MAX_ITER,
        last_step: Qty::new(last_step),
    })
}

include!("../../xtask/testdata/metrics_unit_tests.rs");
