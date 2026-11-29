//! The Surpac `.str` and Datamine CSV string readers (`fmine_io::strings`). Sources are digested as a `CasStore`
//! would publish them, and nothing is written (`DigestOnlyStore`).
//!
//! Input: a selector byte (even: Surpac, odd: Datamine), then the file. A Surpac import must hold only finite
//! points, in non-empty segments whose points carry the segment's string id, at strictly increasing line numbers
//! that no rejection shares. A Datamine report must account for every data row once. Every rejection must have a
//! registered code, every refusal must map to one, and each import must come out the same twice.
#![no_main]

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::OnceLock;

use fmine_evidence::RefusalCode;
use fmine_io::dialects::IoDialectRegistry;
use fmine_io::quarantine::{DigestOnlyStore, RejectedRow};
use fmine_io::strings::{
    SurpacImport, import_datamine_csv_through_quarantine, import_surpac_str_through_quarantine,
};
use fmine_registry::RegistryCatalog;
use libfuzzer_sys::fuzz_target;

struct Registries {
    dialects: IoDialectRegistry,
    units: BTreeSet<String>,
    crs: BTreeSet<String>,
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
            crs: catalog.crs_codes.iter().cloned().collect(),
        }
    })
}

fn check_codes(rejected: &[RejectedRow]) {
    for r in rejected {
        assert!(RefusalCode::parse(r.code).is_some(), "{}", r.code);
    }
}

fn check_surpac(s: &SurpacImport) {
    check_codes(&s.rejected_rows);
    let rejected: BTreeSet<usize> = s.rejected_rows.iter().map(|r| r.row_index).collect();
    let mut last_line = 0;
    for seg in &s.segments {
        assert!(!seg.points.is_empty(), "empty segment");
        for p in &seg.points {
            assert_eq!(p.string_id, seg.string_id);
            let coords = [p.northing_y, p.easting_x, p.elevation_z];
            assert!(coords.iter().all(|c| c.is_finite()), "{coords:?}");
            assert!(
                p.line_number > last_line,
                "line {} out of order",
                p.line_number
            );
            assert!(
                !rejected.contains(&p.line_number),
                "line {} admitted and rejected",
                p.line_number
            );
            last_line = p.line_number;
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, file)) = data.split_first() else {
        return;
    };
    let reg = registries();
    if selector & 1 == 0 {
        let run = || {
            import_surpac_str_through_quarantine(
                &DigestOnlyStore,
                &reg.dialects,
                file,
                &reg.units,
                &reg.crs,
            )
        };
        let first = run();
        match &first {
            Ok(s) => check_surpac(s),
            Err(e) => {
                let _ = e.to_refusal();
            }
        }
        assert_eq!(first, run());
    } else {
        let run = || {
            import_datamine_csv_through_quarantine(
                &DigestOnlyStore,
                &reg.dialects,
                file,
                &reg.units,
                &reg.crs,
            )
        };
        let first = run();
        match &first {
            Ok(report) => {
                check_codes(&report.rejected_rows);
                assert_eq!(
                    report.admitted_rows.len() + report.rejected_rows.len(),
                    report.total_data_rows
                );
            }
            Err(e) => {
                let _ = e.to_refusal();
            }
        }
        assert_eq!(first, run());
    }
});
