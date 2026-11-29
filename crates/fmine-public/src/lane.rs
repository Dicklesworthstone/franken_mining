//! Determinism: BitwisePortable
//!
//! Public-lane separation, `public-lane` build profile enforcement, signed human no-private-access
//! attestations (`R7-C136`, `R7-C137`), `GATE-DATA-01` freeze and default-retirement lifecycle,
//! and the `G-HALL-5` public-renderer sensitivity guard (`BD-069`, plan §31.1).
//!
//! ## Core Guarantees (§31.1)
//! 1. **No private-access author in the lane (`R7-C136`, `R7-C137`).** Every public-lane author
//!    presents a signed human first-party macaroon bound by `Caveat::EffectDigest` to their
//!    canonical `PLAA` v1 attestation confirming `on_insider_list == false`,
//!    `party_to_data_agreement == false`, and `received_non_public_info == false`, AND is
//!    cross-checked against any known issuer MNPI wall insider roster (`AccessLog`).
//! 2. **AI agents cannot sign no-access attestations (§31.1).** Any `PrincipalKind::Agent` or
//!    `PrincipalKind::Service` signer is refused with `FMINE-REF-304` (exit 7).
//! 3. **`GATE-DATA-01` freeze and default retirement (§31.1).** Once an issuer crosses
//!    `GATE-DATA-01`, retirement is the default whenever no eligible walled human author set
//!    exists. Retired lanes admit ONLY reproducing already-published values and scoring
//!    pre-registered FY2026 forecasts; new public-lane analysis is refused (`FMINE-REF-301`).
//! 4. **Public renderer guard (`G-HALL-5`).** Non-public `Confidentiality` labels and internal
//!    sensitivity blocks are unconditionally refused (`FMINE-REF-301`, exit 7).

use std::collections::BTreeSet;

use fmine_authz::macaroon::{Caveat, FmKeyRing, Macaroon, PrincipalKind};
use fmine_authz::wall::AccessLog;
use fmine_claim::Confidentiality;
use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_evidence::{Refusal, RefusalCode};

/// Whether this binary/crate was compiled with the isolated `public-lane` build profile (`BD-069`).
pub const PUBLIC_LANE_BUILD_PROFILE: bool = cfg!(feature = "public-lane");

/// Canonical build profile tag recorded in every [`PublicLaneReceipt`].
#[must_use]
pub const fn build_profile_name() -> &'static str {
    if PUBLIC_LANE_BUILD_PROFILE {
        "public-lane"
    } else {
        "standard"
    }
}

/// Refuses (`FMINE-REF-301`, exit 7) unless compiled with `--features public-lane` (`BD-069`).
pub fn enforce_public_build_profile() -> Result<(), Refusal> {
    if PUBLIC_LANE_BUILD_PROFILE {
        Ok(())
    } else {
        Err(Refusal::new(
            RefusalCode::MnpiWall301,
            "strict public-lane execution requires a binary compiled with --features public-lane",
        ))
    }
}

/// Public-lane lifecycle state for a single issuer around `GATE-DATA-01` (plan §31.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicLaneLifecycle {
    /// Pre-`GATE-DATA-01`: open to verified walled human authors holding no private access.
    Open,
    /// Frozen at `GATE-DATA-01` and continued ONLY by a verified walled human author set with
    /// signed no-access attestations.
    FrozenAtGateData01 {
        frozen_at_ns: i64,
        last_registered_state_root: Digest32,
    },
    /// Default post-`GATE-DATA-01` disposition when no eligible walled human author exists (e.g.,
    /// AI agents cannot sign; one-owner team holds private access): limited strictly to reproducing
    /// already-published values and scoring pre-registered forecasts.
    Retired {
        retired_at_ns: i64,
        last_registered_state_root: Digest32,
        reason: String,
    },
}

impl PublicLaneLifecycle {
    /// Constructs the canonical post-`GATE-DATA-01` disposition per plan §31.1:
    /// retirement is the default whenever `has_eligible_walled_human_authors == false`.
    #[must_use]
    pub fn default_post_gate_data_01(
        at_ns: i64,
        last_registered_state_root: Digest32,
        has_eligible_walled_human_authors: bool,
    ) -> Self {
        if has_eligible_walled_human_authors {
            Self::FrozenAtGateData01 {
                frozen_at_ns: at_ns,
                last_registered_state_root,
            }
        } else {
            Self::Retired {
                retired_at_ns: at_ns,
                last_registered_state_root,
                reason: "default GATE-DATA-01 retirement: no eligible walled human author set"
                    .to_string(),
            }
        }
    }

    #[must_use]
    pub const fn tag(&self) -> u8 {
        match self {
            Self::Open => 1,
            Self::FrozenAtGateData01 { .. } => 2,
            Self::Retired { .. } => 3,
        }
    }
}

/// Kind of public-lane operation being authorized under [`PublicLaneLifecycle`] (§31.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicLaneActivity {
    /// Reproducing already-published issuer figures from the frozen registered state.
    PublishedValueReproduction,
    /// Scoring pre-registered FY2026 forecasts hashed before issuer release.
    PreRegisteredForecastScoring,
    /// Authoring new public-lane analysis, models, or registry additions.
    NewPublicAnalysis,
}

impl PublicLaneActivity {
    #[must_use]
    pub const fn tag(self) -> u8 {
        match self {
            Self::PublishedValueReproduction => 1,
            Self::PreRegisteredForecastScoring => 2,
            Self::NewPublicAnalysis => 3,
        }
    }
}

/// Signed human no-private-access attestation for a public-lane author (`BD-069`, §31.1,
/// `R7-C136`, `R7-C137`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorAccessAttestation {
    /// Human author identifier; must match `Caveat::Principal { kind: Human, id }` on `token`.
    pub author_id: String,
    /// Canonical issuer slug (e.g. `"barrick"`, `"newmont"`).
    pub issuer: String,
    /// Whether the author is on any insider list of `issuer` (MUST be `false`).
    pub on_insider_list: bool,
    /// Whether the author is party to any private data agreement with `issuer` (MUST be `false`).
    pub party_to_data_agreement: bool,
    /// Whether the author has received non-public information of `issuer` (MUST be `false`).
    pub received_non_public_info: bool,
    /// Attestation issuance timestamp, ns since Unix epoch, UTC.
    pub attested_at_ns: i64,
    /// Attestation expiry timestamp, ns since Unix epoch, UTC (inclusive).
    pub expires_at_ns: i64,
    /// First-party macaroon cryptographically bound to `attestation_digest()` via `EffectDigest`.
    pub token: Macaroon,
}

impl AuthorAccessAttestation {
    /// Canonical SHA-256 digest of the `FMNE` `PLAA` v1 attestation body (excluding `token`).
    #[must_use]
    pub fn attestation_digest(&self) -> Digest32 {
        compute_attestation_digest(
            &self.author_id,
            &self.issuer,
            self.on_insider_list,
            self.party_to_data_agreement,
            self.received_non_public_info,
            self.attested_at_ns,
            self.expires_at_ns,
        )
    }

    /// Mints and cryptographically binds a compliant human no-private-access attestation.
    pub fn sign_no_access(
        keyring: &FmKeyRing,
        token_id: impl Into<String>,
        author_id: impl Into<String>,
        issuer: impl Into<String>,
        attested_at_ns: i64,
        expires_at_ns: i64,
    ) -> Result<Self, Refusal> {
        let author_id = author_id.into();
        let issuer = issuer.into();
        check_clean_id("author_id", &author_id)?;
        check_clean_id("issuer", &issuer)?;
        if expires_at_ns < attested_at_ns {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "attestation expires_at_ns ({expires_at_ns}) < attested_at_ns ({attested_at_ns})"
                ),
            ));
        }
        let digest = compute_attestation_digest(
            &author_id,
            &issuer,
            false,
            false,
            false,
            attested_at_ns,
            expires_at_ns,
        );
        let token = keyring
            .mint(
                token_id,
                format!("fmine://public-lane/{issuer}"),
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: author_id.clone(),
                    },
                    Caveat::Scope("public_read".to_string()),
                    Caveat::IssuedAtNs(attested_at_ns),
                    Caveat::ExpiresAtNs(expires_at_ns),
                    Caveat::EffectDigest(digest.0),
                ],
            )
            .map_err(|e| e.to_refusal())?;
        Ok(Self {
            author_id,
            issuer,
            on_insider_list: false,
            party_to_data_agreement: false,
            received_non_public_info: false,
            attested_at_ns,
            expires_at_ns,
            token,
        })
    }
}

/// Computes the canonical SHA-256 digest of a `PLAA` v1 attestation body without constructing a
/// placeholder token.
#[must_use]
pub fn compute_attestation_digest(
    author_id: &str,
    issuer: &str,
    on_insider_list: bool,
    party_to_data_agreement: bool,
    received_non_public_info: bool,
    attested_at_ns: i64,
    expires_at_ns: i64,
) -> Digest32 {
    let mut enc = Encoder::new_frame(*b"PLAA", 1);
    enc.put_str(author_id);
    enc.put_str(issuer);
    enc.put_u8(u8::from(on_insider_list));
    enc.put_u8(u8::from(party_to_data_agreement));
    enc.put_u8(u8::from(received_non_public_info));
    enc.put_i64(attested_at_ns);
    enc.put_i64(expires_at_ns);
    sha256(&enc.finish())
}

/// Extracts the union of all insider principal IDs across `wall_ids` from a verified [`AccessLog`]
/// (`BD-093` -> `BD-069` bridge). Refuses (`FMINE-REF-505`) if the access log hash chain is broken.
pub fn insider_roster_from_access_log(
    log: &AccessLog,
    wall_ids: &[&str],
) -> Result<BTreeSet<String>, Refusal> {
    if !log.verify_chain() {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "AccessLog hash chain verification failed while building issuer insider roster",
        ));
    }
    let mut insiders = BTreeSet::new();
    for wall_id in wall_ids {
        for pid in log.insider_principals_for_wall(wall_id) {
            insiders.insert(pid);
        }
    }
    Ok(insiders)
}

/// Extracts EVERY principal ID with an `Allowed` access event touching ANY MNPI wall in a verified
/// [`AccessLog`], preventing callers from accidentally omitting a newly opened wall from the
/// public-lane exclusion roster. Refuses (`FMINE-REF-505`) if the hash chain is broken.
pub fn all_insider_principals_from_access_log(
    log: &AccessLog,
) -> Result<BTreeSet<String>, Refusal> {
    if !log.verify_chain() {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "AccessLog hash chain verification failed while building full insider roster",
        ));
    }
    let mut insiders = BTreeSet::new();
    for ev in log.events() {
        if ev.decision == fmine_authz::wall::AccessDecision::Allowed && !ev.walls_touched.is_empty()
        {
            insiders.insert(ev.principal_id.clone());
        }
    }
    Ok(insiders)
}

/// Policy knobs for [`verify_public_lane_access`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicLanePolicy {
    /// When `true`, refuses unless compiled with `--features public-lane` (`BD-069`).
    pub require_public_build_profile: bool,
}

impl PublicLanePolicy {
    #[must_use]
    pub const fn strict() -> Self {
        Self {
            require_public_build_profile: true,
        }
    }

    #[must_use]
    pub const fn standard() -> Self {
        Self {
            require_public_build_profile: false,
        }
    }
}

/// Canonical verifiable receipt emitted upon successful public-lane separation verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicLaneReceipt {
    pub issuer: String,
    pub build_profile: &'static str,
    pub lifecycle: PublicLaneLifecycle,
    pub activity: PublicLaneActivity,
    pub verified_human_authors: Vec<String>,
    pub verified_at_ns: i64,
    pub receipt_digest: Digest32,
}

/// Verifies a single [`AuthorAccessAttestation`] for `expected_issuer` at `now_ns` against
/// `keyring` and `issuer_insider_roster` (`BD-069`, §31.1, `R7-C136`, `R7-C137`).
pub fn verify_author_attestation(
    keyring: &FmKeyRing,
    att: &AuthorAccessAttestation,
    expected_issuer: &str,
    issuer_insider_roster: &BTreeSet<String>,
    now_ns: i64,
) -> Result<(), Refusal> {
    check_clean_id("author_id", &att.author_id)?;
    check_clean_id("issuer", &att.issuer)?;
    check_clean_id("expected_issuer", expected_issuer)?;

    if att.issuer != expected_issuer {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            format!(
                "attestation for author '{}' targets issuer '{}', expected '{expected_issuer}'",
                att.author_id, att.issuer
            ),
        ));
    }
    if att.expires_at_ns < att.attested_at_ns
        || now_ns < att.attested_at_ns
        || now_ns > att.expires_at_ns
    {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            format!(
                "attestation for author '{}' is outside its valid window [{}, {}] at {now_ns}",
                att.author_id, att.attested_at_ns, att.expires_at_ns
            ),
        ));
    }

    // 1. Verify HMAC chain, non-zero signature (S3b), and first-party-only caveats (S3c).
    keyring.verify(&att.token).map_err(|e| e.to_refusal())?;

    // 2. Inspect caveats strictly: Human principal, Scope("public_read") ONLY, zero private/wall
    //    caveats, valid temporal bounds, and exact EffectDigest binding to attestation body.
    let mut principal: Option<(PrincipalKind, &str)> = None;
    let mut has_public_read = false;
    let mut token_issued: Option<i64> = None;
    let mut token_expires: Option<i64> = None;
    let mut matched_digest = false;
    let expected_digest = att.attestation_digest();

    for caveat in &att.token.caveats {
        match caveat {
            Caveat::Principal { kind, id } => {
                if principal.replace((*kind, id.as_str())).is_some() {
                    return Err(Refusal::new(
                        RefusalCode::DigestMismatch505,
                        "attestation token carries multiple Principal caveats",
                    ));
                }
            }
            Caveat::Scope(s) if s == "public_read" => {
                has_public_read = true;
            }
            Caveat::Scope(other) => {
                return Err(Refusal::new(
                    RefusalCode::MnpiWall301,
                    format!(
                        "public-lane author '{}' token carries non-public scope '{other}'",
                        att.author_id
                    ),
                ));
            }
            Caveat::Site(_)
            | Caveat::Venture(_)
            | Caveat::MnpiWall(_)
            | Caveat::MnpiRelease
            | Caveat::CrossVenture => {
                return Err(Refusal::new(
                    RefusalCode::MnpiWall301,
                    format!(
                        "public-lane author '{}' token carries private site, venture, or MNPI capability",
                        att.author_id
                    ),
                ));
            }
            Caveat::IssuedAtNs(ns) => {
                token_issued = Some(token_issued.map_or(*ns, |p| p.max(*ns)));
            }
            Caveat::ExpiresAtNs(ns) => {
                token_expires = Some(token_expires.map_or(*ns, |p| p.min(*ns)));
            }
            Caveat::EffectDigest(bytes) => {
                if bytes == &expected_digest.0 {
                    matched_digest = true;
                } else {
                    return Err(Refusal::new(
                        RefusalCode::DigestMismatch505,
                        format!(
                            "attestation EffectDigest mismatch for author '{}' (body tampered)",
                            att.author_id
                        ),
                    ));
                }
            }
            Caveat::Residency(_) | Caveat::SingleUseNonce(_) => {}
        }
    }

    let Some((kind, id)) = principal else {
        return Err(Refusal::new(
            RefusalCode::MissingHumanToken304,
            "attestation token missing Principal caveat",
        ));
    };
    // §31.1: AI agents and services cannot sign public-lane no-access attestations.
    if kind != PrincipalKind::Human {
        return Err(Refusal::new(
            RefusalCode::MissingHumanToken304,
            format!(
                "non-human principal ({kind:?} '{id}') cannot sign public-lane no-access attestation (§31.1)"
            ),
        ));
    }
    if id != att.author_id {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            format!(
                "attestation token principal '{id}' does not match author_id '{}'",
                att.author_id
            ),
        ));
    }
    if !has_public_read {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            format!(
                "public-lane author '{}' token must carry Scope(\"public_read\")",
                att.author_id
            ),
        ));
    }
    if !matched_digest {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            format!(
                "attestation token for author '{}' missing EffectDigest binding",
                att.author_id
            ),
        ));
    }
    if let (Some(i), Some(e)) = (token_issued, token_expires)
        && i > e
    {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            "attestation token has contradictory temporal bounds",
        ));
    }
    if token_issued.is_some_and(|i| now_ns < i) || token_expires.is_some_and(|e| now_ns > e) {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            format!(
                "attestation token for author '{}' is expired or not yet valid at {now_ns}",
                att.author_id
            ),
        ));
    }

    // 3. Enforce R7-C136 / R7-C137: zero private-access authors in the lane.
    if att.on_insider_list || att.party_to_data_agreement || att.received_non_public_info {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            format!(
                "private-access author '{}' refused in public lane for '{expected_issuer}' \
                 (insider_list={}, data_agreement={}, non_public_info={})",
                att.author_id,
                att.on_insider_list,
                att.party_to_data_agreement,
                att.received_non_public_info
            ),
        ));
    }
    if issuer_insider_roster.contains(&att.author_id) {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            format!(
                "author '{}' appears on an active MNPI insider roster for '{expected_issuer}' and is barred from the public lane",
                att.author_id
            ),
        ));
    }

    Ok(())
}

/// Verifies public-lane separation for `issuer` under `lifecycle`, `activity`, `policy`, and the
/// supplied `attestations` (`BD-069`, §31.1).
///
/// Guarantees:
/// - If `policy.require_public_build_profile` is set, refuses unless `--features public-lane` is active.
/// - Every supplied attestation is strictly verified (zero private-access authors, zero AI agents).
/// - Duplicate `author_id` entries refuse (`FMINE-REF-109`).
/// - Under [`PublicLaneLifecycle::Retired`], [`PublicLaneActivity::NewPublicAnalysis`] is refused;
///   only `PublishedValueReproduction` and `PreRegisteredForecastScoring` are admitted.
/// - Under [`PublicLaneLifecycle::Open`] or [`PublicLaneLifecycle::FrozenAtGateData01`],
///   [`PublicLaneActivity::NewPublicAnalysis`] requires at least one verified walled human author.
#[allow(clippy::too_many_arguments)]
pub fn verify_public_lane_access(
    keyring: &FmKeyRing,
    issuer: &str,
    lifecycle: &PublicLaneLifecycle,
    activity: PublicLaneActivity,
    policy: PublicLanePolicy,
    attestations: &[AuthorAccessAttestation],
    issuer_insider_roster: &BTreeSet<String>,
    now_ns: i64,
) -> Result<PublicLaneReceipt, Refusal> {
    check_clean_id("issuer", issuer)?;
    if policy.require_public_build_profile {
        enforce_public_build_profile()?;
    }

    match lifecycle {
        PublicLaneLifecycle::Open => {}
        PublicLaneLifecycle::FrozenAtGateData01 { frozen_at_ns, .. } => {
            if now_ns < *frozen_at_ns {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "evaluation time {now_ns} precedes GATE-DATA-01 freeze time {frozen_at_ns}"
                    ),
                ));
            }
        }
        PublicLaneLifecycle::Retired {
            retired_at_ns,
            reason,
            ..
        } => {
            if reason.trim().is_empty() {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "retired public-lane lifecycle requires a non-empty reason",
                ));
            }
            if now_ns < *retired_at_ns {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "evaluation time {now_ns} precedes public-lane retirement time {retired_at_ns}"
                    ),
                ));
            }
            if activity == PublicLaneActivity::NewPublicAnalysis {
                return Err(Refusal::new(
                    RefusalCode::MnpiWall301,
                    format!(
                        "public lane for '{issuer}' is retired ({reason}); only PublishedValueReproduction \
                         and PreRegisteredForecastScoring are permitted"
                    ),
                ));
            }
        }
    }

    let mut verified_authors = BTreeSet::new();
    for att in attestations {
        verify_author_attestation(keyring, att, issuer, issuer_insider_roster, now_ns)?;
        // §31.1: post-GATE-DATA-01 NewPublicAnalysis requires attestations signed at or after the
        // GATE-DATA-01 freeze boundary so stale pre-data-room attestations cannot bypass walling.
        if let PublicLaneLifecycle::FrozenAtGateData01 { frozen_at_ns, .. } = lifecycle
            && activity == PublicLaneActivity::NewPublicAnalysis
            && att.attested_at_ns < *frozen_at_ns
        {
            return Err(Refusal::new(
                RefusalCode::MnpiWall301,
                format!(
                    "author '{}' attestation at {} precedes GATE-DATA-01 freeze {}; re-attestation required (§31.1)",
                    att.author_id, att.attested_at_ns, frozen_at_ns
                ),
            ));
        }
        if !verified_authors.insert(att.author_id.clone()) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "duplicate public-lane attestation for author '{}'",
                    att.author_id
                ),
            ));
        }
    }

    if activity == PublicLaneActivity::NewPublicAnalysis && verified_authors.is_empty() {
        return Err(Refusal::new(
            RefusalCode::MissingHumanToken304,
            format!(
                "new public-lane analysis for '{issuer}' requires at least one signed human no-access attestation (§31.1)"
            ),
        ));
    }

    let verified_human_authors: Vec<String> = verified_authors.into_iter().collect();
    let build_profile = build_profile_name();

    let mut enc = Encoder::new_frame(*b"PLLA", 1);
    enc.put_str(issuer);
    enc.put_str(build_profile);
    enc.put_u8(lifecycle.tag());
    match lifecycle {
        PublicLaneLifecycle::Open => {}
        PublicLaneLifecycle::FrozenAtGateData01 {
            frozen_at_ns,
            last_registered_state_root,
        } => {
            enc.put_i64(*frozen_at_ns);
            enc.put_fixed(&last_registered_state_root.0);
        }
        PublicLaneLifecycle::Retired {
            retired_at_ns,
            last_registered_state_root,
            reason,
        } => {
            enc.put_i64(*retired_at_ns);
            enc.put_fixed(&last_registered_state_root.0);
            enc.put_str(reason);
        }
    }
    enc.put_u8(activity.tag());
    enc.put_i64(now_ns);
    enc.put_u32(verified_human_authors.len() as u32);
    for a in &verified_human_authors {
        enc.put_str(a);
    }
    let receipt_digest = blake3_hash(&enc.finish());

    Ok(PublicLaneReceipt {
        issuer: issuer.to_string(),
        build_profile,
        lifecycle: lifecycle.clone(),
        activity,
        verified_human_authors,
        verified_at_ns: now_ns,
        receipt_digest,
    })
}

/// Guard `G-HALL-5` (plan §31.1): refuses any non-public `Confidentiality` label or internal
/// sensitivity block from reaching a public renderer (`FMINE-REF-301`, exit 7).
pub fn enforce_g_hall_5_public_renderer(
    label: &Confidentiality,
    contains_internal_sensitivity: bool,
) -> Result<(), Refusal> {
    if !label.is_public() {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            "G-HALL-5: non-public confidentiality label refused at public renderer boundary",
        ));
    }
    if contains_internal_sensitivity {
        return Err(Refusal::new(
            RefusalCode::MnpiWall301,
            "G-HALL-5: internal sensitivity content refused at public renderer boundary",
        ));
    }
    Ok(())
}

fn check_clean_id(field: &str, value: &str) -> Result<(), Refusal> {
    if value.is_empty()
        || value.len() > 128
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "invalid {field}: must be 1..=128 non-control characters without outer whitespace"
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use fmine_authz::macaroon::{KeyId, SecretKey};
    use fmine_authz::wall::{AccessAction, AccessDecision, compile_clearance};
    use fmine_claim::LabelRegistry;

    fn test_ring() -> FmKeyRing {
        FmKeyRing::with_derived_retired(
            KeyId::new("k-pub-lane-1").expect("id"),
            SecretKey::from_bytes([0x55; 32], "active").expect("key"),
            b"bd-069-lane-separation",
        )
        .expect("ring")
    }

    #[test]
    fn test_bd069_verified_walled_human_author_succeeds_and_receipt_is_deterministic() {
        let ring = test_ring();
        let att = AuthorAccessAttestation::sign_no_access(
            &ring,
            "att-1",
            "walled-analyst-alice",
            "barrick",
            1_000,
            10_000,
        )
        .expect("sign");

        let roster = BTreeSet::new();
        let r1 = verify_public_lane_access(
            &ring,
            "barrick",
            &PublicLaneLifecycle::Open,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::standard(),
            std::slice::from_ref(&att),
            &roster,
            2_000,
        )
        .expect("verified");
        let r2 = verify_public_lane_access(
            &ring,
            "barrick",
            &PublicLaneLifecycle::Open,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::standard(),
            std::slice::from_ref(&att),
            &roster,
            2_000,
        )
        .expect("verified repeat");
        assert_eq!(r1, r2);
        assert_eq!(r1.verified_human_authors, vec!["walled-analyst-alice"]);

        // Strict build profile enforcement matches the compile-time feature flag.
        let strict = verify_public_lane_access(
            &ring,
            "barrick",
            &PublicLaneLifecycle::Open,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::strict(),
            &[att],
            &roster,
            2_000,
        );
        if PUBLIC_LANE_BUILD_PROFILE {
            assert_eq!(
                strict.expect("public-lane profile ok").build_profile,
                "public-lane"
            );
        } else {
            let err = strict.expect_err("standard profile refused under strict policy");
            assert_eq!((err.code, err.exit_code), ("FMINE-REF-301", 7));
        }
    }

    #[test]
    fn test_bd069_refuses_private_access_authors_agents_tampering_and_insider_roster_hits() {
        let ring = test_ring();
        let roster = BTreeSet::new();

        // 1. Author admitting any of the three R7-C136/R7-C137 private-access flags is refused!
        for (insider, data_agr, non_pub) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let mut att = AuthorAccessAttestation::sign_no_access(
                &ring,
                "att-priv",
                "bob-private",
                "barrick",
                1_000,
                10_000,
            )
            .expect("sign");
            att.on_insider_list = insider;
            att.party_to_data_agreement = data_agr;
            att.received_non_public_info = non_pub;
            // Re-sign honestly with the true flags so EffectDigest passes and private-access gate triggers!
            let digest = att.attestation_digest();
            att.token = ring
                .mint(
                    "att-priv-signed",
                    "fmine://public-lane/barrick",
                    vec![
                        Caveat::Principal {
                            kind: PrincipalKind::Human,
                            id: "bob-private".to_string(),
                        },
                        Caveat::Scope("public_read".to_string()),
                        Caveat::IssuedAtNs(1_000),
                        Caveat::ExpiresAtNs(10_000),
                        Caveat::EffectDigest(digest.0),
                    ],
                )
                .expect("mint");
            let err = verify_public_lane_access(
                &ring,
                "barrick",
                &PublicLaneLifecycle::Open,
                PublicLaneActivity::NewPublicAnalysis,
                PublicLanePolicy::standard(),
                &[att],
                &roster,
                2_000,
            )
            .expect_err("private-access author MUST be refused");
            assert_eq!((err.code, err.exit_code), ("FMINE-REF-301", 7));
        }

        // 2. AI agent cannot sign no-access attestation (§31.1 -> FMINE-REF-304, exit 7).
        let mut agent_att = AuthorAccessAttestation::sign_no_access(
            &ring,
            "att-agent",
            "agent-claude",
            "barrick",
            1_000,
            10_000,
        )
        .expect("sign");
        let agent_digest = agent_att.attestation_digest();
        agent_att.token = ring
            .mint(
                "tok-agent-att",
                "fmine://public-lane/barrick",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Agent,
                        id: "agent-claude".to_string(),
                    },
                    Caveat::Scope("public_read".to_string()),
                    Caveat::IssuedAtNs(1_000),
                    Caveat::ExpiresAtNs(10_000),
                    Caveat::EffectDigest(agent_digest.0),
                ],
            )
            .expect("mint");
        let err_agent = verify_public_lane_access(
            &ring,
            "barrick",
            &PublicLaneLifecycle::Open,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::standard(),
            &[agent_att],
            &roster,
            2_000,
        )
        .expect_err("AI agent cannot sign");
        assert_eq!((err_agent.code, err_agent.exit_code), ("FMINE-REF-304", 7));

        // 3. Author who lies on self-attestation (`on_insider_list = false`) is caught by the
        //    hash-chained AccessLog insider roster from BD-093!
        let reg = LabelRegistry::new(["ngm"], ["W-DRILL-26"]).expect("reg");
        let insider_tok = ring
            .mint(
                "tok-ins",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "stealth-insider".to_string(),
                    },
                    Caveat::MnpiWall("W-DRILL-26".to_string()),
                ],
            )
            .expect("mint");
        let ins_clear = compile_clearance(&ring, &insider_tok, &reg, 1_500).expect("compile");
        let mut access_log = AccessLog::new();
        access_log.record(
            1_500,
            &ins_clear,
            AccessAction::ReadObject,
            "hole-rd-99",
            vec!["W-DRILL-26".to_string()],
            Vec::new(),
            AccessDecision::Allowed,
        );
        let live_roster = insider_roster_from_access_log(&access_log, &["W-DRILL-26"])
            .expect("roster from access log");
        let false_clean = AuthorAccessAttestation::sign_no_access(
            &ring,
            "att-stealth",
            "stealth-insider",
            "barrick",
            1_000,
            10_000,
        )
        .expect("sign");
        let err_roster = verify_public_lane_access(
            &ring,
            "barrick",
            &PublicLaneLifecycle::Open,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::standard(),
            &[false_clean],
            &live_roster,
            2_000,
        )
        .expect_err("AccessLog insider MUST be refused");
        assert_eq!(
            (err_roster.code, err_roster.exit_code),
            ("FMINE-REF-301", 7)
        );

        // 4. Tampering attestation issuer after signing fails EffectDigest binding (FMINE-REF-505).
        let mut tampered = AuthorAccessAttestation::sign_no_access(
            &ring, "att-tamp", "alice", "newmont", 1_000, 10_000,
        )
        .expect("sign");
        tampered.issuer = "barrick".to_string();
        let err_tamp = verify_author_attestation(&ring, &tampered, "barrick", &roster, 2_000)
            .expect_err("tampered body refused");
        assert_eq!(err_tamp.code, "FMINE-REF-505");

        // 5. Author token carrying an MNPI wall caveat is refused (FMINE-REF-301).
        let mut wall_att = AuthorAccessAttestation::sign_no_access(
            &ring,
            "att-wall",
            "walled-leak",
            "barrick",
            1_000,
            10_000,
        )
        .expect("sign");
        wall_att.token = wall_att
            .token
            .attenuate(Caveat::MnpiWall("W-DRILL-26".to_string()))
            .expect("attenuate");
        let err_wall = verify_author_attestation(&ring, &wall_att, "barrick", &roster, 2_000)
            .expect_err("wall caveat refused");
        assert_eq!((err_wall.code, err_wall.exit_code), ("FMINE-REF-301", 7));
    }

    #[test]
    fn test_bd069_gate_data_01_default_retirement_and_g_hall_5_renderer_guard() {
        let ring = test_ring();
        let roster = BTreeSet::new();
        let root = Digest32([0xAB; 32]);

        // Default post-GATE-DATA-01 with no eligible human author is Retired.
        let retired = PublicLaneLifecycle::default_post_gate_data_01(5_000, root, false);
        assert!(matches!(retired, PublicLaneLifecycle::Retired { .. }));

        // Retired lane allows PublishedValueReproduction and PreRegisteredForecastScoring with no new author...
        verify_public_lane_access(
            &ring,
            "barrick",
            &retired,
            PublicLaneActivity::PublishedValueReproduction,
            PublicLanePolicy::standard(),
            &[],
            &roster,
            6_000,
        )
        .expect("reproduction allowed when retired");
        verify_public_lane_access(
            &ring,
            "barrick",
            &retired,
            PublicLaneActivity::PreRegisteredForecastScoring,
            PublicLanePolicy::standard(),
            &[],
            &roster,
            6_000,
        )
        .expect("forecast scoring allowed when retired");
        // ...but ALWAYS refuses NewPublicAnalysis even with a valid attestation!
        let att = AuthorAccessAttestation::sign_no_access(
            &ring, "att-post", "alice", "barrick", 1_000, 10_000,
        )
        .expect("sign");
        let err_retired = verify_public_lane_access(
            &ring,
            "barrick",
            &retired,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::standard(),
            std::slice::from_ref(&att),
            &roster,
            6_000,
        )
        .expect_err("retired lane refuses new analysis");
        assert_eq!(
            (err_retired.code, err_retired.exit_code),
            ("FMINE-REF-301", 7)
        );

        // FrozenAtGateData01 allows NewPublicAnalysis ONLY with verified post-freeze walled human author(s).
        let frozen = PublicLaneLifecycle::default_post_gate_data_01(5_000, root, true);
        assert!(matches!(
            frozen,
            PublicLaneLifecycle::FrozenAtGateData01 { .. }
        ));
        assert_eq!(
            verify_public_lane_access(
                &ring,
                "barrick",
                &frozen,
                PublicLaneActivity::NewPublicAnalysis,
                PublicLanePolicy::standard(),
                &[],
                &roster,
                6_000,
            )
            .expect_err("empty author set refused")
            .code,
            "FMINE-REF-304"
        );
        // Stale pre-GATE-DATA-01 attestation (attested_at_ns = 1_000 < frozen_at_ns = 5_000) is REFUSED!
        assert_eq!(
            verify_public_lane_access(
                &ring,
                "barrick",
                &frozen,
                PublicLaneActivity::NewPublicAnalysis,
                PublicLanePolicy::standard(),
                std::slice::from_ref(&att),
                &roster,
                6_000,
            )
            .expect_err("stale pre-GATE-DATA-01 attestation must be refused")
            .code,
            "FMINE-REF-301"
        );
        // Post-freeze re-attestation (attested_at_ns = 5_500 >= frozen_at_ns = 5_000) is admitted.
        let post_freeze_att = AuthorAccessAttestation::sign_no_access(
            &ring,
            "att-post-freeze",
            "alice",
            "barrick",
            5_500,
            10_000,
        )
        .expect("sign post-freeze");
        verify_public_lane_access(
            &ring,
            "barrick",
            &frozen,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::standard(),
            &[post_freeze_att],
            &roster,
            6_000,
        )
        .expect("post-freeze walled human author admitted under FrozenAtGateData01");

        // Verify all_insider_principals_from_access_log captures every walled insider across any wall.
        let reg = LabelRegistry::new(["ngm"], ["W-NEW-99"]).expect("reg");
        let ins_tok = ring
            .mint(
                "tok-any-wall",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "hidden-wall-insider".to_string(),
                    },
                    Caveat::MnpiWall("W-NEW-99".to_string()),
                ],
            )
            .expect("mint");
        let ins_clear = compile_clearance(&ring, &ins_tok, &reg, 5_600).expect("compile");
        let mut any_log = AccessLog::new();
        any_log.record(
            5_600,
            &ins_clear,
            AccessAction::ReadObject,
            "obj-1",
            vec!["W-NEW-99".to_string()],
            Vec::new(),
            AccessDecision::Allowed,
        );
        let full_roster = all_insider_principals_from_access_log(&any_log).expect("full roster");
        assert!(full_roster.contains("hidden-wall-insider"));

        // G-HALL-5 public renderer guard.
        enforce_g_hall_5_public_renderer(&Confidentiality::public(), false).expect("public clean");
        assert_eq!(
            enforce_g_hall_5_public_renderer(&Confidentiality::internal(), false)
                .expect_err("internal refused")
                .code,
            "FMINE-REF-301"
        );
        assert_eq!(
            enforce_g_hall_5_public_renderer(&Confidentiality::public(), true)
                .expect_err("internal sensitivity block refused")
                .code,
            "FMINE-REF-301"
        );
    }
}
