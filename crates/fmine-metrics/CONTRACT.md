# CONTRACT.md — `fmine-metrics`

## 1. Purpose
The public-lane metric kernels. Each one takes supplied numbers and computes a mining metric or a check on one:
- AISC and AIC per ounce under a definition read from `registries/metrics.toml` (`definitions`), and as an exact cost receipt over declared Claims or a strict cost worksheet (`definitions::claims`, `definitions::worksheet`, BD-061);
- exact production GEO under two to sixty-four named price decks, from declared Claims or a strict worksheet, and a two-deck comparison from agreed registered filing readings (`definitions::geo`, BD-062, GB-27);
- exact definition-bound capital return from dated financial Claims, declared worksheets or agreed
  registered filing transcriptions (`definitions::capital_return`, BD-061, plan §21.6); explicit earnings
  treatment, capital-employed basis, ownership and annualization are retained in every result;
- conditional immediate one-period cash margins from the complete shared plant production population,
  with explicit payable-metal, price, cost and royalty assumptions, fed directly to the existing decision
  evaluator (`valuation`, BD-061/225, plan §§9.5, 21.6, 23.4);
  `valuation::comparison` admits two to sixteen complete alternatives under a separately source-bound
  common scenario/support declaration and recomputes one joint DecisionCard, retaining every original
  valuation and its source ancestry. Identical state IDs, exact probabilities, commercial bridge,
  rounding rule and unrounded do-nothing cash are required; all physical/commercial support dimensions
  must match. The bounded manifest parser is pure and retains the original submitted bytes. No portfolio
  combination, causal identification or physical feasibility is inferred. Conditional synthetic known
  answers and refusal controls live in `valuation/comparison/tests.rs`; actual command checks live in
  `fmine-cli/tests/production_comparison.rs`;
  DESIGN (BD-225): an optional source-bound `[[downside_limit]]` declares `floor_usd` and
  `max_breach_probability` as exact decimal or rational strings. The floor must fit Money exactly at
  0.0001 USD; no threshold rounding is permitted. The existing decision owner screens complete rounded
  cash-margin populations for payoff strictly below that floor, with an inclusive probability cap.
  Every original alternative and the unconstrained ranking remain visible alongside eligible co-winners
  and the expected-value cost of the limit. An empty eligible set has no fallback. The risk Claim retains
  manifest SHA-256 and field locators, and limit/model/currency/basis changes bind receipt identity or
  refuse. No safety constraint or calibrated risk estimate is supplied. Manifests without a limit
  preserve their original canonical bytes and behavior;
  DESIGN (BD-225/227): comparison manifests optionally declare `information_option`, `signal` and
  `likelihood` tables under `information_basis = "before_action_same_payoffs_explicit_delay_cost"`.
  The shared decision-model parser admits exact nonnegative Money costs, integer delay days and complete
  conditional signal distributions; the actual source state population is checked by `card::evaluate`.
  Source-bound option Claims inherit every original input's evidence, confidentiality, UU and ancestry.
  The existing finite evaluator owns EVSI, signal choices, net policy risk and downside screening.
  Tests occur before one action and leave the source action payoffs unchanged by explicit assumption;
  delay days do not infer a physical or financial adjustment. Unreachable signals remain visible,
  losing tests remain in the receipt, and malformed or incomplete likelihoods refuse the whole result.
  JSON and Markdown retain costs, likelihoods, posteriors, policy outcomes and all exact ties. Without
  information rows, original declaration identities and output behavior remain unchanged. Synthetic
  controls are in `valuation/comparison/tests.rs` and `fmine-cli/tests/production_comparison.rs`;
- DESIGN (BD-225/229): `valuation::investment` derives mutually exclusive investment comparisons
  from complete, already evaluated operating cash receipts over explicitly declared periods. Initial
  capex is charged once; each period's unrounded same-state operating cash minus its do-nothing cash
  is multiplied by the explicit discount factor. The existing decision evaluator compares the final
  incremental cash distributions with zero-increment do-nothing. It does not infer a project lifetime,
  terminal value or NAV. `fmine decide investment --manifest` exposes the calculation, retaining all
  physical/commercial worksheets, source hashes, exact components and original receipt ancestry;
- complete source-bound annual peer comparisons with exact competition-rank ranges and explicit comparative claims (`comparison`, BD-355);
- cut-off grades: the reference rows of `registries/published_cutoffs.toml` recomputed from their registered tokens (`cutoff`), and cut-offs bound to the readings of one registered technical report (`cutoff::source`, BD-274);
- an AISC accounting waterfall, as a legacy float LMDI and as a typed exact kernel with an additive fallback (`lmdi`, `lmdi::waterfall`);
- the production and AISC a year still needs to meet guidance, and whether the site's own history reaches it (`guidance`, `guidance::quarters`);
- an optimistic production ceiling from stated feed, grade and recovery (`capacity`);
- a grade-normalised recovery comparison (`recovery`);
- the declared arithmetic identities of a PDF table, including gold/copper sold-unit cost rates and roll-forwards, over agreed readings, and reserve-replacement ratios bound to a cited definition (`roll_forward`, `roll_forward::assess_with_metrics`);
- reserve replacement over a complete declared annual window, on attributable gold or GEO (`reserve_replacement`, BD-063);
- a quarter derived from cumulative disclosures (Q2 = H1 − Q1, Q3 = 9M − H1, Q4 = FY − 9M) and checked against a draft's displayed figure (`roll_forward::quarter`, BD-345.S4);
- H1, nine months and FY as sums of complete quarters, and full-mine amounts scaled by explicit ownership, carried as Claims (`public_derivation`, BD-345.S4);
- gold and copper cost-per-sold-unit enclosures from independently printed cost and sales amounts, with source-parent Claims retained (`public_derivation`, BD-345.S4);
- a source-bound projection of an issuer's declared reserve rows, with their filing vintages and quoted price decks, and an exact check of gold, copper and GEO reserve rows against their quoted prices (`reserves`, `reserves::geo`, BD-335, BD-070);
- whether the reporters of one asset agree on the gold or copper it produced or sold, or on its sustaining, project and total capital, on one 100% basis (`mirror`, `mirror::capex`);
- at the crate root: an AISC consolidation check, GEO under a price deck, reserve replacement and a float cut-off solver.

- an exact, source-bound cost and sold-volume bridge between explicitly selected gold or copper PDF cost-rate identities (roll_forward::cost_bridge).

The results are descriptive arithmetic. None identifies an operational cause, forecasts, or proves physical feasibility. The crate does no I/O at run time.

- **Crate:** `fmine-metrics`
- **Layer:** E
- **Subsystem:** Bullion
- **LOC budget:** 35,000 planned / 35,000 ceiling
- **Allowed Module Families:** `["lmdi", "cutoff", "definitions", "guidance", "capacity", "recovery", "reserve_replacement", "reserves", "roll_forward", "mirror", "public_derivation", "consolidation", "comparison", "valuation"]`

## 2. Inputs

- DESIGN (BD-061, plan §21.6): `definitions::capital_return::evaluate` admits exactly one definition
  Claim, one earnings Claim, and the one or two capital observations required by that definition.
  Issuer, subject, calendar reporting window, ownership, operating perimeter, accounting basis,
  currency and monetary scale must match. The definition names pre-tax or after-tax earnings and
  the included adjustment treatment, the capital-employed definition, and opening, closing,
  opening/closing arithmetic mean or reported-average capital. Opening capital is dated at the
  preceding reporting close; closing capital at the target close. A reported average and earnings
  cover the complete target period. Annualization is absent or a separately named positive multiplier;
  it is never inferred from period length. An explicit issuer exclusion refuses with its reason.

  Amounts are exact rationals with an explicit nonnegative rounding step. Zero denotes exact declared
  values; a positive step gives the closed half-step source-rounding box. Source transcriptions derive
  the step from the printed decimal, never from a caller override. Negative earnings remain signed.
  The selected capital base's entire enclosure must be positive. A positive opening/closing mean may
  contain a nonpositive endpoint; endpoints are retained unchanged and no absolute-value correction
  occurs. The declared definition determines this conditional calculation, not a performance verdict.

  `capital_return::worksheet::evaluate` binds at most one MiB of `fmine.capital-return-worksheet.v1`
  bytes, with strict field/role validation and Assumed/Internal input Claims. `capital_return::source::bind`
  interprets agreed point readings from one registered financial filing, with a separately cited
  definition, matching units, FACT publication evidence and at least two distinct agreeing readers.
  Document-byte authentication and evidence-cut selection belong to the existing public loader and
  CLI. The pure binder does no I/O and does not establish that its supplied bytes were read. Source
  exclusions are retained after token/document checks, including for agreed ranges; ordinary ranges
  cannot replace required point operands. The transcription loader does not accept dash/n/a as values.

- DESIGN (BD-225/229): `valuation::investment::evaluate` admits a source-bound
  `Claim<InvestmentSpec>` and one `PeriodValuation` for every investment/period pair. The strict
  `fmine.production-investment.v1` manifest declares USD, valuation time, a common physical/commercial
  scope, shared scenario meaning across alternatives and time, an explicit discount basis, and
  `cashflow_basis = "incremental_operating_cash_excludes_initial_capex"`. Each alternative has its
  own nonnegative initial capex at valuation time. Each period has a positive-duration half-open
  physical interval and positive exact discount multiplier. Multipliers above one are accepted as
  explicit assumptions; no interest rate or annualization convention is inferred. Periods cannot
  overlap or precede valuation time. Gaps and cash outside the declared periods are not valued.

  One through eight investments and one through sixteen periods are supported, with at most 65,536
  total bundle/state rows and a 64-KiB manifest. Every bundle must match its alternative id and period
  support. All periods share the complete named state population, exact probabilities and commercial
  bridge. Same-period do-nothing cash must agree across investments before rounding; it may differ
  between periods. The declaration requires its own positive named UU exposure and trigger. Inputs
  retain Assumed/Internal status and inherited uncertainty. Incompatible UU definitions refuse.

  Source resolution belongs to the caller: `Manifest::evaluate` requires receipts loaded from every
  declared `Manifest::sources` bundle under the caller's workspace root. The pure metrics API checks
  the supplied receipts and their semantic support; it does not resolve paths or prove that they came
  from the manifest's named files. The CLI performs those exact reads before evaluation and retains
  their original bytes and anchors. Relative manifest paths and absolute anchors are not guessed or
  matched by suffix. Retaining a manifest through the pure API does not itself prove source resolution.

  The kernel uses the original unrounded cash margins and baseline cash, never their earlier Money
  rounding. It sums discounted increments, subtracts initial capex exactly once and rounds only the
  final investment value to 0.0001 USD under explicit ties-to-even conversion, retaining the exact
  result and rounding delta. Zero incremental do-nothing remains available when every investment
  loses money. The immutable receipt retains all original valuations, period components, outcome
  paths and the existing card's means, quantiles, signed-loss CVaR95, regrets and exact ties. Its
  digest binds complete declaration metadata, source receipts and final comparison. All arithmetic
  overflow, missing bundles, changed state weights and incompatible supports refuse the whole request.

  An optional single `[[downside_limit]]` declares an exactly representable `floor_usd` and an exact
  `max_breach_probability` in [0,1]. The source-bound screen applies to final rounded discounted
  incremental value after initial capex, over complete scenario paths. Strictly below the floor is a
  breach; floor equality passes, and probability-cap equality passes. The existing decision engine
  retains every alternative, unconstrained winners, eligible co-winners and the expected-value cost of
  the limit. No eligible choice yields no fallback, including when do-nothing breaches a positive floor.
  With declared information options, the same screen checks each displayed expected-value-optimal
  signal policy over realized state/signal paths, including test and delay costs. It does not optimize
  a different constrained policy, test interim liquidity or bound loss severity.
  Absent limits preserve existing declaration bytes and identities. The known-answer and actual-binary
  tests cover a nominal winner rejected for capital-loss probability, boundary equality, final rounding,
  empty eligibility, unchanged legacy identity, malformed limits and retained source anchors.

  DESIGN (BD-225/227/229): optional information rows use the shared `card::model` parser and require
  `information_basis = "before_action_same_payoffs_explicit_delay_cost"`. Each test precedes initial
  commitment, with an explicit complete signal likelihood matrix over the original shared states.
  One signal chooses one entire investment path, never a different investment in each period.
  Nonnegative Money test and delay costs are already on the declared valuation-time basis and are
  subtracted exactly once; they are not discounted again. Delay days remain visible, and unchanged
  source cash flows, physical windows and discount factors after the delay are explicit assumptions.
  Option Claims inherit complete source evidence, confidentiality, UU and ancestry. Missing likelihoods,
  foreign states, ambiguous timing, wrong currency and source/value mismatches refuse. Without options,
  the original declaration encoding and behavior are unchanged. The retained Markdown and JSON expose
  exact EVSI, net VOI, posteriors, unreachable signals, policy choices and realized tail losses.

  `tests/decisions/investment_testwork.toml` adds a perfect test to the two-period example: gross
  expected value 10,078.80 USD, EVSI 3,486.40 USD, test cost 100 USD, delay cost 25 USD, net value
  9,953.80 USD and net VOI 3,361.40 USD. Independent noisy-signal controls retain 1/8 probability of
  loss and a worst-tail loss of 8,701 USD; uninformative tests have zero EVSI, and choosing do-nothing
  still pays the costs. `fmine-cli/tests/investment.rs` checks the real binary and retained sources.
  The `capital-investments` adapter refuses these sources rather than silently discarding contingent
  policies or their costs; `xtask/tests/capital_investments.rs` covers that complete-command boundary.
  The decision brief reports each screen’s co-winners and the expected value forgone under its limit.

  Synthetic example: `tests/decisions/production_investment.toml` uses two periods and factors 1 and
  1/2. Initial capex of 1,000/8,000 USD reverses the operating-margin ranking: the original mode's mean
  incremental value is 6,592.40 USD versus 5,684.80 USD for higher power. A second-period factor of one
  reverses the choice again. Direct tests cover these independent known answers, complete paths,
  one final rounding boundary, nonoverlap, exact baseline equality, source binding and all-negative
  alternatives. Actual-binary tests in `fmine-cli/tests/investment.rs` exercise JSON/Markdown and source
  retention. These conditional calculations supply no full-project valuation, portfolio combination,
  tax, financing, ownership conversion, calibration or investment/operating authorization; broad
  BD-225/229 and the corresponding gates remain open.

- DESIGN (BD-061/225): `valuation::evaluate` takes an immutable `fmine-plant::ProductionReceipt`
  and a source-bound `Claim<ValuationTerms>`. Boundary, circuit, material domain, dry basis, element
  and complete physical interval must match. Every production scenario has exactly one commercial row
  with the same exact positive probability. The declaration supplies payable fraction, USD per kg,
  variable USD per dry metric tonne, fixed USD, royalty fraction on gross revenue, and a signed
  do-nothing USD outcome. It explicitly states the commercial support, the physical-to-commercial
  bridge, `immediate_one_period_cash_margin` basis and `nearest_ties_even_0_0001_usd` policy.
  Commercial terms require their own positive named UU exposure and trigger. Fractions lie in [0,1];
  prices/costs are nonnegative. Zero production, zero payability and negative final margins remain valid.
  `valuation::worksheet::evaluate` reads authenticated `fmine.production-valuation.v1` text up to 1 MiB,
  with strict quoted fields, at most 4,096 scenarios and 64 UU rows. It retains the submitted worksheet
  and per-field source locators. Imported assumptions remain Assumed, Internal and uncalibrated.

  DESIGN: exact represented binary64 dry tonnes and recovered kilograms become bounded i128 rationals.
  Each state's payable metal, revenue, royalty and cost is formed before any aggregation. Only the two
  final action payoffs round to Money's 0.0001 USD, with signed ties to even; the receipt retains their
  unrounded rationals and rounded-minus-unrounded deltas. Out-of-range conversion or arithmetic refuses
  instead of rounding an intermediate, clipping a margin or dropping a state. The existing
  `fmine-decide::card::evaluate` owns the expected value, quantiles, signed-loss CVaR and same-state regret.
  The deterministic vector of rounded payoffs is distinct from an exact physical measurement.

  DESIGN: `ValuationReceipt` retains original physical and commercial inputs, all component values,
  the complete decision inputs/result and a digest. Derived Claims inherit both source Claims as
  parents, union their anchors and UU terms, meet their evidence with ModelledUncalibrated, and join
  confidentiality. Incompatible definitions for the same UU scenario refuse. The receipt hash binds
  metadata omitted from CLM1, including support, representation, UU terms and supersession, as well
  as the decision receipt and unrounded arithmetic. JSON and Markdown expose the same paired result;
  the human view labels signed loss as minus immediate cash margin, without calling it project NPV.
  No sales or inventory timing, ownership conversion, fiscal regime, discounting, calibrated probability,
  project valuation or authority is inferred. These are conditional known-answer calculations, not
  GATE-HELM or GATE-CAP acceptance.

  FACT: `valuation::tests::paired_cash_margins_retain_components_and_use_the_existing_decision_engine`
  checks the synthetic worksheet's 808 and 9,315.2 USD state margins and 5,061.6 USD mean.
  `price_and_production_are_paired_before_averaging` distinguishes joint from marginal calculations;
  `exact_binary64_conversion_and_signed_ties_even_are_explicit` checks positive/negative half ties
  and representability boundaries. The adjoining ordering, source/UU/supersession mutation, scope,
  population, evidence, negative-margin and strict-parser tests cover the direct refusal boundaries.

- DESIGN: roll_forward::cost_bridge::assess takes a TableReport and two explicit identity IDs.
  Both must be sold-metal cost-rate identities with the same metal, family, semantic quantity IDs,
  unit and exact source-agreed basis. The basis names subject, ownership (100% or
  attributable:n/d with a positive share at most one), a versioned definition and
  denominator=sold. Periods advance without overlap on equal calendar support kinds (FY, half-year
  or quarter), so leap years do not change annual comparability. Every connected declared identity
  is rebound from retained source readings and checked again; a cached feasible verdict, changed
  numeric projection, missing operand or inconsistent subtotal cannot supply a positive bridge.
  The I/O caller remains responsible for document-byte authentication, full reader agreement and
  publication-cut admission.

- DESIGN (BD-355): `comparison::compare` takes a complete declared set of 2–64 issuer Claims on
  identical annual gold TCC/AISC/production or copper C1/AISC/production definitions. Each input retains its agreed metric,
  company scope, ownership, operations, metal, denominator, own-document definition citation,
  source SHA-256, publication evidence and readers. Costs also require allocation, credit location,
  inventory, G&A, sustaining leases, minesite exploration, reclamation, stripping and accounting
  treatment. Gold TCC and copper C1/AISC additionally require explicit matching royalty treatment. Copper
  production is kt on a produced basis. Gold and copper costs use the source-declared sold or
  produced denominator, and the complete peer set must agree. Signed cost readings
  remain admissible, while production has a nonnegative domain.
  Missing, extra or duplicate peers and differing fields refuse; no bridge or conversion
  is inferred. `comparison::source::bind` admits two-reader-agreed printed actuals from a selected
  registered financial or annual filing. The I/O owner authenticates bytes and complete reader agreement.
  Gold TCC has its own `gold-tcc` metric identity; an AISC reading cannot substitute for it even when
  units and values agree. The selected TCC definition declares every component treatment, including
  exclusions, without inheriting AISC's components. Synthetic source controls retain signed/zero amounts,
  exact display bounds, complete peer populations and refusals for absent or inconsistent royalties.
- DESIGN (BD-355): `CapexTotal`, `CapexSustaining` and `CapexProject` extend the same exact ranking
  path to signed annual capital amounts in `USD_m`. They are extensive, company-wide, all-metal
  readings with `denominator=none`; their distinct metric keys fix the capital scope. Source-agreed
  definitions must match ownership, operations, cash/accrual timing and included/excluded treatment
  of leases, exploration, stripping, capitalized interest, acquisitions and disposal proceeds.
  Missing or incompatible fields refuse; cost-per-sold-metal fields cannot fill capital definitions.
  No total construction, component reclassification, currency conversion or accounting bridge is supplied.
- DESIGN (BD-346.S5): `mirror::cost::compare` accepts canonical `Claim<CostReading>`s for cash costs,
  AISC or cost of sales in USD millions. Each original and signed adjustment retains its raw printed
  token, agreeing reader IDs, exact half-step bounds, own-document definition locator, publication
  evidence, fixed ownership and complete dated asset perimeter. All eight definition dimensions are
  explicit: primary metal, sold/produced denominator, by-/co-product allocation, credit location,
  inventory, G&A, reclamation and accounting treatment. `mirror::cost::bind::bind` consumes already
  agreed source rows; authenticity, complete reader agreement and source availability remain the caller's duty.
- DESIGN (BD-273): `consolidation::compare` accepts one bound `Claim<Table>` with complete named
  component rows, one aggregate column, explicitly matched member columns and membership rules. Each
  amount retains its signed exact value and display step; numerator components are USD millions and sold
  quantities are thousand ounces. Source scope, public evidence, knowledge state, support, shape and Claim
  identity are checked. No ownership conversion or inference of company membership occurs.
- **Crate root.** Site AISC rows and bridge totals (`AiscConsolidationBridge`), exact typed `GoldKoz`/`CopperMlb` with an exact `PriceDeck`, exact typed `ReserveMoz` movements, and exact typed `UnitCostPerTonne`/`NetMetalPrice`/`CutoffGrade` plus a recovery closure for `solve_cutoff_grade`.
- **`definitions`.** A `MetricRegistry`, a definition id, `CostLine { item, usd: ExactQty }` rows, ounces sold, and a gold share for a co-product definition. `is_non_sustaining` takes the registry's `ProjectTest` and a `Project`. `bundled_registry` parses `registries/metrics.toml`, which `include_str!` embeds at compile time.
- **`definitions::claims`.** The metric registry and `Claim<CostInput>`s: exact USD `Money` lines, gold ounces sold and an optional separately stated co-product allocation, all deterministic period aggregates on one issuer, subject, calendar support, ownership and declared accounting basis. A rule Claim must declare that the lines form the complete cost population.
- **`definitions::worksheet`.** The text of a `fmine.cost-worksheet.v1` worksheet, a `SourceAnchor` for it, and the metric-registry bytes, whose SHA-256 is checked. Costs are USD fixed-point amounts with at most four fractional digits. Sold quantities and ownership or allocation shares are exact decimals or rationals. Optional `[[driver_cost]]` rows declare `item`, `driver`, `unit`, `quantity`, `usd_per_unit` and optional `fixed_usd` (explicitly zero by default), with source anchors for each operand. At most 4,096 rows of at most 4,096 bytes a field.
- **`definitions::geo`.** `Claim<GeoInput>`s for one physical population (issuer, subject, calendar period, ownership, basis and currency) and two to sixty-four named, versioned price decks, one of them the reference. Gold and silver are in oz and copper in lb. Deck prices are positive major currency units per metal unit, and every deck prices gold, the numeraire. `definitions::geo::worksheet` parses a `fmine.geo-worksheet.v1` worksheet of at most 1 MiB with its `SourceAnchor`.
- **`cutoff`.** The text or bytes of `registries/published_cutoffs.toml`: schema `fmine.published_cutoffs.v1`, a top-level `issuer`, and `[[cutoff]]` rows of decimal tokens. The caller reads the file.
- **`cutoff::source`.** Cut-off declarations from the table registry, agreed point readings from one registered `technical_report`, and the document metadata. The caller authenticates the document bytes and complete reader agreement.
- **`lmdi`.** Two `LmdiState` periods of phantom-typed `fmine_units::Qty<...>` scalars (`Qty<CostPerUnit>`, `Qty<SpendAmount>`, `Qty<Mass, Dry>`, `Qty<HeadGrade>`, `Qty<RecoveryRatio>`, `Qty<Mass, Dry, Produced>`, `Qty<Mass, Dry, Sold>`), or two `WaterfallPeriod`s. A `WaterfallPeriod` holds `PrintedQty { value, half_step, at }` cells (an exact value, half its last printed digit, and a source locator), `Factor::Value` or `Factor::NotPublished`, and a `BasisTag`.
- **`guidance`.** `CompletionInputs`: six `Claim<Quantity>`, for the production and AISC guidance, the YTD production, sales and AISC, and a separately declared remaining-sales scenario. `compare_history` takes `HistoricalContinuation`s; `quarters::compare_quarters` takes `QuarterlyHistory` windows.
  DESIGN (BD-342): `GuidanceFamily` fixes gold production/sales in koz and AISC USD per sold oz, or copper
  production in kt, sales in million lb and AISC USD per sold lb. Production never supplies sales.
  Gold rate times sold divides by 1000 to yield USD millions; copper rate times million lb already yields
  USD millions. Historical quarter constraints and independently checked witnesses retain the same family
  and conversion. Mixed families, inconsistent definitions/ownership and nonpositive sales bounds
  refuse. Net cost rates may be signed, zero or cross zero. Exact corner products retain signed YTD and
  quarter spending; original-quarter constraints still govern every joint witness or exclusion.
  Computed signed requirements remain signed. Generic witness/totals fields carry explicit family
  metadata. Gold canonical bytes retain their v1 layouts; copper quantities have distinct kind tags and
  witness/total frames use v2. Known answers live in `guidance::tests` and `guidance::quarters::tests`.
  DESIGN (BD-342): explicit `CostMetric::C1` admits copper C1 per sold lb through the same exact
  arithmetic and original-quarter constraints, with distinct C1 rate/spend kinds and derived metric keys.
  It cannot substitute for AISC or accept gold. Every cost input and historical quarter must share the
  selected metric and definition. Compound results retain `cost_metric`; C1 witness/totals frames use v3,
  preserving all prior AISC frames. Legacy Rust `aisc_*` member names hold the explicitly typed selected
  metric. Signed/zero costs, exact witnesses, checked exclusions and AISC-substitution refusals have direct
  known-answer controls in the same test modules. This conditional arithmetic does not reproduce issuer
  filings, authenticate the selected accounting definition or establish calibrated guidance probabilities.
- **`capacity`.** A signed remaining-production `Claim<Quantity>`, and `CapacityLimits`: three `Claim<PhysicalLimit>` for dry feed, head grade and recovery.
  DESIGN (BD-342): gold uses dry Mt, gold g/t and a recovery fraction, producing koz. Copper uses
  separately typed dry Mt, copper dry-mass grade fraction and copper recovery fraction, producing kt
  through the exact factor 1000 kt/Mt. Every physical factor must match the production's metal,
  full-mine basis, subject and remaining months. Copper input grade and recovery fractions cannot
  exceed one. Gold canonical frames remain unchanged; copper physical frames bind their distinct metal
  and quantity kinds. Public adapters explicitly convert copper percent readings to fractions.
- **`recovery`.** `TrainingRow`s and an `OperatingRow` of `Claim<recovery::Quantity>`, in percent and kt units.
  DESIGN (bd-srqc): `recovery::sensitivity` accepts a canonical quarterly `Claim<ModelProjection>`
  and a separately declared `Claim<CopperPrice>`. The named, nonnegative USD/lb price is an exact constant
  nominal assumption, with its own declaration anchor; it is never presented as a market observation.
- **`roll_forward`.** Explicit PDF identity declarations, agreed point readings and their registered document metadata. `assess_with_metrics` also takes the metric registry. The caller authenticates the actual registered bytes and the reader agreement before public use.
- **`reserve_replacement`.** Bindings for a complete declared annual window, the metric registry, agreed PDF point readings and document metadata. Each GEO year names its reserve-price deck and definition evidence.
- **`roll_forward::quarter`.** A `Quantity` (additive gold production or sales in koz, or copper production in kt), the target quarter, a draft `Printed` value and step, and `Observation`s. Source ids name the actual operands. A caller-authenticated series key binds issuer, subject, year, scope and perimeter version, metric, unit, occurrence and an explicit normalised ownership. Each observation states its cumulative ending quarter and either its displayed value and step or an unusable value.
- **`public_derivation`.** A `Rule` and `Claim<Amount>`s: exactly Q1 and Q2, or Q1 to Q4, of one extensive `AmountKind`. Rates and grades cannot enter the enum. The caller authenticates the source bytes and publication availability.
  DESIGN: `cost_rate_bounds` separately accepts `CostRateUnit::GoldKoz` or `CopperMillionPounds` and two
  `roll_forward::quarter::Printed` operands. A US$M numerator divided by sold koz uses factor 1000;
  a US$M numerator divided by sold millions of pounds uses factor 1. Each operand retains its own positive
  displayed step, signed cost intervals remain signed, and the complete sales interval must be positive.
  `derive_cost_rate` also accepts the named cost family and canonical source-parent Claims, returning a
  derived interval Claim with their evidence, uncertainty terms, source anchors and parent identities.
  Gold cost of sales is a distinct `cos_per_oz` family on the same explicit sold-koz scale; the kernel
  does not establish whether a consolidated cost numerator matches an attributable sales denominator.
  Source selection, publication-date admission, same-table scope and ownership compatibility remain the
  adapter's responsibility; neither arithmetic entry point authenticates a disclosure or infers unit conversions.
- **`reserves`.** A `TableIdentityRegistry`, `Accepted` readings and `DocumentRow`s. `reserves::geo` takes explicit gold, copper and GEO row memberships, the primary GEO row's quoted prices and declared convention, and optional candidate decks with independently bound price readings.
- **`mirror`.** `Claim<MirrorReading>`s under `READING_METRIC`: gold produced or sold in koz, copper produced or sold in kt, or sustaining, project or total capital in USD millions, over one declared asset, operation perimeter and calendar period, each box on a fixed full or attributable basis. Every capital amount carries its scope, cash or accrual timing, lease treatment and a citation to that reporter's definition page. `mirror::transcriptions::bind` builds them from already-agreed S0 `Accepted` rows and a `DocumentRow`. Copper has distinct metric-bearing canonical tags; existing gold Claim identities are unchanged. No implicit metal, production/sales or mass-unit conversion is applied.
- **Every `Quantity`** carries exact rational bounds, a subject, a calendar-month `Period`, an `Ownership` and a kind. Units are fixed by the kind, never inferred from magnitudes.

## 3. Outputs

- DESIGN (BD-061): `CapitalReturnReceipt` retains the complete original input Claims, an intermediate
  capital-base Claim and a non-additive result Claim. The result reports exact earnings and capital
  points/enclosures, raw period return percent and separately labeled annualized return percent when
  requested. Every definition field, original transcription token/reader/publication record, source
  anchor, inherited metadata and final value is receipt-bound. Result ancestry includes all inputs
  and the intermediate capital Claim; evidence/confidentiality/UU propagate without strengthening.
  JSON and Markdown share this receipt. Closed rounding enclosures are arithmetic bounds, not
  calibrated uncertainty or confidence intervals. `fmine metrics roce` exposes both declared and
  authenticated filing modes without inventing a standardized IFRS capital-return definition.

- DESIGN: CostBridge retains both selected definitions, every connected source operand, filing
  metadata, reader roles and the parent table-check digest. It emits two exact symmetric effects:
  cost change times mean inverse sales, and mean cost times inverse-sales change. They sum exactly
  to the recomputed rate change. Copper USD millions over sold Mlb uses factor one; gold USD millions
  over sold koz uses factor 1,000. Printed rates never reconstruct costs or enter the effect bars:
  each endpoint gap and its change remain separate. Rational enclosures conservatively close the
  declared rounding boxes, and zero-containing bars say sign not determined. Signed and zero
  costs remain signed; sales boxes must stay strictly positive. JSON and Markdown carry the
  descriptive, non-identifying interpretation. Matching declared definitions does not independently
  verify accounting policy, establish original publication, explain physical causes or calibrate a
  forecast. Direct known-answer and refusal controls live in xtask/tests/pdf_cost_rates.rs.

- DESIGN (BD-355): `comparison::Report` retains all source Claims plus the derived rank Claim and
  explicit lowest/highest rank-at-most-N verdict. Exact closed half-step intervals feed competition
  ranks: ascending minimum is `1 + count(other.upper < self.lower)` and maximum is
  `1 + count(other.lower < self.upper)`, excluding self; descending reverses the inequalities.
  Ties share a rank. A claim is supported, unsupported or indeterminate over all admitted rounding
  values. Every source parent and anchor, weakest evidence and uncertainty term remains bound.
  These are arithmetic rank bounds, not probabilities or proprietary industry quartiles. Real peer
  filing reproduction remains a data gate. Seven shared exact controls include the bead's known
  answer, ties, touching endpoints, exhaustive small-box extrema and source-definition refusals.
- DESIGN (BD-346.S5): `CostReport` keeps all source Claims, one exact adjusted full-basis Claim per
  reporter, and a common interval Claim when the intervals intersect. The status is `consistent`
  without adjustments and `explained` with them. Disjoint intervals produce `conflict`, no common
  Claim, and a rational separation certificate naming the greater lower bound and lesser upper bound.
  This is an arithmetic compatibility report, not an accounting reconciliation or an implied per-ounce rate.
- DESIGN (bd-srqc): `recovery::sensitivity::assess` returns a derived `Claim<Sensitivity>` retaining the
  model, subject, full-site calendar quarter, signed copper difference in kt and exact signed USD-million
  value enclosure under the named price. The conversion uses the statutory avoirdupois gram/pound ratio
  from `fmine-units`. Both parent identities, sources, weaker evidence and uncertainty terms are retained.
  It prices the descriptive model difference without claiming recoverable copper, revenue, profit,
  monetary downside, a forecast, annualization or an implicit FX conversion.
- DESIGN (BD-273): `consolidation::compare` returns a derived comparison Claim with each observed
  aggregate-minus-member component difference, the summed differences, numerator and sold-quantity gaps,
  unexplained remainder and every column's own footing residual. Exact marginal display-rounding bounds
  remain separate from the nominal `printed_arithmetic_closed` result. Closure is not an accounting
  reconciliation or evidence identifying corporate/JV allocations. The CLI binds verified AISC workbook
  Claims to this kernel for its explicit region and subtotal selections and retains unavailable members.
  The nested `rates` result adds recomputed aggregate and pooled-member USD/oz rates under
  `aisc.component-rate-bridge/1`. Named component differences and the unexplained remainder use aggregate
  sales as their denominator. The separate denominator term is `1000 * member numerator *
  (1 / aggregate sales - 1 / member sales)`. These terms close exactly to the recomputed rate gap;
  printed per-ounce rows are never substituted. Every term retains its marginal display-rounding bounds,
  including signed costs and decimal source precision. Shared operands do not imply independent errors.
  A rate denominator touching zero refuses with 104; rate arithmetic overflow refuses with 207. Either
  nested refusal preserves the valid dollar comparison and is bound, alongside successful rate outputs,
  by the comparison's version-two `ACOU` identity. Neither arithmetic closure nor a valid denominator
  resolves unexplained amounts or identifies corporate/JV allocations.
- **`AiscConsolidationBridge::verify_rollup`** gives `Ok(())` or a `Refusal`.
- **`compute_geo`** gives `Result<GeoBreakdown, Refusal>` in exact rationals (`ExactQty`). Copper GEO koz is copper Mlb × 1,000 × the copper price ÷ the gold price.
- **`ReserveReplacementBridge::compute`** gives `Result<ReserveReplacementBridge, Refusal>` with exact organic and headline replacement percentages of depletion.
- **`solve_cutoff_grade`** gives `CutoffSolution { grade, iterations, residual }` (with `residual < CUTOFF_TOL`) or a `CutoffError`.
- **`all_in_cost_per_oz`** gives `AllInCost { definition, superseded_by, usd_per_oz, counted, left_out }`, or a `MetricFailure`.
- **`definitions::claims::evaluate`** gives an immutable `CostReceipt`: every input, each line's exact signed or allocated contribution, the excluded items, the numerator, USD per sold ounce, the effective rule and its successor, and a derived `Claim<CostSummary>`. `definitions::worksheet::evaluate` parses a worksheet into the same receipt, rendered as JSON and Markdown with a source trace. `fmine-cli`'s `cost.rs` (`fmine metrics cost`) calls both.
- **`definitions::geo::evaluate`** gives a `GeoReceipt`: exact contributions and totals under each deck, and signed differences from the reference deck on unchanged quantities, as JSON and Markdown. `definitions::geo::worksheet::evaluate` parses a worksheet into it.
  DESIGN (BD-062/BD-059): `definitions::geo::source::evaluate` binds one registered filing's agreed
  production and price readings to this same kernel. Each row carries the full physical population,
  ownership, period, currency, named/versioned reference and comparison decks and a separate definition
  citation. Every included metal requires production and both prices, even at zero production; both
  gold denominator prices are always required. Gold/silver oz/koz/Moz and copper lb/klb/Mlb scale
  exactly from their explicit units. Original tokens, units, precision, normalized values and reader
  identities remain in the report. No ownership, currency or different mass-unit conversion is inferred.
  The pure adapter checks source metadata, complete distinct roles, reader identities and semantic
  agreement; its caller authenticates document bytes and the evidence cut through the public loader.
  Its immutable `Report` includes the existing arithmetic receipt and a separate `GEOS` source-binding
  digest that also commits to printed precision, reader identities and publication evidence. Ordinary
  filings remain issuer assertions; the synthetic issuer remains Assumed/Internal. Calculations use
  displayed points, without claiming a rounding enclosure or authentic-issuer reproduction. Direct
  known-answer, scale, mutation, chronology and domain controls are in `definitions/geo/source/tests.rs`.
  DESIGN (BD-062): `Report::with_closed_half_step_rounding` explicitly selects a conditional
  nearest-rounding model and returns `rounding::RoundedReport` (`fmine.production-geo.filing.v2`).
  The original v1 report and digest remain unchanged. Printed half-step boxes, their explicit
  nonnegative-production intersections, exact GEO bounds and signed deck-difference bounds are
  separately digest-bound and rendered in JSON and Markdown. Gold prices cancel from gold's own
  contribution; shared gold production cancels from deck differences. Non-gold differences retain
  shared quantities and each deck's common gold denominator. Positive price intervals and checked
  exact arithmetic are required. This caller-selected construction is not an issuer rounding
  assertion, confidence interval, calibration or population-completeness finding. Inline
  `source::rounding::tests` covers independent exact endpoints, all 512 three-metal box corners,
  shared-gold cancellation, zero's physical intersection and overflow refusal.
- **`cutoff::reproduce`** gives a `CutoffReport`: the exact grade at the registered inputs, its low and high over their rounding, a `CutoffState`, the solver's iterations for a grade-dependent recovery, and a metric-rounding flag. `CutoffReport::to_json` prints six places, rounded half up from the exact value.
- **`cutoff::section`** gives `CutoffSection { issuer, json }`. The JSON holds the registry path, its SHA-256, the count in each state and every row in registry order, and says `"mode":"reference_input_arithmetic","source_verified":false,"gate_eligible":false`. `fmine-cli` carries it in an `assure public` issuer run, and in `reliance_binding`.
- **`cutoff::source::assess`** gives a `SourceReport` of `SourceRow`s: every declaration, the source each one used and any refusal, with JSON, Markdown and a digest. `SourceRow::claims()` rebuilds the input Claims and one derived result Claim. `roll_forward::assess` carries the report as `TableReport.cutoffs`.
- **`decompose_aisc_lmdi`** gives `LmdiWaterfall`: recomputed and printed endpoints, each endpoint gap, the gap change, six effects and the measured closure residual.
- **`decompose_aisc_waterfall`** gives `Bridge::Lmdi { bars, gap, closure_residual }` or `Bridge::AdditiveFallback { reason, bars, gap }`. Each `Bar` names its rule and source locators, and has a midpoint, an outward enclosure and a `sign_not_determined` flag. The `RateReconciliation` is exact. `fmine-public`'s `waterfall.rs` is the caller.
- **`guidance::complete`** gives a `CompletionReport` of derived `Claim<Quantity>`: remaining production, YTD spend, remaining spend and rate, a frontier at both guidance limits, and the sign of the spending requirement. `fmine-public`'s `guidance.rs` calls it.
- **`compare_history` and `quarters::compare_quarters`** give an `EnvelopeTier` (`T1` or `T3`), a `HistoryVerdict` (`WithinEnvelope`, `ExceedsEnvelope` or `Indeterminate`) and one check per history. A positive check carries a witness Claim. A quarterly exclusion carries checked `exact_feas` certificates. `fmine-public`'s `guidance/history.rs` calls the quarterly path.
- **`capacity::compare_production`** gives a `CapacityReport`: two derived Claims (the ceiling and the grade needed at maximum feed and recovery) and a `CapacityVerdict`. `fmine-cli`'s `guidance_capacity.rs` calls it.
- **`recovery::fit` and `recovery::project`** give `Claim<Fit>` and a `Projection` of two model Claims, `ConstantTails` and `GradeDependentTails`. `fmine-public`'s `recovery.rs` calls them.
- **`recovery::render`** serializes retained recovery values for Claim inspection, including exact rational
  bounds, signed differences and explicitly numerical square-root enclosures. The codecs preserve the CLI's
  established JSON bytes; callers remain responsible for Claim identity, source and public-clearance checks.
- DESIGN (BD-070). In an infeasible additive component, a movement negation that narrows one absolute
  printed gap and widens another enters `movement_sign_conflicts` only with a checked certificate for
  the altered component. Each gap is the signed sum of printed members minus the total, in the declared
  unit. Overflow omits the optional diagnostic. Only a checked joint witness qualifies for
  `movement_sign_flip_witnesses`. Neither outcome changes an admitted reading or the original verdict.
- **`roll_forward::assess`** gives a `TableReport` (schema `fmine.pdf-table-check.v1`, `gate_eligible:false`). Conflicts carry the kernel certificate digest and minimum or inclusion-minimal correction sets with exact implied intervals. Feasible components carry the narrowed ranges satisfying all declared identities. The JSON report and its SHA-256 digest bind all declarations, admitted source readings, rejected candidate readings, reader roles, filing metadata, cut-off rows and results. **`assess_with_metrics`** also binds each reserve-replacement ratio to exactly one cited percentage definition in the metric registry, and the definition's full metadata enters the report digest. `fmine-cli`'s `tables.rs` calls `assess_with_metrics`.
- **`reserve_replacement::assess`** gives a `ReplacementReport` (schema `fmine.reserve-replacement-report.v1`): per series, a `SeriesAssessment` with annual results, totals, aggregate results, the joint ratio bounds and each headline's `HeadlineState`, or a `SeriesRefusal` with its evidence. The digest binds selections, rules, decks, source metadata, admitted readings and results. `fmine-cli`'s `reserve.rs` (`fmine reserve replacement`) calls it.
  `ReplacementReport::claims` and `SeriesResult::claims` recheck the calculation before producing canonical
  source Claims and one cumulative result Claim per computed series. `SeriesResult::check_claims` compares
  complete typed values and envelopes, including Claim v2's unhashed fields. Refused series receive no
  numeric Claim and remain in the original report. The CLI renders these identities and ancestry.
- **`roll_forward::quarter::assess`** gives a `Report`: a `Status` (`Derived`, `PrecisionNotEstablished`, `Contradicted`, `ConflictingDerivations`, `NotAvailable` or `Refused`), and every evaluated `Pair` with its exact interval, relation and rule (`H1-Q1`, `9M-H1` or `FY-9M`). JSON bounds are exact rational strings. `WARNING` says that derived information is not an issuer disclosure. No target-period Claim is made. `fmine-cli`'s `lint_publicness.rs` calls it.
- **`public_derivation::derive`** gives the H1, nine-month or FY `Claim<Amount>`, or a `Refusal`. `fmine-cli`'s `lint_publicness/sums.rs` calls it.
- DESIGN (BD-345.S4): `public_derivation::ownership_scale` accepts one full-mine `Claim<Amount>` and
  `Claim<OwnershipShare>` witnesses for the same issuer, subject, perimeter and physical period. Every
  exact share must agree and lie in (0, 1]. The result multiplies both closed amount bounds by that share,
  preserves every independent witness, source anchor and inherited Claim metadata, and never scales a rate.
  `ownership_unscale` accepts an attributable amount with the same witnesses, requires their fraction to
  match the amount's declared share, and divides both bounds to produce the full-mine enclosure. Its rule
  is distinct, and checked arithmetic refuses overflow. The inverse retains the input's rounding uncertainty.
  The CLI ownership adapter admits only printed shares from the amount's own dated source, retains other
  vintages as context, and rejects competing amounts or conflicting shares without selecting by draft value.
  These are arithmetic enclosures; no disclosure permission or gate pass is claimed. Exact inverse controls
  and source-to-CLI tests are in `crates/xtask/tests/public_lint_derivations.rs`.
- **`reserves::assess`** gives a `ReserveReport`: every admitted or refused `IssuerReserveRow`, the `CurrentSelection`, each `VintageComparison`, the `ReserveDeck` prices, the document metadata and `geo_checks`, with JSON, Markdown and digests over all of them. Each `reserves::geo::GeoCheckReport` gives the stated-deck result, the exact converted and reported bounds, every strict-convention fit, the declared and candidate sources and content digests. `fmine-cli`'s `tables.rs` calls it.
- DESIGN (BD-331.S7): `VintageComparison::tie_point_only` distinguishes closed singleton intersections
  from positive-width rounding overlap in JSON and Markdown. It uses the declared conventions and
  retains the exact overlap and both cited assertions. Unknown or differing decks establish no
  overlap; conditional convention discovery cannot turn a declared contradiction into an explanation.
  Synthetic controls: `e698_style_ties_retain_signed_source_assertions_without_explaining_the_discrepancy`
  and `tie_only_flag_does_not_conflate_width_unchanged_values_or_unproven_decks`.
- **`mirror::compare`** gives a `MirrorReport` with a `MirrorVerdict`. `Consistent` carries a checked source-basis witness and a common full-basis Claim. `Conflict` carries the checked certificate/digest, blame status and inclusion-minimal source sets. `Indeterminate` has no common quantity. **`compare_capex`** gives a `CapexReport`: independent single-line checks in `lines`, and the separate `ComponentSum` assessment in `joint`. `fmine-cli`'s `mirror.rs` calls both.

## 4. Invariants

- DESIGN (BD-346.S5): each dollar adjustment field needs both reporters' own signed amount and the
  same target treatment; absence never becomes zero. All adjustments share their reporter's original
  source document, definition and ownership basis. Metal, denominator and allocation policies cannot
  be bridged with a dollar amount. Accounting adjustments apply only to cost of sales, never AISC or
  cash costs. Duplicate source rows, competing original totals and cross-asset or cross-period bridges
  refuse. Exact source boxes are summed before positive ownership division, without a zero clamp.
  Source tags bind raw tokens and readers; the kernel rechecks the token's half-step interval. Derived
  Claims preserve source parents, anchors, weaker evidence/knowledge and the complete UU-term union.
- DESIGN: cost and GEO declared worksheets share strict quoted-field, exact-quantity and calendar-period
  parsing, input-envelope admission, immutable receipt storage, derived Claim metadata and JSON rendering
  in the private `definitions::declared` module.
  Each metric keeps its own population, ownership, unit and allocation rules. Successful receipt schemas,
  field ordering and canonical identities are preserved, including their distinct colour/UU representations.
  Every source anchor, parent, exact metadata bit and typed refusal guard remains present.
- **Refuse, never clamp.**
  - `solve_cutoff_grade`: `test_cutoff_refuses_out_of_domain_inputs` and `test_cutoff_refuses_non_convergence`.
  - Cut-off reproduction: `test_no_positive_net_is_refused_not_clamped`.
  - Signed results stay signed: `signed_derived_requirements_are_never_clamped`, `signed_requirements_and_closed_ceiling_boundaries_are_preserved`, `negative_gaps_and_extrapolated_recovery_are_not_clamped` and `test_signed_nonpositive_cost_is_not_forced_into_a_logarithm`.
- **Exact arithmetic that overflows refuses with 207, and no partial result is returned.** `exact_overflow_is_a_numerical_refusal`, `exact_arithmetic_overflow_is_a_typed_refusal`, `zero_denominators_invalid_domains_and_overflow_refuse`, `test_invalid_precision_source_and_overflow_refuse` and `exact_sum_overflow_refuses_in_both_directions_without_partial_output`. In `roll_forward::quarter`, overflow gives `Refused`, never a success status: `exact_overflow_is_a_refusal_with_no_success_status`.
- **A printed rate never moves a waterfall bar.** The factors close on supplied spend ÷ ounces sold, and the printed-rate gap is a separate item. `test_supplied_cost_drives_factors_and_printed_rate_only_drives_gaps`, `test_printed_gaps_never_change_bars_and_equal_gaps_survive` and `test_equal_endpoint_gaps_remain_visible_when_gap_change_is_zero`.
- **The legacy LMDI closes or refuses.** A non-finite effect, an unrepresentable rate, or a closure residual above 1e-9 USD/oz refuses with 207. `test_synthetic_two_period_exact_lmdi`, `test_unrepresentable_rates_refuse_instead_of_returning_nan`, `test_invalid_inputs_name_the_period_and_field` and `test_log_space_avoids_product_overflow_and_subnormal_ratio_rounding`.
- **The typed waterfall.**
  - The additive fallback closes exactly, and no rounding difference becomes a plug line: `test_property_fallback_exact_random_lines_with_negatives` (10,000 seeded line sets) and `test_fallback_never_invents_missing_lines_or_duplicate_identities`.
  - A missing or non-positive physical factor selects the fallback: `test_recovery_na_exact_signed_fallback_known_answer` and `test_straddling_bar_flagged_and_nonpositive_physical_box_falls_back`.
  - Enclosures hold every input corner: `test_lmdi_rounding_enclosures_contain_all_4096_input_corners` and `test_additive_rounding_enclosures_contain_all_64_input_corners`.
  - The bars do not depend on evaluation order: `test_property_lmdi_order_independent_and_enclosure_contains_point`.
  - A grade change moves between grade and metal balance without naming a cause: `test_grade_change_reallocates_into_balance_without_identifying_a_cause` and `test_north_mara_grade_control_is_non_identifying`.
- **The logarithmic mean** takes its logarithms from `fmine_core::det`. It lies in [min, max], gives the same bits for `L(a, b)` and `L(b, a)`, and is continuous at the series switch. `test_logarithmic_mean_between_min_and_max`, `test_logarithmic_mean_symmetric`, `test_logarithmic_mean_continuous_at_series_switch`, `test_logarithmic_mean_scale_invariance_for_widely_separated_rates` and `test_logarithmic_mean_high_precision_tiny_and_large_known_answers`.
- **A cut-off's state is exact.** The grade is monotone in every input, so the low and high corners bound it exactly. A printed figure outside its inputs' rounding is a `Conflict` result, not a failure.
  - `test_reaches_respects_the_half_open_rounding_interval` and `test_range_holds_the_printed_inputs_value`.
  - Planted errors flip the state: `test_planted_published_figure_conflicts_both_ways`, `test_planted_tonne_for_short_ton_conflicts_on_every_cortez_row` and `test_planted_ab495_moves_a_cortez_row`.
  - A section never shows fewer rows than are registered, and one bad row fails it: `test_section_counts_every_row_by_state` and `test_registry_refusals`.
- **A source-bound cut-off keeps its source and is never corrected (BD-274).** Roles bind point-only readings from one registered technical report, with exact units, period, separate physical and price bases, hashes, locators and reader identities. The gold price is an exact stated parameter. The other inputs carry closed half-last-place boxes, and the published grade is rounded half up. Grades, price and total cost must be positive, cost and deduction tokens nonnegative, TCM in [0, 100] percent and effective recovery in (0, 100]. A TCM intercept above 100 is admitted while effective recovery stays valid. No unit or ownership conversion is implicit. One refused row keeps its evidence and the complete rows still run. `SourceRow::check_claims()` checks the typed values and envelope against the rebuilt Claims, since `Claim::check_id()` alone does not authenticate mutable typed values. `exact_constant_and_fixed_point_answers_keep_all_source_evidence`, `short_ton_output_and_multiple_named_deductions_use_exact_units`, `unphysical_domains_refuse_but_a_valid_intercept_above_one_hundred_is_admitted`, `partial_refusals_are_retained_and_all_relevant_inputs_remain_digest_bound`, `source_change_moves_computation_and_declared_conflicts_are_not_corrected` and `typed_claim_and_result_mutations_refuse_instead_of_minting_false_provenance`.
- **Explicit cut-off cost conversion (BD-274).** Only the `cost_per_short_ton` role converts costs per
  US short ton using exactly 0.90718474 tonnes per short ton. The point and half-step convert together
  before costs are added. Source Claims retain the printed amount, unit role, precision and locator.
  Test: `cutoff_cli_converts_explicit_short_ton_costs_and_preserves_the_raw_claims`.
- **Signed recovery formula evidence (BD-274).** A `recovery_coefficient` binds the signed printed
  coefficient added to the intercept. Its negation supplies the existing subtractive kernel. The
  symmetric half-step and original signed source Claim retain their precision. The sign and recovery
  domain checks apply to the whole input box. A recipe can declare exactly one coefficient form.
  Test: `cutoff_cli_replays_a_signed_recovery_coefficient_with_its_printed_sign`.
- **A cost definition counts only its registered lines.** An unregistered line refuses, and excluded lines are named in `left_out`. `test_aisc_counts_its_lines_and_names_what_it_left_out`, `test_non_sustaining_capital_is_in_aic_and_explicitly_excluded_in_aisc`, `test_co_product_needs_a_share_and_drops_credits` and `test_a_definition_change_moves_the_result_and_is_named`.
- **A cost receipt is arithmetic over a declared complete population (BD-061).** At least one supplied line must count under the selected definition. An explicit included zero and exact cancellation can both support a zero result. Omitted components are not verified zeros. Duplicate roles or items, missing sold quantities, unsupported currencies and unregistered lines refuse. Credits are nonnegative and subtracted once. Signed cost reversals and negative resulting rates stay signed. Neither ownership nor FX conversion is implicit: an ownership label never rescales a declared amount, and co-product allocation is a separate parameter. Excluded inputs still affect evidence and identity, and reordering rows keeps the result and identity. The receipt binds representation, support, additivity, supersession, current flags, UU values and colour metadata that generic Claim identities omit. Floating metadata is bound by its exact bits and never enters the cost arithmetic. `crates/xtask/tests/cost_worksheet.rs` (`declared_cost_requires_a_contributing_numerator_line`, `selected_versions_and_explicit_allocation_compute_distinct_useful_costs`, `pennies_and_actual_source_or_registry_bytes_change_the_receipt_identity`, `stated_calendar_and_attributable_basis_do_not_rescale_supplied_amounts` and `missing_or_ambiguous_cost_inputs_refuse_without_a_result`).
- **WGC 2018 gold cost treatments (DESIGN, BD-061/138, E875).** `lease_payments` retains its sustaining
  scope. AIC includes non-sustaining leases and non-current-operation growth costs. The same rows
  are retained as exclusions in AISC. Distinct co-product credits can enter the credit-basis metric.
  `project_cost` admits explicitly declared `new_operation` initial development with no threshold
  fields and `leases` as a cost kind. The registry and worksheet sources and exact amounts are
  bound as for the existing categories. The case study controls distinguish published premises
  from test-provided completions. No accounting reconciliation is inferred from worksheet arithmetic.
- **Multiple cost categories per project (DESIGN, bd-061.2).** A project may supply one row per cost kind.
  Rows for the same project ID must agree on the bound rule, classification inputs and any prior-plan
  comparison. Each cost amount retains its own input Claim and contribution under the selected definition.
- **Prior-plan gold comparison (DESIGN, BD-061, E875 p.10 Mine D).** An existing-operation
  worksheet can supply both `prior_plan_gold_oz` and `proposed_plan_gold_oz` when gold production
  is the declared materiality measure. The inputs must use the same plan horizon and ownership
  basis. The engine derives exact percent change from a positive prior plan and a nonnegative
  proposal. It binds both inputs to the project Claim and still requires first incremental net
  cash timing. Combining the pair with a separately supplied uplift or using it on an extension
  or initial development row refuses.
- **Declared drivers enter that same cost engine (BD-061, plan §21.6).** Each `DriverLine` computes exact quantity × USD rate + fixed USD before definition classification and allocation. Supported pairs are tonnes mined/milled in `dry_t` or `wet_t`, haulage in `dry_t_km` or `wet_t_km`, electricity in `kWh`, reagent in `kg` and labour in `hour`. Operands must be nonnegative; incompatible units refuse, and costs outside the USD 0.0001 lattice refuse instead of rounding. Direct and driver lines share item uniqueness. Canonical receipts retain every operand even when different inputs give the same dollar amount. Existing direct-cost encodings remain unchanged. These are declared assumptions, not fitted or calibrated rates. Direct known-answer/refusal tests and the independent Python Fraction oracle cover gold, copper, credits and co-product allocation.
- **Production GEO changes only the price ratio (BD-062).** Every included metal needs one quantity and a price in every deck. Contributions, totals and reference differences use unchanged quantities, and omitted metals stay outside the declared population. No unit, ownership or FX conversion is implicit. The worksheet parser refuses unknown, duplicate or missing fields. Receipts bind the full canonical inputs, source SHA-256 and field locators, metadata, ancestry and results. `crates/xtask/testdata/production_geo_contract.rs`: `gb27_preserves_physical_quantities_and_explains_only_the_price_ratio_difference`, `declaration_population_and_units_are_never_completed_or_converted_implicitly`, `all_decks_must_be_usable_and_share_currency_without_silent_partial_output` and `receipts_are_order_stable_but_bind_sources_deck_versions_and_unrendered_metadata`.
- **Guidance never substitutes production for sales, and never averages quarterly rates.** `sold_and_produced_are_separate_and_rates_are_not_averaged`, `correlated_sales_and_numerator_do_not_create_false_uncertainty` and `rounding_extrema_enclose_every_small_interior_combination`.
- **A history check needs one joint witness.** Separate production and cost successes do not count, and every witness is re-checked against its sources.
  - `separate_marginal_successes_are_not_a_joint_history_witness`, `fractional_history_witness_hits_a_boundary_exactly` and `historical_verdict_matches_exhaustive_discrete_continuations`.
  - Quarterly: `quarter_witness_reaches_both_targets_and_checks_every_original_source`, `aggregate_sales_rate_boxes_cannot_manufacture_a_quarterly_witness`, `separate_production_and_cost_successes_do_not_make_one_joint_history` and `small_point_histories_match_independent_integer_inequalities`.
  - No history, or a solver cap, gives `Indeterminate`: `missing_history_and_solver_caps_remain_indeterminate`.
- **The capacity ceiling scales production by the attributable share, never grade or recovery.** `ownership_scales_production_not_the_physical_limits` and `rounding_uses_upper_physical_bounds_and_never_averages_rates`.
- **The two recovery variances keep their denominators apart** (`SSE/(n−1)` and `SSE/(n−2)`): `residual_sample_sd_and_regression_error_use_distinct_denominators`. Wider input boxes never narrow an output: `widening_rounding_never_narrows_model_outputs`.
- **Recovery price scenarios retain signs and source rounding.** The exact USD-million multiplier is
  `100000000 / 45359237` times the declared USD/lb price for each kt. The independent known answer
  `0.45359237 kt = 1,000,000 lb` gives exactly USD 4 million at USD 4/lb, with `[-4, 8]` for the
  corresponding cross-zero quantity enclosure. `recovery::sensitivity::tests` checks this answer, negative
  and zero scenarios, tampered typed values, stale Claims and invalid declarations. Claim identities,
  canonical typed value tags, deterministic support and a complete full-site quarter are checked before
  multiplication. Exact arithmetic overflow remains a refusal.
- **Derived Claims keep their provenance and never gain strength.** `derived_claims_preserve_provenance_and_never_upgrade_evidence`, `derived_claims_keep_uncertainty_confidentiality_and_source_identity`, `ordering_is_deterministic_and_evidence_cannot_be_strengthened`, `fit_and_both_models_preserve_every_registered_venture_and_wall`, `summation_preserves_source_identity_weaker_metadata_and_unknown_terms`, `arithmetic_inherits_the_weakest_evidence_state_and_strongest_confidentiality` and `canonical_claims_preserve_issuer_evidence_and_complete_ancestry`.
- **A roll-forward identity binds only agreeing members (BD-340.S5, BD-331.S7).** Units, basis, member periods, raw-token precision, distinct reader identities, page bounds and source hashes must agree. Shared cells within a document are solved jointly by `exact_feas`; each feasible witness and infeasible certificate is checked again before emission. Different documents remain separate vintages.
- DESIGN (BD-070). An explicit `opening_from` adds an equality named `<later-id>:opening` to
  the joint solve. Both filing locators retain their own tokens and rounding intervals. If
  either roll-forward cannot bind, the equality has its own refusal and complete identities
  still run. Matching printed figures alone never create a link.
- DESIGN (bd-e8e1). A contained-metal check binds agreed dry kilotonnes, grade and contained
  metal on one period and basis. Positive tonnage and an isolated grade cell allow exact ratio
  elimination, with the gold troy-ounce factor or copper percentage factor. Shared contained metal
  and tonnage enter the same solve as sums. The checker requires nonnegative grade and metal
  intervals and refuses an upper grade bound above the corresponding pure-metal limit.
- **A reserve-replacement ratio is exact and bound to one definition (BD-063).** `assess_with_metrics` uses the definition's declared numerator and denominator signs and scaling. The signed depletion interval must be strictly positive and bounded away from zero. Shared amounts enter the same joint solve as the sums and roll-forwards. Original source tokens are unchanged, and gold and GEO definitions, windows and deck keys stay distinct. There is no implicit metal or price conversion and no shared-rate nonlinear solve. `crates/xtask/tests/reserve_replacement.rs` covers it.
- **Declared PDF unit costs use the same joint exact solver (BD-331/340).** `gold_cost_per_sold_oz`
  binds `usd_m`, sold `koz` and `usd_per_oz` with factor 1000; `copper_cost_per_sold_lb` binds `usd_m`,
  sold `Mlb` and `usd_per_lb` with factor 1. All three agreed source assertions must match the declared
  period and basis in one document. Costs and rates retain negative printed values, while the complete
  sold interval must be strictly positive and bounded away from zero. Shared cost amounts participate
  jointly in sums and rates; quoted rates cannot be reused in unsupported bilinear identities.
  JSON records the native units and exact factor. The existing CLI retains citations, source-byte checks,
  evidence-date cuts and unresolved readings. These are declared arithmetic checks, not verification of
  an AISC/C1 accounting definition. `crates/xtask/tests/pdf_cost_rates.rs` covers exact witnesses, joint
  conflicts, tie boundaries and source admission; `table_oracle.py` exercises both kinds through the binary.
- **A replacement window is the whole declared window (BD-063).** `reserve_replacement` computes cumulative net changes over depletion in exact rationals. Negative net changes stay signed, and depletion follows the explicit source sign convention. The bases are attributable gold or GEO excluding acquisitions and divestments, in matching `oz`, `koz` or `Moz` with no implicit conversion. Each GEO year keeps its named deck, and already-converted GEO is never converted again. Source periods, hashes, publication chronology, unique cells and reader roles are rechecked. Annual printed sums and separately cited aggregate totals keep their own points and closed half-step enclosures, and their bounds intersect into the joint ratio enclosure. Disjoint constraints refuse with all the evidence, without replacing either point. Rounded headlines are assessed for interval compatibility; approximate language stays unassessed, with no invented tolerance. Missing, duplicate, mismatched, zero-crossing-denominator or overflowing inputs refuse. `crates/xtask/testdata/reserve_replacement_unit_tests.rs` (`ratio_of_cumulative_amounts_preserves_negative_net_changes`, `separate_rounded_totals_narrow_bounds_without_overwriting_annual_points`, `contradictory_totals_refuse_with_all_source_evidence`, `approximate_language_gets_no_invented_tolerance`, `sign_convention_is_explicit_and_zero_crossing_denominator_refuses` and `geo_retains_each_named_deck_without_reconverting_reported_values`) and `crates/xtask/tests/reserve_replacement_report.rs`.
  DESIGN (BD-063): binding uses document, quantity and exact period, so comparative years and the aggregate
  window can share printed quantity labels. Other-period readings cannot supply a missing annual operand.
  Refusal evidence can retain such candidates for diagnosis. Source Claim identities bind the period, and
  changing it fails source-bound recomputation. Direct controls in `reserve_replacement_unit_tests.rs`:
  `comparative_quantity_labels_keep_signed_years_aggregate_bounds_and_distinct_claims` and
  `comparative_period_binding_never_borrows_a_year_or_accepts_same_period_ambiguity`.
- **A derived quarter keeps both operands' displayed uncertainty (BD-345.S4).** A printed value `v` with positive step `s` is the closed enclosure `[v−s/2, v+s/2]`, and subtraction is `[a.lo−b.hi, a.hi−b.lo]`. Every admitted cumulative/prior pair is assessed. A draft is `Derived` only when its own displayed enclosure contains every pair's enclosure and the competing assertions for each cumulative period share a common interval. Numeric agreement never selects a source vintage. `cumulative_rules_preserve_exact_rounding_and_signed_zero_results`, `every_competing_pair_is_retained_and_a_matching_vintage_never_wins_a_tie` and `missing_or_unusable_members_and_incompatible_series_refuse_positive_derivation`.
- **A quarter sum needs complete, disjoint quarters of one series (BD-345.S4).** Issuer, subject, scope, metric and unit, explicit ownership and calendar year must match. Closed source bounds add in exact rationals and keep their signs. `quarter_sums_require_complete_disjoint_half_or_full_year`, `different_basis_unit_scope_and_year_do_not_mix`, `addition_propagates_rounding_and_keeps_zero_as_a_real_observation` and `canonical_but_unusable_and_placeholder_inputs_never_become_summed_amounts`.
- **The current reserve row is the latest eligible filing, and nothing falls back silently (BD-335).** Only registered MD&A and AIF documents supply current rows, chosen by the latest declared publication date. Declared rows are considered before reading availability, so an unusable newer filing blocks fallback to an older one, and same-date filings stay ambiguous. Investor decks only cross-check. Partner filings and technical reports are refused as implicit issuer filings. All supplied earlier vintages stay visible. The economic key (issuer, subject, reserve year, item, metal, unit, ownership and contained or recoverable support) excludes the deck. A quoted deck binds positive agreed gold and copper price readings from the same document, with their period, basis, units and citations. A different or unstated deck gives a named comparison state and asserts no reserve restatement. Comparable rows intersect their exact declared rounding intervals and keep open ends. `latest_filed_row_wins_and_later_deck_never_replaces_it`, `missing_new_value_or_deck_price_blocks_silent_old_filing_fallback`, `same_date_filings_remain_ambiguous_even_with_one_unusable_row`, `deck_change_updates_current_without_claiming_a_reserve_restatement` and `half_open_tie_bounds_do_not_report_false_compatibility`.
- **A GEO reserve check keeps the stated deck (BD-340.S4, BD-070).** Three source-verified amounts share document vintage, subject, reserve item and year, period, ownership and support. Gold and GEO are in Moz and copper in Mlb, with no implicit conversion. The declared convention controls the stated-deck result, and proper fits, tie-only contact and empty intersections stay distinct. Candidates need independently bound prices but not their unrelated reserve amounts. Missing candidate prices prevent discovery and keep every named source and any usable stated-deck result. Identical parameter keys keep every provider, and distinct equal-ratio decks stay ambiguous. A found key depends on the supplied candidate set. It is never a correction, a claim about the issuer's calculation or a document-wide convention. `crates/xtask/testdata/reserve_geo_unit_tests.rs` (`cited_conversion_and_alternative_deck_findings_do_not_replace_the_stated_deck`, `equal_ratios_remain_ambiguous_and_identical_parameters_keep_every_source_provider`, `missing_or_unusable_amounts_and_prices_never_create_a_unique_finding` and `alternate_convention_does_not_override_the_declared_document_convention`).
- **A reserve report binds everything it was given.** A registry-wide refusal binds all supplied declarations, documents and raw and admitted readings in a canonical input digest, keeping duplicates, so a change to a rejected input changes the digest. `inputs_are_order_invariant_and_rejected_metadata_remains_digest_bound`, `registry_refusal_binds_invalid_declarations_documents_and_raw_and_admitted_values`, `registry_refusal_fingerprint_includes_identities_and_preserves_duplicates_and_order` and `geo_checks_are_order_invariant_and_bind_candidate_evidence_and_membership`.
- **The mirror works on one common 100% quantity (BD-346.S3).** Scale identities express it; the existing exact feasibility solver and independent checkers produce a witness or exclusion certificate. Fixed tolerances and inferred partner shares are absent. At least two reporters are required, but their shares need not sum to one. The nonnegative physical domain is explicit for gold: a printed zero keeps its original negative-to-positive rounding box, while the common interval is intersected with `x >= 0` and the reported witness is checked there. Canonical tags bind reporter identity, numeric source anchor, operation membership, inclusive validity dates and the exact typed quantity. Inputs, normalized Claims and proof cells share one sorted order, and minimal-source indices address that order. Conflict sets' disjoint normalized intervals independently establish minimality; an incomplete blame search remains explicit.
- **Capital compares only on equal stated bases (BD-346.S4).** Missing or unequal definitions need an explicit bridge and refuse here. Signed capital corrections are kept, with no physical-zero floor. `compare_capex` keeps the three independent half-step line checks apart from the declared `ComponentSum` joint assessment. The joint model needs each reporter's complete, unambiguous triple on one ownership basis, checks displayed total = displayed sustaining + displayed project, and takes the true total's bounds from the component boxes. It never selects a construction to rescue an instance. A missing triple or an ambiguous line on any reporting ownership basis leaves the joint assessment explicitly unavailable, even when another complete triple exists for that reporter. Gold value tags are unchanged; capital tags also bind the stated basis and its source. `mirror::capex::tests`: `same_basis_capex_retains_units_citations_and_signed_amounts`, `capital_basis_is_required_cited_and_cannot_be_silently_bridged`, `capex_sum_identity_sustaining_plus_project_has_checked_witness`, `independent_line_agreement_cannot_hide_a_joint_footing_conflict`, `component_sum_uses_component_rounding_not_the_total_half_step`, `incomplete_ownership_triple_is_explicit_and_input_order_is_immaterial`, `independently_rounded_capital_components_preserve_known_truth` and `a_complete_attributable_triple_cannot_hide_ambiguous_full_basis_lines`.

## 5. Refusals
`lmdi`, `lmdi::waterfall`, `guidance`, `guidance::quarters`, `capacity`, `recovery`, `public_derivation`, `definitions::claims` and `definitions::geo` refuse with these codes:
- **`FMINE-REF-102`** (support mismatch; exit 3): a non-aggregate or invalid month support, or periods that do not line up. From `guidance`, `quarters`, `capacity`, `recovery`, `public_derivation`, `definitions::claims` and `definitions::geo`.
- **`FMINE-REF-103`** (non-additive average; exit 3): additivity that does not match the quantity. From `guidance`, `capacity`, `recovery`, `public_derivation`, `definitions::claims` and `definitions::geo`.
- **`FMINE-REF-104`** (non-identifiable attribution; exit 3). From the waterfall: a sold-ounce box that touches zero, unmatched or ambiguous line identities, or lines that do not sum to the cost. From `recovery`: a denominator box that touches zero, fewer than three annual observations, or a duplicate year. The zero-denominator and too-few-rows cases use the nearest code.
- **`FMINE-REF-105`** (basis mismatch; exit 3): a kind, unit, subject, ownership or AISC-definition mismatch, or repeated history ids. From every Claim kernel, and from the waterfall for unequal bases. `guidance` also uses it for an attributable share outside (0, 1].
- **`FMINE-REF-107`** (undeclared unit, basis or time zone; exit 3): an undeclared subject or definition, or an unprinted waterfall basis. From `guidance`, `capacity`, `recovery`, `public_derivation`, `definitions::claims`, `definitions::geo` and the waterfall.
- **`FMINE-REF-108`** (assay lookahead; exit 3), used for time order: a history at or after the guidance year, or a quarter that does not follow every training year. From `guidance`, `quarters` and `recovery`.
- **`FMINE-REF-109`** (outside physical domain; proposed, exit 3). From the legacy LMDI: a non-positive or non-finite input, or recovery above one. From the waterfall: a negative half-step, or a share outside (0, 1]. From the Claim kernels: reversed bounds, or a value outside its domain.
- **`FMINE-REF-201`** (no claim in domain; exit 3): a missing source locator or digest, a history with no id or no quarters, or no operands. From the waterfall, `guidance`, `quarters`, `capacity`, `recovery`, `public_derivation`, `definitions::claims` and `definitions::geo`.
- **`FMINE-REF-202`** (not observable; exit 3): an input whose state is neither `Known` nor `Estimated`. From `guidance`, `capacity`, `recovery`, `definitions::claims` and `definitions::geo`.
- **`FMINE-REF-203`** (outside AOA; exit 3).
  - From `guidance`, `capacity` and `recovery`, for an open interval bound. The kernels need closed rounding bounds. This is the nearest code.
  - From `AiscConsolidationBridge::verify_rollup`, when the numerator gap exceeds 0.5 $M (Validity domain).
- **`FMINE-REF-204`** (unbudgeted unknowns; exit 3): a UU term with an unnamed field or a negative or non-finite downside, or one UU id with two definitions. From `definitions::claims` and `definitions::geo`.
- **`FMINE-REF-205`** (calibration required; exit 3): an input that failed calibration. From `guidance`, `capacity`, `recovery`, `definitions::claims` and `definitions::geo`.
- **`FMINE-REF-207`** (numerical certificate failed; proposed, exit 3): exact overflow, a failed witness or certificate, an invalid enclosure, or a failed closure. From every Claim kernel, both LMDI paths, `quarters` and `mirror::capex`.
- **`FMINE-REF-208`** (source cell unusable; proposed, exit 3): a placeholder input. From `guidance`, `capacity`, `recovery` and `public_derivation`.
- **`FMINE-REF-301`** (MNPI wall; exit 7): a private source. From `public_derivation` and `mirror`.
- **`FMINE-REF-502`** (stale anchor; exit 6): a stale input. From `guidance`, `capacity`, `recovery`, `public_derivation`, `definitions::claims` and `definitions::geo`.
- **`FMINE-REF-507`** (frozen record mutation; exit 6): a source Claim whose metric or value differs from its canonical identity. From `public_derivation`, `mirror`, `definitions::claims` and `definitions::geo`.

The worksheet parsers, `definitions::worksheet` and `definitions::geo::worksheet`, also refuse an oversized, malformed or incomplete worksheet with `FMINE-REF-506` (input missing or unreadable), and a digest that does not match its bytes with `FMINE-REF-505` (digest mismatch).

`mirror` refuses unsupported cost definitions/kinds, unequal assets and invalid shares (`105`), unequal periods or invalid dates (`102`), missing/unequal operation perimeters or validity straddles (`104`), missing numeric/context citations (`201`), private sources (`301`), placeholders (`208`), stale/unknown/conflicted/failed-calibration inputs (`502`/`202`/`205`), and mutated canonical Claims (`507`). Reversed bounds or negative physical-gold midpoints refuse (`109`); signed capital amounts stay valid. Missing, unstated, uncited or mismatched capital timing or lease definitions refuse (`104`), and mismatched capital scope or monetary units refuse (`105`). There is no accounting-basis adjustment in the capital API. Open source bounds refuse (`203`). Arithmetic overflow/checker failures refuse (`207`); solver limits remain `Indeterminate`. `mirror::transcriptions::bind` refuses mismatched numeric or ownership document names, hashes and pages before construction.

`roll_forward` does not refuse a table for one bad identity. A missing, ambiguous or incompatible member keeps an `IdentityRefusal` with its available evidence, and independent complete identities still run. `cutoff::source` keeps each refused row in `TableReport.cutoffs` with its available evidence, and a refused row makes no numeric Claim; a registry-wide failure refuses every cut-off row. `reserve_replacement` keeps a refused series as a `SeriesRefusal` with all its evidence, and `reserves::geo` keeps a refused check inside its `GeoCheckReport`.

`roll_forward::quarter` reports, rather than raises:
- **`Refused`** for malformed or duplicate source identities, unequal semantic series, unusable admitted values, non-positive precision, unsupported cumulative periods, checked arithmetic overflow, or more than 4,096 candidate pairs;
- **`NotAvailable`** when either period is missing;
- **`PrecisionNotEstablished`** when the enclosures overlap but the draft's precision is not reached;
- **`ConflictingDerivations`** for mutually inconsistent period assertions or differing pair conclusions;
- **`Contradicted`** when every pair's enclosure is disjoint from the draft's.

A dash is never zero, signed differences stay signed, and no failure selects a numerically convenient subset. Source identity and publication-cut admission are the adapter's duty.

`reserves` refuses a row as a `ReserveRefusal` kept in the report: an unsupported source role, a wrong price, unit, period, reader or document metadata (`unsupported_sources_are_refused_and_deck_only_has_no_current_row`, `source_guards_reject_wrong_prices_units_periods_readers_and_metadata`).

The other modules have local errors with no refusal code:
- **`CutoffError`**: `NonPositiveCost`, `NonPositivePrice`, `NonPositiveGuess`, `NonRepresentableInput`, `RecoveryOutOfDomain` and `NotConverged`.
- **`MetricFailure`**: `UnknownDefinition`, `NotACostDefinition`, `UnregisteredItem`, `NonPositiveOunces`, `AllocationRequired`, `AllocationNotApplicable` and `Exact`.
- **`CutoffFailure`**: `Registry`, `Row`, `Exact`, `NoPositiveNet`, `NoPositiveRecovery` and `Solver`. `fmine-cli` maps it to `FMINE-REF-506`.
- **`PriceDeck::barrick_reserve`**, **`compute_geo`** and **`ReserveReplacementBridge::compute`** emit typed `Refusal`s (`FMINE-REF-104`, `FMINE-REF-109`, `FMINE-REF-207`, `FMINE-REF-506`).

## 6. Determinism class
**DeterministicPerIsa** for the crate, the weakest of its files' `//! Determinism:` headers:
- **Exact:** `capacity.rs`, `definitions/claims.rs`, `definitions/geo.rs`, `definitions/geo/worksheet.rs`, `definitions/worksheet.rs`, `guidance.rs`, `guidance/quarters.rs`, `mirror.rs`, `mirror/capex.rs`, `mirror/transcriptions.rs`, `public_derivation.rs`, `reserve_replacement.rs`, `reserves.rs`, `reserves/geo.rs` and `roll_forward/quarter.rs`. These use checked rational arithmetic, canonical input tags and sorted identities. The Claim and GEO receipts bind inherited colour and UU metadata by its exact floating-point bits.
- **BitwisePortable:** `lmdi.rs`. Its two golden digests, `golden_digest_logarithmic_mean_10k` and `golden_digest_decompose_aisc_lmdi_10k`, agreed on x86_64-linux and aarch64-macos in CI run 41237993223 at 84f32ac (bd-hp2j.3) and on `wasm32-unknown-unknown` (`crates/xtask/tests/po_num_2_wasm32.rs`, `web/src/engine.test.ts`). `test_golden_digest_logarithmic_mean_10k` and `test_golden_digest_decompose_aisc_lmdi_10k` pin them.
- **DeterministicPerIsa:**
  - `lib.rs` has no cross-host digest test (plan §29.2, bd-hp2j.1);
  - `cutoff.rs`, `cutoff/source.rs` and `cutoff/source/claims.rs` have exact grades and bounds, but their solver cross-check uses floats;
  - `roll_forward.rs` table checks are exact, but its optional cut-off rows inherit that float cross-check;
  - `definitions.rs` is exact; `PriceDeck` and `compute_geo` also use exact `ExactQty` rationals;
  - `lmdi/waterfall.rs` has exact rates and additive bars, with portable-log LMDI enclosures;
  - `recovery.rs` has no cross-host test of its whole output, which includes square-root summaries.
- **The test files** `lmdi/waterfall/tests.rs` and `recovery/tests.rs` declare DeterministicPerIsa.

## 7. Evidence class of outputs
- **`guidance` and `capacity`** give `Derived`, met with every parent's class. So a result is never stronger than its weakest input. An issuer `Assertion` stays an `Assertion`. Epistemic status and state take the weaker of their parents'. Confidentiality is joined, and anchors, parent ids and UU terms are kept. The exact set lives in the value, so the representation is `Deterministic`.
- **`public_derivation`** keeps the parents' identities, source anchors, evidence, knowledge, confidentiality and UU terms. The result is arithmetic over assertions, never a new issuer disclosure or a physical truth. `WARNING` says so.
- **`definitions::claims` and `definitions::geo`** derive a Claim that inherits the weakest evidence and knowledge state and the joined confidentiality, includes every admitted parent and source anchor, and keeps consistent UU definitions. Claims imported from either worksheet stay `Assumed` and `Internal`, and GEO ones uncalibrated. `claims::NO_CLAIM` and `geo::NO_CLAIM` state the conditional reading.
- **`cutoff::source`** Claims stay issuer assertions. The result Claim keeps every input Claim as a parent with its source anchors, and rounding bounds are not confidence intervals.
- **`reserve_replacement`** Claims use an explicit `ClaimBasis`: registered issuer assertions remain
  `ISSUER`, while invented evidence remains `Assumed` and `Unknown`. The derived result retains every
  source Claim and locator/hash, the original signed amounts, named definitions/decks, distinct annual
  and aggregate points, joint rounding bounds and approximate-headline status. No calibration or reserve
  truth is asserted. Changing precision, dates or source bytes changes the derived identity even when
  the printed percentage is unchanged. Document authentication remains at the public CLI boundary.
- **`recovery`** starts from `ModelledUncalibrated`, `KnownUnknown(Parametric)` and `Estimated`, then meets its sources'. A model output is never calibrated here (NL-4). It adds one model UU term, named by `RULES_VERSION` and `MODEL_CAVEAT`. Price sensitivity additionally meets an explicitly `Assumed` price Claim; a declaration digest does not authenticate a commodity-market price.
- **`reserves`** rows keep their fields private and report a constant `EvidenceClass::ISSUER`, so relabelling cannot promote them. `reserves::NO_CLAIM` states that they are issuer assertions, not classified reserves; `reserves::geo::NO_CLAIM` says the same of the GEO checks.
- **`mirror`**'s normalized and common Claims retain immediate source parents, anchors, weaker evidence/knowledge/epistemics, and every distinct UU term, including different terms sharing a scenario id. No assertion is promoted. `mirror::transcriptions::bind` preserves the supplied evidence class.
- **The other outputs carry no Claim and no evidence class.** These are the root items, `definitions`, `cutoff`, both LMDI paths, `roll_forward` and `roll_forward::quarter`. `WATERFALL_NO_CLAIM`, `WATERFALL_RULES_VERSION`, `recovery::NO_CLAIM`, `roll_forward::NO_CLAIM`, `reserve_replacement::NO_CLAIM`, `quarter::WARNING` and `mirror::NO_CLAIM` state the descriptive reading. A `Conflict` or `Reproduced` cut-off state speaks to the registered inputs only, not to whether they suit the mine.

## 8. Validity domain
- **L-6 bare-`f64` status.** Zero `debt` rows remain in `registries/l6_allow.toml` and `registries/l6_struct_debt.toml` for this crate (`0` bare `f64` return types and `0` bare `f64` public struct/enum fields: `SiteAiscRow`, `AiscConsolidationBridge`, `CutoffSolution`, `CutoffError`, `LmdiState`, `LmdiWaterfall`, `BarPoint`, `Bar`, `Bridge::Lmdi`, `SquareRoot`, `logarithmic_mean`, and `logarithmic_mean_digest_inputs` all use `fmine_units::Qty<...>` markers, while `compute_geo`, `ReserveReplacementBridge::compute`, and `solve_cutoff_grade` take exact typed `ExactQty` wrappers). One `generic` parameter row remains in `registries/l6_allow.toml` for `lmdi::logarithmic_mean`.
- **`verify_rollup` checks the numerator only, to a fixed 0.5 $M.**
  - It compares the caller's site sum, plus L_corp if asked, with the caller's consolidated numerator. Either mode refuses on a non-finite gap or an absolute gap above 0.5 $M. The tolerance is fixed, not taken from a declared rounding construction.
  - It does not re-add the site rows, and does not check the L_JV sales, the consolidated sales, either AISC or the rounding bridge.
- **`compute_geo`** requires a non-empty `deck_id`, strictly positive prices (`FMINE-REF-109`), non-negative metal quantities (`FMINE-REF-109`), and refuses rational overflow (`FMINE-REF-207`).
- **`ReserveReplacementBridge::compute`** requires strictly positive `depletion` (`FMINE-REF-109`) and exact rational arithmetic (`FMINE-REF-207` on overflow). The metal basis remains caller-declared.
- **`solve_cutoff_grade`** takes exact typed inputs (`UnitCostPerTonne`, `NetMetalPrice`, `CutoffGrade`) and stops only when both the step and the final fixed-point residual fall below `1e-10` in grade units, within 100 iterations. `cutoff` holds it to the exact fixed point within `1e-6` g/t.
- **`definitions` takes the amounts as given.** The registry says what counts, not that an amount is right.
- **A cost receipt** is arithmetic over declared inputs. It is not an authenticated filing read, an independent completeness review, a cost-classification judgment or completion of the WGC real-data gate.
- **Production GEO** is conditional on one declared population and the named decks. A price-ratio difference establishes no physical production change, source accuracy, reserve classification or disclosure authority.
- **The legacy cut-off section** is source-unverified arithmetic over registered tokens: neither the report bytes nor independent readings are authenticated. **`cutoff::source`** reproduces stated technical-report assumptions. It is not an optimal operating cut-off, a reserve classification or completion of the real-data gate.
- **The legacy LMDI** is float. Its spend and sold ounces must share a scale. It encodes no units or basis, and its closure tolerance is 1e-9 USD/oz absolute.
- **The typed waterfall** fixes its units: $M, koz, thousand tonnes, g/t and a fraction. It checks that both periods carry the same basis tag, but cannot authenticate that basis. Its enclosures treat inputs as independent, so they over-enclose shared ones.
- **Guidance** works on closed intervals, with sales strictly positive, production at least zero and net AISC
  signed or zero. Its results are necessary arithmetic conditions, not forecasts or probabilities. `T1` is the
  supplied history only. `ExceedsEnvelope` says nothing about physical capacity. Signed product/frontier
  extrema, zero-crossing bounds and unchanged sales-domain refusals are checked in `guidance::tests`;
  `quarters::tests::signed_quarter_costs_preserve_spend_bounds_and_checked_joint_witnesses` checks the
  signed historical witnesses and exclusions against the original quarter equations.
- **Capacity** multiplies the three maxima. That gives an optimistic ceiling, not a plan. `NotExcluded` is not a feasibility witness.
  The copper required-grade result retains signed values and values above one: these describe an
  already-delivered requirement or an excluded scenario, not a proposed physical grade. The optimistic
  maximum need not be jointly attainable. Neither metal supplies a joint production/AISC witness.
- **Recovery** fits two descriptive annual models and applies them to quarters. Its enclosures cover input rounding, not sampling error. An extrapolated recovery outside 0–100% is kept as computed.
- **The PDF identity adapter (`roll_forward`, BD-340.S5)** verifies declared arithmetic of issuer assertions, not their truth or completeness. It never emits reserve classifications, selects a preferred filing/deck vintage, silently changes a printed sign, or supplies an issuer-attributed corrected figure. Synthetic E692-shaped arithmetic is a known-answer test of the binding; the authentic historical transcription and independent census gates remain open. Closed intervals are agnostic about ties; a named half-open convention is never changed to rescue a row. No file I/O occurs here: callers authenticate actual registered bytes and reader agreement before public use.
- **Reserve replacement** is not reserve validation. Actual file authentication and independent reader agreement remain the caller's duty.
- **The additive quarter kernel and the quarter sums** authenticate no workbook bytes, publication dates or ownership registry. The caller must admit all eligible evidence first. They give no probabilistic confidence, source ranking, implicit unit conversion, subtraction of non-additive rates, or permission to disclose. A non-obvious arithmetic consequence can itself be new information. These are exact arithmetic enclosures, not forecasts or confidence intervals.
- **`reserves`** is a projection, not a durable append-only store, a complete filing census or an `EstimateStatement`. A `reserves::geo` finding is conditional on the supplied candidate set.
- **The mirror** authenticates no filing bytes, human readership, publication date or issuer affiliation; its caller must bind those facts before supplying source Claims. It does not infer missing perimeters, aggregate incomparable operations, select vintages, invent an absent partner share, adjust capital definitions, infer cost-line bridges, transfer bridges between assets, or decide which reporter is physically correct. The independent total check and the joint total can differ, because `ComponentSum` uses the components' rounding bounds. Its transcription binding consumes already-agreed S0 rows, without authenticating bytes or publication availability; accepted rows alone cannot prove that an omitted rejection did not exist.

## 9. Oracles
- **Exact hand known answers**, all synthetic:
  - `synthetic_completion_known_answers_are_exact`;
  - `cod_01_ceiling_and_required_grade_are_exact`;
  - `independent_exact_fit_and_two_model_known_answers`;
  - `test_recovery_na_exact_signed_fallback_known_answer`;
  - `test_fixed_point_cutoff_grade_solver`;
  - `exact_constant_and_fixed_point_answers_keep_all_source_evidence` for `cutoff::source`;
  - the invented GB-27 fixture, `crates/xtask/testdata/production_geo.toml`: 3,860,000 and 3,640,000 GEO oz, a −220,000 oz difference from its reference (`gb27_preserves_physical_quantities_and_explains_only_the_price_ratio_difference`);
  - capital: a 101 total on 60 + 40 is a checked joint conflict although both reporters agree on every line. Conversely 1 + 1 = 2 and 2 + 2 = 4 admit true components 1.5 + 1.5 = 3 under `ComponentSum`, although the independently rounded total boxes do not overlap;
  - `roll_forward::quarter::tests`: four tests with independently calculated decimal half-step subtraction for Q2, Q3 and Q4, signed and zero results, a narrower draft precision, all competing pairs, input-order invariance, internally conflicting assertions even under a coarse draft, missing and invalid operands, ambiguous series, duplicate ids, unsupported periods and exact overflow. The T-layer source-to-lint controls separately exercise workbook display precision, source identity, dates, ownership and perimeter admission.
- **Independent readers.** `cost_receipts_pass_independent_fraction_and_source_checks` and `cost_library_and_binary_keep_identical_json_and_markdown` in `crates/xtask/tests/cost_worksheet_binary.rs` check cost receipts with independent fraction arithmetic and the CLI binary.
- **Public Claim derivations.** `crates/xtask/tests/public_lint_derivations.rs::derived_amount_claims` retains the seven direct public-API tests for exact quarter sums, overflow refusal, source admission and inherited evidence beside the source-to-command acceptance tests.
- **Exhaustive and independent checks.**
  - Integer enumerations: `historical_verdict_matches_exhaustive_discrete_continuations` and `small_point_histories_match_independent_integer_inequalities`.
  - Corner sweeps: `rounding_enclosures_contain_every_synthetic_training_and_operating_corner`, `all_synthetic_rounding_corners_are_enclosed_and_overflow_refuses` and the two waterfall corner tests.
  - `independently_rounded_capital_components_preserve_known_truth` compares 64 independently rounded attributable capital worlds with their generated exact truth.
- **High-precision known answers** for the logarithmic mean: `test_logarithmic_mean_high_precision_tiny_and_large_known_answers` and `test_logarithmic_mean_enclosure_known_answers_near_equality_and_tiny_scale`.
- **Seeded populations** from Philox streams: `test_cutoff_property_seeded`, `test_property_fallback_exact_random_lines_with_negatives`, `test_property_lmdi_order_independent_and_enclosure_contains_point` and the two golden digests.
- **The mirror (BD-346, `mirror::tests`).** Ten focused tests cover the exact three-source tie at 100 koz; the 1000/615/385 case; independent witness/certificate checks and corrupted proofs; minimal conflict pairs; zero's explicit domain; two 45% reporters and sold quantities; reporter-order/full-basis metamorphisms; dated scope and evidence/UU preservation; same document basenames across issuers; semantic, source, canonical-mutation and numerical-cap refusals. A separate integer-rounding oracle keeps the known truth inside the common interval for 256 synthetic worlds. This is not the full BD-346.S6 power study. Direct transcription-binding tests additionally check exact source/share Claims, and `mirror::transcriptions::tests` covers the capital keys.
- **The registries.**
  - `test_seven_corpus_cutoffs_e182_e184` runs every reference row of `registries/published_cutoffs.toml` and pins each row's state. It recomputes the registered tokens; it does not read the source report.
  - The `definitions` tests read `registries/metrics.toml`, including `test_price_decks_read_from_the_registry`.
- **FACT (bd-kr93.4).** The registered workbook check uses `repro/barrick/waterfall_census.py` to replay
  same-quarter gold-site AISC changes. Its standalone census preserves the historical E877 ownership
  test. The workbook check uses E860 for cost of sales. `repro/barrick/recovery_census.py` remains standalone.
- **No fixture** under `fixtures/`.

### Explicit copper cost bridges (BD-064 / BD-333)

DESIGN (BD-064/BD-333): gold waterfall `BasisTag::AttributableAggregate` names an authenticated
aggregate perimeter supplied by the source adapter. Empty or unequal perimeter identities refuse.
This basis always uses the signed additive accounting decomposition, even if physical factor values
are supplied, and never represents a single percentage or authorizes scaling site physical quantities.
The direct `aggregate_perimeters_force_exact_accounting_and_refuse_basis_substitution` control checks
independent exact cost/sales effects and preserves independently printed rate gaps.

DESIGN. `lmdi::waterfall::copper::decompose` compares two declared copper C1 or AISC periods in
USD/lb. Both must name the same definition, ownership basis and signed component population. Inputs
use USD millions and explicit sold pounds, million pounds or kilotonnes; conversion uses the exact
avoirdupois constant and scales rounding radii as well as values. Each component contributes its
cost change times the mean inverse sold volume, while the sold-volume effect uses mean total cost.
The exact rational bars sum to the recomputed rate change. Zero and negative net C1 costs remain
signed. Missing components are never substituted with zero, and unequal footings refuse.

Every bar retains its source locators and a conservative outward enclosure over independent rounding
boxes. Independently reported rates are optional and affect only the separate endpoint/difference
gaps; they never set the numerator or change a bar. This is an additive accounting comparison with no
causal attribution or inferred physical factorization. The caller authenticates source Claims and
the common accounting perimeter. Existing gold waterfall behavior and public-assurance roots are
unchanged.

Direct controls: `lmdi::waterfall::copper::tests` checks a hand-derived 6/5 to 3/2 USD/lb bridge,
exact unit and rounding-radius invariance, signed credits and C1 totals, all 64 component/sales
rounding corners, reversal, stable line order, missing/duplicate lines, basis mismatches and overflow.

## 10. Known gaps

- DESIGN (BD-342): gold TCC completion uses separate `TccUsdPerSoldOz` and `TccSpendUsdMillion`
  quantities over the existing exact sales-weighted kernel. Signed costs, rounded input intervals,
  distinct metric keys and original-quarter witnesses remain bound to the selected definition.
  TCC cannot borrow AISC rates or copper units; incompatible or missing definitions refuse. New
  TCC frames use version 4 while existing AISC/C1 frames retain their bytes. Independent controls
  cover exact signed spending/rate answers, incompatible definitions and checked joint witnesses.
  This arithmetic does not authenticate issuer accounting inputs or establish calibration.
- DESIGN (BD-346.S5): the bounded dollar-cost bridge has synthetic exact and source-loader controls in
  `metrics_mirror_cost_controls.rs` and `mirror_cost_oracle.py`. Authentic partner filings, complete
  accounting-definition equivalence, general policy bridges and the full BD-346 power/data gates
  remain separate work. Supplied common allocation policies are conditional inputs, not independently
  established equivalence, and bridges are never transferred between assets.
- DESIGN (bd-m23m). A cost worksheet may declare one calendar month as `YYYY-MM`.
  `CostReceipt::cost_expectation` emits the original canonical Rule tag, signed USD cents and
  whole sold units on that ownership basis for complete unallocated monthly gold TCC/AISC/AIC (oz)
  and copper C1/AISC (lb). Sub-cent numerators or fractional sold units remain exact in the
  receipt and yield no comparison value. `aisc_expectation` is restricted to `aisc@wgc-2018`.
- DESIGN (bd-m23m). The Q2 2026 issuer gold definitions use attributable ounces sold.
  Enter by-product credits, depreciation and each non-controlling interest (NCI) deduction as
  positive magnitudes. Keep other cash cost adjustments signed. Operating NCI enters TCC,
  sustaining NCI enters only AISC. Already attributed accounts need no second deduction.
  The interest identifies the declared population and never rescales the supplied lines.
  FACT (E831). See the workbook hash and row references in `tests/costs/carlin_q2_2026.toml`.
- DESIGN (BD-060/BD-061): the exact cost worksheet also admits copper pounds sold under the
  issuer-specific Q2 2026 C1 and copper AISC table definitions. Reconciliation deductions remain
  separate from by-product credits; co-product allocation removes only by-product credits.
  DESIGN (BD-273): an explicit inherited credit location is bound in the cost definition tag and
  receipt. Costs with embedded credits refuse any separate credit row, including a price-linked
  row. Explicit exclusions retain the original credit with zero contribution. Legacy definitions
  retain their original tags and treatment.
  DESIGN (BD-273): the worksheet uses exactly one sold or produced quantity on the basis inherited
  by the selected definition. Produced quantities have distinct Claim tags and JSON fields.
  Price-linked sales and the sold-unit calculator require sold quantities. The allocation metal
  must match the denominator metal. Source authentication, account classification, completeness
  and reproduction of rounded issuer rates remain separate.
  DESIGN (BD-273): a declared inventory policy governs signed, explicitly classified adjustment lines and
  the registered WGC stockpile and product write-down. Excluded amounts retain their input Claims at zero
  contribution. A supplied classified adjustment requires explicit treatment. Unflagged WGC rules keep
  their existing write-down treatment. An explicitly undeclared policy appears as JSON null when no
  classified adjustment is supplied.
  The invented example at `tests/costs/declared_copper.toml` gives C1 49/20 and AISC 3 USD/lb.
- **The old contract had the wrong registry lines.** It said Subsystem Enterprise and 16k/18k. The registry says Bullion and 18,000/21,000.
- **The old dependency list was wrong.** It omitted `fmine-registry`, which `cutoff` and `definitions` use. It listed `fmine-time`, which `Cargo.toml` declares but no source file uses.
- **The old contract named PO-MET-1 to PO-MET-8**, with PO-MET-6 used twice. The plan has none of them. The plan's rows are in Proof obligations.
- **The doc comment on `verify_rollup` now states the actual `0.5 $M` gap check** (the older contract's note about `L_corp != 0` was retired alongside the doc fix).
- **The old contract labelled 203 `ConsolidationBridgeMissing`.** No such key exists. The catalogue's 203 is `outside_aoa`, used here as the nearest code.
- **The published cut-offs E182–E184 are not yet reproduced from the source.** `cutoff` recomputes the registered tokens and says `source_verified:false`. `cutoff::source` supplies the source binding, but the authentic reproduction remains a separate data gate.
- **The old refusal lists were incomplete.** `guidance` also refuses 208, and `capacity` and `recovery` also refuse 107.
- **G-BULL-3 is only partly enforced.** `verify_rollup` checks one numerator layer, with the limits in Validity domain, and nothing calls it.
- **Made-up values.**
  - The rollup's 0.5 $M absolute tolerance.
  - `recovery`'s UU term sets `downside_exposure_usd_m` to 0.0 to mean "unquantified". The field is a bare `f64` in `fmine-claim`, so a consumer that sums downsides reads it as zero. Only the trigger text says otherwise.
  - `logarithmic_mean` returns NaN for a non-positive or non-finite input, rather than an error.
- **Two GEO paths and two reserve-replacement paths.** The root `PriceDeck`/`compute_geo` and `ReserveReplacementBridge` are now exact `ExactQty` + typed `Refusal` with zero L-6 debt, sitting beside the full Claim-level `definitions::geo` and `reserve_replacement` modules.
- **Much of plan §21.6 remains open.** The copper C1 table rule and the shared exact cost calculation
  accept supplied plans or actuals, including declared quantity/rate/fixed-cost drivers, but do not fit rates
  or authenticate accounting inputs. Capital-return arithmetic now supports explicitly stated earnings
  and capital-employed definitions; automatic financial statement reconstruction, cross-definition
  comparability and authentic issuer ROCE reproduction remain unestablished. The bounded single-driver
  fit below does not authenticate FA registers,
  infer driver measurement error, learn price-linked lines or establish prospective calibration.
- **Code with no caller outside this crate's tests:**
  - `AiscConsolidationBridge`, `PriceDeck`, `compute_geo` and `ReserveReplacementBridge`;
  - the legacy `LmdiState` and `decompose_aisc_lmdi`;
  - the single-period `compare_history` and `check_witness`.
  - `solve_cutoff_grade` runs only inside the cut-off cross-checks.
- **Codes are not used the same way.** An attributable share outside (0, 1] gives 105 in `guidance` but 109 in the waterfall.
- **No cross-host digest** for `lib.rs`, `cutoff`, `cutoff::source`, the typed waterfall or `recovery`.
- **The real-data gates are open.** Actual FY2023–FY2025 partner-source reproduction, the full synthetic power gate (BD-346.S6) and partner-filing capital coverage remain separate BD-346 work. The cost receipt does not complete the WGC real-data gate.
- **The quarter work does not close the wider gates.** The additive quarter kernel and the quarter sums do not close the general derived-identity or the independently labelled disclosure-lint assessment gates.
- DESIGN (BD-059/BD-345): `public_derivation::quarter_rate` derives a closed quarterly gold AISC/TCC/CoS
  or copper AISC/C1/CoS enclosure from two cumulative rates and their own sold-metal quantities.
  Gold uses koz; copper requires explicitly printed Mlb, with a separate derivation rule and no inferred
  production denominator or tonne/pound conversion. The exact 16-vertex calculation
  preserves sales-variable dependence in numerator and denominator; both cumulative sales and their entire
  difference must be positive. Signed rates retain their signs. The source adapter owns calendar, filing,
  site, ownership and metric compatibility; the Claim wrapper retains all four parents, anchors, weakest
  evidence and explicit same-definition assumptions. Two exact kernel controls and the independent
  HTML Fraction oracle cover arithmetic, source binding and refusals. Existing gold rule identities remain
  unchanged. This conditional arithmetic does not
  establish accounting-definition equivalence, credit treatment, real-issuer acceptance or calibration.

- `public_derivation::quarter_rate::derive_period` checks that two, three or four quarters
  exactly cover H1, 9M or FY. It bounds the sales-weighted rate over the quarter sales vertices
  using the printed lower and upper rates, and binds every quarterly rate and sales Claim.
  `derive_period_from` also accepts quarter-matched release evidence certified by the source adapter.
  Its rule ID and assumption distinguish a multi-filing derivation from the single-filing result.

## 11. Public API

DESIGN (BD-061): `definitions::capital_return` exposes `TaxBasis`, `CapitalBasis`, `Annualization`,
`Applicability`, `Definition`, `Scope`, `Amount`, `InputValue`, `SourceRecord`, `Input`, `Enclosed`,
`CapitalBase`, `Summary`, `CapitalReturnReceipt` and `evaluate`. The receipt exposes immutable source,
capital-base and result Claims, `digest`, `to_json` and `to_markdown`. `source::bind` accepts one filing's
agreed role readings; `source::{quantities, valid_series}` define the source selectors.
`worksheet::evaluate` accepts the strict source-hashed declaration. Calendar windows are within one
year (1900–9999); fiscal years spanning December, time-weighted capital trajectories, automatic earnings
adjustments, FX/ownership bridges and cross-definition ranking remain outside this slice. Synthetic
known-answer and adversarial controls are in `definitions/capital_return/tests.rs`; actual command
and authenticated invented-filing controls are in `fmine-cli/tests/capital_return.rs`.

DESIGN (BD-061, plan §21.6): `definitions::driver::fit` estimates one cost pool as fixed USD plus
USD per declared driver unit × quantity, using exact centered OLS on 3..128 disjoint equal-duration
periods. Each observation is a source-bound Claim with an explicit accounting certificate reference
and declared availability period. Issuer, site, ownership and accounting basis must agree; observations
must be available by the declared information cut, before the target. Constant drivers refuse 104.
Target quantities must lie inside declared nonnegative driver limits, themselves inside observed extrema;
calendar extrapolation refuses too. Unsupported units, stale or mutated Claims and arithmetic overflow
refuse. Signed observed costs, fitted intercepts, rates and residuals are preserved, never clipped.

The immutable receipt retains every observation, fitted value and residual, residual degrees of freedom,
SSE, residual variance, full intercept/rate covariance and fitted-mean/new-observation variances. These are
algebraic estimates conditional on declared iid homoskedastic cost errors and fixed driver quantities,
not calibrated uncertainty or empirical coverage; zero SSE is not proof of certainty. Model evidence is
capped by ModelledUncalibrated and knowledge by Estimated, with source confidentiality and ancestry retained.
Exact mean costs cross the existing Money boundary once under explicitly declared nearest-even rounding;
both the unrounded mean and rounding difference remain in the receipt. `predicted_line` supplies the
existing cost-definition evaluator with a source-bound signed line, without changing classification rules.

`definitions::driver::worksheet::evaluate` admits source-hashed `fmine.cost-driver.v1` text up to 1 MiB;
all worksheet observations remain Assumed and Internal. The existing CLI exposes it through
`metrics cost --fit-driver FILE`. The option may be repeated for up to 64 explicitly named cost pools.
`worksheet::evaluate_with_fitted_driver` retains its single-card API;
`worksheet::evaluate_with_fitted_drivers` admits the complete card population through the same cost
definition owner. Each history's explicit `item` maps to exactly one pool. Duplicate paths or pool names,
overlaps with direct or declared-driver lines, incompatible scopes and cards excluded by the selected
definition refuse the complete calculation. A zero fitted cost is still an included line, not an unused
card. Every admitted pool retains its own exact mean, explicit one-time monetary rounding, original
history, accounting references, fit Claim and predicted-line Claim. Argument order does not change the
cost receipt or CLI report. Single-card JSON retains `fitted_driver`; multiple cards use `fitted_drivers`
in item order. Markdown renders every model. Individual fitted variances are not summed: joint cost
uncertainty is explicitly unestimated because cross-pool error dependence is undeclared. The extension
does not infer independent errors, a multivariate fit or calibrated cost forecasts.
Synthetic `tests/costs/fitted_driver.toml` fits fixed USD 150 and rate 9/5, predicts USD 600 at 250 dry tonnes,
and has residual variance 9000, mean variance 2250 and new-observation variance 11250 USD². Focused exact
known-answer, source-mutation, sign, monetary-rounding, rank/domain and scope/time tests accompany this
owner; `xtask/tests/cost_worksheet.rs` exercises the CLI-to-AISC path. This slice supplies no certified
accounting data, multivariate/price-linked fit, driver-error model or frozen prospective forecast.

The invented second pool in `tests/costs/fitted_labour_driver.toml` fits `50 + 6 × hours` and predicts
230 USD at 30 hours. `tests/costs/fitted_multi_costs.toml` combines those two fitted pools with a declared
25 USD driver line, 100 USD leases and 100 USD credits: 855 USD / 100 sold ounces = 171/20 USD/oz.
Direct controls retain every ancestor, preserve the one-card result and permutation invariance, check
separate rounding and source-byte sensitivity, reject duplicate/unused/incompatible cards, and
exercise existing copper C1 and co-product allocation rules. The command controls verify complete
JSON/Markdown output, every retained source, a change to the second pool, missing history files and
whole-plan refusals. The declared completeness flag remains an assumption about the supplied population;
the calculation cannot establish that a real accounting cost pool has not been omitted.

- **`consolidation`:** `RATE_RULES_VERSION`, `Printed`, `Column`, `Table`, `Difference`,
  `RateComparison`, `Comparison` and `compare`. `Table` and `Comparison` expose `canonical_tag`;
  comparisons cross the API in a Claim. Direct known-answer and signed source-box enclosure tests are
  `consolidation::tests::signed_rate_bridge_has_exact_known_answers_and_rounding_bounds`,
  `marginal_rate_bounds_enclose_every_signed_source_box_corner` and
  `unavailable_rate_domains_keep_the_dollar_comparison_and_bind_the_refusal`.
- **Root:** `UsdMillion`, `SalesVolume`, `CostPerUnit`, `CutoffGradeScalar`, `RecoveryRatio`, `GoldKoz`, `CopperMlb`, `ReserveMoz`, `UnitCostPerTonne`, `NetMetalPrice`, `CutoffGrade`, `SiteAiscRow`, `AiscConsolidationBridge::verify_rollup`, `PriceDeck` with `barrick_reserve(year)`, `GeoBreakdown`, `compute_geo`, `ReserveReplacementBridge::compute`, `CUTOFF_MAX_ITER`, `CUTOFF_TOL`, `CutoffSolution`, `CutoffError` and `solve_cutoff_grade`. The root re-exports `SpendAmount`, `HeadGrade`, `LogMeanValue`, `LmdiState`, `LmdiWaterfall`, `decompose_aisc_lmdi` and `logarithmic_mean`.
- **`definitions`:** `bundled_registry`, `CostLine`, `MetricFailure`, `AllInCost`, `all_in_cost_per_oz`, `Project` and `is_non_sustaining`.
  - `CostUnit`, `UnitCost` and `cost_per_sold_unit` use explicitly typed gold-ounce or copper-pound
    sold denominators; negative credits/deductions and incompatible registered units refuse.
    `claims::CostSummary` retains `unit`, `quantity_sold`, `primary_metal_share` and `usd_per_unit`.
  - `claims`: `INPUT_METRIC`, `OUTPUT_METRIC`, `NO_CLAIM`, `Scope`, `DeclaredDriver`, `CostValue`, `CostInput`, `Treatment`, `Contribution`, `CostSummary`, `CostReceipt`, `definition_tag` and `evaluate` (BD-061).
  - `worksheet`: `SCHEMA` (`fmine.cost-worksheet.v1`) and `evaluate`, with JSON and Markdown rendering (BD-061).
  - `geo`: `INPUT_METRIC`, `OUTPUT_METRIC`, `NO_CLAIM`, `MAX_DECKS`, `Metal`, `Scope`, `DeckKey`, `PriceDeck`, `GeoValue`, `GeoInput`, `Contribution`, `DeckResult`, `GeoSummary`, `GeoReceipt` and `evaluate`; `geo::worksheet`: `SCHEMA` (`fmine.geo-worksheet.v1`) and `evaluate` (BD-062, GB-27). `geo::source`: `SCHEMA` (`fmine.production-geo.filing.v1`), `INTERPRETATION`, `valid_series`, `quantities`, `period`, `evaluate`, and `Report` with `receipt`, `digest`, `to_json` and `to_markdown`.
- **`cutoff`:** `CUTOFFS_SCHEMA`, `CUTOFFS_REGISTRY`, `CutoffFailure`, `Printed`, `GradeUnit`, `Recovery`, `CutoffCase`, `CutoffState`, `CutoffReport` with `to_json`, `reproduce`, `parse_cases`, `CutoffSection` and `section`. `cutoff::source`: `NO_CLAIM`, `ROUNDING_RULE`, `SourceRow` with `claims` and `check_claims`, `SourceReport` with `digest`, `to_json` and `to_markdown`, and `assess` (BD-274).
- **`lmdi`:**
  - `LmdiState`, `LmdiWaterfall` with `sum_of_factors`, `logarithmic_mean` and `decompose_aisc_lmdi`;
  - `LMDI_DIGEST_KEY`, `logarithmic_mean_digest_inputs`, `digest_logarithmic_mean`, `golden_digest_logarithmic_mean_10k`, `digest_decompose_aisc_lmdi` and `golden_digest_decompose_aisc_lmdi_10k`;
  - from `waterfall`: `PrintedQty`, `Factor`, `BasisTag`, `WaterfallPeriod`, `BarPoint`, `Bar`, `RateReconciliation`, `Bridge` with `bars` and `gap`, `decompose_aisc_waterfall`, `WATERFALL_RULES_VERSION` and `WATERFALL_NO_CLAIM`.
- **`guidance`:**
  - `Ownership`, `Period`, `QuantityKind`, `Quantity` with `canonical_tag`, `CompletionInputs`, `FrontierPoint`, `SpendingRequirement`, `CompletionReport` and `complete`;
  - `HistoricalContinuation`, `CompletionWitness`, `ContinuationCheck`, `EnvelopeTier`, `HistoryVerdict`, `HistoryReport`, `check_witness` and `compare_history`;
  - `quarters`: `QuarterlyHistory`, `WindowTotals`, `QuarterWitness`, `QuarterlyWitness`, `CheckedCertificate`, `QuarterlyCheck`, `QuarterlyHistoryReport`, `aggregate_quarters`, `check_quarter_witness` and `compare_quarters`.
- **`capacity`:** `PhysicalKind`, `PhysicalLimit` with `canonical_tag`, `CapacityLimits`, `CapacityVerdict`, `CapacityReport` and `compare_production`.
- **`recovery`:** `RULES_VERSION`, `NO_CLAIM`, `MODEL_CAVEAT`, `TailsPercentSd`, `QuantityKind`, `Quantity`, `TrainingRow`, `OperatingRow`, `Estimate`, `SquareRoot`, `Fit`, `Model`, `ModelProjection`, `Projection`, `fit` and `project`. It re-exports `Ownership` and `Period` from `guidance`.
- **`recovery::sensitivity`:** `RULE`, `NOTICE`, `CopperPrice`, `Sensitivity` and `assess`; prices provide
  `canonical_tag` and `declared_claim`, and derived sensitivities provide `canonical_tag`.
- **`roll_forward`:** `SCHEMA`, `NO_CLAIM`, `assess`, `assess_with_metrics`, `TableReport` (with `cutoffs`), `SourceCell`, `ComponentCheck` and `IdentityRefusal` (BD-340.S5, BD-331.S7, BD-063).
- **`reserve_replacement`:** `SCHEMA`, `NO_CLAIM`, `Bounds`, `ExactValue`, `Reading`, `AnnualResult`, `Totals`, `AggregateResult`, `JointBounds`, `HeadlineState`, `HeadlineResult`, `SeriesResult`, `SeriesRefusal`, `SeriesAssessment`, `ReplacementReport` with `digest` and `to_json`, and `assess` (BD-063).
  Canonical APIs: `ClaimBasis`, `InputRole`, `InputClaim`, `ReplacementValue`, `ReplacementClaims::to_json`,
  `SeriesResult::{claims, check_claims}` and `ReplacementReport::claims`.
- **`roll_forward::quarter`:** `WARNING`, `Quantity`, `Printed`, `Observation`, `Status`, `Pair`, `Report` and `assess` (BD-345.S4).
- **`public_derivation`:** `INPUT_METRIC`, `SHARE_METRIC`, `OWNERSHIP_SCALE_RULE`, `OWNERSHIP_UNSCALE_RULE`, `WARNING`, `AmountKind`, `Amount`, `OwnershipShare`, `Rule`, `derive`, `ownership_scale` and `ownership_unscale` (BD-345.S4).
- **`reserves`:** `NO_CLAIM`, `ReserveKey`, `SourceRole`, `ReserveDeck`, `IssuerReserveRow`, `ReserveRefusal`, `CurrentSelection`, `VintageComparison`, `ReserveReport` and `assess` (BD-335). `reserves::geo`: `NO_CLAIM`, `GeoAmount`, `GeoDeckInput` and `GeoCheckReport` with `digest`, `to_json` and `to_markdown` (BD-340.S4, BD-070).
- **`mirror`:** `READING_METRIC`, `NO_CLAIM`, `Perimeter`, `MirrorMetric`, `MirrorQuantity`, `MirrorReading`, `MirrorCommon`, `MirrorReport`, `MirrorVerdict` and `compare` (BD-346). Capital (BD-346.S4): `CapexScope`, `CapexTiming`, `LeaseTreatment`, `CapexBasis`, `CapexReport`, `CapexJointReport` and `compare_capex`. `mirror::transcriptions`: `BoundReadings`, `bind`, `keys` and `period_label`. `bind(subject, period, kind, issuer, document, rows, evidence)` returns the separately cited ownership Claim, when needed, and source reading Claims. Capital keys are `capex_sustaining`, `capex_project` or `capex_total` with `_100_usd_m` or `_attr_usd_m`, the source unit is exactly `USD_m`, and the context needs `timing`, `leases` and the definition's own page, table, row and column.

## 12. Proof obligations
The plan defines no `PO-MET-*`. The old contract's PO-MET-1 to PO-MET-8 were local labels, and their properties are tested here (Invariants). The plan's §21.8 rows that touch this crate:
- **PO-PUSH-9** (plan and actual AISC use one `aisc()` and `rules_version`): not discharged. No such function exists.
- **PO-PUSH-10** (the plan-to-actual bridge sums exactly, and LMDI effects are order-independent): the LMDI half has property tests, `test_property_lmdi_order_independent_and_enclosure_contains_point` and `test_property_fallback_exact_random_lines_with_negatives`. There is no plan-to-actual bridge.
- **PO-BULL-1 to PO-BULL-4** belong to the FrankenAccounting bridge and GATE-BULL-02. None is discharged here.

Guards and gates:
- **G-BULL-3** is partly met by `verify_rollup` (Known gaps).
- **G-BULL-6** (no metric without `rules_version` and basis) is not enforced here. Rendering happens in `fmine-public`.
- **GATE-BULL-01** has no scorer in this crate. The crate supplies kernels only.
- **GATE-BULL-02 and GATE-BULL-03** need the FrankenAccounting book and a site pilot. Neither exists here.

### Declared project classification in cost worksheets

DESIGN (BD-060/061; plan §21.6): optional `project_cost` rows bind a registered project test and
explicit existing-operation or extension assumptions to each named USD cost. The shared
`definitions::project` owner recomputes both conditions, selects the sustaining/non-sustaining
line and retains the exact thresholds and input Claim. The selected cost definition must inherit
the declared classification rule. AISC excludes the four registered non-sustaining project lines;
AIC explicitly includes them through its existing child definition. Excluded amounts stay visible.

Unique project IDs retain separate contributions even when they map to one item. Direct, declared-driver
and fitted-driver amounts cannot overlap generated project items. Missing/inapplicable facts, unknown
rules, changed threshold bindings and incompatible cost definitions refuse. An absent cash time does
not become the explicit `never` assumption. Source anchors bind submitted field values and the actual
metric registry bytes. Inputs remain Assumed/Internal and uncalibrated; no accounting judgment,
completeness audit or authentic WGC example reproduction is inferred. The invented example is
`tests/costs/classified_projects.toml`; direct regressions are in the existing cost worksheet tests.
