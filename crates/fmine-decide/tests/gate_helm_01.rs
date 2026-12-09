//! GATE-HELM-01 (`bd-226`, plan §22.6–§22.7, M1): two retrospective DecisionCards built strictly
//! `as_of_decision(t)` with full `BD-344` temporal-cone certificates and filtered-store replay.
//!
//! Evidence discipline:
//! - Cited technical-report figures and SHA-256 digests are `FACT` from public documents in the
//!   project evidence register (`E125`–`E134`, `E249`, `E818`; never committed as document bytes).
//! - Scenario payoffs, state weights, test likelihoods, and cost-of-delay parameters are explicit
//!   `DESIGN` retrospective decision-framing assumptions (`EvidenceClass::Assumed`); they are not
//!   calibrated forecasts, issuer guidance, or investment advice.
//! - Passing these tests verifies the software half of `GATE-HELM-01` (`G-HELM-2/3/4/7`, `PO-HELM-2`,
//!   `PO-PUSH-11`, `INV-002/015/016`). Executive-panel human review remains explicitly OPEN.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use fmine_calib::record::parse_utc;
use fmine_claim::dag::replay::{ReplayStore, verify_replay};
use fmine_claim::dag::{Availability, ConeCut, NodeKind, TemporalGraph, TemporalNode};
use fmine_claim::{
    AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport, UuTerm,
};
use fmine_core::anchor::SourceAnchor;
use fmine_core::id::{ObjectId, PrefixKind};
use fmine_decide::card::downside::{DownsideLimit, DownsideStatus};
use fmine_decide::card::information::{ChoiceKind, NetStatus};
use fmine_decide::card::robustness::{METHOD as WASSERSTEIN_1, RobustnessDesign, StateDistance};
use fmine_decide::card::{
    self, ActionPayoffs, ActionRole, DecisionInputs, EvaluatedCard, ExactMoney, InformationOption,
    Likelihood, WeightSet,
};
use fmine_decide::{
    DecisionCard, FlipMargin, RetrospectiveDecisionCard, VoiCampaign, rank_voi_campaigns,
};
use fmine_evidence::color::ColorRank;
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState};
use fmine_numerics::exact_feas::Rat;
use fmine_numerics::voi::VoiProblem;
use fmine_time::{Anchor, RecordTime, TimeEvidence};
use fmine_units::{Currency, ExactQty, ImportedValue, Money, Qty};

const SECOND_NS: i64 = 1_000_000_000;

/// FACT: SHA-256 of `Loulo_Gounkoto_Technical_Report_2023.pdf` (dated 2023-03-17, effective 2022-12-31, E249).
const LOULO_TR_2023_SHA256: [u8; 32] = [
    0x82, 0xd8, 0x15, 0xf5, 0x67, 0x6e, 0x9f, 0xb6, 0x4a, 0xb0, 0x79, 0x6b, 0x23, 0x21, 0x07, 0x4d,
    0x2a, 0x6a, 0x35, 0xb4, 0x0b, 0x5d, 0x8d, 0x15, 0x20, 0x64, 0x8f, 0x5b, 0xc5, 0x10, 0x64, 0x85,
];

/// FACT: SHA-256 of `Lumwana_Site_Visit_25092025.pdf` (dated 2025-09-25, E125–E134).
const LUMWANA_SV_2025_SHA256: [u8; 32] = [
    0xec, 0xa7, 0xa1, 0x02, 0x6a, 0xe3, 0xe6, 0xce, 0x50, 0x6b, 0x73, 0xfe, 0x8a, 0x66, 0x6f, 0x75,
    0xf7, 0x48, 0x56, 0x7b, 0x4a, 0x47, 0x32, 0x3c, 0x4b, 0xaa, 0xaf, 0x9f, 0x83, 0x45, 0xdf, 0xd7,
];

fn utc_ns(rfc3339: &str) -> i64 {
    parse_utc(rfc3339).expect("valid UTC timestamp") * SECOND_NS
}

fn usd_m(millions: i128) -> Money {
    Money::from_minor(Currency::USD, millions * 1_000_000 * Money::SCALE)
}

fn exact_usd_m(num: i128, den: i128) -> ExactMoney {
    ExactMoney {
        currency: Currency::USD,
        major: Rat::new(num * 1_000_000, den).expect("exact USD_m"),
    }
}

fn rat(num: i128, den: i128) -> Rat {
    Rat::new(num, den).expect("exact rational")
}

fn unit_param(decimal: &str, unit: &str) -> ImportedValue {
    ImportedValue::import(
        ExactQty::from_decimal_str(decimal).expect("decimal"),
        unit,
        &["USD_per_t".into(), "mass_fraction".into()],
    )
}

#[allow(clippy::too_many_arguments)]
fn decision_claim<T: Clone>(
    metric_key: &str,
    value: T,
    tag: &str,
    additivity: AdditivityClass,
    evidence_class: EvidenceClass,
    uu_terms: Vec<UuTerm>,
    parents: Vec<ObjectId>,
    anchors: Vec<SourceAnchor>,
) -> Claim<T> {
    Claim::new(
        metric_key,
        value,
        tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        additivity,
        evidence_class,
        EpistemicStatus::KnownKnown,
        KnowledgeState::Estimated,
        Confidentiality::public(),
        uu_terms,
        parents,
        anchors,
    )
}

struct RetrospectiveFixture {
    evaluated: EvaluatedCard,
    legacy_card: DecisionCard,
    checked: RetrospectiveDecisionCard,
    graph: TemporalGraph,
    cut: ConeCut,
    store: ReplayStore,
    hindsight_ancestor_id: ObjectId,
    hindsight_available_ns: i64,
}

/// Builds Card 1: Loulo-Gounkoto processing cost & `$150M` plant expansion commitment as known on
/// `2023-03-17T00:00:00Z` (`Loulo_Gounkoto_Technical_Report_2023.pdf`, E249; excludes post-cut
/// 2025 Mali operating suspension E818).
fn build_loulo_2023_retrospective() -> RetrospectiveFixture {
    let decision_ns = utc_ns("2023-03-17T00:00:00Z");
    let anchor_cost = SourceAnchor::new(
        "corpus/Loulo_Gounkoto_Technical_Report_2023.pdf",
        LOULO_TR_2023_SHA256,
        "L:p37,p405:E249:proc_cost_2022_actual_24.68_vs_lom_19.63",
    );
    let anchor_capex = SourceAnchor::new(
        "corpus/Loulo_Gounkoto_Technical_Report_2023.pdf",
        LOULO_TR_2023_SHA256,
        "L:p36,p402:lom_plant_expansion_150M",
    );
    let anchor_fiscal = SourceAnchor::new(
        "corpus/Loulo_Gounkoto_Technical_Report_2023.pdf",
        LOULO_TR_2023_SHA256,
        "L:p59:1991_mali_mining_code_6pct_royalty_30pct_cit",
    );
    let uu = vec![UuTerm {
        scenario_id: "UU-LOULO-CONCESSION".into(),
        description: "Ex-ante unmodelled host-country fiscal or convention renegotiation beyond 1991 Mining Code terms".into(),
        downside_exposure_usd_m: 150.0,
        trigger_indicator: "Mining Code amendment or Establishment Convention renegotiation notice".into(),
    }];

    // Ancestor DAG strictly <= 2023-03-17T00:00:00Z (BD-344 full ancestor kinds).
    let obs_2022_cost = ObjectId::from_canonical_bytes(
        PrefixKind::Evidence,
        b"loulo:2023-03-17:obs:p405:2022_actual_24.68_plan_17.49_mcf_104",
    );
    let deck_gold_1300 = ObjectId::from_canonical_bytes(
        PrefixKind::Evidence,
        b"loulo:2023-03-17:deck:p265:gold_1300_net_1222",
    );
    let reg_fiscal_1991 = ObjectId::from_canonical_bytes(
        PrefixKind::Evidence,
        b"loulo:2023-03-17:registry:p59:1991_code_6pct_royalty_30pct_cit",
    );
    let fit_lom_cost = ObjectId::from_canonical_bytes(
        PrefixKind::Evidence,
        b"loulo:2023-03-17:fit:p37,p405:lom_processing_cost_19.63_assumed",
    );
    let excl_min_waste = ObjectId::from_canonical_bytes(
        PrefixKind::Evidence,
        b"loulo:2023-03-17:excl:p265:mineralised_waste_below_marginal_cog",
    );
    let parents = vec![
        obs_2022_cost,
        deck_gold_1300,
        reg_fiscal_1991,
        fit_lom_cost,
        excl_min_waste,
    ];

    let model_key = "retro-loulo-expansion-2023-03-17".to_string();
    let basis = "100% project basis, real Q4 2022 USD, as known 2023-03-17 (DESIGN framing over E249 FACT inputs)".to_string();
    let weights_val = WeightSet {
        model_key: model_key.clone(),
        question: "Commit $150M Loulo plant expansion immediately under LOM $19.63/t assumption, stage debottlenecking, or audit 2022 $24.68/t overrun first?".into(),
        states: vec![
            ("mean_revert_19_63".into(), rat(1, 2)),
            ("persist_24_68".into(), rat(1, 2)),
        ],
    };
    let weights = decision_claim(
        "decide.loulo.weights",
        weights_val.clone(),
        &weights_val.canonical_tag(),
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        uu.clone(),
        parents.clone(),
        vec![anchor_cost.clone()],
    );

    let mk_action = |id: &str, label: &str, role: ActionRole, p_rev: i128, p_per: i128| {
        let val = ActionPayoffs {
            model_key: model_key.clone(),
            action_id: id.into(),
            label: label.into(),
            role,
            currency: Currency::USD,
            valuation_basis: basis.clone(),
            values: vec![
                ("mean_revert_19_63".into(), usd_m(p_rev)),
                ("persist_24_68".into(), usd_m(p_per)),
            ],
        };
        decision_claim(
            &format!("decide.loulo.action.{id}"),
            val.clone(),
            &val.canonical_tag(),
            AdditivityClass::ExtensiveAdditive,
            EvidenceClass::Assumed,
            uu.clone(),
            parents.clone(),
            vec![anchor_cost.clone(), anchor_capex.clone()],
        )
    };

    let actions = vec![
        mk_action(
            "do_nothing",
            "Maintain 5.1 Mtpa base flowsheet; defer $150M expansion",
            ActionRole::DoNothing,
            0,
            0,
        ),
        mk_action(
            "commit_expansion_now",
            "Commit $150M plant expansion immediately on LOM $19.63/t",
            ActionRole::Action,
            180,
            -120,
        ),
        mk_action(
            "staged_debottleneck",
            "Stage $50M reagent/power debottlenecking preserving expansion option",
            ActionRole::Action,
            90,
            -25,
        ),
    ];

    let info_val = InformationOption {
        model_key: model_key.clone(),
        option_id: "reagent_power_audit".into(),
        label: "90-day reagent & HFO/solar power unit-cost audit before $150M expansion FID".into(),
        currency: Currency::USD,
        valuation_basis: basis.clone(),
        test_cost: usd_m(4),
        delay_cost: usd_m(2),
        delay_days: 90,
        signals: vec!["sig_revert".into(), "sig_persist".into()],
        likelihoods: vec![
            Likelihood {
                state_id: "mean_revert_19_63".into(),
                signal_id: "sig_revert".into(),
                probability: rat(4, 5),
            },
            Likelihood {
                state_id: "mean_revert_19_63".into(),
                signal_id: "sig_persist".into(),
                probability: rat(1, 5),
            },
            Likelihood {
                state_id: "persist_24_68".into(),
                signal_id: "sig_revert".into(),
                probability: rat(1, 5),
            },
            Likelihood {
                state_id: "persist_24_68".into(),
                signal_id: "sig_persist".into(),
                probability: rat(4, 5),
            },
        ],
    };
    let info_claim = decision_claim(
        "decide.loulo.info.reagent_power_audit",
        info_val.clone(),
        &info_val.canonical_tag(),
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        uu.clone(),
        parents.clone(),
        vec![anchor_cost.clone()],
    );

    let rob_val = RobustnessDesign {
        model_key: model_key.clone(),
        method: WASSERSTEIN_1.into(),
        radius: rat(1, 5),
        metric_basis: "Discrete 0-1 state-regime indicator distance".into(),
        radius_basis:
            "Ex-ante 20pp weight-ambiguity stress between 2022 actual and LOM cost regimes".into(),
        distances: vec![
            StateDistance {
                from_state: "mean_revert_19_63".into(),
                to_state: "mean_revert_19_63".into(),
                distance: rat(0, 1),
            },
            StateDistance {
                from_state: "mean_revert_19_63".into(),
                to_state: "persist_24_68".into(),
                distance: rat(1, 1),
            },
            StateDistance {
                from_state: "persist_24_68".into(),
                to_state: "mean_revert_19_63".into(),
                distance: rat(1, 1),
            },
            StateDistance {
                from_state: "persist_24_68".into(),
                to_state: "persist_24_68".into(),
                distance: rat(0, 1),
            },
        ],
    };
    let rob_claim = decision_claim(
        "decide.loulo.robustness.w1",
        rob_val.clone(),
        &rob_val.canonical_tag(),
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        uu.clone(),
        parents.clone(),
        vec![anchor_cost.clone()],
    );

    let inputs = DecisionInputs {
        weights,
        actions,
        information_options: vec![info_claim],
        robustness: Some(rob_claim),
        downside_limit: None,
    };
    let evaluated = card::evaluate(&inputs).expect("Loulo retrospective card evaluates");

    // Legacy DecisionCard + BD-344 temporal-cone replay certificate bound to exact evaluated EV.
    let npv_claim = decision_claim(
        "decide.loulo.expected_npv_usd_m",
        32.5_f64,
        "loulo-retro-2023-03-17:staged_debottleneck:32.5M",
        AdditivityClass::ExtensiveAdditive,
        EvidenceClass::Assumed,
        uu,
        parents.clone(),
        vec![anchor_cost, anchor_capex, anchor_fiscal],
    );
    let flip_proc_cost = FlipMargin::from_linear_sensitivity(
        "processing_cost_usd_per_t",
        &unit_param("19.63", "USD_per_t"),
        exact_usd_m(90, 1), // commit_expansion_now advantage over staged at $19.63/t ($180M - $90M)
        &unit_param("5.05", "USD_per_t"), // +$5.05/t move from $19.63/t to $24.68/t
        exact_usd_m(-185, 1), // signed delta in advantage: -$95M - (+$90M) = -$185M
        "staged_debottleneck",
    )
    .expect("linear flip margin");
    let voi_ranked = rank_voi_campaigns(
        &VoiProblem {
            state_probs: vec![0.5, 0.5],
            payoffs: vec![vec![0.0, 180.0, 90.0], vec![0.0, -120.0, -25.0]],
        },
        &[VoiCampaign {
            campaign_id: "reagent_power_audit".into(),
            description: "90-day reagent & power cost verification audit ($4M test + $2M delay)"
                .into(),
            cost_usd_m: Qty::new(6.0),
            likelihood: vec![
                vec![Qty::new(0.8), Qty::new(0.2)],
                vec![Qty::new(0.2), Qty::new(0.8)],
            ],
        }],
    )
    .expect("VOI campaign ranks");

    let legacy_card = DecisionCard::build(
        "Retrospective Card 1: Loulo-Gounkoto $150M Plant Expansion (as known 2023-03-17)",
        "reagent_power_audit -> commit_expansion_now (if revert) / do_nothing (if persist); best act-now: staged_debottleneck",
        "commit_expansion_now",
        npv_claim.clone(),
        exact_usd_m(25, 1),
        vec![flip_proc_cost],
        voi_ranked,
    )
    .expect("Loulo DecisionCard builds");

    let rec = |seq: u64| {
        RecordTime::new(
            "loulo-public-2023",
            seq,
            decision_ns,
            TimeEvidence::HostSynced,
        )
    };
    let nodes = vec![
        TemporalNode {
            id: obs_2022_cost,
            kind: NodeKind::Observation,
            parents: vec![],
            availability: Availability::Source {
                available_at: Some(decision_ns),
            },
            recorded_at: Some(rec(1)),
        },
        TemporalNode {
            id: deck_gold_1300,
            kind: NodeKind::PriceDeck,
            parents: vec![],
            availability: Availability::Source {
                available_at: Some(decision_ns),
            },
            recorded_at: Some(rec(2)),
        },
        TemporalNode {
            id: reg_fiscal_1991,
            kind: NodeKind::RegistryRow,
            parents: vec![],
            availability: Availability::Source {
                available_at: Some(decision_ns),
            },
            recorded_at: Some(rec(3)),
        },
        TemporalNode {
            id: fit_lom_cost,
            kind: NodeKind::FittedParameters,
            parents: vec![obs_2022_cost],
            availability: Availability::Derived {
                performed_at: Some(decision_ns),
                declared_available_at: None,
            },
            recorded_at: Some(rec(4)),
        },
        TemporalNode {
            id: excl_min_waste,
            kind: NodeKind::ExclusionAct,
            parents: vec![deck_gold_1300],
            availability: Availability::Derived {
                performed_at: Some(decision_ns),
                declared_available_at: None,
            },
            recorded_at: Some(rec(5)),
        },
        TemporalNode {
            id: npv_claim.claim_id,
            kind: NodeKind::Claim,
            parents,
            availability: Availability::Derived {
                performed_at: Some(decision_ns),
                declared_available_at: None,
            },
            recorded_at: Some(rec(6)),
        },
    ];
    let graph = TemporalGraph::new(nodes).expect("Loulo temporal graph");
    let cut = ConeCut {
        decision_ns,
        anchor: Anchor::new([("loulo-public-2023", 6)]).expect("Loulo anchor"),
    };
    let mut store = ReplayStore::new();
    store
        .insert(npv_claim.claim_id, npv_claim.canonical_body())
        .expect("freeze Loulo claim");
    let replay = verify_replay(&store, &graph, npv_claim.claim_id, &cut, |view| {
        assert_eq!(view.read(npv_claim.claim_id)?, npv_claim.canonical_body());
        Ok(legacy_card.temporal_replay_bytes())
    })
    .expect("Loulo clean replay");
    let checked = legacy_card
        .clone()
        .build_as_of(&graph, &cut, replay)
        .expect("Loulo retrospective card seals");

    // Post-cut hindsight event (strictly after 2023-03-17): Q1 2025 Mali suspension (E818).
    let hindsight_ancestor_id = ObjectId::from_canonical_bytes(
        PrefixKind::Evidence,
        b"loulo:hindsight:2025-05-07:E818:q1_2025_operating_suspension",
    );
    let hindsight_available_ns = utc_ns("2025-05-07T00:00:00Z");

    RetrospectiveFixture {
        evaluated,
        legacy_card,
        checked,
        graph,
        cut,
        store,
        hindsight_ancestor_id,
        hindsight_available_ns,
    }
}

/// Builds Card 2: Lumwana `$2.0B` Super Pit `52 Mtpa` FID & flotation-circuit resilience sizing as
/// known on `2025-09-25T00:00:00Z` (`Lumwana_Site_Visit_25092025.pdf`, E125–E134; excludes post-cut
/// `2026Q1`/`Q2` strip-ratio surge `4.37 -> 5.74`, E132).
fn build_lumwana_2025_retrospective() -> RetrospectiveFixture {
    let decision_ns = utc_ns("2025-09-25T00:00:00Z");
    let anchor_rec = SourceAnchor::new(
        "corpus/Lumwana_Site_Visit_25092025.pdf",
        LUMWANA_SV_2025_SHA256,
        "LUM:p39:E125,E126:2009_2024_rec_91.84pct_vs_2023_2024_89.4_89.82pct",
    );
    let anchor_capex = SourceAnchor::new(
        "corpus/Lumwana_Site_Visit_25092025.pdf",
        LUMWANA_SV_2025_SHA256,
        "LUM:p23,p28:E128,E129:super_pit_2.0B_52mtpa_240ktpa_aisc_2.51",
    );
    let anchor_res = SourceAnchor::new(
        "corpus/Lumwana_Site_Visit_25092025.pdf",
        LUMWANA_SV_2025_SHA256,
        "LUM:p8,p41:E133:reserve_endnote_7.95Mt_vs_8.3Mt_gap",
    );
    let uu = vec![UuTerm {
        scenario_id: "UU-LUMWANA-ORE-HARDNESS".into(),
        description: "Unmodelled supergene/hypogene ore-hardness or strip-ratio drift plus E133 reserve endnote discrepancy (7.95 vs 8.3 Mt Cu)".into(),
        downside_exposure_usd_m: 300.0,
        trigger_indicator: "2026 pre-strip ratio or rougher-flotation tails assay exceeding design envelope".into(),
    }];

    let obs_rec_history = ObjectId::from_canonical_bytes(
        PrefixKind::Evidence,
        b"lumwana:2025-09-25:obs:p39:E125_E126_rec_shortfall_5269t_4850t",
    );
    let deck_cu_consensus = ObjectId::from_canonical_bytes(
        PrefixKind::Evidence,
        b"lumwana:2025-09-25:deck:p23:E129_sep2025_consensus_aisc_2.51",
    );
    let reg_tier_one = ObjectId::from_canonical_bytes(
        PrefixKind::Evidence,
        b"lumwana:2025-09-25:registry:p41:E134_tier_one_cu_3.00_5mt",
    );
    let fit_52mtpa_ramp = ObjectId::from_canonical_bytes(
        PrefixKind::Evidence,
        b"lumwana:2025-09-25:fit:p28:E128_52mtpa_ramp_recovery_assumed",
    );
    let excl_endnote_gap = ObjectId::from_canonical_bytes(
        PrefixKind::Evidence,
        b"lumwana:2025-09-25:excl:p8,p41:E133_reserve_endnote_gap_flagged",
    );
    let parents = vec![
        obs_rec_history,
        deck_cu_consensus,
        reg_tier_one,
        fit_52mtpa_ramp,
        excl_endnote_gap,
    ];

    let model_key = "retro-lumwana-superpit-2025-09-25".to_string();
    let basis = "100% project basis, real Sep 2025 USD, as known 2025-09-25 (DESIGN framing over E125-E134 FACT inputs)".to_string();
    let weights_val = WeightSet {
        model_key: model_key.clone(),
        question: "Freeze $2.0B Lumwana Super Pit base flotation design, add $120M recovery-resilience circuit, or run 180-day bulk variability testwork first?".into(),
        states: vec![
            ("rec_89_5pct".into(), rat(2, 5)),
            ("rec_92pct".into(), rat(3, 5)),
        ],
    };
    let weights = decision_claim(
        "decide.lumwana.weights",
        weights_val.clone(),
        &weights_val.canonical_tag(),
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        uu.clone(),
        parents.clone(),
        vec![anchor_rec.clone()],
    );

    let mk_action = |id: &str, label: &str, role: ActionRole, p_low: i128, p_high: i128| {
        let val = ActionPayoffs {
            model_key: model_key.clone(),
            action_id: id.into(),
            label: label.into(),
            role,
            currency: Currency::USD,
            valuation_basis: basis.clone(),
            values: vec![
                ("rec_89_5pct".into(), usd_m(p_low)),
                ("rec_92pct".into(), usd_m(p_high)),
            ],
        };
        decision_claim(
            &format!("decide.lumwana.action.{id}"),
            val.clone(),
            &val.canonical_tag(),
            AdditivityClass::ExtensiveAdditive,
            EvidenceClass::Assumed,
            uu.clone(),
            parents.clone(),
            vec![anchor_rec.clone(), anchor_capex.clone()],
        )
    };

    let actions = vec![
        mk_action(
            "do_nothing",
            "Continue existing 26-28 Mtpa plant; decline $2.0B Super Pit FID",
            ActionRole::DoNothing,
            0,
            0,
        ),
        mk_action(
            "fid_52mtpa_base",
            "Approve $2.0B Super Pit FID with base flotation circuit",
            ActionRole::Action,
            -300,
            600,
        ),
        mk_action(
            "fid_resilient_flotation",
            "Approve $2.0B + $120M regrind/flotation resilience circuit",
            ActionRole::Action,
            100,
            480,
        ),
    ];

    let info_val = InformationOption {
        model_key: model_key.clone(),
        option_id: "bulk_variability_met_test".into(),
        label:
            "180-day low-grade Super Pit bulk variability metallurgical testwork ($12M + $8M delay)"
                .into(),
        currency: Currency::USD,
        valuation_basis: basis.clone(),
        test_cost: usd_m(12),
        delay_cost: usd_m(8),
        delay_days: 180,
        signals: vec!["sig_high".into(), "sig_low".into()],
        likelihoods: vec![
            Likelihood {
                state_id: "rec_92pct".into(),
                signal_id: "sig_high".into(),
                probability: rat(17, 20),
            },
            Likelihood {
                state_id: "rec_92pct".into(),
                signal_id: "sig_low".into(),
                probability: rat(3, 20),
            },
            Likelihood {
                state_id: "rec_89_5pct".into(),
                signal_id: "sig_high".into(),
                probability: rat(3, 20),
            },
            Likelihood {
                state_id: "rec_89_5pct".into(),
                signal_id: "sig_low".into(),
                probability: rat(17, 20),
            },
        ],
    };
    let info_claim = decision_claim(
        "decide.lumwana.info.bulk_variability_met_test",
        info_val.clone(),
        &info_val.canonical_tag(),
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        uu.clone(),
        parents.clone(),
        vec![anchor_rec.clone()],
    );

    let limit_val = DownsideLimit {
        model_key: model_key.clone(),
        valuation_basis: basis.clone(),
        floor: usd_m(-50),
        max_breach_probability: rat(1, 10),
        policy_optimization: None,
    };
    let limit_claim = decision_claim(
        "decide.lumwana.downside_limit",
        limit_val.clone(),
        &limit_val.canonical_tag(),
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        uu.clone(),
        parents.clone(),
        vec![anchor_capex.clone()],
    );

    let inputs = DecisionInputs {
        weights,
        actions,
        information_options: vec![info_claim],
        robustness: None,
        downside_limit: Some(limit_claim),
    };
    let evaluated = card::evaluate(&inputs).expect("Lumwana retrospective card evaluates");

    let npv_claim = decision_claim(
        "decide.lumwana.expected_npv_usd_m",
        328.0_f64,
        "lumwana-retro-2025-09-25:fid_resilient_flotation:328M",
        AdditivityClass::ExtensiveAdditive,
        EvidenceClass::Assumed,
        uu,
        parents.clone(),
        vec![anchor_rec, anchor_capex, anchor_res],
    );
    let flip_recovery = FlipMargin::from_linear_sensitivity(
        "cu_recovery_fraction",
        &unit_param("0.920", "mass_fraction"),
        exact_usd_m(120, 1), // base FID advantage over resilient at 92% recovery ($600M - $480M)
        &unit_param("-0.025", "mass_fraction"), // -2.5 pp drop from 92.0% to 89.5%
        exact_usd_m(-520, 1), // signed delta in advantage: -$400M - (+$120M) = -$520M
        "fid_resilient_flotation",
    )
    .expect("Lumwana recovery flip margin");
    let voi_ranked = rank_voi_campaigns(
        &VoiProblem {
            state_probs: vec![0.4, 0.6],
            payoffs: vec![vec![0.0, -300.0, 100.0], vec![0.0, 600.0, 480.0]],
        },
        &[VoiCampaign {
            campaign_id: "bulk_variability_met_test".into(),
            description:
                "180-day Super Pit bulk variability metallurgical testwork ($12M + $8M delay)"
                    .into(),
            cost_usd_m: Qty::new(20.0),
            likelihood: vec![
                vec![Qty::new(0.15), Qty::new(0.85)],
                vec![Qty::new(0.85), Qty::new(0.15)],
            ],
        }],
    )
    .expect("Lumwana VOI campaign ranks");

    let legacy_card = DecisionCard::build(
        "Retrospective Card 2: Lumwana $2.0B Super Pit Flotation Resilience (as known 2025-09-25)",
        "bulk_variability_met_test -> fid_52mtpa_base (if high) / fid_resilient_flotation (if low); best act-now: fid_resilient_flotation",
        "fid_52mtpa_base",
        npv_claim.clone(),
        exact_usd_m(-100, 1), // even in the 89.5% state, resilient circuit nets +$100M -> signed loss = -$100M
        vec![flip_recovery],
        voi_ranked,
    )
    .expect("Lumwana DecisionCard builds");

    let rec = |seq: u64| {
        RecordTime::new(
            "lumwana-public-2025",
            seq,
            decision_ns,
            TimeEvidence::HostSynced,
        )
    };
    let nodes = vec![
        TemporalNode {
            id: obs_rec_history,
            kind: NodeKind::Observation,
            parents: vec![],
            availability: Availability::Source {
                available_at: Some(decision_ns),
            },
            recorded_at: Some(rec(1)),
        },
        TemporalNode {
            id: deck_cu_consensus,
            kind: NodeKind::PriceDeck,
            parents: vec![],
            availability: Availability::Source {
                available_at: Some(decision_ns),
            },
            recorded_at: Some(rec(2)),
        },
        TemporalNode {
            id: reg_tier_one,
            kind: NodeKind::RegistryRow,
            parents: vec![],
            availability: Availability::Source {
                available_at: Some(decision_ns),
            },
            recorded_at: Some(rec(3)),
        },
        TemporalNode {
            id: fit_52mtpa_ramp,
            kind: NodeKind::FittedParameters,
            parents: vec![obs_rec_history],
            availability: Availability::Derived {
                performed_at: Some(decision_ns),
                declared_available_at: None,
            },
            recorded_at: Some(rec(4)),
        },
        TemporalNode {
            id: excl_endnote_gap,
            kind: NodeKind::ExclusionAct,
            parents: vec![reg_tier_one],
            availability: Availability::Derived {
                performed_at: Some(decision_ns),
                declared_available_at: None,
            },
            recorded_at: Some(rec(5)),
        },
        TemporalNode {
            id: npv_claim.claim_id,
            kind: NodeKind::Claim,
            parents,
            availability: Availability::Derived {
                performed_at: Some(decision_ns),
                declared_available_at: None,
            },
            recorded_at: Some(rec(6)),
        },
    ];
    let graph = TemporalGraph::new(nodes).expect("Lumwana temporal graph");
    let cut = ConeCut {
        decision_ns,
        anchor: Anchor::new([("lumwana-public-2025", 6)]).expect("Lumwana anchor"),
    };
    let mut store = ReplayStore::new();
    store
        .insert(npv_claim.claim_id, npv_claim.canonical_body())
        .expect("freeze Lumwana claim");
    let replay = verify_replay(&store, &graph, npv_claim.claim_id, &cut, |view| {
        assert_eq!(view.read(npv_claim.claim_id)?, npv_claim.canonical_body());
        Ok(legacy_card.temporal_replay_bytes())
    })
    .expect("Lumwana clean replay");
    let checked = legacy_card
        .clone()
        .build_as_of(&graph, &cut, replay)
        .expect("Lumwana retrospective card seals");

    // Post-cut hindsight event (strictly after 2025-09-25): 2026Q1 strip ratio 4.37 -> 5.74 (E132).
    let hindsight_ancestor_id = ObjectId::from_canonical_bytes(
        PrefixKind::Evidence,
        b"lumwana:hindsight:2026-05-11:E132:q1_2026_strip_ratio_surge",
    );
    let hindsight_available_ns = utc_ns("2026-05-11T00:00:00Z");

    RetrospectiveFixture {
        evaluated,
        legacy_card,
        checked,
        graph,
        cut,
        store,
        hindsight_ancestor_id,
        hindsight_available_ns,
    }
}

#[test]
fn gate_helm_01_loulo_2023_retrospective_card_as_known_at_decision_date() {
    let f = build_loulo_2023_retrospective();
    let s = f.evaluated.summary();

    // G-HELM-2 & exact act-now ranking: staged_debottleneck (+$32.5M) beats commit (+$30M) and do_nothing ($0M).
    assert_eq!(s.expected_value_primary, "staged_debottleneck");
    assert_eq!(s.runner_up.as_deref(), Some("commit_expansion_now"));
    assert_eq!(s.minimax_regret_primary, "staged_debottleneck");
    // G-HELM-3: Assumed inputs cap card color to Estimated (no evidence laundering).
    assert_eq!(f.evaluated.weakest_input_color(), ColorRank::Estimated);
    // Exact linear flip margin: 19.63 + (90/185)*5.05 = 81721/3700 ≈ $22.0868/t.
    assert_eq!(f.legacy_card.flip_margins[0].flip_value, rat(81_721, 3_700));

    // PO-PUSH-11 / G-HELM-7: every state regret is nonnegative over the same scenario set.
    for alt in &s.alternatives {
        for st in &alt.states {
            assert!(st.regret.major.signum() >= 0);
        }
    }

    // Exact VOI (PO-HELM-1): 90-day audit yields EVSI = +$27.5M, net VOI = +$21.5M (flips both signals!).
    let info = s.information.as_ref().expect("information summary");
    assert_eq!(info.overall_winners[0].kind, ChoiceKind::InformationOption);
    assert_eq!(info.overall_winners[0].id, "reagent_power_audit");
    let opt = &info.options[0];
    assert_eq!(opt.evsi, exact_usd_m(55, 2)); // $27.5M
    assert_eq!(opt.net_voi, exact_usd_m(43, 2)); // $21.5M
    assert_eq!(opt.status, NetStatus::Positive);
    assert_eq!(opt.strict_change_probability, rat(1, 1));

    // Wasserstein-1 DRO (radius 0.2): commit_expansion_now flips negative (-$30M), staged stays +$9.5M.
    let rob = s.robustness.as_ref().expect("W1 robustness summary");
    let wc = |id: &str| {
        rob.alternatives
            .iter()
            .find(|a| a.action_id == id)
            .unwrap()
            .worst_case_mean
    };
    assert_eq!(wc("commit_expansion_now"), rat(-30_000_000, 1));
    assert_eq!(wc("staged_debottleneck"), rat(9_500_000, 1));
    assert_eq!(wc("do_nothing"), rat(0, 1));

    // BD-344 temporal cone & PO-HELM-2 deterministic replay.
    assert_eq!(f.checked.cone().nodes().len(), 6);
    assert_eq!(
        f.checked.cone().cut().decision_ns,
        utc_ns("2023-03-17T00:00:00Z")
    );
    let second = build_loulo_2023_retrospective();
    assert_eq!(f.evaluated.digest(), second.evaluated.digest());
    assert_eq!(f.checked.cone().digest(), second.checked.cone().digest());
    assert_eq!(
        f.checked.replay().output_digest(),
        second.checked.replay().output_digest()
    );

    // Render executive one-pager + retrospective cone header.
    let brief_md = f.evaluated.executive_brief().expect("brief").to_markdown();
    let retro_md = f.checked.render_one_pager_markdown();
    assert!(brief_md.contains("reagent\\_power\\_audit"));
    assert!(brief_md.contains("sig\\_revert → commit\\_expansion\\_now"));
    assert!(brief_md.contains("sig\\_persist → do\\_nothing"));
    assert!(retro_md.contains("Historical check: expected-NPV input provenance"));
    assert!(retro_md.contains("`loulo-public-2023`: commit `6`"));
}

#[test]
fn gate_helm_01_lumwana_2025_retrospective_card_as_known_at_decision_date() {
    let f = build_lumwana_2025_retrospective();
    let s = f.evaluated.summary();

    // Exact act-now ranking: fid_resilient_flotation (+$328M) beats base FID (+$240M) & do_nothing ($0M).
    assert_eq!(s.expected_value_primary, "fid_resilient_flotation");
    assert_eq!(s.runner_up.as_deref(), Some("fid_52mtpa_base"));
    assert_eq!(s.minimax_regret_primary, "fid_resilient_flotation");
    assert_eq!(f.evaluated.weakest_input_color(), ColorRank::Estimated);
    // Exact linear flip margin: 0.920 - (120/520)*0.025 = 11885/13000 = 2377/2600 ≈ 91.423%.
    assert_eq!(f.legacy_card.flip_margins[0].flip_value, rat(2_377, 2_600));

    // Exact VOI: 180-day bulk variability test yields EVSI = +$37.2M, net VOI = +$17.2M.
    let info = s.information.as_ref().expect("Lumwana info summary");
    assert_eq!(info.overall_winners[0].kind, ChoiceKind::InformationOption);
    assert_eq!(info.overall_winners[0].id, "bulk_variability_met_test");
    let opt = &info.options[0];
    assert_eq!(opt.evsi, exact_usd_m(186, 5)); // $37.2M
    assert_eq!(opt.net_voi, exact_usd_m(86, 5)); // $17.2M
    assert_eq!(opt.status, NetStatus::Positive);
    assert_eq!(opt.strict_change_probability, rat(57, 100));

    // Downside screen (-$50M floor, <= 10% breach): rejects fid_52mtpa_base (40% breach), keeps resilient (0%).
    let ds = s.downside.as_ref().expect("downside summary");
    assert_eq!(ds.nominal.status, DownsideStatus::EligibleChoices);
    let base_ds = ds
        .choices
        .iter()
        .find(|c| c.choice.id == "fid_52mtpa_base")
        .unwrap();
    assert!(!base_ds.nominal_eligible);
    assert_eq!(base_ds.nominal_breach_probability, rat(2, 5));
    let resil_ds = ds
        .choices
        .iter()
        .find(|c| c.choice.id == "fid_resilient_flotation")
        .unwrap();
    assert!(resil_ds.nominal_eligible);
    assert_eq!(resil_ds.nominal_breach_probability, rat(0, 1));

    // BD-344 temporal cone & PO-HELM-2 deterministic replay.
    assert_eq!(f.checked.cone().nodes().len(), 6);
    assert_eq!(
        f.checked.cone().cut().decision_ns,
        utc_ns("2025-09-25T00:00:00Z")
    );
    let second = build_lumwana_2025_retrospective();
    assert_eq!(f.evaluated.digest(), second.evaluated.digest());
    assert_eq!(f.checked.cone().digest(), second.checked.cone().digest());
    assert_eq!(
        f.checked.replay().output_digest(),
        second.checked.replay().output_digest()
    );

    let brief_md = f.evaluated.executive_brief().expect("brief").to_markdown();
    let retro_md = f.checked.render_one_pager_markdown();
    assert!(brief_md.contains("sig\\_high → fid\\_52mtpa\\_base"));
    assert!(brief_md.contains("sig\\_low → fid\\_resilient\\_flotation"));
    assert!(retro_md.contains("`lumwana-public-2025`: commit `6`"));
}

#[test]
fn gate_helm_01_refuses_post_cut_hindsight_and_missing_do_nothing_on_both_cards() {
    for (label, f) in [
        ("Loulo-2023", build_loulo_2023_retrospective()),
        ("Lumwana-2025", build_lumwana_2025_retrospective()),
    ] {
        // Planted negative 1 (G-HELM-4 / INV-016): inject post-cut hindsight ancestor into temporal graph.
        let mut nodes: Vec<_> = f.graph.nodes().cloned().collect();
        nodes.push(TemporalNode {
            id: f.hindsight_ancestor_id,
            kind: NodeKind::Observation,
            parents: vec![],
            availability: Availability::Source {
                available_at: Some(f.hindsight_available_ns),
            },
            recorded_at: Some(RecordTime::new(
                "post-cut-filing",
                1,
                f.hindsight_available_ns,
                TimeEvidence::HostSynced,
            )),
        });
        // Attach the post-cut hindsight observation to the FittedParameters ancestor.
        let fit_node = nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::FittedParameters)
            .expect("fitted ancestor");
        fit_node.parents.push(f.hindsight_ancestor_id);
        let leaky_graph = TemporalGraph::new(nodes).expect("structurally valid leaky graph");

        // Both verify_replay AND DecisionCard::build_as_of MUST refuse with FMINE-REF-110 naming the leak!
        let replay_err = verify_replay(
            &f.store,
            &leaky_graph,
            f.legacy_card.expected_npv_usd_m.claim_id,
            &f.cut,
            |_| Ok(f.legacy_card.temporal_replay_bytes()),
        )
        .expect_err("G-HELM-4 must refuse post-cut hindsight in replay");
        assert_eq!(
            replay_err.refusal.code, "FMINE-REF-110",
            "{label}: {replay_err:?}"
        );
        assert!(
            replay_err
                .refusal
                .what
                .contains(&f.hindsight_ancestor_id.to_string()),
            "{label}: refusal must name leaking ancestor: {}",
            replay_err.refusal.what
        );

        let build_err = f
            .legacy_card
            .clone()
            .build_as_of(&leaky_graph, &f.cut, f.checked.replay().clone())
            .expect_err("G-HELM-4 must refuse post-cut hindsight in build_as_of");
        assert_eq!(build_err.code, "FMINE-REF-110", "{label}: {build_err:?}");

        // Planted negative 2 (G-HELM-2): stripping DoNothing must refuse card evaluation.
        let mut no_dn = f.evaluated.inputs().clone();
        no_dn
            .actions
            .retain(|a| a.value.role != ActionRole::DoNothing);
        let dn_err = card::evaluate(&no_dn).expect_err("G-HELM-2 requires DoNothing");
        assert_eq!(dn_err.code, "FMINE-REF-201", "{label}: {dn_err:?}");
    }
}
