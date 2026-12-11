//! DESIGN (bd-87xv.1): runtime-independent durable obligation events (`OBEV`).
//! Determinism: BitwisePortable
//!
//! Versions 1 and 2 share the existing little-endian `FMNE` envelope and CRC32C. The three
//! original event kinds keep their exact v1 bytes; only `Indeterminate` uses v2. Names are wire
//! strings, so this S0 codec has no dependency on runtime region or obligation types. Decoding
//! borrows bounded strings from the verified frame and never allocates from an advertised length.

use core::fmt;

use crate::codec::{CodecError, Decoder, Encoder, MAX_FRAME_BYTES};

pub const TAG_OBLIGATION_EVENT: [u8; 4] = *b"OBEV";
pub const FMT_OBLIGATION_EVENT_V1: u16 = 1;
pub const FMT_OBLIGATION_EVENT_V2: u16 = 2;
pub const MAX_OBLIGATION_EVENT_BYTES: usize = MAX_FRAME_BYTES;

/// Borrowed wire fields. The consumer validates the named family, region and lifecycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObligationEvent<'a> {
    Opened {
        obligation_id: &'a str,
        kind_code: &'a str,
        owner_region: &'a str,
        at_ns: i64,
    },
    Resolved {
        obligation_id: &'a str,
        at_ns: i64,
        note: &'a str,
    },
    Aborted {
        obligation_id: &'a str,
        at_ns: i64,
        reason: &'a str,
    },
    /// The effect may have happened. Its obligation remains reserved until reconciliation.
    Indeterminate {
        obligation_id: &'a str,
        at_ns: i64,
        reason: &'a str,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObligationEventError {
    Codec(CodecError),
    /// Each event has one canonical schema version; v1 cannot represent uncertainty.
    InvalidEvent {
        version: u16,
        tag: u8,
    },
}

impl From<CodecError> for ObligationEventError {
    fn from(value: CodecError) -> Self {
        Self::Codec(value)
    }
}

impl fmt::Display for ObligationEventError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Codec(error) => write!(f, "obligation event codec: {error}"),
            Self::InvalidEvent { version, tag } => {
                write!(
                    f,
                    "event tag {tag} is not canonical in OBEV version {version}"
                )
            }
        }
    }
}

impl std::error::Error for ObligationEventError {}

impl<'a> ObligationEvent<'a> {
    #[must_use]
    pub const fn version(&self) -> u16 {
        match self {
            Self::Indeterminate { .. } => FMT_OBLIGATION_EVENT_V2,
            _ => FMT_OBLIGATION_EVENT_V1,
        }
    }

    /// Encode without changing any legacy v1 event. Reject the complete size before allocating.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ObligationEventError> {
        let lengths: &[usize] = match self {
            Self::Opened {
                obligation_id,
                kind_code,
                owner_region,
                ..
            } => &[obligation_id.len(), kind_code.len(), owner_region.len()],
            Self::Resolved {
                obligation_id,
                note,
                ..
            } => &[obligation_id.len(), note.len()],
            Self::Aborted {
                obligation_id,
                reason,
                ..
            }
            | Self::Indeterminate {
                obligation_id,
                reason,
                ..
            } => &[obligation_id.len(), reason.len()],
        };
        checked_frame_size(lengths)?;
        let mut enc = Encoder::new_frame(TAG_OBLIGATION_EVENT, self.version());
        match self {
            Self::Opened {
                obligation_id,
                kind_code,
                owner_region,
                at_ns,
            } => {
                enc.put_u8(1);
                enc.try_put_str(obligation_id)?;
                enc.try_put_str(kind_code)?;
                enc.try_put_str(owner_region)?;
                enc.put_i64(*at_ns);
            }
            Self::Resolved {
                obligation_id,
                at_ns,
                note,
            } => {
                enc.put_u8(2);
                encode_end(&mut enc, obligation_id, *at_ns, note)?;
            }
            Self::Aborted {
                obligation_id,
                at_ns,
                reason,
            } => {
                enc.put_u8(3);
                encode_end(&mut enc, obligation_id, *at_ns, reason)?;
            }
            Self::Indeterminate {
                obligation_id,
                at_ns,
                reason,
            } => {
                enc.put_u8(4);
                encode_end(&mut enc, obligation_id, *at_ns, reason)?;
            }
        }
        Ok(enc.finish())
    }

    /// Borrow strings only after the frame, checksum and advertised lengths have verified.
    pub fn from_bytes(bytes: &'a [u8]) -> Result<Self, ObligationEventError> {
        if bytes.len() > MAX_OBLIGATION_EVENT_BYTES {
            return Err(CodecError::LengthOutOfBounds {
                len: bytes.len(),
                max: MAX_OBLIGATION_EVENT_BYTES,
            }
            .into());
        }
        let mut dec = Decoder::open_frame(
            bytes,
            TAG_OBLIGATION_EVENT,
            FMT_OBLIGATION_EVENT_V1,
            FMT_OBLIGATION_EVENT_V2,
        )?;
        let version = dec.version();
        let tag = dec.get_u8()?;
        let event = match (version, tag) {
            (FMT_OBLIGATION_EVENT_V1, 1) => Self::Opened {
                obligation_id: dec.get_str(MAX_OBLIGATION_EVENT_BYTES)?,
                kind_code: dec.get_str(MAX_OBLIGATION_EVENT_BYTES)?,
                owner_region: dec.get_str(MAX_OBLIGATION_EVENT_BYTES)?,
                at_ns: dec.get_i64()?,
            },
            (FMT_OBLIGATION_EVENT_V1, 2 | 3) | (FMT_OBLIGATION_EVENT_V2, 4) => {
                let obligation_id = dec.get_str(MAX_OBLIGATION_EVENT_BYTES)?;
                let at_ns = dec.get_i64()?;
                let words = dec.get_str(MAX_OBLIGATION_EVENT_BYTES)?;
                match tag {
                    2 => Self::Resolved {
                        obligation_id,
                        at_ns,
                        note: words,
                    },
                    3 => Self::Aborted {
                        obligation_id,
                        at_ns,
                        reason: words,
                    },
                    _ => Self::Indeterminate {
                        obligation_id,
                        at_ns,
                        reason: words,
                    },
                }
            }
            _ => return Err(ObligationEventError::InvalidEvent { version, tag }),
        };
        dec.finish()?;
        Ok(event)
    }
}

fn checked_frame_size(lengths: &[usize]) -> Result<usize, CodecError> {
    // FMNE/tag/version/CRC (14), event tag (1), timestamp (8), then each u32 string length.
    let size = lengths.iter().try_fold(23usize, |size, len| {
        size.checked_add(4).and_then(|size| size.checked_add(*len))
    });
    match size {
        Some(size) if size <= MAX_OBLIGATION_EVENT_BYTES => Ok(size),
        _ => Err(CodecError::LengthOutOfBounds {
            len: size.unwrap_or(usize::MAX),
            max: MAX_OBLIGATION_EVENT_BYTES,
        }),
    }
}

fn encode_end(
    enc: &mut Encoder,
    obligation_id: &str,
    at_ns: i64,
    words: &str,
) -> Result<(), CodecError> {
    enc.try_put_str(obligation_id)?;
    enc.put_i64(at_ns);
    enc.try_put_str(words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::crc32c;

    fn events() -> [ObligationEvent<'static>; 4] {
        [
            ObligationEvent::Opened {
                obligation_id: "ob-1",
                kind_code: "OB-SEAL",
                owner_region: "ObjectStore",
                at_ns: -5,
            },
            ObligationEvent::Resolved {
                obligation_id: "ob-1",
                at_ns: 10,
                note: "published",
            },
            ObligationEvent::Aborted {
                obligation_id: "ob-2",
                at_ns: 15,
                reason: "refused",
            },
            ObligationEvent::Indeterminate {
                obligation_id: "ob-3",
                at_ns: 20,
                reason: "uncertain \u{00b5}g receipt",
            },
        ]
    }

    fn recheck_crc(bytes: &mut [u8]) {
        let tail = bytes.len() - 4;
        let crc = crc32c(&bytes[..tail]);
        bytes[tail..].copy_from_slice(&crc.to_le_bytes());
    }

    #[test]
    fn legacy_v1_layout_is_unchanged_and_indeterminate_is_v2() {
        // The pre-v2 runtime writer at ecde753 emitted these exact v1 field sequences.
        let mut opened = Encoder::new_frame(*b"OBEV", 1);
        opened.put_u8(1);
        opened.put_str("ob-1");
        opened.put_str("OB-SEAL");
        opened.put_str("ObjectStore");
        opened.put_i64(-5);
        let mut resolved = Encoder::new_frame(*b"OBEV", 1);
        resolved.put_u8(2);
        resolved.put_str("ob-1");
        resolved.put_i64(10);
        resolved.put_str("published");
        let mut aborted = Encoder::new_frame(*b"OBEV", 1);
        aborted.put_u8(3);
        aborted.put_str("ob-2");
        aborted.put_i64(15);
        aborted.put_str("refused");
        for (event, legacy) in
            events()
                .into_iter()
                .zip([opened.finish(), resolved.finish(), aborted.finish()])
        {
            assert_eq!(event.to_bytes().unwrap(), legacy);
            assert_eq!(ObligationEvent::from_bytes(&legacy).unwrap(), event);
        }
        for event in events() {
            let bytes = event.to_bytes().unwrap();
            let decoded = ObligationEvent::from_bytes(&bytes).unwrap();
            assert_eq!(decoded, event);
            assert_eq!(decoded.to_bytes().unwrap(), bytes);
        }
        assert_eq!(events()[3].version(), FMT_OBLIGATION_EVENT_V2);
    }

    #[test]
    fn malformed_lengths_versions_tags_and_utf8_refuse() {
        let valid = events()[3].to_bytes().unwrap();
        let mut count = valid.clone();
        count[11..15].copy_from_slice(&u32::MAX.to_le_bytes());
        recheck_crc(&mut count);
        assert!(matches!(
            ObligationEvent::from_bytes(&count),
            Err(ObligationEventError::Codec(
                CodecError::LengthOutOfBounds { .. }
            ))
        ));
        let mut invalid_utf8 = valid.clone();
        invalid_utf8[15] = 0xff;
        recheck_crc(&mut invalid_utf8);
        assert_eq!(
            ObligationEvent::from_bytes(&invalid_utf8),
            Err(ObligationEventError::Codec(CodecError::InvalidUtf8))
        );
        for (version, tag) in [(1u16, 4u8), (2, 1), (2, 2), (2, 3), (2, 255)] {
            let mut wrong = valid.clone();
            wrong[8..10].copy_from_slice(&version.to_le_bytes());
            wrong[10] = tag;
            recheck_crc(&mut wrong);
            assert_eq!(
                ObligationEvent::from_bytes(&wrong),
                Err(ObligationEventError::InvalidEvent { version, tag })
            );
        }
        assert!(checked_frame_size(&[usize::MAX]).is_err());
        assert!(checked_frame_size(&[MAX_OBLIGATION_EVENT_BYTES]).is_err());
    }

    #[test]
    fn truncation_crc_and_trailing_bytes_refuse() {
        for event in events() {
            let bytes = event.to_bytes().unwrap();
            for end in 0..bytes.len() {
                assert!(ObligationEvent::from_bytes(&bytes[..end]).is_err());
            }
            let mut altered = bytes.clone();
            altered[15] ^= 1;
            assert!(matches!(
                ObligationEvent::from_bytes(&altered),
                Err(ObligationEventError::Codec(CodecError::CrcMismatch { .. }))
            ));
            let mut trailing = bytes.clone();
            trailing.insert(trailing.len() - 4, 0);
            recheck_crc(&mut trailing);
            assert_eq!(
                ObligationEvent::from_bytes(&trailing),
                Err(ObligationEventError::Codec(CodecError::TrailingBytes(1)))
            );
        }
    }
}
