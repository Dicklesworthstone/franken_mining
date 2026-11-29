//! The quarantine importer (`fmine_io::quarantine`): a CSV file or the first sheet of an `.xlsx` workbook through
//! dialect resolution, row validation and redaction on ingest. The source is digested as a `CasStore` would
//! publish it, and nothing is written (`DigestOnlyStore`).
//!
//! Input: a selector byte, then the file. Bit 0 picks `.xlsx` over CSV, bit 1 sets a privacy-officer key, and the
//! rest picks one of the registered dialects or an unregistered id. A report must account for every data row
//! exactly once, admitted or rejected, give each rejection a registered code, and come out the same twice. Every
//! refusal must map to a registered code.
#![no_main]

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::OnceLock;

use fmine_evidence::RefusalCode;
use fmine_io::dialects::IoDialectRegistry;
use fmine_io::quarantine::{
    DigestOnlyStore, ImportReport, import_csv_through_quarantine,
    import_xlsx_sheet_through_quarantine,
};
use fmine_registry::RegistryCatalog;
use libfuzzer_sys::fuzz_target;

struct Registries {
    dialects: IoDialectRegistry,
    ids: Vec<String>,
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
        let dialects = IoDialectRegistry::load_from_root(root).expect("io dialects");
        let mut ids: Vec<String> = dialects.dialects.keys().cloned().collect();
        ids.push("unregistered_dialect_v1".to_string());
        Registries {
            dialects,
            ids,
            units: catalog.unit_symbols.iter().cloned().collect(),
            crs: catalog.crs_codes.iter().cloned().collect(),
        }
    })
}

fn check(report: &ImportReport) {
    assert_eq!(
        report.admitted_rows.len() + report.rejected_rows.len(),
        report.total_data_rows
    );
    let mut rows = BTreeSet::new();
    let admitted = report.admitted_rows.iter().map(|a| a.row_index);
    for row in admitted.chain(report.rejected_rows.iter().map(|r| r.row_index)) {
        assert!(rows.insert(row), "row {row} accounted for twice");
    }
    for r in &report.rejected_rows {
        assert!(RefusalCode::parse(r.code).is_some(), "{}", r.code);
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, file)) = data.split_first() else {
        return;
    };
    let reg = registries();
    let dialect = &reg.ids[usize::from(selector >> 2) % reg.ids.len()];
    let key = [0x5a; 32];
    let key = (selector & 2 != 0).then_some(&key);
    let run = || {
        if selector & 1 == 0 {
            import_csv_through_quarantine(
                &DigestOnlyStore,
                &reg.dialects,
                dialect,
                file,
                &reg.units,
                &reg.crs,
                key,
            )
        } else {
            import_xlsx_sheet_through_quarantine(
                &DigestOnlyStore,
                &reg.dialects,
                dialect,
                file,
                None,
                &reg.units,
                &reg.crs,
                key,
            )
        }
    };
    let first = run();
    match &first {
        Ok(report) => check(report),
        Err(e) => {
            let _ = e.to_refusal();
        }
    }
    assert_eq!(first, run());
});
