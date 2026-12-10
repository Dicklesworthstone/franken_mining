//! Recovery-led GATE-DATA-03 metallurgical-balance CSV importer and printed-precision parser
//! (`fmine_io::met_balance`; BD-336, BD-197, PO-PORT-1).
//!
//! Input: selector byte, then CSV bytes. Bits 0..3 pick one of the five `RecoveryLedFamily` dialects, bit 3
//! toggles `PersonalColumnPolicy::Refuse` vs `Strip`, and bit 4 supplies a privacy-officer key. The source is
//! digested through `DigestOnlyStore` with zero disk writes. Any admitted import must account for every data row
//! exactly once, leak zero excluded personal columns into emitted rows, render a valid single-line JSON log, and
//! repeat deterministically. Every UTF-8 token is also fuzzed through `printed_decimal_precision`.
#![no_main]

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::OnceLock;

use fmine_evidence::RefusalCode;
use fmine_fuzz::is_json_line;
use fmine_io::dialects::IoDialectRegistry;
use fmine_io::met_balance::{
    PersonalColumnPolicy, RecoveryLedFamily, import_recovery_led_csv, printed_decimal_precision,
};
use fmine_io::quarantine::DigestOnlyStore;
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
        let dialects = IoDialectRegistry::load_from_root(root).expect("io dialects");
        Registries {
            dialects,
            units: catalog.unit_symbols.iter().cloned().collect(),
            crs: catalog.crs_codes.iter().cloned().collect(),
        }
    })
}

const FAMILIES: [RecoveryLedFamily; 5] = [
    RecoveryLedFamily::MetBalanceMonth,
    RecoveryLedFamily::SamplerRecord,
    RecoveryLedFamily::AssayRecord,
    RecoveryLedFamily::Shipment,
    RecoveryLedFamily::FeedTag,
];

fuzz_target!(|data: &[u8]| {
    let Some((&selector, body)) = data.split_first() else {
        return;
    };
    let reg = registries();
    let family = FAMILIES[usize::from(selector & 0x07) % FAMILIES.len()];
    let policy = if (selector >> 3) & 1 == 0 {
        PersonalColumnPolicy::Refuse
    } else {
        PersonalColumnPolicy::Strip
    };
    let key_bytes = [0x42; 32];
    let key = ((selector >> 4) & 1 != 0).then_some(&key_bytes);

    let run = || {
        import_recovery_led_csv(
            &DigestOnlyStore,
            &reg.dialects,
            family,
            body,
            &reg.units,
            &reg.crs,
            policy,
            key,
        )
    };
    let first = run();
    match &first {
        Ok(imported) => {
            assert_eq!(
                imported.admitted_rows.len() + imported.rejected_count,
                imported.report.total_data_rows
            );
            assert!(is_json_line(&imported.to_log_json()));
            for row in &imported.admitted_rows {
                for excluded in &imported.personal_columns_excluded {
                    assert!(
                        !row.raw_cells.contains_key(excluded),
                        "personal column {excluded:?} leaked into admitted row"
                    );
                }
            }
        }
        Err(refusal) => {
            assert!(
                RefusalCode::parse(refusal.code).is_some(),
                "unregistered refusal code {}",
                refusal.code
            );
        }
    }
    assert_eq!(first, run());

    if let Ok(text) = std::str::from_utf8(body) {
        for tok in text
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .take(32)
        {
            let p1 = printed_decimal_precision(tok);
            assert_eq!(p1, printed_decimal_precision(tok));
            if let Err(r) = p1 {
                assert!(RefusalCode::parse(r.code).is_some(), "{}", r.code);
            }
        }
    }
});
