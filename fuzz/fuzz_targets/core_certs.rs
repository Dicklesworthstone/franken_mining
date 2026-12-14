//! `fmine-core` certificate, clearance, and outbox wire decoders (`FMT-CERT-1`, `FMT-PCERT-1`,
//! `FMT-CLRN-1`, `FOUT`; BD-096, BD-253, BD-216, NB-20.1, PO-PORT-1).
//!
//! Every accepted certificate, clearance, or outbox intent must decode identically twice, verify
//! its own digest, re-encode byte-for-byte identically, and never violate `INV-002` authority
//! boundaries.
#![no_main]

use fmine_core::cert::{
    Certificate, FMT_CERT_V1, FMT_CLEARANCE_V1, RecoveryClearance, TAG_CERT, TAG_CLEARANCE,
};
use fmine_core::clearance;
use fmine_core::degradation::{DegradationEvent, FMT_DEGRADATION_V1, TAG_DEGRADATION};
use fmine_core::obligation_event::{ObligationEvent, TAG_OBLIGATION_EVENT};
use fmine_core::outbox::{FaOutboxIntent, split_signed_fa_outbox};
use fmine_core::plan_cert::{FMT_PLANCERT_V1, PlanCertificate, TAG_PLAN_CERT};
use fmine_fuzz::shape;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let kind = mode % 4;
    let shape_mode = mode / 4;
    match kind {
        0 => {
            let ver = if shape_mode & 4 == 0 { FMT_CERT_V1 } else { 0 };
            let bytes = shape(shape_mode, TAG_CERT, ver, rest);
            let first = Certificate::from_bytes(&bytes);
            assert_eq!(first, Certificate::from_bytes(&bytes));
            if let Ok(cert) = first {
                assert!(cert.verify().is_ok());
                assert_eq!(
                    cert.to_bytes().expect("accepted CERT must re-encode"),
                    bytes,
                    "non-canonical FMT-CERT-1 frame accepted"
                );
            }
        }
        1 => {
            let bytes = shape(shape_mode, TAG_PLAN_CERT, FMT_PLANCERT_V1, rest);
            let first = PlanCertificate::from_bytes(&bytes);
            assert_eq!(first, PlanCertificate::from_bytes(&bytes));
            if let Ok(cert) = first {
                assert!(cert.verify().is_ok());
                assert_eq!(
                    cert.to_bytes().expect("accepted PCERT must re-encode"),
                    bytes,
                    "non-canonical FMT-PCERT-1 frame accepted"
                );
            }
        }
        2 => {
            if let Some((_sig, frame)) = split_signed_fa_outbox(rest) {
                let _ = FaOutboxIntent::decode(frame);
            }
            let bytes = shape(shape_mode, *b"FOUT", 1, rest);
            let first = FaOutboxIntent::decode(&bytes);
            if let Ok(intent) = first {
                assert_eq!(
                    intent.encode().expect("accepted FOUT must re-encode"),
                    bytes,
                    "non-canonical FOUT frame accepted"
                );
            }
        }
        _ => {
            let bytes = shape(shape_mode, TAG_CLEARANCE, FMT_CLEARANCE_V1, rest);
            let first = RecoveryClearance::from_bytes(&bytes);
            assert_eq!(first, RecoveryClearance::from_bytes(&bytes));
            if let Ok(clrn) = first {
                assert!(clrn.verify().is_ok());
                assert!(!clrn.reserve_disclosure_claim);
                assert!(!clrn.execution_authorized);
                assert!(!clrn.geotechnical_signoff);
                assert!(!clrn.regulatory_compliance_claim);
                assert_eq!(
                    clrn.to_bytes().expect("accepted CLRN must re-encode"),
                    bytes,
                    "non-canonical FMT-CLRN-1 frame accepted"
                );
            }
        }
    }
    // Exercise both durable event versions independently of the certificate selector.
    for version in [1, 2] {
        let bytes = shape(shape_mode, TAG_OBLIGATION_EVENT, version, rest);
        let first = ObligationEvent::from_bytes(&bytes);
        assert_eq!(first, ObligationEvent::from_bytes(&bytes));
        if let Ok(event) = first {
            assert_eq!(
                event.to_bytes().expect("accepted OBEV must re-encode"),
                bytes
            );
        }
    }
    let bytes = shape(shape_mode, TAG_DEGRADATION, FMT_DEGRADATION_V1, rest);
    let first = DegradationEvent::from_bytes(&bytes);
    assert_eq!(first, DegradationEvent::from_bytes(&bytes));
    if let Ok(event) = first {
        assert_eq!(
            event.to_bytes().expect("accepted DGRD must re-encode"),
            bytes
        );
    }
    // The segment-chain receipt has its own decoder, distinct from the node receipt.
    let bytes = shape(
        shape_mode,
        clearance::TAG_CLEARANCE,
        clearance::FMT_CLEARANCE_V1,
        rest,
    );
    let first = clearance::RecoveryClearance::from_bytes(&bytes);
    assert_eq!(first, clearance::RecoveryClearance::from_bytes(&bytes));
    if let Ok(clearance) = first {
        assert!(
            clearance
                .verify_against_heads(clearance.segment_heads(), clearance.obligation_head())
                .is_ok()
        );
        assert!(!clearance.reserve_disclosure_claim());
        assert!(!clearance.execution_authorized());
        assert!(!clearance.geotechnical_signoff());
        assert!(!clearance.regulatory_compliance_claim());
        assert_eq!(
            clearance.to_bytes().expect("accepted CLRN must re-encode"),
            bytes,
            "non-canonical CLRN frame accepted"
        );
    }
});
