//! Label-anchored reader for the issuer's AISC reconciliation tables and the identity ledger over them
//! (`GATE-BULL-01` part 2, plan §21.6).
//!
//! The declared construction is the component sum (DESIGN, stated before any run):
//! - total cash costs (TCC) = Σ block-1 lines (the cost-of-sales row down to the row before TCC);
//! - AISC = TCC + Σ block-2 lines (the rows between TCC and AISC);
//! - each per-ounce rate r = 1000·N/Q, checked on intervals, because every printed value is rounded to a
//!   whole number: N ± k/2 (k = numeric lines summed into N), Q ± 1/2, r ± 1/2.
//!
//! Every footing and rate decision is a run of the exact kernel `fmine_numerics::exact_feas` (BD-340; the
//! binding is BD-331.S6), so each answer is an exact rational witness or certificate that the kernel's own
//! checker re-verified. The alternative construction (subtotal rounded once: N ± 1/2) is computed and reported,
//! never scored.
//!
//! Every instance lands in exactly one state: (i) consistent, (ii) explained by a registered
//! reconstruction, (iii) issuer discrepancy with an exact certificate, (iv) undecidable from public data,
//! (v) refused, or not published (excluded by name).
//!
//! A region's cost-of-sales rate (BD-331.S4) is checked against its registered members for the release, weighted
//! by attributable ounces sold: the members' ounces must foot to the region's under the component sum, and the
//! McCormick relaxation of `rate·Σwᵢ = Σ rateᵢ·wᵢ` either refutes the rate with a checked certificate (iv) or
//! does not. Then the exact decision (`mine_ledger::weighted_mean_holds`) finds weights and rates in their boxes
//! that reach the rate, checked exactly, which is (i) `MembersExact`, or none, which is (iv); only when it gives
//! no answer is the rate (i) qualified `relaxation_only`: no conflict shown, no value proved.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use fmine_core::anchor::SourceAnchor;
use fmine_core::hash::Digest32;
use fmine_io::numfmt;
use fmine_io::xlsx::{CellValue, ExtractedCell, Sheet, col_index_to_letters, parse_a1_ref};
use fmine_numerics::exact_feas::{self as xf, Rat};

use crate::LoadedSource;
use crate::key::{
    KeyedCell, LineKey, OwnershipBasis, Period, PublicKey, Scope, ShareSource, SubjectStatus,
    Vintage, classify, parse_period_code, parse_sheet_period, public_claim_anchored, scope_for,
    status_for, subject_status_for,
};
use crate::sources::{IssuerProfile, SourceKind};

/// The five identity families of one subject column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IdentityFamily {
    TccFooting,
    AiscFooting,
    CosPerOunce,
    TccPerOunce,
    AiscPerOunce,
}

impl IdentityFamily {
    pub const ALL: [Self; 5] = [
        Self::TccFooting,
        Self::AiscFooting,
        Self::CosPerOunce,
        Self::TccPerOunce,
        Self::AiscPerOunce,
    ];

    pub(crate) const fn is_footing(self) -> bool {
        matches!(self, Self::TccFooting | Self::AiscFooting)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TccFooting => "tcc_footing",
            Self::AiscFooting => "aisc_footing",
            Self::CosPerOunce => "cos_per_oz",
            Self::TccPerOunce => "tcc_per_oz",
            Self::AiscPerOunce => "aisc_per_oz",
        }
    }

    /// Ownership basis of the quantities the identity relates, as the table prints them.
    #[must_use]
    pub const fn basis(self) -> &'static str {
        match self {
            Self::TccFooting => {
                "US$M; cost of sales on a 100% consolidated basis plus adjustments, including the \
                 non-controlling-interest line, giving attributable total cash costs"
            }
            Self::AiscFooting => "US$M; attributable total cash costs plus sustaining lines",
            Self::CosPerOunce => {
                "cost of sales US$M over attributable ounces sold (thousands); when a non-zero operating \
                 non-controlling-interest line before TCC shows the two bases differ, the issuer's footnote states \
                 both on an attributable basis, so the rate is checked at the registered share s: 1000·s·N/Q"
            }
            Self::TccPerOunce => {
                "attributable total cash costs US$M over attributable ounces sold (thousands)"
            }
            Self::AiscPerOunce => {
                "attributable AISC US$M over attributable ounces sold (thousands)"
            }
        }
    }
}

/// Exact certificate for an issuer discrepancy (state (iii)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootingCertificate {
    pub printed: i64,
    pub component_sum: i64,
    /// `printed − component_sum`.
    pub residual: i64,
    pub total_cell: String,
    pub line_cells: Vec<String>,
    /// A single line whose sign flip closes the footing exactly, if one exists.
    pub sign_flip_witness: Option<String>,
    /// Whether the alternative construction (subtotal rounded once) would accept the printed total.
    pub alternate_consistent: bool,
}

/// The state of one identity instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityState {
    /// (i) The printed numbers satisfy the declared construction. `basis` cites the stated share, footnote and
    /// label when the construction needed one (BD-331.S3), or the members a region's rate was weighed against,
    /// exactly or `relaxation_only` (BD-331.S4).
    Consistent {
        alternate_consistent: bool,
        basis: Option<ConsistentBasis>,
    },
    /// (ii) The numbers close only with a registered reconstruction, re-verified on this run. `basis` says
    /// whether an issuer note states the rule (BD-331.S2).
    Explained {
        evidence_id: String,
        rule: String,
        component: CitedCell,
        basis: ExplanationBasis,
    },
    /// (iii) The printed total differs from the sum of its printed lines.
    IssuerDiscrepancy(FootingCertificate),
    /// (iv) The printed rate lies outside every value the printed inputs allow, and no registered
    /// reconstruction explains it. `missing_fact` names what would decide it (prose, no digits), and
    /// `closing_document` a document known to hold that fact, if any (BD-331.S2).
    Undecidable {
        why: Undecided,
        missing_fact: String,
        closing_document: Option<String>,
    },
    /// (v) The instance cannot be scored from what is printed.
    Refused { reason: RefusedReason },
    /// (v) Refused because of a named cell or file (`at`).
    RefusedAt { reason: RefusedReason, at: String },
    /// The issuer published nothing for this instance (excluded from the ledger by name).
    NotPublished { reason: NotPublishedReason },
}

/// Why an instance is refused (v): a stable snake_case code and a reason with no digits (bd-sjrh.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusedReason {
    FootnoteNotFound,
    RegionalNumerator,
    NoRegisteredShare,
    ShareNotConfirmed,
    ShareRuleNeedsPositive,
    OuncesNotNumeric,
    OneOfRateAndOuncesZero,
    NumeratorLineNotNumeric,
    NumeratorPlaceholder,
    LineNotNumeric,
    /// An operand's number has no displayed value the declared construction can use (bd-jg43.3): see
    /// [`Undisplayable`].
    GeneralNonInteger,
    UnsupportedFormat,
    DecimalsShown,
    /// The exact kernel made no claim (BD-331.S6): a cap, an overflow, a refused posing or a checker rejection.
    KernelIndeterminate,
    /// A region member's rate or ounces is neither a whole printed number (ounces not zero) nor, with the other,
    /// a zero or a placeholder (BD-331.S4); `RefusedAt` names the cell.
    RegionMemberOperand,
    /// No registered member of the region prints a rate and ounces.
    RegionNoMembers,
    /// The members' printed ounces do not sum to the region's (component sum); `RefusedAt` names the region's.
    RegionOuncesDoNotFoot,
}

impl RefusedReason {
    pub const ALL: [Self; 17] = [
        Self::FootnoteNotFound,
        Self::RegionalNumerator,
        Self::NoRegisteredShare,
        Self::ShareNotConfirmed,
        Self::ShareRuleNeedsPositive,
        Self::OuncesNotNumeric,
        Self::OneOfRateAndOuncesZero,
        Self::NumeratorLineNotNumeric,
        Self::NumeratorPlaceholder,
        Self::LineNotNumeric,
        Self::GeneralNonInteger,
        Self::UnsupportedFormat,
        Self::DecimalsShown,
        Self::KernelIndeterminate,
        Self::RegionMemberOperand,
        Self::RegionNoMembers,
        Self::RegionOuncesDoNotFoot,
    ];

    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::FootnoteNotFound => "attributable_footnote_not_found",
            Self::RegionalNumerator => "regional_numerator_needs_weighting",
            Self::NoRegisteredShare => "no_registered_share",
            Self::ShareNotConfirmed => "share_not_confirmed_by_label",
            Self::ShareRuleNeedsPositive => "share_rule_needs_positive_inputs",
            Self::OuncesNotNumeric => "ounces_not_numeric",
            Self::OneOfRateAndOuncesZero => "one_of_rate_and_ounces_zero",
            Self::NumeratorLineNotNumeric => "numerator_line_not_numeric",
            Self::NumeratorPlaceholder => "numerator_total_placeholder",
            Self::LineNotNumeric => "line_not_numeric",
            Self::GeneralNonInteger => "general_format_non_integer",
            Self::UnsupportedFormat => "unsupported_number_format",
            Self::DecimalsShown => "displayed_decimals_not_supported",
            Self::KernelIndeterminate => "exact_kernel_indeterminate",
            Self::RegionMemberOperand => "region_member_operand",
            Self::RegionNoMembers => "region_no_members",
            Self::RegionOuncesDoNotFoot => "region_ounces_do_not_foot",
        }
    }

    #[must_use]
    pub const fn why(self) -> &'static str {
        match self {
            Self::FootnoteNotFound => "attributable-basis footnote not found on the sheet",
            Self::RegionalNumerator => "regional numerator needs member weighting",
            Self::NoRegisteredShare => "no registered share",
            Self::ShareNotConfirmed => "registered share not confirmed by label",
            Self::ShareRuleNeedsPositive => {
                "stated share rule needs positive cost of sales, ounces and rate"
            }
            Self::OuncesNotNumeric => "ounces not numeric",
            Self::OneOfRateAndOuncesZero => "one of rate and ounces is zero",
            Self::NumeratorLineNotNumeric => "numerator line not numeric",
            Self::NumeratorPlaceholder => "numerator total is a placeholder",
            Self::LineNotNumeric => "line not numeric",
            Self::GeneralNonInteger => "general format with non-integer stored value",
            Self::UnsupportedFormat => "unsupported number format",
            Self::DecimalsShown => {
                "decimals displayed; the declared construction sums whole displayed numbers"
            }
            Self::KernelIndeterminate => "the exact kernel made no claim",
            Self::RegionMemberOperand => "a region member's rate or ounces cannot be weighed",
            Self::RegionNoMembers => "no region member prints a rate and ounces",
            Self::RegionOuncesDoNotFoot => "the region's ounces do not foot to its members'",
        }
    }
}

/// Why an instance is not published: a stable snake_case code and a reason with no digits (bd-sjrh.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotPublishedReason {
    AllZeroColumn,
    RateNotPublished,
    ZeroRateAndOunces,
    TotalNotPublished,
}

impl NotPublishedReason {
    pub const ALL: [Self; 4] = [
        Self::AllZeroColumn,
        Self::RateNotPublished,
        Self::ZeroRateAndOunces,
        Self::TotalNotPublished,
    ];

    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::AllZeroColumn => "all_zero_column",
            Self::RateNotPublished => "rate_not_published",
            Self::ZeroRateAndOunces => "zero_rate_and_ounces",
            Self::TotalNotPublished => "total_not_published",
        }
    }

    #[must_use]
    pub const fn why(self) -> &'static str {
        match self {
            Self::AllZeroColumn => "all-zero column",
            Self::RateNotPublished => "rate not published",
            Self::ZeroRateAndOunces => "zero rate and zero ounces",
            Self::TotalNotPublished => "total not published",
        }
    }
}

/// A registered share the run confirmed against its Mine Stats label, at the sheet's attributable-basis
/// footnote (BD-331.S3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatedShare {
    pub num: i64,
    pub den: i64,
    pub evidence: String,
    /// `sheet!cell` of the footnote.
    pub footnote: String,
    pub label_cell: String,
}

impl StatedShare {
    #[must_use]
    pub fn text(&self) -> String {
        format!(
            "stated share {}/{} ({}); footnote {}; label {}",
            self.num, self.den, self.evidence, self.footnote, self.label_cell
        )
    }
}

/// Why a cost-of-sales rate is consistent beyond its own column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsistentBasis {
    /// The registered, label-confirmed share the rate was checked at (BD-331.S3).
    Share(StatedShare),
    /// A region the McCormick relaxation of its members' weighted mean does not refute and the exact decision
    /// gave no answer for (BD-331.S4, `relaxation_only`): no conflict is shown, and no value is proved.
    Members(MemberWeighting),
    /// A region some weighted mean of its members reaches exactly (BD-331.S4): weights and rates inside their
    /// printed boxes whose weighted mean is a rate inside the region's, checked exactly
    /// (`mine_ledger::weighted_mean_holds`).
    MembersExact(MemberWeighting),
}

impl ConsistentBasis {
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::Share(s) => s.text(),
            Self::Members(m) => format!("relaxation_only; {}", m.text()),
            Self::MembersExact(m) => format!("exact weighted mean; {}", m.text()),
        }
    }
}

/// A region's cost of sales per ounce against its registered members, weighted by attributable ounces sold
/// (BD-331.S4): `rate·Σwᵢ = Σ rateᵢ·wᵢ` with the region's ounces footing to the members'.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberWeighting {
    /// The members weighed, in registry order.
    pub used: Vec<WeightedMember>,
    /// Members whose rate and ounces both print zero, or both a placeholder: they sold nothing and enter as
    /// nothing.
    pub excluded: Vec<String>,
    /// Members registered for the release that the sheet does not print.
    pub absent: Vec<String>,
}

/// One member's printed rate and attributable ounces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeightedMember {
    pub subject: String,
    pub rate_cell: String,
    pub rate: i64,
    pub ounces_cell: String,
    pub ounces: i64,
}

impl MemberWeighting {
    #[must_use]
    pub fn text(&self) -> String {
        let used: Vec<String> = self
            .used
            .iter()
            .map(|m| format!("{} {}/{}", m.subject, m.rate_cell, m.ounces_cell))
            .collect();
        let mut out = format!("weighted by ounces sold over {}", used.join(", "));
        for (what, names) in [
            ("sold nothing", &self.excluded),
            ("not printed", &self.absent),
        ] {
            if !names.is_empty() {
                let _ = write!(out, "; {what}: {}", names.join(", "));
            }
        }
        out
    }
}

/// A whole-number cell a (ii) explanation read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CitedCell {
    pub file: String,
    pub sheet: String,
    pub cell: String,
    pub value: i64,
}

impl CitedCell {
    #[must_use]
    pub fn text(&self) -> String {
        format!("{}:{}!{}={}", self.file, self.sheet, self.cell, self.value)
    }
}

/// What leaves a (iv) instance undecided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Undecided {
    /// The printed rate lies outside 1000·N/Q for every N and Q the printed inputs allow.
    RateOutside(RateMiss),
    /// The printed rate lies outside 1000·s·N/Q at the stated share; the printed numbers allow s in
    /// `s_interval`.
    ShareOutside {
        miss: RateMiss,
        share: StatedShare,
        s_interval: String,
    },
    /// A registered reconstruction applies to the instance but failed `check` on this run.
    ReconstructionNotApplied {
        evidence_id: String,
        check: ReconstructionCheck,
    },
    /// A region's rate lies outside every weighted mean its members' printed rates and ounces allow
    /// (BD-331.S4): the McCormick certificate (`certificate`, its digest) refutes "the region is these members,
    /// weighted by attributable ounces sold", or, where the relaxation does not, the exact decision does
    /// (`certificate` is then [`EXACT_REGION_REFUTATION`]). It blames no cell.
    RegionOutsideMembers {
        weighting: MemberWeighting,
        certificate: String,
    },
}

/// The check a registered reconstruction failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconstructionCheck {
    /// The stated quote at `at` (`doc:sheet!cell`) no longer starts with `expected_prefix`.
    QuoteMismatch {
        at: String,
        found: String,
        expected_prefix: String,
    },
    ComponentFileNotLoaded {
        file: String,
    },
    NoSheet {
        sheet: String,
    },
    /// The label at `at` (`sheet!cell`) does not start with `expected_prefix`.
    LabelMismatch {
        at: String,
        found: String,
        expected_prefix: String,
    },
    /// The component at `at` (`sheet!cell`) is not a whole number.
    NotWhole {
        at: String,
    },
    DoesNotClose {
        component: CitedCell,
    },
}

impl ReconstructionCheck {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::QuoteMismatch { .. } => "quote_mismatch",
            Self::ComponentFileNotLoaded { .. } => "component_file_not_loaded",
            Self::NoSheet { .. } => "no_sheet",
            Self::LabelMismatch { .. } => "label_mismatch",
            Self::NotWhole { .. } => "component_not_whole",
            Self::DoesNotClose { .. } => "does_not_close",
        }
    }

    fn text(&self) -> String {
        match self {
            Self::QuoteMismatch {
                at,
                found,
                expected_prefix,
            } => format!(
                "stated quote {at} reads {found:?}, expected text starting {expected_prefix:?}"
            ),
            Self::ComponentFileNotLoaded { file } => format!("{file} not loaded"),
            Self::NoSheet { sheet } => format!("no visible sheet '{sheet}'"),
            Self::LabelMismatch {
                at,
                found,
                expected_prefix,
            } => format!("{at} reads {found:?}, expected text starting {expected_prefix:?}"),
            Self::NotWhole { at } => format!("{at} is not a whole number"),
            Self::DoesNotClose { component } => {
                format!(
                    "adding {} does not close the rate interval",
                    component.text()
                )
            }
        }
    }
}

impl Undecided {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::RateOutside(_) => "rate_outside_interval",
            Self::ShareOutside { .. } => "rate_outside_interval_at_stated_share",
            Self::ReconstructionNotApplied { .. } => "reconstruction_not_applied",
            Self::RegionOutsideMembers { .. } => "region_outside_members",
        }
    }

    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::RateOutside(m) => format!(
                "printed {} outside 1000·N/Q range {} for N = {} ± {}/2, Q = {} ± 1/2",
                m.r,
                implied_rate_text(m.n, m.k, m.q),
                m.n,
                m.k,
                m.q
            ),
            Self::ShareOutside {
                miss: m,
                share,
                s_interval,
            } => format!(
                "printed {} outside 1000·s·N/Q at {}, for N = {} ± {}/2, Q = {} ± 1/2; the printed numbers allow s \
                 in {s_interval}",
                m.r,
                share.text(),
                m.n,
                m.k,
                m.q
            ),
            Self::ReconstructionNotApplied { evidence_id, check } => {
                format!(
                    "registered reconstruction {evidence_id} not applied: {}",
                    check.text()
                )
            }
            Self::RegionOutsideMembers {
                weighting,
                certificate,
            } if certificate == EXACT_REGION_REFUTATION => format!(
                "the region's rate lies outside every weighted mean of its members' printed rates, {}; refuted by \
                 the exact decision, which the McCormick relaxation does not refute",
                weighting.text()
            ),
            Self::RegionOutsideMembers {
                weighting,
                certificate,
            } => format!(
                "the region's rate lies outside every weighted mean of its members' printed rates, {}; McCormick \
                 certificate {certificate}",
                weighting.text()
            ),
        }
    }
}

impl IdentityState {
    /// The rounded-once verdict retained alongside a scored state.
    pub(crate) const fn alternate_consistent(&self) -> Option<bool> {
        match self {
            Self::Consistent {
                alternate_consistent,
                ..
            } => Some(*alternate_consistent),
            Self::IssuerDiscrepancy(certificate) => Some(certificate.alternate_consistent),
            _ => None,
        }
    }

    pub(crate) const fn relaxation_only(&self) -> bool {
        matches!(
            self,
            Self::Consistent {
                basis: Some(ConsistentBasis::Members(_)),
                ..
            }
        )
    }

    /// Short state code: `i`, `ii`, `iii`, `iv`, `v` or `np`.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Consistent { .. } => "i",
            Self::Explained { .. } => "ii",
            Self::IssuerDiscrepancy(_) => "iii",
            Self::Undecidable { .. } => "iv",
            Self::Refused { .. } | Self::RefusedAt { .. } => "v",
            Self::NotPublished { .. } => "np",
        }
    }

    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Consistent { .. } => "consistent",
            Self::Explained {
                basis: ExplanationBasis::Stated { .. },
                ..
            } => "explained_stated",
            Self::Explained {
                basis: ExplanationBasis::Reconstructed,
                ..
            } => "explained_reconstructed",
            Self::IssuerDiscrepancy(_) => "issuer_discrepancy",
            Self::Undecidable { .. } => "undecidable_from_public_data",
            Self::Refused { .. } | Self::RefusedAt { .. } => "refused",
            Self::NotPublished { .. } => "not_published",
        }
    }

    /// One-line detail used in the report and bound into the state root.
    #[must_use]
    pub fn detail(&self) -> String {
        match self {
            Self::Consistent {
                alternate_consistent,
                basis,
            } => match basis {
                None => format!("alternate_construction_consistent={alternate_consistent}"),
                Some(b) => format!(
                    "alternate_construction_consistent={alternate_consistent}; {}",
                    b.text()
                ),
            },
            Self::Explained {
                evidence_id,
                component,
                basis,
                ..
            } => match basis {
                ExplanationBasis::Reconstructed => format!("{evidence_id}: {}", component.text()),
                ExplanationBasis::Stated { doc, locator, .. } => {
                    format!(
                        "{evidence_id}: {}; stated at {doc}:{locator}",
                        component.text()
                    )
                }
            },
            Self::IssuerDiscrepancy(c) => format!(
                "printed {} vs component sum {} (residual {}){}",
                c.printed,
                c.component_sum,
                c.residual,
                c.sign_flip_witness
                    .as_ref()
                    .map(|w| format!("; sign-flip witness {w}"))
                    .unwrap_or_default()
            ),
            Self::Undecidable {
                why,
                missing_fact,
                closing_document,
            } => match closing_document {
                None => format!("{}; missing fact: {missing_fact}", why.text()),
                Some(d) => format!(
                    "{}; missing fact: {missing_fact} (closed by {d})",
                    why.text()
                ),
            },
            Self::Refused { reason } => reason.why().to_string(),
            Self::NotPublished { reason } => reason.why().to_string(),
            Self::RefusedAt { reason, at } => format!("{}: {at}", reason.why()),
        }
    }

    /// The stable snake_case code of a (iv), (v) or not-published reason; `None` for the other states.
    #[must_use]
    pub const fn reason_code(&self) -> Option<&'static str> {
        match self {
            Self::Undecidable { why, .. } => Some(why.code()),
            Self::Refused { reason } | Self::RefusedAt { reason, .. } => Some(reason.code()),
            Self::NotPublished { reason } => Some(reason.code()),
            _ => None,
        }
    }
}

/// Whether an issuer note states a (ii) explanation's rule (BD-331.S2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplanationBasis {
    /// The issuer states it: `doc` at `locator` (`sheet!cell`) reads text starting `quote_prefix`, re-read on
    /// every run.
    Stated {
        doc: String,
        locator: String,
        quote_prefix: String,
    },
    /// No issuer note states it; the registry reconstructs it from published cells.
    Reconstructed,
}

/// The missing fact a (iv) instance names when no `(subject, family)` row is registered.
pub const DEFAULT_MISSING_FACT: &str = "the numerator or denominator the issuer used for this rate";

/// The missing fact of a stated-share miss (BD-331.S3).
pub const SHARE_MISSING_FACT: &str = "the attributable cost of sales or ounces the issuer used";

/// What the run knows about one subject's ownership share, for the per-ounce rate the issuer states on an
/// attributable basis (BD-331.S3). A subject with no entry has no registered share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareBasis {
    /// A registered share `num/den` that the same-release Mine Stats label prints; `label_cell` names it.
    Confirmed {
        num: i64,
        den: i64,
        evidence: String,
        label_cell: String,
    },
    /// A registered share the label does not confirm; `why` names the cell, or the label or sheet not found.
    Unconfirmed { why: String },
    /// A region: its numerator rolls up member sites held at different shares. `members` are the sites the
    /// registry maps into it for the release, in registry order (BD-331.S4); none means no registered map.
    Region { members: Vec<String> },
}

/// Locates, by its text, the footnote stating that cost of sales per ounce is cost of sales over ounces sold,
/// both on an attributable basis. Its letter and row differ between vintages, so neither is used. Returns the
/// first matching cell in row order.
#[must_use]
pub fn find_share_footnote(sheet: &Sheet) -> Option<String> {
    const PHRASES: [&str; 4] = [
        "is calculated as cost of sales",
        "divided by ounces sold",
        "attributable basis using",
        "ownership share",
    ];
    sheet.cells_by_coord.keys().find_map(|&(row, col)| {
        let text = cell_text(sheet, row, col)?.to_lowercase();
        PHRASES
            .iter()
            .all(|p| text.contains(p))
            .then(|| format!("{}{row}", col_index_to_letters(col)))
    })
}

const QUARTER_END_MONTHS: [&str; 4] = ["march", "june", "september", "december"];

/// Finds the quarter-to-date "Summary of Operations" sheet of a Mine Stats workbook for `quarter` (`YYYYQn`) by
/// content: A1 reads "Summary of Operations", and a populated column-A period line reads "For the three
/// months ended <last month of the quarter>" with the year as the first number on that row. Exactly one sheet
/// must match.
///
/// # Errors
/// Why no single sheet qualifies.
pub fn find_qtd_sheet<'a>(sheets: &'a [Sheet], quarter: &str) -> Result<&'a Sheet, String> {
    let (year, q) = quarter
        .split_once('Q')
        .and_then(|(y, q)| Some((y.parse::<f64>().ok()?, q.parse::<usize>().ok()?)))
        .filter(|&(_, q)| (1..=4).contains(&q))
        .ok_or_else(|| format!("quarter {quarter:?} is not YYYYQn"))?;
    let period = format!("for the three months ended {}", QUARTER_END_MONTHS[q - 1]);
    let qualifies = |s: &&Sheet| {
        cell_text(s, 1, 1).is_some_and(|t| t.to_lowercase() == "summary of operations")
            && s.cells_by_coord.keys().any(|&(row, col)| {
                col == 1
                    && cell_text(s, row, 1).is_some_and(|t| t.to_lowercase().starts_with(&period))
                    && s.row_cells(row)
                        .iter()
                        .filter(|c| c.col >= 2)
                        .find_map(|c| c.value.as_number())
                        == Some(year)
            })
    };
    let found: Vec<&Sheet> = sheets.iter().filter(qualifies).collect();
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(format!(
            "no sheet with A1 'Summary of Operations' and a column-A line '{period}' for {quarter}"
        )),
        many => Err(format!(
            "{} sheets qualify as the {quarter} quarter-to-date sheet",
            many.len()
        )),
    }
}

/// Confirms a registered share against the issuer's label: exactly one column-A cell of `sheet` must read
/// `<label> (<p>%)`, after stripping trailing footnote digits, with p/100 = num/den exactly. Returns that cell.
///
/// # Errors
/// The cell and the share it prints when they differ, or that the label is missing or repeated.
pub fn confirm_share_label(
    sheet: &Sheet,
    label: &str,
    num: i64,
    den: i64,
) -> Result<String, String> {
    confirm_share_text(sheet, label, num, den, |text| {
        text.trim_end_matches(|c: char| c.is_ascii_digit())
            .strip_prefix(label)?
            .trim_start()
            .strip_prefix('(')?
            .strip_suffix("%)")
    })
}

fn confirm_share_text(
    sheet: &Sheet,
    label: &str,
    num: i64,
    den: i64,
    percentage: impl Fn(&str) -> Option<&str>,
) -> Result<String, String> {
    let mut found: Vec<(String, String)> = Vec::new();
    for &(row, col) in sheet.cells_by_coord.keys() {
        if col != 1 {
            continue;
        }
        let Some(text) = cell_text(sheet, row, col) else {
            continue;
        };
        if let Some(pct) = percentage(&text) {
            found.push((format!("A{row}"), pct.to_string()));
        }
    }
    let (cell, pct) = match found.as_slice() {
        [one] => one,
        [] => {
            return Err(format!(
                "no column-A label '{label} (x%)' on {}",
                sheet.name
            ));
        }
        many => {
            let cells: Vec<&str> = many.iter().map(|(c, _)| c.as_str()).collect();
            return Err(format!(
                "label '{label}' repeats on {} at {}",
                sheet.name,
                cells.join(", ")
            ));
        }
    };
    let printed = decimal_fraction(pct);
    let matches = printed.is_some_and(|(p_num, p_den)| {
        i128::from(p_num) * i128::from(den) == i128::from(num) * 100 * i128::from(p_den)
    });
    if matches {
        Ok(cell.clone())
    } else {
        Err(format!(
            "{}!{cell} prints {pct}%, registered {num}/{den}",
            sheet.name
        ))
    }
}

/// `"61.5"` → `(615, 10)`: a non-negative decimal with at most four places, as an exact fraction.
fn decimal_fraction(s: &str) -> Option<(i64, i64)> {
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    if whole.is_empty()
        || frac.len() > 4
        || !whole
            .bytes()
            .chain(frac.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let den = 10_i64.pow(u32::try_from(frac.len()).ok()?);
    let num = format!("{whole}{frac}").parse::<i64>().ok()?;
    Some((num, den))
}

/// One identity instance: a family checked in one subject column of one table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityInstance {
    pub file: String,
    pub sheet: String,
    pub column: String,
    pub subject: String,
    pub family: IdentityFamily,
    /// The printed total or rate cell the instance is about.
    pub cell: String,
    pub state: IdentityState,
    /// Every cell the state was computed from (bd-sjrh.1, BD-329.S1), with its role and value as read. Not yet
    /// in the payload or the state root.
    pub operands: Vec<Operand>,
    /// The numbers the state was computed from, as the ledger read them (bd-sjrh.1).
    pub calc: Calc,
}

/// The numbers behind an instance's state, out of prose (bd-sjrh.1): what the live-dependency proof checks a
/// perturbed leaf against (BD-338.S2). Not in the payload or the state root; `detail()` is unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Calc {
    /// A footing: the printed total, the sum of its summands, and how many numeric lines its alternate rule
    /// counts.
    Footing {
        printed: i64,
        component_sum: i64,
        k_alt: i64,
    },
    /// A per-ounce rate: printed r, numerator n, counted lines k and ounces q.
    Rate(RateMiss),
    /// The state was decided before any arithmetic (refused or not published).
    None,
}

/// What an operand cell is to its instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperandRole {
    /// The printed total a footing checks.
    Total,
    /// A summand of a footing.
    Line,
    /// A line read only to count it (k): a rate's numerator lines, or block 1 under the AISC footing's alternate
    /// rule. Its value never enters a sum; whether it is a number does.
    Counted,
    /// The printed per-ounce rate.
    Rate,
    Ounces,
    /// The printed total a rate divides.
    Numerator,
    /// A cited non-controlling-interest line; only the operating block decides the cost-of-sales basis.
    NciLine,
    /// A registered reconstruction's component cell.
    Component,
    /// A cell whose text a registered rule checks (label or stated quote).
    LabelCheck,
    /// A region member's printed cost-of-sales rate (BD-331.S4).
    MemberRate,
    /// A region member's printed attributable ounces sold (BD-331.S4).
    MemberOunces,
}

impl OperandRole {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Total => "total",
            Self::Line => "line",
            Self::Counted => "counted",
            Self::Rate => "rate",
            Self::Ounces => "ounces",
            Self::Numerator => "numerator",
            Self::NciLine => "nci_line",
            Self::Component => "component",
            Self::LabelCheck => "label_check",
            Self::MemberRate => "member_rate",
            Self::MemberOunces => "member_ounces",
        }
    }
}

/// An operand's value as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperandValue {
    Int(i64),
    /// A placeholder, text or formula error, as stored.
    Token(String),
    Blank,
    /// A number with no whole displayed value under its format (bd-jg43.3), as its stored text.
    Unrounded(String),
}

/// One cell an instance was computed from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operand {
    pub role: OperandRole,
    pub file: String,
    pub sheet: String,
    pub cell: String,
    pub value: OperandValue,
}

/// A cited operand for which no semantic key can be constructed. The original operand remains in the ledger;
/// keying never drops it or changes its state (BD-332.S2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyingRefusal {
    pub locator: String,
    pub reason: String,
}

/// A registered status covering the full period of one visible all-zero column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZeroColumnStatus {
    pub period: Period,
    pub row: SubjectStatus,
    pub file_sha256: String,
}

/// Numeric and placeholder AISC cells keyed independently of their spreadsheet coordinates (BD-332.S2).
/// Textual `LabelCheck` operands remain context references. Numeric operands in Mine Stats files are keyed by
/// that reader's adapter, which knows their block periods and units.
#[derive(Debug, Clone, Default)]
pub struct AiscClaimIndex {
    pub cells: BTreeMap<String, KeyedCell>,
    pub refusals: Vec<KeyingRefusal>,
    /// Applicable registry rows keyed by `file:sheet!column`.
    pub registered_all_zero: BTreeMap<String, ZeroColumnStatus>,
    /// All-zero columns with no registered subject status for their period, named `file:sheet!column`.
    /// Their numeric zeros remain numbers; the ledger's existing not-published state is not upgraded to a fact.
    pub unregistered_all_zero: Vec<String>,
}

impl AiscClaimIndex {
    #[must_use]
    pub fn all_zero_status(&self, instance: &IdentityInstance) -> Option<&ZeroColumnStatus> {
        if matches!(
            instance.state,
            IdentityState::NotPublished {
                reason: NotPublishedReason::AllZeroColumn
            }
        ) {
            self.registered_all_zero.get(&column_locator(instance))
        } else {
            None
        }
    }
}

fn column_locator(instance: &IdentityInstance) -> String {
    format!("{}:{}!{}", instance.file, instance.sheet, instance.column)
}

struct ConfirmedShare {
    num: i64,
    den: i64,
    evidence: String,
    label_at: String,
    anchor: SourceAnchor,
}

impl ConfirmedShare {
    fn ownership(&self) -> OwnershipBasis {
        OwnershipBasis::Attributable {
            num: self.num,
            den: self.den,
            source: ShareSource::Registry,
        }
    }
}

type ConfirmedShares<'a> = BTreeMap<&'a str, BTreeMap<String, ConfirmedShare>>;

fn confirmed_shares<'a>(
    profile: &IssuerProfile,
    sources: &'a [LoadedSource],
) -> ConfirmedShares<'a> {
    let mut releases = BTreeMap::new();
    for source in sources.iter().filter(|s| s.kind == SourceKind::MineStats) {
        releases.entry(source.quarter.as_str()).or_insert_with(|| {
            crate::share_bases(profile, sources, &source.quarter)
                .into_iter()
                .filter_map(|(subject, basis)| {
                    let ShareBasis::Confirmed {
                        num,
                        den,
                        evidence,
                        label_cell,
                    } = basis
                    else {
                        return None;
                    };
                    let at = label_cell
                        .strip_prefix(&source.file_name)?
                        .strip_prefix(':')?;
                    let (sheet, cell) = at.rsplit_once('!')?;
                    Some((
                        subject,
                        ConfirmedShare {
                            num,
                            den,
                            evidence,
                            anchor: source.workbook.make_anchor(sheet, cell),
                            label_at: label_cell,
                        },
                    ))
                })
                .collect()
        });
    }
    releases
}

/// The row label or footnote states the metric's basis. Corroborate the share across the observation
/// and the publication that reprints it, independently of the identity verdict.
fn period_basis(
    source: &LoadedSource,
    sheet: &Sheet,
    basis_cell: &str,
    subject: &str,
    period: Period,
    shares: &ConfirmedShares<'_>,
) -> Option<(OwnershipBasis, String, Vec<SourceAnchor>)> {
    let ((year, first), (_, last)) = period.months();
    let release = parse_period_code(&source.quarter)?;
    if period.months().1 > release.months().1 {
        return None;
    }
    let printed = shares.get(source.quarter.as_str())?.get(subject)?;
    let mut labels = BTreeSet::from([printed.label_at.as_str()]);
    let mut anchors = vec![
        source.workbook.make_anchor(&sheet.name, basis_cell),
        printed.anchor.clone(),
    ];
    for quarter in first.div_ceil(3)..=last.div_ceil(3) {
        let confirmed = shares
            .get(format!("{year}Q{quarter}").as_str())?
            .get(subject)?;
        if (confirmed.num, confirmed.den) != (printed.num, printed.den) {
            return None;
        }
        if labels.insert(&confirmed.label_at) {
            anchors.push(confirmed.anchor.clone());
        }
    }
    let evidence = format!(
        "{} at {}:{}!{}. Confirmed by {}",
        printed.evidence,
        source.file_name,
        sheet.name,
        basis_cell,
        labels.into_iter().collect::<Vec<_>>().join(", ")
    );
    Some((printed.ownership(), evidence, anchors))
}

/// Builds one public Claim per distinct AISC operand, visible co-product rate and printed company column,
/// keeping every reporting vintage. The anchored gold table's `Total` / `Total Gold` column is keyed as
/// `Total Gold`, with its printed header retained; it does not enter the registered identity population.
/// Other subjects are read from the cell's own registered column, including regional member columns.
/// Comparative and cumulative attributable rows and footnoted cost-of-sales rates need share confirmation
/// in the reporting release and every quarter in the observation. An original-quarter attributable row
/// uses its registered share. Co-product rates keep their own semantic line and identity scope.
#[must_use]
pub fn key_aisc_operands(
    profile: &IssuerProfile,
    sources: &[LoadedSource],
    instances: &[IdentityInstance],
) -> AiscClaimIndex {
    let shares = confirmed_shares(profile, sources);
    let sources: BTreeMap<&str, &LoadedSource> =
        sources.iter().map(|s| (s.file_name.as_str(), s)).collect();
    let operands: BTreeMap<String, &Operand> = instances
        .iter()
        .flat_map(|i| &i.operands)
        .filter(|o| o.role != OperandRole::LabelCheck)
        .map(|o| (format!("{}:{}!{}", o.file, o.sheet, o.cell), o))
        .collect();
    let mut tables: BTreeMap<(String, String), Result<AiscTable, String>> = BTreeMap::new();
    let mut coproduct_rows: BTreeMap<(String, String), BTreeSet<u32>> = BTreeMap::new();
    let mut index = AiscClaimIndex::default();
    for (locator, operand) in operands {
        let result = (|| {
            let source = sources
                .get(operand.file.as_str())
                .ok_or_else(|| "the operand's source file was not loaded".to_string())?;
            if source.kind != SourceKind::AiscReconciliation {
                return Ok(None);
            }
            let sheet = source
                .workbook
                .sheets
                .iter()
                .chain(&source.workbook.hidden_sheets)
                .find(|s| s.name == operand.sheet)
                .ok_or_else(|| "the operand's worksheet was not loaded".to_string())?;
            let table = tables
                .entry((operand.file.clone(), operand.sheet.clone()))
                .or_insert_with(|| {
                    locate_table(sheet, &profile.subjects)?
                        .ok_or_else(|| "the worksheet has no AISC table".to_string())
                })
                .as_ref()
                .map_err(Clone::clone)?;
            let rows = coproduct_rows
                .entry((operand.file.clone(), operand.sheet.clone()))
                .or_insert_with(|| coproduct_rate_rows(sheet));
            key_aisc_operand(profile, source, sheet, table, rows, operand, &shares).map(Some)
        })();
        match result {
            Ok(Some(cell)) => {
                index.cells.insert(locator, cell);
            }
            Ok(None) => {}
            Err(reason) => index.refusals.push(KeyingRefusal { locator, reason }),
        }
    }
    // DESIGN: source assertions outside the identity denominator remain inspectable without manufacturing
    // identities. The anchored gold table supplies the metal for its explicitly printed company Total;
    // co-product rates keep their own lines and never inherit by-product arithmetic conclusions.
    for source in sources
        .values()
        .filter(|s| s.kind == SourceKind::AiscReconciliation)
    {
        for sheet in &source.workbook.sheets {
            let rows = coproduct_rows
                .entry((source.file_name.clone(), sheet.name.clone()))
                .or_insert_with(|| coproduct_rate_rows(sheet));
            let table = tables
                .entry((source.file_name.clone(), sheet.name.clone()))
                .or_insert_with(|| {
                    locate_table(sheet, &profile.subjects)?
                        .ok_or_else(|| "the worksheet has no AISC table".to_string())
                });
            let table = match table.as_ref() {
                Ok(table) => table,
                Err(reason) => {
                    for row in rows.iter() {
                        index.refusals.push(KeyingRefusal {
                            locator: format!("{}:{}!A{row}", source.file_name, sheet.name),
                            reason: reason.clone(),
                        });
                    }
                    continue;
                }
            };
            for header in sheet.row_cells(table.header_row) {
                if header.col < 2 {
                    continue;
                }
                let Some(subject) = cell_text(sheet, table.header_row, header.col)
                    .and_then(|h| aisc_claim_subject(&h, profile))
                else {
                    continue;
                };
                let mut selected = rows.clone();
                if subject == "Total Gold" {
                    selected.extend(aisc_key_rows(table));
                }
                for row in selected {
                    let operand =
                        operand_at(&source.file_name, sheet, row, header.col, OperandRole::Rate);
                    let locator = format!("{}:{}!{}", operand.file, operand.sheet, operand.cell);
                    if index.cells.contains_key(&locator) {
                        continue;
                    }
                    match key_aisc_operand(profile, source, sheet, table, rows, &operand, &shares) {
                        Ok(cell) => {
                            index.cells.insert(locator, cell);
                        }
                        Err(reason) => index.refusals.push(KeyingRefusal { locator, reason }),
                    }
                }
            }
        }
    }
    let mut unregistered = BTreeSet::new();
    for instance in instances.iter().filter(|i| {
        matches!(
            i.state,
            IdentityState::NotPublished {
                reason: NotPublishedReason::AllZeroColumn
            }
        )
    }) {
        let Ok(period) = parse_sheet_period(&instance.sheet) else {
            continue;
        };
        let at = column_locator(instance);
        if let Some(row) = subject_status_for(&profile.subject_statuses, &instance.subject, &period)
        {
            if let Some(source) = sources.get(instance.file.as_str()) {
                index
                    .registered_all_zero
                    .entry(at)
                    .or_insert_with(|| ZeroColumnStatus {
                        period,
                        row: row.clone(),
                        file_sha256: Digest32(source.workbook.sha256).to_hex(),
                    });
            }
        } else {
            unregistered.insert(at);
        }
    }
    index.unregistered_all_zero = unregistered.into_iter().collect();
    index
}

// Only an already anchored gold AISC table may interpret the generic Total header. Changing the global
// registered-subject matcher would also change identity denominators and site-only waterfall selections.
fn aisc_claim_subject<'a>(header: &str, profile: &'a IssuerProfile) -> Option<&'a str> {
    if match_subject(header, &["Total", "Total Gold"]).is_some() {
        Some("Total Gold")
    } else {
        match_subject(header, &profile.subjects)
    }
}

fn key_aisc_operand(
    profile: &IssuerProfile,
    source: &LoadedSource,
    sheet: &Sheet,
    table: &AiscTable,
    coproduct_rows: &BTreeSet<u32>,
    operand: &Operand,
    shares: &ConfirmedShares<'_>,
) -> Result<KeyedCell, String> {
    let (row, col) =
        parse_a1_ref(&operand.cell).ok_or_else(|| "invalid operand cell reference".to_string())?;
    if operand_at(&operand.file, sheet, row, col, operand.role).value != operand.value {
        return Err("the ledger operand no longer matches its source cell".to_string());
    }
    let header = cell_text(sheet, table.header_row, col)
        .ok_or_else(|| "the operand's subject header is missing".to_string())?;
    let subject = aisc_claim_subject(&header, profile)
        .ok_or_else(|| "the operand's subject header is not registered".to_string())?;
    if subject == "Total Gold" {
        let title = cell_text(sheet, 1, 1).unwrap_or_default().to_lowercase();
        let sold = cell_text(sheet, table.ounces_row, 1)
            .unwrap_or_default()
            .to_lowercase();
        if !title.contains("reconciliation of gold cost of sales")
            || !title.contains("all-in sustaining costs")
            || !is_usd_millions_label(&cell_text(sheet, 3, 1).unwrap_or_default().to_lowercase())
            || !sold.contains("attributable basis")
            || !(sold.contains("000s ounces") || sold.contains("thousands of ounces"))
        {
            return Err("company Total requires an explicit gold reconciliation, USD millions and attributable thousand-ounce denominator".into());
        }
    }
    let period = parse_sheet_period(&sheet.name).map_err(|e| e.to_string())?;
    let value = classify(
        sheet.cell(row, col),
        status_for(&profile.subject_statuses, subject, &period),
    )
    .map_err(|e| e.to_string())?;
    let mut rows = aisc_key_rows(table);
    rows.extend(coproduct_rows);
    if !rows.contains(&row) {
        return Err("the operand is outside the table's registered metric rows".to_string());
    }
    let label = aisc_key_label(sheet, table, row)?;
    let occurrence = rows
        .iter()
        .filter(|&&r| r < row)
        .filter(|&&r| aisc_key_label(sheet, table, r).as_deref() == Ok(label.as_str()))
        .count();
    let unit = if row == table.ounces_row {
        "koz"
    } else if [table.cos_rate_row, table.tcc_rate_row, table.aisc_rate_row].contains(&row)
        || coproduct_rows.contains(&row)
    {
        "usd_per_oz"
    } else {
        "usd_m"
    };
    let raw_label = cell_text(sheet, row, 1).unwrap_or_default().to_lowercase();
    let basis_cell = if row == table.cos_rate_row {
        find_share_footnote(sheet)
    } else if raw_label.contains("attributable basis") {
        Some(format!("A{row}"))
    } else {
        None
    };
    let confirmed = basis_cell.as_deref().and_then(|at| {
        if row != table.cos_rate_row && period.code() == source.quarter {
            let share = profile
                .shares
                .iter()
                .find(|share| share.subject == subject)?;
            // DESIGN: keep original-quarter assertions available from a standalone AISC filing.
            // The waterfall checks and binds its same-release label independently.
            let evidence = format!(
                "{}; {}:{}!{at}",
                share.evidence, source.file_name, sheet.name
            );
            let basis = OwnershipBasis::Attributable {
                num: share.num,
                den: share.den,
                source: ShareSource::Registry,
            };
            Some((basis, evidence, Vec::new()))
        } else {
            period_basis(source, sheet, at, subject, period, shares)
        }
    });
    let (basis, basis_evidence, basis_anchors) = confirmed.map_or(
        (OwnershipBasis::Unprinted, None, Vec::new()),
        |(basis, evidence, anchors)| (basis, Some(evidence), anchors),
    );
    let key = PublicKey {
        issuer: profile.issuer.clone(),
        subject: subject.to_string(),
        valid_period: period,
        reporting_vintage: Vintage {
            release: source.quarter.clone(),
            file_sha256: Digest32(source.workbook.sha256).to_hex(),
        },
        ownership_basis: basis,
        scope: if subject == "Total Gold" {
            Scope::Company
        } else {
            scope_for(profile, subject, &source.quarter)
        },
        unit: unit.to_string(),
        line: LineKey {
            label,
            occurrence: u32::try_from(occurrence)
                .map_err(|_| "too many repeated metric labels".to_string())?,
        },
    };
    let mut cell = public_claim_anchored(
        source.workbook.make_anchor(&sheet.name, &operand.cell),
        basis_anchors,
        key,
        value,
    );
    if subject == "Total Gold" {
        cell.label_as_printed = Some(header);
    }
    // The label states attributable basis but contains no numeric ownership share. Preserve that distinction
    // from the registered share used in the key; removing the registry row must remove the supplied basis.
    cell.printed_basis = OwnershipBasis::Unprinted;
    cell.basis_evidence = basis_evidence;
    cell.cite_status(profile);
    Ok(cell)
}

/// The AISC table's explicit dollar-million heading, with its optional per-ounce qualifier.
/// Other currencies, monetary scales and unmatched parentheses never imply USD millions.
#[must_use]
pub fn is_usd_millions_label(label: &str) -> bool {
    let label = label.trim();
    let label = match label.strip_prefix('(') {
        Some(inside) => match inside.strip_suffix(')') {
            Some(inside) => inside.trim(),
            None => return false,
        },
        None => label,
    };
    let (currency, qualifier) = label.split_once(',').unwrap_or((label, ""));
    matches!(
        currency.trim(),
        "$ millions" | "us$ millions" | "usd millions"
    ) && (qualifier.is_empty() || qualifier.trim().starts_with("except per ounce "))
}

/// The explicitly printed gold co-product rate labels; never an inferred credit basis.
#[must_use]
pub fn is_coproduct_rate(label: &str) -> bool {
    [
        "total cash costs per ounce (on a co-product basis)",
        "all-in sustaining costs per ounce (on a co-product basis)",
    ]
    .iter()
    .any(|expected| label.eq_ignore_ascii_case(expected))
}

fn coproduct_rate_rows(sheet: &Sheet) -> BTreeSet<u32> {
    sheet
        .cells_by_coord
        .keys()
        .filter_map(|&(row, col)| {
            (col == 1 && cell_text(sheet, row, col).is_some_and(|label| is_coproduct_rate(&label)))
                .then_some(row)
        })
        .collect()
}

fn aisc_key_rows(table: &AiscTable) -> BTreeSet<u32> {
    table
        .block1
        .iter()
        .chain(&table.block2)
        .copied()
        .chain([
            table.tcc_row,
            table.aisc_row,
            table.ounces_row,
            table.cos_rate_row,
            table.tcc_rate_row,
            table.aisc_rate_row,
        ])
        .collect()
}

/// Evidence for the net AISC reconciliation's attributable-ounce denominator (BD-333).
/// Individual gross-cost and NCI lines retain their own printed Claims and are not relabelled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeBasisEvidence {
    pub basis: OwnershipBasis,
    pub evidence: Vec<String>,
}

/// DESIGN (bd-504e): the current gold reconciliation must state its attributable denominator.
pub(crate) fn attributable_bridge_anchors(
    source: &LoadedSource,
    sheet: &Sheet,
    table: &AiscTable,
) -> Result<Vec<String>, String> {
    if source.kind != SourceKind::AiscReconciliation {
        return Err("the bridge requires a gold AISC reconciliation".to_string());
    }
    let title = cell_text(sheet, 1, 1).unwrap_or_default().to_lowercase();
    let ounces = cell_text(sheet, table.ounces_row, 1)
        .unwrap_or_default()
        .to_lowercase();
    if !title.contains("reconciliation of gold cost of sales")
        || !title.contains("all-in sustaining costs")
        || !ounces.starts_with("ounces sold")
        || !ounces.contains("attributable basis")
        || !(ounces.contains("000s ounces") || ounces.contains("thousands of ounces"))
    {
        return Err(
            "the AISC title or attributable thousand-ounce denominator is not stated".to_string(),
        );
    }
    Ok(vec![
        format!("{}:{}!A1", source.file_name, sheet.name),
        format!("{}:{}!A{}", source.file_name, sheet.name, table.ounces_row),
    ])
}

/// Confirms the bridge's basis from the current reconciliation and same-release Mine Stats.
/// The caller supplies the physical input's already source-bound ownership basis and separately verifies
/// the signed component footing. An absent share, mismatching label or duplicate source refuses.
pub fn bridge_basis(
    profile: &IssuerProfile,
    sources: &[LoadedSource],
    source: &LoadedSource,
    sheet: &Sheet,
    table: &AiscTable,
    subject: &str,
    physical_basis: OwnershipBasis,
) -> Result<BridgeBasisEvidence, String> {
    if profile.regions.iter().any(|s| s == subject) {
        return Err("the bridge requires a gold-site AISC reconciliation".to_string());
    }
    let mut evidence = attributable_bridge_anchors(source, sheet, table)?;
    let (num, den, share_source) = match physical_basis {
        OwnershipBasis::Attributable { num, den, source } if num > 0 && num <= den => {
            (num, den, source)
        }
        OwnershipBasis::Consolidated100 => (1, 1, ShareSource::Printed),
        _ => return Err("the physical input has no explicit ownership share".to_string()),
    };
    let share = profile.shares.iter().find(|s| s.subject == subject);
    if share
        .is_some_and(|s| i128::from(s.num) * i128::from(den) != i128::from(num) * i128::from(s.den))
    {
        return Err(
            "the registered share differs from the physical input's printed share".to_string(),
        );
    }
    let mut stats = sources
        .iter()
        .filter(|s| s.kind == SourceKind::MineStats && s.quarter == source.quarter);
    let Some(stats) = stats.next().filter(|_| stats.next().is_none()) else {
        return Err(
            "exactly one same-release Mine Stats source is required for the basis".to_string(),
        );
    };
    let summary = find_qtd_sheet(&stats.workbook.sheets, &source.quarter)?;
    let label = share.map_or(subject, |s| s.label.as_str());
    let share_evidence = match confirm_share_label(summary, label, num, den) {
        Ok(at) => format!("{}:{}!{at}", stats.file_name, summary.name),
        Err(_) if share_source == ShareSource::Registry => {
            // FACT (W1-DR-01): the stale Porgera label conflicts with the issuer's ownership statement.
            let suffix = format!("% ownership interest in the {subject} joint venture.");
            let at = confirm_share_text(sheet, subject, num, den, |text| {
                let (before, after) = text.split_once(" now holds a ")?;
                let owner = before.split_whitespace().next_back()?;
                after
                    .split_once(&suffix)
                    .filter(|_| owner.eq_ignore_ascii_case(&profile.issuer))
                    .map(|(pct, _)| pct)
            })?;
            format!("{}:{}!{at}", source.file_name, sheet.name)
        }
        Err(why) => return Err(why),
    };
    evidence.push(share_evidence);
    Ok(BridgeBasisEvidence {
        basis: physical_basis,
        evidence,
    })
}

fn aisc_key_label(sheet: &Sheet, table: &AiscTable, row: u32) -> Result<String, String> {
    // A canonical anchor name makes an abbreviated rate label or a changing unit suffix the same metric.
    for (r, anchor) in [
        table.cos_row,
        table.tcc_row,
        table.aisc_row,
        table.ounces_row,
        table.cos_rate_row,
        table.tcc_rate_row,
        table.aisc_rate_row,
    ]
    .into_iter()
    .zip(ROW_ANCHORS)
    {
        if row == r {
            return Ok(anchor.names[0].to_string());
        }
    }
    cell_text(sheet, row, 1)
        .filter(|label| !label.is_empty())
        .map(|label| label.to_lowercase())
        .ok_or_else(|| "the operand's metric label is missing".to_string())
}

/// The operand at `(row, col)` of `sheet` in `file`.
#[must_use]
pub fn operand_at(file: &str, sheet: &Sheet, row: u32, col: u32, role: OperandRole) -> Operand {
    let value = match sheet.cell(row, col) {
        None => OperandValue::Blank,
        Some(c) => match &c.value {
            // The displayed whole number is what the table prints and what the identity sums.
            CellValue::Number(x) => as_int(number_val(c)).map_or_else(
                || OperandValue::Unrounded(c.number_text.clone().unwrap_or_else(|| x.to_string())),
                OperandValue::Int,
            ),
            CellValue::Placeholder(t) | CellValue::Text(t) | CellValue::FormulaError(t) => {
                OperandValue::Token(t.clone())
            }
        },
    };
    Operand {
        role,
        file: file.to_string(),
        sheet: sheet.name.clone(),
        cell: format!("{}{row}", col_index_to_letters(col)),
        value,
    }
}

/// The table cells one instance of `family` in column `col` is computed from. An all-zero column's instances
/// are decided by every used cell of the column. The AISC footing's alternate rule counts block 1's lines too.
/// A cost-of-sales rate with a non-zero operating NCI line also reads the attributable-basis footnote (`footnote`, a cell
/// of this sheet); the registered share's label cell is in another workbook and is added by the caller. A region's
/// such rate also reads each printed member's rate and ounces (`members`, BD-331.S4).
#[allow(clippy::too_many_arguments)]
fn family_operands(
    file: &str,
    sheet: &Sheet,
    t: &AiscTable,
    col: u32,
    family: IdentityFamily,
    all_zero: bool,
    footnote: Option<&str>,
    members: &[(String, u32)],
) -> Vec<Operand> {
    use OperandRole as R;
    let at = |row: u32, role: OperandRole| operand_at(file, sheet, row, col, role);
    let lines = |rows: &[u32]| rows.iter().map(|&r| at(r, R::Line)).collect::<Vec<_>>();
    if all_zero {
        let mut out = lines(&t.block1);
        out.push(at(t.tcc_row, R::Total));
        out.extend(lines(&t.block2));
        out.push(at(t.aisc_row, R::Total));
        out.push(at(t.ounces_row, R::Ounces));
        out.extend([t.cos_rate_row, t.tcc_rate_row, t.aisc_rate_row].map(|r| at(r, R::Rate)));
        return out;
    }
    let mut out = match family {
        IdentityFamily::TccFooting => vec![at(t.tcc_row, R::Total)],
        IdentityFamily::AiscFooting => vec![at(t.aisc_row, R::Total), at(t.tcc_row, R::Line)],
        IdentityFamily::CosPerOunce => vec![
            at(t.cos_rate_row, R::Rate),
            at(t.ounces_row, R::Ounces),
            at(t.cos_row, R::Numerator),
        ],
        IdentityFamily::TccPerOunce => vec![
            at(t.tcc_rate_row, R::Rate),
            at(t.ounces_row, R::Ounces),
            at(t.tcc_row, R::Numerator),
        ],
        IdentityFamily::AiscPerOunce => vec![
            at(t.aisc_rate_row, R::Rate),
            at(t.ounces_row, R::Ounces),
            at(t.aisc_row, R::Numerator),
        ],
    };
    let counted = |rows: &[u32]| rows.iter().map(|&r| at(r, R::Counted)).collect::<Vec<_>>();
    match family {
        IdentityFamily::TccFooting => out.extend(lines(&t.block1)),
        IdentityFamily::AiscFooting => {
            out.extend(counted(&t.block1));
            out.extend(lines(&t.block2));
        }
        IdentityFamily::TccPerOunce => out.extend(counted(&t.block1)),
        IdentityFamily::AiscPerOunce => {
            out.extend(counted(&t.block1));
            out.extend(counted(&t.block2));
        }
        IdentityFamily::CosPerOunce => {
            out.extend(t.nci_rows.iter().map(|&r| at(r, R::NciLine)));
            let nci = cos_needs_share(sheet, t, col);
            if let Some((r, c)) = footnote.filter(|_| nci).and_then(parse_a1_ref) {
                out.push(operand_at(file, sheet, r, c, R::LabelCheck));
            }
            for &(_, m) in members.iter().filter(|_| nci) {
                out.push(operand_at(file, sheet, t.cos_rate_row, m, R::MemberRate));
                out.push(operand_at(file, sheet, t.ounces_row, m, R::MemberOunces));
            }
        }
    }
    out
}

/// A table header that names no registered subject (the column is refused as a whole).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnregisteredHeader {
    pub file: String,
    pub sheet: String,
    pub cell: String,
    pub header: String,
}

/// Located rows of one AISC reconciliation table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiscTable {
    pub cos_row: u32,
    pub tcc_row: u32,
    pub aisc_row: u32,
    pub ounces_row: u32,
    pub cos_rate_row: u32,
    pub tcc_rate_row: u32,
    pub aisc_rate_row: u32,
    pub header_row: u32,
    /// Labelled rows from the cost-of-sales row up to the row before TCC.
    pub block1: Vec<u32>,
    /// Labelled rows strictly between TCC and AISC.
    pub block2: Vec<u32>,
    /// Rows of `block1 ∪ block2` labelled "Non-controlling interests".
    pub nci_rows: Vec<u32>,
}

// A sustaining-cost NCI adjustment changes the AISC bridge, not its earlier cost-of-sales numerator.
// Keep both blocks cited, but only the operating reconciliation can require a COS ownership conversion.
fn cos_needs_share(sheet: &Sheet, table: &AiscTable, col: u32) -> bool {
    table
        .nci_rows
        .iter()
        .any(|&row| table.block1.contains(&row) && non_zero_number(val(sheet, row, col)))
}

/// Lower-case, whitespace-collapsed text of a cell (numbers in `f64` `Display` form).
#[must_use]
pub fn cell_text(sheet: &Sheet, row: u32, col: u32) -> Option<String> {
    let cell = sheet.cell(row, col)?;
    let raw = match &cell.value {
        CellValue::Number(v) => format!("{v}"),
        CellValue::Placeholder(s) | CellValue::FormulaError(s) | CellValue::Text(s) => s.clone(),
    };
    Some(raw.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Matches a header against the registered subjects: exact, or the subject followed by one lower-case
/// footnote letter.
#[must_use]
pub fn match_subject<'a, S: AsRef<str>>(header: &str, subjects: &'a [S]) -> Option<&'a str> {
    subjects.iter().map(AsRef::as_ref).find(|s| {
        header == *s
            || header.strip_prefix(*s).is_some_and(|rest| {
                rest.chars().count() == 1 && rest.chars().all(char::is_lowercase)
            })
    })
}

const COS_LABEL: &str = "cost of sales applicable to gold production";

/// How a [`RowAnchor`] name matches a column-A label (lower-case, whitespace-collapsed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorRule {
    /// The label equals one of the names.
    Exact,
    /// The label starts with one of the names (the ounces row carries a unit suffix).
    Prefix,
}

/// One row `locate_table` anchors on: the first column-A label, in row order, that matches any of `names`.
/// `role` names the row in a table-level refusal ("no '{role}' row").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowAnchor {
    pub role: &'static str,
    pub names: &'static [&'static str],
    pub rule: AnchorRule,
}

impl RowAnchor {
    /// Whether a lower-case, whitespace-collapsed label matches this anchor.
    #[must_use]
    pub fn matches(&self, label: &str) -> bool {
        match self.rule {
            AnchorRule::Exact => self.names.contains(&label),
            AnchorRule::Prefix => self.names.iter().any(|n| label.starts_with(n)),
        }
    }
}

/// The seven rows of an AISC table, in the order `locate_table` reads them (BD-339.S4). The first, cost of
/// sales, decides whether a sheet holds an AISC table at all. The reproduction kit's README prints this list.
pub const ROW_ANCHORS: [RowAnchor; 7] = [
    RowAnchor {
        role: "Cost of sales",
        names: &[COS_LABEL],
        rule: AnchorRule::Exact,
    },
    RowAnchor {
        role: "Total cash costs",
        names: &["total cash costs"],
        rule: AnchorRule::Exact,
    },
    RowAnchor {
        role: "All-in sustaining costs",
        names: &["all-in sustaining costs"],
        rule: AnchorRule::Exact,
    },
    RowAnchor {
        role: "Ounces sold",
        names: &["ounces sold"],
        rule: AnchorRule::Prefix,
    },
    RowAnchor {
        role: "Cost of sales per ounce",
        names: &["cost of sales per ounce", "cos/oz"],
        rule: AnchorRule::Exact,
    },
    RowAnchor {
        role: "Total cash costs per ounce",
        names: &["total cash costs per ounce", "tcc/oz"],
        rule: AnchorRule::Exact,
    },
    RowAnchor {
        role: "All-in sustaining costs per ounce",
        names: &["all-in sustaining costs per ounce", "aisc/oz"],
        rule: AnchorRule::Exact,
    },
];

/// Locates the AISC table on a sheet. `Ok(None)` when the sheet has no cost-of-sales row (not an AISC
/// table); `Err` when it has one but the remaining structure cannot be found (a table-level refusal).
pub fn locate_table<S: AsRef<str>>(
    sheet: &Sheet,
    subjects: &[S],
) -> Result<Option<AiscTable>, String> {
    let mut labels: BTreeMap<u32, String> = BTreeMap::new();
    for &(row, col) in sheet.cells_by_coord.keys() {
        if col == 1
            && let Some(t) = cell_text(sheet, row, 1)
        {
            labels.insert(row, t.to_lowercase());
        }
    }
    let find = |anchor: &RowAnchor| -> Option<u32> {
        labels
            .iter()
            .find(|(_, l)| anchor.matches(l))
            .map(|(r, _)| *r)
    };
    let [cos, tcc, aisc, ounces, cos_rate, tcc_rate, aisc_rate] = &ROW_ANCHORS;
    let Some(cos_row) = find(cos) else {
        return Ok(None);
    };
    let need = |anchor: &RowAnchor| find(anchor).ok_or_else(|| format!("no '{}' row", anchor.role));
    let tcc_row = need(tcc)?;
    let aisc_row = need(aisc)?;
    let ounces_row = need(ounces)?;
    let cos_rate_row = need(cos_rate)?;
    let tcc_rate_row = need(tcc_rate)?;
    let aisc_rate_row = need(aisc_rate)?;
    if !(cos_row < tcc_row && tcc_row < aisc_row) {
        return Err("cost of sales, total cash costs and AISC rows are out of order".to_string());
    }
    let block1: Vec<u32> = labels.range(cos_row..tcc_row).map(|(r, _)| *r).collect();
    let block2: Vec<u32> = labels
        .range(tcc_row + 1..aisc_row)
        .map(|(r, _)| *r)
        .collect();
    let nci_rows = block1
        .iter()
        .chain(&block2)
        .copied()
        .filter(|r| {
            labels
                .get(r)
                .is_some_and(|l| l == "non-controlling interests")
        })
        .collect();

    let mut header_row = None;
    let mut best = 0_usize;
    for row in 1..cos_row {
        let n = sheet
            .row_cells(row)
            .iter()
            .filter(|c| c.col >= 2)
            .filter(|c| match &c.value {
                CellValue::Text(t) => {
                    let h = t.split_whitespace().collect::<Vec<_>>().join(" ");
                    match_subject(&h, subjects).is_some()
                }
                _ => false,
            })
            .count();
        if n > best {
            best = n;
            header_row = Some(row);
        }
    }
    let header_row =
        header_row.ok_or_else(|| "no 'header with a registered subject' row".to_string())?;
    Ok(Some(AiscTable {
        cos_row,
        tcc_row,
        aisc_row,
        ounces_row,
        cos_rate_row,
        tcc_rate_row,
        aisc_rate_row,
        header_row,
        block1,
        block2,
        nci_rows,
    }))
}

/// Why a numeric cell has no displayed whole number for the declared construction (bd-jg43.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Undisplayable {
    /// General (no format) with a non-integer stored value: what it displays depends on the column width.
    GeneralNonInteger,
    /// A format the interpreter refuses (date, scientific, conditional, an unknown id, …) or a bad stored text.
    UnsupportedFormat,
    /// The format shows decimals or a percentage: not a whole displayed number.
    DecimalsShown,
}

impl Undisplayable {
    const fn reason(self) -> RefusedReason {
        match self {
            Self::GeneralNonInteger => RefusedReason::GeneralNonInteger,
            Self::UnsupportedFormat => RefusedReason::UnsupportedFormat,
            Self::DecimalsShown => RefusedReason::DecimalsShown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Val {
    Blank,
    Place,
    /// A number as displayed under its cell's format: always a whole number below 2^53.
    Num(f64),
    /// A number is printed, but not as a whole displayed number; never scored.
    Undisplayable(Undisplayable),
    /// Text or a formula error: present but not a number.
    Other,
}

/// The table's construction sums the numbers as printed (E815), so a numeric cell enters as its displayed value
/// (bd-jg43.2's interpreter over the stored decimal text), never as the stored double: a stored -37.899643
/// under `#,##0` enters as -38 (E823).
fn number_val(cell: &ExtractedCell) -> Val {
    const LIMIT: u128 = 1 << 53;
    match cell.displayed() {
        // A zero section's token (the dash under `"-"`) stands for 0; BD-332 keeps the token itself (E497).
        Some(Ok(d)) if d.token.is_some() => Val::Num(0.0),
        Some(Ok(d)) if d.d == 0 && !d.percent && d.scaled.unsigned_abs() < LIMIT => {
            Val::Num(d.scaled as f64)
        }
        Some(Ok(d)) if d.d > 0 || d.percent => Val::Undisplayable(Undisplayable::DecimalsShown),
        Some(Err(r)) if r.code == numfmt::GENERAL_NON_INTEGER => {
            Val::Undisplayable(Undisplayable::GeneralNonInteger)
        }
        _ => Val::Undisplayable(Undisplayable::UnsupportedFormat),
    }
}

fn val(sheet: &Sheet, row: u32, col: u32) -> Val {
    match sheet.cell(row, col) {
        None => Val::Blank,
        Some(c) => match &c.value {
            CellValue::Placeholder(_) => Val::Place,
            CellValue::Number(_) => number_val(c),
            CellValue::Text(_) | CellValue::FormulaError(_) => Val::Other,
        },
    }
}

/// A number is printed in the cell, whether or not it displays as a whole number.
const fn printed_number(v: Val) -> bool {
    matches!(v, Val::Num(_) | Val::Undisplayable(_))
}

/// A printed number that is not zero, or one whose displayed value is unknown (counted as possibly non-zero).
fn non_zero_number(v: Val) -> bool {
    matches!(v, Val::Undisplayable(_)) || matches!(v, Val::Num(x) if x != 0.0)
}

/// The reason for the first operand with no whole displayed number; `UnsupportedFormat` if none is found.
fn undisplayable_reason(vals: impl IntoIterator<Item = Val>) -> RefusedReason {
    vals.into_iter()
        .find_map(|v| match v {
            Val::Undisplayable(u) => Some(u.reason()),
            _ => None,
        })
        .unwrap_or(RefusedReason::UnsupportedFormat)
}

/// (v) for the first of `rows` with no whole displayed number, naming its cell and format code (`at`).
fn undisplayable_state(
    rows: &[u32],
    v: &dyn Fn(u32) -> Val,
    at: &dyn Fn(u32) -> String,
) -> IdentityState {
    rows.iter()
        .find_map(|&r| match v(r) {
            Val::Undisplayable(u) => Some(IdentityState::RefusedAt {
                reason: u.reason(),
                at: at(r),
            }),
            _ => None,
        })
        .unwrap_or(IdentityState::Refused {
            reason: RefusedReason::UnsupportedFormat,
        })
}

/// Whole number within the exactly representable range.
fn as_int(v: Val) -> Option<i64> {
    const LIMIT: f64 = 9_007_199_254_740_992.0;
    match v {
        Val::Num(x) if x.fract() == 0.0 && x.abs() < LIMIT => Some(x as i64),
        _ => None,
    }
}

fn int_or_place(v: Val) -> bool {
    matches!(v, Val::Place) || as_int(v).is_some()
}

fn line_value(v: Val) -> i64 {
    as_int(v).unwrap_or(0)
}

fn non_numeric(v: Val) -> bool {
    matches!(v, Val::Blank | Val::Other)
}

// The exact kernel binding (BD-331.S6). Every arithmetic decision of the ledger is a run of BD-340's kernel
// (`fmine_numerics::exact_feas`) under the `Closed` tie convention, whose own checkers re-verify each witness and
// certificate before it is reported. The posing is the one this module always used:
// - a footing is its printed total and lines under `ComponentSum`: the printed lines must sum to the printed total
//   (otherwise a residual certificate). A placeholder line is an exact 0 (a zero step), so it widens nothing;
// - its alternative (subtotal rounded once) is the same sum under `RoundedOnce`, where TCC, as a line of the AISC
//   footing, stands for its k₁ numeric block-1 lines: TCC ± k₁/2;
// - a per-ounce rate is R = 1000·s·N/Q with N = n ± k/2 (k numeric lines summed into N; N is exact when k = 0),
//   Q = q ± ½ and R = r ± ½, at the share s (1 at 100%).

/// Why the exact kernel made no claim on an instance: a cap, an overflow, a refusal of the posed input, or a checker
/// rejection. The instance is refused, never decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelIndeterminate(pub String);

/// One printed whole number: step 1 for a rounded figure, 0 for an exact one (the 0 a placeholder stands for).
fn xf_cell(locator: &str, printed: i64, step: i64) -> xf::Cell {
    xf::Cell {
        locator: locator.to_string(),
        sha256: String::new(),
        token: printed.to_string(),
        printed: Rat::from_integer(i128::from(printed)),
        step: Rat::from_integer(i128::from(step)),
        scope: xf::Scope::Visible,
    }
}

/// One connected problem: `Ok(None)` when feasible, `Ok(Some(certificate))` when infeasible.
fn xf_decide(
    cells: &[xf::Cell],
    identities: &[xf::Identity],
    rules: &xf::Rules,
) -> Result<Option<xf::Certificate>, KernelIndeterminate> {
    let components =
        xf::solve(cells, identities, rules).map_err(|e| KernelIndeterminate(e.to_string()))?;
    let [component] = components.as_slice() else {
        return Err(KernelIndeterminate(format!(
            "{} components where one was posed",
            components.len()
        )));
    };
    match &component.outcome {
        xf::Outcome::Feasible { .. } => Ok(None),
        xf::Outcome::Infeasible { certificate } => Ok(Some(certificate.clone())),
        xf::Outcome::NotRefuted => Err(KernelIndeterminate("not refuted".to_string())),
        xf::Outcome::Indeterminate { reason } => Err(KernelIndeterminate(reason.clone())),
    }
}

/// The footing `total = Σ lines` under `construction`, each line `(locator, printed, step)`.
fn footing_decision(
    total: (&str, i64),
    lines: &[(String, i64, i64)],
    construction: xf::Construction,
) -> Result<Option<xf::Certificate>, KernelIndeterminate> {
    let mut cells = vec![xf_cell(total.0, total.1, 1)];
    cells.extend(lines.iter().map(|(l, v, step)| xf_cell(l, *v, *step)));
    let identity = xf::Identity {
        id: "footing".to_string(),
        family: "footing".to_string(),
        closure: xf::Closure::Definitional,
        kind: xf::IdentityKind::Sum {
            total: total.0.to_string(),
            lines: lines.iter().map(|(l, _, _)| l.clone()).collect(),
            signs: vec![1; lines.len()],
        },
    };
    let rules = xf::Rules::new(xf::Convention::Closed).with("footing", construction);
    xf_decide(&cells, &[identity], &rules)
}

/// The per-ounce rate R = 1000·s·N/Q as posed above, at the share s = `share.0/share.1`.
fn rate_posed(
    n: i64,
    k: i64,
    q: i64,
    r: i64,
    share: (i64, i64),
) -> Result<(Vec<xf::Cell>, Vec<xf::Identity>), KernelIndeterminate> {
    let identity = rate_identity("rate", "R", "N", "Q", share)?;
    Ok((
        vec![xf_cell("N", n, k), xf_cell("Q", q, 1), xf_cell("R", r, 1)],
        vec![identity],
    ))
}

fn rate_identity(
    id: &str,
    rate: &str,
    num: &str,
    den: &str,
    share: (i64, i64),
) -> Result<xf::Identity, KernelIndeterminate> {
    let factor = Rat::new(1000 * i128::from(share.0), i128::from(share.1))
        .map_err(|e| KernelIndeterminate(format!("share {}/{}: {e:?}", share.0, share.1)))?;
    Ok(xf::Identity {
        id: id.to_string(),
        family: "per_ounce".to_string(),
        closure: xf::Closure::MayUseUnpublished,
        kind: xf::IdentityKind::Ratio {
            rate: rate.into(),
            num: num.into(),
            den: den.into(),
            factor,
        },
    })
}

/// Whether some N ∈ [n − k/2, n + k/2], Q ∈ [q − ½, q + ½] and R ∈ [r − ½, r + ½] give R = 1000·s·N/Q, at the
/// share s = `share.0/share.1` (`(1, 1)` at 100%): a checked witness or a checked Farkas certificate.
pub fn rate_holds(
    n: i64,
    k: i64,
    q: i64,
    r: i64,
    share: (i64, i64),
) -> Result<bool, KernelIndeterminate> {
    let (cells, identities) = rate_posed(n, k, q, r, share)?;
    let rules = xf::Rules::new(xf::Convention::Closed);
    Ok(xf_decide(&cells, &identities, &rules)?.is_none())
}

/// The exact range of 1000·N/Q over N = n ± k/2, Q = q ± ½: BD-340's implied interval of the rate with its own box
/// dropped (Charnes–Cooper, each end re-decided by checked runs).
pub fn rate_range(n: i64, k: i64, q: i64) -> Result<xf::Interval, KernelIndeterminate> {
    let (cells, identities) = rate_posed(n, k, q, 0, (1, 1))?;
    let rules = xf::Rules::new(xf::Convention::Closed);
    xf::implied_interval(&cells, &identities, &rules, "R", true)
        .map_err(|e| KernelIndeterminate(format!("{e:?}")))
}

/// The printed whole-number rates `[lo, hi]` that [`rate_range`] admits: those x whose box x ± ½ meets it.
pub fn admitted_rates(n: i64, k: i64, q: i64) -> Result<(i64, i64), KernelIndeterminate> {
    let iv = rate_range(n, k, q)?;
    let half = Rat::new(1, 2).map_err(|e| KernelIndeterminate(format!("{e:?}")))?;
    let overflow = |e| KernelIndeterminate(format!("{e:?}"));
    // x + ½ reaches lo (strictly past it at an open end), and x − ½ reaches hi.
    let lo = iv.lo.checked_sub(half).map_err(overflow)?;
    let hi = iv.hi.checked_add(half).map_err(overflow)?;
    let lo = if iv.lo_strict {
        floor(lo) + 1
    } else {
        -floor(Rat::from_integer(0).checked_sub(lo).map_err(overflow)?)
    };
    let hi = if iv.hi_strict {
        -floor(Rat::from_integer(0).checked_sub(hi).map_err(overflow)?) - 1
    } else {
        floor(hi)
    };
    let fit = |x: i128| i64::try_from(x).map_err(|e| KernelIndeterminate(format!("{e}")));
    Ok((fit(lo)?, fit(hi)?))
}

/// `x` as a whole number, if it is one within `i64`.
fn whole(x: Rat) -> Option<i64> {
    if x.den() == 1 {
        i64::try_from(x.num()).ok()
    } else {
        None
    }
}

/// ⌊x⌋.
fn floor(x: Rat) -> i128 {
    let (num, den) = if x.den() < 0 {
        (-x.num(), -x.den())
    } else {
        (x.num(), x.den())
    };
    num.div_euclid(den)
}

/// [`rate_range`] as `[lo, hi]` to three places, rounded outward so the text contains the exact range (display
/// only).
#[must_use]
pub fn implied_rate_text(n: i64, k: i64, q: i64) -> String {
    match rate_range(n, k, q) {
        Ok(iv) => outward_interval(iv).unwrap_or_else(|| "[no range: overflow]".to_string()),
        Err(KernelIndeterminate(why)) => format!("[no range: {why}]"),
    }
}

/// Closed display enclosure at three decimal places. Decisions use the exact endpoints.
#[must_use]
pub fn outward_interval(iv: xf::Interval) -> Option<String> {
    let milli = |x: Rat, up: bool| -> Option<String> {
        let thousand = Rat::from_integer(1000);
        let scaled = x.checked_mul(thousand).ok()?;
        let m = if up {
            -floor(Rat::from_integer(0).checked_sub(scaled).ok()?)
        } else {
            floor(scaled)
        };
        let sign = if m < 0 { "-" } else { "" };
        let m = m.abs();
        Some(format!("{sign}{}.{:03}", m / 1000, m % 1000))
    };
    Some(format!(
        "[{}, {}]",
        milli(iv.lo, false)?,
        milli(iv.hi, true)?
    ))
}

/// The shares s for which the printed n, q, r fit 1000·s·N/Q (N = n ± k/2, Q = q ± 1/2, R = r ± 1/2, all
/// positive), as exact fractions `(num, den)`: s ∈ [(r − ½)(q − ½)/(1000(n + k/2)), (r + ½)(q + ½)/(1000(n − k/2))].
/// The ratio R·Q/(1000·N) is continuous on the box, so every share in between is attained.
#[must_use]
pub fn feasible_share(n: i64, k: i64, q: i64, r: i64) -> Option<((i128, i128), (i128, i128))> {
    let (n, k, q, r) = (i128::from(n), i128::from(k), i128::from(q), i128::from(r));
    if 2 * n - k < 1 || k < 0 || q < 1 || r < 1 {
        return None;
    }
    Some((
        ((2 * r - 1) * (2 * q - 1), 2000 * (2 * n + k)),
        ((2 * r + 1) * (2 * q + 1), 2000 * (2 * n - k)),
    ))
}

/// A positive fraction as decimal text with four places, rounded down or up (display only).
fn four_places((num, den): (i128, i128), round_up: bool) -> String {
    let scaled = num * 10_000;
    let t = if round_up {
        (scaled + den - 1) / den
    } else {
        scaled / den
    };
    format!("{}.{:04}", t / 10_000, t % 10_000)
}

/// [`feasible_share`] as `[lo, hi]` to four places, rounded outward so the text contains the exact interval.
#[must_use]
pub fn feasible_share_text(n: i64, k: i64, q: i64, r: i64) -> Option<String> {
    feasible_share(n, k, q, r)
        .map(|(lo, hi)| format!("[{}, {}]", four_places(lo, false), four_places(hi, true)))
}

/// The state of a cost-of-sales-per-ounce instance with non-zero operating non-controlling interests
/// (BD-331.S3). The sheet's footnote states the rate on an attributable basis, so the rate is checked at the
/// subject's registered, label-confirmed share; regions and sites without a confirmed share stay (v).
fn stated_share_state(
    sheet: &str,
    footnote: Option<&str>,
    share: Option<&ShareBasis>,
    miss: RateMiss,
) -> IdentityState {
    let refused = |reason| IdentityState::Refused { reason };
    let Some(footnote) = footnote else {
        return refused(RefusedReason::FootnoteNotFound);
    };
    let (num, den, evidence, label_cell) = match share {
        Some(ShareBasis::Region { .. }) => return refused(RefusedReason::RegionalNumerator),
        None => return refused(RefusedReason::NoRegisteredShare),
        Some(ShareBasis::Unconfirmed { why }) => {
            return IdentityState::RefusedAt {
                reason: RefusedReason::ShareNotConfirmed,
                at: why.clone(),
            };
        }
        Some(ShareBasis::Confirmed {
            num,
            den,
            evidence,
            label_cell,
        }) => (*num, *den, evidence, label_cell),
    };
    let Some(s_interval) = feasible_share_text(miss.n, miss.k, miss.q, miss.r) else {
        return refused(RefusedReason::ShareRuleNeedsPositive);
    };
    let share = StatedShare {
        num,
        den,
        evidence: evidence.clone(),
        footnote: format!("{sheet}!{footnote}"),
        label_cell: label_cell.clone(),
    };
    let at = |k| rate_holds(miss.n, k, miss.q, miss.r, (num, den));
    match (at(miss.k), at(1)) {
        (Err(_), _) | (_, Err(_)) => refused(RefusedReason::KernelIndeterminate),
        (Ok(true), Ok(alternate_consistent)) => IdentityState::Consistent {
            alternate_consistent,
            basis: Some(ConsistentBasis::Share(share)),
        },
        (Ok(false), Ok(_)) => IdentityState::Undecidable {
            why: Undecided::ShareOutside {
                miss,
                share,
                s_interval,
            },
            missing_fact: SHARE_MISSING_FACT.to_string(),
            closing_document: None,
        },
    }
}

/// What a region's (iv) leaves open (BD-331.S4): prose, no digits.
pub const REGION_MISSING_FACT: &str = "each member's attributable cost of sales and ounces sold behind the \
region's figure, including members that sold nothing or that the table does not print";

/// A region member's rate or ounces cell as the regional rule reads it (BD-331.S4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemberVal {
    /// A whole displayed number.
    Whole(i64),
    /// A numeric zero its format shows as a token (the dash of a zero section).
    ZeroToken,
    /// A text placeholder.
    Place,
    Other,
}

impl MemberVal {
    fn read(sheet: &Sheet, row: u32, col: u32) -> Self {
        let Some(c) = sheet.cell(row, col) else {
            return Self::Other;
        };
        match &c.value {
            CellValue::Placeholder(_) => Self::Place,
            CellValue::Number(_) if matches!(c.displayed(), Some(Ok(d)) if d.token.is_some()) => {
                Self::ZeroToken
            }
            CellValue::Number(_) => as_int(number_val(c)).map_or(Self::Other, Self::Whole),
            CellValue::Text(_) | CellValue::FormulaError(_) => Self::Other,
        }
    }

    const fn is_zero(self) -> bool {
        matches!(self, Self::ZeroToken | Self::Whole(0))
    }
}

/// A region's cost of sales per ounce against its registered members (BD-331.S4), on a sheet whose footnote
/// states the rate on an attributable basis. Each printed member is weighed when its rate and ounces are whole
/// numbers with ounces not zero, and left out as having sold nothing when both are zero or both placeholders;
/// anything else refuses, naming the cell (the rate's if it is not whole, else the ounces'). The weighed members'
/// ounces must sum to the region's (the declared component sum). Then the McCormick relaxation of the weighted
/// mean: a checked certificate is (iv). Where it does not refute, the exact decision runs: weights reaching the
/// rate, their witness checked, are (i) `MembersExact`; none is (iv) ([`EXACT_REGION_REFUTATION`]); no answer
/// (arithmetic overflow or an unchecked witness) leaves (i) `relaxation_only`. The alternative construction (the region's
/// ounces rounded once) is reported, never scored.
fn regional_state(
    sheet: &Sheet,
    t: &AiscTable,
    col: u32,
    region: &RegionColumns,
    miss: RateMiss,
) -> IdentityState {
    let at = |row: u32, c: u32| format!("{}{row}", col_index_to_letters(c));
    let refused_at = |reason, at: String| IdentityState::RefusedAt { reason, at };
    if let Some(header) = &region.ambiguous {
        return refused_at(RefusedReason::RegionMemberOperand, header.clone());
    }
    let mut weighting = MemberWeighting {
        used: Vec::new(),
        excluded: Vec::new(),
        absent: region.absent.clone(),
    };
    for (subject, m) in &region.members {
        let (rate_cell, ounces_cell) = (at(t.cos_rate_row, *m), at(t.ounces_row, *m));
        match (
            MemberVal::read(sheet, t.cos_rate_row, *m),
            MemberVal::read(sheet, t.ounces_row, *m),
        ) {
            (MemberVal::Whole(rate), MemberVal::Whole(ounces)) if ounces != 0 => {
                if ounces < 0 {
                    return refused_at(RefusedReason::RegionMemberOperand, ounces_cell);
                }
                weighting.used.push(WeightedMember {
                    subject: subject.clone(),
                    rate_cell,
                    rate,
                    ounces_cell,
                    ounces,
                });
            }
            (r, o)
                if (r.is_zero() && o.is_zero())
                    || (r, o) == (MemberVal::Place, MemberVal::Place) =>
            {
                weighting.excluded.push(subject.clone());
            }
            (MemberVal::Whole(_), _) => {
                return refused_at(RefusedReason::RegionMemberOperand, ounces_cell);
            }
            _ => return refused_at(RefusedReason::RegionMemberOperand, rate_cell),
        }
    }
    if weighting.used.is_empty() {
        return IdentityState::Refused {
            reason: RefusedReason::RegionNoMembers,
        };
    }
    match weighting
        .used
        .iter()
        .try_fold(0_i64, |sum, m| sum.checked_add(m.ounces))
    {
        Some(sum) if sum == miss.q => {}
        Some(_) => return refused_at(RefusedReason::RegionOuncesDoNotFoot, at(t.ounces_row, col)),
        None => {
            return IdentityState::Refused {
                reason: RefusedReason::KernelIndeterminate,
            };
        }
    }
    match region_decision(
        &at(t.cos_rate_row, col),
        &at(t.ounces_row, col),
        miss,
        &weighting,
    ) {
        Ok((Some(certificate), _)) => IdentityState::Undecidable {
            why: Undecided::RegionOutsideMembers {
                weighting,
                certificate,
            },
            missing_fact: REGION_MISSING_FACT.to_string(),
            closing_document: None,
        },
        Ok((None, alternate_consistent)) => match exact_region_holds(miss.r, &weighting) {
            Some(true) => IdentityState::Consistent {
                alternate_consistent,
                basis: Some(ConsistentBasis::MembersExact(weighting)),
            },
            Some(false) => IdentityState::Undecidable {
                why: Undecided::RegionOutsideMembers {
                    weighting,
                    certificate: EXACT_REGION_REFUTATION.to_string(),
                },
                missing_fact: REGION_MISSING_FACT.to_string(),
                closing_document: None,
            },
            None => IdentityState::Consistent {
                alternate_consistent,
                basis: Some(ConsistentBasis::Members(weighting)),
            },
        },
        Err(_) => IdentityState::Refused {
            reason: RefusedReason::KernelIndeterminate,
        },
    }
}

/// The `certificate` of a region the exact decision refutes where the McCormick relaxation does not (BD-331.S4).
pub const EXACT_REGION_REFUTATION: &str = "exact_weighted_mean";

/// The exact decision on a region's printed rate `r` against its weighed members, every printed value a whole
/// number standing for its closed box ±½, the members' ounces free of the region's (the component sum):
/// `Some(true)` with a witness checked exactly, `Some(false)` when no weights reach the rate, `None` on overflow
/// or an unchecked witness. The exact decision takes linear work in the number of members.
fn exact_region_holds(r: i64, weighting: &MemberWeighting) -> Option<bool> {
    let half = Rat::from_integer(1)
        .checked_div(Rat::from_integer(2))
        .ok()?;
    let closed = |v: i64| -> Option<crate::mine_ledger::Interval> {
        let v = Rat::from_integer(i128::from(v));
        Some((v.checked_sub(half).ok()?, v.checked_add(half).ok()?))
    };
    let parts = weighting
        .used
        .iter()
        .map(|m| Some((closed(m.rate)?, closed(m.ounces)?)))
        .collect::<Option<Vec<_>>>()?;
    crate::mine_ledger::weighted_mean_holds(closed(r)?, &parts)
}

/// The kernel's verdict on a region against its weighed members: under the component sum, the digest of a checked
/// refutation or `None` when not refuted; and whether the rounded-once alternative (the region's ounces kept in
/// their own printed box) is not refuted either. No rate is posed with a numerator: the table prints cost of sales
/// on a consolidated basis, never the attributable numerator the rate divides, so the check is the weighted mean,
/// which can refute but never give a witness.
fn region_decision(
    rate_cell: &str,
    ounces_cell: &str,
    miss: RateMiss,
    weighting: &MemberWeighting,
) -> Result<(Option<String>, bool), KernelIndeterminate> {
    const FAMILY: &str = "region_ounces";
    let mut cells = vec![
        xf_cell(rate_cell, miss.r, 1),
        xf_cell(ounces_cell, miss.q, 1),
    ];
    let mut members = Vec::new();
    for m in &weighting.used {
        cells.push(xf_cell(&m.rate_cell, m.rate, 1));
        cells.push(xf_cell(&m.ounces_cell, m.ounces, 1));
        members.push(xf::RateCells {
            rate: m.rate_cell.clone(),
            weight: m.ounces_cell.clone(),
            numerator: None,
        });
    }
    let region = xf::RateCells {
        rate: rate_cell.to_string(),
        weight: ounces_cell.to_string(),
        numerator: None,
    };
    let identities = xf::region_against_members(
        "region",
        FAMILY,
        xf::Closure::MayUseUnpublished,
        Rat::from_integer(1000),
        &region,
        &members,
    );
    let run = |construction| -> Result<(xf::Rules, xf::Outcome), KernelIndeterminate> {
        let rules = xf::Rules::new(xf::Convention::Closed).with(FAMILY, construction);
        let components = xf::solve(&cells, &identities, &rules)
            .map_err(|e| KernelIndeterminate(e.to_string()))?;
        let [component] = components.as_slice() else {
            return Err(KernelIndeterminate(format!(
                "{} components where one was posed",
                components.len()
            )));
        };
        Ok((rules, component.outcome.clone()))
    };
    let refuted = |rules: &xf::Rules, outcome: xf::Outcome| match outcome {
        xf::Outcome::Infeasible { certificate } => {
            xf::certificate_digest(&cells, &identities, rules, &certificate)
                .map(Some)
                .map_err(|e| KernelIndeterminate(format!("{e:?}")))
        }
        xf::Outcome::NotRefuted => Ok(None),
        xf::Outcome::Feasible { .. } => Err(KernelIndeterminate(
            "a weighted mean was reported feasible".to_string(),
        )),
        xf::Outcome::Indeterminate { reason } => Err(KernelIndeterminate(reason)),
    };
    let (rules, outcome) = run(xf::Construction::ComponentSum)?;
    let primary = refuted(&rules, outcome)?;
    let (rules, outcome) = run(xf::Construction::RoundedOnce)?;
    let alternate_consistent = refuted(&rules, outcome)?.is_none();
    Ok((primary, alternate_consistent))
}

/// Whether adding a registered component c (printed, so c ± ½) to the numerator closes the rate: [`rate_holds`]
/// at 100% for N = (n + c) ± (k + 1)/2.
pub fn reconstruction_holds(miss: RateMiss, c: i64) -> Result<bool, KernelIndeterminate> {
    let Some(n) = miss.n.checked_add(c) else {
        return Err(KernelIndeterminate(
            "numerator plus component overflows".to_string(),
        ));
    };
    rate_holds(n, miss.k + 1, miss.q, miss.r, (1, 1))
}

/// A per-ounce miss handed to the caller for a registered-reconstruction attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateMiss {
    pub n: i64,
    pub k: i64,
    pub q: i64,
    pub r: i64,
}

/// One column of Appendix K.4's cheapest common test (bd-prmn.8): the printed cost of sales per ounce against
/// 1000·s·N/Q at the column's basis. A diagnostic: never a ledger state and not in the state root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneCellCheck {
    pub file: String,
    pub sheet: String,
    pub column: String,
    pub subject: String,
    pub region: bool,
    pub outcome: OneCellOutcome,
}

/// What the one-cell check found for one column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OneCellOutcome {
    /// No basis to check at. When only the basis is refused (the operands are valid integers), `at_full` and
    /// `at_share` still report checks without ownership conversion and at the registered share; otherwise both are `None`.
    Refused {
        reason: &'static str,
        at_full: Option<bool>,
        at_share: Option<bool>,
    },
    Checked {
        /// The numerator multiplier: `(1, 1)` uses the amount as printed, without claiming 100% mine ownership;
        /// a non-zero operating NCI line requires the registered, label-confirmed share.
        basis: (i64, i64),
        pass: bool,
        /// The check using the numerator as printed, with no ownership conversion.
        at_full: bool,
        /// The check at the subject's registered share, for a site that has one, whatever the column's basis.
        at_share: Option<bool>,
        /// The ounces (000s) that would close the check at `basis`, three places, rounded outward.
        implied_oz: (String, String),
    },
}

impl OneCellCheck {
    /// `pass`, `fail` or `refused`.
    #[must_use]
    pub fn state(&self) -> &'static str {
        match self.outcome {
            OneCellOutcome::Refused { .. } => "refused",
            OneCellOutcome::Checked { pass: true, .. } => "pass",
            OneCellOutcome::Checked { pass: false, .. } => "fail",
        }
    }
}

/// DESIGN (bd-4wvl.9). Keep all three rate boxes, releasing only the common
/// sold-ounce box. This is a conditional arithmetic diagnostic, never a correction.
#[derive(Debug)]
pub struct SharedOunces<'a> {
    pub ounces_cell: &'a str,
    pub printed_koz: i64,
    pub printed_box: xf::Interval,
    pub inputs: Vec<RateInput<'a>>,
    /// None means even freeing the volume cannot reconcile the three rates.
    pub implied_koz: Option<xf::Interval>,
    pub fits_printed: bool,
}

#[derive(Debug)]
pub struct RateInput<'a> {
    pub family: IdentityFamily,
    pub numerator_cell: &'a str,
    pub rate_cell: &'a str,
    pub values: RateMiss,
    pub multiplier: (i64, i64),
    pub fits_individually: bool,
}

impl OneCellCheck {
    /// Use the cost-of-sales multiplier confirmed on this sheet. TCC and AISC
    /// are already on the sold-ounce basis. Each numerator keeps its own k/2.
    pub fn shared_ounces<'a>(
        &self,
        instances: &'a [IdentityInstance],
    ) -> Result<SharedOunces<'a>, &'static str> {
        if self.region {
            return Err("regional figures need member weighting");
        }
        let basis = match self.outcome {
            OneCellOutcome::Checked { basis, .. } => basis,
            OneCellOutcome::Refused { reason, .. } => return Err(reason),
        };
        let mut inputs = Vec::new();
        let mut common = None;
        for row in instances.iter().filter(|i| {
            i.file == self.file
                && i.sheet == self.sheet
                && i.column == self.column
                && i.subject == self.subject
                && !i.family.is_footing()
        }) {
            let Calc::Rate(values) = row.calc else {
                return Err("incomplete rate inputs");
            };
            let multiplier = match &row.state {
                IdentityState::Consistent { basis: None, .. }
                | IdentityState::Undecidable {
                    why: Undecided::RateOutside(_),
                    ..
                } => (1, 1),
                IdentityState::Consistent {
                    basis: Some(ConsistentBasis::Share(s)),
                    ..
                }
                | IdentityState::Undecidable {
                    why: Undecided::ShareOutside { share: s, .. },
                    ..
                } => (s.num, s.den),
                _ => return Err("rate uses a reconstruction or has no direct arithmetic verdict"),
            };
            let expected = if row.family == IdentityFamily::CosPerOunce {
                basis
            } else {
                (1, 1)
            };
            if multiplier != expected
                || values.n <= 0
                || values.q <= 0
                || values.r <= 0
                || values.k < 0
            {
                return Err("unconfirmed basis or non-positive rate inputs");
            }
            let at = |role, expected| {
                let mut cells = row.operands.iter().filter(|c| c.role == role);
                let c = cells.next()?;
                (cells.next().is_none()
                    && c.file == row.file
                    && c.sheet == row.sheet
                    && c.value == OperandValue::Int(expected)
                    && c.cell.trim_end_matches(|ch: char| ch.is_ascii_digit()) == row.column)
                    .then_some(c.cell.as_str())
            };
            let q =
                at(OperandRole::Ounces, values.q).ok_or("missing or ambiguous volume source")?;
            if common
                .replace((q, values.q))
                .is_some_and(|prior| prior != (q, values.q))
            {
                return Err("rates cite different sold ounces");
            }
            if at(OperandRole::Rate, values.r) != Some(&row.cell) {
                return Err("rate source mismatch");
            }
            inputs.push(RateInput {
                family: row.family,
                numerator_cell: at(OperandRole::Numerator, values.n)
                    .ok_or("numerator source mismatch")?,
                rate_cell: &row.cell,
                values,
                multiplier,
                fits_individually: matches!(row.state, IdentityState::Consistent { .. }),
            });
        }
        inputs.sort_by_key(|r| r.family);
        if inputs
            .iter()
            .map(|r| r.family)
            .ne(IdentityFamily::ALL.into_iter().filter(|f| !f.is_footing()))
        {
            return Err("expected one rate for each of cost of sales, total cash costs and AISC");
        }
        let (ounces_cell, printed_koz) = common.ok_or("missing volume source")?;
        solve_shared_ounces(ounces_cell, printed_koz, inputs)
    }
}

fn solve_shared_ounces<'a>(
    ounces_cell: &'a str,
    printed_koz: i64,
    inputs: Vec<RateInput<'a>>,
) -> Result<SharedOunces<'a>, &'static str> {
    let q = xf_cell(ounces_cell, printed_koz, 1);
    let printed_box = xf::Convention::Closed
        .interval(q.printed, Rat::new(1, 2).map_err(|_| "invalid half step")?)
        .map_err(|_| "volume interval overflow")?;
    let mut cells = vec![q];
    let mut ids = Vec::new();
    for i in &inputs {
        cells.push(xf_cell(i.numerator_cell, i.values.n, i.values.k));
        cells.push(xf_cell(i.rate_cell, i.values.r, 1));
        ids.push(
            rate_identity(
                i.family.as_str(),
                i.rate_cell,
                i.numerator_cell,
                ounces_cell,
                i.multiplier,
            )
            .map_err(|_| "invalid ownership multiplier")?,
        );
    }
    let rules = xf::Rules::new(xf::Convention::Closed);
    let implied_koz = match xf::implied_interval(&cells, &ids, &rules, ounces_cell, true) {
        Ok(interval) => Some(interval),
        Err(xf::ImpliedError::Infeasible) => None,
        Err(_) => return Err("exact solver could not bound common ounces"),
    };
    // DESIGN. Reinsert the printed box for a checked witness or conflict,
    // including when the only common volume is an exact endpoint.
    let fits_printed = xf_decide(&cells, &ids, &rules)
        .map_err(|_| "exact solver could not check the printed volume")?
        .is_none();
    if fits_printed && implied_koz.is_none() {
        return Err("printed and released volume checks disagree");
    }
    Ok(SharedOunces {
        ounces_cell,
        printed_koz,
        printed_box,
        inputs,
        implied_koz,
        fits_printed,
    })
}

/// The ounces Q for which 1000·s·N/Q meets [r − ½, r + ½] for some N ∈ [n − ½, n + ½], at s = a/b (n, r, a, b
/// ≥ 1): [1000·a·(2n − 1)/(b·(2r + 1)), 1000·a·(2n + 1)/(b·(2r − 1))], to three places, rounded outward.
#[must_use]
pub fn implied_ounces(n: i64, r: i64, a: i64, b: i64) -> (String, String) {
    let (n, r, a, b) = (i128::from(n), i128::from(r), i128::from(a), i128::from(b));
    let three = |num: i128, den: i128, up: bool| {
        let t = if up {
            (num * 1000 + den - 1) / den
        } else {
            num * 1000 / den
        };
        format!("{}.{:03}", t / 1000, t % 1000)
    };
    (
        three(1000 * a * (2 * n - 1), b * (2 * r + 1), false),
        three(1000 * a * (2 * n + 1), b * (2 * r - 1), true),
    )
}

/// Appendix K.4's one-cell check on every registered-subject column of one located table (bd-prmn.8). `shares`
/// is what the run confirmed (as for the ledger); `registered` each subject's registered share, confirmed or not.
pub fn one_cell_checks<S: AsRef<str>>(
    file: &str,
    sheet: &Sheet,
    table: &AiscTable,
    subjects: &[S],
    shares: &BTreeMap<String, ShareBasis>,
    registered: &BTreeMap<String, (i64, i64)>,
    out: &mut Vec<OneCellCheck>,
) {
    let footnote = find_share_footnote(sheet).is_some();
    for c in sheet
        .row_cells(table.header_row)
        .iter()
        .filter(|c| c.col >= 2)
    {
        let Some(header) = cell_text(sheet, table.header_row, c.col) else {
            continue;
        };
        if header.to_lowercase() == "footnote" {
            continue;
        }
        let Some(subject) = match_subject(&header, subjects) else {
            continue;
        };
        let share = shares.get(subject);
        let region = matches!(share, Some(ShareBasis::Region { .. }));
        let site_share = registered.get(subject).copied().filter(|_| !region);
        out.push(OneCellCheck {
            file: file.to_string(),
            sheet: sheet.name.clone(),
            column: col_index_to_letters(c.col),
            subject: subject.to_string(),
            region,
            outcome: one_cell_outcome(sheet, table, c.col, footnote, share, site_share),
        });
    }
}

fn one_cell_outcome(
    sheet: &Sheet,
    t: &AiscTable,
    col: u32,
    footnote: bool,
    share: Option<&ShareBasis>,
    site_share: Option<(i64, i64)>,
) -> OneCellOutcome {
    let v = |row: u32| val(sheet, row, col);
    let refused = |reason: &'static str| OneCellOutcome::Refused {
        reason,
        at_full: None,
        at_share: None,
    };
    let mut used: Vec<u32> = t.block1.clone();
    used.push(t.tcc_row);
    used.extend(&t.block2);
    used.extend([
        t.aisc_row,
        t.ounces_row,
        t.cos_rate_row,
        t.tcc_rate_row,
        t.aisc_rate_row,
    ]);
    if used
        .iter()
        .all(|&r| matches!(v(r), Val::Place) || v(r) == Val::Num(0.0))
    {
        return refused("all-zero column");
    }
    let (vn, vq, vr) = (v(t.cos_row), v(t.ounces_row), v(t.cos_rate_row));
    if !printed_number(vr) {
        return refused("rate not published");
    }
    if !printed_number(vq) {
        return refused("ounces not numeric");
    }
    if vr == Val::Num(0.0) || vq == Val::Num(0.0) {
        return refused("zero rate or ounces");
    }
    if !printed_number(vn) {
        return refused("cost of sales not numeric");
    }
    let (Some(n), Some(q), Some(r)) = (as_int(vn), as_int(vq), as_int(vr)) else {
        return refused(undisplayable_reason([vn, vq, vr]).why());
    };
    if n < 1 || q < 1 || r < 1 {
        return refused("non-positive operand");
    }
    let at = |share| rate_holds(n, 1, q, r, share);
    let (Ok(at_full), Ok(at_share)) = (at((1, 1)), site_share.map(at).transpose()) else {
        return refused("exact kernel made no claim");
    };
    let nci = cos_needs_share(sheet, t, col);
    let unbased = |reason: &'static str| OneCellOutcome::Refused {
        reason,
        at_full: Some(at_full),
        at_share,
    };
    let basis = if !nci {
        (1, 1)
    } else {
        match share {
            Some(ShareBasis::Region { .. }) => {
                return unbased("regional numerator needs member weighting");
            }
            _ if !footnote => return unbased("attributable-basis footnote not found"),
            None => return unbased("no registered share"),
            Some(ShareBasis::Unconfirmed { .. }) => {
                return unbased("registered share not confirmed by label");
            }
            Some(ShareBasis::Confirmed { num, den, .. }) => (*num, *den),
        }
    };
    let (a, b) = basis;
    let Ok(pass) = at(basis) else {
        return refused("exact kernel made no claim");
    };
    OneCellOutcome::Checked {
        basis,
        pass,
        at_full,
        at_share,
        implied_oz: implied_ounces(n, r, a, b),
    }
}

/// K.4's verdict over a run's one-cell checks: the failing columns outside the items `k4_item` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneCellVerdict {
    pub fail: usize,
    pub k4_fail: usize,
    pub other_fail: usize,
    /// "site-specific" when no column outside the K.4 items fails, otherwise "basis rule".
    pub verdict: &'static str,
    /// The failing columns outside the K.4 items by group, most first.
    pub pattern: Vec<(FailGroup, usize)>,
}

/// A group of failing columns: (subject, basis, passes at the other basis).
pub type FailGroup = (String, (i64, i64), Option<bool>);

/// Groups the failing checks outside `k4_item` (Appendix K.4: "if only these columns fail, the cause is
/// site-specific, not a basis rule"). The other basis is the registered share for a column on 100%, and 100%
/// for a column on a share.
#[must_use]
pub fn one_cell_verdict(
    checks: &[OneCellCheck],
    k4_item: &dyn Fn(&OneCellCheck) -> bool,
) -> OneCellVerdict {
    let mut groups: BTreeMap<FailGroup, usize> = BTreeMap::new();
    let (mut fail, mut k4_fail) = (0, 0);
    for c in checks {
        let OneCellOutcome::Checked {
            basis,
            pass: false,
            at_full,
            at_share,
            ..
        } = &c.outcome
        else {
            continue;
        };
        fail += 1;
        if k4_item(c) {
            k4_fail += 1;
            continue;
        }
        let other = if *basis == (1, 1) {
            *at_share
        } else {
            Some(*at_full)
        };
        *groups
            .entry((c.subject.clone(), *basis, other))
            .or_default() += 1;
    }
    let mut pattern: Vec<_> = groups.into_iter().collect();
    pattern.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.0.cmp(&y.0.0)));
    let other_fail = fail - k4_fail;
    OneCellVerdict {
        fail,
        k4_fail,
        other_fail,
        verdict: if other_fail == 0 {
            "site-specific"
        } else {
            "basis rule"
        },
        pattern,
    }
}

/// Builds the identity ledger for one located table. `explain` is offered every per-ounce miss and may
/// return an explained state (it must itself re-verify the component); otherwise the miss is (iv). `shares`
/// holds what the run knows about each subject's ownership share for this release (BD-331.S3).
#[allow(clippy::too_many_arguments)]
pub fn ledger_for_table<S: AsRef<str>>(
    file: &str,
    sheet: &Sheet,
    table: &AiscTable,
    subjects: &[S],
    shares: &BTreeMap<String, ShareBasis>,
    explain: &mut dyn FnMut(&str, IdentityFamily, RateMiss) -> Option<IdentityState>,
    instances: &mut Vec<IdentityInstance>,
    unregistered: &mut Vec<UnregisteredHeader>,
) {
    let footnote = find_share_footnote(sheet);
    let header_cells: Vec<(u32, String, String)> = sheet
        .row_cells(table.header_row)
        .iter()
        .filter(|c| c.col >= 2)
        .filter_map(|c| {
            cell_text(sheet, table.header_row, c.col).map(|t| (c.col, t, c.cell_ref.clone()))
        })
        .collect();
    let columns: Vec<(&str, u32, &str)> = header_cells
        .iter()
        .filter_map(|(col, header, cell)| {
            match_subject(header, subjects).map(|s| (s, *col, cell.as_str()))
        })
        .collect();
    let region_columns = |members: &[String]| {
        let mut out = RegionColumns::default();
        for m in members {
            let mut found = columns.iter().filter(|(s, _, _)| s == m);
            match (found.next(), found.next()) {
                (None, _) => out.absent.push(m.clone()),
                (Some(&(_, c, _)), None) => out.members.push((m.clone(), c)),
                (Some(_), Some(&(_, _, cell))) => out.ambiguous = Some(cell.to_string()),
            }
        }
        out
    };
    for (col, header, header_ref) in header_cells.iter().cloned() {
        if header.to_lowercase() == "footnote" {
            continue;
        }
        let Some(subject) = match_subject(&header, subjects) else {
            unregistered.push(UnregisteredHeader {
                file: file.to_string(),
                sheet: sheet.name.clone(),
                cell: header_ref,
                header,
            });
            continue;
        };
        let letters = col_index_to_letters(col);
        let share = shares.get(subject);
        let region = match share {
            Some(ShareBasis::Region { members }) if !members.is_empty() => {
                Some(region_columns(members))
            }
            _ => None,
        };
        let member_cols = region.as_ref().map_or(&[][..], |r| r.members.as_slice());
        let mut push = |family: IdentityFamily, row: u32, state: IdentityState, calc: Calc| {
            let all_zero = state
                == IdentityState::NotPublished {
                    reason: NotPublishedReason::AllZeroColumn,
                };
            instances.push(IdentityInstance {
                file: file.to_string(),
                sheet: sheet.name.clone(),
                column: letters.clone(),
                subject: subject.to_string(),
                family,
                cell: format!("{letters}{row}"),
                state,
                operands: family_operands(
                    file,
                    sheet,
                    table,
                    col,
                    family,
                    all_zero,
                    footnote.as_deref(),
                    member_cols,
                ),
                calc,
            });
        };
        let stated = ShareInputs {
            footnote: footnote.as_deref(),
            share,
            region: region.as_ref(),
        };
        column_ledger(sheet, table, col, subject, &stated, explain, &mut push);
    }
}

/// The stated-share inputs of one column: the sheet's attributable-basis footnote, the subject's share and, for a
/// region with registered members, where they print on this sheet.
struct ShareInputs<'a> {
    footnote: Option<&'a str>,
    share: Option<&'a ShareBasis>,
    region: Option<&'a RegionColumns>,
}

/// A region's registered members on one sheet (BD-331.S4): each printed member's column, the members the sheet
/// does not print, and the header cell of a member printed twice (which refuses the region).
#[derive(Debug, Default)]
struct RegionColumns {
    members: Vec<(String, u32)>,
    absent: Vec<String>,
    ambiguous: Option<String>,
}

fn column_ledger(
    sheet: &Sheet,
    t: &AiscTable,
    col: u32,
    subject: &str,
    stated: &ShareInputs<'_>,
    explain: &mut dyn FnMut(&str, IdentityFamily, RateMiss) -> Option<IdentityState>,
    push: &mut dyn FnMut(IdentityFamily, u32, IdentityState, Calc),
) {
    let v = |row: u32| val(sheet, row, col);
    let cell_ref = |row: u32| format!("{}{row}", col_index_to_letters(col));
    // A refused operand by cell and format code, e.g. `N13 (m/d/yyyy)` (bd-jg43.3).
    let format_at = |row: u32| {
        let code = sheet
            .cell(row, col)
            .map(|c| c.format.code())
            .unwrap_or_default();
        format!("{} ({code})", cell_ref(row))
    };
    let rate_rows = [
        (IdentityFamily::CosPerOunce, t.cos_rate_row),
        (IdentityFamily::TccPerOunce, t.tcc_rate_row),
        (IdentityFamily::AiscPerOunce, t.aisc_rate_row),
    ];

    let mut used: Vec<u32> = t.block1.clone();
    used.push(t.tcc_row);
    used.extend(&t.block2);
    used.extend([t.aisc_row, t.ounces_row]);
    used.extend(rate_rows.iter().map(|(_, r)| *r));
    if used
        .iter()
        .all(|&r| matches!(v(r), Val::Place) || v(r) == Val::Num(0.0))
    {
        let footings = [
            (IdentityFamily::TccFooting, t.tcc_row),
            (IdentityFamily::AiscFooting, t.aisc_row),
        ];
        for (family, row) in footings.into_iter().chain(rate_rows) {
            push(
                family,
                row,
                IdentityState::NotPublished {
                    reason: NotPublishedReason::AllZeroColumn,
                },
                Calc::None,
            );
        }
        return;
    }

    // Footing: TCC = Σ block 1; AISC = TCC + Σ block 2.
    let mut tcc_and_block2 = vec![t.tcc_row];
    tcc_and_block2.extend(&t.block2);
    let all_lines: Vec<u32> = t.block1.iter().chain(&t.block2).copied().collect();
    for (family, total, lines) in [
        (IdentityFamily::TccFooting, t.tcc_row, &t.block1),
        (IdentityFamily::AiscFooting, t.aisc_row, &tcc_and_block2),
    ] {
        let (state, calc) = footing_state(
            &v, &cell_ref, &format_at, total, lines, family, &t.block1, &all_lines,
        );
        push(family, total, state, calc);
    }

    // Per ounce: r = 1000·N/Q on intervals.
    let q = v(t.ounces_row);
    for (family, rate_row) in rate_rows {
        let rv = v(rate_row);
        let (numerator_row, lines): (u32, Vec<u32>) = match family {
            IdentityFamily::CosPerOunce => (t.cos_row, vec![t.cos_row]),
            IdentityFamily::TccPerOunce => (t.tcc_row, t.block1.clone()),
            _ => (t.aisc_row, all_lines.clone()),
        };
        let mut calc = Calc::None;
        let refused = |reason| IdentityState::Refused { reason };
        let state = if !printed_number(rv) {
            IdentityState::NotPublished {
                reason: NotPublishedReason::RateNotPublished,
            }
        } else if !printed_number(q) {
            refused(RefusedReason::OuncesNotNumeric)
        } else if rv == Val::Num(0.0) && q == Val::Num(0.0) {
            IdentityState::NotPublished {
                reason: NotPublishedReason::ZeroRateAndOunces,
            }
        } else if rv == Val::Num(0.0) || q == Val::Num(0.0) {
            refused(RefusedReason::OneOfRateAndOuncesZero)
        } else {
            let mut cells = vec![rate_row, t.ounces_row, numerator_row];
            cells.extend(&lines);
            if cells.iter().any(|&r| non_numeric(v(r))) {
                refused(RefusedReason::NumeratorLineNotNumeric)
            } else if !cells.iter().all(|&r| int_or_place(v(r))) {
                undisplayable_state(&cells, &v, &format_at)
            } else if as_int(v(numerator_row)).is_none() {
                refused(RefusedReason::NumeratorPlaceholder)
            } else {
                let k = lines.iter().filter(|&&r| printed_number(v(r))).count() as i64;
                let miss = RateMiss {
                    n: line_value(v(numerator_row)),
                    k,
                    q: line_value(q),
                    r: line_value(rv),
                };
                calc = Calc::Rate(miss);
                let nci = cos_needs_share(sheet, t, col);
                let at = |k| rate_holds(miss.n, k, miss.q, miss.r, (1, 1));
                if family == IdentityFamily::CosPerOunce && nci {
                    match (stated.footnote, stated.region) {
                        (Some(_), Some(region)) => regional_state(sheet, t, col, region, miss),
                        _ => stated_share_state(&sheet.name, stated.footnote, stated.share, miss),
                    }
                } else {
                    match (at(miss.k), at(1)) {
                        (Err(_), _) | (_, Err(_)) => refused(RefusedReason::KernelIndeterminate),
                        (Ok(true), Ok(alternate_consistent)) => IdentityState::Consistent {
                            alternate_consistent,
                            basis: None,
                        },
                        (Ok(false), Ok(_)) => explain(subject, family, miss).unwrap_or_else(|| {
                            IdentityState::Undecidable {
                                why: Undecided::RateOutside(miss),
                                missing_fact: DEFAULT_MISSING_FACT.to_string(),
                                closing_document: None,
                            }
                        }),
                    }
                }
            }
        };
        push(family, rate_row, state, calc);
    }
}

#[allow(clippy::too_many_arguments, reason = "eight footing-check inputs")]
fn footing_state(
    v: &dyn Fn(u32) -> Val,
    cell_ref: &dyn Fn(u32) -> String,
    format_at: &dyn Fn(u32) -> String,
    total: u32,
    lines: &[u32],
    family: IdentityFamily,
    block1: &[u32],
    all_lines: &[u32],
) -> (IdentityState, Calc) {
    if !printed_number(v(total)) {
        let state = IdentityState::NotPublished {
            reason: NotPublishedReason::TotalNotPublished,
        };
        return (state, Calc::None);
    }
    if lines.iter().any(|&r| non_numeric(v(r))) {
        let state = IdentityState::Refused {
            reason: RefusedReason::LineNotNumeric,
        };
        return (state, Calc::None);
    }
    let operands: Vec<u32> = lines.iter().chain([&total]).copied().collect();
    if !operands.iter().all(|&r| int_or_place(v(r))) {
        return (undisplayable_state(&operands, v, format_at), Calc::None);
    }
    let printed = line_value(v(total));
    let refused = IdentityState::Refused {
        reason: RefusedReason::KernelIndeterminate,
    };
    // DESIGN (BD-329.S1): the worksheet's row bound makes an i128 sum exact for i64 lines.
    // The cited footing representation requires both the final sum and the signed residual to fit i64.
    let sum = lines
        .iter()
        .map(|&r| i128::from(line_value(v(r))))
        .sum::<i128>();
    let Ok(sum) = i64::try_from(sum) else {
        return (refused, Calc::None);
    };
    let Some(expected_residual) = printed.checked_sub(sum) else {
        return (refused, Calc::None);
    };
    let alt_lines = if family == IdentityFamily::TccFooting {
        block1
    } else {
        all_lines
    };
    let k_alt = alt_lines.iter().filter(|&&r| printed_number(v(r))).count() as i64;
    let calc = Calc::Footing {
        printed,
        component_sum: sum,
        k_alt,
    };
    // Each line as the kernel takes it: a placeholder is an exact 0.
    let terms: Vec<(String, i64, i64)> = lines
        .iter()
        .map(|&r| {
            let step = i64::from(matches!(v(r), Val::Num(_)));
            (cell_ref(r), line_value(v(r)), step)
        })
        .collect();
    // The alternative: TCC, the first line of the AISC footing, stands for its k₁ numeric block-1 lines.
    let mut alt_terms = terms.clone();
    if family == IdentityFamily::AiscFooting
        && let Some(tcc) = alt_terms.first_mut()
    {
        tcc.2 = block1.iter().filter(|&&r| printed_number(v(r))).count() as i64;
    }
    let total_cell = cell_ref(total);
    let decided = (
        footing_decision(
            (&total_cell, printed),
            &terms,
            xf::Construction::ComponentSum,
        ),
        footing_decision(
            (&total_cell, printed),
            &alt_terms,
            xf::Construction::RoundedOnce,
        ),
    );
    let (Ok(primary), Ok(alternate)) = decided else {
        return (refused, calc);
    };
    let alternate_consistent = alternate.is_none();
    let Some(certificate) = primary else {
        let state = IdentityState::Consistent {
            alternate_consistent,
            basis: None,
        };
        return (state, calc);
    };
    // A component-sum footing fails only on its residual: printed total − Σ printed lines.
    let xf::Certificate::Residual { residual, .. } = certificate else {
        return (refused, calc);
    };
    let Some(residual) = whole(residual).filter(|&r| r == expected_residual) else {
        return (refused, calc);
    };
    // Flipping the sign of a line x moves the sum by −2x, so a single flip closes the footing when −2x = residual.
    let sign_flip_witness = lines
        .iter()
        .find(|&&r| {
            let x = line_value(v(r));
            x != 0 && -2 * x == residual
        })
        .map(|&r| cell_ref(r));
    let state = IdentityState::IssuerDiscrepancy(FootingCertificate {
        printed,
        component_sum: sum,
        residual,
        total_cell,
        line_cells: lines.iter().map(|&r| cell_ref(r)).collect(),
        sign_flip_witness,
        alternate_consistent,
    });
    (state, calc)
}

/// Which rounding construction one footing family's decided totals fit (bd-4wvl.4, BD-340.S4 part 1). A report
/// over finished states: it changes none and is not in the state root.
#[derive(Debug, Clone, PartialEq)]
pub struct FootingDiscovery {
    pub family: IdentityFamily,
    /// Decided footing instances: states (i) and (iii).
    pub totals: usize,
    /// Of those, the ones whose printed total is the sum of its printed lines.
    pub foot_exact: usize,
    /// Over the distinct footings. A footing printed again with the same subject and the same numbers (a later
    /// release's comparative column) is the same draw and counts once.
    pub report: xf::discover::ConstructionReport,
}

/// [`FootingDiscovery`] for the TCC and AISC footings of `instances`, in that order. A footing's k is its numeric
/// lines (a placeholder line is an exact 0, never rounded); its residual is Σ lines − total.
pub fn footing_discovery(
    instances: &[IdentityInstance],
) -> Result<Vec<FootingDiscovery>, fmine_units::UnitsError> {
    let mut out = Vec::new();
    for family in [IdentityFamily::TccFooting, IdentityFamily::AiscFooting] {
        let (mut totals, mut foot_exact) = (0, 0);
        let mut seen = BTreeSet::new();
        let mut footings = Vec::new();
        for i in instances.iter().filter(|i| i.family == family) {
            let Calc::Footing {
                printed,
                component_sum,
                ..
            } = i.calc
            else {
                continue;
            };
            if !matches!(
                i.state,
                IdentityState::Consistent { .. } | IdentityState::IssuerDiscrepancy(_)
            ) {
                continue;
            }
            totals += 1;
            if component_sum == printed {
                foot_exact += 1;
            }
            let summed = |o: &&Operand| matches!(o.role, OperandRole::Total | OperandRole::Line);
            let values: Vec<Option<i64>> = i
                .operands
                .iter()
                .filter(summed)
                .map(|o| match o.value {
                    OperandValue::Int(x) => Some(x),
                    _ => None,
                })
                .collect();
            if !seen.insert((i.subject.clone(), values)) {
                continue;
            }
            let k = i
                .operands
                .iter()
                .filter(|o| o.role == OperandRole::Line && matches!(o.value, OperandValue::Int(_)))
                .count();
            footings.push(xf::discover::Footing {
                k: u32::try_from(k).unwrap_or(u32::MAX),
                residual: i128::from(component_sum) - i128::from(printed),
            });
        }
        out.push(FootingDiscovery {
            family,
            totals,
            foot_exact,
            report: xf::discover::discover_construction(&footings)?,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod shared_ounce_tests {
    use super::*;

    fn input<'a>(
        family: IdentityFamily,
        cells: (&'a str, &'a str),
        values: (i64, i64, i64),
        q: i64,
    ) -> RateInput<'a> {
        let (n, k, r) = values;
        RateInput {
            family,
            numerator_cell: cells.0,
            rate_cell: cells.1,
            values: RateMiss { n, k, r, q },
            multiplier: (1, 1),
            fits_individually: rate_holds(n, k, q, r, (1, 1)).expect("direct rate"),
        }
    }

    #[test]
    fn veladero_e691_rates_share_an_interval_outside_the_printed_volume() {
        // FACT. Barrick_Q4_2025_AISC.xlsx:Q4 2025!J5:J21 (E691), J18 is 47 koz.
        // SHA-256 2ce7b8e46b36d745228487e683b221101c4db3019ba67acedea96967486d6755.
        // The five J5:J9 and six J11:J16 numeric lines set the two widths.
        let result = solve_shared_ounces(
            "J18",
            47,
            vec![
                input(
                    IdentityFamily::CosPerOunce,
                    ("J5", "J19"),
                    (67, 1, 1526),
                    47,
                ),
                input(
                    IdentityFamily::TccPerOunce,
                    ("J10", "J20"),
                    (39, 5, 886),
                    47,
                ),
                input(
                    IdentityFamily::AiscPerOunce,
                    ("J17", "J21"),
                    (84, 11, 1915),
                    47,
                ),
            ],
        )
        .expect("checked ratios");
        let implied = result.implied_koz.expect("one common volume range");
        assert_eq!(implied.lo, Rat::new(133000, 3053).expect("low"));
        assert_eq!(implied.hi, Rat::new(5000, 113).expect("high"));
        assert!(!implied.lo_strict && !implied.hi_strict);
        assert!(!result.fits_printed);
    }

    #[test]
    fn shared_volume_includes_single_point_contact_at_confirmed_share() {
        // At 1/16, 1000 × 0.5 / (16 × 12.5) = 2.5, exactly the top of 2 ± 0.5.
        let mut cost = input(IdentityFamily::CosPerOunce, ("B5", "B14"), (1, 1, 12), 2);
        cost.multiplier = (1, 16);
        cost.fits_individually = rate_holds(1, 1, 2, 12, cost.multiplier).expect("CoS at share");
        let result = solve_shared_ounces(
            "B13",
            2,
            vec![
                cost,
                input(IdentityFamily::TccPerOunce, ("B8", "B15"), (2, 3, 800), 2),
                input(
                    IdentityFamily::AiscPerOunce,
                    ("B11", "B16"),
                    (3, 5, 1200),
                    2,
                ),
            ],
        )
        .expect("closed contact");
        assert_eq!(
            result.implied_koz.expect("bounded").lo,
            result.printed_box.hi
        );
        assert!(result.fits_printed);
    }
}

include!("../../xtask/testdata/public_aisc_unit_tests.rs");
