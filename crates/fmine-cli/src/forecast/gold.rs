//! DESIGN (bd-1k70.2, §10.4 / §20.4). Freeze a single-stream F2 interval before
//! exposure. Replay both the registry and the worksheet from the journal's own bytes.
//! Determinism: DeterministicPerIsa at the binary64 scoring boundary.

use std::{collections::BTreeMap, fmt::Write as _, path::Path};

use fmine_calib::{
    CoverageMonitorAssessment,
    ledger::{
        investigation::{InvestigationTrigger, MonitorKind, ResolutionKind},
        segments::ForecastMetadata,
    },
    record::Quarter,
};
use fmine_claim::forecast_journal::MAX_OPERATION_BYTES;
use fmine_flow::ffactors::FFactorDefinition;
use fmine_io::forecast::{decode_hex_field, encode_hex_field};
use fmine_registry::toml_subset::TomlDoc;

use super::{
    Digest32, ExactQty, ForecastPayload, OutcomeCitation, OutcomeKind, Qty, Refusal, RefusalCode,
    Replay, Row, absent, identifier, invalid, js, live, parse_subset, sha256,
};
use crate::{
    recon::{
        fraction,
        pack::{self, kg},
    },
    worksheet_input::{self, markdown_cell},
};

pub(crate) const ROBOT_DOCS_JSON: &str = concat!(
    r#"{"operation":"v20","outcome_operation":"v21","scope":"F2_metal_au@v1 on one open_pit_standard stream, project_100_pct, UTC calendar quarters","#,
    r#""register":"forecast journal register --request with [[gold_forecast]] and quoted id, model_key, author_role, site, stream, quarter (YYYYQn), lo, hi and nominal","#,
    r#""freeze":"Before the first quarter use gold-pack-f2/v1, eligible_sources = gold-pack, monitor_support = <site> / <stream> / project_100_pct / F2_metal_au@v1 and the complete consecutive coverage monitor order","#,
    r#""outcome":"forecast journal outcome --request with [[gold_outcome]] and quoted forecast, cohort, input, available_at, vintage. Add integer supersedes for a restatement. The writer retains the pack and binds the F2 Claim for mill feed / stock-adjusted delivery. Compare f2_claims.root with recon run on the same bytes.","#,
    r#""inspect":"gold_coverage groups consumed original observations by site-quarter and counts logged false alarms separately from pending investigations. Reviewer declarations are unverified.","#,
    r#""example_pack":"tests/recon/gold_pack.toml","limits":"Synthetic example. Supplied facts and availability are unverified. No backdating. Each retained operation must fit 64 KiB."}"#
);

const REGISTER: &[&str] = &[
    "id",
    "model_key",
    "author_role",
    "site",
    "stream",
    "quarter",
    "lo",
    "hi",
    "nominal",
];
const OBSERVE: &[&str] = &[
    "forecast",
    "cohort",
    "input",
    "available_at",
    "vintage",
    "supersedes",
];
const SOURCE: &str = "gold-pack";
const RULE: &str = "gold-pack-f2/v1";

#[derive(Debug)]
pub(super) struct Target {
    site: String,
    stream: String,
    quarter: Quarter,
    pub start_ns: i64,
    registry: Digest32,
    definitions: Vec<FFactorDefinition>,
    cohort: Option<Digest32>,
}

#[derive(Debug)]
pub(super) struct Admission {
    balance: pack::Balance,
    printed: ExactQty,
    worksheet: Digest32,
    evidence: String,
    pub markdown: String,
    pub claim: Option<fmine_claim::ClaimId>,
    pub ratio: ExactQty,
}

impl Admission {
    pub fn json(&self) -> String {
        self.evidence.clone()
    }

    /// DESIGN (bd-7ehc.2). Compare the declared numbers, not the content-addressed
    /// IDs. An edit to another quarter also changes the digest of this worksheet.
    fn revision(&self, seq: u64, new: &pack::CheckedQuarter<'_>) -> (String, String) {
        let (a, b) = (&self.balance, &new.balance);
        let mut changes = Vec::new();
        let mut md = format!(
            "\nCompared with event {seq} (worksheet SHA-256 {}), delivery {} → {} kg Au, F2 {} → {}.\n",
            self.worksheet,
            kg(a.delivered),
            kg(b.delivered),
            fraction(self.ratio),
            fraction(new.f2)
        );
        for (key, label, old, current) in [
            ("grade_control_au_kg", "Grade control (kg Au)", a.gc, b.gc),
            (
                "opening_au_kg",
                "Opening stock (kg Au)",
                a.opening,
                b.opening,
            ),
            (
                "closing_au_kg",
                "Closing stock (kg Au)",
                a.closing,
                b.closing,
            ),
            ("mill_feed_au_kg", "Mill feed (kg Au)", a.mill, b.mill),
            (
                "pack_f2_ratio",
                "Printed F2 (comparison only)",
                self.printed,
                new.pack_f2,
            ),
        ] {
            if old != current {
                changes.push(format!(
                    r#"{{"field":"{key}","before":"{}","after":"{}"}}"#,
                    fraction(old),
                    fraction(current),
                ));
                let _ = writeln!(md, "- {label} changed from {} to {}.", kg(old), kg(current));
            }
        }
        if changes.is_empty() {
            md.push_str("The four mass inputs and printed F2 are unchanged for this quarter.\n");
        }
        let json = format!(
            r#","f2_revision":{{"supersedes":{seq},"previous_worksheet_sha256":"{}","previous_claim_id":{},"previous_delivered_au_kg":"{}","previous_ratio":"{}","changes":[{}]}}"#,
            self.worksheet,
            self.claim
                .map_or_else(|| "null".into(), |id| js(&id.to_string())),
            fraction(a.delivered),
            fraction(self.ratio),
            changes.join(","),
        );
        (json, md)
    }
}

fn mismatch(detail: &str) -> Refusal {
    Refusal::new(RefusalCode::SupportMismatch102, detail)
}

fn nanos(seconds: Option<i64>) -> Result<i64, Refusal> {
    seconds
        .and_then(|s| s.checked_mul(1_000_000_000))
        .ok_or_else(|| invalid("quarter outside journal clock range"))
}

pub(super) fn prepare(
    root: &Path,
    path: &Path,
    ordinary: &'static str,
    state: &Replay,
) -> Result<(String, &'static str), Refusal> {
    let request = live::read_request(&root.join(path))?;
    let doc = parse_subset(&request).map_err(|e| invalid(e.to_string()))?;
    let [record] = doc.rows.as_slice() else {
        return Err(invalid("expected a single journal request table"));
    };
    if !doc.top.is_empty() {
        return Err(invalid("journal request cannot contain top-level fields"));
    }
    let row = Row(record);
    let (table, input) = match (ordinary, record.table.as_str()) {
        ("forecast", "gold_forecast") => {
            row.allowed(REGISTER, &[])?;
            ("gold_forecast", "registries/ffactors.toml")
        }
        ("outcome", "gold_outcome") => {
            row.allowed(OBSERVE, &[])?;
            ("gold_outcome", row.string("input")?)
        }
        _ => return Ok((request, ordinary)),
    };
    let (bytes, source) =
        worksheet_input::read_bytes(&root.join(input), table, (MAX_OPERATION_BYTES / 2) as u64)?;
    let mut stored = format!(
        "{request}\nretained_sha256 = \"{}\"\nretained_hex = \"{}\"\n",
        Digest32(source.artifact_sha256),
        encode_hex_field(&bytes)
    );
    if table == "gold_outcome" {
        let id = target_id(state, &row)?;
        let target = &state.gold_targets[&id];
        let text = std::str::from_utf8(&bytes).map_err(|_| invalid("expected UTF-8 gold pack"))?;
        let doc = parse_subset(text).map_err(|e| invalid(e.to_string()))?;
        let selected = target.select(&doc, row.time("available_at")?)?;
        let claims = selected.f2_claims(Digest32(source.artifact_sha256), target.registry)?;
        let _ = writeln!(stored, "retained_f2_claim = \"{}\"", claims.ratio.claim_id);
    }
    Ok((stored, table))
}

fn retained(
    row: &Row<'_>,
    fields: &[&str],
    with_claim: bool,
) -> Result<(String, Digest32), Refusal> {
    let extra: &[&str] = if with_claim {
        &["retained_hex", "retained_sha256", "retained_f2_claim"]
    } else {
        &["retained_hex", "retained_sha256"]
    };
    row.allowed(fields, extra)?;
    let text = decode_hex_field(row.string("retained_hex")?)
        .and_then(|b| String::from_utf8(b).ok())
        .ok_or_else(|| invalid("expected hex-encoded UTF-8 gold evidence"))?;
    let digest = sha256(text.as_bytes());
    if digest != super::hex(row.string("retained_sha256")?)? {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "retained gold evidence differs from its source SHA-256",
        ));
    }
    Ok((text, digest))
}

pub(super) fn register(state: &mut Replay, row: Row<'_>, upper: i64) -> Result<(), Refusal> {
    let (text, registry) = retained(&row, REGISTER, false)?;
    let quarter = Quarter::parse(row.string("quarter")?)
        .ok_or_else(|| invalid("expected YYYYQ1 through YYYYQ4"))?;
    let target = Target {
        site: row.string("site")?.into(),
        stream: row.string("stream")?.into(),
        quarter,
        start_ns: nanos(quarter.start_utc())?,
        registry,
        definitions: pack::forecast_registry(&text)?,
        cohort: None,
    };
    if upper >= target.start_ns {
        return Err(live::late(
            "gold registration must precede the start of its quarter",
        ));
    }
    let alias = identifier(row.string("id")?)?;
    if state.forecasts.contains_key(alias) {
        return Err(Refusal::new(
            RefusalCode::FrozenRecordMutation507,
            "duplicate forecast alias",
        ));
    }
    let lo = row.number("lo")?;
    let hi = row.number("hi")?;
    if lo < 0.0 || lo >= hi {
        return Err(invalid(
            "F2 coverage needs a positive-width interval of nonnegative ratios",
        ));
    }
    let id = state.ledger.register_payload_with_metadata(
        row.string("model_key")?,
        upper,
        nanos(quarter.end_utc())?,
        ForecastPayload::Interval {
            lo: Qty::new(lo),
            hi: Qty::new(hi),
            nominal: Some(Qty::new(row.number("nominal")?)),
        },
        ForecastMetadata {
            family: RULE.into(),
            author_role: row.string("author_role")?.into(),
            domain: target.stream.clone(),
            horizon: quarter.to_string(),
            site: target.site.clone(),
            quantity: format!(
                "F2_metal_au@v1 open_pit_standard project_100_pct registry {}",
                target.registry
            ),
            unit: "ratio".into(),
        },
    )?;
    state.forecasts.insert(alias.into(), id);
    state.aliases.insert(id, alias.into());
    state.gold_targets.insert(id, target);
    Ok(())
}

#[derive(Debug)]
pub(super) struct Exposure {
    assessment: Digest32,
    crossing: bool,
}

/// DESIGN (bd-1k70.3). Only the contiguous original publication prefix contributes
/// exposure. A later assessment may extend that prefix but cannot count it twice.
pub(super) fn record_exposure(
    state: &mut Replay,
    monitor: &CoverageMonitorAssessment,
    digest: Digest32,
) {
    for (index, observation) in monitor.observations.iter().enumerate() {
        let id = observation.member.forecast_id;
        if state.gold_targets.contains_key(&id) {
            state.gold_exposure.entry(id).or_insert(Exposure {
                assessment: digest,
                crossing: monitor.snapshot.first_crossing == Some(index as u64 + 1),
            });
        }
    }
}

/// The current review log belongs to inspect. A historical assessment must never
/// acquire a later human disposition.
pub(super) fn inspection(state: &Replay) -> (String, String) {
    if state.gold_targets.is_empty() {
        return (String::new(), String::new());
    }
    let mut quarters = BTreeMap::<_, Vec<_>>::new();
    let (mut alarms, mut pending, mut logged) = (0, 0, 0);
    for (id, exposure) in &state.gold_exposure {
        let target = &state.gold_targets[id];
        let mut review = "no_alarm";
        if exposure.crossing {
            alarms += 1;
            let resolution = state
                .investigations
                .iter()
                .find_map(|case| match &case.trigger {
                    InvestigationTrigger::Forecast(t)
                        if t.monitor == MonitorKind::Coverage && t.member.forecast_id == *id =>
                    {
                        case.resolution.as_ref()
                    }
                    _ => None,
                });
            review = match resolution {
                Some(r) => {
                    logged += usize::from(r.kind == ResolutionKind::FalseAlarmLogged);
                    r.kind.as_str()
                }
                None => {
                    pending += 1;
                    "pending"
                }
            };
        }
        quarters
            .entry((&target.site, target.quarter))
            .or_default()
            .push(format!(
                r#"{{"forecast":{},"assessment":"{}","review":{}}}"#,
                js(state.alias(*id)),
                exposure.assessment,
                js(review)
            ));
    }
    let n = quarters.len();
    let rows = quarters
        .into_iter()
        .map(|((site, quarter), observations)| {
            format!(
                r#"{{"site":{},"quarter":"{quarter}","observations":[{}]}}"#,
                js(site),
                observations.join(",")
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let rate = if n == 0 {
        "null".into()
    } else {
        js(&format!("{logged}/{n}"))
    };
    let field = format!(
        r#","gold_coverage":{{"observed_site_quarters":{n},"first_crossings":{alarms},"pending_reviews":{pending},"logged_false_alarms":{logged},"logged_per_observed_site_quarter":{rate},"reviewer_identity_verified":false,"exposure":[{rows}]}}"#
    );
    let mut md = format!(
        "\n## Gold coverage reviews\n\n{alarms} first crossings over {n} distinct observed site-quarters. \
         {pending} await review. {logged} declared false alarms. Reviewer identities are unverified.\n"
    );
    if n != 0 {
        let _ = writeln!(
            md,
            "\nLogged false alarms per observed site-quarter = {logged}/{n}."
        );
    }
    (field, md)
}

pub(super) fn validate_cohort(state: &mut Replay, name: &str, upper: i64) -> Result<(), Refusal> {
    let cohort = state
        .cohorts
        .get(name)
        .and_then(|id| state.ledger.cohort(*id))
        .ok_or_else(|| absent("gold cohort missing"))?;
    let spec = &cohort.spec;
    let Some(first) = spec
        .members
        .iter()
        .find_map(|id| state.gold_targets.get(id))
    else {
        return Ok(());
    };
    let monitor = spec
        .policy
        .coverage_monitor
        .as_ref()
        .ok_or_else(|| invalid("quarterly gold requires a frozen coverage monitor"))?;
    let support = format!(
        "{} / {} / project_100_pct / F2_metal_au@v1",
        first.site, first.stream
    );
    if spec.resolution_rule != RULE
        || spec.eligible_sources != [SOURCE]
        || monitor.support != support
    {
        return Err(mismatch(
            "gold forecast requires gold-pack-f2/v1, gold-pack and the registered F2 support",
        ));
    }
    let mut next = None;
    for id in &monitor.order {
        let target = state
            .gold_targets
            .get(id)
            .ok_or_else(|| mismatch("cannot pool gold and ordinary forecasts"))?;
        if upper >= target.start_ns {
            return Err(live::late(
                "gold cohort freeze must precede every physical quarter",
            ));
        }
        if target.cohort.is_some()
            || target.registry != first.registry
            || target.site != first.site
            || target.stream != first.stream
            || next.is_some_and(|q| q != target.quarter)
        {
            return Err(mismatch(
                "gold coverage requires consecutive unpooled quarters on one site, stream and registry",
            ));
        }
        next = Some(target.quarter.next());
    }
    for id in &spec.members {
        state
            .gold_targets
            .get_mut(id)
            .ok_or_else(|| absent("missing gold target"))?
            .cohort = Some(cohort.digest);
    }
    Ok(())
}

fn target_id(state: &Replay, row: &Row<'_>) -> Result<super::ObjectId, Refusal> {
    let id = state.forecast_id(row.string("forecast")?)?;
    let target = state
        .gold_targets
        .get(&id)
        .ok_or_else(|| mismatch("expected a gold forecast"))?;
    let cohort = state
        .cohorts
        .get(row.string("cohort")?)
        .ok_or_else(|| absent("gold cohort not frozen"))?;
    if target.cohort != Some(*cohort) {
        return Err(mismatch("gold forecast outside its frozen cohort"));
    }
    Ok(id)
}

impl Target {
    fn select<'a>(
        &'a self,
        doc: &'a TomlDoc,
        available: i64,
    ) -> Result<pack::CheckedQuarter<'a>, Refusal> {
        let checked = pack::evaluate(doc, &self.definitions)?;
        if checked.site != self.site
            || checked.stream != self.stream
            || checked.keys != pack::GOLD_KEYS
        {
            return Err(mismatch(
                "worksheet site, stream or convention differs from frozen F2 support",
            ));
        }
        let last = checked
            .rows
            .last()
            .ok_or_else(|| absent("empty gold pack"))?;
        if nanos(last.balance.quarter.end_utc())? > available {
            return Err(live::late(
                "gold pack includes a quarter still in progress at declared availability",
            ));
        }
        checked
            .rows
            .into_iter()
            .find(|r| r.balance.quarter == self.quarter)
            .ok_or_else(|| mismatch("registered quarter absent from gold pack"))
    }
}

pub(super) fn observe(
    state: &mut Replay,
    row: Row<'_>,
    lower: i64,
    upper: i64,
    with_claim: bool,
) -> Result<(), Refusal> {
    let (text, hash) = retained(&row, OBSERVE, with_claim)?;
    let id = target_id(state, &row)?;
    let target = &state.gold_targets[&id];
    let available = row.time("available_at")?;
    if available > lower {
        return Err(live::late(
            "worksheet availability exceeds the earliest writer time",
        ));
    }
    let doc = parse_subset(&text).map_err(|e| invalid(e.to_string()))?;
    let selected = target.select(&doc, available)?;
    let b = &selected.balance;
    // DESIGN. Separate packs must also join. Keep both original and restated series continuous.
    for ((other, _), prior) in &state.gold_admissions {
        let adjacent = &state.gold_targets[other];
        if adjacent.cohort == target.cohort
            && ((adjacent.quarter.next() == b.quarter && prior.balance.closing != b.opening)
                || (b.quarter.next() == adjacent.quarter && b.closing != prior.balance.opening))
        {
            return Err(mismatch("gold stock balance breaks across admitted packs"));
        }
    }
    let mut locator = format!(
        "{} {} F2_metal_au@v1 line {}",
        row.string("input")?,
        b.quarter,
        selected.source.line
    );
    // DESIGN. Changing a v20 citation would invalidate previously saved assessments.
    let mut trace = String::new();
    let mut graph = String::new();
    let (ratio, claim) = if with_claim {
        let claims = selected.f2_claims(hash, target.registry)?;
        let root = claims.ratio.claim_id;
        if row.string("retained_f2_claim")? != root.to_string() {
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                "F2 Claim differs from the frozen registry and retained worksheet",
            ));
        }
        let _ = write!(locator, " Claim {root}");
        let _ = write!(graph, ",\"f2_claims\":{}", claims.json());
        let _ = writeln!(
            trace,
            "\nDelivery Claim {}. F2 Claim {root}.",
            claims.delivery_id()
        );
        (claims.ratio.value, Some(root))
    } else {
        (selected.f2, None)
    };
    let citation = OutcomeCitation {
        source: SOURCE.into(),
        vintage: row.string("vintage")?.into(),
        locator,
        sha256: hash.0,
    };
    let value = Qty::new(ratio.to_f64());
    let kind = match row.optional_integer("supersedes")? {
        None => OutcomeKind::Published { value, citation },
        Some(seq) => OutcomeKind::Restated {
            value,
            citation,
            supersedes: u64::try_from(seq)
                .map_err(|_| invalid("supersedes requires a positive outcome sequence"))?,
        },
    };
    if with_claim && let OutcomeKind::Restated { supersedes, .. } = &kind {
        let prior = state
            .gold_admissions
            .get(&(id, *supersedes))
            .ok_or_else(|| absent("missing prior gold admission for restatement"))?;
        let (revision, detail) = prior.revision(*supersedes, &selected);
        graph.push_str(&revision);
        trace.push_str(&detail);
    }
    let seq = state.ledger.append_outcome(id, available, upper, kind)?;
    let exact = |v| js(&fraction(v));
    let evidence = format!(
        r#"{{"schema":"fmine.gold-observation.v1","site":{},"stream":{},"quarter":"{}","worksheet_line":{},"worksheet_sha256":"{hash}","registry_sha256":"{}","key":"F2_metal_au@v1","ownership_basis":"project_100_pct","grade_control_au_kg":{},"opening_au_kg":{},"closing_au_kg":{},"mill_feed_au_kg":{},"delivered_au_kg":{},"ratio":{},"pack_ratio":{},"reproduced":{},"evidence":"assumed","calibration":"uncalibrated","site_verified":false{graph}}}"#,
        js(&target.site),
        js(&target.stream),
        b.quarter,
        selected.source.line,
        target.registry,
        exact(b.gc),
        exact(b.opening),
        exact(b.closing),
        exact(b.mill),
        exact(b.delivered),
        exact(ratio),
        exact(selected.pack_f2),
        selected.reproduced,
    );
    let markdown = format!(
        "\n### {} · {} · {} · F2 event {seq}\n\n\
         100% project basis, kg of contained gold. Grade control {} + opening {} − closing {} = {} delivered. \
         Mill feed {} / delivery {} = **{}**. Pack ratio {} ({}).\n\n\
         {} line {} (SHA-256 {hash}). Registry {}. Assumed, uncalibrated inputs. Site and availability unverified.\n{trace}",
        markdown_cell(&target.site),
        markdown_cell(&target.stream),
        b.quarter,
        kg(b.gc),
        kg(b.opening),
        kg(b.closing),
        kg(b.delivered),
        kg(b.mill),
        kg(b.delivered),
        fraction(ratio),
        fraction(selected.pack_f2),
        if selected.reproduced {
            "within tolerance"
        } else {
            "mismatch"
        },
        markdown_cell(row.string("input")?),
        selected.source.line,
        target.registry
    );
    state.gold_admissions.insert(
        (id, seq),
        Admission {
            balance: selected.balance,
            printed: selected.pack_f2,
            worksheet: hash,
            evidence,
            markdown,
            claim,
            ratio,
        },
    );
    Ok(())
}
