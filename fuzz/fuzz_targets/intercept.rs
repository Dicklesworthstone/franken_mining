//! Drill-release intercept phrase grammar and cited-mode row parser (`fmine_io::intercept`; BD-350.S2, BD-197,
//! PO-PORT-1).
//!
//! Input: selector byte, then UTF-8 text.
//! - Bit 0 == 0: `phrase [\0 default_hole]` passed to `parse_intercept_phrase`. Parsing must be deterministic,
//!   never panic, and any `ParseOutcome::Parsed` tree must have non-empty, control-character-free hole IDs.
//! - Bit 0 == 1: NUL-separated fields passed to `intercept_from_cited_row` under selector-picked units and
//!   inclusion relations. Must be deterministic and emit only registered refusal codes on error.
#![no_main]

use fmine_evidence::RefusalCode;
use fmine_explore::intercept::{GradeUnit, InclusionRelation, Intercept, LengthUnit};
use fmine_io::intercept::{
    CitedInterceptRow, ParseOutcome, intercept_from_cited_row, parse_intercept_phrase,
};
use libfuzzer_sys::fuzz_target;

fn check_intercept_tree(ic: &Intercept) {
    assert!(!ic.hole.trim().is_empty());
    assert!(!ic.hole.bytes().any(|b| b.is_ascii_control()));
    for child in &ic.children {
        check_intercept_tree(child);
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    let Ok(text) = std::str::from_utf8(rest) else {
        return;
    };
    if selector & 1 == 0 {
        let mut parts = text.splitn(2, '\0');
        let phrase = parts.next().unwrap_or("");
        let default_hole = parts.next().filter(|s| !s.is_empty());
        let first = parse_intercept_phrase(phrase, default_hole);
        assert_eq!(first, parse_intercept_phrase(phrase, default_hole));
        if let ParseOutcome::Parsed(ic) = &first {
            check_intercept_tree(ic);
        }
    } else {
        let mut fields = text.splitn(6, '\0');
        let hole = fields.next().unwrap_or("");
        let from_tok = fields.next().filter(|s| !s.is_empty());
        let to_tok = fields.next().filter(|s| !s.is_empty());
        let length_tok = fields.next().unwrap_or("");
        let grade_tok = fields.next().unwrap_or("");
        let metal_sym = fields.next().filter(|s| !s.is_empty());
        let length_unit = if (selector >> 1) & 1 == 0 {
            LengthUnit::Metres
        } else {
            LengthUnit::Feet
        };
        let grade_unit = match (selector >> 2) % 3 {
            0 => GradeUnit::GramsPerTonne,
            1 => GradeUnit::OzPerShortTon,
            _ => GradeUnit::Percent,
        };
        let relation = match (selector >> 4) % 3 {
            0 => InclusionRelation::Host,
            1 => InclusionRelation::Including,
            _ => InclusionRelation::Within,
        };
        let run = || {
            intercept_from_cited_row(CitedInterceptRow {
                hole,
                from_token: from_tok,
                to_token: to_tok,
                length_token: length_tok,
                length_unit,
                grade_token: grade_tok,
                grade_unit,
                metal_symbol: metal_sym,
                is_metal_equivalent: (selector >> 6) & 1 != 0,
                true_width_stated: (selector >> 7) & 1 != 0,
                relation,
                children: Vec::new(),
            })
        };
        let first = run();
        match &first {
            Ok(ic) => check_intercept_tree(ic),
            Err(r) => assert!(RefusalCode::parse(r.code).is_some(), "{}", r.code),
        }
        assert_eq!(first, run());
    }
});
