//! Source-bound MineLib ultimate-pit report generator (`fmine_io::minelib_report`; BD-194, BD-197, PO-PORT-1).
//!
//! Input: selector byte, then UTF-8 text formatted as `upit \0 prec [\0 candidate]`.
//! - Bits 0..4 pick `decimals` (0..=15, covering valid `<= MAX_DECIMALS` and refused `> MAX_DECIMALS`);
//! - Bit 4 toggles `round`; bit 5 toggles `list_blocks`; bit 6 supplies the optional candidate;
//! - Bit 7 flips 1 bit in `upit_source.artifact_sha256` (must refuse with `FMINE-REF-505` unless `decimals`
//!   fails first).
//! Every accepted report must be deterministic, emit valid RFC 8259 JSON, and carry `NO_CLAIM` verbatim.
#![no_main]

use fmine_core::anchor::SourceAnchor;
use fmine_core::hash::sha256;
use fmine_evidence::RefusalCode;
use fmine_io::minelib_report::{Candidate, NO_CLAIM, Options, evaluate};
use fmine_io::omf::json;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    let Ok(text) = std::str::from_utf8(rest) else {
        return;
    };
    let mut parts = text.splitn(3, '\0');
    let upit = parts.next().unwrap_or("");
    let prec = parts.next().unwrap_or("");
    let cand_text = parts.next().unwrap_or("");

    let mut upit_sha = sha256(upit.as_bytes()).0;
    let corrupt_digest = (selector & 0x80) != 0;
    if corrupt_digest {
        upit_sha[0] ^= 1;
    }
    let upit_src = SourceAnchor::new("fuzz.upit", upit_sha, "file");
    let prec_src = SourceAnchor::new("fuzz.prec", sha256(prec.as_bytes()).0, "file");
    let cand_src = SourceAnchor::new("fuzz.sol", sha256(cand_text.as_bytes()).0, "file");

    let opts = Options {
        decimals: u32::from(selector & 0x0f),
        round: (selector & 0x10) != 0,
        list_blocks: (selector & 0x20) != 0,
    };
    let cand = ((selector & 0x40) != 0).then_some(Candidate {
        text: cand_text,
        source: &cand_src,
        display_path: "fuzz.sol",
    });

    let run = || {
        evaluate(
            upit,
            &upit_src,
            prec,
            &prec_src,
            &opts,
            cand.as_ref().map(|c| Candidate {
                text: c.text,
                source: c.source,
                display_path: c.display_path,
            }),
        )
    };
    let first = run();
    let second = run();
    match (&first, &second) {
        (Ok(a), Ok(b)) => {
            assert!(!corrupt_digest, "corrupted source digest must be refused");
            assert_eq!(a.json, b.json);
            assert_eq!(a.markdown, b.markdown);
            assert_eq!(a.warnings, b.warnings);
            assert!(
                json::parse(a.json.as_bytes()).is_ok(),
                "minelib_report emitted invalid JSON: {}",
                a.json
            );
            assert!(
                a.markdown.contains(NO_CLAIM),
                "minelib_report markdown omitted NO_CLAIM"
            );
        }
        (Err(a), Err(b)) => {
            assert_eq!(a, b);
            assert!(
                RefusalCode::parse(a.code).is_some(),
                "unregistered refusal code {}",
                a.code
            );
            if corrupt_digest && opts.decimals <= 9 {
                assert_eq!(a.code, RefusalCode::DigestMismatch505.as_str());
            }
        }
        _ => panic!("minelib_report::evaluate was non-deterministic"),
    }
});
