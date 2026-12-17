//! Source-bound static and two-stage capital comparison over shared scenarios (BD-229).
//! Determinism: Exact (bounded model input and checked rational portfolio calculations).

use std::path::Path;

use fmine_capital::{ProgramChoice, model::EvaluatedModel, robustness::kpi::EvaluatedKpiProgram};
use fmine_core::anchor::SourceAnchor;
use fmine_evidence::{Refusal, RefusalCode};

use crate::{Envelope, NextAction, json_string as js, worksheet_input};

pub(super) mod drill_release;
mod executive;
pub(super) mod hindcast;
mod investment;
pub(super) mod npv_replay;
pub(super) mod resource_check;
pub(crate) mod staged_journal;

pub(crate) use executive::ExecutiveSnapshot;

pub(crate) fn executive_snapshot(
    text: &str,
    source: &SourceAnchor,
    root: &Path,
    action: &str,
) -> Result<Option<ExecutiveSnapshot>, Refusal> {
    use fmine_registry::toml_subset::{TomlValue, parse_subset};
    let Ok(doc) = parse_subset(text) else {
        return Ok(None);
    };
    if !matches!(doc.top_get("schema").map(|f| &f.value), Some(TomlValue::Str(s)) if s == executive::SCHEMA)
    {
        return Ok(None);
    }
    executive::journal_snapshot(&doc, text, source, root, action).map(Some)
}

const MODEL_LOCATOR: &str = "declared static capital program";

fn journal_choices(program: &fmine_capital::EvaluatedProgram) -> Vec<&ProgramChoice> {
    let summary = program.summary();
    summary
        .choices
        .iter()
        .filter(|choice| {
            choice.structural_rejections.is_empty()
                && choice.statistics.is_some()
                && !choice.risk_rejected
                && summary.robustness.as_ref().is_none_or(|stress| {
                    stress.declared_tail_limits == 0
                        || stress.robust_tail_feasible.contains(&choice.bundle_id)
                })
        })
        .collect()
}

fn kpi_journal_choices(program: &EvaluatedKpiProgram) -> impl Iterator<Item = &ProgramChoice> {
    program
        .static_program()
        .summary()
        .choices
        .iter()
        .filter(|bundle| {
            program
                .summary()
                .choices
                .iter()
                .any(|choice| choice.bundle_id == bundle.bundle_id && choice.feasible)
        })
}

fn reviewed_bundle_actions<'a>(
    choices: impl Iterator<Item = &'a ProgramChoice>,
    digest: &str,
) -> String {
    let actions = choices
        .map(|choice| {
            let id = format!("{}@{digest}", choice.bundle_id);
            let candidates = choice.selected.iter().map(|id| js(id)).collect::<Vec<_>>();
            format!(
                r#"{{"id":{},"bundle_id":{},"candidates":[{}]}}"#,
                js(&id),
                js(&choice.bundle_id),
                candidates.join(",")
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("[{actions}]")
}

fn comparison_envelope(
    evaluated: &EvaluatedModel,
    source: &SourceAnchor,
    bytes: usize,
) -> Envelope {
    let actions = match evaluated {
        EvaluatedModel::Compact(_) => "[]".into(),
        EvaluatedModel::Static(program) => format!(
            "[{}]",
            journal_choices(program)
                .iter()
                .map(|choice| {
                    let candidates = choice.selected.iter().map(|id| js(id)).collect::<Vec<_>>();
                    format!(
                        "{{\"id\":{},\"candidates\":[{}]}}",
                        js(&choice.bundle_id),
                        candidates.join(",")
                    )
                })
                .collect::<Vec<_>>()
                .join(",")
        ),
        EvaluatedModel::Recourse(program) => staged_journal::actions_json(program),
        EvaluatedModel::Kpi(program) => {
            reviewed_bundle_actions(kpi_journal_choices(program), program.digest())
        }
    };
    let payload = format!(
        "{{\"mode\":\"{}\",\"source\":{},\"program\":{},\"journal_actions\":{actions}}}",
        evaluated.mode(),
        worksheet_input::source_json(source, bytes),
        evaluated.to_json(),
    );
    let mut envelope = Envelope::ok("decide program", payload, Vec::new());
    envelope.no_claim = Some(evaluated.no_claim());
    envelope
}

/// Retain the evaluated selection using the capital command's original source binding.
pub(crate) fn program_snapshot(
    text: &str,
    source: &SourceAnchor,
    root: &Path,
    action: &str,
) -> Result<Option<(String, String)>, Refusal> {
    use fmine_registry::toml_subset::{TomlValue, parse_subset};
    let Ok(doc) = parse_subset(text) else {
        return Ok(None);
    };
    let Some(TomlValue::Str(schema)) = doc.top_get("schema").map(|f| &f.value) else {
        return Ok(None);
    };
    if matches!(
        schema.as_str(),
        hindcast::APPROVAL_SCHEMA | hindcast::ANCESTRY_SCHEMA
    ) {
        return hindcast::journal_snapshot(text, source, action).map(Some);
    }
    // The regular command and journal reader use different input labels. Preserve the command's
    // established capital locator so every input Claim and the retained output have identical ids.
    let source = SourceAnchor::new(&source.artifact_path, source.artifact_sha256, MODEL_LOCATOR);
    if schema == investment::SCHEMA {
        return investment::journal_snapshot(text, &source, root, action).map(Some);
    }
    if schema != "fmine.capital-program.v1" {
        return Ok(None);
    }
    let evaluated = fmine_capital::model::evaluate(text, source.clone())?;
    let snapshot = match &evaluated {
        EvaluatedModel::Compact(_) => {
            return Err(Refusal::new(
                RefusalCode::NoClaimInDomain201,
                "compact comparisons retain extremal witnesses only and have no journal actions",
            ));
        }
        EvaluatedModel::Static(program) => {
            if !journal_choices(program)
                .iter()
                .any(|choice| choice.bundle_id == action)
            {
                return Err(Refusal::new(
                    RefusalCode::BasisMismatch105,
                    "capital journal action is absent or fails a declared structural, nominal tail-risk or robust tail-risk constraint",
                ));
            }
            (
                comparison_envelope(&evaluated, &source, text.len()).to_json(),
                program.claim().claim_id.to_string(),
            )
        }
        EvaluatedModel::Recourse(program) => staged_journal::snapshot(program, &source, action)?,
        EvaluatedModel::Kpi(program) => {
            let unavailable = || {
                Refusal::new(
                    RefusalCode::BasisMismatch105,
                    "select an eligible digest-bound KPI bundle from decide program --json journal_actions",
                )
            };
            let (bundle, reviewed) = action.split_once('@').ok_or_else(unavailable)?;
            if reviewed != program.digest() {
                return Err(Refusal::new(
                    RefusalCode::DigestMismatch505,
                    "KPI capital comparison differs from the reviewed action; evaluate the worksheet again before recording",
                ));
            }
            if !kpi_journal_choices(program).any(|choice| choice.bundle_id == bundle) {
                return Err(unavailable());
            }
            (
                comparison_envelope(&evaluated, &source, text.len()).to_json(),
                program.claim().claim_id.to_string(),
            )
        }
    };
    Ok(Some(snapshot))
}

pub(super) const USAGE: &str = "decide program <model-file>";
pub(super) const ROBOT_DOCS_JSON: &str = concat!(
    "{",
    "\"schema\":\"fmine.capital-program.v1\",",
    "\"staged_permit_example\":\"tests/capital/staged_permit.toml\",",
    "\"staged_permits\":\"Bind a recourse candidate to each required application using stage_permit rows. Declare permit terms and one permit_state record per application and shared state, with any state-specific permit_pause rows. Use exact n/d percentage points for scope change and reopen threshold. Sources must be available by observation_date in their scenario. An elapsed clock alone leaves main works blocked. The same permit checks apply in the static benchmark and all realized continuations. States with the same observation share one decision.\",",
    "\"static_journal\":\"Use decide journal record --model <directly declared static program> --action <bundle id>. Choose an id from journal_actions; candidate membership and all alternatives remain in the complete comparison. Admission enforces structural, nominal tail-risk and any declared robust tail-risk limits, including per-share and secondary-entity limits. A feasible lower-ranked bundle remains an explicit human choice. The original model, Claims and full evaluated JSON must fit the existing 65536-byte operation limit; oversize refuses without appending. Recording supplies no approval or execution authority.\",",
    "\"kpi_journal\":\"For a KPI-constrained static program copy an eligible bundle_id@comparison_digest from payload.journal_actions to decide journal record --action. The list includes every bundle passing the original and declared KPI constraints. An empty feasible set offers no action. A changed worksheet or comparison invalidates the selector. Pinned replay retains the complete original comparison and the KPI result Claim. The existing operation size limit remains binding.\",",
    "\"investment_journal\":\"For fmine.capital-investments.v1, copy an eligible bundle_id@comparison_digest from payload.journal_actions to decide journal record --action. Recording recomputes the complete source chain and applies the same structural, nominal and declared robust tail-risk limits as a directly declared portfolio. A changed source invalidates the action. The existing bounded journal retains the original manifest, exact summary, selection, Claim ID and hashes of the source receipts. Full source worksheets remain in the original decide program JSON output.\",",
    "\"staged_journal\":\"For a declared two-stage program, copy an id from decide program --json journal_actions to decide journal record --action. The id binds the policy to the reviewed comparison digest; changing the worksheet invalidates it. Admission checks all structural and declared nominal and robust tail-risk constraints. The latest possible commit time must precede the observation date at UTC midnight. The original worksheet and the complete selected policy, comparison digest and Claim identity survive source edits within the existing operation limit. The record preserves contingent intent. A follow-on observation or authorization requires its own evidence.\",",
    "\"executive_schema\":\"fmine.executive-decision.v1\",",
    "\"gold_deal\":\"Use tests/capital/executive_deal.toml with decide program --brief or --json. Public assumptions only. Compare walking, buying, a minority stake and a one-signal earn-in at a shared review date. Read deal.result.alternatives for exact USD loss, funding slack and maximum competitive upfront prices. Copy a funded journal_actions ID with its digest into decide journal record. The snapshot binds all submitted sources and calculations.\",",
    "\"executive_brief\":\"decide program <worksheet> --brief prints the meeting paper for executive worksheets, static or source-derived investment programs, two-stage capital policies and KPI-constrained programs. Static briefs show the first tail limit that admits higher mean value or the first feasible choice. Static equity briefs use the primary actual-share objective and show each nominal entity cap with the other caps applied. Staged briefs show initial and follow-on commitments, value over the best precommitted choice, retained co-winners, cash slack, risk limits and any permit or scenario-weight results. KPI briefs show exact value given up and each first higher-value or feasible threshold with other limits applied. Use --format markdown for detailed reports.\",",
    "\"common_price_deck_journal\":\"For a common_price_deck worksheet copy a digest-bound ID from payload.journal_actions into decide journal record --action. Both listed investments and hold cash are available. The retained artifact includes the original worksheet, paired prices, before-and-after comparison and hashes of the full source calculations. Keep the original full export for the nested source worksheets and valuations. A revised deck or source invalidates the reviewed action.\",",
    "\"procurement_journal\":\"Use decide journal record --model <procurement worksheet> with an action offered in journal_actions: order-now, defer-order, hold-slot or let-lapse. Defer-order requires preserves_slot_through_expiry=yes on the dated order row and expiry on or after review. It represents a firm price and delivery with no upfront commitment. The worksheet date must be on or before the earliest possible UTC recording date. Pinned show retains the original comparison, scope and rationale.\",",
    "\"operating_journal\":\"For operating_review, record only a journal_actions id from the declared starting_state: operating:continue, operating:suspend, operating:close or care:restart, care:remain, care:close. Unavailable routes and routes with an upfront cash-floor shortfall are excluded; the other starting state's counterfactual routes cannot be recorded. A lower-ranked available action remains an explicit human choice. The original worksheet, both-state comparison and rationale survive later source changes; date and history pins use the existing journal rules. This admission does not establish intra-period funding or operational authorization.\",",
    "\"executive_examples\":[\"tests/capital/executive_purchase.toml\",\"tests/capital/executive_purchase_potash.toml\",\"tests/capital/executive_tenure.toml\",\"tests/capital/executive_group.toml\",\"tests/capital/executive_rehabilitation.toml\",\"tests/capital/executive_estimates.toml\",\"tests/capital/executive_hedge.toml\",\"tests/capital/executive_care.toml\",\"tests/capital/executive_deck.toml\",\"tests/capital/executive_interruption.toml\",\"tests/capital/executive_permit.toml\"],",
    "\"rehabilitation_funding\":\"Optional cash_headroom_usd in the dated horizon row is constant whole-USD cash available above the paying entity's floor after other commitments. Optional cash_repost_date on a package moves its replacement cash posting to a separate date. Work and separately dated postings reserve cash before same-day receipts, through the inclusive horizon. Rankings require resolved cash timing and sufficient headroom. Credit line and surety are reported separately.\",",
    "\"group_recovery_capacity\":\"Optional shared_incremental_project_capacity on the dated group row is one common whole-unit 100%-project production limit above baseline in the declared commodity, unit and period. Every site's divisible increment consumes it one-for-one. The card reports both the attainable maximum and the minimum capacity and dated allocation required to reach the target. The JSON shared_capacity_plan gives exact rational quantities, any allowance gap and the first intervention date. A site-ceiling gap makes the target infeasible even if the shared allowance increases. The card identifies indispensable sites by recalculating without each site's uplift.\",",
    "\"permit_early_works\":\"Synthetic only. Use decide program with executive_permit.toml. Supply dated permit, permit_status, early_works, schedule and cash rows, plus any pause rows. Calendar days extend by observed pauses. An elapsed clock never supplies main permission. A recorded written grant or valid deeming confirmation still requires scope review at the inclusive change threshold. The card shows the separate early-work terms, immediate cash floor, value if proceeding on time, loss otherwise, and break-even probability where admissible.\",",
    "\"interruption_indemnity\":\"Synthetic only. Use decide program with executive_interruption.toml or executive_interruption_phases.toml. Match insured entity and perimeter across dated interruption, loss and policy rows. Use one loss_rate or loss_phase rows with start_day inclusive and end_day exclusive, covering zero through days_high without gaps or overlaps. Day and USD-per-day bounds are independent. Declare clauses, deductible_then_limit or limit_then_deductible, and none or listed exclusions. Each listed exclusion has a dated source and status applies, does_not_apply or unresolved. JSON retains separate economic and eligible loss, phase contributions, clause calculations, conditional branches and which inputs change the bounds.\",",
    "\"common_price_deck\":{\"decision\":\"common_price_deck\",\"comparison\":[\"element\",\"ownership_basis\",\"repricing_basis (fixed_plan_flat_royalty_pre_tax)\"],\"candidate (exactly two)\":[\"label\",\"investment (production investment manifest path)\",\"alternative\"],\"price (exactly one per period and shared state)\":[\"period\",\"state\",\"usd_per_kg (nonnegative exact decimal or n/d)\"],\"every_table\":[\"source\",\"known_on\"]},",
    "\"investment_schema\":\"fmine.capital-investments.v1\",",
    "\"investment_fields\":[\"schema\",\"model_key\",\"question\",\"currency (USD)\",\"budget\",\"tail_mass\",\"max_tail_loss (optional)\",\"payoff_convention (additive_discounted_incremental_cash)\",\"shared_scenario_basis\",\"additivity_basis\",\"reference_class_basis\"],",
    "\"investment_tables\":{\"candidate\":[\"id\",\"label\",\"investment (source investment manifest path)\",\"alternative (source alternative id)\",\"exclusion_group (optional)\"],\"requires\":[\"candidate\",\"prerequisite\"],\"uu\":[\"id\",\"description\",\"trigger\",\"downside_usd_m\"],\"funding_schedule\":[\"cash_basis\",\"opening_date\",\"settlement_convention (source_period_increment_at_cash_period_close)\",\"cash_rounding (exact_0_0001_usd or nearest_ties_even_0_0001_usd)\"],\"cash_period\":[\"id (source investment period id)\",\"cash_period (inclusive UTC YYYY-MM-DD/YYYY-MM-DD)\",\"minimum_cash\"],\"opening_cash\":[\"state\",\"value\"],\"baseline_cash_flow\":[\"period\",\"state\",\"value\"],\"robustness\":[\"method (wasserstein_1)\",\"radius (nonnegative exact decimal or n/d)\",\"metric_basis\",\"radius_basis\",\"support (declared_shared_scenarios)\",\"distance_unit (dimensionless)\"],\"transport_distance\":[\"from\",\"to\",\"value (nonnegative exact decimal or n/d)\"]},",
    "\"investment_sources\":\"Use decide program <manifest>. Recompute and retain every original investment and physical/commercial source; paths are workspace-relative. At most eight candidates, 64 dependencies, 16 UU rows, 64-KiB manifest and 64-MiB retained source snapshots. Sources must share exact state IDs/weights, the declared shared_scenario_basis, valuation time, period IDs/windows/discount factors, discount basis and cash/rounding convention. Distinct operations may combine only under explicit additivity; candidates sharing a boundary and circuit require one shared exclusion group. Initial capex must fit exact USD minor units and constrains budget without being charged twice. Full same-state candidate returns feed the existing subset/dependency/exclusion/CVaR kernel; standalone winners or risk values are not combined. Source downside limits refuse; declare portfolio tail risk here. No NAV, interactions, financing, equity or staged policy is inferred. Without funding_schedule, liquidity is explicitly not assessed. Optional funding_schedule requires cash_basis, opening_date, settlement_convention=source_period_increment_at_cash_period_close and cash_rounding=exact_0_0001_usd or nearest_ties_even_0_0001_usd, with no default. Opening date must equal the UTC valuation date; opening cash is before initial capital. Supply one cash_period (id, cash_period, minimum_cash) per source investment period, every opening_cash (state, value), and every baseline_cash_flow (period, state, value), including zeroes. Cash periods are contiguous inclusive YYYY-MM-DD/YYYY-MM-DD windows from opening_date. Candidate increments are recomputed from original undiscounted incremental_cash_usd and settled at the matching cash period close, no earlier than the source interval end. Baseline flows exclude those increments and initial capital. Candidate cash rows are forbidden. Each nominal increment is either admitted exactly or rounded once under the explicitly selected nearest-ties-even rule, retaining original rational cash, admitted cash and signed rounding delta in source_cash rows. Opening cash, baseline flows and floors always require exact 0.0001 USD; they are never rounded. No transcription or discounting enters liquidity. Initial capital is paid once at opening; every source state must satisfy opening and period-close floors, even if later receipts repair a breach. Cash shortfalls do not rewrite discounted valuation or CVaR. Complete sources, assumptions, cash ledgers and separate operating supports remain in JSON\",",
    "\"investment_robustness\":\"Optional source-bound Wasserstein-1 stress of the original shared scenario weights. In the investment schema, robustness requires method=wasserstein_1, radius, metric_basis, radius_basis, support=declared_shared_scenarios and distance_unit=dimensionless. Supply every ordered transport_distance pair, including diagonals and both directions. Exact decimal or n/d radius and distances must be nonnegative; the metric requires zero diagonals, positive distinct-state distances, symmetry and the triangle inequality. Up to 64 states and the existing bounded transport work apply within the 64-KiB manifest limit. Complete declarations and investment ancestry remain in the robustness Claim. Nominal winners and already-net source cash outcomes remain unchanged. Separate worst-case mean and expected-regret preferences compare only nominally feasible bundles, with exact primal/dual witnesses. Every explicit portfolio tail-loss cap also receives an exact worst-CVaR certificate and separate robust-tail eligibility and filtered co-winners; equality passes and absent caps are never inferred. Original structural and nominal tail-risk exclusions remain excluded. Every original state must satisfy opening and period-close cash floors even if an adversarial law gives it zero weight; later cash cannot repair an earlier failure. No replacement cash, outside-support outcome, calibrated probability, confidence coverage or lifetime NAV is inferred\",",
    "\"investment_selection_stability_tables\":{\"selection_stability\":[\"method (weighted_multinomial)\",\"seed (quoted unsigned 64-bit integer)\",\"replicates (quoted integer 200..2000)\",\"draws_per_replicate (quoted integer 1..4096)\",\"sampling_basis\",\"support (declared_shared_scenarios)\",\"resampling_unit (complete_joint_state)\"]},",
    "\"investment_selection_stability\":\"Optional conditional sensitivity experiment over the original source scenario law. Each seeded weighted-multinomial draw keeps all candidates, physical/commercial outcomes and periods in one complete joint state. The existing selector reweights already-net discounted cash without charging initial capital again. Every replicate recomputes portfolio mean and each declared tail-loss limit, retaining all exact co-winners, no-winner replicates, runner-ups, selection frequencies and fragility below 4/5. Original budget, dependency, exclusion and every original-state cash-floor failure remain binding even when a state receives zero draws. Nominal choices, undiscounted source cash, source weights and any separately declared Wasserstein results remain unchanged. The full declaration and investment ancestry bind the receipt. Existing limits of 8000000 total draws and 32000000 state-law-alternative work apply before sampling. Draw counts and frequencies are conditional on supplied scenarios; they are not empirical sample sizes, calibrated probabilities of optimality or fitted model uncertainty\",",
    "\"investment_example\":\"tests/capital/production_investments.toml\",",
    "\"modes\":[\"declared_static_capital_comparison\",\"declared_compact_static_capital_comparison\",\"declared_two_stage_capital_comparison\",\"declared_kpi_capital_comparison\"],",
    "\"kpi_example\":\"tests/capital/kpi_constraints.toml\",",
    "\"kpi_tables\":{\"kpi_constraint\":[\"id\",\"metric (gold_aisc, copper_aisc, roce or geo)\",\"basis\",\"reporting_period (inclusive YYYY-MM-DD/YYYY-MM-DD)\",\"aggregation (ratio_of_expected_totals or every_state)\",\"direction (upper or lower)\",\"limit (exact rational)\"],\"kpi_baseline\":[\"constraint\",\"state\",\"numerator (exact rational)\",\"denominator (exact rational)\"],\"kpi_increment\":[\"constraint\",\"candidate\",\"state\",\"numerator (exact rational)\",\"denominator (exact rational)\"]},",
    "\"kpi_constraints\":\"Optional source-bound comparison over static portfolios. Declare a consistent additive numerator/denominator basis and complete baseline/state and increment/candidate/state rows, including explicit zeros. Recompute each entire portfolio before dividing; never average candidate ratios. Gold AISC uses USD/troy ounce of gold, copper AISC USD/lb of copper, ROCE a USD/USD fraction and GEO gold-equivalent ounces on a named conversion basis. GEO has baseline denominator one and zero denominator increments. Every state denominator must be positive. Ratio-of-expected-totals divides weighted totals; every-state uses the worst state for the declared upper or lower threshold. Equality passes. Original structural, cash, share and tail-risk constraints remain binding. The report retains the original static comparison, all KPI values and rejections, every constrained co-winner and exact economic opportunity cost in the original USD or USD/share objective. Per-constraint threshold frontiers hold all other KPI limits fixed. These are finite changes for discrete portfolios, not continuous dual prices. Unsupported combinations with recourse, scenario-weight robustness or selection-stability refuse explicitly. The supplied metric definitions remain declared assumptions; no issuer reconciliation, calibration, safety constraint, revised pay rule or execution authority is inferred\",",
    "\"robustness_tables\":{\"robustness\":[\"method (wasserstein_1)\",\"radius (exact rational)\",\"metric_basis\",\"radius_basis\"],\"transport_distance\":[\"from\",\"to\",\"value (exact rational)\"]},",
    "\"robustness\":\"Optional exact finite-support Wasserstein stress of nominally feasible static bundles and two-stage policies, reported as separate populations. Supply every ordered state-distance pair, zero diagonals and a proper metric; geometry and radius are explicit assumptions. Each complete policy keeps its paid information gate, observation partition, commitments and continuations. Only unconditional shared-state weights vary, with separate adversaries and exact primal/dual certificates for worst-case mean and expected same-state regret. Regret uses the same nominally feasible population. Original cash, contractual and share-count checks remain binding over all states; original nominal primary/secondary tail-loss screens determine the comparison population. Every declared tail-loss cap additionally receives its own exact worst-CVaR certificate and separate robust-tail eligibility and filtered co-winners; equality passes, and no cap is inferred when absent. No new decision may follow hidden-state revelation. Equity models use each state's exact whole-policy NAV per actual share, separately for each capped entity. Nominal selections, branch probabilities and net adaptive value remain unchanged. Up to 64 states; combined work (static subsets + policies)*(2 + 128*declared tail limits)*states^2 <= 2097152. Each tail solve must attain matching primal/dual bounds within 128 transport calls or refuse. May coexist with selection_stability; absent declarations preserve prior outputs\",",
    "\"input\":\"Regular UTF-8 TOML file, at most 4 MiB; actual bytes are SHA-256 bound\",\"selection_stability_tables\":{\"selection_stability\":[\"method (weighted_multinomial)\",\"seed (quoted unsigned 64-bit integer)\",\"replicates (quoted integer 200..2000)\",\"draws_per_replicate (quoted integer 1..4096)\",\"sampling_basis\"]},\"selection_stability\":\"Optional single source-bound declaration for static portfolios and adaptive policies. Weighted multinomial resampling draws with replacement from the original declared scenario law; the draw count is an explicit experiment size, not an inferred effective sample size. Each replicate uses the same state-count vector for every alternative and valuation entity, including the static comparison and adaptive policies. Structural eligibility stays fixed over all original states, so omitting a state never erases cash failures, capital-call obligations or nonpositive shares. Recompute expected value and every primary/secondary tail-loss limit per replicate, retaining all exact co-winners and no-winner replicates. Reports include conditional selection frequencies, fragility below 4/5, runner-ups and ranking changes without inventing a tie-breaking probability. Seed, counts, method and basis bind the source receipt. Explicit combined work bounds apply before sampling. These are conditional frequencies under supplied assumptions, not calibrated probabilities of optimality; omitted declarations retain unavailable status\",",
    "\"fields\":[\"schema\",\"model_key\",\"question\",\"currency\",\"valuation_basis\",\"budget\",\"tail_mass\",\"payoff_convention\",\"reference_class_basis\",\"max_tail_loss (optional)\",\"report (optional, compact)\"],",
    "\"tables\":{\"state\":[\"id\",\"weight\"],\"candidate\":[\"id\",\"label\",\"cost\",\"reference_class_basis\",\"exclusion_group (optional)\"],\"payoff\":[\"candidate\",\"state\",\"value\"],\"requires\":[\"candidate\",\"prerequisite\"],\"uu\":[\"id\",\"description\",\"trigger\",\"downside_usd_m\"],\"funding (optional)\":[\"cash_period\",\"cash_basis\",\"minimum_cash\"],\"available_cash\":[\"state\",\"value\"],\"cash_requirement\":[\"candidate\",\"state\",\"value\"],\"funding_schedule (optional, excludes funding)\":[\"cash_basis\",\"opening_date\"],\"cash_period\":[\"id\",\"cash_period\",\"minimum_cash\"],\"opening_cash\":[\"state\",\"value\"],\"baseline_cash_flow\":[\"period\",\"state\",\"value\"],\"candidate_cash_flow\":[\"period\",\"candidate\",\"state\",\"value\"],\"equity_basis (optional)\":[\"entity\",\"share_class\",\"shares_per_unit\",\"initial_share_units\",\"max_tail_loss_per_share (optional)\"],\"baseline_equity_nav\":[\"state\",\"value\"],\"candidate_share_change\":[\"candidate\",\"state\",\"value\"]},",
    "\"compact\":\"Set top-level report = \\\"compact\\\" on a direct static worksheet for 1 to 20 candidates with one USD or actual-share objective, optional aggregate or dated funding and at most 8388608 subset-state rows including opening and period-end checkpoints. Retains the lowest mask and tie count for each optimum and counts first failures. No journal actions, recourse, entity ledgers, secondary valuations, permits, KPI constraints, robustness or stability diagnostics.\",",
    "\"scope\":\"At most eight candidates for full reports, 256 shared states and 16 cash periods. Every subset is examined. Scheduled funding in full reports requires 2^candidates * states * (periods+1) <= 65536 checkpoints. Entity funding admits at most four entities and 64 transfers. With E entities, P periods, T transfers and D distribution edges, work per state is E*(2*P+1)+T+D*P+P. Optional debt admits one external senior facility per debtor entity. F facilities add F*P ledger rows per state. Optional subscription funding admits at most 64 capital calls and adds one row per declared call per state, including inactive calls. Total entity rows across all subsets and policies must not exceed 65536. Two-stage policies require at least one initial and one recourse candidate, 2..16 cash periods, at most four observation classes and 256 complete policies. Combined static and policy cash work must not exceed 65536\",",
    "\"payoffs\":\"Use additive_net_delta_nav without equity, or additive_equity_nav_with_share_changes with equity_basis. Equity payoffs are total equity NAV changes: buyback cash paid including fees is negative; issuance adds net proceeds. Do not reuse standalone per-share accretion as NAV. Costs and cash constrain funding and are not deducted again\",",
    "\"risk\":\"Exact signed-loss CVaR over the declared tail mass of whole-bundle shared-state outcomes. Equity mode ranks ending NAV per actual share minus baseline NAV per actual share, with exact USD/share quantiles and regret. Use equity_basis.max_tail_loss_per_share; the USD max_tail_loss is forbidden. Total-USD statistics remain separate\",\"equity\":\"Declare one entity and share class, positive initial_share_units and shares_per_unit, baseline NAV for every state, and signed share changes for every candidate/state including zeros. Share quantities, scale and per-share cap require exact quoted n/d strings. Negative changes retire shares, positive changes issue shares. Compute each whole bundle before dividing; preserve NAV/share-change pairing by state. Nonpositive ending shares reject the bundle with undefined ratios. All equity inputs and rejected ledgers remain source-bound; equity can combine with any declared funding model. With entity_funding, equity_basis.entity must equal its objective_entity identifier\",",
    "\"selection\":\"Conditional exact co-winners, rejected bundles, hold-cash, budget slack and the cost of all declared tail-loss limits under the primary objective\",\"entity_valuation_example\":\"tests/capital/entity_valuation.toml\",\"entity_valuation_tables\":{\"entity_valuation\":[\"entity\",\"share_class\",\"valuation_basis\",\"shares_per_unit\",\"initial_share_units\",\"max_tail_loss_per_share (optional)\"],\"entity_baseline_nav\":[\"entity\",\"state\",\"value\"],\"entity_candidate_payoff\":[\"entity\",\"candidate\",\"state\",\"value\"],\"entity_candidate_share_change\":[\"entity\",\"candidate\",\"state\",\"value\"]},\"entity_valuations\":\"Optional one to three additional valuation entities alongside required primary equity_basis. Each entity supplies its own named valuation basis, baseline NAV for every shared state, and net total-NAV plus signed share-unit changes for every candidate/state including zeroes. Entity names must differ from each other and the primary; a valuation perimeter need not be a cash-graph node. NAV is quoted USD decimal; shares, scales and signed caps are exact quoted n/d. The primary entity remains the sole objective. Each entity divides its whole-bundle same-state NAV by its own actual shares before statistics; no sum or blend of overlapping entity values is an objective. Nonpositive ending shares are named entity/share-class/state structural failures. All statistics and regrets use the jointly structurally feasible population, then every declared per-share tail-loss cap binds jointly on the same unconditional weights and tail mass; equality passes. Adaptive policies copy only realized subset/state ledgers and share failures, retain initial NAV/share commitments after abandonment and recompute each entity's whole-policy risk instead of copying a static subset risk flag. All per-entity ledgers, statistics, caps and risk results remain in reports. Full static-plus-policy population times shared states times primary-plus-secondary entities must fit 65536 valuation rows, independently of cash bounds. Each additional entity has its own original-source-bound Claim. NAV is not inferred from cash ownership; cash is not charged to net NAV again, and terminal share changes do not change dated waterfall ownership. No transaction reconciliation or contractual capital-call dilution is inferred\",",
    "\"evidence\":\"Declared assumptions remain Assumed, Internal and uncalibrated; no fitted reference-class adjustment, calibrated selection probability or execution authority\",\"capital_calls_example\":\"tests/capital/capital_calls.toml\",\"capital_call_tables\":{\"entity_capital_calls\":[\"method (pre_money_subscription)\",\"cash_flow_convention (native_excludes_modeled_capital_calls)\"],\"capital_call\":[\"id\",\"entity\",\"period\",\"sequence (quoted integer 1..64)\",\"basis\",\"candidate (optional)\"],\"capital_call_state\":[\"call\",\"state\",\"pre_money_value\",\"required_funding\",\"parent_contribution\",\"external_contribution\"]},\"capital_calls\":\"Optional inside entity_funding. Each call uses a distributing JV's existing modeled parent and supplies every shared state, including zero contributions. Pre-money equity value must be positive; required funding and parent/outside contributions must be nonnegative quoted USD decimals. Explicit sequences are unique within entity/period. With previous parent fraction s, pre-money V and parent/outside funding P/X, new ownership is (s*V+P)/(V+P+X), carried into current and later dividends. Calls settle full parent funding and outside proceeds before debt service and pre-distribution floor checks. Native flows and fixed transfers must exclude modeled call cash. Internal parent payments cancel; outside call funding is a separate group inflow. Contributions are never clipped to affordable cash. An active raise below required_funding produces a call/state structural rejection independently of existing JV cash. Oversubscription is allowed; partial funding and ownership remain visible on rejected paths. Inactive calls retain their declarations, settle zero and leave ownership unchanged. Initial candidates' future calls survive abandonment; recourse candidates cannot activate calls before observation. All call rows, cash components and ownership fractions remain source-bound. Debt and independent primary/secondary valuation limits continue to bind; call ownership never infers NAV or terminal share counts. No actual JV penalty, automatic top-up, rollback or intra-phase liquidity guarantee is inferred\",",
    "\"example\":\"tests/capital/gb30.toml\",\"debt_funding_example\":\"tests/capital/debt_funding.toml\",\"debt_tables\":{\"entity_debt\":[\"cash_flow_convention (native_excludes_modeled_debt)\"],\"debt_facility\":[\"id\",\"entity\",\"basis\",\"cfads_basis\",\"minimum_dscr\",\"sweep_fraction\",\"allow_distributions_without_service (quoted true or false)\"],\"debt_opening_principal\":[\"facility\",\"state\",\"value\"],\"debt_service\":[\"facility\",\"period\",\"state\",\"interest_rate\",\"draw\",\"principal_payment_cap\",\"cfads\"],\"candidate_debt_service\":[\"facility\",\"period\",\"candidate\",\"state\",\"draw\",\"principal_payment_cap\",\"cfads\"]},\"debt\":\"Optional inside entity_funding, with complete opening facility/state, baseline facility/period/state and candidate facility/period/candidate/state rows including zeros. Rates, coverage thresholds and sweep fractions are exact quoted n/d; monetary values are quoted USD decimals. Native cash excludes modeled loan draws, interest, principal and sweeps. CFADS is a separately declared coverage metric, never another receipt. Each full-period rate applies to opening principal plus current draws. Scheduled principal is min(declared payment cap, outstanding principal); full interest and principal leave cash before pre-distribution floor checks even when unaffordable. DSCR is CFADS divided by mandatory service, excluding sweeps; threshold equality passes. Zero service gives no numerical ratio and uses the explicit allow_distributions_without_service flag. Then process all entities child-first: each debtor sweeps min(remaining principal, sweep_fraction*positive cash above floor), including received child dividends, before its own dividend; root entities also sweep. A dividend needs both declared permission and calculated coverage permission. Earlier shortfalls remain binding. Retain every debt ledger and effective gate, with exact cash and principal conservation. No annualization, actual loan terms, waiver, arrears, default remedy or lender priority is inferred. Debt cash does not adjust already-net NAV again\",",
    "\"liquidity\":\"Choose at most one of aggregate funding, funding_schedule or entity_funding. Scheduled periods are contiguous inclusive YYYY-MM-DD/YYYY-MM-DD ranges starting at opening_date. Opening cash is explicit in every state; signed baseline and candidate flows require all period/state and period/candidate/state rows, including zeros. Positive flows are receipts, negative flows expenditures; baseline excludes the selected program. Balances carry forward exactly. The first floor applies at opening and each period floor at its close. Every breach remains a rejection even after later recovery; financing may make a nonempty program feasible when hold fails. No intra-period balances or adaptive recourse are inferred\",\"entity_funding_example\":\"tests/capital/entity_funding.toml\",\"entity_tables\":{\"entity_funding\":[\"cash_basis\",\"opening_date\",\"objective_entity\"],\"entity\":[\"id\",\"label\"],\"entity_period\":[\"id\",\"cash_period\"],\"entity_floor\":[\"entity\",\"period\",\"value\"],\"entity_opening_cash\":[\"entity\",\"state\",\"value\"],\"entity_baseline_cash_flow\":[\"entity\",\"period\",\"state\",\"value\"],\"entity_candidate_cash_flow\":[\"entity\",\"period\",\"candidate\",\"state\",\"value\"],\"entity_transfer\":[\"id\",\"from_entity\",\"to_entity\",\"period\",\"basis\",\"candidate (optional)\"],\"entity_transfer_amount\":[\"transfer\",\"state\",\"value\"],\"entity_distribution\":[\"entity\",\"parent_entity\",\"parent_share\",\"basis\"],\"entity_distribution_gate\":[\"entity\",\"period\",\"state\",\"allowed (quoted true or false)\",\"maximum_distribution\"]},\"entity_liquidity\":\"Keep complete entity cash matrices including zeros. Apply native external flows and fixed transfers, any explicit subscription calls and mandatory debt service, check every entity floor, distribute child-first with any declared debt sweeps, then check closing floors and carry cash. Each distributing entity has one declared parent in an acyclic graph and a quoted initial parent_share n/d in [0,1]. Gross distribution is zero when blocked, otherwise min(cap, positive cash above floor); its current exact parent fraction stays inside the graph and the remainder leaves it. Every distributing entity/period/state needs an explicit permission and cap. Opening and pre-distribution failures remain binding; put a receipt in an earlier period if it must fund later spending. Fixed transfers are not clipped. Contributions outside the modeled subscription method use native partner receipts and internal parent transfers without double counting. Modeled capital calls instead settle their own cash under native_excludes_modeled_capital_calls and change ownership using explicit terms. No actual agreement, automatic top-up, penalty dilution or loan terms are inferred. All ledger rows, including inactive transfers, calls and blocked distributions, remain in reports with exact period conservation\",",
    "\"liquidity_example\":\"tests/capital/liquidity.toml\",\"cash_schedule_example\":\"tests/capital/cash_schedule.toml\",\"equity_example\":\"tests/capital/equity.toml\",\"recourse_example\":\"tests/capital/recourse.toml\",\"recourse_tables\":{\"recourse\":[\"information_candidate\",\"observation_date\",\"information_basis\"],\"candidate_stage\":[\"candidate\",\"stage (initial or recourse)\"],\"state_observation\":[\"state\",\"observation\"]},\"recourse\":\"Optional explicit two-stage mode with funding_schedule or entity_funding. Map every candidate and shared state. The initial information candidate must have positive cost, negative net NAV in every state and negative cumulative native external cash before observation_date, which starts a noninitial cash period. Recourse native cash and activated transfers before observation must be explicitly zero. Each recourse debt draw, principal-cap increment and CFADS increment must also be zero before observation, even if amounts offset. Internal transfers and CFADS alone do not pay for information. Without the gate one common continuation applies; after purchasing it continuations depend only on observation classes. All initial effects and later debt obligations persist, including after abandonment. Budget, prerequisites, exclusions, cash and shares apply on each realized path; CVaR uses the full unconditional policy distribution. The report retains all policies and the static comparison. Net adaptive value is separately the best policy mean minus the best static mean under the same objective/risk rule, with explicit unavailable comparisons; never add it to NAV again\"",
    "}",
);

pub(super) fn execute(model: &Path, root: &Path, brief: bool) -> Envelope {
    let run = || -> Result<Envelope, Refusal> {
        let (text, source) =
            worksheet_input::read_model(&root.join(model), "capital program", MODEL_LOCATOR)?;
        if let Ok(doc) = fmine_registry::toml_subset::parse_subset(&text)
            && let Some(fmine_registry::toml_subset::TomlValue::Str(schema)) =
                doc.top_get("schema").map(|f| &f.value)
        {
            if schema == investment::SCHEMA {
                return investment::execute(&text, &source, root, brief);
            }
            if schema == executive::SCHEMA {
                return executive::worksheet(&doc, &text, &source, root, brief);
            }
        }
        let evaluated = fmine_capital::model::evaluate(&text, source.clone())?;
        let markdown = if brief {
            let report = evaluated.to_brief()?;
            format!(
                "{report}\n\nWorksheet SHA-256 `{}`.\n\n{}\n",
                fmine_core::Digest32(source.artifact_sha256),
                evaluated.no_claim(),
            )
        } else {
            evaluated.to_markdown()
        };
        let mut envelope = comparison_envelope(&evaluated, &source, text.len());
        envelope.rendered_markdown = Some(markdown);
        Ok(envelope)
    };
    run().unwrap_or_else(|refusal| {
        Envelope::refused(
            "decide program",
            refusal,
            vec![NextAction::new(
                "fmine robot-docs",
                "inspect the capital-program model requirements",
            )],
        )
    })
}
