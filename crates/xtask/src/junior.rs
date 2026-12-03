//! Runnable CLI runner for `BD-350.S5` (`bd-gqu3.4`) synthetic junior drill-release campaigns:
//! deterministic `PhiloxStream` generation across all 6 selective-reporting classes, blind
//! auditing through `fmine-io::intercept` + `fmine-explore::intercept` (zero seed labels),
//! exact 90% Clopper–Pearson detection intervals, `HoleSequenceGap` hypothesis scoring against
//! sealed later full releases, and optional blind `fmine.drill-release-check.v1` TOML export for
//! offline `fmine screen target --docs <dir>` verification.
//!
//! Determinism: BitwisePortable (Philox RNG + exact rational arithmetic + exact Clopper–Pearson).

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use fmine_evidence::{Refusal, RefusalCode};
use fmine_gen::junior::{
    JuniorCampaignConfig, JuniorCampaignScorecard, JuniorScoringHarness, JuniorSeedClass,
    SYNTHETIC_JUNIOR_LABEL,
};

use crate::review::ensure_not_in_protected_workspace_dir;

/// Default deterministic Philox seed root for `xtask junior-campaign`.
pub const DEFAULT_JUNIOR_SEED: u64 = 2_026_350;

/// Default replicates per seed class (`5 * 6 = 30` releases, within `fmine screen target`'s 64-file cap).
pub const DEFAULT_REPLICATES_PER_CLASS: u32 = 5;

/// Default nominal drilled holes per synthetic junior release.
pub const DEFAULT_HOLES_PER_RELEASE: u32 = 6;

const USAGE: &str = "usage: xtask junior-campaign [--seed <u64>] [--replicates <u32>] [--holes <u32>] [--export-docs <dir>] [--json]";

/// Parsed CLI options for `xtask junior-campaign` (`BD-350.S5`, `bd-gqu3.4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JuniorCampaignArgs {
    pub seed_root: u64,
    pub replicates_per_class: u32,
    pub holes_per_release: u32,
    pub export_docs: Option<PathBuf>,
    pub json: bool,
}

impl Default for JuniorCampaignArgs {
    fn default() -> Self {
        Self {
            seed_root: DEFAULT_JUNIOR_SEED,
            replicates_per_class: DEFAULT_REPLICATES_PER_CLASS,
            holes_per_release: DEFAULT_HOLES_PER_RELEASE,
            export_docs: None,
            json: false,
        }
    }
}

/// Result of running `xtask junior-campaign`.
#[derive(Debug, Clone, PartialEq)]
pub struct JuniorCampaignOutput {
    pub synthetic_label: &'static str,
    pub exported_files: Vec<PathBuf>,
    pub scorecard: JuniorCampaignScorecard,
    pub rendered: String,
}

/// Parses CLI arguments after `junior-campaign`.
pub fn parse_junior_campaign_args(args: &[String]) -> Result<JuniorCampaignArgs, String> {
    let mut out = JuniorCampaignArgs::default();
    let mut seen_seed = false;
    let mut seen_reps = false;
    let mut seen_holes = false;
    let mut seen_export = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--seed" => {
                if seen_seed {
                    return Err(format!("duplicate --seed\n{USAGE}"));
                }
                let raw = args
                    .get(i + 1)
                    .ok_or_else(|| format!("missing value for --seed\n{USAGE}"))?;
                out.seed_root = raw
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --seed '{raw}' (expected u64)\n{USAGE}"))?;
                seen_seed = true;
                i += 2;
            }
            "--replicates" => {
                if seen_reps {
                    return Err(format!("duplicate --replicates\n{USAGE}"));
                }
                let raw = args
                    .get(i + 1)
                    .ok_or_else(|| format!("missing value for --replicates\n{USAGE}"))?;
                out.replicates_per_class = raw
                    .parse::<u32>()
                    .map_err(|_| format!("invalid --replicates '{raw}' (expected u32)\n{USAGE}"))?;
                seen_reps = true;
                i += 2;
            }
            "--holes" => {
                if seen_holes {
                    return Err(format!("duplicate --holes\n{USAGE}"));
                }
                let raw = args
                    .get(i + 1)
                    .ok_or_else(|| format!("missing value for --holes\n{USAGE}"))?;
                out.holes_per_release = raw
                    .parse::<u32>()
                    .map_err(|_| format!("invalid --holes '{raw}' (expected u32)\n{USAGE}"))?;
                seen_holes = true;
                i += 2;
            }
            "--export-docs" => {
                if seen_export {
                    return Err(format!("duplicate --export-docs\n{USAGE}"));
                }
                let raw = args
                    .get(i + 1)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| format!("missing directory for --export-docs\n{USAGE}"))?;
                out.export_docs = Some(PathBuf::from(raw));
                seen_export = true;
                i += 2;
            }
            "--json" => {
                out.json = true;
                i += 1;
            }
            other => {
                return Err(format!("unknown junior-campaign flag '{other}'\n{USAGE}"));
            }
        }
    }

    Ok(out)
}

fn render_human_scorecard(
    cfg: &JuniorCampaignConfig,
    scorecard: &JuniorCampaignScorecard,
    exported_count: usize,
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "junior-campaign: PASS releases={} clean_releases={} clean_flags={} seed={} replicates_per_class={} holes_per_release={} exported_docs={}",
        scorecard.releases,
        scorecard.clean_releases,
        scorecard.clean_flags,
        cfg.seed_root,
        cfg.replicates_per_class,
        cfg.holes_per_release,
        exported_count
    );
    let _ = writeln!(out, "label: {}", scorecard.synthetic_label);
    for class in JuniorSeedClass::ALL {
        if let Some(st) = scorecard.by_class.get(&class) {
            let _ = writeln!(
                out,
                "  {:32} {:>2}/{:<2} rate={:.4} cp90=[{:.4}, {:.4}]",
                class.as_str(),
                st.detected_count,
                st.seeded_count,
                st.rate,
                st.cp90_lo,
                st.cp90_hi
            );
        }
    }
    let hg = &scorecard.hole_gap_hypothesis;
    let _ = write!(
        out,
        "  hole_gap_hypothesis              tp={} fp={} fn={} seeded={} cp90=[{:.4}, {:.4}]",
        hg.true_positives,
        hg.false_positives,
        hg.false_negatives,
        hg.releases_with_omitted_holes,
        hg.true_positive_rate_cp90.0,
        hg.true_positive_rate_cp90.1
    );
    out
}

/// Runs a deterministic sealed-truth synthetic junior drill-release campaign (`BD-350.S5`).
///
/// When `args.export_docs` is set, writes blind `fmine.drill-release-check.v1` TOML worksheets
/// (explicitly labelled synthetic, zero seed labels) into that directory after verifying path
/// safety (`FMINE-REF-301`) and zero overwrites (`FMINE-REF-507`).
pub fn run_junior_campaign(
    workspace_root: &Path,
    args: &JuniorCampaignArgs,
) -> Result<JuniorCampaignOutput, Refusal> {
    let cfg = JuniorCampaignConfig {
        seed_root: args.seed_root,
        replicates_per_class: args.replicates_per_class,
        holes_per_release: args.holes_per_release,
    };

    let export_dir = match &args.export_docs {
        Some(rel) => {
            let dir = workspace_root.join(rel);
            ensure_not_in_protected_workspace_dir(&dir, "junior campaign export directory")?;
            if let Ok(meta) = fs::symlink_metadata(&dir)
                && !meta.is_dir()
            {
                return Err(Refusal::new(
                    RefusalCode::FrozenRecordMutation507,
                    format!(
                        "junior campaign export path '{}' exists and is not a directory",
                        dir.display()
                    ),
                ));
            }
            Some(dir)
        }
        None => None,
    };

    let harness = JuniorScoringHarness::new(cfg.seed_root);
    let campaign = harness
        .generate_campaign(&cfg)
        .map_err(|e| e.to_refusal())?;

    let mut prepared_exports: Vec<(PathBuf, String)> = Vec::new();
    if let Some(dir) = &export_dir {
        prepared_exports.reserve(campaign.len());
        for (packet, _) in &campaign {
            let dest = dir.join(format!("{}.toml", packet.doc_id));
            if dest.symlink_metadata().is_ok() {
                return Err(Refusal::new(
                    RefusalCode::FrozenRecordMutation507,
                    format!(
                        "junior campaign worksheet already exists at {}; refusing to overwrite",
                        dest.display()
                    ),
                ));
            }
            let toml = packet.render_drill_release_worksheet_toml();
            prepared_exports.push((dest, toml));
        }
    }

    let mut evaluated = Vec::with_capacity(campaign.len());
    for (packet, sealed) in campaign {
        let audit = JuniorScoringHarness::audit_packet(&packet)?;
        evaluated.push((audit, sealed));
    }

    let scorecard = harness
        .score_campaign(&evaluated)
        .map_err(|e| e.to_refusal())?;

    let mut exported_files = Vec::with_capacity(prepared_exports.len());
    if let Some(dir) = &export_dir {
        fs::create_dir_all(dir).map_err(|e| {
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("cannot create export dir {}: {e}", dir.display()),
            )
        })?;
        for (dest, toml) in prepared_exports {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&dest)
                .map_err(|e| {
                    Refusal::new(
                        RefusalCode::FrozenRecordMutation507,
                        format!("cannot create worksheet {}: {e}", dest.display()),
                    )
                })?;
            file.write_all(toml.as_bytes()).map_err(|e| {
                Refusal::new(
                    RefusalCode::InputMissingOrUnreadable506,
                    format!("failed writing worksheet {}: {e}", dest.display()),
                )
            })?;
            exported_files.push(dest);
        }
    }

    let rendered = if args.json {
        let mut lines = scorecard.flag_ndjson.clone();
        lines.push(scorecard.summary_ndjson.clone());
        lines.join("\n")
    } else {
        render_human_scorecard(&cfg, &scorecard, exported_files.len())
    };

    Ok(JuniorCampaignOutput {
        synthetic_label: SYNTHETIC_JUNIOR_LABEL,
        exported_files,
        scorecard,
        rendered,
    })
}
