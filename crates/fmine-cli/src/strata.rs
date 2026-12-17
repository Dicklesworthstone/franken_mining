//! Strata ordinary kriging + sealed geomaterial corpus (`strata krige`: `fmine-geostat` +
//! `fmine-materials`) and multi-realization belief estimation + QP replay (`strata estimate`:
//! `fmine-belief` + `fmine-estimate`) read-only CLI slices (`BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! No-claim boundary (`INV-002`, `INV-006`, `INV-014`, `INV-016`): grades are never averaged
//! across supports (`derived_grade_gpt` is computed from metal/tonnes), assays after the
//! `as_of_decision` availability cut are refused (`FMINE-REF-108`), and outputs never classify
//! mineral resources or reserves.

pub(super) mod update;

use std::path::{Path, PathBuf};

use fmine_belief::projection::{
    BeliefStaleness, GridFrameId, RealizationBlockSample, TonnageGradeInput,
    build_tonnage_grade_certificate,
};
use fmine_belief::spec::{
    AssayCutCandidate, AttributeSpec, BeliefAdditivity, BeliefSpecInput, CensoredHandling,
    EvidenceCut, hash_belief_spec,
};
use fmine_claim::{Confidentiality, SpatialSupport};
use fmine_core::anchor::SourceAnchor;
use fmine_core::hash::sha256;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_estimate::certificate::{ReplayVerificationInput, SnapshotTriple, verify_qp_replay};
use fmine_estimate::runner::{EstimationRunInput, execute_estimation_run};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_geostat::cos::{
    DgmChangeOfSupport, HermiteAnamorphosis, LucDiagnosticInput, LucSmuRankInput,
    MAX_HERMITE_ORDER, UcPanelInput, localize_uc, uniform_conditioning,
};
use fmine_geostat::krige::{BlockSupport, Kriged, OkParams, Search, ordinary_indexed};
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::multivar::{
    CensoredDetectionPolicy, IlrTransform, MafTransform, PpmtConfig, PpmtTransform,
    back_transform_ilr_and_regularize, back_transform_maf_and_regularize,
    back_transform_ppmt_and_regularize,
};
use fmine_geostat::samples::{Sample, SampleSet};
use fmine_geostat::sim::{NormalScoreTransform, OriginalValue, TailModel};
use fmine_geostat::spatial_index::{AnisotropicSpatialIndex, SearchConstraints};
use fmine_geostat::validate::{GradeCutoff, RegressionSlopeThreshold};
use fmine_geostat::vecchia::{VecchiaConfig, VecchiaFactor};
use fmine_materials::cards::{CorrelationKind, LinearCorrelationCard, ValidityBox};
use fmine_materials::corpus::{MaterialClass, MaterialEntry, MaterialParam, seal_corpus};
use fmine_registry::toml_subset::TomlDoc;
use fmine_time::{Anchor, QuadTemporalStamp, RecordTime, TimeEvidence, ValidTime};
use fmine_units::{ExactQty, Grade, Qty};

use crate::geotech::{
    SliceInput, default_next_actions, evidence_class_str, fmt_f64, invalid_input, load_worksheet,
    parse_f64_csv, row_req_f64, row_req_str, row_req_u64, top_opt_str, top_req_f64, top_req_str,
    top_req_u64,
};
use crate::{Envelope, json_string as js};

pub(super) const KRIGE_VERB: &str = "strata krige";
pub(super) const KRIGE_USAGE: &str = "strata krige (--synthetic | --input <worksheet.toml>) [--octant-max <n>] [--per-hole-max <n>] [--vecchia-m <m>]";
pub(super) const KRIGE_SCHEMA: &str = "fmine.strata-krige.v1";

pub(super) const ESTIMATE_VERB: &str = "strata estimate";
pub(super) const ESTIMATE_USAGE: &str = "strata estimate (--synthetic | --input <worksheet.toml>) [--octant-max <n>] [--per-hole-max <n>] [--vecchia-m <m>] [--cos-mode dgm|uc|luc] [--hermite-order <n>] [--multivar ilr|maf|ppmt]";
pub(super) const ESTIMATE_SCHEMA: &str = "fmine.strata-estimate.v1";

const NO_CLAIM: &str = "Computes ordinary kriging, sealed geomaterial corpus correlations, or multi-realization tonnage-grade estimation with QP replay over declared inputs only. Supplies no mineral resource or reserve classification, regulatory compliance claim, or execution authorization (INV-002).";

/// Optional change-of-support estimator mode on `strata estimate` (`NB-21.2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CosMode {
    Dgm,
    Uc,
    Luc,
}

/// Optional multivariate decorrelator + `G-STRATA-11` regularization mode on `strata estimate` (`NB-21.2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultivarMode {
    Ilr,
    Maf,
    Ppmt,
}

/// Parsed options for `strata krige` and `strata estimate` (`NB-21.1`, `NB-21.2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrataOptions {
    pub input: SliceInput,
    pub octant_max: Option<usize>,
    pub per_hole_max: Option<usize>,
    pub vecchia_m: Option<usize>,
    pub cos_mode: Option<CosMode>,
    pub hermite_order: Option<usize>,
    pub multivar_mode: Option<MultivarMode>,
}

fn parse_strata_args(words: &[String], sub: &str, usage: &str) -> Result<StrataOptions, String> {
    let err = || format!("expected 'fmine {usage}'");
    if words.first().map(String::as_str) != Some("strata")
        || words.get(1).map(String::as_str) != Some(sub)
    {
        return Err(err());
    }
    let mut input: Option<SliceInput> = None;
    let mut octant_max: Option<usize> = None;
    let mut per_hole_max: Option<usize> = None;
    let mut vecchia_m: Option<usize> = None;
    let mut cos_mode: Option<CosMode> = None;
    let mut hermite_order: Option<usize> = None;
    let mut multivar_mode: Option<MultivarMode> = None;
    let mut i = 2;
    while let Some(arg) = words.get(i) {
        match arg.as_str() {
            "--synthetic" => {
                if input.replace(SliceInput::Synthetic).is_some() {
                    return Err(err());
                }
            }
            "--input" => {
                i += 1;
                let path = words
                    .get(i)
                    .filter(|p| !p.trim().is_empty() && !p.starts_with("--"))
                    .ok_or_else(err)?;
                if input
                    .replace(SliceInput::Worksheet(PathBuf::from(path)))
                    .is_some()
                {
                    return Err(err());
                }
            }
            "--octant-max" => {
                i += 1;
                let raw = words
                    .get(i)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| "missing value for --octant-max".to_string())?;
                let val = raw.parse::<usize>().map_err(|_| {
                    format!("invalid --octant-max '{raw}': expected positive usize")
                })?;
                if val == 0 {
                    return Err("--octant-max must be >= 1".to_string());
                }
                if octant_max.replace(val).is_some() {
                    return Err("--octant-max may be supplied only once".to_string());
                }
            }
            "--per-hole-max" => {
                i += 1;
                let raw = words
                    .get(i)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| "missing value for --per-hole-max".to_string())?;
                let val = raw.parse::<usize>().map_err(|_| {
                    format!("invalid --per-hole-max '{raw}': expected positive usize")
                })?;
                if val == 0 {
                    return Err("--per-hole-max must be >= 1".to_string());
                }
                if per_hole_max.replace(val).is_some() {
                    return Err("--per-hole-max may be supplied only once".to_string());
                }
            }
            "--vecchia-m" => {
                i += 1;
                let raw = words
                    .get(i)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| "missing value for --vecchia-m".to_string())?;
                let val = raw
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --vecchia-m '{raw}': expected positive usize"))?;
                if val == 0 {
                    return Err("--vecchia-m must be >= 1".to_string());
                }
                if vecchia_m.replace(val).is_some() {
                    return Err("--vecchia-m may be supplied only once".to_string());
                }
            }
            "--cos-mode" if sub == "estimate" => {
                i += 1;
                let raw = words
                    .get(i)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| "missing value for --cos-mode".to_string())?;
                let parsed = match raw.as_str() {
                    "dgm" => CosMode::Dgm,
                    "uc" => CosMode::Uc,
                    "luc" => CosMode::Luc,
                    other => {
                        return Err(format!("invalid --cos-mode '{other}': expected dgm|uc|luc"));
                    }
                };
                if cos_mode.replace(parsed).is_some() {
                    return Err("--cos-mode may be supplied only once".to_string());
                }
            }
            "--hermite-order" if sub == "estimate" => {
                i += 1;
                let raw = words
                    .get(i)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| "missing value for --hermite-order".to_string())?;
                let val = raw.parse::<usize>().map_err(|_| {
                    format!("invalid --hermite-order '{raw}': expected 1..={MAX_HERMITE_ORDER}")
                })?;
                if val == 0 || val > MAX_HERMITE_ORDER {
                    return Err(format!(
                        "--hermite-order must lie in 1..={MAX_HERMITE_ORDER}"
                    ));
                }
                if hermite_order.replace(val).is_some() {
                    return Err("--hermite-order may be supplied only once".to_string());
                }
            }
            "--multivar" if sub == "estimate" => {
                i += 1;
                let raw = words
                    .get(i)
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| "missing value for --multivar".to_string())?;
                let parsed = match raw.as_str() {
                    "ilr" => MultivarMode::Ilr,
                    "maf" => MultivarMode::Maf,
                    "ppmt" => MultivarMode::Ppmt,
                    other => {
                        return Err(format!(
                            "invalid --multivar '{other}': expected ilr|maf|ppmt"
                        ));
                    }
                };
                if multivar_mode.replace(parsed).is_some() {
                    return Err("--multivar may be supplied only once".to_string());
                }
            }
            _ => return Err(err()),
        }
        i += 1;
    }
    if hermite_order.is_some() && cos_mode.is_none() {
        return Err("--hermite-order requires --cos-mode dgm|uc|luc".to_string());
    }
    let input = input.ok_or_else(err)?;
    Ok(StrataOptions {
        input,
        octant_max,
        per_hole_max,
        vecchia_m,
        cos_mode,
        hermite_order,
        multivar_mode,
    })
}

pub(super) fn parse_krige(words: &[String]) -> Result<StrataOptions, String> {
    parse_strata_args(words, "krige", KRIGE_USAGE)
}

pub(super) fn parse_estimate(words: &[String]) -> Result<StrataOptions, String> {
    parse_strata_args(words, "estimate", ESTIMATE_USAGE)
}

fn exact_qty(s: &str, field: &str) -> Result<ExactQty, Refusal> {
    ExactQty::from_decimal_str(s)
        .map_err(|e| invalid_input(format!("invalid exact decimal for '{field}' ('{s}'): {e}")))
}

struct KrigeInputs {
    crs: String,
    nugget: f64,
    sill: f64,
    range_m: f64,
    shape: Shape,
    target: [f64; 3],
    block_size_m: Option<[f64; 3]>,
    holes: Vec<String>,
    samples: Vec<Sample>,
    is50_mpa: String,
}

fn synthetic_krige() -> KrigeInputs {
    KrigeInputs {
        crs: "EPSG:32611".to_string(),
        nugget: 0.10,
        sill: 0.90,
        range_m: 80.0,
        shape: Shape::Spherical,
        target: [100.0, 100.0, 1500.0],
        block_size_m: Some([10.0, 10.0, 5.0]),
        holes: vec![
            "DDH-01".to_string(),
            "DDH-02".to_string(),
            "DDH-03".to_string(),
            "DDH-04".to_string(),
        ],
        samples: vec![
            Sample {
                east_m: Qty::new(85.0),
                north_m: Qty::new(95.0),
                up_m: Qty::new(1500.0),
                value: Qty::new(3.8),
                hole: 0,
            },
            Sample {
                east_m: Qty::new(115.0),
                north_m: Qty::new(105.0),
                up_m: Qty::new(1500.0),
                value: Qty::new(4.6),
                hole: 1,
            },
            Sample {
                east_m: Qty::new(100.0),
                north_m: Qty::new(82.0),
                up_m: Qty::new(1501.0),
                value: Qty::new(4.1),
                hole: 2,
            },
            Sample {
                east_m: Qty::new(98.0),
                north_m: Qty::new(120.0),
                up_m: Qty::new(1499.0),
                value: Qty::new(3.4),
                hole: 3,
            },
        ],
        is50_mpa: "4.5".to_string(),
    }
}

fn parse_krige_worksheet(doc: &TomlDoc) -> Result<KrigeInputs, Refusal> {
    let shape = match top_opt_str(doc, "variogram_shape")?.unwrap_or("spherical") {
        "spherical" => Shape::Spherical,
        "exponential" => Shape::Exponential,
        "gaussian" => Shape::Gaussian,
        other => {
            return Err(invalid_input(format!(
                "unknown variogram_shape '{other}' (expected spherical|exponential|gaussian)"
            )));
        }
    };
    let target_v = parse_f64_csv(top_req_str(doc, "target_xyz_csv")?, "target_xyz_csv")?;
    if target_v.len() != 3 {
        return Err(invalid_input("target_xyz_csv must have 3 values"));
    }
    let block_size_m = match top_opt_str(doc, "block_size_m_csv")? {
        Some(raw) if !raw.trim().is_empty() => {
            let b = parse_f64_csv(raw, "block_size_m_csv")?;
            if b.len() != 3 {
                return Err(invalid_input("block_size_m_csv must have 3 values"));
            }
            Some([b[0], b[1], b[2]])
        }
        _ => None,
    };
    let mut holes: Vec<String> = Vec::new();
    let mut samples = Vec::new();
    for row in doc.rows_of("sample") {
        let hole_name = row_req_str(row, "hole_id")?;
        let hole_idx = match holes.iter().position(|h| h == hole_name) {
            Some(i) => i,
            None => {
                holes.push(hole_name.to_string());
                holes.len() - 1
            }
        };
        let hole =
            u32::try_from(hole_idx).map_err(|_| invalid_input("hole index overflows u32"))?;
        samples.push(Sample {
            east_m: Qty::new(row_req_f64(row, "east_m")?),
            north_m: Qty::new(row_req_f64(row, "north_m")?),
            up_m: Qty::new(row_req_f64(row, "up_m")?),
            value: Qty::new(row_req_f64(row, "value")?),
            hole,
        });
    }
    if samples.is_empty() {
        return Err(invalid_input(
            "strata krige worksheet requires at least one [[sample]] row",
        ));
    }
    Ok(KrigeInputs {
        crs: top_opt_str(doc, "crs")?.unwrap_or("EPSG:32611").to_string(),
        nugget: top_req_f64(doc, "nugget")?,
        sill: top_req_f64(doc, "sill")?,
        range_m: top_req_f64(doc, "range_m")?,
        shape,
        target: [target_v[0], target_v[1], target_v[2]],
        block_size_m,
        holes,
        samples,
        is50_mpa: top_opt_str(doc, "is50_mpa")?.unwrap_or("4.5").to_string(),
    })
}

pub(super) fn execute_krige(opts: &StrataOptions, root: &Path) -> Envelope {
    let (mode, source_json, ki) = match &opts.input {
        SliceInput::Synthetic => ("synthetic", "null".to_string(), synthetic_krige()),
        SliceInput::Worksheet(path) => {
            match load_worksheet(root, path, "strata krige worksheet", KRIGE_SCHEMA)
                .and_then(|(doc, src)| parse_krige_worksheet(&doc).map(|k| (src, k)))
            {
                Ok((src, k)) => ("worksheet", src, k),
                Err(r) => return Envelope::refused(KRIGE_VERB, r, default_next_actions()),
            }
        }
    };

    let map_geo = |e: fmine_geostat::GeostatError| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("fmine-geostat: {e}"),
        )
    };
    let map_mat = |e: fmine_materials::MaterialsError| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("fmine-materials: {e}"),
        )
    };

    let ranges = Ranges {
        major_m: Qty::new(ki.range_m),
        semi_m: Qty::new(ki.range_m),
        minor_m: Qty::new(ki.range_m),
    };
    let model = match Model::new(
        Qty::new(ki.nugget),
        vec![Structure {
            shape: ki.shape,
            sill: Qty::new(ki.sill),
            ranges,
            rotation: Rotation::NONE,
        }],
    ) {
        Ok(m) => m,
        Err(e) => return Envelope::refused(KRIGE_VERB, map_geo(e), default_next_actions()),
    };
    let support = match ki.block_size_m {
        Some(size_m) => BlockSupport::Block {
            size_m: size_m.map(Qty::new),
            points: [2, 2, 2],
        },
        None => BlockSupport::Point,
    };
    let search = Search {
        radii: Ranges {
            major_m: Qty::new(ki.range_m * 1.5),
            semi_m: Qty::new(ki.range_m * 1.5),
            minor_m: Qty::new(ki.range_m * 1.5),
        },
        rotation: Rotation::NONE,
        min_samples: 2,
        max_samples: 16,
    };
    let params = match OkParams::new(model.clone(), search, support) {
        Ok(p) => p,
        Err(e) => return Envelope::refused(KRIGE_VERB, map_geo(e), default_next_actions()),
    };
    let sample_set = match SampleSet::new(
        ki.crs.clone(),
        SpatialSupport::Composite { length_mm: 2000 },
        ki.holes,
        ki.samples,
    ) {
        Ok(s) => s,
        Err(e) => return Envelope::refused(KRIGE_VERB, map_geo(e), default_next_actions()),
    };
    let spatial_index =
        match AnisotropicSpatialIndex::build(&sample_set, search.radii, search.rotation, None) {
            Ok(idx) => idx,
            Err(e) => return Envelope::refused(KRIGE_VERB, map_geo(e), default_next_actions()),
        };
    let mut constraints = SearchConstraints::unconstrained(search.min_samples, search.max_samples);
    constraints.max_per_octant = opts.octant_max;
    constraints.max_per_hole = opts.per_hole_max;
    let kriged = match ordinary_indexed(
        &params,
        &spatial_index,
        &sample_set,
        ki.target.map(Qty::new),
        &constraints,
    ) {
        Ok(k) => k,
        Err(e) => return Envelope::refused(KRIGE_VERB, map_geo(e), default_next_actions()),
    };
    let vecchia_json = if let Some(m) = opts.vecchia_m {
        let pts: Vec<[Qty<fmine_units::Length>; 3]> = sample_set
            .samples()
            .iter()
            .map(|s| [s.east_m, s.north_m, s.up_m])
            .collect();
        let vals: Vec<Qty<fmine_geostat::SampleValue>> =
            sample_set.samples().iter().map(|s| s.value).collect();
        let mean_val = vals.iter().map(|v| v.value()).sum::<f64>() / (vals.len().max(1) as f64);
        let factor = match VecchiaFactor::fit(&model, &pts, VecchiaConfig::new(m)) {
            Ok(f) => f,
            Err(e) => return Envelope::refused(KRIGE_VERB, map_geo(e), default_next_actions()),
        };
        let ll = match factor.log_likelihood(&vals, Qty::new(mean_val)) {
            Ok(v) => v,
            Err(e) => return Envelope::refused(KRIGE_VERB, map_geo(e), default_next_actions()),
        };
        format!(
            "{{\"conditioning_m\":{},\"log_likelihood\":{},\"log_det\":{},\"max_conditioning_residual\":{}}}",
            factor.conditioning_m(),
            fmt_f64(ll.value()),
            fmt_f64(factor.log_det().value()),
            fmt_f64(factor.max_conditioning_residual().value()),
        )
    } else {
        "null".to_string()
    };

    // Exercise fmine-materials: build + seal a geomaterial corpus and evaluate an L3 UCS-from-Is50 card.
    let density_param = match (
        exact_qty("2.55", "density_lo"),
        exact_qty("2.70", "density_nom"),
        exact_qty("2.85", "density_hi"),
    ) {
        (Ok(lo), Ok(nom), Ok(hi)) => {
            match MaterialParam::new("dry_bulk_density", "t/m3", lo, nom, hi) {
                Ok(p) => p,
                Err(e) => return Envelope::refused(KRIGE_VERB, map_mat(e), default_next_actions()),
            }
        }
        (Err(r), _, _) | (_, Err(r), _) | (_, _, Err(r)) => {
            return Envelope::refused(KRIGE_VERB, r, default_next_actions());
        }
    };
    let anchor = SourceAnchor::new(
        "synthetic/geomaterials/silicified_host.card",
        sha256(b"fmine-syn-matdb-silicified-v1").0,
        "row:1",
    );
    let entry = match MaterialEntry::build(
        "MAT-SYN-SIL-01",
        MaterialClass::DomainSummary,
        EvidenceClass::ModelledUncalibrated,
        Confidentiality::public(),
        vec![anchor],
        "Synthetic uncalibrated host-rock reference density enclosure",
        vec![density_param],
    ) {
        Ok(e) => e,
        Err(e) => return Envelope::refused(KRIGE_VERB, map_mat(e), default_next_actions()),
    };
    let corpus = match seal_corpus("SYN-STRATA-MATDB", 1, vec![entry]) {
        Ok(c) => c,
        Err(e) => return Envelope::refused(KRIGE_VERB, map_mat(e), default_next_actions()),
    };
    let seal_hex = corpus.seal_digest().to_string();
    let is50_val = match exact_qty(&ki.is50_mpa, "is50_mpa") {
        Ok(v) => v,
        Err(r) => return Envelope::refused(KRIGE_VERB, r, default_next_actions()),
    };
    let card_eval = (|| -> Result<_, fmine_materials::MaterialsError> {
        let vbox = ValidityBox::new(
            "MPa",
            ExactQty::from_decimal_str("0.5")?,
            ExactQty::from_decimal_str("15.0")?,
        )?;
        let card = LinearCorrelationCard::build(
            "CARD-UCS-IS50-SYN",
            CorrelationKind::UcsFromIs50,
            vbox,
            "MPa",
            ExactQty::from_decimal_str("0.0")?,
            ExactQty::from_decimal_str("22.0")?,
            ExactQty::from_decimal_str("12.0")?,
            None,
        )?;
        card.evaluate(is50_val, "MPa")
    })();
    let card_eval = match card_eval {
        Ok(ev) => ev,
        Err(e) => return Envelope::refused(KRIGE_VERB, map_mat(e), default_next_actions()),
    };

    let krige_json = match &kriged {
        Kriged::Estimate {
            value,
            variance,
            lagrange,
            weights,
        } => {
            let sum_w: f64 = weights.iter().map(|w| w.weight.value()).sum();
            format!(
                "{{\"status\":\"estimated\",\"value\":{},\"variance\":{},\"lagrange\":{},\"samples_used\":{},\"weight_sum\":{}}}",
                fmt_f64(value.value()),
                fmt_f64(variance.value()),
                fmt_f64(lagrange.value()),
                weights.len(),
                fmt_f64(sum_w),
            )
        }
        Kriged::Unestimated { found } => {
            format!("{{\"status\":\"unestimated\",\"samples_found\":{found}}}")
        }
    };

    let opt_usize_json = |v: Option<usize>| v.map_or_else(|| "null".to_string(), |n| n.to_string());
    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"crs\":{},\"sample_count\":{},\"target_xyz_m\":[{},{},{}],\"search_constraints\":{{\"octant_max\":{},\"per_hole_max\":{},\"ball_tree_nodes\":{}}},\"vecchia\":{vecchia_json},\"kriging\":{krige_json},\"materials\":{{\"corpus_id\":{},\"pack_version\":{},\"entries\":{},\"seal_digest\":{},\"ucs_from_is50\":{{\"card_id\":{},\"input_is50_mpa\":{},\"output_unit\":{},\"lo\":{},\"nominal\":{},\"hi\":{},\"evidence_class\":{}}}}}}}",
        js(KRIGE_SCHEMA),
        js(mode),
        js(&ki.crs),
        sample_set.samples().len(),
        fmt_f64(ki.target[0]),
        fmt_f64(ki.target[1]),
        fmt_f64(ki.target[2]),
        opt_usize_json(opts.octant_max),
        opt_usize_json(opts.per_hole_max),
        spatial_index.node_count(),
        js(&corpus.corpus_id),
        corpus.pack_version,
        corpus.len(),
        js(&seal_hex),
        js(&card_eval.card_id),
        js(&ki.is50_mpa),
        js(&card_eval.output_unit),
        fmt_f64(card_eval.lo.to_f64()),
        fmt_f64(card_eval.nominal.to_f64()),
        fmt_f64(card_eval.hi.to_f64()),
        js(evidence_class_str(card_eval.evidence)),
    );
    let md = format!(
        "# Strata Ordinary Kriging & Sealed Geomaterials\n\n- Mode: `{mode}` | CRS: `{}` | Samples: `{}`\n- Sealed corpus `{}` v{}: `{seal_hex}`\n- UCS-from-Is50 (`{} MPa`): `[{} , {} , {}] {}` (`{}`)\n\n{NO_CLAIM}\n",
        ki.crs,
        sample_set.samples().len(),
        corpus.corpus_id,
        corpus.pack_version,
        ki.is50_mpa,
        fmt_f64(card_eval.lo.to_f64()),
        fmt_f64(card_eval.nominal.to_f64()),
        fmt_f64(card_eval.hi.to_f64()),
        card_eval.output_unit,
        evidence_class_str(card_eval.evidence),
    );
    let mut env = Envelope::ok(KRIGE_VERB, payload, default_next_actions());
    env.certificate = Some(seal_hex);
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    env
}

struct EstimateInputs {
    run_id: String,
    domain_id: String,
    seed_root: u64,
    availability_cutoff_ns: i64,
    assay_availability_ns: i64,
    censored_handling: CensoredHandling,
    cutoffs_gpt: Vec<f64>,
    realizations: Vec<Vec<(String, f64, f64)>>,
}

fn synthetic_estimate() -> EstimateInputs {
    let base_ns: i64 = 1_760_000_000_000_000_000;
    EstimateInputs {
        run_id: "SYN-EST-2026-01".to_string(),
        domain_id: "SYN-DOM-BRECCIA".to_string(),
        seed_root: 0x5354_5241_5441,
        availability_cutoff_ns: base_ns + 86_400_000_000_000,
        assay_availability_ns: base_ns + 3_600_000_000_000,
        censored_handling: CensoredHandling::CensoredLikelihoodModel,
        cutoffs_gpt: vec![0.5, 1.5, 3.0],
        realizations: vec![
            vec![
                ("B1".into(), 1200.0, 2.4),
                ("B2".into(), 1350.0, 4.1),
                ("B3".into(), 1100.0, 0.9),
            ],
            vec![
                ("B1".into(), 1200.0, 2.8),
                ("B2".into(), 1350.0, 3.7),
                ("B3".into(), 1100.0, 1.6),
            ],
            vec![
                ("B1".into(), 1200.0, 2.1),
                ("B2".into(), 1350.0, 4.5),
                ("B3".into(), 1100.0, 1.1),
            ],
        ],
    }
}

fn parse_estimate_worksheet(doc: &TomlDoc) -> Result<EstimateInputs, Refusal> {
    let censored_handling = match top_opt_str(doc, "censored_handling")?
        .unwrap_or("censored_likelihood")
    {
        "censored_likelihood" => CensoredHandling::CensoredLikelihoodModel,
        "constant_substitution" => CensoredHandling::ConstantSubstitution,
        other => {
            return Err(invalid_input(format!(
                "unknown censored_handling '{other}' (expected censored_likelihood|constant_substitution)"
            )));
        }
    };
    let cutoff_ns = i64::try_from(top_req_u64(doc, "availability_cutoff_ns")?)
        .map_err(|_| invalid_input("availability_cutoff_ns overflows i64"))?;
    let assay_ns = i64::try_from(top_req_u64(doc, "assay_availability_ns")?)
        .map_err(|_| invalid_input("assay_availability_ns overflows i64"))?;
    let cutoffs_gpt = parse_f64_csv(top_req_str(doc, "cutoffs_gpt_csv")?, "cutoffs_gpt_csv")?;

    let mut by_real: std::collections::BTreeMap<u64, Vec<(String, f64, f64)>> =
        std::collections::BTreeMap::new();
    for row in doc.rows_of("block") {
        let r_idx = row_req_u64(row, "realization")?;
        let bid = row_req_str(row, "block_id")?.to_string();
        let tonnes = row_req_f64(row, "dry_tonnes")?;
        let grade = row_req_f64(row, "grade_gpt")?;
        by_real.entry(r_idx).or_default().push((bid, tonnes, grade));
    }
    if by_real.is_empty() {
        return Err(invalid_input(
            "strata estimate worksheet requires at least one [[block]] row",
        ));
    }
    Ok(EstimateInputs {
        run_id: top_req_str(doc, "run_id")?.to_string(),
        domain_id: top_req_str(doc, "domain_id")?.to_string(),
        seed_root: top_req_u64(doc, "seed_root")?,
        availability_cutoff_ns: cutoff_ns,
        assay_availability_ns: assay_ns,
        censored_handling,
        cutoffs_gpt,
        realizations: by_real.into_values().collect(),
    })
}

pub(super) fn execute_estimate(opts: &StrataOptions, root: &Path) -> Envelope {
    let (mode, source_json, ei) = match &opts.input {
        SliceInput::Synthetic => ("synthetic", "null".to_string(), synthetic_estimate()),
        SliceInput::Worksheet(path) => {
            match load_worksheet(root, path, "strata estimate worksheet", ESTIMATE_SCHEMA)
                .and_then(|(doc, src)| parse_estimate_worksheet(&doc).map(|e| (src, e)))
            {
                Ok((src, e)) => ("worksheet", src, e),
                Err(r) => return Envelope::refused(ESTIMATE_VERB, r, default_next_actions()),
            }
        }
    };

    let base_ns = ei.assay_availability_ns.saturating_sub(1_000_000_000);
    let valid_time = match ValidTime::new(base_ns, base_ns + 500_000_000) {
        Ok(vt) => vt,
        Err(e) => {
            return Envelope::refused(
                ESTIMATE_VERB,
                invalid_input(format!("invalid valid_time: {e}")),
                default_next_actions(),
            );
        }
    };
    let anchor = match Anchor::new([("cell-corebox-01", 42u64)]) {
        Ok(a) => a,
        Err(e) => {
            return Envelope::refused(
                ESTIMATE_VERB,
                invalid_input(format!("invalid anchor: {e}")),
                default_next_actions(),
            );
        }
    };
    let record_time = RecordTime::new(
        "cell-corebox-01",
        42,
        ei.assay_availability_ns,
        TimeEvidence::HostSynced,
    );
    let stamp = match QuadTemporalStamp::new(
        valid_time,
        base_ns + 500_000_000,
        ei.assay_availability_ns,
        record_time,
    ) {
        Ok(s) => s,
        Err(e) => {
            return Envelope::refused(
                ESTIMATE_VERB,
                invalid_input(format!("invalid quad-temporal stamp: {e}")),
                default_next_actions(),
            );
        }
    };
    let spec = BeliefSpecInput {
        domain_id: ei.domain_id.clone(),
        cut: EvidenceCut {
            anchor,
            valid_time,
            availability_cutoff_ns: ei.availability_cutoff_ns,
            qaqc_policy_hex: "a".repeat(64),
            exclusion_ids: Vec::new(),
        },
        seed_root: ei.seed_root,
        structural_model_ref: "struct-syn-v1".to_string(),
        attributes: vec![AttributeSpec {
            attr_id: "au_gpt".to_string(),
            unit_id: "g/t".to_string(),
            measurand_id: "Au_fire_assay".to_string(),
            additivity: BeliefAdditivity::MassWeighted,
            censored_handling: ei.censored_handling,
        }],
    };
    let spec_digest = match hash_belief_spec(&spec) {
        Ok(d) => d,
        Err(r) => return Envelope::refused(ESTIMATE_VERB, r, default_next_actions()),
    };

    let support = SpatialSupport::SmuBlock {
        dx_cm: 1000,
        dy_cm: 1000,
        dz_cm: 500,
    };
    let grid_frame = GridFrameId("FRAME-SYN-UTM11N".to_string());
    let realizations: Vec<Vec<RealizationBlockSample>> = ei
        .realizations
        .iter()
        .map(|blocks| {
            blocks
                .iter()
                .map(|(bid, t, g)| RealizationBlockSample {
                    block_id: bid.clone(),
                    support,
                    grid_frame: grid_frame.clone(),
                    dry_tonnes: Qty::new(*t),
                    grade_gpt: Grade::from_g_per_t(*g),
                })
                .collect()
        })
        .collect();
    let cutoffs_for_cos = ei.cutoffs_gpt.clone();
    let realizations_for_cos = ei.realizations.clone();
    let seed_for_mv = ei.seed_root;
    let tg_input = TonnageGradeInput {
        region_id: ei.domain_id.clone(),
        expected_support: support,
        expected_grid_frame: grid_frame,
        staleness: BeliefStaleness::Fresh,
        realizations,
        cutoffs_gpt: ei
            .cutoffs_gpt
            .into_iter()
            .map(Grade::from_g_per_t)
            .collect(),
        calibrated: false,
    };
    let direct_tg = match build_tonnage_grade_certificate(&tg_input) {
        Ok(c) => c,
        Err(r) => return Envelope::refused(ESTIMATE_VERB, r, default_next_actions()),
    };
    let run_input = EstimationRunInput {
        run_id: ei.run_id.clone(),
        snapshot: SnapshotTriple {
            data_cut_digest_hex: spec_digest.digest_hex.clone(),
            code_rev: env!("CARGO_PKG_VERSION").to_string(),
            seed_root: ei.seed_root,
        },
        belief_spec: spec,
        assay_candidates: vec![AssayCutCandidate {
            sample_id: "SMP-0001".to_string(),
            stamp,
        }],
        tonnage_grade_input: tg_input,
        classification_input: None,
        calibration_gate: None,
    };
    let run1 = match execute_estimation_run(&run_input) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(ESTIMATE_VERB, r, default_next_actions()),
    };
    let run2 = match execute_estimation_run(&run_input) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(ESTIMATE_VERB, r, default_next_actions()),
    };
    let replay = match verify_qp_replay(&ReplayVerificationInput {
        original: run1.certificate.clone(),
        replayed: run2.certificate,
    }) {
        Ok(v) => v,
        Err(r) => return Envelope::refused(ESTIMATE_VERB, r, default_next_actions()),
    };

    let rows_json = run1
        .certificate
        .tonnage_grade
        .rows
        .iter()
        .map(|row| {
            format!(
                "{{\"cutoff_gpt\":{},\"tonnes_p10\":{},\"tonnes_p50\":{},\"tonnes_p90\":{},\"tonnes_mean\":{},\"metal_oz_p50\":{},\"metal_oz_mean\":{},\"derived_grade_gpt\":{}}}",
                fmt_f64(row.cutoff_gpt.g_per_t()),
                fmt_f64(row.tonnes_p10.value()),
                fmt_f64(row.tonnes_p50.value()),
                fmt_f64(row.tonnes_p90.value()),
                fmt_f64(row.tonnes_mean.value()),
                fmt_f64(row.metal_oz_p50.value()),
                fmt_f64(row.metal_oz_mean.value()),
                fmt_f64(row.derived_grade_gpt.g_per_t()),
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let cert_hex = run1.certificate.certificate_digest_hex.clone();

    let cos_json = match opts.cos_mode {
        None => "null".to_string(),
        Some(cos_mode) => {
            match run_estimate_cos(
                cos_mode,
                opts.hermite_order.unwrap_or(16),
                &realizations_for_cos,
                &cutoffs_for_cos,
            ) {
                Ok(j) => j,
                Err(r) => return Envelope::refused(ESTIMATE_VERB, r, default_next_actions()),
            }
        }
    };
    let multivar_json = match opts.multivar_mode {
        None => "null".to_string(),
        Some(mv_mode) => match run_estimate_multivar(mv_mode, seed_for_mv, &realizations_for_cos) {
            Ok(j) => j,
            Err(r) => return Envelope::refused(ESTIMATE_VERB, r, default_next_actions()),
        },
    };

    let opt_usize_json = |v: Option<usize>| v.map_or_else(|| "null".to_string(), |n| n.to_string());
    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"run_id\":{},\"domain_id\":{},\"search_options\":{{\"octant_max\":{},\"per_hole_max\":{},\"vecchia_m\":{}}},\"change_of_support\":{cos_json},\"multivariate\":{multivar_json},\"belief_spec_digest_hex\":{},\"direct_tonnage_grade_digest_hex\":{},\"admitted_assay_count\":{},\"realization_count\":{},\"evidence_class\":{},\"calibrated_by_g3\":{},\"cutoffs\":[{rows_json}],\"qp_replay\":{{\"snapshot_matches\":{},\"digest_matches\":{},\"certificate_digest_hex\":{}}}}}",
        js(ESTIMATE_SCHEMA),
        js(mode),
        js(&run1.certificate.run_id),
        js(&ei.domain_id),
        opt_usize_json(opts.octant_max),
        opt_usize_json(opts.per_hole_max),
        opt_usize_json(opts.vecchia_m),
        js(&run1.belief_spec_digest_hex),
        js(&direct_tg.digest_hex),
        run1.certificate.admitted_assay_count,
        run1.certificate.tonnage_grade.realization_count,
        js(evidence_class_str(run1.certificate.evidence_class)),
        run1.calibrated_by_g3,
        replay.snapshot_matches,
        replay.digest_matches,
        js(&replay.certificate_digest_hex),
    );
    let md = format!(
        "# Strata Belief Estimation & QP Replay (`{}`)\n\n- Mode: `{mode}` | Domain: `{}` | Realizations: `{}`\n- Belief spec digest: `{}`\n- Evidence class: `{}` | Admitted assays: `{}`\n- QP replay: snapshot_matches=`{}`, digest_matches=`{}` (`{cert_hex}`)\n\n{NO_CLAIM}\n",
        run1.certificate.run_id,
        ei.domain_id,
        run1.certificate.tonnage_grade.realization_count,
        run1.belief_spec_digest_hex,
        evidence_class_str(run1.certificate.evidence_class),
        run1.certificate.admitted_assay_count,
        replay.snapshot_matches,
        replay.digest_matches,
    );
    let mut env = Envelope::ok(ESTIMATE_VERB, payload, default_next_actions());
    env.certificate = Some(cert_hex);
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    env
}

fn run_estimate_cos(
    mode: CosMode,
    hermite_order: usize,
    realizations: &[Vec<(String, f64, f64)>],
    cutoffs_gpt: &[f64],
) -> Result<String, Refusal> {
    let mut all_grades: Vec<Qty<fmine_geostat::SampleValue>> = Vec::new();
    let mut min_g = f64::INFINITY;
    let mut max_g = f64::NEG_INFINITY;
    for r in realizations {
        for &(_, _, g) in r {
            min_g = min_g.min(g);
            max_g = max_g.max(g);
            all_grades.push(Qty::new(g));
        }
    }
    if all_grades.len() < 2 {
        return Err(invalid_input(
            "change-of-support requires at least 2 block grades",
        ));
    }
    let lo_tail = (min_g * 0.5).min(0.0);
    let hi_tail = (max_g * 1.5).max(max_g + 1.0);
    let nst = NormalScoreTransform::fit(
        &all_grades,
        TailModel::linear(
            OriginalValue(Qty::new(lo_tail)),
            OriginalValue(Qty::new(hi_tail)),
        ),
    )
    .map_err(|e| e.to_refusal())?;
    let quad = (hermite_order * 2 + 4).clamp(24, 64);
    let anam = HermiteAnamorphosis::fit_from_nscore(&nst, hermite_order, quad)
        .map_err(|e| e.to_refusal())?;
    let point_var = anam.variance().value();
    let smu_var = 0.70 * point_var;
    let panel_true_var = 0.45 * point_var;
    let panel_est_var = 0.35 * point_var;
    let dgm = DgmChangeOfSupport::solve(&anam, Qty::new(smu_var)).map_err(|e| e.to_refusal())?;

    let inv002_json = format!(
        "\"reserve_disclosure_claim\":{},\"execution_authorized\":{},\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{}",
        dgm.reserve_disclosure_claim(),
        dgm.execution_authorized(),
        dgm.geotechnical_signoff(),
        dgm.regulatory_compliance_claim(),
    );

    if mode == CosMode::Dgm {
        return Ok(format!(
            "{{\"mode\":\"dgm\",\"hermite_order\":{},\"r_factor\":{},\"point_variance\":{},\"block_variance\":{},\"tail_l2_residual\":{},\"cartier_max_abs_err\":{},{inv002_json}}}",
            hermite_order,
            fmt_f64(dgm.r_factor.value()),
            fmt_f64(point_var),
            fmt_f64(dgm.block_anamorphosis.variance().value()),
            fmt_f64(anam.tail_l2_residual().value()),
            fmt_f64(dgm.cartier_max_abs_err.value()),
        ));
    }

    // Aggregate per-block mean tonnes and mean grade across realizations as panel/SMU ranking inputs.
    let mut by_block: std::collections::BTreeMap<&str, (f64, f64, usize)> =
        std::collections::BTreeMap::new();
    for r in realizations {
        for (bid, t, g) in r {
            let entry = by_block.entry(bid.as_str()).or_insert((0.0, 0.0, 0));
            entry.0 += *t;
            entry.1 += *g;
            entry.2 += 1;
        }
    }
    let mut panel_tonnes = 0.0_f64;
    let mut panel_metal = 0.0_f64;
    let mut smu_ranks = Vec::with_capacity(by_block.len());
    for (idx, (_, (sum_t, sum_g, cnt))) in by_block.into_iter().enumerate() {
        let m = sum_t / (cnt as f64);
        let g = sum_g / (cnt as f64);
        panel_tonnes += m;
        panel_metal += m * g;
        smu_ranks.push(LucSmuRankInput {
            smu_id: (idx as u32) + 1,
            mass_t: Qty::new(m),
            rank_score: Qty::new(g),
        });
    }
    let panel_grade = panel_metal / panel_tonnes.max(1e-30);
    let uc = uniform_conditioning(
        &dgm,
        &UcPanelInput {
            panel_estimator_variance: Qty::new(panel_est_var),
            panel_estimate: Qty::new(panel_grade),
            panel_tonnes: Qty::new(panel_tonnes),
            cutoffs: cutoffs_gpt
                .iter()
                .map(|&c| GradeCutoff(Qty::new(c)))
                .collect(),
        },
    )
    .map_err(|e| e.to_refusal())?;

    let uc_rows_json = uc
        .rows
        .iter()
        .map(|row| {
            format!(
                "{{\"cutoff_gpt\":{},\"proportion_above\":{},\"recoverable_tonnes\":{},\"recoverable_metal\":{}}}",
                fmt_f64(row.cutoff.0.value()),
                fmt_f64(row.proportion_above.value()),
                fmt_f64(row.recoverable_tonnes.value()),
                fmt_f64(row.recoverable_metal.value()),
            )
        })
        .collect::<Vec<_>>()
        .join(",");

    if mode == CosMode::Uc {
        return Ok(format!(
            "{{\"mode\":\"uc\",\"hermite_order\":{},\"r_factor\":{},\"panel_s\":{},\"smu_panel_correlation\":{},\"unconditional_mean_residual\":{},\"uc_rows\":[{uc_rows_json}],{inv002_json}}}",
            hermite_order,
            fmt_f64(uc.smu_r.value()),
            fmt_f64(uc.panel_s.value()),
            fmt_f64(uc.smu_panel_correlation.value()),
            fmt_f64(uc.unconditional_mean_residual.value()),
        ));
    }

    let luc = localize_uc(
        &dgm,
        &uc,
        &smu_ranks,
        &LucDiagnosticInput {
            smu_kriging_variance: Qty::new(0.45 * smu_var),
            panel_true_variance: Qty::new(panel_true_var),
            local_correlation_override: None,
            min_regression_slope: RegressionSlopeThreshold::GB11_DEFAULT,
            min_kriging_efficiency: Qty::new(0.50),
        },
    )
    .map_err(|e| e.to_refusal())?;
    let cb = &luc.conditional_bias;
    Ok(format!(
        "{{\"mode\":\"luc\",\"hermite_order\":{},\"r_factor\":{},\"smu_count\":{},\"mass_conservation_rel_err\":{},\"metal_conservation_rel_err\":{},\"conditional_bias_certificate\":{{\"kriging_efficiency\":{},\"slope_of_regression\":{},\"rma_slope\":{},\"local_correlation\":{},\"information_effect_factor\":{},\"e029_conditional_bias_warning\":{},\"e029_diagnostic\":{},\"reserve_disclosure_claim\":{},\"execution_authorized\":{},\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{}}},{inv002_json}}}",
        hermite_order,
        fmt_f64(uc.smu_r.value()),
        luc.smus.len(),
        fmt_f64(luc.mass_conservation_rel_err.value()),
        fmt_f64(luc.metal_conservation_rel_err.value()),
        fmt_f64(cb.kriging_efficiency.value()),
        fmt_f64(cb.slope_of_regression.value().value()),
        fmt_f64(cb.rma_slope.value().value()),
        fmt_f64(cb.local_correlation.value()),
        fmt_f64(cb.information_effect_factor.value()),
        cb.e029_conditional_bias_warning,
        js(&cb.e029_diagnostic),
        cb.reserve_disclosure_claim(),
        cb.execution_authorized(),
        cb.geotechnical_signoff(),
        cb.regulatory_compliance_claim(),
    ))
}

fn run_estimate_multivar(
    mode: MultivarMode,
    seed_root: u64,
    realizations: &[Vec<(String, f64, f64)>],
) -> Result<String, Refusal> {
    let mut volumes = Vec::new();
    let mut densities = Vec::new();
    let mut comps: Vec<Vec<Qty<fmine_geostat::SampleValue>>> = Vec::new();
    for r in realizations {
        for &(_, t, g) in r {
            let rho = 2.70_f64;
            let vol = (t / rho).max(1e-6);
            let au = (g * 1e-6).clamp(1e-8, 0.05);
            let sulf = (0.015 + 0.008 * g.max(0.0)).clamp(1e-4, 0.40);
            let gangue = (1.0 - au - sulf).max(1e-4);
            let sum = au + sulf + gangue;
            volumes.push(Qty::new(vol));
            densities.push(Qty::new(rho));
            comps.push(vec![
                Qty::new(au / sum),
                Qty::new(sulf / sum),
                Qty::new(gangue / sum),
            ]);
        }
    }
    if comps.len() < 2 {
        return Err(invalid_input(
            "multivariate regularization requires at least 2 block rows",
        ));
    }
    match mode {
        MultivarMode::Ilr => {
            let ilr = IlrTransform::helmert(3, Qty::new(1.0), CensoredDetectionPolicy::Refuse)
                .map_err(|e| e.to_refusal())?;
            let mut nodes = Vec::with_capacity(comps.len());
            for c in &comps {
                nodes.push(ilr.forward(c).map_err(|e| e.to_refusal())?);
            }
            let reg = back_transform_ilr_and_regularize(
                &ilr,
                &volumes,
                &densities,
                &nodes,
                Qty::new(1e-10),
            )
            .map_err(|e| e.to_refusal())?;
            Ok(format!(
                "{{\"mode\":\"ilr\",\"dimension\":3,\"ilr_coords_dim\":2,\"dry_mass_t\":{},\"mass_conservation_rel_err\":{},\"reserve_disclosure_claim\":{},\"execution_authorized\":{},\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{}}}",
                fmt_f64(reg.dry_mass_t.value()),
                fmt_f64(reg.element_mass_closure_rel_err.map_or(0.0, Qty::value)),
                reg.reserve_disclosure_claim(),
                reg.execution_authorized(),
                reg.geotechnical_signoff(),
                reg.regulatory_compliance_claim(),
            ))
        }
        MultivarMode::Maf => {
            let mean = [Qty::new(0.000_003), Qty::new(0.035), Qty::new(0.964_997)];
            let c0 = [
                1.0e-10,
                2.0e-8,
                -2.0e-8,
                2.0e-8,
                1.0e-4,
                -1.0e-4 + 1.0e-6,
                -2.0e-8,
                -1.0e-4 + 1.0e-6,
                1.02e-4,
            ]
            .map(Qty::new);
            let ch = [
                7.0e-11, 1.2e-8, -1.2e-8, 1.2e-8, 6.5e-5, -6.4e-5, -1.2e-8, -6.4e-5, 6.6e-5,
            ]
            .map(Qty::new);
            let maf =
                MafTransform::fit_from_covariances(&mean, &c0, &ch).map_err(|e| e.to_refusal())?;
            let mut nodes = Vec::with_capacity(comps.len());
            for c in &comps {
                nodes.push(maf.forward(c).map_err(|e| e.to_refusal())?);
            }
            let reg = back_transform_maf_and_regularize(
                &maf,
                &volumes,
                &densities,
                &nodes,
                Some(Qty::new(1.0)),
                Qty::new(1e-9),
            )
            .map_err(|e| e.to_refusal())?;
            Ok(format!(
                "{{\"mode\":\"maf\",\"dimension\":3,\"lag0_diag_err\":{},\"lagh_offdiag_err\":{},\"dry_mass_t\":{},\"mass_conservation_rel_err\":{},\"reserve_disclosure_claim\":{},\"execution_authorized\":{},\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{}}}",
                fmt_f64(maf.lag0_diag_err().value()),
                fmt_f64(maf.lagh_offdiag_err().value()),
                fmt_f64(reg.dry_mass_t.value()),
                fmt_f64(reg.element_mass_closure_rel_err.map_or(0.0, Qty::value)),
                reg.reserve_disclosure_claim(),
                reg.execution_authorized(),
                reg.geotechnical_signoff(),
                reg.regulatory_compliance_claim(),
            ))
        }
        MultivarMode::Ppmt => {
            let mut rng = PhiloxStream::new(RngKey {
                seed_root,
                partition: 0x5050_4D54,
                domain: 0,
                var_group: 0,
                realization: 0,
                brick: 0,
            });
            let mut train = Vec::with_capacity(24);
            for idx in 0..24usize {
                let base = &comps[idx % comps.len()];
                let a = (base[0].value() + 1e-7 * rng.next_normal()).max(1e-9);
                let b = (base[1].value() + 0.005 * rng.next_normal()).max(1e-4);
                let c = (base[2].value() + 0.005 * rng.next_normal()).max(1e-2);
                train.push(vec![Qty::new(a), Qty::new(b), Qty::new(c)]);
            }
            let ppmt = PpmtTransform::fit(
                &train,
                PpmtConfig {
                    max_iterations: 16,
                    target_index_tol: Qty::new(5e-3),
                    candidate_directions: 32,
                    rng_key: RngKey {
                        seed_root,
                        partition: 0x5050_4D55,
                        domain: 0,
                        var_group: 0,
                        realization: 0,
                        brick: 0,
                    },
                },
            )
            .map_err(|e| e.to_refusal())?;
            let mut nodes = Vec::with_capacity(comps.len());
            for c in &comps {
                nodes.push(ppmt.forward(c).map_err(|e| e.to_refusal())?);
            }
            let reg = back_transform_ppmt_and_regularize(
                &ppmt,
                &volumes,
                &densities,
                &nodes,
                Some(Qty::new(1.0)),
                Qty::new(1e-8),
            )
            .map_err(|e| e.to_refusal())?;
            Ok(format!(
                "{{\"mode\":\"ppmt\",\"dimension\":3,\"iterations\":{},\"initial_max_index\":{},\"final_max_index\":{},\"converged\":{},\"dry_mass_t\":{},\"mass_conservation_rel_err\":{},\"reserve_disclosure_claim\":{},\"execution_authorized\":{},\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{}}}",
                ppmt.steps().len(),
                fmt_f64(ppmt.initial_max_index().value()),
                fmt_f64(ppmt.final_max_index().value()),
                ppmt.converged(),
                fmt_f64(reg.dry_mass_t.value()),
                fmt_f64(reg.element_mass_closure_rel_err.map_or(0.0, Qty::value)),
                reg.reserve_disclosure_claim(),
                reg.execution_authorized(),
                reg.geotechnical_signoff(),
                reg.regulatory_compliance_claim(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strata_krige_and_estimate_accept_octant_per_hole_and_vecchia_flags() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root");

        let krige_words: Vec<String> = [
            "strata",
            "krige",
            "--synthetic",
            "--octant-max",
            "2",
            "--per-hole-max",
            "1",
            "--vecchia-m",
            "3",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let kopts = parse_krige(&krige_words).expect("parse krige with flags");
        assert_eq!(kopts.octant_max, Some(2));
        assert_eq!(kopts.per_hole_max, Some(1));
        assert_eq!(kopts.vecchia_m, Some(3));
        let kenv = execute_krige(&kopts, root);
        assert_eq!(kenv.exit_code, 0, "strata krige failed: {:?}", kenv.refusal);
        let kpayload = kenv.payload_json.as_str();
        assert!(kpayload.contains("\"octant_max\":2"), "{kpayload}");
        assert!(kpayload.contains("\"per_hole_max\":1"), "{kpayload}");
        assert!(kpayload.contains("\"conditioning_m\":3"), "{kpayload}");
        assert!(kpayload.contains("\"log_likelihood\":"), "{kpayload}");

        let est_words: Vec<String> = [
            "strata",
            "estimate",
            "--synthetic",
            "--octant-max",
            "3",
            "--per-hole-max",
            "2",
            "--vecchia-m",
            "8",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let eopts = parse_estimate(&est_words).expect("parse estimate with flags");
        let eenv = execute_estimate(&eopts, root);
        assert_eq!(
            eenv.exit_code, 0,
            "strata estimate failed: {:?}",
            eenv.refusal
        );
        let epayload = eenv.payload_json.as_str();
        assert!(epayload.contains("\"vecchia_m\":8"), "{epayload}");
    }

    #[test]
    fn strata_estimate_supports_dgm_uc_luc_and_ilr_maf_ppmt_modes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root");

        for (cos_mode, expected_key) in [
            ("dgm", "\"cartier_max_abs_err\":"),
            ("uc", "\"uc_rows\":["),
            ("luc", "\"e029_conditional_bias_warning\":"),
        ] {
            let words: Vec<String> = [
                "strata",
                "estimate",
                "--synthetic",
                "--cos-mode",
                cos_mode,
                "--hermite-order",
                "12",
            ]
            .into_iter()
            .map(String::from)
            .collect();
            let opts = parse_estimate(&words).expect("parse estimate cos mode");
            let env = execute_estimate(&opts, root);
            assert_eq!(env.exit_code, 0, "cos {cos_mode} failed: {:?}", env.refusal);
            assert!(
                env.payload_json.contains(expected_key),
                "cos {cos_mode} missing {expected_key}: {}",
                env.payload_json
            );
            assert!(
                env.payload_json
                    .contains("\"reserve_disclosure_claim\":false")
            );
        }

        for mv in ["ilr", "maf", "ppmt"] {
            let words: Vec<String> = ["strata", "estimate", "--synthetic", "--multivar", mv]
                .into_iter()
                .map(String::from)
                .collect();
            let opts = parse_estimate(&words).expect("parse estimate multivar mode");
            let env = execute_estimate(&opts, root);
            assert_eq!(env.exit_code, 0, "multivar {mv} failed: {:?}", env.refusal);
            assert!(
                env.payload_json.contains(&format!("\"mode\":\"{mv}\"")),
                "multivar {mv} missing mode: {}",
                env.payload_json
            );
            assert!(env.payload_json.contains("\"mass_conservation_rel_err\":"));
        }

        // Negative controls: --hermite-order without --cos-mode, and --cos-mode on strata krige.
        let bad_order: Vec<String> = ["strata", "estimate", "--synthetic", "--hermite-order", "10"]
            .into_iter()
            .map(String::from)
            .collect();
        assert!(parse_estimate(&bad_order).is_err());

        let bad_krige: Vec<String> = ["strata", "krige", "--synthetic", "--cos-mode", "dgm"]
            .into_iter()
            .map(String::from)
            .collect();
        assert!(parse_krige(&bad_krige).is_err());
    }
}
