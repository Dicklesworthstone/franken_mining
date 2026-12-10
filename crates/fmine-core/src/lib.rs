//! FrankenMining `S0` core substrate (`BD-016`..`BD-021`).
//! Determinism: BitwisePortable

pub mod anchor;
pub mod cert;
pub mod codec;
pub mod det;
pub mod hash;
pub mod id;
pub mod outbox;
pub mod plan_cert;
pub mod rand;

pub use anchor::{FMT_ANCHOR_V1, LedgerAnchor, SourceAnchor};
pub use cert::{
    CertError, Certificate, DeterminismClass, FMT_CERT_MIN_VERSION, FMT_CERT_V1, FMT_CLEARANCE_V1,
    InputDigest, MAX_CLEARANCE_SEGMENTS, RecoveryClearance, TAG_CERT, TAG_CLEARANCE,
    VerifiedHeadBinding,
};
pub use codec::{CodecError, Decoder, Encoder, MAGIC_FMNE, crc32c};
pub use hash::{Blake3, Digest32, blake3_hash, sha256};
pub use id::{IdParseError, ObjectId, PrefixKind};
pub use plan_cert::{
    BoundKind, CertifiedBound, FMT_PLANCERT_MIN_VERSION, FMT_PLANCERT_V1, PlanCalibrationStatus,
    PlanCertError, PlanCertificate, PlanCertificateRequest, PlanColor, PlanHorizon, SaaGap,
    TAG_PLAN_CERT, VssCertificate,
};
pub use rand::{PhiloxStream, RngKey, philox4x32_10, sobol_owen_2d};
