//! Out-of-core memory-bounded brick scheduler (`NB-21.1`, `GATE-STRATA-G4`, `G-STRATA-5`).
//!
//! Determinism: BitwisePortable (canonical `BrickCoord` sorting, Neumaier compensated fixed-order
//! reductions, keyed `Philox4x32-10` regeneration via `SparseBrickSummaryGrid::populate_brick`,
//! and BLAKE3 brick/schedule digests; zero I/O, zero ambient clock, `L-3` + `L-6` clean).
//!
//! Partitions an arbitrary set of `8×8×8` SMU [`BrickCoord`]s into deterministic memory-bounded
//! tiles of `tile_bricks` bricks each, meters every tile against an optional §26.7 [`Budget`] via
//! [`Meter`] (`OnExhaust::Cancel`: zero partial results published), streams each brick through
//! [`SparseBrickSummaryGrid`] (`<= 64 B/block` resident), and produces **100% bit-identical**
//! tonnage-grade summaries, per-brick BLAKE3 digests, and realization Merkle roots regardless of
//! `tile_bricks` partition size.

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_geostat::model::{Ranges, Rotation};
use fmine_geostat::samples::SampleSet;
use fmine_geostat::sim::{
    BRICK_NODES, BrickCoord, BrickCutoffAccumulation, BrickRegenSpec, ConditioningPoint,
    NormalScoreTransform, OriginalValue, SmuSummaryMeta, SparseBrickSummaryGrid, brick_merkle_root,
};
use fmine_geostat::spatial_index::{AnisotropicSpatialIndex, SearchConstraints};
use fmine_geostat::{DryBulkDensity, Length};
use fmine_runtime::budget::{Budget, Meter, OnExhaust};
use fmine_units::{Contained, Dry, Grade, Mass, Qty};

pub mod incremental;

/// Frame tag for canonical scheduled brick-run digest (`FMT` internal commitment).
const SCHEDULE_DIGEST_TAG: [u8; 4] = *b"STSC";
const SCHEDULE_DIGEST_VERSION: u16 = 1;

/// Configuration for [`execute_tiled_brick_schedule`].
#[derive(Clone, Debug, PartialEq)]
pub struct BrickTileScheduleConfig {
    /// Number of `8×8×8` bricks processed per memory-bounded tile (`>= 1`).
    pub tile_bricks: usize,
    /// Number of realizations regenerated per brick (`>= 1`).
    pub realizations: u32,
    /// Cut-off grades (g/t, finite, ascending) evaluated from the compact `SmuSummary` ensemble.
    /// Up to 4 cut-offs are aligned with `SmuSummaryMeta::cutoffs` (`[0..cutoffs.len()]`).
    pub cutoffs_gpt: Vec<Grade<Contained>>,
    /// Dry bulk density (`t/m³`, strictly positive) converting SMU volume to dry tonnes.
    pub dry_bulk_density: Qty<DryBulkDensity>,
    /// Optional §26.7 `EstimationRun` budget (`OnExhaust::Cancel`); checked per tile before work.
    pub budget: Option<Budget>,
}

/// Deterministic fixed-order tonnage-grade summary at one cut-off across all scheduled bricks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TiledCutoffSummary {
    /// Cut-off grade threshold (`g/t`).
    pub cutoff_gpt: Grade<Contained>,
    /// Expected dry tonnes above cut-off (`Σ_v P(Z_v > c) · V_v · ρ_dry`).
    pub expected_dry_tonnes: Qty<Mass, Dry>,
    /// Expected contained metal grams above cut-off (`Σ_v E[Z_v · 1_{Z_v > c}] · V_v · ρ_dry`).
    pub expected_metal_grams: Qty<Mass, Dry, Contained>,
    /// Derived ratio grade `expected_metal_grams / expected_dry_tonnes` (`g/t`, `INV-014`; `0` when
    /// `expected_dry_tonnes == 0`).
    pub derived_grade_gpt: Grade<Contained>,
}

/// Per-brick digest commitment emitted in canonical `BrickCoord` order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduledBrickRecord {
    /// Canonical brick coordinate.
    pub coord: BrickCoord,
    /// Tile index (`0..tiles_processed`) that executed this brick.
    pub tile_index: usize,
    /// Folded BLAKE3 digest over all `realizations` canonical `FMNEBRCK` digests for this brick.
    pub folded_brick_digest: Digest32,
}

/// Output of [`execute_tiled_brick_schedule`].
///
/// Tonnage-grade rows, `brick_records` (modulo `tile_index`), `realization_merkle_roots`, and
/// `schedule_digest` are **bit-identical** across any choice of `tile_bricks`.
#[derive(Clone, Debug, PartialEq)]
pub struct TiledBrickScheduleReport {
    /// Unique bricks reduced, including reused contributions during a refresh.
    pub bricks_processed: usize,
    /// Number of tiles dispatched (`ceil(bricks_processed / tile_bricks)`).
    pub tiles_processed: usize,
    /// Realizations generated per brick.
    pub realizations: u32,
    /// Active SMU summary voxels materialized in this run's sparse `VdbGrid`.
    pub active_smu_voxels: u64,
    /// Estimated resident bytes per active SMU summary block (`<= 64 B/block` target, `G-STRATA-5`).
    pub resident_bytes_per_block: u64,
    /// Budget meter telemetry `(polls_spent, block_realizations_charged)`.
    pub budget_polls_spent: u64,
    /// Total `BlockRealizations` cost charged across all tiles.
    pub budget_cost_spent: u64,
    /// Per-brick canonical digest records in ascending `BrickCoord` order.
    pub brick_records: Vec<ScheduledBrickRecord>,
    /// Per-realization Merkle roots across all scheduled bricks (`G-STRATA-5`).
    pub realization_merkle_roots: Vec<Digest32>,
    /// Deterministic fixed-order tonnage-grade summary at each declared cut-off.
    pub cutoffs: Vec<TiledCutoffSummary>,
    /// Tile-partition-invariant BLAKE3 digest committing to spec, cut-offs, brick digests, and totals.
    pub schedule_digest: Digest32,
    /// Evidence class: always `EvidenceClass::ModelledUncalibrated` until backed by `GATE-STRATA-G3`.
    pub evidence_class: EvidenceClass,
}

impl TiledBrickScheduleReport {
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Executes a deterministic memory-bounded tiled brick schedule over `coords`, streaming every
/// `8×8×8` brick through [`SparseBrickSummaryGrid`] (`G-STRATA-5`) with optional §26.7 [`Budget`]
/// checkpoint metering (`OnExhaust::Cancel`).
///
/// # Errors
/// - `FMINE-REF-109` (`OutsidePhysicalDomain109`): invalid tile size, zero bricks/realizations,
///   more than 4 or unsorted cut-offs, non-positive density, or §26.7 `Budget` exhaustion before
///   completion (zero partial results published).
/// - Upstream `fmine-geostat` refusals (`FMINE-REF-505`, `FMINE-REF-109`, etc.) propagated cleanly.
pub fn execute_tiled_brick_schedule(
    spec: &BrickRegenSpec,
    coords: &[BrickCoord],
    conditioning: &[ConditioningPoint],
    transform: &NormalScoreTransform,
    base_meta: &SmuSummaryMeta,
    cfg: &BrickTileScheduleConfig,
) -> Result<TiledBrickScheduleReport, Refusal> {
    schedule(spec, coords, conditioning, transform, base_meta, cfg, None)
}

#[derive(Clone)]
struct CachedBrick {
    totals: BrickCutoffAccumulation,
    digests: Vec<Digest32>,
}

fn schedule(
    spec: &BrickRegenSpec,
    coords: &[BrickCoord],
    conditioning: &[ConditioningPoint],
    transform: &NormalScoreTransform,
    base_meta: &SmuSummaryMeta,
    cfg: &BrickTileScheduleConfig,
    mut cache: Option<&mut BTreeMap<BrickCoord, CachedBrick>>,
) -> Result<TiledBrickScheduleReport, Refusal> {
    if cfg.tile_bricks == 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "scheduler: tile_bricks must be >= 1",
        ));
    }
    if cfg.realizations == 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "scheduler: realizations must be >= 1",
        ));
    }
    if coords.is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "scheduler: at least one BrickCoord is required",
        ));
    }
    let rho = cfg.dry_bulk_density.value();
    if !rho.is_finite() || rho <= 0.0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("scheduler: dry_bulk_density {rho} must be positive and finite"),
        ));
    }
    if cfg.cutoffs_gpt.is_empty() || cfg.cutoffs_gpt.len() > 4 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "scheduler: cutoffs_gpt must hold 1..=4 thresholds aligned with SmuSummary, got {}",
                cfg.cutoffs_gpt.len()
            ),
        ));
    }
    for (i, c) in cfg.cutoffs_gpt.iter().enumerate() {
        let g = c.g_per_t();
        if !g.is_finite() || g < 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("scheduler: cutoffs_gpt[{i}] ({g}) must be finite and >= 0"),
            ));
        }
        if i > 0 && g <= cfg.cutoffs_gpt[i - 1].g_per_t() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "scheduler: cutoffs_gpt must be strictly ascending",
            ));
        }
    }

    // Canonical deduplicated BrickCoord ordering guarantees tile-size invariance (INV-010).
    let canonical_coords: Vec<BrickCoord> = coords
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    let mut meta = *base_meta;
    meta.cutoffs = [Qty::new(f64::INFINITY); 4];
    for (k, c) in cfg.cutoffs_gpt.iter().enumerate() {
        meta.cutoffs[k] = Qty::new(c.g_per_t());
    }

    let mut sparse =
        SparseBrickSummaryGrid::new(spec.spec_hash, spec.grid).map_err(|e| e.to_refusal())?;

    let mut meter = cfg.budget.map(|b| Meter::start(b, OnExhaust::Cancel, 0));

    let dx = spec.grid.node_spacing_m[0].value();
    let dy = spec.grid.node_spacing_m[1].value();
    let dz = spec.grid.node_spacing_m[2].value();
    let smu_dry_tonnes = dx * dy * dz * rho;

    let n_cutoffs = cfg.cutoffs_gpt.len();
    let mut brick_records = Vec::with_capacity(canonical_coords.len());
    // Store per-brick fixed-order contributions so reduction runs in exact canonical brick order,
    // independent of tile boundaries!
    let mut per_brick_tonnes: Vec<Vec<f64>> =
        vec![Vec::with_capacity(canonical_coords.len()); n_cutoffs];
    let mut per_brick_metal: Vec<Vec<f64>> =
        vec![Vec::with_capacity(canonical_coords.len()); n_cutoffs];

    let mut tiles_processed = 0_usize;
    for (tile_idx, tile_coords) in canonical_coords.chunks(cfg.tile_bricks).enumerate() {
        // Enforce §26.7 budget checkpoint BEFORE executing any work in this tile (`OnExhaust::Cancel`).
        if let Some(m) = meter.as_mut() {
            m.poll(0).map_err(|stop| {
                Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "scheduler: EstimationRun budget exhausted at tile {tile_idx} poll ({stop:?}); partial results cancelled"
                    ),
                )
            })?;
            let rebuild = tile_coords
                .iter()
                .filter(|coord| {
                    cache
                        .as_ref()
                        .is_none_or(|stored| !stored.contains_key(*coord))
                })
                .count();
            let tile_cost = (rebuild as u64)
                .saturating_mul(BRICK_NODES as u64)
                .saturating_mul(u64::from(cfg.realizations));
            m.charge(tile_cost, 0).map_err(|stop| {
                Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "scheduler: EstimationRun budget cost quota exhausted at tile {tile_idx} ({tile_cost} block-realizations, {stop:?}); partial results cancelled"
                    ),
                )
            })?;
        }

        tiles_processed += 1;
        for &coord in tile_coords {
            let acc = if let Some(old) = cache.as_ref().and_then(|stored| stored.get(&coord)) {
                old.totals
            } else {
                let totals = sparse
                    .populate_brick_with_cutoffs(
                        spec,
                        coord,
                        cfg.realizations,
                        conditioning,
                        transform,
                        &meta,
                    )
                    .map_err(|e| e.to_refusal())?;
                if let Some(stored) = cache.as_mut() {
                    let digests = (0..cfg.realizations)
                        .map(|r| {
                            sparse.expected_brick_digest(coord, r).ok_or_else(|| {
                                Refusal::new(
                                    RefusalCode::DigestMismatch505,
                                    "missing regenerated brick",
                                )
                            })
                        })
                        .collect::<Result<_, _>>()?;
                    stored.insert(coord, CachedBrick { totals, digests });
                }
                totals
            };

            for k in 0..n_cutoffs {
                per_brick_tonnes[k].push(acc.sum_prob_above[k].value() * smu_dry_tonnes);
                per_brick_metal[k].push(acc.sum_grade_above[k].value() * smu_dry_tonnes);
            }
            brick_records.push(ScheduledBrickRecord {
                coord,
                tile_index: tile_idx,
                folded_brick_digest: acc.folded_brick_digest,
            });
        }
    }

    let mut cutoffs = Vec::with_capacity(n_cutoffs);
    for (k, &cutoff) in cfg.cutoffs_gpt.iter().enumerate() {
        let total_t = neumaier_sum(&per_brick_tonnes[k]);
        let total_m = neumaier_sum(&per_brick_metal[k]);
        let derived = if total_t > 0.0 {
            total_m / total_t
        } else {
            0.0
        };
        cutoffs.push(TiledCutoffSummary {
            cutoff_gpt: cutoff,
            expected_dry_tonnes: Qty::new(total_t),
            expected_metal_grams: Qty::new(total_m),
            derived_grade_gpt: Grade::from_g_per_t(derived),
        });
    }

    let realization_merkle_roots: Vec<Digest32> = (0..cfg.realizations)
        .map(|r| match cache.as_ref() {
            None => sparse.merkle_root_for_realization(r),
            Some(stored) => brick_merkle_root(
                &stored
                    .iter()
                    .map(|(&coord, b)| (coord, b.digests[r as usize]))
                    .collect::<Vec<_>>(),
            ),
        })
        .collect();

    let stats = sparse.memory_stats();
    let active_voxels = sparse.active_voxel_count();
    let resident_bytes_per_block = if active_voxels > 0 {
        stats.resident_bytes.div_ceil(active_voxels)
    } else {
        0
    };
    let (budget_polls_spent, budget_cost_spent) = meter.map_or((0, 0), |m| m.spent());

    // Canonical tile-partition-invariant digest: intentionally excludes `tile_bricks` and `tile_index`
    // so identical brick domains scheduled under different memory tile sizes yield identical digests!
    let mut enc = Encoder::new_frame(SCHEDULE_DIGEST_TAG, SCHEDULE_DIGEST_VERSION);
    enc.put_fixed(&spec.spec_hash.0);
    enc.put_u64(spec.seed_root);
    enc.put_u32(cfg.realizations);
    enc.put_u64(rho.to_bits());
    enc.put_u32(brick_records.len() as u32);
    for rec in &brick_records {
        enc.put_i64(i64::from(rec.coord.bx));
        enc.put_i64(i64::from(rec.coord.by));
        enc.put_i64(i64::from(rec.coord.bz));
        enc.put_fixed(&rec.folded_brick_digest.0);
    }
    enc.put_u32(realization_merkle_roots.len() as u32);
    for root in &realization_merkle_roots {
        enc.put_fixed(&root.0);
    }
    enc.put_u32(cutoffs.len() as u32);
    for row in &cutoffs {
        enc.put_u64(row.cutoff_gpt.g_per_t().to_bits());
        enc.put_u64(row.expected_dry_tonnes.value().to_bits());
        enc.put_u64(row.expected_metal_grams.value().to_bits());
        enc.put_u64(row.derived_grade_gpt.g_per_t().to_bits());
    }
    let schedule_digest = blake3_hash(&enc.finish());

    Ok(TiledBrickScheduleReport {
        bricks_processed: brick_records.len(),
        tiles_processed,
        realizations: cfg.realizations,
        active_smu_voxels: active_voxels,
        resident_bytes_per_block,
        budget_polls_spent,
        budget_cost_spent,
        brick_records,
        realization_merkle_roots,
        cutoffs,
        schedule_digest,
        evidence_class: EvidenceClass::ModelledUncalibrated,
    })
}

fn neumaier_sum(values: &[f64]) -> f64 {
    let mut sum = 0.0_f64;
    let mut comp = 0.0_f64;
    for &x in values {
        let t = sum + x;
        if sum.abs() >= x.abs() {
            comp += (sum - t) + x;
        } else {
            comp += (x - t) + sum;
        }
        sum = t;
    }
    sum + comp
}

/// One complete, already as-of-filtered domain in the grid's projected CRS.
/// Samples are in original units, in the tie-breaking order used by Simple Kriging.
#[derive(Clone, Copy)]
pub struct DomainCut<'a> {
    pub vintage: Digest32,
    pub samples: &'a SampleSet,
    pub spec: &'a BrickRegenSpec,
    pub transform: &'a NormalScoreTransform,
    pub meta: &'a SmuSummaryMeta,
    pub config: &'a BrickTileScheduleConfig,
    /// False when the adapter cannot certify local dependencies (e.g. changing contacts).
    pub local_dependencies_known: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebuildCause {
    Initial,
    UnknownDependencies,
    SupportOrCrs,
    ModelOrSpec,
    Transform,
    SummarySettings,
    Neighbourhood,
    NearestDistance,
}

/// Immutable reader anchor. Only compact contributions and digests survive a run.
/// The adapter owns page placement, reads and atomic publication.
pub struct DomainSnapshot<'a> {
    cut: DomainCut<'a>,
    pages: &'a BTreeMap<BrickCoord, u64>,
    cache: BTreeMap<BrickCoord, CachedBrick>,
    report: TiledBrickScheduleReport,
    affected: BTreeMap<BrickCoord, RebuildCause>,
}

impl<'a> DomainSnapshot<'a> {
    pub fn build(
        cut: DomainCut<'a>,
        pages: &'a BTreeMap<BrickCoord, u64>,
    ) -> Result<Self, Refusal> {
        let affected = pages.keys().map(|&c| (c, RebuildCause::Initial)).collect();
        Self::run(cut, pages, BTreeMap::new(), affected)
    }

    pub fn report(&self) -> &TiledBrickScheduleReport {
        &self.report
    }

    pub fn vintage(&self) -> Digest32 {
        self.cut.vintage
    }

    pub fn affected(&self) -> &BTreeMap<BrickCoord, RebuildCause> {
        &self.affected
    }

    pub fn touched_pages(&self) -> BTreeSet<u64> {
        self.affected.keys().map(|c| self.pages[c]).collect()
    }

    /// Rebuild against the same page layout. `observed` contains the folded digests
    /// read back by the adapter. Omission, extra pages and mismatches refuse before reuse.
    pub fn refresh<'b>(
        &self,
        next: DomainCut<'b>,
        observed: &BTreeMap<BrickCoord, Digest32>,
    ) -> Result<DomainSnapshot<'b>, Refusal>
    where
        'a: 'b,
    {
        if observed.len() != self.cache.len()
            || self
                .cache
                .iter()
                .any(|(coord, old)| observed.get(coord) != Some(&old.totals.folded_brick_digest))
        {
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                "prior brick set differs from the reader anchor",
            ));
        }
        let old = self.cut;
        if old.vintage == next.vintage && old.samples != next.samples {
            return Err(Refusal::new(
                RefusalCode::StaleAnchor502,
                "changed samples under the same data vintage",
            ));
        }
        let broad = if !old.local_dependencies_known
            || !next.local_dependencies_known
            || old.meta.soft_contact
            || next.meta.soft_contact
        {
            Some(RebuildCause::UnknownDependencies)
        } else if old.samples.crs() != next.samples.crs()
            || old.samples.support() != next.samples.support()
        {
            Some(RebuildCause::SupportOrCrs)
        } else if old.spec != next.spec {
            Some(RebuildCause::ModelOrSpec)
        } else if old.transform != next.transform {
            Some(RebuildCause::Transform)
        } else if old.meta != next.meta
            || old.config.realizations != next.config.realizations
            || old.config.cutoffs_gpt != next.config.cutoffs_gpt
            || old.config.dry_bulk_density != next.config.dry_bulk_density
        {
            Some(RebuildCause::SummarySettings)
        } else {
            None
        };
        let mut affected = BTreeMap::new();
        if let Some(reason) = broad {
            affected.extend(self.pages.keys().map(|&c| (c, reason)));
        } else if old.samples != next.samples {
            let before = Neighbours::new(old)?;
            let after = Neighbours::new(next)?;
            'bricks: for &coord in self.pages.keys() {
                for node in next.spec.grid.brick_node_coords(coord) {
                    if let Some(reason) = before.change(&after, node)? {
                        if reason == RebuildCause::UnknownDependencies {
                            affected.extend(self.pages.keys().map(|&c| (c, reason)));
                            break 'bricks;
                        }
                        affected.insert(coord, reason);
                        break;
                    }
                }
            }
        }
        let retained = self
            .cache
            .iter()
            .filter(|(c, _)| !affected.contains_key(*c))
            .map(|(&c, old)| (c, old.clone()))
            .collect();
        DomainSnapshot::run(next, self.pages, retained, affected)
    }

    fn run(
        cut: DomainCut<'a>,
        pages: &'a BTreeMap<BrickCoord, u64>,
        mut cache: BTreeMap<BrickCoord, CachedBrick>,
        affected: BTreeMap<BrickCoord, RebuildCause>,
    ) -> Result<Self, Refusal> {
        if cut.vintage == Digest32([0; 32]) {
            return Err(Refusal::new(
                RefusalCode::StaleAnchor502,
                "missing domain data vintage",
            ));
        }
        let points = cut
            .samples
            .samples()
            .iter()
            .map(|s| {
                let score = cut
                    .transform
                    .forward(OriginalValue(s.value))
                    .map_err(|e| e.to_refusal())?;
                Ok(ConditioningPoint {
                    pos_m: [s.east_m, s.north_m, s.up_m],
                    value: score.0,
                })
            })
            .collect::<Result<Vec<_>, Refusal>>()?;
        let coords = pages.keys().copied().collect::<Vec<_>>();
        let report = schedule(
            cut.spec,
            &coords,
            &points,
            cut.transform,
            cut.meta,
            cut.config,
            Some(&mut cache),
        )?;
        Ok(Self {
            cut,
            pages,
            cache,
            report,
            affected,
        })
    }
}

struct Neighbours<'a> {
    cut: DomainCut<'a>,
    kriging: AnisotropicSpatialIndex,
    physical: AnisotropicSpatialIndex,
}

impl<'a> Neighbours<'a> {
    fn new(cut: DomainCut<'a>) -> Result<Self, Refusal> {
        let search = cut.spec.search;
        let metre = Ranges {
            major_m: Qty::new(1.0),
            semi_m: Qty::new(1.0),
            minor_m: Qty::new(1.0),
        };
        let build = |radii, rotation| {
            AnisotropicSpatialIndex::build(cut.samples, radii, rotation, None)
                .map_err(|e| e.to_refusal())
        };
        Ok(Self {
            cut,
            kriging: build(search.radii, search.rotation)?,
            // East, north, up in exactly the order used by the SMU distance sum.
            // Azimuth zero would rotate by 90 degrees before the reduction.
            physical: build(
                metre,
                Rotation {
                    azimuth_deg: Qty::new(90.0),
                    ..Rotation::NONE
                },
            )?,
        })
    }

    fn change(&self, new: &Self, node: [Qty<Length>; 3]) -> Result<Option<RebuildCause>, Refusal> {
        let search = self.cut.spec.search;
        let constraints = SearchConstraints::unconstrained(search.min_samples, search.max_samples);
        let selected = |index: &AnisotropicSpatialIndex| {
            index
                .query(node, &constraints)
                .map(|(hits, _)| hits)
                .map_err(|e| e.to_refusal())
        };
        let before = selected(&self.kriging)?;
        let after = selected(&new.kriging)?;
        // Compare the actual ordered neighbours, not transient sample ordinals.
        if before.len() != after.len()
            || before.iter().zip(&after).any(|(l, r)| {
                let a = self.cut.samples.samples()[l.sample_index];
                let b = new.cut.samples.samples()[r.sample_index];
                a != b
                    || self.cut.samples.holes()[a.hole as usize]
                        != new.cut.samples.holes()[b.hole as usize]
            })
        {
            return Ok(Some(RebuildCause::Neighbourhood));
        }
        // SMU distance-to-data is Euclidean and has no kriging radius cap.
        let nearest = |set: &Self| -> Result<Option<u64>, Refusal> {
            let mut one = SearchConstraints::unconstrained(0, 1);
            // Keep the squared search radius finite. If even this misses a
            // nonempty population, the entire domain must be regenerated.
            one.search_radius_scale = Qty::new(1e150);
            let (hits, _) = set.physical.query(node, &one).map_err(|e| e.to_refusal())?;
            Ok(hits.first().map(|h| h.whitened_distance.value().to_bits()))
        };
        let a = nearest(self)?;
        let b = nearest(new)?;
        if (a.is_none() && !self.physical.is_empty()) || (b.is_none() && !new.physical.is_empty()) {
            return Ok(Some(RebuildCause::UnknownDependencies));
        }
        Ok((a != b).then_some(RebuildCause::NearestDistance))
    }
}
