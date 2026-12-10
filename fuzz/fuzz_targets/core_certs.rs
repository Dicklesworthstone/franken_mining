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
});
