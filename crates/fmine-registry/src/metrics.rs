//! Metric definitions as versioned data (`BD-060`, plan §21.6): `registries/metrics.toml`.
//!
//! This is deliberately outside `Registries::REQUIRED_FILES`: those files feed the manifest digest, and adding a
//! definition should not move a state root. `xtask registry-check` validates it instead.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::RegistryError;
use crate::sources::Fields;
use crate::toml_subset::{TomlRow, TomlValue, parse_subset};

/// Schema id `registries/metrics.toml` must declare.
pub const METRICS_SCHEMA: &str = "fmine.metrics.v1";

const NAME: &str = "metrics";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricFamily {
    AllInCost,
    CashCost,
    Geo,
    ReserveReplacement,
}

/// How a cost definition treats the other metals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditBasis {
    /// Credits reduce the cost.
    ByProduct,
    /// Credits are left out and the cost is allocated by the issuer's stated share.
    CoProduct,
}

/// Where the selected cost definition accounts for secondary-metal credits (BD-273).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByproductCreditLocation {
    SeparateLine,
    InsideSellingCosts,
    Excluded,
}

impl ByproductCreditLocation {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SeparateLine => "separate_line",
            Self::InsideSellingCosts => "inside_selling_costs",
            Self::Excluded => "excluded",
        }
    }
}

/// Physical quantity used by a unit-cost definition, for either ounces or pounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerOzDenominator {
    Produced,
    Sold,
}

impl PerOzDenominator {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Produced => "produced",
            Self::Sold => "sold",
        }
    }
}

/// Effective declared treatment after resolving cost-definition inheritance.
/// Unknown inventory treatment is retained; it cannot establish comparable accounting definitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CostSemantics {
    pub byproduct_credit_location: ByproductCreditLocation,
    pub includes_inventory_adjustments: Option<bool>,
    pub per_oz_denominator: PerOzDenominator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Cost,
    Credit,
    /// A nonnegative reconciliation deduction, retained under co-product allocation.
    Deduction,
}

/// One line a cost definition counts. `letter` is its label in the source's table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricLine {
    pub item: String,
    pub letter: String,
    pub kind: LineKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricDefinition {
    /// `key@version`.
    pub id: String,
    pub family: MetricFamily,
    pub unit: String,
    pub formula: String,
    pub source: String,
    pub evidence: String,
    /// Effective allocation basis, resolved during parsing from the most-specific declarations.
    /// Only an ancestry with no declaration defaults to by-product accounting.
    pub credit_basis: CreditBasis,
    /// Absent declarations inherit; they never default to a particular credit treatment.
    pub byproduct_credit_location: Option<ByproductCreditLocation>,
    /// `None` inherits, `Some(None)` explicitly leaves treatment undeclared, and the inner bool
    /// states inclusion/exclusion. Absence throughout the ancestry remains unknown.
    pub includes_inventory_adjustments: Option<Option<bool>>,
    /// Absent declarations inherit; the unit string alone cannot imply sold or produced.
    pub per_oz_denominator: Option<PerOzDenominator>,
    pub extends: Vec<String>,
    pub supersedes: Option<String>,
}

/// The sustaining versus non-sustaining test, thresholds as data (WGC FAQ 7 and 10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTest {
    pub definition: String,
    pub material_uplift_percent: String,
    pub net_cash_months: i64,
    pub extension_months: i64,
    pub ore_phase_years: i64,
}

/// One year's fixed prices for a gold-equivalent definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeoDeck {
    pub definition: String,
    pub year: i64,
    pub gold_usd_per_oz: String,
    pub copper_usd_per_lb: String,
}

/// The metal coverage of a reserve-replacement definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReserveMetal {
    Gold,
    GoldEquivalent,
}

impl ReserveMetal {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gold => "gold",
            Self::GoldEquivalent => "gold_equivalent",
        }
    }
}

/// Explicit calculation semantics; the rule contains no issuer numeric inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReserveReplacementRule {
    pub definition: String,
    pub metal: ReserveMetal,
    pub window_years: u16,
    pub amount_unit: String,
    pub basis: String,
    pub excludes_acquisitions_divestments: bool,
    pub geo_definition: Option<String>,
}

/// The parsed, cross-checked registry.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MetricRegistry {
    pub definitions: Vec<MetricDefinition>,
    pub project_tests: Vec<ProjectTest>,
    pub geo_decks: Vec<GeoDeck>,
    pub reserve_replacements: Vec<ReserveReplacementRule>,
    lines: BTreeMap<String, Vec<MetricLine>>,
    excluded: BTreeMap<String, Vec<String>>,
}

fn schema_err(detail: String) -> RegistryError {
    RegistryError::SchemaViolation {
        registry: NAME.to_string(),
        detail,
    }
}

fn text<'a>(row: &'a TomlRow, key: &str) -> Result<&'a str, RegistryError> {
    match row.get(key).map(|f| &f.value) {
        Some(TomlValue::Str(s)) if !s.trim().is_empty() => Ok(s),
        _ => Err(schema_err(format!(
            "line {}: needs the text field {key}",
            row.line
        ))),
    }
}

fn int(row: &TomlRow, key: &str) -> Result<i64, RegistryError> {
    match row.get(key).map(|f| &f.value) {
        Some(TomlValue::Int(n)) => Ok(*n),
        _ => Err(schema_err(format!(
            "line {}: needs the integer field {key}",
            row.line
        ))),
    }
}

fn decimal(row: &TomlRow, key: &str) -> Result<String, RegistryError> {
    let s = text(row, key)?;
    if s.split('.').count() <= 2 && s.chars().all(|c| c.is_ascii_digit() || c == '.') {
        Ok(s.to_string())
    } else {
        Err(schema_err(format!(
            "line {}: {key} is not a plain decimal",
            row.line
        )))
    }
}

fn definition_from(row: &TomlRow) -> Result<MetricDefinition, RegistryError> {
    Fields::of_row(row)
        .only(&[
            "id",
            "family",
            "unit",
            "formula",
            "source",
            "evidence",
            "credit_basis",
            "byproduct_credit_location",
            "includes_inventory_adjustments",
            "per_oz_denominator",
            "extends",
            "supersedes",
        ])
        .map_err(|e| schema_err(e.to_string()))?;
    let id = text(row, "id")?.to_string();
    if id.split('@').filter(|p| !p.is_empty()).count() != 2 {
        return Err(schema_err(format!(
            "line {}: id {id} is not key@version",
            row.line
        )));
    }
    let family = match text(row, "family")? {
        "all_in_cost" => MetricFamily::AllInCost,
        "cash_cost" => MetricFamily::CashCost,
        "geo" => MetricFamily::Geo,
        "reserve_replacement" => MetricFamily::ReserveReplacement,
        other => return Err(schema_err(format!("{id}: unknown family {other}"))),
    };
    let evidence = text(row, "evidence")?.to_string();
    let digits = evidence.strip_prefix('E').unwrap_or("");
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(schema_err(format!(
            "{id}: evidence {evidence} is not an E id"
        )));
    }
    let credit_basis = match row.get("credit_basis") {
        None => CreditBasis::ByProduct,
        Some(_) => match text(row, "credit_basis")? {
            "by_product" => CreditBasis::ByProduct,
            "co_product" => CreditBasis::CoProduct,
            other => return Err(schema_err(format!("{id}: unknown credit_basis {other}"))),
        },
    };
    let byproduct_credit_location = match row.get("byproduct_credit_location") {
        None => None,
        Some(_) => Some(match text(row, "byproduct_credit_location")? {
            "separate_line" => ByproductCreditLocation::SeparateLine,
            "inside_selling_costs" => ByproductCreditLocation::InsideSellingCosts,
            "excluded" => ByproductCreditLocation::Excluded,
            other => {
                return Err(schema_err(format!(
                    "{id}: unknown byproduct_credit_location {other}"
                )));
            }
        }),
    };
    let includes_inventory_adjustments = match row.get("includes_inventory_adjustments") {
        None => None,
        Some(_) => Some(match text(row, "includes_inventory_adjustments")? {
            "true" => Some(true),
            "false" => Some(false),
            "undeclared" => None,
            other => {
                return Err(schema_err(format!(
                    "{id}: includes_inventory_adjustments must be true, false or undeclared, got {other}"
                )));
            }
        }),
    };
    let per_oz_denominator = match row.get("per_oz_denominator") {
        None => None,
        Some(_) => Some(match text(row, "per_oz_denominator")? {
            "sold" => PerOzDenominator::Sold,
            "produced" => PerOzDenominator::Produced,
            other => {
                return Err(schema_err(format!(
                    "{id}: unknown per_oz_denominator {other}"
                )));
            }
        }),
    };
    if !matches!(family, MetricFamily::AllInCost | MetricFamily::CashCost)
        && (byproduct_credit_location.is_some()
            || includes_inventory_adjustments.is_some()
            || per_oz_denominator.is_some())
    {
        return Err(schema_err(format!(
            "{id}: cost semantics require a cost definition"
        )));
    }
    Ok(MetricDefinition {
        family,
        unit: text(row, "unit")?.to_string(),
        formula: text(row, "formula")?.to_string(),
        source: text(row, "source")?.to_string(),
        evidence,
        credit_basis,
        byproduct_credit_location,
        includes_inventory_adjustments,
        per_oz_denominator,
        extends: match row.get("extends") {
            None => Vec::new(),
            Some(_) => text(row, "extends")?
                .split_whitespace()
                .map(str::to_string)
                .collect(),
        },
        supersedes: match row.get("supersedes") {
            None => None,
            Some(_) => Some(text(row, "supersedes")?.to_string()),
        },
        id,
    })
}

fn reserve_replacement_from(
    row: &TomlRow,
    registry: &MetricRegistry,
) -> Result<ReserveReplacementRule, RegistryError> {
    Fields::of_row(row)
        .only(&[
            "definition",
            "metal",
            "window_years",
            "amount_unit",
            "basis",
            "excludes_acquisitions_divestments",
            "geo_definition",
        ])
        .map_err(|e| schema_err(e.to_string()))?;
    let definition = text(row, "definition")?;
    let declared = registry.definition(definition).ok_or_else(|| {
        schema_err(format!(
            "line {}: unregistered definition {definition}",
            row.line
        ))
    })?;
    if declared.family != MetricFamily::ReserveReplacement {
        return Err(schema_err(format!(
            "{definition}: reserve_replacement rule requires the reserve_replacement family"
        )));
    }
    let metal = match text(row, "metal")? {
        "gold" => ReserveMetal::Gold,
        "gold_equivalent" => ReserveMetal::GoldEquivalent,
        other => return Err(schema_err(format!("{definition}: unknown metal {other}"))),
    };
    let window_years = u16::try_from(int(row, "window_years")?)
        .ok()
        .filter(|n| (1..=100).contains(n))
        .ok_or_else(|| schema_err(format!("{definition}: window_years must be 1..=100")))?;
    let amount_unit = text(row, "amount_unit")?;
    if !matches!(amount_unit, "oz" | "koz" | "Moz") {
        return Err(schema_err(format!(
            "{definition}: amount_unit must be oz, koz or Moz"
        )));
    }
    let excludes_acquisitions_divestments = match text(row, "excludes_acquisitions_divestments")? {
        "true" => true,
        "false" => false,
        _ => {
            return Err(schema_err(format!(
                "{definition}: excludes_acquisitions_divestments must be the string true or false"
            )));
        }
    };
    let geo_definition = match row.get("geo_definition") {
        None => None,
        Some(_) => Some(text(row, "geo_definition")?.to_string()),
    };
    match (metal, geo_definition.as_deref()) {
        (ReserveMetal::Gold, Some(_)) => {
            return Err(schema_err(format!(
                "{definition}: gold forbids geo_definition"
            )));
        }
        (ReserveMetal::GoldEquivalent, None) => {
            return Err(schema_err(format!(
                "{definition}: gold_equivalent requires geo_definition"
            )));
        }
        (ReserveMetal::GoldEquivalent, Some(id)) => match registry.definition(id) {
            None => {
                return Err(schema_err(format!(
                    "{definition}: unregistered geo_definition {id}"
                )));
            }
            Some(def) if def.family != MetricFamily::Geo => {
                return Err(schema_err(format!(
                    "{definition}: geo_definition {id} must belong to the geo family"
                )));
            }
            Some(_) => {}
        },
        (ReserveMetal::Gold, None) => {}
    }
    Ok(ReserveReplacementRule {
        definition: definition.to_string(),
        metal,
        window_years,
        amount_unit: amount_unit.to_string(),
        basis: text(row, "basis")?.to_string(),
        excludes_acquisitions_divestments,
        geo_definition,
    })
}

impl MetricRegistry {
    /// Parses the registry and checks it: schema, one row per id, parents and superseded ids registered with no
    /// cycle, every line and exclusion on a registered definition, and no item both counted and excluded on one
    /// definition. Explicit reserve-replacement rules also check their family, metal, window, units and GEO link.
    pub fn parse(toml: &str) -> Result<Self, RegistryError> {
        let doc = parse_subset(toml).map_err(|e| schema_err(e.to_string()))?;
        match doc.top_get("schema").map(|f| &f.value) {
            Some(TomlValue::Str(s)) if s == METRICS_SCHEMA => {}
            _ => return Err(schema_err(format!("schema must be {METRICS_SCHEMA}"))),
        }
        let mut reg = Self::default();
        let mut ids = BTreeSet::new();
        let mut declared_credit_bases = BTreeMap::new();
        for row in doc.rows_of("definition") {
            let def = definition_from(row)?;
            if !ids.insert(def.id.clone()) {
                return Err(RegistryError::DuplicateId {
                    registry: NAME.to_string(),
                    id: def.id,
                });
            }
            if row.get("credit_basis").is_some() {
                declared_credit_bases.insert(def.id.clone(), def.credit_basis);
            }
            reg.definitions.push(def);
        }
        let known = |row: &TomlRow, key: &str| -> Result<String, RegistryError> {
            let id = text(row, key)?;
            if ids.contains(id) {
                Ok(id.to_string())
            } else {
                Err(schema_err(format!(
                    "line {}: unregistered {key} {id}",
                    row.line
                )))
            }
        };
        for row in doc.rows_of("line") {
            let kind = match row.get("kind") {
                None => LineKind::Cost,
                Some(_) => match text(row, "kind")? {
                    "cost" => LineKind::Cost,
                    "credit" => LineKind::Credit,
                    "deduction" => LineKind::Deduction,
                    other => {
                        return Err(schema_err(format!(
                            "line {}: unknown kind {other}",
                            row.line
                        )));
                    }
                },
            };
            reg.lines
                .entry(known(row, "definition")?)
                .or_default()
                .push(MetricLine {
                    item: text(row, "item")?.to_string(),
                    letter: text(row, "letter")?.to_string(),
                    kind,
                });
        }
        for row in doc.rows_of("excluded") {
            reg.excluded
                .entry(known(row, "definition")?)
                .or_default()
                .push(text(row, "item")?.to_string());
        }
        for row in doc.rows_of("project_test") {
            reg.project_tests.push(ProjectTest {
                definition: known(row, "definition")?,
                material_uplift_percent: decimal(row, "material_uplift_percent")?,
                net_cash_months: int(row, "net_cash_months")?,
                extension_months: int(row, "extension_months")?,
                ore_phase_years: int(row, "ore_phase_years")?,
            });
        }
        for row in doc.rows_of("geo_deck") {
            reg.geo_decks.push(GeoDeck {
                definition: known(row, "definition")?,
                year: int(row, "year")?,
                gold_usd_per_oz: decimal(row, "gold_usd_per_oz")?,
                copper_usd_per_lb: decimal(row, "copper_usd_per_lb")?,
            });
        }
        let mut replacement_ids = BTreeSet::new();
        for row in doc.rows_of("reserve_replacement") {
            let rule = reserve_replacement_from(row, &reg)?;
            if !replacement_ids.insert(rule.definition.clone()) {
                return Err(schema_err(format!(
                    "duplicate reserve_replacement rule for {}",
                    rule.definition
                )));
            }
            reg.reserve_replacements.push(rule);
        }
        reg.resolve_credit_bases(&declared_credit_bases)?;
        reg.check_links(&ids)?;
        Ok(reg)
    }

    fn resolve_credit_bases(
        &mut self,
        declared: &BTreeMap<String, CreditBasis>,
    ) -> Result<(), RegistryError> {
        let definitions = self.definition_index();
        let effective = self
            .definitions
            .iter()
            .map(|definition| {
                let ancestry: BTreeMap<_, _> = Self::ancestry(&definitions, &definition.id)
                    .into_iter()
                    .map(|owner| (owner, Self::ancestry(&definitions, owner)))
                    .collect();
                Self::cost_field(
                    &definition.id,
                    "credit_basis",
                    &definitions,
                    &ancestry,
                    |owner| declared.get(&owner.id).copied(),
                )
                .map(|basis| basis.unwrap_or(CreditBasis::ByProduct))
            })
            .collect::<Result<Vec<_>, _>>()?;
        for (definition, basis) in self.definitions.iter_mut().zip(effective) {
            definition.credit_basis = basis;
        }
        Ok(())
    }

    fn check_links(&self, ids: &BTreeSet<String>) -> Result<(), RegistryError> {
        let definitions = self.definition_index();
        for def in &self.definitions {
            for parent in def.extends.iter().chain(&def.supersedes) {
                if !ids.contains(parent) {
                    return Err(schema_err(format!(
                        "{}: unregistered parent {parent}",
                        def.id
                    )));
                }
            }
            let mut seen = BTreeSet::new();
            let mut stack: Vec<_> = def.extends.iter().map(String::as_str).collect();
            while let Some(id) = stack.pop() {
                if id == def.id {
                    return Err(schema_err(format!("{}: extends itself", def.id)));
                }
                if seen.insert(id)
                    && let Some(parent) = definitions.get(id)
                {
                    stack.extend(parent.extends.iter().map(String::as_str));
                }
            }
            let mut items = BTreeSet::new();
            let own = self.lines.get(&def.id).into_iter().flatten();
            for line in own {
                if !items.insert(line.item.as_str()) {
                    return Err(schema_err(format!("{}: line {} twice", def.id, line.item)));
                }
            }
            for item in self.excluded.get(&def.id).into_iter().flatten() {
                if items.contains(item.as_str()) {
                    return Err(schema_err(format!(
                        "{}: {item} both counted and excluded",
                        def.id
                    )));
                }
            }
            if matches!(def.family, MetricFamily::AllInCost | MetricFamily::CashCost)
                && !Self::ancestry(&definitions, &def.id).iter().any(|owner| {
                    self.lines
                        .get(*owner)
                        .is_some_and(|lines| !lines.is_empty())
                })
            {
                return Err(schema_err(format!(
                    "{}: a cost definition with no lines",
                    def.id
                )));
            }
            if matches!(def.family, MetricFamily::AllInCost | MetricFamily::CashCost) {
                if !matches!(def.unit.as_str(), "USD/oz" | "USD/lb") {
                    return Err(schema_err(format!(
                        "{}: cost unit must be USD/oz or USD/lb",
                        def.id
                    )));
                }
                for parent_id in &def.extends {
                    if let Some(parent) = definitions.get(parent_id.as_str())
                        && (!matches!(
                            parent.family,
                            MetricFamily::AllInCost | MetricFamily::CashCost
                        ) || parent.unit != def.unit)
                    {
                        return Err(schema_err(format!(
                            "{}: inherited cost definition {parent_id} has a different unit or family",
                            def.id
                        )));
                    }
                }
            }
        }
        let mut ancestry = BTreeMap::new();
        for def in &self.definitions {
            for (item, origins) in self.line_origins(&def.id, &definitions, &mut ancestry) {
                if let Some(first) = origins.values().next()
                    && origins.values().any(|line| line != first)
                {
                    return Err(schema_err(format!(
                        "{}: ambiguous inherited line {item} from {}; declare an explicit override",
                        def.id,
                        origins.keys().copied().collect::<Vec<_>>().join(", ")
                    )));
                }
            }
            if matches!(def.family, MetricFamily::AllInCost | MetricFamily::CashCost) {
                self.cost_semantics(&def.id)?;
            }
        }
        Ok(())
    }

    /// Reads `registries/metrics.toml` under `workspace_root`.
    pub fn load_from_root(workspace_root: &Path) -> Result<Self, RegistryError> {
        let path = workspace_root.join("registries").join("metrics.toml");
        let text = fs::read_to_string(&path).map_err(|e| RegistryError::Io {
            path: path.display().to_string(),
            detail: e.to_string(),
        })?;
        Self::parse(&text)
    }

    /// The definition with this id.
    #[must_use]
    pub fn definition(&self, id: &str) -> Option<&MetricDefinition> {
        self.definitions.iter().find(|d| d.id == id)
    }

    /// Resolves each semantic field from its most-specific declarations. An ancestor reached through
    /// another branch cannot overwrite its descendant. Incomparable, differing declarations refuse;
    /// an explicit descendant override resolves them independently of parent and registry order.
    pub fn cost_semantics(&self, id: &str) -> Result<CostSemantics, RegistryError> {
        let definitions = self.definition_index();
        let selected = definitions
            .get(id)
            .ok_or_else(|| schema_err(format!("unregistered cost definition {id}")))?;
        if !matches!(
            selected.family,
            MetricFamily::AllInCost | MetricFamily::CashCost
        ) {
            return Err(schema_err(format!(
                "{id}: cost semantics require a cost definition"
            )));
        }
        let ancestry: BTreeMap<_, _> = Self::ancestry(&definitions, id)
            .into_iter()
            .map(|owner| (owner, Self::ancestry(&definitions, owner)))
            .collect();
        // The fields are public for inspection. Re-check edited caller-built registries rather
        // than letting duplicate ids, missing ancestors or cycles pick a treatment by accident.
        for owner in ancestry.keys() {
            if self.definitions.iter().filter(|d| d.id == *owner).count() != 1 {
                return Err(schema_err(format!(
                    "{id}: ambiguous cost definition {owner}"
                )));
            }
            let definition = definitions[owner];
            if !matches!(
                definition.family,
                MetricFamily::AllInCost | MetricFamily::CashCost
            ) || definition.unit != selected.unit
            {
                return Err(schema_err(format!(
                    "{id}: inherited cost definition {owner} has a different unit or family"
                )));
            }
            for parent in &definition.extends {
                let Some(parent_ancestry) = ancestry.get(parent.as_str()) else {
                    return Err(schema_err(format!("{owner}: unregistered parent {parent}")));
                };
                if parent_ancestry.contains(owner) {
                    return Err(schema_err(format!(
                        "{owner}: cyclic cost-definition inheritance"
                    )));
                }
            }
        }
        let required =
            |field: &str| schema_err(format!("{id}: missing declared or inherited {field}"));
        let byproduct_credit_location = Self::cost_field(
            id,
            "byproduct_credit_location",
            &definitions,
            &ancestry,
            |definition| definition.byproduct_credit_location,
        )?
        .ok_or_else(|| required("byproduct_credit_location"))?;
        let includes_inventory_adjustments = Self::cost_field(
            id,
            "includes_inventory_adjustments",
            &definitions,
            &ancestry,
            |definition| definition.includes_inventory_adjustments,
        )?
        .flatten();
        let per_oz_denominator = Self::cost_field(
            id,
            "per_oz_denominator",
            &definitions,
            &ancestry,
            |definition| definition.per_oz_denominator,
        )?
        .ok_or_else(|| required("per_oz_denominator"))?;
        if selected.credit_basis == CreditBasis::CoProduct
            && byproduct_credit_location != ByproductCreditLocation::Excluded
        {
            return Err(schema_err(format!(
                "{id}: co-product allocation requires byproduct_credit_location=excluded"
            )));
        }
        Ok(CostSemantics {
            byproduct_credit_location,
            includes_inventory_adjustments,
            per_oz_denominator,
        })
    }

    fn cost_field<T: Copy + Eq>(
        id: &str,
        field: &str,
        definitions: &BTreeMap<&str, &MetricDefinition>,
        ancestry: &BTreeMap<&str, BTreeSet<&str>>,
        read: impl Fn(&MetricDefinition) -> Option<T>,
    ) -> Result<Option<T>, RegistryError> {
        let declared: Vec<_> = ancestry
            .keys()
            .filter_map(|owner| read(definitions[owner]).map(|value| (*owner, value)))
            .collect();
        let mut effective = None;
        for (owner, value) in &declared {
            if declared
                .iter()
                .any(|(other, _)| other != owner && ancestry[other].contains(owner))
            {
                continue;
            }
            if effective.is_some_and(|previous| previous != *value) {
                return Err(schema_err(format!(
                    "{id}: ambiguous inherited {field}; declare an explicit override"
                )));
            }
            effective = Some(*value);
        }
        Ok(effective)
    }

    /// The explicit reserve-replacement rule for this definition, if registered.
    #[must_use]
    pub fn reserve_replacement(&self, id: &str) -> Option<&ReserveReplacementRule> {
        self.reserve_replacements
            .iter()
            .find(|rule| rule.definition == id)
    }

    /// The definition that replaces `id`, if one does: a Claim on `id` is then stale (`INV-013`).
    #[must_use]
    pub fn superseded_by(&self, id: &str) -> Option<&str> {
        self.definitions
            .iter()
            .find(|d| d.supersedes.as_deref() == Some(id))
            .map(|d| d.id.as_str())
    }

    fn definition_index(&self) -> BTreeMap<&str, &MetricDefinition> {
        self.definitions
            .iter()
            .map(|def| (def.id.as_str(), def))
            .collect()
    }

    fn ancestry<'a>(
        definitions: &BTreeMap<&'a str, &'a MetricDefinition>,
        id: &str,
    ) -> BTreeSet<&'a str> {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<_> = definitions.get(id).copied().into_iter().collect();
        while let Some(at) = stack.pop() {
            if seen.insert(at.id.as_str()) {
                stack.extend(
                    at.extends
                        .iter()
                        .filter_map(|parent| definitions.get(parent.as_str()).copied()),
                );
            }
        }
        seen
    }

    /// The most-specific declarations of each inherited item. An ancestor cannot overwrite its
    /// descendant, including when a second path reaches that ancestor through a diamond.
    fn line_origins<'a>(
        &'a self,
        id: &str,
        definitions: &BTreeMap<&'a str, &'a MetricDefinition>,
        ancestry: &mut BTreeMap<&'a str, BTreeSet<&'a str>>,
    ) -> BTreeMap<&'a str, BTreeMap<&'a str, &'a MetricLine>> {
        let mut items: BTreeMap<&str, BTreeMap<&str, &MetricLine>> = BTreeMap::new();
        for owner in Self::ancestry(definitions, id) {
            for line in self.lines.get(owner).into_iter().flatten() {
                items
                    .entry(line.item.as_str())
                    .or_default()
                    .insert(owner, line);
            }
        }
        for origins in items.values_mut() {
            // A local declaration dominates every inherited declaration. Equal declarations need
            // no graph comparison; each query reads the original declarations anew.
            let first = origins
                .first_key_value()
                .map(|(owner, line)| (*owner, *line));
            if origins.contains_key(id) {
                origins.retain(|owner, _| *owner == id);
            } else if let Some((owner, first)) = first
                && origins.values().all(|line| *line == first)
            {
                origins.retain(|candidate, _| *candidate == owner);
            } else {
                let mut maximal: BTreeMap<&str, &MetricLine> = BTreeMap::new();
                for (owner, line) in std::mem::take(origins) {
                    if maximal.keys().any(|other| ancestry[other].contains(owner)) {
                        continue;
                    }
                    let older = ancestry
                        .entry(owner)
                        .or_insert_with(|| Self::ancestry(definitions, owner));
                    maximal.retain(|other, _| !older.contains(other));
                    maximal.insert(owner, line);
                }
                *origins = maximal;
            }
        }
        items
    }

    /// Every line `id` counts, its parents' included, by item. Explicit descendant declarations win;
    /// parsing refuses incompatible declarations from incomparable parents, independently of order.
    #[must_use]
    pub fn lines_of(&self, id: &str) -> BTreeMap<&str, &MetricLine> {
        self.line_origins(id, &self.definition_index(), &mut BTreeMap::new())
            .into_iter()
            .filter_map(|(item, origins)| origins.into_values().next().map(|line| (item, line)))
            .collect()
    }

    /// Every item `id` leaves out, its parents' included. A line in the family wins over an exclusion.
    #[must_use]
    pub fn excluded_of(&self, id: &str) -> BTreeSet<&str> {
        let lines = self.lines_of(id);
        Self::ancestry(&self.definition_index(), id)
            .into_iter()
            .filter_map(|at| self.excluded.get(at))
            .flatten()
            .map(String::as_str)
            .filter(|item| !lines.contains_key(item))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGISTRY: &str = include_str!("../../../registries/metrics.toml");
    const AISC_2013: &str = "aisc@wgc-2013";
    const AISC_2018: &str = "aisc@wgc-2018";
    const AIC_2013: &str = "aic@wgc-2013";
    const AIC_2018: &str = "aic@wgc-2018";
    const RR_GOLD: &str = "reserve_replacement.gold_oz@barrick-fy2025";
    const RR_GEO: &str = "reserve_replacement.geo@barrick-2026-circular";
    const GEO: &str = "geo.reserve_deck@barrick-2026-circular";

    fn registry() -> MetricRegistry {
        MetricRegistry::parse(REGISTRY).expect("registry parses")
    }

    /// BD-060/061. The 2013 table has 17 AISC lines and 7 AIC additions (E853).
    /// The 2018 table has 18 AISC lines and 9 AIC additions (E875). Its combined credit
    /// line (k) admits two disjoint worksheet items, so the 2018 registry has 19 and 28 items.
    #[test]
    fn test_metric_definition_registry_check() {
        let reg = registry();
        assert_eq!(reg.lines_of(AISC_2013).len(), 17);
        assert_eq!(reg.lines_of(AIC_2013).len(), 24);
        let sustaining_2018 = reg.lines_of(AISC_2018);
        let all_2018 = reg.lines_of(AIC_2018);
        assert_eq!(sustaining_2018.len(), 19);
        assert_eq!(all_2018.len(), 28);
        assert_eq!(sustaining_2018["lease_payments"].letter, "s");
        assert_eq!(sustaining_2018["co_product_credits"].kind, LineKind::Credit);
        assert_eq!(sustaining_2018["co_product_credits"].letter, "k");
        let excluded_2018 = reg.excluded_of(AISC_2018);
        for (item, letter) in [
            ("growth_and_development_costs_not_current_operations", "u"),
            ("non_sustaining_leases", "cc"),
        ] {
            assert_eq!(all_2018[item].letter, letter);
            assert_eq!(all_2018[item].kind, LineKind::Cost);
            assert!(excluded_2018.contains(item));
            assert!(!sustaining_2018.contains_key(item));
        }
        let letters: String = {
            let mut l: Vec<&str> = reg
                .lines_of(AIC_2013)
                .values()
                .map(|l| l.letter.as_str())
                .collect();
            l.sort_unstable();
            l.concat()
        };
        assert_eq!(letters, "abcdefghijkmnopqrtuvwxyz");
        assert_eq!(
            reg.lines_of(AISC_2013)["by_product_credits"].kind,
            LineKind::Credit
        );
        for id in [
            "aisc.co_product@wgc-2018",
            "geo.reserve_deck@barrick-2026-circular",
            "reserve_replacement.gold_oz@barrick-fy2025",
            "reserve_replacement.geo@barrick-2026-circular",
        ] {
            assert!(reg.definition(id).is_some(), "{id}");
        }
        assert_eq!(reg.geo_decks.len(), 3);
        assert_eq!(reg.project_tests.len(), 1);
    }

    /// The 2013 note left finance leases out and FAQ 19 brings them in, so one item changes side between versions.
    #[test]
    fn test_a_line_in_a_later_version_overrides_an_earlier_exclusion() {
        let reg = registry();
        assert!(reg.excluded_of(AISC_2013).contains("lease_payments"));
        assert!(!reg.lines_of(AISC_2013).contains_key("lease_payments"));
        assert!(!reg.excluded_of(AISC_2018).contains("lease_payments"));
        assert!(reg.lines_of(AIC_2018).contains_key("lease_payments"));
        assert!(!reg.excluded_of(AIC_2018).contains("lease_payments"));
        assert!(reg.excluded_of(AIC_2018).contains("income_tax"));
    }

    fn inherited_cost_definition(id: &str, parents: &str) -> String {
        format!(
            "\n[[definition]]\nid = \"{id}\"\nfamily = \"all_in_cost\"\nunit = \"USD/oz\"\n\
             formula = \"invented arithmetic control\"\nsource = \"invented\"\nevidence = \"E1\"\n\
             extends = \"{parents}\"\n"
        )
    }

    fn inherited_cost_line(id: &str, kind: &str) -> String {
        format!(
            "\n[[line]]\ndefinition = \"{id}\"\nitem = \"on_site_mining_costs\"\n\
             letter = \"explicit override\"\nkind = \"{kind}\"\n"
        )
    }

    #[test]
    fn source_cost_semantics_keep_gold_copper_and_unknown_inventory_distinct() {
        let reg = registry();
        let wgc = CostSemantics {
            byproduct_credit_location: ByproductCreditLocation::SeparateLine,
            includes_inventory_adjustments: Some(true),
            per_oz_denominator: PerOzDenominator::Sold,
        };
        for id in [AISC_2013, AISC_2018, AIC_2013, AIC_2018] {
            assert_eq!(reg.cost_semantics(id).unwrap(), wgc);
        }
        assert_eq!(
            reg.cost_semantics("aisc.co_product@wgc-2018").unwrap(),
            CostSemantics {
                byproduct_credit_location: ByproductCreditLocation::Excluded,
                ..wgc
            }
        );
        assert_eq!(
            reg.cost_semantics("c1.copper@barrick-q2-2026").unwrap(),
            CostSemantics {
                includes_inventory_adjustments: None,
                ..wgc
            }
        );
        assert_eq!(
            reg.cost_semantics("aisc.copper@barrick-q2-2026").unwrap(),
            wgc
        );
        violation(reg.cost_semantics(GEO), "cost definition");
        violation(reg.cost_semantics("missing@1"), "unregistered");
        assert_eq!(
            ByproductCreditLocation::SeparateLine.as_str(),
            "separate_line"
        );
        assert_eq!(
            ByproductCreditLocation::InsideSellingCosts.as_str(),
            "inside_selling_costs"
        );
        assert_eq!(ByproductCreditLocation::Excluded.as_str(), "excluded");
        assert_eq!(PerOzDenominator::Produced.as_str(), "produced");
        assert_eq!(PerOzDenominator::Sold.as_str(), "sold");
    }

    #[test]
    fn co_product_allocation_basis_survives_inheritance_and_shared_ancestors() {
        let left = inherited_cost_definition("left@1", "aisc.co_product@wgc-2018");
        let right = inherited_cost_definition("right@1", AISC_2013);
        for parents in ["left@1 right@1", "right@1 left@1"] {
            for branches in [format!("{left}{right}"), format!("{right}{left}")] {
                let child = inherited_cost_definition("child@1", parents);
                let reg = with(&format!("{child}{branches}")).unwrap();
                for id in ["left@1", "child@1"] {
                    assert_eq!(
                        reg.definition(id).unwrap().credit_basis,
                        CreditBasis::CoProduct
                    );
                    assert_eq!(
                        reg.cost_semantics(id).unwrap().byproduct_credit_location,
                        ByproductCreditLocation::Excluded
                    );
                }
                assert_eq!(
                    reg.definition("right@1").unwrap().credit_basis,
                    CreditBasis::ByProduct
                );
            }
        }
        let override_basis = format!(
            "{}credit_basis = \"by_product\"\nbyproduct_credit_location = \"separate_line\"\n",
            inherited_cost_definition("child@1", "aisc.co_product@wgc-2018")
        );
        let reg = with(&override_basis).unwrap();
        assert_eq!(
            reg.definition("child@1").unwrap().credit_basis,
            CreditBasis::ByProduct
        );
        assert_eq!(
            reg.cost_semantics("child@1")
                .unwrap()
                .byproduct_credit_location,
            ByproductCreditLocation::SeparateLine
        );
    }

    #[test]
    fn incomparable_allocation_bases_require_an_explicit_descendant_choice() {
        let left = format!(
            "{}credit_basis = \"by_product\"\nbyproduct_credit_location = \"excluded\"\n",
            inherited_cost_definition("left@1", AISC_2013)
        );
        let right = format!(
            "{}credit_basis = \"co_product\"\nbyproduct_credit_location = \"excluded\"\n",
            inherited_cost_definition("right@1", AISC_2013)
        );
        for parents in ["left@1 right@1", "right@1 left@1"] {
            for branches in [format!("{left}{right}"), format!("{right}{left}")] {
                let child = inherited_cost_definition("child@1", parents);
                violation(
                    with(&format!("{child}{branches}")),
                    "ambiguous inherited credit_basis",
                );
                for (value, expected) in [
                    ("co_product", CreditBasis::CoProduct),
                    ("by_product", CreditBasis::ByProduct),
                ] {
                    let reg =
                        with(&format!("{child}credit_basis = \"{value}\"\n{branches}")).unwrap();
                    assert_eq!(reg.definition("child@1").unwrap().credit_basis, expected);
                }
                let same = right.replace(
                    "credit_basis = \"co_product\"",
                    "credit_basis = \"by_product\"",
                );
                let reg = with(&format!("{child}{left}{same}")).unwrap();
                assert_eq!(
                    reg.definition("child@1").unwrap().credit_basis,
                    CreditBasis::ByProduct
                );
            }
        }
    }

    #[test]
    fn semantic_overrides_survive_diamonds_without_upgrading_unknown_inventory() {
        let left = format!(
            "{}per_oz_denominator = \"produced\"\n\
             byproduct_credit_location = \"inside_selling_costs\"\n\
             includes_inventory_adjustments = \"undeclared\"\n",
            inherited_cost_definition("left@1", AISC_2013)
        );
        let right = inherited_cost_definition("right@1", AISC_2013);
        for parents in ["left@1 right@1", "right@1 left@1"] {
            for branches in [format!("{left}{right}"), format!("{right}{left}")] {
                let child = inherited_cost_definition("child@1", parents);
                let reg = with(&format!("{child}{branches}")).unwrap();
                assert_eq!(
                    reg.cost_semantics("child@1").unwrap(),
                    CostSemantics {
                        per_oz_denominator: PerOzDenominator::Produced,
                        byproduct_credit_location: ByproductCreditLocation::InsideSellingCosts,
                        includes_inventory_adjustments: None,
                    }
                );
                assert_eq!(
                    reg.cost_semantics("right@1").unwrap(),
                    reg.cost_semantics(AISC_2013).unwrap()
                );
            }
        }
        let missing_inventory = REGISTRY
            .lines()
            .filter(|line| !line.starts_with("includes_inventory_adjustments ="))
            .collect::<Vec<_>>()
            .join("\n");
        let reg = MetricRegistry::parse(&missing_inventory).unwrap();
        assert_eq!(
            reg.cost_semantics(AIC_2018)
                .unwrap()
                .includes_inventory_adjustments,
            None
        );
    }

    #[test]
    fn incomparable_semantic_conflicts_require_explicit_per_field_resolution() {
        for (field, left_value, right_value, override_value) in [
            ("per_oz_denominator", "produced", "sold", "produced"),
            (
                "byproduct_credit_location",
                "inside_selling_costs",
                "excluded",
                "separate_line",
            ),
            (
                "includes_inventory_adjustments",
                "false",
                "true",
                "undeclared",
            ),
            (
                "includes_inventory_adjustments",
                "undeclared",
                "true",
                "false",
            ),
        ] {
            let left = format!(
                "{}{field} = \"{left_value}\"\n",
                inherited_cost_definition("left@1", AISC_2013)
            );
            let right = format!(
                "{}{field} = \"{right_value}\"\n",
                inherited_cost_definition("right@1", AISC_2013)
            );
            for parents in ["left@1 right@1", "right@1 left@1"] {
                let child = inherited_cost_definition("child@1", parents);
                violation(
                    with(&format!("{child}{left}{right}")),
                    &format!("ambiguous inherited {field}"),
                );
                let overridden = format!("{child}{field} = \"{override_value}\"\n{left}{right}");
                let declared = with(&overridden).unwrap();
                let reversed = with(&format!(
                    "{child}{field} = \"{override_value}\"\n{right}{left}"
                ))
                .unwrap();
                assert_eq!(
                    declared.cost_semantics("child@1").unwrap(),
                    reversed.cost_semantics("child@1").unwrap()
                );
                let identical = right.replace(
                    &format!("{field} = \"{right_value}\""),
                    &format!("{field} = \"{left_value}\""),
                );
                assert!(with(&format!("{child}{left}{identical}")).is_ok());
            }
        }
    }

    #[test]
    fn cost_semantics_refuse_missing_malformed_and_non_cost_declarations() {
        for field in ["byproduct_credit_location", "per_oz_denominator"] {
            let missing = REGISTRY
                .lines()
                .filter(|line| !line.starts_with(field))
                .collect::<Vec<_>>()
                .join("\n");
            violation(MetricRegistry::parse(&missing), field);
        }
        let child = inherited_cost_definition("child@1", AISC_2013);
        for (field, value) in [
            ("byproduct_credit_location", "implicit"),
            ("per_oz_denominator", "sold_or_produced"),
            ("includes_inventory_adjustments", "unknown"),
        ] {
            violation(with(&format!("{child}{field} = \"{value}\"\n")), field);
            violation(with(&format!("{child}{field} = 1\n")), field);
        }
        violation(
            with(&format!("{ROW}per_oz_denominator = \"sold\"\n")),
            "cost definition",
        );
        violation(
            with(&format!("{ROW}byproduct_credit_location = \"excluded\"\n")),
            "cost definition",
        );
        violation(
            with(&format!("{ROW}includes_inventory_adjustments = \"true\"\n")),
            "cost definition",
        );
        violation(
            with(&format!(
                "{child}byproduct_credits_location = \"separate_line\"\n"
            )),
            "unknown key",
        );
        violation(
            with(&format!("{child}credit_basis = \"co_product\"\n")),
            "requires byproduct_credit_location=excluded",
        );
        let co_product = with(&format!(
            "{child}credit_basis = \"co_product\"\nbyproduct_credit_location = \"excluded\"\n"
        ))
        .unwrap();
        assert_eq!(
            co_product
                .cost_semantics("child@1")
                .unwrap()
                .byproduct_credit_location,
            ByproductCreditLocation::Excluded
        );
    }

    #[test]
    fn semantic_resolution_rechecks_caller_edited_registry_links() {
        let mut reg = registry();
        let original = reg.definition(AISC_2013).unwrap().clone();
        reg.definitions.push(original);
        violation(reg.cost_semantics(AISC_2018), "ambiguous cost definition");
        let mut reg = registry();
        reg.definitions
            .iter_mut()
            .find(|d| d.id == AISC_2018)
            .unwrap()
            .extends
            .push("missing@1".into());
        violation(reg.cost_semantics(AISC_2018), "unregistered parent");
        let mut reg = registry();
        reg.definitions
            .iter_mut()
            .find(|d| d.id == AISC_2013)
            .unwrap()
            .extends
            .push(AISC_2018.into());
        violation(
            reg.cost_semantics(AISC_2018),
            "cyclic cost-definition inheritance",
        );
    }

    #[test]
    fn descendant_line_overrides_survive_shared_ancestors_and_parent_order() {
        let left = inherited_cost_definition("left@1", AISC_2013);
        let right = inherited_cost_definition("right@1", AISC_2013);
        let adjustment = inherited_cost_line("left@1", "credit");
        for parents in ["left@1 right@1", "right@1 left@1"] {
            for branches in [format!("{left}{right}"), format!("{right}{left}")] {
                let child = inherited_cost_definition("child@1", parents);
                let reg = with(&format!("{child}{branches}{adjustment}")).unwrap();
                for id in ["left@1", "child@1"] {
                    let lines = reg.lines_of(id);
                    assert_eq!(lines["on_site_mining_costs"].kind, LineKind::Credit);
                    assert_eq!(lines["on_site_mining_costs"].letter, "explicit override");
                    assert_eq!(lines.len(), reg.lines_of(AISC_2013).len());
                }
                assert_eq!(
                    reg.lines_of("right@1")["on_site_mining_costs"].kind,
                    LineKind::Cost
                );
            }
        }
    }

    #[test]
    fn conflicting_incomparable_lines_need_an_explicit_descendant_override() {
        let branches = format!(
            "{}{}{}{}",
            inherited_cost_definition("left@1", AISC_2013),
            inherited_cost_definition("right@1", AISC_2013),
            inherited_cost_line("left@1", "credit"),
            inherited_cost_line("right@1", "deduction")
        );
        for parents in ["left@1 right@1", "right@1 left@1"] {
            let declarations = format!(
                "{}{}",
                inherited_cost_definition("child@1", parents),
                branches
            );
            violation(
                with(&declarations),
                "child@1: ambiguous inherited line on_site_mining_costs from left@1, right@1",
            );
            let explicit = with(&format!(
                "{declarations}{}",
                inherited_cost_line("child@1", "cost")
            ))
            .unwrap();
            assert_eq!(
                explicit.lines_of("child@1")["on_site_mining_costs"].kind,
                LineKind::Cost
            );
            let identical = with(&declarations.replace("\"deduction\"", "\"credit\"")).unwrap();
            assert_eq!(
                identical.lines_of("child@1")["on_site_mining_costs"].kind,
                LineKind::Credit
            );
        }
    }

    #[test]
    fn test_superseded_definitions_name_their_successor() {
        let reg = registry();
        assert_eq!(reg.superseded_by(AISC_2013), Some(AISC_2018));
        assert_eq!(reg.superseded_by(AIC_2013), Some(AIC_2018));
        assert_eq!(reg.superseded_by(AISC_2018), None);
    }

    #[test]
    fn reserve_replacement_rules_keep_metal_window_and_named_bases_distinct() {
        let reg = registry();
        assert_eq!(reg.reserve_replacements.len(), 2);
        let gold = reg.reserve_replacement(RR_GOLD).expect("gold rule");
        assert_eq!(gold.definition, RR_GOLD);
        assert_eq!(gold.metal, ReserveMetal::Gold);
        assert_eq!(gold.metal.as_str(), "gold");
        assert_eq!(gold.basis, "attributable_gold_ex_ad");
        assert_eq!(gold.geo_definition, None);
        let geo = reg.reserve_replacement(RR_GEO).expect("GEO rule");
        assert_eq!(geo.definition, RR_GEO);
        assert_eq!(geo.metal, ReserveMetal::GoldEquivalent);
        assert_eq!(geo.metal.as_str(), "gold_equivalent");
        assert_eq!(geo.basis, "attributable_geo_ex_ad");
        assert_eq!(geo.geo_definition.as_deref(), Some(GEO));
        assert_eq!(
            reg.definition(GEO).expect("GEO definition").family,
            MetricFamily::Geo
        );
        for rule in [gold, geo] {
            assert_eq!(rule.window_years, 3);
            assert_eq!(rule.amount_unit, "Moz");
            assert!(rule.excludes_acquisitions_divestments);
        }
        assert!(reg.reserve_replacement(AISC_2018).is_none());
        assert!(reg.reserve_replacement("missing@1").is_none());
    }

    #[test]
    fn copper_rules_keep_deductions_credits_sold_units_and_additions_distinct() {
        let reg = registry();
        let c1 = "c1.copper@barrick-q2-2026";
        let aisc = "aisc.copper@barrick-q2-2026";
        assert_eq!(reg.definition(c1).unwrap().family, MetricFamily::CashCost);
        assert_eq!(reg.definition(c1).unwrap().unit, "USD/lb");
        assert_eq!(reg.definition(aisc).unwrap().unit, "USD/lb");
        let lines = reg.lines_of(c1);
        assert_eq!(lines.len(), 6);
        assert_eq!(
            lines["depreciation_amortization_removed"].kind,
            LineKind::Deduction
        );
        assert_eq!(
            lines["royalties_removed_from_cost_of_sales"].kind,
            LineKind::Deduction
        );
        assert_eq!(
            lines["costs_allocated_to_by_products"].kind,
            LineKind::Credit
        );
        assert!(
            reg.excluded_of(c1)
                .contains("minesite_sustaining_capital_expenditures")
        );
        assert!(
            reg.lines_of(aisc)
                .contains_key("minesite_sustaining_capital_expenditures")
        );
        assert!(
            !reg.excluded_of(aisc)
                .contains("minesite_sustaining_capital_expenditures")
        );
        assert!(
            !reg.lines_of(aisc)
                .contains_key("inventory_write_down_added")
        );
        let mismatched = format!(
            "\n[[definition]]\nid = \"mixed@1\"\nfamily = \"all_in_cost\"\nunit = \"USD/oz\"\n\
             formula = \"invented\"\nsource = \"invented\"\nevidence = \"E107\"\nextends = \"{c1}\"\n"
        );
        violation(with(&mismatched), "different unit or family");
        violation(
            with(&mismatched.replace("USD/oz", "USD/tonne")),
            "cost unit",
        );
    }

    fn with(extra: &str) -> Result<MetricRegistry, RegistryError> {
        MetricRegistry::parse(&format!("{REGISTRY}\n{extra}"))
    }

    fn violation<T: std::fmt::Debug>(result: Result<T, RegistryError>, needle: &str) {
        match result {
            Err(RegistryError::SchemaViolation { detail, .. }) => {
                assert!(detail.contains(needle), "{detail}");
            }
            other => panic!("expected a schema violation on {needle}, got {other:?}"),
        }
    }

    const ROW: &str = "[[definition]]\nid = \"x@1\"\nfamily = \"geo\"\nunit = \"oz\"\nformula = \"f\"\n\
                       source = \"s\"\nevidence = \"E1\"\n";

    const RR_RULE: &str = "[[reserve_replacement]]\n\
        definition = \"x@1\"\n\
        metal = \"gold\"\n\
        window_years = 3\n\
        amount_unit = \"Moz\"\n\
        basis = \"synthetic_attributable_gold\"\n\
        excludes_acquisitions_divestments = \"true\"\n";

    fn reserve_definition() -> String {
        ROW.replace("family = \"geo\"", "family = \"reserve_replacement\"")
            .replace("unit = \"oz\"", "unit = \"percent\"")
    }

    fn with_reserve_rule(rule: &str) -> Result<MetricRegistry, RegistryError> {
        with(&format!("{}{rule}", reserve_definition()))
    }

    #[test]
    fn reserve_rules_are_optional_and_never_inferred_for_ad_hoc_definitions() {
        let reg = MetricRegistry::parse(&format!(
            "schema = \"{METRICS_SCHEMA}\"\n{}",
            reserve_definition()
        ))
        .expect("a definition does not invent a rule");
        assert_eq!(
            reg.definition("x@1").expect("definition").family,
            MetricFamily::ReserveReplacement
        );
        assert!(reg.reserve_replacements.is_empty());
        assert!(reg.reserve_replacement("x@1").is_none());
    }

    #[test]
    fn reserve_rules_preserve_explicit_units_window_boundaries_and_false() {
        for amount_unit in ["oz", "koz", "Moz"] {
            for window in [1, 100] {
                let row = RR_RULE
                    .replace(
                        "amount_unit = \"Moz\"",
                        &format!("amount_unit = \"{amount_unit}\""),
                    )
                    .replace("window_years = 3", &format!("window_years = {window}"))
                    .replace("= \"true\"", "= \"false\"");
                let reg = with_reserve_rule(&row).expect("valid explicit rule");
                let rule = reg.reserve_replacement("x@1").expect("rule");
                assert_eq!(rule.amount_unit, amount_unit);
                assert_eq!(rule.window_years, window);
                assert_eq!(rule.basis, "synthetic_attributable_gold");
                assert!(!rule.excludes_acquisitions_divestments);
            }
        }
    }

    #[test]
    fn reserve_rules_refuse_unknown_missing_mistyped_and_invalid_fields() {
        violation(
            with_reserve_rule(&format!("{RR_RULE}guess = \"yes\"\n")),
            "unknown key",
        );
        for key in [
            "definition",
            "metal",
            "window_years",
            "amount_unit",
            "basis",
            "excludes_acquisitions_divestments",
        ] {
            let missing = RR_RULE
                .lines()
                .filter(|line| !line.starts_with(key))
                .collect::<Vec<_>>()
                .join("\n");
            violation(with_reserve_rule(&missing), key);
            let mistyped = RR_RULE
                .lines()
                .map(|line| {
                    if line.starts_with(key) {
                        if key == "window_years" {
                            format!("{key} = \"3\"")
                        } else {
                            format!("{key} = 1")
                        }
                    } else {
                        line.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            violation(with_reserve_rule(&mistyped), key);
        }
        for window in [-1, 0, 101, 65_536, i64::MAX] {
            violation(
                with_reserve_rule(
                    &RR_RULE.replace("window_years = 3", &format!("window_years = {window}")),
                ),
                "window_years",
            );
        }
        for (from, to, needle) in [
            ("metal = \"gold\"", "metal = \"silver\"", "unknown metal"),
            (
                "amount_unit = \"Moz\"",
                "amount_unit = \"MOZ\"",
                "amount_unit",
            ),
            (
                "basis = \"synthetic_attributable_gold\"",
                "basis = \"   \"",
                "basis",
            ),
            (
                "= \"true\"",
                "= \"TRUE\"",
                "excludes_acquisitions_divestments",
            ),
        ] {
            violation(with_reserve_rule(&RR_RULE.replace(from, to)), needle);
        }
        assert!(with_reserve_rule(&RR_RULE.replace("= \"true\"", "= true")).is_err());
    }

    #[test]
    fn reserve_rules_refuse_duplicate_or_wrong_family_and_metal_links() {
        violation(
            with_reserve_rule(&format!("{RR_RULE}{RR_RULE}")),
            "duplicate reserve_replacement",
        );
        violation(
            with_reserve_rule(&RR_RULE.replace("\"x@1\"", "\"missing@1\"")),
            "unregistered definition",
        );
        violation(
            with_reserve_rule(&RR_RULE.replace("\"x@1\"", &format!("\"{AISC_2018}\""))),
            "reserve_replacement family",
        );
        violation(
            with_reserve_rule(&format!("{RR_RULE}geo_definition = \"{GEO}\"\n")),
            "gold forbids geo_definition",
        );
        let geo = RR_RULE.replace("metal = \"gold\"", "metal = \"gold_equivalent\"");
        violation(with_reserve_rule(&geo), "requires geo_definition");
        violation(
            with_reserve_rule(&format!("{geo}geo_definition = 1\n")),
            "geo_definition",
        );
        violation(
            with_reserve_rule(&format!("{geo}geo_definition = \"\"\n")),
            "geo_definition",
        );
        violation(
            with_reserve_rule(&format!("{geo}geo_definition = \"missing@1\"\n")),
            "unregistered geo_definition",
        );
        violation(
            with_reserve_rule(&format!("{geo}geo_definition = \"{AISC_2018}\"\n")),
            "must belong to the geo family",
        );
        let reg = with_reserve_rule(&format!("{geo}geo_definition = \"{GEO}\"\n"))
            .expect("registered GEO definition");
        assert_eq!(
            reg.reserve_replacement("x@1")
                .expect("rule")
                .geo_definition
                .as_deref(),
            Some(GEO)
        );
    }

    #[test]
    fn test_registry_refusals() {
        assert!(with(ROW).is_ok());
        assert!(matches!(
            with(&format!("{ROW}{ROW}")),
            Err(RegistryError::DuplicateId { .. })
        ));
        violation(MetricRegistry::parse(ROW), "schema must be");
        violation(with(&ROW.replace("x@1", "x")), "key@version");
        violation(with(&ROW.replace("E1", "e1")), "not an E id");
        violation(with(&ROW.replace("geo", "ratio")), "unknown family");
        violation(
            with(&format!("{ROW}extends = \"nope@1\"\n")),
            "unregistered parent",
        );
        violation(
            with(&format!("{ROW}supersedes = \"nope@1\"\n")),
            "unregistered parent",
        );
        violation(with(&format!("{ROW}extends = \"x@1\"\n")), "extends itself");
        violation(
            with("[[line]]\ndefinition = \"nope@1\"\nletter = \"a\"\nitem = \"i\"\n"),
            "unregistered definition",
        );
        violation(
            with(
                "[[line]]\ndefinition = \"aisc@wgc-2018\"\nletter = \"a\"\nitem = \"i\"\nkind = \"debit\"\n",
            ),
            "unknown kind",
        );
        violation(
            with(
                "[[line]]\ndefinition = \"aisc@wgc-2013\"\nletter = \"z\"\nitem = \"on_site_mining_costs\"\n",
            ),
            "twice",
        );
        violation(
            with("[[excluded]]\ndefinition = \"aisc@wgc-2013\"\nitem = \"on_site_mining_costs\"\n"),
            "both counted and excluded",
        );
        violation(with(&ROW.replace("\"geo\"", "\"all_in_cost\"")), "no lines");
    }
}
