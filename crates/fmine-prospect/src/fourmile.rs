//! Fourmile exploration drill-portfolio fixtures, Wenban 5/8 double-refractory vs. Silicified
//! single-refractory shadow-value VOI split, and dual-basis (`Public` vs. `Full`) NGM transfer-price
//! confidentiality wall enforcement (`BD-315`, plan §11.5(E), §11.7, `E656`–`E658`).
//! Determinism: BitwisePortable

use fmine_claim::{
    AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport, WallId,
};
use fmine_core::anchor::SourceAnchor;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, KuKind, Refusal};

use crate::portfolio::{
    DepositScenarioTarget, DrillPortfolioProblem, OreFeedClass, PadKind, PadSpec, ParentHoleSpec,
    PortfolioCertificate, PortfolioOptimizerConfig, PosteriorRealization, ProcessingShadowValues,
    WedgeHoleSpec, optimize_drill_portfolio,
};
use crate::{UsdM, UsdPerOz};

/// Evidence register rows anchoring the Fourmile fixtures (`planning/mor/MOR_CASE.md`).
/// - `E656`: FM24-200D (Wenban 5/8 Double Refractory Roaster feed, 1.3 m @ 16.25 g/t), FM24-209D
///   (Silicified Structural Single Refractory Roaster/Autoclave feed, 1.6 m @ 30.6 g/t inside
///   16.3 m @ 47.07 g/t), FM25-260DW1 (3.4 m @ 37.16 g/t) (Fourmile deck p.6, p.8; FACT).
/// - `E657`: 16 rigs Q4 2025, 20 surface rigs 2026, Bullion Hill decline development 2026,
///   underground drilling from Goldrush MPD 2027 (Fourmile deck p.4; FACT).
/// - `E658`: Fourmile vend-in to NGM agreed 9 Aug 2026 (Barrick release / Q2 2026 MD&A; FACT).
pub const FOURMILE_EVIDENCE_IDS: [&str; 3] = ["E656", "E657", "E658"];

/// Pinned Fourmile intercept anchor record from `E656` (FACT).
#[derive(Debug, Clone, PartialEq)]
pub struct FourmileInterceptAnchor {
    pub hole_id: &'static str,
    pub evidence_id: &'static str,
    pub zone_label: &'static str,
    pub ore_feed: OreFeedClass,
    pub interval_m: f64,
    pub grade_g_per_t: f64,
    pub is_directional_daughter: bool,
}

/// Return the canonical Fourmile intercept anchors verified in `E656` (FACT).
#[must_use]
pub const fn fourmile_intercept_anchors() -> [FourmileInterceptAnchor; 3] {
    [
        FourmileInterceptAnchor {
            hole_id: "FM24-200D",
            evidence_id: "E656",
            zone_label: "Wenban 5/8 contact - Double Refractory Roaster feed",
            ore_feed: OreFeedClass::DoubleRefractoryRoasterOnly,
            interval_m: 1.3,
            grade_g_per_t: 16.25,
            is_directional_daughter: false,
        },
        FourmileInterceptAnchor {
            hole_id: "FM24-209D",
            evidence_id: "E656",
            zone_label: "Silicified Structural controlled - Single Refractory Roaster or Autoclave feed",
            ore_feed: OreFeedClass::SingleRefractoryRoasterOrAutoclave,
            interval_m: 16.3,
            grade_g_per_t: 47.07,
            is_directional_daughter: false,
        },
        FourmileInterceptAnchor {
            hole_id: "FM25-260DW1",
            evidence_id: "E656",
            zone_label: "Silicified directional daughter wedge - Single Refractory Roaster or Autoclave feed",
            ore_feed: OreFeedClass::SingleRefractoryRoasterOrAutoclave,
            interval_m: 3.4,
            grade_g_per_t: 37.16,
            is_directional_daughter: true,
        },
    ]
}

/// Confidentiality evaluation basis mandated by plan §11.7 (`INV-007`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvaluationBasis {
    /// Derived strictly from public filings/decks only; exportable across walls.
    Public,
    /// Incorporates unreleased drill assays or NGM transfer-price valuation inputs (`E658`);
    /// strictly behind the Fourmile MNPI / transfer-price wall (`FMINE-REF-301`).
    Full,
}

/// Build the Fourmile surface directional fan vs. 2026 Bullion Hill decline vs. 2027 Goldrush MPD
/// drill portfolio fixture (`E656`–`E657`, `DESIGN` illustrative costs & posterior target draws).
///
/// Targets:
/// - `0`: Wenban 5/8 Upper Contact (Double Refractory Roaster-only feed, `E656` `FM24-200D`)
/// - `1`: Wenban 5/8 Deep Down-Dip Extension (Double Refractory Roaster-only feed)
/// - `2`: Silicified Structural Upper Breccia (Single Refractory Roaster/Autoclave feed, `E656` `FM24-209D`)
/// - `3`: Silicified Deep High-Grade Corridor (Single Refractory Roaster/Autoclave feed, `E656` `FM25-260DW1`)
pub fn build_fourmile_problem(
    shadow_values: ProcessingShadowValues,
    include_unreleased_mnpi_shift: bool,
) -> Result<DrillPortfolioProblem, Refusal> {
    shadow_values.validate()?;

    // Pad 1: 2026 Surface directional rig fans (E657: 20 surface rigs in 2026).
    // Low pad setup, expensive deep mother holes (~700-1000m), directional wedge daughters.
    let surface_pad = PadSpec {
        pad_id: "PAD-FOURMILE-SURF-2026".to_string(),
        kind: PadKind::SurfacePad,
        earliest_year: 2026,
        setup_cost_usd_m: 0.40,
        max_parents: None,
        parents: vec![
            ParentHoleSpec {
                parent_id: "FM24-200D-PARENT".to_string(),
                setup_cost_usd_m: 1.40,
                max_wedges: Some(2),
                wedges: vec![
                    WedgeHoleSpec {
                        hole_id: "FM24-200D".to_string(),
                        incremental_cost_usd_m: 0.55,
                        detection_probs: vec![0.42, 0.20, 0.05, 0.00],
                    },
                    WedgeHoleSpec {
                        hole_id: "FM24-200DW1".to_string(),
                        incremental_cost_usd_m: 0.45,
                        detection_probs: vec![0.35, 0.38, 0.00, 0.05],
                    },
                ],
            },
            ParentHoleSpec {
                parent_id: "FM24-209D-PARENT".to_string(),
                setup_cost_usd_m: 1.50,
                max_wedges: Some(2),
                wedges: vec![
                    WedgeHoleSpec {
                        hole_id: "FM24-209D".to_string(),
                        incremental_cost_usd_m: 0.60,
                        detection_probs: vec![0.05, 0.00, 0.44, 0.22],
                    },
                    WedgeHoleSpec {
                        hole_id: "FM25-260DW1".to_string(),
                        incremental_cost_usd_m: 0.50,
                        detection_probs: vec![0.00, 0.05, 0.34, 0.40],
                    },
                ],
            },
        ],
    };

    // Pad 2: 2026 Bullion Hill decline underground bay (E657: Bullion Hill decline development in 2026).
    // Higher bay setup capex, materially lower parent & daughter costs, better deep targeting.
    let bullion_decline_pad = PadSpec {
        pad_id: "PAD-BULLION-HILL-DECLINE-2026".to_string(),
        kind: PadKind::UndergroundDeclineBay,
        earliest_year: 2026,
        setup_cost_usd_m: 3.20,
        max_parents: Some(2),
        parents: vec![
            ParentHoleSpec {
                parent_id: "BH26-WENBAN-FAN".to_string(),
                setup_cost_usd_m: 0.45,
                max_wedges: Some(2),
                wedges: vec![
                    WedgeHoleSpec {
                        hole_id: "BH26-W58-1".to_string(),
                        incremental_cost_usd_m: 0.35,
                        detection_probs: vec![0.52, 0.48, 0.05, 0.00],
                    },
                    WedgeHoleSpec {
                        hole_id: "BH26-W58-1W1".to_string(),
                        incremental_cost_usd_m: 0.30,
                        detection_probs: vec![0.40, 0.55, 0.00, 0.05],
                    },
                ],
            },
            ParentHoleSpec {
                parent_id: "BH26-SILICIFIED-FAN".to_string(),
                setup_cost_usd_m: 0.45,
                max_wedges: Some(2),
                wedges: vec![
                    WedgeHoleSpec {
                        hole_id: "BH26-SIL-1".to_string(),
                        incremental_cost_usd_m: 0.35,
                        detection_probs: vec![0.05, 0.00, 0.54, 0.46],
                    },
                    WedgeHoleSpec {
                        hole_id: "BH26-SIL-1W1".to_string(),
                        incremental_cost_usd_m: 0.30,
                        detection_probs: vec![0.00, 0.05, 0.42, 0.54],
                    },
                ],
            },
        ],
    };

    // Pad 3: 2027 Goldrush MPD underground drift station (E657: underground drilling from Goldrush MPD in 2027).
    // Highest upfront drift-station allocation, lowest incremental cost & strongest deep-zone access.
    let goldrush_mpd_pad = PadSpec {
        pad_id: "PAD-GOLDRUSH-MPD-2027".to_string(),
        kind: PadKind::UndergroundDriftStation,
        earliest_year: 2027,
        setup_cost_usd_m: 5.00,
        max_parents: Some(2),
        parents: vec![
            ParentHoleSpec {
                parent_id: "MPD27-WENBAN-FAN".to_string(),
                setup_cost_usd_m: 0.30,
                max_wedges: Some(2),
                wedges: vec![
                    WedgeHoleSpec {
                        hole_id: "MPD27-W58-1".to_string(),
                        incremental_cost_usd_m: 0.25,
                        detection_probs: vec![0.58, 0.62, 0.08, 0.05],
                    },
                    WedgeHoleSpec {
                        hole_id: "MPD27-W58-1W1".to_string(),
                        incremental_cost_usd_m: 0.22,
                        detection_probs: vec![0.46, 0.65, 0.05, 0.08],
                    },
                ],
            },
            ParentHoleSpec {
                parent_id: "MPD27-SILICIFIED-FAN".to_string(),
                setup_cost_usd_m: 0.30,
                max_wedges: Some(2),
                wedges: vec![
                    WedgeHoleSpec {
                        hole_id: "MPD27-SIL-1".to_string(),
                        incremental_cost_usd_m: 0.25,
                        detection_probs: vec![0.08, 0.05, 0.62, 0.64],
                    },
                    WedgeHoleSpec {
                        hole_id: "MPD27-SIL-1W1".to_string(),
                        incremental_cost_usd_m: 0.22,
                        detection_probs: vec![0.05, 0.08, 0.50, 0.66],
                    },
                ],
            },
        ],
    };

    // Posterior ensemble: Wenban 5/8 double-refractory tonnage slightly exceeds Silicified single-
    // refractory tonnage in nominal koz so that under EQUAL shadow $/oz, Wenban 5/8 dominates;
    // when NGM roaster capacity binds, Silicified single-refractory's higher shadow $/oz flips
    // drill VOI priority decisively to the Silicified zone (§11.7).
    let (w_high_sil, w_base, w_high_wenban) = if include_unreleased_mnpi_shift {
        // Illustrative unreleased deep-silicified intercept shifts posterior weight upward.
        (0.50, 0.35, 0.15)
    } else {
        (0.25, 0.50, 0.25)
    };

    let realizations = vec![
        PosteriorRealization {
            weight: w_base,
            targets: vec![
                DepositScenarioTarget {
                    target_idx: 0,
                    ore_feed: OreFeedClass::DoubleRefractoryRoasterOnly,
                    contained_oz_k: 950.0,
                    deal_net_share: 1.0,
                },
                DepositScenarioTarget {
                    target_idx: 1,
                    ore_feed: OreFeedClass::DoubleRefractoryRoasterOnly,
                    contained_oz_k: 1150.0,
                    deal_net_share: 1.0,
                },
                DepositScenarioTarget {
                    target_idx: 2,
                    ore_feed: OreFeedClass::SingleRefractoryRoasterOrAutoclave,
                    contained_oz_k: 820.0,
                    deal_net_share: 1.0,
                },
                DepositScenarioTarget {
                    target_idx: 3,
                    ore_feed: OreFeedClass::SingleRefractoryRoasterOrAutoclave,
                    contained_oz_k: 960.0,
                    deal_net_share: 1.0,
                },
            ],
        },
        PosteriorRealization {
            weight: w_high_sil,
            targets: vec![
                DepositScenarioTarget {
                    target_idx: 0,
                    ore_feed: OreFeedClass::DoubleRefractoryRoasterOnly,
                    contained_oz_k: 700.0,
                    deal_net_share: 1.0,
                },
                DepositScenarioTarget {
                    target_idx: 1,
                    ore_feed: OreFeedClass::DoubleRefractoryRoasterOnly,
                    contained_oz_k: 850.0,
                    deal_net_share: 1.0,
                },
                DepositScenarioTarget {
                    target_idx: 2,
                    ore_feed: OreFeedClass::SingleRefractoryRoasterOrAutoclave,
                    contained_oz_k: 1100.0,
                    deal_net_share: 1.0,
                },
                DepositScenarioTarget {
                    target_idx: 3,
                    ore_feed: OreFeedClass::SingleRefractoryRoasterOrAutoclave,
                    contained_oz_k: 1450.0,
                    deal_net_share: 1.0,
                },
            ],
        },
        PosteriorRealization {
            weight: w_high_wenban,
            targets: vec![
                DepositScenarioTarget {
                    target_idx: 0,
                    ore_feed: OreFeedClass::DoubleRefractoryRoasterOnly,
                    contained_oz_k: 1350.0,
                    deal_net_share: 1.0,
                },
                DepositScenarioTarget {
                    target_idx: 1,
                    ore_feed: OreFeedClass::DoubleRefractoryRoasterOnly,
                    contained_oz_k: 1550.0,
                    deal_net_share: 1.0,
                },
                DepositScenarioTarget {
                    target_idx: 2,
                    ore_feed: OreFeedClass::SingleRefractoryRoasterOrAutoclave,
                    contained_oz_k: 620.0,
                    deal_net_share: 1.0,
                },
                DepositScenarioTarget {
                    target_idx: 3,
                    ore_feed: OreFeedClass::SingleRefractoryRoasterOrAutoclave,
                    contained_oz_k: 720.0,
                    deal_net_share: 1.0,
                },
            ],
        },
    ];

    let problem = DrillPortfolioProblem {
        n_targets: 4,
        shadow_values,
        pads: vec![surface_pad, bullion_decline_pad, goldrush_mpd_pad],
        realizations,
    };
    problem.validate()?;
    Ok(problem)
}

/// Comparative report contrasting Fourmile drill portfolio optimization under unconstrained vs.
/// binding NGM roaster capacity (`§11.7`, `§15.6`, `E656`–`E657`).
#[derive(Debug, Clone, PartialEq)]
pub struct FourmileRefractorySplitReport {
    pub budget_usd_m: f64,
    pub unconstrained_roaster: PortfolioCertificate,
    pub binding_roaster: PortfolioCertificate,
    /// Single-refractory share of total expected value when roaster capacity is unconstrained.
    pub unconstrained_single_refractory_share: f64,
    /// Single-refractory share of total expected value when roaster capacity binds.
    pub binding_single_refractory_share: f64,
    /// True iff binding roaster capacity changed the optimal hole selection set.
    pub portfolio_flipped_under_roaster_constraint: bool,
}

/// Evaluate the Fourmile Wenban 5/8 double-refractory vs. Silicified single-refractory VOI split
/// at capital budget `budget` (`§11.7`, `E656`–`E657`).
pub fn evaluate_fourmile_refractory_split(
    budget: UsdM,
    unconstrained_oz_value: UsdPerOz,
    binding_single_refractory_oz_value: UsdPerOz,
    binding_double_refractory_oz_value: UsdPerOz,
    config: &PortfolioOptimizerConfig,
) -> Result<FourmileRefractorySplitReport, Refusal> {
    let b = budget.validate_non_negative()?;
    let unconstrained_shadows = ProcessingShadowValues::new(
        false,
        unconstrained_oz_value,
        unconstrained_oz_value,
        unconstrained_oz_value,
    )?;
    let binding_shadows = ProcessingShadowValues::new(
        true,
        binding_single_refractory_oz_value,
        binding_single_refractory_oz_value,
        binding_double_refractory_oz_value,
    )?;

    let prob_unconstrained = build_fourmile_problem(unconstrained_shadows, false)?;
    let prob_binding = build_fourmile_problem(binding_shadows, false)?;

    let cert_unconstrained = optimize_drill_portfolio(&prob_unconstrained, UsdM(b), config)?;
    let cert_binding = optimize_drill_portfolio(&prob_binding, UsdM(b), config)?;

    let share = |cert: &PortfolioCertificate| -> f64 {
        if cert.expected_value_usd_m <= 0.0 {
            0.0
        } else {
            cert.value_for_feed(OreFeedClass::SingleRefractoryRoasterOrAutoclave)
                / cert.expected_value_usd_m
        }
    };
    let unconstrained_share = share(&cert_unconstrained);
    let binding_share = share(&cert_binding);
    let flipped = cert_unconstrained.selected_hole_ids() != cert_binding.selected_hole_ids();

    Ok(FourmileRefractorySplitReport {
        budget_usd_m: b,
        unconstrained_roaster: cert_unconstrained,
        binding_roaster: cert_binding,
        unconstrained_single_refractory_share: unconstrained_share,
        binding_single_refractory_share: binding_share,
        portfolio_flipped_under_roaster_constraint: flipped,
    })
}

/// Dual-basis (`Public` vs. `Full`) Fourmile drill portfolio program enforcing plan §11.7 & `E658`:
///
/// Because Fourmile is slated to be vended into Nevada Gold Mines (NGM) at fair market value
/// (`E139`, `E658`), its `Full` valuation and the `Full - Public` difference MUST carry the
/// transfer-price MNPI wall (`Confidentiality::mnpi(wall)`) and are strictly refused (`FMINE-REF-301`)
/// to both `Public` readers and NGM JV-partner readers lacking that wall (`INV-007`).
#[derive(Debug, Clone)]
pub struct FourmileDualBasisProgram {
    public_certificate: PortfolioCertificate,
    full_certificate: PortfolioCertificate,
    public_claim: Claim<f64>,
    full_claim: Claim<f64>,
    basis_delta_claim: Claim<f64>,
}

impl FourmileDualBasisProgram {
    /// Export the requested basis certificate ONLY if `reader_clearance` dominates its
    /// confidentiality label (`INV-007`, `FMINE-REF-301` / `FMINE-REF-302`).
    pub fn export_certificate(
        &self,
        basis: EvaluationBasis,
        reader_clearance: &Confidentiality,
    ) -> Result<&PortfolioCertificate, Refusal> {
        let (cert, label) = match basis {
            EvaluationBasis::Public => (
                &self.public_certificate,
                self.public_claim.confidentiality(),
            ),
            EvaluationBasis::Full => (&self.full_certificate, self.full_claim.confidentiality()),
        };
        if let Some(code) = label.refusal_over(reader_clearance) {
            return Err(Refusal::new(
                code,
                format!(
                    "reader clearance cannot export Fourmile {basis:?} valuation across information wall (§11.7, E658)"
                ),
            ));
        }
        Ok(cert)
    }

    /// Export the `Public` or `Full` expected-value [`Claim`] subject to `reader_clearance`.
    pub fn export_claim(
        &self,
        basis: EvaluationBasis,
        reader_clearance: &Confidentiality,
    ) -> Result<&Claim<f64>, Refusal> {
        let claim = match basis {
            EvaluationBasis::Public => &self.public_claim,
            EvaluationBasis::Full => &self.full_claim,
        };
        if let Some(code) = claim.confidentiality().refusal_over(reader_clearance) {
            return Err(Refusal::new(
                code,
                format!(
                    "reader clearance cannot read Fourmile {basis:?} valuation Claim across information wall (§11.7, E658)"
                ),
            ));
        }
        Ok(claim)
    }

    /// Export the `Full - Public` basis delta [`Claim`], which ALWAYS inherits the MNPI wall
    /// (§11.7: *"The difference between the two bases is itself MNPI, because it encodes the drill results"*).
    pub fn export_basis_delta(
        &self,
        reader_clearance: &Confidentiality,
    ) -> Result<&Claim<f64>, Refusal> {
        if let Some(code) = self
            .basis_delta_claim
            .confidentiality()
            .refusal_over(reader_clearance)
        {
            return Err(Refusal::new(
                code,
                "Fourmile Full-minus-Public basis delta is MNPI and cannot cross the transfer-price wall (§11.7, E658)",
            ));
        }
        Ok(&self.basis_delta_claim)
    }
}

/// Construct a dual-basis (`Public` + walled `Full`) Fourmile drill-portfolio evaluation program
/// anchored to `E656`–`E658` with mandatory MNPI / NGM transfer-price wall tagging (`INV-007`).
pub fn build_fourmile_dual_basis_program(
    budget: UsdM,
    shadow_values: ProcessingShadowValues,
    transfer_price_wall: WallId,
    config: &PortfolioOptimizerConfig,
) -> Result<FourmileDualBasisProgram, Refusal> {
    let b = budget.validate_non_negative()?;
    shadow_values.validate()?;

    let pub_problem = build_fourmile_problem(shadow_values, false)?;
    let full_problem = build_fourmile_problem(shadow_values, true)?;

    let public_certificate = optimize_drill_portfolio(&pub_problem, UsdM(b), config)?;
    let full_certificate = optimize_drill_portfolio(&full_problem, UsdM(b), config)?;

    let public_label = Confidentiality::public();
    let walled_label = Confidentiality::mnpi(transfer_price_wall);
    let delta_label = public_label.join(&walled_label);

    let pub_anchor = SourceAnchor::new(
        "fourmile-public-deck-E656-E658",
        blake3_hash(b"fourmile-public-E656-E657-E658").0,
        "E656:E657:E658",
    );
    let full_anchor = SourceAnchor::new(
        "fourmile-walled-transfer-price-E658",
        blake3_hash(b"fourmile-full-walled-E658").0,
        "E658:transfer-price-wall",
    );

    let public_claim = Claim::new(
        "fourmile.drill_portfolio.expected_value_usd_m.public",
        public_certificate.expected_value_usd_m,
        &format!("{:.6}", public_certificate.expected_value_usd_m),
        Representation::Interval {
            lo: public_certificate.expected_value_usd_m,
            hi: public_certificate.upper_bound_usd_m,
        },
        SpatialSupport::PeriodAggregate,
        AdditivityClass::ExtensiveAdditive,
        EvidenceClass::ModelledUncalibrated,
        EpistemicStatus::KnownUnknown(KuKind::Parametric),
        KnowledgeState::Estimated,
        public_label,
        vec![],
        vec![],
        vec![pub_anchor.clone()],
    );

    let full_claim = Claim::new(
        "fourmile.drill_portfolio.expected_value_usd_m.full",
        full_certificate.expected_value_usd_m,
        &format!("{:.6}", full_certificate.expected_value_usd_m),
        Representation::Interval {
            lo: full_certificate.expected_value_usd_m,
            hi: full_certificate.upper_bound_usd_m,
        },
        SpatialSupport::PeriodAggregate,
        AdditivityClass::ExtensiveAdditive,
        EvidenceClass::ModelledUncalibrated,
        EpistemicStatus::KnownUnknown(KuKind::Parametric),
        KnowledgeState::Estimated,
        walled_label,
        vec![],
        vec![],
        vec![pub_anchor.clone(), full_anchor.clone()],
    );

    let delta_val = full_certificate.expected_value_usd_m - public_certificate.expected_value_usd_m;
    let delta_lo = (full_certificate.expected_value_usd_m - public_certificate.upper_bound_usd_m)
        .min(delta_val);
    let delta_hi = (full_certificate.upper_bound_usd_m - public_certificate.expected_value_usd_m)
        .max(delta_val);
    let basis_delta_claim = Claim::new(
        "fourmile.drill_portfolio.basis_delta_usd_m",
        delta_val,
        &format!("{delta_val:.6}"),
        Representation::Interval {
            lo: delta_lo,
            hi: delta_hi,
        },
        SpatialSupport::PeriodAggregate,
        AdditivityClass::ExtensiveAdditive,
        EvidenceClass::ModelledUncalibrated,
        EpistemicStatus::KnownUnknown(KuKind::Parametric),
        KnowledgeState::Estimated,
        delta_label,
        vec![],
        vec![public_claim.claim_id, full_claim.claim_id],
        vec![pub_anchor, full_anchor],
    );

    Ok(FourmileDualBasisProgram {
        public_certificate,
        full_certificate,
        public_claim,
        full_claim,
        basis_delta_claim,
    })
}
