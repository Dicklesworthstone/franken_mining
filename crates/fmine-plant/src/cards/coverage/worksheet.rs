//! DESIGN: source-bound declarations for finite-population geomet coverage (BD-300).
//! Exact byte binding preserves declarations; it does not qualify test work or transfer support.
//! Determinism: Exact

use super::{CoverageInput, CoverageReceipt, Interval, Smu, TestworkSample};
use crate::cards::{CardVersion, InputUnit, RecoveryScope};
use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::{Digest32, anchor::SourceAnchor, hash::sha256};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, Refusal, RefusalCode};
use fmine_registry::toml_subset::{TomlField, TomlValue, parse_subset};
use fmine_time::ValidTime;
use fmine_units::ExactQty;
use std::collections::BTreeMap;

pub const SCHEMA: &str = "fmine.geomet-coverage.v1";
pub const RESULT_SCHEMA: &str = "fmine.geomet-coverage-result.v1";
pub const MAX_BYTES: u64 = 1024 * 1024;
pub const NO_CLAIM: &str = "Descriptive coverage of one declared finite SMU population, domain, primary variable and test-work route. Percentiles count equal-support SMUs; dry tonnes and contained metal are reported separately. Point values, population completeness, physical origins, sample recovery intervals and applicability remain Assumed, Internal and uncalibrated. Coverage is not a statistical confidence level, a recovery estimate, sample-to-SMU or sample-to-blend transfer, an empirical calibration, a resource classification or operating authorization.";
pub const ROBOT_DOCS_JSON: &str = concat!(
    "{\"schema\":\"fmine.geomet-coverage.v1\",\"command\":\"plant coverage --input <worksheet.toml>\",",
    "\"input\":\"Regular UTF-8 TOML, at most 1 MiB; all values quoted; exact submitted bytes SHA-256 bound\",",
    "\"fields\":[\"schema\",\"population_id\",\"population_revision\",\"test_work_id\",\"test_work_revision\",\"circuit\",\"material_domain\",\"dry_basis\",\"element\",\"route\",\"coordinate\",\"measurand\",\"unit\",\"smu_dx_cm\",\"smu_dy_cm\",\"smu_dz_cm\",\"percentile_basis\",\"mass_unit\",\"grade_unit\",\"complete\",\"completeness_basis\",\"population_available_ns\",\"as_of_ns\",\"valid_start_ns\",\"valid_end_ns\"],",
    "\"smu_rows\":[\"id\",\"primary\",\"dry_tonnes\",\"grade_g_per_t\"],",
    "\"sample_rows\":[\"id\",\"origin_id\",\"primary\",\"recovery_lower\",\"recovery_upper\",\"available_ns\",\"support\"],",
    "\"sample_support\":\"point_core, or composite with an explicit positive length_mm field; these stay distinct from SMU support\",",
    "\"units\":\"mass_unit=dry_metric_tonnes; grade_unit=g_per_dry_t; primary unit uses the recovery-card unit vocabulary and is common to every SMU and sample; recovery bounds are fractions\",",
    "\"percentile_basis\":\"equal_count_fixed_support only; fixed positive SMU dimensions in centimetres; no dry-tonnage, contained-metal or scenario-probability weighting of percentiles\",",
    "\"bands\":\"Exact empirical inverse-CDF five-percentile cuts; tied cuts coalesce rather than splitting equal values by row id; sparse-sample targets 5/25/50/75/95 and full targets every fifth percentile remain explicit\",",
    "\"population\":\"Complete point-valued finite population with unique SMU and sample ids and explicit physical origins; physical-origin duplication cannot create extra coverage\",",
    "\"values\":\"Plain exact decimals or n/d with positive denominator; no floating-point approximations; timestamps are signed integer nanoseconds on one declared axis\",",
    "\"output\":\"Exact bands, target gaps, sample membership, dry-tonne and contained-metal totals by band, all raw tokens and source anchors, submitted text and immutable coverage receipt\",",
    "\"evidence\":\"Assumed, Internal and uncalibrated; descriptive coverage supplies no recovery or support-transfer guarantee\",",
    "\"example\":\"tests/plant/geomet_coverage.toml\"}"
);

type Fields<'a> = BTreeMap<&'a str, (&'a str, usize)>;
type Result<T> = std::result::Result<T, Refusal>;

fn bad(line: usize, detail: impl AsRef<str>) -> Refusal {
    Refusal::new(
        RefusalCode::InputMissingOrUnreadable506,
        format!("coverage worksheet line {line}: {}", detail.as_ref()),
    )
}
fn named(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value.len() <= 4096
        && !value.chars().any(char::is_control)
}
fn fields<'a>(
    input: &'a [TomlField],
    required: &[&str],
    optional: &[&str],
    line: usize,
) -> Result<Fields<'a>> {
    let mut values = BTreeMap::new();
    for field in input {
        if !required.contains(&field.key.as_str()) && !optional.contains(&field.key.as_str()) {
            return Err(bad(field.line, format!("unsupported field {}", field.key)));
        }
        let TomlValue::Str(value) = &field.value else {
            return Err(bad(field.line, "values must be quoted strings"));
        };
        if !named(value) {
            return Err(bad(
                field.line,
                "expected trimmed nonempty text within 4096 bytes",
            ));
        }
        values.insert(field.key.as_str(), (value.as_str(), field.line));
    }
    for key in required {
        if !values.contains_key(key) {
            return Err(bad(line, format!("missing {key}")));
        }
    }
    Ok(values)
}
fn get<'a>(values: &Fields<'a>, key: &str) -> Result<(&'a str, usize)> {
    values
        .get(key)
        .copied()
        .ok_or_else(|| bad(1, format!("missing {key}")))
}
fn integer(value: (&str, usize)) -> Result<i64> {
    value
        .0
        .parse()
        .map_err(|_| bad(value.1, "expected signed integer nanoseconds"))
}
fn dimension(value: (&str, usize)) -> Result<u32> {
    let n = value
        .0
        .parse::<u32>()
        .map_err(|_| bad(value.1, "expected a positive integer dimension"))?;
    if n == 0 {
        return Err(bad(value.1, "expected a positive integer dimension"));
    }
    Ok(n)
}
fn quantity(value: (&str, usize)) -> Result<ExactQty> {
    let invalid = || {
        bad(
            value.1,
            "expected an exact plain decimal or n/d with positive denominator",
        )
    };
    if let Some((n, d)) = value.0.split_once('/') {
        let n = n.parse::<i128>().map_err(|_| invalid())?;
        let d = d.parse::<i128>().map_err(|_| invalid())?;
        if d <= 0 {
            return Err(invalid());
        }
        return ExactQty::new(n, d).map_err(|_| invalid());
    }
    let digits = value.0.strip_prefix('-').unwrap_or(value.0);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
        || (digits.contains('.') && fraction.is_empty())
    {
        return Err(invalid());
    }
    ExactQty::from_decimal_str(value.0).map_err(|_| invalid())
}
fn input_unit(value: (&str, usize)) -> Result<InputUnit> {
    match value.0 {
        "g_per_dry_t" => Ok(InputUnit::GramsPerDryMetricTonne),
        "oz_per_dry_st" => Ok(InputUnit::TroyOuncesPerDryShortTon),
        "dry_mass_percent" => Ok(InputUnit::DryMassPercent),
        "dry_mass_fraction" => Ok(InputUnit::DryMassFraction),
        "ppm_dry_mass" => Ok(InputUnit::PartsPerMillionDryMass),
        "spike_test_percent" => Ok(InputUnit::SpikeTestPercent),
        "micrometres" => Ok(InputUnit::Micrometres),
        "hours" => Ok(InputUnit::Hours),
        _ => Err(bad(value.1, "unsupported explicit primary-variable unit")),
    }
}

fn quoted(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
fn source_json(source: &SourceAnchor) -> String {
    format!(
        "{{\"path\":{},\"sha256\":{},\"locator\":{}}}",
        quoted(&source.artifact_path),
        quoted(&Digest32(source.artifact_sha256).to_hex()),
        quoted(&source.locator),
    )
}
fn exact(value: ExactQty) -> String {
    format!(
        "{{\"numerator\":\"{}\",\"denominator\":\"{}\"}}",
        value.num(),
        value.den()
    )
}
fn exact_text(value: ExactQty) -> String {
    if value.den() == 1 {
        value.num().to_string()
    } else {
        format!("{}/{}", value.num(), value.den())
    }
}
fn strings(values: &[String]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|v| quoted(v))
            .collect::<Vec<_>>()
            .join(",")
    )
}
fn percentiles(values: &[u8]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(",")
    )
}
fn escaped(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('|', "&#124;")
        .replace('`', "&#96;")
        .replace(['\n', '\r'], " ")
}
fn support_json(support: SpatialSupport) -> String {
    match support {
        SpatialSupport::SmuBlock {
            dx_cm,
            dy_cm,
            dz_cm,
        } => format!(
            "{{\"kind\":\"smu_block\",\"dx_cm\":{dx_cm},\"dy_cm\":{dy_cm},\"dz_cm\":{dz_cm}}}"
        ),
        SpatialSupport::PointCore => "{\"kind\":\"point_core\"}".into(),
        SpatialSupport::Composite { length_mm } => {
            format!("{{\"kind\":\"composite\",\"length_mm\":{length_mm}}}")
        }
        other => format!("{{\"kind\":{}}}", quoted(&format!("{other:?}"))),
    }
}
fn unit_name(unit: InputUnit) -> &'static str {
    match unit {
        InputUnit::GramsPerDryMetricTonne => "g_per_dry_t",
        InputUnit::TroyOuncesPerDryShortTon => "oz_per_dry_st",
        InputUnit::DryMassPercent => "dry_mass_percent",
        InputUnit::DryMassFraction => "dry_mass_fraction",
        InputUnit::PartsPerMillionDryMass => "ppm_dry_mass",
        InputUnit::SpikeTestPercent => "spike_test_percent",
        InputUnit::Micrometres => "micrometres",
        InputUnit::Hours => "hours",
    }
}
fn interval_json(interval: Interval) -> String {
    format!(
        "{{\"lower\":{},\"upper\":{}}}",
        exact(interval.lower),
        exact(interval.upper)
    )
}
fn row_anchor(source: &SourceAnchor, table: &str, line: usize) -> SourceAnchor {
    SourceAnchor::new(
        &source.artifact_path,
        source.artifact_sha256,
        format!("{}:{table}:line/{line}", source.locator),
    )
}
fn declaration_json(table: &str, values: &Fields<'_>, anchor: &SourceAnchor) -> String {
    let tokens = values
        .iter()
        .map(|(key, (raw, line))| {
            format!(
                "{}:{{\"raw\":{},\"line\":{line}}}",
                quoted(key),
                quoted(raw),
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"table\":{},\"source\":{},\"tokens\":{{{tokens}}}}}",
        quoted(table),
        source_json(anchor)
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorksheetResult {
    submitted: String,
    source: SourceAnchor,
    declarations_json: String,
    receipt: CoverageReceipt,
}
impl WorksheetResult {
    pub fn receipt(&self) -> &CoverageReceipt {
        &self.receipt
    }
    pub fn no_claim(&self) -> &'static str {
        NO_CLAIM
    }
    pub fn to_json(&self) -> String {
        use crate::inventory::worksheet::claim_json;
        let input = &self.receipt.inputs().value;
        let report = self.receipt.report();
        let smus = input
            .smus
            .iter()
            .map(|s| {
                format!(
                    "{{\"id\":{},\"primary\":{},\"dry_tonnes\":{},\"grade_g_per_t\":{}}}",
                    quoted(&s.id),
                    exact(s.primary),
                    exact(s.dry_tonnes),
                    exact(s.grade_g_per_t),
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let samples = input.samples.iter().map(|s| format!(
            "{{\"id\":{},\"origin_id\":{},\"primary\":{},\"recovery\":{},\"available_ns\":\"{}\",\"support\":{}}}",
            quoted(&s.id), quoted(&s.origin_id), exact(s.primary), interval_json(s.recovery), s.available_ns, support_json(s.support),
        )).collect::<Vec<_>>().join(",");
        let bands = report.bands.iter().map(|b| format!(
            "{{\"index\":{},\"target_percentiles\":{},\"lower\":{},\"upper\":{},\"lower_inclusive\":{},\"upper_inclusive\":true,\"smu_ids\":{},\"sample_origins\":{},\"dry_tonnes\":{},\"contained_grams\":{},\"covered\":{}}}",
            b.index, percentiles(&b.target_percentiles), exact(b.lower), exact(b.upper), b.lower_inclusive,
            strings(&b.smu_ids), strings(&b.sample_origins), exact(b.dry_tonnes), exact(b.contained_grams), b.covered,
        )).collect::<Vec<_>>().join(",");
        let missing: Vec<_> = report
            .target_percentiles
            .iter()
            .copied()
            .filter(|p| {
                !report
                    .bands
                    .iter()
                    .any(|b| b.covered && b.target_percentiles.contains(p))
            })
            .collect();
        format!(
            concat!(
                "{{\"schema\":{},\"source\":{},\"submitted_worksheet\":{},\"declarations\":{},",
                "\"population\":{{\"id\":{},\"revision\":{}}},\"test_work\":{{\"id\":{},\"revision\":{}}},",
                "\"scope\":{{\"circuit\":{},\"material_domain\":{},\"dry_basis\":{},\"element\":{},\"route\":{},\"smu_support\":{}}},",
                "\"coordinate\":{{\"name\":{},\"measurand\":{},\"unit\":{}}},",
                "\"population_available_ns\":\"{}\",\"as_of_ns\":\"{}\",\"valid_start_ns\":\"{}\",\"valid_end_ns\":\"{}\",",
                "\"percentile_basis\":\"equal_count_fixed_support\",\"completeness_basis\":{},\"smus\":[{}],\"samples\":[{}],",
                "\"source_claim\":{},\"result\":{{\"total_smus\":{},\"covered_smus\":{},\"uncovered_smus\":{},\"unique_test_origins\":{},",
                "\"target_percentiles\":{},\"missing_target_percentiles\":{},\"bands\":[{}],",
                "\"total_dry_tonnes\":{},\"covered_dry_tonnes\":{},\"uncovered_dry_tonnes\":{},",
                "\"total_contained_grams\":{},\"covered_contained_grams\":{},\"uncovered_contained_grams\":{},\"tested_recovery\":{}}},",
                "\"admitted_claim\":{},\"receipt_digest\":{},\"refusal\":null,\"no_claim\":{}}}"
            ),
            quoted(RESULT_SCHEMA),
            source_json(&self.source),
            quoted(&self.submitted),
            self.declarations_json,
            quoted(&input.population.id),
            quoted(&input.population.revision),
            quoted(&input.test_work.id),
            quoted(&input.test_work.revision),
            quoted(&input.scope.circuit),
            quoted(&input.scope.material_domain),
            quoted(&input.scope.dry_basis),
            quoted(&input.scope.element),
            quoted(&input.route),
            support_json(input.smu_support),
            quoted(&input.coordinate),
            quoted(&input.measurand),
            quoted(unit_name(input.unit)),
            input.population_available_ns,
            input.as_of_ns,
            input.valid_time.start_ns,
            input.valid_time.end_ns,
            quoted(&input.completeness_basis),
            smus,
            samples,
            claim_json(self.receipt.inputs()),
            report.total_smus,
            report.covered_smus,
            report.uncovered_smus,
            report.unique_test_origins,
            percentiles(&report.target_percentiles),
            percentiles(&missing),
            bands,
            exact(report.total_dry_tonnes),
            exact(report.covered_dry_tonnes),
            exact(report.uncovered_dry_tonnes),
            exact(report.total_contained_grams),
            exact(report.covered_contained_grams),
            exact(report.uncovered_contained_grams),
            report
                .tested_recovery
                .map_or_else(|| "null".into(), interval_json),
            claim_json(self.receipt.claim()),
            quoted(self.receipt.digest()),
            quoted(NO_CLAIM),
        )
    }
    pub fn to_markdown(&self) -> String {
        let input = &self.receipt.inputs().value;
        let report = self.receipt.report();
        let mut out = format!(
            "# Declared geomet coverage\n\n{} / {} · {} · {} ({}) · route {}\n\nEqual-count percentiles over {} fixed-support SMUs. {} SMUs lie in bands represented by {} distinct tested physical origins; {} remain uncovered. These counts do not weight dry tonnes or contained metal.\n\n| Population quantity | Total | Covered bands | Uncovered bands |\n| --- | ---: | ---: | ---: |\n| Dry metric tonnes | {} | {} | {} |\n| Contained {} grams | {} | {} | {} |\n\n## Percentile bands\n\n| Cut percentiles | Primary interval | SMUs | Test origins | Dry tonnes | Contained grams | Covered |\n| --- | --- | ---: | ---: | ---: | ---: | --- |\n",
            escaped(&input.population.id),
            escaped(&input.population.revision),
            escaped(&input.scope.material_domain),
            escaped(&input.coordinate),
            unit_name(input.unit),
            escaped(&input.route),
            report.total_smus,
            report.covered_smus,
            report.unique_test_origins,
            report.uncovered_smus,
            exact_text(report.total_dry_tonnes),
            exact_text(report.covered_dry_tonnes),
            exact_text(report.uncovered_dry_tonnes),
            escaped(&input.scope.element),
            exact_text(report.total_contained_grams),
            exact_text(report.covered_contained_grams),
            exact_text(report.uncovered_contained_grams),
        );
        for b in &report.bands {
            out.push_str(&format!(
                "| {} | {}{}, {}] | {} | {} | {} | {} | {} |\n",
                b.target_percentiles
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
                if b.lower_inclusive { "[" } else { "(" },
                exact_text(b.lower),
                exact_text(b.upper),
                b.smu_ids.len(),
                b.sample_origins.len(),
                exact_text(b.dry_tonnes),
                exact_text(b.contained_grams),
                if b.covered { "yes" } else { "no" },
            ));
        }
        out.push_str("\n## Sampling targets\n\n| Required percentile | Status |\n| ---: | --- |\n");
        for p in &report.target_percentiles {
            let covered = report
                .bands
                .iter()
                .any(|b| b.covered && b.target_percentiles.contains(p));
            out.push_str(&format!(
                "| {p} | {} |\n",
                if covered { "represented" } else { "missing" }
            ));
        }
        out.push_str(&format!(
            "\n## Source and scope\n\nSource: {} · SHA-256 {}\n\nPopulation Claim: {} · coverage receipt: {}\n\nAll numeric source tokens and per-row anchors remain in the JSON declarations and exact submitted worksheet. Test-work support stays distinct from SMU support; no sample-to-blend transfer is established.\n\n{}\n",
            escaped(&self.source.artifact_path), Digest32(self.source.artifact_sha256), self.receipt.inputs().claim_id, self.receipt.digest(), NO_CLAIM,
        ));
        out
    }
}

/// Preserve unreadmitted source bytes without fabricating parsed Claims or a coverage receipt.
pub fn refusal_json(text: &str, source: &SourceAnchor, refusal: &Refusal) -> String {
    format!(
        "{{\"schema\":{},\"source\":{},\"submitted_worksheet\":{},\"declarations\":null,\"source_claim\":null,\"result\":null,\"admitted_claim\":null,\"receipt_digest\":null,\"refusal\":{{\"code\":{},\"what\":{}}},\"no_claim\":{}}}",
        quoted(RESULT_SCHEMA),
        source_json(source),
        quoted(text),
        quoted(refusal.code),
        quoted(&refusal.what),
        quoted(NO_CLAIM),
    )
}

/// Parse and evaluate one complete declaration. No IO, clock or authority side effect occurs.
pub fn evaluate(text: &str, source: &SourceAnchor) -> Result<WorksheetResult> {
    if text.len() as u64 > MAX_BYTES || !named(&source.artifact_path) || !named(&source.locator) {
        return Err(bad(1, "bounded worksheet and named source anchor required"));
    }
    if sha256(text.as_bytes()).0 != source.artifact_sha256 {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "coverage worksheet bytes differ from the source SHA-256",
        ));
    }
    let document = parse_subset(text).map_err(|e| bad(e.line, e.reason))?;
    if document.rows.len() > super::MAX_SMUS + super::MAX_SAMPLES {
        return Err(bad(1, "coverage worksheet exceeds bounded row population"));
    }
    let top = fields(
        &document.top,
        &[
            "schema",
            "population_id",
            "population_revision",
            "test_work_id",
            "test_work_revision",
            "circuit",
            "material_domain",
            "dry_basis",
            "element",
            "route",
            "coordinate",
            "measurand",
            "unit",
            "smu_dx_cm",
            "smu_dy_cm",
            "smu_dz_cm",
            "percentile_basis",
            "mass_unit",
            "grade_unit",
            "complete",
            "completeness_basis",
            "population_available_ns",
            "as_of_ns",
            "valid_start_ns",
            "valid_end_ns",
        ],
        &[],
        1,
    )?;
    for (key, expected) in [
        ("schema", SCHEMA),
        ("percentile_basis", "equal_count_fixed_support"),
        ("mass_unit", "dry_metric_tonnes"),
        ("grade_unit", "g_per_dry_t"),
        ("complete", "true"),
    ] {
        let value = get(&top, key)?;
        if value.0 != expected {
            return Err(bad(value.1, format!("{key} must explicitly be {expected}")));
        }
    }
    let mut value = CoverageInput {
        population: CardVersion {
            id: get(&top, "population_id")?.0.into(),
            revision: get(&top, "population_revision")?.0.into(),
        },
        test_work: CardVersion {
            id: get(&top, "test_work_id")?.0.into(),
            revision: get(&top, "test_work_revision")?.0.into(),
        },
        scope: RecoveryScope {
            circuit: get(&top, "circuit")?.0.into(),
            material_domain: get(&top, "material_domain")?.0.into(),
            dry_basis: get(&top, "dry_basis")?.0.into(),
            element: get(&top, "element")?.0.into(),
        },
        route: get(&top, "route")?.0.into(),
        coordinate: get(&top, "coordinate")?.0.into(),
        measurand: get(&top, "measurand")?.0.into(),
        unit: input_unit(get(&top, "unit")?)?,
        smu_support: SpatialSupport::SmuBlock {
            dx_cm: dimension(get(&top, "smu_dx_cm")?)?,
            dy_cm: dimension(get(&top, "smu_dy_cm")?)?,
            dz_cm: dimension(get(&top, "smu_dz_cm")?)?,
        },
        population_available_ns: integer(get(&top, "population_available_ns")?)?,
        as_of_ns: integer(get(&top, "as_of_ns")?)?,
        valid_time: ValidTime::new(
            integer(get(&top, "valid_start_ns")?)?,
            integer(get(&top, "valid_end_ns")?)?,
        )
        .map_err(|e| bad(1, format!("invalid declared validity interval: {e}")))?,
        completeness_basis: get(&top, "completeness_basis")?.0.into(),
        smus: Vec::new(),
        samples: Vec::new(),
    };
    let mut anchors = vec![row_anchor(source, "population", 1)];
    let mut declarations = vec![declaration_json("population", &top, &anchors[0])];
    for row in &document.rows {
        let values = match row.table.as_str() {
            "smu" => {
                let values = fields(
                    &row.fields,
                    &["id", "primary", "dry_tonnes", "grade_g_per_t"],
                    &[],
                    row.line,
                )?;
                value.smus.push(Smu {
                    id: get(&values, "id")?.0.into(),
                    primary: quantity(get(&values, "primary")?)?,
                    dry_tonnes: quantity(get(&values, "dry_tonnes")?)?,
                    grade_g_per_t: quantity(get(&values, "grade_g_per_t")?)?,
                });
                values
            }
            "sample" => {
                let values = fields(
                    &row.fields,
                    &[
                        "id",
                        "origin_id",
                        "primary",
                        "recovery_lower",
                        "recovery_upper",
                        "available_ns",
                        "support",
                    ],
                    &["length_mm"],
                    row.line,
                )?;
                let support = match get(&values, "support")?.0 {
                    "point_core" if !values.contains_key("length_mm") => SpatialSupport::PointCore,
                    "composite" => SpatialSupport::Composite {
                        length_mm: dimension(get(&values, "length_mm")?)?,
                    },
                    _ => {
                        return Err(bad(
                            row.line,
                            "sample support requires point_core without length_mm, or composite with positive length_mm",
                        ));
                    }
                };
                value.samples.push(TestworkSample {
                    id: get(&values, "id")?.0.into(),
                    origin_id: get(&values, "origin_id")?.0.into(),
                    primary: quantity(get(&values, "primary")?)?,
                    recovery: Interval {
                        lower: quantity(get(&values, "recovery_lower")?)?,
                        upper: quantity(get(&values, "recovery_upper")?)?,
                    },
                    available_ns: integer(get(&values, "available_ns")?)?,
                    support,
                });
                values
            }
            _ => return Err(bad(row.line, format!("unsupported table {}", row.table))),
        };
        let anchor = row_anchor(source, &row.table, row.line);
        declarations.push(declaration_json(&row.table, &values, &anchor));
        anchors.push(anchor);
    }
    let tag = value.canonical_tag();
    let inputs = Claim::new(
        super::INPUT_METRIC,
        value,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        EpistemicStatus::KnownKnown,
        KnowledgeState::Known,
        Confidentiality::internal(),
        vec![],
        vec![],
        anchors,
    );
    let receipt = super::evaluate(&inputs)?;
    Ok(WorksheetResult {
        submitted: text.into(),
        source: source.clone(),
        declarations_json: format!("[{}]", declarations.join(",")),
        receipt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = include_str!("../../../../../tests/plant/geomet_coverage.toml");

    #[test]
    fn source_bytes_and_explicit_support_are_admitted_before_calculation() {
        let source = SourceAnchor::new(
            "synthetic/coverage.toml",
            sha256(TEXT.as_bytes()).0,
            "worksheet",
        );
        let result = evaluate(TEXT, &source).expect("valid declared population");
        assert_eq!(result.receipt().report().total_smus, 2);
        assert_eq!(result.receipt().inputs().anchors.len(), 4);
        assert_eq!(
            evaluate(&format!("{TEXT}\n"), &source)
                .expect_err("changed bytes")
                .code,
            "FMINE-REF-505"
        );
        let composite = TEXT.replace(
            "support = \"point_core\"",
            "support = \"composite\"\nlength_mm = \"1000\"",
        );
        let source = SourceAnchor::new(
            "synthetic/composite.toml",
            sha256(composite.as_bytes()).0,
            "worksheet",
        );
        let result = evaluate(&composite, &source).expect("explicit composite support");
        assert_eq!(
            result.receipt().inputs().value.samples[0].support,
            SpatialSupport::Composite { length_mm: 1000 }
        );
        let ambiguous = TEXT.replace(
            "support = \"point_core\"",
            "support = \"point_core\"\nlength_mm = \"1000\"",
        );
        let source = SourceAnchor::new(
            "synthetic/ambiguous.toml",
            sha256(ambiguous.as_bytes()).0,
            "worksheet",
        );
        assert_eq!(
            evaluate(&ambiguous, &source)
                .expect_err("no ignored support declaration")
                .code,
            "FMINE-REF-506"
        );
    }
}
