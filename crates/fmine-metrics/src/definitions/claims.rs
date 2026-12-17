//! Claim-bound exact gold and copper cost worksheets (BD-061).
//! Determinism: Exact (inherited UU and colour metadata are bound by their exact floating-point bits).
//!
//! The rule Claim explicitly declares that supplied lines form the complete cost population for one
//! scope. That declaration is evidence, not an inferred zero for every omitted registered component.
//! Source authentication and classification of an issuer's accounts belong to the caller.

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::{AdditivityClass, Claim};
use fmine_core::{Encoder, ObjectId, blake3_hash};
use fmine_evidence::{Color, Refusal, RefusalCode};
use fmine_registry::metrics::{
    ByproductCreditLocation, CreditBasis, InventoryTreatment, LineKind, MetricFamily,
    MetricRegistry, PerOzDenominator,
};
use fmine_units::{Currency, ExactQty, Money, UnitsError};

use super::{CostLine, CostUnit, MetricFailure, cost_per_unit};
use crate::guidance::{Ownership, Period};

pub mod priced_sale;
use priced_sale::{CREDIT_ITEM, PricedSale, ROYALTY_ITEM, SaleAssessment};

type Result<T> = std::result::Result<T, Refusal>;
const ZERO: ExactQty = ExactQty::from_integer(0);
const ONE: ExactQty = ExactQty::from_integer(1);
pub const INPUT_METRIC: &str = "cost.worksheet.input/1";
pub const OUTPUT_METRIC: &str = "cost.worksheet.result/1";
pub const NO_CLAIM: &str = "Exact arithmetic conditional on the declared complete cost population and selected registered definition. No omitted component is independently verified zero; no source audit, account classification, forecast, disclosure eligibility or decision authorization is supplied.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub issuer: String,
    pub subject: String,
    pub period: Period,
    pub ownership: Ownership,
    /// Explicit shared accounting/valuation interpretation; no currency or ownership conversion is implicit.
    pub basis: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CostValue {
    Line {
        item: String,
        amount: Money,
    },
    /// Declared fixed plus variable cost; the rate is USD per exactly the stated driver unit.
    DriverLine {
        item: String,
        driver: DeclaredDriver,
    },
    /// Declared project facts are classified under an explicitly bound registered rule.
    ProjectLine(super::project::DeclaredProject),
    /// One gross sale drives every declared royalty and by-product fraction for this metal.
    PricedSale(PricedSale),
    /// Gold ounces sold, not produced ounces or thousands of ounces.
    SoldOunces(ExactQty),
    /// Copper pounds sold, not produced copper, metric tonnes or millions of pounds.
    SoldPounds(ExactQty),
    /// Gold ounces and copper pounds produced on the cost scope's ownership basis.
    ProducedOunces(ExactQty),
    ProducedPounds(ExactQty),
    /// The issuer's separately stated co-product gold allocation; not the ownership share.
    GoldShare(ExactQty),
    CopperShare(ExactQty),
    Rule {
        definition: String,
        definition_tag: String,
        complete: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredDriver {
    pub kind: String,
    pub unit: String,
    pub quantity: ExactQty,
    pub usd_per_unit: ExactQty,
    pub fixed_usd: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostInput {
    pub scope: Scope,
    pub value: CostValue,
}

fn put_qty(enc: &mut Encoder, value: ExactQty) {
    enc.put_i128(value.num());
    enc.put_i128(value.den());
}

pub(super) fn put_scope(enc: &mut Encoder, scope: &Scope) {
    enc.put_str(&scope.issuer);
    enc.put_str(&scope.subject);
    enc.put_u16(scope.period.year);
    enc.put_u8(scope.period.first_month);
    enc.put_u8(scope.period.last_month);
    match scope.ownership {
        Ownership::Full => enc.put_u8(0),
        Ownership::Attributable { share } => {
            enc.put_u8(1);
            put_qty(enc, share);
        }
    }
    enc.put_str(&scope.basis);
}

impl CostInput {
    fn key(&self) -> (u8, &str, &str) {
        match &self.value {
            CostValue::Rule { .. } => (0, "", ""),
            CostValue::SoldOunces(_)
            | CostValue::SoldPounds(_)
            | CostValue::ProducedOunces(_)
            | CostValue::ProducedPounds(_) => (1, "", ""),
            CostValue::GoldShare(_) | CostValue::CopperShare(_) => (2, "", ""),
            CostValue::Line { item, .. } | CostValue::DriverLine { item, .. } => (3, item, ""),
            CostValue::ProjectLine(project) => (4, &project.id, project.cost_kind.as_str()),
            CostValue::PricedSale(sale) => (5, sale.metal.name(), ""),
        }
    }

    #[must_use]
    pub const fn additivity(&self) -> AdditivityClass {
        match self.value {
            CostValue::Line { .. }
            | CostValue::DriverLine { .. }
            | CostValue::ProjectLine(_)
            | CostValue::SoldOunces(_)
            | CostValue::ProducedOunces(_)
            | CostValue::ProducedPounds(_)
            | CostValue::SoldPounds(_) => AdditivityClass::ExtensiveAdditive,
            CostValue::GoldShare(_)
            | CostValue::CopperShare(_)
            | CostValue::PricedSale(_)
            | CostValue::Rule { .. } => AdditivityClass::NonAdditive,
        }
    }

    #[must_use]
    pub fn canonical_tag(&self) -> String {
        let mut enc = Encoder::new_frame(*b"CSTI", 1);
        put_scope(&mut enc, &self.scope);
        // Existing gold input tags remain unchanged; the metal is bound independently of sort order.
        enc.put_u8(match self.value {
            CostValue::SoldPounds(_) => 4,
            CostValue::CopperShare(_) => 5,
            CostValue::DriverLine { .. } => 6,
            CostValue::ProjectLine(_) => 7,
            CostValue::PricedSale(_) => 8,
            CostValue::ProducedOunces(_) => 9,
            CostValue::ProducedPounds(_) => 10,
            _ => self.key().0,
        });
        match &self.value {
            CostValue::Line { item, amount } => {
                enc.put_str(item);
                enc.put_str(&format!("{:?}", amount.ccy));
                enc.put_i128(amount.minor);
            }
            CostValue::DriverLine { item, driver } => {
                enc.put_str(item);
                enc.put_str(&driver.json_fields());
            }
            CostValue::ProjectLine(project) => enc.put_str(&project.json_fields()),
            CostValue::PricedSale(sale) => enc.put_str(&sale.json_fields()),
            CostValue::SoldOunces(value)
            | CostValue::SoldPounds(value)
            | CostValue::ProducedOunces(value)
            | CostValue::ProducedPounds(value)
            | CostValue::GoldShare(value)
            | CostValue::CopperShare(value) => put_qty(&mut enc, *value),
            CostValue::Rule {
                definition,
                definition_tag,
                complete,
            } => {
                enc.put_str(definition);
                enc.put_str(definition_tag);
                enc.put_u8(u8::from(*complete));
            }
        }
        blake3_hash(&enc.finish()).to_hex()
    }
}

/// Binds the selected definition, inherited definition metadata, effective lines/exclusions and successor.
/// A definition edited under an unchanged name cannot reuse its old rule Claim.
pub fn definition_tag(registry: &MetricRegistry, id: &str) -> Result<String> {
    let selected = registry.definition(id).ok_or_else(|| {
        bad(
            RefusalCode::NoClaimInDomain201,
            "unregistered cost definition",
        )
    })?;
    if !matches!(
        selected.family,
        MetricFamily::AllInCost | MetricFamily::CashCost
    ) || !matches!(selected.unit.as_str(), "USD/oz" | "USD/lb")
    {
        return Err(bad(
            RefusalCode::BasisMismatch105,
            "definition must calculate USD per gold ounce or copper pound sold",
        ));
    }
    let mut definitions = BTreeMap::new();
    let mut pending = vec![id];
    while let Some(at) = pending.pop() {
        if definitions.contains_key(at) {
            continue;
        }
        let definition = registry.definition(at).ok_or_else(|| {
            bad(
                RefusalCode::NoClaimInDomain201,
                "missing inherited cost definition",
            )
        })?;
        if !matches!(
            definition.family,
            MetricFamily::AllInCost | MetricFamily::CashCost
        ) || definition.unit != selected.unit
        {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "inherited cost definitions must use the same explicit metal denominator",
            ));
        }
        if registry.definitions.iter().filter(|d| d.id == at).count() != 1 {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "ambiguous registered definition",
            ));
        }
        pending.extend(definition.extends.iter().map(String::as_str));
        definitions.insert(at, definition);
    }
    let credit_location = registry
        .byproduct_credit_location(id)
        .map_err(|error| bad(RefusalCode::BasisMismatch105, &error.to_string()))?;
    let denominator = registry
        .cost_denominator(id)
        .map_err(|error| bad(RefusalCode::BasisMismatch105, &error.to_string()))?;
    let inventory = registry
        .inventory_treatment(id)
        .map_err(|error| bad(RefusalCode::BasisMismatch105, &error.to_string()))?;
    // DESIGN: CSTD v4 binds the inventory policy and preserves the encodings of older policies.
    let version = if inventory.is_some() {
        4
    } else if denominator.is_some() {
        3
    } else if credit_location.is_some() {
        2
    } else {
        1
    };
    let mut enc = Encoder::new_frame(*b"CSTD", version);
    enc.put_str(id);
    if version >= 2 {
        enc.put_str(credit_location.map_or("", ByproductCreditLocation::as_str));
    }
    if version >= 3 {
        enc.put_str(denominator.map_or("", PerOzDenominator::as_str));
    }
    if let Some(treatment) = inventory {
        enc.put_str(treatment.as_str());
    }
    enc.put_u64(definitions.len() as u64);
    for (key, definition) in definitions {
        for text in [
            key,
            &definition.unit,
            &definition.formula,
            &definition.source,
            &definition.evidence,
        ] {
            enc.put_str(text);
        }
        enc.put_u8(match definition.family {
            MetricFamily::AllInCost => 0,
            MetricFamily::Geo => 1,
            MetricFamily::ReserveReplacement => 2,
            MetricFamily::CashCost => 3,
        });
        enc.put_u8(u8::from(definition.credit_basis == CreditBasis::CoProduct));
        if version >= 2 {
            enc.put_str(
                registry
                    .declared_byproduct_credit_location(key)
                    .map_or("", ByproductCreditLocation::as_str),
            );
        }
        if version >= 3 {
            enc.put_str(
                registry
                    .declared_cost_denominator(key)
                    .map_or("", PerOzDenominator::as_str),
            );
        }
        if inventory.is_some() {
            enc.put_str(
                registry
                    .declared_inventory_treatment(key)
                    .map_or("", InventoryTreatment::as_str),
            );
        }
        enc.put_u64(definition.extends.len() as u64);
        for parent in &definition.extends {
            enc.put_str(parent);
        }
        enc.put_str(definition.supersedes.as_deref().unwrap_or(""));
    }
    let lines = registry.lines_of(id);
    enc.put_u64(lines.len() as u64);
    for (item, line) in lines {
        enc.put_str(item);
        enc.put_str(&line.letter);
        enc.put_u8(match line.kind {
            LineKind::Cost => 0,
            LineKind::Credit => 1,
            LineKind::Deduction => 2,
            LineKind::InventoryAdjustment => 3,
        });
    }
    let excluded = registry.excluded_of(id);
    enc.put_u64(excluded.len() as u64);
    for item in excluded {
        enc.put_str(item);
    }
    enc.put_str(registry.superseded_by(id).unwrap_or(""));
    Ok(blake3_hash(&enc.finish()).to_hex())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Treatment {
    Cost,
    Credit,
    Deduction,
    Excluded,
}
impl Treatment {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cost => "cost",
            Self::Credit => "credit",
            Self::Deduction => "deduction",
            Self::Excluded => "excluded",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contribution {
    pub item: String,
    pub input_claim_id: ObjectId,
    pub amount: Money,
    pub treatment: Treatment,
    /// Signed, allocated major USD contributing to the final numerator; zero for an excluded line.
    pub numerator_usd: ExactQty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostSummary {
    pub scope: Scope,
    pub definition: String,
    pub definition_tag: String,
    pub byproduct_credit_location: Option<ByproductCreditLocation>,
    pub inventory_treatment: Option<InventoryTreatment>,
    pub superseded_by: Option<String>,
    pub declared_complete: bool,
    pub numerator_usd: ExactQty,
    pub unit: CostUnit,
    pub quantity: ExactQty,
    pub primary_metal_share: Option<ExactQty>,
    pub usd_per_unit: ExactQty,
    pub contributions: Vec<Contribution>,
    pub priced_sales: Vec<SaleAssessment>,
    pub project_classifications: Vec<super::project::Classification>,
}

/// Immutable admitted inputs and result. Cloning a returned Claim cannot alter this receipt.
pub type CostReceipt = super::declared::Receipt<CostInput, CostSummary>;

fn bad(code: RefusalCode, text: &str) -> Refusal {
    Refusal::new(code, format!("cost worksheet: {text}"))
}
fn exact<T>(value: std::result::Result<T, UnitsError>) -> Result<T> {
    value.map_err(|_| {
        bad(
            RefusalCode::NumericalCertificateFailed207,
            "exact arithmetic overflow",
        )
    })
}
fn named(text: &str) -> bool {
    !text.is_empty() && text.trim() == text && !text.chars().any(char::is_control)
}

impl CostValue {
    fn cost_line(&self) -> Result<Option<(&str, Money)>> {
        Ok(match self {
            Self::Line { item, amount } => Some((item, *amount)),
            Self::DriverLine { item, driver } => Some((item, driver.amount()?)),
            _ => None,
        })
    }
}

impl DeclaredDriver {
    pub(super) fn json_fields(&self) -> String {
        use super::declared::{js, qty};
        format!(
            "\"driver\":{},\"unit\":{},\"quantity\":{},\"usd_per_unit\":{},\"currency\":\"{:?}\",\"fixed_minor\":{},\"scale\":10000",
            js(&self.kind),
            js(&self.unit),
            js(&qty(self.quantity)),
            js(&qty(self.usd_per_unit)),
            self.fixed_usd.ccy,
            js(&self.fixed_usd.minor.to_string())
        )
    }

    pub(super) fn amount(&self) -> Result<Money> {
        if !matches!(
            (self.kind.as_str(), self.unit.as_str()),
            ("tonnes_mined" | "tonnes_milled", "dry_t" | "wet_t")
                | ("haulage", "dry_t_km" | "wet_t_km")
                | ("electricity", "kWh")
                | ("reagent", "kg")
                | ("labour", "hour")
        ) || self.fixed_usd.ccy != Currency::USD
        {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "driver/unit pair or currency is unsupported; no implicit unit, mass-basis or FX conversion",
            ));
        }
        if self.quantity.signum() < 0 || self.usd_per_unit.signum() < 0 || self.fixed_usd.minor < 0
        {
            return Err(bad(
                RefusalCode::OutsidePhysicalDomain109,
                "driver quantity, USD rate and fixed cost must be nonnegative; signed adjustments require a direct cost row",
            ));
        }
        let variable = exact(self.quantity.checked_mul(self.usd_per_unit))?;
        let minor = exact(variable.checked_mul(ExactQty::from_integer(Money::SCALE)))?;
        if minor.den() != 1 {
            return Err(bad(
                RefusalCode::NumericalCertificateFailed207,
                "driver cost is not exactly representable in USD 0.0001 units; no rounding is inferred",
            ));
        }
        exact(Money::from_minor(Currency::USD, minor.num()).checked_add(self.fixed_usd))
    }
}

pub(super) fn put_envelope<T>(enc: &mut Encoder, claim: &Claim<T>) {
    enc.put_bytes(&claim.canonical_body());
    // These fields are not all present in generic Claim canonical bodies; bind them explicitly.
    enc.put_str(&format!("{:?}", claim.representation));
    enc.put_str(&format!("{:?}", claim.support));
    enc.put_str(&format!("{:?}", claim.additivity));
    enc.put_u8(u8::from(claim.stale));
    enc.put_u8(u8::from(claim.calibration_failed));
    enc.put_str(
        &claim
            .supersedes
            .map_or_else(String::new, |id| id.to_string()),
    );
    enc.put_u64(claim.uu_terms.len() as u64);
    for term in &claim.uu_terms {
        enc.put_str(&term.scenario_id);
        enc.put_str(&term.description);
        enc.put_u64(term.downside_exposure_usd_m.to_bits());
        enc.put_str(&term.trigger_indicator);
    }
    match claim.color() {
        Err(refusal) => {
            enc.put_u8(0);
            enc.put_str(refusal.code);
        }
        Ok(Color::Verified { lo, hi }) => {
            enc.put_u8(1);
            enc.put_u64(lo.to_bits());
            enc.put_u64(hi.to_bits());
        }
        Ok(Color::Validated { regime, dataset }) => {
            enc.put_u8(2);
            enc.put_str(&dataset);
            enc.put_u64(regime.bounds().len() as u64);
            for (axis, (lo, hi)) in regime.bounds() {
                enc.put_str(axis);
                enc.put_u64(lo.to_bits());
                enc.put_u64(hi.to_bits());
            }
        }
        Ok(Color::Estimated {
            estimator,
            dispersion,
        }) => {
            enc.put_u8(3);
            enc.put_str(&estimator);
            enc.put_u64(dispersion.to_bits());
        }
    }
}

/// Computes one explicitly selected registered definition over a declared complete cost population.
/// Signed costs remain signed; credits are nonnegative amounts subtracted exactly once. All admitted
/// lines, including excluded ones, remain parents and affect the receipt identity and weakest evidence.
pub fn evaluate(registry: &MetricRegistry, inputs: &[Claim<CostInput>]) -> Result<CostReceipt> {
    let mut inputs = inputs.to_vec();
    inputs.sort_by(|a, b| a.value.key().cmp(&b.value.key()));
    let first = inputs
        .first()
        .ok_or_else(|| bad(RefusalCode::NoClaimInDomain201, "empty worksheet"))?;
    let scope = &first.value.scope;
    if !named(&scope.issuer)
        || !named(&scope.subject)
        || !named(&scope.basis)
        || scope.period.year == 0
        || scope.period.first_month == 0
        || scope.period.first_month > scope.period.last_month
        || scope.period.last_month > 12
    {
        return Err(bad(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "a named scope and complete calendar-month support are required",
        ));
    }
    if let Ownership::Attributable { share } = scope.ownership
        && (share.signum() <= 0 || exact(share.checked_cmp(ONE))?.is_gt())
    {
        return Err(bad(
            RefusalCode::BasisMismatch105,
            "ownership share must lie in (0, 1]",
        ));
    }
    for input in &inputs {
        super::declared::admit(
            input,
            INPUT_METRIC,
            &input.value.canonical_tag(),
            input.value.additivity(),
            named,
            bad,
        )?;
        if input.value.scope != *scope {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "inputs differ in issuer, subject, period, ownership or accounting basis",
            ));
        }
    }
    for pair in inputs.windows(2) {
        let (left, right) = (&pair[0].value, &pair[1].value);
        if left.key() == right.key() {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "duplicate rule, sold quantity, allocation, cost item, project cost category or priced-sale metal",
            ));
        }
        if let (CostValue::ProjectLine(a), CostValue::ProjectLine(b)) = (&left.value, &right.value)
            && a.id == b.id
            && (a.classification_rule != b.classification_rule
                || a.rule_tag != b.rule_tag
                || a.assumptions != b.assumptions
                || a.gold_plan_comparison != b.gold_plan_comparison)
        {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                &format!(
                    "project {} has conflicting classification assumptions or rules",
                    a.id
                ),
            ));
        }
    }
    let CostValue::Rule {
        definition,
        definition_tag: supplied_tag,
        complete: true,
    } = &first.value.value
    else {
        return Err(bad(
            RefusalCode::NoClaimInDomain201,
            "a rule Claim must explicitly declare the supplied cost population complete",
        ));
    };
    let rule_tag = definition_tag(registry, definition)?;
    if *supplied_tag != rule_tag {
        return Err(bad(
            RefusalCode::FrozenRecordMutation507,
            "registered definition differs from the bound rule Claim",
        ));
    }
    // FACT (E831). AISC_Q2_2026.xlsx 'Q2 2026'!A18 specifies attributable sales.
    // NCI comes from the submitted lines. Never apply the interest a second time.
    if matches!(
        definition.as_str(),
        "tcc.gold@barrick-q2-2026" | "aisc.gold@barrick-q2-2026"
    ) && scope.ownership == Ownership::Full
    {
        return Err(bad(
            RefusalCode::BasisMismatch105,
            "the Q2 2026 gold reconciliation requires attributable ounces sold",
        ));
    }
    let (unit, quantity) = inputs
        .iter()
        .find_map(|c| match c.value.value {
            CostValue::SoldOunces(q) => Some((CostUnit::GoldOunceSold, q)),
            CostValue::SoldPounds(q) => Some((CostUnit::CopperPoundSold, q)),
            CostValue::ProducedOunces(q) => Some((CostUnit::GoldOunceProduced, q)),
            CostValue::ProducedPounds(q) => Some((CostUnit::CopperPoundProduced, q)),
            _ => None,
        })
        .ok_or_else(|| {
            bad(
                RefusalCode::NoClaimInDomain201,
                "an explicit denominator quantity is required",
            )
        })?;
    let allocation = inputs.iter().find_map(|c| match c.value.value {
        CostValue::GoldShare(q) => Some(("gold", q)),
        CostValue::CopperShare(q) => Some(("copper", q)),
        _ => None,
    });
    if allocation.is_some_and(|(metal, _)| metal != unit.metal()) {
        return Err(bad(
            RefusalCode::BasisMismatch105,
            "allocation metal differs from the denominator metal",
        ));
    }
    let share = allocation.map(|(_, q)| q);
    let mut amounts = Vec::new();
    let mut project_classifications = Vec::new();
    let mut priced_sales = Vec::new();
    let registered = registry.lines_of(definition);
    let named_costs: BTreeSet<_> = inputs
        .iter()
        .filter_map(|i| match &i.value.value {
            CostValue::Line { item, .. } | CostValue::DriverLine { item, .. } => {
                Some(item.as_str())
            }
            _ => None,
        })
        .collect();
    for input in &inputs {
        if let CostValue::PricedSale(sale) = &input.value.value {
            if unit.denominator() == PerOzDenominator::Produced {
                return Err(bad(
                    RefusalCode::BasisMismatch105,
                    "price-linked sales require a sold denominator",
                ));
            }
            let assessed = sale.assess(unit, quantity, input.claim_id)?;
            for (item, amount, kind) in [
                (ROYALTY_ITEM, assessed.royalty, LineKind::Cost),
                (CREDIT_ITEM, assessed.by_product_credit, LineKind::Credit),
            ] {
                if let Some(amount) = amount {
                    if named_costs.contains(item)
                        || registered.get(item).map(|line| line.kind) != Some(kind)
                    {
                        return Err(bad(
                            RefusalCode::BasisMismatch105,
                            &format!(
                                "price-linked {item} overlaps a supplied line or lacks the required registered treatment"
                            ),
                        ));
                    }
                    amounts.push((input, item, amount));
                }
            }
            priced_sales.push(assessed);
            continue;
        }
        let line = if let CostValue::ProjectLine(project) = &input.value.value {
            let classification =
                super::project::classify(registry, definition, project, input.claim_id)?;
            if inputs.iter().any(|other| {
                matches!(&other.value.value,
                    CostValue::Line { item, .. } | CostValue::DriverLine { item, .. }
                        if item == classification.item)
            }) {
                return Err(bad(
                    RefusalCode::BasisMismatch105,
                    "a classified project item overlaps a direct or driver cost line; supply disjoint project expenditures",
                ));
            }
            let item = classification.item;
            project_classifications.push(classification);
            Some((item, project.amount))
        } else {
            input.value.value.cost_line()?
        };
        if let Some((item, amount)) = line {
            if !named(item) || amount.ccy != Currency::USD {
                return Err(bad(
                    RefusalCode::BasisMismatch105,
                    "named USD cost items are required; no implicit FX",
                ));
            }
            amounts.push((input, item, amount));
        }
    }
    let mut lines = Vec::with_capacity(amounts.len());
    for (_, item, amount) in &amounts {
        lines.push(CostLine {
            item: (*item).into(),
            usd: exact(ExactQty::new(amount.minor, Money::SCALE))?,
        });
    }
    if lines.is_empty() {
        return Err(bad(
            RefusalCode::NoClaimInDomain201,
            "at least one explicit cost item is required",
        ));
    }
    let calculated =
        cost_per_unit(registry, definition, &lines, unit, quantity, share).map_err(|failure| {
            Refusal::new(
                match failure {
                    MetricFailure::Exact(_) => RefusalCode::NumericalCertificateFailed207,
                    MetricFailure::NonPositiveOunces
                    | MetricFailure::NonPositiveSoldQuantity
                    | MetricFailure::NonPositiveProducedQuantity
                    | MetricFailure::NegativeDeduction(_) => RefusalCode::OutsidePhysicalDomain109,
                    _ => RefusalCode::BasisMismatch105,
                },
                failure.to_string(),
            )
        })?;
    if calculated.counted.is_empty() {
        return Err(bad(
            RefusalCode::NoClaimInDomain201,
            &format!(
                "{definition} counts none of the supplied lines. Supply an amount for an included item."
            ),
        ));
    }
    let mut contributions = Vec::new();
    let mut numerator = ZERO;
    for (input, item, amount) in amounts {
        let kind = registered.get(item).map(|line| line.kind);
        if matches!(kind, Some(LineKind::Credit | LineKind::Deduction)) && amount.minor < 0 {
            return Err(bad(
                RefusalCode::OutsidePhysicalDomain109,
                "credits and reconciliation deductions must be nonnegative amounts before subtraction",
            ));
        }
        let treatment = if calculated.left_out.iter().any(|excluded| excluded == item) {
            Treatment::Excluded
        } else if kind == Some(LineKind::Credit) {
            Treatment::Credit
        } else if kind == Some(LineKind::Deduction) {
            Treatment::Deduction
        } else {
            Treatment::Cost
        };
        let amount_usd = exact(ExactQty::new(amount.minor, Money::SCALE))?;
        let signed = match treatment {
            Treatment::Excluded => ZERO,
            Treatment::Credit | Treatment::Deduction => exact(amount_usd.checked_neg())?,
            Treatment::Cost => amount_usd,
        };
        let contribution = exact(signed.checked_mul(share.unwrap_or(ONE)))?;
        numerator = exact(numerator.checked_add(contribution))?;
        contributions.push(Contribution {
            item: item.into(),
            input_claim_id: input.claim_id,
            amount,
            treatment,
            numerator_usd: contribution,
        });
    }
    if exact(numerator.checked_div(quantity))? != calculated.usd_per_unit {
        return Err(bad(
            RefusalCode::NumericalCertificateFailed207,
            "contributions do not reconcile to the registered calculation",
        ));
    }
    let summary = CostSummary {
        scope: scope.clone(),
        definition: definition.clone(),
        definition_tag: rule_tag,
        byproduct_credit_location: calculated.byproduct_credit_location,
        inventory_treatment: calculated.inventory_treatment,
        superseded_by: calculated.superseded_by,
        declared_complete: true,
        numerator_usd: numerator,
        unit,
        quantity,
        primary_metal_share: share,
        usd_per_unit: calculated.usd_per_unit,
        contributions,
        project_classifications,
        priced_sales,
    };
    let version = if !summary.priced_sales.is_empty() {
        3
    } else if summary.project_classifications.is_empty() {
        1
    } else {
        2
    };
    let mut enc = Encoder::new_frame(*b"CSTR", version);
    enc.put_u64(inputs.len() as u64);
    for input in &inputs {
        put_envelope(&mut enc, input);
    }
    put_qty(&mut enc, summary.numerator_usd);
    put_qty(&mut enc, summary.usd_per_unit);
    enc.put_str(summary.superseded_by.as_deref().unwrap_or(""));
    for contribution in &summary.contributions {
        enc.put_str(&contribution.item);
        enc.put_str(contribution.treatment.as_str());
        put_qty(&mut enc, contribution.numerator_usd);
    }
    for project in &summary.project_classifications {
        enc.put_str(&project.to_json());
    }
    for sale in &summary.priced_sales {
        enc.put_str(&sale.to_json());
    }
    CostReceipt::from_admitted(
        inputs,
        OUTPUT_METRIC,
        summary,
        blake3_hash(&enc.finish()).to_hex(),
        AdditivityClass::IntensiveWeighted,
        bad,
    )
}

include!("../../../xtask/testdata/cost_claims_unit_tests.rs");
