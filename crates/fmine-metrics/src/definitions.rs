//! Cost per explicitly typed sold or produced unit and project classification (BD-060/061/273, plan §21.6).
//! Determinism: DeterministicPerIsa (exact rationals throughout; `PriceDeck` hands floats on to `compute_geo`).
//!
//! `registries/metrics.toml` decides what counts: a line it does not name is refused, so a new kind of cost cannot
//! fall out of a metric unseen. Every result names the definition it used, and whether that definition is superseded.
//! The registry says what the rules are, not that any amount is right: these functions take the amounts as given.

use std::fmt;

use fmine_registry::RegistryError;
use fmine_registry::metrics::{
    ByproductCreditLocation, CreditBasis, InventoryTreatment, LineKind, MetricFamily,
    MetricRegistry, PerOzDenominator, ProjectTest,
};
use fmine_units::{ExactQty, UnitsError};

pub mod capital_return;
pub mod claims;
mod declared;
pub mod driver;
pub mod geo;
pub mod project;
pub mod worksheet;

/// The registry as committed.
const METRICS_TOML: &str = include_str!("../../../registries/metrics.toml");

/// Parses the registry as committed.
pub fn bundled_registry() -> Result<MetricRegistry, RegistryError> {
    MetricRegistry::parse(METRICS_TOML)
}

/// One cost amount, under a registered item name. A credit is given as a positive amount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostLine {
    pub item: String,
    pub usd: ExactQty,
}

/// Why a metric could not be computed.
#[derive(Debug, Clone, PartialEq)]
pub enum MetricFailure {
    UnknownDefinition(String),
    /// The definition exists and is not a registered cash or all-in cost.
    NotACostDefinition(String),
    /// The line is neither counted nor excluded by this definition.
    UnregisteredItem {
        definition: String,
        item: String,
    },
    NonPositiveOunces,
    NonPositiveSoldQuantity,
    NonPositiveProducedQuantity,
    NegativeDeduction(String),
    InvalidCostDefinition(String),
    EmbeddedCreditSupplied(String),
    UndeclaredInventoryTreatment(String),
    DenominatorMismatch {
        expected: PerOzDenominator,
        supplied: PerOzDenominator,
    },
    UnitMismatch {
        definition: String,
        expected: String,
        supplied: String,
    },
    /// A co-product definition needs the issuer's stated primary-metal allocation, in (0, 1].
    AllocationRequired {
        definition: String,
    },
    /// A share was given to a definition that allocates nothing.
    AllocationNotApplicable {
        definition: String,
    },
    Exact(UnitsError),
}

impl fmt::Display for MetricFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownDefinition(id) => write!(f, "unregistered metric definition {id}"),
            Self::NotACostDefinition(id) => write!(f, "{id} is not a registered unit cost"),
            Self::UnregisteredItem { definition, item } => {
                write!(
                    f,
                    "{definition} neither counts nor excludes the line {item}"
                )
            }
            Self::NonPositiveOunces => write!(f, "ounces sold must be positive"),
            Self::NonPositiveSoldQuantity => write!(f, "sold quantity must be positive"),
            Self::NonPositiveProducedQuantity => write!(f, "produced quantity must be positive"),
            Self::NegativeDeduction(item) => {
                write!(f, "{item}: credits and deductions must be nonnegative")
            }
            Self::InvalidCostDefinition(detail) => write!(f, "{detail}"),
            Self::EmbeddedCreditSupplied(item) => write!(
                f,
                "{item}: selling costs already include by-product credits; a separate deduction would count them twice"
            ),
            Self::UndeclaredInventoryTreatment(item) => write!(
                f,
                "{item}: a supplied inventory adjustment requires a declared inclusion or exclusion"
            ),
            Self::DenominatorMismatch { expected, supplied } => write!(
                f,
                "cost calculation requires {} quantity, supplied {} quantity",
                expected.as_str(),
                supplied.as_str()
            ),
            Self::UnitMismatch {
                definition,
                expected,
                supplied,
            } => write!(f, "{definition} requires {expected}, supplied {supplied}"),
            Self::AllocationRequired { definition } => {
                write!(
                    f,
                    "{definition} needs the issuer's stated primary-metal allocation, in (0, 1]"
                )
            }
            Self::AllocationNotApplicable { definition } => {
                write!(f, "{definition} allocates nothing, so it takes no share")
            }
            Self::Exact(e) => write!(f, "exact arithmetic failed: {e:?}"),
        }
    }
}

impl std::error::Error for MetricFailure {}

impl From<UnitsError> for MetricFailure {
    fn from(e: UnitsError) -> Self {
        Self::Exact(e)
    }
}

/// A cost per gold ounce and how it was reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllInCost {
    pub definition: String,
    /// The definition that replaces this one, if any (`INV-013`).
    pub superseded_by: Option<String>,
    pub usd_per_oz: ExactQty,
    /// Items counted, in input order.
    pub counted: Vec<String>,
    /// Items the definition left out, in input order.
    pub left_out: Vec<String>,
}

/// A cost denominator names both the metal and the quantity basis. No conversion is implicit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostUnit {
    GoldOunceSold,
    CopperPoundSold,
    GoldOunceProduced,
    CopperPoundProduced,
}

impl CostUnit {
    #[must_use]
    pub const fn rate_unit(self) -> &'static str {
        match self {
            Self::GoldOunceSold | Self::GoldOunceProduced => "USD/oz",
            Self::CopperPoundSold | Self::CopperPoundProduced => "USD/lb",
        }
    }

    #[must_use]
    pub const fn quantity_label(self) -> &'static str {
        match self {
            Self::GoldOunceSold => "gold ounces sold",
            Self::CopperPoundSold => "copper pounds sold",
            Self::GoldOunceProduced => "gold ounces produced",
            Self::CopperPoundProduced => "copper pounds produced",
        }
    }

    #[must_use]
    pub const fn denominator(self) -> PerOzDenominator {
        match self {
            Self::GoldOunceSold | Self::CopperPoundSold => PerOzDenominator::Sold,
            Self::GoldOunceProduced | Self::CopperPoundProduced => PerOzDenominator::Produced,
        }
    }

    pub(super) const fn metal(self) -> &'static str {
        match self {
            Self::GoldOunceSold | Self::GoldOunceProduced => "gold",
            Self::CopperPoundSold | Self::CopperPoundProduced => "copper",
        }
    }
}

/// Exact cost arithmetic on one explicitly selected denominator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitCost {
    pub definition: String,
    pub superseded_by: Option<String>,
    pub unit: CostUnit,
    pub byproduct_credit_location: Option<ByproductCreditLocation>,
    pub inventory_treatment: Option<InventoryTreatment>,
    pub usd_per_unit: ExactQty,
    pub counted: Vec<String>,
    pub left_out: Vec<String>,
}

/// Sum of registered lines divided by gold ounces sold, under one registered definition.
///
/// `gold_share` is the issuer's stated allocation, and only a co-product definition takes it: there the credit lines
/// are left out and the total is multiplied by the share (WGC FAQ 13).
pub fn all_in_cost_per_oz(
    reg: &MetricRegistry,
    id: &str,
    lines: &[CostLine],
    ounces_sold: ExactQty,
    gold_share: Option<ExactQty>,
) -> Result<AllInCost, MetricFailure> {
    let cost = cost_per_sold_unit(
        reg,
        id,
        lines,
        CostUnit::GoldOunceSold,
        ounces_sold,
        gold_share,
    )
    .map_err(|e| match e {
        MetricFailure::NonPositiveSoldQuantity => MetricFailure::NonPositiveOunces,
        other => other,
    })?;
    Ok(AllInCost {
        definition: cost.definition,
        superseded_by: cost.superseded_by,
        usd_per_oz: cost.usd_per_unit,
        counted: cost.counted,
        left_out: cost.left_out,
    })
}

/// Sold-only calculation for callers that require sales semantics.
pub fn cost_per_sold_unit(
    reg: &MetricRegistry,
    id: &str,
    lines: &[CostLine],
    unit: CostUnit,
    quantity_sold: ExactQty,
    primary_metal_share: Option<ExactQty>,
) -> Result<UnitCost, MetricFailure> {
    if unit.denominator() != PerOzDenominator::Sold {
        return Err(MetricFailure::DenominatorMismatch {
            expected: PerOzDenominator::Sold,
            supplied: unit.denominator(),
        });
    }
    cost_per_unit(reg, id, lines, unit, quantity_sold, primary_metal_share)
}

/// Apply the registered lines to the declared sold or produced denominator. Ownership and the
/// optional primary-metal allocation are supplied evidence. No stock movement is inferred.
pub(crate) fn cost_per_unit(
    reg: &MetricRegistry,
    id: &str,
    lines: &[CostLine],
    unit: CostUnit,
    quantity: ExactQty,
    primary_metal_share: Option<ExactQty>,
) -> Result<UnitCost, MetricFailure> {
    let def = reg
        .definition(id)
        .ok_or_else(|| MetricFailure::UnknownDefinition(id.to_string()))?;
    if !matches!(def.family, MetricFamily::AllInCost | MetricFamily::CashCost) {
        return Err(MetricFailure::NotACostDefinition(id.to_string()));
    }
    if def.unit != unit.rate_unit() {
        return Err(MetricFailure::UnitMismatch {
            definition: id.to_string(),
            expected: def.unit.clone(),
            supplied: unit.rate_unit().into(),
        });
    }
    let expected = reg
        .cost_denominator(id)
        .map_err(|error| MetricFailure::InvalidCostDefinition(error.to_string()))?
        .unwrap_or(PerOzDenominator::Sold);
    if expected != unit.denominator() {
        return Err(MetricFailure::DenominatorMismatch {
            expected,
            supplied: unit.denominator(),
        });
    }
    if quantity.signum() <= 0 {
        return Err(match expected {
            PerOzDenominator::Sold => MetricFailure::NonPositiveSoldQuantity,
            PerOzDenominator::Produced => MetricFailure::NonPositiveProducedQuantity,
        });
    }
    let co_product = def.credit_basis == CreditBasis::CoProduct;
    let credit_location = reg
        .byproduct_credit_location(id)
        .map_err(|error| MetricFailure::InvalidCostDefinition(error.to_string()))?;
    let inventory_treatment = reg
        .inventory_treatment(id)
        .map_err(|error| MetricFailure::InvalidCostDefinition(error.to_string()))?;
    let share = match (co_product, primary_metal_share) {
        (true, Some(s)) if s.signum() > 0 && s.checked_cmp(ExactQty::from_integer(1))?.is_le() => s,
        (true, _) => {
            return Err(MetricFailure::AllocationRequired {
                definition: id.to_string(),
            });
        }
        (false, Some(_)) => {
            return Err(MetricFailure::AllocationNotApplicable {
                definition: id.to_string(),
            });
        }
        (false, None) => ExactQty::from_integer(1),
    };
    let (registered, excluded) = (reg.lines_of(id), reg.excluded_of(id));
    let mut total = ExactQty::from_integer(0);
    let (mut counted, mut left_out) = (Vec::new(), Vec::new());
    for line in lines {
        let declaration = registered.get(line.item.as_str());
        let kind = declaration.map(|rule| rule.kind);
        if declaration.is_some_and(|rule| rule.is_inventory_adjustment())
            && (inventory_treatment.is_some() || kind == Some(LineKind::InventoryAdjustment))
        {
            match inventory_treatment {
                Some(InventoryTreatment::Included) => {}
                Some(InventoryTreatment::Excluded) => {
                    left_out.push(line.item.clone());
                    continue;
                }
                Some(InventoryTreatment::Undeclared) | None => {
                    return Err(MetricFailure::UndeclaredInventoryTreatment(
                        line.item.clone(),
                    ));
                }
            }
        }
        if matches!(kind, Some(LineKind::Credit | LineKind::Deduction)) && line.usd.signum() < 0 {
            return Err(MetricFailure::NegativeDeduction(line.item.clone()));
        }
        match kind {
            Some(LineKind::Cost | LineKind::InventoryAdjustment) => {
                total = total.checked_add(line.usd)?;
                counted.push(line.item.clone());
            }
            Some(LineKind::Credit)
                if credit_location == Some(ByproductCreditLocation::InsideSellingCosts) =>
            {
                return Err(MetricFailure::EmbeddedCreditSupplied(line.item.clone()));
            }
            Some(LineKind::Credit)
                if co_product || credit_location == Some(ByproductCreditLocation::Excluded) =>
            {
                left_out.push(line.item.clone());
            }
            Some(LineKind::Credit | LineKind::Deduction) => {
                total = total.checked_sub(line.usd)?;
                counted.push(line.item.clone());
            }
            None if excluded.contains(line.item.as_str()) => left_out.push(line.item.clone()),
            None => {
                return Err(MetricFailure::UnregisteredItem {
                    definition: id.to_string(),
                    item: line.item.clone(),
                });
            }
        }
    }
    Ok(UnitCost {
        definition: id.to_string(),
        superseded_by: reg.superseded_by(id).map(str::to_string),
        unit,
        byproduct_credit_location: credit_location,
        inventory_treatment,
        usd_per_unit: total.checked_mul(share)?.checked_div(quantity)?,
        counted,
        left_out,
    })
}

/// What a project is, for the sustaining versus non-sustaining test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Project {
    /// Initial development of a declared new operation under the WGC 2018 guidance (E875).
    NewOperation,
    /// A project at an existing operation. `uplift_percent` is the largest rise it brings to annual or life-of-mine
    /// production, NPV or reserves at the operation level. `months_to_net_cash` is when it first brings incremental
    /// net cash inflows after commencing, and `None` means it never does.
    AtExistingOperation {
        uplift_percent: ExactQty,
        months_to_net_cash: Option<i64>,
    },
    /// A pushback, a layback or an extension of an underground footprint.
    Extension {
        duration_months: i64,
        ore_phase_years: ExactQty,
    },
}

/// The WGC test, thresholds from the registry (FAQ 7 and 10): non-sustaining at a material uplift with no net cash
/// inside the window, and an extension only when it runs at least that long and its ore phase exceeds the threshold.
/// A new operation is non-sustaining outright, so it needs no test.
pub fn is_non_sustaining(test: &ProjectTest, project: Project) -> Result<bool, MetricFailure> {
    Ok(match project {
        Project::NewOperation => true,
        Project::AtExistingOperation {
            uplift_percent,
            months_to_net_cash,
        } => {
            let threshold = ExactQty::from_decimal_str(&test.material_uplift_percent)?;
            uplift_percent.checked_cmp(threshold)?.is_ge()
                && months_to_net_cash.is_none_or(|m| m > test.net_cash_months)
        }
        Project::Extension {
            duration_months,
            ore_phase_years,
        } => {
            let threshold = ExactQty::from_integer(i128::from(test.ore_phase_years));
            duration_months >= test.extension_months
                && ore_phase_years.checked_cmp(threshold)?.is_gt()
        }
    })
}

include!("../../xtask/testdata/metrics_definitions_unit_tests.rs");
