# CONTRACT.md — `fmine-capital`

## 1. Purpose
E-layer Helm capital-program comparison (`BD-229`, `BD-314`). Enumerates declared static subsets, entity cash/debt/capital-call waterfalls, equity NAV/share valuations, KPI constraint frontiers, Wasserstein transport stress, and two-stage adaptive policies using the permitted `fmine-capital -> fmine-decide` edge. The static kernel lives in the crate root; `recourse` composes its state-level results into complete policies; `entity` supplies separately conserved cash ledgers and declared ownership distributions as feasibility constraints.

- **Crate:** `fmine-capital`
- **Layer:** E
- **Subsystem:** Helm
- **LOC budget:** 25,000 planned / 29,000 ceiling
- **Allowed Module Families:** `["model", "compact", "render", "recourse", "permit", "entity", "stability", "robustness", "hindcast"]`

## 2. Inputs
### Mathematical & Domain Formulation

DESIGN (bd-84gk, §23.8). `recourse::deal` compares four mutually exclusive uses of cash on a single
gold project. The caller supplies one assumed, source-bound Claim including an omitted risk. For each
state, full project PV in decision-date USD is
`d × [h × c × (indicated oz + f × inferred oz) × p × net USD/oz − other USD]`.
Here `d` discounts from the common review date, `h` is the retained fraction after haircut, `c` is
indicated conversion, `f` is inferred-to-indicated conversion and `p` is development probability.
Other costs are unavoidable project liabilities at review, outside the net unit value. The sale conveys
proportional economics. The stake and earn-in have no separate control premium, dilution or interim cash.
Price-implied conversion replaces every state's `f` with one unknown and solves the expected PV identity
at the quoted full-equivalent price. Out-of-range answers remain visible. Zero slope gives null.

All states with the same drilling signal share an exercise decision. Conditional incremental PV must
be positive and every state in that group must fund the strike after the fee. Ties lapse. Opening and
review cash room are net of other obligations and treasury floors. Each upfront dollar reduces both
by one. The review strike uses nominal USD for cash and discounted USD for value. Signal value compares
the funded adaptive continuation against the better of universal lapse and affordable universal exercise
after paying the same fee. It is already included in earnings. Expected loss is the weighted negative
part of net returns. The worst return includes the fee even on lapse.

The competitive ceiling for each payment is the greatest nonnegative upfront price that preserves
funding and at least matches the best other funded choice at its submitted terms. For the fee, check
all exercise subsets of up to four signals. Each subset contributes the lower of its funding cap and
its discounted gross gain less the rival value. Null means no competitive price or no upfront purchase
for walking away. Gold screen distances use life years, annual full-project troy ounces and cost rank
headroom as a fraction from cheapest. Equality meets each threshold. The matching weight describes
the declared technical scenarios only. These checks do not classify resources or validate a price deck.

When both exercise and lapse have positive mass, vary the total exercise probability, holding the
conditional mix within each group fixed. The earn-in advantage over each funded rival is linear between
its conditional means. Intersect the nonnegative intervals to find the competitive range at today's
quotes, including ties. All original funding checks continue to apply even at the endpoints. With one
group absent the sensitivity is null. An empty intersection is reported as no competitive weight.

DESIGN (BD-297): `stage_permit` binds a recourse candidate to each main-work application it needs.
`permit` supplies the named authority, dated calendar terms and the exact, inclusive scope-change
threshold. `permit_state` supplies a dated disposition and scope record for every application and
shared state. `permit_pause` adds observed, nonoverlapping half-open pauses for that state.
All evidence must be available by the observation date in its assumed scenario. An elapsed clock
requires recorded confirmation under the stated rule. Written refusal, pending permission and a
scope change at or above the threshold block construction. Missing matrices, duplicate bindings
and inconsistent dates refuse the model. Each candidate must satisfy all of its bound applications.
The static benchmark applies these requirements in every shared state. An adaptive policy applies
them in each realized state and uses one continuation for the entire observation class. Initial
commitments and their effects remain in every path. The assumed cases establish conditional
feasibility for the model and supply no jurisdiction rules or execution authority. The executive
worksheet continues to screen the separate early-work instrument. [Synthetic program](../../tests/capital/staged_permit.toml)

For each subset, spending is the exact sum of declared candidate costs. Joint scenario delta-NAV is the sum
of selected candidates' **net** payoffs at the same named state. Costs constrain spending and are not
deducted from those payoffs again. Prerequisites, exclusive groups and budget limits are applied before risk.
Every binary subset remains visible, including structurally rejected subsets with named rejection reasons.

Optional funding declares an inclusive cash window and separate cash basis, available cash in every shared
state, a nonnegative minimum cash floor, and the complete candidate-by-state matrix of nonnegative cash
requirements (including explicit zeroes). Each subset sums requirements within the same shared state, then
reports remaining cash and slack to the floor. Every negative slack produces a named liquidity shortfall
before risk ranking. Requirements and planned costs are not deducted again from already-net delta-NAV.
Cash results remain visible even for subsets rejected by budget, prerequisites or exclusions. This is
aggregate fundability for the declared window, not a guarantee of every intra-period cash balance or a
staged funding schedule.

Alternatively, a `FundingSchedule` declares state-specific opening cash and complete signed baseline and
candidate cash movements over contiguous inclusive calendar periods. Positive movements are receipts;
negative movements are expenditures. Baseline movements exclude the selected program. At each period,
closing cash equals opening cash plus baseline flow plus the selected candidates' flows in that same state.
The closing balance carries forward exactly. The first period's floor applies at initial opening, and every
period's floor applies at its close. Every negative slack produces a dated structural rejection, including
earlier breaches followed by later recovery. All checkpoint rows remain visible even for rejected subsets.
There is no implicit within-period payment ordering, discounting, credit facility or adaptive recourse.
Aggregate funding and scheduled funding are mutually exclusive; neither changes the already-net NAV input.

DESIGN (BD-229, source-derived cash liquidity): the `additive_discounted_incremental_cash` convention
also admits `FundingSchedule`. In this convention, opening cash is before initial capital: every selected
candidate's `cost` is paid once at the opening checkpoint, before period receipts. That checkpoint retains
cash before payment, the negative capital payment, post-payment cash and slack to the first period's floor.
Subsequent signed flows are nominal undiscounted increments excluding initial capital. Every shared state's
opening and period-end floor binds, including breaches repaired by later receipts. Costs remain charged
only once in the separately supplied discounted valuation; cash admission changes feasibility, never the
net values or joint signed-loss CVaR. Existing NAV schedules retain their declared cash-flow semantics and
canonical encoding. Optional finite-support scenario-weight robustness uses these same already-net cash
values and retains every original state's cash-floor checks. Aggregate/entity funding, equity and
recourse remain unsupported for this cash convention. Known-answer controls in `tests.rs`
cover opening-capital insolvency, exact floor equality, USD 0.0001 period shortfalls, rare-state rejection,
one-time capital payment, preserved valuation/tail risk, and deterministic reordering. These synthetic
controls do not qualify an actual cash forecast or establish intra-period solvency.

DESIGN (BD-314, §23.2): optional `EntityFunding` is a third, mutually exclusive funding mode. Every named
entity has explicit opening cash in each shared state, a floor for every period, and complete external
baseline and candidate cash-flow matrices. Fixed funding transfers have two modeled endpoints, one period,
a complete state-amount vector and an optional activating candidate. Outside partner funding appears in
native cash inputs unless separately declared as modeled capital-call cash below; ownership alone never
implies a partner contribution or a parent top-up.

Each state starts with opening-floor checks. Every period then applies native external flows and all fixed
transfers, checks each entity's pre-distribution floor, processes ownership distributions child first, and
checks closing floors. An earlier failure remains a rejection even if a later distribution repairs it.
Put a dividend in an earlier period when it is intended to fund a subsequent expenditure. No payment order
inside the native-flow/transfer phase is inferred. Fixed transfers debit and credit the same exact amount.

Each distributing entity has one parent, an explicit ownership fraction and distribution basis. The graph
must be acyclic. A complete period/state permission and cap determine the maximum payout: a closed gate
pays zero; an open gate pays the lesser of its cap and positive cash above the current entity floor. Only
the parent's fraction reaches its ledger. The remainder is explicitly paid outside the modeled graph.
Blocked or capped cash remains with its entity. A parent's onward distribution includes child receipts
through deterministic child-first ordering. All amounts and carry balances remain rational, including
sub-minor-unit ownership splits; no cash is rounded through fixed-decimal `Money`.

Without modeled debt or capital calls, every period proves closing cash plus external distributions equals
opening cash plus native external flows. Internal transfers and parent receipts cancel exactly. A conservation failure
refuses the comparison. Source-bound NAV remains attributable to `objective_entity`; cash movements do
not create another NAV gain or deduction. When equity is declared, its entity must equal that objective
entity. The model does not derive another entity's NAV or infer dilution, taxes or actual lending terms.

DESIGN (BD-314, §23.2): optional `EntityCapitalCallFunding` supports the explicitly declared
`pre_money_subscription` method. Its `native_excludes_modeled_capital_calls` convention keeps these
contributions out of native cash and fixed transfers. Each call names a distributing JV, one period,
an optional activating candidate, an explicit sequence, and a basis. Every shared state supplies positive
pre-money equity value `V`, nonnegative required funding `Q`, parent contribution `P` and outside contribution
`X`. With prior parent ownership `s`, the new fraction is `(s*V+P)/(V+P+X)`; the outside fraction is its exact
complement. No JV penalty, subscription price, top-up, actual agreement or terminal NAV is inferred.

Full planned contributions settle even on infeasible paths: the parent pays `P` and the JV receives `P+X`.
They are never clipped to affordable cash. Signed funding surplus `P+X-Q` below zero causes a named
call/state structural rejection independently of cash floors, so existing JV cash cannot mask an unmet
raise. Oversubscription is permitted when explicitly supplied. Partial subscriptions still change ownership
on rejected paths; no rollback, arrears, remedy or default recovery is fabricated. Inactive calls retain
their declared terms, report zero actual funding/surplus and leave ownership unchanged.

Calls follow chronological periods and explicit sequence within each JV/period; identifiers and source row
order do not determine economics. Multiple candidate-triggered alternatives may occupy distinct sequences,
and even an excluded combined subset retains its declared full ledger. Ownership starts at the distribution
edge's initial fraction, carries across calls and periods, and governs the current and later dividends.
All call cash settles after native flows/fixed transfers and before modeled debt service, pre-distribution
floor checks and child-first distributions. Cash is checked after this complete phase, without inferred
intermediate payment ordering. Internal parent contributions cancel; outside call contributions enter the
period conservation equation as a separate external inflow. Call cash, ownership fractions and separately
declared primary/secondary equity NAV/share counts remain distinct quantities.

DESIGN (BD-314, §23.2): optional `EntityDebtFunding` derives debt service, coverage locks and principal
sweeps for one external senior facility per debtor entity. The explicit `native_excludes_modeled_debt`
cash convention separates native receipts/expenditures from modeled draws, interest, principal service
and sweeps. CFADS is a separately declared covenant metric with its own basis; it is never another cash
receipt. Opening principal, baseline debt flows and selected-candidate debt increments require complete
facility/state, facility/period/state and facility/period/candidate/state matrices, including zeroes.

For opening principal `B`, current draw `D`, declared full-period rate `r`, and principal-payment cap `A`,
interest is `(B+D)*r`, scheduled principal is `min(A,B+D)`, and scheduled service is their sum. This is an
explicit draw-before-interest convention; no annual rate, accrual calendar or day-count rule is inferred.
The full scheduled service leaves the debtor's cash even when its balance becomes negative. The ordinary
entity floor checks retain that planned funding failure; service is not reduced to affordable cash and
the calculation does not invent arrears, default remedies or emergency finance.

For positive scheduled service, DSCR is declared baseline plus selected-candidate CFADS divided by that
service. The discretionary sweep is excluded from its denominator. Exact equality with the declared
positive minimum DSCR passes. When service is zero, the ratio is absent and the result explicitly says
`NoServiceDue`; the facility's `allow_distributions_without_service` declaration controls eligibility.
A coverage failure locks an ownership distribution but is not itself a cash-floor or default rejection.
The original distribution permission and cap remain binding alongside the calculated coverage gate.

Timing is explicit. All native flows, fixed transfers, loan draws and mandatory service precede every
entity's pre-distribution floor check. The graph then visits all entities child first, including roots.
Immediately before an entity's own dividend, its facility sweeps
`min(remaining principal, sweep_fraction * max(0,current cash - floor))`. Current child dividends are
therefore included in their parent's sweep base, even when that parent has no outgoing ownership edge.
They cannot erase the earlier mandatory-service/floor failure. Sweeps preserve the cash floor; closing
checks follow the complete graph traversal. Debt after the sweep carries into the next period's interest.

Both conservation equations must be exactly zero: closing principal plus scheduled principal and sweep
minus opening principal and draw; and modeled closing cash plus outside dividends, interest, scheduled
principal and sweeps minus modeled opening cash, native flows and loan draws. Every facility/period row
is retained on every state and rejected path. Loan draws, repayments, coverage and sweeps constrain cash;
they do not add to or deduct from separately supplied already-net objective NAV again.

DESIGN (BD-229, PO-CAP-2): optional `EquityBasis` switches to the explicit
`additive_equity_nav_with_share_changes` convention. Candidate payoffs then represent changes in **total
equity NAV**, including buyback cash paid/fees, net issuance proceeds or already-net project value. They
must not contain a precomputed per-share accretion benefit. For each shared state, baseline NAV `N`, initial
share units `u`, actual shares per unit `s`, and the selected changes `dN` and `du`, the objective is
`(N + dN) / ((u + du) * s) - N / (u * s)` in USD per actual share. Initial units and scale are positive;
NAV and candidate share changes may be signed. Each whole bundle is valued once in each state, preserving
the dependence between NAV and share changes. The ratio of expected NAV to expected shares and the sum of
standalone per-share benefits are not substitutes. Funding remains a separate USD constraint.

Structurally feasible subsets use `fmine-decide::card` for expected value, inverse-CDF P10/P50/P90,
CVaR95 of signed loss `-delta-NAV`, and same-state regret against all structurally feasible subsets. A
configurable exact positive tail mass additionally integrates the lowest-payoff states, including fractional
boundary mass, and negates their mean. An optional signed tail-loss ceiling retains equality. Risk-rejected
subsets retain their numerical outcomes. All expected-value co-winners remain visible before and after risk;
the difference of their maximum means is the expected-value cost of the risk limit.

In equity mode those total-USD statistics remain separate reporting columns. `ExactPerShare` and
`PerShareStats` carry the USD/share objective, quantiles, CVaR95, same-state regret and configurable tail
loss, using `fmine-numerics::risk::exact::ExactDistribution` without rounding through fixed-decimal `Money`.
Co-winners and risk cost use the per-share mean and the optional signed `max_tail_loss_per_share` ceiling;
the legacy USD `max_tail_loss` is forbidden. Each bundle retains baseline/change/ending NAV and normalized
actual shares. Nonpositive ending shares cause a named state-level structural rejection with undefined
ending and delta NAV/share, retaining all state rows. No statistics or ranking are invented for that bundle.

DESIGN (BD-314, §23.2): optional secondary `EntityValuation` Claims evaluate the same selected candidates on
additional entity/share-class denominators. Existing `EquityBasis` remains the sole primary objective.
Each secondary perimeter declares its own valuation basis, complete baseline NAV, candidate/state already-net
NAV changes, candidate/state share changes and optional signed USD/share tail-loss ceiling. It shares the
program model, currency, terminal states, weights and tail mass, but never receives inferred NAV from an
ownership percentage, cash transfer or another entity's valuation. A valuation perimeter need not be a cash
graph node. Terminal share changes do not alter dated cash-waterfall ownership fractions.

Every entity's whole-bundle same-state ending NAV and actual shares are calculated before division. A
nonpositive secondary ending count is a named entity/share-class/state structural rejection, retaining its
undefined ratios. All primary and secondary statistics and hindsight regrets use the common population
satisfying every structural constraint. Each entity then applies its own optional tail ceiling to its complete
unconditional distribution; exceeding any ceiling rejects the choice for risk, while equality passes. All
statistics remain visible for risk-rejected choices. Entity USD/share values are never summed or weighted
together. Unconstrained winners maximize the primary mean before every risk cap; constrained winners maximize
that same mean subject to all caps, so the reported risk cost stays in primary USD/share.

The empty subset has zero spending and payoffs. Any sole structurally feasible subset retains its actual
payoff statistics, with itself as hindsight benchmark and zero regret. A negative loss limit may exclude
hold; no risk-feasible program is an explicit
result with empty constrained winners and no invented opportunity cost. Declared cash below the floor can
reject even the empty subset, while signed financing receipts may make a nonempty subset feasible at later
checkpoints. An initial opening breach rejects every subset because later flows cannot repair it. Comparison
uses `card::evaluate_feasible`; no fictitious hold action enters the statistics or regret benchmark.
If no subset is structurally feasible, both winner sets are empty, statistics
and tail losses are absent, and no risk cost or hindsight baseline is invented. This is distinct from
having structurally feasible choices that all violate the risk limit.

DESIGN (bd-229.4). The static equity brief uses the nominal co-winners and exact primary
per-share objective. For each entity it considers the exact tails of bundles admitted by
structural checks and every other cap. It reports the least looser inclusive cap that admits
a strictly higher primary mean, or the first feasible bundle when none qualifies today.
All co-winners at that cap are reported.

DESIGN (BD-229, §23.1–23.3, G-CAP-D): `recourse::evaluate` adds a separate exact two-stage comparison while
retaining the complete static result. Every candidate has one declared stage; every terminal state has one
declared observation. A policy fixes its initial subset before the observation and chooses one continuation
subset per observed class. If the information candidate is not selected, all states receive the same
unobserved continuation. Thus terminal states sharing an observation cannot receive different decisions.
Existing prerequisite links separately express whether an action requires purchase of the gate.

The information candidate must be initial, have positive planned cost and negative declared net NAV in every
state, and incur negative cumulative cash before the observation in every state. The observation is at the
start of a noninitial scheduled cash period. Recourse candidates have explicit zero cash flows before it.
All initial commitments, NAV/share changes and later contractual cash flows persist in every continuation,
including abandonment. No cash flow, study cost or share effect disappears when the policy changes course.
Initial candidates' later capital calls also persist after abandonment. A recourse candidate cannot
activate a call before observation, including a zero-contribution call with a contractual funding target.

Every realized path must satisfy budget, prerequisites, exclusions, cash floors and positive ending shares.
The union of mutually exclusive branch actions is not a realized portfolio and is not charged as one.
Cash and equity results are reused from the same state's static subset, preserving scenario dependence.
Risk and regret are calculated over the complete unconditional policy distribution, after structural
screening. Neither posterior-mean branch selection nor nodewise tail-risk constraints replace global CVaR.
Secondary entity ledgers follow the same realized subset/state lookup. Their initial NAV and share effects
survive abandonment. State-specific secondary share failures are copied only onto the paths that realize
them. Whole-subset risk flags are never copied: every entity's policy statistics, regret and tail test are
recomputed from the complete realized policy population before constrained winners and adaptive value.

Net adaptive value is the best policy mean minus the best static-subset mean, reported separately before
and after the same risk limit. This is a global comparison that may change the initial commitment; it is
not a same-initial-commitment information value. Study costs are already in those means, and the difference
must never be added to policy NAV again. Every static subset embeds as a constant-continuation policy.
If either comparison population has no admissible winner, the difference is unavailable, not measured
against an invented zero. Per-share objectives retain separate USD/share and total-USD quantities.

DESIGN (bd-u91v): the two-stage brief uses the evaluated policies and static comparison by reference.
It retains every current tie, names the initial commitment and one follow-on action for each observed
class, and shows USD spending and minimum cash slack separately from the selected objective. It reports
the applicable whole-policy risk limits and both outcomes when no feasible policy exists. Permit reviews,
declared stress and conditional resampling reuse the same finished comparison. Full reports retain the
complete rejected population, realized state ledgers and source anchors.

DESIGN (bd-w770): the journal adapter can serialize one evaluated policy through the same renderer as
the complete comparison. The adapter pins the original comparison digest and takes its own clock and
eligibility checks from the CLI journal path. The optimizer's evaluated policy carries the same realized
state outcomes, cash checkpoints and independent equity ledgers in either report.

DESIGN (BD-229, §22.5/§23.9): optional source-bound selection stability draws 200–2,000 multinomial
resamples of the declared shared-state law, using an explicit seed, 1–4,096 draws per replicate and a
sampling basis. This is a conditional sensitivity experiment; neither the draw count nor the frequencies
are an empirical effective sample size, calibrated probability of optimality or model-uncertainty coverage.
The same Philox replicate identity gives identical count vectors to static subsets and adaptive policies.
Original structural eligibility remains fixed over **all** declared states: a zero-count Bad state cannot
waive its cash floor, capital call, share-count failure or other obligation. Each replicate recomputes the
primary mean and every primary/secondary tail-loss constraint. Nominal risk-rejection flags are not reused.
The adapter reuses assessed outcomes; it does not rerun cash, debt, ownership or policy enumeration.

The declared-period cash convention also admits this experiment. The source-investment adapter requires
`support = "declared_shared_scenarios"` and `resampling_unit = "complete_joint_state"` in addition to
the method, seed, replicate count, draws and sampling basis. Every sampled state preserves all projects,
periods and physical/commercial outcomes together. Already-net source returns are reweighted without
charging initial capital again; nominal choices, original weights, source cash and any separately declared
Wasserstein comparison are unchanged. Complete source ancestry and sampling declarations bind the Claim.
The existing 8,000,000-draw and 32,000,000 state/law/alternative work bounds apply before sampling.

Every exact co-winner survives. Each alternative reports risk-feasible and co-winner counts over all
replicates, and a nominal co-winner below frequency 4/5 is flagged fragile. The nominal runner-up retains
every exact tie at the next lower feasible mean. Definite/possible flip frequencies concern selection
outside the nominal co-winner set: respectively no nominal winner survives, or at least one new winner
appears. They are unavailable without a nominal winner. No-feasible replicates remain in the denominator
and have their own count. Candidate inclusion lower/upper bounds require membership in every/any nonempty
co-winner set. Static selection, initial policy commitments and each original state's realized policy are
reported separately; state-specific inclusion is not an occurrence probability. All count vectors and
winners remain in JSON and Markdown, including empty feasible sets.

DESIGN (bd-cp01). `decision_stability()` qualifies only the nominal comparison on the evaluated program.
The JSON `selection_review`, full report and brief use this same check. Missing designs, no nominal
winner, a wholly infeasible resample population and unsupported KPI constraints yield descriptive
reports with `FMINE-REF-201` and a reason. Invalid declarations still refuse at admission. The adaptive
policy and static comparator qualify separately. Both retain every tie and use all replicates as the
denominator. The problem tag binds the exact selection law. The program digest binds original inputs.
Neither this review nor a stability frequency authorizes execution or qualifies an alternative stress law.

Opt-in static Wasserstein comparison (§§22.5, 23.3) retains exactly those complete bundles which pass
the original structural and nominal tail-loss screens, including every secondary entity constraint.
For each eligible bundle, the primary objective vector is the same-state net NAV in USD, declared-period
discounted incremental cash in USD, or exact whole-bundle change in NAV per actual share in USD/share,
according to the admitted payoff convention. The original nominal winner is retained.
The declared complete dimensionless state metric and a single nonnegative radius define a finite-support
Wasserstein-1 ambiguity set. The shared exact transport kernel separately maximizes signed loss and
same-state regret, returning worst-case mean, worst-case expected regret and independent primal/dual
witnesses. Regret is recomputed against the same nominally feasible bundle population; the existing
nominal statistics still use all structurally feasible bundles before risk. Every exact maximin/minimax
co-winner survives. A nonempty population containing only negative survivors keeps signed negative means;
an empty population retains its geometry and excluded identifiers, with empty comparisons and winners.

For source-derived `fmine.capital-investments.v1` portfolios, the adapter requires an explicit
`[[robustness]]` declaration with `method = "wasserstein_1"`, nonnegative exact `radius`, `metric_basis`,
`radius_basis`, `support = "declared_shared_scenarios"` and `distance_unit = "dimensionless"`.
Every ordered pair of original shared states must have one `[[transport_distance]]` row with `from`, `to`
and nonnegative exact `value`, including zero diagonals. Distinct-state distances must be positive,
symmetric and satisfy the triangle inequality. The source adapter accepts exact decimals or `n/d` values
and retains the declaration, complete geometry and investment ancestry in the robustness Claim.
No cash is transcribed, discounted again or replaced by an adversarial outcome. Source outcomes remain
the original jointly derived cash values; only their weights are stressed. These comparisons retain the
existing 64-state and bounded-work limits and do not infer lifetime NAV or scenarios outside that support.

DESIGN (BD-229): each explicitly declared primary or secondary entity tail-loss limit additionally receives
its own exact worst-CVaR assessment over the same ambiguity set. The upper-tail mass remains the original
policy's, and a cap retains USD or its entity's actual USD/share denominator. The nominally feasible population
and existing mean/regret rankings are retained; separate robust-tail feasible/excluded lists and filtered
maximin-mean/minimax-regret co-winners require every declared cap to hold. Regret keeps the original
nominally feasible population as its benchmark. Nominal exclusions cannot become robust-feasible because the
nominal law belongs to the ambiguity set. Exact equality to a cap passes, signed gains are not clamped, and
no surviving choice produces empty robust-tail winners without an invented fallback. No cap is inferred
when none was declared. Every tail result includes a feasible stressed law/tail submass and a matching global
transport/threshold upper bound, independently rechecked by the numerical owner.

This diagnostic changes only state weights. Original cash, contractual,
share-count and structural obligations remain binding across all original states, including states which
receive zero adversarial mass. Each criterion has its own adversary. No confidence level, fitted radius,
unseen regime or adaptive policy is inferred. Bootstrap selection stability may coexist: both consume
already assessed outcome vectors, and transport is not repeated within bootstrap resamples.

## 3. Outputs
### Authority, Epistemics & Representation

DESIGN (BD-229, §23.6): `robustness::kpi::evaluate` admits one source-bound KPI `Design` beside an
immutable evaluated static program. Its complete named state and candidate component matrices describe
already-reconciled additive economic definitions: gold AISC (USD/troy oz Au), copper AISC (USD/lb Cu),
ROCE (USD/USD fraction), or GEO production (GEO ounces). No safety or arbitrary hard constraint can be
declared as a priced metric. Each constraint supplies its own basis, inclusive calendar period, upper or
lower inclusive limit, and explicit `ratio_of_expected_totals` or `every_state` aggregation.

Every bundle sums its baseline and selected numerator/denominator increments before division. Expected
aggregation divides the weighted total numerator by the weighted total denominator, never averaging
candidate ratios or state ratios. `every_state` uses the maximum ratio for an upper bound and the minimum
for a lower bound. GEO denominators must be exactly one with explicitly zero candidate increments. Every
original structurally and nominally risk-feasible bundle must have positive denominators in every state;
an undefined ratio refuses the complete KPI comparison instead of silently dropping that alternative.
Already excluded bundles retain all component rows and an unavailable ratio where necessary.

The result retains the original comparison, all bundle KPI assessments and rejections, all economic
co-winners before and after KPI limits, and the exact primary-objective opportunity cost. Funding, debt,
capital calls, share validity and all primary/secondary nominal tail-risk limits remain binding. Equity
models retain the exact USD per actual share objective; other models use USD. If no bundle survives,
winners are empty and the objective/opportunity cost is unavailable, not measured against a fictional zero.

Each KPI also receives a complete finite threshold frontier, ordered from tighter to looser limits, with
every other KPI fixed. It contains every attainable threshold and the declared limit, feasible counts,
all exact economic co-winners and the opportunity cost relative to the original eligible maximum. Exact
ties cost zero when any original winner remains. These are finite portfolio differences, not LP duals,
derivatives, causal estimates or a single hidden score. Each frontier uses the same original finite
population, so loosening a metric never resurrects a structurally or risk-rejected bundle.

DESIGN (bd-229.3). The meeting brief reads these evaluated frontiers. It reports the first looser
limit with a strictly higher objective when a current solution exists and the first feasible limit
when it does not. Co-winners, unavailable values, exact USD or USD/share and the comparison digest
come from the complete report.

`model::evaluate` accepts `kpi_constraint`, `kpi_baseline` and `kpi_increment` tables in the existing capital
worksheet and returns `EvaluatedModel::Kpi`. The constraint's `reporting_period` is an inclusive date range,
distinct from cash-row `period` identifiers; its output `period` retains that range. Components and limits are quoted exact signed `n/d`
fractions. Missing/duplicate/unknown state or candidate rows refuse; zero increments must be supplied.
`model::parse` continues to return a plain static `ProgramInputs` and refuses KPI tables rather than
discarding them. This slice refuses combinations with recourse, bootstrap selection stability or
Wasserstein declarations; those models need their own explicitly constrained reevaluation.

The public result is `fmine.capital-kpi.v1`, with immutable design, original program, summary and Claim
accessors plus JSON/Markdown renderers. The digest binds the original program digest, complete KPI Claim
metadata, all components, every assessment and frontier. Evidence, sources, parents, confidentiality,
UU terms and calibration-failure flags are retained. No metric is automatically reconciled or approved
by an issuer. The implementation admits at most eight constraints and 1,048,576 component additions;
arithmetic overflow refuses. `tests/capital/kpi_constraints.toml` is synthetic and prices a declared AISC
cap at 20 USD; exact cap equality restores the higher-value growth choice. Unit tests separately cover
ratio aggregation, joint constraints, equality/ties, empty feasible sets, risk/cash exclusions, USD/share,
source binding, malformed declarations, denominator refusals and scale invariance.

All imported values remain Assumed, Internal, Estimated and parametrically uncertain. A complete input
snapshot includes separate policy, shared-weight and candidate Claims, including every losing candidate,
plus the complete aggregate funding or scheduled funding Claim when declared. Funding values, cash
basis/window, opening date, period dates/floors, signed flow matrices, source anchors and full
metadata participate in the same parent, uncertainty and receipt binding.
An equity Claim similarly binds the entity, share class, unit scale, initial count, complete baseline-NAV
and candidate/state share-change matrices, per-share risk limit, valuation/payoff conventions and metadata,
including every never-selectable candidate. The selected scope statement is part of the same digest.
The output meets evidence, epistemic and knowledge states, joins confidentiality, and retains all input
parents, source locators and consistent UU definitions. Generic Claim metadata omitted from its standard
identity (UU exact bits, computed colours, support, representation, supersession and current flags) is bound
into the program digest together with all typed values and constraints. The unanchored derived output never
acquires a stronger validated regime. Every authority flag remains false.
The two-stage result additionally binds the complete information Claim, candidate stages, observation
partition/date/basis and the full static result. Its source assumptions remain uncalibrated; the model does
not infer signal accuracy, information rights, approval or a calendar of economic NAV realization.
Entity funding adds its complete graph, matrices, fixed-transfer activation, ownership, gate and cap Claim
to the same evidence and digest binding. Losing candidates and closed distribution gates remain bound.
Optional debt inputs remain inside that same entity Claim: every facility, cash/CFADS basis, opening
principal, rate, draw, payment cap, CFADS increment, coverage threshold, sweep fraction and explicit
zero-service permission is bound, including terms for losing candidates. Debt-specific scope text is
selected only when debt is declared; models without debt retain their existing receipts and report bytes.
Capital-call method, cash convention, sequence, activation, basis and complete state terms bind into that
same entity Claim, including inactive calls and losing candidates. Optional cash components and call arrays
are omitted when calls are absent, preserving legacy report bytes and scope text.
Each secondary valuation has its own Claim binding its complete equity declaration and candidate NAV matrix,
including never-selectable candidates and the entity's loss ceiling. Its original source hash, row anchors,
UU definitions and evidence metadata enter the same complete result binding. Secondary entities and rows are
canonicalized by identifier. When no secondary valuation is declared, all legacy tags, scopes and reports
remain unchanged.

## 4. Invariants
### Domain structures and admission invariants

- `ProgramPolicy`, `CapitalCandidate`, `ProgramFunding`, `FundingSchedule`, `ProgramInputs`: typed monetary
  declarations wrapped in Claims; funding is optional and explicit. A schedule uses `CashPeriod`,
  `StateCashFlow` and `CandidateCashFlow`; assessments retain `CashScheduleCheckpoint` rows and minimum slack.
- `stability::{SelectionStabilityDesign, SelectionStabilitySummary}`: shared decision-robustness types;
  `ProgramInputs.selection_stability` is an optional Claim. One `[[selection_stability]]` row requires
  quoted `method = "weighted_multinomial"`, `seed`, `replicates`, `draws_per_replicate` and `sampling_basis`.
  Seed is an unsigned 64-bit integer; counts use the bounds above. The original source, declaration,
  model key and UU anchors bind the Claim and output. Unknown, duplicate or malformed fields refuse.
  Before tagging/enumeration, the combined static-plus-policy population × states × declared valuation
  laws × replicates must not exceed 32,000,000; the sampler independently caps total draws at 8,000,000.
  `summary.selection_frequency` holds the analysis when declared, with status
  `conditional_weighted_bootstrap`. Models without a design retain a null frequency and a descriptive review.
- `EquityBasis`, `CandidateShareChange`, `ExactPerShare`, `PerShareStats`, `EquityState`, `EquityAssessment`:
  optional source-bound equity inputs and exact per-share outcomes, distinct from total-USD quantities.
- `entity::valuation::{EntityValuation, CandidateNavChange, EntityValuationAssessment}`:
  `ProgramInputs.entity_valuations` holds zero to three secondary valuation Claims alongside required primary
  equity. Secondary entity names are distinct from each other and the primary entity. Each assessment retains
  the named entity/share class, complete `EquityAssessment`, exact per-share statistics, tail loss, cap and
  risk result. Optional report arrays are omitted when empty. With secondary valuations, the complete static
  plus policy population times shared states times primary-plus-secondary entities must not exceed 65,536
  valuation-state rows. This independent bound and all matrix bounds precede canonical tagging/enumeration;
  existing cash-work limits continue to apply separately.
- `entity::{EntityFunding, Entity, EntityPeriod, EntityFloor, EntityOpeningCash, EntityStateCashFlow,
  EntityCandidateCashFlow, EntityTransfer, EntityDistribution, EntityDistributionGate}`: the complete
  entity funding declaration in `ProgramInputs.entity_funding`. `EntityFundingAssessment` contains a
  state-indexed ledger, exact minimum slack, all fixed transfers, distributions and conservation rows.
  `EntityCashPhase` distinguishes opening, pre-distribution and closing checks. Every rejected choice
  retains the full assessment. Optional entity JSON keys are omitted for legacy models.
  At most four entities, sixteen periods and sixty-four transfers are admitted. With `E` entities,
  `P` periods, `T` transfers and `D` distributing entities, work per state is
  `E*(2P+1) + T + D*P + P`. All subsets times states times this work must fit 65,536 ledger rows.
  For recourse the bound covers static subsets plus complete policies. These bounds precede canonical
  admission/enumeration; output is never pruned to fit them.
- `entity::debt::{EntityDebtFunding, DebtFacility, DebtOpeningPrincipal, DebtBaselineFlow,
  DebtCandidateFlow}`: optional declared external senior debt, with at most one facility per entity and
  four facilities total. Full-period rates and minimum DSCR are exact ratios; CFADS may be signed;
  draws, principal and payment caps are nonnegative, and sweep fractions lie in `[0,1]`.
  `DebtServiceResult` retains the full principal/service/coverage/sweep calculation.
  `DebtCoverageStatus` distinguishes covered, below minimum and no service due, with no fabricated ratio.
  `DebtCashFlows` supplies optional checkpoint and conservation components; `DebtDistributionGate`
  preserves the declared permission beside the calculated effective gate. `EntityFundingState.debt`
  retains every facility/period result in canonical period/facility order. Debt adds `facilities*periods`
  rows per state to the same 65,536 total-work bound before canonical tagging or enumeration.
- `entity::capital_call::{EntityCapitalCallFunding, CapitalCall, CapitalCallState}`: optional pre-money
  subscription declarations. Each call requires a distributing entity and its existing modeled parent,
  a known period, optional known candidate, explicit basis and a sequence in `1..=64` unique within its
  entity/period. At most 64 calls are admitted, each with all shared states. `CapitalCallResult` retains
  declared and actual contributions, active status, funding surplus, prior/ending ownership and its exact
  conservation residual. `CapitalCallCashFlows` separates internal parent receipts/payments from outside
  contributions on checkpoints and period conservation. Every declared call adds one row per state to
  the existing combined static/policy work bound before canonical tagging or enumeration.
- `evaluate(&ProgramInputs) -> Result<EvaluatedProgram, Refusal>`: exact exhaustive comparison, bounded to
  1–8 candidates and 1–256 shared states (at most 256 subsets). Schedules admit 1–16 periods and at most
  65,536 checkpoints across all subsets: `2^candidates × states × (periods + 1)`. Bounds apply before schedule
  canonical serialization and enumeration. Oversized work refuses; no state, period or subset is truncated.
- DESIGN (bd-oul0). `compact::evaluate` or top-level `report = "compact"` in a direct static worksheet
  streams 1–20 candidates on up to 256 shared states. The bound is 8,388,608 subset-state rows, multiplied
  by periods plus one for a dated schedule. Aggregate or scheduled cash and a single total-USD or actual-share
  objective retain the same semantics. Each rejected subset counts once, in budget, prerequisite, exclusion,
  funding, share-count and signed-tail-limit order. The result binds all inputs and the first failing mask per
  reason. It retains the best mean before and after the limit and the minimum attainable loss CVaR. Missing
  extrema are null. Bit zero selects the first candidate by ascending ID. Each extremum reports its lowest
  mask, state outcomes, tie count and complete tied set. Bit i of `tied_offsets_lsb0_hex` selects mask + i,
  starting at the low bit of the first byte. The caller must identify overlapping interests in exclusion
  groups. No inference of duplicate economics, recourse, permits, secondary valuations, entity funding,
  robustness, stability, KPI constraints or journal actions is supplied by the compact comparison.
- `EvaluatedProgram::{inputs, summary, claim, digest, no_claim, to_json, to_markdown}`: immutable input/result access
  and source-complete reports. Monetary output is rational major USD, without implicit rounding.
  Without a schedule or equity declaration, no new optional JSON keys are inserted and the existing scope
  text and receipts remain unchanged. Scheduled and equity models bind their explicit scope into the receipt.
  Equity JSON labels the objective and all total-USD versus USD/share statistics; Markdown shows all equity
  inputs and every bundle/state ledger, including undefined ratios and rejected bundles.
- `recourse::{RecourseInputs, RecourseBasis, DecisionStage, CandidateStage, StateObservation}`: a source-bound
  information declaration plus the existing `ProgramInputs`. Static public types and receipt paths remain
  unchanged. `recourse::evaluate(&RecourseInputs)` returns `EvaluatedRecourseProgram`, with immutable inputs,
  static comparator, policy summary, Claim, digest, JSON and Markdown.
- `recourse::{PolicyBranch, PolicyState, PolicyRejection, PolicyChoice, RecourseSummary}`: distinct policy
  outputs retain initial choices/spending, each observation's probability and continuation, every state's
  selected candidates/spending/slack/NAV, all cash/equity rows, structural reasons, global risk and co-winners.
  No public scalar subset selection or cost is repurposed as a union or expectation across branches.
  At most four observation classes and 256 policies are admitted. With `f` initial candidates, `r` recourse
  candidates and `k` classes, policy count is `2^(f-1) * (2^r + 2^(r*k))`. The combined static and policy
  checkpoint count `(2^(f+r) + policies) * states * (periods + 1)` must not exceed 65,536. Bounds precede
  canonical tagging/enumeration; rejected policies are retained, never pruned to satisfy work limits.
  Entity-funded policies reuse the entire same-state entity ledger of each realized subset. Recourse native
  flows and candidate-triggered transfers must be zero before observation. The information gate must incur
  negative net native external cash across the entities in every state before observation; an internal
  transfer alone does not buy information. Initial obligations remain in every realized entity path.
  Debt-funded recourse additionally requires every pre-observation candidate debt draw, scheduled-principal
  cap increment and CFADS increment to be individually zero. Offsetting increments cannot hide an early
  decision. The catalog copies the selected subset's same-state debt ledger, retaining future obligations
  from initial commitments even after abandonment.
- `model::parse(text, SourceAnchor)`: verifies SHA-256 against actual bytes, then reads the strict
  static-only `fmine.capital-program.v1` TOML subset; staged tables refuse. Top-level strings are `schema`,
  `model_key`, `question`, `currency`,
  `valuation_basis`, `budget`, `tail_mass`, `payoff_convention`, `reference_class_basis`, with optional
  `max_tail_loss`. Candidate rows require `id`, `label`, `cost`, `reference_class_basis` and optionally
  `exclusion_group`; separate `requires` rows name candidate/prerequisite pairs. State rows name id/weight;
  payoff rows name candidate/state/value; UU rows name id/description/trigger/downside_usd_m.
  Optional `[[funding]]` requires `cash_period`, `cash_basis`, `minimum_cash`; `[[available_cash]]` requires
  `state`, `value`; `[[cash_requirement]]` requires `candidate`, `state`, `value`. At most one funding
  declaration is allowed. `cash_period` is an ordered valid `YYYY-MM-DD/YYYY-MM-DD` range, without an
  inferred calendar. Cash amounts and their basis apply to that window independently of NAV valuation.
  Instead, `[[funding_schedule]]` requires `cash_basis`, `opening_date`; `[[cash_period]]` requires `id`,
  `cash_period`, `minimum_cash`; `[[opening_cash]]` requires `state`, `value`; `[[baseline_cash_flow]]` requires
  `period`, `state`, `value`; `[[candidate_cash_flow]]` requires `period`, `candidate`, `state`, `value`.
  Every opening state, period/state baseline and period/candidate/state flow is explicit, including zeros.
  Periods start at `opening_date` and continue without date gaps or overlaps. Rows may be supplied in any
  order; canonical ordering follows chronological period, then candidate and state identifiers.
  Alternatively, `[[entity_funding]]` requires `cash_basis`, `opening_date`, `objective_entity`.
  `[[entity]]` requires `id`, `label`; `[[entity_period]]` requires `id`, `cash_period`;
  `[[entity_floor]]` requires `entity`, `period`, `value`; `[[entity_opening_cash]]` requires `entity`,
  `state`, `value`; `[[entity_baseline_cash_flow]]` requires `entity`, `period`, `state`, `value`;
  `[[entity_candidate_cash_flow]]` requires `entity`, `period`, `candidate`, `state`, `value`.
  `[[entity_transfer]]` requires `id`, `from_entity`, `to_entity`, `period`, `basis`, with optional
  activating `candidate`; `[[entity_transfer_amount]]` requires `transfer`, `state`, `value` for every
  transfer/state. `[[entity_distribution]]` requires `entity`, `parent_entity`, `parent_share`, `basis`;
  the ownership share is an exact quoted `n/d` in `[0,1]`. `[[entity_distribution_gate]]` requires
  `entity`, `period`, `state`, quoted `allowed = "true" | "false"`, `maximum_distribution` for every
  distributing entity/period/state. All entity cash matrices include explicit zeros. The three funding
  declarations are mutually exclusive. The separate entity Claim retains the original source hash,
  line anchors and UU metadata; unknown, duplicate and orphan entity rows refuse. Matrix/output bounds
  are checked before canonical tagging, and finalization invokes the same typed core admission rules.
  Optional `[[entity_debt]]` requires `cash_flow_convention = "native_excludes_modeled_debt"` within entity
  funding. `[[debt_facility]]` requires `id`, `entity`, `basis`, `cfads_basis`, `minimum_dscr`,
  `sweep_fraction`, `allow_distributions_without_service`; the ratios are quoted `n/d` and the last field
  is exactly quoted `"true"` or `"false"`. `[[debt_opening_principal]]` requires `facility`, `state`,
  `value`; `[[debt_service]]` requires `facility`, `period`, `state`, `interest_rate`, `draw`,
  `principal_payment_cap`, `cfads`; `[[candidate_debt_service]]` requires `facility`, `period`,
  `candidate`, `state`, `draw`, `principal_payment_cap`, `cfads`. All matrices are complete, including
  explicit zeroes. Debt rows require both entity/debt declarations and retain their original line anchors
  in the existing entity Claim; unknown, duplicate, orphan and malformed rows refuse.
  Optional `[[entity_capital_calls]]` requires `method = "pre_money_subscription"` and
  `cash_flow_convention = "native_excludes_modeled_capital_calls"`. `[[capital_call]]` requires `id`,
  `entity`, `period`, `sequence`, `basis`, with optional activating `candidate`. The sequence is a quoted
  integer in `1..=64`, unique within an entity/period. `[[capital_call_state]]` requires `call`, `state`,
  `pre_money_value`, `required_funding`, `parent_contribution`, `external_contribution`; monetary values
  are quoted USD decimals. Every call/state is explicit. All three tables require entity funding, retain
  their original source/line anchors in its Claim, and pass the same typed admission and work bounds.
  Optional `[[equity_basis]]` requires `entity`, `share_class`, `shares_per_unit`, `initial_share_units` and
  accepts `max_tail_loss_per_share`. `[[baseline_equity_nav]]` requires `state`, `value` for every state;
  `[[candidate_share_change]]` requires `candidate`, `state`, `value` for every candidate/state pair,
  including zeroes. Share units, their scale and the per-share limit use exact signed quoted `n/d` strings;
  a decimal or bare integer is not accepted. Baseline NAV uses the existing monetary input format.
  Money uses quoted major USD decimals with at most four fractional digits, weights and tail mass exact
  positive `n/d`. The parser bounds text to 4 MiB, rows to 45,056 and UU terms to 64. Core admission and
  parsing bound identifiers to 128 bytes and descriptions, bases, source paths and locators to 4096 bytes,
  preventing one large identifier from expanding into every enumerated subset's state statistics.
  Optional secondary `[[entity_valuation]]` requires `entity`, `share_class`, `valuation_basis`,
  `shares_per_unit`, `initial_share_units`, with optional `max_tail_loss_per_share`. Its independently named
  valuation basis accompanies the shared model/currency. `[[entity_baseline_nav]]` requires `entity`,
  `state`, `value`; `[[entity_candidate_payoff]]` and `[[entity_candidate_share_change]]` each require
  `entity`, `candidate`, `state`, `value`. NAV values use quoted USD decimals; share quantities and caps use
  exact quoted signed ratios. Every matrix entry is explicit, including zeroes. Primary equity is required;
  unknown, duplicate, foreign, orphan or incomplete secondary inputs refuse. Each entity's Claim retains
  only its own original valuation row anchors plus shared metadata/UU anchors and the complete file hash.
- `model::evaluate(text, SourceAnchor) -> Result<EvaluatedModel, Refusal>`: source-bound static or two-stage
  dispatch with `mode`, `no_claim`, `to_json` and `to_markdown` accessors. The same strict schema accepts
  one optional `[[recourse]]` with `information_candidate`, `observation_date`, `information_basis`;
  complete `[[candidate_stage]]` rows with `candidate`, `stage` (`initial` or `recourse`); and complete
  `[[state_observation]]` rows with `state`, `observation`. The information declaration becomes a separate
  Assumed Claim with its original line anchors and UU. Parsing checks the original complete source bytes,
  without stripping staged tables or manufacturing another file hash. Unknown, duplicate and orphan rows
  refuse. Static models retain their existing report bytes. Staged output uses `fmine.capital-recourse.v1`.

Program inputs may additionally carry
`robustness: Option<Claim<robustness::RobustnessDesign>>`, reusing the source-bound decision geometry
type and its canonical design serializer. The corresponding optional summary retains objective units,
canonical state IDs and nominal weights, structural and nominal-risk exclusion IDs, every eligible bundle,
nominal/maximin/minimax co-winners and both complete transport certificates. Each certificate retains radius,
transport cost, adversarial destination weights, every positive arc, dual multiplier/potentials/value and gap.
The source design is admitted as a Claim and contributes all parents, anchors, epistemics, confidentiality,
UU and non-hashed metadata to the capital result. Both JSON and Markdown disclose the nominal-feasible
regret population, every declared limit's nominal/worst tail loss, exact witness and pass/fail result,
and separate robust-tail feasible sets and co-winners. `stressed_tail_loss_feasibility_certified` is true
when at least one limit is declared and all applicable checks completed; absent limits remain explicit.
The staged comparison additionally scopes
its rows to complete policies, as described in §8. Absent stress preserves prior report bytes
and digest binding; no new optional key is emitted.

The existing capital model schema accepts one `[[robustness]]` row with quoted fields
`method = "wasserstein_1"`, `radius = "n/d"`, `metric_basis` and `radius_basis`.
Every ordered state pair, including every diagonal, has a `[[transport_distance]]` row with
`from`, `to` and `value = "n/d"`. Radius and distances are exact nonnegative fractions.
Unknown/duplicate declarations, orphan distances, incomplete or foreign pairs, nonzero diagonals,
nonpositive off-diagonal costs, asymmetry and triangle violations refuse. Exact source bytes and all
geometry locators remain bound. The existing CLI capital-program command reaches this path unchanged.

## 5. Refusals

Every candidate is admitted before enumeration, including candidates that cannot be selected. Missing or
duplicate states, incomplete payoffs, foreign references, prerequisite cycles, duplicate prerequisites,
currency/basis mismatch, negative costs/budgets, nonpositive or non-unit-sum weights, and invalid tail mass
refuse. Funding additionally refuses partial/duplicate/foreign state matrices, negative cash amounts,
currency mismatch, invalid or reversed cash dates, absent bases, and orphan cash rows without a complete
funding declaration. Even never-selectable candidates require their complete explicit cash requirements.
Scheduled funding additionally refuses missing/duplicate/foreign period rows, incomplete signed flow
matrices, negative opening cash/floors, invalid dates, gaps/overlaps, and conflicts with aggregate funding.
Every candidate's cash flows remain required even when another constraint prevents its selection.
Equity additionally refuses missing/duplicate/foreign matrix entries, nonpositive initial shares or unit
scale, incompatible currency/model/valuation metadata, absent entity/share class, an incompatible payoff
convention, a legacy total-USD risk ceiling, and orphan equity rows without a complete declaration.
Secondary valuations also refuse absent primary equity, repeated primary/secondary entity names, absent
perimeter valuation bases, incomplete candidate NAV matrices, incompatible model/currency metadata, and
population limits exceeded by the combined static and policy results. Every secondary Claim must pass the
same source, freshness, uncertainty and evidence admission as the primary inputs.
Entity funding refuses incomplete/duplicate/foreign matrices, missing or mismatched objective entities,
invalid periods and currencies, negative opening balances/floors/transfer amounts/distribution caps,
unknown/self/cyclic distribution edges, ownership outside [0,1], absent transfer/distribution bases,
unknown activation candidates and gates without a distribution rule. It excludes both legacy funding modes.
Debt additionally refuses an unrecognized cash convention, more than one facility per debtor entity,
incomplete/duplicate/foreign facility matrices, negative opening principal/draws/payment caps/rates,
nonpositive coverage thresholds, sweep fractions outside `[0,1]`, currency mismatch or absent loan/CFADS
bases. Recourse debt draws, principal caps and CFADS increments must each be zero before observation.
Capital calls additionally refuse unknown methods/cash conventions, empty or oversized call populations,
unknown distributors/periods/candidates, repeated call ids or entity/period sequences, missing or repeated
states, nonpositive pre-money value, negative funding/contributions, currency mismatch and absent bases.
Declared calls activated by a recourse candidate must occur at or after the observation boundary.
Recourse additionally refuses incomplete/duplicate/foreign stage and observation mappings, an unknown or
noninitial information candidate, a missing paid gate, absent or mistimed cash schedules, pre-observation
recourse cash flows, and initial prerequisites that depend on a later decision. It admits at least one
initial and one recourse candidate. Information metadata must agree with the program's model/currency/basis.
Stale, altered, unobservable, uncited, unsupported, calibration-failed or unbudgeted Claims refuse.
Conflicting UU definitions refuse. Exact arithmetic overflow returns `FMINE-REF-207`; no alternative is
dropped to obtain a plausible result. Input/source errors use the existing refusal catalog, including
`FMINE-REF-505` for source SHA mismatch and `FMINE-REF-507` for altered typed Claims.

- Static stress admits at most 64 original states and 2,097,152 objective/state-pair evaluations
  (`(2 + 128 * declared_tail_limits) * all_declared_subsets * state_count^2`), counting rejected subsets in the bound before hashing
  or enumeration. The existing eight-candidate bound remains. Metric validation has its independently
  bounded cubic check; no partial or truncated stress population is returned.
- Recourse stress counts both complete static and policy populations against that same bound. A static
  bundle ranking never substitutes for a separately assessed policy ranking or full-policy tail-risk test.

## 6. Determinism class
Every module declares `//! Determinism: Exact` (exact rational arithmetic and keyed Philox resampling), checked by `xtask check-det`. No IO, spawning, or time APIs occur in this crate (`L-3`).

## 7. Evidence class of outputs
All imported values remain `Assumed` / `Internal` / `Estimated` and parametrically uncertain. Outputs meet evidence, epistemic, and knowledge states, join confidentiality, retain all input parents/sources/UU definitions, and never promote calibration or authority flags (`INV-002`, `NL-1`, `NL-2`, `NL-4` refuses `calibration_failed` with `FMINE-REF-205`).

## 8. Validity domain
Invalid input and arithmetic overflow refuse the complete comparison (`FMINE-REF-207`, `FMINE-REF-505`, `FMINE-REF-507`, `FMINE-REF-205`). Structural and risk infeasibility are positive report states. Up to 8 candidates (static exhaustive `2^n`), 64 original states, 8 KPI constraints, and bounded work caps (`2,097,152` transport evaluations; `1,048,576` KPI additions). Depends only on `fmine-core`, `fmine-units`, `fmine-time`, `fmine-evidence`, `fmine-claim`, `fmine-registry`, `fmine-numerics`, `fmine-decide`.

## 9. Oracles
### Independent Python Fraction oracles and GB-30 known answers

DESIGN (bd-g5nh). The total-USD static brief renders the evaluated program and computes the first
worksheet-representable nominal tail-loss limit admitting a strictly better expected-value package.
When the current limit admits no package, the first feasible limit is reported instead. The scan
excludes budget, prerequisite, exclusivity and funding failures. Tail losses between monetary minor
units round upward to an admissible cap, and every co-winner at that cap is retained. The brief also
reports the engine's declared scenario-weight stress and resampling results when present.

Direct GB-30 known answers use the plan's explicitly illustrative, displayed inputs: A+D mean $241.18M
and risk cost $130.82M before adding streamed E, without treating rounded plan prose as an exact oracle.
Tests also cover fractional tail mass, dependence, exact boundaries, prerequisite and exclusion constraints,
do-nothing, infeasible risk, metadata and source identity, input permutation and overflow. Funding tests cover
shared-state demand dependence, cost overruns changing the selected subset, exact cash-floor boundaries,
preexisting cash shortfalls rejecting do-nothing, complete matrices, independent cash basis, unchanged legacy
economics, losing-candidate requirements and complete funding metadata binding.
Schedule tests cover early shortfalls versus aggregate solvency, carry, financing with hold rejected,
singleton and multiple negative-NAV survivors, exact minor-unit equality, changing floors, shared-state
dependence, chronology, complete matrices, source/metadata binding, overflow and combined work limits.
An independent Python Fraction oracle checks 44 legacy, scheduled and equity models through the actual binary;
JSON/Markdown integration checks retain every bundle's timeline/equity ledger and library/binary byte parity.
Equity known answers cover buyback accretion, issuance dilution, shared-state pairing, fractional tail mass,
share-unit invariance, nonpositive ending counts, negative singleton survivors, source identity and overflow.
Secondary valuation known answers cover a parent gain masking carve-out share dilution, simultaneous primary
and multiple-secondary caps, exact cap equality, fractional tail mass, share-unit invariance, and common
structural hindsight populations. The funded two-stage example chooses a fair Good-only deal under the
carve-out cap: Parent mean 2/5 USD/share, carve-out mean 89/220 and both tail losses 1/10. The aggressive
Good-only policy retains Parent mean 7/10 but carve-out tail loss 31/15, so its separate cap rejects it.
Regressions retain initial secondary NAV/share effects after abandonment and admit a Good-only continuation
despite a secondary share failure on its unrealized Bad path. Matrix, source, losing-input, metadata,
canonical-order, overflow and complete static/recourse work-bound checks accompany these known answers.
An independent Python Fraction oracle checks twelve secondary-valuation scenarios through the actual binary,
including global versus observation-conditional tail risk, coarse information, multiple entity caps and
composition with debt-funded policies. It derives each denominator from declared inputs, reconstructs every
static and adaptive path, and compares full ledgers, statistics, rejections and winners. Three CLI integrations
check JSON/Markdown parity and the original source bytes of `tests/capital/entity_valuation.toml`; that example
retains eight portfolios, twenty policies and Parent closing cash of 30/20 under the joint entity limits.
Recourse known answers cover paid study/build/abandon decisions, indistinguishable observations, sunk costs,
global rather than branchwise tail limits, path-specific prerequisites and exclusions, adaptive-only funding,
and equity issuance chosen by USD/share rather than total NAV. State-specific cash and share-count failures
remain on the paths that realize them. Admission, exact work limits, input permutation, losing-input and
metadata binding, and unavailable static comparisons have direct regressions.
An independent Python Fraction policy oracle exercises 15 two-stage scenarios through the actual binary,
including deferred initial obligations after abandonment. It computes every realized path directly from
the inputs and compares both the complete policy population and the static population. Integration tests
also check library/binary JSON and Markdown parity and execute the checked-in source-bound example.
The complete `tests/capital/equity.toml` example selects issuance plus project at exactly 1/2 USD per share;
its rejected standalone issuance loses 1/3 USD per share and its buyback adds 2/9 USD per share.
The complete `tests/capital/cash_schedule.toml` example selects bridge plus plant at USD 62.4M expected net delta-NAV.
The complete `tests/capital/recourse.toml` example buys the study, then issues shares and builds only after
Good, abandoning after Bad. Its exact mean is 19/120 USD/share with USD 120 total expected NAV change;
closing cash is USD 80 and USD 20 respectively. The best feasible fixed program is hold.
Entity known answers cover trapped cash reversing the selected investment, explicit partner/capital-call
shortfalls, caps and blocked distributions carried into later periods, exact one-third ownership cash,
multilevel child-first payouts and retained pre-distribution failures. The three-period policy pays for a
study, receives a conditional JV distribution, then builds only after Good: mean NAV 45, tail loss 5 and
adaptive value 45, with parent cash 30/20. Direct guards cover matrix completeness, cycles, units, source and
losing-input identity, permutation, overflow, pre-observation transfers and combined ledger-row bounds.
Capital-call known answers cover a parent top-up from 3/5 to 4/5, outside-only dilution to 3/10,
current and later dividends, exact ownership carry, explicit sequence versus source order, and inactive
terms retained beside zero settlement. Independent required-raise failures remain visible despite surplus
JV cash; full parent payments remain visible despite a floor breach and subsequent dividend recovery.
The two-stage regression keeps an initial later call after abandonment and excludes an unrealized state's
call shortfall from a feasible policy. Invalid terms/matrices/sequences, altered Claims and calls activated
by future decisions before observation refuse.
An independent Python Fraction oracle checks twelve subscription scenarios through the actual binary,
including exact sub-minor-unit ownership, ordered repeated calls, old versus new dividend rights,
oversubscription, nested entity calls, debt coverage/sweeps and the complete rejected population. It
reconstructs all static and adaptive call/cash/debt ledgers and compares exact statistics and winners.
The checked-in synthetic `tests/capital/capital_calls.toml` pays a study and its later USD 10 subscription
on both paths, then constructs only after Good. Parent ownership ends at 13/21 after Good and 7/11 after
Bad abandonment, with cash of 180/110. Mean and net adaptive value are 9/20 USD/share, tail loss 1/20.
Three integration tests verify the oracle, complete library/binary JSON/Markdown parity and original
example source bytes. No actual issuer subscription or dilution agreement is claimed.
Debt known answers cover exact principal carry and falling interest after sweeps, coverage equality and
locked-cash carry, mandatory-service shortfalls, draw-before-interest and independent CFADS, final payoff
caps, explicit zero-service permissions, and nested intermediary/root sweeps of child receipts. The
two-period loan starts at 100: interest is 10 then 7, sweeps are 10 then 23/2, final principal is 77/2,
and Parent cash is 329/10. A coverage lock reverses the selected investment despite surplus group cash.
Static and adaptive comparisons retain full same-state debt paths; initial future principal/CFADS effects
persist after abandonment. Direct guards cover source/losing-input identity, all matrix fields, early
recourse debt effects, exact overflow and debt-inclusive static/combined output bounds.
An independent Python Fraction entity oracle checks 11 scenarios through the actual binary. It derives
native balances and fixed transfers directly from declared inputs and recursively solves each ownership
waterfall, comparing every checkpoint, transfer, distribution, conservation row, rejection and complete
static/policy statistic. CLI integrations compare full JSON and Markdown with the library and verify the
checked-in `tests/capital/entity_funding.toml` example's original source hash. That example combines the
three-period policy with 100 Parent shares: mean/adaptive value 9/20 USD/share and tail loss 1/20 USD/share.
The independent Python Fraction debt oracle derives principal/service recurrences and recursively solves
child receipts, sweeps and distributions from the inputs. It compares every debt field, checkpoint,
coverage gate, principal/cash residual, structural rejection and static/adaptive statistic. The complete
`tests/capital/debt_funding.toml` example observes Good/Bad, pays JV service, sweeps 50/0 and distributes
30/0 to Parent. The selected policy builds only after Good and retains initial final principal obligations
in both states: mean/adaptive value 9/20 USD/share, tail loss 1/20 USD/share, Parent cash 30/20, debt 29/79.
Library/binary integrations retain identical JSON/Markdown and the example's unchanged complete source bytes.
DESIGN: `capital_stability_oracle.py` independently recomputes every reported resample with Python Fraction
over declared inputs, including ties, changed risk eligibility, zero-count structural failures, secondary
constraints, per-share objectives and adaptive capital-call policies. It checks alternative and candidate
frequency bounds, all winners, shared static/adaptive count vectors, replay and source ordering. The
complete synthetic `selection_stability.toml` has expansion mean 4 and tail loss 5 versus steady mean 3;
with five draws, expansion wins exactly when Bad appears at most once. Source-bound parser and actual
CLI/library JSON/Markdown parity tests accompany the independent oracle.
This bounded slice does not claim full GATE-CAP-01/03/04 scale or historical evidence. Selection stability
is explicit and optional; no gate claiming its presence on every capital card is closed here.

The static stress slice has independent two-state exhaustive transport controls, exact primal/dual witness
checks, radius-zero and saturation cases, distinct mean/regret winners, ties, post-risk regret recomputation,
whole-bundle NAV/share, source binding, permutation invariance, empty and negative-survivor populations,
work-limit refusal and bootstrap coexistence tests. It does not close BD-229, claim an empirical stress
radius, provide robust-CVaR feasibility or establish a production-scale portfolio gate.

DESIGN (BD-229, §§22.5, 23.3): the same declared transport geometry now also evaluates the complete
two-stage policy population. `RecourseSummary.robustness` uses `RobustnessScope::AdaptivePolicies`,
with `policies` and `policy_id` in JSON; the retained independent static report keeps its original scope,
row names and bytes. Each policy's utility is its complete unconditional same-state payoff, including
initial commitments, paid information, cash/debt/capital-call constraints and actual-share denominators.
The original observation partition and continuation decisions stay fixed as weights move; no stress
law reveals a hidden state, chooses a new continuation or rewrites nominal branch probabilities.
Regret is recomputed against the nominally feasible policy population. Structural and nominal tail-loss
exclusions remain explicit, including secondary entity limits; no rejected policy contributes a
hindsight payoff. Each criterion retains a separate exact primal/dual certificate. Static and policy
stress rankings are separate comparisons, not a new adaptive-value difference. Every explicitly declared
tail cap is separately certified on the complete unconditional policy, including its paid information cost,
same-state continuation and each entity's realized share denominator. No observation-conditional cap
replaces this full-policy limit, and stress does not re-optimize the continuation.

The existing `[[robustness]]` and complete `[[transport_distance]]` rows are accepted with an explicit
`[[recourse]]` declaration through `fmine decide program`. The shared 2,097,152 transport work cap counts
`(2 + 128 * declared tail limits) * (static subsets + policies) * states^2` before claim admission or
enumeration (128 is the exact tail solver's maximum transport calls per cap), in addition to
the existing cash, valuation and bootstrap bounds. Geometry and information Claims, every original
source and the scoped certificates participate in the resulting receipt. Omitting robustness preserves
the previous staged outputs and identity. Neither nominal outcomes nor bootstrap experiments change.

Direct tests use a constructed USD 10 study, good-state construction payoff 100, bad-state payoff -60,
equal state weights and unit distance. Good-build/bad-abandon yields net utilities [90,-10], mean 40,
and, at radius 1/4, worst mean 15 and worst expected regret 15/2. At radius 1/2, maximin prefers hold
while minimax expected regret retains the adaptive policy. Independent eighth-grid transport vertices
and full primal/dual witnesses cover all eligible policies. Grouped observations, risk and cash failures,
exact NAV/share, combined work limits, source mutation and bootstrap coexistence have regressions.
Tail regressions include a nominally acceptable risky bundle whose worst-half signed loss changes from
-4 to +12 at radius 1/4, an empty robust-feasible population, negative caps and exact equality, and separate
primary/secondary actual-share limits. A paid Good-build/Bad-abandon policy with original payoffs [90,-10]
has nominal worst-three-quarters loss -70/3 and stressed loss 10, rejecting the policy under a zero cap while
retaining its nominal mean and adaptive value. These are synthetic declared models, not calibrated risks.
The existing Python Fraction policy oracle supplies six independent scenarios at four radii through
the real CLI; an additional integration check compares complete library/binary JSON and Markdown.

### Foundation dependencies

No new external dependencies. Reuses the exact units/rational arithmetic, strict registry TOML parser,
evidence Claim types, `fmine-decide::card` total-USD statistics and the bounded exact weighted-distribution
kernel in `fmine-numerics::risk::exact` for per-share statistics. No IO, spawning or time APIs occur in this crate.

### Discounted investment portfolios

DESIGN (BD-225/229): the static kernel also admits the explicit
`additive_discounted_incremental_cash` convention with valuation basis
`declared_periods_discounted_incremental_cash`. These are source-derived bounded-window
cash returns, never full project NAV. Initial capital is already deducted from each
candidate's return and independently constrains budget without a second charge. All subsets,
dependencies, exclusions, same-state regret and joint signed-loss CVaR use the existing exact
owner. Explicit `FundingSchedule` pays initial capital once from opening cash and applies
nominal operating flows at declared checkpoints. This convention still refuses aggregate/entity
funding, equity/entity valuation and staged recourse. Explicit conditional joint-state selection stability
and finite-support Wasserstein weight stress use the same net cash vectors and preserve original-state
cash-floor obligations.
Existing NAV modes retain their original input and rendering bytes. The CLI's
`fmine.capital-investments.v1` adapter admits complete retained investment sources under
explicit common-scenario and additivity assumptions; it refuses overlapping operating supports
without shared exclusion. Optional source-bound schedules derive nominal candidate cash from
original undiscounted investment increments with explicitly selected exact or nearest-ties-even
0.0001-USD settlement. Every original rational, settled amount and rounding delta remains in the
source receipt. The adapter requires declared settlement windows for every source period and
retains every source state. Opening
cash and complete baseline flows remain separately declared assumptions; future receipts never
fund initial capital and later surplus never erases an earlier cash-floor breach.
Direct known-answer control:
`declared_cash_portfolios_keep_joint_risk_without_recharging_spending_or_claiming_nav`.

## 10. Known gaps
Static declared net-NAV comparison with optional aggregate or dated-checkpoint funding and exact equity NAV
per-share optimization, entity-specific cash/ownership distributions, and bounded two-stage policies with
purchased declared information. No additional
decision stages, undeclared project interactions, inferred observation likelihoods, price/fiscal model,
reference-class fitting, inferred JV dilution penalties or loan agreements,
blended or simultaneous optimization objectives, portfolio safety, calibrated probabilities or
physical authorization is supplied. Reference-class bases must be explicitly declared, including an honest
unadjusted basis; the system does not apply an unnamed adjustment. Conditional selection frequency requires
the explicit bootstrap declaration; absent declarations remain unavailable. Conditional static and adaptive-policy
Wasserstein comparisons and stressed declared-tail feasibility require the explicit geometry and radius
declaration. Dynamic adversarial recourse and empirical model-uncertainty calibration are not supplied.
The GB-30 known-answer tests cover BD-229's declared example. Production-scale gates
(`GATE-CAP-01`, `GATE-CAP-03`, `GATE-CAP-04`) remain open.

## 11. Public API
- `evaluate`, `ProgramPolicy`, `CapitalCandidate`, `ProgramFunding`, `FundingSchedule`, `ProgramInputs`
- `model::{parse, evaluate, EvaluatedModel}`
- `recourse::{evaluate, RecourseSummary}`
- `entity` (cash, ownership, debt, capital-call waterfalls)
- `stability::{SelectionStabilityDesign, SelectionStabilitySummary}`
- `robustness::{kpi::evaluate, RobustnessScope}` and `render` JSON/Markdown formatters.
- `hindcast` (`BD-230`, BitwisePortable) compares H7a (static NPV/IRR hurdle) and H7d (expected value
  with liquidity and tail-loss limits). Build an `ApprovalSnapshot` with `realized_outcome: ()`,
  call `freeze_approval`, and retain its digest before collecting the outcome. `FrozenApproval::score`
  reuses the two selections when supplied with a `RealizedApprovalOutcome`. The combined
  `evaluate_hindcast_suite` follows the same calculation. The approval day must match its UTC cut.
  The end of the outcome's physical support must match its stated UTC day, fall strictly after the
  cut and occur by the outcome's declared availability. This admits cumulative outcomes spanning
  the approval. An outcome already resolved at the cut cannot qualify through a later release.
  `BTHA` v1 binds the approval date, dated evidence identifiers and metadata, consulted anchor
  marks, policy and scenario inputs, and both selections. `BTHO` v1 binds the supplied outcome
  separately. `BTH1` v2 binds
  both digests and the resulting scores. Tests cover independent input revisions, exact known
  answers, canonical order and date contradictions. The caller supplies the association between
  each outcome and approval. Payoffs for unchosen actions are counterfactual inputs.
  Ledger registration, audited approval-time inputs and `GATE-CAP-04` remain open.

## 12. Proof obligations
- `PO-CAP-2`: equity valuation uses the selected bundle's same-state total NAV and actual shares; changing share-unit scale with compensating counts leaves every per-share result unchanged.
- Exhaustive output contains exactly `2^n` subsets; joint risk uses the shared scenario index; scheduled cash carries within each same-state trajectory; native entity cash and debt principal conserve exactly; static feasible set embeds in the adaptive policy set (nonnegative adaptive value); Wasserstein transport certificates satisfy exact primal/dual conservation with zero gap.
- `NL-4` / `NL-8`: `calibration_failed` inputs refuse with `FMINE-REF-205` (`robustness::kpi::tests::metadata_and_sources_bind_the_result_without_promoting_evidence`).

For a journaled approval, `FrozenApproval::score_observed_action` compares the chosen action's supplied net ΔNAV per share with its frozen expected ΔNAV per share. The action identity must match, physical resolution must follow the latest possible journal write and approval cut, and at least one evidence ID is required. Optional observed capex (including zero) and schedule slip enter the outcome digest. The observed-only score supplies no cross-action regret.

`hindcast::ancestry::freeze_with_ancestry` validates the approval policy, every scenario, every evidence root, and their transitive parents against the approval-time availability cut and ledger anchor. Each root must agree with the direct evidence timestamps. The resulting action pin includes the original approval and a canonical digest over the checked roots, edges, node timing, and any supplied physical observation stamps. Unused nodes, missing parents, cycles, and mismatched root metadata refuse. This checks the submitted history; independent historical authentication and completeness require source evidence.
