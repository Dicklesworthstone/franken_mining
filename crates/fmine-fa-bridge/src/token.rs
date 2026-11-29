//! Deterministic 12-character ERP origin tokens and collision-refusing registry
//! (`ADR-ERP-MIRROR-01`, `bd-l7mc.2`).
//!
//! Formula (`DESIGN`):
//! `"FM"` followed by the first 10 RFC 4648 base32 characters (`A-Z`, `2-7`; 50 bits) of
//! `BLAKE3("fmine:erp-origin:v1" || idempotency_key || workpaper_digest)`.
//! Concatenation is unambiguous because the domain prefix is fixed (19 bytes) and
//! `workpaper_digest` is a fixed 32 bytes at the end.
//!
//! Determinism: Exact

use std::collections::BTreeMap;
use std::fmt;

use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};

/// Fixed domain-separation prefix for ERP origin tokens.
pub const ORIGIN_TOKEN_DOMAIN: &[u8] = b"fmine:erp-origin:v1";

/// Exact ASCII length of an origin token (`"FM"` + 10 RFC 4648 base32 chars = 50 bits).
pub const ORIGIN_TOKEN_LEN: usize = 12;

const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Deterministic 12-character origin token (`"FM"` + 10 RFC 4648 base32 characters).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Token(String);

impl Token {
    /// Parses and validates an existing 12-character `"FM[A-Z2-7]{10}"` token string.
    pub fn parse(raw: &str) -> Result<Self, Refusal> {
        let trimmed = raw.trim();
        let bytes = trimmed.as_bytes();
        if bytes.len() != ORIGIN_TOKEN_LEN || !bytes.starts_with(b"FM") {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "origin token '{trimmed}' must be {ORIGIN_TOKEN_LEN} chars starting with 'FM'"
                ),
            ));
        }
        if !bytes[2..].iter().all(|b| BASE32_ALPHABET.contains(b)) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "origin token '{trimmed}' contains characters outside RFC 4648 base32 (A-Z, 2-7)"
                ),
            ));
        }
        Ok(Self(trimmed.to_string()))
    }

    /// Returns the canonical 12-character ASCII token string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Immutable Workpaper identity bound to an issued [`Token`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenBinding {
    pub book_id: String,
    pub idempotency_key: String,
    pub workpaper_digest: [u8; 32],
}

/// Site-specific SAP extract column and reserved FM document type declaration (`bd-l7mc.2`).
///
/// Which SAP fields survive into a pilot extract, and their lengths, is OPEN until verified
/// against sample extracts; this profile binds them explicitly per site rather than hard-coding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteExtractProfile {
    /// Name of the SAP extract column that carries the 12-character origin token (e.g. `"XBLNR"`).
    pub token_column: String,
    /// Reserved SAP document type assigned to FrankenMining-prepared entries (e.g. `"ZFM"`).
    pub fm_doc_type: String,
}

impl SiteExtractProfile {
    /// Constructs a validated [`SiteExtractProfile`], refusing blank field names.
    pub fn new(
        token_column: impl Into<String>,
        fm_doc_type: impl Into<String>,
    ) -> Result<Self, Refusal> {
        let token_column = token_column.into();
        let fm_doc_type = fm_doc_type.into();
        if token_column.trim().is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "site extract profile token_column must not be empty",
            ));
        }
        if fm_doc_type.trim().is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "site extract profile fm_doc_type must not be empty",
            ));
        }
        Ok(Self {
            token_column,
            fm_doc_type,
        })
    }
}

/// Ordered registry of issued origin tokens that refuses collisions at issue time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenRegistry {
    by_token: BTreeMap<Token, TokenBinding>,
}

impl TokenRegistry {
    /// Creates an empty [`TokenRegistry`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the binding registered for `token`, if any.
    #[must_use]
    pub fn lookup(&self, token: &Token) -> Option<&TokenBinding> {
        self.by_token.get(token)
    }

    /// Returns the number of issued tokens held in this registry.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_token.len()
    }

    /// Returns `true` if no tokens have been issued yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_token.is_empty()
    }

    /// Registers a pre-existing `(token, binding)` entry (for ledger replay or collision tests),
    /// refusing if `token` is already bound to a different [`TokenBinding`].
    pub fn register_existing(
        &mut self,
        token: Token,
        binding: TokenBinding,
    ) -> Result<(), Refusal> {
        if let Some(existing) = self.by_token.get(&token) {
            if existing != &binding {
                return Err(collision_refusal(&token, existing, &binding));
            }
            return Ok(());
        }
        self.by_token.insert(token, binding);
        Ok(())
    }
}

/// Derives the deterministic 12-character origin token for `(idempotency_key, workpaper_digest)`.
#[must_use]
pub fn derive_token(idempotency_key: &str, workpaper_digest: &[u8; 32]) -> Token {
    let mut preimage = Vec::with_capacity(
        ORIGIN_TOKEN_DOMAIN.len() + idempotency_key.len() + workpaper_digest.len(),
    );
    preimage.extend_from_slice(ORIGIN_TOKEN_DOMAIN);
    preimage.extend_from_slice(idempotency_key.as_bytes());
    preimage.extend_from_slice(workpaper_digest);
    let digest = blake3_hash(&preimage).0;

    let mut out = String::with_capacity(ORIGIN_TOKEN_LEN);
    out.push_str("FM");
    for idx in first_ten_base32_indices(&digest) {
        out.push(char::from(BASE32_ALPHABET[usize::from(idx)]));
    }
    Token(out)
}

/// Derives and records an origin token in `registry`, refusing any collision with a different
/// `(book_id, idempotency_key, workpaper_digest)` already registered under the same token.
pub fn issue_token(
    book_id: &str,
    idempotency_key: &str,
    workpaper_digest: [u8; 32],
    registry: &mut TokenRegistry,
) -> Result<Token, Refusal> {
    if book_id.trim().is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "book_id must not be empty when issuing an origin token",
        ));
    }
    if idempotency_key.trim().is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "idempotency_key must not be empty when issuing an origin token",
        ));
    }

    let token = derive_token(idempotency_key, &workpaper_digest);
    let binding = TokenBinding {
        book_id: book_id.to_string(),
        idempotency_key: idempotency_key.to_string(),
        workpaper_digest,
    };

    if let Some(existing) = registry.by_token.get(&token) {
        if existing != &binding {
            return Err(collision_refusal(&token, existing, &binding));
        }
        return Ok(token);
    }

    registry.by_token.insert(token.clone(), binding);
    Ok(token)
}

fn collision_refusal(token: &Token, existing: &TokenBinding, incoming: &TokenBinding) -> Refusal {
    Refusal::new(
        RefusalCode::NonIdentifiableAttribution104,
        format!(
            "origin token collision at issue for '{token}': already bound to (book='{}', key='{}'), \
             cannot rebind to (book='{}', key='{}')",
            existing.book_id, existing.idempotency_key, incoming.book_id, incoming.idempotency_key
        ),
    )
}

/// Encodes the top 50 bits of `digest[0..7]` into 10 5-bit RFC 4648 base32 indices (MSB first).
fn first_ten_base32_indices(digest: &[u8; 32]) -> [u8; 10] {
    let b0 = digest[0];
    let b1 = digest[1];
    let b2 = digest[2];
    let b3 = digest[3];
    let b4 = digest[4];
    let b5 = digest[5];
    let b6 = digest[6];

    [
        (b0 >> 3) & 0x1F,
        ((b0 << 2) | (b1 >> 6)) & 0x1F,
        (b1 >> 1) & 0x1F,
        ((b1 << 4) | (b2 >> 4)) & 0x1F,
        ((b2 << 1) | (b3 >> 7)) & 0x1F,
        (b3 >> 2) & 0x1F,
        ((b3 << 3) | (b4 >> 5)) & 0x1F,
        b4 & 0x1F,
        (b5 >> 3) & 0x1F,
        ((b5 << 2) | (b6 >> 6)) & 0x1F,
    ]
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn test_token_deterministic() {
        let mut reg_a = TokenRegistry::new();
        let mut reg_b = TokenRegistry::new();
        let key = "fmine1:BK-SYN-USD-IFRS:nrv:SYN:ore:2027-P03:g0";
        let digest = [0x42; 32];

        let t1 = issue_token("BK-SYN-USD-IFRS", key, digest, &mut reg_a).expect("issue t1");
        let t2 = issue_token("BK-SYN-USD-IFRS", key, digest, &mut reg_b).expect("issue t2");
        let t3 = issue_token("BK-SYN-USD-IFRS", key, digest, &mut reg_a)
            .expect("idempotent re-issue of identical binding");

        assert_eq!(t1, t2);
        assert_eq!(t1, t3);
        assert_eq!(t1.as_str().len(), ORIGIN_TOKEN_LEN);
        assert!(t1.as_str().starts_with("FM"));
        assert!(
            t1.as_str().as_bytes()[2..]
                .iter()
                .all(|b| BASE32_ALPHABET.contains(b)),
            "token suffix must be strict RFC 4648 base32: {t1}"
        );
        assert_eq!(Token::parse(t1.as_str()).expect("valid token"), t1);
    }

    #[test]
    fn test_token_g0_g1_differ() {
        let mut reg = TokenRegistry::new();
        let digest = [0x11; 32];
        let g0 = issue_token(
            "BK-SYN-USD-IFRS",
            "fmine1:BK-SYN-USD-IFRS:nrv:SYN:ore:2027-P03:g0",
            digest,
            &mut reg,
        )
        .expect("issue g0");
        let g1 = issue_token(
            "BK-SYN-USD-IFRS",
            "fmine1:BK-SYN-USD-IFRS:nrv:SYN:ore:2027-P03:g1",
            digest,
            &mut reg,
        )
        .expect("issue g1");

        assert_ne!(g0, g1, "g0 and g1 Workpapers must receive distinct tokens");
        assert_eq!(reg.len(), 2);
    }

    #[test]
    fn test_token_collision_refused_at_issue() {
        let mut reg = TokenRegistry::new();
        let incoming_key = "fmine1:BK-SYN-USD-IFRS:nrv:SYN:ore:2027-P03:g0";
        let incoming_digest = [0x77; 32];
        let predicted = derive_token(incoming_key, &incoming_digest);

        // Inject a colliding pre-existing registry binding without searching for a 50-bit collision.
        reg.register_existing(
            predicted.clone(),
            TokenBinding {
                book_id: "BK-SYN-USD-IFRS".to_string(),
                idempotency_key: "fmine1:BK-SYN-USD-IFRS:aro:SYN:close:2027-P03:g0".to_string(),
                workpaper_digest: [0x99; 32],
            },
        )
        .expect("seed colliding entry");

        let err = issue_token("BK-SYN-USD-IFRS", incoming_key, incoming_digest, &mut reg)
            .expect_err("token collision must be refused at issue");
        assert_eq!(err.code, "FMINE-REF-104");
        assert_eq!(err.exit_code, 3);
        assert!(
            err.what.contains(predicted.as_str()),
            "collision refusal must cite colliding token: {}",
            err.what
        );
    }

    #[test]
    fn test_token_depends_on_workpaper_digest() {
        let key = "fmine1:BK-SYN-USD-IFRS:nrv:SYN:ore:2027-P03:g0";
        let mut reg = TokenRegistry::new();
        let t_a = issue_token("BK-SYN-USD-IFRS", key, [0x01; 32], &mut reg).expect("digest A");
        let t_b = issue_token("BK-SYN-USD-IFRS", key, [0x02; 32], &mut reg).expect("digest B");
        assert_ne!(
            t_a, t_b,
            "mutation guard: leaving workpaper_digest out of the token hash must fail this test"
        );
    }
}
