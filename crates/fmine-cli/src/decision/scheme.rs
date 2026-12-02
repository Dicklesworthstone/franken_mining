//! DESIGN (BD-353 / bd-dvp6): thin CLI adapter for exact compensation-formula exposure evaluation.
//! Determinism: Exact (pure `i128` rationals in `fmine-decide::bounds::scheme`; zero personal data).

use std::path::{Path, PathBuf};

use fmine_decide::bounds::scheme::{
    SCHEME_NO_CLAIM,
    worksheet::{
        MAX_BYTES, ROBOT_DOCS_JSON as DOCS, evaluate_public_circular_2026, evaluate_worksheet,
        evaluation_to_json, evaluation_to_markdown,
    },
};
use fmine_evidence::Refusal;

use crate::{Envelope, NextAction, journal_arguments, worksheet_input};

pub const VERB: &str = "decide scheme";
pub const USAGE: &str = "decide scheme (--input <scheme.toml> | --public-circular-2026)";
pub const ROBOT_DOCS_JSON: &str = DOCS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Worksheet(PathBuf),
    PublicCircular2026,
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    let (mut opts, words) = journal_arguments(args, &["--public-circular-2026"])?;
    if words != ["decide", "scheme"] {
        return Err(USAGE.into());
    }
    let pub_mode = opts.remove("--public-circular-2026").is_some();
    let input = match opts.remove("--input") {
        None => None,
        Some(v) if !v.trim().is_empty() => Some(PathBuf::from(v)),
        Some(_) => return Err(USAGE.into()),
    };
    if !opts.is_empty() {
        return Err(USAGE.into());
    }
    match (input, pub_mode) {
        (Some(p), false) => Ok(Command::Worksheet(p)),
        (None, true) => Ok(Command::PublicCircular2026),
        _ => Err(USAGE.into()),
    }
}

fn actions() -> Vec<NextAction> {
    vec![NextAction::new(
        "fmine robot-docs",
        "inspect scheme exposure worksheet fields, exact rational grammar, and G-HELM-1/personal-data guards",
    )]
}

pub fn execute(command: &Command, root: &Path) -> Envelope {
    let run = || -> Result<Envelope, Refusal> {
        let eval = match command {
            Command::Worksheet(path) => {
                let (text, source) =
                    worksheet_input::read(&root.join(path), "scheme worksheet", MAX_BYTES)?;
                evaluate_worksheet(&text, &source)?
            }
            Command::PublicCircular2026 => evaluate_public_circular_2026()?,
        };
        let mut envelope = Envelope::ok(VERB, evaluation_to_json(&eval), vec![]);
        envelope.rendered_markdown = Some(evaluation_to_markdown(&eval));
        Ok(envelope)
    };
    let mut envelope = run().unwrap_or_else(|refusal| Envelope::refused(VERB, refusal, actions()));
    envelope.no_claim = Some(SCHEME_NO_CLAIM);
    envelope
}
