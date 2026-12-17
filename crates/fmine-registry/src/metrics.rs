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

/// Where the selected cost definition accounts for by-product credits.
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

/// Whether the cost is divided by sales or production of the named metal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerOzDenominator {
    Sold,
    Produced,
}

impl PerOzDenominator {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sold => "sold",
            Self::Produced => "produced",
        }
    }
}

/// Declared numerator treatment for classified inventory adjustments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryTreatment {
    Included,
    Excluded,
    Undeclared,
}

impl InventoryTreatment {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Included => "included",
            Self::Excluded => "excluded",
            Self::Undeclared => "undeclared",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Cost,
    /// A signed inventory amount governed by the selected definition's inventory treatment.
    InventoryAdjustment,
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

impl MetricLine {
    /// DESIGN (BD-273): recognize the bundled WGC write-down without reclassifying legacy rules.
    #[must_use]
    pub fn is_inventory_adjustment(&self) -> bool {
        self.kind == LineKind::InventoryAdjustment
            || (self.kind == LineKind::Cost
                && self.item == "stockpile_and_product_inventory_write_down")
    }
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
    /// Effective allocation policy after resolving cost ancestry.
    pub credit_basis: CreditBasis,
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
    credit_locations: BTreeMap<String, ByproductCreditLocation>,
    cost_denominators: BTreeMap<String, PerOzDenominator>,
    inventory_treatments: BTreeMap<String, InventoryTreatment>,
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
    Ok(MetricDefinition {
        family,
        unit: text(row, "unit")?.to_string(),
        formula: text(row, "formula")?.to_string(),
        source: text(row, "source")?.to_string(),
        evidence,
        credit_basis,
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
    /// Parses the registry with explicit table and field names. Definitions are unique and have registered
    /// ancestors with no inheritance cycles. Each line or exclusion belongs to a definition and cannot be both
    /// counted and excluded there. Reserve-replacement rules also check their family, metal, window, units and GEO link.
    pub fn parse(toml: &str) -> Result<Self, RegistryError> {
        let doc = parse_subset(toml).map_err(|e| schema_err(e.to_string()))?;
        Fields {
            fields: &doc.top,
            line: 0,
            what: "the metric registry header".to_string(),
        }
        .only(&["schema"])
        .map_err(|e| schema_err(e.to_string()))?;
        match doc.top_get("schema").map(|f| &f.value) {
            Some(TomlValue::Str(s)) if s == METRICS_SCHEMA => {}
            _ => return Err(schema_err(format!("schema must be {METRICS_SCHEMA}"))),
        }
        for row in &doc.rows {
            let allowed: &[&str] = match row.table.as_str() {
                "definition" => &[
                    "id",
                    "family",
                    "unit",
                    "formula",
                    "source",
                    "evidence",
                    "credit_basis",
                    "byproduct_credit_location",
                    "per_oz_denominator",
                    "includes_inventory_adjustments",
                    "extends",
                    "supersedes",
                ],
                "line" => &["definition", "letter", "item", "kind"],
                "excluded" => &["definition", "item"],
                "project_test" => &[
                    "definition",
                    "material_uplift_percent",
                    "net_cash_months",
                    "extension_months",
                    "ore_phase_years",
                    "evidence",
                ],
                "geo_deck" => &["definition", "year", "gold_usd_per_oz", "copper_usd_per_lb"],
                "reserve_replacement" => &[
                    "definition",
                    "metal",
                    "window_years",
                    "amount_unit",
                    "basis",
                    "excludes_acquisitions_divestments",
                    "geo_definition",
                ],
                _ => {
                    return Err(schema_err(format!(
                        "line {}: unknown metric table [[{}]]",
                        row.line, row.table
                    )));
                }
            };
            Fields::of_row(row)
                .only(allowed)
                .map_err(|e| schema_err(e.to_string()))?;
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
            for key in [
                "byproduct_credit_location",
                "per_oz_denominator",
                "includes_inventory_adjustments",
            ] {
                if row.get(key).is_none() {
                    continue;
                }
                if !matches!(def.family, MetricFamily::AllInCost | MetricFamily::CashCost) {
                    return Err(schema_err(format!(
                        "{}: {key} requires a cost definition",
                        def.id
                    )));
                }
                match (key, text(row, key)?) {
                    ("byproduct_credit_location", value) => {
                        let location = match value {
                            "separate_line" => ByproductCreditLocation::SeparateLine,
                            "inside_selling_costs" => ByproductCreditLocation::InsideSellingCosts,
                            "excluded" => ByproductCreditLocation::Excluded,
                            _ => {
                                return Err(schema_err(format!(
                                    "{}: unknown {key} {value}",
                                    def.id
                                )));
                            }
                        };
                        reg.credit_locations.insert(def.id.clone(), location);
                    }
                    ("per_oz_denominator", "sold") => {
                        reg.cost_denominators
                            .insert(def.id.clone(), PerOzDenominator::Sold);
                    }
                    ("per_oz_denominator", "produced") => {
                        reg.cost_denominators
                            .insert(def.id.clone(), PerOzDenominator::Produced);
                    }
                    ("includes_inventory_adjustments", value) => {
                        let treatment = match value {
                            "true" => InventoryTreatment::Included,
                            "false" => InventoryTreatment::Excluded,
                            "undeclared" => InventoryTreatment::Undeclared,
                            _ => {
                                return Err(schema_err(format!(
                                    "{}: unknown {key} {value}",
                                    def.id
                                )));
                            }
                        };
                        reg.inventory_treatments.insert(def.id.clone(), treatment);
                    }
                    (_, value) => {
                        return Err(schema_err(format!("{}: unknown {key} {value}", def.id)));
                    }
                }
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
                    "inventory_adjustment" => LineKind::InventoryAdjustment,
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
            let definition = known(row, "definition")?;
            if kind == LineKind::InventoryAdjustment
                && !reg.definition(&definition).is_some_and(|def| {
                    matches!(def.family, MetricFamily::AllInCost | MetricFamily::CashCost)
                })
            {
                return Err(schema_err(format!(
                    "line {}: inventory_adjustment requires a cost definition",
                    row.line
                )));
            }
            reg.lines.entry(definition).or_default().push(MetricLine {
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
        reg.check_links(&ids)?;
        // DESIGN (BD-273). The default applies only after checking every explicit ancestor.
        // A silent intermediate definition cannot override a co-product policy.
        let credit_bases = reg
            .definitions
            .iter()
            .map(|def| {
                if matches!(def.family, MetricFamily::AllInCost | MetricFamily::CashCost) {
                    reg.inherited_cost_setting(&def.id, "credit_basis", &declared_credit_bases)
                        .map(|basis| basis.unwrap_or(CreditBasis::ByProduct))
                } else {
                    Ok(def.credit_basis)
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        for (definition, basis) in reg.definitions.iter_mut().zip(credit_bases) {
            definition.credit_basis = basis;
        }
        if !reg.credit_locations.is_empty()
            || !reg.cost_denominators.is_empty()
            || !reg.inventory_treatments.is_empty()
        {
            for definition in &reg.definitions {
                reg.byproduct_credit_location(&definition.id)?;
                reg.cost_denominator(&definition.id)?;
                reg.inventory_treatment(&definition.id)?;
            }
        }
        Ok(reg)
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
        }
        let mut ancestry = BTreeMap::new();
        for def in &self.definitions {
            let items = self.line_origins(&def.id, &definitions, &mut ancestry);
            if matches!(def.family, MetricFamily::AllInCost | MetricFamily::CashCost) {
                if items.is_empty() {
                    return Err(schema_err(format!(
                        "{}: a cost definition with no lines after exclusions",
                        def.id
                    )));
                }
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
            for (item, origins) in items {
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

    /// Resolve the most-specific explicit credit locations under the selected definition.
    /// A legacy definition with no applicable declaration returns `None`.
    pub fn byproduct_credit_location(
        &self,
        id: &str,
    ) -> Result<Option<ByproductCreditLocation>, RegistryError> {
        let Some(definition) = self.definition(id) else {
            return Err(schema_err(format!("unregistered definition {id}")));
        };
        let location =
            self.inherited_cost_setting(id, "byproduct_credit_location", &self.credit_locations)?;
        if definition.credit_basis == CreditBasis::CoProduct
            && location.is_some_and(|value| value != ByproductCreditLocation::Excluded)
        {
            return Err(schema_err(format!(
                "{id}: co-product allocation requires byproduct_credit_location=excluded"
            )));
        }
        Ok(location)
    }

    /// Resolve the declared quantity basis. Absence preserves the legacy sold basis.
    pub fn cost_denominator(&self, id: &str) -> Result<Option<PerOzDenominator>, RegistryError> {
        if self.definition(id).is_none() {
            return Err(schema_err(format!("unregistered definition {id}")));
        }
        self.inherited_cost_setting(id, "per_oz_denominator", &self.cost_denominators)
    }

    /// The basis explicitly declared at exactly this definition, before inheritance.
    #[must_use]
    pub fn declared_cost_denominator(&self, id: &str) -> Option<PerOzDenominator> {
        self.cost_denominators.get(id).copied()
    }

    /// Resolve inventory treatment. An explicit undeclared value shadows inherited settings.
    pub fn inventory_treatment(
        &self,
        id: &str,
    ) -> Result<Option<InventoryTreatment>, RegistryError> {
        if self.definition(id).is_none() {
            return Err(schema_err(format!("unregistered definition {id}")));
        }
        self.inherited_cost_setting(
            id,
            "includes_inventory_adjustments",
            &self.inventory_treatments,
        )
    }

    /// The inventory treatment declared on this definition before inheritance.
    #[must_use]
    pub fn declared_inventory_treatment(&self, id: &str) -> Option<InventoryTreatment> {
        self.inventory_treatments.get(id).copied()
    }

    fn inherited_cost_setting<T: Copy + Eq>(
        &self,
        id: &str,
        key: &str,
        settings: &BTreeMap<String, T>,
    ) -> Result<Option<T>, RegistryError> {
        if settings.is_empty() {
            return Ok(None);
        }
        let definitions = self.definition_index();
        let declarations: Vec<_> = Self::ancestry(&definitions, id)
            .into_iter()
            .filter_map(|owner| settings.get(owner).map(|&value| (owner, value)))
            .collect();
        let mut shadowed = BTreeSet::new();
        for &(owner, _) in &declarations {
            shadowed.extend(
                Self::ancestry(&definitions, owner)
                    .into_iter()
                    .filter(|ancestor| *ancestor != owner),
            );
        }
        let mut locations = declarations
            .into_iter()
            .filter_map(|(owner, value)| (!shadowed.contains(owner)).then_some(value));
        let location = locations.next();
        if locations.any(|other| Some(other) != location) {
            return Err(schema_err(format!(
                "{id}: conflicting inherited {key} declarations; select one explicitly"
            )));
        }
        Ok(location)
    }

    /// The credit location as declared at exactly this definition, before inheritance.
    #[must_use]
    pub fn declared_byproduct_credit_location(&self, id: &str) -> Option<ByproductCreditLocation> {
        self.credit_locations.get(id).copied()
    }

    /// The most-specific included declarations, after removing lines excluded by their descendants.
    /// A second path to an ancestor cannot restore a line. A line from an incomparable definition
    /// survives an exclusion in the other branch, including the bundled WGC AIC combinations.
    fn line_origins<'a>(
        &'a self,
        id: &str,
        definitions: &BTreeMap<&'a str, &'a MetricDefinition>,
        ancestry: &mut BTreeMap<&'a str, BTreeSet<&'a str>>,
    ) -> BTreeMap<&'a str, BTreeMap<&'a str, &'a MetricLine>> {
        let mut items: BTreeMap<&str, BTreeMap<&str, &MetricLine>> = BTreeMap::new();
        let owners = Self::ancestry(definitions, id);
        for &owner in &owners {
            for line in self.lines.get(owner).into_iter().flatten() {
                items
                    .entry(line.item.as_str())
                    .or_default()
                    .insert(owner, line);
            }
        }
        for owner in owners {
            for item in self.excluded.get(owner).into_iter().flatten() {
                if let Some(origins) = items.get_mut(item.as_str()) {
                    let older = ancestry
                        .entry(owner)
                        .or_insert_with(|| Self::ancestry(definitions, owner));
                    origins.retain(|candidate, _| !older.contains(candidate));
                }
            }
        }
        items.retain(|_, origins| !origins.is_empty());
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

    /// Every declared exclusion with no surviving included line under `id`.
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
    fn credit_basis_follows_explicit_ancestry_and_refuses_conflicting_branches() {
        let parent = "aisc.co_product@wgc-2018";
        let bridge = inherited_cost_definition("bridge@1", parent);
        let byproduct = format!(
            "{}credit_basis = \"by_product\"\n",
            inherited_cost_definition("byproduct@1", AISC_2018)
        );
        for parents in ["bridge@1 aisc@wgc-2018", "aisc@wgc-2018 bridge@1"] {
            let child = inherited_cost_definition("child@1", parents);
            let reg = with(&format!("{child}{bridge}")).unwrap();
            assert_eq!(
                reg.definition("child@1").unwrap().credit_basis,
                CreditBasis::CoProduct
            );
            assert_eq!(
                reg.definition(AISC_2018).unwrap().credit_basis,
                CreditBasis::ByProduct
            );
        }
        for parents in ["bridge@1 byproduct@1", "byproduct@1 bridge@1"] {
            let child = inherited_cost_definition("child@1", parents);
            violation(
                with(&format!("{child}{bridge}{byproduct}")),
                "child@1: conflicting inherited credit_basis",
            );
            let reg = with(&format!(
                "{child}credit_basis = \"by_product\"\n{bridge}{byproduct}"
            ))
            .unwrap();
            assert_eq!(
                reg.definition("child@1").unwrap().credit_basis,
                CreditBasis::ByProduct
            );
            assert_eq!(
                reg.definition(parent).unwrap().credit_basis,
                CreditBasis::CoProduct
            );
        }
        let incoherent = format!(
            "{}byproduct_credit_location = \"separate_line\"\n",
            inherited_cost_definition("incoherent@1", parent)
        );
        violation(
            with(&incoherent),
            "incoherent@1: co-product allocation requires byproduct_credit_location=excluded",
        );
    }

    #[test]
    fn credit_location_uses_most_specific_declaration_and_refuses_ambiguity() {
        let parent = format!(
            "{}byproduct_credit_location = \"inside_selling_costs\"\n",
            inherited_cost_definition("embedded@1", AISC_2018)
        );
        let override_ = format!(
            "{}byproduct_credit_location = \"excluded\"\n",
            inherited_cost_definition("excluded@1", "embedded@1")
        );
        let other = format!(
            "{}byproduct_credit_location = \"separate_line\"\n",
            inherited_cost_definition("separate@1", AISC_2018)
        );
        for parents in ["embedded@1 excluded@1", "excluded@1 embedded@1"] {
            let child = inherited_cost_definition("child@1", parents);
            let reg = with(&format!("{parent}{override_}{child}")).unwrap();
            assert_eq!(reg.byproduct_credit_location(AISC_2018).unwrap(), None);
            assert_eq!(
                reg.byproduct_credit_location("child@1").unwrap(),
                Some(ByproductCreditLocation::Excluded)
            );
        }
        let ambiguous = inherited_cost_definition("ambiguous@1", "embedded@1 separate@1");
        violation(
            with(&format!("{parent}{other}{ambiguous}")),
            "ambiguous@1: conflicting inherited byproduct_credit_location",
        );
        let explicit = format!("{ambiguous}byproduct_credit_location = \"excluded\"\n");
        assert!(with(&format!("{parent}{other}{explicit}")).is_ok());
        let bad_coproduct = format!(
            "{}credit_basis = \"co_product\"\n",
            inherited_cost_definition("allocated@1", "embedded@1")
        );
        violation(
            with(&format!("{parent}{bad_coproduct}")),
            "allocated@1: co-product allocation requires byproduct_credit_location=excluded",
        );
    }

    #[test]
    fn denominator_uses_inheritance_and_refuses_conflicting_bases() {
        let produced = format!(
            "{}per_oz_denominator = \"produced\"\n",
            inherited_cost_definition("produced@1", AISC_2018)
        );
        let sold = format!(
            "{}per_oz_denominator = \"sold\"\n",
            inherited_cost_definition("sold@1", AISC_2018)
        );
        let child = inherited_cost_definition("child@1", "produced@1");
        let reg = with(&format!("{produced}{sold}{child}")).unwrap();
        assert_eq!(reg.cost_denominator(AISC_2018).unwrap(), None);
        assert_eq!(
            reg.cost_denominator("child@1").unwrap(),
            Some(PerOzDenominator::Produced)
        );
        assert_eq!(reg.declared_cost_denominator("child@1"), None);
        for parents in ["produced@1 sold@1", "sold@1 produced@1"] {
            let child = inherited_cost_definition("child@1", parents);
            violation(
                with(&format!("{produced}{sold}{child}")),
                "child@1: conflicting inherited per_oz_denominator",
            );
            let overridden = format!("{child}per_oz_denominator = \"sold\"\n");
            assert_eq!(
                with(&format!("{produced}{sold}{overridden}"))
                    .unwrap()
                    .cost_denominator("child@1")
                    .unwrap(),
                Some(PerOzDenominator::Sold)
            );
        }
        violation(
            with(&produced.replace("\"produced\"\n", "\"tons\"\n")),
            "unknown per_oz_denominator tons",
        );
    }

    #[test]
    fn inventory_treatment_preserves_an_explicit_unknown_and_refuses_conflicts() {
        let known = format!(
            "{}includes_inventory_adjustments = \"true\"\n",
            inherited_cost_definition("with-inventory@1", AISC_2018)
        );
        let unknown = format!(
            "{}includes_inventory_adjustments = \"undeclared\"\n",
            inherited_cost_definition("unknown-inventory@1", "with-inventory@1")
        );
        let without = format!(
            "{}includes_inventory_adjustments = \"false\"\n",
            inherited_cost_definition("without-inventory@1", AISC_2018)
        );
        let inherited =
            inherited_cost_definition("child@1", "with-inventory@1 unknown-inventory@1");
        let reg = with(&format!("{known}{unknown}{without}{inherited}")).unwrap();
        assert_eq!(reg.inventory_treatment(AISC_2018).unwrap(), None);
        assert_eq!(
            reg.inventory_treatment("child@1").unwrap(),
            Some(InventoryTreatment::Undeclared)
        );
        let ambiguous =
            inherited_cost_definition("child@1", "with-inventory@1 without-inventory@1");
        violation(
            with(&format!("{known}{without}{ambiguous}")),
            "child@1: conflicting inherited includes_inventory_adjustments",
        );
        violation(
            with(&without.replace("\"false\"\n", "\"assumed\"\n")),
            "unknown includes_inventory_adjustments assumed",
        );
    }

    #[test]
    fn a_cost_definition_cannot_exclude_its_last_line() {
        let parent = inherited_cost_definition("single-line@1", "").replace("extends = \"\"\n", "");
        let child = inherited_cost_definition("no-lines@1", "single-line@1");
        let line = inherited_cost_line("single-line@1", "cost");
        let exclusion =
            "\n[[excluded]]\ndefinition = \"no-lines@1\"\nitem = \"on_site_mining_costs\"\n";
        violation(
            with(&format!("{parent}{child}{line}{exclusion}")),
            "no-lines@1: a cost definition with no lines after exclusions",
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
    fn gold_reconciliation_keeps_the_two_non_controlling_interests_separate() {
        let reg = registry();
        let tcc = "tcc.gold@barrick-q2-2026";
        let aisc = "aisc.gold@barrick-q2-2026";
        assert_eq!(reg.definition(tcc).unwrap().family, MetricFamily::CashCost);
        assert_eq!(reg.definition(aisc).unwrap().unit, "USD/oz");
        let cash = reg.lines_of(tcc);
        let all = reg.lines_of(aisc);
        assert_eq!((cash.len(), all.len()), (5, 11));
        assert_eq!(
            cash["costs_allocated_to_by_products"].kind,
            LineKind::Credit
        );
        assert_eq!(
            cash["other_gold_cash_cost_adjustments"].kind,
            LineKind::Cost
        );
        let operating = "operating_non_controlling_interests";
        let sustaining = "sustaining_non_controlling_interests";
        assert_eq!(cash[operating].kind, LineKind::Deduction);
        assert_eq!(all[operating].kind, LineKind::Deduction);
        assert_eq!(all[sustaining].kind, LineKind::Deduction);
        assert!(reg.excluded_of(tcc).contains(sustaining));
        assert_eq!(reg.excluded_of(tcc).len(), 6);
        assert!(reg.excluded_of(aisc).is_empty());
        assert!(!cash.contains_key("royalties_removed_from_cost_of_sales"));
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

    fn violation(result: Result<MetricRegistry, RegistryError>, needle: &str) {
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
