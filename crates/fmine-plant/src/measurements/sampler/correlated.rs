//! DESIGN (BD-178): source-bound matched sampler/reference assays with a common
//! additive difference and complete declared observation covariance. No fitted
//! correction is applied to production observations or reconciliation inputs.
//! Determinism: DeterministicPerIsa

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use fmine_claim::{AdditivityClass, Claim};
use fmine_core::{Digest32, anchor::SourceAnchor, codec::Encoder, hash::blake3_hash};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_numerics::{
    norm_inv,
    reconciliation::{propagate_linear_covariance, reconcile_linear},
};
use fmine_registry::toml_subset::parse_subset;
use fmine_time::ValidTime;
use fmine_units::{ExactQty, Qty};

use crate::{
    inventory::{
        put_source_envelope,
        worksheet::{
            bad, check_source, claim_json, declared, exact, fields, get, integer, quantity, quoted,
        },
    },
    reconciliation::{ChiSquare, Metadata, represented_rational},
};

#[cfg(test)]
mod tests;

pub const MAX_BYTES: u64 = 1024 * 1024;
pub const MAX_PAIRS: usize = 64;
pub const INPUT_METRIC: &str = "plant.sampler.audit_inputs/1";
pub const OUTPUT_METRIC: &str = "plant.sampler.differential_bias/1";
pub const SCHEMA: &str = "fmine.plant-sampler-audit.v1";
pub const NO_CLAIM: &str = "Conditional sampler-minus-reference additive bias for matched physical lots under a declared constant offset and known full Gaussian error covariance. Reference uncertainty and cross-lot dependence are retained. The normal interval is conditional on that supplied model, not empirical calibration. Paired residual dispersion does not identify sampler precision separately from reference precision or their covariance. Sources and support remain Assumed, Internal and uncalibrated. No absolute sampler bias, automatic correction, P754 qualification or operating authorization is established.";
pub const ROBOT_DOCS_JSON: &str = concat!(
    "{\"schema\":\"fmine.plant-sampler-audit.v1\",\"command\":\"plant sampler-audit --input <worksheet.toml>\",",
    "\"input\":\"Regular UTF-8 TOML at most 1 MiB; every value quoted; exact submitted bytes SHA-256 bound\",",
    "\"fields\":[\"schema\",\"boundary\",\"sampler\",\"reference\",\"element\",\"measurand\",\"dry_basis\",\"assay_unit\",\"complete\",\"same_physical_lot_pairs\",\"distinct_lots\",\"constant_additive_difference\",\"known_gaussian_error_covariance\",\"error_model_basis\",\"global_chi_square_limit\"],",
    "\"assumptions\":\"complete, same_physical_lot_pairs, distinct_lots, constant_additive_difference and known_gaussian_error_covariance must explicitly be true; sampler and reference identities must differ\",",
    "\"pairs\":\"2 through 64 [[pair]] rows: id,start_ns,end_ns,sampler_value,reference_value,sampler_source,reference_source. IDs and observation source locators are unique. Each pair covers the same declared lot and interval\",",
    "\"units\":\"assay_unit=mass_fraction; nonnegative exact decimal or n/d assays at most 1, on the same explicitly named dry basis and measurand. No implicit percent or wet/dry conversion\",",
    "\"covariance\":\"[[covariance]] left,right,fraction2 for EVERY unordered pair of raw coordinates, including diagonal and zero cross terms; keys <lot>/sampler and <lot>/reference. Full symmetric positive-definite covariance. No independence or noiseless reference inferred\",",
    "\"method\":\"Form exact paired differences; propagate the full covariance by D V D transpose; fit one common difference by constrained GLS. Report conditional standard error and 95% normal interval, every pair and residual, exact descriptive mean/variance, chi-square with n-1 degrees of freedom\",",
    "\"rejected\":\"Failed statistical policy or a fitted bias outside [-1,1] retains diagnostics and source but no admitted Claim; numerical failure also retains source. No pairs dropped, no variance rescaling, no correction applied\",",
    "\"example\":\"tests/plant/sampler_audit.toml\"}"
);

type Result<T> = std::result::Result<T, Refusal>;
const ZERO: ExactQty = ExactQty::from_integer(0);
const ONE: ExactQty = ExactQty::from_integer(1);

/// Signed total-element mass-fraction difference; a negative offset is meaningful.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AssayDifference;
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SquaredAssayDifference;
pub type Difference = Qty<AssayDifference>;
pub type DifferenceVariance = Qty<SquaredAssayDifference>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedAssay {
    pub id: String,
    pub interval: ValidTime,
    pub sampler: ExactQty,
    pub reference: ExactQty,
    pub sampler_source: String,
    pub reference_source: String,
}

/// Covariance order is canonical lot ID, then sampler/reference. Every raw
/// covariance is an original declaration, including cross-lot and cross-role terms.
#[derive(Debug, Clone, PartialEq)]
pub struct SamplerAuditInput {
    pub boundary: String,
    pub sampler: String,
    pub reference: String,
    pub element: String,
    pub measurand: String,
    pub dry_basis: String,
    pub error_model_basis: String,
    pub pairs: Vec<PairedAssay>,
    pub covariance_fraction2: Vec<ExactQty>,
    pub global_chi_square_limit: ExactQty,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PairDiagnostic {
    pub id: String,
    pub exact_difference: ExactQty,
    pub difference_standard_deviation: Difference,
    /// Original sampler-minus-reference difference minus the fitted common offset.
    pub residual: Difference,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SamplerAuditSummary {
    pub differential_bias: Difference,
    pub conditional_variance: DifferenceVariance,
    pub conditional_standard_error: Difference,
    pub conditional_normal_95_interval: [Difference; 2],
    pub descriptive_mean: ExactQty,
    pub descriptive_sample_variance: ExactQty,
    pub difference_covariance: Vec<DifferenceVariance>,
    pub pairs: Vec<PairDiagnostic>,
    pub chi_square: ChiSquare,
    pub degrees_of_freedom: usize,
}

/// Immutable admission evidence remains available when the statistical model or
/// numerical calculation refuses. Only a successful model check gets a result Claim.
pub struct SamplerAuditReceipt {
    submitted_worksheet: String,
    source: SourceAnchor,
    input: Claim<SamplerAuditInput>,
    diagnostics: Option<SamplerAuditSummary>,
    claim: Option<Claim<SamplerAuditSummary>>,
    refusal: Option<Refusal>,
    digest: String,
}
impl SamplerAuditReceipt {
    pub fn input(&self) -> &Claim<SamplerAuditInput> {
        &self.input
    }
    pub fn diagnostics(&self) -> Option<&SamplerAuditSummary> {
        self.diagnostics.as_ref()
    }
    pub fn claim(&self) -> Option<&Claim<SamplerAuditSummary>> {
        self.claim.as_ref()
    }
    pub fn refusal(&self) -> Option<&Refusal> {
        self.refusal.as_ref()
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
}

fn numerical(what: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, what)
}
fn arithmetic<T>(result: std::result::Result<T, fmine_units::UnitsError>) -> Result<T> {
    result.map_err(|_| numerical("sampler audit exact arithmetic exceeds its range"))
}
fn number(value: ExactQty) -> Result<f64> {
    let result = value.to_f64();
    if !result.is_finite() || (value != ZERO && result == 0.0) {
        return Err(numerical("sampler audit input loses binary64 range"));
    }
    Ok(result)
}
fn put_exact(enc: &mut Encoder, value: ExactQty) {
    enc.put_i128(value.num());
    enc.put_i128(value.den());
}

impl SamplerAuditInput {
    fn canonical_tag(&self) -> String {
        let mut enc = Encoder::new_frame(*b"SMAI", 1);
        for text in [
            &self.boundary,
            &self.sampler,
            &self.reference,
            &self.element,
            &self.measurand,
            &self.dry_basis,
            &self.error_model_basis,
        ] {
            enc.put_str(text);
        }
        enc.put_str("mass_fraction/same_physical_lot/constant_additive_difference/known_gaussian_covariance");
        enc.put_u64(self.pairs.len() as u64);
        for pair in &self.pairs {
            enc.put_str(&pair.id);
            enc.put_i64(pair.interval.start_ns);
            enc.put_i64(pair.interval.end_ns);
            put_exact(&mut enc, pair.sampler);
            put_exact(&mut enc, pair.reference);
            enc.put_str(&pair.sampler_source);
            enc.put_str(&pair.reference_source);
        }
        for value in &self.covariance_fraction2 {
            put_exact(&mut enc, *value);
        }
        put_exact(&mut enc, self.global_chi_square_limit);
        blake3_hash(&enc.finish()).to_hex()
    }
}

fn parse(text: &str, source: &SourceAnchor) -> Result<Claim<SamplerAuditInput>> {
    check_source(text, source, "sampler audit")?;
    let doc = parse_subset(text).map_err(|error| bad(error.line, error.reason))?;
    if doc.rows.len() > MAX_PAIRS + (2 * MAX_PAIRS) * (2 * MAX_PAIRS + 1) / 2 {
        return Err(bad(1, "sampler audit exceeds its bounded row population"));
    }
    let top = fields(
        &doc.top,
        &[
            "schema",
            "boundary",
            "sampler",
            "reference",
            "element",
            "measurand",
            "dry_basis",
            "assay_unit",
            "complete",
            "same_physical_lot_pairs",
            "distinct_lots",
            "constant_additive_difference",
            "known_gaussian_error_covariance",
            "error_model_basis",
            "global_chi_square_limit",
        ],
        &[],
        1,
    )?;
    if get(&top, "schema")?.0 != SCHEMA {
        return Err(bad(1, format!("schema must be {SCHEMA}")));
    }
    if get(&top, "assay_unit")?.0 != "mass_fraction" {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "sampler audit requires explicit mass_fraction assays and fraction2 covariance",
        ));
    }
    for key in [
        "complete",
        "same_physical_lot_pairs",
        "distinct_lots",
        "constant_additive_difference",
        "known_gaussian_error_covariance",
    ] {
        if get(&top, key)?.0 != "true" {
            return Err(Refusal::new(
                RefusalCode::NoClaimInDomain201,
                format!("sampler audit requires an explicit {key} = true declaration"),
            ));
        }
    }
    if get(&top, "sampler")?.0 == get(&top, "reference")?.0 {
        return Err(Refusal::new(
            RefusalCode::NonIdentifiableAttribution104,
            "a sampler cannot supply its own independent comparison identity",
        ));
    }
    let element = get(&top, "element")?.0;
    let bytes = element.as_bytes();
    if !(1..=2).contains(&bytes.len())
        || !bytes[0].is_ascii_uppercase()
        || (bytes.len() == 2 && !bytes[1].is_ascii_lowercase())
    {
        return Err(bad(
            get(&top, "element")?.1,
            "element must be a case-sensitive elemental symbol",
        ));
    }
    let mut pairs = BTreeMap::new();
    let mut locators = BTreeSet::new();
    for row in doc.rows.iter().filter(|row| row.table == "pair") {
        let f = fields(
            &row.fields,
            &[
                "id",
                "start_ns",
                "end_ns",
                "sampler_value",
                "reference_value",
                "sampler_source",
                "reference_source",
            ],
            &[],
            row.line,
        )?;
        let id = get(&f, "id")?.0;
        if id.contains('/') {
            return Err(bad(row.line, "lot ids cannot contain /"));
        }
        let interval = ValidTime {
            start_ns: integer(get(&f, "start_ns")?)?,
            end_ns: integer(get(&f, "end_ns")?)?,
        };
        if interval.start_ns > interval.end_ns {
            return Err(bad(row.line, "paired physical interval is reversed"));
        }
        let sampler = quantity(get(&f, "sampler_value")?)?;
        let reference = quantity(get(&f, "reference_value")?)?;
        for value in [sampler, reference] {
            if value.signum() < 0 || arithmetic(value.checked_cmp(ONE))?.is_gt() {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "paired assays must be fractions in [0, 1]",
                ));
            }
        }
        for key in ["sampler_source", "reference_source"] {
            if !locators.insert(get(&f, key)?.0) {
                return Err(bad(
                    row.line,
                    "an observation source locator appears more than once",
                ));
            }
        }
        let pair = PairedAssay {
            id: id.into(),
            interval,
            sampler,
            reference,
            sampler_source: get(&f, "sampler_source")?.0.into(),
            reference_source: get(&f, "reference_source")?.0.into(),
        };
        if pairs.insert(id.to_owned(), pair).is_some() {
            return Err(bad(row.line, "duplicate physical lot id"));
        }
    }
    if !(2..=MAX_PAIRS).contains(&pairs.len()) {
        return Err(bad(
            1,
            format!("sampler audit requires 2 through {MAX_PAIRS} distinct paired lots"),
        ));
    }
    let pairs: Vec<_> = pairs.into_values().collect();
    let keys: Vec<_> = pairs
        .iter()
        .flat_map(|pair| {
            [
                format!("{}/sampler", pair.id),
                format!("{}/reference", pair.id),
            ]
        })
        .collect();
    let n = keys.len();
    let mut covariance = vec![ZERO; n * n];
    let mut seen = BTreeSet::new();
    for row in &doc.rows {
        match row.table.as_str() {
            "pair" => continue,
            "covariance" => {}
            _ => return Err(bad(row.line, format!("unsupported table {}", row.table))),
        }
        let f = fields(&row.fields, &["left", "right", "fraction2"], &[], row.line)?;
        let index = |key| -> Result<usize> {
            let named = get(&f, key)?.0;
            keys.iter()
                .position(|candidate| candidate == named)
                .ok_or_else(|| bad(row.line, format!("unknown covariance coordinate {named}")))
        };
        let (i, j) = (index("left")?, index("right")?);
        if !seen.insert((i.min(j), i.max(j))) {
            return Err(bad(row.line, "duplicate covariance pair"));
        }
        let value = quantity(get(&f, "fraction2")?)?;
        covariance[i * n + j] = value;
        covariance[j * n + i] = value;
    }
    if seen.len() != n * (n + 1) / 2 {
        return Err(bad(
            1,
            "every unordered raw covariance pair, including diagonal and zero cross terms, must be declared",
        ));
    }
    let limit = quantity(get(&top, "global_chi_square_limit")?)?;
    if limit.signum() <= 0 {
        return Err(bad(1, "global_chi_square_limit must be positive"));
    }
    let value = SamplerAuditInput {
        boundary: get(&top, "boundary")?.0.into(),
        sampler: get(&top, "sampler")?.0.into(),
        reference: get(&top, "reference")?.0.into(),
        element: element.into(),
        measurand: get(&top, "measurand")?.0.into(),
        dry_basis: get(&top, "dry_basis")?.0.into(),
        error_model_basis: get(&top, "error_model_basis")?.0.into(),
        pairs,
        covariance_fraction2: covariance,
        global_chi_square_limit: limit,
    };
    let tag = value.canonical_tag();
    Ok(declared(value, &tag, INPUT_METRIC, AdditivityClass::NonAdditive, source,
        "complete matched assay population, original source locators, full raw covariance and constant-difference model".into()))
}

// The existing WLS owner enforces d_0 = d_1 = ... = d_(n-1). This is the common
// mean GLS estimator (1' C^-1 d)/(1' C^-1 1), with variance 1/(1' C^-1 1).
// No observed residual variance rescales the supplied covariance.
fn fit(input: &SamplerAuditInput) -> Result<SamplerAuditSummary> {
    let n = input.pairs.len();
    let raw_n = 2 * n;
    let raw_covariance: Vec<_> = input
        .covariance_fraction2
        .iter()
        .copied()
        .map(number)
        .collect::<Result<_>>()?;
    let mut difference_map = vec![0.0; n * raw_n];
    for i in 0..n {
        difference_map[i * raw_n + 2 * i] = 1.0;
        difference_map[i * raw_n + 2 * i + 1] = -1.0;
    }
    let covariance = propagate_linear_covariance(&raw_covariance, &difference_map, raw_n, n)?;
    let differences: Vec<_> = input
        .pairs
        .iter()
        .map(|pair| arithmetic(pair.sampler.checked_sub(pair.reference)))
        .collect::<Result<_>>()?;
    let observed: Vec<_> = differences
        .iter()
        .enumerate()
        .map(|(i, &q)| {
            let value = number(q)?;
            let loss = arithmetic(q.checked_sub(represented_rational(value)?))?
                .to_f64()
                .abs();
            if loss > covariance[i * n + i].sqrt() * 1e-6 {
                return Err(numerical(
                    "paired difference conversion exceeds one-millionth-sigma numerical budget",
                ));
            }
            Ok(value)
        })
        .collect::<Result<_>>()?;
    let mut constraints = vec![0.0; (n - 1) * n];
    for row in 0..n - 1 {
        constraints[row * n] = 1.0;
        constraints[row * n + row + 1] = -1.0;
    }
    let result = reconcile_linear(&observed, &covariance, &constraints, &vec![0.0; n - 1])?;
    let bias = result.estimates[0];
    let variance = result.posterior_covariance[0];
    if !bias.is_finite() || !variance.is_finite() || variance <= 0.0 {
        return Err(numerical(
            "sampler bias or its positive conditional variance is unrepresentable",
        ));
    }
    let se = variance.sqrt();
    let radius = norm_inv(0.975) * se;
    let interval = [bias - radius, bias + radius];
    if interval.iter().any(|v| !v.is_finite()) || interval[0] == bias || interval[1] == bias {
        return Err(numerical(
            "sampler bias normal interval loses numerical range",
        ));
    }
    let count = ExactQty::from_integer(n as i128);
    let sum = differences
        .iter()
        .try_fold(ZERO, |sum, q| arithmetic(sum.checked_add(*q)))?;
    let mean = arithmetic(sum.checked_div(count))?;
    let squared = differences.iter().try_fold(ZERO, |sum, q| {
        let centered = arithmetic(q.checked_sub(mean))?;
        arithmetic(sum.checked_add(arithmetic(centered.checked_mul(centered))?))
    })?;
    let descriptive_variance =
        arithmetic(squared.checked_div(ExactQty::from_integer(n as i128 - 1)))?;
    let pairs = input
        .pairs
        .iter()
        .enumerate()
        .map(|(i, pair)| PairDiagnostic {
            id: pair.id.clone(),
            exact_difference: differences[i],
            difference_standard_deviation: Difference::new(covariance[i * n + i].sqrt()),
            residual: Difference::new(observed[i] - bias),
        })
        .collect();
    Ok(SamplerAuditSummary {
        differential_bias: Difference::new(bias),
        conditional_variance: DifferenceVariance::new(variance),
        conditional_standard_error: Difference::new(se),
        conditional_normal_95_interval: interval.map(Difference::new),
        descriptive_mean: mean,
        descriptive_sample_variance: descriptive_variance,
        difference_covariance: covariance
            .into_iter()
            .map(DifferenceVariance::new)
            .collect(),
        pairs,
        chi_square: ChiSquare::new(result.chi_square),
        degrees_of_freedom: result.degrees_of_freedom,
    })
}

pub fn evaluate(text: &str, source: &SourceAnchor) -> Result<SamplerAuditReceipt> {
    let input = parse(text, source)?;
    let mut receipt = SamplerAuditReceipt {
        submitted_worksheet: text.into(),
        source: source.clone(),
        input,
        diagnostics: None,
        claim: None,
        refusal: None,
        digest: String::new(),
    };
    match fit(&receipt.input.value) {
        Ok(summary) => {
            if !(-1.0..=1.0).contains(&summary.differential_bias.value()) {
                receipt.refusal = Some(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "the fitted sampler-minus-reference mass fraction leaves [-1, 1]; retain diagnostics without clamping or admitting the offset",
                ));
            } else if summary.chi_square.value()
                > number(receipt.input.value.global_chi_square_limit)?
            {
                receipt.refusal = Some(Refusal::new(
                    RefusalCode::NoClaimInDomain201,
                    "paired assays exceed the declared chi-square limit for one constant sampler-minus-reference offset; retain all pairs and investigate the model",
                ));
            }
            receipt.diagnostics = Some(summary);
        }
        Err(refusal) => receipt.refusal = Some(refusal),
    }
    let mut enc = Encoder::new_frame(*b"SMAR", 1);
    enc.put_str(&receipt.input.value.canonical_tag());
    put_source_envelope(&mut enc, &receipt.input, 0);
    enc.put_str(&receipt.diagnostics_json());
    if let Some(refusal) = &receipt.refusal {
        enc.put_str(refusal.code);
        enc.put_str(&refusal.what);
    }
    receipt.digest = blake3_hash(&enc.finish()).to_hex();
    if receipt.refusal.is_none()
        && let Some(summary) = &receipt.diagnostics
    {
        let mut metadata = Metadata::new();
        metadata.include(&receipt.input)?;
        receipt.claim = Some(metadata.into_claim(OUTPUT_METRIC, summary.clone(), &receipt.digest));
    }
    Ok(receipt)
}

impl SamplerAuditReceipt {
    fn diagnostics_json(&self) -> String {
        let Some(s) = &self.diagnostics else {
            return "null".into();
        };
        let rows = s.pairs.iter().map(|p| format!(
            r#"{{"id":{},"exact_difference":{},"difference_standard_deviation":{},"residual":{}}}"#,
            quoted(&p.id), exact(p.exact_difference), p.difference_standard_deviation.value(), p.residual.value(),
        )).collect::<Vec<_>>().join(",");
        let covariance = s
            .difference_covariance
            .iter()
            .map(|v| v.value().to_string())
            .collect::<Vec<_>>()
            .join(",");
        format!(
            concat!(
                "{{\"unit\":\"mass_fraction\",\"differential_bias\":{},\"conditional_variance\":{},",
                "\"conditional_standard_error\":{},\"conditional_normal_95_interval\":[{},{}],",
                "\"descriptive_mean\":{},\"descriptive_sample_variance\":{},",
                "\"difference_covariance_fraction2\":[{}],\"chi_square\":{},\"degrees_of_freedom\":{},\"pairs\":[{}]}}"
            ),
            s.differential_bias.value(),
            s.conditional_variance.value(),
            s.conditional_standard_error.value(),
            s.conditional_normal_95_interval[0].value(),
            s.conditional_normal_95_interval[1].value(),
            exact(s.descriptive_mean),
            exact(s.descriptive_sample_variance),
            covariance,
            s.chi_square.value(),
            s.degrees_of_freedom,
            rows
        )
    }
    pub fn to_json(&self) -> String {
        let input = &self.input.value;
        let pairs = input.pairs.iter().map(|p| format!(
            r#"{{"id":{},"start_ns":"{}","end_ns":"{}","sampler":{},"reference":{},"sampler_source":{},"reference_source":{}}}"#,
            quoted(&p.id), p.interval.start_ns, p.interval.end_ns, exact(p.sampler), exact(p.reference),
            quoted(&p.sampler_source), quoted(&p.reference_source),
        )).collect::<Vec<_>>().join(",");
        let order = input
            .pairs
            .iter()
            .flat_map(|p| {
                [
                    quoted(&format!("{}/sampler", p.id)),
                    quoted(&format!("{}/reference", p.id)),
                ]
            })
            .collect::<Vec<_>>()
            .join(",");
        let covariance = input
            .covariance_fraction2
            .iter()
            .copied()
            .map(exact)
            .collect::<Vec<_>>()
            .join(",");
        let refusal = self.refusal.as_ref().map_or_else(
            || "null".into(),
            |r| {
                format!(
                    r#"{{"code":{},"what":{}}}"#,
                    quoted(r.code),
                    quoted(&r.what)
                )
            },
        );
        format!(
            concat!(
                "{{\"schema\":\"fmine.plant-sampler-audit-result.v1\",\"digest\":{},\"submitted_worksheet\":{},",
                "\"source\":{{\"path\":{},\"sha256\":{}}},\"boundary\":{},\"sampler\":{},\"reference\":{},",
                "\"element\":{},\"measurand\":{},\"dry_basis\":{},\"error_model_basis\":{},",
                "\"global_chi_square_limit\":{},\"coordinate_order\":[{}],\"raw_covariance_fraction2\":[{}],",
                "\"source_pairs\":[{}],\"input_claim\":{},\"diagnostics\":{},\"admitted_claim\":{},\"refusal\":{}}}"
            ),
            quoted(&self.digest),
            quoted(&self.submitted_worksheet),
            quoted(&self.source.artifact_path),
            quoted(&Digest32(self.source.artifact_sha256).to_hex()),
            quoted(&input.boundary),
            quoted(&input.sampler),
            quoted(&input.reference),
            quoted(&input.element),
            quoted(&input.measurand),
            quoted(&input.dry_basis),
            quoted(&input.error_model_basis),
            exact(input.global_chi_square_limit),
            order,
            covariance,
            pairs,
            claim_json(&self.input),
            self.diagnostics_json(),
            self.claim
                .as_ref()
                .map_or_else(|| "null".into(), claim_json),
            refusal
        )
    }
    pub fn to_markdown(&self) -> String {
        // Cell escaping is local to presentation; the original source remains byte-bound in JSON.
        let cell = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('|', "\\|")
        };
        let input = &self.input.value;
        let mut out = format!(
            "# Sampler differential-bias audit\n\n{} · {} minus {} · {} / {}\n\n",
            cell(&input.boundary),
            cell(&input.sampler),
            cell(&input.reference),
            cell(&input.element),
            cell(&input.measurand)
        );
        if let Some(s) = &self.diagnostics {
            let _ = writeln!(
                out,
                "Common additive difference: **{:.8} mass fraction**. Conditional standard error: {:.8}. Conditional 95% normal interval: [{:.8}, {:.8}].\n\nChi-square: {:.6} on {} degrees of freedom; declared limit: {} / {}.\n",
                s.differential_bias.value(),
                s.conditional_standard_error.value(),
                s.conditional_normal_95_interval[0].value(),
                s.conditional_normal_95_interval[1].value(),
                s.chi_square.value(),
                s.degrees_of_freedom,
                input.global_chi_square_limit.num(),
                input.global_chi_square_limit.den()
            );
            out.push_str("| Lot | Exact sampler − reference | Declared difference SD | Residual after common offset |\n|---|---:|---:|---:|\n");
            for p in &s.pairs {
                let _ = writeln!(
                    out,
                    "| {} | {} / {} | {:.8} | {:.8} |",
                    cell(&p.id),
                    p.exact_difference.num(),
                    p.exact_difference.den(),
                    p.difference_standard_deviation.value(),
                    p.residual.value()
                );
            }
        }
        if let Some(refusal) = &self.refusal {
            let _ = writeln!(
                out,
                "\n**Refused {}:** {}\n",
                refusal.code,
                cell(&refusal.what)
            );
        }
        let _ = writeln!(
            out,
            "\n{NO_CLAIM}\n\nSource: {} · SHA-256 `{}`",
            cell(&self.source.artifact_path),
            Digest32(self.source.artifact_sha256).to_hex()
        );
        out
    }
}
