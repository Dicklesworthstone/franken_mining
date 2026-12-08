//! Registered public-disclosure arithmetic (BD-345.S4).
//! Determinism: Exact
//!
//! DESIGN: closed rational intervals propagate the printed precision of source assertions. They are
//! neither forecasts nor confidence intervals. Complete quarter sums and ownership conversions with
//! explicitly evidenced shares are admitted here, alongside cost-per-sold-unit enclosures with an
//! explicit scale. Publication admission belongs to the source adapter; cumulative differences use
//! the existing `roll_forward::quarter` identity.

use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::{Encoder, blake3_hash};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, Refusal, RefusalCode};
use fmine_numerics::exact_feas::{Interval, Rat};

use crate::guidance::{Ownership, Period};
use crate::roll_forward::quarter::Printed;

pub mod quarter_rate;

type Result<T> = std::result::Result<T, Refusal>;
pub const INPUT_METRIC: &str = "public_disclosure.period_amount";
pub const SHARE_METRIC: &str = "public_disclosure.ownership_share";
pub const OWNERSHIP_SCALE_RULE: &str = "public-disclosure.ownership-scale/1";
pub const OWNERSHIP_UNSCALE_RULE: &str = "public-disclosure.ownership-unscale/1";
pub const WARNING: &str = "Arithmetic over dated public assertions does not make the derived figure an issuer disclosure. A non-obvious derived figure can itself be new information; obtain appropriate disclosure review.";

/// Explicit sold-metal scale for a US$M cost numerator. No mass or ownership conversion is inferred.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostRateUnit {
    GoldKoz,
    CopperMillionPounds,
}

impl CostRateUnit {
    #[must_use]
    pub const fn denominator_unit(self) -> &'static str {
        match self {
            Self::GoldKoz => "koz",
            Self::CopperMillionPounds => "Mlb",
        }
    }

    #[must_use]
    pub const fn rate_unit(self) -> &'static str {
        match self {
            Self::GoldKoz => "usd_per_oz",
            Self::CopperMillionPounds => "usd_per_lb",
        }
    }

    #[must_use]
    pub const fn display_unit(self) -> &'static str {
        match self {
            Self::GoldKoz => "USD/oz",
            Self::CopperMillionPounds => "USD/lb",
        }
    }

    #[must_use]
    pub const fn formula(self) -> &'static str {
        match self {
            Self::GoldKoz => "1000*N/Q",
            Self::CopperMillionPounds => "N/Q",
        }
    }

    #[must_use]
    pub const fn rule(self) -> &'static str {
        match self {
            Self::GoldKoz => "public-disclosure.cost-rate/1",
            Self::CopperMillionPounds => "public-disclosure.copper-cost-rate/1",
        }
    }

    const fn factor(self) -> Rat {
        Rat::from_integer(match self {
            Self::GoldKoz => 1000,
            Self::CopperMillionPounds => 1,
        })
    }
}

/// Exact cost-per-sold-unit enclosure over independently printed decimal operands. The whole sales
/// interval must be positive; numerator signs and both operands' own precision are retained. This
/// arithmetic does not establish source publication, matching ownership or a cost definition.
pub fn cost_rate_bounds(
    unit: CostRateUnit,
    numerator: Printed,
    denominator: Printed,
) -> Result<Interval> {
    use fmine_numerics::exact_feas as xf;
    let numerical = |detail| refusal(RefusalCode::NumericalCertificateFailed207, detail);
    numerator
        .interval()
        .map_err(|_| numerical("cost rounding interval is invalid or overflows"))?;
    let denominator_box = denominator
        .interval()
        .map_err(|_| numerical("sold-metal rounding interval is invalid or overflows"))?;
    if denominator_box.lo.signum() <= 0 {
        return Err(refusal(
            RefusalCode::NonIdentifiableAttribution104,
            "the sold-metal rounding enclosure must be strictly positive",
        ));
    }
    let cell = |id: &str, p: Printed| xf::Cell {
        locator: id.into(),
        sha256: String::new(),
        token: format!("{}/{}", p.value.num(), p.value.den()),
        printed: p.value,
        step: p.step,
        scope: xf::Scope::Visible,
    };
    let cells = [
        cell("N", numerator),
        cell("Q", denominator),
        cell(
            "R",
            Printed {
                value: Rat::from_integer(0),
                step: Rat::from_integer(1),
            },
        ),
    ];
    let identity = xf::Identity {
        id: "cost_rate".into(),
        family: unit.rule().into(),
        closure: xf::Closure::Definitional,
        kind: xf::IdentityKind::Ratio {
            rate: "R".into(),
            num: "N".into(),
            den: "Q".into(),
            factor: unit.factor(),
        },
    };
    xf::implied_interval(
        &cells,
        &[identity],
        &xf::Rules::new(xf::Convention::Closed),
        "R",
        true,
    )
    .map_err(|_| numerical("exact cost-rate enclosure could not be certified"))
}

/// Derives a cost-rate claim without strengthening either public parent's evidence. The adapter
/// authenticates publication, matching source/period/ownership and the named cost family, and binds
/// each parsed printed value to its parent. An unavailable printed operand remains a typed refusal.
pub fn derive_cost_rate<N, Q>(
    unit: CostRateUnit,
    family: &str,
    numerator: (&Claim<N>, Option<Printed>),
    denominator: (&Claim<Q>, Option<Printed>),
) -> Result<Claim<Interval>> {
    let supported = match unit {
        CostRateUnit::GoldKoz => matches!(family, "aisc_per_oz" | "tcc_per_oz" | "cos_per_oz"),
        CostRateUnit::CopperMillionPounds => {
            matches!(family, "aisc_per_lb" | "c1_per_lb" | "cos_per_lb")
        }
    };
    if !supported {
        return Err(refusal(
            RefusalCode::BasisMismatch105,
            "cost-rate family does not match the explicit sold-metal scale",
        ));
    }
    let ((n, np), (q, qp)) = (numerator, denominator);
    validate_source(n, &n.metric_key, n.value_tag())?;
    validate_source(q, &q.metric_key, q.value_tag())?;
    if n.additivity != AdditivityClass::ExtensiveAdditive
        || q.additivity != AdditivityClass::ExtensiveAdditive
    {
        return Err(refusal(
            RefusalCode::NonAdditiveAverage103,
            "cost-rate numerator and sold-metal denominator must be extensive",
        ));
    }
    let (Some(np), Some(qp)) = (np, qp) else {
        return Err(refusal(
            RefusalCode::SourceCellUnusable208,
            "cost-rate operands require exact displayed numbers and their printed precision",
        ));
    };
    let bounds = cost_rate_bounds(unit, np, qp)?;
    let mut terms = n.uu_terms.clone();
    for term in &q.uu_terms {
        if !terms.contains(term) {
            terms.push(term.clone());
        }
    }
    let mut anchors = n.anchors.clone();
    anchors.extend(q.anchors.iter().cloned());
    anchors.sort();
    anchors.dedup();
    let tag = format!(
        "{family}:{{\"lo\":{{\"num\":\"{}\",\"den\":\"{}\"}},\"hi\":{{\"num\":\"{}\",\"den\":\"{}\"}},\"lo_strict\":false,\"hi_strict\":false}}",
        bounds.lo.num(),
        bounds.lo.den(),
        bounds.hi.num(),
        bounds.hi.den()
    );
    Ok(Claim::new(
        unit.rule(),
        bounds,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::IntensiveWeighted,
        n.evidence.meet(q.evidence).meet(EvidenceClass::Derived),
        n.epistemic.and(q.epistemic),
        n.state.and(q.state),
        n.confidentiality().join(q.confidentiality()),
        terms,
        vec![n.claim_id, q.claim_id],
        anchors,
    ))
}

/// Extensive quantities only: rates, grades, recovery and per-unit costs cannot enter these identities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmountKind {
    GoldProductionKoz,
    CopperProductionKt,
    GoldSalesKoz,
    CopperSalesMlb,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Amount {
    pub issuer: String,
    pub subject: String,
    /// Canonical operation/region scope, including its version when membership changes.
    pub scope: String,
    pub kind: AmountKind,
    pub ownership: Ownership,
    pub period: Period,
    pub interval: Interval,
}

impl Amount {
    #[must_use]
    pub fn canonical_tag(&self) -> String {
        let mut enc = Encoder::new_frame(*b"PDAM", 1);
        enc.put_str(&self.issuer);
        enc.put_str(&self.subject);
        enc.put_str(&self.scope);
        enc.put_u8(match self.kind {
            AmountKind::GoldProductionKoz => 0,
            AmountKind::CopperProductionKt => 1,
            AmountKind::GoldSalesKoz => 2,
            AmountKind::CopperSalesMlb => 3,
        });
        match self.ownership {
            Ownership::Full => enc.put_u8(0),
            Ownership::Attributable { share } => {
                enc.put_u8(1);
                enc.put_i128(share.num());
                enc.put_i128(share.den());
            }
        }
        enc.put_u16(self.period.year);
        enc.put_u8(self.period.first_month);
        enc.put_u8(self.period.last_month);
        for bound in [self.interval.lo, self.interval.hi] {
            enc.put_i128(bound.num());
            enc.put_i128(bound.den());
        }
        enc.put_u8(u8::from(self.interval.lo_strict));
        enc.put_u8(u8::from(self.interval.hi_strict));
        blake3_hash(&enc.finish()).to_hex()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    QuarterSum,
}

impl Rule {
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::QuarterSum => "public-disclosure.quarter-sum/1",
        }
    }
}

fn refusal(code: RefusalCode, detail: &str) -> Refusal {
    Refusal::new(code, format!("public disclosure derivation: {detail}"))
}

fn checked<T>(result: std::result::Result<T, fmine_units::UnitsError>) -> Result<T> {
    result.map_err(|_| {
        refusal(
            RefusalCode::NumericalCertificateFailed207,
            "exact interval arithmetic overflow",
        )
    })
}

fn validate_source<T>(claim: &Claim<T>, metric: &str, tag: &str) -> Result<()> {
    claim.check_id()?;
    if claim.metric_key != metric || claim.value_tag() != tag {
        return Err(refusal(
            RefusalCode::FrozenRecordMutation507,
            "source interpretation differs from its canonical identity",
        ));
    }
    if !claim.confidentiality().is_public() {
        return Err(refusal(RefusalCode::MnpiWall301, "non-public operand"));
    }
    if claim.stale || claim.state == KnowledgeState::Stale {
        return Err(refusal(RefusalCode::StaleAnchor502, "stale operand"));
    }
    if !matches!(
        claim.state,
        KnowledgeState::Known | KnowledgeState::Estimated
    ) || claim.calibration_failed
        || claim.representation != Representation::Deterministic
        || claim.support != SpatialSupport::PeriodAggregate
        || claim.anchors.is_empty()
        || claim.anchors.iter().any(|a| {
            a.artifact_path.is_empty() || a.locator.is_empty() || a.artifact_sha256 == [0; 32]
        })
    {
        return Err(refusal(
            RefusalCode::SourceCellUnusable208,
            "operand lacks an admissible deterministic source interpretation",
        ));
    }
    Ok(())
}

fn validate(claim: &Claim<Amount>) -> Result<()> {
    validate_source(claim, INPUT_METRIC, &claim.value.canonical_tag())?;
    if claim.additivity != AdditivityClass::ExtensiveAdditive {
        return Err(refusal(
            RefusalCode::NonAdditiveAverage103,
            "period addition requires an extensive quantity",
        ));
    }
    let a = &claim.value;
    if a.issuer.trim().is_empty()
        || a.subject.trim().is_empty()
        || a.scope.trim().is_empty()
        || a.period.year == 0
        || a.period.first_month == 0
        || a.period.first_month > a.period.last_month
        || a.period.last_month > 12
        || a.interval.lo_strict
        || a.interval.hi_strict
        || checked(a.interval.lo.checked_cmp(a.interval.hi))?.is_gt()
    {
        return Err(refusal(
            RefusalCode::SupportMismatch102,
            "invalid series, calendar support or closed rounding interval",
        ));
    }
    if let Ownership::Attributable { share } = a.ownership
        && (share.signum() <= 0 || checked(share.checked_cmp(Rat::from_integer(1)))?.is_gt())
    {
        return Err(refusal(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "ownership share must lie in (0, 1]",
        ));
    }
    Ok(())
}

/// Exact, explicitly sourced ownership for one subject, perimeter and physical period. A registry
/// correction or an ownership fraction from another period is not a printed share assertion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnershipShare {
    pub issuer: String,
    pub subject: String,
    pub scope: String,
    pub period: Period,
    pub fraction: Rat,
}

impl OwnershipShare {
    #[must_use]
    pub fn canonical_tag(&self) -> String {
        let mut enc = Encoder::new_frame(*b"PDSH", 1);
        enc.put_str(&self.issuer);
        enc.put_str(&self.subject);
        enc.put_str(&self.scope);
        enc.put_u16(self.period.year);
        enc.put_u8(self.period.first_month);
        enc.put_u8(self.period.last_month);
        enc.put_i128(self.fraction.num());
        enc.put_i128(self.fraction.den());
        blake3_hash(&enc.finish()).to_hex()
    }
}

/// Full-mine to attributable production/sales only. Every independent share witness is retained;
/// differing shares refuse instead of choosing the fraction that agrees with a draft amount.
pub fn ownership_scale(
    amount: &Claim<Amount>,
    shares: &[Claim<OwnershipShare>],
) -> Result<Claim<Amount>> {
    ownership_convert(amount, shares, false)
}

/// Attributable to full-mine production/sales. The amount's declared attributable fraction must
/// equal every explicit ownership witness. Division preserves the full printed rounding enclosure;
/// it does not create additional precision or assert that the inferred amount was directly disclosed.
pub fn ownership_unscale(
    amount: &Claim<Amount>,
    shares: &[Claim<OwnershipShare>],
) -> Result<Claim<Amount>> {
    ownership_convert(amount, shares, true)
}

fn ownership_convert(
    amount: &Claim<Amount>,
    shares: &[Claim<OwnershipShare>],
    to_full_mine: bool,
) -> Result<Claim<Amount>> {
    validate(amount)?;
    if !to_full_mine && amount.value.ownership != Ownership::Full {
        return Err(refusal(
            RefusalCode::BasisMismatch105,
            "ownership scaling requires a full-mine source amount",
        ));
    }
    if to_full_mine && !matches!(amount.value.ownership, Ownership::Attributable { .. }) {
        return Err(refusal(
            RefusalCode::BasisMismatch105,
            "ownership unscaling requires an attributable source amount",
        ));
    }
    let Some(first) = shares.first() else {
        return Err(refusal(
            RefusalCode::NoClaimInDomain201,
            "missing ownership evidence",
        ));
    };
    let a = &amount.value;
    let fraction = first.value.fraction;
    for share in shares {
        validate_source(share, SHARE_METRIC, &share.value.canonical_tag())?;
        let s = &share.value;
        if share.additivity != AdditivityClass::NonAdditive
            || (&s.issuer, &s.subject, &s.scope, s.period)
                != (&a.issuer, &a.subject, &a.scope, a.period)
            || s.fraction != fraction
        {
            return Err(refusal(
                RefusalCode::BasisMismatch105,
                "ownership witnesses differ in fraction, subject, period or perimeter",
            ));
        }
        if s.fraction.signum() <= 0
            || checked(s.fraction.checked_cmp(Rat::from_integer(1)))?.is_gt()
        {
            return Err(refusal(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                "ownership fraction must lie in (0, 1]",
            ));
        }
    }
    if to_full_mine && a.ownership != (Ownership::Attributable { share: fraction }) {
        return Err(refusal(
            RefusalCode::BasisMismatch105,
            "printed ownership witnesses do not match the amount's attributable basis",
        ));
    }
    let mut ordered: Vec<_> = shares.iter().collect();
    ordered.sort_by_key(|c| c.claim_id);
    if ordered
        .windows(2)
        .any(|pair| pair[0].claim_id == pair[1].claim_id && pair[0] != pair[1])
    {
        return Err(refusal(
            RefusalCode::BasisMismatch105,
            "ownership witnesses share an identity but differ in Claim metadata",
        ));
    }
    ordered.dedup_by_key(|c| c.claim_id);
    let mut value = a.clone();
    let factor = if to_full_mine {
        value.ownership = Ownership::Full;
        checked(Rat::from_integer(1).checked_div(fraction))?
    } else {
        value.ownership = Ownership::Attributable { share: fraction };
        fraction
    };
    value.interval.lo = checked(value.interval.lo.checked_mul(factor))?;
    value.interval.hi = checked(value.interval.hi.checked_mul(factor))?;
    let mut evidence = amount.evidence.meet(EvidenceClass::Derived);
    let mut epistemic = amount.epistemic;
    let mut state = amount.state;
    let mut terms = amount.uu_terms.clone();
    let mut parents = vec![amount.claim_id];
    let mut anchors = amount.anchors.clone();
    for c in ordered {
        evidence = evidence.meet(c.evidence);
        epistemic = epistemic.and(c.epistemic);
        state = state.and(c.state);
        for term in &c.uu_terms {
            if !terms.contains(term) {
                terms.push(term.clone());
            }
        }
        parents.push(c.claim_id);
        anchors.extend(c.anchors.iter().cloned());
    }
    parents.sort();
    parents.dedup();
    anchors.sort();
    anchors.dedup();
    let tag = value.canonical_tag();
    Ok(Claim::new(
        if to_full_mine {
            OWNERSHIP_UNSCALE_RULE
        } else {
            OWNERSHIP_SCALE_RULE
        },
        value,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::ExtensiveAdditive,
        evidence,
        epistemic,
        state,
        amount.confidentiality().clone(),
        terms,
        parents,
        anchors,
    ))
}

/// Applies a named identity without choosing inputs by their numerical agreement with a draft.
/// Source order does not affect the result or Claim identity. Signed rounding bounds are retained.
pub fn derive(rule: Rule, inputs: &[Claim<Amount>]) -> Result<Claim<Amount>> {
    let Some(first) = inputs.first() else {
        return Err(refusal(RefusalCode::NoClaimInDomain201, "missing operands"));
    };
    let a = &first.value;
    for input in inputs {
        validate(input)?;
        let b = &input.value;
        if (
            a.issuer.as_str(),
            a.subject.as_str(),
            a.scope.as_str(),
            a.kind,
            a.ownership,
        ) != (
            b.issuer.as_str(),
            b.subject.as_str(),
            b.scope.as_str(),
            b.kind,
            b.ownership,
        ) {
            return Err(refusal(
                RefusalCode::BasisMismatch105,
                "operands differ in issuer, subject, scope, metric/unit or ownership",
            ));
        }
        if a.period.year != b.period.year {
            return Err(refusal(
                RefusalCode::SupportMismatch102,
                "mixed calendar years",
            ));
        }
    }
    let mut ordered: Vec<_> = inputs.iter().collect();
    ordered.sort_by_key(|c| {
        (
            c.value.period.first_month,
            c.value.period.last_month,
            c.claim_id,
        )
    });
    let mut result = a.clone();
    match rule {
        Rule::QuarterSum => {
            if !matches!(ordered.len(), 2..=4)
                || ordered.iter().enumerate().any(|(i, c)| {
                    usize::from(c.value.period.first_month) != i * 3 + 1
                        || usize::from(c.value.period.last_month) != i * 3 + 3
                })
            {
                return Err(refusal(
                    RefusalCode::SupportMismatch102,
                    "quarter sum requires exactly Q1/Q2, Q1/Q2/Q3 or Q1/Q2/Q3/Q4",
                ));
            }
            result.period.first_month = 1;
            result.period.last_month = match ordered.len() {
                2 => 6,
                3 => 9,
                _ => 12,
            };
            result.interval.lo = Rat::from_integer(0);
            result.interval.hi = Rat::from_integer(0);
            for c in &ordered {
                result.interval.lo = checked(result.interval.lo.checked_add(c.value.interval.lo))?;
                result.interval.hi = checked(result.interval.hi.checked_add(c.value.interval.hi))?;
            }
        }
    }
    let mut evidence = EvidenceClass::Derived;
    let mut epistemic = EpistemicStatus::KnownKnown;
    let mut state = KnowledgeState::Known;
    let mut confidentiality = Confidentiality::public();
    let mut terms = Vec::new();
    let mut parents = Vec::new();
    let mut anchors = Vec::new();
    for c in ordered {
        evidence = evidence.meet(c.evidence);
        epistemic = epistemic.and(c.epistemic);
        state = state.and(c.state);
        confidentiality = confidentiality.join(c.confidentiality());
        for term in &c.uu_terms {
            if !terms.contains(term) {
                terms.push(term.clone());
            }
        }
        parents.push(c.claim_id);
        anchors.extend(c.anchors.iter().cloned());
    }
    parents.sort();
    parents.dedup();
    anchors.sort();
    anchors.dedup();
    let tag = result.canonical_tag();
    Ok(Claim::new(
        rule.id(),
        result,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::ExtensiveAdditive,
        evidence,
        epistemic,
        state,
        confidentiality,
        terms,
        parents,
        anchors,
    ))
}

// Public API acceptance checks live in crates/xtask/tests/public_lint_derivations.rs.
