//! Exact production GEO from declared worksheets or registered filing readings (BD-062).
//! Determinism: Exact

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::definitions::geo::{self, source, worksheet};
use fmine_metrics::guidance::Period;
use fmine_public::sources::{is_issuer_name, load_issuer_profile};
use fmine_public::transcribe::load_transcription_quantities_for_period_as_of;

use crate::{Envelope, NextAction, json_string as j, worksheet_input};

const MAX_BYTES: u64 = 1024 * 1024;
pub const USAGE: &str = "metrics geo --input <worksheet.toml> | --issuer <key> --document <registered.pdf> --series <key> --period YYYYFY|YYYYHn|YYYYQn --as-of YYYY-MM-DD [--rounding closed-half-step]";
pub const ROBOT_DOCS_JSON: &str = concat!(
    r#"{"schema":"fmine.geo-worksheet.v1","filing_schema":"fmine.production-geo.filing.v1","rounding_schema":"fmine.production-geo.filing.v2","modes":{"declared":"--input <worksheet.toml>; regular UTF-8 TOML, at most 1 MiB; exact submitted bytes SHA-256 bound","filing":"--issuer <key> --document <registered.pdf> --series <key> --period YYYYFY|YYYYHn|YYYYQn --as-of YYYY-MM-DD; registered financial filing with verified bytes, FACT publication evidence, two agreeing readers and complete selected role population"},"#,
    r#""fields":["schema","issuer","subject","period","ownership","basis","population","currency","metals","reference_deck","reference_version"],"optional_fields":["ownership_share"],"quantity_rows":["metal","unit","amount"],"deck_rows":["id","version","basis","currency","gold_price_per_oz"],"optional_deck_fields":["copper_price_per_lb","silver_price_per_oz"],"values":"Quoted strings; exact decimal or n/d amounts; period YYYYFY/YYYYQn/YYYYHn; full ownership without a share or attributable ownership with a share; comma-separated metals gold,copper,silver; worksheet gold and silver quantities use oz, copper uses lb","population":"Every declared metal requires exactly one quantity and its positive price in every deck; omitted metals are explicitly outside the population","decks":"Worksheet: two to sixty-four named/versioned decks including the explicit reference. Filing: one reference and one comparison deck. Currency matches the physical scope; no implicit mass, ownership or FX conversion","#,
    r#""filing_rows":"Quantity keys <series>_<role>; roles gold_produced, copper_produced, silver_produced, reference_gold_price, reference_copper_price, reference_silver_price, comparison_gold_price, comparison_copper_price, comparison_silver_price. Every selected metal needs production and both prices; both gold prices are always required. Undeclared metal roles refuse","filing_basis":"Semicolon-separated subject, ownership, basis, population, currency, metals, reference_deck, reference_version, reference_basis, comparison_deck, comparison_version, comparison_basis, definition_page, definition_table, definition_row, definition_col; optional ownership_share. All scope and deck fields agree across readings","filing_units":"Gold/silver: oz, koz or Moz; copper: lb, klb or Mlb. Decimal scales convert exactly with raw tokens and printed precision retained. Prices remain currency/oz or currency/lb; no tonne conversion","rounding":"Optional filing-only --rounding closed-half-step explicitly assumes closed nearest-half-step boxes. v2 retains the entire v1 point report and adds exact GEO and signed difference bounds, original/admitted operand boxes, and a separate digest. Shared production and each gold denominator remain shared; these are conditional arithmetic enclosures, not inferred issuer conventions or confidence intervals","output":"Exact GEO ounces, each metal contribution and differences from the reference on unchanged physical quantities, canonical input/output Claims and digest; filing reports also retain every agreeing reading, definition citation and source binding digest","evidence":"Worksheets and synthetic filing examples are Assumed, Internal, uncalibrated. Public filing values remain issuer assertions. By default printed precision is retained without propagation; explicit rounding adds conditional arithmetic enclosures; no independent completeness, calibration or disclosure authority is established","example":"crates/xtask/testdata/production_geo.toml"}"#,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Worksheet {
        input: PathBuf,
    },
    Filing {
        issuer: String,
        document: String,
        series: String,
        period: Period,
        as_of: String,
        closed_half_step: bool,
    },
}

/// Common output/workspace options are removed by the main router.
pub fn parse(args: &[String]) -> Result<Command, String> {
    if args.first().map(String::as_str) != Some("metrics")
        || args.get(1).map(String::as_str) != Some("geo")
    {
        return Err(USAGE.into());
    }
    let mut fields = BTreeMap::new();
    let mut i = 2;
    while i < args.len() {
        let flag = args[i].as_str();
        if !matches!(
            flag,
            "--input"
                | "--issuer"
                | "--document"
                | "--series"
                | "--period"
                | "--as-of"
                | "--rounding"
        ) {
            return Err(format!("metrics geo: unsupported option {flag}; {USAGE}"));
        }
        let value = args
            .get(i + 1)
            .filter(|value| !value.trim().is_empty() && !value.starts_with("--"))
            .ok_or_else(|| format!("metrics geo: missing value for {flag}"))?;
        if fields.insert(flag, value.as_str()).is_some() {
            return Err(format!("metrics geo: duplicate {flag}"));
        }
        i += 2;
    }
    if let Some(input) = fields.get("--input") {
        if fields.len() != 1 {
            return Err("metrics geo --input cannot be mixed with filing selectors".into());
        }
        return Ok(Command::Worksheet {
            input: PathBuf::from(input),
        });
    }
    let required = |key| {
        fields
            .get(key)
            .copied()
            .ok_or_else(|| format!("metrics geo requires {key}; {USAGE}"))
    };
    let issuer = required("--issuer")?;
    if !is_issuer_name(issuer) {
        return Err("metrics geo --issuer requires a registered issuer key".into());
    }
    let series = required("--series")?;
    if !source::valid_series(series) {
        return Err(
            "metrics geo --series requires 1..128 lowercase letters, digits or underscores".into(),
        );
    }
    let period = source::period(required("--period")?)
        .filter(|period| period.year >= 1900)
        .ok_or("metrics geo --period requires YYYYFY, YYYYH1..H2 or YYYYQ1..Q4, year 1900..9999")?;
    let as_of = required("--as-of")?;
    if !fmine_registry::sources::is_date(as_of) {
        return Err("metrics geo --as-of requires YYYY-MM-DD".into());
    }
    let closed_half_step = match fields.get("--rounding").copied() {
        None => false,
        Some("closed-half-step") => true,
        _ => return Err("metrics geo --rounding requires closed-half-step".into()),
    };
    Ok(Command::Filing {
        issuer: issuer.into(),
        document: required("--document")?.into(),
        series: series.into(),
        period,
        as_of: as_of.into(),
        closed_half_step,
    })
}

fn worksheet_envelope(input: &Path, root: &Path) -> Result<Envelope, Refusal> {
    let (text, anchor) = worksheet_input::read(&root.join(input), "GEO worksheet", MAX_BYTES)?;
    let receipt = worksheet::evaluate(&text, anchor.clone())?;
    let payload = format!(
        "{{\"schema\":\"{}\",\"mode\":\"declared_production_geo\",\"source\":{},\"receipt\":{}}}",
        worksheet::SCHEMA,
        worksheet_input::source_json(&anchor, text.len()),
        receipt.to_json()
    );
    let mut envelope = Envelope::ok("metrics geo", payload, Vec::new());
    envelope.no_claim = Some(geo::NO_CLAIM);
    envelope.warnings.push(
        "Declared production quantities and price decks are Assumed, Internal and uncalibrated."
            .into(),
    );
    envelope.rendered_markdown = Some(receipt.to_markdown());
    Ok(envelope)
}

fn filing_envelope(
    issuer: &str,
    document: &str,
    series: &str,
    period: Period,
    as_of: &str,
    closed_half_step: bool,
    root: &Path,
) -> Result<Envelope, Refusal> {
    let bad = |code, detail| Refusal::new(code, format!("production GEO: {detail}"));
    let profile = load_issuer_profile(root, issuer)?;
    let selected = profile
        .documents
        .iter()
        .filter(|row| row.file == document)
        .collect::<Vec<_>>();
    let [document] = selected.as_slice() else {
        return Err(bad(
            RefusalCode::NoClaimInDomain201,
            "exactly one explicitly selected registered document is required",
        ));
    };
    if document.published_at.as_str() > as_of {
        return Err(bad(
            RefusalCode::AssayLookahead108,
            "selected filing was published after the evidence cut",
        ));
    }
    let period_label = fmine_metrics::mirror::transcriptions::period_label(period);
    let loaded = load_transcription_quantities_for_period_as_of(
        &profile,
        root,
        as_of,
        &source::quantities(series),
        Some(&document.file),
        &period_label,
    )?
    .ok_or_else(|| {
        bad(
            RefusalCode::NotObservable202,
            "selected issuer has no transcription registry",
        )
    })?;
    if !loaded.agreement.is_consistent() || !loaded.agreement.single_reader.is_empty() {
        return Err(bad(
            RefusalCode::NotObservable202,
            "complete independent reader agreement is required for every selected GEO role",
        ));
    }
    let report = source::evaluate(issuer, series, period, document, &loaded.agreement.accepted)?;
    let (schema, report_json, markdown) = if closed_half_step {
        let report = report.with_closed_half_step_rounding()?;
        (
            source::rounding::SCHEMA,
            report.to_json(),
            report.to_markdown(),
        )
    } else {
        (source::SCHEMA, report.to_json(), report.to_markdown())
    };
    let payload = format!(
        "{{\"schema\":{},\"mode\":\"registered_filing\",\"selection\":{{\"issuer\":{},\"document\":{},\"series\":{},\"period\":{},\"as_of\":{},\"transcription_registry\":{}}},\"report\":{}}}",
        j(schema),
        j(issuer),
        j(&document.file),
        j(series),
        j(&period_label),
        j(as_of),
        j(&loaded.registry),
        report_json
    );
    let mut envelope = Envelope::ok("metrics geo", payload, Vec::new());
    envelope.no_claim = Some(geo::NO_CLAIM);
    if closed_half_step {
        envelope.warnings.push(
            "GEO bounds assume closed half-step rounding; they are not confidence intervals."
                .into(),
        );
    }
    envelope.rendered_markdown = Some(if issuer == fmine_public::synthetic::SYNTHETIC_ISSUER {
        const NOTE: &str = "Synthetic filing example with invented inputs.";
        envelope.warnings.push(NOTE.into());
        format!("{NOTE}\n\n{markdown}")
    } else {
        markdown
    });
    Ok(envelope)
}

pub fn execute(command: &Command, root: &Path) -> Envelope {
    let result = match command {
        Command::Worksheet { input } => worksheet_envelope(input, root),
        Command::Filing {
            issuer,
            document,
            series,
            period,
            as_of,
            closed_half_step,
        } => filing_envelope(
            issuer,
            document,
            series,
            *period,
            as_of,
            *closed_half_step,
            root,
        ),
    };
    result.unwrap_or_else(|refusal| {
        Envelope::refused(
            "metrics geo",
            refusal,
            vec![NextAction::new(
                "fmine robot-docs",
                "inspect production-GEO worksheet or filing selectors, populations, units and price-deck requirements",
            )],
        )
    })
}
