//! `FMT-CERT-1` deterministic execution certificates (`BD-096`, plan §26.5, §33.6, `PO-BED-9`).
//! Determinism: BitwisePortable
//!
//! Every `FMT-CERT-1` certificate binds:
//! - `subject_kind` (what produced the output, e.g. `"public_assurance"`, `"pit_solution"`);
//! - `code_revision` (pinned git commit or build revision);
//! - `determinism_class` (`BitwisePortable`, `DeterministicPerIsa`, `Exact`, `StatisticalSeeded`);
//! - `seed_root` (64-bit deterministic seed root);
//! - `inputs` (strictly ascending canonical closure of `(role, locator, sha256)`);
//! - `output_digest` (SHA-256 of the certified output artifact);
//! - `ledger_anchor` (optional `FMT-ANCHOR-1` authority high-water mark, v1+; omitted in N-1 v0);
//! - `certificate_digest` (self-verifying `SHA-256` of the canonical body).
//!
//! Wire format: `FMNE` + `CERT` + `version: u16` + canonical fields + `certificate_digest` + CRC32C.

use core::fmt;

use crate::anchor::LedgerAnchor;
use crate::codec::{CodecError, Decoder, Encoder};
use crate::hash::{Digest32, blake3_hash, sha256};

/// Format tag for `FMT-CERT-1` certificates (`FMNE` + `CERT`).
pub const TAG_CERT: [u8; 4] = *b"CERT";

/// Format tag for `FMT-CLRN-1` recovery clearances emitted by `fmine doctor` (`FMNE` + `CLRN`, `NB-20.1`).
pub const TAG_CLEARANCE: [u8; 4] = *b"CLRN";

/// Internal domain-separation tag for canonical clearance body hashing (`CLRB`).
const TAG_CLEARANCE_BODY: [u8; 4] = *b"CLRB";

/// Current schema version for `FMT-CLRN-1` recovery clearances.
pub const FMT_CLEARANCE_V1: u16 = 1;

/// Maximum number of verified segment bindings carried in one [`RecoveryClearance`].
pub const MAX_CLEARANCE_SEGMENTS: usize = 4096;

/// Minimum encoded byte size of one [`VerifiedHeadBinding`] (`4B len + 1B cell + 8B count + 3*32B digests`).
const MIN_HEAD_BINDING_WIRE_BYTES: usize = 4 + 1 + 8 + 32 + 32 + 32;

/// Internal domain-separation tag for canonical body hashing (`CRTB`).
const TAG_CERT_BODY: [u8; 4] = *b"CRTB";

/// Current schema version for `FMT-CERT-1`.
pub const FMT_CERT_V1: u16 = 1;

/// Minimum supported schema version (`N-1` compatibility: v0 omits `ledger_anchor`).
pub const FMT_CERT_MIN_VERSION: u16 = 0;

/// Maximum length of string metadata fields (`subject_kind`, `code_revision`, `role`, `locator`).
pub const MAX_CERT_STR_BYTES: usize = 512;

/// Maximum number of input closure entries per certificate.
pub const MAX_CERT_INPUTS: usize = 4096;

/// Maximum embedded `FMT-ANCHOR-1` frame length inside a certificate.
pub const MAX_CERT_ANCHOR_BYTES: usize = 4096;

/// Determinism class declared by a certified computation (plan §29.2, `PO-BED-9`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum DeterminismClass {
    /// Bit-identical across x86_64, aarch64, and wasm32 (`PO-NUM-2`).
    BitwisePortable = 1,
    /// Bit-identical on a pinned ISA / toolchain revision.
    DeterministicPerIsa = 2,
    /// Exact integer / rational arithmetic (bit-identical everywhere).
    Exact = 3,
    /// Seeded stochastic simulation (`Philox4x32-10` stream keyed by `seed_root`).
    StatisticalSeeded = 4,
}

impl DeterminismClass {
    /// Stable wire tag (`1..=4`).
    #[must_use]
    pub const fn tag(self) -> u8 {
        self as u8
    }

    /// Stable canonical string name matching plan §29.2.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BitwisePortable => "BitwisePortable",
            Self::DeterministicPerIsa => "DeterministicPerIsa",
            Self::Exact => "Exact",
            Self::StatisticalSeeded => "StatisticalSeeded",
        }
    }

    fn from_u8(tag: u8) -> Result<Self, CertError> {
        match tag {
            1 => Ok(Self::BitwisePortable),
            2 => Ok(Self::DeterministicPerIsa),
            3 => Ok(Self::Exact),
            4 => Ok(Self::StatisticalSeeded),
            other => Err(CertError::InvalidDeterminismClass(other)),
        }
    }
}

/// One element of a certificate's content-addressed input closure (`role`, `locator`, `sha256`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InputDigest {
    /// Semantic role of the input (e.g. `"workbook"`, `"registry"`, `"block_model"`).
    pub role: String,
    /// Relative path, URI, or canonical locator for the input artifact.
    pub locator: String,
    /// SHA-256 digest of the input bytes.
    pub sha256: Digest32,
}

impl InputDigest {
    /// Construct a new [`InputDigest`].
    #[must_use]
    pub fn new(role: impl Into<String>, locator: impl Into<String>, sha256: Digest32) -> Self {
        Self {
            role: role.into(),
            locator: locator.into(),
            sha256,
        }
    }

    fn validate(&self) -> Result<(), CertError> {
        if self.role.is_empty() || self.role.len() > MAX_CERT_STR_BYTES {
            return Err(CertError::InvalidField {
                field: "input.role",
                detail: format!(
                    "length {} outside 1..={MAX_CERT_STR_BYTES}",
                    self.role.len()
                ),
            });
        }
        if self.locator.is_empty() || self.locator.len() > MAX_CERT_STR_BYTES {
            return Err(CertError::InvalidField {
                field: "input.locator",
                detail: format!(
                    "length {} outside 1..={MAX_CERT_STR_BYTES}",
                    self.locator.len()
                ),
            });
        }
        Ok(())
    }
}

/// Typed errors returned while constructing, decoding, or verifying an `FMT-CERT-1` certificate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CertError {
    /// Underlying `FMNE` framing or CRC32C failure.
    Codec(CodecError),
    /// Unknown wire tag for [`DeterminismClass`].
    InvalidDeterminismClass(u8),
    /// A required metadata field was empty, oversized, or incompatible with the format version.
    InvalidField { field: &'static str, detail: String },
    /// Input closure entries were not strictly ascending (out-of-order or duplicated).
    NonCanonicalInputs,
    /// Recomputed `SHA-256(canonical_body)` did not equal stored `certificate_digest`.
    DigestMismatch {
        expected: Digest32,
        actual: Digest32,
    },
}

impl From<CodecError> for CertError {
    fn from(value: CodecError) -> Self {
        Self::Codec(value)
    }
}

impl fmt::Display for CertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Codec(e) => write!(f, "certificate codec error: {e}"),
            Self::InvalidDeterminismClass(tag) => {
                write!(f, "invalid DeterminismClass wire tag {tag}")
            }
            Self::InvalidField { field, detail } => {
                write!(f, "invalid certificate field {field}: {detail}")
            }
            Self::NonCanonicalInputs => {
                write!(
                    f,
                    "certificate inputs are not in strictly ascending canonical order"
                )
            }
            Self::DigestMismatch { expected, actual } => write!(
                f,
                "certificate digest mismatch: stored {}, recomputed {}",
                expected.to_hex(),
                actual.to_hex()
            ),
        }
    }
}

impl std::error::Error for CertError {}

/// Canonical `FMT-CERT-1` result certificate (`BD-096`, plan §26.5, `PO-BED-9`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    /// Format version (`1` for `FMT-CERT-1`; `0` for N-1 frames without `ledger_anchor`).
    pub format_version: u16,
    /// Kind of certified computation (e.g. `"public_assurance"`, `"pit_solution"`).
    pub subject_kind: String,
    /// Pinned git commit or build revision that produced the output.
    pub code_revision: String,
    /// Declared determinism class (plan §29.2).
    pub determinism_class: DeterminismClass,
    /// Explicit deterministic seed root (`0` when unseeded / exact).
    pub seed_root: u64,
    /// Strictly ascending canonical closure of input artifacts.
    pub inputs: Vec<InputDigest>,
    /// SHA-256 digest of the certified output payload.
    pub output_digest: Digest32,
    /// Optional authority high-water mark (`v1+` only; `None` in `v0`).
    pub ledger_anchor: Option<LedgerAnchor>,
    /// Self-verifying `SHA-256` digest of the canonical certificate body.
    pub certificate_digest: Digest32,
}

impl Certificate {
    /// Build a canonical `FMT-CERT-1` (`v1`) certificate, sorting `inputs` into strict ascending
    /// order and computing `certificate_digest`. Refuses empty metadata or duplicate inputs.
    pub fn build(
        subject_kind: impl Into<String>,
        code_revision: impl Into<String>,
        determinism_class: DeterminismClass,
        seed_root: u64,
        mut inputs: Vec<InputDigest>,
        output_digest: Digest32,
        ledger_anchor: Option<LedgerAnchor>,
    ) -> Result<Self, CertError> {
        inputs.sort();
        let mut cert = Self {
            format_version: FMT_CERT_V1,
            subject_kind: subject_kind.into(),
            code_revision: code_revision.into(),
            determinism_class,
            seed_root,
            inputs,
            output_digest,
            ledger_anchor,
            certificate_digest: Digest32([0u8; 32]),
        };
        cert.validate_fields()?;
        cert.certificate_digest = cert.compute_digest()?;
        Ok(cert)
    }

    fn validate_fields(&self) -> Result<(), CertError> {
        if self.format_version > FMT_CERT_V1 {
            return Err(CertError::Codec(CodecError::UnsupportedVersion {
                actual: self.format_version,
                min_supported: FMT_CERT_MIN_VERSION,
                max_supported: FMT_CERT_V1,
            }));
        }
        if self.subject_kind.is_empty() || self.subject_kind.len() > MAX_CERT_STR_BYTES {
            return Err(CertError::InvalidField {
                field: "subject_kind",
                detail: format!(
                    "length {} outside 1..={MAX_CERT_STR_BYTES}",
                    self.subject_kind.len()
                ),
            });
        }
        if self.code_revision.is_empty() || self.code_revision.len() > MAX_CERT_STR_BYTES {
            return Err(CertError::InvalidField {
                field: "code_revision",
                detail: format!(
                    "length {} outside 1..={MAX_CERT_STR_BYTES}",
                    self.code_revision.len()
                ),
            });
        }
        if self.inputs.len() > MAX_CERT_INPUTS {
            return Err(CertError::Codec(CodecError::LengthOutOfBounds {
                len: self.inputs.len(),
                max: MAX_CERT_INPUTS,
            }));
        }
        for inp in &self.inputs {
            inp.validate()?;
        }
        if self.inputs.windows(2).any(|w| w[0] >= w[1]) {
            return Err(CertError::NonCanonicalInputs);
        }
        if self.format_version == 0 && self.ledger_anchor.is_some() {
            return Err(CertError::InvalidField {
                field: "ledger_anchor",
                detail: "FMT-CERT v0 does not carry a ledger_anchor".to_string(),
            });
        }
        if let Some(anchor) = &self.ledger_anchor {
            if anchor.format_version > crate::anchor::FMT_ANCHOR_V1 {
                return Err(CertError::Codec(CodecError::UnsupportedVersion {
                    actual: anchor.format_version,
                    min_supported: 0,
                    max_supported: crate::anchor::FMT_ANCHOR_V1,
                }));
            }
            if anchor.cell_id.is_empty() || anchor.cell_id.len() > 256 {
                return Err(CertError::InvalidField {
                    field: "ledger_anchor.cell_id",
                    detail: format!("length {} outside 1..=256", anchor.cell_id.len()),
                });
            }
        }
        Ok(())
    }

    fn encode_body_fields(&self, enc: &mut Encoder) -> Result<(), CertError> {
        enc.put_str(&self.subject_kind);
        enc.put_str(&self.code_revision);
        enc.put_u8(self.determinism_class.tag());
        enc.put_u64(self.seed_root);
        enc.put_canonical_seq(&self.inputs, |e, inp| {
            e.put_str(&inp.role);
            e.put_str(&inp.locator);
            e.put_fixed(inp.sha256.as_bytes());
        })?;
        enc.put_fixed(self.output_digest.as_bytes());
        if self.format_version >= 1 {
            match &self.ledger_anchor {
                None => enc.put_u8(0),
                Some(anchor) => {
                    let anchor_bytes = anchor.to_bytes();
                    if anchor_bytes.len() > MAX_CERT_ANCHOR_BYTES {
                        return Err(CertError::Codec(CodecError::LengthOutOfBounds {
                            len: anchor_bytes.len(),
                            max: MAX_CERT_ANCHOR_BYTES,
                        }));
                    }
                    enc.put_u8(1);
                    enc.put_bytes(&anchor_bytes);
                }
            }
        }
        Ok(())
    }

    /// Recompute the canonical `SHA-256` digest over all fields except `certificate_digest`.
    pub fn compute_digest(&self) -> Result<Digest32, CertError> {
        self.validate_fields()?;
        let mut enc = Encoder::new_frame(TAG_CERT_BODY, self.format_version);
        self.encode_body_fields(&mut enc)?;
        Ok(sha256(&enc.finish()))
    }

    /// Verify field invariants, canonical input ordering, and exact `certificate_digest` binding.
    pub fn verify(&self) -> Result<(), CertError> {
        let actual = self.compute_digest()?;
        if actual != self.certificate_digest {
            return Err(CertError::DigestMismatch {
                expected: self.certificate_digest,
                actual,
            });
        }
        Ok(())
    }

    /// Encode this verified certificate into a canonical `FMT-CERT-1` frame (`FMNE` + `CERT` + CRC32C).
    pub fn to_bytes(&self) -> Result<Vec<u8>, CertError> {
        self.verify()?;
        let mut enc = Encoder::new_frame(TAG_CERT, self.format_version);
        self.encode_body_fields(&mut enc)?;
        enc.put_fixed(self.certificate_digest.as_bytes());
        Ok(enc.finish())
    }

    /// Decode and verify an `FMT-CERT-1` frame (supporting both v1 and N-1 v0 frames).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CertError> {
        let mut dec = Decoder::open_frame(bytes, TAG_CERT, FMT_CERT_MIN_VERSION, FMT_CERT_V1)?;
        let format_version = dec.version();
        let subject_kind = dec.get_str(MAX_CERT_STR_BYTES)?.to_string();
        let code_revision = dec.get_str(MAX_CERT_STR_BYTES)?.to_string();
        let determinism_class = DeterminismClass::from_u8(dec.get_u8()?)?;
        let seed_root = dec.get_u64()?;
        let input_count = dec.get_u32()? as usize;
        if input_count > MAX_CERT_INPUTS {
            return Err(CertError::Codec(CodecError::LengthOutOfBounds {
                len: input_count,
                max: MAX_CERT_INPUTS,
            }));
        }
        let mut inputs = Vec::with_capacity(input_count.min(64));
        for _ in 0..input_count {
            let role = dec.get_str(MAX_CERT_STR_BYTES)?.to_string();
            let locator = dec.get_str(MAX_CERT_STR_BYTES)?.to_string();
            let digest = Digest32(dec.get_fixed::<32>()?);
            let item = InputDigest {
                role,
                locator,
                sha256: digest,
            };
            if let Some(prev) = inputs.last()
                && prev >= &item
            {
                return Err(CertError::NonCanonicalInputs);
            }
            inputs.push(item);
        }
        let output_digest = Digest32(dec.get_fixed::<32>()?);
        let ledger_anchor = if format_version >= 1 {
            match dec.get_u8()? {
                0 => None,
                1 => {
                    let raw = dec.get_bytes(MAX_CERT_ANCHOR_BYTES)?;
                    Some(LedgerAnchor::from_bytes(raw)?)
                }
                other => {
                    return Err(CertError::InvalidField {
                        field: "ledger_anchor_present",
                        detail: format!("expected 0 or 1, got {other}"),
                    });
                }
            }
        } else {
            None
        };
        let certificate_digest = Digest32(dec.get_fixed::<32>()?);
        dec.finish()?;

        let cert = Self {
            format_version,
            subject_kind,
            code_revision,
            determinism_class,
            seed_root,
            inputs,
            output_digest,
            ledger_anchor,
            certificate_digest,
        };
        cert.verify()?;
        Ok(cert)
    }
}

/// Verified head binding for one authority cell segment inside a [`RecoveryClearance`] (`NB-20.1`).
///
/// Ordered strictly ascending by `cell_id` (then numeric/digest fields); duplicate `cell_id`
/// entries are refused so every clearance binds an unambiguous set of verified authority heads.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VerifiedHeadBinding {
    /// Authority cell identifier verified by `fmine doctor`.
    pub cell_id: String,
    /// Number of verified batches in the segment.
    pub record_count: u64,
    /// Verified SHA-256 chain head hash.
    pub head_hash: Digest32,
    /// Verified RFC 6962 MMR root.
    pub mmr_root: Digest32,
    /// SHA-256 digest of the complete verified segment bytes on disk.
    pub segment_file_sha256: Digest32,
}

impl VerifiedHeadBinding {
    /// Construct a [`VerifiedHeadBinding`].
    #[must_use]
    pub fn new(
        cell_id: impl Into<String>,
        record_count: u64,
        head_hash: Digest32,
        mmr_root: Digest32,
        segment_file_sha256: Digest32,
    ) -> Self {
        Self {
            cell_id: cell_id.into(),
            record_count,
            head_hash,
            mmr_root,
            segment_file_sha256,
        }
    }

    fn validate(&self) -> Result<(), CertError> {
        if self.cell_id.is_empty()
            || self.cell_id.len() > MAX_CERT_STR_BYTES
            || self.cell_id.trim() != self.cell_id
            || self.cell_id.chars().any(char::is_control)
        {
            return Err(CertError::InvalidField {
                field: "segment_head.cell_id",
                detail: format!(
                    "must be a trimmed non-control string of length 1..={MAX_CERT_STR_BYTES}"
                ),
            });
        }
        Ok(())
    }
}

/// Canonical `FMNE` + `CLRN` v1 recovery clearance emitted by `fmine doctor` (`NB-20.1`, plan §26.7).
///
/// Binds the exact verified authority segment heads (`segment_heads`) and durable obligation WAL
/// chain head (`obligation_head_digest`, `obligation_segment_count`, `obligation_event_count`) so
/// `fmined --clearance <path>` leaves `ReadOnlyAuditRequired` ONLY when live on-disk chains match
/// the verified state bit-for-bit. Carries permanent `INV-002` all-false authority flags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryClearance {
    /// Format version (`FMT_CLEARANCE_V1 == 1`).
    pub format_version: u16,
    /// Target `fmined` node identifier bound by this clearance.
    pub node_id: String,
    /// Tool/operator label that verified the chains (e.g. `"fmine doctor"`).
    pub issued_by: String,
    /// Strictly ascending unique-by-`cell_id` verified authority segment bindings.
    pub segment_heads: Vec<VerifiedHeadBinding>,
    /// BLAKE3 head digest of the verified durable obligation journal chain (all-zero when empty).
    pub obligation_head_digest: Digest32,
    /// Number of verified obligation WAL segments (`0` when no obligation store is present).
    pub obligation_segment_count: u32,
    /// Total verified obligation journal events across all segments.
    pub obligation_event_count: u64,
    /// Number of `Open` obligations observed during audit (`PO-BED-5` visibility).
    pub obligation_open_count: u64,
    /// `INV-002`: unconditionally `false`.
    pub reserve_disclosure_claim: bool,
    /// `INV-002`: unconditionally `false`.
    pub execution_authorized: bool,
    /// `INV-002`: unconditionally `false`.
    pub geotechnical_signoff: bool,
    /// `INV-002`: unconditionally `false`.
    pub regulatory_compliance_claim: bool,
    /// Self-verifying BLAKE3 digest of the canonical `CLRB` body.
    pub clearance_digest: Digest32,
}

impl RecoveryClearance {
    /// Build a canonical verified [`RecoveryClearance`], sorting `segment_heads` ascending and
    /// refusing duplicate `cell_id`s or invalid metadata.
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        node_id: impl Into<String>,
        issued_by: impl Into<String>,
        mut segment_heads: Vec<VerifiedHeadBinding>,
        obligation_head_digest: Digest32,
        obligation_segment_count: u32,
        obligation_event_count: u64,
        obligation_open_count: u64,
    ) -> Result<Self, CertError> {
        segment_heads.sort();
        let mut clearance = Self {
            format_version: FMT_CLEARANCE_V1,
            node_id: node_id.into(),
            issued_by: issued_by.into(),
            segment_heads,
            obligation_head_digest,
            obligation_segment_count,
            obligation_event_count,
            obligation_open_count,
            reserve_disclosure_claim: false,
            execution_authorized: false,
            geotechnical_signoff: false,
            regulatory_compliance_claim: false,
            clearance_digest: Digest32([0u8; 32]),
        };
        clearance.validate_fields()?;
        clearance.clearance_digest = clearance.compute_digest()?;
        Ok(clearance)
    }

    fn validate_fields(&self) -> Result<(), CertError> {
        if self.format_version != FMT_CLEARANCE_V1 {
            return Err(CertError::Codec(CodecError::UnsupportedVersion {
                actual: self.format_version,
                min_supported: FMT_CLEARANCE_V1,
                max_supported: FMT_CLEARANCE_V1,
            }));
        }
        if self.node_id.is_empty()
            || self.node_id.len() > MAX_CERT_STR_BYTES
            || self.node_id.trim() != self.node_id
            || self.node_id.chars().any(char::is_control)
        {
            return Err(CertError::InvalidField {
                field: "node_id",
                detail: format!(
                    "must be a trimmed non-control string of length 1..={MAX_CERT_STR_BYTES}"
                ),
            });
        }
        if self.issued_by.is_empty()
            || self.issued_by.len() > MAX_CERT_STR_BYTES
            || self.issued_by.trim() != self.issued_by
            || self.issued_by.chars().any(char::is_control)
        {
            return Err(CertError::InvalidField {
                field: "issued_by",
                detail: format!(
                    "must be a trimmed non-control string of length 1..={MAX_CERT_STR_BYTES}"
                ),
            });
        }
        if self.segment_heads.len() > MAX_CLEARANCE_SEGMENTS {
            return Err(CertError::Codec(CodecError::LengthOutOfBounds {
                len: self.segment_heads.len(),
                max: MAX_CLEARANCE_SEGMENTS,
            }));
        }
        for binding in &self.segment_heads {
            binding.validate()?;
        }
        if self
            .segment_heads
            .windows(2)
            .any(|w| w[0].cell_id >= w[1].cell_id)
        {
            return Err(CertError::NonCanonicalInputs);
        }
        if self.obligation_open_count > self.obligation_event_count {
            return Err(CertError::InvalidField {
                field: "obligation_open_count",
                detail: format!(
                    "open count {} exceeds total events {}",
                    self.obligation_open_count, self.obligation_event_count
                ),
            });
        }
        if self.obligation_segment_count == 0
            && (self.obligation_event_count != 0
                || self.obligation_head_digest != Digest32([0u8; 32]))
        {
            return Err(CertError::InvalidField {
                field: "obligation_segment_count",
                detail: "zero obligation segments require zero events and zero head digest"
                    .to_string(),
            });
        }
        if self.reserve_disclosure_claim
            || self.execution_authorized
            || self.geotechnical_signoff
            || self.regulatory_compliance_claim
        {
            return Err(CertError::InvalidField {
                field: "inv_002_flags",
                detail: "INV-002 forbids any authority flag from being true".to_string(),
            });
        }
        Ok(())
    }

    fn encode_body_fields(&self, enc: &mut Encoder) -> Result<(), CertError> {
        enc.try_put_str(&self.node_id)?;
        enc.try_put_str(&self.issued_by)?;
        enc.put_canonical_seq(&self.segment_heads, |e, b| {
            e.put_str(&b.cell_id);
            e.put_u64(b.record_count);
            e.put_fixed(b.head_hash.as_bytes());
            e.put_fixed(b.mmr_root.as_bytes());
            e.put_fixed(b.segment_file_sha256.as_bytes());
        })?;
        enc.put_fixed(self.obligation_head_digest.as_bytes());
        enc.put_u32(self.obligation_segment_count);
        enc.put_u64(self.obligation_event_count);
        enc.put_u64(self.obligation_open_count);
        // INV-002 flags bitmask: always 0x00 in every valid clearance.
        enc.put_u8(0);
        Ok(())
    }

    /// Recompute the canonical BLAKE3 digest over all clearance body fields.
    pub fn compute_digest(&self) -> Result<Digest32, CertError> {
        self.validate_fields()?;
        let mut enc = Encoder::new_frame(TAG_CLEARANCE_BODY, self.format_version);
        self.encode_body_fields(&mut enc)?;
        Ok(blake3_hash(&enc.finish()))
    }

    /// Verify field invariants, `INV-002` flags, canonical ordering, and exact BLAKE3 binding.
    pub fn verify(&self) -> Result<(), CertError> {
        let actual = self.compute_digest()?;
        if actual != self.clearance_digest {
            return Err(CertError::DigestMismatch {
                expected: self.clearance_digest,
                actual,
            });
        }
        Ok(())
    }

    /// Verify this clearance against a live node's identity, verified authority segment heads, and
    /// verified obligation WAL head before permitting exit from `ReadOnlyAuditRequired`.
    pub fn verify_against_heads(
        &self,
        expected_node_id: &str,
        live_segments: &[VerifiedHeadBinding],
        live_obligation_head: Digest32,
        live_obligation_segments: u32,
        live_obligation_events: u64,
    ) -> Result<(), CertError> {
        self.verify()?;
        if self.node_id != expected_node_id {
            return Err(CertError::InvalidField {
                field: "node_id",
                detail: format!(
                    "clearance node_id '{}' does not match live node '{}'",
                    self.node_id, expected_node_id
                ),
            });
        }
        let mut sorted_live = live_segments.to_vec();
        sorted_live.sort();
        if sorted_live.windows(2).any(|w| w[0].cell_id >= w[1].cell_id) {
            return Err(CertError::NonCanonicalInputs);
        }
        if self.segment_heads != sorted_live {
            return Err(CertError::InvalidField {
                field: "segment_heads",
                detail: format!(
                    "clearance binds {} segment(s) that do not match live verified segment heads ({} segment(s))",
                    self.segment_heads.len(),
                    sorted_live.len()
                ),
            });
        }
        if self.obligation_head_digest != live_obligation_head
            || self.obligation_segment_count != live_obligation_segments
            || self.obligation_event_count != live_obligation_events
        {
            return Err(CertError::InvalidField {
                field: "obligation_head_digest",
                detail: format!(
                    "clearance obligation binding (segs={}, events={}, head={}) does not match live store (segs={live_obligation_segments}, events={live_obligation_events}, head={live_obligation_head})",
                    self.obligation_segment_count,
                    self.obligation_event_count,
                    self.obligation_head_digest
                ),
            });
        }
        Ok(())
    }

    /// Encode this verified clearance into a canonical `FMNE` + `CLRN` v1 + CRC32C frame.
    pub fn to_bytes(&self) -> Result<Vec<u8>, CertError> {
        self.verify()?;
        let mut enc = Encoder::new_frame(TAG_CLEARANCE, self.format_version);
        self.encode_body_fields(&mut enc)?;
        enc.put_fixed(self.clearance_digest.as_bytes());
        Ok(enc.finish())
    }

    /// Decode and verify an `FMNE` + `CLRN` v1 frame with pre-allocation `Decoder::remaining()`
    /// OOM guards (`PO-PORT-1`, `NB-20.1`).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CertError> {
        let mut dec =
            Decoder::open_frame(bytes, TAG_CLEARANCE, FMT_CLEARANCE_V1, FMT_CLEARANCE_V1)?;
        let format_version = dec.version();
        let node_id = dec.get_str(MAX_CERT_STR_BYTES)?.to_string();
        let issued_by = dec.get_str(MAX_CERT_STR_BYTES)?.to_string();
        let seg_count = dec.get_u32()? as usize;
        if seg_count > MAX_CLEARANCE_SEGMENTS {
            return Err(CertError::Codec(CodecError::LengthOutOfBounds {
                len: seg_count,
                max: MAX_CLEARANCE_SEGMENTS,
            }));
        }
        // Pre-allocation OOM guard: refuse declared counts that cannot physically fit in remaining bytes.
        let min_needed = seg_count.saturating_mul(MIN_HEAD_BINDING_WIRE_BYTES);
        let remaining = dec.remaining();
        if min_needed > remaining {
            return Err(CertError::Codec(CodecError::UnexpectedEof {
                needed: min_needed,
                remaining,
            }));
        }
        let mut segment_heads: Vec<VerifiedHeadBinding> = Vec::with_capacity(seg_count);
        for _ in 0..seg_count {
            let cell_id = dec.get_str(MAX_CERT_STR_BYTES)?.to_string();
            let record_count = dec.get_u64()?;
            let head_hash = Digest32(dec.get_fixed::<32>()?);
            let mmr_root = Digest32(dec.get_fixed::<32>()?);
            let segment_file_sha256 = Digest32(dec.get_fixed::<32>()?);
            let item = VerifiedHeadBinding {
                cell_id,
                record_count,
                head_hash,
                mmr_root,
                segment_file_sha256,
            };
            if let Some(prev) = segment_heads.last()
                && prev.cell_id >= item.cell_id
            {
                return Err(CertError::NonCanonicalInputs);
            }
            segment_heads.push(item);
        }
        let obligation_head_digest = Digest32(dec.get_fixed::<32>()?);
        let obligation_segment_count = dec.get_u32()?;
        let obligation_event_count = dec.get_u64()?;
        let obligation_open_count = dec.get_u64()?;
        let flags = dec.get_u8()?;
        if flags != 0 {
            return Err(CertError::InvalidField {
                field: "inv_002_flags",
                detail: format!("INV-002 authority flags byte must be 0x00, got {flags:#04x}"),
            });
        }
        let clearance_digest = Digest32(dec.get_fixed::<32>()?);
        dec.finish()?;

        let clearance = Self {
            format_version,
            node_id,
            issued_by,
            segment_heads,
            obligation_head_digest,
            obligation_segment_count,
            obligation_event_count,
            obligation_open_count,
            reserve_disclosure_claim: false,
            execution_authorized: false,
            geotechnical_signoff: false,
            regulatory_compliance_claim: false,
            clearance_digest,
        };
        clearance.verify()?;
        Ok(clearance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anchor::FMT_ANCHOR_V1;
    use crate::hash::blake3_hash;

    fn sample_anchor() -> LedgerAnchor {
        LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: "CELL-PUBLIC(barrick)".to_string(),
            ledger_epoch: 1,
            commit_sequence: 7,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 2,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: blake3_hash(b"state-root-7"),
        }
    }

    #[test]
    fn test_fmt_cert_1_roundtrip_n_minus_1_and_tamper_refusal() {
        let inputs = vec![
            InputDigest::new("workbook", "barrick/2026Q2.xlsx", sha256(b"wb-q2")),
            InputDigest::new(
                "registry",
                "registries/sources/barrick.toml",
                sha256(b"reg"),
            ),
        ];
        let cert = Certificate::build(
            "public_assurance",
            "3274dc2",
            DeterminismClass::BitwisePortable,
            42,
            inputs,
            sha256(b"assurance-report-payload"),
            Some(sample_anchor()),
        )
        .expect("build cert");

        // Inputs were canonically sorted ascending by (role, locator, sha256).
        assert_eq!(cert.inputs[0].role, "registry");
        assert_eq!(cert.inputs[1].role, "workbook");

        // Roundtrip byte-for-byte.
        let bytes = cert.to_bytes().expect("encode v1");
        let decoded = Certificate::from_bytes(&bytes).expect("decode v1");
        assert_eq!(cert, decoded);
        assert_eq!(decoded.to_bytes().expect("re-encode"), bytes);

        // Single-bit flip in EVERY byte of the serialized frame must be refused.
        for pos in 0..bytes.len() {
            let mut tampered = bytes.clone();
            tampered[pos] ^= 0x01;
            assert!(
                Certificate::from_bytes(&tampered).is_err(),
                "bit flip at byte {pos} should have been refused"
            );
        }

        // Mutating an in-memory field invalidates self-verification.
        let mut mutated = cert.clone();
        mutated.seed_root = 43;
        assert!(matches!(
            mutated.verify(),
            Err(CertError::DigestMismatch { .. })
        ));

        // Duplicate inputs are refused at build time.
        let dup_err = Certificate::build(
            "public_assurance",
            "3274dc2",
            DeterminismClass::Exact,
            0,
            vec![
                InputDigest::new("registry", "a.toml", sha256(b"same")),
                InputDigest::new("registry", "a.toml", sha256(b"same")),
            ],
            sha256(b"out"),
            None,
        )
        .unwrap_err();
        assert_eq!(dup_err, CertError::NonCanonicalInputs);

        // N-1 reader compatibility: v0 frame without ledger_anchor round-trips cleanly.
        let mut v0 = Certificate {
            format_version: 0,
            subject_kind: "pit_solution".to_string(),
            code_revision: "3274dc2".to_string(),
            determinism_class: DeterminismClass::Exact,
            seed_root: 0,
            inputs: vec![InputDigest::new("upit", "pit.upit", sha256(b"pit"))],
            output_digest: sha256(b"pit-out"),
            ledger_anchor: None,
            certificate_digest: Digest32([0u8; 32]),
        };
        v0.certificate_digest = v0.compute_digest().expect("v0 digest");
        let v0_bytes = v0.to_bytes().expect("encode v0");
        let v0_decoded = Certificate::from_bytes(&v0_bytes).expect("decode v0");
        assert_eq!(v0, v0_decoded);
        assert_eq!(v0_decoded.format_version, 0);
        assert!(v0_decoded.ledger_anchor.is_none());

        // Regression: invalid embedded LedgerAnchor (unsupported version or empty cell_id)
        // must refuse at build time rather than producing undecodable bytes.
        let mut bad_anchor = sample_anchor();
        bad_anchor.format_version = 99;
        assert!(
            Certificate::build(
                "public_assurance",
                "3274dc2",
                DeterminismClass::Exact,
                0,
                vec![],
                sha256(b"out"),
                Some(bad_anchor),
            )
            .is_err()
        );
        let mut empty_cell_anchor = sample_anchor();
        empty_cell_anchor.cell_id.clear();
        assert!(
            Certificate::build(
                "public_assurance",
                "3274dc2",
                DeterminismClass::Exact,
                0,
                vec![],
                sha256(b"out"),
                Some(empty_cell_anchor),
            )
            .is_err()
        );
    }

    #[test]
    fn test_recovery_clearance_roundtrip_tamper_oom_and_head_binding() {
        let b1 = VerifiedHeadBinding::new(
            "CELL-SITE(lumwana)",
            4,
            sha256(b"head-lumwana"),
            blake3_hash(b"mmr-lumwana"),
            sha256(b"file-lumwana"),
        );
        let b2 = VerifiedHeadBinding::new(
            "CELL-FLOW(lumwana)",
            2,
            sha256(b"head-flow"),
            blake3_hash(b"mmr-flow"),
            sha256(b"file-flow"),
        );
        let ob_head = blake3_hash(b"ob-wal-chain-3-segs");
        let clearance = RecoveryClearance::build(
            "site-lumwana",
            "fmine doctor",
            vec![b1.clone(), b2.clone()],
            ob_head,
            3,
            12,
            1,
        )
        .expect("build clearance");

        // Canonical sort by cell_id.
        assert_eq!(clearance.segment_heads[0].cell_id, "CELL-FLOW(lumwana)");
        assert_eq!(clearance.segment_heads[1].cell_id, "CELL-SITE(lumwana)");
        assert!(!clearance.reserve_disclosure_claim);
        assert!(!clearance.execution_authorized);
        assert!(!clearance.geotechnical_signoff);
        assert!(!clearance.regulatory_compliance_claim);

        // Exact byte-for-byte round-trip.
        let bytes = clearance.to_bytes().expect("encode clearance");
        let decoded = RecoveryClearance::from_bytes(&bytes).expect("decode clearance");
        assert_eq!(clearance, decoded);
        assert_eq!(decoded.to_bytes().expect("re-encode"), bytes);

        // Single-bit flip in EVERY byte of the serialized frame must be refused.
        for pos in 0..bytes.len() {
            let mut tampered = bytes.clone();
            tampered[pos] ^= 0x01;
            assert!(
                RecoveryClearance::from_bytes(&tampered).is_err(),
                "bit flip at byte {pos} should have been refused"
            );
        }

        // Exact head verification passes regardless of caller slice order.
        clearance
            .verify_against_heads("site-lumwana", &[b1.clone(), b2.clone()], ob_head, 3, 12)
            .expect("exact head match passes");

        // Mismatched node_id, missing segment, altered head, or altered obligation head MUST fail.
        assert!(
            clearance
                .verify_against_heads("site-other", &[b1.clone(), b2.clone()], ob_head, 3, 12)
                .is_err()
        );
        assert!(
            clearance
                .verify_against_heads("site-lumwana", std::slice::from_ref(&b1), ob_head, 3, 12)
                .is_err()
        );
        let mut bad_b1 = b1.clone();
        bad_b1.head_hash = sha256(b"tampered-head");
        assert!(
            clearance
                .verify_against_heads("site-lumwana", &[bad_b1, b2.clone()], ob_head, 3, 12)
                .is_err()
        );
        assert!(
            clearance
                .verify_against_heads(
                    "site-lumwana",
                    &[b1.clone(), b2.clone()],
                    blake3_hash(b"other-ob-head"),
                    3,
                    12,
                )
                .is_err()
        );

        // Hostile OOM count (4096 segments declared in tiny frame) refused before allocation.
        let mut hostile = Encoder::new_frame(TAG_CLEARANCE, FMT_CLEARANCE_V1);
        hostile.put_str("site-lumwana");
        hostile.put_str("fmine doctor");
        hostile.put_u32(MAX_CLEARANCE_SEGMENTS as u32);
        let hostile_bytes = hostile.finish();
        assert!(matches!(
            RecoveryClearance::from_bytes(&hostile_bytes),
            Err(CertError::Codec(CodecError::UnexpectedEof { .. }))
        ));

        // Hostile non-zero INV-002 flag byte refused even with valid CRC32C.
        let mut bad_flags = Encoder::new_frame(TAG_CLEARANCE, FMT_CLEARANCE_V1);
        bad_flags.put_str("site-lumwana");
        bad_flags.put_str("fmine doctor");
        bad_flags.put_u32(0);
        bad_flags.put_fixed(&[0u8; 32]);
        bad_flags.put_u32(0);
        bad_flags.put_u64(0);
        bad_flags.put_u64(0);
        bad_flags.put_u8(0x01); // illegal INV-002 bit
        bad_flags.put_fixed(&[0u8; 32]);
        let bad_flags_bytes = bad_flags.finish();
        assert!(matches!(
            RecoveryClearance::from_bytes(&bad_flags_bytes),
            Err(CertError::InvalidField {
                field: "inv_002_flags",
                ..
            })
        ));

        // Duplicate cell_id refused at build time.
        let dup = RecoveryClearance::build(
            "site-lumwana",
            "fmine doctor",
            vec![b1.clone(), b1],
            Digest32([0u8; 32]),
            0,
            0,
            0,
        );
        assert_eq!(dup, Err(CertError::NonCanonicalInputs));
    }
}
