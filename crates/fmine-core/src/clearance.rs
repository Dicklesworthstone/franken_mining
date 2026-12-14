//! DESIGN (bd-87xv.1): `CLRN` v1 binds a recovery inspection to its exact segment inventory.
//! Determinism: BitwisePortable
//!
//! This is a checksum-protected inspection record, not a signature, permission or proof that the
//! files were inspected. The consumer must verify the live chains and supply their complete heads
//! to [`RecoveryClearance::verify_against_heads`] before using the record for recovery.

use core::fmt;

use crate::codec::{CodecError, Decoder, Encoder};
use crate::hash::{Digest32, blake3_hash};

pub const TAG_CLEARANCE: [u8; 4] = *b"CLRN";
pub const FMT_CLEARANCE_V1: u16 = 1;
pub const MAX_CLEARANCE_SEGMENTS: usize = 65_536;
pub const MAX_CLEARANCE_ID_BYTES: usize = 512;
const TAG_CLEARANCE_BODY: [u8; 4] = *b"CLRB";
const TAIL_BYTES: usize = 32 + 4 + 32;
const MIN_HEAD_BYTES: usize = 4 + 1 + 32;
const MAX_CLEARANCE_BYTES: usize =
    10 + 4 + MAX_CLEARANCE_SEGMENTS * (4 + MAX_CLEARANCE_ID_BYTES + 32) + TAIL_BYTES + 4;

/// One file in the complete inventory inspected for recovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoverySegmentHead {
    /// Canonical relative path, using `/`, with no empty, `.` or `..` components.
    pub segment_id: String,
    /// BLAKE3 of the exact verified file bytes, including a segment footer when present.
    /// This is distinct from the SHA-256 batch head carried by `FMT-SEG-1`.
    pub blake3_root: Digest32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClearanceError {
    Codec(CodecError),
    InvalidSegmentId,
    NonCanonicalHeads,
    AuthorityClaim,
    DigestMismatch {
        expected: Digest32,
        actual: Digest32,
    },
    SegmentHeadsMismatch,
    ObligationHeadMismatch {
        expected: Digest32,
        actual: Digest32,
    },
}

impl From<CodecError> for ClearanceError {
    fn from(value: CodecError) -> Self {
        Self::Codec(value)
    }
}

impl fmt::Display for ClearanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Codec(error) => write!(f, "recovery clearance codec: {error}"),
            Self::InvalidSegmentId => f.write_str("invalid recovery segment relative path"),
            Self::NonCanonicalHeads => {
                f.write_str("recovery segment identifiers must be strictly ascending and unique")
            }
            Self::AuthorityClaim => f.write_str("recovery clearance authority flags must be false"),
            Self::DigestMismatch { expected, actual } => write!(
                f,
                "recovery clearance digest {} differs from {}",
                expected.to_hex(),
                actual.to_hex()
            ),
            Self::SegmentHeadsMismatch => {
                f.write_str("recovery segment inventory or roots changed")
            }
            Self::ObligationHeadMismatch { expected, actual } => write!(
                f,
                "recovery obligation head {} differs from {}",
                expected.to_hex(),
                actual.to_hex()
            ),
        }
    }
}

impl std::error::Error for ClearanceError {}

/// Canonical `FMNE` + `CLRN` v1 record with a BLAKE3 body digest and CRC32C envelope.
///
/// All fields are private. The four `INV-002` flags are literal zero bytes on the wire and are
/// never settable. An empty segment inventory describes only an actually empty live inventory;
/// it is not a wildcard. The obligation head must still match exactly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryClearance {
    segment_heads: Vec<RecoverySegmentHead>,
    obligation_head: Digest32,
    clearance_digest: Digest32,
}

impl RecoveryClearance {
    /// Bind the caller's complete, verified inventory in strictly ascending identifier order.
    /// The obligation head is the verified journal's logical head, not a file-content hash.
    pub fn new(
        segment_heads: Vec<RecoverySegmentHead>,
        obligation_head: Digest32,
    ) -> Result<Self, ClearanceError> {
        validate_heads(&segment_heads)?;
        let mut clearance = Self {
            segment_heads,
            obligation_head,
            clearance_digest: Digest32([0; 32]),
        };
        clearance.clearance_digest = clearance.compute_digest()?;
        Ok(clearance)
    }

    #[must_use]
    pub fn segment_heads(&self) -> &[RecoverySegmentHead] {
        &self.segment_heads
    }

    #[must_use]
    pub const fn obligation_head(&self) -> Digest32 {
        self.obligation_head
    }

    #[must_use]
    pub const fn clearance_digest(&self) -> Digest32 {
        self.clearance_digest
    }

    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }

    fn encode_body(&self, enc: &mut Encoder) -> Result<(), ClearanceError> {
        validate_heads(&self.segment_heads)?;
        enc.put_u32(self.segment_heads.len() as u32);
        for head in &self.segment_heads {
            enc.try_put_bytes_bounded(head.segment_id.as_bytes(), MAX_CLEARANCE_ID_BYTES)?;
            enc.put_fixed(head.blake3_root.as_bytes());
        }
        enc.put_fixed(self.obligation_head.as_bytes());
        // INV-002 wire order: reserve, execution, geotechnical, regulatory.
        enc.put_fixed(&[0; 4]);
        Ok(())
    }

    fn compute_digest(&self) -> Result<Digest32, ClearanceError> {
        let mut enc = Encoder::new_frame(TAG_CLEARANCE_BODY, FMT_CLEARANCE_V1);
        self.encode_body(&mut enc)?;
        Ok(blake3_hash(&enc.finish()))
    }

    /// Check the body binding and exact complete live inventory, including the obligation head.
    /// The caller must verify these heads from the actual journal and segment chains first.
    pub fn verify_against_heads(
        &self,
        segment_heads: &[RecoverySegmentHead],
        obligation_head: Digest32,
    ) -> Result<(), ClearanceError> {
        self.verify_digest()?;
        validate_heads(segment_heads)?;
        if self.segment_heads != segment_heads {
            return Err(ClearanceError::SegmentHeadsMismatch);
        }
        if self.obligation_head != obligation_head {
            return Err(ClearanceError::ObligationHeadMismatch {
                expected: self.obligation_head,
                actual: obligation_head,
            });
        }
        Ok(())
    }

    fn verify_digest(&self) -> Result<(), ClearanceError> {
        let actual = self.compute_digest()?;
        if actual != self.clearance_digest {
            return Err(ClearanceError::DigestMismatch {
                expected: self.clearance_digest,
                actual,
            });
        }
        Ok(())
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, ClearanceError> {
        self.verify_digest()?;
        let mut enc = Encoder::new_frame(TAG_CLEARANCE, FMT_CLEARANCE_V1);
        self.encode_body(&mut enc)?;
        enc.put_fixed(self.clearance_digest.as_bytes());
        Ok(enc.finish())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ClearanceError> {
        if bytes.len() > MAX_CLEARANCE_BYTES {
            return Err(CodecError::LengthOutOfBounds {
                len: bytes.len(),
                max: MAX_CLEARANCE_BYTES,
            }
            .into());
        }
        let mut dec =
            Decoder::open_frame(bytes, TAG_CLEARANCE, FMT_CLEARANCE_V1, FMT_CLEARANCE_V1)?;
        let count = dec.get_u32()? as usize;
        if dec.remaining() < TAIL_BYTES {
            return Err(CodecError::UnexpectedEof {
                needed: TAIL_BYTES,
                remaining: dec.remaining(),
            }
            .into());
        }
        // A nonempty identifier, its length, and its digest must already fit in the frame.
        // Reject a hostile count before allocating, independently of the nominal item cap.
        let max = MAX_CLEARANCE_SEGMENTS.min((dec.remaining() - TAIL_BYTES) / MIN_HEAD_BYTES);
        if count > max {
            return Err(CodecError::LengthOutOfBounds { len: count, max }.into());
        }
        let mut segment_heads = Vec::with_capacity(count);
        for _ in 0..count {
            let segment_id = dec.get_str(MAX_CLEARANCE_ID_BYTES)?.to_string();
            let blake3_root = Digest32(dec.get_fixed::<32>()?);
            segment_heads.push(RecoverySegmentHead {
                segment_id,
                blake3_root,
            });
        }
        validate_heads(&segment_heads)?;
        let obligation_head = Digest32(dec.get_fixed::<32>()?);
        if dec.get_fixed::<4>()? != [0; 4] {
            return Err(ClearanceError::AuthorityClaim);
        }
        let clearance_digest = Digest32(dec.get_fixed::<32>()?);
        dec.finish()?;
        let clearance = Self {
            segment_heads,
            obligation_head,
            clearance_digest,
        };
        clearance.verify_digest()?;
        Ok(clearance)
    }
}

fn validate_heads(heads: &[RecoverySegmentHead]) -> Result<(), ClearanceError> {
    if heads.len() > MAX_CLEARANCE_SEGMENTS {
        return Err(CodecError::LengthOutOfBounds {
            len: heads.len(),
            max: MAX_CLEARANCE_SEGMENTS,
        }
        .into());
    }
    for head in heads {
        let id = &head.segment_id;
        if id.len() > MAX_CLEARANCE_ID_BYTES
            || id.chars().any(|c| c.is_control() || c == '\\' || c == ':')
            || id.split('/').any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(ClearanceError::InvalidSegmentId);
        }
    }
    if heads.windows(2).any(|w| w[0].segment_id >= w[1].segment_id) {
        return Err(ClearanceError::NonCanonicalHeads);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::crc32c;

    fn heads() -> Vec<RecoverySegmentHead> {
        vec![
            RecoverySegmentHead {
                segment_id: "segments/a.seg".to_string(),
                blake3_root: blake3_hash(b"verified segment a"),
            },
            RecoverySegmentHead {
                segment_id: "segments/b.seg".to_string(),
                blake3_root: blake3_hash(b"verified segment b"),
            },
        ]
    }

    fn recheck_crc(bytes: &mut [u8]) {
        let end = bytes.len() - 4;
        let crc = crc32c(&bytes[..end]);
        bytes[end..].copy_from_slice(&crc.to_le_bytes());
    }

    fn unchecked_inventory_frame(heads: &[RecoverySegmentHead]) -> Vec<u8> {
        let mut enc = Encoder::new_frame(TAG_CLEARANCE, FMT_CLEARANCE_V1);
        enc.put_u32(heads.len() as u32);
        for head in heads {
            enc.put_str(&head.segment_id);
            enc.put_fixed(head.blake3_root.as_bytes());
        }
        enc.put_fixed(&[0; TAIL_BYTES]);
        enc.finish()
    }

    #[test]
    fn canonical_roundtrip_preserves_exact_inventory_and_false_flags() {
        let journal = blake3_hash(b"logical obligation head");
        let clearance = RecoveryClearance::new(heads(), journal).unwrap();
        let bytes = clearance.to_bytes().unwrap();
        let restored = RecoveryClearance::from_bytes(&bytes).unwrap();
        assert_eq!(restored, clearance);
        assert_eq!(restored.to_bytes().unwrap(), bytes);
        assert_eq!(restored.segment_heads(), heads());
        assert_eq!(restored.obligation_head(), journal);
        assert!(!restored.reserve_disclosure_claim());
        assert!(!restored.execution_authorized());
        assert!(!restored.geotechnical_signoff());
        assert!(!restored.regulatory_compliance_claim());
        restored.verify_against_heads(&heads(), journal).unwrap();
    }

    #[test]
    fn missing_extra_renamed_changed_and_stale_heads_are_refused() {
        let journal = Digest32([7; 32]);
        let clearance = RecoveryClearance::new(heads(), journal).unwrap();
        let mut extra = heads();
        extra.push(RecoverySegmentHead {
            segment_id: "segments/c.seg".to_string(),
            blake3_root: Digest32([9; 32]),
        });
        let mut renamed = heads();
        renamed[0].segment_id = "segments/aa.seg".to_string();
        let mut changed = heads();
        changed[0].blake3_root = Digest32([9; 32]);
        for inventory in [heads()[..1].to_vec(), extra, renamed, changed] {
            assert_eq!(
                clearance.verify_against_heads(&inventory, journal),
                Err(ClearanceError::SegmentHeadsMismatch)
            );
        }
        assert!(matches!(
            clearance.verify_against_heads(&heads(), Digest32([8; 32])),
            Err(ClearanceError::ObligationHeadMismatch { .. })
        ));
        let empty = RecoveryClearance::new(Vec::new(), journal).unwrap();
        empty.verify_against_heads(&[], journal).unwrap();
        assert_eq!(
            empty.verify_against_heads(&heads(), journal),
            Err(ClearanceError::SegmentHeadsMismatch)
        );
        assert_eq!(
            RecoveryClearance::from_bytes(&empty.to_bytes().unwrap()).unwrap(),
            empty
        );
    }

    #[test]
    fn duplicate_disordered_and_nonrelative_identifiers_are_refused() {
        let journal = Digest32([0; 32]);
        let mut duplicate = heads();
        duplicate[1].segment_id = duplicate[0].segment_id.clone();
        let mut reverse = heads();
        reverse.reverse();
        for inventory in [duplicate, reverse] {
            assert_eq!(
                RecoveryClearance::from_bytes(&unchecked_inventory_frame(&inventory)),
                Err(ClearanceError::NonCanonicalHeads)
            );
            assert_eq!(
                RecoveryClearance::new(inventory, journal),
                Err(ClearanceError::NonCanonicalHeads)
            );
        }
        for id in [
            "", "/a", "../a", "a/..", "a/./b", "a//b", "a/", "C:/a", "a\\b", "a\0b",
        ] {
            let mut invalid = heads();
            invalid[0].segment_id = id.to_string();
            assert_eq!(
                RecoveryClearance::from_bytes(&unchecked_inventory_frame(&invalid)),
                Err(ClearanceError::InvalidSegmentId),
                "{id:?}"
            );
            assert_eq!(
                RecoveryClearance::new(invalid, journal),
                Err(ClearanceError::InvalidSegmentId),
                "{id:?}"
            );
        }
    }

    #[test]
    fn hostile_count_is_refused_before_inventory_allocation() {
        let empty = RecoveryClearance::new(Vec::new(), Digest32([0; 32])).unwrap();
        for count in [1u32, MAX_CLEARANCE_SEGMENTS as u32, u32::MAX] {
            let mut bytes = empty.to_bytes().unwrap();
            bytes[10..14].copy_from_slice(&count.to_le_bytes());
            recheck_crc(&mut bytes);
            assert_eq!(
                RecoveryClearance::from_bytes(&bytes),
                Err(ClearanceError::Codec(CodecError::LengthOutOfBounds {
                    len: count as usize,
                    max: 0,
                }))
            );
        }
    }

    #[test]
    fn truncation_crc_digest_and_authority_tampering_are_refused() {
        let clearance = RecoveryClearance::new(heads(), Digest32([7; 32])).unwrap();
        let bytes = clearance.to_bytes().unwrap();
        for end in 0..bytes.len() {
            assert!(RecoveryClearance::from_bytes(&bytes[..end]).is_err());
        }
        let mut corrupted = bytes.clone();
        corrupted[24] ^= 1;
        assert!(matches!(
            RecoveryClearance::from_bytes(&corrupted),
            Err(ClearanceError::Codec(CodecError::CrcMismatch { .. }))
        ));
        let first_id_start = 10 + 4 + 4;
        let first_root_start = first_id_start + heads()[0].segment_id.len();
        let journal_start = bytes.len() - 4 - TAIL_BYTES;
        let digest_start = bytes.len() - 4 - 32;
        // Each semantic field is bound even when an editor repairs the envelope checksum.
        for offset in [
            first_id_start,
            first_root_start,
            journal_start,
            digest_start,
        ] {
            let mut rebound_crc = bytes.clone();
            rebound_crc[offset] ^= 1;
            recheck_crc(&mut rebound_crc);
            assert!(matches!(
                RecoveryClearance::from_bytes(&rebound_crc),
                Err(ClearanceError::DigestMismatch { .. })
            ));
        }
        for flag in 0..4 {
            let mut elevated = bytes.clone();
            let flags_start = elevated.len() - 4 - 32 - 4;
            elevated[flags_start + flag] = 1;
            recheck_crc(&mut elevated);
            assert_eq!(
                RecoveryClearance::from_bytes(&elevated),
                Err(ClearanceError::AuthorityClaim)
            );
        }
    }
}
