//! DESIGN (bd-87xv.1): bounded, runtime-independent degradation events (`DGRD`).
//! Determinism: BitwisePortable
//!
//! These are coordination records, never authority tokens. Escalation is monotone; only the
//! recovery action can lower severity. The runtime must verify its clearance before appending
//! that action. Logical sequence numbers, rather than wall clocks, order events across restarts.

use core::fmt;

use crate::codec::{CodecError, Decoder, Encoder};
use crate::hash::Digest32;

pub const TAG_DEGRADATION: [u8; 4] = *b"DGRD";
pub const FMT_DEGRADATION_V1: u16 = 1;
pub const MAX_DEGRADATION_ID_BYTES: usize = 256;
pub const MAX_DEGRADATION_REASON_BYTES: usize = 4096;
pub const MAX_DEGRADATION_EVENT_BYTES: usize =
    14 + 4 + MAX_DEGRADATION_ID_BYTES + 8 + 3 + 4 + MAX_DEGRADATION_REASON_BYTES;

/// Increasing discriminants are the fixed v1 severity order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum DegradationState {
    Running = 0,
    PeerStale = 1,
    ReadOnlyAuditRequired = 2,
    Shutdown = 3,
}

impl DegradationState {
    /// A stale peer does not revoke local authority.
    #[must_use]
    pub const fn is_writable(self) -> bool {
        matches!(self, Self::Running | Self::PeerStale)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::PeerStale => "peer_stale",
            Self::ReadOnlyAuditRequired => "read_only_audit_required",
            Self::Shutdown => "shutdown",
        }
    }

    fn from_wire(value: u8) -> Result<Self, DegradationCodecError> {
        match value {
            0 => Ok(Self::Running),
            1 => Ok(Self::PeerStale),
            2 => Ok(Self::ReadOnlyAuditRequired),
            3 => Ok(Self::Shutdown),
            _ => Err(DegradationCodecError::UnknownState(value)),
        }
    }
}

impl fmt::Display for DegradationState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DegradationAction {
    Initialized,
    PeerStale { peer_id: String },
    AuditRequired { reason: String },
    Shutdown { reason: String },
    Recovered { clearance_digest: Digest32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DegradationEvent {
    node_id: String,
    sequence: u64,
    prior_state: DegradationState,
    state: DegradationState,
    action: DegradationAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DegradationCodecError {
    Codec(CodecError),
    InvalidNodeId,
    InvalidPeerId,
    InvalidReason,
    InvalidTransition(&'static str),
    UnknownState(u8),
    UnknownAction(u8),
}

impl From<CodecError> for DegradationCodecError {
    fn from(value: CodecError) -> Self {
        Self::Codec(value)
    }
}

impl fmt::Display for DegradationCodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Codec(error) => write!(f, "degradation codec: {error}"),
            Self::InvalidNodeId => f.write_str("invalid or oversized degradation node ID"),
            Self::InvalidPeerId => f.write_str("invalid or oversized degradation peer ID"),
            Self::InvalidReason => f.write_str("empty or oversized degradation reason"),
            Self::InvalidTransition(detail) => {
                write!(f, "invalid degradation transition: {detail}")
            }
            Self::UnknownState(value) => write!(f, "unknown degradation state {value}"),
            Self::UnknownAction(value) => write!(f, "unknown degradation action {value}"),
        }
    }
}

impl std::error::Error for DegradationCodecError {}

impl DegradationEvent {
    /// Construct a canonical transition. This validates structure, not recovery authority.
    pub fn new(
        node_id: impl Into<String>,
        sequence: u64,
        prior_state: DegradationState,
        action: DegradationAction,
    ) -> Result<Self, DegradationCodecError> {
        let node_id = node_id.into();
        if !valid_id(&node_id) {
            return Err(DegradationCodecError::InvalidNodeId);
        }
        let state = transition(sequence, prior_state, &action)?;
        Ok(Self {
            node_id,
            sequence,
            prior_state,
            state,
            action,
        })
    }

    #[must_use]
    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    #[must_use]
    pub const fn sequence(&self) -> u64 {
        self.sequence
    }

    #[must_use]
    pub const fn prior_state(&self) -> DegradationState {
        self.prior_state
    }

    #[must_use]
    pub const fn state(&self) -> DegradationState {
        self.state
    }

    #[must_use]
    pub const fn action(&self) -> &DegradationAction {
        &self.action
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, DegradationCodecError> {
        let mut enc = Encoder::new_frame(TAG_DEGRADATION, FMT_DEGRADATION_V1);
        enc.try_put_bytes_bounded(self.node_id.as_bytes(), MAX_DEGRADATION_ID_BYTES)?;
        enc.put_u64(self.sequence);
        enc.put_u8(self.prior_state as u8);
        enc.put_u8(self.state as u8);
        match &self.action {
            DegradationAction::Initialized => enc.put_u8(0),
            DegradationAction::PeerStale { peer_id } => {
                enc.put_u8(1);
                enc.try_put_bytes_bounded(peer_id.as_bytes(), MAX_DEGRADATION_ID_BYTES)?;
            }
            DegradationAction::AuditRequired { reason } => {
                enc.put_u8(2);
                enc.try_put_bytes_bounded(reason.as_bytes(), MAX_DEGRADATION_REASON_BYTES)?;
            }
            DegradationAction::Shutdown { reason } => {
                enc.put_u8(3);
                enc.try_put_bytes_bounded(reason.as_bytes(), MAX_DEGRADATION_REASON_BYTES)?;
            }
            DegradationAction::Recovered { clearance_digest } => {
                enc.put_u8(4);
                enc.put_fixed(&clearance_digest.0);
            }
        }
        Ok(enc.finish())
    }

    /// Verify CRC, bounds, tags and transition semantics before returning an owned event.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DegradationCodecError> {
        if bytes.len() > MAX_DEGRADATION_EVENT_BYTES {
            return Err(CodecError::LengthOutOfBounds {
                len: bytes.len(),
                max: MAX_DEGRADATION_EVENT_BYTES,
            }
            .into());
        }
        let mut dec = Decoder::open_frame(
            bytes,
            TAG_DEGRADATION,
            FMT_DEGRADATION_V1,
            FMT_DEGRADATION_V1,
        )?;
        let node_id = dec.get_str(MAX_DEGRADATION_ID_BYTES)?.to_string();
        let sequence = dec.get_u64()?;
        let prior_state = DegradationState::from_wire(dec.get_u8()?)?;
        let encoded_state = DegradationState::from_wire(dec.get_u8()?)?;
        let action = match dec.get_u8()? {
            0 => DegradationAction::Initialized,
            1 => DegradationAction::PeerStale {
                peer_id: dec.get_str(MAX_DEGRADATION_ID_BYTES)?.to_string(),
            },
            2 => DegradationAction::AuditRequired {
                reason: dec.get_str(MAX_DEGRADATION_REASON_BYTES)?.to_string(),
            },
            3 => DegradationAction::Shutdown {
                reason: dec.get_str(MAX_DEGRADATION_REASON_BYTES)?.to_string(),
            },
            4 => DegradationAction::Recovered {
                clearance_digest: Digest32(dec.get_fixed::<32>()?),
            },
            value => return Err(DegradationCodecError::UnknownAction(value)),
        };
        dec.finish()?;
        let event = Self::new(node_id, sequence, prior_state, action)?;
        if event.state != encoded_state {
            return Err(DegradationCodecError::InvalidTransition(
                "encoded state disagrees with action",
            ));
        }
        Ok(event)
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_DEGRADATION_ID_BYTES
        && id.trim() == id
        && !id.chars().any(char::is_control)
}

fn transition(
    sequence: u64,
    prior: DegradationState,
    action: &DegradationAction,
) -> Result<DegradationState, DegradationCodecError> {
    use DegradationState::{PeerStale, ReadOnlyAuditRequired, Running, Shutdown};
    if matches!(action, DegradationAction::Initialized) {
        return if sequence == 0 && prior == Running {
            Ok(Running)
        } else {
            Err(DegradationCodecError::InvalidTransition(
                "initialization must be the first Running event",
            ))
        };
    }
    if sequence == 0 {
        return Err(DegradationCodecError::InvalidTransition(
            "initialization is required before transitions",
        ));
    }
    match action {
        DegradationAction::Initialized => Ok(Running),
        DegradationAction::PeerStale { peer_id } => {
            if !valid_id(peer_id) {
                return Err(DegradationCodecError::InvalidPeerId);
            }
            Ok(prior.max(PeerStale))
        }
        DegradationAction::AuditRequired { reason } | DegradationAction::Shutdown { reason } => {
            if reason.trim().is_empty() || reason.len() > MAX_DEGRADATION_REASON_BYTES {
                return Err(DegradationCodecError::InvalidReason);
            }
            Ok(if matches!(action, DegradationAction::Shutdown { .. }) {
                Shutdown
            } else {
                prior.max(ReadOnlyAuditRequired)
            })
        }
        DegradationAction::Recovered { .. } => {
            if prior == Running {
                return Err(DegradationCodecError::InvalidTransition(
                    "Running does not need recovery",
                ));
            }
            Ok(Running)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::crc32c;

    #[test]
    fn actions_roundtrip_and_only_recovery_lowers_severity() {
        let actions = [
            DegradationAction::Initialized,
            DegradationAction::PeerStale {
                peer_id: "peer-a".into(),
            },
            DegradationAction::AuditRequired {
                reason: "uncertain commit".into(),
            },
            DegradationAction::PeerStale {
                peer_id: "peer-b".into(),
            },
            DegradationAction::Shutdown {
                reason: "fatal audit failure".into(),
            },
            DegradationAction::AuditRequired {
                reason: "still unresolved".into(),
            },
            DegradationAction::Recovered {
                clearance_digest: Digest32([7; 32]),
            },
        ];
        let expected = [
            DegradationState::Running,
            DegradationState::PeerStale,
            DegradationState::ReadOnlyAuditRequired,
            DegradationState::ReadOnlyAuditRequired,
            DegradationState::Shutdown,
            DegradationState::Shutdown,
            DegradationState::Running,
        ];
        let mut state = DegradationState::Running;
        for (sequence, (action, target)) in actions.into_iter().zip(expected).enumerate() {
            let event = DegradationEvent::new("node-a", sequence as u64, state, action).unwrap();
            assert_eq!(event.state(), target);
            let bytes = event.to_bytes().unwrap();
            assert_eq!(DegradationEvent::from_bytes(&bytes).unwrap(), event);
            assert_eq!(
                DegradationEvent::from_bytes(&bytes)
                    .unwrap()
                    .to_bytes()
                    .unwrap(),
                bytes
            );
            state = target;
        }
        assert!(DegradationState::PeerStale.is_writable());
        assert!(!DegradationState::ReadOnlyAuditRequired.is_writable());
    }

    #[test]
    fn invalid_inputs_and_noncanonical_transitions_refuse() {
        for node in ["".into(), " node".into(), "node\n".into(), "n".repeat(257)] {
            assert!(
                DegradationEvent::new(
                    node,
                    0,
                    DegradationState::Running,
                    DegradationAction::Initialized
                )
                .is_err()
            );
        }
        for reason in [String::new(), "  \n".into(), "r".repeat(4097)] {
            assert!(
                DegradationEvent::new(
                    "n",
                    1,
                    DegradationState::Running,
                    DegradationAction::AuditRequired { reason }
                )
                .is_err()
            );
        }
        assert!(
            DegradationEvent::new(
                "n",
                1,
                DegradationState::Running,
                DegradationAction::Initialized
            )
            .is_err()
        );
        assert!(
            DegradationEvent::new(
                "n",
                0,
                DegradationState::Running,
                DegradationAction::PeerStale {
                    peer_id: "p".into()
                }
            )
            .is_err()
        );
        assert!(
            DegradationEvent::new(
                "n",
                1,
                DegradationState::Running,
                DegradationAction::Recovered {
                    clearance_digest: Digest32([0; 32])
                }
            )
            .is_err()
        );
    }

    #[test]
    fn truncation_crc_hostile_lengths_and_repaired_crc_downgrades_refuse() {
        let event = DegradationEvent::new(
            "n",
            1,
            DegradationState::ReadOnlyAuditRequired,
            DegradationAction::PeerStale {
                peer_id: "p".into(),
            },
        )
        .unwrap();
        let bytes = event.to_bytes().unwrap();
        for end in 0..bytes.len() {
            assert!(DegradationEvent::from_bytes(&bytes[..end]).is_err());
        }
        let mut damaged = bytes.clone();
        damaged[14] ^= 1;
        assert!(matches!(
            DegradationEvent::from_bytes(&damaged),
            Err(DegradationCodecError::Codec(CodecError::CrcMismatch { .. }))
        ));
        // Node length, before-state, after-state, action, and trailing payload are independently checked.
        for (offset, value) in [(10, 255), (23, 255), (24, 0), (25, 255)] {
            let mut damaged = bytes.clone();
            damaged[offset] = value;
            let tail = damaged.len() - 4;
            let crc = crc32c(&damaged[..tail]);
            damaged[tail..].copy_from_slice(&crc.to_le_bytes());
            assert!(
                DegradationEvent::from_bytes(&damaged).is_err(),
                "offset {offset}"
            );
        }
        let mut trailing = bytes.clone();
        trailing.insert(trailing.len() - 4, 0);
        let tail = trailing.len() - 4;
        let crc = crc32c(&trailing[..tail]);
        trailing[tail..].copy_from_slice(&crc.to_le_bytes());
        assert!(matches!(
            DegradationEvent::from_bytes(&trailing),
            Err(DegradationCodecError::Codec(CodecError::TrailingBytes(1)))
        ));
    }
}
