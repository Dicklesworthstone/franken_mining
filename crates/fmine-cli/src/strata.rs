//! Strata ordinary kriging + sealed geomaterial corpus (`strata krige`: `fmine-geostat` +
//! `fmine-materials`) and multi-realization belief estimation + QP replay (`strata estimate`:
//! `fmine-belief` + `fmine-estimate`) read-only CLI slices (`BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! No-claim boundary (`INV-002`, `INV-006`, `INV-014`, `INV-016`): grades are never averaged
//! across supports (`derived_grade_gpt` is computed from metal/tonnes), assays after the
//! `as_of_decision` availability cut are refused (`FMINE-REF-108`), and outputs never classify
//! mineral resources or reserves.

use std::path::Path;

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
use fmine_estimate::certificate::{ReplayVerificationInput, SnapshotTriple, verify_qp_replay};
use fmine_estimate::runner::{EstimationRunInput, execute_estimation_run};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_geostat::krige::{BlockSupport, Kriged, OkParams, Search, ordinary};
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::samples::{Sample, SampleSet};
use fmine_materials::cards::{CorrelationKind, LinearCorrelationCard, ValidityBox};
use fmine_materials::corpus::{MaterialClass, MaterialEntry, MaterialParam, seal_corpus};
use fmine_registry::toml_subset::TomlDoc;
use fmine_time::{Anchor, QuadTemporalStamp, RecordTime, TimeEvidence, ValidTime};
use fmine_units::{ExactQty, Grade, Qty};

use crate::geotech::{
    SliceInput, default_next_actions, evidence_class_str, fmt_f64, invalid_input, load_worksheet,
    parse_f64_csv, parse_slice_args, row_req_f64, row_req_str, row_req_u64, top_opt_str,
    top_req_f64, top_req_str, top_req_u64,
};
use crate::{Envelope, json_string as js};

pub(super) const KRIGE_VERB: &str = "strata krige";
pub(super) const KRIGE_USAGE: &str = "strata krige (--synthetic | --input <worksheet.toml>)";
pub(super) const KRIGE_SCHEMA: &str = "fmine.strata-krige.v1";

pub(super) const ESTIMATE_VERB: &str = "strata estimate";
pub(super) const ESTIMATE_USAGE: &str = "strata estimate (--synthetic | --input <worksheet.toml>)";
pub(super) const ESTIMATE_SCHEMA: &str = "fmine.strata-estimate.v1";

const NO_CLAIM: &str = "Computes ordinary kriging, sealed geomaterial corpus correlations, or multi-realization tonnage-grade estimation with QP replay over declared inputs only. Supplies no mineral resource or reserve classification, regulatory compliance claim, or execution authorization (INV-002).";

pub(super) fn parse_krige(words: &[String]) -> Result<SliceInput, String> {
    parse_slice_args(words, "strata", "krige", KRIGE_USAGE)
}

pub(super) fn parse_estimate(words: &[String]) -> Result<SliceInput, String> {
    parse_slice_args(words, "strata", "estimate", ESTIMATE_USAGE)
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
                east_m: 85.0,
                north_m: 95.0,
                up_m: 1500.0,
                value: 3.8,
                hole: 0,
            },
            Sample {
                east_m: 115.0,
                north_m: 105.0,
                up_m: 1500.0,
                value: 4.6,
                hole: 1,
            },
            Sample {
                east_m: 100.0,
                north_m: 82.0,
                up_m: 1501.0,
                value: 4.1,
                hole: 2,
            },
            Sample {
                east_m: 98.0,
                north_m: 120.0,
                up_m: 1499.0,
                value: 3.4,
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
            east_m: row_req_f64(row, "east_m")?,
            north_m: row_req_f64(row, "north_m")?,
            up_m: row_req_f64(row, "up_m")?,
            value: row_req_f64(row, "value")?,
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

pub(super) fn execute_krige(input: &SliceInput, root: &Path) -> Envelope {
    let (mode, source_json, ki) = match input {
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

    let rot = Rotation {
        azimuth_deg: 0.0,
        dip_deg: 0.0,
        rake_deg: 0.0,
    };
    let ranges = Ranges {
        major_m: ki.range_m,
        semi_m: ki.range_m,
        minor_m: ki.range_m,
    };
    let model = match Model::new(
        ki.nugget,
        vec![Structure {
            shape: ki.shape,
            sill: ki.sill,
            ranges: Ranges {
                major_m: ranges.major_m,
                semi_m: ranges.semi_m,
                minor_m: ranges.minor_m,
            },
            rotation: Rotation {
                azimuth_deg: rot.azimuth_deg,
                dip_deg: rot.dip_deg,
                rake_deg: rot.rake_deg,
            },
        }],
    ) {
        Ok(m) => m,
        Err(e) => return Envelope::refused(KRIGE_VERB, map_geo(e), default_next_actions()),
    };
    let support = match ki.block_size_m {
        Some(size_m) => BlockSupport::Block {
            size_m,
            points: [2, 2, 2],
        },
        None => BlockSupport::Point,
    };
    let search = Search {
        radii: Ranges {
            major_m: ki.range_m * 1.5,
            semi_m: ki.range_m * 1.5,
            minor_m: ki.range_m * 1.5,
        },
        rotation: rot,
        min_samples: 2,
        max_samples: 16,
    };
    let params = match OkParams::new(model, search, support) {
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
    let kriged = match ordinary(&params, &sample_set, ki.target) {
        Ok(k) => k,
        Err(e) => return Envelope::refused(KRIGE_VERB, map_geo(e), default_next_actions()),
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
            let sum_w: f64 = weights.iter().map(|w| w.weight).sum();
            format!(
                "{{\"status\":\"estimated\",\"value\":{},\"variance\":{},\"lagrange\":{},\"samples_used\":{},\"weight_sum\":{}}}",
                fmt_f64(*value),
                fmt_f64(*variance),
                fmt_f64(*lagrange),
                weights.len(),
                fmt_f64(sum_w),
            )
        }
        Kriged::Unestimated { found } => {
            format!("{{\"status\":\"unestimated\",\"samples_found\":{found}}}")
        }
    };

    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"crs\":{},\"sample_count\":{},\"target_xyz_m\":[{},{},{}],\"kriging\":{krige_json},\"materials\":{{\"corpus_id\":{},\"pack_version\":{},\"entries\":{},\"seal_digest\":{},\"ucs_from_is50\":{{\"card_id\":{},\"input_is50_mpa\":{},\"output_unit\":{},\"lo\":{},\"nominal\":{},\"hi\":{},\"evidence_class\":{}}}}}}}",
        js(KRIGE_SCHEMA),
        js(mode),
        js(&ki.crs),
        sample_set.samples().len(),
        fmt_f64(ki.target[0]),
        fmt_f64(ki.target[1]),
        fmt_f64(ki.target[2]),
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

pub(super) fn execute_estimate(input: &SliceInput, root: &Path) -> Envelope {
    let (mode, source_json, ei) = match input {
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

    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"run_id\":{},\"domain_id\":{},\"belief_spec_digest_hex\":{},\"direct_tonnage_grade_digest_hex\":{},\"admitted_assay_count\":{},\"realization_count\":{},\"evidence_class\":{},\"calibrated_by_g3\":{},\"cutoffs\":[{rows_json}],\"qp_replay\":{{\"snapshot_matches\":{},\"digest_matches\":{},\"certificate_digest_hex\":{}}}}}",
        js(ESTIMATE_SCHEMA),
        js(mode),
        js(&run1.certificate.run_id),
        js(&ei.domain_id),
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
