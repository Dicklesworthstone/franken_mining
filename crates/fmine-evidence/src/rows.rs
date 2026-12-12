//! Determinism: BitwisePortable
//!
//! `CELL-DEC` durable S0 schema types: [`EvidenceRow`] (`FMNE` + `EVDR`) and [`DecisionRow`]
//! (`FMNE` + `DECR`) (`§26.5`, `§28.3`, `BD-058`, `INV-002`, `INV-003`).
//!
//! Both row types serialize through `fmine_core::codec` with strict canonical ordering, bounded
//! lengths, CRC-32C integrity, and `INV-002` authority-boundary flags locked to `false`. Corrections
//! supersede prior rows by content digest (`supersedes: Option<Digest32>`); history is never
//! edited in place.

use core::fmt;
use std::collections::BTreeMap;

use fmine_core::codec::{CodecError, Decoder, Encoder};
use fmine_core::hash::{Digest32, sha256};

use crate::color::ColorRank;
use crate::epistemic::{AoaStatus, AssertionSource, EvidenceClass, KnowledgeState};
use crate::{Refusal, RefusalCode};

/// Canonical authority cell identifier for the enterprise decision ledger (`§26.5`).
pub const CELL_DEC_ID: &str = "CELL-DEC";

/// Format tag for canonical [`EvidenceRow`] frames (`FMNE` + `EVDR`).
pub const TAG_EVIDENCE_ROW: [u8; 4] = *b"EVDR";

/// Format tag for canonical [`DecisionRow`] frames (`FMNE` + `DECR`).
pub const TAG_DECISION_ROW: [u8; 4] = *b"DECR";

/// Schema version 1 for [`EvidenceRow`] and [`DecisionRow`] durable frames.
pub const FMT_ROW_V1: u16 = 1;

/// Maximum byte length of a row identifier, subject, or role identifier.
pub const MAX_ROW_ID_BYTES: usize = 256;

/// Maximum byte length of a bead reference (e.g. `"BD-058"`).
pub const MAX_BEAD_REF_BYTES: usize = 64;

/// Maximum byte length of a source path, locator, or chosen action string.
pub const MAX_LOCATOR_BYTES: usize = 512;

/// Maximum byte length of an evidence summary or decision rationale.
pub const MAX_TEXT_BYTES: usize = 8192;

/// Maximum number of backing evidence digests linked to a single [`DecisionRow`].
pub const MAX_EVIDENCE_LINKS: usize = 1024;

/// `INV-002` non-authority flags locked permanently to `false` on every [`DecisionRow`].
///
/// No public constructor or mutation path can set any flag to `true`, and decoding any frame whose
/// encoded flag byte is non-zero is refused with [`RowError::AuthorityClaimForbidden`]:
///
/// ```
/// use fmine_evidence::NoClaimBoundary;
/// let flags = NoClaimBoundary::new();
/// assert!(!flags.reserve_disclosure_claim());
/// assert!(!flags.execution_authorized());
/// assert!(!flags.geotechnical_signoff());
/// assert!(!flags.regulatory_compliance_claim());
/// ```
///
/// Direct struct assembly is disallowed so callers cannot forge an authority claim:
///
/// ```compile_fail,E0451
/// let attempted_claim = true;
/// let _ = fmine_evidence::NoClaimBoundary {
///     reserve_disclosure_claim: attempted_claim,
///     execution_authorized: false,
///     geotechnical_signoff: false,
///     regulatory_compliance_claim: false,
/// };
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NoClaimBoundary {
    reserve_disclosure_claim: bool,
    execution_authorized: bool,
    geotechnical_signoff: bool,
    regulatory_compliance_claim: bool,
}

impl NoClaimBoundary {
    /// Construct the sole legal `INV-002` boundary (all four authority flags `false`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            reserve_disclosure_claim: false,
            execution_authorized: false,
            geotechnical_signoff: false,
            regulatory_compliance_claim: false,
        }
    }

    #[must_use]
    pub const fn reserve_disclosure_claim(self) -> bool {
        self.reserve_disclosure_claim
    }

    #[must_use]
    pub const fn execution_authorized(self) -> bool {
        self.execution_authorized
    }

    #[must_use]
    pub const fn geotechnical_signoff(self) -> bool {
        self.geotechnical_signoff
    }

    #[must_use]
    pub const fn regulatory_compliance_claim(self) -> bool {
        self.regulatory_compliance_claim
    }

    const fn as_byte(self) -> u8 {
        (self.reserve_disclosure_claim as u8)
            | ((self.execution_authorized as u8) << 1)
            | ((self.geotechnical_signoff as u8) << 2)
            | ((self.regulatory_compliance_claim as u8) << 3)
    }

    fn from_byte(raw: u8) -> Result<Self, RowError> {
        if raw != 0 {
            return Err(RowError::AuthorityClaimForbidden { raw_flags: raw });
        }
        Ok(Self::new())
    }
}

impl Default for NoClaimBoundary {
    fn default() -> Self {
        Self::new()
    }
}

/// Errors raised while validating, encoding, or decoding [`EvidenceRow`] / [`DecisionRow`] frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowError {
    /// Binary frame framing, CRC, UTF-8, length, or canonical-order error.
    Codec(CodecError),
    /// Invalid field value (blank, oversized, control characters, or self-supersession).
    InvalidField { field: &'static str, detail: String },
    /// Invalid enum discriminant tag in a binary frame.
    InvalidEnumTag { kind: &'static str, tag: [u8; 2] },
    /// Attempted colour promotion past an evidence class's `§7.1` / NL-1 ceiling.
    ColorLaundering { detail: String },
    /// A [`DecisionRow`] cited an evidence digest missing from the supplied evidence set.
    MissingEvidence { digest: Digest32 },
    /// `INV-002` violation: a decoded frame carried a non-zero authority claim bit.
    AuthorityClaimForbidden { raw_flags: u8 },
}

impl RowError {
    /// Map this row error onto a registered `FMINE-REF-*` refusal (`§8.4`).
    #[must_use]
    pub fn to_refusal(&self) -> Refusal {
        match self {
            Self::Codec(CodecError::CrcMismatch { .. }) => {
                Refusal::new(RefusalCode::DigestMismatch505, self.to_string())
            }
            Self::Codec(_) | Self::InvalidEnumTag { .. } => {
                Refusal::new(RefusalCode::InputMissingOrUnreadable506, self.to_string())
            }
            Self::InvalidField { .. } | Self::ColorLaundering { .. } => {
                Refusal::new(RefusalCode::OutsidePhysicalDomain109, self.to_string())
            }
            Self::MissingEvidence { .. } => {
                Refusal::new(RefusalCode::NoClaimInDomain201, self.to_string())
            }
            Self::AuthorityClaimForbidden { .. } => {
                Refusal::new(RefusalCode::MissingHumanToken304, self.to_string())
            }
        }
    }
}

impl From<CodecError> for RowError {
    fn from(err: CodecError) -> Self {
        Self::Codec(err)
    }
}

impl fmt::Display for RowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Codec(e) => write!(f, "row codec error: {e}"),
            Self::InvalidField { field, detail } => write!(f, "invalid {field}: {detail}"),
            Self::InvalidEnumTag { kind, tag } => {
                write!(f, "invalid {kind} tag [{}, {}]", tag[0], tag[1])
            }
            Self::ColorLaundering { detail } => {
                write!(f, "NL-1 colour laundering refused: {detail}")
            }
            Self::MissingEvidence { digest } => {
                write!(f, "missing backing evidence row sha256:{digest}")
            }
            Self::AuthorityClaimForbidden { raw_flags } => write!(
                f,
                "INV-002 authority flags must be zero, found {raw_flags:#04x}"
            ),
        }
    }
}

impl std::error::Error for RowError {}

/// Maximum [`ColorRank`] permitted for an [`EvidenceClass`] under plan `§7.1`.
///
/// `Assertion` returns `None`: an unreviewed assertion is refused as a colour leaf.
#[must_use]
pub const fn max_color_rank_for_class(class: EvidenceClass) -> Option<ColorRank> {
    match class {
        EvidenceClass::Measured | EvidenceClass::Derived => Some(ColorRank::Verified),
        EvidenceClass::ModelledCalibrated
        | EvidenceClass::Transferred {
            aoa: AoaStatus::Inside,
        } => Some(ColorRank::Validated),
        EvidenceClass::ModelledUncalibrated
        | EvidenceClass::Elicited
        | EvidenceClass::Transferred {
            aoa: AoaStatus::Outside | AoaStatus::NotAssessed,
        }
        | EvidenceClass::Assumed => Some(ColorRank::Estimated),
        EvidenceClass::Assertion { .. } => None,
    }
}

/// Append-only S0 evidence entry for `CELL-DEC` (`§26.5`, `§28.3`, `FMT-LEDGER-1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceRow {
    /// Stable cell-unique row identifier (e.g. `"evid/bd-058/edgar-2026q3-tables-273-274"`).
    pub row_id: String,
    /// Subject or question this evidence bears upon.
    pub subject: String,
    /// Epistemic class (`§7.1`).
    pub evidence_class: EvidenceClass,
    /// Knowledge state (`§7.2`).
    pub knowledge_state: KnowledgeState,
    /// Colour rank supported by this evidence (`None` for unreviewed [`EvidenceClass::Assertion`]).
    pub color_rank: Option<ColorRank>,
    /// Source file path, EDGAR accession, or corpus identifier (never raw personal PII).
    pub source_path: String,
    /// SHA-256 digest of the immutable source artifact bytes.
    pub source_sha256: Digest32,
    /// Cell, table, page, or evidence-register locator inside the source artifact.
    pub source_locator: String,
    /// UTC timestamp in nanoseconds since the Unix epoch when recorded.
    pub recorded_at_ns: i64,
    /// Optional content digest of a prior [`EvidenceRow`] superseded by this row (`INV-003`).
    pub supersedes: Option<Digest32>,
    /// Concise factual summary of the observed evidence.
    pub summary: String,
}

impl EvidenceRow {
    /// Canonical `FMT-LEDGER-1` delta key inside `CELL-DEC`.
    #[must_use]
    pub fn ledger_delta_key(&self) -> String {
        format!("evidence/{}", self.row_id)
    }

    /// Validate all structural and `§7.1` anti-laundering invariants.
    pub fn validate(&self) -> Result<(), RowError> {
        validate_id_field("evidence.row_id", &self.row_id, MAX_ROW_ID_BYTES)?;
        validate_single_line("evidence.subject", &self.subject, MAX_ROW_ID_BYTES)?;
        validate_single_line("evidence.source_path", &self.source_path, MAX_LOCATOR_BYTES)?;
        validate_single_line(
            "evidence.source_locator",
            &self.source_locator,
            MAX_LOCATOR_BYTES,
        )?;
        validate_text_field("evidence.summary", &self.summary, MAX_TEXT_BYTES)?;

        let ceiling = max_color_rank_for_class(self.evidence_class);
        match (ceiling, self.color_rank) {
            (None, Some(rank)) => {
                return Err(RowError::ColorLaundering {
                    detail: format!(
                        "{:?} is refused as a colour leaf and cannot carry {rank:?}",
                        self.evidence_class
                    ),
                });
            }
            (Some(max_rank), Some(rank)) if rank > max_rank => {
                return Err(RowError::ColorLaundering {
                    detail: format!(
                        "{:?} ceiling is {max_rank:?}, cannot carry {rank:?}",
                        self.evidence_class
                    ),
                });
            }
            _ => {}
        }
        Ok(())
    }

    /// Encode this row into a canonical `FMNE` + `EVDR` + CRC-32C frame.
    pub fn to_bytes(&self) -> Result<Vec<u8>, RowError> {
        self.validate()?;
        let mut enc = Encoder::new_frame(TAG_EVIDENCE_ROW, FMT_ROW_V1);
        enc.put_str(&self.row_id);
        enc.put_str(&self.subject);
        enc.put_fixed(&self.evidence_class.tag());
        enc.put_u8(self.knowledge_state.tag());
        enc.put_u8(encode_opt_color_rank(self.color_rank));
        enc.put_str(&self.source_path);
        enc.put_fixed(self.source_sha256.as_bytes());
        enc.put_str(&self.source_locator);
        enc.put_i64(self.recorded_at_ns);
        put_opt_digest(&mut enc, self.supersedes);
        enc.put_str(&self.summary);
        Ok(enc.finish())
    }

    /// Decode and validate a canonical `FMNE` + `EVDR` frame.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, RowError> {
        let mut dec = Decoder::open_frame(bytes, TAG_EVIDENCE_ROW, FMT_ROW_V1, FMT_ROW_V1)?;
        let row_id = dec.get_str(MAX_ROW_ID_BYTES)?.to_string();
        let subject = dec.get_str(MAX_ROW_ID_BYTES)?.to_string();
        let evidence_class = decode_evidence_class(dec.get_fixed::<2>()?)?;
        let knowledge_state = decode_knowledge_state(dec.get_u8()?)?;
        let color_rank = decode_opt_color_rank(dec.get_u8()?)?;
        let source_path = dec.get_str(MAX_LOCATOR_BYTES)?.to_string();
        let source_sha256 = Digest32(dec.get_fixed::<32>()?);
        let source_locator = dec.get_str(MAX_LOCATOR_BYTES)?.to_string();
        let recorded_at_ns = dec.get_i64()?;
        let supersedes = get_opt_digest(&mut dec)?;
        let summary = dec.get_str(MAX_TEXT_BYTES)?.to_string();
        dec.finish()?;
        let row = Self {
            row_id,
            subject,
            evidence_class,
            knowledge_state,
            color_rank,
            source_path,
            source_sha256,
            source_locator,
            recorded_at_ns,
            supersedes,
            summary,
        };
        row.validate()?;
        Ok(row)
    }

    /// Deterministic SHA-256 content digest of the canonical encoded frame.
    pub fn content_digest(&self) -> Result<Digest32, RowError> {
        Ok(sha256(&self.to_bytes()?))
    }

    /// Maximum headline [`ColorRank`] a decision citing this row may claim under NL-1.
    ///
    /// Unreviewed assertions (`color_rank == None`) cap any downstream decision headline at
    /// [`ColorRank::Estimated`].
    #[must_use]
    pub fn headline_color_ceiling(&self) -> ColorRank {
        self.color_rank.unwrap_or(ColorRank::Estimated)
    }
}

/// Append-only S0 decision entry for `CELL-DEC` (`§26.5`, `§28.3`, `INV-002`, `INV-003`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionRow {
    /// Stable cell-unique decision identifier (e.g. `"dec/bd-058/per-site-tcc-to-aisc-source-selection"`).
    pub decision_id: String,
    /// Plan or tracking bead identifier (e.g. `"BD-058"`).
    pub bead_ref: String,
    /// Subject governed by this decision.
    pub subject: String,
    /// Explicit chosen action or rule adopted.
    pub chosen_action: String,
    /// Factual rationale, scope boundaries, and known limitations.
    pub rationale: String,
    /// Strictly ascending unique SHA-256 content digests of backing [`EvidenceRow`] frames.
    pub evidence_digests: Vec<Digest32>,
    /// Headline colour rank of this decision (must not exceed weakest backing evidence under NL-1).
    pub headline_color: ColorRank,
    /// Role or system actor recording the decision (never personal contact PII).
    pub recorded_by: String,
    /// UTC timestamp in nanoseconds since the Unix epoch when recorded.
    pub recorded_at_ns: i64,
    /// Optional content digest of a prior [`DecisionRow`] superseded by this decision (`INV-003`).
    pub supersedes: Option<Digest32>,
    /// `INV-002` authority boundary flags (permanently all `false`).
    pub no_claim: NoClaimBoundary,
}

impl DecisionRow {
    /// Canonical `FMT-LEDGER-1` delta key inside `CELL-DEC`.
    #[must_use]
    pub fn ledger_delta_key(&self) -> String {
        format!("decision/{}", self.decision_id)
    }

    /// Validate structural invariants (without resolving external evidence rows).
    pub fn validate(&self) -> Result<(), RowError> {
        validate_id_field("decision.decision_id", &self.decision_id, MAX_ROW_ID_BYTES)?;
        validate_id_field("decision.bead_ref", &self.bead_ref, MAX_BEAD_REF_BYTES)?;
        validate_single_line("decision.subject", &self.subject, MAX_ROW_ID_BYTES)?;
        validate_single_line(
            "decision.chosen_action",
            &self.chosen_action,
            MAX_LOCATOR_BYTES,
        )?;
        validate_text_field("decision.rationale", &self.rationale, MAX_TEXT_BYTES)?;
        validate_single_line("decision.recorded_by", &self.recorded_by, MAX_ROW_ID_BYTES)?;

        if self.evidence_digests.is_empty() {
            return Err(RowError::InvalidField {
                field: "decision.evidence_digests",
                detail: "a decision row must cite at least one EvidenceRow digest".to_string(),
            });
        }
        if self.evidence_digests.len() > MAX_EVIDENCE_LINKS {
            return Err(RowError::InvalidField {
                field: "decision.evidence_digests",
                detail: format!(
                    "count {} exceeds maximum {MAX_EVIDENCE_LINKS}",
                    self.evidence_digests.len()
                ),
            });
        }
        if self.evidence_digests.windows(2).any(|w| w[0] >= w[1]) {
            return Err(RowError::Codec(CodecError::NonCanonicalOrder));
        }
        let _ = NoClaimBoundary::from_byte(self.no_claim.as_byte())?;
        Ok(())
    }

    /// Validate this decision against its backing [`EvidenceRow`] set, enforcing referential
    /// completeness and NL-1 (`headline_color <= min(evidence.headline_color_ceiling())`).
    pub fn validate_against_evidence(&self, evidence: &[EvidenceRow]) -> Result<(), RowError> {
        self.validate()?;
        let mut by_digest: BTreeMap<Digest32, &EvidenceRow> = BTreeMap::new();
        for row in evidence {
            let digest = row.content_digest()?;
            by_digest.insert(digest, row);
        }
        let mut weakest = ColorRank::Verified;
        for digest in &self.evidence_digests {
            let Some(row) = by_digest.get(digest) else {
                return Err(RowError::MissingEvidence { digest: *digest });
            };
            weakest = weakest.min(row.headline_color_ceiling());
        }
        if self.headline_color > weakest {
            return Err(RowError::ColorLaundering {
                detail: format!(
                    "decision headline_color {:?} exceeds weakest backing evidence {weakest:?}",
                    self.headline_color
                ),
            });
        }
        Ok(())
    }

    /// Encode this row into a canonical `FMNE` + `DECR` + CRC-32C frame.
    pub fn to_bytes(&self) -> Result<Vec<u8>, RowError> {
        self.validate()?;
        let mut enc = Encoder::new_frame(TAG_DECISION_ROW, FMT_ROW_V1);
        enc.put_str(&self.decision_id);
        enc.put_str(&self.bead_ref);
        enc.put_str(&self.subject);
        enc.put_str(&self.chosen_action);
        enc.put_str(&self.rationale);
        enc.put_canonical_seq(&self.evidence_digests, |e, d| e.put_fixed(d.as_bytes()))?;
        enc.put_u8(encode_color_rank(self.headline_color));
        enc.put_str(&self.recorded_by);
        enc.put_i64(self.recorded_at_ns);
        put_opt_digest(&mut enc, self.supersedes);
        enc.put_u8(self.no_claim.as_byte());
        Ok(enc.finish())
    }

    /// Decode and validate a canonical `FMNE` + `DECR` frame.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, RowError> {
        let mut dec = Decoder::open_frame(bytes, TAG_DECISION_ROW, FMT_ROW_V1, FMT_ROW_V1)?;
        let decision_id = dec.get_str(MAX_ROW_ID_BYTES)?.to_string();
        let bead_ref = dec.get_str(MAX_BEAD_REF_BYTES)?.to_string();
        let subject = dec.get_str(MAX_ROW_ID_BYTES)?.to_string();
        let chosen_action = dec.get_str(MAX_LOCATOR_BYTES)?.to_string();
        let rationale = dec.get_str(MAX_TEXT_BYTES)?.to_string();
        let evidence_digests =
            dec.get_canonical_seq(MAX_EVIDENCE_LINKS, |d| Ok(Digest32(d.get_fixed::<32>()?)))?;
        let headline_color = decode_color_rank(dec.get_u8()?)?;
        let recorded_by = dec.get_str(MAX_ROW_ID_BYTES)?.to_string();
        let recorded_at_ns = dec.get_i64()?;
        let supersedes = get_opt_digest(&mut dec)?;
        let no_claim = NoClaimBoundary::from_byte(dec.get_u8()?)?;
        dec.finish()?;
        let row = Self {
            decision_id,
            bead_ref,
            subject,
            chosen_action,
            rationale,
            evidence_digests,
            headline_color,
            recorded_by,
            recorded_at_ns,
            supersedes,
            no_claim,
        };
        row.validate()?;
        Ok(row)
    }

    /// Deterministic SHA-256 content digest of the canonical encoded frame.
    pub fn content_digest(&self) -> Result<Digest32, RowError> {
        Ok(sha256(&self.to_bytes()?))
    }
}

fn validate_id_field(field: &'static str, value: &str, max_len: usize) -> Result<(), RowError> {
    if value.is_empty() || value.len() > max_len {
        return Err(RowError::InvalidField {
            field,
            detail: format!("length {} outside 1..={max_len}", value.len()),
        });
    }
    if value.trim() != value
        || !value.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b':' | b'+' | b'=')
        })
    {
        return Err(RowError::InvalidField {
            field,
            detail: "must contain only ASCII identifier characters with no whitespace".to_string(),
        });
    }
    Ok(())
}

fn validate_single_line(field: &'static str, value: &str, max_len: usize) -> Result<(), RowError> {
    if value.trim().is_empty() || value.len() > max_len {
        return Err(RowError::InvalidField {
            field,
            detail: format!("blank or exceeds {max_len} bytes"),
        });
    }
    if value.chars().any(char::is_control) {
        return Err(RowError::InvalidField {
            field,
            detail: "must not contain control characters".to_string(),
        });
    }
    Ok(())
}

fn validate_text_field(field: &'static str, value: &str, max_len: usize) -> Result<(), RowError> {
    if value.trim().is_empty() || value.len() > max_len {
        return Err(RowError::InvalidField {
            field,
            detail: format!("blank or exceeds {max_len} bytes"),
        });
    }
    if value.chars().any(|c| c.is_control() && c != '\n') {
        return Err(RowError::InvalidField {
            field,
            detail: "must not contain control characters other than newline".to_string(),
        });
    }
    Ok(())
}

fn put_opt_digest(enc: &mut Encoder, digest: Option<Digest32>) {
    match digest {
        None => enc.put_u8(0),
        Some(d) => {
            enc.put_u8(1);
            enc.put_fixed(d.as_bytes());
        }
    }
}

fn get_opt_digest(dec: &mut Decoder<'_>) -> Result<Option<Digest32>, RowError> {
    match dec.get_u8()? {
        0 => Ok(None),
        1 => Ok(Some(Digest32(dec.get_fixed::<32>()?))),
        other => Err(RowError::InvalidEnumTag {
            kind: "Option<Digest32>",
            tag: [other, 0],
        }),
    }
}

const fn encode_color_rank(rank: ColorRank) -> u8 {
    match rank {
        ColorRank::Estimated => 1,
        ColorRank::Validated => 2,
        ColorRank::Verified => 3,
    }
}

fn decode_color_rank(tag: u8) -> Result<ColorRank, RowError> {
    match tag {
        1 => Ok(ColorRank::Estimated),
        2 => Ok(ColorRank::Validated),
        3 => Ok(ColorRank::Verified),
        other => Err(RowError::InvalidEnumTag {
            kind: "ColorRank",
            tag: [other, 0],
        }),
    }
}

const fn encode_opt_color_rank(rank: Option<ColorRank>) -> u8 {
    match rank {
        None => 0,
        Some(r) => encode_color_rank(r),
    }
}

fn decode_opt_color_rank(tag: u8) -> Result<Option<ColorRank>, RowError> {
    match tag {
        0 => Ok(None),
        other => decode_color_rank(other).map(Some),
    }
}

fn decode_evidence_class(tag: [u8; 2]) -> Result<EvidenceClass, RowError> {
    match tag {
        [0, 0] => Ok(EvidenceClass::Measured),
        [1, 0] => Ok(EvidenceClass::Derived),
        [2, 0] => Ok(EvidenceClass::ModelledCalibrated),
        [3, 0] => Ok(EvidenceClass::ModelledUncalibrated),
        [4, 0] => Ok(EvidenceClass::Elicited),
        [5, 0] => Ok(EvidenceClass::Transferred {
            aoa: AoaStatus::Outside,
        }),
        [5, 1] => Ok(EvidenceClass::Transferred {
            aoa: AoaStatus::NotAssessed,
        }),
        [5, 2] => Ok(EvidenceClass::Transferred {
            aoa: AoaStatus::Inside,
        }),
        [6, 0] => Ok(EvidenceClass::Assumed),
        [7, 0] => Ok(EvidenceClass::Assertion {
            source: AssertionSource::Agent,
        }),
        [7, 1] => Ok(EvidenceClass::Assertion {
            source: AssertionSource::Extraction,
        }),
        [7, 2] => Ok(EvidenceClass::Assertion {
            source: AssertionSource::Issuer,
        }),
        [7, 3] => Ok(EvidenceClass::Assertion {
            source: AssertionSource::Secondary,
        }),
        other => Err(RowError::InvalidEnumTag {
            kind: "EvidenceClass",
            tag: other,
        }),
    }
}

fn decode_knowledge_state(tag: u8) -> Result<KnowledgeState, RowError> {
    match tag {
        0 => Ok(KnowledgeState::Known),
        1 => Ok(KnowledgeState::Estimated),
        2 => Ok(KnowledgeState::Unknown),
        3 => Ok(KnowledgeState::Conflicted),
        4 => Ok(KnowledgeState::Stale),
        5 => Ok(KnowledgeState::NotObservable),
        6 => Ok(KnowledgeState::Redacted),
        7 => Ok(KnowledgeState::Indeterminate),
        8 => Ok(KnowledgeState::NotApplicable),
        other => Err(RowError::InvalidEnumTag {
            kind: "KnowledgeState",
            tag: [other, 0],
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_core::codec::crc32c;

    fn sample_evidence(row_id: &str, class: EvidenceClass, rank: Option<ColorRank>) -> EvidenceRow {
        EvidenceRow {
            row_id: row_id.to_string(),
            subject: "barrick:per-site-tcc-to-aisc".to_string(),
            evidence_class: class,
            knowledge_state: KnowledgeState::Known,
            color_rank: rank,
            source_path: "edgar:0001193125-26-453391:Ex99.2".to_string(),
            source_sha256: sha256(b"synthetic-source-bytes"),
            source_locator: "Tables 273-274 (84/84 cells)".to_string(),
            recorded_at_ns: 1_796_860_000_000_000_000,
            supersedes: None,
            summary: "Verified 84/84 per-site component cells and 21 split accounting negatives."
                .to_string(),
        }
    }

    #[test]
    fn test_evidence_row_canonical_roundtrip_and_digest_stability() {
        let row = sample_evidence(
            "evid/bd-058/edgar-tables-273-274",
            EvidenceClass::Derived,
            Some(ColorRank::Verified),
        );
        let bytes = row.to_bytes().expect("encode");
        let decoded = EvidenceRow::from_bytes(&bytes).expect("decode");
        assert_eq!(decoded, row);
        assert_eq!(decoded.to_bytes().expect("reencode"), bytes);
        assert_eq!(
            row.ledger_delta_key(),
            "evidence/evid/bd-058/edgar-tables-273-274"
        );

        // Every EvidenceClass x KnowledgeState variant round-trips cleanly.
        let classes = [
            (EvidenceClass::Measured, Some(ColorRank::Verified)),
            (EvidenceClass::Derived, Some(ColorRank::Validated)),
            (
                EvidenceClass::ModelledCalibrated,
                Some(ColorRank::Validated),
            ),
            (
                EvidenceClass::ModelledUncalibrated,
                Some(ColorRank::Estimated),
            ),
            (EvidenceClass::Elicited, Some(ColorRank::Estimated)),
            (
                EvidenceClass::Transferred {
                    aoa: AoaStatus::Outside,
                },
                Some(ColorRank::Estimated),
            ),
            (
                EvidenceClass::Transferred {
                    aoa: AoaStatus::NotAssessed,
                },
                Some(ColorRank::Estimated),
            ),
            (
                EvidenceClass::Transferred {
                    aoa: AoaStatus::Inside,
                },
                Some(ColorRank::Validated),
            ),
            (EvidenceClass::Assumed, Some(ColorRank::Estimated)),
            (EvidenceClass::ISSUER, None),
            (
                EvidenceClass::Assertion {
                    source: AssertionSource::Agent,
                },
                None,
            ),
            (
                EvidenceClass::Assertion {
                    source: AssertionSource::Extraction,
                },
                None,
            ),
            (
                EvidenceClass::Assertion {
                    source: AssertionSource::Secondary,
                },
                None,
            ),
        ];
        let states = [
            KnowledgeState::Known,
            KnowledgeState::Estimated,
            KnowledgeState::Unknown,
            KnowledgeState::Conflicted,
            KnowledgeState::Stale,
            KnowledgeState::NotObservable,
            KnowledgeState::Redacted,
            KnowledgeState::Indeterminate,
            KnowledgeState::NotApplicable,
        ];
        for (idx, (class, rank)) in classes.into_iter().enumerate() {
            let mut r = sample_evidence(&format!("evid/v/{idx}"), class, rank);
            r.knowledge_state = states[idx % states.len()];
            let encoded = r.to_bytes().expect("encode variant");
            assert_eq!(
                EvidenceRow::from_bytes(&encoded).expect("decode variant"),
                r
            );
        }
    }

    #[test]
    fn test_evidence_row_refuses_color_laundering() {
        let bad_assertion = sample_evidence(
            "evid/bad/assertion",
            EvidenceClass::ISSUER,
            Some(ColorRank::Estimated),
        );
        assert!(matches!(
            bad_assertion.validate(),
            Err(RowError::ColorLaundering { .. })
        ));

        let bad_calibrated = sample_evidence(
            "evid/bad/calibrated",
            EvidenceClass::ModelledCalibrated,
            Some(ColorRank::Verified),
        );
        assert!(matches!(
            bad_calibrated.validate(),
            Err(RowError::ColorLaundering { .. })
        ));

        let bad_assumed = sample_evidence(
            "evid/bad/assumed",
            EvidenceClass::Assumed,
            Some(ColorRank::Validated),
        );
        assert!(matches!(
            bad_assumed.validate(),
            Err(RowError::ColorLaundering { .. })
        ));
    }

    #[test]
    fn test_decision_row_roundtrip_nl1_and_inv002_flag_rejection() {
        let ev_verified = sample_evidence(
            "evid/bd-058/verified",
            EvidenceClass::Derived,
            Some(ColorRank::Verified),
        );
        let ev_issuer = sample_evidence("evid/bd-058/issuer", EvidenceClass::ISSUER, None);
        let d1 = ev_verified.content_digest().expect("d1");
        let d2 = ev_issuer.content_digest().expect("d2");
        let mut digests = vec![d1, d2];
        digests.sort();

        // Backing includes an unreviewed Issuer assertion -> headline capped at Estimated (NL-1).
        let laundered = DecisionRow {
            decision_id: "dec/bd-058/test".to_string(),
            bead_ref: "BD-058".to_string(),
            subject: "barrick:per-site-tcc-to-aisc".to_string(),
            chosen_action: "Source per-site TCC->AISC components from filed Q-Report MD&A HTML".to_string(),
            rationale: "Mine Stats provide residual only; filed MD&A Tables 273-274 carry all 7 components.".to_string(),
            evidence_digests: digests.clone(),
            headline_color: ColorRank::Validated,
            recorded_by: "role:public-lane-verifier".to_string(),
            recorded_at_ns: 1_796_860_000_000_000_000,
            supersedes: None,
            no_claim: NoClaimBoundary::new(),
        };
        assert!(matches!(
            laundered.validate_against_evidence(&[ev_verified.clone(), ev_issuer.clone()]),
            Err(RowError::ColorLaundering { .. })
        ));

        let mut valid = laundered;
        valid.headline_color = ColorRank::Estimated;
        valid
            .validate_against_evidence(&[ev_verified.clone(), ev_issuer])
            .expect("honest headline passes");

        // Missing backing evidence is refused.
        assert!(matches!(
            valid.validate_against_evidence(&[ev_verified]),
            Err(RowError::MissingEvidence { .. })
        ));

        let bytes = valid.to_bytes().expect("encode decision");
        assert_eq!(
            DecisionRow::from_bytes(&bytes).expect("decode decision"),
            valid
        );

        // Forging any INV-002 authority flag bit in a re-CRC'd binary frame is refused with FMINE-REF-304.
        let mut forged = bytes;
        let flag_idx = forged.len() - 5; // 1 flag byte immediately before 4-byte CRC-32C footer
        forged[flag_idx] = 0b0000_0001;
        let payload_end = forged.len() - 4;
        let crc = crc32c(&forged[..payload_end]);
        forged[payload_end..].copy_from_slice(&crc.to_le_bytes());
        let err = DecisionRow::from_bytes(&forged).expect_err("forged INV-002 flag must refuse");
        assert!(matches!(
            err,
            RowError::AuthorityClaimForbidden { raw_flags: 1 }
        ));
        assert_eq!(err.to_refusal().code, "FMINE-REF-304");
    }
}
