//! Bare `fmine` (`BD-114`, plan §30.2): triage of what in this workspace needs attention now.
//!
//! DESIGN: triage reads only what `fmine doctor` reads and points to it for detail. Of the plan's five triage
//! items, the one a workspace shows today is the refusal `fmine assure public --issuer <name>` would give: a
//! registered source that is missing, unreadable, or fails its length or digest check, or an issuer registry
//! that does not load. `not_covered` names the plan items outside this triage view.

use std::path::Path;

use fmine_evidence::{Refusal, RefusalCode};
use fmine_registry::RegistryCatalog;

use crate::doctor::{SourceChecks, diagnose_forecasts, issuer_source_checks, source_counts};
use crate::{DOCTOR_WHY, Envelope, NextAction, ROBOT_DOCS_WHY, escape_json};

/// What each plan §30.2 triage item lacks in a workspace today.
const NOT_COVERED: [(&str, &str); 5] = [
    (
        "live_obligations",
        "the durable obligation registry and fmined are not deployed",
    ),
    ("stale_cells", "fmined is not deployed"),
    (
        "open_refusals",
        "no refusal journal is kept; attention lists the issuer runs that would refuse",
    ),
    ("gates_near_threshold", "no registry holds gate thresholds"),
    (
        "budgets_near_limits",
        "runtime budgets need fmined; fmine doctor and xtask check-loc report code-size budgets",
    ),
];

/// Machine-readable documentation block for `fmine robot-docs`.
pub(crate) const ROBOT_DOCS_JSON: &str = concat!(
    "{\"command\":\"fmine [--json | --format json|markdown] [--workspace <dir>]\",\"verb\":\"triage\",",
    "\"schema\":\"fmine.triage.v1\",\"fields\":[\"attention\",\"issuers\",\"forecasts\",\"not_covered\"],",
    "\"scope\":\"Read-only; attention has one row per issuer whose assure public run would refuse; ",
    "not_covered names the plan's triage items this workspace cannot show yet\"}"
);

/// Why `fmine assure public --issuer <name>` would refuse today, or `None` when every registered source verifies.
fn refusal_ahead(checks: &SourceChecks) -> Option<String> {
    match checks {
        Err(why) => Some(format!("its source registry does not load: {why}")),
        Ok(files) if files.is_empty() => Some("no registered workbooks".into()),
        Ok(files) => {
            let (registered, present, verified) = source_counts(files);
            (verified < registered).then(|| {
                format!(
                    "{} of {registered} registered sources missing, {} unreadable or failing their length or digest check",
                    registered - present,
                    present - verified
                )
            })
        }
    }
}

/// Execute bare `fmine` against `workspace_root`.
pub(crate) fn execute(workspace_root: &Path) -> Envelope {
    if let Err(err) = RegistryCatalog::load_from_root(workspace_root) {
        return Envelope::refused(
            "triage",
            Refusal::new(RefusalCode::InputMissingOrUnreadable506, err.to_string()),
            vec![NextAction::new("fmine robot-docs", ROBOT_DOCS_WHY)],
        );
    }
    let issuers = issuer_source_checks(workspace_root, false);
    let mut attention = Vec::new();
    let mut markdown = String::from("# fmine triage\n\n");
    let mut rows = Vec::new();
    for (name, checks) in &issuers {
        let issuer = escape_json(name);
        rows.push(match checks {
            Ok(files) => {
                let (registered, present, verified) = source_counts(files);
                format!(
                    "{{\"issuer\":\"{issuer}\",\"registry_ok\":true,\"sources_registered\":{registered},\"sources_present\":{present},\"sources_verified\":{verified}}}"
                )
            }
            Err(_) => format!("{{\"issuer\":\"{issuer}\",\"registry_ok\":false}}"),
        });
        if let Some(what) = refusal_ahead(checks) {
            attention.push(format!(
                "{{\"area\":\"issuer_sources\",\"issuer\":\"{issuer}\",\"what\":\"{}\",\"refuses\":\"fmine assure public --issuer {issuer}\"}}",
                escape_json(&what)
            ));
            markdown.push_str(&format!(
                "- {name}: {what}. `fmine assure public --issuer {name}` would refuse.\n"
            ));
        }
    }
    if attention.is_empty() {
        markdown.push_str("- Nothing triage can see needs attention.\n");
    }
    markdown.push_str("\nNot covered:\n");
    for (item, why) in NOT_COVERED {
        markdown.push_str(&format!("- {}: {why}.\n", item.replace('_', " ")));
    }
    markdown.push_str("\nDetail: `fmine doctor`.");
    let not_covered: Vec<String> = NOT_COVERED
        .iter()
        .map(|(item, why)| format!("\"{item}\":\"{}\"", escape_json(why)))
        .collect();
    let payload = format!(
        "{{\"schema\":\"fmine.triage.v1\",\"attention\":[{}],\"issuers\":[{}],\"forecasts\":{},\"not_covered\":{{{}}}}}",
        attention.join(","),
        rows.join(","),
        diagnose_forecasts(workspace_root),
        not_covered.join(",")
    );
    let mut envelope = Envelope::ok(
        "triage",
        payload,
        vec![
            NextAction::new("fmine doctor", DOCTOR_WHY),
            NextAction::new("fmine robot-docs", ROBOT_DOCS_WHY),
        ],
    );
    envelope.rendered_markdown = Some(markdown);
    envelope
}

include!("../../xtask/testdata/cli_triage_unit_tests.rs");
