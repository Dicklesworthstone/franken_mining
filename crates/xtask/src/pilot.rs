//! Runnable CLI runner for `BD-356` (`bd-yo64.3`, `bd-yo64.4`) Pilot Protocol Cards over
//! `fmine-gen::pilot_card` (Lumwana recovery-led and North Mara grade-led misspecified twin
//! families, power envelopes, robustness file labels, `INV-008` pre-registered analysis-plan
//! hashing, and §37.3 early-kill evaluation).
//!
//! Determinism: BitwisePortable (delegates to `fmine-gen` Philox streams and canonical framing).

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_gen::pilot_card::north_mara::{
    ImpliedShareProbe, NORTH_MARA_SITE, NorthMaraQuarterTarget, NorthMaraTwinFamily,
    build_north_mara_pilot_card, load_north_mara_public_inputs, parse_north_mara_registry,
};
use fmine_gen::pilot_card::{
    AnalysisPlan, ArtifactLedger, FindingDefinition, build_pilot_protocol_card,
};
use fmine_gen::plant_twin::{
    CitedPoint, CitedSeries, QuarterAgg, TwinFamily, parse_pilot_twins_registry,
};
use fmine_public::key::PublicValue;
use fmine_public::recovery as public_recovery;

const USAGE: &str = "usage: xtask pilot-design --site lumwana|north-mara --code-rev <rev> --registered-ns <i64> --first-request-ns <i64> [--seed <u64>] [--replicates <usize>] [--top-n <usize>] [--power-bar <f64>] [--synthetic] [--format json|markdown]";

const DEFAULT_LUMWANA_SEED: u64 = 2_026_356;
const DEFAULT_NORTH_MARA_SEED: u64 = 20_263_564;
const DEFAULT_REPLICATES: usize = 200;
const MAX_REPLICATES: usize = 10_000;

/// Supported pilot sites registered in `registries/pilot_twins.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PilotSite {
    Lumwana,
    NorthMara,
}

impl PilotSite {
    /// Canonical registry site identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lumwana => "lumwana",
            Self::NorthMara => NORTH_MARA_SITE,
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "lumwana" => Some(Self::Lumwana),
            "north-mara" | "north_mara" => Some(Self::NorthMara),
            _ => None,
        }
    }
}

/// Output format for `xtask pilot-design`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PilotFormat {
    Json,
    Markdown,
}

/// Parsed CLI arguments for `xtask pilot-design`.
#[derive(Debug, Clone, PartialEq)]
pub struct PilotDesignArgs {
    pub site: PilotSite,
    pub code_rev: String,
    pub registered_ns: i64,
    pub first_request_ns: i64,
    pub seed_root: u64,
    pub replicates: usize,
    pub top_n: usize,
    pub power_bar: Option<f64>,
    pub synthetic: bool,
    pub format: PilotFormat,
}

/// Rendered Pilot Protocol Card output and verifiable digests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilotDesignOutput {
    pub site: &'static str,
    pub synthetic: bool,
    pub card_digest: String,
    pub plan_id: String,
    pub rendered: String,
}

/// Parses CLI arguments after `xtask pilot-design`.
pub fn parse_pilot_design_args(args: &[String]) -> Result<PilotDesignArgs, String> {
    let mut site: Option<PilotSite> = None;
    let mut code_rev: Option<String> = None;
    let mut registered_ns: Option<i64> = None;
    let mut first_request_ns: Option<i64> = None;
    let mut seed_root: Option<u64> = None;
    let mut replicates: Option<usize> = None;
    let mut top_n: Option<usize> = None;
    let mut power_bar: Option<f64> = None;
    let mut synthetic = false;
    let mut format: Option<PilotFormat> = None;

    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        let next_val = |idx: &mut usize, name: &str| -> Result<String, String> {
            *idx += 1;
            let val = args
                .get(*idx)
                .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                .ok_or_else(|| format!("missing value for {name}\n{USAGE}"))?;
            Ok(val.clone())
        };
        match flag {
            "--site" => {
                let raw = next_val(&mut i, flag)?;
                let parsed = PilotSite::parse(&raw)
                    .ok_or_else(|| format!("unknown --site '{raw}'\n{USAGE}"))?;
                if site.replace(parsed).is_some() {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--code-rev" => {
                if code_rev.replace(next_val(&mut i, flag)?).is_some() {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--registered-ns" => {
                let raw = next_val(&mut i, flag)?;
                let parsed = raw
                    .parse::<i64>()
                    .map_err(|_| format!("invalid --registered-ns '{raw}'\n{USAGE}"))?;
                if registered_ns.replace(parsed).is_some() {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--first-request-ns" => {
                let raw = next_val(&mut i, flag)?;
                let parsed = raw
                    .parse::<i64>()
                    .map_err(|_| format!("invalid --first-request-ns '{raw}'\n{USAGE}"))?;
                if first_request_ns.replace(parsed).is_some() {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--seed" => {
                let raw = next_val(&mut i, flag)?;
                let parsed = raw
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --seed '{raw}'\n{USAGE}"))?;
                if seed_root.replace(parsed).is_some() {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--replicates" => {
                let raw = next_val(&mut i, flag)?;
                let parsed = raw
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --replicates '{raw}'\n{USAGE}"))?;
                if replicates.replace(parsed).is_some() {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--top-n" => {
                let raw = next_val(&mut i, flag)?;
                let parsed = raw
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --top-n '{raw}'\n{USAGE}"))?;
                if top_n.replace(parsed).is_some() {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--power-bar" => {
                let raw = next_val(&mut i, flag)?;
                let parsed = raw
                    .parse::<f64>()
                    .map_err(|_| format!("invalid --power-bar '{raw}'\n{USAGE}"))?;
                if power_bar.replace(parsed).is_some() {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            "--synthetic" => {
                if synthetic {
                    return Err(format!("duplicate --synthetic\n{USAGE}"));
                }
                synthetic = true;
            }
            "--format" => {
                let raw = next_val(&mut i, flag)?;
                let parsed = match raw.as_str() {
                    "json" => PilotFormat::Json,
                    "markdown" | "md" => PilotFormat::Markdown,
                    _ => return Err(format!("unknown --format '{raw}'\n{USAGE}")),
                };
                if format.replace(parsed).is_some() {
                    return Err(format!("duplicate {flag}\n{USAGE}"));
                }
            }
            other => return Err(format!("unknown argument '{other}'\n{USAGE}")),
        }
        i += 1;
    }

    let site = site.ok_or_else(|| format!("missing --site\n{USAGE}"))?;
    let default_seed = match site {
        PilotSite::Lumwana => DEFAULT_LUMWANA_SEED,
        PilotSite::NorthMara => DEFAULT_NORTH_MARA_SEED,
    };
    let default_top_n = match site {
        PilotSite::Lumwana => 3,
        PilotSite::NorthMara => 4,
    };
    Ok(PilotDesignArgs {
        site,
        code_rev: code_rev.ok_or_else(|| format!("missing --code-rev\n{USAGE}"))?,
        registered_ns: registered_ns.ok_or_else(|| format!("missing --registered-ns\n{USAGE}"))?,
        first_request_ns: first_request_ns
            .ok_or_else(|| format!("missing --first-request-ns\n{USAGE}"))?,
        seed_root: seed_root.unwrap_or(default_seed),
        replicates: replicates.unwrap_or(DEFAULT_REPLICATES),
        top_n: top_n.unwrap_or(default_top_n),
        power_bar,
        synthetic,
        format: format.unwrap_or(PilotFormat::Json),
    })
}

/// Renders a single-line RFC 8259 JSON refusal object for `xtask` subcommands.
#[must_use]
pub fn refusal_to_json_line(refusal: &Refusal) -> String {
    let mut out = String::from("{\"ok\":false,\"code\":\"");
    out.push_str(refusal.code);
    out.push_str("\",\"what\":");
    push_json_str(&mut out, &refusal.what);
    out.push_str(",\"fix\":");
    push_json_str(&mut out, refusal.fix);
    out.push('}');
    out
}

pub(crate) fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn decimal_step_from_text(raw: &str) -> f64 {
    let cleaned = raw.trim().trim_end_matches('%');
    let Some((_, frac)) = cleaned.split_once('.') else {
        return 1.0;
    };
    match frac.bytes().filter(u8::is_ascii_digit).count() {
        0 => 1.0,
        1 => 0.1,
        2 => 0.01,
        3 => 0.001,
        4 => 0.0001,
        5 => 0.00001,
        _ => 0.000001,
    }
}

fn parse_displayed_f64(raw: &str, locator: &str) -> Result<f64, Refusal> {
    let cleaned = raw.trim().trim_end_matches('%').replace(',', "");
    cleaned
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::SourceCellUnusable208,
                format!("cannot parse displayed value '{raw}' at {locator}"),
            )
        })
}

type LumwanaInputs = (Vec<QuarterAgg>, Vec<CitedSeries>, Vec<Digest32>);

fn load_lumwana_public_inputs(
    workspace_root: &Path,
    boundary_quarters: &BTreeSet<&str>,
) -> Result<LumwanaInputs, Refusal> {
    let report = public_recovery::run_public(workspace_root, "barrick", None)?;
    let mut targets = Vec::new();
    let mut rec_pts = Vec::new();
    let mut grd_pts = Vec::new();
    let mut tp_pts = Vec::new();
    let mut digests = BTreeSet::new();

    for q in &report.quarters {
        let quarter = q.period.code();
        let mut head: Option<(f64, CitedPoint)> = None;
        let mut rec: Option<(f64, CitedPoint)> = None;
        let mut tp: Option<(f64, CitedPoint)> = None;
        let mut cu: Option<f64> = None;

        for cell in &q.inputs {
            let Some(rest) = cell.key.line.label.strip_prefix("site:") else {
                continue;
            };
            let Some((section, label)) = rest.split_once(':') else {
                continue;
            };
            let PublicValue::Number {
                displayed: Ok(text),
                under_status: None,
                ..
            } = &cell.claim.value
            else {
                continue;
            };
            let val = parse_displayed_f64(text, &cell.locator)?;
            let step = decimal_step_from_text(text);
            if let Some(a) = cell.claim.anchors.first() {
                digests.insert(Digest32(a.artifact_sha256));
            }
            let pt = CitedPoint {
                quarter: quarter.clone(),
                cell: cell.locator.clone(),
                source_sha256: cell.key.reporting_vintage.file_sha256.clone(),
                printed_value: val,
                rounding_step: step,
            };
            let dup = |name: &str| {
                Refusal::new(
                    RefusalCode::SourceCellUnusable208,
                    format!(
                        "Lumwana {quarter} has duplicate {name} cells (at {})",
                        cell.locator
                    ),
                )
            };
            match (section, label) {
                ("average grade" | "average grade (percent)", "processed") if head.is_some() => {
                    return Err(dup("head grade"));
                }
                ("average grade" | "average grade (percent)", "processed") => {
                    head = Some((val, pt));
                }
                ("", "recovery rate (percent)") if rec.is_some() => {
                    return Err(dup("recovery rate"));
                }
                ("", "recovery rate (percent)") => rec = Some((val, pt)),
                ("", "tonnes processed (thousands)") if tp.is_some() => {
                    return Err(dup("tonnes processed"));
                }
                ("", "tonnes processed (thousands)") => tp = Some((val, pt)),
                ("", "production (thousands of tonnes)") if cu.is_some() => {
                    return Err(dup("copper production"));
                }
                ("", "production (thousands of tonnes)") => cu = Some(val),
                _ => {}
            }
        }
        let (Some((g, g_pt)), Some((r, r_pt)), Some((t, t_pt)), Some(c)) = (head, rec, tp, cu)
        else {
            return Err(Refusal::new(
                RefusalCode::SourceCellUnusable208,
                format!(
                    "Lumwana {quarter} is missing one of head grade, recovery, tonnes processed, or copper produced"
                ),
            ));
        };
        targets.push(QuarterAgg {
            quarter: quarter.clone(),
            throughput_kt: t,
            head_grade_cu_pct: g,
            recovery_pct: r,
            copper_kt: c,
            segment_boundary_reset: boundary_quarters.contains(quarter.as_str()),
        });
        grd_pts.push(g_pt);
        rec_pts.push(r_pt);
        tp_pts.push(t_pt);
    }
    if targets.is_empty() {
        return Err(Refusal::new(
            RefusalCode::NoClaimInDomain201,
            "no registered Lumwana public quarters available",
        ));
    }
    let series = vec![
        CitedSeries {
            series_name: "recovery".to_string(),
            unit: "pct".to_string(),
            points: rec_pts,
        },
        CitedSeries {
            series_name: "head_grade".to_string(),
            unit: "pct".to_string(),
            points: grd_pts,
        },
        CitedSeries {
            series_name: "throughput".to_string(),
            unit: "kt".to_string(),
            points: tp_pts,
        },
    ];
    Ok((targets, series, digests.into_iter().collect()))
}

fn synthetic_lumwana_inputs(
    boundary_quarters: &BTreeSet<&str>,
    registry_digest: Digest32,
) -> (Vec<QuarterAgg>, Vec<CitedSeries>, Vec<Digest32>) {
    // Declared synthetic benchmark shaped like 14 Lumwana quarters (2023Q1..2026Q2); never real workbook parity.
    let rows: [(&str, f64, f64, f64); 14] = [
        ("2023Q1", 6_500.0, 0.38, 87.0),
        ("2023Q2", 6_600.0, 0.50, 93.0),
        ("2023Q3", 6_600.0, 0.55, 91.0),
        ("2023Q4", 7_100.0, 0.54, 87.0),
        ("2024Q1", 6_000.0, 0.41, 88.0),
        ("2024Q2", 6_500.0, 0.45, 85.0),
        ("2024Q3", 6_400.0, 0.53, 91.0),
        ("2024Q4", 6_850.0, 0.71, 93.0),
        ("2025Q1", 5_250.0, 0.57, 91.0),
        ("2025Q2", 7_080.0, 0.67, 92.0),
        ("2025Q3", 6_390.0, 0.66, 92.0),
        ("2025Q4", 7_030.0, 0.65, 91.0),
        ("2026Q1", 5_910.0, 0.59, 91.0),
        ("2026Q2", 6_950.0, 0.64, 91.0),
    ];
    let mut targets = Vec::with_capacity(rows.len());
    let mut rec_pts = Vec::with_capacity(rows.len());
    let mut grd_pts = Vec::with_capacity(rows.len());
    let mut tp_pts = Vec::with_capacity(rows.len());
    for (q, tp, g, rec) in rows {
        targets.push(QuarterAgg {
            quarter: q.to_string(),
            throughput_kt: tp,
            head_grade_cu_pct: g,
            recovery_pct: rec,
            copper_kt: tp * (g / 100.0) * (rec / 100.0),
            segment_boundary_reset: boundary_quarters.contains(q),
        });
        rec_pts.push(CitedPoint {
            quarter: q.to_string(),
            cell: format!("{q}:synthetic:recovery"),
            source_sha256: "synthetic-baseline".to_string(),
            printed_value: rec,
            rounding_step: 1.0,
        });
        grd_pts.push(CitedPoint {
            quarter: q.to_string(),
            cell: format!("{q}:synthetic:head_grade"),
            source_sha256: "synthetic-baseline".to_string(),
            printed_value: g,
            rounding_step: 0.01,
        });
        tp_pts.push(CitedPoint {
            quarter: q.to_string(),
            cell: format!("{q}:synthetic:throughput"),
            source_sha256: "synthetic-baseline".to_string(),
            printed_value: tp,
            rounding_step: 1.0,
        });
    }
    let series = vec![
        CitedSeries {
            series_name: "recovery".to_string(),
            unit: "pct".to_string(),
            points: rec_pts,
        },
        CitedSeries {
            series_name: "head_grade".to_string(),
            unit: "pct".to_string(),
            points: grd_pts,
        },
        CitedSeries {
            series_name: "throughput".to_string(),
            unit: "kt".to_string(),
            points: tp_pts,
        },
    ];
    let synth_digest = sha256(b"fmine.pilot_design.lumwana.synthetic.v1");
    (targets, series, vec![registry_digest, synth_digest])
}

fn synthetic_north_mara_inputs(
    registry_digest: Digest32,
) -> (
    Vec<NorthMaraQuarterTarget>,
    Vec<CitedSeries>,
    Vec<Digest32>,
    Vec<ImpliedShareProbe>,
) {
    // Declared synthetic 100%-basis benchmark shaped like North Mara 2024Q4..2026Q2 (E493-E495, E587-E589).
    let rows: [(&str, f64, f64, f64, f64, f64); 7] = [
        ("2024Q4", 710.0, 4.29, 91.1, 89.2, 1_098.0),
        ("2025Q1", 705.0, 3.65, 90.2, 74.6, 1_310.0),
        ("2025Q2", 715.0, 3.30, 89.5, 67.9, 1_455.0),
        ("2025Q3", 720.0, 2.95, 88.8, 60.6, 1_640.0),
        ("2025Q4", 725.0, 2.55, 87.9, 52.3, 1_890.0),
        ("2026Q1", 690.0, 2.05, 86.2, 39.2, 2_280.0),
        ("2026Q2", 710.0, 1.80, 85.0, 35.0, 2_577.0),
    ];
    let mut targets = Vec::with_capacity(rows.len());
    let mut grade_pts = Vec::with_capacity(rows.len());
    let mut rec_pts = Vec::with_capacity(rows.len());
    let mut ore_pts = Vec::with_capacity(rows.len());
    let mut au_pts = Vec::with_capacity(rows.len());
    for (q, ore, g, rec, au100, aisc) in rows {
        targets.push(NorthMaraQuarterTarget {
            quarter: q.to_string(),
            ore_processed_kt: ore,
            head_grade_g_t: g,
            recovery_pct: rec,
            gold_produced_100_koz: au100,
            aisc_per_oz: aisc,
        });
        grade_pts.push(CitedPoint {
            quarter: q.to_string(),
            cell: format!("{q}:synthetic:head_grade"),
            source_sha256: "synthetic-baseline".to_string(),
            printed_value: g,
            rounding_step: 0.01,
        });
        rec_pts.push(CitedPoint {
            quarter: q.to_string(),
            cell: format!("{q}:synthetic:recovery"),
            source_sha256: "synthetic-baseline".to_string(),
            printed_value: rec,
            rounding_step: 0.1,
        });
        ore_pts.push(CitedPoint {
            quarter: q.to_string(),
            cell: format!("{q}:synthetic:ore_processed"),
            source_sha256: "synthetic-baseline".to_string(),
            printed_value: ore,
            rounding_step: 1.0,
        });
        au_pts.push(CitedPoint {
            quarter: q.to_string(),
            cell: format!("{q}:synthetic:gold_produced_100"),
            source_sha256: "synthetic-baseline".to_string(),
            printed_value: au100,
            rounding_step: 0.1,
        });
    }
    let series = vec![
        CitedSeries {
            series_name: "head_grade".to_string(),
            unit: "g/t".to_string(),
            points: grade_pts,
        },
        CitedSeries {
            series_name: "recovery".to_string(),
            unit: "pct".to_string(),
            points: rec_pts,
        },
        CitedSeries {
            series_name: "ore_processed".to_string(),
            unit: "kt".to_string(),
            points: ore_pts,
        },
        CitedSeries {
            series_name: "gold_produced_100".to_string(),
            unit: "koz".to_string(),
            points: au_pts,
        },
    ];
    let e819_probe = ImpliedShareProbe {
        quarter: "2026Q2".to_string(),
        cell: "Barrick_Q2_2026_AISC.xlsx:Q2 2026!M19".to_string(),
        metric: "cost_of_sales_per_oz".to_string(),
        implied_share_lo: 0.8498,
        implied_share_hi: 0.8808,
        source_e_id: "E819".to_string(),
    };
    let synth_digest = sha256(b"fmine.pilot_design.north_mara.synthetic.v1");
    (
        targets,
        series,
        vec![registry_digest, synth_digest],
        vec![e819_probe],
    )
}

fn lumwana_plan(seed_root: u64, code_rev: &str, power_bar_target: f64) -> AnalysisPlan {
    AnalysisPlan {
        site: "lumwana".to_string(),
        attribution_question: "Which mechanism explains the 1.7-2.7 pp grade-normalised Cu recovery gap at Lumwana across 2025-2026 quarters (E566)?".to_string(),
        finding_definitions: vec![
            FindingDefinition {
                name: "head_sampler_bias".to_string(),
                definition: "Systematic positive bias in plant head grade sampler >= 1.5 pp.".to_string(),
            },
            FindingDefinition {
                name: "transitional_ore_share".to_string(),
                definition: "Elevated transitional/oxide ore blend reducing flotation recovery.".to_string(),
            },
            FindingDefinition {
                name: "flotation_circuit_degradation".to_string(),
                definition: "True recovery drop after controlling for head grade and fresh/transitional mix.".to_string(),
            },
        ],
        materiality_threshold_pct: 1.5,
        code_rev: code_rev.to_string(),
        seeds: vec![seed_root],
        stopping_rule: "Freeze before GATE-DATA-01 data request; stop after pre-registered 8-12 quarter readout with no interim peeking.".to_string(),
        null_criteria: vec![
            "No cause exceeds posterior probability 0.80 at 1.5 pp threshold across all twins.".to_string(),
            "Pairwise posterior |corr| > 0.80 refuses individual attribution split.".to_string(),
        ],
        power_bar_target,
        early_kill_rule: "If no feasible subset clears power_bar_target under every twin, open alternate site (North Mara with Bulyanhulu, then Kibali) at month 1.".to_string(),
    }
}

fn north_mara_plan(seed_root: u64, code_rev: &str, power_bar_target: f64) -> AnalysisPlan {
    AnalysisPlan {
        site: NORTH_MARA_SITE.to_string(),
        attribution_question: "Which fraction of the 2024Q4-2026Q2 North Mara grade drop (4.29 -> 1.80 g/t) is driven by Gokona pre-strip/ore delivery vs. GC/resource model bias or dilution?".to_string(),
        finding_definitions: vec![
            FindingDefinition {
                name: "gc_vs_resource_bias".to_string(),
                definition: "Sustained >= 8% grade discrepancy between GC model, resource model, and mill head grade.".to_string(),
            },
            FindingDefinition {
                name: "dilution_ore_loss".to_string(),
                definition: "Mined-to-mill dilution/ore-loss shift exceeding 5 percentage points.".to_string(),
            },
        ],
        materiality_threshold_pct: 5.0,
        code_rev: code_rev.to_string(),
        seeds: vec![seed_root],
        stopping_rule: "Freeze before GATE-DATA-01 data request; stop after 8-12 historical quarters evaluated.".to_string(),
        null_criteria: vec![
            "No model bias exceeds materiality threshold once Gokona pre-strip ore-delivery mix is accounted for.".to_string(),
        ],
        power_bar_target,
        early_kill_rule: "If no feasible subset clears power_bar_target across all K twins, escalate alternate site (Kibali).".to_string(),
    }
}

/// Runs the pre-registered Pilot Protocol Card workflow for Lumwana or North Mara (`BD-356`).
pub fn run_pilot_design(
    workspace_root: &Path,
    args: &PilotDesignArgs,
) -> Result<PilotDesignOutput, Refusal> {
    if args.replicates == 0 || args.replicates > MAX_REPLICATES {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "--replicates must lie in 1..={MAX_REPLICATES}, got {}",
                args.replicates
            ),
        ));
    }
    if args.top_n == 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "--top-n must be >= 1",
        ));
    }
    if let Some(bar) = args.power_bar
        && (!bar.is_finite() || bar <= 0.0 || bar > 1.0)
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("--power-bar ({bar}) must lie in (0, 1]"),
        ));
    }

    let reg_path = workspace_root.join("registries/pilot_twins.toml");
    let reg_text = fs::read_to_string(&reg_path).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("cannot read {}: {e}", reg_path.display()),
        )
    })?;
    let reg_digest = sha256(reg_text.as_bytes());
    let mut ledger = ArtifactLedger::new();

    match args.site {
        PilotSite::Lumwana => {
            let spec = parse_pilot_twins_registry(&reg_text, "lumwana")?;
            let boundaries: BTreeSet<&str> = spec
                .segment_boundaries
                .iter()
                .map(|b| b.quarter.as_str())
                .collect();
            let (targets, series, mut digests) = if args.synthetic {
                synthetic_lumwana_inputs(&boundaries, reg_digest)
            } else {
                let (t, s, mut d) = load_lumwana_public_inputs(workspace_root, &boundaries)?;
                d.push(reg_digest);
                (t, s, d)
            };
            digests.sort();
            digests.dedup();
            let family = TwinFamily::build_and_verify(&spec, args.seed_root, &targets, &series)?;
            let plan = lumwana_plan(
                args.seed_root,
                &args.code_rev,
                args.power_bar.unwrap_or(spec.power_bar_target),
            );
            let card = build_pilot_protocol_card(
                &family,
                &spec,
                "recovery-led",
                &plan,
                &mut ledger,
                args.registered_ns,
                args.first_request_ns,
                &digests,
                args.replicates,
                args.seed_root,
                args.top_n,
            )?;
            let rendered = match args.format {
                PilotFormat::Json => card.render_json_events()?.join("\n"),
                PilotFormat::Markdown => card.render_markdown()?,
            };
            Ok(PilotDesignOutput {
                site: "lumwana",
                synthetic: args.synthetic,
                card_digest: card.card_digest.to_hex(),
                plan_id: card.analysis_plan_id.to_string(),
                rendered,
            })
        }
        PilotSite::NorthMara => {
            let spec = parse_north_mara_registry(&reg_text)?;
            let (targets, series, mut digests, probes) = if args.synthetic {
                synthetic_north_mara_inputs(reg_digest)
            } else {
                let loaded = load_north_mara_public_inputs(workspace_root)?;
                let mut d = loaded.workbook_digests;
                d.push(reg_digest);
                (loaded.targets, loaded.parity_series.to_vec(), d, Vec::new())
            };
            digests.sort();
            digests.dedup();
            let (family, _parity_logs) =
                NorthMaraTwinFamily::build_and_verify(&spec, args.seed_root, &targets, &series)?;
            let plan = north_mara_plan(
                args.seed_root,
                &args.code_rev,
                args.power_bar.unwrap_or(spec.power_bar_target),
            );
            let card = build_north_mara_pilot_card(
                &family,
                &spec,
                &plan,
                &mut ledger,
                args.registered_ns,
                args.first_request_ns,
                &digests,
                &probes,
                args.replicates,
                args.seed_root,
                args.top_n,
            )?;
            let rendered = match args.format {
                PilotFormat::Json => card.render_json_events()?.join("\n"),
                PilotFormat::Markdown => card.render_markdown()?,
            };
            Ok(PilotDesignOutput {
                site: NORTH_MARA_SITE,
                synthetic: args.synthetic,
                card_digest: card.card_digest.to_hex(),
                plan_id: card.analysis_plan_id.to_string(),
                rendered,
            })
        }
    }
}
