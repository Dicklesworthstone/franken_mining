//! The acQuire drillhole export importer (`fmine_io::acquire::import_acquire_export_bundle`): collar, survey and
//! assay tables through quarantine, then the physical and cross-table checks. Sources are digested, never written
//! (`DigestOnlyStore`).
//!
//! Input: a selector byte, then the collar, survey and assay tables, each a `u32` LE length and the bytes (a length
//! past the end takes what is left). Selector bits 0 to 2 make the collar, survey or assay table `.xlsx` instead of
//! CSV, bit 3 sets a privacy-officer key, and bits 4 and 5 pick the site CRS: the dialect's, a registered override
//! or an unregistered one. A bundle that is read must keep the importer's promises:
//! - admitted collars have distinct hole ids and a positive MAXDEPTH;
//! - every admitted survey and assay names an admitted collar;
//! - survey stations are distinct per hole and depth, with DEPTH in [0, MAXDEPTH], AZIMUTH in [0, 360) and DIP in
//!   [-90, 90];
//! - assay intervals have 0 <= FROM < TO <= MAXDEPTH and, in the order returned (by hole, then FROM), do not
//!   overlap within a hole;
//! - each table's report accounts for every data row once, and every rejection has a registered code.
//!
//! It must also come out the same twice. Every refusal must map to a registered code.
#![no_main]

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::OnceLock;

use fmine_evidence::RefusalCode;
use fmine_io::acquire::{
    AcquireBundleInput, AcquireExportBundle, AcquireTableInput, import_acquire_export_bundle,
};
use fmine_io::dialects::IoDialectRegistry;
use fmine_io::quarantine::{DigestOnlyStore, ImportReport};
use fmine_registry::RegistryCatalog;
use fmine_units::ExactQty;
use libfuzzer_sys::fuzz_target;

struct Registries {
    dialects: IoDialectRegistry,
    units: BTreeSet<String>,
    crs: BTreeSet<String>,
    site_crs: String,
}

fn registries() -> &'static Registries {
    static R: OnceLock<Registries> = OnceLock::new();
    R.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repository root");
        let catalog = RegistryCatalog::load_from_root(root).expect("registries");
        Registries {
            dialects: IoDialectRegistry::load_from_root(root).expect("io dialects"),
            units: catalog.unit_symbols.iter().cloned().collect(),
            site_crs: catalog.crs_codes.first().expect("a registered CRS").clone(),
            crs: catalog.crs_codes.iter().cloned().collect(),
        }
    })
}

/// The next table: a `u32` LE length, then that many bytes, or what is left.
fn take<'a>(data: &mut &'a [u8]) -> &'a [u8] {
    let Some((len, rest)) = data.split_first_chunk::<4>() else {
        return std::mem::take(data);
    };
    let n = usize::try_from(u32::from_le_bytes(*len))
        .unwrap_or(usize::MAX)
        .min(rest.len());
    let (table, rest) = rest.split_at(n);
    *data = rest;
    table
}

fn table(bytes: &[u8], xlsx: bool) -> AcquireTableInput<'_> {
    if xlsx {
        AcquireTableInput::Xlsx { bytes, sheet: None }
    } else {
        AcquireTableInput::Csv(bytes)
    }
}

/// `a <= b`, or true when the comparison overflows (not decidable here without the importer's own fallback).
fn le(a: ExactQty, b: ExactQty) -> bool {
    a.checked_cmp(b).map_or(true, Ordering::is_le)
}

/// `a < b`, or true when the comparison overflows.
fn lt(a: ExactQty, b: ExactQty) -> bool {
    a.checked_cmp(b).map_or(true, Ordering::is_lt)
}

fn check_report(report: &ImportReport) {
    assert_eq!(
        report.admitted_rows.len() + report.rejected_rows.len(),
        report.total_data_rows
    );
    let mut rows = BTreeSet::new();
    let admitted = report.admitted_rows.iter().map(|a| a.row_index);
    for row in admitted.chain(report.rejected_rows.iter().map(|r| r.row_index)) {
        assert!(rows.insert(row), "row {row} accounted for twice");
    }
}

fn check(b: &AcquireExportBundle) {
    for report in [&b.collar_report, &b.survey_report, &b.assay_report] {
        check_report(report);
    }
    for r in &b.rejected_rows {
        assert!(RefusalCode::parse(r.code).is_some(), "{}", r.code);
    }
    let zero = ExactQty::from_integer(0);
    let mut max_depth = BTreeMap::new();
    for c in &b.collars {
        assert!(c.max_depth_m.signum() > 0, "collar {} MAXDEPTH", c.hole_id);
        assert!(
            max_depth
                .insert(c.hole_id.as_str(), c.max_depth_m)
                .is_none(),
            "collar {} admitted twice",
            c.hole_id
        );
    }
    let mut stations = BTreeSet::new();
    for s in &b.surveys {
        let max = max_depth[s.hole_id.as_str()];
        assert!(le(zero, s.depth_m) && le(s.depth_m, max), "survey depth");
        assert!(le(zero, s.azimuth_deg) && lt(s.azimuth_deg, ExactQty::from_integer(360)));
        assert!(le(ExactQty::from_integer(-90), s.dip_deg));
        assert!(le(s.dip_deg, ExactQty::from_integer(90)));
        let station = (s.hole_id.as_str(), s.depth_m.num(), s.depth_m.den());
        assert!(stations.insert(station), "survey station admitted twice");
    }
    for a in &b.assays {
        let max = max_depth[a.hole_id.as_str()];
        assert!(le(zero, a.from_m) && lt(a.from_m, a.to_m) && le(a.to_m, max));
    }
    for w in b.assays.windows(2) {
        if w[0].hole_id == w[1].hole_id {
            assert!(le(w[0].from_m, w[1].from_m), "assays out of order");
            assert!(le(w[0].to_m, w[1].from_m), "overlapping assays admitted");
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, mut rest)) = data.split_first() else {
        return;
    };
    let reg = registries();
    let (collars, surveys, assays) = (take(&mut rest), take(&mut rest), take(&mut rest));
    let input = AcquireBundleInput {
        collars: table(collars, selector & 1 != 0),
        surveys: table(surveys, selector & 2 != 0),
        assays: table(assays, selector & 4 != 0),
        site_crs: match (selector >> 4) & 3 {
            1 => Some(reg.site_crs.as_str()),
            2 => Some("EPSG:0"),
            _ => None,
        },
    };
    let key = [0x5a; 32];
    let key = (selector & 8 != 0).then_some(&key);
    let run = || {
        import_acquire_export_bundle(
            &DigestOnlyStore,
            &reg.dialects,
            &input,
            &reg.units,
            &reg.crs,
            key,
        )
    };
    let first = run();
    match &first {
        Ok(bundle) => check(bundle),
        Err(e) => {
            let _ = e.to_refusal();
        }
    }
    assert_eq!(first, run());
});
