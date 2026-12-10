//! Forecast record text inputs (`fmine_calib::record`) and `DRLR` v1 binary frames (`fmine_drill::records`,
//! including sibling `RecordKind`s `Structure = 15`, `Density = 16`, `GeometTest = 17`, `GeotechLog = 18`).
//!
//! Input: a selector byte, then the bytes. `selector % 4` picks the parser:
//! - `0`: `parse_rules`
//! - `1`: `parse_manifest`
//! - `2`: `parse_forecasts` (checked against the committed FY2026 rules)
//! - `3`: `fmine_drill::records::decode_version` (canonical `DRLR` v1 round-trip & `INV-002` invariant)
#![no_main]

use std::sync::OnceLock;

use fmine_calib::record::{RecordRules, parse_forecasts, parse_manifest, parse_rules};
use fmine_drill::records::{decode_version, encode_version};
use libfuzzer_sys::fuzz_target;

const RULES: &str = include_str!("../../forecasts/fy2026/rules.toml");

fn rules() -> &'static RecordRules {
    static PARSED: OnceLock<RecordRules> = OnceLock::new();
    PARSED.get_or_init(|| parse_rules(RULES).expect("the committed FY2026 rules parse"))
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    match selector % 4 {
        0 => {
            if let Ok(text) = std::str::from_utf8(rest) {
                drop(parse_rules(text));
            }
        }
        1 => {
            if let Ok(text) = std::str::from_utf8(rest) {
                drop(parse_manifest(text));
            }
        }
        2 => drop(parse_forecasts(rest, rules())),
        _ => {
            if let Ok(ver) = decode_version(rest) {
                assert!(!ver.record.reserve_disclosure_claim());
                assert!(!ver.record.execution_authorized());
                assert!(!ver.record.geotechnical_signoff());
                assert!(!ver.record.regulatory_compliance_claim());
                let reencoded = encode_version(&ver.record, ver.correction.as_deref())
                    .expect("decoded canonical DRLR record must re-encode cleanly");
                assert_eq!(reencoded, rest);
            }
        }
    }
});
