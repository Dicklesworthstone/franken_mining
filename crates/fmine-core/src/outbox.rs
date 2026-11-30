//! Signed FA-mode Original intent record framing (BD-216).
//! Determinism: BitwisePortable

use crate::codec::{CodecError, Decoder, Encoder};

const TAG: [u8; 4] = *b"FOUT";
const VERSION: u16 = 1;
const MAX_LABEL: usize = 128;
const MAX_KEY: usize = 64;
const MAX_INTENT: usize = 1 << 20;
pub const MAX_FA_OUTBOX_BYTES: usize = MAX_INTENT + 1024;

/// Wrap a canonical FOUT frame with its detached Ed25519 signature.
#[must_use]
pub fn signed_fa_outbox_bytes(signature: &[u8; 64], frame: &[u8]) -> Vec<u8> {
    [signature.as_slice(), frame].concat()
}

/// Borrow the signature and exact signed frame for independent verification.
#[must_use]
pub fn split_signed_fa_outbox(bytes: &[u8]) -> Option<(&[u8; 64], &[u8])> {
    bytes.split_first_chunk()
}

/// Borrowed FA-mode Original intent. The signature covers this entire frame.
#[derive(Debug)]
pub struct FaOutboxIntent<'a> {
    pub book: &'a str,
    pub site: &'a str,
    pub legal_entity: &'a str,
    pub period: &'a str,
    pub key: &'a str,
    pub date: &'a str,
    pub native_book: [u8; 16],
    pub workpaper_digest: [u8; 32],
    pub json: &'a str,
}

impl<'a> FaOutboxIntent<'a> {
    pub fn encode(&self) -> Result<Vec<u8>, CodecError> {
        let mut encoder = Encoder::new_frame(TAG, VERSION);
        for (field, max) in [
            (self.book, MAX_LABEL),
            (self.site, MAX_LABEL),
            (self.legal_entity, MAX_LABEL),
            (self.period, MAX_LABEL),
            (self.key, MAX_KEY),
            (self.date, MAX_LABEL),
            (self.json, MAX_INTENT),
        ] {
            if field.len() > max {
                return Err(CodecError::LengthOutOfBounds {
                    len: field.len(),
                    max,
                });
            }
            encoder.put_str(field);
        }
        encoder.put_fixed(&self.native_book);
        encoder.put_fixed(&self.workpaper_digest);
        Ok(encoder.finish())
    }

    pub fn decode(bytes: &'a [u8]) -> Result<Self, CodecError> {
        let mut decoder = Decoder::open_frame(bytes, TAG, VERSION, VERSION)?;
        let record = Self {
            book: decoder.get_str(MAX_LABEL)?,
            site: decoder.get_str(MAX_LABEL)?,
            legal_entity: decoder.get_str(MAX_LABEL)?,
            period: decoder.get_str(MAX_LABEL)?,
            key: decoder.get_str(MAX_KEY)?,
            date: decoder.get_str(MAX_LABEL)?,
            json: decoder.get_str(MAX_INTENT)?,
            native_book: decoder.get_fixed()?,
            workpaper_digest: decoder.get_fixed()?,
        };
        decoder.finish()?;
        Ok(record)
    }
}
