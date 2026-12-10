//! `CELL-DEC` durable S0 row decoders (`fmine_evidence::rows::{EvidenceRow, DecisionRow}`; BD-058, §26.5,
//! PO-PORT-1).
//!
//! Input: mode byte, then payload (optionally framed with `fmine_fuzz::shape` so mutations reach inside valid
//! `FMNE` + `EVDR`/`DECR` + CRC-32C frames).
//! - Even mode % 2 == 0: `EvidenceRow::from_bytes`. Any accepted row must re-encode byte-for-byte to the input,
//!   repeat deterministically, and respect the `§7.1` colour-rank ceiling for its `EvidenceClass`.
//! - Odd mode % 2 == 1: `DecisionRow::from_bytes`. Any accepted row must re-encode byte-for-byte to the input,
//!   carry strictly ascending unique `evidence_digests`, and have all four `INV-002` authority flags `false`.
#![no_main]

use fmine_evidence::{
    DecisionRow, EvidenceRow, FMT_ROW_V1, RefusalCode, TAG_DECISION_ROW, TAG_EVIDENCE_ROW,
    max_color_rank_for_class,
};
use fmine_fuzz::shape;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let shape_mode = mode / 2;
    let version = if shape_mode / 3 % 2 == 0 {
        FMT_ROW_V1
    } else {
        FMT_ROW_V1 + 1
    };
    if mode & 1 == 0 {
        let bytes = shape(shape_mode, TAG_EVIDENCE_ROW, version, rest);
        let first = EvidenceRow::from_bytes(&bytes);
        assert_eq!(first, EvidenceRow::from_bytes(&bytes));
        match first {
            Ok(row) => {
                let reencoded = row
                    .to_bytes()
                    .expect("decoded EvidenceRow must re-encode cleanly");
                assert_eq!(reencoded, bytes, "accepted non-canonical EVDR frame");
                let ceiling = max_color_rank_for_class(row.evidence_class);
                match (ceiling, row.color_rank) {
                    (None, Some(r)) => panic!("Assertion carried colour rank {r:?}"),
                    (Some(max_r), Some(r)) => assert!(r <= max_r),
                    _ => {}
                }
            }
            Err(err) => {
                let r = err.to_refusal();
                assert!(RefusalCode::parse(r.code).is_some(), "{}", r.code);
            }
        }
    } else {
        let bytes = shape(shape_mode, TAG_DECISION_ROW, version, rest);
        let first = DecisionRow::from_bytes(&bytes);
        assert_eq!(first, DecisionRow::from_bytes(&bytes));
        match first {
            Ok(row) => {
                let reencoded = row
                    .to_bytes()
                    .expect("decoded DecisionRow must re-encode cleanly");
                assert_eq!(reencoded, bytes, "accepted non-canonical DECR frame");
                assert!(!row.evidence_digests.is_empty());
                assert!(!row.evidence_digests.windows(2).any(|w| w[0] >= w[1]));
                assert!(!row.no_claim.reserve_disclosure_claim());
                assert!(!row.no_claim.execution_authorized());
                assert!(!row.no_claim.geotechnical_signoff());
                assert!(!row.no_claim.regulatory_compliance_claim());
            }
            Err(err) => {
                let r = err.to_refusal();
                assert!(RefusalCode::parse(r.code).is_some(), "{}", r.code);
            }
        }
    }
});
