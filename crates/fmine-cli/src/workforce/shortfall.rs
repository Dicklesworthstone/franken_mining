//! Determinism: Exact
//! Aggregate-only pre-decision review. Do not echo paths, unexpected fields or raw values.
use super::*;
use crate::worksheet_input;
use fmine_core::Digest32;
use fmine_evidence::RefusalCode;
use fmine_registry::toml_subset::parse_subset;
use fmine_workforce::roster::shortfall::{Availability, Plan, Pool, Shift, review};

const LIMIT: &str = "Read-only aggregate stress test. Weights describe supplied cases only. No calibrated probability, roster approval or authority to relax duty limits.";

fn restricted() -> Refusal {
    Refusal::new(RefusalCode::MnpiWall301, "reviewed aggregates only")
}

fn read(
    path: &Path,
    schema: &str,
    shape: (usize, &str, usize),
) -> Result<(TomlDoc, String), Refusal> {
    let missing = RefusalCode::InputMissingOrUnreadable506;
    let (body, source) = worksheet_input::read(path, "aggregate roster", 1_048_576)
        .map_err(|_| Refusal::new(missing, "aggregate roster worksheet"))?;
    let doc = parse_subset(&body).map_err(|_| invalid_input("invalid aggregate worksheet"))?;
    // Duplicate keys are refused by parse_subset. Every field is required by name below,
    // so these arities also forbid extra fields, including personal or free-text data.
    let (keys, table, fields) = shape;
    if top_req_str(&doc, "schema")? != schema
        || doc.top.len() != keys
        || doc
            .rows
            .iter()
            .any(|r| r.table != table || r.fields.len() != fields)
    {
        return Err(restricted());
    }
    Ok((doc, Digest32(source.artifact_sha256).to_hex()))
}

fn counts(raw: &str) -> Result<Vec<u64>, Refusal> {
    parse_u64_csv(raw, "counts").map_err(|_| invalid_input("expected unsigned aggregate counts"))
}

pub(super) fn run(plan: &Path, input: &Path) -> Result<Envelope, Refusal> {
    let (p, registered) = read(plan, "fmine.crew-plan.v1", (7, "shift", 3))?;
    let (a, source) = read(input, "fmine.crew-availability.v1", (6, "pool", 6))?;
    let basis = top_req_str(&a, "review").map_err(|_| restricted())?;
    let hex = |b: u8| b.is_ascii_hexdigit() && !b.is_ascii_uppercase();
    let reviewed = basis.len() == 64 && basis.bytes().all(hex) && basis.bytes().any(|b| b != b'0');
    if basis != "synthetic" && !reviewed {
        return Err(restricted());
    }
    if top_req_str(&a, "plan_sha256")? != registered {
        return Err(invalid_input("availability does not bind the frozen plan"));
    }
    let mut shifts = Vec::new();
    for r in p.rows_of("shift") {
        shifts.push(Shift {
            start: row_req_u64(r, "start")?,
            end: row_req_u64(r, "end")?,
            required: counts(row_req_str(r, "required")?)?,
        });
    }
    let plan = Plan {
        registered_at: top_req_u64(&p, "registered_at")?,
        decision_at: top_req_u64(&p, "decision_at")?,
        max_age: top_req_u64(&p, "max_age")?,
        max_minutes: top_req_u64(&p, "max_minutes")?,
        min_rest: top_req_u64(&p, "min_rest")?,
        max_nights: top_req_u64(&p, "max_nights")?,
        shifts,
    };
    let mut pools = Vec::new();
    for r in a.rows_of("pool") {
        pools.push(Pool {
            start: row_req_u64(r, "start")?,
            count: row_req_u64(r, "count")?,
            rest: row_req_u64(r, "rest")?,
            nights: row_req_u64(r, "nights")?,
            expires: counts(row_req_str(r, "expires")?)?,
            available: counts(row_req_str(r, "available")?)?,
        });
    }
    let data = Availability {
        observed_at: top_req_u64(&a, "observed_at")?,
        as_of: top_req_u64(&a, "as_of")?,
        weights: counts(top_req_str(&a, "weights")?)?,
        pools,
    };
    let report = review(&plan, &data)?;
    let total = report.total_weight;
    let any = report.any_short_weight;
    let n = report.shifts.len();
    let mut text = format!(
        "# Critical crew coverage · {n} shifts\n\nCases with a shortage carry {any} of {total} units of weight. Role numbers start at 1 in the registered order.\n"
    );
    let mut rows = Vec::new();
    for (w, s) in report.shifts.iter().zip(&plan.shifts) {
        let _ = writeln!(
            text,
            "\n## Shift {} · {}/{} weight short\n\nRequired seats {:?}. Full attendance still leaves {} open. Worst gap {} across roles {:?}. Duty limits exclude {}, and {} hold no valid role.\n\nAdding one eligible specialist would fully cover these weights of short cases, by role {:?}.",
            w.start,
            w.short_weight,
            total,
            s.required,
            w.short_even_if_all_present,
            w.worst_missing,
            w.bottleneck,
            w.excluded_by_hours,
            w.no_valid_role,
            w.relief_weight
        );
        rows.push(format!(r#"{{"start":{},"end":{},"required":{:?},"short_even_if_all_present":{},"excluded_by_hours":{},"no_valid_role":{},"worst_missing":{},"bottleneck":{:?},"short_weight":{},"isolated_short_weight":{:?},"relief_weight":{:?},"missing_by_scenario":{:?}}}"#,
            w.start,s.end,s.required,w.short_even_if_all_present,w.excluded_by_hours,w.no_valid_role,w.worst_missing,w.bottleneck,w.short_weight,w.isolated_short_weight,w.relief_weight,w.missing_by_scenario));
    }
    let refusal = RefusalCode::CalibrationRequired205.as_str();
    let _ = writeln!(
        text,
        "\n{LIMIT} ({refusal})\n\nReview {basis} · Plan SHA-256 {registered} · Availability SHA-256 {source}"
    );
    let payload = format!(
        r#"{{"schema":"fmine.crew-risk.v1","review":"{basis}","plan_sha256":"{registered}","availability_sha256":"{source}","registered_at":{},"decision_at":{},"observed_at":{},"as_of":{},"eligible_shifts":{n},"weights":{:?},"total_weight":{total},"any_short_weight":{any},"calibrated":false,"probability":null,"probability_refusal":"{refusal}","shifts":[{}]}}"#,
        plan.registered_at,
        plan.decision_at,
        data.observed_at,
        data.as_of,
        data.weights,
        rows.join(",")
    );
    let digest = fmine_core::hash::blake3_hash(payload.as_bytes());
    let mut env = Envelope::ok(VERB, payload, default_next_actions());
    env.certificate = Some(digest.to_hex());
    env.no_claim = Some(LIMIT);
    env.rendered_markdown = Some(text);
    Ok(env)
}
