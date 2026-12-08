//! Cited numbers (bd-sjrh.1, BD-329.S1, part 3): each instance record carries the cells its state was computed
//! from and the numbers derived from them.
//!
//! - **Extracted:** `{"v","at","sha256"}`, where `at` is `file:sheet!cell` and `sha256` is that file's digest. A
//!   cell that is not a whole number gives `token`, `blank` or `unrounded` in place of `v`.
//! - **Derived:** `{"v","rule","rules_version","in"}`. `rule` is one of [`RULES`] at [`RULES_VERSION`], and `in`
//!   lists the workbook cells or the cited report counts it was computed from.
//! - **Record count:** `{"v","rule","rules_version","of"}` selects reported identities, group members or diagnostics.
//! - **Workbook census:** the same count shape selects `file:<name>@<sha256>` or the declared `sources`.
//!
//! The payload is not in the state root; nothing here moves it.

use crate::aisc::{
    AiscClaimIndex, Calc, IdentityInstance, Operand, OperandRole, OperandValue, implied_rate_text,
};
use crate::{LoadedSource, js};

mod output;
mod stream;
mod validation;
mod workbooks;
pub use output::{MAX_CITATION_JSON_BYTES, uncited};
pub use stream::{
    MAX_CITATION_NDJSON_LINE_BYTES, StreamCitationAudit, audit_citations_ndjson_reader,
};
pub use validation::{CitationFinding, report_findings, validate_report};
pub(crate) use validation::{Sources, resolve};
pub use workbooks::{WorkbookCitationAudit, audit_workbook_citations};

/// The version of the derivation rules below. A change to any rule's arithmetic bumps it.
pub const RULES_VERSION: &str = "m0-ledger/1";

/// Sum of a footing's summand lines (a placeholder counts zero).
pub const COMPONENT_SUM: &str = "aisc.footing.component_sum";
/// A footing's printed total minus its component sum.
pub const RESIDUAL: &str = "aisc.footing.residual";
/// A bound of 1000·N/Q over N ± k/2 and Q ± 1/2, at three places, rounded outward.
pub const RATE_INTERVAL: &str = "aisc.rate_interval";
/// How many of the listed cells hold a number.
pub const COUNT: &str = "ledger.count";

/// The registered identity and descriptive consistency rules.
pub const RULES: [&str; 9] = [
    COMPONENT_SUM,
    RESIDUAL,
    RATE_INTERVAL,
    COUNT,
    INSTANCE_COUNT,
    REPORT_COUNT,
    CONSISTENCY_RATE,
    CONSISTENCY_CP95_LO,
    CONSISTENCY_CP95_HI,
];

/// Versions accepted for descriptive LMDI/additive waterfall derivations (`waterfall.rs`).
pub const WATERFALL_RULES_VERSIONS: [&str; 2] = ["m0-waterfall/1", "m0-tcc-waterfall/1"];

/// Registered waterfall bar rules whose derived objects also carry an ordered `[lo, hi]` `interval`.
pub(super) const WATERFALL_BAR_RULES: [&str; 10] = [
    "waterfall.lmdi.cost",
    "waterfall.lmdi.tonnes",
    "waterfall.lmdi.grade",
    "waterfall.lmdi.recovery",
    "waterfall.lmdi.balance",
    "waterfall.lmdi.sales_timing",
    "waterfall.additive.line",
    "waterfall.additive.volume",
    "copper.waterfall.additive.line",
    "copper.waterfall.additive.sold_volume",
];

/// All registered waterfall derivation rules paired strictly with [`WATERFALL_RULES_VERSIONS`].
pub const WATERFALL_RULES: [&str; 12] = [
    "waterfall.lmdi.cost",
    "waterfall.lmdi.tonnes",
    "waterfall.lmdi.grade",
    "waterfall.lmdi.recovery",
    "waterfall.lmdi.balance",
    "waterfall.lmdi.sales_timing",
    "waterfall.additive.line",
    "waterfall.additive.volume",
    "waterfall.rate_reconciliation",
    "waterfall.closure",
    "copper.waterfall.additive.line",
    "copper.waterfall.additive.sold_volume",
];

/// Number of saved identity records selected by family, state or a canonical group member list.
pub const INSTANCE_COUNT: &str = "ledger.instance_count";

/// Number of reported rows in a named diagnostic population.
pub const REPORT_COUNT: &str = "report.record_count";

// DESIGN (BD-329.S1). These rules are replayed only inside the cited consistency projection,
// where both input counts are recalculated from the corresponding record populations.
pub(super) const CONSISTENCY_RATE: &str = "consistency.state_rate";
pub(super) const CONSISTENCY_CP95_LO: &str = "consistency.cp95_lower";
pub(super) const CONSISTENCY_CP95_HI: &str = "consistency.cp95_upper";

pub(super) const ONE_CELL_STATES: [&str; 3] = ["pass", "fail", "refused"];
pub(super) const HIDDEN_COUNTS: [(&str, &str); 4] = [
    ("aisc_tables", "tables"),
    ("instances", "records"),
    ("unregistered_headers", "unregistered_header_records"),
    ("table_refusals", "table_refusal_records"),
];

pub(crate) const ALTERNATE_FOOTING_RECORDS: &str =
    "instances[alternate_consistent=true,kind=footing]";
pub(crate) const ALTERNATE_RATE_RECORDS: &str =
    "instances[alternate_consistent=true,kind=rate,state=i]";
pub(crate) const RELAXED_RECORDS: &str = "instances[relaxation_only=true]";

pub(crate) const IDENTITY_GROUPS: [(&str, &str); 2] = [("refused", "v"), ("not_published", "np")];

pub(crate) fn identity_group_selector(section: &str, index: usize) -> String {
    format!("identity_ledger.{section}[{index}].instances")
}

pub(super) const WORKBOOK_COUNT: &str = "registry.workbook_count";

pub(super) struct WorkbookCount {
    pub field: &'static str,
    pub rule: &'static str,
    pub value: fn(&LoadedSource) -> u64,
    pub summed: bool,
}

macro_rules! census_count {
    ($field:ident, $summed:literal) => {
        WorkbookCount {
            field: stringify!($field),
            rule: concat!("io.census.", stringify!($field)),
            value: |s| s.census.$field as u64,
            summed: $summed,
        }
    };
}

pub(super) const BYTES: WorkbookCount = WorkbookCount {
    field: "bytes",
    rule: "registry.bytes",
    value: |s| s.bytes,
    summed: false,
};

pub(super) const WORKBOOK_COUNTS: [WorkbookCount; 7] = [
    BYTES,
    census_count!(visible_sheets, true),
    census_count!(hidden_sheets, false),
    census_count!(numeric_cells, true),
    census_count!(placeholder_cells, true),
    census_count!(formula_error_cells, true),
    census_count!(text_cells, true),
];

pub(super) fn file_selector(file: &str, sha256: &str) -> String {
    format!("file:{file}@{sha256}")
}

fn split_file_selector(selector: &str) -> Option<(&str, &str)> {
    selector.strip_prefix("file:")?.rsplit_once('@')
}

pub(super) fn count_json(v: u64, rule: &str, of: &str) -> String {
    format!(
        "{{\"v\":{v},\"rule\":{},\"rules_version\":{},\"of\":{}}}",
        js(rule),
        js(RULES_VERSION),
        js(of)
    )
}

/// One cited number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cited {
    /// A value read from a cell.
    Extracted {
        v: OperandValue,
        at: String,
        sha256: String,
    },
    /// A value computed by a registered rule. `v` is JSON number text.
    Derived {
        v: String,
        rule: &'static str,
        inputs: Vec<String>,
    },
    /// A count of visible identity instances under a registered selector.
    InstanceCount { v: usize, of: String },
}

impl Cited {
    #[must_use]
    pub fn to_json(&self) -> String {
        match self {
            Self::Extracted { v, at, sha256 } => {
                format!(
                    "{{{},\"at\":{},\"sha256\":{}}}",
                    value_json(v),
                    js(at),
                    js(sha256)
                )
            }
            Self::Derived { v, rule, inputs } => {
                let inputs: Vec<String> = inputs.iter().map(|c| js(c)).collect();
                format!(
                    "{{\"v\":{v},\"rule\":{},\"rules_version\":{},\"in\":[{}]}}",
                    js(rule),
                    js(RULES_VERSION),
                    inputs.join(",")
                )
            }
            Self::InstanceCount { v, of } => count_json(*v as u64, INSTANCE_COUNT, of),
        }
    }
}

/// `file:sheet!cell`.
#[must_use]
pub fn locator(o: &Operand) -> String {
    format!("{}:{}!{}", o.file, o.sheet, o.cell)
}

/// DESIGN (bd-504e): Excel sheet names exclude `:`. A registered filename may contain it.
#[must_use]
pub fn split_workbook_locator(at: &str) -> Option<(&str, &str, &str)> {
    let (sheet_path, cell) = at.rsplit_once('!')?;
    let (file, sheet) = sheet_path.rsplit_once(':')?;
    (!file.is_empty() && !sheet.is_empty()).then_some((file, sheet, cell))
}

/// An operand as an extracted citation. `sha_of` gives a loaded file's sha256.
#[must_use]
pub fn extracted(o: &Operand, sha_of: &dyn Fn(&str) -> String) -> Cited {
    Cited::Extracted {
        v: o.value.clone(),
        at: locator(o),
        sha256: sha_of(&o.file),
    }
}

/// The numbers derived for an instance, by name: `component_sum` and `residual` for a footing; `k`, `range_lo`
/// and `range_hi` for a rate. None when the state was decided before any arithmetic.
#[must_use]
pub fn derived(i: &IdentityInstance) -> Vec<(&'static str, Cited)> {
    let cells = |roles: &[OperandRole]| -> Vec<String> {
        i.operands
            .iter()
            .filter(|o| roles.contains(&o.role))
            .map(locator)
            .collect()
    };
    let d = |v: String, rule: &'static str, inputs: Vec<String>| Cited::Derived { v, rule, inputs };
    match i.calc {
        Calc::Footing {
            printed,
            component_sum,
            ..
        } => vec![
            (
                "component_sum",
                d(
                    component_sum.to_string(),
                    COMPONENT_SUM,
                    cells(&[OperandRole::Line]),
                ),
            ),
            (
                "residual",
                d(
                    (printed - component_sum).to_string(),
                    RESIDUAL,
                    cells(&[OperandRole::Total, OperandRole::Line]),
                ),
            ),
        ],
        Calc::Rate(m) => {
            // k counts the numerator's lines: block 1 (and block 2 for AISC), or the cost-of-sales row itself.
            let counted = cells(&[OperandRole::Counted]);
            let k_in = if counted.is_empty() {
                cells(&[OperandRole::Numerator])
            } else {
                counted
            };
            let mut range_in = cells(&[OperandRole::Numerator, OperandRole::Ounces]);
            range_in.extend(
                k_in.iter()
                    .filter(|c| !range_in.contains(c))
                    .cloned()
                    .collect::<Vec<_>>(),
            );
            let range = implied_rate_text(m.n, m.k, m.q);
            let (lo, hi) = range
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split_once(", ")
                .unwrap_or_default();
            vec![
                ("k", d(m.k.to_string(), COUNT, k_in)),
                (
                    "range_lo",
                    d(lo.to_string(), RATE_INTERVAL, range_in.clone()),
                ),
                ("range_hi", d(hi.to_string(), RATE_INTERVAL, range_in)),
            ]
        }
        Calc::None => Vec::new(),
    }
}

/// The `cited` object of one instance: `{"operands":[{"role",…extracted}],"derived":[{"name",…derived}]}`.
#[must_use]
pub fn cited_json(i: &IdentityInstance, sha_of: &dyn Fn(&str) -> String) -> String {
    cited_json_with_claims(i, sha_of, None)
}

pub(crate) fn cited_json_with_claims(
    i: &IdentityInstance,
    sha_of: &dyn Fn(&str) -> String,
    claims: Option<&AiscClaimIndex>,
) -> String {
    let operands: Vec<String> = i
        .operands
        .iter()
        .map(|o| {
            let citation = extracted(o, sha_of);
            let json = with_key("role", o.role.as_str(), &citation.to_json());
            let claim = match &citation {
                Cited::Extracted { at, sha256, .. } if o.role != OperandRole::LabelCheck => {
                    claims.and_then(|index| index.cells.get(at)).filter(|cell| {
                        cell.locator == *at && cell.key.reporting_vintage.file_sha256 == *sha256
                    })
                }
                _ => None,
            };
            match claim {
                Some(cell) => with_key("claim_id", &cell.claim.claim_id.to_string(), &json),
                None => json,
            }
        })
        .collect();
    let derived: Vec<String> = derived(i)
        .iter()
        .map(|(name, c)| with_key("name", name, &c.to_json()))
        .collect();
    format!(
        "{{\"operands\":[{}],\"derived\":[{}]}}",
        operands.join(","),
        derived.join(",")
    )
}

/// `{"key":"value",…}` from an object's JSON `{…}`.
fn with_key(key: &str, value: &str, object: &str) -> String {
    format!(
        "{{{}:{},{}",
        js(key),
        js(value),
        object.trim_start_matches('{')
    )
}

fn value_json(v: &OperandValue) -> String {
    match v {
        OperandValue::Int(x) => format!("\"v\":{x}"),
        OperandValue::Token(t) => format!("\"token\":{}", js(t)),
        OperandValue::Blank => "\"blank\":true".to_string(),
        OperandValue::Unrounded(t) => format!("\"unrounded\":{}", js(t)),
    }
}
