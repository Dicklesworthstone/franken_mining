//! Conservative incremental brick regeneration (bd-o7rb, PO-STRATA-7).
//!
//! Determinism: BitwisePortable
//! The adapter supplies the complete admitted inventory at each
//! cut. This pure engine checks both neighbourhoods and publishes a replacement only after all
//! affected bricks succeed. It retains compact summaries, never realization arrays. Logical
//! page IDs describe dependencies, not measured filesystem reads.

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::SpatialSupport;
use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_core::rand::RngKey;
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_geostat::SampleValue;
use fmine_geostat::model::{Ranges, Rotation, Shape};
use fmine_geostat::samples::{Sample, SampleSet};
use fmine_geostat::sim::{
    BRICK_EDGE, BRICK_NODES, BrickCoord, BrickCutoffAccumulation, BrickRegenSpec,
    ConditioningPoint, NormalScoreTransform, SkParams, SmuSummary, SmuSummaryMeta,
    SparseBrickSummaryGrid, TailModel, TurningBandsConfig, TurningBandsField, brick_merkle_root,
};
use fmine_geostat::spatial_index::{AnisotropicSpatialIndex, SearchConstraints};
use fmine_runtime::budget::{Meter, OnExhaust};
use fmine_units::{Grade, Qty};

use super::{BrickTileScheduleConfig, ScheduledBrickRecord, TiledCutoffSummary, neumaier_sum};

/// One admitted observation with a stable identity and logical source page.
#[derive(Clone, Debug, PartialEq)]
pub struct BrickConditioningRecord {
    pub id: String,
    pub page_id: String,
    pub domain: u32,
    pub point: ConditioningPoint,
}

/// Complete inputs at one immutable cut. Availability and custody admission belong to the adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct BrickSnapshotInput {
    pub spec: BrickRegenSpec,
    pub coords: Vec<BrickCoord>,
    pub conditioning: Vec<BrickConditioningRecord>,
    pub transform_values: Vec<Qty<SampleValue>>,
    pub tails: TailModel,
    pub summary_meta: SmuSummaryMeta,
    pub config: BrickTileScheduleConfig,
    pub data_vintage: Digest32,
    pub code_revision: String,
    pub support_id: String,
    pub crs: String,
    /// False forbids reuse. Full regeneration remains conditional on the supplied inventory.
    pub dependency_complete: bool,
}

/// Snapshot identity and physical results; execution quotas are not part of its digest.
#[derive(Clone, Debug, PartialEq)]
pub struct BrickSnapshotReport {
    pub anchor_digest: Digest32,
    pub data_vintage: Digest32,
    pub schedule_digest: Digest32,
    pub realization_merkle_roots: Vec<Digest32>,
    pub cutoffs: Vec<TiledCutoffSummary>,
    pub brick_records: Vec<ScheduledBrickRecord>,
    pub evidence_class: EvidenceClass,
}

/// Immutable cache whose physical summaries and dependencies are committed by its anchor.
#[derive(Clone, Debug)]
pub struct BrickSnapshot {
    input: BrickSnapshotInput,
    bricks: BTreeMap<BrickCoord, CachedBrick>,
    report: BrickSnapshotReport,
}

impl BrickSnapshot {
    #[must_use]
    pub fn report(&self) -> &BrickSnapshotReport {
        &self.report
    }

    /// Compact physical summaries in canonical node order. No mutable cache access is exposed.
    #[must_use]
    pub fn summaries(&self, coord: BrickCoord) -> Option<&[SmuSummary]> {
        self.bricks.get(&coord).map(|b| b.summaries.as_slice())
    }
}

/// Why a current brick needs regeneration, including old and new dependent observations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrickInvalidation {
    pub coord: BrickCoord,
    pub causes: Vec<String>,
    pub sample_ids: Vec<String>,
    pub page_ids: Vec<String>,
}

/// A complete update. Failure returns no replacement and never mutates the old snapshot.
#[derive(Clone, Debug)]
pub struct BrickUpdateReport {
    pub snapshot: BrickSnapshot,
    pub previous_anchor: Digest32,
    pub previous_vintage: Digest32,
    pub new_vintage: Digest32,
    pub rebuilt_bricks: usize,
    pub reused_bricks: usize,
    pub removed_bricks: Vec<BrickCoord>,
    pub invalidated: Vec<BrickInvalidation>,
    pub touched_page_ids: Vec<String>,
    pub broad_reasons: Vec<String>,
    pub budget_polls_spent: u64,
    pub budget_cost_spent: u64,
}

#[derive(Clone, Debug)]
struct Dependencies {
    kriging: Digest32,
    distance: Digest32,
    sample_ids: Vec<String>,
    page_ids: Vec<String>,
}

#[derive(Clone, Debug)]
struct CachedBrick {
    coord: BrickCoord,
    dependencies: Dependencies,
    accumulation: BrickCutoffAccumulation,
    realization_digests: Vec<Digest32>,
    summaries: Vec<SmuSummary>,
    seal: Digest32,
}

struct Prepared {
    input: BrickSnapshotInput,
    records: Vec<BrickConditioningRecord>,
    points: Vec<ConditioningPoint>,
    index: AnisotropicSpatialIndex,
    transform: NormalScoreTransform,
    recipe_digest: Digest32,
    inventory_digest: Digest32,
}

fn domain(what: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, what)
}

fn prepare(input: &BrickSnapshotInput) -> Result<Prepared, Refusal> {
    if input.data_vintage == Digest32([0; 32]) {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            "incremental bricks require a data vintage",
        ));
    }
    if input.code_revision.trim().is_empty()
        || input.support_id.trim().is_empty()
        || input.crs.trim().is_empty()
        || input.coords.is_empty()
        || input.config.tile_bricks == 0
        || input.config.realizations == 0
        || input.config.cutoffs_gpt.is_empty()
        || input.config.cutoffs_gpt.len() > 4
    {
        return Err(domain(
            "incremental bricks require a recipe, support, CRS, active coordinates and nonzero schedule",
        ));
    }
    let rho = input.config.dry_bulk_density.value();
    if !rho.is_finite() || rho <= 0.0 {
        return Err(domain(
            "incremental dry bulk density must be finite and positive",
        ));
    }
    if !input.summary_meta.distance_to_data_m.value().is_finite()
        || input.summary_meta.distance_to_data_m.value() < 0.0
        || input
            .summary_meta
            .domain_probs
            .iter()
            .any(|p| !p.value().is_finite() || !(0.0..=1.0).contains(&p.value()))
    {
        return Err(domain(
            "incremental summary metadata must have finite distance and domain probabilities",
        ));
    }
    for (i, c) in input.config.cutoffs_gpt.iter().enumerate() {
        if !c.g_per_t().is_finite()
            || c.g_per_t() < 0.0
            || (i > 0 && c.g_per_t() <= input.config.cutoffs_gpt[i - 1].g_per_t())
        {
            return Err(domain(
                "incremental cutoffs must be finite, nonnegative and strictly increasing",
            ));
        }
    }
    let mut input = input.clone();
    input.coords.sort();
    input.coords.dedup();
    for coord in &input.coords {
        coord.pack_key().map_err(|e| e.to_refusal())?;
    }
    input.conditioning.sort_by(|a, b| a.id.cmp(&b.id));
    for (i, record) in input.conditioning.iter().enumerate() {
        if record.id.trim().is_empty()
            || record.page_id.trim().is_empty()
            || (i > 0 && input.conditioning[i - 1].id == record.id)
            || !record.point.value.value().is_finite()
            || record.point.pos_m.iter().any(|x| !x.value().is_finite())
        {
            return Err(domain(
                "incremental conditioning requires unique IDs, page IDs and finite observations",
            ));
        }
    }
    input.summary_meta.cutoffs = [Qty::new(f64::INFINITY); 4];
    for (i, c) in input.config.cutoffs_gpt.iter().enumerate() {
        input.summary_meta.cutoffs[i] = Qty::new(c.g_per_t());
    }
    let transform = NormalScoreTransform::fit(&input.transform_values, input.tails)
        .map_err(|e| e.to_refusal())?;
    SkParams::new(
        input.spec.model.clone(),
        input.spec.search,
        input.spec.prior_mean,
    )
    .map_err(|e| e.to_refusal())?;
    let records: Vec<_> = input
        .conditioning
        .iter()
        .filter(|r| r.domain == input.spec.domain)
        .cloned()
        .collect();
    let points: Vec<_> = records.iter().map(|r| r.point).collect();
    let samples = points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            Ok(Sample {
                east_m: p.pos_m[0],
                north_m: p.pos_m[1],
                up_m: p.pos_m[2],
                value: Qty::new(p.value.value()),
                hole: u32::try_from(i).map_err(|_| domain("too many conditioning observations"))?,
            })
        })
        .collect::<Result<Vec<_>, Refusal>>()?;
    let samples = SampleSet::new(
        &input.crs,
        SpatialSupport::PointCore,
        records.iter().map(|r| r.id.clone()).collect(),
        samples,
    )
    .map_err(|e| e.to_refusal())?;
    let index = AnisotropicSpatialIndex::build(
        &samples,
        input.spec.search.radii,
        input.spec.search.rotation,
        None,
    )
    .map_err(|e| e.to_refusal())?;
    // The simulator evaluates residuals for every admitted observation, even an unused neighbour.
    // Validate that global arithmetic before permitting cache reuse.
    for realization in 0..input.config.realizations {
        let key = RngKey {
            seed_root: input.spec.seed_root,
            partition: input.spec.partition,
            domain: input.spec.domain,
            var_group: input.spec.var_group,
            realization,
            brick: 0,
        };
        let cfg = TurningBandsConfig::new(
            input.spec.model.clone(),
            input.spec.n_lines,
            input.spec.grid.origin_m,
            key,
        )
        .map_err(|e| e.to_refusal())?;
        let field = TurningBandsField::new(&cfg).map_err(|e| e.to_refusal())?;
        for point in &points {
            let value = field
                .eval_unconditional(point.pos_m)
                .map_err(|e| e.to_refusal())?;
            if !((point.value.value() - input.spec.prior_mean.0.value()) - value.value())
                .is_finite()
            {
                return Err(domain("incremental conditioning residual is not finite"));
            }
        }
    }
    let recipe_digest = recipe_digest(&input);
    let inventory_digest = inventory_digest(&input, recipe_digest);
    Ok(Prepared {
        input,
        records,
        points,
        index,
        transform,
        recipe_digest,
        inventory_digest,
    })
}

fn dependencies(prepared: &Prepared, coord: BrickCoord) -> Result<Dependencies, Refusal> {
    let mut kriging = Encoder::new_frame(*b"INKR", 1);
    let mut distance = Encoder::new_frame(*b"INDI", 1);
    let mut ids = BTreeSet::new();
    let mut pages = BTreeSet::new();
    let search = prepared.input.spec.search;
    let constraints = SearchConstraints::unconstrained(search.min_samples, search.max_samples);
    for target in prepared.input.spec.grid.brick_node_coords(coord) {
        let (hits, _) = prepared
            .index
            .query(target, &constraints)
            .map_err(|e| e.to_refusal())?;
        kriging.put_u64(hits.len() as u64);
        for hit in hits {
            let record = &prepared.records[hit.sample_index];
            encode_record(&mut kriging, record);
            ids.insert(record.id.clone());
            pages.insert(record.page_id.clone());
        }
        // SmuSummary uses nearest Euclidean data without the kriging radius limit.
        let mut nearest: Option<(usize, f64)> = None;
        for (i, record) in prepared.records.iter().enumerate() {
            let d: [f64; 3] =
                std::array::from_fn(|k| record.point.pos_m[k].value() - target[k].value());
            let squared = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            if !squared.is_finite() {
                return Err(domain("incremental nearest-data distance overflow"));
            }
            if nearest.is_none_or(|(_, best)| squared < best) {
                nearest = Some((i, squared));
            }
        }
        if let Some((i, squared)) = nearest {
            let record = &prepared.records[i];
            distance.put_u8(1);
            distance.put_str(&record.id);
            distance.put_str(&record.page_id);
            put_float(&mut distance, squared);
            ids.insert(record.id.clone());
            pages.insert(record.page_id.clone());
        } else {
            distance.put_u8(0);
            put_float(
                &mut distance,
                prepared.input.summary_meta.distance_to_data_m.value(),
            );
        }
    }
    Ok(Dependencies {
        kriging: blake3_hash(&kriging.finish()),
        distance: blake3_hash(&distance.finish()),
        sample_ids: ids.into_iter().collect(),
        page_ids: pages.into_iter().collect(),
    })
}

fn generate(
    prepared: &Prepared,
    coord: BrickCoord,
    dependencies: Dependencies,
) -> Result<CachedBrick, Refusal> {
    let input = &prepared.input;
    let mut grid = SparseBrickSummaryGrid::new(input.spec.spec_hash, input.spec.grid)
        .map_err(|e| e.to_refusal())?;
    let accumulation = grid
        .populate_brick_with_cutoffs(
            &input.spec,
            coord,
            input.config.realizations,
            &prepared.points,
            &prepared.transform,
            &input.summary_meta,
        )
        .map_err(|e| e.to_refusal())?;
    let realization_digests = (0..input.config.realizations)
        .map(|r| {
            grid.expected_brick_digest(coord, r)
                .ok_or_else(|| domain("missing generated brick digest"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut summaries = Vec::with_capacity(BRICK_NODES);
    for x in 0..BRICK_EDGE {
        for y in 0..BRICK_EDGE {
            for z in 0..BRICK_EDGE {
                summaries.push(
                    grid.get_summary(coord.voxel_coord(x, y, z))
                        .ok_or_else(|| domain("missing generated brick summary"))?,
                );
            }
        }
    }
    if summaries.iter().any(|s| {
        [
            s.e_type,
            s.cond_variance,
            s.p10_metal,
            s.p50_metal,
            s.p90_metal,
            s.distance_to_data_m,
        ]
        .into_iter()
        .chain(s.prob_above_cutoffs)
        .any(|v| !v.is_finite())
    }) {
        return Err(domain("incremental compact summary is not finite"));
    }
    let mut brick = CachedBrick {
        coord,
        dependencies,
        accumulation,
        realization_digests,
        summaries,
        seal: Digest32([0; 32]),
    };
    brick.seal = brick_seal(&brick);
    Ok(brick)
}

fn checkpoint(meter: &mut Option<Meter>, rebuild: bool, realizations: u32) -> Result<(), Refusal> {
    if let Some(meter) = meter {
        meter.poll(0).map_err(|e| {
            domain(format!(
                "incremental update cancelled before publication: {e:?}"
            ))
        })?;
        if rebuild {
            let cost = (BRICK_NODES as u64)
                .checked_mul(u64::from(realizations))
                .ok_or_else(|| domain("incremental cost quota overflow"))?;
            meter.charge(cost, 0).map_err(|e| {
                domain(format!(
                    "incremental update cancelled before publication: {e:?}"
                ))
            })?;
        }
    }
    Ok(())
}

/// Regenerate a complete baseline and retain sealed compact summaries for later updates.
///
/// # Errors
/// Refuses invalid physical inputs, simulation failures, and exhausted generation budgets.
pub fn build_brick_snapshot(input: &BrickSnapshotInput) -> Result<BrickSnapshot, Refusal> {
    let prepared = prepare(input)?;
    let mut meter = input
        .config
        .budget
        .map(|b| Meter::start(b, OnExhaust::Cancel, 0));
    let mut bricks = BTreeMap::new();
    for &coord in &prepared.input.coords {
        checkpoint(&mut meter, true, input.config.realizations)?;
        let deps = dependencies(&prepared, coord)?;
        bricks.insert(coord, generate(&prepared, coord, deps)?);
    }
    finish(prepared, bricks)
}

/// Discover both lost and new influences and regenerate only proven affected bricks.
///
/// The previous anchor must be the separately retained reader anchor. A changed recipe, support,
/// transform or uncertain dependency inventory forces a full rebuild of the current domain.
///
/// # Errors
/// Refuses a stale reader anchor, corrupt cached content, invalid new inputs, simulation failures,
/// and exhausted generation budgets. The previous snapshot remains readable on every error path.
pub fn update_brick_snapshot(
    previous: &BrickSnapshot,
    expected_previous_anchor: Digest32,
    next_input: &BrickSnapshotInput,
) -> Result<BrickUpdateReport, Refusal> {
    if previous.report.anchor_digest != expected_previous_anchor {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            "incremental previous reader anchor differs",
        ));
    }
    let old = prepare(&previous.input)?;
    for brick in previous.bricks.values() {
        if brick_seal(brick) != brick.seal
            || brick.summaries.len() != BRICK_NODES
            || brick.realization_digests.len() != previous.input.config.realizations as usize
        {
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                "incremental old brick contents do not match their seal",
            ));
        }
    }
    let old_recipe_digest = old.recipe_digest;
    let checked_old = finish(old, previous.bricks.clone())?;
    if checked_old.report != previous.report {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "incremental old snapshot does not match its anchor",
        ));
    }
    let next = prepare(next_input)?;
    // Both inventories are in canonical ID order, so input order alone never refuses.
    if previous.input.data_vintage == next.input.data_vintage
        && previous.input.conditioning != next.input.conditioning
    {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            "incremental observations changed under the same data vintage",
        ));
    }
    let mut broad_reasons = broad_reasons(&previous.input, &next.input);
    if old_recipe_digest != next.recipe_digest && broad_reasons.is_empty() {
        broad_reasons.push("recipe_changed".into());
    }
    let old_coords: BTreeSet<_> = previous.input.coords.iter().copied().collect();
    let next_coords: BTreeSet<_> = next.input.coords.iter().copied().collect();
    let removed_bricks: Vec<_> = old_coords.difference(&next_coords).copied().collect();
    let mut meter = next
        .input
        .config
        .budget
        .map(|b| Meter::start(b, OnExhaust::Cancel, 0));
    let mut bricks = BTreeMap::new();
    let mut invalidated = Vec::new();
    let mut pages = BTreeSet::new();
    let old_records: BTreeMap<_, _> = previous
        .input
        .conditioning
        .iter()
        .map(|r| (&r.id, r))
        .collect();
    let next_records: BTreeMap<_, _> = next.input.conditioning.iter().map(|r| (&r.id, r)).collect();
    for (id, record) in old_records.iter().chain(&next_records) {
        if old_records.get(id) != next_records.get(id) {
            pages.insert(record.page_id.clone());
        }
    }
    for coord in &removed_bricks {
        if let Some(brick) = previous.bricks.get(coord) {
            pages.extend(brick.dependencies.page_ids.iter().cloned());
        }
    }
    for &coord in &next.input.coords {
        let deps = dependencies(&next, coord)?;
        let prior = previous.bricks.get(&coord);
        let mut causes = broad_reasons.clone();
        if let Some(prior) = prior {
            if prior.dependencies.kriging != deps.kriging {
                causes.push("conditioning_neighbourhood_changed".into());
            }
            if prior.dependencies.distance != deps.distance {
                causes.push("nearest_data_metadata_changed".into());
            }
        } else {
            causes.push("new_brick".into());
        }
        checkpoint(
            &mut meter,
            !causes.is_empty(),
            next.input.config.realizations,
        )?;
        if causes.is_empty() {
            let prior = prior.ok_or_else(|| domain("incremental reuse has no old brick"))?;
            bricks.insert(coord, prior.clone());
        } else {
            let mut sample_ids: BTreeSet<_> = deps.sample_ids.iter().cloned().collect();
            let mut page_ids: BTreeSet<_> = deps.page_ids.iter().cloned().collect();
            if let Some(prior) = prior {
                sample_ids.extend(prior.dependencies.sample_ids.iter().cloned());
                page_ids.extend(prior.dependencies.page_ids.iter().cloned());
            }
            pages.extend(page_ids.iter().cloned());
            invalidated.push(BrickInvalidation {
                coord,
                causes,
                sample_ids: sample_ids.into_iter().collect(),
                page_ids: page_ids.into_iter().collect(),
            });
            bricks.insert(coord, generate(&next, coord, deps)?);
        }
    }
    let rebuilt_bricks = invalidated.len();
    let reused_bricks = bricks.len() - rebuilt_bricks;
    let (budget_polls_spent, budget_cost_spent) = meter.map_or((0, 0), |m| m.spent());
    let snapshot = finish(next, bricks)?;
    Ok(BrickUpdateReport {
        previous_anchor: previous.report.anchor_digest,
        previous_vintage: previous.input.data_vintage,
        new_vintage: next_input.data_vintage,
        snapshot,
        rebuilt_bricks,
        reused_bricks,
        removed_bricks,
        invalidated,
        touched_page_ids: pages.into_iter().collect(),
        broad_reasons,
        budget_polls_spent,
        budget_cost_spent,
    })
}

fn broad_reasons(old: &BrickSnapshotInput, next: &BrickSnapshotInput) -> Vec<String> {
    let mut reasons = Vec::new();
    for (changed, reason) in [
        (
            !old.dependency_complete || !next.dependency_complete,
            "dependencies_incomplete",
        ),
        // One domain's inventory cannot show which neighbours a soft contact admits.
        (
            old.summary_meta.soft_contact || next.summary_meta.soft_contact,
            "soft_contact",
        ),
        (
            old.code_revision != next.code_revision,
            "code_revision_changed",
        ),
        (
            old.support_id != next.support_id || old.crs != next.crs,
            "support_or_crs_changed",
        ),
        (
            old.spec.spec_hash != next.spec.spec_hash,
            "specification_hash_changed",
        ),
        (
            old.spec.model != next.spec.model,
            "covariance_model_changed",
        ),
        (old.spec.search != next.spec.search, "search_changed"),
        (old.spec.grid != next.spec.grid, "grid_changed"),
        (
            old.spec.seed_root != next.spec.seed_root
                || old.spec.partition != next.spec.partition
                || old.spec.domain != next.spec.domain
                || old.spec.var_group != next.spec.var_group
                || old.spec.n_lines != next.spec.n_lines
                || old.spec.prior_mean != next.spec.prior_mean,
            "field_configuration_changed",
        ),
        (
            old.transform_values != next.transform_values || old.tails != next.tails,
            "transform_changed",
        ),
        (
            old.summary_meta != next.summary_meta
                || old.config.realizations != next.config.realizations
                || old.config.cutoffs_gpt != next.config.cutoffs_gpt
                || old.config.dry_bulk_density != next.config.dry_bulk_density,
            "summary_configuration_changed",
        ),
    ] {
        if changed {
            reasons.push(reason.into());
        }
    }
    reasons
}

fn finish(
    prepared: Prepared,
    bricks: BTreeMap<BrickCoord, CachedBrick>,
) -> Result<BrickSnapshot, Refusal> {
    let input = &prepared.input;
    let volume = input
        .spec
        .grid
        .node_spacing_m
        .iter()
        .map(|x| x.value())
        .product::<f64>();
    let mass = volume * input.config.dry_bulk_density.value();
    if !mass.is_finite() || mass <= 0.0 {
        return Err(domain(
            "incremental SMU dry mass is not finite and positive",
        ));
    }
    let mut cutoffs = Vec::new();
    for (k, cutoff) in input.config.cutoffs_gpt.iter().enumerate() {
        let tonnes = neumaier_sum(
            &bricks
                .values()
                .map(|b| b.accumulation.sum_prob_above[k].value() * mass)
                .collect::<Vec<_>>(),
        );
        let metal = neumaier_sum(
            &bricks
                .values()
                .map(|b| b.accumulation.sum_grade_above[k].value() * mass)
                .collect::<Vec<_>>(),
        );
        if !tonnes.is_finite() || !metal.is_finite() {
            return Err(domain("incremental cutoff total overflow"));
        }
        cutoffs.push(TiledCutoffSummary {
            cutoff_gpt: *cutoff,
            expected_dry_tonnes: Qty::new(tonnes),
            expected_metal_grams: Qty::new(metal),
            derived_grade_gpt: Grade::from_g_per_t(if tonnes > 0.0 { metal / tonnes } else { 0.0 }),
        });
    }
    let realization_merkle_roots = (0..input.config.realizations as usize)
        .map(|r| {
            brick_merkle_root(
                &bricks
                    .iter()
                    .map(|(&coord, b)| (coord, b.realization_digests[r]))
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let brick_records = bricks
        .values()
        .enumerate()
        .map(|(i, b)| ScheduledBrickRecord {
            coord: b.coord,
            tile_index: i / input.config.tile_bricks,
            folded_brick_digest: b.accumulation.folded_brick_digest,
        })
        .collect();
    let mut schedule = Encoder::new_frame(*b"INSC", 1);
    schedule.put_fixed(&prepared.recipe_digest.0);
    schedule.put_u64(bricks.len() as u64);
    for brick in bricks.values() {
        schedule.put_fixed(&brick.seal.0);
    }
    let schedule_digest = blake3_hash(&schedule.finish());
    let mut anchor = Encoder::new_frame(*b"INAN", 1);
    anchor.put_fixed(&prepared.inventory_digest.0);
    anchor.put_fixed(&schedule_digest.0);
    let report = BrickSnapshotReport {
        anchor_digest: blake3_hash(&anchor.finish()),
        data_vintage: input.data_vintage,
        schedule_digest,
        realization_merkle_roots,
        cutoffs,
        brick_records,
        evidence_class: EvidenceClass::ModelledUncalibrated,
    };
    Ok(BrickSnapshot {
        input: prepared.input,
        bricks,
        report,
    })
}

fn put_float(enc: &mut Encoder, value: f64) {
    enc.put_u64(value.to_bits());
}

fn encode_record(enc: &mut Encoder, record: &BrickConditioningRecord) {
    enc.put_str(&record.id);
    enc.put_str(&record.page_id);
    enc.put_u32(record.domain);
    for v in record.point.pos_m {
        put_float(enc, v.value());
    }
    put_float(enc, record.point.value.value());
}

fn encode_ranges(enc: &mut Encoder, ranges: Ranges, rotation: Rotation) {
    for v in [
        ranges.major_m.value(),
        ranges.semi_m.value(),
        ranges.minor_m.value(),
        rotation.azimuth_deg.value(),
        rotation.dip_deg.value(),
        rotation.rake_deg.value(),
    ] {
        put_float(enc, v);
    }
}

fn recipe_digest(input: &BrickSnapshotInput) -> Digest32 {
    let mut enc = Encoder::new_frame(*b"INRE", 1);
    enc.put_str(&input.code_revision);
    enc.put_str(&input.support_id);
    enc.put_str(&input.crs);
    let spec = &input.spec;
    enc.put_fixed(&spec.spec_hash.0);
    enc.put_u64(spec.seed_root);
    enc.put_u32(spec.partition);
    enc.put_u32(spec.domain);
    enc.put_u32(spec.var_group);
    enc.put_u64(spec.n_lines as u64);
    put_float(&mut enc, spec.prior_mean.0.value());
    for v in spec
        .grid
        .origin_m
        .into_iter()
        .chain(spec.grid.node_spacing_m)
    {
        put_float(&mut enc, v.value());
    }
    put_float(&mut enc, spec.model.nugget().value());
    enc.put_u64(spec.model.structures().len() as u64);
    for s in spec.model.structures() {
        enc.put_u8(match s.shape {
            Shape::Spherical => 0,
            Shape::Exponential => 1,
            Shape::Gaussian => 2,
        });
        put_float(&mut enc, s.sill.value());
        encode_ranges(&mut enc, s.ranges, s.rotation);
    }
    encode_ranges(&mut enc, spec.search.radii, spec.search.rotation);
    enc.put_u64(spec.search.min_samples as u64);
    enc.put_u64(spec.search.max_samples as u64);
    enc.put_u64(input.transform_values.len() as u64);
    for v in &input.transform_values {
        put_float(&mut enc, v.value());
    }
    for v in [
        input.tails.lower_bound.value(),
        input.tails.upper_bound.value(),
        input.tails.lower_power.value(),
        input.tails.upper_power.value(),
    ] {
        put_float(&mut enc, v);
    }
    enc.put_u32(input.config.realizations);
    put_float(&mut enc, input.config.dry_bulk_density.value());
    enc.put_u64(input.config.cutoffs_gpt.len() as u64);
    for c in &input.config.cutoffs_gpt {
        put_float(&mut enc, c.g_per_t());
    }
    put_float(&mut enc, input.summary_meta.distance_to_data_m.value());
    for p in input.summary_meta.domain_probs {
        put_float(&mut enc, p.value());
    }
    for id in input.summary_meta.domain_ids {
        enc.put_u32(u32::from(id));
    }
    enc.put_u8(u8::from(input.summary_meta.soft_contact));
    blake3_hash(&enc.finish())
}

fn inventory_digest(input: &BrickSnapshotInput, recipe: Digest32) -> Digest32 {
    let mut enc = Encoder::new_frame(*b"INIV", 1);
    enc.put_fixed(&recipe.0);
    enc.put_fixed(&input.data_vintage.0);
    enc.put_u8(u8::from(input.dependency_complete));
    enc.put_u64(input.coords.len() as u64);
    for coord in &input.coords {
        for v in [coord.bx, coord.by, coord.bz] {
            enc.put_i64(i64::from(v));
        }
    }
    enc.put_u64(input.conditioning.len() as u64);
    for record in &input.conditioning {
        encode_record(&mut enc, record);
    }
    blake3_hash(&enc.finish())
}

fn brick_seal(brick: &CachedBrick) -> Digest32 {
    let mut enc = Encoder::new_frame(*b"INBR", 1);
    for v in [brick.coord.bx, brick.coord.by, brick.coord.bz] {
        enc.put_i64(i64::from(v));
    }
    enc.put_fixed(&brick.dependencies.kriging.0);
    enc.put_fixed(&brick.dependencies.distance.0);
    for list in [&brick.dependencies.sample_ids, &brick.dependencies.page_ids] {
        enc.put_u64(list.len() as u64);
        for value in list {
            enc.put_str(value);
        }
    }
    enc.put_fixed(&brick.accumulation.folded_brick_digest.0);
    for v in brick
        .accumulation
        .sum_prob_above
        .into_iter()
        .chain(brick.accumulation.sum_grade_above)
    {
        put_float(&mut enc, v.value());
    }
    enc.put_u64(brick.realization_digests.len() as u64);
    for digest in &brick.realization_digests {
        enc.put_fixed(&digest.0);
    }
    enc.put_u64(brick.summaries.len() as u64);
    for summary in &brick.summaries {
        for value in [
            summary.e_type,
            summary.cond_variance,
            summary.p10_metal,
            summary.p50_metal,
            summary.p90_metal,
            summary.distance_to_data_m,
        ]
        .into_iter()
        .chain(summary.prob_above_cutoffs)
        {
            enc.put_u32(value.to_bits());
        }
        for value in summary
            .domain_probs_q16
            .into_iter()
            .chain(summary.domain_ids)
            .chain([summary.realization_count, summary.flags])
        {
            enc.put_u32(u32::from(value));
        }
    }
    blake3_hash(&enc.finish())
}

#[cfg(test)]
mod tests;
