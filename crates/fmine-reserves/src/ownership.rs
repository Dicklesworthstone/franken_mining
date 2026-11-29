//! Determinism: BitwisePortable
//!
//! Bitemporal ownership register ([`OwnershipRef`], [`OwnershipTimeline`]) and tenure claims with
//! guard `G-HALL-6` ([`TenureClaim`], [`evaluate_tenure_g_hall_6`]) (`BD-294`, plan §24.3, §24.9).
//!
//! ## Key Domain Invariants
//! - Equity shares, economic benefit shares, and capex funding shares each conserve to EXACT `1`
//!   (100%) in reduced rational arithmetic ([`ExactRatio`]), refusing gaps with `FMINE-REF-101`.
//! - Control ([`ControlBasis`]) is represented separately from economic interest.
//! - Free-carried interests carry `capex_funding_share == 0` while funded partners absorb the
//!   carried capex exactly (e.g., Reko Diq: Barrick `5/9`, Federal SOEs `5/18`, Balochistan funded
//!   `1/6`, Balochistan free-carried `0`, sum = `1` exact; FACT E302–E303).
//! - Series crossing an ownership change split per interval (`OwnershipTimeline::segment_series`),
//!   and disagreeing published documents are flagged [`OwnershipConflictState::Conflicted`].
//! - Guard `G-HALL-6` highlights any scheduled reserve period exceeding a tenure expiry or
//!   depending on a permit whose state is not [`RenewalState::Granted`]; it NEVER decides or
//!   downgrades a resource/reserve classification (`decides_classification() == false`).

use std::collections::BTreeSet;

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash};

use crate::register::{DateYmd, ExactRatio, MAX_ITEMS, check_id, check_text, put_date, put_ratio};
use crate::{RESERVE_DISCLOSURE_CLAIM, ReservesError};

/// Inner frame tag for canonical [`OwnershipRef`] digest (`FMNE` `OWNR` v1).
pub const OWNERSHIP_TAG: [u8; 4] = *b"OWNR";
/// Inner frame tag for canonical [`TenureAssessment`] digest (`FMNE` `TNRG` v1).
pub const TENURE_ASSESSMENT_TAG: [u8; 4] = *b"TNRG";

/// Legal / institutional holder category (plan §24.3, §30.5 state-equity ventures).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HolderKind {
    ListedCorp,
    FederalSoe,
    ProvincialGovt,
    NationalGovt,
    LocalStakeholder,
    PrivateEntity,
    JointVentureVehicle,
}

impl HolderKind {
    const fn tag(self) -> u8 {
        match self {
            Self::ListedCorp => 1,
            Self::FederalSoe => 2,
            Self::ProvincialGovt => 3,
            Self::NationalGovt => 4,
            Self::LocalStakeholder => 5,
            Self::PrivateEntity => 6,
            Self::JointVentureVehicle => 7,
        }
    }
}

/// Capex / cash-flow funding basis for one holder slice (plan §24.3, E302–E303, E428–E432).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InterestBasis {
    /// Standard contributing / funded interest (funds pro-rata + any carried share).
    Funded,
    /// Free-carried interest: `capex_funding_share` MUST be zero (e.g., Balochistan 10% at Reko Diq).
    FreeCarried,
    /// Contractual economic-benefit split differing from nominal equity (e.g., New Porgera).
    EconomicBenefitSplit,
}

impl InterestBasis {
    const fn tag(self) -> u8 {
        match self {
            Self::Funded => 1,
            Self::FreeCarried => 2,
            Self::EconomicBenefitSplit => 3,
        }
    }
}

/// One holder slice inside an [`OwnershipRef`] interval (plan §24.3).
///
/// Separate `holder_id` + `basis` entries are permitted for one legal entity when it holds both a
/// funded tranche and a free-carried tranche (e.g., Balochistan 15% Funded + 10% FreeCarried at
/// Reko Diq; FACT E302–E303).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnershipInterest {
    pub holder_id: String,
    pub holder_kind: HolderKind,
    pub basis: InterestBasis,
    /// Nominal equity interest in `[0, 1]`.
    pub equity_share: ExactRatio,
    /// Economic benefit / distributable cash-flow share in `[0, 1]`.
    pub economic_share: ExactRatio,
    /// Capital-expenditure funding share in `[0, 1]` (must be `0` when `basis == FreeCarried`).
    pub capex_funding_share: ExactRatio,
}

impl OwnershipInterest {
    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("ownership.holder_id", &self.holder_id)?;
        for (name, val) in [
            ("equity_share", self.equity_share),
            ("economic_share", self.economic_share),
            ("capex_funding_share", self.capex_funding_share),
        ] {
            if val.is_negative() || val > ExactRatio::one() {
                return Err(ReservesError::invalid(
                    name,
                    format!(
                        "share for '{}' must lie in [0, 1], got {val}",
                        self.holder_id
                    ),
                ));
            }
        }
        if self.basis == InterestBasis::FreeCarried && !self.capex_funding_share.is_zero() {
            return Err(ReservesError::invalid(
                "ownership.capex_funding_share",
                format!(
                    "free-carried interest for '{}' must have capex_funding_share == 0, got {}",
                    self.holder_id, self.capex_funding_share
                ),
            ));
        }
        Ok(())
    }
}

/// Operational and governance control recorded separately from economic interest (plan §24.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlBasis {
    pub operator_id: String,
    /// Legal/accounting controlling party if one exists (`None` for joint control).
    pub controlling_party_id: Option<String>,
    /// True when operational/board control diverges from simple majority equity (e.g., New Porgera).
    pub separate_from_equity: bool,
    pub governance_note: String,
}

impl ControlBasis {
    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("control.operator_id", &self.operator_id)?;
        if let Some(c) = &self.controlling_party_id {
            check_id("control.controlling_party_id", c)?;
        }
        check_text("control.governance_note", &self.governance_note)
    }
}

/// Product offtake / marketing arrangement (plan §24.3; Veladero doré sales, E273).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfftakeArrangement {
    /// Partners take physical production in kind.
    InKind,
    /// Joint-venture operating entity sells directly to market.
    Entity,
    /// Named agent markets production for itself and/or partners (e.g., Barrick as agent for Shandong at Veladero).
    MarketingAgent {
        agent_id: String,
        principal_ids: Vec<String>,
    },
}

impl OfftakeArrangement {
    pub fn validate(&self) -> Result<(), ReservesError> {
        if let Self::MarketingAgent {
            agent_id,
            principal_ids,
        } = self
        {
            check_id("arrangement.agent_id", agent_id)?;
            if principal_ids.is_empty() || principal_ids.len() > MAX_ITEMS {
                return Err(ReservesError::invalid(
                    "arrangement.principal_ids",
                    "MarketingAgent requires at least one principal_id",
                ));
            }
            let mut seen_p = BTreeSet::new();
            for p in principal_ids {
                check_id("arrangement.principal_id", p)?;
                if !seen_p.insert(p.as_str()) {
                    return Err(ReservesError::invalid(
                        "arrangement.principal_ids",
                        format!("duplicate principal_id '{p}'"),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// One bitemporal ownership interval `[valid_from, valid_to)` for a deposit (`BD-294`, plan §24.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnershipRef {
    pub deposit_id: String,
    pub valid_from: DateYmd,
    /// Exclusive upper bound (`None` = active / open-ended).
    pub valid_to: Option<DateYmd>,
    pub interests: Vec<OwnershipInterest>,
    pub control_basis: ControlBasis,
    pub arrangement: OfftakeArrangement,
    /// Cited legal instrument or filing reference (e.g., `Porgera-PCA-2023-12-22`, `E273`).
    pub evidence_ref: String,
}

impl OwnershipRef {
    /// Validates interval bounds, per-slice constraints, and exact 100% conservation of equity,
    /// economic benefits, and capex funding shares (`FMINE-REF-101`).
    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("ownership.deposit_id", &self.deposit_id)?;
        self.valid_from.validate()?;
        if let Some(end) = self.valid_to {
            end.validate()?;
            if end <= self.valid_from {
                return Err(ReservesError::invalid(
                    "ownership.valid_to",
                    format!(
                        "valid_to {end} must strictly follow valid_from {}",
                        self.valid_from
                    ),
                ));
            }
        }
        if self.interests.is_empty() || self.interests.len() > MAX_ITEMS {
            return Err(ReservesError::invalid(
                "ownership.interests",
                "OwnershipRef requires at least one OwnershipInterest",
            ));
        }
        let mut seen = BTreeSet::new();
        let mut eq_sum = ExactRatio::zero();
        let mut econ_sum = ExactRatio::zero();
        let mut capex_sum = ExactRatio::zero();
        for slice in &self.interests {
            slice.validate()?;
            if !seen.insert((slice.holder_id.as_str(), slice.basis)) {
                return Err(ReservesError::invalid(
                    "ownership.interests",
                    format!(
                        "duplicate ({}, {:?}) slice in OwnershipRef",
                        slice.holder_id, slice.basis
                    ),
                ));
            }
            eq_sum = eq_sum.checked_add(slice.equity_share)?;
            econ_sum = econ_sum.checked_add(slice.economic_share)?;
            capex_sum = capex_sum.checked_add(slice.capex_funding_share)?;
        }
        if eq_sum != ExactRatio::one() {
            return Err(ReservesError::Conservation {
                detail: format!(
                    "deposit '{}' equity shares sum to {eq_sum}, expected 1",
                    self.deposit_id
                ),
            });
        }
        if econ_sum != ExactRatio::one() {
            return Err(ReservesError::Conservation {
                detail: format!(
                    "deposit '{}' economic shares sum to {econ_sum}, expected 1",
                    self.deposit_id
                ),
            });
        }
        if capex_sum != ExactRatio::one() {
            return Err(ReservesError::Conservation {
                detail: format!(
                    "deposit '{}' capex funding shares sum to {capex_sum}, expected 1",
                    self.deposit_id
                ),
            });
        }
        self.control_basis.validate()?;
        self.arrangement.validate()?;
        check_text("ownership.evidence_ref", &self.evidence_ref)
    }

    /// Returns `true` if `date` lies inside `[valid_from, valid_to)`.
    #[must_use]
    pub fn contains_date(&self, date: DateYmd) -> bool {
        date >= self.valid_from && self.valid_to.is_none_or(|end| date < end)
    }

    /// Total equity, economic, and capex funding shares aggregated across all tranches of `holder_id`.
    pub fn holder_totals(
        &self,
        holder_id: &str,
    ) -> Result<(ExactRatio, ExactRatio, ExactRatio), ReservesError> {
        let mut eq = ExactRatio::zero();
        let mut econ = ExactRatio::zero();
        let mut capex = ExactRatio::zero();
        for s in &self.interests {
            if s.holder_id == holder_id {
                eq = eq.checked_add(s.equity_share)?;
                econ = econ.checked_add(s.economic_share)?;
                capex = capex.checked_add(s.capex_funding_share)?;
            }
        }
        Ok((eq, econ, capex))
    }

    /// Deterministic `FMNE` `OWNR` v1 content digest.
    pub fn content_digest(&self) -> Result<Digest32, ReservesError> {
        self.validate()?;
        let mut enc = Encoder::new_frame(OWNERSHIP_TAG, 1);
        enc.put_str(&self.deposit_id);
        put_date(&mut enc, self.valid_from);
        match self.valid_to {
            None => enc.put_u8(0),
            Some(d) => {
                enc.put_u8(1);
                put_date(&mut enc, d);
            }
        }
        let mut sorted_interests: Vec<&OwnershipInterest> = self.interests.iter().collect();
        sorted_interests.sort_by(|a, b| {
            a.holder_id
                .cmp(&b.holder_id)
                .then_with(|| a.basis.cmp(&b.basis))
        });
        enc.put_u32(sorted_interests.len() as u32);
        for s in sorted_interests {
            enc.put_str(&s.holder_id);
            enc.put_u8(s.holder_kind.tag());
            enc.put_u8(s.basis.tag());
            put_ratio(&mut enc, s.equity_share);
            put_ratio(&mut enc, s.economic_share);
            put_ratio(&mut enc, s.capex_funding_share);
        }
        enc.put_str(&self.control_basis.operator_id);
        enc.put_str(
            self.control_basis
                .controlling_party_id
                .as_deref()
                .unwrap_or(""),
        );
        enc.put_u8(u8::from(self.control_basis.separate_from_equity));
        enc.put_str(&self.control_basis.governance_note);
        match &self.arrangement {
            OfftakeArrangement::InKind => enc.put_u8(1),
            OfftakeArrangement::Entity => enc.put_u8(2),
            OfftakeArrangement::MarketingAgent {
                agent_id,
                principal_ids,
            } => {
                let mut sorted_p: Vec<&str> = principal_ids.iter().map(String::as_str).collect();
                sorted_p.sort_unstable();
                enc.put_u8(3);
                enc.put_str(agent_id);
                enc.put_u32(sorted_p.len() as u32);
                for p in sorted_p {
                    enc.put_str(p);
                }
            }
        }
        enc.put_str(&self.evidence_ref);
        Ok(blake3_hash(&enc.finish()))
    }
}

/// Validated non-overlapping bitemporal ownership timeline for a deposit (`BD-294`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnershipTimeline {
    deposit_id: String,
    intervals: Vec<OwnershipRef>,
}

/// One time-bounded segment returned by [`OwnershipTimeline::segment_series`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesOwnershipSegment<'a> {
    pub segment_from: DateYmd,
    pub segment_to: DateYmd,
    pub ownership: &'a OwnershipRef,
}

impl OwnershipTimeline {
    /// Builds a validated timeline, refusing deposit mismatches, overlaps, or non-chronological intervals.
    pub fn new(deposit_id: &str, mut intervals: Vec<OwnershipRef>) -> Result<Self, ReservesError> {
        check_id("timeline.deposit_id", deposit_id)?;
        if intervals.is_empty() {
            return Err(ReservesError::invalid(
                "timeline.intervals",
                "OwnershipTimeline requires at least one interval",
            ));
        }
        intervals.sort_by_key(|r| r.valid_from);
        for r in &intervals {
            r.validate()?;
            if r.deposit_id != deposit_id {
                return Err(ReservesError::BasisMismatch {
                    detail: format!(
                        "OwnershipRef for '{}' does not belong to timeline '{deposit_id}'",
                        r.deposit_id
                    ),
                });
            }
        }
        for w in intervals.windows(2) {
            match w[0].valid_to {
                None => {
                    return Err(ReservesError::invalid(
                        "timeline.intervals",
                        format!(
                            "open-ended interval starting {} overlaps interval starting {}",
                            w[0].valid_from, w[1].valid_from
                        ),
                    ));
                }
                Some(end) if end > w[1].valid_from => {
                    return Err(ReservesError::invalid(
                        "timeline.intervals",
                        format!(
                            "interval ending {end} overlaps next interval starting {}",
                            w[1].valid_from
                        ),
                    ));
                }
                _ => {}
            }
        }
        Ok(Self {
            deposit_id: deposit_id.to_string(),
            intervals,
        })
    }

    #[must_use]
    pub fn deposit_id(&self) -> &str {
        &self.deposit_id
    }

    /// Resolves the ownership state effective on `date`, refusing uncovered dates or gaps.
    pub fn ownership_at(&self, date: DateYmd) -> Result<&OwnershipRef, ReservesError> {
        date.validate()?;
        self.intervals
            .iter()
            .find(|r| r.contains_date(date))
            .ok_or_else(|| {
                ReservesError::invalid(
                    "timeline.date",
                    format!(
                        "deposit '{}' has no recorded OwnershipRef covering {date}",
                        self.deposit_id
                    ),
                )
            })
    }

    /// Splits a reporting series spanning `[start, end)` across all intersecting ownership intervals
    /// (plan §24.3: series crossing an ownership change render per interval; gaps are refused!).
    pub fn segment_series(
        &self,
        start: DateYmd,
        end: DateYmd,
    ) -> Result<Vec<SeriesOwnershipSegment<'_>>, ReservesError> {
        start.validate()?;
        end.validate()?;
        if end <= start {
            return Err(ReservesError::invalid(
                "series.range",
                format!("series end {end} must strictly follow start {start}"),
            ));
        }
        let mut cursor = start;
        let mut out = Vec::new();
        while cursor < end {
            let interval = self.ownership_at(cursor)?;
            let seg_end = match interval.valid_to {
                Some(t) if t < end => t,
                _ => end,
            };
            out.push(SeriesOwnershipSegment {
                segment_from: cursor,
                segment_to: seg_end,
                ownership: interval,
            });
            cursor = seg_end;
        }
        Ok(out)
    }
}

/// Reconciliation status between a published document's ownership label/values and the register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnershipConflictState {
    Consistent,
    /// Document label disagrees with its numerical values or the recorded bitemporal share
    /// (e.g., Porgera Q2/Q3 2024 summary sheets labelled 47.5% while values are 24.5%; E468–E469).
    Conflicted {
        detail: String,
    },
}

/// Checks whether a published document's printed ownership label and implied value share agree
/// with the authoritative bitemporal [`OwnershipRef`] for `holder_id`.
pub fn check_document_ownership_conflict(
    recorded: &OwnershipRef,
    holder_id: &str,
    printed_label_share: ExactRatio,
    implied_value_share: ExactRatio,
) -> Result<OwnershipConflictState, ReservesError> {
    recorded.validate()?;
    check_id("ownership.holder_id", holder_id)?;
    if !recorded.interests.iter().any(|s| s.holder_id == holder_id) {
        return Ok(OwnershipConflictState::Conflicted {
            detail: format!(
                "deposit '{}' has no recorded interest slice for holder '{holder_id}'",
                recorded.deposit_id
            ),
        });
    }
    let (eq, econ, _) = recorded.holder_totals(holder_id)?;
    let label_matches = printed_label_share == eq || printed_label_share == econ;
    let value_matches = implied_value_share == eq || implied_value_share == econ;
    if printed_label_share != implied_value_share || !label_matches || !value_matches {
        return Ok(OwnershipConflictState::Conflicted {
            detail: format!(
                "deposit '{}' holder '{holder_id}': document prints label {printed_label_share} with value basis {implied_value_share}, while bitemporal register records equity={eq}, economic={econ}",
                recorded.deposit_id
            ),
        });
    }
    Ok(OwnershipConflictState::Consistent)
}

/// Regulatory renewal / granting status of a mining lease or permit (`G-HALL-6`, plan §24.3, §24.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenewalState {
    Granted,
    Applied { submitted_on: DateYmd },
    Pending { expected: DateYmd },
    NotApplied,
    Refused { refused_on: DateYmd },
}

impl RenewalState {
    const fn tag(self) -> u8 {
        match self {
            Self::Granted => 1,
            Self::Applied { .. } => 2,
            Self::Pending { .. } => 3,
            Self::NotApplied => 4,
            Self::Refused { .. } => 5,
        }
    }
}

/// Tenure or critical-permit dependency claim attached to a reserve LOM schedule (`BD-294`, `G-HALL-6`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenureClaim {
    pub instrument_id: String,
    pub deposit_id: String,
    pub jurisdiction: String,
    /// Statutory expiry date of the lease/permit (`None` for an ungranted new permit).
    pub expiry: Option<DateYmd>,
    pub renewal_state: RenewalState,
    /// First date of the scheduled reserve period depending on this instrument.
    pub depended_on_from: DateYmd,
    /// Last date of the scheduled reserve period depending on this instrument.
    pub depended_on_to: DateYmd,
    /// Statutory or social conditions attached to grant/renewal (e.g., DRC Art. 80 +5% State equity;
    /// Pueblo Viejo Naranjo ~680 households resettlement).
    pub condition_note: Option<String>,
    pub evidence_ref: String,
}

impl TenureClaim {
    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("tenure.instrument_id", &self.instrument_id)?;
        check_id("tenure.deposit_id", &self.deposit_id)?;
        check_text("tenure.jurisdiction", &self.jurisdiction)?;
        if let Some(exp) = self.expiry {
            exp.validate()?;
        }
        match self.renewal_state {
            RenewalState::Applied { submitted_on } => submitted_on.validate()?,
            RenewalState::Pending { expected } => expected.validate()?,
            RenewalState::Refused { refused_on } => refused_on.validate()?,
            RenewalState::Granted | RenewalState::NotApplied => {}
        }
        self.depended_on_from.validate()?;
        self.depended_on_to.validate()?;
        if self.depended_on_to < self.depended_on_from {
            return Err(ReservesError::invalid(
                "tenure.depended_on_to",
                format!(
                    "depended_on_to {} precedes depended_on_from {}",
                    self.depended_on_to, self.depended_on_from
                ),
            ));
        }
        if let Some(note) = &self.condition_note {
            check_text("tenure.condition_note", note)?;
        }
        check_text("tenure.evidence_ref", &self.evidence_ref)
    }
}

/// Specific `G-HALL-6` highlight condition emitted for the QP pack and §35 register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TenureFlagKind {
    /// Scheduled reserve LOM extends past the instrument's statutory expiry date.
    ScheduleExceedsExpiry {
        expiry: DateYmd,
        scheduled_end: DateYmd,
    },
    /// Instrument has already expired as of the evaluation date without a granted renewal.
    ExpiredAsOf { expiry: DateYmd, as_of: DateYmd },
    /// Required permit/renewal is not in [`RenewalState::Granted`].
    PermitNotGranted { state: RenewalState },
}

/// One `G-HALL-6` highlight record for the QP support pack and §35 risk register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenureFlag {
    pub instrument_id: String,
    pub deposit_id: String,
    pub kind: TenureFlagKind,
    pub detail: String,
    pub evidence_ref: String,
}

/// Result of evaluating [`TenureClaim`]s under guard `G-HALL-6` (`BD-294`, plan §24.9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenureAssessment {
    pub as_of: DateYmd,
    pub flags: Vec<TenureFlag>,
    /// Canonical `FMNE` `TNRG` v1 BLAKE3 digest.
    pub digest: Digest32,
}

impl TenureAssessment {
    /// Hard-wired `false` (`G-HALL-6`, `G-HALL-1`): tenure flags highlight risk for the QP and §35
    /// register and NEVER decide or downgrade a resource/reserve classification.
    #[must_use]
    pub const fn decides_classification(&self) -> bool {
        false
    }

    /// Hard-wired `false` (`INV-002`).
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        RESERVE_DISCLOSURE_CLAIM
    }
}

/// Evaluates `claims` as of `as_of` under guard `G-HALL-6` (plan §24.3, §24.9).
///
/// Highlights every scheduled reserve period that:
/// 1. extends past a tenure instrument's `expiry` (`ScheduleExceedsExpiry`),
/// 2. relies on an instrument already expired on `as_of` (`ExpiredAsOf`), or
/// 3. depends on an instrument whose `renewal_state` is not [`RenewalState::Granted`] (`PermitNotGranted`).
///
/// Output flags are canonically ordered by `(deposit_id, instrument_id)` and hashed into `TNRG` v1.
pub fn evaluate_tenure_g_hall_6(
    claims: &[TenureClaim],
    as_of: DateYmd,
) -> Result<TenureAssessment, ReservesError> {
    as_of.validate()?;
    let mut sorted: Vec<&TenureClaim> = claims.iter().collect();
    let mut seen_instruments = BTreeSet::new();
    for c in &sorted {
        c.validate()?;
        if !seen_instruments.insert((c.deposit_id.as_str(), c.instrument_id.as_str())) {
            return Err(ReservesError::invalid(
                "tenure.instrument_id",
                format!(
                    "duplicate tenure claim ('{}', '{}')",
                    c.deposit_id, c.instrument_id
                ),
            ));
        }
    }
    sorted.sort_by(|a, b| {
        a.deposit_id
            .cmp(&b.deposit_id)
            .then_with(|| a.instrument_id.cmp(&b.instrument_id))
    });

    let mut flags = Vec::new();
    for c in sorted {
        if let Some(exp) = c.expiry {
            if c.depended_on_to > exp {
                flags.push(TenureFlag {
                    instrument_id: c.instrument_id.clone(),
                    deposit_id: c.deposit_id.clone(),
                    kind: TenureFlagKind::ScheduleExceedsExpiry {
                        expiry: exp,
                        scheduled_end: c.depended_on_to,
                    },
                    detail: format!(
                        "G-HALL-6: scheduled reserve period through {} exceeds '{}' expiry {}",
                        c.depended_on_to, c.instrument_id, exp
                    ),
                    evidence_ref: c.evidence_ref.clone(),
                });
            }
            if as_of > exp {
                flags.push(TenureFlag {
                    instrument_id: c.instrument_id.clone(),
                    deposit_id: c.deposit_id.clone(),
                    kind: TenureFlagKind::ExpiredAsOf { expiry: exp, as_of },
                    detail: format!(
                        "G-HALL-6: '{}' expired on {} (as of {as_of}); active permit expiry must be renewed",
                        c.instrument_id, exp
                    ),
                    evidence_ref: c.evidence_ref.clone(),
                });
            }
        }
        if c.renewal_state != RenewalState::Granted {
            let cond = c
                .condition_note
                .as_deref()
                .map(|n| format!(" [condition: {n}]"))
                .unwrap_or_default();
            flags.push(TenureFlag {
                instrument_id: c.instrument_id.clone(),
                deposit_id: c.deposit_id.clone(),
                kind: TenureFlagKind::PermitNotGranted {
                    state: c.renewal_state,
                },
                detail: format!(
                    "G-HALL-6: '{}' renewal_state is {:?} (not Granted){cond}",
                    c.instrument_id, c.renewal_state
                ),
                evidence_ref: c.evidence_ref.clone(),
            });
        }
    }

    let mut enc = Encoder::new_frame(TENURE_ASSESSMENT_TAG, 1);
    put_date(&mut enc, as_of);
    enc.put_u32(flags.len() as u32);
    for f in &flags {
        enc.put_str(&f.deposit_id);
        enc.put_str(&f.instrument_id);
        match f.kind {
            TenureFlagKind::ScheduleExceedsExpiry {
                expiry,
                scheduled_end,
            } => {
                enc.put_u8(1);
                put_date(&mut enc, expiry);
                put_date(&mut enc, scheduled_end);
            }
            TenureFlagKind::ExpiredAsOf { expiry, as_of } => {
                enc.put_u8(2);
                put_date(&mut enc, expiry);
                put_date(&mut enc, as_of);
            }
            TenureFlagKind::PermitNotGranted { state } => {
                enc.put_u8(3);
                enc.put_u8(state.tag());
                match state {
                    RenewalState::Applied { submitted_on } => put_date(&mut enc, submitted_on),
                    RenewalState::Pending { expected } => put_date(&mut enc, expected),
                    RenewalState::Refused { refused_on } => put_date(&mut enc, refused_on),
                    RenewalState::Granted | RenewalState::NotApplied => {}
                }
            }
        }
        enc.put_str(&f.detail);
        enc.put_str(&f.evidence_ref);
    }
    enc.put_u8(0); // decides_classification == false
    enc.put_u8(u8::from(RESERVE_DISCLOSURE_CLAIM));
    let digest = blake3_hash(&enc.finish());

    Ok(TenureAssessment {
        as_of,
        flags,
        digest,
    })
}
