//! DESIGN (BD-300): bind a complete, declared fixed-support SMU worksheet to the coverage kernel.
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::anchor::SourceAnchor;
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, Refusal, RefusalCode};
use fmine_plant::cards::InputUnit;
use fmine_plant::cards::coverage::{
    CoverageReport, DomainId, ExactInterval, SmuBlockDatum, TestedCoordinate,
};
use fmine_registry::toml_subset::{TomlField, TomlValue, parse_subset};
use fmine_units::ExactQty;

use crate::{Envelope, NextAction, json_string as js, worksheet_input};

const SCHEMA: &str = "fmine.smu-coverage.v1";
const VERB: &str = "plant coverage";
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const NO_CLAIM: &str = "Conditional coverage of the declared finite equal-support SMU population. Sample origin declarations and population completeness are assumed. Matching one coordinate supplies neither representative testwork, recovery transfer, calibrated uncertainty, geological validity, nor execution authority.";
pub(super) const ROBOT_DOCS_JSON: &str = r#"{"command":"plant coverage --input <worksheet.toml>","schema":"fmine.smu-coverage.v1","input":"One UTF-8 TOML worksheet up to 16 MiB. Quantities are quoted exact decimals; UTC Unix nanosecond times and centimetre dimensions are integers.","header":["schema","population_id","population_revision","domain","coordinate","coordinate_unit","element","route","percentile_basis","complete","completeness_basis","smu_dx_cm","smu_dy_cm","smu_dz_cm","population_available_ns","as_of_ns"],"basis":"equal_count_fixed_support and complete=\"true\" are required. Units are g_per_dry_t, oz_per_dry_st, dry_mass_percent, dry_mass_fraction, ppm_dry_mass, spike_test_percent, micrometres or hours.","smu":["id","primary","dry_tonnes","grade_g_per_t"],"test":["id","origin_id","primary","available_ns"],"interactions":"Optional [[interaction]] rows with kind. A test origin with conflicting coordinates or a row available after the cut refuses.","output":"All percentile bands, interval boundaries, exact tonnes and contained grams, distinct tested origins and outside-range origins, plus the complete worksheet, SHA-256 and source-bound Claim. Assumed, internal, uncalibrated.","example":"tests/plant/geomet_coverage.toml"}"#;

fn invalid(what: impl Into<String>) -> Refusal {
    Refusal::new(
        RefusalCode::UndeclaredUnitBasisOrTz107,
        format!("SMU coverage input: {}", what.into()),
    )
}

pub(crate) fn fields(fields: &[TomlField], expected: &[&str], line: usize) -> Result<(), Refusal> {
    for field in fields {
        if !expected.contains(&field.key.as_str()) {
            return Err(invalid(format!(
                "line {} has unknown field {}",
                field.line, field.key
            )));
        }
    }
    for key in expected {
        if !fields.iter().any(|field| field.key == *key) {
            return Err(invalid(format!("line {line} is missing {key}")));
        }
    }
    Ok(())
}

pub(crate) fn text<'a>(fields: &'a [TomlField], key: &str) -> Result<&'a str, Refusal> {
    match fields
        .iter()
        .find(|field| field.key == key)
        .map(|field| &field.value)
    {
        Some(TomlValue::Str(value))
            if !value.is_empty()
                && value.trim() == value
                && !value.chars().any(char::is_control) =>
        {
            Ok(value)
        }
        _ => Err(invalid(format!("{key} requires a nonblank quoted value"))),
    }
}

pub(crate) fn integer(fields: &[TomlField], key: &str) -> Result<i64, Refusal> {
    match fields
        .iter()
        .find(|field| field.key == key)
        .map(|field| &field.value)
    {
        Some(TomlValue::Int(value)) => Ok(*value),
        _ => Err(invalid(format!("{key} requires an integer"))),
    }
}

pub(crate) fn quantity(fields: &[TomlField], key: &str) -> Result<ExactQty, Refusal> {
    ExactQty::from_decimal_str(text(fields, key)?)
        .map_err(|_| invalid(format!("{key} requires a quoted exact decimal")))
}

fn unit(raw: &str) -> Result<InputUnit, Refusal> {
    match raw {
        "g_per_dry_t" => Ok(InputUnit::GramsPerDryMetricTonne),
        "oz_per_dry_st" => Ok(InputUnit::TroyOuncesPerDryShortTon),
        "dry_mass_percent" => Ok(InputUnit::DryMassPercent),
        "dry_mass_fraction" => Ok(InputUnit::DryMassFraction),
        "ppm_dry_mass" => Ok(InputUnit::PartsPerMillionDryMass),
        "spike_test_percent" => Ok(InputUnit::SpikeTestPercent),
        "micrometres" => Ok(InputUnit::Micrometres),
        "hours" => Ok(InputUnit::Hours),
        _ => Err(invalid(format!("unsupported coordinate_unit {raw}"))),
    }
}

fn available(availability: i64, as_of: i64, subject: &str) -> Result<(), Refusal> {
    if availability > as_of {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            format!("{subject} availability {availability} exceeds coverage cut {as_of}"),
        ));
    }
    Ok(())
}

pub(crate) struct Worksheet {
    pub(crate) source: SourceAnchor,
    pub(crate) population: String,
    pub(crate) revision: String,
    pub(crate) route: String,
    pub(crate) element: String,
    pub(crate) claim: Claim<CoverageReport>,
    submitted: String,
    completeness_basis: String,
    support_cm: [u32; 3],
    submitted_test_count: usize,
}

impl Worksheet {
    pub(crate) fn to_markdown(&self) -> String {
        let [dx, dy, dz] = self.support_cm;
        format!(
            "{}\n{} on {}. Each SMU measures {dx} × {dy} × {dz} cm. Submitted test rows: {}.\n\nCoverage worksheet SHA-256 `{}`.\n\nAssumed inputs, internal and uncalibrated. {NO_CLAIM}\n",
            self.claim.value.render_markdown(),
            worksheet_input::markdown_cell(&self.element),
            worksheet_input::markdown_cell(&self.route),
            self.submitted_test_count,
            fmine_core::Digest32(self.source.artifact_sha256)
        )
    }

    pub(crate) fn to_json(&self) -> String {
        let [dx, dy, dz] = self.support_cm;
        format!(
            "{{\"schema\":\"fmine.smu-coverage-report.v1\",\"source\":{},\"submitted_worksheet\":{},\"population_id\":{},\"population_revision\":{},\"completeness_basis\":{},\"route\":{},\"element\":{},\"smu_support_cm\":[{dx},{dy},{dz}],\"submitted_test_count\":{},\"claim\":{},\"coverage\":{}}}",
            worksheet_input::source_json(&self.source, self.submitted.len()),
            js(&self.submitted),
            js(&self.population),
            js(&self.revision),
            js(&self.completeness_basis),
            js(&self.route),
            js(&self.element),
            self.submitted_test_count,
            super::claim_json(&self.claim),
            self.claim.value.render_json(),
        )
    }
}

pub(crate) fn load(input: &Path, root: &Path) -> Result<Worksheet, Refusal> {
    let (worksheet, source) =
        worksheet_input::read(&root.join(input), "SMU coverage worksheet", MAX_BYTES)?;
    let doc = parse_subset(&worksheet).map_err(|error| invalid(error.to_string()))?;
    let top = &doc.top;
    fields(
        top,
        &[
            "schema",
            "population_id",
            "population_revision",
            "domain",
            "coordinate",
            "coordinate_unit",
            "element",
            "route",
            "percentile_basis",
            "complete",
            "completeness_basis",
            "smu_dx_cm",
            "smu_dy_cm",
            "smu_dz_cm",
            "population_available_ns",
            "as_of_ns",
        ],
        1,
    )?;
    if text(top, "schema")? != SCHEMA
        || text(top, "percentile_basis")? != "equal_count_fixed_support"
        || text(top, "complete")? != "true"
    {
        return Err(invalid(
            "declare the smu-coverage schema and a complete equal-count fixed-support population",
        ));
    }
    let as_of = integer(top, "as_of_ns")?;
    let population = text(top, "population_id")?;
    let revision = text(top, "population_revision")?;
    let completeness_basis = text(top, "completeness_basis")?;
    let route = text(top, "route")?;
    let element = text(top, "element")?;
    let domain = DomainId::parse(text(top, "domain")?)?;
    available(integer(top, "population_available_ns")?, as_of, population)?;
    let dimension = |key| {
        u32::try_from(integer(top, key)?)
            .ok()
            .filter(|&value| value > 0)
            .ok_or_else(|| invalid(format!("{key} requires positive whole centimetres")))
    };
    let (dx, dy, dz) = (
        dimension("smu_dx_cm")?,
        dimension("smu_dy_cm")?,
        dimension("smu_dz_cm")?,
    );
    let mut blocks = Vec::new();
    let mut samples = BTreeMap::new();
    let mut sample_ids = BTreeSet::new();
    let mut interactions = BTreeSet::new();
    for row in &doc.rows {
        let values = &row.fields;
        match row.table.as_str() {
            "smu" => {
                fields(
                    values,
                    &["id", "primary", "dry_tonnes", "grade_g_per_t"],
                    row.line,
                )?;
                blocks.push(SmuBlockDatum {
                    block_id: text(values, "id")?.into(),
                    variable_value: quantity(values, "primary")?,
                    dry_tonnes: ExactInterval::point(quantity(values, "dry_tonnes")?),
                    grade_g_per_t: ExactInterval::point(quantity(values, "grade_g_per_t")?),
                });
            }
            "test" => {
                fields(
                    values,
                    &["id", "origin_id", "primary", "available_ns"],
                    row.line,
                )?;
                let sample = text(values, "id")?;
                let origin = text(values, "origin_id")?;
                available(integer(values, "available_ns")?, as_of, sample)?;
                if !sample_ids.insert(sample) {
                    return Err(invalid(format!("duplicate test id {sample}")));
                }
                let value = quantity(values, "primary")?;
                if let Some(prior) = samples.insert(origin, value)
                    && prior != value
                {
                    return Err(Refusal::new(
                        RefusalCode::BasisMismatch105,
                        format!("test origin {origin} has conflicting primary coordinates"),
                    ));
                }
            }
            "interaction" => {
                fields(values, &["kind"], row.line)?;
                interactions.insert(text(values, "kind")?.to_owned());
            }
            table => {
                return Err(invalid(format!(
                    "line {} has unknown table {table}",
                    row.line
                )));
            }
        }
    }
    let tested: Vec<_> = samples
        .into_iter()
        .map(|(origin, value)| TestedCoordinate {
            sample_id: origin.into(),
            value,
        })
        .collect();
    let report = CoverageReport::from_smu_distribution(
        format!("{population}/{revision}"),
        domain,
        text(top, "coordinate")?,
        unit(text(top, "coordinate_unit")?)?,
        as_of,
        &blocks,
        &tested,
        interactions.into_iter().collect(),
    )?;
    let tag = format!("smu-coverage/v1:{}", report.digest());
    let scope = SpatialSupport::SmuBlock {
        dx_cm: dx,
        dy_cm: dy,
        dz_cm: dz,
    };
    let claim = Claim::new(
        "plant.smu-testwork-coverage/1",
        report,
        &tag,
        Representation::Deterministic,
        scope,
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        EpistemicStatus::KnownKnown,
        KnowledgeState::Estimated,
        Confidentiality::internal(),
        vec![],
        vec![],
        vec![source.clone()],
    );
    Ok(Worksheet {
        source,
        population: population.into(),
        revision: revision.into(),
        route: route.into(),
        element: element.into(),
        claim,
        submitted: worksheet,
        completeness_basis: completeness_basis.into(),
        support_cm: [dx, dy, dz],
        submitted_test_count: sample_ids.len(),
    })
}

fn actions() -> Vec<NextAction> {
    vec![NextAction::new(
        "fmine robot-docs",
        "inspect SMU coverage worksheet fields and evidence limits",
    )]
}

pub(super) fn execute(input: &Path, root: &Path) -> Envelope {
    match load(input, root) {
        Ok(worksheet) => {
            let mut envelope = Envelope::ok(VERB, worksheet.to_json(), actions());
            envelope.rendered_markdown = Some(worksheet.to_markdown());
            envelope.no_claim = Some(NO_CLAIM);
            envelope
        }
        Err(refusal) => Envelope::refused(VERB, refusal, actions()),
    }
}
