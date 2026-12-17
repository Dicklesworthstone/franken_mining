//! DESIGN (bd-o7rb): source-bound, read-only incremental brick updates.
//! The CLI reconstructs its baseline; persistent paging belongs to a future owning adapter.
//! Determinism: BitwisePortable.

use std::path::{Path, PathBuf};

use fmine_core::Digest32;
use fmine_estimate::scheduler::BrickTileScheduleConfig;
use fmine_estimate::scheduler::incremental::{
    BrickConditioningRecord, BrickSnapshotInput, BrickUpdateReport, build_brick_snapshot,
    update_brick_snapshot,
};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_geostat::krige::Search;
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::sim::{
    BRICK_NODES, BrickCoord, BrickGridSpec, BrickRegenSpec, ConditioningPoint, GaussianMean,
    NormalScoreTransform, OriginalValue, SmuSummaryMeta, TailModel,
};
use fmine_registry::toml_subset::{TomlDoc, TomlField, TomlRow, TomlValue, parse_subset};
use fmine_units::{Grade, Qty};

use crate::geotech::{
    default_next_actions, fmt_f64, invalid_input, parse_f64_csv, row_req_f64, row_req_str,
    row_req_u64, top_req_f64, top_req_str, top_req_u64,
};
use crate::{Envelope, json_string as js, worksheet_input};

pub(crate) const VERB: &str = "strata update";
pub(crate) const USAGE: &str =
    "strata update --before <worksheet.toml> --after <worksheet.toml> [--verify-full]";
const INPUT_SCHEMA: &str = "fmine.strata-bricks.v1";
const OUTPUT_SCHEMA: &str = "fmine.strata-update.v1";
const NO_CLAIM: &str = "Conditional simulation over supplied active sample inventories in one hard domain. The CLI reconstructs the before snapshot in memory, then performs the incremental update. Page IDs identify declared dependencies, not observed disk reads. This supplies synthetic or declared-input correctness evidence, not persistent-cache performance, site calibration, resource classification or execution authorization.";
pub(crate) const ROBOT_DOCS_JSON: &str = r#"{"command":"strata update --before <worksheet.toml> --after <worksheet.toml> [--verify-full]","input_schema":"fmine.strata-bricks.v1","output_schema":"fmine.strata-update.v1","example_before":"tests/strata/update_before.toml","example_after":"tests/strata/update_after.toml","inputs":"Complete active sample inventories; metre coordinates and g_per_t grades, explicit recipe, transform, data cutoff and hard domain. Each sample carries a stable id, page_id, domain, available_ns and recorded_ns.","output":"Both source SHA-256s, old/new snapshot anchors, affected brick causes and sample/page IDs, removed coordinates, reused/rebuilt counts, exact-result digests, cut-off tonnes and metal. --verify-full refuses a mismatch against fresh regeneration.","limits":"Read-only. Reconstructs the baseline; no persistent-cache or scale claim. Unknown fields, late samples and excessive declared workloads refuse. All authority flags remain false."}"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    before: PathBuf,
    after: PathBuf,
    verify_full: bool,
}

pub(crate) fn parse(words: &[String]) -> Result<Options, String> {
    let invalid = || format!("expected 'fmine {USAGE}'");
    if words.first().map(String::as_str) != Some("strata")
        || words.get(1).map(String::as_str) != Some("update")
    {
        return Err(invalid());
    }
    let mut before = None;
    let mut after = None;
    let mut verify_full = false;
    let mut i = 2;
    while let Some(word) = words.get(i) {
        match word.as_str() {
            "--before" | "--after" => {
                let slot = if word == "--before" {
                    &mut before
                } else {
                    &mut after
                };
                i += 1;
                let path = words
                    .get(i)
                    .filter(|s| !s.trim().is_empty() && !s.starts_with("--"))
                    .ok_or_else(invalid)?;
                if slot.replace(PathBuf::from(path)).is_some() {
                    return Err(invalid());
                }
            }
            "--verify-full" if !verify_full => verify_full = true,
            _ => return Err(invalid()),
        }
        i += 1;
    }
    Ok(Options {
        before: before.ok_or_else(invalid)?,
        after: after.ok_or_else(invalid)?,
        verify_full,
    })
}

fn keys(fields: &[TomlField], allowed: &[&str]) -> Result<(), Refusal> {
    for field in fields {
        if !allowed.contains(&field.key.as_str()) {
            return Err(invalid_input(format!(
                "strata update: unknown key '{}' at line {}",
                field.key, field.line
            )));
        }
    }
    Ok(())
}

fn triple(doc: &TomlDoc, key: &str) -> Result<[f64; 3], Refusal> {
    parse_f64_csv(top_req_str(doc, key)?, key)?
        .try_into()
        .map_err(|_| {
            invalid_input(format!(
                "{key} requires exactly three comma-separated values"
            ))
        })
}

fn ranges(doc: &TomlDoc, key: &str) -> Result<Ranges, Refusal> {
    let [major, semi, minor] = triple(doc, key)?;
    Ok(Ranges {
        major_m: Qty::new(major),
        semi_m: Qty::new(semi),
        minor_m: Qty::new(minor),
    })
}

fn rotation(doc: &TomlDoc, key: &str) -> Result<Rotation, Refusal> {
    let [azimuth, dip, rake] = triple(doc, key)?;
    Ok(Rotation {
        azimuth_deg: Qty::new(azimuth),
        dip_deg: Qty::new(dip),
        rake_deg: Qty::new(rake),
    })
}

fn small_u32(value: u64, key: &str) -> Result<u32, Refusal> {
    value
        .try_into()
        .map_err(|_| invalid_input(format!("{key} exceeds u32")))
}

fn coord(row: &TomlRow, key: &str) -> Result<i32, Refusal> {
    match row.get(key).map(|f| &f.value) {
        Some(TomlValue::Int(v)) => {
            i32::try_from(*v).map_err(|_| invalid_input(format!("{key} exceeds i32")))
        }
        _ => Err(invalid_input(format!("brick.{key} requires an integer"))),
    }
}

struct Loaded {
    input: BrickSnapshotInput,
    source_json: String,
    as_of_ns: u64,
}

fn inventory(
    doc: &TomlDoc,
    as_of_ns: u64,
    transform: &NormalScoreTransform,
) -> Result<(Vec<BrickCoord>, Vec<BrickConditioningRecord>), Refusal> {
    let mut coords = Vec::new();
    let mut conditioning = Vec::new();
    for row in &doc.rows {
        match row.table.as_str() {
            "brick" => {
                keys(&row.fields, &["x", "y", "z"])?;
                coords.push(
                    BrickCoord::new(coord(row, "x")?, coord(row, "y")?, coord(row, "z")?)
                        .map_err(|e| e.to_refusal())?,
                );
            }
            "sample" => {
                keys(
                    &row.fields,
                    &[
                        "id",
                        "page_id",
                        "domain",
                        "x_m",
                        "y_m",
                        "z_m",
                        "grade_gpt",
                        "available_ns",
                        "recorded_ns",
                    ],
                )?;
                if row_req_u64(row, "available_ns")? > as_of_ns
                    || row_req_u64(row, "recorded_ns")? > as_of_ns
                {
                    return Err(Refusal::new(
                        RefusalCode::AssayLookahead108,
                        format!(
                            "sample {} is unavailable or unrecorded at the declared as_of_ns",
                            row_req_str(row, "id")?
                        ),
                    ));
                }
                let grade = row_req_f64(row, "grade_gpt")?;
                if grade < 0.0 {
                    return Err(invalid_input("sample grade_gpt must be nonnegative"));
                }
                conditioning.push(BrickConditioningRecord {
                    id: row_req_str(row, "id")?.to_owned(),
                    page_id: row_req_str(row, "page_id")?.to_owned(),
                    domain: small_u32(row_req_u64(row, "domain")?, "sample.domain")?,
                    point: ConditioningPoint {
                        pos_m: [
                            Qty::new(row_req_f64(row, "x_m")?),
                            Qty::new(row_req_f64(row, "y_m")?),
                            Qty::new(row_req_f64(row, "z_m")?),
                        ],
                        value: transform
                            .forward(OriginalValue(Qty::new(grade)))
                            .map_err(|e| e.to_refusal())?
                            .0,
                    },
                });
            }
            other => return Err(invalid_input(format!("unknown Strata table '{other}'"))),
        }
    }
    Ok((coords, conditioning))
}

fn recipe(
    doc: &TomlDoc,
    domain: u32,
    n_lines: usize,
    min_samples: usize,
    max_samples: usize,
) -> Result<BrickRegenSpec, Refusal> {
    let shape = match top_req_str(doc, "model_shape")? {
        "spherical" => Shape::Spherical,
        "exponential" => Shape::Exponential,
        "gaussian" => Shape::Gaussian,
        _ => {
            return Err(invalid_input(
                "model_shape must be spherical, exponential or gaussian",
            ));
        }
    };
    let model = Model::new(
        Qty::new(top_req_f64(doc, "nugget")?),
        vec![Structure {
            shape,
            sill: Qty::new(top_req_f64(doc, "sill")?),
            ranges: ranges(doc, "model_ranges_m_csv")?,
            rotation: rotation(doc, "model_angles_deg_csv")?,
        }],
    )
    .map_err(|e| e.to_refusal())?;
    let spec_hash = Digest32(
        fmine_calib::record::parse_hex32(top_req_str(doc, "spec_hash")?)
            .ok_or_else(|| invalid_input("spec_hash requires a 32-byte hexadecimal digest"))?,
    );
    let grid = BrickGridSpec::new(
        triple(doc, "origin_m_csv")?.map(Qty::new),
        triple(doc, "spacing_m_csv")?.map(Qty::new),
    )
    .map_err(|e| e.to_refusal())?;
    Ok(BrickRegenSpec {
        spec_hash,
        seed_root: top_req_u64(doc, "seed_root")?,
        partition: small_u32(top_req_u64(doc, "partition")?, "partition")?,
        domain,
        var_group: small_u32(top_req_u64(doc, "var_group")?, "var_group")?,
        model,
        n_lines,
        grid,
        search: Search {
            radii: ranges(doc, "search_radii_m_csv")?,
            rotation: rotation(doc, "search_angles_deg_csv")?,
            min_samples,
            max_samples,
        },
        prior_mean: GaussianMean(Qty::new(top_req_f64(doc, "prior_mean")?)),
    })
}

fn load(root: &Path, path: &Path) -> Result<Loaded, Refusal> {
    let full = if path.is_absolute() {
        path.to_owned()
    } else {
        root.join(path)
    };
    let (text, source) = worksheet_input::read(&full, "Strata brick worksheet", 1_048_576)?;
    let doc = parse_subset(&text).map_err(|e| invalid_input(format!("Strata worksheet: {e}")))?;
    keys(
        &doc.top,
        &[
            "schema",
            "spec_hash",
            "code_revision",
            "support_id",
            "crs",
            "coordinate_unit",
            "grade_unit",
            "as_of_ns",
            "partition",
            "domain",
            "var_group",
            "seed_root",
            "n_lines",
            "model_shape",
            "nugget",
            "sill",
            "model_ranges_m_csv",
            "model_angles_deg_csv",
            "search_radii_m_csv",
            "search_angles_deg_csv",
            "min_samples",
            "max_samples",
            "prior_mean",
            "origin_m_csv",
            "spacing_m_csv",
            "realizations",
            "tile_bricks",
            "dry_density_t_per_m3",
            "cutoffs_gpt_csv",
            "transform_gpt_csv",
            "tail_min_gpt",
            "tail_max_gpt",
            "dependency_complete",
        ],
    )?;
    if top_req_str(&doc, "schema")? != INPUT_SCHEMA
        || top_req_str(&doc, "coordinate_unit")? != "m"
        || top_req_str(&doc, "grade_unit")? != "g_per_t"
    {
        return Err(invalid_input(
            "strata update requires fmine.strata-bricks.v1, metre coordinates and g_per_t grades",
        ));
    }
    let as_of_ns = top_req_u64(&doc, "as_of_ns")?;
    if as_of_ns > i64::MAX as u64 {
        return Err(invalid_input(
            "as_of_ns exceeds the supported UTC nanosecond range",
        ));
    }
    let domain = small_u32(top_req_u64(&doc, "domain")?, "domain")?;
    if domain == 0 || domain > u16::MAX as u32 {
        return Err(invalid_input(
            "strata update requires a hard domain ID in 1..=65535; soft contacts need their own declared model",
        ));
    }
    let complete = match top_req_str(&doc, "dependency_complete")? {
        "true" => true,
        "false" => false,
        _ => {
            return Err(invalid_input(
                "dependency_complete must be \"true\" or \"false\"",
            ));
        }
    };
    let transform_values: Vec<_> =
        parse_f64_csv(top_req_str(&doc, "transform_gpt_csv")?, "transform_gpt_csv")?
            .into_iter()
            .map(Qty::new)
            .collect();
    let tails = TailModel::linear(
        OriginalValue(Qty::new(top_req_f64(&doc, "tail_min_gpt")?)),
        OriginalValue(Qty::new(top_req_f64(&doc, "tail_max_gpt")?)),
    );
    if transform_values.iter().any(|v| v.value() < 0.0) || top_req_f64(&doc, "tail_min_gpt")? < 0.0
    {
        return Err(invalid_input(
            "physical grade transform bounds must be nonnegative",
        ));
    }
    let transform =
        NormalScoreTransform::fit(&transform_values, tails).map_err(|e| e.to_refusal())?;
    let (coords, conditioning) = inventory(&doc, as_of_ns, &transform)?;
    let realizations = small_u32(top_req_u64(&doc, "realizations")?, "realizations")?;
    let max_samples = top_req_u64(&doc, "max_samples")?;
    let min_samples = top_req_u64(&doc, "min_samples")?;
    let n_lines = top_req_u64(&doc, "n_lines")?;
    let tile_bricks = top_req_u64(&doc, "tile_bricks")?;
    // DESIGN: bounded interactive adapter. The pure engine owns larger workloads and budgets.
    if coords.is_empty()
        || coords.len() > 64
        || conditioning.len() > 2048
        || realizations == 0
        || realizations > 32
        || max_samples == 0
        || max_samples > 32
        || min_samples > max_samples
        || n_lines == 0
        || n_lines > 128
        || tile_bricks == 0
        || tile_bricks > 64
        || (coords.len() as u128)
            * BRICK_NODES as u128
            * u128::from(realizations)
            * u128::from(max_samples).pow(3)
            > 50_000_000
    {
        return Err(invalid_input(
            "declared workload exceeds the bounded Strata update adapter; use smaller brick inventories/ensembles/neighborhoods",
        ));
    }
    let input = BrickSnapshotInput {
        spec: recipe(
            &doc,
            domain,
            n_lines as usize,
            min_samples as usize,
            max_samples as usize,
        )?,
        coords,
        conditioning,
        transform_values,
        tails,
        summary_meta: SmuSummaryMeta {
            cutoffs: [Qty::new(f64::INFINITY); 4],
            distance_to_data_m: Qty::new(0.0),
            domain_probs: [Qty::new(1.0), Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)],
            domain_ids: [domain as u16, 0, 0, 0],
            soft_contact: false,
        },
        config: BrickTileScheduleConfig {
            tile_bricks: tile_bricks as usize,
            realizations,
            cutoffs_gpt: parse_f64_csv(top_req_str(&doc, "cutoffs_gpt_csv")?, "cutoffs_gpt_csv")?
                .into_iter()
                .map(Grade::from_g_per_t)
                .collect(),
            dry_bulk_density: Qty::new(top_req_f64(&doc, "dry_density_t_per_m3")?),
            budget: None,
        },
        data_vintage: Digest32(source.artifact_sha256),
        code_revision: top_req_str(&doc, "code_revision")?.to_owned(),
        support_id: top_req_str(&doc, "support_id")?.to_owned(),
        crs: top_req_str(&doc, "crs")?.to_owned(),
        dependency_complete: complete,
    };
    Ok(Loaded {
        input,
        source_json: worksheet_input::source_json(&source, text.len()),
        as_of_ns,
    })
}

fn coord_json(coord: BrickCoord) -> String {
    format!("[{},{},{}]", coord.bx, coord.by, coord.bz)
}

fn strings(values: &[String]) -> String {
    format!(
        "[{}]",
        values.iter().map(|s| js(s)).collect::<Vec<_>>().join(",")
    )
}

fn render(before: &Loaded, after: &Loaded, update: &BrickUpdateReport, verified: bool) -> Envelope {
    let report = update.snapshot.report();
    let invalidated = update
        .invalidated
        .iter()
        .map(|row| {
            format!(
                "{{\"coord\":{},\"causes\":{},\"sample_ids\":{},\"page_ids\":{}}}",
                coord_json(row.coord),
                strings(&row.causes),
                strings(&row.sample_ids),
                strings(&row.page_ids)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let removed = update
        .removed_bricks
        .iter()
        .map(|c| coord_json(*c))
        .collect::<Vec<_>>()
        .join(",");
    let cutoffs = report.cutoffs.iter().map(|row| format!(
        "{{\"cutoff_gpt\":{},\"expected_dry_tonnes\":{},\"expected_metal_grams\":{},\"derived_grade_gpt\":{}}}",
        fmt_f64(row.cutoff_gpt.g_per_t()), fmt_f64(row.expected_dry_tonnes.value()),
        fmt_f64(row.expected_metal_grams.value()), fmt_f64(row.derived_grade_gpt.g_per_t())
    )).collect::<Vec<_>>().join(",");
    let roots = report
        .realization_merkle_roots
        .iter()
        .map(|d| js(&d.to_hex()))
        .collect::<Vec<_>>()
        .join(",");
    let payload = format!(
        "{{\"schema\":{},\"before_source\":{},\"after_source\":{},\"before_as_of_ns\":{},\"after_as_of_ns\":{},\"previous_anchor\":{},\"snapshot_anchor\":{},\"previous_vintage\":{},\"new_vintage\":{},\"schedule_digest\":{},\"rebuilt_bricks\":{},\"reused_bricks\":{},\"removed_bricks\":[{removed}],\"invalidated\":[{invalidated}],\"touched_page_ids\":{},\"broad_reasons\":{},\"realization_merkle_roots\":[{roots}],\"cutoffs\":[{cutoffs}],\"evidence_class\":\"modelled_uncalibrated\",\"full_rebuild_verified\":{}}}",
        js(OUTPUT_SCHEMA),
        before.source_json,
        after.source_json,
        before.as_of_ns,
        after.as_of_ns,
        js(&update.previous_anchor.to_hex()),
        js(&report.anchor_digest.to_hex()),
        js(&update.previous_vintage.to_hex()),
        js(&update.new_vintage.to_hex()),
        js(&report.schedule_digest.to_hex()),
        update.rebuilt_bricks,
        update.reused_bricks,
        strings(&update.touched_page_ids),
        strings(&update.broad_reasons),
        if verified { "true" } else { "null" },
    );
    let mut md = format!(
        "# Strata incremental update\n\nRebuilt {} bricks; reused {} bricks; removed {} bricks.\n\nBefore source SHA-256: {}\n\nAfter source SHA-256: {}\n\nPrevious reader anchor: {}\n\nNew reader anchor: {}\n\nFull rebuild comparison: {}.\n\n",
        update.rebuilt_bricks,
        update.reused_bricks,
        update.removed_bricks.len(),
        before.input.data_vintage,
        after.input.data_vintage,
        update.previous_anchor,
        report.anchor_digest,
        if verified {
            "bit-identical"
        } else {
            "not requested"
        },
    );
    md.push_str("| Brick | Rebuild causes | Sample IDs |\n|---|---|---|\n");
    for row in &update.invalidated {
        md.push_str(&format!(
            "| {} | {} | {} |\n",
            coord_json(row.coord),
            worksheet_input::markdown_cell(&row.causes.join(", ")),
            worksheet_input::markdown_cell(&row.sample_ids.join(", "))
        ));
    }
    if !update.broad_reasons.is_empty() {
        md.push_str(&format!(
            "\nBroad rebuild: {}.\n",
            worksheet_input::markdown_cell(&update.broad_reasons.join(", "))
        ));
    }
    md.push_str(&format!("\n{NO_CLAIM}\n"));
    let mut env = Envelope::ok(VERB, payload, default_next_actions());
    env.certificate = Some(report.anchor_digest.to_hex());
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    env
}

pub(crate) fn execute(options: &Options, root: &Path) -> Envelope {
    let run = || -> Result<Envelope, Refusal> {
        let before = load(root, &options.before)?;
        let after = load(root, &options.after)?;
        if after.as_of_ns < before.as_of_ns {
            return Err(Refusal::new(
                RefusalCode::StaleAnchor502,
                "after data cut precedes before data cut",
            ));
        }
        let previous = build_brick_snapshot(&before.input)?;
        let update =
            update_brick_snapshot(&previous, previous.report().anchor_digest, &after.input)?;
        if options.verify_full {
            let fresh = build_brick_snapshot(&after.input)?;
            if fresh.report() != update.snapshot.report() {
                return Err(Refusal::new(
                    RefusalCode::StaleAnchor502,
                    "incremental Strata result differs from fresh regeneration",
                ));
            }
        }
        Ok(render(&before, &after, &update, options.verify_full))
    };
    run().unwrap_or_else(|r| Envelope::refused(VERB, r, default_next_actions()))
}
