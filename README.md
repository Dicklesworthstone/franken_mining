# FrankenMining

<div align="center">

[![Status](https://img.shields.io/badge/status-working%20CLI%20%C2%B7%20M0%20open-orange)](#honest-status)
[![Runtime pin](https://img.shields.io/badge/runtime%20pin-asupersync%200.6.2-6f42c1)](#oracles-and-pins)
[![Core](https://img.shields.io/badge/core-Rust%202024-b7410e)](#architecture)
[![Plan](https://img.shields.io/badge/plan-design%20and%20milestones-2ea44f)](COMPREHENSIVE_PLAN_FOR_THE_DESIGN_OF_FRANKENMINING.md)
[![License](https://img.shields.io/badge/license-MIT%20%2B%20AI%20rider-yellow)](LICENSE)

</div>

**FrankenMining is a system of record for how a mining company knows what it knows: from the first soil sample to
the board's capital decision, every number carries its evidence, its uncertainty and its track record.**

### Try a committee decision

**DESIGN.** In the fictional North Basin case the committee can order a concentrator drive, pay to hold
its delivery slot through an engineering review, or wait for the next slot. The first page compares
cash due today, exposure on cancellation, days of commissioning delay after schedule float, both treasury
checkpoints and the ability to fund a competing substation. Run it from the workspace root:

```bash
cargo run -p fmine-cli -- decide program tests/capital/executive_purchase.toml --format markdown
```

The same example gives Procurement two concrete negotiating terms. A replacement quote must come down
by $1 million **and** deliver 18 days earlier to preserve first ore and the substation. Treasury can afford
up to $500,000 for the existing hold at its stated exercise credit. That ceiling measures liquidity.
The supplier's quoted fee is $250,000.

If the supplier quotes a different price to exercise the hold, put that firm price in `[[hold]]` as
`exercise_price_usd = "20250000"` (whole USD before any credit). In the synthetic example this raises the
amount due at review to $20.25 million and cuts the affordable hold fee to $250,000. A one-dollar increase
in the exercise quote would displace part of the substation funding at the original hold fee. Omit the
field when the hold explicitly preserves the original order price.

If the supplier guarantees the quoted price and delivery slot through the order deadline without an
upfront commitment, declare `preserves_slot_through_expiry = "yes"` in the cited `[[order]]` row.
When that deadline reaches engineering review, the brief also compares waiting on the firm quote.
In the North Basin example, moving that deadline to `2030-03-22` with the guarantee lets the committee
pay nothing today, pay $20 million at review if proceeding, or decline at zero supplier cost.

Use `--json` for the full submitted worksheet, source digest, findings, comparison rows and procurement limits. The operator
declares source availability, payment terms and financial scope. An input dated after the meeting refuses.

Use `decide journal record` with the purchase worksheet and one of its displayed action IDs
(`order-now`, `defer-order`, `hold-slot` or `let-lapse`). Pin the new head to recover the original comparison and
your rationale after supplier terms change. The journal admits the worksheet once its decision date
has arrived in UTC. [Decision journal walkthrough](#retain-a-decision-and-its-original-evaluated-evidence)

The two-asset exercise and the independent controller arithmetic are in the [synthetic pilot](docs/delivery/EXECUTIVE_DECISION_PILOT.md).
Other worksheets compare [tenure options](tests/capital/executive_tenure.toml),
[attributable site offsets](tests/capital/executive_group.toml), [rehabilitation instruments](tests/capital/executive_rehabilitation.toml)
and [original capital estimates against closeouts](tests/capital/executive_estimates.toml).

### Can Treasury carry rehabilitation until collateral is released?

```bash
cargo run -p fmine-cli -- decide program tests/capital/executive_rehabilitation.toml --brief
```

In the synthetic North Basin worksheet, North cover returns $1.51 million net by year-end but needs
$900,000 before acceptance. Add `cash_headroom_usd = "750000"` to the dated `[[horizon]]` row.
East rehabilitation becomes the funded choice at $600,000 of cash needed. Its freed credit line and
surety capacity remain separate. Add `cash_repost_date = "2030-07-01"` to North's package to model its
$400,000 replacement cash posting ahead of release. North then needs $1.3 million before acceptance.
Separately dated debits are reserved before receipts on the same day. Pending releases contribute
no receipt to the funding check.

### Can the group hit its target with shared production capacity?

```bash
cargo run -p fmine-cli -- decide program tests/capital/executive_group.toml --brief
```

The synthetic North Basin group needs 1,000 attributable tonnes of additional copper. The individual
site ceilings allow 1,300. To model a shared allowance, add `shared_incremental_project_capacity = "900"`
to `[[group]]` and cite that common constraint in `common_capacity_basis`. The cap is for incremental
100%-project production in the same unit. It leaves existing site plans in place. The group can cover at
most 900 attributable tonnes of uplift, leaving a 100-tonne shortfall. At a cap of 1,000, the target is
attainable only with Mesa's intervention by its stated deadline of October 4. The calculation assumes
divisible increments and one unit of shared capacity per additional project unit.

```bash
cargo run -p fmine-cli -- decide program tests/capital/executive_group_shared.toml --brief
```

**INFERENCE from synthetic inputs.** With Mesa's revised ceiling, the target needs exactly 3,200/3
project tonnes of shared capacity. Mesa contributes 900 attributable tonnes if acted on by October 4.
Valley supplies the remaining 100 attributable tonnes from 500/3 project tonnes by October 15.
The submitted 1,060 project tonnes leave the group 4 attributable tonnes short. Raising the allowance
by 20/3 project tonnes makes this allocation feasible under the dated site ceilings. Enter **1,067**
as the smallest whole-tonne allowance the worksheet accepts that covers it. Full JSON carries the
exact fractions, the allocation, and the source rows. [Editable group worksheet](tests/capital/executive_group_shared.toml)

```bash
cargo run -p fmine-cli -- decide program tests/capital/executive_group_window.toml --brief
```

**INFERENCE from synthetic inputs.** With a larger Valley site ceiling and 1,667 shared project tonnes,
the group can wait until October 15. Waiting needs exactly 5,000/3 project tonnes at Valley's
60% interest. Acting by October 4 uses only 1,000 project tonnes at Mesa. Dropping the allowance to
1,666 moves the last feasible date back to October 4 because Valley alone would leave 2/5 of an
attributable tonne short. Both dates are inclusive and assume the stated allowance and site ceilings hold.

If the committee has a fixed meeting, add `review_date = "2030-10-10"` to the same `[[group]]`
row. At an allowance of 1,666 project tonnes, the brief names Valley as the remaining allocation
and asks for another 2/3 of a project tonne, or a total whole-unit allowance of 1,667, to cover the
2/5 attributable-tonne gap. A review after October 15 in this case leaves 1,000 attributable tonnes
short even with unlimited shared capacity. The review calculation assumes no intervention before
the specified meeting. The source cut remains the worksheet's `as_of` date.

### Can Treasury fund margin calls if a metal shipment pays late?

```bash
cargo run -p fmine-cli -- decide program tests/capital/executive_hedge.toml --brief
```

In this synthetic copper case, both collection dates leave the parent with $15 million on Friday.
Collecting three days late still leaves a $2 million shortfall at Wednesday's broker call, rising to
$4 million at Thursday's call **after** using the $3 million committed line. Tuesday is the last
collection date that preserves the $8 million cash floor under the buyer's after-call cutoff.
Alternatively, collecting $4 million on Tuesday and the remaining $7 million on Friday covers every call.
The treasurer can change the value date, cutoff, facility terms or daily flows and rerun the same paper.
Use `--format markdown` for the checkpoint ledger. The JSON includes both cash ledgers, the first and
largest shortfall, and the original source rows. All executive worksheets also accept `--brief`.
See the [treasury worksheet](tests/capital/executive_hedge.toml) and [worked cash calculation](docs/delivery/EXECUTIVE_DECISION_PILOT.md#shipment-settlement-and-hedge-cash-calls).

### At what metal price should a mine keep running or restart?

```bash
cargo run -p fmine-cli -- decide program tests/capital/executive_care.toml --brief
```

At **$11,000 per payable tonne** in the synthetic nickel example, the operating mine loses $1 million
through the June review. Suspending costs $2 million over the same period. Both leave $3 million of net
obligations at review, so continuing is ahead by $1 million. A mine that starts the quarter on care
would pay $3 million to restart and sell fewer tonnes during ramp-up. It should stay on care under these terms.

Continuing ties suspension at **$10,000/t**. Restarting ties staying on care at **$13,750/t**.
At today's $11,000/t, the largest upfront restart quote the committee could accept is **$800,000**,
a $2.2 million reduction from the submitted quote. One dollar more makes staying on care preferable.
The calculation also compares permanent closure from each starting state, including aftercare. Change
the transition cost, payable tonnes, remaining obligations or cash available today to see when the
choice reverses. Each state retains its losing and unavailable choices. [Editable nickel worksheet](tests/capital/executive_care.toml)

### Does one price deck change which investment leads?

```bash
cargo run -p fmine-cli -- decide program tests/capital/executive_deck.toml --brief
```

**INFERENCE from synthetic inputs.** Using its sponsor's gold prices, the higher-power upgrade leads by
**US$4,665.20**. Applying the same period-by-period gold prices to both options puts the base upgrade ahead by
**US$907.60**. The sponsor's extra US$15,000/kg in the first period accounts for the US$5,572.80 swing after
payability, flat royalties and the supplied scenario weights. The comparison covers two declared operating
periods on a common pre-tax ownership basis. The original plans, costs and discount factors stay fixed.
Holding cash is a third choice. Full JSON retains the original submissions, paired prices and both valuation
receipts. [Editable committee worksheet](tests/capital/executive_deck.toml)

For a committee decision record, run the same worksheet with `--json` and copy an ID from
`payload.journal_actions` to `decide journal record --action`. The ID binds the reviewed comparison
to the first listed investment, the second listed investment, or hold cash. A changed deck or source
calculation requires a fresh review. The pinned record retains the original worksheet, original and
repriced comparisons, paired prices, and SHA-256 hashes of the full source calculations. Keep the
original full export if the committee needs the nested source worksheets and cash flows.

### What could offset the loss from a plant interruption?

```bash
cargo run -p fmine-cli -- decide program tests/capital/executive_interruption.toml --brief
```

**INFERENCE from a synthetic policy.** Six outage days at US$1 million a day give **US$6 million in
economic loss**. The two-day wait leaves **US$4 million of eligible loss**. Subtracting the US$500,000
deductible before applying the limit yields a **US$3 million conditional recovery**. If the unresolved
exclusion applies, the conditional recovery is **zero**. Putting the limit first gives US$2.5 million
on the branch where the exclusion does not apply. The worksheet shows the dated clauses and which
unresolved inputs can narrow the recovery bounds. Treasury needs a separately confirmed payment
amount and date for its cash forecast. [Editable synthetic worksheet](tests/capital/executive_interruption.toml)

When loss changes as equipment restarts, use dated `[[loss_phase]]` rows in place of `[[loss_rate]]`.
The rows must cover the longest admitted outage, with no gaps or overlaps. Each row gives whole-day
offsets from occurrence (`start_day` inclusive, `end_day` exclusive), daily USD loss bounds and a
source available by the decision date. Day and rate bounds are independent in this worksheet.

```bash
cargo run -p fmine-cli -- decide program tests/capital/executive_interruption_phases.toml --brief
```

In this synthetic restart case, days 0–2 account for US$4 million of the same US$6 million total loss.
The two-day wait and five-day indemnity period leave only days 2–5 eligible, or **US$1.8 million**.
After the deductible, the conditional branch with no applicable exclusion is **US$1.3 million**.
The output shows each phase's economic and eligible amounts and its source line.

### Should we fund early works before the main approval?

```bash
cargo run -p fmine-cli -- decide program tests/capital/executive_permit.toml --brief
```

**INFERENCE from a synthetic copper project.** A 40-day clock plus a 10-day pause reaches April 1.
The stated terms still require written confirmation. A separate early-work offer requires **US$6 million**
and would leave **US$1 million above the Treasury floor**. If permission arrives in time to proceed, the work
adds **US$8 million versus waiting**. If the project cannot proceed in time, it loses **US$5 million**
after recovery. Break-even requires a **38.46%** chance of proceeding by May 10. The committee supplies
its own confidence and decides whether the offer merits that risk. The clock and reopen threshold are
declared terms for this scenario. [Editable synthetic worksheet](tests/capital/executive_permit.toml)

The staged capital optimizer can also enforce a main-work permit requirement in each scenario.
In the synthetic program, the US$6 million early commitment survives in both branches. Construction
is selected only where permission is documented at the April review. At equal illustrative weights,
that policy adds **US$1.5 million in expected net value** over the best precommitted program.
[Editable staged program](tests/capital/staged_permit.toml)

```bash
cargo run -p fmine-cli -- decide program tests/capital/staged_permit.toml --brief
```

The brief names the initial commitment, the actions and spending for each review outcome, and the minimum
cash headroom across the policy. Full Markdown and JSON retain every alternative and its state ledgers.

A miner's numbers are produced by a dozen systems that each pass along a single value and discard how sure they
were. The result is predictable:
- guidance that misses;
- reserves that reconcile badly;
- capital projects that overrun by a predictable amount;
- exploration budgets that cannot say what they have ruled out.

FrankenMining is built for integrated gold, copper, silver and tin producers.
- Every published metric is reproduced from cited sources.
- Reconciliation becomes a calibrated attribution of where metal goes.
- Every forecast is frozen before the outcome and scored after.
- Every material capital, reserve or dam decision gets a one-page DecisionCard. It shows:
  - the alternatives;
  - the probability-weighted outcomes;
  - the unknowns that would flip the call;
  - the cheapest way to learn more.

It never classifies a reserve, never signs a dam and never drives a truck. It makes the people who do those
things faster, better evidenced, and accountable to a track record.

It works alongside the systems a miner already runs (the ERP, fleet management, historians, laboratory and geology
tools), reading their exports and replacing none of them. It gives people and AI agents one checked, cited view
of the whole operation. See [Alongside your systems](#alongside-your-systems-and-a-nerve-centre-for-agents).

> **Not affiliated.** FrankenMining is an independent open-source project. It is not affiliated with, endorsed by
> or built for Barrick, Newmont or any other company named here. The demonstration lane uses public disclosures
> only: technical reports, quarterly Mine Stats workbooks and investor presentations, cited by file, page and
> cell.

---

## Desurvey acQuire exports with declared positional uncertainty

```bash
fmine drill desurvey --input tests/drill/acquire_synthetic.toml --cas /tmp/fmine-drill-cas --json
```

DESIGN (BD-188, plan §12.2): a collar/survey/assay export bundle now reaches usable Corebox geometry
through one command. [The synthetic declaration](tests/drill/acquire_synthetic.toml) supplies the
CRS, collar source, instrument, grid-bearing reference and one-sigma accuracies explicitly. Paths
are relative to the declaration. Tables may be CSV or explicitly named XLSX sheets. Choose
`survey_error_model = "random"` for independent station errors or `"systematic"` for errors shared
by stations of one instrument and run; the report retains the model's individual covariance terms.

JSON retains every station and assay endpoint, east/north/up coordinates and covariance, suspect
and extrapolation flags, exact assay readings, source row numbers, input hashes and export CAS roots.
Censored assays remain censored. A rejected source row refuses the complete projection and returns
the import diagnostics. A typed Claim per hole binds the inputs and interpretation registries.
These are Assumed, Internal, uncalibrated results under the declared first-order model; no lab
QA/QC, custody chain, qualified instrument model or authority-ledger record is inferred.

## Composite imported assays within geological domains

```bash
fmine drill composite --input tests/drill/composite_synthetic.toml --cas /tmp/fmine-drill-cas --json
```

DESIGN (BD-166, BD-188): the source importer, desurvey engine and domain compositor are connected
through a single command. [The synthetic manifest](tests/drill/composite_synthetic.toml) uses the
same explicit geometry declarations as desurvey, plus one `[[composite]]` policy and `[[domain]]`
runs covering each complete hole. The policy names the assay column, method, unit, basis, target
length and residual treatment: `keep`, `merge_below`, `drop_below`, or `distribute`. Merge/drop policies
also require `minimum_m`. Metre depths must resolve exactly to integer millimetres.

Composites never cross a domain contact. Below-detection observations remain `[0, DL]` bounds;
placeholders and unsampled gaps receive no numeric weight. Present source methods must match the
declaration, and an absent source method is explicitly marked assumed. The selected column must
have matching registered unit, basis and PointCore support. There is no implicit unit, basis or
method conversion.

Each output carries its actual support length, sampled and unsampled lengths, contributor overlap
lengths, a typed Claim, and desurveyed endpoints with positional covariance. Kept and dropped
residuals remain visible, and conservation includes both. Grade bounds describe sampled support;
they are not a statistical confidence interval or an estimate for missing core. The reported
conservation totals are in assay-unit × millimetres, not metal mass. Allocation is bounded to
20,000 pieces across all holes before the kernel runs.

## Screen a CRM batch on explicit uncertainty bases

```bash
fmine drill qaqc --input tests/drill/crm_batch.toml --format markdown
```

DESIGN (BD-167, BD-282): [the CRM worksheet](tests/drill/crm_batch.toml) declares the reference
material, lab, analyte, method, unit, certificate source, certified mean, certified within-lab
SD (`sigma_c`), certified between-lab SD (`sigma_l`), and independently supplied lab running
SD (`lab_running_sw`). Warning/failure multipliers and the bias-interval confidence level are
also explicit. Every observation has a unique sample ID.

The report scores every observation under all three SD bases, separately reports the CANMET
batch-mean check, and gives signed mean bias with a Student-t interval using the observed batch
sample SD. Warning counts include failures; individual states are exclusive. Comparisons use
computed binary64 values and strict exceedance, with no inferred decimal tolerance. The bias
interval conditions on independent normal replicates and a fixed certified reference; the supplied
certificate is not authenticated and its uncertainty is not added to that interval. Missing,
censored or invalid numeric observations refuse the whole assessment instead of being omitted.

JSON and Markdown retain source SHA-256, sample line locators, declarations, results and a typed
Assumed/Internal/uncalibrated Claim. These fixed-batch checks do not establish an anytime-valid
alarm, a complete assay QA/QC pass, custody, assay release or execution authority.

## Assess blank contamination and duplicate precision

```bash
fmine drill blanks --input tests/drill/blank_batch.toml --format markdown
fmine drill duplicates --input tests/drill/duplicate_batch.toml --json
```

DESIGN (BD-167, BD-284): these commands connect declared assay observations to the existing
`fmine-qaqc` engine. Each bounded worksheet names the analyte, method, mass-fraction unit, dry or wet
basis, evidence lane, source description, omitted uncertainty, and policy ID, version and source.
The policies and source descriptions remain unverified declarations. Every row retains its source
line, and the report and diagnostic Claim bind the complete source bytes.

Blank policies explicitly choose a detection-limit multiple, carryover **AND**, or carryover **OR**.
The preceding sample and grade are declared explicitly; laboratory processing order is not inferred.
Measured values, `<DL`, `>UL` and missing predecessors are assessed over their admissible ranges.
Results distinguish definite passes, confirmed contamination and indeterminate cases. Confirmed and
possible failure rates use every supplied blank in their denominator, with separate laboratory counts.
The [eight-row synthetic fixture](tests/drill/blank_batch.toml) gives 3 passes, 1 confirmed failure and
4 indeterminate results under its AND rule; switching the declared rule to OR gives 2, 4 and 2.

Duplicates are grouped by preparation stage and grade band within one declared lab and measurand.
Both sample masses and sample types are required. The report retains every pair, including censored,
zero/zero and mismatched-support exclusions; an all-censored group is unavailable. CV_AVR%, its derived
HARD/AMPD views and empirical pair summaries are reported separately. Thompson–Howarth requires at
least 50 usable pairs and an identifiable fit, retains its actual fitted/bin denominators, and is
labelled “assumes normal errors; optimistic.” Missing preparation stages remain unidentified. Stage
differences assume comparable populations and do not establish a causal geological/sampling nugget split.

## Replay sequential CRM monitoring

```bash
fmine drill monitor --input tests/drill/crm_monitor.toml --format markdown
```

DESIGN (BD-169, BD-283): a declared CRM stream now reaches the existing sequential e-process and
pattern monitors. The [synthetic worksheet](tests/drill/crm_monitor.toml) names a fixed external
reference, certified SD basis, policy version and all monitor parameters. Each ordered observation
produces a source-linked prefix result, log wealth and any new alarm. Two successive results beyond
2 SD, four beyond 1 SD on one side, sign imbalance and dispersion collapse remain separate findings.
Dispersion collapse is an integrity-review alarm, not a recalibration instruction.

Only the e-process threshold has an anytime-valid interpretation, conditional on the declared independent
Gaussian null and a policy fixed before observations. Repeated pattern and dispersion checks have no
combined false-alarm guarantee. Source chronology, certificate authenticity and policy preregistration
are not verified. These diagnostic commands leave their Claims Assumed, Internal and uncalibrated;
they write no assay release, InvestigationCase, custody or authority records.

## Fit left-censored assay populations without DL substitution

```bash
fmine drill censored --input tests/drill/censored_assays.toml --format markdown
```

DESIGN (BD-168): the existing left-censored lognormal maximum-likelihood and Regression on Order
Statistics (ROS) engines now accept a source-bound assay worksheet. The declaration names one
population, analyte, method, lab, mass-fraction unit and dry or wet basis. Positive measured values
and individual `<DL` limits remain in their original rows; neither method replaces raw assays.
At least two uncensored positive observations are required, and right-censored inputs are refused.

The report compares both methods with their actual observation counts, fitted summaries and
diagnostics. A failed method retains its typed refusal beside the successful method; if both fail,
the command refuses. ROS reports modeled values exceeding their own detection limits, and positive
model quantities that would underflow to zero are refused. Tiny but representable dispersion is
preserved. [The synthetic fixture](tests/drill/censored_assays.toml) is checked against an independent
normal log-likelihood optimization and independently calculated ROS plotting positions.

The assumed lognormal distribution is positive and untruncated, so it can place probability above
physical mass fraction one; that probability is reported explicitly for each fit. Distribution
quantiles are descriptive model spread, not estimation confidence intervals. These are Assumed,
Internal, uncalibrated diagnostics, with source hash and row identity, not a resource estimate or
permission to release assay results.

## Check the remainder grade of a headline drill interval

```bash
fmine check drill-release tests/exploration/drill_release.toml --format markdown
```

In the synthetic example, a 10 m host at 5 g/t Au includes 2 m at 15 g/t. The remaining 8 m
implies **2.5 g/t Au**, with an exact rounding interval of `947/395` to `13/5` g/t. The entire
rounding interval falls below the declared 3.5 g/t cutoff. The report links the result to the
worksheet bytes and the submitted document location. A hole-sequence gap prompts review of
coverage. The implied grade is a length-weighted residual interval average. If its entire rounding
interval is below zero, `inconsistent_metal_balance` flags that the inclusions account for more
grade-length than the host supplies under the declared arithmetic. The report keeps the exact
negative bounds and the citations for review, even when the release supplies no cutoff.

Transcribe a single release's quoted intercepts as `[[phrase]]` rows with a `locator` and `text`.
Name one `grade_basis` such as `Au` or `CuEq`, and use `evidence = "declared_public"`
for a public transcription. If a phrase needs manual entry, use `[[cited]]` rows with `id`, `locator`,
`hole`, `length`, `length_unit`, `grade`, and `grade_unit`. A child uses `parent` to reference an
earlier cited row in the same hole. Sibling inclusions require `from` and `to` coordinates so the
command can check overlap. Keep trailing decimal zeros to preserve printed precision. A quoted
measurement such as `(estimated true width ≈ 9.6 m)` applies to its own interval. Where a separate
citation supports a width, `true_width_stated = "true"` applies to the cited row or the host of the
quoted phrase. Use cited rows to declare a width for an inclusion manually. The document locators
and disclosure context are reader declarations. [Synthetic worksheet](tests/exploration/drill_release.toml)

## Replay a developer's printed NPV

```bash
fmine check developer-npv tests/exploration/developer_npv.toml --format markdown
```

The synthetic case gives a printed NPV of USD 25.1 million at 5%. Of the three timing conventions
tested, only `MidYearAll` overlaps the printed rounding interval. Markdown displays the bounds
and worksheet SHA-256. Use `--format json` for exact bounds and cited annual rows.

Supply one `[[flow]]` per consecutive year from zero, with quoted `year`, `amount` in USD millions
and `locator`. Supply `flow_step` for the common printed precision and `printed_step` for the NPV.
Use `tax_basis = "pre_tax"` for a pre-tax replay. After-tax replay starts from pre-tax flows and
requires a separately cited `tax_outflow` and `tax_locator` for every year. The replay treats those
tax amounts as exact, so its bounds do not include separate tax rounding. Optional `irr_lo` and
`irr_hi` use fractional rates and require exact flows (`flow_step = "0"`). The receipt preserves
the NPV result if the requested IRR cannot be established. [Synthetic worksheet](tests/exploration/developer_npv.toml)

Year zero is at the valuation date unless `year_zero_timing = "end_of_first_period"`. The latter
discounts every flow by one additional year before comparing the NPV. In the cited 2021 Taguas
assessment, the final pre-tax row gives approximately US$103.72M under this end-year hypothesis,
which rounds to the reported US$104M at 8%. The worksheet retains the original URL and PDF digest.
[Taguas transcription](tests/exploration/taguas_2021_pre_tax.toml)

Set `year_zero_timing = "auto"` when the report leaves the valuation date unclear. The command
checks all three conventions at both dates and requires a single overlap with the printed NPV.
With zero or several overlaps, it returns a refusal and keeps all six comparisons for review.

## Screen a pack of target disclosures

```bash
fmine screen target --docs path/to/worksheet-directory --format markdown
```

Supply up to 64 top-level `.toml` files, each at most 64 KiB. A pack can mix drill-release and
developer NPV worksheets with the same `fmine.table-identities.v1` definitions accepted by
`check tables`. The table definitions name their issuer. The workspace supplies its source and
transcription registries and the registered document bytes. The pack uses those registrations
retrospectively unless you supply `--table-as-of YYYY-MM-DD`. That cut excludes table documents
whose registered publication date is later than the selected day. Drill-release and NPV worksheets
retain their supplied evidence. The cut does not establish when transcription records were written.

The command screens files in filename order and preserves their source hashes, findings, and
refusals. A checked arithmetic conflict is a finding. A worksheet-level refusal gives a nonzero
exit and leaves all other findings in the report. Use `--json` for exact values, checked
certificates, and locators.

## Check a mining front for model drift

**DESIGN.** Evaluate an explicitly declared sequence of mining polygons against one spatial model:

```bash
cargo run -p fmine-cli -- forecast spatial-monitor --input tests/forecasts/spatial_synthetic.toml --format markdown
```

The report retains the model parameters, physical support, target unit, coordinate frame and source hash.
For each observation it shows the conditional prediction, standardized residual, probability integral
transform and separate location and dispersion evidence. The first alarm stays visible after later
observations. Declared availability must increase, and each prediction must precede its outcome.

The example is synthetic. The command checks supplied records; it supplies no independent time proof,
calibrated-model claim, automatic retraining or completed human investigation. Use `--json` for the
source-bound Claim receipt and full ordered evidence.

To replay the front at a review time, add `--as-of-ns` with a nonnegative UTC Unix nanosecond cutoff.
For example, `--as-of-ns 50` in the synthetic worksheet includes polygons 1 and 2. The report shows
only observations and alarms visible by the declared cutoff, including observations at the exact
boundary. The receipt retains the full worksheet hash and records the cutoff. This is a replay of
declared times.

### Retain a spatial alarm as an investigation

An alarm can become an owned case in the existing forecast journal. Supply a
`[[spatial_investigation]]` request with `id`, `input`, `as_of_ns`, `monitor`,
`owner_role`, `deadline`, `hypotheses` and `probes`. Choose `spatial_location` or
`spatial_dispersion` to retain that process's original threshold crossing.
Hypotheses are pipe-separated HYP-labelled alternatives, and probes retain the owner's stated order.

```bash
cargo run -p fmine-cli -- forecast journal investigate --journal forecast.fjr --head HEAD_DIGEST --request spatial-case.toml --trust-host-clock --json
```

The writer requires a cutoff no later than its earliest clock bound, assigns the opening time and
retains the exact source worksheet and assessment digest in the journal. Reopening the journal
replays those retained bytes without reading the original file. Renaming or reformatting the source,
adding later observations, or advancing the review cut cannot reopen the same semantic alarm.

Use `resolve-investigation` to record the declared human role, rationale and evidence. The case remains
Assumed/Internal and retains the alarm after resolution. Spatial cases use operation v19. The existing
forecast openings and resolution commands use v18. Spatial rearming requires prospective spatial
registration, which is still open.

## Assess capital return on an explicit accounting basis

**DESIGN.** Calculate an earnings-to-capital return with its definition, dates and source evidence retained:

```bash
cargo run -p fmine-cli -- metrics roce --input tests/metrics/capital_return.toml --format markdown
```

The synthetic worksheet declares the earnings treatment, ownership, monetary unit, reporting period and
capital-employed definition. Select opening capital, closing capital, their arithmetic mean or an explicitly
reported average. In the example, USD 12 million of earnings divided by the USD 100 million mean of opening
and closing capital yields **12% for the half-year**. The declared two-times annualization yields **24%**.
The report carries signed source-rounding bounds through the calculation. Losses and zero earnings remain
visible. A nonpositive capital base cannot produce a return.

Registered filing inputs can be selected with `--issuer`, `--document`, `--series`, `--period` and `--as-of`.
That mode requires the existing verified-document and agreeing-reader transcription path; it does not
substitute a worksheet for missing filing evidence. Use `fmine robot-docs --json` for the exact row roles and
definition fields. Both JSON and Markdown retain source Claims, the selected capital-base Claim and the
result. Issuer exclusions remain unavailable, and no accounting audit or cross-definition comparability is
implied.

## Honest status

**FACT.** The CLI runs on supplied mine worksheets. A mine geologist can reconcile dry tonnes and
contained metal, a plant planner can bound a blend with untested ore, and a technical services team
can assess forecasts against later outcomes. Each example below runs on checked-in synthetic inputs.
[Reconciliation](#find-a-grade-miss-hidden-by-on-plan-metal),
[blend planning](#bound-a-recovery-decision-with-untested-ore), and
[forecast assessment](#assess-a-frozen-forecast-cohort).

**FACT.** M0 public assurance remains open. The separate ultimate-pit gate records an exact match on
11 MineLib instances in a local run. Operating-site validation remains open.
The [delivery record](docs/delivery/README.md) lists the evidence and outstanding site tests by milestone.

| Question | Answer |
|---|---|
| Is there a design? | **Yes.** §0–§39 plus Appendices A–K. Every load-bearing statement is labelled FACT, DESIGN, HYPOTHESIS, TARGET or OPEN, and every FACT cites an evidence row |
| Is it evidenced? | **Yes, with a register.** [`planning/mor/MOR_CASE.md`](planning/mor/MOR_CASE.md) holds E001–E876. The corpus rows (E101–E399) were re-read by a second reader against the PDFs and workbooks: 273 exact, 18 confirmed with nuance, 3 page-locator fixes, 0 substantive errors. The research rows (E401–E655) still await a second reader |
| Has it been reviewed? | **Five audits and six hypothesis passes.** AUDIT_1–AUDIT_5 covered domain accuracy, suite fit, internal consistency, a corpus second read and a second-wave review of equations, guards and the bead graph. Brenner passes B1–B6 covered subsurface, prospectivity, planning and capital, substrate, wedge and pre-mortem, and operations, plant, tailings and workforce. Their corrections are folded in (plan Appendix H) |
| Is there a work plan? | **Yes.** The work packages and their dependencies are in Beads. Run `br ready` in this checkout for the current work queue. |
| Is there code? | **Yes, and the public lane runs.** `fmine assure public --issuer barrick` runs end to end on the 20 registered workbooks through 2026Q3 (not in git), evaluating 2,915 AISC identities and reproducing the source-epoch pin in `repro/barrick/expected.toml`. `--through 2026Q2` retains the earlier 18-source root. Q3 admission and its two source-grounded COS ownership corrections are recorded in E859–E860. The full M0 gate remains open |
| Has anything been benchmarked? | **No benchmark suite.** One machine has timed `fmine-optimize`'s certified ultimate pit: MineLib's 2.1M-block mclaughlin in about 1.2 s, and a synthetic 10⁷-block model in under a minute (`crates/fmine-optimize/CONTRACT.md` §8). Every other speed and scale number in the plan is a TARGET |

### Find a grade miss hidden by on-plan metal

A mine geologist or metallurgist can compare planned and actual dry tonnes and contained metal for the
same material at the same boundary. Supply one row per cohort, the site, period, element, ownership basis
and the review tolerance. For example, run the supplied synthetic copper worksheet:

```bash
cargo run -p fmine-cli -- recon run --input tests/recon/matched_cohorts.toml --format markdown
```

In polygon A, 1,200 dry tonnes delivered the 10,000 kg Cu expected from 1,000 tonnes. Metal reached 100%
of plan, but grade reached only 83.33%. The report puts that offset in kilograms. Extra tonnes contributed
+5,500/3 kg Cu and the lower grade contributed −5,500/3 kg Cu, for a net change of zero. Polygon B is
exactly on the 5% tolerance boundary. An unplanned cut adds 200 dry tonnes and 2,500 kg Cu. The report
shows both differences even though the actual-to-plan ratios are undefined. JSON includes exact ratios,
signed differences and the source line for each cohort. Different call and actual supports refuse.
This screen does not estimate stockpile flows or identify the cause of a variance.

### Replay reconciliation forecasts at historical cuts

`recon hindcast` refits the hierarchical bias model independently at each historical origin, using
only observations whose physical window, availability and declared ledger commit precede the cut.
It checks the temporal ancestry of the prior, prediction recipe and admitted observations. Run the
invented two-origin example, then score its separately supplied outcome against the frozen population:

```bash
hindcast_digest="$(cargo run -q -p fmine-cli -- recon hindcast \
  --input tests/recon/hindcast.toml --json | jq -er '.payload.frozen_set_digest')"
cargo run -p fmine-cli -- recon hindcast --input tests/recon/hindcast.toml \
  --outcomes tests/recon/hindcast_outcomes.toml --against-digest "$hindcast_digest" --format markdown
```

The first origin cannot use the delayed assay. Its predicted mean is 1 and variance is 1.5, including
future observation noise. At the second origin that assay is available; the mean becomes 2 and the
variance becomes 4/3. Changing or removing later evidence leaves the earlier forecast digest unchanged.
The full-file source hash still identifies the exact worksheet supplied in the current run.

Scoring checks the frozen-set digest before opening the outcome file and compares the learned forecast
with its fixed-prior baseline using CRPS, negative log density and interval scores on the same outcomes.
One of the example's two origins remains unresolved. Declared clocks, prior assumptions and missing
ancestry are not independently authenticated; these retrospective forecasts remain **Assumed, Internal
and uncalibrated**. This command supplies no historical issuance, site-validation or skill claim.
`fmine robot-docs` describes the worksheet and separate outcome schemas.

### Run declared plant accounting

DESIGN: the plant CLI accepts explicit elemental inventory worksheets and preserves the submitted source
bytes, physical support, original observations and model assumptions in its output:

```bash
cargo run -p fmine-cli -- plant balance --input tests/plant/closed_inventory.toml
cargo run -p fmine-cli -- plant reconcile --input tests/plant/measured_inventory.toml
cargo run -p fmine-cli -- plant reconcile-raw --input tests/plant/raw_balance.toml
cargo run -p fmine-cli -- plant trajectory --input tests/plant/trajectory_survey.toml --format markdown
cargo run -p fmine-cli -- plant project --input tests/plant/material_projection.toml
cargo run -p fmine-cli -- plant transfer --input tests/plant/raw_transfer.toml
cargo run -p fmine-cli -- plant flowsheet --input tests/plant/flowsheet_reconcile.toml
cargo run -p fmine-cli -- plant infer --input tests/plant/flowsheet_infer.toml
cargo run -p fmine-cli -- plant infer --input tests/plant/inventory_infer.toml
cargo run -p fmine-cli -- plant recovery --input tests/plant/recovery_card.toml
cargo run -p fmine-cli -- plant production --input tests/plant/production_joint.toml --grinding tests/plant/grinding_joint.toml --recovery tests/plant/production_recovery.toml
```

For a two-product circuit, compare a period's feed, concentrate and tailings using three ordinary material
worksheets. The screen shows the concentrate share of submitted dry tonnes and metal, the corresponding
assay-implied shares, and the signed kilograms left after subtracting the outlets from feed.

```bash
cargo run -p fmine-cli -- plant balance --feed tests/plant/material_projection.toml \
  --concentrate tests/plant/two_product_concentrate.toml \
  --tailings tests/plant/two_product_tailings.toml --format markdown
```

In this synthetic circuit, concentrate takes **10% of dry feed, 80% of copper and 50% of gold**. The
assay split assumes these are the only dry outlets and the circuit inventory stays constant. If an outlet
lacks a copper assay, the copper residual stays unknown. Other assayed elements can still be checked.

The report checks whether all solved element assays imply the same dry split at the submitted precision
and compares each with the submitted dry weights. In a copy of the synthetic feed worksheet, changing
the copper assay from `2` to `32/9` mass percent makes copper imply a 20% split while gold and the dry
weights give 10%. The dry weights still close. The report names both conflicting measurands, preserves
the exact fractions, and counts individually infeasible or unresolved elements separately.

INFERENCE: the copper assays in UAF's worked example imply 72.41% recovery. Using its mass yield rounded
to 1.5% gives the published 73.5%. The two-product report keeps both calculations visible when you supply
that rounded mass split. [UAF Mining Mill Operator Training, Lesson 2](https://millops.community.uaf.edu/amit-135/amit-135-lesson-2/#Mass-Yield-Formula-Example)

The supplied examples are synthetic. The single-input `balance` checks exact nominal closure. `reconcile` uses the declared full
error covariance and reports fitted amounts, adjustments, posterior covariance and gross-error diagnostics.
Rejected candidates return a nonzero exit status and no admitted balance Claim while retaining the original
observations and available diagnostics. Inputs remain Assumed, Internal and uncalibrated. The single-input
inventory modes report closure and reconciliation. Site measurement audits and P754 sign-off require separate
evidence. `fmine robot-docs` lists the worksheet fields, kg basis, stocktake timing and required covariance pairs.


DESIGN (BD-151/155/177): `plant reconcile-raw` fits the original wet-weight, moisture and
dry-assay likelihood while conserving dry matter, H2O and elemental kilograms. Each stream's
adjusted coordinates are extensive amounts `D,W,E`; predicted measurements are
`D+W`, `W/(D+W)` and `E/D`. This avoids treating an observed grade as a conserved quantity
or replacing the original measurement model with a linear projection.

The worksheet declares one complete conservative mechanical boundary, one non-H/O element,
2–16 whole-interval streams, exact fixed endpoint stocks, positive raw uncertainties, and every
pair in the raw-error correlation matrix, including zeros. A bounded Gauss–Newton calculation
uses analytic derivatives, equality-constrained steps and a physical-domain merit line search.
Its output retains original bytes and source Claims, exact nominal imbalances, fitted extensive
quantities, derived grades, the full local covariance, convergence diagnostics and a receipt.
Exceeding the declared misfit limit retains diagnostics but supplies no admitted Claim.

The synthetic example fits feed `(D,W,Cu)=(80,20,8)` kg and product `(40,10,2)` kg
against fixed inventory growth `(40,10,6)` kg, with squared standardized raw misfit
`0.818625`. These are independently constructed arithmetic checks. The fit remains a
conditional local stationary solution with first-order tangent covariance; it supplies neither
a global-optimum guarantee nor an exact chi-square interpretation or empirical calibration.
Missing observations, rank failures and boundary optima requiring inequality multipliers
refuse. Existing `plant reconcile` and `plant transfer` retain their separate meanings.

`plant production` joins the complete grinding and recovery populations by their shared scenario IDs
and exact probabilities. A third worksheet declares the common physical support, linked recovery grade
and P80 coordinates, and scheduled exposure. The calculation keeps every state paired through dry tonnes,
contained metal and recovered metal before calculating conditional means and quantiles. In the supplied
synthetic case, the mean is 200 dry tonnes, 0.32 kg contained Au and 0.24 kg recovered Au; multiplying the
marginal means would incorrectly produce 0.375 kg recovered Au. The output preserves all three exact
worksheets, source hashes, model receipt identities and Claim ancestry. `--format markdown` shows the
same results. Mismatched populations, weights, scopes or linked model inputs refuse the whole calculation.

DESIGN (BD-176/181/225): `decide production` connects that physical calculation to the existing decision
engine. Explicit per-state payability, USD/kg prices, revenue-linked royalties, dry-tonnage costs, fixed
costs and a do-nothing cash outcome produce an immediate one-period cash-margin comparison:

```bash
cargo run -p fmine-cli -- decide production \
  --input tests/plant/production_joint.toml \
  --grinding tests/plant/grinding_joint.toml \
  --recovery tests/plant/production_recovery.toml \
  --terms tests/decisions/production_valuation.toml --format markdown
```

The synthetic example has state margins of $808 and $9,315.20, giving an equal-weight expected margin
of $5,061.60. Prices and commercial terms stay paired with the original production states. The output
retains all four source worksheets and hashes, exact represented physical quantities, each cash component,
unrounded margins, and explicit nearest-even rounding adjustments at the final $0.0001 money boundary.
The existing decision evaluator supplies quantiles, signed-loss CVaR95, regret and tied choices. Payability
and immediate settlement are declared assumptions; the result supplies no project NPV, forecast calibration,
actual sales evidence or operating authorization. Missing states, changed probabilities, incompatible
physical support and undeclared monetary conversion refuse the entire comparison.

DESIGN (BD-225): compare several declared operating modes without copying their calculated payoffs into
a separate decision worksheet. The manifest names two to sixteen complete source bundles and explicitly
declares their shared scenario meaning and physical/commercial support:

```bash
cargo run -p fmine-cli -- decide production \
  --manifest tests/decisions/production_comparison.toml --format markdown
```

The supplied synthetic higher-power alternative has an expected immediate margin of $9,123.20 versus
$5,061.60 for the original mode, but its worst state loses $384 while the original gains $808. The joint
card shows this expected-return/downside tradeoff, recomputes regret across all alternatives, and keeps
ties and losing alternatives visible. These are conditional synthetic arithmetic expectations, not
observed operating results. State IDs and exact probabilities must agree, and do-nothing cash must match
before rounding. Changed support, missing states or conflicting uncertainty definitions refuse the whole
comparison. Every original worksheet, physical calculation and commercial assumption remains in JSON;
source paths are relative to the workspace root. The result compares individual alternatives and does
not establish a combined portfolio, causal counterfactual, calibrated forecast, project NPV or authority
to operate the plant.

DESIGN (BD-225/227): compare a declared test with acting immediately, directly from the retained
operating source bundles:

```bash
cargo run -p fmine-cli -- decide production \
  --manifest tests/decisions/production_testwork.toml --format markdown
```

The manifest supplies explicit test and delay costs, named signals and every state/signal likelihood,
including zeros. Its `information_basis = "before_action_same_payoffs_explicit_delay_cost"` declaration
assumes the result arrives before selecting an operating mode and that the original cash margins remain
valid after the delay. Delay days do not infer lost production or shift operating dates. The existing
exact decision evaluator reports EVSI, net VOI, posterior choices, realized policy risk and downside
eligibility while preserving the original physical and commercial Claims. In the synthetic example,
a perfect test is worth $596 before its $80 test cost and $20 delay cost, leaving $496 net VOI.
An uninformative test has zero gross information value; missing likelihoods refuse the calculation.
These are conditional arithmetic results under declared assumptions, not evidence of a real test's
accuracy, calibrated probabilities or permission to operate.

DESIGN (BD-176/181): the opt-in `fmine.plant-production.v2` worksheet declares available dry ore for
every shared scenario. It processes the lesser of that supply and the grinding capacity over the scheduled
exposure, retaining both quantities, unused feed and capacity, used exposure and the binding constraint:

```bash
cargo run -p fmine-cli -- plant production \
  --input tests/plant/production_supply_limited.toml \
  --grinding tests/plant/grinding_joint.toml \
  --recovery tests/plant/production_recovery.toml --format markdown
```

The declaration requires feed to be available at the interval start and curtailment to shorten the run
at the unchanged operating point. Operating throughput and effective throughput over scheduled exposure
are reported separately. The same constrained tonnes and recovered metal flow into `decide production`
and saved plant forecasts. Supply must cover every state with identical exact probabilities; it is never
guessed from capacity. Existing v1 worksheets retain their original unlimited-feed assumption.

DESIGN (BD-225/229): compare investments directly from several periods of retained production and
commercial calculations:

```bash
cargo run -p fmine-cli -- decide investment \
  --manifest tests/decisions/production_investment.toml --format markdown
```

The manifest names every alternative-period source bundle, nonoverlapping operating periods, explicit
discount factors and initial capital paid at the declared valuation time. Each state's unrounded cash
margin is reduced by its same-period do-nothing cash, discounted, summed and charged initial capital once.
Only the resulting total crosses the declared monetary rounding boundary. Shared state IDs, probabilities
and physical/commercial support must match, and every original worksheet and exact cash component remains
available. The card compares mutually exclusive investments with zero incremental value for do-nothing;
it values only the declared cash window, with no inferred terminal value, tax, financing or project lifetime.

An investment manifest can also declare testwork before committing to any complete investment path:

```bash
cargo run -p fmine-cli -- decide investment \
  --manifest tests/decisions/investment_testwork.toml --format markdown
```

The same `information_option`, `signal` and complete `likelihood` tables use
`information_basis = "before_action_same_payoffs_explicit_delay_cost"`. Test and delay costs are
nonnegative amounts already expressed at the declared valuation time; each is charged once, after
choosing a whole investment from the signal posterior. A signal cannot select different investments
in different periods or reveal the true state. Delay days are retained, while unchanged period cash
and discount factors after that delay are explicit assumptions. No cost is discounted a second time.

In the synthetic two-period example, perfect testwork raises gross expected value from $6,592.40 to
$10,078.80. Test cost of $100 and declared delay cost of $25 leave net expected value of $9,953.80 and
net value of information of $3,361.40. Noisy tests retain their realized state-and-signal losses, so a
downside limit can reject a test even when its expected value leads. Choosing do-nothing after testing
still pays the test and delay costs. `decide program` refuses information-bearing investment sources:
combining contingent choices requires a separately declared joint portfolio policy.

Both `decide investment` and `decide production --manifest` accept a downside limit. In an investment
manifest the floor applies to the final discounted incremental value after capex over all declared periods.
In an operating comparison it applies to the immediate cash margin. Each screen includes doing nothing.

```toml
[[downside_limit]]
floor_usd = "0"
max_breach_probability = "1/4"
```

In the synthetic two-period investment example, changing higher-power initial capex to USD 5,000 raises
its mean incremental value to USD 8,684.80. It loses money in one of the two equally weighted scenarios.
Under the limit above, the original mode has the highest eligible mean at USD 6,592.40. The card shows
the USD 2,092.40 of expected value forgone and the breach probability for each alternative.

DESIGN (BD-225): values accept exact decimals or rational fractions; the floor must be exactly representable
at the existing $0.0001 money boundary. The operating comparison retains the higher-power mode as the nominal
expected-value winner while selecting the original mode among the eligible choices: the higher-power
mode loses cash in one of two equally weighted states, exceeding the declared one-quarter limit.
Equality with the floor does not count as a breach, and equality with the probability limit passes.
JSON and Markdown retain each mode's breach probability, the eligible winners and the expected-value cost
of the limit. If every action fails, the card reports no eligible winner. These probabilities apply to
the final money-rounded cash margins under the supplied, uncalibrated scenarios.

For investments, the floor applies to final discounted incremental value **after initial capital** across
the complete declared period path. Individual-period cash is not screened. The original two-period example
has a positive 212 USD worst-state value for the original mode; a floor of 212 USD admits it, while a floor
of 212.0001 USD with zero permitted breach probability leaves no eligible alternative. The limit does not
establish interim funding sufficiency or bound the amount lost. Existing manifests without a downside
limit retain their prior declaration identities.

`forecast journal register-plant` registers a selected recovery, capacity throughput, period throughput,
head grade, dry-tonnage, contained-metal or recovered-metal target. It takes the same three source
paths plus `--journal`, `--head`, `--id`, `--target`, `--author-role`,
`--time-basis utc-unix-ns` and `--trust-host-clock`. The explicit time basis requires whole-second UTC
Unix nanoseconds; the demonstration's relative times must not be treated as future calendar dates.
Registration and subsequent cohort freeze must precede the physical interval's start, while supplied
outcomes cannot be available before its end. The v14 operation retains both bounds and rechecks them on
replay. It registers every target value and its exact probability from the joint scenario population,
enabling full-distribution CRPS, central interval scores and completion bounds for missing outcomes.
Weights must sum to exactly one; they are never normalized or replaced by equal member counts.
Inverse-CDF intervals use exact cumulative mass and the canonical decimal interpretation of alpha.
Older v9 records retain their original p10/p50/p90 interpretation and interval-only scoring. Complete source
evidence is retained in the hashed operation; an operation exceeding 64 KiB refuses without advancing the
journal. Existing `freeze`, `outcome` and `assess` commands handle cohort membership, explicitly supplied
observations and scoring. Supplied plant outcomes remain unverified; this is no external timestamp proof
or claim that a real monthly forecasting gate has passed. `fmine robot-docs` documents the fields.

DESIGN (BD-181/263): `forecast journal resolve-plant` derives a recovery outcome from three original
whole-material observations: feed, concentrate and tailings. It uses the exact concentrate/feed
elemental-mass ratio, requires positive feed metal and exactly closed dry and selected-element balances,
and requires an explicit complete-two-product, unchanged-inventory declaration. The observation must
match the frozen forecast's boundary, complete UTC interval, circuit, blend, material domain, dry basis
and element.

Freeze the cohort before the physical interval starts with
`resolution_rule = "plant-two-product-recovery/v1"` and the observation's source in `eligible_sources`.
After the interval ends, supply an observation descriptor with the following shape; its scope labels
must match the original forecast, and its three `fmine.plant-material.v1` worksheets must describe that
same boundary and interval:

```toml
schema = "fmine.plant-recovery-observation.v1"

[[observation]]
source = "plant-observations"
vintage = "shift-2031-02-17"
available_at = "2031-02-18T01:00:00Z"
circuit = "synthetic-ball-mill"
blend = "synthetic-shift-blend"
material_domain = "invented-ore-domain"
dry_basis = "total-non-water-dry-matter/v1"
element = "Cu"
measurand = "total-Cu/all-phases"
balance_basis = "complete-two-product/no-inventory-change"
feed = "observed-feed.toml"
concentrate = "observed-concentrate.toml"
tailings = "observed-tailings.toml"
```

```bash
cargo run -p fmine-cli -- forecast journal resolve-plant \
  --journal forecasts.journal --head <latest-head> --cohort plant-recovery \
  --forecast recovery-forecast --input observed-recovery.toml --trust-host-clock
```

This observation path requires `dry_basis = "total-non-water-dry-matter/v1"`, matching the whole-material
worksheets' explicit total-element, all-non-water assay basis. No conversion from another dry basis is inferred.
Material paths are relative to the observation descriptor. Declared availability must strictly follow
physical end and be no later than the writer clock's earliest possible time. The v16 operation retains
the complete descriptor, three worksheets, hashes, exact ratio, binary64 scoring projection and balance
receipt under the existing 64 KiB cap. Reopening the journal recomputes these retained observations without
reading the original files. Existing `assess`, `report` and supplied-target `compare` commands can then
score the outcome; the physical evidence identity is independent of the prediction being evaluated.
Missing assays, nonclosing balances, mismatched scope, duplicate outcomes and oversized evidence refuse
without advancing the journal. The result is labelled `source_derived_unverified`: source bytes and
arithmetic are checked, while measurement accuracy, stream mapping, completeness and availability remain
supplied declarations. No assay-inferred split, reconciled or modelled value is substituted for observations.

DESIGN (bd-181.2). The same command resolves `dry-tonnes`, `contained-metal` and `recovered-metal`
registrations. Freeze `resolution_rule = "plant-two-product-production/v1"` and use the descriptor above
with `schema = "fmine.plant-production-observation.v1"`. Use one mass target per cohort and, for metal,
one element. The original forecast selects the quantity. Dry tonnes are feed dry kilograms divided by
1,000, contained metal is total feed element kilograms, and recovered metal is total concentrate
element kilograms. Source admission retains the same complete balance and checks both time boundaries.
The v17 operation binds the exact amount and unit to the original observations and supports existing
assessment and comparison commands. Numeric caller-supplied outcomes refuse under the production rule.
The `throughput` forecast represents operating capacity. A material balance over a scheduled interval
can include idle or feed-limited hours and cannot establish that capacity.

DESIGN (bd-181.3). To forecast the average dry feed rate actually delivered over a period, register
with `--target period-throughput`. Each scenario's processed dry tonnes are divided by the complete
elapsed time between the frozen UTC start and end, in hours. Scheduled hours may be shorter than the
period and must fit inside it exactly. Feed limits and unprocessed hours lower the period rate. Freeze
that target with `plant-two-product-production/v1` and resolve it using the same production observation
descriptor. Feed dry kilograms are converted to metric tonnes and divided by the exact elapsed hours.
The journal retains the distinct quantity and uses dry metric tonnes per hour for scoring. The existing
`throughput` target still describes capacity at the modeled grinding conditions.

DESIGN (bd-181.4). Register with `--target head-grade` to score the element-specific feed grade in grams
per dry metric tonne. The complete weighted forecast retains each declared grade. All scenarios must
process positive dry feed. For the outcome, freeze `plant-two-product-production/v1` and submit the
same production observation descriptor. The closed balance provides the original feed metal and dry
mass for the exact grade. This lets the operator read feed grade, tonnage and recovery scores on
their separate bases. A zero metal assay on positive dry feed is a grade of zero. With zero dry feed,
head grade is undefined.

#### Explain a change in recovered metal

DESIGN (bd-t773). After resolving two `recovered-metal` forecasts from their original balances, use
the pinned journal to compare the observed periods:

```bash
fmine forecast journal explain-plant-change --journal forecasts.journal \
  --head <saved-head> --baseline <earlier-forecast> --current <later-forecast> \
  --format markdown
```

The periods must be ordered, nonoverlapping and equal in elapsed duration, with the same boundary,
circuit, dry basis and element. Each row retains its own blend, material domain and source citation.
The bridge averages the effects across all six orders of changing tonnes, grade and recovery. It
reports the signed contribution of each in kilograms and checks their sum against the exact change
in recovered metal. Both balances must have positive dry feed and feed element mass. The report
explains the arithmetic and leaves the causes of the physical changes for investigation.

DESIGN (bd-iqxc). Add `--duration-adjusted` to compare periods of different lengths, such as
February and March. The report displays each period's elapsed UTC hours and dry tonnes per elapsed
hour. It averages the 24 orders of changing elapsed hours, realized feed rate, grade and recovery,
and the four signed effects sum to the same observed kilogram change. The feed-rate denominator
includes the full elapsed period, including downtime and idle time.

DESIGN: a saved plant forecast can also be numerically verified from its retained worksheets:

```bash
cargo run -p fmine-cli -- forecast journal verify-plant \
  --journal forecasts.journal --forecast plant-recovered-metal --head <retained-head>
```

This read-only command rebuilds grinding, recovery and joint production without opening the original
worksheet files. It checks the complete calculated receipt, source hashes, scenario identities, exact
probabilities and the original target distribution. It accepts both weighted and legacy quantile
registrations, with each retaining its original semantics. JSON and Markdown expose the reconstructed
calculation. The command takes no clock sample and leaves the journal unchanged. Numerical verification
uses the current implementation in the `DeterministicPerIsa` class; it is separate from ordinary historical
replay and does not establish independent source authenticity, calibration or timestamp authority.
The optional `--head` must come from an independently retained record to detect a replacement history.

Declared forecasts can also use `kind = "weighted_empirical"`, with comma-separated `samples` and
exact decimal or rational `weights`. The synthetic example below scores atoms 0 and 2 with probabilities
1/4 and 3/4 at an outcome of 1. Its CRPS is 5/8; treating the same two atoms as equally likely would give
1/2. These scores assess the declared distribution and do not establish calibrated probabilities.

```bash
cargo run -p fmine-cli -- forecast assess --ledger tests/forecasts/weighted_synthetic.toml --cohort weighted-demo --as-of 2031-02-17T00:00:00Z
```

`plant trajectory` links 2–32 contiguous periods for one conserved elemental inventory. Adjacent periods
share one boundary stock; every stock is either measured once or explicitly unmeasured. The declared full
measurement covariance includes cross-period terms, and the output retains the full covariance of fitted
flows and stocks. A later survey can revise earlier stock estimates in a new receipt while the previous
receipt remains unchanged. The synthetic example infers the intermediate stock as 14.5 kg after admitting
the terminal survey; without that survey it is 12 kg. With only one observed stocktake there is no redundant
gross-error test, which is reported explicitly. This bounded linear estimator supplies no sensor-bias,
stockpile-mixing or hierarchical R2 model.

`plant project` converts explicit dry/wet masses, wet-basis moisture and total dry-basis assays into exact
material and elemental kilograms. It preserves the submitted values and units. It requires all measurements
to cover the same declared whole material; sampled assays and chemical species are not silently promoted to
total-material measurements. The nominal conversion does not invent an uncertainty model or close a balance.

`plant transfer` aggregates a declared complete lot population from wet kg, wet-basis moisture and dry-basis
elemental assays. It forms each lot's exact dry, water and elemental mass before aggregation, then propagates
explicit standard uncertainties and the full raw correlation matrix, including cross-lot terms. The example
yields 250 kg dry matter, 50 kg water and 4.1 kg Cu, with a weighted dry grade of 1.64%. Output preserves the
source Claims, exact totals, full first-order covariance and a parent-linked nominal graph transfer. The
first-order covariance remains distinct from a declared Gaussian reconciliation model.

To explain a dry-mass discrepancy, add `planning_moisture` as a wet-basis fraction and
`reference_scale_independent = "true"` at the top of the worksheet. Add one
`[[scale_reference]]` per lot with quoted `lot`, `wet_kg`, `start_ns`, `end_ns`
and `source` fields. Use the exact interval covered by that lot's wet-weight and
moisture observations. The JSON `dry_mass_bridge` compares dry mass at planning
moisture, at measured moisture, and at the reference wet weight. The first difference
quantifies the moisture effect. The second quantifies the wet-weight effect at measured
moisture. The result depends on the submitted reference and its declared independence.
Use `plant transfer --input <worksheet.toml> --format markdown` for a table of the exact
lot and total differences with the worksheet SHA-256, reporting scope and source lines for
each lot's wet weight, moisture and declared weight reference.

`plant flowsheet` fits all declared unit balances together, with each internal transfer shared by its two
endpoints. Its worksheet explicitly supplies the graph, every stream and stocktake coordinate, every covariance
pair and the error policy. It retains cross-stream and cross-element covariance and independently audits the
whole boundary. The Rust owner is `fmine_plant::flowsheet::reconciliation::reconcile_flowsheet`.
Run its synthetic mill/classifier
example with `cargo run -p fmine-plant --example reconcile_flowsheet`; adding `-- --gross-error` demonstrates
rejection. This fully measured conditional model preserves source evidence and does not infer missing
measurements, sensor calibration or process performance.

`plant infer` admits explicitly declared unmeasured streams and, with the v2 worksheet schema, an unmeasured
opening or closing stocktake per unit. It uses the existing partial reconciliation owner to infer uniquely
identifiable flows and inventories, retaining full measured/inferred covariance and distinguishing observed
contributions from complete totals. A shared transfer's uncertainty can correlate stocks across units.
Ambiguous splits, unmeasured cycles or both endpoint stocks unknown refuse. A unique inference with no
redundant observations is labelled `no_redundancy`, with no gross-error statistic or claim that a consistency
test passed. Existing v1 worksheets retain their stream-only behavior.

`plant recovery` evaluates an explicitly declared recovery formula through the existing versioned model-card
engine. Its worksheet names the circuit, material domain, dry basis, element, validity bounds and processing
support, plus the test-work formula, ordered operational factors, correction, optional cap and assumed route.
Each input repeats its unit and measurand; no conversion or extrapolation is inferred. The output retains the
submitted source hash, exact bounds, original tokens, source Claims and every intermediate recovery fraction.
The synthetic example gives 0.8 from the formula, 0.7752 after its two operational factors, 0.7952 after the
correction and 0.79 after the explicitly declared cap. These are conditional nominal calculations with assumed,
uncalibrated inputs; they do not qualify a model for an actual plant or authorize an operating change.

`plant coverage` shows which percentile bands contain dated testwork coordinates in a declared
population of equal-support mining units.

```bash
fmine plant coverage --input tests/plant/geomet_coverage.toml --json
```

The invented worksheet has five equal-support SMUs. The tested coordinate covers four tied units
with 80 dry tonnes and 80 grams of contained gold. The uncovered unit has 20 dry tonnes and 60 grams
of contained gold. The report retains that difference in exposure, the percentile bands, test origins
outside the population range, the exact worksheet and its digest. Test origins are counted once.
Population and test rows must be available by the declared cutoff. Coverage describes the declared
population on one coordinate and leaves recovery transfer and operating decisions to separate analyses.

`plant recovery-audit` compares historical lab and plant recovery on paired lots. It reports
plant-minus-lab bias and how often raw lab and bias-corrected intervals covered the plant result.
The default audit warms up on ten paired lots and uses only earlier paired lots to correct each
subsequent prediction. Missing lab results remain visible in the total population.

Save the worksheet below and run
`fmine plant recovery-audit --input recovery-audit.toml --format markdown` from the workspace.
The example uses the local Markdown extraction of the Turquoise Ridge technical report, E177.

```toml
schema = "fmine.recovery-audit.v1"
card_id = "trug-btac-2008-2014"
site = "Turquoise Ridge Underground"
circuit = "Autoclave BTAC vs Commercial Plant"
source_path = "corpus_of_input_docs/markdown_extractions/Turquoise-Ridge-Technical-Report-March2024.md"
source_sha256 = "9f55b4e0ea8300d26a6893f80db62fe034a95d92764145986009567370a85029"
source_locator = "NI 43-101 Table 13-2, pp. 136–138"
table_marker = "**Table 13-2 TRUG Monthly Composite BTAC vs Plant Results**"
lot_order = "source_rows_chronological"
expected_lots = 83
```

The marker must match one complete trimmed line. The next rows use period, lot ID, lab recovery
percent, plant recovery percent, and an optional printed difference in percentage points.
Use bold column headers when present. The file hash, expected lot count, and row order identify
the source used; the analyst supplies pairing and chronology. The historical coverage applies
to those lots. JSON retains exact fractions, the missing rows and the per-lot scoring diagnostics.

For `plant recovery`, optional `[[scenario]]` rows add complete **joint alternatives** with named IDs and exact positive weights
that sum to one. Corresponding `[[input]]` rows use `scenario = "<id>"`; ordinary input rows continue to
define the nominal comparison. Each alternative must supply every coordinate on the same simultaneous
processing support and interval. The engine compiles the formula once, evaluates every alternative through
all layers and the explicit cap, and retains each result and source-bound receipt. The added ensemble
reports its weighted mean, population variance, exact cap probability and inverse-CDF p10/p50/p90;
quantiles use exact cumulative weights without interpolation. It refuses an invalid member rather than
dropping it or normalizing the remaining population.

```bash
cargo run -p fmine-cli -- plant recovery --input tests/plant/recovery_scenarios.toml
```

In this synthetic nonlinear example, `R(Au)=Au²/4`, nominal grade **1** gives recovery **0.25**, while
equally weighted grades **0 and 2** give mean recovery **0.5** and variance **0.25**. Joint scenarios preserve
declared coordinate dependence; the engine does not substitute marginal means or draw independent values.
These are conditional calculations under supplied scenarios, with no fitted distribution, model-error
estimate, empirical probability calibration or forecast registration.

### Compare transient feed and tail observations

A declared residence-time model can now be run from a worksheet:

```sh
cargo run -p fmine-cli -- plant rtd --input tests/plant/rtd_one_tank.toml --json
cargo run -p fmine-cli -- plant rtd --input tests/plant/rtd_shift_pulse.toml --format markdown
```

The strict `fmine.plant-rtd.v1` input names the tank train, bypass and dead volume, flow validity,
numerical work limit, every opening inventory and the complete feed intervals. Transport follows
integrated slurry volume. The report retains source bytes and their SHA-256, admitted Claims, dry-matter,
water and elemental conservation, residuals and final inventories.

An optional complete tail population permits a conditional recovery comparison when all
delay-then-separation assumptions are declared. The report keeps ordinary same-interval recovery
separate from lag-aligned recovery; a zero denominator stays undefined. The eight-tank synthetic example
constructs 88% lag-aligned recovery in each interval even though the ordinary ratios differ. Changed
clock durations with the same integrated throughput preserve the transport result within the declared
flow-validity domain.

These are assumed inputs and a known forward kernel. No residence-time fitting, inverse deconvolution,
reactive-stock inference or plant calibration is supplied. Invalid optional recovery observations refuse
the whole operation without a successful transport receipt.

### Reconstruct delayed feed with uncertain opening stocks

The separate `plant rtd-infer` command reconstructs explicitly unmeasured elemental feeds from integrated
outlet observations under a declared transport model:

```sh
cargo run -p fmine-cli -- plant rtd-infer --input tests/plant/rtd_inverse.toml --json
cargo run -p fmine-cli -- plant rtd-infer --input tests/plant/rtd_inverse_opening.toml --format markdown
cargo run -p fmine-cli -- plant rtd-infer --input tests/plant/rtd_inverse_unmeasured_opening.toml --json
cargo run -p fmine-cli -- plant rtd-infer --input tests/plant/rtd_inverse_mixed_opening.toml --json
```

DESIGN: the v1 worksheet fixes initial stocks. The v2 worksheet instead declares every active tank's
opening elemental stock as a measurement, with its variance and all opening/flow correlations. Opening
stocks, measured feeds and outlet masses are fitted jointly; absent feeds receive no invented observation
or prior. Dead stock and transport parameters remain fixed. All modes keep original source Claims,
the full joint covariance, source bytes, adjustment diagnostics and independently replayed conservation.

The v3 worksheet declares `opening_treatment = "unmeasured"` and supplies only the fixed dead-stock row.
It jointly infers active opening stocks and missing interval feeds when the genuine observations identify
them. It admits no invented opening quantity, variance or prior. The synthetic v3 example uses a measured
first feed of **10 kg** and two outlet measurements to recover **2 kg** of opening stock and a **4 kg**
second feed, with their joint covariance. Unknown coordinates retain null observation-source IDs and a
separate declaration reference. Unidentifiable histories refuse rather than selecting an arbitrary split.

DESIGN: v4 supports a mixture of measured and unmeasured opening tanks with
`opening_treatment = "mixed"`. Every active tank has a row. A measured tank supplies its exact masses;
an unmeasured tank supplies only `tank` and `element_kg = "unmeasured"`. Both kinds must be present,
and covariance entries name only genuine measurements. The synthetic two-tank example measures the
second opening stock at **3 kg** and the first feed at **10 kg**. Independent Erlang equations give an
unmeasured first opening stock of **2 kg** and second feed of **4 kg**, with a full **6×6 joint covariance**.
Measured stocks retain their source Claims; inferred stocks retain their declaration references without
becoming observations. No missing stock is replaced by zero or a prior, and non-identifiable histories
still refuse. Existing v1–v3 input and receipt formats remain available.

The synthetic measured-opening example starts with a **2 kg** stock measurement and reconstructs
**10 kg and 4 kg** interval feeds. Its declared correlated errors give feed variances of approximately
**0.846854 and 0.886953 kg²**, including the opening-stock uncertainty. These known answers are checked
against independently derived one-tank equations in `rtd::inverse::tests` and `xtask/tests/plant_rtd_inverse.rs`.
The two unknown feeds consume all available redundancy; the report explicitly has no gross-error test.
Negative fitted stocks or flows and failed diagnostic limits retain investigation details without an
admitted result. These conditional calculations do not fit the kernel, identify sensor bias, qualify a
real plant or establish calibrated recovery.

### Calculate grinding energy and throughput across joint scenarios

`plant grinding` evaluates a declared Bond model at processing-blend support:

```sh
cargo run -p fmine-cli -- plant grinding --input tests/plant/grinding_bond.toml --json
cargo run -p fmine-cli -- plant grinding --input tests/plant/grinding_joint.toml --format markdown
```

The worksheet declares the circuit, blend, interval, model version, work-index test basis and closed
validity bounds for every input. Work index and specific energy use **kWh per dry metric tonne**;
F80/P80 use microns, power uses kW and utilization is a fraction. The calculation is
`E = 10 Wi (1/sqrt(P80) - 1/sqrt(F80))`, followed by `Q = power × utilization / E`.
The single-state synthetic example gives **5 kWh/dry tonne** and **160 dry tonnes/hour**.

For uncertainty, supply complete joint scenario rows with positive exact weights summing to one.
Each row keeps its paired hardness, sizes, power and utilization. The report retains every row result,
weighted means, inverse-CDF P10/P50/P90, source Claims and the original worksheet bytes. The equal-weight
Wi=5/Wi=20 example gives throughputs 320 and 80, hence a mean of **200 dry tonnes/hour**;
plugging mean hardness into the formula would instead give 128. These scenarios describe alternative
states of the blend, not a physical ore-blending rule.

Zero power or utilization produces explicit zero-throughput shutdown. Invalid units, incomplete weights,
nonfinite values, nonpositive energy or any coordinate outside the declared validity domain refuse the
complete calculation. The inputs, domain and scenario probabilities remain assumed and uncalibrated.
The model supplies conditional power-limited throughput, without qualifying circuit efficiency, other
plant bottlenecks, measured capacity or operational authority.

### Run the public lane

With the pinned Rust toolchain, fetch the registered public workbooks and run:

```bash
bash repro/barrick/fetch.sh
cargo run -p fmine-cli -- assure public --issuer barrick > run.json
```

**FACT.** The registered Mine Stats inventory contains 22,732 Claims through 2026Q2 and 25,348 through
2026Q3, with no mapping refusals in either population. Each Claim retains its publication vintage, period,
ownership basis, unit, raw token, displayed value and source cell/hash. Numeric zeros at registered disposed sites remain
`nil` with reason `disposed`; missing cells, dashes and `n/a` remain distinct.

The JSON payload includes `public_claims.cells` (the canonical AISC and Mine Stats Claims), `mine_stats_claims`
(the Mine Stats census and digest), and `issuer_consistency.mine_stats_vintages` (counts and cited comparisons
against both the earliest registered and previous releases). `mine_stats_claims.by_file` lists each verified
Mine Stats workbook's SHA-256, typed Claim counts and refusal count, including workbooks with zero readable
observations. `after_disposal` counts the numeric Claims that still carry a disposal flag, within `number`.
The comparison tests
reproduce E474 and all eight W1-DR-09 changes, while listing ownership conflicts and changed regional membership
separately. For the historical window through 2026Q2, the comparison population reconciles with W1 T16:
6,391 passes plus nine changes, with 30 regional-membership changes listed separately. The nine changes are
classified as `restated_silent` because no applicable verified note is registered. All 30 region-map exclusions
cite E461's exact workbook note and
remain `not_comparable`. A difference does not identify which publication is correct, and this classification
does not establish whether an explanation exists outside the registered evidence.

Visible identity checks and their exception records include `cited.operands[].claim_id` for operands
with an accepted Claim at the same workbook cell and SHA-256. Use the ID to find its period, release,
ownership basis, units and typed value in `public_claims.cells` or with `fmine claim show`.
The `all_zero_column` reason in `identity_ledger.not_published` cites the registered status of each
covered column, with its period and workbook hash. Columns without a matching status remain listed
in `public_claims.unregistered_all_zero`.
Cost-of-sales-per-ounce Claims include an exact ownership share when the AISC footnote and the Mine Stats
labels for the publication and every quarter of the reported period agree. `fmine claim trace` resolves
the footnote and the labels, including those from earlier workbooks used for a comparative.
Comparative and cumulative sold-ounce Claims use the same period checks when the row declares an
attributable basis. If a confirming quarter is unavailable, the original figure is shown with the
exact ownership share unresolved.

The same engine compares the AISC workbooks under `issuer_consistency.aisc_vintages`. Its frozen original
population through 2026Q2 contains 9,541 appearances, 5,819 series and 3,722 later comparisons, including
359 explicitly labelled co-product cash-cost rates. The original census remains pinned separately from
newly admitted rate families and later source vintages.

Explicitly printed **gold co-product AISC** is now also admitted as a distinct USD/oz source Claim.
An independent visible-OOXML read identified 359 additional source cells across 22 sheets in five registered
workbooks. Stored precision, displayed rounding, reporting vintage, original source hashes, unprinted
ownership and status-bearing zeros are preserved. Cited and discovery checks require the co-product
qualifier and keep co-product ownership comparisons separate from by-product ones. The direct printed
rate provides the evidence; no credit add-back or co-product numerator is inferred.

**DESIGN (BD-504e):** `issuer_consistency.mine_stats_identities` also follows the seven Mine Stats
arithmetic identity families across releases. It shows state counts at each identity's earliest registered
appearance beside the all-file counts, then reports whether each later appearance persisted, was corrected,
became broken or was reclassified. The comparison follows semantic keys through moved spreadsheet cells;
ownership, units and region-map versions remain separate. Missing or ambiguous source keys stay listed and
cannot prove persistence or correction. Counts retain not-published and refused instances. Each report
carries its own digest and cited source Claims; the existing assurance root still binds the underlying
identity ledger and registered workbook bytes. Earliest registered evidence does not establish first
publication, and these findings do not supply an issuer pass score.

Disclosure coverage comes from explicit `restatement_note` and `restatement_scope` registry rows. Each run
checks the source digest and complete quoted cell text, then matches exact subjects, lines, occurrences and
whole reporting periods. A future note cannot explain an earlier release. Missing, altered or unusable note
evidence leaves a change unassessed rather than silently declaring it unexplained. The JSON reports source
Claims, applicable note citations, the claim-population digest and the checked disclosure-registry digest.

Inspect a comparison's `current[].claim_id` or `first[].claim_id`, then resolve it directly:

```bash
cargo run -p fmine-cli -- claim show clm_REPLACE_WITH_THE_EMITTED_ID
cargo run -p fmine-cli -- claim why clm_REPLACE_WITH_THE_EMITTED_ID
cargo run -p fmine-cli -- claim trace clm_REPLACE_WITH_THE_EMITTED_ID
```

All three views recheck the registered source hashes and refuse missing or altered inputs. `show` returns
the complete source Claim; `why` explains its evidence, knowledge state, colour and actual admission guards;
`trace` follows its source anchors to the registered workbook, cell, URL and digest. Assessments that the
public projection has not made, including clock freshness and flip margin, remain explicitly absent.
Exact Claim IDs emitted by the built-in synthetic run also resolve, retaining their synthetic evidence.
These additions do not constitute a pass of the full M0 gate.

To resolve a Claim against a particular assurance snapshot, use the same issuer and release bound:

```bash
cargo run -p fmine-cli -- claim show clm_REPLACE_WITH_THE_EMITTED_ID --issuer barrick --through 2026Q2
```

For workbook Claims, the response includes both the assurance root and the keyed Claim projection digest.
The same explicit issuer selection also resolves the recovery report's ownership, training, fitted-model,
operating-input and projection Claims. `show` retains the typed value and canonical body; `why` runs the
recorded Claim guards; `trace` follows the retained parents through the model to the workbook or agreed PDF
source anchors. Missing parents remain explicit. Recovery reads carry their separate model-report digest;
their envelope has no identity-ledger certificate or issuance anchor. The source identity root is identified
separately and does not certify the model. Missing IDs and altered source files refuse instead of returning
a stale cached Claim. Recovery results remain descriptive and uncalibrated.

### Read the public assurance report

Use the same public-lane selection with `--format markdown` to produce a readable report:

```bash
cargo run -p fmine-cli -- assure public --issuer barrick --through 2026Q2 --format markdown > assurance.md
cargo run -p fmine-cli -- assure public --synthetic --format markdown > synthetic-assurance.md
```

The report presents exact printed values and all selected publication vintages by subject, reporting
period, scope and ownership basis. It retains the five identity states, with not-published instances
listed separately, and includes evidence-challenge packets with their operands, certificates and the
documents needed to resolve each visible exception. Consistency histories show original and comparative
filings, later corrections, verified disclosure notes and explicit comparability exclusions.

Source cells, document hashes and Claim IDs remain available in the report. Hidden/template scope has a
separate appendix. PDF transcriptions, recovery-model outputs and any published-cutoff reference
calculations carry their own evidence boundaries; they do not enlarge the identity-ledger certificate.
The workbook inventory links to the registered filed reconciliation pages and gives the PDF SHA-256
and SEC accession for each Barrick workbook. New releases in that registry require a reviewed PDF URL,
digest and page before admission. The vintage helper carries these fields for known-file replays.
The JSON envelope and state root are the same for either presentation. A synthetic report remains
ineligible for a public-lane gate, and a readable report does not turn the current implementation into
a complete M0 gate pass.

### Read company figures with their filed labels

DESIGN (BD-330.S1): an unbounded `assure public` run now includes an optional `company_figures`
section in JSON and **Company figures as quoted** in Markdown. It reads the existing local two-reader
transcription registry and checks the cited registered PDF bytes. Each quotation keeps its printed
token and qualifier, full label, filed page, source hash, publication evidence and agreeing reader role
IDs. Repeated matching quotations become cross-citations; conflicting values, precision or labels refuse.

The supported quantity keys are:

| Quantity | Unit | Basis | Metal coverage | Denominator | Currency |
|---|---|---|---|---|---|
| `company_gold_aisc_usd_per_oz` | `USD_per_oz` | `reported_non_gaap` | `gold` | `attributable_ounces_sold` | `USD` |
| `company_gold_sold_koz` | `koz` | `reported` | `gold` | `none` | `none` |
| `company_gold_reserve_replacement_pct` | `percent` | `excluding_acquisitions_and_divestments` | `gold` | `depletion` | `none` |
| `company_geo_reserve_replacement_pct` | `percent` | `excluding_acquisitions_and_divestments` | `gold_equivalent` | `depletion` | `none` |

All four require `ownership_basis=attributable`. The `basis` field of each transcription contains
semicolon-separated label fields. This invented AISC entry shows the syntax; the source document and
its hash must already be registered, and a second reader must enter the same value and labels independently:

```toml
[[entry]]
doc = "Example_Annual_Report.pdf"
doc_sha256 = "<registered source SHA-256>"
page = 4
table = "Company metrics"
row = "Gold all-in sustaining costs"
col = "2030"
token = "2117"
quantity = "company_gold_aisc_usd_per_oz"
unit = "USD_per_oz"
basis = "window=2030-01-01/2030-12-31;basis=reported_non_gaap;metal_coverage=gold;denominator=attributable_ounces_sold;ownership_basis=attributable;currency=USD"
period = "2030FY"
reader = "reader_a"
```

The seventh label field, `period`, comes from the agreeing transcription. Windows use complete calendar
years: one year uses a period such as `2030FY`; a multi-year window uses `2028-2030` for
`2028-01-01/2030-12-31`. Preserve a printed qualifier with, for example, `;qualifier=close to`.
GEO replacement also requires `;price_deck=<the named filed price basis>`; it cannot borrow another
figure's price deck. Row labels explicitly naming produced ounces cannot support sold-ounce figures.

Annual gold AISC and sold quotations also receive a `workbook_check` when the registered original
fourth-quarter Mine Stats workbook contains the corresponding full-year **Total Gold** row. The check
retains its canonical Claim, displayed and stored numbers, unit, release, workbook hash and printed
company, metric, period and year headers. For AISC, the attributable sold header must come from the same
row and reporting block. Company ownership stays as printed; no single company ownership fraction is
invented.

The result is `equal`, `rounding_overlap` or `different`. It compares displayed decimals exactly;
overlapping closed half-step intervals indicate only a possible rounding explanation. Both assertions
remain visible when they differ. Later comparative releases appear in `workbook_exclusions` and never
replace the original annual value. Missing original-year company coverage leaves a standalone quotation;
ambiguous original counterparts, contradictory labels or altered source bindings refuse. Multiple annual
periods in one filing are supported without treating their same-named quantities as interchangeable.

```bash
fmine assure public --issuer <registered-issuer> --json > assurance.json
fmine assure public --issuer <registered-issuer> --format markdown > assurance.md
```

An absent company population leaves this section `null`; incomplete company reader agreement refuses.
The `--through` mode continues to omit PDF transcriptions. The quotation report has its own digest and
stays outside the identity-ledger certificate. It does not recompute a figure into an issuer's name,
establish complete issuer coverage, or supply the independent human filed-page sign-off. Authentic
company-source admission, HTML exhibit support and that independent review remain open BD-330 work.

### Include declared reserve and cutoff checks in assurance

`assure public --definitions` now includes the complete source-checked document-table assessment in
the main JSON and Markdown report. It uses the same explicit declarations and evaluator as `check tables`,
including reserve filing vintages, signed roll-forwards, multi-year sums, replacement ratios and
source-bound cutoff checks. Same-named quantities in different periods retain their own readings.

```bash
fmine assure public --issuer barrick \
  --definitions repro/barrick/e698_roll_forwards.toml --json > assurance.json
fmine assure replay assurance.json --issuer barrick \
  --definitions repro/barrick/e698_roll_forwards.toml --json
```

The `declared_tables` appendix retains the standalone assessment, checked document hashes, explicit
bases, exact results, pending readers and unavailable individual operands. Arithmetic conflicts remain
findings; missing or altered source files and reader disagreement refuse the combined command. The
workbook anchor and identity certificate stay unchanged. A separate appendix digest binds the table
assessment and the entire baseline payload, including its report-only sections.

Optional `--table-as-of YYYY-MM-DD` limits only the declared document tables. Every declared document
must have a registered publication date at or before the cut; later sources are refused instead of
dropped. It does not date-limit the workbook report or authenticate publication timestamps. Use the same
option when replaying a saved report. Definitions cannot be combined with `--through` or `--synthetic`.
The combined view does not enlarge the workbook certificate or establish a complete real-source M0 gate.

### Include registered HTML evidence in assurance

Use the same explicit mappings as `html claims` to retain web-table Claims alongside the workbook report:

```bash
fmine assure public --issuer example --html-definitions local/html-claims.toml --json > assurance.json
fmine assure replay assurance.json --issuer example --html-definitions local/html-claims.toml --json
```

The `declared_html` appendix preserves the complete standalone HTML assessment, including source hashes,
printed labels, exact tokens, Claims and excluded sources. Gold AISC and sales compare with Mine Stats only
when issuer, subject, physical period, reporting release, unit and printed ownership basis match.
Registered company `Total Gold` requires an explicit attributable label and the AISC row's same-block sold
context; no single company ownership percentage is inferred. Equal points, possible rounding overlap,
different values, unpublished values and unavailable counterparts remain distinct findings.

`--html-as-of YYYY-MM-DD` applies only to the HTML appendix and lists future mapped sources without opening
them. You can also supply `--definitions` with its separate `--table-as-of` cut. Document tables attach first;
the HTML digest then binds the complete preceding payload and both HTML assessments. The workbook anchor
and certificate remain unchanged, and neither appendix expands their scope. Replay requires the same
explicit selections. These options cannot be combined with `--through` or `--synthetic`.

### Replay saved assurance evidence

Save the complete JSON envelope and use the same source selection to reproduce it later.

```bash
fmine assure public --issuer barrick --through 2026Q2 --json > assurance.json
fmine assure replay assurance.json --issuer barrick --through 2026Q2 --json
```

Use `--synthetic` on both commands for the built-in example. Replay verifies the currently registered
workbook bytes and compares the whole envelope, including source membership, derived values, hidden
exceptions, authority flags and the certificate. JSON whitespace and object order are immaterial.
An edited field produces a refusal with its first differing path. A match reports both envelope
hashes and establishes reproducibility against the selected local snapshot and current code.

### Check saved numeric citations

The visible identity ledger's `instances`, `totals` and family-by-state counts carry a `v` value and an
`of` selector over the report's top-level `instances` records. `fmine assure replay` also checks saved
reports that used plain integer counts, including the count values themselves.

Use `fmine check citations assurance.json --issuer barrick --json` to audit the complete saved report.
The command accepts up to 128 MiB and returns the JSON path for each citation finding. For an excerpt,
include the selected workbook filenames and digests in `sources` along with the cited records and their
referenced populations. The command checks visible source cells and replays the supported sums,
residuals, counts and rate bounds. Omitting `--issuer` checks the citation declarations alone.

### Compare registered AISC aggregation layers

DESIGN (BD-273): the same `assure public` run includes `aisc_component_comparisons` in JSON and an **AISC component
comparisons** section in Markdown. For explicitly registered region and subtotal memberships, it compares
the aggregate's printed USD-million component rows with every selected member in the same workbook table.
The report lists each named difference, the reported numerator and sold-quantity gaps, each column's
arithmetic footing, and any unexplained numerator remainder. Each amount uses its own printed precision,
including decimal costs and sales. Exact rounding bounds, original source Claims, file hashes, cell locators
and membership policies remain available alongside a separate report digest.

The report also compares the gold reconciliation's printed company `Total` with its declared regional
population at the same release and reporting period. Company amounts and rates use canonical `Total Gold`
Claims while retaining the printed header, source cells and unknown ownership where no share is stated.
Missing, stale, overlapping or ambiguous membership leaves this comparison unavailable, including two
subtotals that contain the same mine. Company observations also remain inspectable across filing vintages;
they do not enlarge the existing identity-check denominator.

The same comparison also explains the recomputed **USD/oz gap**. Each component difference and any
unexplained numerator remainder is divided by the aggregate's attributable ounces sold; a separate sales
denominator term retains any difference between aggregate and combined member sales. The terms sum exactly
to the gap between the two recomputed rates, and every term carries exact rounding bounds. For example, an
invented subtotal of $850 million on 100 thousand ounces versus members totalling $820 million on the same
sales gives a $300/oz gap; a $30 million G&A difference accounts for that gap arithmetically. These recomputed
rates are distinct from the issuer's printed per-ounce rates. A sales interval reaching zero refuses the
per-ounce calculation while preserving the usable dollar comparison.

Missing members, partial-period membership, incompatible source semantics and unlabelled numeric components
leave the comparison unavailable; cancelling omitted rows cannot make it pass. Printed arithmetic closes
only when the reported numerator is explained by the named differences, every column foots, and the printed
sold quantities agree. These checks never establish accounting reconciliation. Differences are not assigned
to corporate or JV costs, and ownership is not rescaled. Company-level reconciliation needs separately
source-bound company reconciliation evidence beyond the selected regional population. These comparisons
do not establish complete company coverage or complete BD-273 or M0.

### Calculate a cost metric under an explicit definition

`metrics cost` evaluates a declared cost worksheet under a selected AISC or AIC definition from
[`registries/metrics.toml`](registries/metrics.toml). Run the included invented example:

```bash
cargo run -p fmine-cli -- metrics cost --input tests/costs/declared_aisc.toml --definition aisc@wgc-2018 --format markdown
cargo run -p fmine-cli -- metrics cost --input tests/costs/declared_aisc.toml --definition aisc@wgc-2018 --json
```

The [example worksheet](tests/costs/declared_aisc.toml) declares USD 800.01 of mining costs, 300 of corporate
costs, 100 of lease payments and 200 of by-product credits, with 100 gold ounces sold. The selected definition
produces a **USD 1,000.01 numerator and USD 10.0001 per ounce sold**. Its USD 999 income-tax line remains
visible as excluded. Each input receives its inclusion, exclusion or credit treatment from the selected
definition; the receipt also retains inherited rules and any registered successor.

Cost definitions can declare `byproduct_credit_location = "inside_selling_costs"` when the
selling-cost input already includes the credit. A separate credit, including one derived from
priced sales, then produces a refusal. Use `"separate_line"` for separately deducted credits or
`"excluded"` for credits retained with zero contribution. Descendants inherit the declaration
unless they override it. The selected policy appears in the cost receipt.

For a produced-unit cost definition, declare `per_oz_denominator = "produced"` in the metric
registry and supply `ounces_produced` (gold) or `pounds_produced` (copper). The receipt carries the
production quantity and computes the rate from it. Supply exactly one denominator per worksheet.
Definitions without a quantity-basis declaration use sold units. Price-linked sales and copper
waterfall worksheets require sold units.

Use `includes_inventory_adjustments = "true"` or `"false"` on a metric definition and register its
adjustment lines with `kind = "inventory_adjustment"`. Supply signed amounts in the usual `[[cost]]`
rows. An exclusion retains the amount in the receipt with zero contribution. `"undeclared"`
overrides an inherited treatment and refuses any supplied classified adjustment.

The worksheet uses schema `fmine.cost-worksheet.v1`, explicit issuer, subject, period, ownership, basis and
currency, `complete = "true"`, and one denominator field. Each `[[cost]]` names a registered `item` and quoted `usd`
amount; `[[uu]]` rows retain named unknown-risk scenarios, their triggers and downside amounts. Monetary
inputs use major USD units with at most four decimal places. Quantities and shares are exact decimals or
fractions. The calculation does not pass through floating point, and JSON retains exact rational results
and complete canonical input/output Claims, bound to the actual worksheet and metric-registry hashes.

### Value stock on its scheduled reclaim date

```bash
cargo run -p fmine-cli -- metrics stock-value --input tests/stocks/reclaim_value.toml --format markdown
```

The [synthetic worksheet](tests/stocks/reclaim_value.toml) declares opening stock and receipt costs,
posted movements, an ownership basis and a reclaim schedule for one metal in USD. The command
replays the physical stock close and applies dry-tonne moving-average costing. The synthetic pile's
NRV is **USD 974** against **USD 990** of carrying cost, with modeled headroom of about **−176 to +144 USD**.
Use `--json` for exact rational values, the recovery card results and the worksheet SHA-256.
Each optional `[[reclaim_option]]` supplies an ID, an account with scheduled recovery, and an exact
UTC reclaim instant. The comparison uses the same stock close, prices and costs. In the example,
reclaiming on November 6 raises NRV by USD 64 against the November 26 baseline. The one-hour delay
on November 26 is also visible with its distinct UTC instant and exact change in value.
Recovery bounds round outward to one billionth of a fraction. Modeled coverage is `coverage_uncertain`
if the lower bound falls short of carrying cost and the upper bound reaches or exceeds it.
An option with a date before the stock close, a date outside the card domain, or an unrepresentable
exact valuation or change is marked `refused` on its own row. The report retains the baseline and
other options. JSON consumers should check each option's `status` before reading its valuation.
Use `robot-docs` for the field list. Omitting valuation rows returns the cost close on its own.

### Classify project costs before calculating AISC and AIC

DESIGN (BD-060/061): optional `[[project_cost]]` rows carry the assumptions needed by the registered
sustaining/non-sustaining test. The calculation retains each project's inputs, both condition results,
the exact thresholds, its source Claim and the resulting cost-line treatment.

```bash
cargo run -p fmine-cli -- metrics cost --input tests/costs/classified_projects.toml --definition aisc@wgc-2018 --format markdown
cargo run -p fmine-cli -- metrics cost --input tests/costs/classified_projects.toml --definition aic@wgc-2018 --format markdown
```

In the invented example, USD 800 of operating costs plus a USD 200 sustaining pit extension produce
**USD 10/oz AISC** on 100 sold ounces. A USD 400 expansion meets the declared non-sustaining tests:
its largest production, NPV or reserve uplift is 10%, and incremental net cash begins in month 13.
Including that expansion gives **USD 14/oz AIC**. Changing its net-cash assumption to month 12 moves
the same USD 400 into AISC. The pit extension lasts 12 months but has an ore phase of exactly five years,
so it remains sustaining under the registered strict greater-than-five-years test.

A project row names an `id`, `cost_kind`, quoted `usd`, and
`classification_rule = "aisc@wgc-2018"`. Its explicit assumptions are:

| `project_kind` | Required fields | Registered non-sustaining condition |
|---|---|---|
| `new_operation` | Initial development declared by the worksheet | Non-sustaining without a hurdle or a payback assumption |
| `existing_operation` | `uplift_percent`, `months_to_net_cash` | Largest uplift at least 10%, and first incremental net cash after month 12 or explicitly `"never"` |
| `extension` | `duration_months`, `ore_phase_years` | Duration at least 12 months and ore phase strictly longer than five years |

All values are quoted. Supported cost kinds are `capital_expenditure`, `exploration_and_study`,
`capital_exploration`, `capitalised_stripping_and_underground_development` and `leases`. Missing assumptions
refuse. Use `"never"` explicitly when the project has no incremental net cash date. Use one row per
`id` and `cost_kind`. Repeat the same classification rule and assumptions across a project's rows.
The selected cost definition must inherit the stated
classification rule. Direct, declared-driver or fitted-driver lines cannot overlap a generated project
item. Each project cost row retains its separate contribution and input Claim. The calculation is conditional
on the submitted assumptions, with Assumed, Internal and uncalibrated evidence.

For WGC 2018, `lease_payments` is the sustaining cash portion, and `non_sustaining_leases` contributes
only to AIC. Enter cash principal and the applicable financing component once, outside already included
operating amounts. When the worksheet declares separate secondary-metal receipts, use `by_product_credits`
and `co_product_credits` for disjoint amounts. AIC also includes declared
`growth_and_development_costs_not_current_operations`. AISC retains those rows as excluded. [WGC 2018
cost table and FAQ 19](https://www.gold.org/sites/default/files/downloads/2018-11/2018-updated-guidance-note.pdf)

Planned costs can instead declare physical quantities and USD rates in `[[driver_cost]]` rows. Each row
computes **quantity × rate + fixed cost**, then enters the same definition and allocation calculation as a
direct cost. The [planned-driver example](tests/costs/planned_drivers.toml) replaces the USD 800.01 mining
line above with:

```toml
[[driver_cost]]
item = "on_site_mining_costs"
driver = "tonnes_mined"
unit = "dry_t"
quantity = "100.01"
usd_per_unit = "7.5"
fixed_usd = "49.935"
```

Run it with `fmine metrics cost --input tests/costs/planned_drivers.toml --definition aisc@wgc-2018`.
The result is the same USD 10.0001 per sold ounce, with the declared operands retained in the receipt.
Supported driver/unit pairs are `tonnes_mined` or `tonnes_milled` with `dry_t` or `wet_t`, `haulage` with
`dry_t_km` or `wet_t_km`, `electricity` with `kWh`, `reagent` with `kg`, and `labour` with `hour`.
Quantities and rates must be nonnegative exact decimals or fractions; `fixed_usd` is nonnegative and defaults
explicitly to zero. A computed amount that cannot be represented exactly in USD 0.0001 units refuses.
There is no implicit unit conversion or rounding. Direct and driver rows cannot repeat the same registered
item. These are supplied planning assumptions, with source locators for every operand; no rate is fitted from
historical accounts or promoted to calibrated evidence.

To estimate one cost line from observed driver/cost pairs, supply an explicit fitted-driver worksheet:

```bash
cargo run -p fmine-cli -- metrics cost \
  --input tests/costs/fitted_costs.toml --definition aisc@wgc-2018 \
  --fit-driver tests/costs/fitted_driver.toml --format markdown
```

The invented example fits `cost = 150 + (9/5) * tonnes_mined`. At 250 dry tonnes it supplies USD 600
to the declared `on_site_mining_costs` line, yielding USD 6 per sold ounce in the accompanying worksheet.
The receipt retains every observation and accounting-certificate declaration, exact coefficients and
signed residuals, the full coefficient covariance, and separate fitted-mean and new-observation variances.
For this example those variances are 2,250 and 11,250 USD². They are conditional on the explicitly declared
independent, equal-variance error model with fixed drivers; they are not calibrated prediction intervals.

Schema `fmine.cost-driver.v1` accepts 3–128 disjoint observations of equal period duration. It requires an
information cut before the target, explicit observation availability, a supported driver/unit pair, matching
issuer/site/ownership/accounting scope, and a validity domain inside the observed driver range. Constant
drivers, overlapping history, information after the cut, extrapolation and duplicate fitted/direct cost lines
refuse. Signed costs and fitted coefficients remain signed. Arithmetic stays exact through fitting; the
declared `nearest_ties_even_0_0001_usd` policy applies only where the fitted amount enters the existing Money
type, with the exact amount and rounding delta retained. Certificate identifiers are declarations, not
authenticated accounting certificates. Without `--fit-driver`, the existing worksheet output is unchanged.

To combine fitted costs for several named pools, repeat `--fit-driver`:

```bash
cargo run -p fmine-cli -- metrics cost \
  --input tests/costs/fitted_multi_costs.toml --definition aisc@wgc-2018 \
  --fit-driver tests/costs/fitted_driver.toml \
  --fit-driver tests/costs/fitted_labour_driver.toml --format markdown
```

This invented plan combines USD 600 of fitted mining costs and USD 230 of fitted administration costs
with declared community costs, leases and credits. Its exact numerator is USD 855 over 100 sold ounces,
or USD 8.55/oz. Up to 64 cards are accepted; each must supply a different cost pool included by the chosen
definition and match the plan's scope. Duplicate files or pools, overlaps with direct or declared-driver
rows, unused fitted pools and incompatible scopes refuse. Every history, model and prediction remains
in the output, ordered by item regardless of argument order. Each fit crosses its monetary rounding
boundary separately. Joint cost uncertainty remains unestimated because dependence between pools is
undeclared; individual fitted variances are not summed.

The worksheet's cost classification and completeness remain **Assumed, Internal and uncalibrated**. Declaring
a complete population is not independent evidence that omitted costs are zero. This command calculates the
chosen rule; it does not verify issuer filings or close the broader metric-reproduction work.

The same command accepts explicit copper pounds sold under issuer-specific C1 and AISC table rules:

```bash
cargo run -p fmine-cli -- metrics cost --input tests/costs/declared_copper.toml --definition c1.copper@barrick-q2-2026 --format markdown
cargo run -p fmine-cli -- metrics cost --input tests/costs/declared_copper.toml --definition aisc.copper@barrick-q2-2026 --json
```

The invented copper example uses 400 pounds sold and produces a C1 numerator of USD 980
(USD 2.45/lb) and an AISC numerator of USD 1,200 (USD 3/lb). Depreciation and the C1 royalty removal
are reconciliation deductions, distinct from by-product credits; the AISC royalty add-back remains
its own named input. Both calculations retain every excluded cost. These versioned rules describe
the disclosed table's lines; unlisted inventory or nonroutine adjustments refuse.

Specify exactly one of `ounces_sold` (gold) or `pounds_sold` (copper), in actual sold units.
The engine refuses an ounce/pound mismatch, a produced-unit substitution, ambiguous denominators
and an allocation for another metal. Values and labels remain declared assumptions; the example
does not reproduce a rounded issuer rate or establish an audited accounting population.

### Explain a gold or copper unit cost change

`metrics waterfall` compares two complete declared cost worksheets under one registered definition.
For gold, both worksheets supply `ounces_sold` and the bridge reports effects in USD/oz:

```bash
cargo run -p fmine-cli -- metrics waterfall --from-worksheet first-quarter.toml --to-worksheet second-quarter.toml --definition aisc@wgc-2018 --format markdown
```

Copper worksheets supply `pounds_sold` and report effects in USD/lb:

```bash
cargo run -p fmine-cli -- metrics waterfall --from-worksheet tests/costs/declared_copper.toml --to-worksheet tests/costs/declared_copper_later.toml --definition c1.copper@barrick-q2-2026 --format markdown
cargo run -p fmine-cli -- metrics waterfall --from-worksheet tests/costs/declared_copper.toml --to-worksheet tests/costs/declared_copper_later.toml --definition aisc.copper@barrick-q2-2026 --json
```

The invented second period raises cost of sales from USD 1,000 to USD 1,200 and pounds sold
from 400 to 500. The C1 rate falls from USD 2.45/lb to USD 2.36/lb: a +0.45 USD/lb
cost-of-sales effect and a -0.54 USD/lb sold-volume effect close exactly to -0.09 USD/lb.
Under the AISC definition the rate falls from USD 3/lb to USD 2.80/lb, with effects of
+0.45 and -0.65 USD/lb. All other included line effects are zero in this example.

The symmetric additive bridge works with signed costs, including zero or negative net costs.
It reports exact rational rates and contributions, retains both complete cost receipts and all
excluded inputs, and binds the two worksheet hashes and the metric registry to the result.
Multiple project contributions for the same registered item and treatment are summed exactly;
their individual source Claims remain in the original receipts.

Both periods must have the same issuer, subject, ownership, accounting basis, allocation and
definition, use equal-length nonoverlapping periods in increasing order, and contain the same
included accounting components. A missing component is not treated as zero. Independently
reported rates are not supplied by these worksheets, so reported-rate gaps remain unavailable.

This is an **Assumed, Internal, uncalibrated** accounting explanation over declared data.
It does not authenticate an issuer workbook or establish a causal production model.
The numeric enclosures bound evaluation of the declared arithmetic, not measurement uncertainty
or confidence intervals.

### Compare production GEO across named price decks

`metrics geo` applies each versioned price deck to the same declared production quantities, showing each
metal's contribution and the exact change from the named reference. Run the included invented example:

```bash
cargo run -p fmine-cli -- metrics geo --input crates/xtask/testdata/production_geo.toml --format markdown
cargo run -p fmine-cli -- metrics geo --input crates/xtask/testdata/production_geo.toml --json
```

The [GB-27 example worksheet](crates/xtask/testdata/production_geo.toml) holds gold production at 3,200,000 oz
and copper production at 440,000,000 lb. Both decks price copper at USD 4.50/lb:

| Deck / version | Gold price, USD/oz | Copper contribution, GEO oz | Total GEO oz | Difference from reference, oz |
|---|---:|---:|---:|---:|
| budget / example-v1 | 3,000 | 660,000 | 3,860,000 | 0 |
| comparison / example-v1 | 4,500 | 440,000 | 3,640,000 | −220,000 |

Schema `fmine.geo-worksheet.v1` requires explicit issuer, subject, period, ownership, physical basis,
population, currency, included metals and reference deck/version. Each `[[quantity]]` declares `metal`,
`unit` and `amount`; each `[[deck]]` declares `id`, `version`, `basis`, `currency` and `gold_price_per_oz`,
with `copper_price_per_lb` and `silver_price_per_oz` required when those metals are included. Values are
quoted strings; amounts are exact decimals or fractions. Gold and silver use oz, copper uses lb, and
prices are positive major currency units per stated metal unit. Two to sixty-four distinct deck/version
pairs must share the declared currency. Unknown, duplicate or missing fields refuse. Input files are
bounded to 1 MiB; no mass, ownership or FX conversion is implicit.

The receipt retains complete input/output Claims, the submitted file's SHA-256, field locators and a
deterministic digest. Imported inputs remain **Assumed, Internal and uncalibrated**. Omitted metals are
outside the declared population, not independently verified zero. The differences above measure price-ratio
effects on unchanged physical quantities; they establish neither physical production change nor source
accuracy, reserve classification or disclosure authority.

### Solve the ultimate pit of a MineLib UPIT pair

`plan pit` reads a block-value file and a precedence file in MineLib's UPIT format, solves the maximum-value
closed pit by pseudoflow, and checks the solver's certificate again before it answers:

```bash
cargo run --release -p fmine-cli -- plan pit --upit kd/kd.upit --prec kd/kd.prec --format markdown
cargo run --release -p fmine-cli -- plan pit --upit marvin/marvin.upit --prec marvin/marvin.prec --round --list-blocks --json
```

MineLib's files are not in this repository, because their licence is not recorded; download them from MineLib
and pass their paths. Values are scaled to integers at `--decimals` places (default 6, at most 9), so the
reported value is exact at those places. A value with more non-zero places refuses unless `--round` is given.
`--round` rounds half away from zero, counts the values rounded, and reports the bound on the effect: half a
unit per rounded value. Malformed files refuse with the line at fault; nothing is defaulted. The receipt binds
both files' SHA-256 hashes.

On the eleven MineLib UPIT instances, the verb's values equal the GATE-PUSH-PIT1 run
([docs/delivery/GATE-PUSH-PIT1.md](docs/delivery/GATE-PUSH-PIT1.md)), and each rounds to MineLib's published
optimum. The values and arcs are taken as given: no price, cost, recovery or slope is derived or checked, and
the pit is not a reserve, a schedule or a mine plan.

`--candidate <file>` checks a pit from another tool, such as Whittle, Deswik or a MIP solver, against the
certified optimum. The file lists the candidate's block ids. The verb recomputes the candidate's value itself,
counts every unmet precedence requirement (and names the first ten), and reports the exact gap to the optimum
with a verdict: `not_closed`, `optimal` or `suboptimal`. Nothing the candidate says about itself is read. On
MineLib's kd, for example, the optimal pit without its highest-numbered block is `suboptimal` by 132,781.5934, and
with block 0 removed it is `not_closed`, because eight pit blocks require block 0.

### Solve an ultimate pit directly from an OMF block model

`plan pit` also connects the OMF 2 reader to the certified pit solver. Select the regular parent-block
model and its numeric value attribute, and declare the integer value scale and uniform slope cone:

```bash
cargo run --release -p fmine-cli -- plan pit --omf model.omf \
  --block-model orebody --value-attribute value --per-unit 100 \
  --slope-rise 1 --slope-run 1 --slope-levels 3 --round --list-blocks --json
```

All selectors, scale and slope parameters are required. `--round` explicitly accepts binary64 scaling
followed by nearest-integer rounding, with halves away from zero. The certificate proves the optimum of
that **scaled integer model**; it does not prove the optimum of the original unrounded attribute.
The receipt binds the actual OMF bytes by SHA-256 and records the coordinate context, selected attribute,
declared slope, scale, exact scaled value and verification result. Listed block IDs follow OMF order:
U fastest, then V, then W from the bottom upward.

This path accepts regular parent grids with W pointing straight up. It refuses ambiguous model or
attribute names, missing/null values, unsupported geometry and mixed MineLib options. The finite-depth
uniform slope is an explicit modeling assumption; sector-specific slope tables and external OMF
candidate pits remain outside this command. OMF period scheduling is available below. The supplied values
are not independently
derived from prices, costs or recoveries, and the result supplies no reserve classification or slope approval.
The integration tests independently enumerate all closed sets for 24 small authored OMF models, check
source perturbations and signed rounding, and exercise the built executable; these are synthetic checks.

### Share an ultimate-pit certificate

Both `plan pit` forms accept `--certificate-currency CODE --certificate-horizon strategic`
as a pair. Choose `strategic`, `tactical` or `short_term` and use the currency already represented
by the block values. The command makes no currency conversions.
For OMF inputs, an explicit three-letter value unit must agree with the certificate currency.

```bash
fmine plan pit --upit model.upit --prec model.prec --decimals 2 \
  --certificate-currency USD --certificate-horizon strategic --json \
  | jq -er '.payload.plan_certificate.bytes_hex' | xxd -r -p > pit.plancert
fmine-verify plancert pit.plancert --inputs-dir .
```

Share the original files using their workspace-relative paths and keep the JSON report with the
certificate for the selectors, slope and rounding declarations. The MineLib certificate binds
the UPIT/PREC pair and any supplied candidate. The OMF certificate binds the archive. The producer
rechecks the flow proof for the scaled closure model before it seals the exact objective and its
zero optimization gap. The offline verifier checks the sealed frame and, with `--inputs-dir`,
rehashes the input files. Sampling error, VSS and calibration remain unmeasured.

### Screen feed grade against Lane's limiting cut-offs

DESIGN (BD-252). Compare the same feed-grade band with three break-even grades for one declared
period. Lane's mine-, mill- and market-limited cases charge period costs differently. The results
help identify which capacity assumption could change a processing decision.

```bash
cargo run -p fmine-cli -- plan cutoff \
  --input tests/planning/lane_cutoff.json --format markdown
```

The synthetic example uses a 0.20–0.24 g/t feed-grade band. The whole band clears the mine-limited
grade of **1/5 g/t**, straddles the market-limited grade of **5/23 g/t**, and falls below the mill-limited
grade of **4/15 g/t**. Equality clears a threshold. Omit the band to get grades alone. JSON and Markdown
retain the submitted source digest, exact ratios, the metal and currency units, dry metric tonne basis,
and the 100% project basis. The command refuses a declared feed grade whose contained metal exceeds
the ore mass. A break-even grade above that limit is reported as no grade clearing, without a number.

To use grade-dependent testwork, replace `recovery_fraction` with `recovery_curve`. Each knot
declares `grade_per_dry_tonne` and `recovery_fraction`. The calculation interpolates **recovered
metal per dry tonne** between strictly increasing grades. Recovered metal may plateau and must
never decrease. The whole feed band must lie within the declared curve.

```bash
cargo run -p fmine-cli -- plan cutoff \
  --input tests/planning/lane_recovery_curve.json --format markdown
```

In this synthetic example, the 0.30–0.33 g/t band straddles the market-limited grade of **29/90 g/t**.
At a fixed 75% recovery it would clear the market limit throughout. If break-even lies outside the
curve, the report says whether all supported grades clear or whether none do, with no extrapolated
grade. The model covers one product and period with declared opportunity cost and capacities.
Balancing cut-offs for the full mine-life policy and an operative cut-off require further evidence.

Add `grade_tonnage` to screen an already-mined inventory against period capacity. Each bin declares
its `grade_per_dry_tonne` and positive `dry_tonnes`. The same recovery model applies across every
bin. The screen takes the highest grade first and can use a proportional share of the last bin.

```bash
cargo run -p fmine-cli -- plan cutoff \
  --input tests/planning/lane_grade_tonnage.json --format markdown
```

The synthetic inventory has **8 dry tonnes**. Under the mill cap alone, **2 tonnes** would recover
**0.90 g**. With the **0.75 g** market cap also applied, the inventory can supply **1.50 dry tonnes**
and **0.75 g** at this grade order. That takes all the highest-grade bin and **one sixth** of the
next. The positive-contribution row selects feed under both caps and reports **USD 45** after selling
and variable milling costs. If milling rises from **USD 20** to **USD 35 per dry tonne**, the physical
capacity remains **1.50 dry tonnes**. Only the top **1 dry tonne** pays to process, recovering **0.60 g**
and contributing **USD 25**. Break-even feed stays idle. The screen assumes already-mined feed and excludes
fixed and opportunity charges. It does not model blend constraints or an operating policy.

For two assayed parcels, add `blend_impurity_limit` with an `element` and a `maximum_mass_fraction`.
Supply an `impurity_mass_fraction` on each bin as a dry-mass fraction between zero and one. The blend
maximizes variable contribution under the same mill and market caps and the weighted impurity ceiling.
It uses fixed assays, additive recovered metal and divisible feed over one period.

```bash
cargo run -p fmine-cli -- plan cutoff \
  --input tests/planning/lane_impurity_blend.json --format markdown
```

The synthetic blend selects **4/3 tonnes** of low-arsenic feed and **2/3 tonnes** of higher-grade feed,
meeting the **2% arsenic** limit exactly. The clean parcel earns a negative contribution on its own,
and blending it with the higher-grade parcel yields **8/15 g** of gold and **USD 40/3** overall.

Add `blend_energy_budget_kwh` and declare `specific_energy_kwh_per_dry_tonne` for each of the two
parcels to constrain the same blend by grinding energy. Supply the budget alone or alongside the
impurity ceiling. Each parcel's selected dry tonnes multiply its declared specific energy.

```bash
cargo run -p fmine-cli -- plan cutoff \
  --input tests/planning/lane_energy_blend.json --format markdown
```

In this synthetic case, **30 kWh** and the **2% arsenic** ceiling limit the selection to
**1 dry tonne** at 10 kWh/t and **0.5 dry tonnes** at 40 kWh/t. That recovers **0.4 g** of gold
and contributes **USD 10**. Use the energy budget and remaining kWh to distinguish an energy
bottleneck from the existing mill tonnage and market caps. The screen assumes additive energy use.

### Route shared ore to competing destinations

`plan blend` allocates already-mined, divisible ore across up to four destinations in one period. Each
eligible parcel and destination pair declares recovery and haul cost. The optimizer compares contribution
after selling, milling and haul costs. It enforces shared inventory and recovered-metal market caps, plus
each destination's declared tonnage, grinding energy and impurity limits.

```bash
cargo run -p fmine-cli -- plan blend --input tests/planning/route_blend.json --format markdown
```

The synthetic mill and leach case sends **1 dry tonne of clean ore** and **0.5 dry tonnes of rich ore**
to each destination. The mill uses **30 kWh** at **2% arsenic by dry mass**. Together the routes consume
**3 dry tonnes**, recover **0.9 g** and contribute **USD 50**. The report shows the allocation, each
route's usage against its caps, and the unallocated mass of every parcel. The model assumes fixed
per-pair recovery and additive specific energy.

Declare a `shared_energy_budget_kwh` when routes draw from a common energy allocation. Every
eligible pair then needs `specific_energy_kwh_per_dry_tonne`. The common cap applies alongside
any route-specific energy caps, and the report gives aggregate use and remaining kWh. In a
horizon worksheet, declare the shared energy budget on each applicable period.

### Plan when to draw down a stockpile

`plan blend` accepts a horizon worksheet for up to four ordered periods. It maximizes discounted
contribution across all periods while tracking opening, arriving, processed and closing dry tonnes for
each parcel. New ore is available at the start of its declared period. Optional storage caps apply
at each period close. A period's optional `shared_stockpile_cap_dry_tonnes` limits the combined
closing stock across all parcels, alongside their individual caps. The report shows the combined
stock and slack in dry tonnes. Each period has its own routes, operating limits, prices and shared
market cap.

```bash
cargo run -p fmine-cli -- plan blend \
  --input tests/planning/route_blend_horizon.json --format markdown
```

In the synthetic case, carrying the opening tonne to week 2 lets the mill process it alongside
the second tonne that arrives that week. Discounted contribution is **USD 144**, compared with
**USD 82** if a zero-stockpile limit requires processing the opening tonne in week 1. The worksheet
keeps parcel grades fixed and takes arrivals and discounts as declared inputs.

### Value extra mill, power, sales or storage capacity

Add `capacity_options` to a horizon worksheet to compare up to eight quoted options against
the same feasible base case. Each option raises one cap and reruns the whole horizon. The gain
in discounted contribution is the break-even present-value cost of that specific increase. The
report subtracts the submitted cost and shows the best positive options, including ties.
Use `kind: "shared_stockpile"` and a `period` to quote an increase in that period's declared
shared storage cap. Use `kind: "shared_energy"` and a `period` to quote additional kWh against
that period's declared shared energy budget.

```bash
cargo run -p fmine-cli -- plan blend \
  --input tests/planning/route_blend_capacity_options.json --format markdown
```

In the synthetic example, an extra dry tonne of storage lets the mill shift feed to the more
valuable week. It adds **USD 62** in discounted contribution and **USD 37** after the quoted
USD 25 present-value cost. Extra week-two power, plant throughput and offtake add no value at
their submitted increments because the stockpile cap still limits feed. Each option is evaluated
on its own. The quoted cost must already be discounted in the worksheet's currency and
100%-project basis.

Use a `changes` array inside an option to quote two to four capacity increases together.
Each member names a distinct cap and its increase. Submit one present-value cost for the package.
The optimizer applies every member in the same run, then ranks the package alongside the individual
options. In the [package worksheet](tests/planning/route_blend_capacity_packages.json), more power
and more offtake each add zero contribution on their own. Together they shift a tonne into week two
and add **USD 62** in discounted contribution, or **USD 37** after the USD 25 package quote.

### Route ore within named assay limits

Declare up to three distinct constituents in `analytes`, then supply each parcel's dry-mass
fractions in `assays`. For each route, `assay_windows` can set an inclusive minimum, maximum
or both for each constituent. The report shows the achieved blend and each supplied bound.
An idle route has no blend assay. Both the single-period and horizon worksheets accept this form.

```bash
cargo run -p fmine-cli -- plan blend \
  --input tests/planning/route_blend_assay_windows.json --format markdown
```

The synthetic roaster blends sulphide-rich feed with higher-grade feed and diluent.
The result reaches the **3% sulphide-sulphur** and **1.5% arsenic** upper bounds. When
there is only a **3% sulphide-sulphur minimum**, the optimum uses equal quantities
of the sulphide-rich and higher-grade feed. Assays apply to the supplied dry-mass basis,
with fixed parcel grades and additive constituent mass.

### Schedule a circuit with two operating modes

Add a `campaign` to a horizon worksheet and name the two mode routes in `route_modes`.
Supply both routes in every period with their own capacities, assay windows and recovery
assumptions. Declare the opening `initial_mode` and a nominal `switch_cost` in the worksheet
currency. Only one mode can receive ore in each period. A change pays its cost at the receiving
period's discount, including a change before the first period or into an idle period.

```bash
cargo run -p fmine-cli -- plan blend \
  --input tests/planning/route_blend_campaign.json --format markdown
```

The synthetic circuit switches alkaline → acid → alkaline, carries high-carbonate feed across
week two, and earns **USD 568** after discounted changeover costs. A quoted increase in week-three
acid capacity changes the schedule to alkaline → alkaline → acid. Gross discounted contribution
stays at **USD 620**, while changeover costs fall from **USD 52** to **USD 20**. The increase is
worth **USD 32** before the quote and **USD 22** after it. The optimizer checks every mode sequence
and breaks exact value ties by fewer changes, then by the declared mode order. It assumes a
changeover fits between periods.

### Screen firm deliveries and quotes that make them feasible

Set `market_recovered_metal_minimum` in a single period or in each relevant horizon period.
Use the same recovered-metal unit as the market cap. Each period must meet its own
minimum, even if doing so requires processing negative-margin feed.

```bash
cargo run -p fmine-cli -- plan blend \
  --input tests/planning/route_blend_delivery_commitment.json --format markdown
```

The synthetic mill owes 6 g in week one, but both its throughput and market cap limit
delivery to 4 g. Either capacity increase alone is insufficient. The cheapest feasible
package costs **USD 2** and leaves **−USD 1.50** of discounted contribution after the
quote. A **USD 4** package also raises week-two throughput and leaves **USD 0** after the
quote. Each option is evaluated against the same commitments and any declared campaign
constraints. An infeasible baseline with submitted quotes returns
`fmine.route-blend-feasibility.v1`, with the lowest quoted cost and the highest
contribution after the quote shown separately. Incremental value and break-even cost
are unavailable for that baseline.

### Generate and check production schedules with destination splits

`plan schedule` makes the existing PCPSP scheduling and bound solvers available through the CLI.
It reads MineLib block/destination values, precedence arcs and per-period resource limits, constructs
a whole-block schedule, improves its periods and destinations, then tries profitable fractional
destination allocations at fixed mining periods. The best split schedule can then improve its mining
periods while retaining its exact destination fractions, then jointly improve a block's period and
its allocation between two destinations. Every selected schedule is independently checked.
A global Lagrangian upper bound is recomputed from the returned prices over **every model
block**, including negative-value material that can enable a blend.

DESIGN (BD-253). For a MineLib schedule, declare the model's currency and planning horizon to export
its `FMT-PCERT-1` frame. The builder rechecks the selected schedule, discounted value and full-model
bound. The frame retains the original PCPSP, precedence and optional candidate hashes. Its value
scale includes the model's decimal places, share scale and discount scale. The sampling and VSS
fields are absent, and the calibration status is uncalibrated. The offline reader checks the sealed
frame and can rehash the original files under the same workspace-relative paths.

```bash
cargo run --release -p fmine-cli -- plan schedule \
  --pcpsp tests/planning/joint_fractional.pcpsp --prec tests/planning/joint_fractional.prec \
  --candidate tests/planning/joint_fractional.sol \
  --certificate-currency USD --certificate-horizon tactical --json \
  | jq -er '.payload.plan_certificate.bytes_hex' | xxd -r -p > schedule.pcert
cargo run --release -p fmine-verify -- plancert schedule.pcert --inputs-dir .
```

DESIGN (plan §15.4–15.6): when separate period and destination improvements stop, whole-block
search also considers changing both together. A profitable alternative route can move into an earlier
period even when the current route cannot fit there, and an unmined block can enter through a feasible
alternative route. Every accepted move checks predecessor and dependent periods and all signed resource
limits in both the departing and arriving periods before changing the schedule.

```bash
cargo run --release -p fmine-cli -- plan schedule \
  --pcpsp tests/planning/joint_route.pcpsp --prec tests/planning/joint_route.prec \
  --list-schedule --format markdown
```

The synthetic example starts with a route worth **10** in period 1, discounted to **5**. Its capacity
requirement prevents moving that route to period 0, while switching routes in period 1 would lose value.
A joint move selects the alternative route in period 0 for **6**. `--rounds 0` retains the initial value
of **5**. These bounded local moves improve the checked incumbent; the reported upper bound and gap
still determine what is known about optimality.

```bash
cargo run --release -p fmine-cli -- plan schedule \
  --pcpsp tests/planning/split.pcpsp --prec tests/planning/split.prec \
  --candidate tests/planning/split.sol --list-schedule --format markdown
```

The example is invented arithmetic: a half-dump/half-mill allocation gives period values **12 and 21**,
total **33**, while satisfying a signed blending row exactly. An outside candidate uses four columns:
`block destination period fraction`, with zero-based indices and `%` comments. Fractions never round;
each mined block must total exactly one, and every predecessor must be completely mined in the same
or an earlier period. Whole-block candidates can seed further search. A better feasible split candidate
retains its exact routing fractions as the search seed; later routing changes require a strict exact
improvement on the declared share grid. Its original submitted value and feasibility assessment remain
in the report.

LP guidance can generate additional mining sets before local search and fractional polishing:

```bash
cargo run --release -p fmine-cli -- plan schedule \
  --pcpsp tests/planning/lp_guided.pcpsp --prec tests/planning/lp_guided.prec \
  --lp-guidance --list-schedule --format markdown
```

In this synthetic capacity trap, the default greedy start chooses a block worth **10** that uses all
capacity. LP-guided starts find two blocks worth **18** together. The relaxation supplies six bounded
threshold/release starts, reusing duplicates. Every retained schedule passes exact feasibility and
value checks, and only a strict improvement replaces the existing baseline or external split.
The final upper bound still comes from the full-model integer Lagrangian replay.

`--lp-iterations` requires `--lp-guidance`, defaults to 100,000 and accepts 1–1,000,000. The PDLP solve
uses one worker and tolerance `1e-6`. An iteration-limited point may guide search only after finite
`[0,1]` share admission; its row residuals or floating objective never certify a schedule. JSON records
termination, iterations, problem size, generated/searched starts, polished seeds and exact guided value;
the selected schedule records its origin. Explicit size limits refuse excessive LP expansion before
allocation. Omitting `--lp-guidance` leaves those additional LP-guided starts disabled.

Fractional allocations can also be generated without an outside candidate:

```bash
cargo run --release -p fmine-cli -- plan schedule \
  --pcpsp tests/planning/fractional.pcpsp --prec tests/planning/fractional.prec \
  --list-schedule --format markdown
```

This synthetic model earns **5** by processing half a block where the best whole-block choice earns **0**.
The bounded pricing pass proposes destination columns; exact integer interpolation takes the largest
feasible step at the declared share precision and admits only strict value improvements. It checks
every signed resource row, so fractional rounding never buys an infeasible increment. Both the initial
and improved whole schedules are considered, retaining fractional opportunities in material that
whole-block search would otherwise discard. Admitted external whole schedules and their improved
versions can also seed fractional allocations, including mining sets the internal start cannot construct.
This is a heuristic over bounded pricing directions;
it does not claim an optimal fractional destination assignment or alter mining periods during polishing.

DESIGN (BD-252/253, plan §15.6): after selecting the best incumbent, a schedule with genuine destination
splits receives a bounded period search, including when an imported candidate supplied those splits.
Each accepted one-block move strictly improves exact discounted value while preserving all routing
fractions and the mined set. It checks predecessor and dependent periods and every signed resource row
in both the vacated and receiving periods: removing a negative blending credit must not make the old
period infeasible. A final independent check recomputes feasibility and value before the global bound
is replayed. The search uses `--rounds` and at most 262,144 block/precedence/resource/period work units;
exhaustion retains its checked incumbent. `--rounds 0` disables these period moves.

JSON includes `fractional_period_search` for a selected split incumbent, with its seed origin, exact
before/after values, moves, rounds, trials and budget exhaustion. A strict improvement sets
`selected.origin` to `fractional_period_search`. The independent synthetic CLI example advances an
imported split schedule from **22.5 to 25** without changing any route fraction. This neighborhood does
not change fractions, add or drop blocks, or move several blocks simultaneously; it supplies no new
optimality claim.

DESIGN (BD-252/253): exact block insertion also searches unmined blocks, including from an empty
incumbent. A block can enter when its predecessors are already mined and a complete allocation fits
every signed resource row. The search starts with one or two destinations. If it stalls, the same
round also tries allocations across three destinations.

```bash
cargo run --release -p fmine-cli -- plan schedule \
  --pcpsp tests/planning/split_only.pcpsp --prec tests/planning/split_only.prec \
  --share-decimals 2 --list-schedule --format markdown
```

In this synthetic example, either whole route exceeds a different resource limit. The exact 50/50 split
admits one complete block worth **10**, without an external candidate. Every accepted insertion strictly
increases discounted value while preserving existing assignments. An exact share absent from the
declared decimal grid is not rounded into feasibility. The search uses `--rounds` and its own 262,144
work-unit limit. `--rounds 0` disables it. `fractional_insertion_search` reports the seed, inserted count,
three-destination insertions, exact values and consumed work. Run the same command with
`--pcpsp tests/planning/three_route_split.pcpsp` for a synthetic **20/30/50** insertion worth **23**
that needs all three routes. For each triple, the search first checks exact intersections from at most
256 pairs of resource and positive-share boundaries. The adjacent representable shares are checked
against every signed constraint. This finds narrow mixtures that a regular sample can miss; the
independent synthetic oracle includes the unique **12.3456% / 23.4567% / 64.1977%** blend. The existing
101-share sampling pass remains as a fallback. Optional intersections outside checked integer arithmetic
are skipped. Bounded candidate discovery can still miss feasible allocations; it does not establish
global optimality. Nontrivial cycles, loss-making prerequisite bundles, simultaneous insertions and
allocations across four or more destinations remain outside this bounded search. Final feasibility and
the full-model upper bound are independently recomputed.

DESIGN (BD-252/253): the subsequent joint search can move one block and change its destination fractions
in the same step, or improve its routing within the current period. It checks every destination pair
against exact signed resource inequalities and chooses the best representable fraction on the declared
decimal grid. Every accepted move preserves the mined set, precedence and feasibility in both affected
periods. This crosses capacity traps that a fixed-fraction period move cannot cross.

```bash
cargo run --release -p fmine-cli -- plan schedule \
  --pcpsp tests/planning/joint_fractional.pcpsp --prec tests/planning/joint_fractional.prec \
  --candidate tests/planning/joint_fractional.sol --share-decimals 2 \
  --list-schedule --format markdown
```

The synthetic input declares an imported schedule worth **27.5**. Its third block sends 75% to the mill
in period 1. That allocation cannot fit in period 0; changing the mill allocation to 50% while moving
the block earlier raises the total to **30**. `--rounds 0` retains the original schedule. The separate
`joint_period_route_search` report shows the seed, exact values, route/period move counts and work budget.
At most 262,144 work units and the requested rounds are used; exhaustion retains complete feasible
improvements. Only one block moves at a time, and its new allocation uses at most two destinations.
The method supplies no additional optimality claim; the independent full-model bound still applies.

The JSON reports the input hashes, decimal scales, rounding counts, exact rational discounted value,
resource usage, candidate infeasibility witnesses, bound prices and gap. `--list-schedule` includes
canonical solution text that the same reader accepts. Structural candidate errors refuse. A structurally
valid but infeasible candidate remains a reported finding and cannot become the selected schedule.

Value and resource scales default to six decimal places; `--decimals`, `--use-decimals` and
`--share-decimals` accept 0–9. Shares default to nine places. Values with excess precision refuse unless
`--round` is requested; resource uses round up and limits down. `--rounds` defaults to 20 and
`--bound-steps` to 64. Period-zero discount is `2^40`, and later integer factors follow the disclosed
floor recurrence. All reported monetary comparisons use those same factors.

The certificate covers the supplied deterministic model and rounding convention. A positive gap is
distance to an upper bound, not proof that the incumbent can be improved by that amount. General side
constraints, lower/equality resource limits, stochastic sampling error and empirical input calibration
remain outside this slice. The independent Python Fraction oracle checks the actual binary against the
example and 16 generated models, including exhaustive feasible schedules and independent dual-price
replay; these are known answers, not operating-mine validation.

### Compare OMF pit shells across revenue factors

`plan shells` solves a nested family of pit limits from explicitly supplied revenue and cost attributes.
It checks each scaled integer optimum and verifies that every shell contains the preceding shell.
The OMF archive and the declaration both retain their SHA-256 identities in the result.

```bash
cargo run --release -p fmine-cli -- plan shells \
  --omf model.omf --spec shells.json --list-blocks --json
```

For numeric parent-block attributes `revenue` and `cost` with the same nonempty unit label on a regular
block model named `orebody`, `shells.json` can contain:

```json
{
  "schema": "fmine.omf-shells.v1",
  "block_model": "orebody",
  "revenue_attribute": "revenue",
  "cost_attribute": "cost",
  "per_unit": 100,
  "value_rounding": "nearest_integer_half_away_from_zero",
  "slope": {"rise": 1, "run": 1, "levels": 3},
  "factors": [{"num": 1, "den": 2}, {"num": 1, "den": 1}, {"num": 3, "den": 2}]
}
```

Every field is required. Factors are positive exact integer fractions, strictly increasing as written;
the command does not sort or deduplicate them. Revenue and cost are separately scaled and rounded to the
nearest integer, halves away from zero. At factor `num/den`, the reported objective is exactly
`sum(num * scaled_revenue - den * scaled_cost) / (per_unit * den)`. Scaled revenue must be nonnegative;
signed costs are supported. Different or missing unit labels refuse, and no conversion is inferred.

The report gives each shell's exact objective, total blocks and newly added blocks. `--list-blocks` adds
`first_shell`: one zero-based shell index per original OMF block, or null if absent at every factor.
Block order is U, then V, then W from bottom upward. The independent actual-binary oracle enumerates
small synthetic models, including tied optima, signed costs and exact rational factor boundaries.

Certificates cover the declared scaled integer model and finite-depth uniform slope cones. The existing
solver checks flow witnesses internally; this report does not export them. Shells are mathematical pit
limits, with no designed-pushback, reserve, approved-slope, raw-float optimum or execution claim.

### Compare an engineered pit design with its optimized shell

`plan design` measures the value and material changes between a closed OMF design surface and the
certified ultimate-pit shell of the same block model. It reports what the design leaves outside, what it
adds beyond the shell, and their signed difference, with geometric uncertainty retained as intervals.

```bash
cargo run --release -p fmine-cli -- plan design \
  --omf model.omf --spec design.json --list-blocks --json
```

For a regular block model named `orebody` and an engineer's closed surface named `designed_pit`, an
explicit declaration can be:

```json
{
  "schema": "fmine.omf-design.v1",
  "block_model": "orebody",
  "value_attribute": "value",
  "value_per_unit": 100,
  "value_rounding": "nearest_integer_half_away_from_zero",
  "surface": "designed_pit",
  "depth": 2,
  "slope": {"rise": 1, "run": 1, "levels": 3},
  "quantities": [
    {"attribute": "dry_tonnes", "per_unit": 10},
    {"attribute": "contained_gold_oz", "per_unit": 1000}
  ]
}
```

Each selected attribute must be a complete parent-block quantity with an explicit nonempty unit label.
The command does not derive metal from grade, convert wet to dry tonnes, or infer a valuation model.
It scales the declared block totals and assumes each is uniformly distributed within its block.
Every reported endpoint is an integer numerator over `per_unit * 8^depth`, so signed costs and material
fractions retain exact arithmetic after the declared scaling. `quantities: []` compares value alone.

Both input hashes, the certified shell objective, and the surface selector are retained. With
`--list-blocks`, the output also includes shell membership and the lower/upper number of design
sub-cells for every original OMF block. Block order is U, then V, then W from bottom upward.
Increasing depth can narrow the surface-intersection intervals; conservative work bounds refuse
requests that would require excessive triangle/cell processing.

The surface must be closed and lie entirely within the model. Geometry inherits the existing volcert
nominal sub-cell and winding-classification limits; the intervals are not statistical confidence
intervals. The design's slopes are not checked, so its value can exceed the slope-constrained shell's
value and the signed loss can be negative. This comparison supplies no geotechnical sign-off,
reserve, operational schedule or execution authority.

### Schedule an OMF block model under resource limits

`plan schedule` also accepts an OMF model and a separate JSON declaration. It constructs a whole-block
schedule, improves it by local search, checks every precedence and capacity row, and computes a global
Lagrangian upper bound on the **same integer-discount objective**. Both input files retain their SHA-256
identities in the report. This connects the OMF scheduling kernels to an executable workflow.

```bash
cargo run --release -p fmine-cli -- plan schedule \
  --omf model.omf --spec schedule.json --list-schedule --json
```

For example, `schedule.json` can declare the following assumptions for numeric parent-block attributes
named `value` and `tonnes` on a regular block model named `orebody`:

```json
{
  "schema": "fmine.omf-schedule.v1",
  "block_model": "orebody",
  "value_attribute": "value",
  "value_per_unit": 100,
  "value_rounding": "nearest_integer_half_away_from_zero",
  "slope": {"rise": 1, "run": 1, "levels": 3},
  "periods": 3,
  "discount": {"rate": 1, "scale": 10},
  "capacities": [
    {"attribute": "tonnes", "per_unit": 1, "limits_scaled": [10000, 12000, 12000]}
  ],
  "search_rounds": 20,
  "bound_steps": 64
}
```

The discount rate is `rate / scale` per period, here 10%. Period zero has factor `2^40`; each later
factor is `floor(previous * scale / (scale + rate))`. Values round to the nearest integer after scaling;
resource uses round upward. Capacity limits are **already scaled integers**, not unscaled tonnes or
implicitly converted quantities. Each row must have exactly one nonnegative upper limit per period.
Signed per-block uses are supported for declared blending rows. All declaration fields above are
required, and unknown or duplicate fields refuse.

To check a schedule exported by another planning tool, add
`"candidate": {"attribute": "mining_year", "first": 2027}`. The numeric OMF attribute then maps 2027 to
period zero, 2028 to period one, and null to unmined. The report preserves the candidate's original value,
capacity overruns and unmet-precedence witnesses. Only a feasible candidate can seed local search or
replace the selected schedule; a structurally valid but infeasible candidate remains visible as a finding.
The empty schedule remains an available zero-value incumbent.

JSON schema `fmine.plan-schedule.omf.v1` reports the selected origin, exact rational discounted value,
per-period values and resource usage, and independently replayed bound prices and gap. `--list-schedule`
adds one zero-based period or null per original OMF block, in U/V/W bottom-up order. A positive gap is
distance to a verified upper bound; it does not prove that much improvement is achievable. The certificate
covers the scaled deterministic model and finite-depth uniform slope cones. It supplies no reserve
classification, approved slope, execution authorization or optimum for the original unrounded attributes.

The declaration is bounded to 1 MiB and the OMF archive to 1 GiB. Work limits include 256 periods,
32 resource rows, 1,000 search rounds, 256 bound steps, one million block-period cells and a conservative
eight-million-arc bound before slope construction. Unsupported geometry, ambiguous selectors, null value
or capacity attributes, invalid candidate periods and oversized expansions refuse. OMF schedules use one
destination per block; the MineLib path above provides destination splits and optional LP guidance.

#### Share the schedule and its checked bound

Pass the currency already used by the block values and choose a planning horizon. The command
exports the same scaled incumbent and integer Lagrangian upper bound shown in its report.
An explicit three-letter OMF value unit must agree with the certificate currency.

```bash
fmine plan schedule --omf model.omf --spec schedule.json \
  --certificate-currency USD --certificate-horizon tactical --list-schedule \
  --json > schedule-report.json
jq -er '.payload.plan_certificate.bytes_hex' schedule-report.json | xxd -r -p > schedule.plancert
fmine-verify plancert schedule.plancert --inputs-dir .
```

The certificate binds the OMF archive, JSON declaration and any imported LP value files by
workspace-relative path and SHA-256. Share those files, the certificate and the JSON report,
which contains the selected periods in OMF block order. The producer replays the integer bound,
including when LP guidance supplies the selected schedule. The offline verifier checks the
sealed frame and rehashes the inputs. Sampling, VSS and calibration are unmeasured.

#### Solve the OMF relaxation with an external solver

Export the source-bound LP without running the schedule search:

```bash
cargo run --release -p fmine-cli -- plan schedule \
  --omf model.omf --spec schedule.json --export-lp --json > lp-export.json
jq -r '.payload.mps' lp-export.json > schedule.mps
jq -r '.payload.mps_sha256' lp-export.json
```

The MPS uses a minimization of negated discounted value. Columns `C0`, `C1`, and so on represent
by-period block shares: `C(t*n+b)` is the share of block `b` mined by period `t`. Blocks use the engine's
top-down order, which reverses OMF's vertical layers; each layer retains U/V ordering. The comments
bind the complete OMF and declaration SHA-256 digests. Preserve them and the returned MPS digest.

Solve that file with an external LP solver, then supply complete named values, one `name value` pair
per line. `primal.txt` uses every column name (`C0 0.5`, for example); `dual.txt` uses every row name
(`R0 -2.5`, for example). Blank and `#` comment lines are accepted. Names cannot be missing or repeated;
values must be finite, and primal shares must lie in `[0,1]` without clamping.

```bash
cargo run --release -p fmine-cli -- plan schedule \
  --omf model.omf --spec schedule.json \
  --lp-sha256 <mps-sha256-from-export> --lp-primal primal.txt --lp-dual dual.txt \
  --list-schedule --format markdown
```

Either value file may be supplied alone. A zero-row LP accepts an empty or comments-only dual file.
The source-bound MPS digest must match the reconstructed export; changes to the OMF or declaration,
including whitespace and search controls, require a new export. The command retains each value file's
SHA-256. It never starts an external solver.

Imported primal shares guide six searched schedule starts. They do not establish LP feasibility or
optimality. Only a strictly better exact incumbent replaces the existing baseline or candidate; its
precedence, resource use and integer-factor value are independently rechecked.

Imported row multipliers produce a **separate certificate for the exported binary64 LP**. Its raw upper
bound is in scaled value units; `value_per_unit` states how the input values were scaled. Floating casts
and `(1 + rate/scale)^(-t)` discount factors can differ from the exact integer schedule model, so this
bound never tightens the schedule's integer Lagrangian certificate or gap. Incorrect multiplier signs
can yield a loose bound, and unrepresentable arithmetic leaves an explicit `no_finite_bound` result.
No solver-reported objective or status is trusted. Additional preallocation checks bound LP columns,
rows, nonzeros and estimated MPS text; each imported file and exported MPS is limited to 64 MiB.

### Turn registered HTML tables into cited Claims

`html claims` reads local, registered HTML filings and explicit label mappings into canonical public Claims:

```bash
cargo run -p fmine-cli -- html claims --issuer example --definitions local/html-claims.toml --format markdown
cargo run -p fmine-cli -- html claims --issuer example --definitions local/html-claims.toml --as-of 2025-05-01 --json
```

The supported site population includes AISC, TCC, gold and copper production and sales, gold-equivalent
production, processed/head grade and recovery. Registered company `Total Gold` also supports gold AISC
per sold ounce and attributable gold sales when the mapped source explicitly prints the attributable
basis. Company scope retains its printed basis without inventing a scalar share. Printed numbers remain
exact, including large decimals and accounting parentheses.
Each result contains its full Claim receipt, period and publication vintage, ownership, unit, printed token,
exact decimal value and step, original table/cell anchor and byte range. Label citations and both the mapping
and source-registry hashes explain how the source became that Claim. Dashes, `n/a`, empty cells and numeric
zero remain distinct; an applicable registered disposal or withholding rule remains visible.

Register a filing in `registries/sources/<issuer>.toml` with a separate `[[html]]` row. This template shows the
required grammar; replace the example metadata, byte count and digest with the actual source evidence:

```toml
schema = "fmine.sources.v1"
issuer = "example"
corpus_dir = "local/filings"
retrieved_utc = "2025-05-01T12:00:00Z"
url_prefix = "https://example.invalid/"

[[subject]]
name = "Site A"

[[html]]
file = "filing.html"
release = "2025Q1"
url = "https://example.invalid/filing.html"
url_basis = "fetched and verified 2025-05-01"
published_at = "2025-05-01"
published_at_basis = "FACT: <citation establishing this publication date>"
bytes = 1234 # Replace with the actual file length.
sha256 = "<64 lowercase hexadecimal characters for the actual file bytes>"
```

An optional `dir` on `[[html]]` overrides `corpus_dir`. HTML registrations require no PDF page count. The
mapping names a data cell and the five labels establishing its interpretation; it never supplies an amount.
For a table whose rows are `Site A | 100%`, `AISC | 2025Q1`, and `US$/oz sold | 10.00`, the mapping is:

```toml
schema = "fmine.html-claims.v1"
issuer = "example"

[[claim]]
id = "site_a_aisc_q1"
file = "filing.html"
table = 1
cell = "B3"
subject_cell = "A1"
subject_label = "Site A"
period_cell = "B2"
period_label = "2025Q1"
metric_cell = "A2"
metric_label = "AISC"
unit_cell = "A3"
unit_label = "US$/oz sold"
ownership_cell = "B1"
ownership_label = "100%"
```

Table numbers start at one. Labels must match the decoded cell text exactly and satisfy the supported
grammar: for example `AISC` / `All-in sustaining costs`, `TCC` / `Total cash costs`, `Gold-equivalent
production`, `Head grade`, or `Recovery`. Cost units explicitly state USD per ounce sold; GEO uses `koz`,
grade uses `g/t` or `%`, and recovery uses `%`. Ownership is `100%`, `100% basis`, or an explicit
`Attributable (60%)`-style percentage. Subjects must be registered sites; regions and company totals are
outside this adapter. Merged label cells retain their original anchors, and one merged numeric origin
cannot be imported as multiple observations.

For comparative columns under a shared heading such as `For the three months ended June 30,`,
set `period_cell` and `period_label` to that heading and add the separate year, for example
`period_year_cell = "C3"` and `period_year_label = "2024"`. Each header must cover the amount's
column above its row. The Claim cites both cells. The same layout supports Q1 through Q4, half-year,
nine-month and full-year calendar periods with explicit duration and end date.

When a filing splits a negative amount like `(1,250.50)` across two cells, keep `cell` on the opening
fragment and add `accounting_close_cell = "C3"` if C3 holds the adjacent closing parenthesis. Both cells
must originate in the same row. The report keeps both byte ranges and locators, and its exact number
retains the sign and the two printed decimal places.

The optional publication cut excludes later mapped sources **before opening their files** and lists those
exclusions. Earlier releases and later comparatives keep separate Claims. These dates are the cited registry
dates, not independently authenticated timestamps. Inputs stay inside the selected workspace; HTML files
are bounded to 8 MiB and mapping files to 1 MiB. Extraction is offline and uses no browser, unit conversion
or inferred table layout. HTML metric keys remain separate from workbook definitions, so importing a TCC or
GEO figure does not establish its credit treatment or price-deck equivalence.

The offline filing replay checks 63 printed cost values and their byte ranges across three panels
in a filed SEC exhibit. It also checks the 21 split negatives among 84 gold cost-component figures.
The `html claims` examples use invented issuer mappings. Full Claim receipts
are returned directly by that command. [Replay the real-file extraction check](repro/barrick/README.md#check-the-filed-html-cost-tables).

### Check a disclosure draft against registered HTML evidence

The same HTML mapping can supply the Claims checked by disclosure lint:

```bash
cargo run -p fmine-cli -- lint draft.md --issuer example \
  --html-definitions local/html-claims.toml --format markdown
cargo run -p fmine-cli -- lint draft.md --issuer example \
  --html-definitions local/html-claims.toml --discover --as-of 2025-05-01 --json
```

Use actual registered sources and mappings as described above. A cited equality links the printed number
to its canonical Claim ID with `[10.00 USD/oz sold](fmine:clm_ID)` and states the subject, period, ownership
basis and metric. `--discover` searches the selected semantic population for an uncited equality; the
amount never chooses among competing vintages. The existing checker retains mismatches, excess precision,
stale citations and ambiguity. Current HTML cost mappings do not establish by-product or co-product credit
treatment, so a draft asserting either treatment remains unchecked rather than borrowing a workbook rule.

The report includes the full HTML value and label citations, source hashes, mapping and registry evidence.
An optional date filters future filings before their bytes are read and reports source publication separately
from numeric agreement. It does not prove that the current mapping or registry existed on that date.
This selector reads only the mapped HTML population and cannot be combined with `--through` or `--synthetic`.

The same report now includes a separate `source_arithmetic` receipt for extensive quantities: gold and
copper production and sales. Gold uses koz, copper production uses kt, and copper sales use Mlb
(millions of pounds). It derives Q2 from H1−Q1, Q3 from 9M−H1 and Q4 from FY−9M, or H1/9M/FY
from complete Q1-based quarter sums. Exact printed rounding bounds propagate through every operation;
the result distinguishes a supported draft enclosure, a contradiction and precision the sources do not
establish. Every operand must match the site, year, unit and ownership basis, with one eligible source per
required period. Missing periods, unusable values and competing vintages remain explicit. The receipt keeps
the full source ancestry and publication evidence, and its digest binds both the draft and selected sources.
An arithmetic result is a derived Claim, not a new issuer disclosure; direct assertions and explicit citation
verdicts remain visible, and intensive rates are not subtracted or summed.

For gold AISC/cost of sales and copper AISC/C1/cost of sales, the receipt can also derive a conditional
quarterly rate from two cumulative rates and their matching metal sales in the **same filing**.
Gold sales must be printed in koz; copper sales must be printed in Mlb (millions of pounds). Production
quantities and tonnes are not substituted or converted into a sold-pound denominator. It subtracts the implied
cumulative costs and divides by incremental sales, preserving the sales variables shared by numerator
and denominator. All four operands must have the same printed ownership basis; their complete rounding
enclosures must establish positive incremental sales. Signed rates remain signed. The report shows the
exact enclosure, four source Claims and the assumption of an unchanged issuer cost definition. It does
not infer by-product/co-product treatment or turn the derived rate into an issuer disclosure. Missing
sales, competing vintages, incompatible bases and denominators that could be zero remain explicit.

### Select affordable capital bundles under shared scenario risk

DESIGN (BD-229, plan section 23): `decide program` constructs and compares static combinations of declared
capital candidates. Run the invented GB-30 exercise:

```bash
cargo run -p fmine-cli -- decide program tests/capital/gb30.toml --format markdown
cargo run -p fmine-cli -- decide program tests/capital/gb30.toml --json
cargo run -p fmine-cli -- decide program tests/capital/gb30.toml --brief
```

The example has an USD 800M budget and three USD 400M packages: brownfield A, greenfield E and buyback D.
Every package supplies net delta-NAV under the **same five named scenarios**. Without the risk limit, A+E
has the highest mean at USD 372M. Its worst-20% signed loss is USD 210M. A USD 150M tail-loss ceiling selects
**A+D**, whose mean is USD 241.18M and tail loss USD 130.6M. The expected-value cost of that constraint is
USD 130.82M. These exact answers use the plan's displayed rounded buyback inputs; they reproduce its
one-decimal presentation of 241.2M and 130.8M without treating those rounded figures as exact inputs.

The brief shows the threshold for the next decision. In GB-30, increasing the tail-loss limit by
**US$60M to US$210M** first admits a higher-value package. A+E then adds **US$130.82M** of modeled
expected value. The existing budget, funding and structural constraints still apply. The brief also
shows both sets of co-winners, the hold-cash case and any declared stress and resampling results.
It supports total-USD static programs and source-derived investment portfolios.

The strict `fmine.capital-program.v1` model declares `budget`, `tail_mass`, optional `max_tail_loss`, a common
USD valuation basis, the `additive_net_delta_nav` convention and explicit reference-class adjustment bases.
It contains `[[state]]`, `[[candidate]]`, complete `[[payoff]]` rows, optional `[[requires]]` edges and named
`[[uu]]` risks. Candidates sharing an `exclusion_group` cannot appear together. Monetary values are quoted
major USD amounts with at most four decimal places; weights and tail mass are exact rational strings.

The evaluator examines every subset of at most eight candidates on at most 256 states. It keeps every
structurally rejected bundle and reason, all risk-rejected comparisons, hold-cash and every exact co-winner.
Spending constrains the budget; it is **not deducted again** from already-net payoffs. Portfolio CVaR comes
from summed payoffs within each shared state, including fractional tail-boundary mass, so dependence remains
in the calculation. Full input/output Claims, source bytes, constraints and adjustment bases bind the receipt,
including candidates that never win.

#### Build a portfolio directly from operating investment sources

`decide program` also accepts `fmine.capital-investments.v1`. Each candidate names an investment manifest
and one of its alternatives; the command recomputes every underlying physical and commercial bundle and
derives the capital cost and state returns. Run the source-based example:

```bash
cargo run -p fmine-cli -- decide program tests/capital/production_investments.toml --format markdown
cargo run -p fmine-cli -- decide program tests/capital/production_investments.toml --json
```

The manifest declares a shared scenario interpretation, an additivity basis, the budget and tail-risk policy.
All source investments must use identical named states, exact weights, valuation dates, period windows and
discount factors. Candidates on the same physical boundary and circuit must share an exclusion group,
including when separate manifest paths describe the same operation. Prerequisites and exclusions apply
before ranking; the source alternative need not have won its standalone comparison.

The `additive_discounted_incremental_cash` convention values the declared cash periods. Initial capex
constrains the budget and is already deducted in each source return. The engine sums returns within each
shared state before calculating portfolio risk and regret, retaining every bundle, rejection and tied winner.
JSON includes the complete source receipts and original bytes, with hashes binding the full calculation.
Source-local downside screens are refused here: the portfolio's joint risk policy is declared explicitly.
This comparison does not establish full lifetime NAV, terminal value, financing capacity, interim liquidity
or project interactions; those require additional source models.

To record a source-derived choice, copy a `bundle_id@comparison_digest` action from
`payload.journal_actions` into `decide journal record --action`. Recording recomputes the comparison
from the same workspace. A change to a source worksheet invalidates the reviewed action. The journal
keeps the original portfolio manifest, exact comparison summary, selected bundle, result Claim ID and
source receipt digests. Keep the full `decide program --json` output if you need the underlying source
worksheets later. The bounded journal snapshot contains their digests.

#### Stress capital choices under declared scenario-weight shifts

DESIGN (BD-229, plan sections 22.5 and 23.3): an optional `[[robustness]]` declaration compares every
**nominally feasible static bundle** over a finite-support Wasserstein-1 ball. It reports worst-case mean
value and worst-case expected same-state regret, preserving every tied winner and a separate exact
primal/dual transport certificate for each objective. The nominal capital selection remains visible.

Run the entirely synthetic, two-state example:

```bash
cargo run -p fmine-cli -- decide program tests/capital/wasserstein.toml --format markdown
cargo run -p fmine-cli -- decide program tests/capital/wasserstein.toml --json
```

INFERENCE from the example's declared payoffs, weights and quarter-unit transport radius, in USD millions:

| Bundle | Nominal mean | Worst-case mean | Worst-case expected regret |
|---|---:|---:|---:|
| Hold cash | 0 | 0 | 20 |
| Risky project | 12 | 4 | 10 |
| Safe project | 8 | 8 | 12 |

The risky project wins on nominal mean and minimax expected regret; the safe project wins on maximin mean.
The joint bundle exceeds the budget and stays in the exclusions. These are synthetic known-answer
comparisons, not investment recommendations or empirically calibrated probability estimates.

The declaration supplies `method = "wasserstein_1"`, an exact rational `radius`, `metric_basis` and
`radius_basis`. Each `[[transport_distance]]` supplies `from`, `to` and rational `value`; all ordered pairs,
including zero diagonals, must be explicit and form a proper metric. No geometry or radius is inferred
from state names or payoff values. Input bytes and source-bound Claims retain those assumptions.

Structural, cash, debt, contractual and share-count constraints apply over the original complete state
support. The original nominal primary and secondary tail-loss screens determine the mean/regret comparison
population. Models with a per-share objective stress each state's exact whole-bundle NAV per actual share.

Every declared primary or secondary entity tail-loss cap also receives an exact worst-CVaR check over
the same finite-support ambiguity set. Each cap keeps its original tail mass and USD or actual USD/share
basis. Its certificate retains a feasible stressed law, worst-tail submass and matching transport/threshold
upper bound. Separate robust-tail feasible sets and maximin-mean/minimax-regret co-winners require every
declared cap to hold. Regret keeps the original nominally feasible benchmark; nominal selections and
adaptive value remain separate. Equality to a cap passes. If every choice fails, the robust-tail winner
lists are empty.

The example declares a zero cap on the worst-half loss. All amounts below are USD millions:

| Bundle | Nominal worst-half loss | Worst-case worst-half loss | Satisfies the cap throughout |
|---|---:|---:|---|
| Hold cash | 0 | 0 | Yes |
| Risky project | -4 | 12 | No |
| Safe project | -8 | -8 | Yes |

Risky remains the nominal expected-value winner. Safe wins both robust-tail filtered comparisons at the
declared radius of 1/4. These are conditional model calculations; geometry/radius calibration and omitted
regimes remain outside this slice.

The report exposes adversarial distributions, transported mass, transport cost, dual multipliers,
dual potentials and exact zero duality gaps. It retains empty eligible populations, rejected bundle IDs
and all co-winners. Geometry is limited to 64 states. Combined work is bounded before enumeration by
`(static subsets + policies) × (2 + 128 × declared tail limits) × states² ≤ 2,097,152`;
each tail check permits at most 128 exact transport calls and refuses unresolved convergence.
The same explicit declaration also supports two-stage policies, described below. The option can coexist
with the separate bootstrap diagnostic, and an absent declaration preserves the prior report shape.

#### Measure whether the selected program changes under scenario resampling

DESIGN (BD-229, plan sections 22.5 and 23.9): an optional `[[selection_stability]]` declaration adds
deterministic weighted bootstrap comparisons to either a static portfolio or a two-stage policy model:

```toml
[[selection_stability]]
method = "weighted_multinomial"
seed = "229"
replicates = "200"
draws_per_replicate = "5"
sampling_basis = "Synthetic sensitivity experiment on the declared five-state law; no empirical sample-size claim"
```

All fields are quoted strings. `seed` is an unsigned 64-bit integer, `replicates` is between 200 and 2,000,
and `draws_per_replicate` is between 1 and 4,096; combined work also has an explicit admission limit.
The sampling basis explains the chosen experiment size. It is not an inferred effective sample size or
evidence that scenario rows are independent historical observations. Each replicate draws from the original
declared weights, with replacement, and uses the resulting **same state-count vector across every alternative,
valuation entity, static portfolio and adaptive policy**. Sampling never combines marginal project outcomes.

Structural eligibility remains fixed over the complete original support. Omitting a Bad-state draw cannot
erase its cash-floor failure, unmet capital call, nonpositive share count or contractual obligation.
Within that population the engine recomputes expected value and every declared primary and secondary tail-loss
limit for each replicate. A nominal risk rejection may therefore become feasible under another weighting,
while a previously feasible choice may fail. Adaptive policies retain their original observation-based
decisions; bootstrap analysis does not choose branches with hindsight.

The report retains every replicate and all exact co-winners, gives selection frequencies with a fragility
threshold of `4/5`, and shows runner-ups and ranking changes without inventing a tie-breaking probability.
Replicates with no risk-feasible winner remain visible and in the denominator. Existing cash, debt, capital-call
and ownership ledgers are reused; the engine sorts each payoff vector once before reweighting it.
The seed, counts, method, basis and original source anchors bind the report alongside the economic inputs.

These are **conditional selection frequencies under the supplied finite scenario law**, not calibrated
probabilities that an investment is optimal or coverage for missing model mechanisms. Models without the
declaration keep their existing output and explicitly unavailable selection-frequency status.

Run the complete synthetic fragile-choice example with:

```sh
cargo run -p fmine-cli -- decide program tests/capital/selection_stability.toml --format markdown
```

#### Check whether the program can be funded in every declared scenario

The optional funding clause constrains cash separately from net NAV:

```bash
cargo run -p fmine-cli -- decide program tests/capital/liquidity.toml --format markdown
```

This invented example has a USD 80M planned budget, USD 110M available cash in each state and an explicit
USD 20M minimum cash balance. Expansion and maintenance each have USD 40M planned costs. Together their
declared expected net NAV is USD 108M, but expansion's cash requirement rises to USD 100M in the overrun
state. Expansion alone leaves USD 10M, below the floor; both projects leave minus USD 30M. Maintenance
alone remains fundable and has USD 40M expected net NAV. The report keeps the rejected choices and their
exact state-specific shortfalls alongside the fundable result.

Supply one `[[funding]]` row with `cash_period = "2027-01-01/2027-12-31"`, an explicit `cash_basis` and
`minimum_cash`, then complete `[[available_cash]]` rows (`state`, `value`) and `[[cash_requirement]]`
rows (`candidate`, `state`, `value`). Every state and every candidate/state pair must appear, including
explicit zeroes; cash values use the same exact USD input convention. Funding evidence and all rows bind
the result, including funding for candidates that cannot otherwise be selected. A scenario shortfall is
a structural rejection before risk ranking. If every subset fails, the result explicitly reports
`no_structurally_feasible_program`, with no invented winners or risk statistics.

This aggregate calculation tests the stated cash window. For dated financing and spending, supply a cash
schedule instead. Declared net-NAV payoffs already include their costs; enforcing either cash constraint
does not charge them again.

#### Fund construction before later operating receipts arrive

`funding_schedule` carries each scenario's cash balance through explicit periods, including signed financing
receipts and repayments. Run the complete invented bridge-financing example:

```bash
cargo run -p fmine-cli -- decide program tests/capital/cash_schedule.toml --format markdown
cargo run -p fmine-cli -- decide program tests/capital/cash_schedule.toml --json
```

The entity opens with USD 100M and needs USD 90M for baseline construction-period commitments, leaving only
USD 10M against a USD 20M floor. Holding fails that checkpoint even though operating receipts later restore
cash. Adding the plant requires a further USD 40M in the base state or USD 50M in the delay state, so it also
fails without financing. A bridge supplies USD 60M and later repays USD 65M or USD 68M. The bridge plus plant
holds construction-end cash at USD 30M or exactly USD 20M and produces **USD 62.4M expected net delta-NAV**.
Its operation-end balances are USD 135M and USD 52M. The report retains every rejected alternative and each
specific dated shortfall; the later surplus never erases an earlier breach.

Supply one `[[funding_schedule]]` row with an explicit `cash_basis` and `opening_date`, followed by:

- `[[cash_period]]`: `id`, inclusive `cash_period` date range, and nonnegative `minimum_cash` at its close.
- `[[opening_cash]]`: a nonnegative `value` for every `state`, before any program cash flow.
- `[[baseline_cash_flow]]`: signed `value` for every `period`/`state`, excluding the selected program.
- `[[candidate_cash_flow]]`: signed `value` for every `period`/`candidate`/`state`, including explicit zeroes.

Positive cash flows are receipts; negative flows are expenditures. The first period starts on `opening_date`,
subsequent periods are contiguous, and each closing balance becomes the next opening balance. The first
period's floor also applies at the initial opening checkpoint. Every scenario must meet every declared floor;
averaging across scenarios cannot hide a shortfall. A financing candidate can be the only feasible choice,
including one with negative NAV. Its actual statistics are retained, and regret compares only the feasible set.

Aggregate `funding` and `funding_schedule` are mutually exclusive. Schedules admit at most 16 periods and
65,536 total opening/period-end checkpoints across all enumerated subsets:
`2^candidates × states × (periods + 1) ≤ 65,536`. Larger requests refuse explicitly. Inputs remain bounded to
4 MiB, with exact USD decimals and complete matrices. The JSON and Markdown show all cash inputs and every
bundle's timeline, source Claims and receipt. Unscheduled models keep their existing receipts unchanged.

These checks establish opening and period-end balances only. If a payment must precede a receipt within one
period, declare separate periods to expose that timing; the engine does not infer an intra-period cash path.

#### Respect parent and joint-venture cash boundaries

DESIGN (BD-314, plan section 23.2): `entity_funding` gives each declared entity its own cash balance and
liquidity floor. It combines explicit funding calls with distributions governed by declared ownership,
permission and caps. A surplus in the JV cannot pay a parent obligation until the declared cash transfer
or distribution reaches the parent. Run the complete invented example:

```bash
cargo run -p fmine-cli -- decide program tests/capital/entity_funding.toml --format markdown
cargo run -p fmine-cli -- decide program tests/capital/entity_funding.toml --json
```

Parent opens with USD 25, the JV with USD 20, and both have USD 20 cash floors. A USD 5 study reveals Good
or Bad, each with declared weight 1/2. Good brings USD 100 into the JV in the second period. The declared
distribution pays 3/5 to Parent and 2/5 to outside shareholders. Parent can then spend USD 50 on a project
in the third period; Bad receives no JV cash and abandons that project.

| Observation | JV receipt | Paid to Parent | Paid outside the graph | Parent project | Parent closing cash | Parent NAV change |
|---|---:|---:|---:|---|---:|---:|
| Good | USD 100 | USD 60 | USD 40 | Build for USD 50 | USD 30 | USD 95 |
| Bad | USD 0 | USD 0 | USD 0 | Abandon | USD 20 | USD -5 |

The JV retains its USD 20 floor in both states. With 100 unchanged Parent shares, the winning policy has
exactly **9/20 USD/share expected improvement** and **1/20 USD/share tail loss**: USD 45 and USD 5 in total.
The best feasible fixed program is hold, so the net adaptive value is also 9/20 USD/share. Committing to
study plus construction in both states fails Parent's Bad-state floor by USD 50. Every alternative and its
complete entity ledger remain in the report.

Choose exactly one of `funding`, `funding_schedule` or `entity_funding`. The entity schema is:

| Table | Required fields | Complete population |
|---|---|---|
| `[[entity_funding]]` | `cash_basis`, `opening_date`, `objective_entity` | One declaration |
| `[[entity]]` | `id`, `label` | Every modeled entity |
| `[[entity_period]]` | `id`, `cash_period` | Contiguous inclusive date ranges from `opening_date` |
| `[[entity_floor]]` | `entity`, `period`, `value` | Every entity/period |
| `[[entity_opening_cash]]` | `entity`, `state`, `value` | Every entity/state |
| `[[entity_baseline_cash_flow]]` | `entity`, `period`, `state`, `value` | Every entity/period/state |
| `[[entity_candidate_cash_flow]]` | `entity`, `period`, `candidate`, `state`, `value` | Every entity/period/candidate/state |
| `[[entity_transfer]]` | `id`, `from_entity`, `to_entity`, `period`, `basis` | Each fixed internal transfer; optional `candidate` activates it only when selected |
| `[[entity_transfer_amount]]` | `transfer`, `state`, `value` | Every declared transfer/state, with nonnegative amounts |
| `[[entity_distribution]]` | `entity`, `parent_entity`, `parent_share`, `basis` | One declared parent per distributing entity; no cycles |
| `[[entity_distribution_gate]]` | `entity`, `period`, `state`, `allowed`, `maximum_distribution` | Every distributing entity/period/state |

All cash cells, including zeroes, are explicit quoted USD amounts. Ownership uses an exact quoted fraction
in `[0,1]`, such as `"3/5"`; permission is the quoted string `"true"` or `"false"`. `objective_entity` names
the entity whose declared NAV is being compared. If equity is present, `equity_basis.entity` must equal
that identifier. The other entities supply funding constraints, not additional NAV/share objectives.

Each period first applies native external cash flows and fixed internal transfers, then checks every
entity's floor. Distributions run from the deepest subsidiary toward its ancestors. An allowed distribution
is the smaller of its cap and cash above that entity's floor; a blocked one is zero. Parent receives its
exact ownership fraction, and the complement leaves the modeled graph. The engine checks closing floors
and carries cash forward, preserving even ownership receipts smaller than one monetary input unit.

Opening floors and every pre-distribution breach also remain binding. A dividend later in the same period
cannot erase an earlier shortfall; place that dividend in an earlier period if it must finance a subsequent
payment. Fixed transfers are never clipped to available cash. Internal movements cancel in each period's
conservation equation, while outside distributions explicitly reduce group cash:
`closing cash + outside distributions = opening cash + native external flows`.

For funding that leaves ownership unchanged, record an external partner's contribution as a native receipt
and a parent's call as an internal transfer; do not also record that transfer as native cash. Explicit
subscription calls below instead settle their own cash and update ownership. No contribution, top-up,
actual JV agreement or lending terms are inferred. Declared gate permissions and
caps remain assumptions; optional debt terms below add calculated coverage conditions. Candidate NAV remains separately
declared and already net of costs; cash is not added to or deducted from those values again.

The same entity model works for static portfolios and two-stage policies. Before observation, recourse
candidate flows and their activated transfers must explicitly be zero. The paid study must consume net
native external cash across the entities in every state; moving cash internally does not pay for information.
Each policy reuses only the ledger for its realized subset and state.

The bounded model admits at most four entities, 64 transfers and 16 periods. With `E` entities, `P` periods,
`T` transfers and `D` distribution edges, each state requires `E × (2P + 1) + T + D × P + P` ledger rows.
Optional debt adds one result per facility/period, so `F` facilities add `F × P` rows per state.
Optional subscription funding adds one row per declared call, including inactive calls.
Across every static subset and, when present, every policy, the total may not exceed 65,536. This includes
all checkpoints, inactive transfers, blocked distributions and conservation rows; oversized models refuse
before enumeration. The complete source, including losing inputs and original line anchors, binds the receipt.

#### Fund JV capital calls and carry changing ownership into dividends

DESIGN (BD-314, plan section 23.2): explicit subscription calls can change a parent's JV interest when the
parent and outside partner contribute different amounts. The engine settles the declared funding, checks
the required raise, and uses the resulting ownership for current and later distributions. Run the complete
invented example:

```bash
cargo run -p fmine-cli -- decide program tests/capital/capital_calls.toml --format markdown
cargo run -p fmine-cli -- decide program tests/capital/capital_calls.toml --json
```

The supported method is explicitly named `pre_money_subscription`. Given the parent's previous fraction
`s`, a declared positive 100% pre-money equity value `V`, parent funding `P` and outside funding `X`, the new
parent fraction is `(s × V + P) / (V + P + X)`. All arithmetic remains exact. Starting at 60% and a pre-money
value of USD 100, a USD 100 round preserves 60% if the parties fund 60/40, increases the parent to 80% if it
funds the whole round, or reduces it to 30% if the outside partner funds the whole round.

The example starts with Parent cash of USD 125, JV cash of USD 20 and a 60% Parent interest; each cash floor
is USD 20. Parent pays USD 5 for a study. That initial decision also commits USD 10 of later JV funding,
which remains payable after either observation. At a pre-money value of USD 100, this first subscription
changes Parent ownership to 7/11. The JV spends those USD 10 on its declared initial obligation.

After observing Good, the policy funds construction through a second USD 100 round at a pre-money value of
USD 110: Parent contributes USD 60 and the partner USD 40. After Bad, it abandons construction while paying
the initial obligation. The two possible realized paths are:

| Result | Good: construct | Bad: abandon |
|---|---:|---:|
| Initial future Parent contribution | USD 10 | USD 10 |
| Construction Parent / outside contribution | USD 60 / USD 40 | USD 0 / USD 0 |
| Final Parent ownership | 13/21 | 7/11 |
| Final JV dividend to Parent / outside partner | USD 130 / USD 80 | USD 0 / USD 0 |
| Ending Parent cash | USD 180 | USD 110 |
| Ending JV cash | USD 20 | USD 20 |
| Separately declared Parent NAV/share change | 19/20 USD/share | -1/20 USD/share |

Expected NAV/share improvement is **9/20**, tail loss is **1/20**, and net adaptive value is **9/20** over
the best feasible fixed program, hold. Always constructing would require Parent to fund the entire second
round after Bad, leaving only USD 10 against its USD 20 floor. That rejected path still shows the full
payment and its resulting 17/21 ownership. All four static portfolios and six policies remain visible.

Add these tables to a complete `entity_funding` model:

| Table | Required fields |
|---|---|
| `[[entity_capital_calls]]` | `method = "pre_money_subscription"`, `cash_flow_convention = "native_excludes_modeled_capital_calls"` |
| `[[capital_call]]` | `id`, `entity`, `period`, `sequence`, `basis`; optional activating `candidate` |
| `[[capital_call_state]]` | `call`, `state`, `pre_money_value`, `required_funding`, `parent_contribution`, `external_contribution` |

Each call uses the distributing entity's existing modeled parent and requires every shared state,
including zero contributions. Money uses quoted USD decimals. `sequence` is a quoted integer in `1..=64`,
unique within an entity/period; multiple calls follow that explicit order rather than identifier or input
order. Up to 64 calls are admitted within the complete ledger-work bound. Candidate alternatives may
activate different calls, and inactive calls retain their declared terms beside zero actual settlement.

Native cash and fixed transfers must exclude these modeled contributions. Parent pays its full declared
amount; the JV receives parent plus outside cash before debt service and pre-distribution floor checks.
Funding is never reduced to available cash. A raise below `required_funding` is a separate structural
failure even if the JV already holds enough cash. Partial contributions and their ownership effects stay
visible on rejected paths; the model supplies no automatic top-up or rollback. Oversubscription is allowed
when declared. Outside funding enters cash conservation separately, while internal Parent funding cancels.

Initial candidates' future calls survive abandonment. Recourse candidates cannot activate calls before
the observation boundary. The same-state call ledger composes with debt coverage/sweeps and independently
declared primary and secondary valuations. Subscription ownership does not manufacture another entity's
NAV or alter its separately supplied terminal share count. These synthetic examples demonstrate declared
subscription mechanics; they do not represent an issuer's actual JV agreement or penalty-dilution terms.

#### Calculate debt service, coverage locks and cash sweeps

DESIGN (BD-314, plan section 23.2): entity funding can include one external senior debt facility per debtor
entity. The engine carries principal, calculates interest and scheduled repayments, derives debt-service
coverage, and applies excess-cash sweeps before ownership distributions. Run the complete invented example:

```bash
cargo run -p fmine-cli -- decide program tests/capital/debt_funding.toml --format markdown
cargo run -p fmine-cli -- decide program tests/capital/debt_funding.toml --json
```

The example starts with Parent cash of USD 25, JV cash of USD 20 and JV debt of USD 100. Both cash floors
are USD 20. Parent pays USD 5 for a study before Good or Bad is observed. In the next period, the JV owes
USD 10 interest and USD 20 scheduled principal. Its declared coverage threshold is 3/2 and it sweeps half
of cash above its floor toward outstanding principal before paying any dividend.

| Observation | JV cash receipt and CFADS | Debt-service coverage | Principal sweep | Dividend received by Parent | Parent continuation |
|---|---:|---:|---:|---:|---|
| Good | USD 130 | 13/3 | USD 50 | USD 30 | Build the USD 20 project |
| Bad | USD 30 | 1/1 | USD 0 | USD 0 | Abandon construction |

The Bad-state coverage lock leaves the JV's cash available for its own obligations. It does not itself
declare a default or reject the program. The selected policy has net NAV changes of USD 95 and USD -5,
giving **USD 45 expected improvement and USD 5 tail loss**, or **9/20 and 1/20 USD/share** with 100 Parent
shares. Parent closes with USD 30 after Good and USD 20 after Bad. The best feasible fixed program is hold.

Debt commitments continue after the observation: the study also commits a final USD 1 principal payment
in both states. Interest in that final period is USD 3 after Good and USD 8 after Bad, reflecting the earlier
sweep. Both paths pay their remaining scheduled service, including the abandoned path, and close with debt
of USD 29 and USD 79 respectively. The report retains all six policies and four static portfolios.

Add these tables to a complete `entity_funding` model:

| Table | Required fields |
|---|---|
| `[[entity_debt]]` | `cash_flow_convention = "native_excludes_modeled_debt"` |
| `[[debt_facility]]` | `id`, `entity`, `basis`, `cfads_basis`, `minimum_dscr`, `sweep_fraction`, `allow_distributions_without_service` |
| `[[debt_opening_principal]]` | `facility`, `state`, `value` |
| `[[debt_service]]` | `facility`, `period`, `state`, `interest_rate`, `draw`, `principal_payment_cap`, `cfads` |
| `[[candidate_debt_service]]` | `facility`, `period`, `candidate`, `state`, `draw`, `principal_payment_cap`, `cfads` |

Opening principal is complete for every facility/state. Baseline service is complete for every
facility/period/state, and candidate increments for every facility/period/candidate/state, including zeroes.
Monetary values use the existing quoted USD format. Rates, minimum coverage and sweep fractions use exact
quoted `n/d`; the zero-service permission is explicitly `"true"` or `"false"`. All loan rows remain bound to
the original source file and the entity funding Claim, including terms for candidates that never win.

The period rate applies to **opening principal plus the current draw**. Scheduled principal is the smaller
of the outstanding amount and the declared payment cap. The engine debits full mandatory interest and
principal before checking cash floors. An unaffordable payment creates a retained cash shortfall; it is
never reduced to the amount available, and a later receipt cannot erase it.

CFADS means the separately declared **cash available for debt service** metric for the covenant. It is not
another cash receipt. Coverage is CFADS divided by mandatory interest plus scheduled principal, excluding
the sweep; equality with the threshold passes. Loan draws, reserves and internal funding do not silently
increase CFADS. When no service is due, the ratio is absent and the explicit zero-service permission applies.

After those mandatory-service checks, the graph processes entities child first. Each debtor first sweeps
the smaller of its remaining principal and `sweep_fraction × max(0, current cash - floor)`, then applies its
ownership distribution. That cash includes dividends just received from children. Root entities also sweep
their receipts, even when they have no outgoing ownership edge. A dividend requires both the original
permission/cap and the calculated coverage permission. Blocked cash carries forward.

The reports retain every loan input, principal balance, service component, coverage result, sweep and
effective gate, including rejected paths. They prove two exact identities each period:

```text
closing principal + scheduled principal + sweep = opening principal + draw
closing cash + outside dividends + interest + scheduled principal + sweep
    = opening cash + native cash flows + draw
```

Native cash rows must exclude those modeled debt movements, and CFADS must not be booked as an extra
receipt. Declared candidate NAV remains already net of its financing economics; this funding calculation
does not add proceeds to NAV or charge service again. Loan rates and covenant terms are explicit inputs,
with no inferred annualization, market pricing, waivers, arrears, default remedies or lender priorities.
Recourse debt draws, principal-cap increments and CFADS increments must each be zero before observation.
This mode shares the existing bounded static/adaptive evaluator and does not add an entity valuation objective.

#### Compare buybacks, issuance and projects on NAV per share

DESIGN (BD-229, PO-CAP-2): the optional equity mode evaluates each complete bundle using its resulting equity
NAV and share count. It can be combined with any declared funding model. Run the complete invented example:

```bash
cargo run -p fmine-cli -- decide program tests/capital/equity.toml --format markdown
cargo run -p fmine-cli -- decide program tests/capital/equity.toml --json
```

Set `payoff_convention = "additive_equity_nav_with_share_changes"` and declare:

- One `[[equity_basis]]` with `entity`, `share_class`, positive `shares_per_unit`, positive
  `initial_share_units`, and optional `max_tail_loss_per_share`.
- `[[baseline_equity_nav]]` with `state` and `value` for every shared state.
- `[[candidate_share_change]]` with `candidate`, `state` and signed `value` for every candidate/state pair,
  including explicit zeroes. Negative changes retire shares; positive changes issue shares.

Share counts, their unit scale and the per-share risk limit use exact quoted fractions such as `"100/1"`,
`"1000000/1"` and `"1/4"`. Baseline NAV and candidate payoffs use the existing exact USD decimal format.
For baseline NAV `N`, initial share units `u`, shares per unit `s`, and selected changes `dN` and `du`, the
state payoff in USD per actual share is `(N + dN) / ((u + du) * s) - N / (u * s)`.
The evaluator computes this once for the whole bundle in each shared state. It never sums standalone
per-share benefits or substitutes a ratio of expected NAV to expected shares.

Candidate payoffs in this mode must be **changes in total equity NAV**. A buyback records the cash paid,
including fees, as a negative NAV change and the retired shares as a negative share change. Issuance records
net proceeds and new shares. Ordinary projects declare already-net equity NAV changes. An existing
standalone buyback-accretion score cannot be reused as the NAV change: that would count its benefit twice.
Debt proceeds alone are not an equity NAV gain. Funding constraints consume the separate cash-flow inputs;
they do not deduct costs from declared net NAV again.

The synthetic fixture starts at USD 1,000 NAV and 100 actual shares. A USD 80 buyback retiring ten shares
adds exactly **2/9 USD per share**. Issuing twenty shares for USD 160 loses **1/3 USD per share** and fails
the declared **1/4 USD per share** tail-loss ceiling. The project cannot meet the cash floor alone, but
**issuance plus project wins at 1/2 USD per share**, with USD 1,260 ending NAV, 120 shares and USD 160 cash.
All eight subsets remain in the report, including the rejected combinations and their state-level ledgers.

Expected value, quantiles, same-state regret and tail loss remain exact rational values in USD/share.
Total-USD NAV statistics are reported separately; the old USD `max_tail_loss` is forbidden in equity mode.
Nonpositive ending shares reject the affected bundle and leave its undefined ratios explicit. Missing
matrix entries or arithmetic overflow refuse the whole comparison. The entity, share class, unit scale,
baseline NAV, share changes, risk limit, sources and unknown-risk terms all bind the result's receipt.
Models without an equity declaration retain their existing economics and receipts.

Use `fmine decide program tests/capital/equity.toml --brief` for a static equity meeting view.
The synthetic issuance-and-project package leads at **1/2 USD per actual share**. The brief
identifies the primary share class, reports the current co-winners and shows when changing a
single entity's nominal downside cap would improve the primary objective or admit a first bundle.
Each step applies the other declared caps and structural constraints.

#### Evaluate parent and carve-out shareholders together

DESIGN (BD-314, plan section 23.2): a capital program can evaluate additional entity/share-class denominators
on the same scenarios while retaining one explicit primary objective. Each entity supplies its own net NAV
changes, share changes and optional per-share loss ceiling. The selected program must satisfy all declared
limits. Run the complete invented parent/carve-out example:

```bash
cargo run -p fmine-cli -- decide program tests/capital/entity_valuation.toml --format markdown
cargo run -p fmine-cli -- decide program tests/capital/entity_valuation.toml --json
```

Parent starts at USD 1,000 NAV and 100 shares; the carve-out starts at USD 600 NAV and 60 shares. Both have a
declared tail-loss limit of 1/10 USD/share. Good and Bad each have weight 1/2. Parent pays USD 10 for a study,
whose declared net NAV effects are -10 for Parent and -6 for the carve-out. It can then choose either an
aggressive deal or a fair deal after Good, abandoning further investment after Bad.

The aggressive deal adds more Parent NAV but issues thirty carve-out shares. The fair deal issues six.
Calculating each entity's ending NAV divided by its own actual shares gives:

| Policy | Parent expected change/share | Parent tail loss/share | Carve-out expected change/share | Carve-out tail loss/share | Joint result |
|---|---:|---:|---:|---:|---|
| Study; aggressive deal only after Good | 7/10 | 1/10 | -13/12 | 31/15 | Carve-out limit exceeded |
| Study; fair deal only after Good | 2/5 | 1/10 | 89/220 | 1/10 | All limits met |

The fair policy wins under the joint limits. Parent ends with NAV 1,090/990 and 100 shares after Good/Bad;
the carve-out ends with NAV 720/594 and 66/60 shares. The carve-out's Good-state gain is exactly 10/11
USD/share, and both entities' Bad-state loss is 1/10. Parent's expected-value cost of the joint risk limits
is 3/10 USD/share. The best feasible fixed program is hold, so constrained adaptive value is 2/5 USD/share.

Funding is checked independently. Parent opens with USD 30 and pays the study while keeping its USD 20 floor.
A Good-state child receipt of USD 50 produces a USD 30 Parent dividend in the next period, before Parent
spends USD 20 on the chosen deal. Parent closes at USD 30/20 and the child at USD 20 in both states. The
terminal share changes do not retroactively change that earlier dividend. All eight static portfolios and
twenty policies remain visible, including funding failures and risk-rejected alternatives.

Keep the existing primary `[[equity_basis]]`, `[[baseline_equity_nav]]`, `[[candidate_share_change]]` and
`[[payoff]]` inputs. Add these strictly entity-keyed tables for each secondary valuation:

| Table | Required fields |
|---|---|
| `[[entity_valuation]]` | `entity`, `share_class`, `valuation_basis`, `shares_per_unit`, `initial_share_units`; optional `max_tail_loss_per_share` |
| `[[entity_baseline_nav]]` | `entity`, `state`, `value` |
| `[[entity_candidate_payoff]]` | `entity`, `candidate`, `state`, `value` |
| `[[entity_candidate_share_change]]` | `entity`, `candidate`, `state`, `value` |

Every secondary entity needs every baseline state and every candidate/state NAV and share-change entry,
including explicit zeroes. NAV uses quoted USD decimals; share quantities, scales and loss limits use exact
quoted `n/d` fractions. Secondary entities must be distinct from each other and the primary entity. Each
declares its own valuation basis and retains a separate Claim with the original file hash, row anchors and
unknown-risk terms. A valuation perimeter need not be a node in the cash graph.

All entities use the shared state weights and program tail mass. Nonpositive ending shares are named
entity/share-class/state structural failures; undefined ratios remain visible. Statistics and hindsight
regret use the population satisfying every structural constraint, then each entity's optional tail ceiling
is applied. Equality passes, all caps bind jointly, and the primary mean alone ranks the surviving choices.
No combination of per-share values across overlapping entity perimeters is used as an objective.

Adaptive policies reuse each realized subset's same-state entity ledgers and retain initial NAV and share
commitments after abandonment. They recompute every entity's unconditional policy risk; they never inherit a
static subset's global risk rejection or a failure on an unrealized path. Reports retain all entity inputs,
state ledgers, exact statistics, individual cap results and complete static/adaptive populations.

Up to three secondary entities are admitted alongside the primary. With secondary valuations, the total
static-plus-policy population times shared states times all valuation entities must not exceed 65,536
valuation-state rows. Cash-work limits continue to apply independently. Valuations and transaction effects
are explicit source assumptions: the engine does not infer NAV from ownership cash, reconcile overlapping
perimeters, infer actual JV penalty-dilution terms, or change dated waterfall ownership from terminal
share changes. Without secondary declarations, existing report bytes and receipts remain unchanged.

#### Fund a study, then choose a response

DESIGN (BD-229, plan section 23): an explicit two-stage model can commit to a paid study, observe its declared
result, and then choose financing, construction or abandonment. Run the complete invented example:

```bash
cargo run -p fmine-cli -- decide program tests/capital/recourse.toml --format markdown
cargo run -p fmine-cli -- decide program tests/capital/recourse.toml --json
```

Add one `[[recourse]]` table naming `information_candidate`, `observation_date` and `information_basis`.
Map every candidate through `[[candidate_stage]]` (`candidate`, `stage = "initial"` or `"recourse"`) and
every shared state through `[[state_observation]]` (`state`, `observation`). The complete fixture shows
these tables alongside the required dated cash matrix and optional equity inputs.

The information candidate must be an initial commitment with positive planned cost, negative net NAV in
every state, and negative cumulative cash before the observation. The observation date starts a noninitial
cash period; every recourse candidate declares zero cash flow before that boundary. Without the study,
the policy must choose one common continuation across all states. With it, the policy may respond only to
the observation: states assigned the same observation always receive the same continuation. An explicit
`requires` relation can additionally make the study a prerequisite for construction or financing.

In the synthetic fixture, the company starts with USD 1,000 NAV, 100 shares and USD 30 cash. The study costs
USD 10, leaving exactly the USD 20 cash floor. Good and Bad each have declared weight 1/2. The chosen policy is:

| Observation | Continuation | Ending equity NAV | Ending shares | NAV/share change | Closing cash |
|---|---|---:|---:|---:|---:|
| Good | Issue 20 shares for USD 160, then fund construction | USD 1,250 | 120 | 5/12 USD/share | USD 80 |
| Bad | Abandon further investment | USD 990 | 100 | -1/10 USD/share | USD 20 |

The study cost remains in both outcomes. Expected improvement is exactly **19/120 USD/share**, with
**USD 120 expected total NAV change**. The declared tail-loss ceiling is met at equality, **1/10 USD/share**.
The best fixed program is hold, so the separately reported net adaptive value is **19/120 USD/share**.
Issuing in the Bad state would increase total NAV but dilute existing shareholders; the per-share objective
correctly declines that continuation.

The evaluator checks budget, prerequisites, exclusions, cash and ending shares on each realized path.
It evaluates CVaR on the complete policy with the original unconditional state weights. A separate risk
limit at each observation would answer a different question and can discard the correct global winner.
All initial commitments and their full declared cash, NAV and share effects remain in every continuation.

JSON and Markdown retain every policy, its initial choices, continuations, realized paths, cash checkpoints,
equity ledgers and rejection reasons, plus the complete static comparison. Net adaptive value is the best
policy mean minus the best static mean under the same objective and risk rule; it may involve a different
initial commitment. It is already reflected in policy outcomes and must never be added to NAV again.
If either population lacks a feasible winner, the comparison is explicitly unavailable.

This exact mode admits at most four observation classes and 256 policies. With `f` initial candidates,
`r` recourse candidates and `k` classes, the population is `2^(f-1) × (2^r + 2^(r×k))`; all rejected policies
remain visible. The combined static and policy cash-checkpoint count must be at most 65,536. Larger models
refuse explicitly. The evaluator reuses each static subset's same-state cash and equity results rather than
recalculating those ledgers for every policy, and sorts exact distributions without floating-point rounding.

Add the same `[[robustness]]` declaration and complete `[[transport_distance]]` matrix used by static
programs to assess conditional policies under declared scenario-weight shifts. The report retains separate
static-bundle and adaptive-policy comparisons; each has its own feasible population, hindsight-regret
reference, co-winners and exact transport certificates. The adaptive report uses `policy_id` and scope
`nominally_feasible_adaptive_policies`.

The stress calculation changes the **unconditional weights of complete states**. A policy's paid study,
observation classes and chosen continuations stay fixed. States with the same observation cannot acquire
different decisions, and the study cost stays in every resulting path. Branch probabilities in the policy
table remain nominal; each stress certificate displays its own adversarial distribution. Cash, contractual
and share-count failures remain binding even if an adversary gives the failing state zero weight.
The nominal tail-loss screens define the mean/regret comparison population. Every declared primary and
secondary entity cap also receives an exact worst-CVaR certificate for the complete policy outcomes.
Separate robust-tail feasible sets and filtered co-winners require all caps to hold over the declared
ambiguity set; the regret benchmark remains the original nominally feasible policy population.

INFERENCE from the independent synthetic study test: a USD 10 study followed by construction only in the
good state has complete policy payoffs `[90, -10]`, with equal nominal weights and unit state distance.
Construction in this fixture requires the study; building without it is structurally excluded from regret.
At radius `1/4`, its nominal mean is USD 40, worst-case mean is USD 15, and worst-case expected regret is
USD 7.50 against the feasible policy population. At radius `1/2`, hold-cash wins on worst-case mean while
the adaptive policy still wins on worst-case regret. These two criteria can choose different policies.
The same calculation uses realized whole-policy NAV per actual share in equity mode. Combined work is
bounded over all static subsets and policies before enumeration; the bootstrap diagnostic can run alongside it.

These are conditional comparisons of declared assumptions. The examples apply no fitted reference-class
correction, and the output supplies no calibrated signal probabilities, empirical selection frequency,
additional decision stages, inferred JV agreement terms, project feasibility approval or execution authority.
The wider CapitalProgram and its M4 gates remain open.

### Bound a recovery decision with untested ore

```sh
cargo run -p fmine-cli -- decide recovery-bounds tests/decisions/untested_ore.toml --json
cargo run -p fmine-cli -- decide recovery-bounds tests/decisions/untested_ore_tonnes.toml --format markdown
cargo run -p fmine-cli -- decide recovery-bounds tests/decisions/untested_blend.toml --format markdown
cargo run -p fmine-cli -- decide recovery-bounds tests/decisions/untested_dry_blend.toml --format markdown
cargo run -p fmine-cli -- decide recovery-bounds tests/decisions/stockpile_holdback.toml --format markdown
```

The strict `fmine.recovery-bounds.v1` worksheet declares tested and untested recovery intervals,
a contained-metal weight interval or explicit dry tonnes and grades, a decision threshold, an additivity
basis, the basis for the untested bound and one named positive UU exposure. All physical quantities use
quoted exact decimals or fractions. The card reports exact recovery bounds, all eight endpoint witnesses,
decision stability and the attainable test conditions that would settle the choice.

The blend example asks a planner's inverse question. Tested ore recovers 90% and untested ore is assumed
to recover 40–80%. Across the declared 5–75% range, an untested share of **5–10% of contained copper**
guarantees the 85% recovery target under those assumptions. A share **above 50%** guarantees a miss.
Exactly 50% can still meet the target at the upper recovery bound. The percentages refer to contained
metal. With dry tonnages and grade ranges for both feeds, the same command also reports the fraction
of dry feed that guarantees each outcome. Those windows hold across every grade and recovery admitted
by the worksheet. In the synthetic gold dry-blend example, tested feed grades 1–2 g/t and untested feed
grades 2–4 g/t. Up to **1/37 of dry feed** (about 2.7%) meets the 85% recovery target across those bounds.
Above **one half of dry feed**, every admitted combination misses. At exactly one half, the most favourable
combination still meets the target. A metal-share-only worksheet leaves the dry-feed fraction undefined.

For the first synthetic worksheet, uncertain weights and tested recovery give an aggregate interval
of **[19/25, 917/1000]**. At an 85% threshold the choice is unstable: a valid test raising the untested
lower bound to at least **19/25** guarantees proceed; lowering its upper bound to strictly below
**34/75** guarantees stop. The strict inequality matters because equality with the decision threshold
counts as proceed.

The tonne example supplies 80 dry tonnes at 1 g/t and 20 dry tonnes at 3 g/t. Untested ore therefore
contains **3/7** of the metal, and the aggregate lower bound is **24/35**. A 20% tonne fraction would
produce the wrong recovery bound.

Use the dated SMU coverage worksheet to derive those weights directly.

```bash
fmine decide coverage-bounds --coverage tests/plant/geomet_coverage.toml \
  --input tests/decisions/geomet_coverage_bounds.toml --format markdown
```

The synthetic policy links a recovery interval to the covered physical test origin and declares
how that interval is assumed to transfer across tested bands. It binds the population revision,
domain, route and element. The exact recovery interval is **[24/35, 9/10]**, so the choice at 85%
is unstable. Under the declared model, an untested recovery lower bound of at least **47/60**
makes proceed stable. An upper bound strictly below **47/60** makes stop stable. The command
retains both worksheets and their digests. Missing tested recovery, testwork after the coverage
cut, and declared blending interactions refuse the decision.
If the feed contains metal and no test covers any band, the card uses the declared untested
interval for the entire feed and labels the tested stratum inactive.

For a shift feed assembled from stockpiles or deliveries, enter one `[[parcel]]` per disjoint lot.
Give each lot an ID, a tested or untested role, dry metric tonnes and grade in grams per dry tonne,
each quantity with its lower and upper bound. The card compares the full feed with holding back each
lot in turn. Each comparison shows the remaining tonnes, contained metal, recovered metal, the metal
forgone this period and whether the recovery target holds. It assumes the same route and recovery ranges,
with no replacement feed.

In the synthetic gold example, the full feed could recover **91.6–133.6 g**, and could miss the 85%
target. Holding back the high-grade pocket guarantees at least **85.45%** recovery under the stated
bounds. It leaves **84 dry tonnes** and **73.6–82.4 g** recoverable. For the same grades and recoveries,
that choice forgoes **18–51.2 g** of gold this shift.

To find the minimum holdback for a divisible lot, append this table to the same worksheet.

```toml
[[partial_holdback]]
lot = "high-grade-pocket"
basis = "proportional_same_grade"
```

The result is **71/72 of the lot's dry mass** for the example's 85% target. The same fraction of
contained metal is held back at each admitted grade. The card checks the retained feed and reports
held and retained dry tonnes, recovered metal and forgone recovery. It can also show that all feed
already meets the target, or that splitting this lot cannot guarantee it with positive retained metal. This
calculation assumes the split preserves grade and recovery bounds, with no replacement feed.

Record the chosen scenario with `decide journal record`. For all feed or a whole-lot holdback, copy
the journal action from the Markdown row or match `held_back` in `payload.feed_journal_actions`.
The full-feed row has `held_back: null`, and rows whose action exceeds the journal limit have `action: null`.
Use `--expected-card-sha256` with the displayed journal card SHA-256 or `payload.card_sha256` to
record only the comparison you reviewed. A revised worksheet can change the comparison while keeping
the same action ID. A digest mismatch leaves the journal untouched.
For a proper partial split, copy the action from Markdown or the `payload.partial_holdback_action` JSON field.
The 85% example gives
`--action hold-back-partial:high-grade-pocket:71/72`. The journal checks the named lot and exact fraction
against the current worksheet before it appends. Use `--action all-feed` for the full feed or a zero
split, and `--action hold-back:<lot-id>` for a whole-lot holdback or a full split. Journal action IDs
have a 256-byte limit. A reviewer can recover the selected action, exact worksheet, all alternatives
and the planner's rationale from the pinned journal head.

Repeat `[[partial_holdback]]` for each lot the planner can split. The card compares the minimum split
for each lot and highlights every option tied for the greatest guaranteed recovered metal. With the
same synthetic feed at a 67.5% target, holding back **9/11 of marginal-pad** retains at least **90.29 g**,
while holding back **9/88 of high-grade-pocket** retains at least **89.76 g**, rounded for display.
The comparison lists infeasible options and the exact journal action for each recordable choice.
Each option changes one lot independently.

JSON and Markdown preserve the source, input/output Claims, evidence, confidentiality and UU. The
receipt binds that metadata as well as the numerical result. These are conditional identification
bounds over declared assumptions, without probabilities, calibrated predictions, measured recovery,
reserve classification or execution authority. Declared blending interactions refuse additive averaging.

### Compare explicit decision alternatives

DESIGN (BD-225, plan §22): `decide card` evaluates an explicitly declared finite scenario model and renders a
draft DecisionCard. Run the invented expansion exercise supplied in the repository:

```bash
cargo run -p fmine-cli -- decide card tests/decisions/expansion.toml --format markdown
cargo run -p fmine-cli -- decide card tests/decisions/expansion.toml --json
cargo run -p fmine-cli -- decide card tests/decisions/expansion.toml --brief
```

The model declares named states with exact rational probabilities, monetary payoffs for every action in every
state, one explicit do-nothing action, a common currency and valuation basis, and a named unknown-risk scenario
with its trigger and downside exposure. `payoff.value` is in **major currency units**, with at most four decimal
places. `uu.downside_usd_m` is explicitly in USD millions. Weights must be strictly positive and sum exactly to
one. Missing or duplicate states, incompatible currencies, missing unknown-risk terms and unsupported fields
refuse the comparison; the engine does not repair the model or drop alternatives.

The exercise has a 60% high state and a 40% low state. These are invented input assumptions. The computed results,
in USD millions, are:

| Alternative | Expected NPV | CVaR95 of loss | Mean regret | Maximum regret |
|---|---:|---:|---:|---:|
| Build the expansion | 100 | 200 | 102 | 255 |
| Smaller fixed-return option | 55 | −55 | 147 | 245 |
| Do nothing | 0 | 0 | 202 | 300 |

Expected value ranks the expansion first; minimax regret ranks the smaller option first. Regret compares each
action with the best payoff in the **same named state**. CVaR95 integrates exactly the worst 5% of signed loss
`-NPV`, including only the needed fraction of a boundary state's probability. An all-gain alternative can
therefore have negative tail loss. The card also reports weighted inverse-CDF P10/P50/P90, complete per-state
payoffs and regret, both rankings and every tied winner. All calculations use checked exact arithmetic; JSON
monetary results are rational strings in major currency units.

The command hashes the actual model bytes and retains the complete input Claims, source anchors, evidence
labels, confidentiality and unknown-risk terms in its output. The output Claim and report digest bind that full
input metadata as well as the computed statistics. Editing an assumption changes the identity even when it
leaves the numerical ranking unchanged. Model-file inputs remain **Assumed, internal and uncalibrated**; supplied
probabilities do not become calibrated by passing arithmetic checks. The explicit unknown-risk terms remain
outside the priced scenario matrix. This comparison supplies no feasibility approval, calibrated selection
frequency or historical replay proof. To retain this comparison with a choice, use the decision journal.

#### Freeze a capital approval and score the outcome later

DESIGN (BD-230). Compare a static NPV and IRR hurdle (H7a) with the policy that chooses among full
commitment, staged recourse and deferral subject to liquidity and tail-loss limits (H7d). Keep the
approval worksheet and the returned `approval_digest` with the committee record before observing the
outcome. The synthetic North Basin example shows both steps.

```bash
approval_digest="$(cargo run -q -p fmine-cli -- decide hindcast freeze \
  tests/capital/hindcast_approval.toml --json | jq -er '.payload.approval_digest')"

cargo run -p fmine-cli -- decide hindcast score tests/capital/hindcast_approval.toml \
  --approval-digest "$approval_digest" --outcome tests/capital/hindcast_outcome.toml --format markdown
```

The approval worksheet supplies whole-second UTC timestamps, the declared commit anchor and the
shared scenarios. IRRs, weights and tail mass are exact fractions. The report shows both choices,
each action's expected value per share, tail loss, minimum liquidity slack and feasibility. Scoring
checks the approval digest before opening the outcome worksheet and requires the same case ID.
The semantic digest tolerates comments and row reordering. The report carries the exact file SHA-256
for each worksheet, so an edit to the submitted bytes remains visible.

The outcome sheet supplies capex, schedule slip and action payoffs, including counterfactual estimates
for unchosen actions. The standalone score checks the declared worksheet timeline and computes the
comparison offline.

For a prospective committee decision, copy the chosen action from the freeze report's JSON
`payload.journal_actions`. Each entry binds the action to the reviewed approval digest. Record the
choice and rationale before the outcome resolves, using the initialized journal and head described below.

```bash
next_head="$(fmine decide journal record --journal decisions.journal \
  --expected-head "$FMINE_DECISION_HEAD" --model "$APPROVAL_WORKSHEET" \
  --decision expansion-approval --action "$REVIEWED_ACTION" \
  --reason "$COMMITTEE_RATIONALE" --code-revision "$FMINE_CODE_REVISION" \
  --trust-host-clock --json | jq -er '.payload.head')" && FMINE_DECISION_HEAD="$next_head"
```

Retain that head independently and keep it current as later entries are appended. After resolution, score
the selected decision using its retained approval worksheet.

```bash
fmine decide hindcast score-recorded decisions.journal --head "$FMINE_DECISION_HEAD" \
  --decision expansion-approval --outcome "$OUTCOME_WORKSHEET" --format markdown
```

The score requires the pinned journal's latest possible write time for that decision to precede the
outcome's declared physical resolution. The report identifies the recorded choice separately from the two
policies being scored. Source authentication and external time proof require separate evidence. The
historical synthetic worksheet above uses the standalone score because its supplied outcome has already
resolved.

#### Retain a decision and its original evaluated evidence

DESIGN (bounded BD-225/227): `decide journal` records an explicit act-now choice or an information option
and its selected contingent policy, the rationale, and the exact model and evaluated card that supported
it. To require the comparison shown by `decide card` or `decide recovery-bounds`, pass its
`payload.card_sha256` as `--expected-card-sha256`. The journal checks the exact evaluated JSON bytes.
It uses the existing locked, append-only journal. Initialize
a new file, then set `FMINE_DECISION_HEAD` to the returned head and `FMINE_CODE_REVISION` to the declared
40- or 64-character lowercase Git revision of the evaluator:

```bash
cargo run -p fmine-cli -- decide journal init --journal decisions.journal \
  --cell planning-decisions --trust-host-clock

cargo run -p fmine-cli -- decide journal record --journal decisions.journal \
  --expected-head "$FMINE_DECISION_HEAD" --model tests/decisions/expansion.toml \
  --decision expansion-review --action smaller \
  --reason "Prefer the fixed-return alternative under the declared downside exposure" \
  --code-revision "$FMINE_CODE_REVISION" --trust-host-clock

cargo run -p fmine-cli -- decide journal show --journal decisions.journal \
  --head "$FMINE_DECISION_HEAD" --format markdown
```

After each successful record, replace `FMINE_DECISION_HEAD` with that operation's returned head and keep
the value independently of the journal. A stale expected head, reused decision id, unknown action or
oversized record refuses without appending. A later choice uses a new decision id, preserving the earlier
one. Any declared act-now alternative, including do nothing, can be recorded; selecting an action does
not remove the other alternatives from the retained comparison.

For a shift feed decision, use the same journal and its current head. For example, a planner choosing
to meet the recovery target despite the lower metal output could record:

```bash
fmine decide journal record --journal decisions.journal \
  --expected-head "$FMINE_DECISION_HEAD" --model tests/decisions/stockpile_holdback.toml \
  --decision shift-feed-01 --action hold-back:high-grade-pocket \
  --reason "Meet the 85% recovery target and accept 18–51.2 g less recovered gold this shift" \
  --code-revision "$FMINE_CODE_REVISION" --trust-host-clock
```

For an operating review, record a choice from the worksheet's declared current state. An operating
mine exposes `operating:continue`, `operating:suspend` and `operating:close`; a mine on care exposes
`care:restart`, `care:remain` and `care:close`. An action must have available terms and meet the
declared upfront cash floor. The full comparison retains the other starting state, but it cannot be
selected as though it were the mine's actual state.

```bash
fmine decide journal record --journal decisions.journal \
  --expected-head "$FMINE_DECISION_HEAD" --model operating-review.toml \
  --decision quarterly-operating-review --action operating:suspend \
  --reason "Preserve the chosen suspension terms and the compared operating alternatives" \
  --code-revision "$FMINE_CODE_REVISION" --trust-host-clock
```

Use your dated `fmine.executive-decision.v1` worksheet with `decision = "operating_review"`; its
decision date must have arrived under the journal's clock-skew allowance. The supplied
`tests/capital/executive_care.toml` is a synthetic 2030 example. Recording retains the original price,
costs, residual obligations, funding comparison and source bytes after the editable worksheet changes.
The funding screen covers the declared upfront commitment; it does not certify future liquidity or
authorize a mine transition. Any eligible choice can be recorded, including one that is not ranked first.

For a directly declared static capital program (`fmine.capital-program.v1`), inspect
`decide program capital-review.toml --json` and choose a bundle ID from `payload.journal_actions`.
The list includes eligible lower-ranked portfolios and holding cash when permitted. Candidate membership
and every rejected alternative remain in the complete comparison.

```bash
fmine decide journal record --journal decisions.journal \
  --expected-head "$FMINE_DECISION_HEAD" --model capital-review.toml \
  --decision capital-committee-review --action "$FMINE_CAPITAL_BUNDLE" \
  --reason "Retain the committee's chosen portfolio and its evaluated alternatives" \
  --code-revision "$FMINE_CODE_REVISION" --trust-host-clock
```

Set `FMINE_CAPITAL_BUNDLE` to the ID selected from that worksheet's action list. Admission enforces its
budget, dependencies, exclusions, cash and share constraints, nominal tail limits and any declared robust
tail limits. The journal retains the original source and complete evaluated JSON with its existing Claim
identity. The full receipt must fit the existing 65,536-byte operation limit; larger comparisons refuse
without appending. Source-derived programs use the
[digest-bound investment action](#build-a-portfolio-directly-from-operating-investment-sources).

For a **KPI-constrained capital program**, copy `bundle_id@comparison_digest` from
`payload.journal_actions`. The journal admits exactly the bundles that pass the original program and
every declared KPI limit. The [synthetic AISC example](tests/capital/kpi_constraints.toml) offers the
efficient investment and hold cash at the `3/2` cap. Growth becomes admissible at `2/1`. Re-evaluate
the worksheet after changing the cap to get a new action ID. A pinned record retains the complete
original comparison, including rejected bundles and the KPI result Claim. An empty feasible set has
an empty action list. The same journal operation limit applies.

Use `fmine decide program tests/capital/kpi_constraints.toml --brief` for the meeting view. The
declared AISC cap selects the efficient investment at **US$80**, giving up **US$20** of modeled
expected value. The first higher-value cap is **2 USD per troy ounce of gold**, which admits
growth at **US$100**. The brief gives the first useful step for each cap or floor subject to every
other declared constraint. Its worksheet and comparison digests identify the full review.

For a **two-stage capital program**, copy the full `id` from `decide program <model> --json` under
`payload.journal_actions`. The `policy_id@comparison_digest` form pins the reviewed comparison. A worksheet
edit invalidates the selector. Record before the UTC observation date, allowing for the journal's declared
clock skew. The synthetic early-works model offers both holding cash and the clearance-dependent policy.

```bash
fmine decide journal record --journal decisions.journal \
  --expected-head "$FMINE_DECISION_HEAD" --model tests/capital/staged_permit.toml \
  --decision staged-early-works --action "$FMINE_STAGED_ACTION" \
  --reason "Fund early works and revisit the construction commitment after permit review" \
  --code-revision "$FMINE_CODE_REVISION" --trust-host-clock
```

The retained record contains the original worksheet, the chosen policy with its initial commitment and
every contingent action, and the complete comparison digest. Pinned `show` retrieves them after source
edits. The follow-on decision still requires an actual observation and authorization. [Editable synthetic model](tests/capital/staged_permit.toml)

At the review, record the observation against the initial policy's `record_head` from the journal.
Use the current journal head for `--expected-head`, even if other decisions followed the initial policy.
For the synthetic early-works case, the observation worksheet can read:

```toml
schema = "fmine.capital-stage-observation.v1"
initial_decision = "staged-early-works"
initial_head = "<record_head from the initial staged-early-works decision>"
observation = "clearance-documented"
observed_at = "2030-04-02T12:00:00Z"
available_at = "2030-04-02T12:30:00Z"
source = "Synthetic scope-matched permit review memorandum RV-42"
evidence = "synthetic"
```

```bash
fmine decide journal record --journal decisions.journal \
  --expected-head "$FMINE_DECISION_HEAD" --model stage-observation.toml \
  --decision staged-early-works-review --action observe-stage \
  --reason "Record the review evidence against the frozen capital policy" \
  --code-revision "$FMINE_CODE_REVISION" --trust-host-clock
```

The receipt identifies the original planned continuation for the declared observation. If the signal falls
outside the policy, the receipt preserves it for fresh review and leaves the continuation empty. For a policy
with a common continuation, omit the `observation` field. The record carries the supplied evidence and keeps
execution authorization false.

DESIGN (bd-pn3z). Open the pinned journal with `decide journal show --journal decisions.journal --head "$FMINE_DECISION_HEAD"`
and `--format markdown` to see staged reviews before the full receipts. Entries awaiting evidence and
signals outside the frozen policy appear first, ordered by review date. Each row gives the initial record
head that identifies the policy. Recorded observations show their source and evidence class, and a matched
branch shows the exact additional modeled spend. A modeled hold and a signal requiring fresh review have
distinct outcomes.

To record buying testwork, select the information option and policy explicitly instead of `--action`:

```bash
cargo run -p fmine-cli -- decide journal record --journal decisions.journal \
  --expected-head "$FMINE_DECISION_HEAD" --model tests/decisions/metallurgical_test.toml \
  --decision testwork-review --information-option met_test --policy expected-value \
  --reason "Buy the declared test and retain the response to each observed signal" \
  --code-revision "$FMINE_CODE_REVISION" --trust-host-clock
```

`expected-value` retains the card's displayed nominal policy, including all posterior ties and unreachable
signals. `downside-optimized` selects the canonical feasible mapping from the model's explicit
`policy_optimization` declaration; it refuses if optimization was not declared or no feasible mapping exists.
For example, use `tests/decisions/constrained_testwork.toml`, option `testwork` and policy
`downside-optimized` to retain the choice that acts only after a strong signal. The expected-value policy
for that same option also acts after a medium signal, so naming the option alone is insufficient.
The retained policy artifact includes the exact mapping, costs, nominal mean and tail-risk quantities,
source and card Claim identities, and the applicable tie rule and downside screen. It is separately hashed
and retained with the complete comparison. These choices remain conditional on the original uncalibrated
model; recording a policy does not observe a signal, execute its action, or assert that its assumptions hold.

Each entry retains the original model bytes, evaluated card JSON, source path, SHA-256 digests, output
Claim id and declared code revision. `show` verifies the chain and retained bytes without reopening the
mutable model or recalculating the card with newer code. The complete encoded snapshot must fit the
existing 64 KiB operation limit. Existing act-now v1 and information-choice v2 operations keep their
original encoding and remain readable. New information choices use compact v3 operations, retaining
card and policy JSON directly as quoted strings while preserving their exact bytes and digests.
If an unlinked action would exceed the limit in v1, the writer tries compact v5, which retains the
same card bytes and digests. Reading a v5 entry requires a v5-capable reader. Forecast-linked choices use v4.
Action-only histories use v1 reports. Histories with information choices use v2 reports. A forecast link
on any decision selects v3 for the whole report. An independently saved `--head` detects rollback or
rewriting. Unpinned inspection cannot establish the original history or evaluation provenance. Host-clock accuracy
and the code revision are operator declarations. The journal records the choice and rationale supplied
by the writer.

To retain the registered forecasts behind a choice, add the complete option group to `record`:

```bash
--forecast-journal forecasts.journal --forecast-head "$FMINE_FORECAST_HEAD" \
  --forecast-cohorts monthly-recovery,monthly-throughput
```

DESIGN (BD-225/BD-047): recording verifies the pinned forecast journal and every selected frozen cohort,
retains all their members and rules by identity, and holds the source read lock through the decision append.
The forecast prefix must precede the decision under the declared clock bounds. The decision must precede
every member's deadline and any plant interval start, with no member outcome already recorded. A partial,
stale or late request refuses without recording the choice. Linked choices use operation v4; older decision
records retain their original meaning. Selecting forecasts declares their relevance to the choice; it does
not establish that the decision's payoff model generated those forecasts.

After outcomes and assessments have been saved in the forecast journal, inspect their connection to the
unchanged decision with both current journal heads pinned:

```bash
fmine decide journal assess --journal decisions.journal --head "$FMINE_DECISION_HEAD" \
  --decision expansion-review --forecast-journal forecasts.journal \
  --forecast-head "$FMINE_FORECAST_HEAD" --assessments "$FMINE_ASSESSMENT_DIGESTS" \
  --format markdown
```

This read-only comparison reconstructs the original forecast prefix before accepting its continuation.
Every committed cohort remains visible, including those with no selected assessment. Saved scores retain
their frozen denominators and outcome selections. The Markdown overview lists each selected report once
in journal order, with its cut, selector, calibration flag and resolved count. The full reports follow.
Neither journal is changed. The result assesses the
registered predictions; it does not identify the decision's causal effect or certify decision quality.

#### Compare choices when scenario weights are contested

DESIGN (BD-225, plan §22.5): an optional Wasserstein-1 comparison finds each original action's worst
expected value and worst expected same-state regret over an explicitly declared probability-transport
budget. The nominal decision remains visible, alongside the maximin-value and minimax-expected-regret
rankings and every exact co-winner. Run the complete synthetic example:

```bash
cargo run -p fmine-cli -- decide card tests/decisions/wasserstein.toml --format markdown
cargo run -p fmine-cli -- decide card tests/decisions/wasserstein.toml --json
```

The optional declaration has four quoted fields:

```toml
[[robustness]]
method = "wasserstein_1"
radius = "1/4"
metric_basis = "Synthetic dimensionless distance between the declared scenario regimes"
radius_basis = "Declared sensitivity budget; no statistical confidence claim"
```

Supply a `[[transport_distance]]` row with quoted `from`, `to` and `value` fields for **every ordered state
pair**, including diagonal `value = "0/1"`. Every off-diagonal distance must be positive, reverse distances
must agree, and the complete matrix must satisfy the triangle inequality. Distances and radius are exact
nonnegative fractions in the declared dimensionless metric. The engine does not infer a distance from a
state's name, normalize the metric, choose a radius, or drop a missing matrix cell. This comparison supports
at most 64 states and 256 actions, with an explicit bound on the total action/state-pair work.

Each result retains a sparse probability-transport witness, its stressed state weights and cost, and a dual
certificate whose value equals the primal value exactly. The worst-mean and worst-regret witnesses are
separate: their adversaries may choose different distributions. Every action retains its supplied payoff
in every original state. The configuration Claim binds the original declaration and every distance row,
including its source digest and original line locator; source assumptions and unknown-risk terms survive.

The metric and radius define a conditional sensitivity analysis. They supply no empirical confidence
coverage or protection from omitted regimes. Nominal tail statistics and information-option values remain
unchanged; this view does not reoptimize information policies or claim robust CVaR or physical feasibility.
Models without the declaration keep their existing output bytes.

With information options in the same model, the card also compares each **fixed signal policy** with
acting now under the same state-weight stress. Run the complete synthetic example:

```bash
cargo run -p fmine-cli -- decide card tests/decisions/wasserstein_information.toml --format markdown
cargo run -p fmine-cli -- decide card tests/decisions/wasserstein_information.toml --json
```

Its 75%-accurate test chooses the fixed-return alternative on a bad signal and expansion on a good signal.
After its $6M test cost and $4M delay cost, the policy has a nominal expected value of **$67.5M**. Under the
declared radius of 1/4, its worst expected value falls to **$27.5M**, while acting on the fixed-return
alternative retains **$30M**. The new `fixed_policy_comparison` reports that change, the policy's conditional
net value in every original state, its selected signal actions, and an independently checkable exact
transport certificate. Action and information-option identifiers remain distinct even when their names match.

This comparison varies only the scenario weights. It preserves the original test likelihoods, the displayed
signal actions (including the existing resolution of posterior ties), and both costs charged exactly once.
It does not choose a new policy after seeing the stressed law or treat conditional state means as realized
test outcomes. Existing nominal VOI, tail-risk and act-now regret results remain visible. All extra policy
transport solves count toward the declared work bound.

### Screen choices against an explicit downside limit

The optional source-bound limit specifies a monetary floor in the model's currency and valuation basis,
and an exact maximum probability of realized net payoff strictly below that floor:

```toml
[[downside_limit]]
floor = "0.0000"
max_breach_probability = "3/20"
```

Every act-now action and displayed fixed information policy retains its conditional breach probability
by original state, nominal probability and eligibility. With declared Wasserstein robustness, each
choice also has its worst-case breach probability, eligibility and an exact transport certificate.
Both eligibility screens rank the surviving choices by **nominal expected value**; the probability
constraint does not silently replace that objective with a worst-mean objective. All exact ties and
rejected choices remain visible. If every choice fails, the result explicitly says `no_eligible_choice`
with no fallback, winner or fabricated value.

```bash
cargo run -p fmine-cli -- decide card tests/decisions/downside_limit.toml --format markdown
```

In this synthetic example the test policy has nominal loss probability **1/8** and stressed loss
probability **3/16**. A limit of **3/20** therefore admits it nominally and rejects it under stress.
The nominal screen selects its **$67.5M** expected value; the stressed screen selects the **$30M**
fixed-return alternative, with **$37.5M** of nominal expected value forgone. Equality with the probability
limit passes, and payoff exactly at the floor is not a breach. Test and delay costs are charged once
in each realized signal outcome; a conditional mean is never substituted for that outcome's loss event.
The screen neither recalibrates probabilities nor reoptimizes policies, measures loss severity,
certifies physical feasibility or authorizes execution. Omitting the limit preserves existing card output.

### Optimize test responses within a downside limit

The fixed expected-value policy can fail a risk limit even when a different response to the same test
would be feasible and valuable. To search the complete finite set of deterministic responses, add:

```toml
[[policy_optimization]]
method = "exact_deterministic"
screen = "nominal"
max_policies = 4096
max_work = 1000000
```

This requires the existing `[[downside_limit]]` and at least one information option. Choose
`screen = "wasserstein"` to enforce the worst-case breach probability under the declared transport
geometry; the optimization objective remains **nominal expected net payoff** in either mode.

```bash
cargo run -p fmine-cli -- decide card tests/decisions/constrained_testwork.toml --format markdown
```

The synthetic example sets a floor of −10 and a maximum breach probability of 1/20:

| Response | Expected net value | Breach probability | Eligibility |
|---|---:|---:|---|
| Fixed EV policy: act after strong or medium signals | 34 | 1/10 | Rejected |
| Optimized policy: act only after a strong signal | **57/2 = 28.5** | **1/100** | Eligible |
| Best eligible act-now choice: hold | 0 | 0 | Eligible |

The optimizer selects one common action per observed signal, never an action chosen with knowledge of the
true state. Test and delay costs are charged once on every branch, including hold. Reports retain the
original fixed-policy comparison, the selected mapping, its exact realized payoff law and risk measures,
the exact number of co-optimal mappings, and the comparison with eligible act-now alternatives.
Canonical signal/action ordering chooses one reproducible representative when multiple mappings tie.
Unreachable signals select no action and do not inflate the policy count.

The complete population is bounded before enumeration: at most 65,536 mappings and 4,000,000 declared
work units across all options. Exhausted budgets refuse without a partial optimum. Infeasible options
have no fabricated winner or value. This is exact optimization over the supplied finite deterministic
policies; it does not optimize randomized or sequential policies, impose a CVaR limit, calibrate the
probabilities or authorize action. Omitting the opt-in preserves existing cards and their identities.

### Evaluate whether testwork is worth buying

DESIGN (BD-227, plan §22.4): the same command evaluates an optional information-gathering step before choosing
an action. The model supplies explicit test and delay costs, named signals, and the exact likelihood of each
signal in each state. Run the invented GB-29 exercise:

```bash
cargo run -p fmine-cli -- decide card tests/decisions/metallurgical_test.toml --format markdown
cargo run -p fmine-cli -- decide card tests/decisions/metallurgical_test.toml --json
```

The example assumes a 60% high state, build payoffs of +$300M or −$200M, and an 85%-accurate test in each state.
The do-nothing payoff is zero. The exact calculation gives:

| Quantity | Result |
|---|---:|
| Best expected value before testwork | $100M |
| Expected value of perfect information (EVPI) | $80M |
| Expected payoff from the optimal action after each test result | $141M |
| Gross expected value of sample information (EVSI) | $41M |
| Test cost | $6M |
| Declared monetary cost of delay | $3.8M |
| Net information value | $31.2M |
| Expected value after test and delay costs | $131.2M |

A high test result has probability `57/100` and raises the high-state posterior to `17/19`; build is then
optimal. A low result has probability `43/100` and lowers that posterior to `9/43`; do nothing is then optimal.
The output retains all posterior action ties, every named signal, and the complete posterior state weights.
A signal with zero marginal probability is shown as unreachable, with no invented posterior or action.

Each `information_option` declares `test_cost`, `delay_cost` and integer `delay_days`. Costs are nonnegative
amounts in the model's major currency units and valuation basis; duration does not imply a discount rate.
Both monetary costs are charged once for the chosen option, regardless of its result. The declared action
payoffs supply all other economics; the evaluator does not infer further effects from waiting.
`signal` rows name that option's possible results. Its `likelihood` rows must explicitly cover every state and
signal, including zero entries, with each state's probabilities summing exactly to one. The card refuses
missing cells, unknown references and malformed probability rows instead of filling or normalizing them.

The engine enumerates the finite model exactly and checks `0 ≤ EVSI ≤ EVPI`. It reports the calculation method
and exact net-value status; Monte Carlo standard error is explicitly not applicable. This is arithmetic
conditional on the supplied assumptions, not a calibration result. An uninformative test has zero EVSI; a
costly test can have negative net information value. At the GB-29 prior boundary `P(high) = 34/43`, the low-result
actions tie and EVSI is zero: no test result forces a change from the current optimal action.

Options are compared by expected net value against acting now. This is a choice of at most one test followed
by one action. The ordinary action CVaR and same-state regret remain separate: the model supplies no joint
signal distribution for counterfactual comparisons across different tests. Every option's source Claims,
assumptions and unknown-risk terms remain in the card's evidence and identity, including losing options.
This slice does not implement sequential testing or pass BD-227's Monte Carlo estimator acceptance gate.

### Check cited tables, reserve calculations and cutoffs

DESIGN (BD-340.S5/S8): inspect the existing workbook identities with their source citations and ledger
certificate, or supply explicit definitions for tables transcribed from registered PDFs:

```bash
cargo run -p fmine-cli -- check tables --synthetic --format markdown
cargo run -p fmine-cli -- check tables --issuer barrick --through 2026Q2 --json
cargo run -p fmine-cli -- check tables --issuer barrick --definitions repro/barrick/e698_roll_forwards.toml --json
cargo run -p fmine-cli -- check tables --issuer demo --definitions local/reserve_tables.toml --format markdown
cargo run -p fmine-cli -- check tables --issuer demo --definitions local/reserve_tables.toml --as-of 2025-03-01 --json
```

The definitions mode selects each source by document, quantity, and declared period. A filing can reuse
one quantity key in current and comparative columns. The command retains all readers at a selected
locator, including a reader who recorded a different period. Each document must be registered under
the selected issuer and match its registered SHA-256 and size, even when no reading has yet been entered.
Values come from the existing two-reader transcription registry. Definitions contain membership and rules;
they contain no source values. Optional `--as-of YYYY-MM-DD` requires every declared document's registered
publication date to be on or before the cut. An unavailable document refuses the run; it does not disappear
from the declared population. Without the option, inspection is retrospective. JSON retains the cut, checked
document hashes and publication-date evidence; these dates do not authenticate an external timestamp or
prove when a transcription was entered. This invented example declares closing reserves as opening reserves plus a
signed net change minus a positively printed depletion:

```toml
schema = "fmine.table-identities.v1"
issuer = "demo"

[[identity]]
id = "gold_reserves_2025"
doc = "Synthetic_Reserves.pdf"
family = "gold_reserve_rollforward"
kind = "roll_forward"
total = "closing_reserves_2025"
total_period = "2025FY"
unit = "koz"
basis = "gold;full;contained"
construction = "rounded_once"
convention = "closed"

[[term]]
identity = "gold_reserves_2025"
quantity = "closing_reserves_2024"
period = "2024FY"
sign = 1
role = "opening"

[[term]]
identity = "gold_reserves_2025"
quantity = "depletion_2025"
period = "2025FY"
sign = -1
role = "move"

[[term]]
identity = "gold_reserves_2025"
quantity = "net_change_2025"
period = "2025FY"
sign = 1
role = "move"
```

The coefficient applies to the signed printed token: a depletion already printed in parentheses normally
uses `sign = 1`. When the issuer prints movement rows excluding acquisitions and divestments, declare
those rows as `role = "move_ex_ad"` and the separately printed signed adjustment as
`role = "acquisitions_and_divestments"`. Both must name the closing period. The checker matches the
excluded movements to the balance's basis with the suffix `_ex_ad` and keeps the balance and adjustment
on the balance's original basis. It requires an agreed reading for the adjustment.
A `kind = "sum"` identity uses `role = "member"` terms and explicitly declares each member's
period, including multi-year totals. One rounding construction applies to a family, and one tie convention
applies to a document. The parser rejects competing declarations. Shared cells are solved jointly; every
connected component reports a checked witness, a checked conflict certificate, or an explicit indeterminate
result. Conflict reports retain correction sets and implied intervals without selecting a corrected value.
Missing agreed operands remain listed identities. A mathematical conflict is a finding with exit zero;
unreadable/changed source files and reader disagreements preserve their typed refusals.

For a resource or reserve table that prints dry tonnage, grade and contained metal, use
`kind = "gold_contained_from_grade"` or `kind = "copper_contained_from_grade"`. Set
`total` to the contained-metal quantity and add one term each with `role = "tonnage"` and
`role = "grade"`. Both terms use `sign = 1`, the total's period, and the same explicit basis as
the contained-metal row. Use `construction = "rounded_once"`.

| Kind | Dry tonnage unit | Grade unit | Contained metal unit | Exact relation |
|---|---|---|---|---|
| `gold_contained_from_grade` | `dry_kt` | `g_per_t` | `koz` | Metal = tonnage × grade / 31.1034768 |
| `copper_contained_from_grade` | `dry_kt` | `percent` | `kt` | Metal = tonnage × grade / 100 |

The checker tests the displayed rounding intervals jointly with any declared subtotals that share
the tonnage or metal cells. Give each contained-metal equation its own printed grade cell. The
entire tonnage interval must be positive, and grade and metal intervals must be nonnegative.
Grade bounds must fit within 100 percent for copper or 1,000,000 g/t for gold. The result uses the printed dry basis
and retains all three original source readings.

Reserve replacement uses `kind = "reserve_replacement"` in the same declarations file. It requires a named
`reserve_replacement.gold_oz@…` or `reserve_replacement.geo@…` definition from `registries/metrics.toml`,
`unit = "percent"`, `factor = 100`, and explicit, identical `numerator_unit` and `denominator_unit`.
Exactly two terms use `role = "numerator"` and `role = "denominator"`. The percentage and both cumulative
amounts must name the same three-year `YYYY-YYYY` window. For example, a gold declaration uses:

```toml
kind = "reserve_replacement"
definition = "reserve_replacement.gold_oz@barrick-fy2025"
total_period = "2023-2025"
unit = "percent"
numerator_unit = "moz"
denominator_unit = "moz"
factor = 100
price_deck = "none"
basis = "attributable;contained;metal=gold;ex_ad;deck=none"
```

These fields replace the corresponding identity fields in a complete declaration; they supply no numerical
inputs. GEO uses `metal=geo` and an explicit matching deck key in both `price_deck` and `basis`. It checks
already-converted GEO amounts and performs no implicit price or metal conversion. Each term's sign applies
to its original printed token; the resulting depletion interval must be strictly positive. Shared net-change
or depletion amounts can participate in sums or roll-forwards, and all those constraints are checked jointly.
Reusing the quoted percentage in another identity refuses because that would require a general nonlinear
constraint. JSON and Markdown retain the named definition, window, deck, tokens, locators and checked result.

Published gold and copper unit costs can use the same cited PDF workflow. Two explicit identity kinds fix
the native units and exact conversion factor:

| Kind | Cost numerator | Sold denominator | Reported rate | Exact formula |
|---|---|---|---|---|
| `gold_cost_per_sold_oz` | `usd_m` | `koz` | `usd_per_oz` | `1000 * cost / sold` |
| `copper_cost_per_sold_lb` | `usd_m` | `Mlb` | `usd_per_lb` | `cost / sold` |

For example, append this declaration to a definitions file after registering the named PDF and agreeing
the three source quantities through the existing two-reader registry:

```toml
[[identity]]
id = "gold_cost_rate_2025"
doc = "Synthetic_Costs.pdf"
family = "reported_cost_rate"
kind = "gold_cost_per_sold_oz"
total = "gold_cost_per_oz"
total_period = "2025FY"
unit = "usd_per_oz"
basis = "attributable;denominator=sold"
construction = "rounded_once"
convention = "closed"

[[term]]
identity = "gold_cost_rate_2025"
quantity = "gold_cost"
period = "2025FY"
sign = 1
role = "numerator"

[[term]]
identity = "gold_cost_rate_2025"
quantity = "gold_sold"
period = "2025FY"
sign = 1
role = "denominator"
```

All three assertions must match the declared document, period and basis. The selected kind requires the
numerator and denominator units shown above; it does not infer a cost definition or ownership conversion.
Costs retain their printed sign, and the sold interval must be strictly positive throughout its rounding
range. A cost subtotal can be shared with a sum identity so both relations are checked jointly. A quoted
rate cannot itself be reused in another identity, which would require unsupported bilinear reasoning.
The output retains the operands, exact factor, checked witness or conflict, and source hashes. Changing
PDF bytes, disagreeing readers or an unavailable publication date still refuses the inspection.

To explain the change between two comparable cost-rate identities, select their IDs explicitly:

```bash
fmine check tables --issuer demo --definitions local/cost_tables.toml \
  --cost-bridge cost_2024,cost_2025 --as-of 2026-03-01 --format markdown
```

DESIGN (BD-064/BD-333): this bridge uses independently cited dollar costs and metal sold. It supports
gold USD/oz and copper USD/lb in their native declared scales. Both identities must share their family,
quantity keys and explicit basis, including subject, ownership and cost definition. For example, both
the identities and their source readings can declare
`subject=synthetic_mine;ownership=attributable:1/2;definition=c1.copper@synthetic-v1;denominator=sold`.
An unspecified attributable share does not establish a common perimeter. Periods must advance without
overlap and use the same calendar support kind; all connected source identities are checked again.

The exact symmetric decomposition averages the two possible cost/sales update orders. Invented costs
of USD 100 million then 120 million, with sales of 50 then 40 million pounds, give a USD 1/lb increase:
USD 0.45/lb from aggregate cost and USD 0.55/lb from sales volume. Every bar retains its source citations
and conservative exact input-rounding interval. Recomputed rates and gaps to the printed rates stay
separate. These effects describe arithmetic; they do not identify controllable costs or operational causes.
The optional bridge is included in the report digest. Omitting it preserves ordinary table-check output.

DESIGN boundary: these are arithmetic checks on issuer assertions. Different filing/deck vintages remain
separate documents. The command does not determine which vintage is true, classify reserves or establish
GATE-HALL-01. Its PDF report digest binds the declarations, readings and results; it is not a ledger anchor or
external timestamp. Authentic historical PDF readings and complete historical coverage remain open.

#### Report a complete annual reserve-replacement window

DESIGN (BD-063): the standalone command calculates a declared annual population, including when no
percentage headline is available. It preserves the annual printed sums, any separately printed aggregate
totals, and a separately qualified headline. Every year in the registered window must have both net-change
and depletion readings; a missing member cannot silently reduce the denominator.

```bash
fmine reserve replacement --issuer barrick \
  --bindings registries/reserve_replacement/barrick.toml --format markdown
fmine reserve replacement --issuer barrick \
  --bindings registries/reserve_replacement/barrick.toml --as-of 2026-11-01 --format json
```

The committed bindings contain selectors only. The command needs the registered PDF bytes and agreeing
readings in the local `registries/transcriptions/barrick.toml`; those inputs remain outside Git. Annual periods
use `YYYY`, aggregate/headline periods use `YYYY-YYYY`, and source strings must match the declared unit and
basis exactly. The Barrick report uses `Moz`, `attributable_gold_ex_ad` and `attributable_geo_ex_ad`. These are
explicit report-rule bindings; the table-checking command's `moz` and semicolon-separated basis grammar
is separate. Neither command silently relabels admitted readings from the other.

The calculation is the ratio of cumulative net changes to cumulative positive depletion, using the explicit
source sign convention. Exact rational results retain closed half-last-digit rounding bounds. Independently
printed aggregate constraints intersect the annual bounds without replacing either printed point. GEO keeps
its named annual reserve-price decks and already-converted amounts. A rounded headline is checked for
interval compatibility; an approximate headline supplies no numerical tolerance and stays unassessed.

JSON and Markdown retain definitions, every source token and locator, document hashes, publication evidence,
reader roles, deck dependencies and refused series. Computed series also expose canonical source Claims and
a cumulative result Claim. Their identities bind the original signed amounts, exact rounding enclosures,
definitions, annual price decks and publication evidence; the calculation is rechecked before those identities
are issued. Markdown names the same Claims as JSON. They remain issuer assertions and confer no calibration.
An unusable series returns `FMINE-REF-202` with the complete
report; an incompatible rounded headline is a cited finding. Source-byte changes and reader disagreements
retain their existing typed refusals. `--as-of` rejects every selected post-cut document before opening PDFs;
it uses current registered rules and does not establish a complete historical information set. The report
is retrospective, is not gate-eligible and conveys no reserve classification or disclosure authority.

#### Keep reserve filing vintages and their price decks separate

DESIGN (BD-335): optional `[[reserve_row]]` declarations add an issuer-reserve register projection to the same
`check tables --definitions` command. The following invented declaration can be appended to the example
above; a file containing only reserve declarations is also supported:

```toml
[[reserve_row]]
id = "closing_gold_2025"
doc = "Synthetic_Reserves.pdf"
quantity = "closing_reserves_2025"
subject = "Example Mine"
item = "closing"
reserve_year = 2025
period = "2025FY"
metal = "gold"
unit = "koz"
ownership = "full"
support = "contained"
convention = "closed"
deck = "quoted"
deck_period = "2025FY"
deck_basis = "reserve_prices"
gold_price_quantity = "reserve_gold_price_2025"
```

The reserve reading must independently agree on basis `gold;full;contained`, as well as its quantity, period,
unit, token and locator. An attributable site basis explicitly names a fraction, for example
`gold;attributable:123/200;contained`. Use `gold;issuer_attributable;contained` for an issuer-reported
aggregate over asset-specific interests. Opening rows use the preceding year's period. Supported items are
opening, acquisitions/divestments, depletion, net change and closing; signed printed adjustments remain signed.
The document's declared rounding convention also controls reserve-row comparisons.

A quoted price deck comes from independently agreed price readings in the **same document**, with the declared
deck period and basis. Gold prices use `usd_per_oz` and copper prices use `usd_per_lb`. Keep a printed
dollar prefix in the reading. GEO requires both price
quantities. No prices are entered into the definition file. Use `deck = "unstated"` and omit every price field
when the source does not state its deck; two unstated decks never establish equivalent assumptions.

JSON exposes `payload.issuer_reserves`, and Markdown adds reserve assertions, selections, comparisons and
unavailable rows. Every admitted row retains its source token, exact rounding interval, source hash, readers,
publication evidence, interpreted economic key and separately cited price deck. All rows are issuer assertions.
For the same issuer, subject, item, reserve year, metal, unit, ownership and support, the latest declared MD&A or
AIF filing is current. A later investor deck remains a cross-check. Competing filings on the latest date stay
ambiguous; a missing or unusable latest filing or price reading blocks fallback to an older filing.
An accepted value with a competing pending location refuses with both citations, even when the tokens match.

Earlier filings remain visible, including their disagreement with the current selection. Changed price decks
are reported separately from amount comparisons, and the latest filing still carries its own deck. Source
quantities on different units, ownership bases or contained/recoverable supports are never silently combined.
The projection retains the supplied declared population; it does not prove complete filing coverage, establish
an append-only history, normalize a changed price deck or create an `EstimateStatement` or reserve classification.

#### Check GEO against its printed price deck

DESIGN (BD-340.S4, BD-070): `[[geo_check]]` checks **GEO = gold + copper × (copper price / gold price)**
using the existing reserve rows and their cited prices. This invented addition assumes that `gold_net_2030`,
`copper_net_2030` and `geo_net_2030` have already been declared as reserve rows, with gold/GEO in `moz` and
copper in `mlb`. They must share their document, subject, item, year, period, ownership, support and convention.
The GEO row must declare `deck = "quoted"` and both `gold_price_quantity` and `copper_price_quantity`.

```toml
[[geo_check]]
id = "geo_conversion_2030"
gold_row = "gold_net_2030"
copper_row = "copper_net_2030"
geo_row = "geo_net_2030"

# Optional: another declared reserve row supplying both quoted price readings.
[[geo_candidate]]
check = "geo_conversion_2030"
row = "geo_net_2031"
```

The primary deck always comes from `geo_net_2030`. An optional candidate supplies a separate price hypothesis;
its unrelated reserve amount need not be available. Every price still requires agreed readings with its source
hash, locator, unit, period and basis. For an invented known answer, 10.0 Moz gold and 1,000 Mlb copper at
$1,500/oz and $3.00/lb give 12.0 Moz GEO. Those numbers belong in the source readings, never in these definitions.

`payload.issuer_reserves.geo_checks` retains the exact converted and reported intervals. A completed check has
`status = "checked"`; its `declared.fit` is `proper`, `points` for boundary-only contact, or `empty` for an
arithmetic mismatch. Alternative-deck discovery separately reports `found`, `ambiguous` or `no_fit` across the
explicit candidates and strict conventions. It never replaces the printed deck or the declared convention.
Distinct decks with the same price ratio remain ambiguous. Missing or unusable evidence gives `unavailable`;
a missing candidate price blocks discovery while retaining any usable primary-deck calculation.

#### Reproduce a technical report's cutoff from its cited assumptions

DESIGN (BD-274): the same command accepts `[[cutoff]]` declarations whose inputs come from one registered
`technical_report`. This complete, invented definition file selects four agreed quantities; it contains no
numerical assumptions:

```toml
schema = "fmine.table-identities.v1"
issuer = "demo"

[[cutoff]]
id = "example_cutoff"
doc = "Synthetic_Technical_Report.pdf"
subject = "Example Mine"
period = "effective_2030_12_31"
basis = "full;resource"
price_basis = "resource_price"
unit = "g_per_t"
recovery = "constant_percent"

[[cutoff_input]]
cutoff = "example_cutoff"
role = "published"
quantity = "reported_cutoff"

[[cutoff_input]]
cutoff = "example_cutoff"
role = "gold_price"
quantity = "resource_gold_price"

[[cutoff_input]]
cutoff = "example_cutoff"
role = "cost"
quantity = "processing_cost"

[[cutoff_input]]
cutoff = "example_cutoff"
role = "recovery"
quantity = "metallurgical_recovery"
```

Run it with `fmine check tables --issuer demo --definitions local/cutoffs.toml --format markdown`. This example
uses `g_per_t` for the published cutoff, `usd_per_t` for cost, `percent` for recovery and `usd_per_oz` for gold price.
Every input must match the declared period. The gold price uses `price_basis`; the other inputs use `basis`.
Use `role = "cost_per_short_ton"` and a cited `usd_per_short_ton` reading for costs printed per US short ton.
The calculation converts the amount and its rounding interval using exactly 0.90718474 tonnes per short ton.
Each cost input keeps its printed unit and precision, and a recipe can add distinct costs from either basis.
Optional `revenue_deduction` and `ounce_deduction`
inputs use `percent` and `usd_per_oz`, respectively.

The gold price is an exact quoted parameter; the other inputs retain their displayed rounding bounds.
For example, invented readings of $100.0/t cost, 50.0% recovery and $3,110.34768/oz gold reproduce 2.00 g/t.
`recovery = "tcm_over_gold"` instead requires `recovery_intercept` and `tcm` (both `percent`) plus one
coefficient in `g_per_t`. Use `recovery_slope` for the positive magnitude in a subtraction, or
`recovery_coefficient` for a printed signed term added to the intercept. The source Claim retains
its printed sign and precision. The declared rounding interval must describe a non-increasing
recovery as the TCM-to-gold ratio rises.
The alternative output unit is `oz_per_short_ton`; an optional `published_metric`
input checks its printed `g_per_t` equivalent. The output unit is independent of the declared cost units.

Results appear under `payload.checks.cutoffs.rows`: `reproduced`, `within_input_rounding`, or `conflict` for a
completed arithmetic comparison; `refused` with its reason when evidence or assumptions are unusable. JSON
and Markdown retain exact results, input bounds, citations and source hashes. A conflict remains a finding
with exit zero. Missing/altered document bytes and disagreeing readers retain the command's typed refusal.
Each successful case also carries `claims.inputs` and `claims.derived`. The derived Claim names every input
Claim as a parent; the JSON receipts include canonical bodies, value tags and source anchors. Original
tokens, precision, reader identities and declared semantics participate in those identities even when two
inputs have the same numerical value. The public Rust API `SourceRow::check_claims` reconstructs the complete
typed Claim chain, detecting changed values, ancestry or envelope fields. These Claims remain issuer
assertions. Refused cases retain available evidence and emit `claims: null`.
The result reproduces declared assumptions; it does not choose an operating cutoff or classify a reserve.
The existing seven `assure public` reference calculations remain explicitly `source_verified:false` until
their real documents and agreed readings are supplied. This command does not establish physical truth from
arithmetic agreement.

### Check cited numbers in a draft

```bash
cargo run -p fmine-cli -- lint draft.md --issuer barrick --through 2026Q2
cargo run -p fmine-cli -- lint draft.md --issuer barrick --through 2026Q2 --format markdown
cargo run -p fmine-cli -- lint draft.md --issuer barrick --through 2026Q2 --discover
cargo run -p fmine-cli -- lint draft.md --issuer barrick --through 2026Q2 --as-of 2026-08-11 --format markdown
```

DESIGN (BD-345): cited mode checks explicit equalities against canonical Claims from one hash-verified source
snapshot. Link the printed number and unit to its exact Claim ID, and state the subject, reporting period,
ownership basis and metric. For example, using the registered North Mara source Claim:

```markdown
North Mara Q2 2026 attributable AISC per ounce sold is [$2,577/oz](fmine:clm_f6e6c9b2ea703557f2a3b2f49b22b1aa).
```

The checker uses exact rounding intervals. It distinguishes value, period and basis mismatches, excessive
rounding, missing or ambiguous citations, and superseded Claims. It accepts only complete supported equality
predicates; negations, comparisons and other prose remain `unchecked`. A matching number cannot compensate for
a wrong site, period, metric or basis. `verified` means agreement with the cited source assertion, not that the
issuer assertion is true or that disclosure is permitted. `--through` selects registered source vintages.

Ordinary Markdown line wraps within a paragraph preserve the statement and the cited number's original
byte span. Use a blank line or a Markdown hard break to separate statements that have no terminal punctuation.
A line continues the statement where CommonMark continues the paragraph, in a list item or block quote too, so a
wrapped line that begins `2025.` stays in its sentence. Headings, table rows, fenced sections and each new list
item or block quote keep their line boundaries.

DESIGN (BD-345.S4): `--as-of YYYY-MM-DD` adds an independent public-record assessment for each supported
equality. It reports the earliest matching dated registered assertion, its exact Claim, locator, file hash,
publication date and the date's stated basis. Other-basis matches, contradictory values, unsupported precision,
post-cut publications, undated sources and inadmissible evidence remain explicit. Competing attributable
shares cannot become an unambiguous disclosure merely because one amount matches. The equality verdict stays
visible beside this assessment; this does not authorize disclosure or establish legal compliance.

Workbook `[[source]]` rows may declare `published_at` and `published_at_basis` together, with a cited
`FACT: ` or `INFERENCE: ` basis. An omitted date stays unknown: the reporting quarter and retrieval date
cannot manufacture a publication date. Correcting these metadata changes the public-record report digest
without changing the workbook's numerical Claim.

The same assessment can derive additive quarters from dated cumulative disclosures: **Q2 = H1 − Q1**,
**Q3 = nine months − H1**, and **Q4 = full year − nine months**. Supported quantities are gold production
and sales in `koz`, copper production in `kt`, and copper sales in `Mlb`. Copper sales also accept the
explicit draft units `million pounds` and `million lb`, preserving printed precision in millions of
pounds. Bare pounds, tonnes and gold-ounce bases cannot stand in for that unit. For example, an uncited draft line
`Example Mine Q4 2030 100% basis gold production is 100 koz.` can be checked with:

```bash
cargo run -p fmine-cli -- lint draft.md --issuer <registered-issuer> --as-of 2031-03-01 --discover
```

Every required input must have a registered publication date at or before the cut and the same explicit
ownership and perimeter basis. The calculation uses displayed rounding intervals: subtracting `200.0`
and `100.0` gives the exact enclosure `[99.9, 100.1]`, so a draft claiming `100.0` has more precision than
those inputs establish. All competing source pairs, their Claims, hashes and publication evidence remain
in JSON and Markdown. Future and undated disclosures cannot fill a missing input; dashes cannot become zero.
Rates such as AISC, grades and recovery are not subtracted. A successful `derivable` result retains the
separate direct-publication assessment and warns that the derived figure may itself be new information.
It is arithmetic over issuer assertions, not permission to disclose them.

Complete quarter sets can also establish **H1 = Q1 + Q2**, **9M = Q1 + Q2 + Q3**, and
**FY = Q1 + Q2 + Q3 + Q4** for those
same additive quantities. For example, `Example Mine H1 2030 100% basis gold production is 300 koz.`
can be supported by dated Q1 and Q2 disclosures of `100.0` and `200.0`: their exact sum enclosure is
`[299.9, 300.1]`. A draft stating `300.0` would claim more precision than those inputs establish.
The `quarter_sum` report preserves the interpreted input Claims, canonical derived Claim and complete
source ancestry. Every quarter must be present on the same subject, metric, ownership and scope basis;
competing eligible vintages stay ambiguous. Missing or undated quarters cannot become zero, and a
supporting sum cannot conceal a directly disclosed contradiction. Rates remain outside these arithmetic rules.

DESIGN (BD-345.S4): explicit **attributable production and sales** can also be checked against a full-mine
amount and its printed ownership share. For example, a full-mine amount of `100 koz`, printed to the nearest
koz, and a 60% share imply `[59.7, 60.3] koz`. This supports a draft stating `60 koz`; it does not establish
the extra precision in `60.0 koz`. The `ownership_scaling` result retains the amount Claim, every admitted
share Claim, the exact derived Claim and the dated source evidence. Ownership must be printed for the same
site, period and perimeter in the exact source vintage supplying the full-mine amount. Conflicting shares
and competing amount vintages remain ambiguous; future, undated, missing or registry-corrected share evidence
cannot authorize the conversion. Direct disclosed matches and contradictions keep priority. This is a
two-way arithmetic check for gold and copper production/sales: an explicit full-mine draft can also be
checked by dividing an attributable amount by the same-source positive ownership share. Unit costs are
not ownership-scaled, and neither direction creates a new issuer disclosure.

DESIGN (BD-345.S4): gold **AISC and explicitly by-product total cash cost per sold ounce** can be derived
from the same dated source table's cost numerator in US$ millions and attributable ounces sold in thousands:
`1000 * cost / sold`. Integer and decimal disclosures use their own displayed precision: each operand's
rounding interval extends by half its printed step. The entire sold-ounce interval must be positive.
The original printed and registered ownership evidence
stays attached; the declared identity interpretation never invents a printed ownership share.

For synthetic disclosed values of US$150M and 100 thousand ounces, the exact rate enclosure is
`[299000/201, 301000/199] USD/oz`. The draft sentence
`Example Mine Q1 2030 attributable AISC per ounce sold is $1.5k/oz.` is coarse enough for that enclosure;
`$1,500/oz` claims more precision than those inputs establish. The `cost_rate` section retains the formula,
identity basis, exact derived Claim and both original source Claims. The derived Claim retains their
issuer-assertion evidence class. Stored workbook values remain visible, while displayed values determine
the rounding bounds. Signed costs stay signed; zero, negative, missing or nonnumeric sales cannot provide
a denominator. Competing operands remain ambiguous, and direct disclosed matches or contradictions retain
priority. Co-product TCC and produced-ounce denominators require their own explicit constructions and
are outside this rule.

Copper **AISC, C1 cash cost and cost of sales per pound sold** use the separate `N/Q` identity when the same dated table
explicitly supplies a cost numerator in US$ millions and sales in millions of pounds. Both operands must
carry the same explicit ownership basis. Decimal costs and sales retain their independently printed
rounding intervals, so a coarse disclosure cannot establish extra precision in a draft. The result names
`USD/lb`, its copper identity and both source Claims; gold's thousand-ounce scale is never applied to it.
Missing dollar numerators, sales in tonnes, unprinted ownership or competing source assertions remain
unavailable, refused or ambiguous. This support does not assert that a particular issuer publishes all
required numerator rows.

For example, the supported draft equality
`Example Mine Q1 2030 attributable cost of sales per pound sold is $3.00/lb.`
can be checked against the same column's printed `Costs ($ millions): Cost of sales` and
`Sales (millions of pounds)` rows. Printed values of `300.00` and `100.00` imply the exact enclosure
`[59999/20001, 60001/19999] USD/lb`, which supports the draft's cent precision. The output identifies
the `cos_per_lb` family and retains both source locators, hashes and original printed values.
DESIGN: gold reconciliation-table cost of sales uses its own explicit ownership bridge. For an original
site-quarter, a nonzero operating noncontrolling-interest line selects the share confirmed by the
same-release ownership label and cost-of-sales formula footnote. The derived rate is `1000 * share * N / Q`.
An explicitly zero operating NCI line keeps the numerator unchanged; sustaining NCI does not select or
change the factor. The calculation retains the unmodified cost and sold-ounce Claims, an interpreted
numerator Claim, and the title, units, share and footnote witnesses with their publication dates and hashes.
When scaling requires a formula footnote, the complete supported affirmative statement must be present.
Case and whitespace variations are normalized; recognized same-rate denials, ownership exceptions,
unsupported formula qualifications and competing notes refuse with their source locators. This bounded
interpretation does not infer a formula from unrestricted prose or cross-cell references.

For synthetic displayed values of US$100M, a confirmed 60% share and 100 thousand attributable ounces sold,
the exact enclosure is `[39800/67, 120600/199] USD/oz`, approximately $594.03–$606.03 per ounce. Those inputs
support a suitably coarse `$0.6k/oz` assertion, while a `$600/oz` assertion needs more precision. Missing or
ambiguous ownership evidence, mixed regional ownership and comparative-period share assumptions refuse.
This is arithmetic over cited public assertions; it grants no disclosure permission or calibration claim.

Nine-month cumulative disclosures can also be checked directly in cited or discovery mode. The grammar
recognizes `9M 2030`, `20309M`, and `nine months of 2030`, keeping them distinct from Q3, H1, and FY.
An undated `9M` remains a numeric nine-million amount. Every derived nine-month total requires all three
dated, compatible quarter assertions; a missing quarter or competing eligible vintage remains explicit.

DESIGN (BD-345.S3): `--discover` also searches for source Claims when a supported equality has no Claim link.
The subject, metric, reporting period, ownership basis and unit must still be stated explicitly. A unique
candidate goes through the same value, rounding and staleness checks as a cited Claim. Multiple matching
Claims remain ambiguous, with their source evidence retained; the draft's amount never selects a preferred
vintage. Existing links keep their cited-mode checks. This bounded grammar does not interpret arbitrary prose.

Discovery supports AISC, gold TCC, copper C1, gold/copper production, processed/head grade and whole-site recovery.
Copper C1 requires an explicit per-pound-sold denominator and `US$/lb` or `$/lb`; it does not inherit gold
TCC's by-product convention. Copper production requires `kt` and an explicit copper metric. Historical site
production in millions of pounds stays unchecked; no unit conversion is inferred. Grade uses
explicit `g/t` (or `grams per tonne`) or percent units; recovery uses percent. For example, an invented draft
`Site A Q1 2030 ownership basis unprinted recovery is 91.5%.` checks the source's displayed percentage-point
interval, including when the workbook stores `0.915` with a percent format. It never compares `91.5%` with a raw
fraction as though they were the same unit. Bare/mined grade and circuit recovery remain outside the workbook
grammar. Independently labelled general-prose accuracy remains unmeasured.

#### Check a named reserve-replacement percentage

DESIGN (bounded BD-345.S3/BD-063): reserve-replacement equalities use the authenticated annual selectors
from the standalone reserve report. Select the bindings and a publication date explicitly:

```bash
fmine lint draft.md --issuer barrick --as-of 2026-11-01 \
  --reserve-bindings registries/reserve_replacement/barrick.toml --discover --format markdown
```

Each supported standalone line states company scope, attributable gold or GEO, the complete year window,
exclusion of acquisitions and divestments, and the backtick-quoted reserve definition. GEO also names its
deck definition with `using`. For example, these statements use **invented** fixture definitions and values:

```text
Company attributable gold reserve replacement for 2030-2032 excluding acquisitions and divestments under `replacement.gold@fixture` is 200%.
Company attributable GEO reserve replacement for 2030-2032 excluding acquisitions and divestments under `replacement.geo@fixture` using `geo.deck@fixture` is 450%.
```

Cited mode uses `[200%](fmine:clm_...)`, with the exact cumulative Claim ID from `reserve replacement`.
Discovery retains every matching bound series and refusal; equal amounts never select a preferred source.
The entire exact source-rounding enclosure must fit the draft's printed half-step interval for `verified`.
Disjoint intervals give `value_mismatch`; overlap without containment gives `rounding_not_established`.
Approximate language and missing basis qualifiers stay unchecked.

The separate `reserve_replacement` result retains the full source report, annual decks, canonical Claims,
reader roles, hashes and publication cut. Missing or altered optional reserve evidence stays visible while
the workbook findings remain available. This checks arithmetic and declared precision; it supplies no
reserve classification or disclosure permission. The actual PDF bytes and agreeing local readings remain
required, and authentic issuer coverage is still an open gate.

The command reads the draft locally, writes no files, and emits number spans and verdicts rather than whole
sentences. JSON includes the draft and Claim-population digests and the source snapshot root. Findings are data:
a completed lint exits zero even when it finds mismatches. Missing or altered registered source files refuse.
Use `--synthetic` with Claims emitted by the built-in synthetic assurance run for an invented demonstration.
Relative draft paths are resolved against `--workspace`, which defaults to the current workspace.

With `--as-of`, explicitly marked forward statements also receive a separate `forward_guidance`
assessment. For example, these invented lines use the supported grammar:

```text
Example Mine FY2030 100% basis gold production forecast is 125 koz.
Copper Mine FY2030 100% basis AISC guidance is $3.40 - 3.75/lb per pound sold.
```

The comparison uses the latest agreed, registered guidance published by the date, retaining its page,
hash, ownership basis and canonical source Claims. Conflicting latest statements and incomplete readers
stay unresolved. Point and range endpoints are compared exactly; this does not verify a forecast or
permit disclosure. Document-only registries work, and an optional guidance failure is reported alongside
the historical numerical check.

### Compare issuer guidance with reported annual outcomes

```bash
cargo run -p fmine-cli -- track-record --issuer barrick --through 2026Q2
cargo run -p fmine-cli -- track-record --issuer barrick --site north-mara --format markdown
cargo run -p fmine-cli -- track-record --issuer barrick --site north-mara --price-subject barrick --format markdown
cargo run -p fmine-cli -- track-record --synthetic
```

DESIGN (BD-341): this retrospective report binds agreed, page-cited guidance to canonical annual source
Claims. It verifies registered document and workbook hashes, matches the site, fiscal year, unit and ownership
basis, and uses the original annual release when that release is registered. Later appearances remain visible
without replacing the selected outcome. When only a comparative publication is available, its results are
labelled and summarized separately. `--through` selects workbook releases; it is not an information-availability
cut or evidence that a forecast was registered before an outcome.

Every guidance document remains a separate vintage. Missing annual cells, withheld periods, divestments and
incompatible bases remain unresolved members. The report shows exact normalized deviations for ranges,
rounding-boundary ambiguity, hit and miss counts, and whole-cohort completion bounds. Its separate binomial
reference interval assumes independent, identically distributed hits; it does not estimate common year effects,
effective sample size, a bias confidence interval or forecasting skill. Guidance ranges receive no invented
probability level, and the report does not rank sites.

Retrospective scores and site-history summaries also carry canonical Claim IDs, source parents, evidence and
knowledge state. The JSON includes the original guidance statement, its interpreted target, the interpreted
outcome, each score and each summary as Claims, while preserving the existing numeric fields and row-level
`claims` object. Claims expose exact value tags, canonical body bytes and citations; interpreted outcomes point
to their original workbook Claims. Correcting a guidance publication date changes its evidence identity even
when the arithmetic is unchanged. Markdown shows the Claim links, included years and exact rational binomial
bounds; unresolved years remain in the denominator. Hypothetical arithmetic on an explicit Unknown/Assumed
number preserves that state. Other Claim admission failures retain their typed refusal.

The public command requires `registries/transcriptions/<issuer>.toml` with agreed readings from registered
documents. These transcriptions and source documents remain outside git. Quantity keys follow
`guidance_<site>_<metric>`, with site hyphens written as underscores; supported metrics are `production_koz`,
`production_kt`, `aisc_usd_per_oz`, `aisc_usd_per_lb`, `tcc_usd_per_oz`, `c1_usd_per_lb` and the three
capital-expenditure scopes below.
Production basis is `100%` or `attributable:n/d`. Cost basis also declares its definition, for example
`attributable:4/5;aisc=issuer-reported-per-sold-oz`; the analogous per-sold-lb, `tcc` and `c1` definitions are
explicit. Registered runs require complete two-reader agreement across the selected guidance namespace.
The retrospective command also refuses unsupported guidance quantities; the dated comparison modes retain
them as diagnostics. The pure source-binding API can retain pending guidance readings alongside admitted rows.
Missing or changed source bytes refuse. The synthetic command is an invented known-answer demonstration
through the same binding and scoring code.

Gold and copper site capital guidance uses `usd_m`, explicit ownership and one of these reported-line definitions:

| Metric | Required suffix on the ownership basis | Annual source row |
|---|---|---|
| `capex_usd_m` | `;capex=issuer-reported-total` | Total capital expenditures |
| `capex_sustaining_usd_m` | `;capex=issuer-reported-minesite-sustaining` | Minesite sustaining |
| `capex_projects_usd_m` | `;capex=issuer-reported-projects` | Projects |

For example, `attributable:3/4;capex=issuer-reported-total` compares total capital expenditure on the
same reported ownership basis. Ordinary, `--as-of` and `--cohort-as-of` reports all support these scopes.
They select the printed annual row directly and retain its sign, rounding interval, source hash and Claim
ancestry. A missing original total stays unresolved even when its components or a later comparative exist.
The three scopes remain separate; there is no inferred cash/accrual or lease-treatment bridge, currency
conversion, ownership conversion or royalty-price adjustment.

#### Restrict original-outcome cohorts to an evidence date

```bash
cargo run -p fmine-cli -- track-record --issuer barrick --cohort-as-of 2026-10-31 --site north-mara
cargo run -p fmine-cli -- track-record --issuer barrick --cohort-as-of 2026-10-31 --through 2026Q2 --format markdown
cargo run -p fmine-cli -- track-record --synthetic --cohort-as-of 2032-12-31 --format markdown
```

The optional `--cohort-as-of` selects a dated projection through the same checked source binder. It uses registered
document publication dates and each workbook's cited publication date. A workbook without a publication date
uses the strict upper end of its registered retrieval interval as a fallback availability bound. Later
workbooks are excluded before their files are opened, and unrelated AISC workbooks do not block Mine Stats
outcomes. A cut with no eligible outcome workbook still retains the guidance cohort and its unresolved members.
The report identifies the selected sources' availability evidence; a wholly unavailable workbook population
has no invented availability date. The retrospective command above does not claim an information-availability
date. Neither mode proves that today's registry existed at the historical cut, authenticates an external
timestamp or registers a forecast. Units, ownership bases, canonical Claim identities and metric definitions
are checked in both. An unprinted ownership basis is never inferred to mean full ownership.

Dated summaries group sites by metric, annual period, canonical basis and guidance publication date. They retain every admitted
member, including missing original outcomes. Later comparative appearances have separate scores and never fill
the original cohort. Revisions remain separate; an unchanged range on a changed ownership basis is a revision.
The retrospective view retains its per-site history summaries across years and separate comparative populations.
The separate `--as-of` mode selects the earliest registered guidance and compares first-published and latest
outcomes at its evidence cut. `--cohort-as-of` preserves each guidance publication as its own cohort; the two
date selectors cannot be combined.

For a guidance range `[L, U]`, the exact normalized position is `(outcome - midpoint) / half_width`.
The dated synthetic example has three sites with `[100, 120]` guidance: an original outcome of `125` gives exactly
`3/2`; another sits on a rounding boundary, and the third lacks an original outcome. Missing members remain in
whole-cohort completion bounds. Rounding-aware bounds additionally preserve boundary ambiguity. Point guidance
has no normalized range position. Exact rational IID reference bounds are retained alongside display projections;
they do not estimate dependence, effective sample size, bias confidence intervals or forecasting skill.

For a separate comparison that treats a declared year or site as the independent sampling unit, use:

```bash
cargo run -p fmine-cli -- track-record clusters --issuer barrick --as-of 2026-11-16 --axis year
cargo run -p fmine-cli -- track-record clusters --synthetic --axis site --format markdown
```

This opt-in projection retains the complete dated report, original and latest outcome populations, both
year/site partitions, exact rounding bounds, and missing-member completion bounds. It estimates the
**equally weighted mean of cluster means**, so a larger cluster does not silently receive greater weight.
With at least 20 complete, varying clusters it also reports a nominal 90% block-bootstrap interval using
1,999 keyed Philox resamples. Sparse, incomplete or degenerate populations retain descriptive results and
an explicit reason why sampling inference is unavailable. The included small synthetic example deliberately
shows that unavailable state.

The selected axis is an assumption: year clustering does not handle persistent site shocks, and site
clustering does not handle common year shocks. Neither is a two-way robust or empirically calibrated result.
Independent, year-dominant and site-dominant synthetic controls exercise that distinction; their 200-panel
coverage checks use 399 resamples per panel and do not establish real issuer coverage or the full BD-341 gate.
Ordinary `track-record` output keeps its existing schema and meaning.

For guidance observations that share both site and year effects, select the crossed mode explicitly:

```bash
cargo run -p fmine-cli -- track-record clusters --issuer barrick --as-of 2026-11-16 --axis crossed
```

DESIGN (BD-341.S4): this mode uses the [pigeonhole bootstrap of Owen (2007)](https://arxiv.org/pdf/0712.1111),
resampling years and sites independently and weighting each cell by both multiplicities. Its estimand is
the equally weighted mean of declared site-year cells. The separate v2 report retains the original
source report, both outcome vintages, source-rounding bounds and the number of unrepresented intersections.
Sampling intervals require a complete rectangular panel, resolved observations, varying values and at
least 20 sites **and** 20 years; normalized bias additionally requires range guidance in every cell.
The current short public history therefore remains descriptive. No missing cell is filled or silently removed.

These nominal 90% percentile intervals are approximate and may be conservative when cell-specific noise
dominates. The admission threshold does not establish coverage, and the method does not model serial
year dependence or trends. It does not confer calibration or establish forecasting skill.

For a registered history with uneven site/year coverage, select the observed-cell policy explicitly:

```bash
cargo run -p fmine-cli -- track-record clusters --issuer barrick --as-of 2026-11-16 --axis crossed-observed
```

DESIGN (BD-341.S4): the v3 report uses the equally weighted mean of the **declared observed cells**.
Years and sites are resampled independently, and each replicate is divided by the actual total
weight on those cells. Absent intersections receive no invented values. A declared member with a
missing or ambiguous outcome still blocks sampling inference; it is never treated as structural
absence. Reports retain both outcome vintages and show the declared/absent support and, separately
for hit rate and normalized bias, the attempted and zero-weight resample counts. If any fixed
replicate has zero weight, its sampling interval is unavailable; no replicate is dropped or redrawn.
A null count means an admission rule prevented resampling.

This mode retains the minimum of 20 distinct years **and** 20 distinct sites, complete outcomes
for every declared cell, variation, and range guidance throughout for normalized bias. Short
public histories therefore remain descriptive. Its nominal intervals are conditional and approximate;
they do not establish missing-at-random sampling, effective sample size, calibration or forecasting
skill. The existing `year`, `site` and complete-panel `crossed` modes keep their report identities.

Inclusive one-sided guidance is also accepted from agreed printed tokens: `<= 120`, `≤120`,
`at most 120`, `>= 120`, `≥120` and `at least 120`. Hit and miss counts include these targets, with
exact inclusive-boundary and printed-rounding ambiguity checks. They have no midpoint, normalized deviation,
opposite endpoint or implied probability. Finite-interval forecast baselines still require a point or a
two-ended range; strict `<`/`>` and approximate wording refuse. Negative production thresholds refuse,
while signed cost thresholds remain valid. The original token and its direction must agree between readers.

Historical guidance transcriptions and the full M0/BD-341 data, dependence and coverage gates remain open.
This cohort mode keeps unconditional scores; the paired sensitivities below require their own cited price
and royalty evidence. JSON is the default (`--json` also selects it); Markdown includes comparisons and citations.

Track-record source loading selects guidance, price-assumption and realized-price inputs before checking document
bytes and reader agreement. Adding incomplete or unusable optional
technical readings does not invalidate these reports. Unsupported guidance keys and every reader at a
selected locator remain in scope; the complete registry still needs valid syntax and registered identities.

For AISC, the report can show a cited price sensitivity beside the unconditional score:
`p = royalty * (1 - assumed_price / realized_price)`. It requires every declared original quarter from
2024Q1 through 2026Q2, shortened by `--through` or the last completed quarter at `--as-of`, to admit a common
royalty/price coefficient.
The scored year's ratio must also be compatible. Missing quarters, incompatible evidence and a missing stated
price assumption leave the result unsplit with an explicit reason. TCC and C1 are never adjusted.

Two-reader price entries use quantity keys
`aisc_price_assumption_<site>_<yyyyfy>_<unit>` and
`realized_price_<subject>_<yyyyfy|yyyyqn>_<unit>`, with underscore-separated site/subject names,
lowercase period in the key, `usd_per_oz` or `usd_per_lb`, and the matching uppercase `YYYYFY` or `YYYYQn`
in the entry's `period` field. The price assumption must cite the same document as its guidance row.
An explicitly shared assumption uses `aisc_price_assumption_all_sites_<yyyyfy>_<unit>` and retains its
single physical citation. Exactly one site-specific or shared assumption may apply; overlapping entries
leave the sensitivity unsplit with both citations.
Realized-price documents must be published at or after the claimed quarter or year ends.
Prices retain their stated commodity-price basis; royalties retain their canonical site ownership basis.
Site prices are used by default. `--price-subject barrick` explicitly selects that company's price series as
a proxy and labels it in the result; no company fallback is inferred. JSON and Markdown include the paired
scores, exact rounding bounds, source cells/pages and hashes. This is a descriptive sensitivity with no causal
or controllability conclusion.
Incomplete optional price transcriptions leave the unconditional track record available. The price result
stays unsplit and names pending or conflicting locators, reader roles, quantity identities and checked
document hashes. Guidance must still have complete two-reader agreement, including when readers disagree
about whether a row is guidance. Missing or altered selected guidance/price document bytes retain their
existing refusals. Unrelated technical sources do not block either track-record mode.
The explicit `--as-of` report also supports price sensitivity. It bounds both the price documents and
completed quarterly history by the requested evidence cut, and assesses first-published and latest registered
outcomes separately.
`--cohort-as-of` keeps unconditional scores and cannot be combined with `--price-subject`.

### Compare a complete public peer set

DESIGN (BD-355): `compare` checks annual gold or copper production and costs using each issuer's own
registered financial filing, an agreed two-reader transcription, authenticated document bytes and publication
evidence available by the chosen cut:

```bash
cargo run -p fmine-cli -- compare --metric aisc \
  --issuers ISSUER_A,ISSUER_B,ISSUER_C --period 2025FY --as-of 2026-06-30 \
  --bindings peer-bindings.toml --claim-issuer ISSUER_A --claim lowest --format markdown
```

Replace the issuer placeholders with registered issuer keys. A bindings file selects sources only:

```toml
schema = "fmine.peer-comparison.bindings.v1"

[[issuer]]
issuer = "registered_issuer_key"
document = "registered-annual-filing.pdf"
quantity = "agreed-company-aisc"
```

Include exactly one row per declared issuer. The agreed transcription basis must explicitly identify
the metric, company scope, full or attributable ownership, operations, metal, denominator and a definition
locator in that same document. Costs additionally require matching allocation, credit location,
inventory, G&A, sustaining leases, minesite exploration, reclamation, stripping and accounting treatment.
Copper C1 and AISC also require explicit matching `royalties=included|excluded` treatment. Existing gold
bindings retain their original fields. `robot-docs` lists the exact supported basis fields. The binding cannot supply values, replace a
definition or transfer one issuer's reconciliation to another.

The report retains all source Claims and shows ascending and descending competition-rank ranges over
the exact printed rounding intervals. Equal values share rank; overlapping intervals can leave a rank
indeterminate. `lowest:N` and `highest:N` mean competition rank at most N, including ties. A comparative
claim is supported only if it holds throughout the admitted intervals, unsupported if it cannot hold,
and otherwise indeterminate. Missing or incompatible peers refuse the entire comparison and keep the
full requested issuer list visible. The same workflow supports these explicit metric definitions:

| `--metric` | Unit | Metal and denominator |
|---|---|---|
| `aisc` | USD/oz | Gold, explicitly sold or produced |
| `gold-tcc` | USD/oz | Gold, explicitly sold or produced; total cash costs |
| `gold-production` | koz | Gold produced |
| `copper-c1` | USD/lb | Copper, explicitly sold or produced |
| `copper-aisc` | USD/lb | Copper, explicitly sold or produced |
| `copper-production` | kt | Copper produced |

Gold and copper costs may be zero or negative. Production has a nonnegative domain. Each source must declare
the denominator, and all peers must agree on the unit and basis. Gold TCC and copper C1/AISC also require
explicit matching `royalties=included|excluded` treatment; existing gold AISC bindings retain their original
fields. No industry coverage, probability, proprietary quartile or
automatically interpreted prose claim is inferred. The current controls use explicitly invented filings;
real peer filing reproduction remains a separate source-data gate.

### Mirror two reporters' gold, copper and capital expenditure

```bash
cargo run -p fmine-cli -- mirror --synthetic
cargo run -p fmine-cli -- mirror --synthetic --format markdown
cargo run -p fmine-cli -- mirror --synthetic --metric copper-production --format markdown
cargo run -p fmine-cli -- mirror --synthetic --metric copper-sold --json
cargo run -p fmine-cli -- mirror --synthetic --metric capex --format markdown
```

DESIGN (BD-346): the mirror checks whether two reporters' printed gold or copper quantities admit a common 100%
quantity under their independently cited ownership and complete dated operating perimeter. The synthetic
demo uses invented evidence. To use registered filings, explicitly select both issuers and documents;
the following names are placeholders for your local registries:

```bash
cargo run -p fmine-cli -- mirror --asset example-jv --period 2025 --as-of 2026-02-01 \
  --left-issuer issuer_a --left-document Left.pdf \
  --right-issuer issuer_b --right-document Right.pdf --metric production --format markdown
```

`--metric production` is the default; `--metric sold` checks ounces sold separately. Periods are calendar
years (`2025` or `2025FY`), quarters (`2025Q1` through `2025Q4`) or halves (`2025H1`, `2025H2`).
`--metric copper-production` and `--metric copper-sold` select copper in kilotonnes (`kt`). Copper outputs
carry `interval_kt` throughout, including the common quantity, while gold retains `interval_koz` and its
existing Claim identities. The command requires exact selected units; pounds and gold ounces cannot
substitute for copper tonnes. Both copper selectors also work with `--synthetic`.
Capital selections are `capex-sustaining`, `capex-project`, `capex-total`, or `capex` for all three scopes
and their joint footing check. `--synthetic` is exclusive with source selectors; the capex demo accepts
`--synthetic --metric capex`. JSON is the default; `--workspace` selects the local root.

Each issuer uses the existing `registries/sources/<issuer>.toml` and ignored
`registries/transcriptions/<issuer>.toml`. A sources registry can contain only validated `[[document]]`
rows plus its required metadata and `[[subject]]`; no dummy workbook is needed. Select a document of kind
`mda`, `aif` or `partner_filing`, with a cited `FACT: ` publication-date basis. Its `published_at` must be
on or after the requested period ends and on or before `--as-of`. The run verifies the selected bytes and
every reader at each selected locator, including readers who used a different quantity key. Missing,
altered, pending or conflicting selected evidence refuses. Unselected documents do not supply fallback data.

Transcription keys include the asset with hyphens replaced by underscores and a lowercase period. For
`example-jv`, FY2025 production uses:

| Quantity key | Unit | Basis prefix |
| --- | --- | --- |
| `mirror_example_jv_2025fy_gold_produced_100_koz` | `koz` | `100%` |
| `mirror_example_jv_2025fy_gold_produced_attr_koz` | `koz` | `attributable` |
| `mirror_example_jv_2025fy_ownership_percent` | `percent` | `equity` |

For sales, replace `gold_produced` with `gold_sold`; the ownership key stays the same. Every entry's
`period` is the corresponding uppercase `2025FY`, `2025Q1` or `2025H1` form. At least one full-mine or
attributable quantity is required from each issuer, and both assertions participate when supplied.
Attributable quantities require the separate ownership row at its own page/table/row/column. Its printed
point is an exact stated percent, converted rationally to a share; a range or missing share is not inferred
from the other partner. Two reporters need not own the entire venture.

For copper, use `copper_produced_100_kt` and `copper_produced_attr_kt` after the same asset/period prefix;
sales use `copper_sold_100_kt` and `copper_sold_attr_kt`. Their transcription unit is exactly `kt`, and
the separate `ownership_percent` row and dated operating-perimeter evidence use the same grammar.
For example, independently reported attributable quantities of `60.00 kt` at 60% and `40.00 kt` at 40%
can be checked against one full-mine quantity without assuming that the reporters use the same precision.
The comparison preserves each printed rounding interval and selects no corrected source value.

Each row's basis appends the following exact fields. This is an **invented grammar example**, not an
assertion about any mine:

```toml
basis = "attributable;perimeter=group;members=mine-a+mine-b;valid=2025-01-01/2025-12-31;scope_page=2;scope_table=Scope;scope_row=Operations;scope_col=2025"
```

Use `100%` or `equity` instead of `attributable` for the other roles. `members` is the complete operation
list, with distinct slug names separated by `+`. The inclusive `valid` dates must cover the whole reporting
period. The scope fields cite the page and labels in the same selected document that establish that
perimeter; both readers must agree on this context. An ownership row must match its attributable row's
dated perimeter. The reporters must name the same perimeter and complete member set; broader and narrower
sets are not silently intersected. A change of reporting region alone establishes no change in operations.

Printed quantities retain exact closed half-last-place rounding bounds. Dividing attributable intervals by
the cited shares produces the full-mine comparison. A common interval carries a checked witness; a conflict
carries a checked exclusion certificate and checked inclusion-minimal source sets, without claiming that
the set list is exhaustive. Indeterminate attribution remains explicit. Printed zero keeps its original
rounding interval, while the common physical quantity is constrained to be nonnegative. JSON and Markdown
retain both reporters, tokens, ownership and scope citations, source hashes and publication-date bases.
All authority flags remain false, with no issuance anchor or authority certificate. Agreement does not
establish physical truth, select a correct reporter or authorize disclosure.

**Capital expenditure (BD-346.S4).** Use the same explicit source selection with `--metric capex` to
check sustaining, project and total capital together. The three single-scope selections work when only
that line is available. Capital amounts use `USD_m`; no currency conversion is inferred. For example:

| Quantity key | Unit | Basis prefix |
| --- | --- | --- |
| `mirror_example_jv_2025fy_capex_sustaining_100_usd_m` | `USD_m` | `100%` |
| `mirror_example_jv_2025fy_capex_sustaining_attr_usd_m` | `USD_m` | `attributable` |
| `mirror_example_jv_2025fy_capex_project_attr_usd_m` | `USD_m` | `attributable` |
| `mirror_example_jv_2025fy_capex_total_attr_usd_m` | `USD_m` | `attributable` |

All scopes accept both `_100_usd_m` and `_attr_usd_m`. The separate ownership row uses the same key and
grammar as the gold mirror. Each capital amount appends explicit timing and lease treatment plus the
same-document page and labels supporting that definition. This remains an invented grammar example:

```toml
basis = "attributable;perimeter=group;members=mine-a+mine-b;valid=2025-01-01/2025-12-31;scope_page=2;scope_table=Scope;scope_row=Operations;scope_col=2025;timing=cash;leases=excluded;definition_page=2;definition_table=Capital policy;definition_row=Cash capital excluding leases;definition_col=2025"
```

Timing must be `cash` or `accrual`; leases must be `included` or `excluded`. Missing or unstated bases,
uncited definitions, and unequal bases refuse with the missing parameter identified. No cash/accrual,
lease, purchase-accounting or asset-to-asset adjustment is manufactured. Signed capital corrections retain
their sign and source rounding; they do not inherit gold's nonnegative physical constraint.

The all-capex result keeps `scope_checks` and `joint` separate. Scope checks compare each printed amount's
own half-last-place interval. The declared joint **component-sum** check requires displayed
`total = sustaining + project` on each complete reporting basis, then derives the total's interval from
those components while checking all ownership identities together. An individually plausible set of
capital lines can therefore have a conflicting joint footing. A missing complete triple leaves the joint
assessment explicitly unavailable. JSON retains each exact witness or exclusion certificate and the
definition citations; Markdown explains both constructions. Arithmetic conflicts are findings with exit
zero; unusable sources or incompatible bases retain their nonzero refusal exits.

Real partner-filing coverage for NGM, Pueblo Viejo and Kibali remains open, including independently read
ownership, capital definitions and dated perimeter evidence. The unresolved NGM vend-in dates and shares
are not supplied by defaults. The current capex adapter reads agreed registered document transcriptions;
automatic workbook-to-partner pairing, general cost/accounting bridges and full BD-346 acceptance remain open.

#### Compare dollar costs with cited definition bridges

DESIGN (BD-346.S5): `--metric cash-costs`, `--metric aisc` and `--metric cost-of-sales` compare extensive
USD-million totals from the two selected filings. Use the same document selectors and evidence cut:

```bash
cargo run -p fmine-cli -- mirror --asset example-jv --period 2025 --as-of 2026-02-01 \
  --left-issuer issuer_a --left-document Left.pdf \
  --right-issuer issuer_b --right-document Right.pdf --metric aisc --format markdown
```

The source keys are `mirror_example_jv_2025fy_aisc_attr_usd_m` or `_aisc_100_usd_m`; substitute
`cash_costs` or `cost_of_sales` for `aisc`. Each reporter supplies exactly one original cost total;
competing full and attributable assertions refuse. Entries use `unit = "USD_m"`, `period = "2025FY"`
and the ordinary two-reader document transcription schema. Attributable amounts require the existing
separate equity-percent row on the same complete dated perimeter. That equity row keeps its original
physical-context grammar, without cost-definition fields.

Every cost total and adjustment appends the following explicit definition fields and its own document's
definition-page locator to the perimeter grammar above:

| Field | Supported values |
| --- | --- |
| `metal` | `gold`, `copper`, `silver`, `tin` |
| `denominator` | `sold`, `produced` |
| `allocation` | `by_product`, `co_product` |
| `credits` | `separate_line`, `inside_selling_costs`, `excluded` |
| `inventory`, `ga` | `included`, `excluded` |
| `reclamation` | `operating_only`, `all_sites`, `excluded` |
| `accounting` | `as_reported`, `historical_cost`, `purchase_price_allocation` |

For example, this invented original AISC reading has a complete interpretation; the document, locator,
token and independent reader entries still come from the surrounding transcription record:

```toml
quantity = "mirror_example_jv_2025fy_aisc_attr_usd_m"
unit = "USD_m"
period = "2025FY"
basis = "attributable;perimeter=group;members=mine-a+mine-b;valid=2025-01-01/2025-12-31;scope_page=2;scope_table=Scope;scope_row=Operations;scope_col=2025;metal=gold;denominator=sold;allocation=by_product;credits=separate_line;inventory=included;ga=included;reclamation=operating_only;accounting=as_reported;definition_page=2;definition_table=Cost policy;definition_row=Cost definition;definition_col=2025"
```

An adjustment uses, for example, `mirror_example_jv_2025fy_aisc_ga_adjustment_attr_usd_m`, repeats that
reporter's **original** definition and ownership basis, and appends `;target=included`. Its printed signed
amount is added to the original total. Every applied field needs a cited adjustment in **both** reporters'
own filings, including a printed zero where applicable; an absent row never becomes zero. Only `credits`,
`inventory`, `ga`, `reclamation` and `accounting` admit dollar adjustments. Accounting adjustments are
restricted to cost of sales; AISC and cash-cost accounting adjustments refuse. Primary-metal, denominator or allocation
differences cannot be bridged with a dollar row.

The exact calculation retains each token's half-last-place interval, adds the signed layers, divides by
the cited share, and intersects the resulting full-basis intervals. Results are `consistent`, `explained`
or `conflict`; a conflict includes the exact separating bounds and no common Claim. Missing definitions,
one-sided bridges, conflicting readings, changed files and unsupported bases retain typed refusals.
JSON preserves the source and derived canonical Claims, raw readings, reader identities and source hashes;
Markdown shows the same signed source evidence. These are conditional dollar-cost comparisons: no per-ounce
rate, accounting reconciliation, bridge transfer or authentic partner-corpus coverage is established.

### Assess a frozen forecast cohort

```bash
cargo run -p fmine-cli -- forecast assess --ledger tests/forecasts/cohort_synthetic.toml \
  --cohort synthetic-demo --as-of 2026-10-31T00:00:00Z
cargo run -p fmine-cli -- forecast assess --ledger tests/forecasts/cohort_synthetic.toml \
  --cohort synthetic-demo --as-of 2026-10-31T00:00:00Z --selector latest-as-of
```

DESIGN (BD-343): this read-only adapter replays an ordered transcript through the existing forecast ledger.
Registrations, cohort freezes, published or missing outcomes, restatements and saved assessments retain their
order. It reports every cohort member, selected outcome citations, missing reasons, observed scores and
whole-cohort completion bounds, plus the frozen assumptions behind the effective sample size. The default
selector preserves the first published outcome; `latest-as-of` reports restatements separately.

The committed example is explicitly synthetic. Transcript times and citations are supplied inputs, not
independently verified time proofs or source documents. This command neither issues the FY2026 forecast set
nor replaces `xtask forecast-record-verify`; it makes the cohort and scoring kernel usable while retaining those
boundaries. Relative transcript paths are resolved against the selected workspace.

Empirical forecasts preserve a supplied skewed or multimodal distribution without fitting a Gaussian.
Use `kind = "empirical"` and, for example, `samples = "350,350,450,650"` in a forecast row. Each sample has
equal probability; repeats retain their mass. The engine scores the complete distribution with CRPS and
uses inverse-ECDF central intervals without interpolation. A cohort containing Gaussian and empirical
forecasts gets one CRPS denominator, including unresolved members. The sample limit is 4096; live journal
operations also retain their 64 KiB byte limit. Sample order is frozen into the record identity, while
reordering has no effect on distribution scores. This is a univariate forecast, not a joint scenario model.

The following invented example has an observed CRPS of 37.5 and retains an uncalibrated, descriptive result:

```bash
cargo run -p fmine-cli -- forecast assess --ledger tests/forecasts/empirical_synthetic.toml \
  --cohort empirical-demo --as-of 2031-02-17T00:00:00Z
```

DESIGN (BD-049): forecasts can also freeze `family`, `author_role`, `domain`, `horizon`, `site`, `quantity`
and `unit`. All seven fields are required together at registration; the metadata becomes part of the forecast
identity. Use an agent/model identifier or a role for the author. Omission preserves legacy identities and
does not assign new labels to old forecasts. A tagged cohort requires one exact family, quantity and unit;
different units and legacy unclassified forecasts need separate cohorts. Public-source resolution additionally
requires the declared site, quantity and unit to match the prospectively frozen public target.

Assessment JSON includes a separate `segmented_assessment`, partitioned by the full model and metadata key.
Each group retains its forecast IDs, unresolved reasons, coverage and proper-score completion bounds.
These are descriptive comparisons, with no inferred independence, subgroup calibration verdict or ranking.
Saved journal reports render the same groups in Markdown and keep their original outcome selection after
later restatements. The optional registration uses journal operation v7; earlier operation versions reject
metadata instead of silently ignoring it.

DESIGN (BD-048/049): every saved assessment also has a separately digested `diagnostics` projection.
Gaussian forecasts retain each selected outcome's probability integral transform (PIT) and a fixed-decile
histogram. Bernoulli forecasts retain their original probability bins, complete and resolved-only mean
probabilities, observed event frequencies and completion bounds for pending outcomes. Compare the resolved
mean probability with the observed event frequency; those two quantities use the same population. Empty-bin
averages remain absent, and pending forecasts never disappear from the denominators. Empirical distributions
retain exact counts below, equal to and above the selected outcome, with CDF bounds
`[below/n, (below+equal)/n]`. Separate decile bins preserve ties through definite/possible counts and missing
outcome completion bounds; they do not invent a randomized PIT or pool empirical ranks with Gaussian PIT.
Sparse quantiles and standalone intervals remain unsupported for that CDF projection. JSON and saved-journal
Markdown preserve the selected sources and parent assessment digest, so later outcomes or restatements cannot
rewrite an earlier diagnostic report. These are descriptive diagnostics, not calibration verdicts, confidence
intervals or claims of independent observations.

DESIGN (BD-042, NL-8). Saved Gaussian assessments with one frozen model, one explicit metadata key,
and 80% nominal coverage also report a `gaussian_calibration_score` between zero and one. It
uses the worse of the scaled coverage error and the two-sided distance from the saved PIT values
to a uniform CDF. For example, 32 hits out of 40 meet the coverage target, but if those 32 outcomes
land at the forecast mean and the others are two standard deviations above it, the PIT distance is
0.5 and the score is 0.5. The report shows both inputs and which assessment supplied them. Any
non-calibrated flag yields zero, and an incomplete cohort has no PIT distance. The score leaves
the saved flag unchanged and applies only to the displayed cohort.

The separate `gaussian_log_scores` projection reports **negative log predictive density** for Gaussian
members, in nats relative to the frozen target unit. Lower scores are better; a negative score is valid for
a density and is never clamped to zero. The projection retains every selected source, unresolved Gaussian
and unsupported distribution. Pending outcomes receive completion bounds from the prospectively declared
domain; an absent domain has an unbounded upper loss. Arithmetic failure stays explicit and prevents a
partial average. These are floating-point completion bounds, not certified outward enclosures. The
GLS1/v1 digest binds the saved assessment without changing earlier journal or assessment identities.
JSON and saved-journal Markdown expose both individual losses and the observed and whole-population
summaries. Different target units must not be compared directly, and these scores do not imply calibration.

DESIGN (BD-048/049): the sibling `interval_coverage` projection reports central **50%, 80% and 95%** coverage.
Gaussian and empirical distributions supply their central quantiles; explicit intervals and quantile tables
contribute only exactly declared levels. Each level shows its supported population, unresolved and unsupported
counts, hits, lower misses and upper misses. Completion bounds retain every supported unresolved forecast;
an empty denominator is unavailable. Every member remains visible with its inclusive interval or unavailable
reason. Empirical ties may give more than the nominal mass. The separate CVG1/v1 digest binds the original
assessment and selection without changing existing forecast, cohort, assessment or DGN1 diagnostic identities.

The separate `quantile_losses` projection scores **every supplied quantile**, including interior levels such
as the median. It reports twice-pinball loss, so the median's loss equals absolute error, while preserving the
original frozen central interval score. Each exact level keeps its own complete population and unresolved
outcome bounds under the frozen domain. Scores are checked rational numbers of the recorded binary values;
capacity failures remain `arithmetic_indeterminate` and never cause a partial average. An absent outcome
domain leaves the upper completion bound unbounded. QNT1/v1 binds the saved assessment and its selected
evidence; later restatements cannot alter an earlier projection. Assessment JSON and saved-journal Markdown
include the level summaries and individual scores without implying calibration or predictive skill.

The synthetic example below keeps an unresolved northern forecast in its two-member group: the observed
interval score is 10, while the final group mean can range from 10 to 260 under its declared outcome domain.
The southern forecast remains a separate group with an interval score of 110.

```bash
cargo run -p fmine-cli -- forecast assess --ledger tests/forecasts/segmented_synthetic.toml \
  --cohort synthetic-segments --as-of 2031-01-10T00:00:00Z
```

Sequential coverage monitoring is an optional policy frozen with the cohort. In the synthetic interval
fixture `tests/forecasts/cohort_synthetic.toml`, add these fields inside its `[[cohort]]` row, before the outcome rows:

```toml
monitor_alarm_alpha = "0.05"
monitor_support = "Synthetic quarterly unit-cost intervals"
monitor_conditional_null = "Assumed exact conditional 80% coverage at every frozen step"
monitor_order = "north-unit-cost,south-unit-cost,central-unit-cost"
```

All four fields are required. The order must contain every member exactly once. The mathematical null is
**P(interval hit | past) = 1-alpha**, at the declared support; the command retains this assumption without
claiming to verify it. Gaussian forecasts, explicitly probability-bearing intervals and exact central
quantiles are supported. Empirical and Bernoulli forecasts do not satisfy this continuous-coverage grammar.

The assessment reports log e-values, their running maximum, the first alarm, and each original value,
interval, hit, citation and event digest. Monitoring uses original publications even when `latest-as-of`
scoring selects a restatement. It stops at the first unresolved member rather than admitting later resolved
outcomes out of order, and reports the blocked member and deferred counts. An alarm does not recalibrate
the forecasts. In the example order, the missing south member blocks the already resolved central member.

DESIGN (BD-051): Gaussian cohorts can also freeze a **two-sided residual CUSUM** to detect sustained
positive or negative shifts. Supply all six fields in the cohort before outcomes:

```toml
cusum_reference_value = "0.5"
cusum_threshold = "3"
cusum_support = "Synthetic ordered site outputs"
cusum_reference_assumption = "Standardized original residuals follow the declared Gaussian reference model"
cusum_tuning_basis = "Illustrative only; no false-alarm or average-run-length validation"
cusum_order = "f1,f2,f3"
```

The residual is `(original outcome - frozen mean) / frozen standard deviation`. The directional sums are
`max(0, previous + residual - k)` and `max(0, previous - residual - k)`, with an alarm at either sum reaching
`h`. Reports retain each residual, source citation and event digest, both sums and maxima, and each first
crossing. Missing members stop the sequence; later resolved members remain deferred. Restatements can change
the surrounding score but cannot replace the monitor's original outcomes or erase an alarm. Thresholds and
reference assumptions are declared inputs: this diagnostic supplies no false-alarm probability, validated
average run length, anytime guarantee, cause or recalibration. Coverage monitoring can be enabled alongside it.

The invented example has residuals `[2, 2, 2]`, giving upper sums `[1.5, 3, 4.5]` and a first crossing at 2.
Its early assessment stops at the missing second observation; its later assessment retains the alarm after
the first outcome is restated to the forecast mean:

```bash
rch exec -- cargo run -p fmine-cli -- forecast assess --ledger tests/forecasts/cusum_synthetic.toml \
  --cohort synthetic-cusum --as-of 2031-01-13T00:00:00Z --selector latest-as-of --json
```

Live CUSUM freezes use operation v8, selected by the writer. Existing journals without the opt-in keep their
identities, and saved assessments replay the same monitoring evidence after later appends.

For a separate all-Bernoulli cohort, add `event_log_floor = "0.01"` to its cohort row to enable a bounded
event log score. The loss is `-ln(max(P(observed outcome), floor))`, in **nats**, with a finite floor strictly
between zero and 0.5 fixed before outcomes. The report retains the floor, observed mean and whole-cohort
completion bounds, including both possible losses for every unresolved member. The explicit floor caps
extreme losses and removes strict propriety in the floored tails; the original forecast probabilities and
proper Brier score are unchanged. This is descriptive scoring and supplies no calibration claim.

Both policies are available through replay and live journal freezes. The live writer records an opt-in
freeze as operation v5; clients continue to omit schema markers. Omitting the policies preserves existing
identities and output. `robot-docs` exposes the accepted fields and their interpretation.

Check every member's evidence ancestry at its own registration time with a provenance bundle:

```bash
cargo run -p fmine-cli -- forecast assess --ledger tests/forecasts/cohort_synthetic.toml \
  --cohort synthetic-demo --as-of 2026-10-31T00:00:00Z \
  --provenance tests/forecasts/provenance_synthetic.toml
```

DESIGN (BD-344): the bundle's `node`, `anchor` and `binding` tables declare complete parent links, availability
or performed times, and ledger cell/sequence positions. Bindings must match the exact frozen forecast IDs, with
one for every cohort member, including missing outcomes. A derived object's availability is the latest of its
inputs and its performed time; an earlier declared availability refuses. Record visibility is checked against
the named anchor's per-cell high-water marks. The later `--as-of` assessment date cannot admit inputs that were
unavailable when the forecast was registered.

Successful output carries a digest for each checked ancestry. A future input, backdated fit, cycle, missing
ancestor or missing time refuses with `FMINE-REF-110`; future-input diagnostics include the earliest offending
ancestors and shortest paths from the forecast. Without `--provenance`, temporal validation explicitly says
`not_checked`. These are checks of supplied metadata, not independent proof of publication or recording times.
The CLI does not execute a supplied forecast generator and reports `generator_replay: not_performed`.

The pure `fmine_claim::dag::replay` API separately reruns a generator against immutable content-addressed bytes
and a view that denies inadmissible reads. A replay certificate requires identical output and read receipts,
declared ancestry for every read, and no denied read even if the generator swallows its error. It can police only
reads through that view; the caller must rebuild the result and supply the same seeds. The retrospective
DecisionCard API requires this replay certificate and checks that it binds the actual expected-NPV Claim,
cut and exact rendered/numeric output. Legacy action, CVaR, flip-margin and VOI fields still lack their own
Claim provenance, so that wrapper explicitly limits its historical evidence claim to expected NPV.

### Build a source-bound draft forecast

DESIGN (BD-067/BD-334): `forecast record build` constructs a complete candidate from the registered original
Mine Stats releases at an explicit information cut. The model is selected by name:

```bash
cargo run -p fmine-cli -- forecast record build \
  --rules forecasts/fy2026/rules.toml \
  --model pooled-quarterly-ratio-empirical-v1 \
  --as-of 2026-11-10T23:59:59Z --decimal-places 6 > candidate.json
```

The FY2026 rules require the original Q3 2026 workbook to be registered, available by the supplied cut, and
present with its registered hash. A missing release or live site's latest observation refuses the whole
candidate. Each live site and target remains required; the rules' `not_published` sites remain named in the
report. Historical missing or nonpositive observations exclude their adjacent transitions and retain both
endpoints in the report. A missing quarter never creates a ratio across the gap.

Candidate generation and record scoring share these explicit target meanings:

| Rules `field` | Unit | Rules `outcome` and scored value |
|---|---|---|
| `au_prod_100_koz` | `koz` | `fy_minus_9m`: original FY gold production minus original nine-month production, both on the 100% basis |
| `cu_prod_100_kt` | `kt` | `fy_minus_9m`: original FY copper production minus original nine-month production, both on the 100% basis |
| `aisc_usd_per_oz` | `usd_per_oz` | `q4_qtd`: original Q4 AISC per ounce sold |
| `tcc_usd_per_oz` | `usd_per_oz` | `q4_qtd`: original Q4 total cash cost per ounce sold |
| `c1_usd_per_lb` | `usd_per_lb` | `q4_qtd`: original Q4 C1 per copper pound sold |
| `aisc_usd_per_lb` | `usd_per_lb` | `q4_qtd`: original Q4 AISC per copper pound sold |

Copper forecasts require rules that explicitly declare these copper targets, their site universe and
comparators. The sealed `forecasts/fy2026/rules.toml` remains the gold record. This support does not change
those rules or issue copper forecasts; production quantities are additive, while cost rates retain their
printed ownership evidence and are neither subtracted nor ownership-scaled.

DESIGN (BD-059/067/076): separate rules may also declare gold total cash cost with
`field = "tcc_usd_per_oz"`. The candidate, original-release outcome and persistence comparator all use
that printed TCC field. The issuer-guidance comparator requires its own agreed TCC assertion with
`;tcc=issuer-reported-per-sold-oz`; AISC cannot stand in for it. TCC supports signed and zero costs under
the same explicit model and ownership checks. Existing frozen rules and record bytes are unchanged.

The `pooled-quarterly-ratio-empirical-v1` model uses the historical pool fixed by each persistence rule. For
each target it multiplies a site's latest Q3 observation by the pool's lower, median and upper inverse-ECDF
ratios, keeping each target's pool separate. Production requires a positive latest observation. Supported
Q4 cost targets also accept signed or zero printed observations: a negative cost reverses the two interval
endpoint products, and zero produces an exact zero point and interval under this multiplicative model.
The point remains the latest cost multiplied by the pooled-ratio median. Source ownership and status checks
still apply; a disposed or withheld zero placeholder cannot become a forecast. Historical ratio pairs still
require two positive observations. The model assumes those pooled changes apply to the future site-quarter,
including when its latest cost is nonpositive. Its exact interval bounds equal the persistence comparator's
bounds on the same inputs,
so the different median point does not improve its interval score or establish independent forecasting skill.

Every operand uses the published display value and retains its source Claim, cell, source hash, period,
vintage, unit and ownership basis. Later comparative releases cannot replace originals. Availability uses
the later of the registry's retrieval upper bound and the end of any declared publication day, without
inventing a publication date. The receipt binds the exact rules, registry, information cut and source
observations. This is a check against supplied registry evidence, not external proof of a historical run.

The JSON envelope includes `payload.exact_forecasts`, `serialized_forecasts`, `forecasts_csv`, `pools`,
`input_manifest`, `observations` and `receipt_digest`. The complete CSV is accepted by the existing frozen-record
parser. Lower bounds round toward negative infinity, upper bounds toward positive infinity, and points to
nearest with ties toward positive infinity at the requested precision (0–12 decimal places, default 6).
For example, a point of `-1.25` becomes `-1.2` at one decimal place; zero never carries a minus sign.
Exact and serialized values remain separate because export rounding
can change the later score. `--format markdown` renders the forecasts, CSV, source manifest and receipt.

Output remains an **uncalibrated draft**. The command writes no files and supplies no author attestation,
forecast registration or timestamp proof. Its source manifest is review evidence; it does not replace the
complete issuance manifest. After reviewing a successful envelope, extract the CSV without adding a newline:

```bash
jq -ej '.payload.forecasts_csv' candidate.json > forecasts.csv
```

When every consumed workbook has a registered publication date, extract its manifest input rows:

```bash
jq -ej '.payload.manifest_inputs_toml // error("Missing registered publication dates")' candidate.json
```

The rows use the registered retrieval upper bound as one whole-second UTC timestamp. The source audit retains
the original retrieval window and the separately calculated availability bound. Append the rows below the
reviewed manifest header, which carries the author's role, contact status and attestation.

DESIGN (BD-334): check the prepared bundle before requesting its external timestamps:

```bash
cargo run -p fmine-cli -- forecast record check --record path/to/prepared-record
cargo run -p fmine-cli -- forecast record check --record path/to/prepared-record --format markdown
```

The directory must contain `rules.toml`, `manifest.toml` and `forecasts.csv`. This read-only check validates
the complete live-site/target forecast population, the declared baseline rules, the reviewed manifest and
the available time window for a proof. Each declared input must match its registered identity, publication
metadata, byte count and actual source hash. The report gives the canonical rules and record digests without
writing digest files. Missing or changed inputs and an information cut at or after the proof deadline refuse.
It does not read future outcomes, recompute the chosen model or baseline values, authenticate the author's
attestation, or verify timestamp receipts. Its success means the supplied bundle passes these preflight
checks; external proof and issuance remain separate.

To verify a bundle prepared from a candidate, replay the selected model with the original export precision.
The cutoff comes from the manifest.

```bash
cargo run -p fmine-cli -- forecast record check --record path/to/prepared-record \
  --replay-model pooled-quarterly-ratio-empirical-v1 --decimal-places 6 \
  --expect-receipt "$(jq -er '.payload.receipt_digest' candidate.json)"
```

Replay reads the registered original workbooks required by the model. It requires the exact exported CSV
and the complete input declarations, including their registered publication days and retrieval bounds.
Input rows may be in any order. A successful report includes the model, precision and reproduced candidate
receipt digest. The optional `--expect-receipt` checks the exact receipt from the reviewed build, including
its source registry snapshot. A changed receipt returns `FMINE-REF-505` even if the CSV is identical.
Issuance still requires the author's attestation and external time proof.

The existing record-hash, external timestamp and record-score workflow remains responsible for freezing and
scoring a reviewed forecast. Synthetic source fixtures are explicitly labelled in JSON and Markdown.

#### Recurring quarterly records

DESIGN (BD-067): separate rules can declare `outcome = "quarter_qtd"` on every target to forecast the
quarter immediately after their common persistence point. A `2026Q4` point therefore targets `2027Q1`.
The candidate builder, robot-CLI record scorer and `xtask forecast-record-score` support gold production
in 100%-basis koz,
copper production in 100%-basis kt, gold AISC or total cash cost per ounce sold, and copper C1 or AISC
per pound sold.
Quarterly production resolves directly to the original scored-quarter QTD cell; it is not an annual
or year-to-date subtraction. The sealed FY2026 rules retain their existing meanings and bytes.

Use the reviewed quarterly rules with the existing `forecast record build` and externally timestamped
`forecast record score` workflow. Every target must use the quarterly outcome and the same persistence
point; mixed annual/quarterly rules and competing point quarters refuse. The candidate information cut
and the complete external timestamp interval must both precede the scored quarter's end. Post-quarter
nowcasts are outside this supported slice and refuse explicitly.

The guidance comparator uses only agreed guidance for that exact quarter, available before the frozen
information cut. Annual guidance, later guidance and later comparative actuals never substitute.
Unavailable originals or comparators remain visible in the complete cohort. The historical-ratio model,
exact probabilities, signed cost handling and uncalibrated interpretation are unchanged.
`xtask forecast-record-verify` enforces the same quarter-end proof boundary; `xtask forecast-record-score`
uses original QTD outcomes and exact quarterly guidance, including Q4-to-Q1 year rollover. An unavailable
optional persistence-point workbook leaves the model result and any usable guidance comparison intact,
with the comparator's source error reported explicitly.

DESIGN (bd-lkat): For advance forecasts, set the top-level `target_quarter = "2027Q1"` with
`quarter_qtd` on every target. The common persistence point may be `2026Q3`, so the draft can use
available originals without waiting for Q4. Set `nowcast_from_utc` to the target quarter's UTC start and
`proof_by_utc` strictly before it. The information cut must precede the deadline and the complete
timestamp interval must fit by the deadline. Candidates and the persistence comparator use changes
over the same number of quarters as the point-to-target gap, with contiguous admissible history. The
point and history for the persistence comparator must be in the frozen input manifest. The score
still resolves to the target quarter's original QTD release.

#### Quarterly capital expenditure forecasts

DESIGN (BD-059/067/076): separate quarterly rules can also freeze original reported capital
expenditures in USD millions. Both `quarter_qtd` and explicitly declared `quarter_qtd_nowcast`
records support these exact scopes:

| Rules `field` | Unit | Original Mine Stats source | Required guidance-basis suffix |
|---|---|---|---|
| `capex_usd_m` | `usd_m` | Total capital expenditures | `;capex=issuer-reported-total` |
| `capex_sustaining_usd_m` | `usd_m` | Capital expenditures / Minesite sustaining | `;capex=issuer-reported-minesite-sustaining` |
| `capex_projects_usd_m` | `usd_m` | Capital expenditures / Projects | `;capex=issuer-reported-projects` |

Use these fields with the existing `forecast record build`, external timestamp and
`forecast record score` commands. Each outcome is the original scored-quarter three-month cell.
The three capital scopes remain separate through candidate generation, frozen scoring, persistence
and quarterly issuer-guidance comparison. Total capex is never reconstructed from components;
annual or cumulative amounts and another capital scope never substitute. No ownership scaling is applied.

The common quarterly persistence point may be a printed negative or zero number. Historical ratio
training still requires positive adjacent quarters and retains missing/nonpositive slots, so it
never bridges a missing quarter. Candidate histories must retain the same printed ownership basis.
A changed basis blocks the shared persistence pool; an outcome or guidance assertion whose basis
differs from the usable frozen point remains unresolved. Status-derived zeros, missing points,
ambiguous cells and unsupported `q4_qtd`/`fy_minus_9m` capital targets are refused or retained as
unavailable. These are uncalibrated declared-model forecasts with the existing information-cut,
source-hash and timestamp requirements.

### Compute the frozen issuer-guidance baseline

DESIGN (BD-334): the forecast record fixes two comparators. The existing `forecast-baseline` command computes
persistence; an explicit publication-date cut also evaluates issuer guidance from the registered files:

```bash
cargo run -p xtask -- forecast-baseline --as-of 2026-11-01
```

The command retains every site and target in the frozen rules. Production guidance is divided by the share
printed with that guidance, then the original Q3 release's nine-month production on the 100% basis is
subtracted. Gold AISC and copper C1/AISC guidance retain their published sold-metal rate intervals. For
example, synthetic attributable guidance `[240, 300]` at a 60% share and nine-month production
of `300` gives an exact Q4 comparator of `[100, 200]`. The calculation uses the displayed workbook number,
while its citation retains both stored and displayed values. Negative remainders are reported unchanged.

Copper guidance uses `guidance_<site>_production_kt`, `guidance_<site>_c1_usd_per_lb` and
`guidance_<site>_aisc_usd_per_lb`. Each cost entry requires unit `usd_per_lb` and an explicit ownership basis
followed by `;c1=issuer-reported-per-sold-lb` or `;aisc=issuer-reported-per-sold-lb`, respectively.
These definitions keep C1 and AISC distinct throughout source selection, persistence and scoring.

The latest agreed guidance on or before the cut is selected. Competing values on its latest publication date,
newer pending readings, missing original actuals, or unsupported labels remain explicit unavailable rows.
Excluded sites remain named `not_published` members. Before the Q3 workbook is registered, production
comparators remain unavailable; their guidance evidence is still shown. Cost comparators can be available
independently. The report binds exact endpoints, rules, document hashes, reader roles, and canonical actual
Claims. It is followed by the existing persistence output.

This baseline uses the latest registered workbook retrieval date as a conservative availability bound and
refuses earlier cuts, including when individual source publication metadata is present. Retrieval is not a
publication date. This is a source calculation, not an externally timestamped forecast or a calibration claim.
It does not choose a model for FrankenMining's own forecasts or generate the final FY2026 forecast record.

### Score an externally timestamped public forecast record

```bash
cargo run -p xtask -- forecast-record-verify path/to/frozen-record
cargo run -p xtask -- forecast-record-score path/to/frozen-record
```

DESIGN (BD-334/BD-068): these commands require a complete frozen record: `manifest.toml`, `forecasts.csv`,
`rules.toml`, their digest files, an authenticated record receipt and an earlier authenticated rules proof.
`record.tsr` has precedence, and a sole `record.freetsa.tsr` is also supported.
The verifier accepts the pinned checked-in DigiCert or FreeTSA roots; a supplied `tsa_chain.pem` contributes
only untrusted intermediate certificates. A locally generated TSA cannot establish the record's time.
Rules must precede the record even after accounting for both proofs' stated accuracy.

Scoring verifies the record before opening registered original-release outcome workbooks. Q4 production is
the exact signed difference between the original FY and nine-month totals on the explicit 100% basis.
Gold AISC and copper C1/AISC use their printed quarterly rates directly. Outcomes use the exact **displayed**
numeric value while retaining the stored token and source Claim for audit; printed zero counts, and a
displayed dash stays missing.
Later comparative releases cannot substitute for missing originals. Ownership-label changes remain visible
even when registry corrections make the effective ownership fractions equal.

Every frozen site/target remains in the report, with unresolved and not-forecast members listed separately.
The deterministic JSON includes exact interval losses, observed and whole-cohort coverage/loss bounds, the
declared iid coverage reference and correlation sensitivity, source hashes/cell citations, proof bounds and
an assessment digest. It remains explicitly uncalibrated.

The same assessment computes both preregistered comparators. Issuer guidance must be strictly before the
frozen information cutoff; date-only metadata on the cutoff day remains unresolved unless the exact document
is in the frozen manifest with an earlier declared retrieval. The report names that declaration and does not
present it as independent proof of publication time. Production guidance is converted to the 100% basis and
reduced by the original nine-month displayed total; cost ranges are used directly. Signed remainders and
point ranges remain unchanged, and issuer guidance is assigned no nominal probability.

Persistence uses the frozen original Q3 observation and original consecutive-quarter ratio pool, with
displayed numbers, source Claims, pool exclusions and manifest membership retained. Those fixed benchmark
observations can follow the forecast cutoff; the report makes no claim that the methods had the same
information. Missing or unreadable required historical sources refuse the comparator instead of silently
shortening its pool. Printed zero is a valid persistence point.

For each gold or copper target, all three interval-score means and both forecast-minus-comparator differences
use exactly the same eligible sites. Every excluded site lists all missing inputs. A negative difference
favors the forecast under this loss, without establishing skill or calibration. Optional comparator failures, including
arithmetic overflow, preserve the verified forecast/outcome scores and appear as explicit unavailable or
refused comparisons. The `benchmark_assessment` object carries the detailed statuses, evidence and results.

Each comparator also gets an exact full-cohort bound on the mean forecast-minus-comparator interval loss,
including every unresolved outcome. With the same frozen alpha, the two interval losses have matching tail
slopes, so their difference is bounded over all real outcomes even though either individual loss is unbounded.
The report keeps the full live-member denominator, names pending outcomes and missing benchmark intervals,
and isolates arithmetic refusals to the affected comparison. For example, an invented observed lead of
`-20` can become `[-20, 30]` after admitting one pending outcome: either method could finish ahead. A wholly
negative completion interval retains the forecast's lower loss across every admitted completion. These are
arithmetic completion bounds, with no probability, confidence or calibration claim. The paired scoring API
preserves the same bounds and missing-member states.

The timestamp authenticates the frozen record and its declarations. Consumed source bodies are separately
verified; actual input use and forecast generation are not replayed. This command creates no forecasts,
registrations or time proofs; an absent or incomplete FY2026 record refuses.

### Compare a frozen record at an explicit evidence cut

DESIGN (BD-076): the production CLI exposes the record assessment in JSON or Markdown, with an explicit
assessment time and caller-selected timestamp trust roots:

```bash
cargo run -p fmine-cli -- forecast record score --record path/to/frozen-record \
  --as-of 2027-02-15T00:00:00Z --tsa-roots forecasts/tsa/digicert-trusted-root-g4.pem
cargo run -p fmine-cli -- forecast record score --record path/to/frozen-record \
  --as-of 2027-02-15T00:00:00Z --tsa-roots forecasts/tsa/digicert-trusted-root-g4.pem \
  --format markdown
```

The directory must contain `manifest.toml`, `forecasts.csv`, `rules.toml`, `record.sha256`, `rules.sha256`
and both receipts. Use `record.tsr`, or `record.freetsa.tsr` when the canonical file is absent. The scorer
can use `rules.freetsa.tsr` if `rules.tsr` cannot establish the earlier proof under the supplied roots.
The optional `tsa_chain.pem` supplies untrusted intermediates for both receipts.
Both signatures and message imprints are verified using OpenSSL at their signed generation times. The
complete rules proof must precede the complete record proof. The record must satisfy its frozen deadline,
precede the scored year's end for advance forecasts, and exist by `--as-of`. The selected PEM's
fingerprint is reported. Selecting a local root expresses caller trust; it does not confer public timestamp
authority or replace the pinned-authority acceptance policy of `xtask forecast-record-verify`.

The command reads original releases with verified source bytes and displayed exact values. Production
retains the signed FY-minus-nine-month result; Q4 unit costs use the printed quarterly rate. Guidance is
selected before the forecast information cutoff. The rules' fixed Q3 observation and historical persistence
pool can become available later and are checked against the assessment cut, with that information-set
difference disclosed. Missing originals, ambiguous guidance and incomplete history retain named unavailable
rows. Registered publication dates bound availability conservatively through the end of that date; when absent,
the report labels its retrieval-time fallback explicitly. Frozen input timestamps stay those in the manifest.

Every declared site and target remains visible. JSON and Markdown show each method's exact loss and coverage,
the common-population mean comparison, whole-live-cohort completion bounds, the declared binomial reference
and correlation sensitivity. Missing outcomes and missing comparators cannot change the population used by
only one method. Source cells, canonical Claim IDs, raw values, document hashes, baseline calculations and
unavailable reasons accompany the scores. The assessment digest binds this evidence and the proof metadata.
Markdown also gives each target a complete member table: the frozen point and interval, exact outcome,
named baseline bounds, frozen publication status and membership in the common comparison. Signed and zero
values remain exact; unavailable outcomes or comparators carry their reasons in the same row.
The report is descriptive or unscored, with null authority fields and no claim of forecasting skill or calibration.
It does not generate the own-model forecasts still required for the final FY2026 record.

### Register and later score a technical-report assumption

DESIGN (BD-276): the live journal can freeze an agreed technical-report point or finite range, together with
the **exact future document and quantity** that will resolve it. The source must be a registered
`technical_report`, its local bytes must match the registry, and its quantity must have complete two-reader
agreement. The adapter takes values from that reading; callers do not supply replacement forecast numbers
or a confidence level.

Create an input such as the following, replacing the invented identifiers with registered sources:

```toml
schema = "fmine.report-assumption.v1"

[[assumption]]
id = "example-2030-cost"
issuer = "example"
document = "Technical-report.pdf"
quantity = "planned_cost"
subject = "Example Mine"
period = "2030FY"
unit = "usd_per_oz"
basis = "100%"
physical_start = "2030-01-01T00:00:00Z"
physical_end = "2031-01-01T00:00:00Z"
outcome_document = "Annual-results-2030.pdf"
outcome_quantity = "reported_cost"
author_role = "analyst"
lane = "public"
```

`period`, `unit` and `basis` must exactly match the agreed source reading. Calendar periods must match
their full UTC interval. A noncalendar life-of-mine window instead uses the literal period
`UTC [<physical_start>,<physical_end>)` in both the input and transcription. Historical periods cannot be
redated. `lane = "synthetic"` marks invented evidence; the public lane retains an issuer assertion, not
independent verification of the mine's performance. The outcome document may be registered later, but its
name and quantity selector cannot be changed after admission.

After initializing a live journal as below, register the assumption and freeze its cohort **before the
physical period begins**, using each returned head for the next mutation:

```bash
cargo run -p fmine-cli -- forecast journal register-assumption \
  --journal runs/report-history --head HEAD_FROM_INIT \
  --input assumption.toml --trust-host-clock
cargo run -p fmine-cli -- forecast journal freeze \
  --journal runs/report-history --head HEAD_FROM_REGISTRATION \
  --request assumption-cohort.toml --trust-host-clock
```

The cohort request must use the exact assumption rule and its sole issuer. For the invented example:

```toml
[[cohort]]
name = "example-2030-costs"
members = "example-2030-cost"
resolution_rule = "technical-report-assumptions/v1"
eligible_sources = "example"
alpha = "0.2"
min_calibration_n = 35
rho_low = "0"
rho_high = "0.5"
outcome_lo = "0"
outcome_hi = "5000"
```

The bounds and scoring policy are explicit declarations for this example. A published range keeps
`probability_level: null`; its interval score at the declared alpha is a descriptive penalty, not a proper
probabilistic score or a claim that the source supplied an 80% interval. A published point remains a point.
The local clock's complete uncertainty interval must follow source publication and precede physical start.
Retained input, source and registry hashes, locators and reader roles make each admission inspectable.

Once the frozen outcome document has been registered with an agreed **point** reading for the same period,
unit and basis, resolve and assess it through the existing journal workflow:

```bash
cargo run -p fmine-cli -- forecast journal resolve-assumption \
  --journal runs/report-history --head HEAD_FROM_FREEZE \
  --forecast example-2030-cost --trust-host-clock
cargo run -p fmine-cli -- forecast journal assess \
  --journal runs/report-history --head HEAD_FROM_RESOLUTION \
  --cohort example-2030-costs --as-of 2031-03-01T00:00:00Z \
  --selector first-published --trust-host-clock
```

Missing or disputed source evidence leaves the member unresolved; a generic supplied outcome cannot bypass
the frozen selector. This slice accepts one source-bound outcome per assumption and does not infer unit
conversions, interpolate missing years or substitute later reports. Reopening the journal uses retained
evidence without rereading source files. Publication declarations and local clock times do not authenticate
historical preregistration; external timestamp verification additionally requires a bound before physical
start. The real technical-report reproduction and longitudinal validation gates remain open.

### Register forecasts with a live durable journal

DESIGN (BD-047, BD-343): `forecast journal` records live admissions, freezes cohort membership, appends
outcomes and restatements, and persists immutable assessments. Every mutation reads the runtime clock while
holding the journal's exclusive lock. Request files cannot choose `registered_at`, `frozen_at` or `recorded_at`.
The complete operation, assigned nanosecond time, sequence and previous head are hash-bound and synchronized
before the command reports success. For an appended operation, the candidate receipt and report are rendered
before writing, so a rendering refusal cannot follow a successful append; output is released only after sync.

The following example uses an **invented unitless forecast** with a distant deadline. Use an unused journal path:

```bash
mkdir -p runs/forecast-demo
cargo run -p fmine-cli -- forecast journal init \
  --journal runs/forecast-demo/history --cell synthetic-forecast-demo \
  --max-clock-skew-ms 1000 --trust-host-clock
```

Retain the returned `payload.head` independently of the journal. Supply the latest successful head to each
mutation; a stale head refuses before writing. The placeholders below stand for those complete hex digests:

```bash
cargo run -p fmine-cli -- forecast journal register \
  --journal runs/forecast-demo/history --head HEAD_FROM_INIT \
  --request tests/forecasts/journal_registration_synthetic.toml --trust-host-clock
cargo run -p fmine-cli -- forecast journal freeze \
  --journal runs/forecast-demo/history --head HEAD_FROM_REGISTRATION \
  --request tests/forecasts/journal_cohort_synthetic.toml --trust-host-clock
cargo run -p fmine-cli -- forecast journal inspect \
  --journal runs/forecast-demo/history --head HEAD_FROM_FREEZE
```

For an actual forecast, the registration request contains one `[[forecast]]` table with `id`, `model_key`,
`outcome_due`, `kind` and that kind's distribution fields. A freeze request contains one `[[cohort]]` table
using the membership, resolution-source and scoring-policy fields shown in the committed example. Each request
has no top-level fields. Decimal values are quoted strings. The latest possible time under the declared
clock bound must be **strictly before** every affected outcome deadline, including on an empty or quiet journal.
For ordinary new requests, the writer internally adds `schema = "fmine.forecast-operation.v2"`; public-bound
freezes and generated source resolutions use v3, explicit vintage policies and comparative restatements use v4,
and freezes opting into coverage monitoring or bounded event log loss use v5. Callers must not include this
marker in their request files.
The frame retains the sampled `observed_ns`, while registration,
cohort freeze and outcome recording times use the clock's upper bound (`observed_ns + clock_skew_ns`).

After the outcome becomes available, `forecast journal outcome` accepts one `[[outcome]]` table with the same
published, missing or restated vocabulary as the replay example above, omitting `recorded_at`. Its
`available_at` must be at or before the earliest possible current time. Restatements append to the original
history, and missing members remain in the frozen denominator.

For a forecast resolved from registered public workbooks, freeze its physical target with the cohort.
This example names a future target and assumes the forecast alias was already registered before its
deadline; it supplies no forecast values:

```toml
[[cohort]]
name = "fy2027-production"
members = "north-mara-production"
resolution_rule = "registered-public-cell"
eligible_sources = "barrick"
public_issuer = "barrick"
public_metric = "production_koz"
public_period = "2027FY"
public_ownership = "100%"
public_members = "north-mara-production=North Mara"
```

The frozen digest binds the exact issuer, subject, period, metric/unit and ownership basis for every member.
Supported metrics are gold production (`production_koz`), copper production (`production_kt`),
issuer-reported AISC (`aisc_usd_per_oz`) and total cash costs (`tcc_usd_per_oz`) per sold gold ounce,
and copper AISC (`aisc_usd_per_lb`) and C1 cash costs (`c1_usd_per_lb`) per sold pound, at site level over a
calendar year (`YYYYFY`), first half (`YYYYH1`, January–June), nine months (`YYYY9M`, January–September)
or individual calendar quarter (`YYYYQ1` through `YYYYQ4`). H1 and nine-month targets resolve from the
original Q2 and Q3 releases respectively, using their explicitly labelled cumulative cells. A quarter's
production or cost rate never substitutes for the cumulative period, and cumulative rates are read directly
without averaging or differencing. The same period choices apply to the physical and capital targets below.
Cost definitions and sold-unit denominators must match exactly; negative
printed costs remain signed. Copper production retains the printed kilotonnes and the declared full or attributable
ownership basis; resolution performs no implicit pounds conversion or ownership scaling.
A declared deadline after the target period ends
refuses. When the original workbook has been published and registered with its digest and dated evidence:

```bash
cargo run -p fmine-cli -- forecast journal resolve \
  --journal runs/forecast-demo/history --head LATEST_RETAINED_HEAD \
  --cohort fy2027-production --forecast north-mara-production --trust-host-clock
```

`resolve` obtains the value from the authenticated original-release cell. It accepts no replacement value,
target, locator or date. The receipt retains the source Claim, exact printed value, workbook hash and
publication basis. The registered publication date must fall after the complete target period; retrieval
never supplies a missing publication date. Date-only availability conservatively begins at midnight after
the publication day. The stated FACT/INFERENCE basis is retained metadata, not independent proof of that time.
Missing original-release files, altered bytes, ambiguous cells and ownership mismatches refuse without changing
the journal. When the authenticated original cell itself prints a source-native dash, `resolve` instead records a
source-verified `not_published` missing event. The dash token, canonical source Claim, workbook hash and publication
evidence remain attached, and the member stays in every cohort denominator. Caller-supplied `outcome` requests
cannot bypass a frozen public binding. Historical reports reconstruct the recorded source Claim without requiring
the workbook to remain on disk.

The same `resolve` command also uses registered subject-status evidence to keep an incomplete or changed target
unresolved. It first authenticates the original workbook and uniquely matches the frozen source assertion, then
applies the status to the complete target period:

| Registered status relative to the frozen target | Recorded outcome |
|---|---|
| Disposal covers the full target period | `divested` |
| Withholding covers the full target period | `not_published` |
| A partial overlap, including a disposal's closing month | `definition_changed` |
| Care-and-maintenance, or a status entirely outside the target | Ordinary source-value checks continue |

A printed partial-period number stays visible as source evidence while the full target remains unresolved.
The receipt retains its exact stored/displayed tokens, original Claim body and workbook hash, together with
the subject status, effective months, cited evidence and digest of the exact registry snapshot. Full-period
status placeholders and flagged numeric assertions likewise preserve their original Claims. Missing or unreadable
files, absent or `n/a` cells, competing assertions and incompatible units or ownership still refuse.

Status interpretation uses receipt version 10. It becomes available at the writer's persisted admission clock
upper bound; the earlier workbook publication date remains separate metadata. Effective status dates cannot
backdate newly admitted knowledge. Earlier saved assessments retain their original results, and later saved
reports reopen without current workbook or registry files. Missing members remain in coverage and score
completion bounds. Existing numeric/dash and comparative receipts retain their previous semantics.

To retain later comparative revisions as separately scored outcomes, include this field in the cohort
request **before freezing it**:

```toml
public_vintages = "registered_comparatives"
```

DESIGN: the default `original_only` policy retains its existing canonical bytes and meaning. Opting in
freezes a distinct version-two public resolution policy; another cohort cannot change this permission
for a shared forecast ID. First admit the original release with `resolve`. Then, after registering a later
workbook and its publication evidence, append the comparative with:

```bash
cargo run -p fmine-cli -- forecast journal restate \
  --journal runs/forecast-demo/history --head LATEST_RETAINED_HEAD \
  --cohort fy2027-production --forecast north-mara-production \
  --release 2028Q1 --trust-host-clock
```

The writer verifies the later workbook's exact bytes and the same frozen subject, physical period,
metric, unit and ownership. A changed cost denominator or ownership basis refuses. The reporting quarter
must follow the original and every admitted numeric vintage; publication must follow both the target period
and that reporting quarter. A later comparative cannot fill a missing original. The writer selects the
superseded event under lock; callers supply neither its sequence nor an outcome value. `first-published`
continues to score the original, while `latest-as-of` uses a restatement only once both its availability
and recording time fall within the assessment cut. Each event retains its own source Claim and publication
evidence. Previously saved reports retain their original result, journal prefix and source admission after
later revisions. An original source-native dash or a registered status outcome is a durable missing event and
cannot be backfilled by a comparative. Other missing reasons still require their own supported evidence protocol.

For example, an outcome available at `12:00:00Z` and recorded at an observed `12:00:01.500Z` with a one-second
uncertainty has a recording upper bound of `12:00:02.500Z`. A later assessment cut at `12:00:02Z` leaves that
outcome unresolved; a cut at `12:00:03Z` can include it. This prevents a recording from entering a historical
information cut while its declared uncertainty still crosses that cut.

`forecast journal assess --journal <path> --head <latest-head> --cohort <name>
--as-of YYYY-MM-DDTHH:MM:SSZ --trust-host-clock` computes and persists an assessment and its closed information
cut. `--selector first-published` is the default; `latest-as-of` selects eligible restatements. An optional
`--expected-digest <hex>` refuses a mismatching result without appending. Every new assessment also stores its
actual result digest in the operation, including when the caller omits that option. Replay checks that binding
and refuses a different result; a v2 assessment without its stored digest is invalid. The cut must already
be in the past under the declared clock bound.
Reopening restores these seals and earlier assessment digests. Run `forecast journal inspect --journal <path>
--head <retained-head> --format markdown` to see the calibration flag and resolved/total forecasts at each
saved cut. Compare rows for the same cohort and selector. For example, a later revision can change the
`latest-as-of` verdict while the original measurements still give the same `first-published` verdict.
The rows follow journal order and include the digest for opening each full report. Inspection is read-only.
An independently retained head lets the reader detect rollback.

Recover a complete saved assessment using its exact `payload.report.assessment.digest`:

```bash
cargo run -p fmine-cli -- forecast journal report \
  --journal runs/forecast-demo/history --assessment ASSESSMENT_DIGEST \
  --head LATEST_RETAINED_HEAD --format markdown
```

The digest placeholders stand for complete hex values from successful receipts. `report` retrieves the saved
cohort, cut and outcome selector, including original/restated citations and unresolved members. It samples no
clock and leaves the journal's bytes, head and assessment count unchanged. An absent assessment or mismatched
head refuses; the command never substitutes another assessment. Without a supplemental `--provenance` bundle,
JSON reconstructs the complete `payload.report` at the first checkpoint matching that digest, including its
original `journal_head`, checkpoint inventory, `durable_journal` mode, time policy and digest-binding status.
With the same implementation, later appends, restatements and reopening leave this nested report byte-identical.
The outer `payload.head` and inventories describe the currently opened history, and `read_only: true`
identifies the retrieval. Omitting `--head`
permits an unpinned read with that limitation disclosed. This is deterministic replay of the saved assessment;
it does not promise an unchanged presentation across software versions.
Older checkpoints without a stored result digest remain readable; `result_digest_binding` distinguishes their
caller-requested digest check from a result digest bound into the first checkpoint. A later checkpoint pinning
the same result cannot upgrade that original binding. Legacy operations without an internal schema marker
retain their observed recording times, existing identities and results. New v2 operations can follow them in
the same journal; replay applies each operation's original time policy.

`payload.operation_version_counts` reports `legacy_v1` and `v2` counts, plus `v3` and `v4` when present,
excluding genesis. Version three stores original public-bound freezes and source admissions. Version four
stores explicit vintage policies and generated comparative restatements, with the same bounded-clock policy.
`payload.record_time_policy` is `none`, `legacy_observed`, `clock_upper_bound` or `mixed`. The nested report
describes the operation prefix through that assessment's first saved checkpoint, so later appends do not
change its time-policy labels. A v2 assessment over legacy history remains explicitly mixed; adding a result
digest does not upgrade the earlier clock evidence.

Add `--provenance <path>` to check the saved cohort's declared ancestry at each forecast's recorded
registration time. The same `fmine.forecast-provenance.v1` bundle used by `forecast assess` applies, including
bindings for unresolved members. Its UTC timestamps accept one through nine fractional digits, so an exact
nanosecond registration can be represented without rounding. A future ancestor refuses with its leakage
frontier and shortest path. Successful output adds the supplied bundle's digest and temporal check to the
report while preserving the original assessment digest and journal bytes. This later-supplied metadata is
not an ancestry commitment made at registration or an external timestamp proof; generator replay remains
`not_performed`.

DESIGN (BD-047, BD-068): independently timestamp a frozen journal prefix before its outcomes resolve.
Every successful receipt and `inspect` response supplies `payload.timestamp_commitment`: a versioned
SHA-256 imprint, the exact BLAKE3 prefix head, and its sequence. After freezing a cohort, retain that receipt
and request an RFC 3161 timestamp for its `imprint_sha256`, for example by preparing a query with:

```bash
openssl ts -query -digest IMPRINT_SHA256 -sha256 -cert -out frozen-prefix.tsq
```

Submit that query to your selected timestamp authority and retain the returned receipt and trusted PEM roots.
After outcomes and assessments have been appended, verify the original frozen prefix while retrieving a report:

```bash
cargo run -p fmine-cli -- forecast journal report \
  --journal runs/forecast-demo/history --assessment ASSESSMENT_DIGEST \
  --head LATEST_RETAINED_HEAD --timestamp-head FROZEN_PREFIX_HEAD \
  --timestamp-receipt frozen-prefix.tsr --timestamp-roots trusted-tsa-roots.pem
```

All three timestamp options are required together. Optional `--timestamp-intermediates <pem>` supplies
untrusted chain certificates without adding trust roots. The verifier derives the sequence and imprint from
the retained journal, checks the receipt's signature and chain, and replays the exact attested prefix. That
prefix must contain the selected assessment's exact frozen cohort and all members, with none of their outcome
events recorded yet. The authenticated upper time bound must strictly precede every member's declared
deadline, including unresolved members, and every published/restated availability time recorded for those
members in the current journal. Equality and uncertainty crossing a boundary refuse.

Successful verification appears in outer `payload.timestamp_verification`, with the prefix, receipt and
root-file hashes and authenticated time bounds; `external_time_proof` becomes `verified_caller_selected_roots`.
The nested historical report and journal bytes stay unchanged. An invalid requested proof refuses rather than
falling back to an unverified result. Caller-selected roots express that caller's trust: this does not assert
public timestamp authority, source truth, completeness of recorded publications or accuracy of original host
times. Retain `--head` separately to detect rollback of the current journal beyond the attested prefix.

The response schema is `fmine.forecast-journal.v1`; assessment responses contain the familiar report under
`payload.report`. `--trust-host-clock` acknowledges an operator-declared clock bound, fixed at initialization;
it supplies no independent timestamp proof. Source admissions retain their recorded verification evidence;
other source citations remain supplied evidence. This journal workflow
does not issue the FY2026 forecast set or replace its separate frozen-record acceptance policy. Clock rollback,
corrupt or truncated bytes, and stale heads refuse. A failed write retains its bytes for inspection and never
silently repairs or truncates history.

### Compare two saved public forecast assessments

After persisting assessments for two public-bound cohorts in the same journal, compare their saved results:

```bash
cargo run -p fmine-cli -- forecast journal compare \
  --journal runs/forecast-demo/history \
  --left LEFT_ASSESSMENT_DIGEST --right RIGHT_ASSESSMENT_DIGEST \
  --head LATEST_RETAINED_HEAD --format markdown
```

Replace the digest placeholders with complete hexadecimal values from successful receipts. Both assessments
must use the same cut and outcome selector, with matching frozen issuer, metric/unit, ownership, calendar
period, vintage permission and interval alpha. Members are paired by their frozen public subjects. The
command retains both source selections and pairs numeric outcomes only when their values and complete
publication citations agree. It reads saved journal evidence without sampling a clock, reopening workbooks
or appending records.

The result reports exact rational interval loss on the frozen binary values, expressed as left minus right;
a negative difference favors the left cohort under that loss. The observed mean names its paired population.
Every missing forecast, unresolved outcome and publication mismatch remains visible in the union of subjects.
When every subject has both forecasts and compatible selections, whole-population completion bounds include
unresolved pairs using global loss-difference extrema at the common alpha. A missing forecast, selection
mismatch or unrepresentable calculation makes the corresponding aggregate unavailable. Completion bounds
are arithmetic bounds, not confidence intervals. Registration times and information sets may differ; this
comparison does not establish independent forecasting skill. JSON is available with `--format json`, including
both source admissions, exact numerator/denominator strings and a separate comparison digest.

DESIGN (BD-048/049): add `--score crps` to compare the complete empirical or weighted-empirical predictive
distributions. This retains their exact scenario probabilities and can distinguish forecasts with identical
central interval endpoints. For unresolved pairs, exact completion bounds follow from a sweep over the combined support
atoms: the CRPS difference is linear between atoms and constant beyond both supports. The complete frozen
subject population and identical-publication matching rules still apply. JSON retains the frozen forecasts
and exact weights under a separate CRPS comparison schema and digest. The default interval comparison and
its existing identities are unchanged; neither mode supplies a significance or calibration claim.

The same `--score crps` option also compares two Gaussian forecast populations directly, including their
declared means and standard deviations. Gaussian results use a separate schema and explicitly approximate
numerical values. Their missing-outcome completion range comes from the two tail limits and the possible
crossing of the Gaussian CDFs; it needs no invented finite sample or outcome range. For example, two forecasts
with the same mean and standard deviations 20 and 10 have a left-minus-right CRPS difference of approximately
2.33695 at that mean, while an unresolved outcome allows differences from approximately -5.64190 to 2.33695.
These are conditional analytic extrema evaluated numerically, not certified numerical enclosures or confidence
intervals. Every frozen subject still contributes to the population checks, including unmatched subjects.
Mixed Gaussian/finite populations, intervals and quantile-only forecasts remain unsupported for paired CRPS.
Replaying a comparison preserves both saved assessments and never appends to the forecast journal.

### Compare saved supplied-outcome forecasts

For registered plant forecasts and other cohorts with prospectively frozen target metadata, select the
supplied-outcome path explicitly:

```bash
cargo run -p fmine-cli -- forecast journal compare \
  --journal runs/forecast-demo/history \
  --left LEFT_ASSESSMENT_DIGEST --right RIGHT_ASSESSMENT_DIGEST \
  --targets supplied --score crps --format markdown
```

Both complete cohorts must use Gaussian distributions or both must use finite empirical distributions.
Gaussian comparison retains the original means and standard deviations and uses the same approximate
analytic completion extrema described above, under a separate supplied Gaussian receipt. Finite CRPS
retains its exact rational arithmetic. Matching requires the complete frozen domain, site, horizon,
quantity and unit, equal outcome deadlines, compatible assessment cuts and identical selected values and
citations. Missing forecasts, unresolved outcomes and differing source selections stay visible; a missing
forecast or incompatible selection prevents a whole-population result. Target declarations and citations
remain supplied and unverified. Replay uses the saved evidence and never rereads the original source files
or appends to the journal. Mixed Gaussian/finite populations refuse, including unmatched members.

### Compare saved event forecasts

DESIGN (BD-048): saved supplied-outcome cohorts with prospectively frozen target metadata can also be
compared using the proper binary-event Brier score:

```bash
cargo run -p fmine-cli -- forecast journal compare \
  --journal runs/forecast-demo/history \
  --left LEFT_ASSESSMENT_DIGEST --right RIGHT_ASSESSMENT_DIGEST \
  --targets supplied --score brier --format markdown
```

Both complete cohorts must contain Bernoulli forecasts. Target identity, outcome deadlines, assessment
cuts and full outcome citations must agree before a pair receives an observed score. The difference is
left loss minus right loss, calculated exactly from the original frozen probabilities; zero and one
are valid probabilities. Unresolved events retain their exact possible loss differences at outcomes
zero and one. Whole-population bounds include those events, so a favorable score on the observed subset
cannot silently stand in for the complete cohort. Missing forecasts, incompatible outcome selections
or arithmetic capacity failures make affected aggregates unavailable.

For example, probabilities 0.75 and 0.25 differ in Brier loss by -0.5 when the event occurs and +0.5
when it does not. Before resolution, their difference is bounded by [-0.5, +0.5]. These are arithmetic
completion bounds under the supplied target definitions, not confidence intervals or a calibration verdict.
The command is read-only and preserves existing interval/CRPS receipts and journal history. Brier requires
explicit `--targets supplied`; public-target comparisons retain their existing supported scores.

### Inspect an explicit forecast correction

DESIGN (BD-049, plan §10.3): a complete saved assessment can propose a visible bias and interval
correction for a later, unresolved Gaussian forecast in the same model and declared segment:

```bash
cargo run -p fmine-cli -- forecast journal correction \
  --journal runs/forecast-demo/history --assessment ASSESSMENT_DIGEST \
  --forecast LATER_RAW_FORECAST_ALIAS --head LATEST_RETAINED_HEAD --format markdown
```

The report keeps the raw forecast, every selected training outcome, the fitted correction and the
corrected proposal together. The default `--method multiplicative-log` fits the mean of
`log(actual / raw_mean)`, uses its exponential as the
bias factor, and chooses a scale inflation from the complete empirical residual population at the
assessment's frozen interval level. The inflation floor applies after bias rescaling; a bias factor
below one can reduce absolute interval width. The report shows sample log dispersion and both raw and
corrected training hit counts. These reused training outcomes are not evidence of future calibration.

At least two resolved, strictly positive Gaussian forecast/outcome pairs are required. Model, family,
author role, domain, horizon, site, quantity and unit must match the target exactly. The target must have
been registered after the assessment's evidence cut and must have no recorded outcome. Missing members,
mixed segments, incompatible interval levels and unrepresentable arithmetic refuse. The default
multiplicative method additionally refuses signed or zero means and outcomes.

For the same site observed across successive public reporting periods, select two or more saved
assessments explicitly:

```bash
cargo run -p fmine-cli -- forecast journal correction \
  --journal runs/forecast-demo/history --assessments FIRST_DIGEST,SECOND_DIGEST \
  --forecast LATER_RAW_FORECAST_ALIAS --head LATEST_RETAINED_HEAD --format markdown
```

The series retains every member of every selected frozen cohort and every selected source event. It
requires matching model, full metadata, selector, interval level, public issuer, metric, ownership,
vintage permission and calendar period kind. Public supports advance without overlap; different
quarter lengths and leap years are allowed. The raw target must already have a compatible frozen
public cohort on later support. Repeated reports, revisions of the same cohort, repeated forecasts or
cited observations refuse. Supplied histories retain identical resolution rules and eligible sources.
Parent order is canonical, so reordering the CLI list does not change the result. This is explicit
selection of complete assessments, without a claim that the selected history is complete or independent.

The command reads the saved assessment, leaves the journal unchanged, and supplies no host-clock or
external-time proof. The single-assessment JSON schema remains `fmine.forecast-correction.v1` with its
unchanged COR1/v1 digest. Series use `fmine.forecast-correction-series.v1` and COR2/v1, binding all parent
and target cohort policies. Both have a separate digest and explicit
`unissued_proposal` and `uncalibrated` status. A proposal needs separate prospective registration and
later scoring before it can become part of a forecasting track record.

#### Correct signed and zero-valued forecasts explicitly

For net costs, cash flow or other quantities that can cross zero, select the additive error model.
The method is an explicit choice; a refused logarithmic fit never falls back automatically:

```bash
cargo run -p fmine-cli -- forecast journal correction \
  --journal runs/forecast-demo/history --assessments FIRST_DIGEST,SECOND_DIGEST \
  --forecast LATER_RAW_FORECAST_ALIAS --method additive-residual \
  --head LATEST_RETAINED_HEAD --format markdown
```

The additive method keeps every finite signed or zero observation, fits
`shift = mean(actual - raw_mean)`, and proposes `mean = raw_mean + shift`.
The shift, residuals and sample residual standard deviation carry the target's declared unit.
Inflation uses the complete empirical population of
`abs(actual - (raw_mean + shift)) / (raw_std * z)` at the frozen interval level.
Corrected standard deviation is `inflation * raw_std`, with inflation at least one. A constant
residual never collapses predictive width. Overflow, unrepresentable intervals and insufficient
fitted interval hits refuse. This is a pooled correction with descriptive training coverage;
it supplies no evidence of future calibration or hierarchical fitting.

Both singular and series selectors support the method, with the same complete-population,
metadata, chronology and public-source checks. Additive JSON uses
`fmine.forecast-correction.v2` or `fmine.forecast-correction-series.v2`, separate COR1/v2 or
COR2/v2 digests, and explicit `mean_residual`, `sample_residual_std_dev`, `bias_shift`,
`adjustment_unit` and per-member `residual` fields. Logarithmic output and digest bytes remain
unchanged.

### Register a reviewed correction prospectively

After reviewing the proposal, register a new forecast with an explicit new alias, corrected-model
version, author role and the exact proposal digest:

```bash
cargo run -p fmine-cli -- forecast journal register-correction \
  --journal runs/forecast-demo/history --head LATEST_RETAINED_HEAD \
  --id CORRECTED_FORECAST_ALIAS --forecast LATER_RAW_FORECAST_ALIAS \
  --assessments FIRST_DIGEST,SECOND_DIGEST --expected-proposal REVIEWED_PROPOSAL_DIGEST \
  --model-key corrected-production-v1 --author-role model-reviewer --trust-host-clock
```

Use `--assessment` instead for a single saved training batch. For an additive proposal, include
`--method additive-residual` again when registering; the reviewed digest must match that method.
The default logarithmic registration retains operation v11. Additive registration uses v12 and binds
the method explicitly; replay refuses absent, changed or downgraded method tags. Both remain
uncalibrated and retain the exact reviewed proposal.

The locked writer reconstructs the exact
proposal, checks the expected journal head and proposal digest, and assigns a fresh registration time
before the target deadline. The raw forecast stays immutable. The registered distribution keeps the
raw target's quantity, unit, site, horizon and deadline; the explicit corrected model and author role
are new immutable metadata. The journal retains raw/correction/corrected lineage, every training
parent and the target's source policies. Replay verifies that admission against its historical prefix,
so later outcomes do not invalidate an already admitted correction.

The raw target must already belong to compatible frozen cohorts. Freeze the corrected forecast in its
own cohort before its deadline, preserving the target's source rules, ownership, subject, vintage
permission, eligible sources and interval level. Public corrections cannot receive caller-supplied
outcomes, including before their own cohort is frozen. Resolve and assess them through the ordinary
journal commands. This records an explicit prospective choice; it does not certify review, confer
calibration, alter training history or trigger automatic retraining.

### Issue reports with explicit time and build identity

DESIGN (BD-347): `assure issue` produces the same verified JSON envelope as `assure public`, including its
final newline, and records its exact bytes, Claim inventory, ledger anchor, input manifest, build identity,
generic recipient role and purpose in a local append-only journal. `--output` must name a new file. No command
sends the report or contacts a recipient. The explicit synthetic lane exercises the same issuance protocol.

The owner supplies a pre-existing private key file containing exactly thirty-two raw bytes, with no Unix
group or other access; an all-zero key is refused. `NOW` is a UTC timestamp such as
`2026-11-01T12:00:00Z`; `UNCERTAINTY_NS` is an
explicit bound supplied by the trusted caller. The CLI does not establish clock accuracy. For example:

```bash
fmine reliance init --journal reliance.log --key owner.key \
  --now "$NOW" --uncertainty-ns "$UNCERTAINTY_NS" \
  --max-age-ns 3600000000000 --max-skew-ns 1000000000

fmine assure issue --synthetic --output report.json --journal reliance.log \
  --expected-head "$EXPECTED_HEAD" --key owner.key --role sponsor --purpose 'internal review' \
  --now "$NOW" --uncertainty-ns "$UNCERTAINTY_NS"

fmine reliance check report.json --journal reliance.log --head "$TRUSTED_HEAD" \
  --now "$NOW" --uncertainty-ns "$UNCERTAINTY_NS"
fmine reliance export report.json --output current-copy.json --journal reliance.log \
  --head "$TRUSTED_HEAD" --now "$NOW" --uncertainty-ns "$UNCERTAINTY_NS"
```

Use `--issuer barrick [--through YYYYQn]` instead of `--synthetic` to issue a report from verified registered
documents. The mutation's `EXPECTED_HEAD` is the previously committed head; each successful mutation returns
its successor. A consumer's `TRUSTED_HEAD` must be obtained independently from the release owner. Reading the
head from an untrusted copy of the same journal supplies no authority. Missing trust or time, stale status,
clock rollback and excessive uncertainty produce `unknown` and never authorize current reuse. Historical
`--as-of` inspection also never authorizes reuse, even if the historical status was `current`.

Owner-authorized withdrawal and recall retain the original artifact:

```bash
fmine reliance withdraw "$OUTPUT_DIGEST" --journal reliance.log \
  --expected-head "$EXPECTED_HEAD" --key owner.key --reason 'source correction' \
  --defect source-restated --claim "$CLAIM_ID" \
  --now "$NOW" --uncertainty-ns "$UNCERTAINTY_NS"
fmine recall --journal reliance.log --claim "$CLAIM_ID"
fmine recall --journal reliance.log --revision "$BUILD_REVISION"
fmine recall --journal reliance.log --revision "$BUILD_REVISION" --claim "$CLAIM_ID" --head "$TRUSTED_HEAD"
```

When both selectors are supplied, one read of the pinned journal lists every issuance that matches
the revision or the Claim. An issuance that matches both appears once. Distinct recipient receipts
remain separate even when they carry identical bytes. With `reliance recall`, use `--code-revision`
in place of `--revision`.

DESIGN: withdrawal blocks current reuse while historical bytes still verify. `reliance supersede` links an
issued digest to an existing issued replacement; the replacement's own status must be checked separately.
`reliance refresh` appends an owner-authorized freshness cut. Both require the same key, expected head and
bounded-time arguments as withdrawal. `reliance export` retrieves an existing issuance. Use `assure issue`
for a freshly generated report, or the host-clock `reliance reissue` below to register another recipient
while preserving one selected issuance's producer metadata. Only recorded issuances are recallable.
Recipient roles are `release-owner`, `sponsor`, `reviewer-pool-N` or `agent-session:<hex>`; no personal contact
fields are stored. Build revision is captured at compilation, with `+dirty` when applicable, and the executable
itself is hashed. An unavailable build revision refuses issuance. `robot-docs` lists the complete grammar.
`assure issue` currently requires Linux's executing-image handle so replacing a binary's pathname cannot change
the recorded binary identity. Other platforms refuse issuance explicitly; status inspection and local
retrieval remain available where their existing journal-lock support is present.

The explicit-time grammar above shares report metadata and journal storage with the host-clock grammar
below. Existing `reliance issue`, `reuse` and `recall` commands remain available. Choose one complete grammar
for each invocation; mixing its authority or time flags is a usage error.

### Issue reports with an explicitly trusted host clock

DESIGN (BD-347): a local reliance journal records exact assurance artifacts, their Claim dependencies and
generic recipient roles. A matching file digest proves the bytes still match; current reuse also requires a
fresh status cut and an independently trusted journal head. The default without trusted head/time inputs is
`unknown`. `--trust-host-clock` declares the operator's clock bound, not an external time proof. Possessing the
release key establishes local capability, not human review or regulatory authority.

This Bash example uses an invented report and ignored local files. Generate a private **raw 32-byte** key
(not hexadecimal text), without printing it or overwriting an existing key:

```bash
mkdir -p runs/reliance-demo
(umask 077; set -o noclobber; head -c 32 /dev/urandom > runs/reliance-demo/release.key)
FMINE_REVISION=$(git rev-parse HEAD) # Caller-declared metadata; the running executable is hashed separately.
cargo run -p fmine-cli -- reliance init --journal runs/reliance-demo/journal \
  --release-key runs/reliance-demo/release.key --release-role release-owner
```

Retain each successful mutation's returned `payload.journal_head` through an independently trusted channel.
Supply that trusted value below; reading a head from the journal being checked cannot authenticate it.

```bash
FMINE_HEAD=REPLACE_WITH_INDEPENDENTLY_TRUSTED_INIT_HEAD
cargo run -p fmine-cli -- assure public --synthetic --journal runs/reliance-demo/journal \
  --release-key runs/reliance-demo/release.key --head "$FMINE_HEAD" --trust-host-clock \
  --recipient-role reviewer-pool-1 --purpose review --code-revision "$FMINE_REVISION" \
  --output runs/reliance-demo/report.json

FMINE_HEAD=REPLACE_WITH_INDEPENDENTLY_TRUSTED_POST_ISSUE_HEAD
FMINE_DIGEST=REPLACE_WITH_RETURNED_ISSUANCE_OUTPUT_DIGEST
FMINE_ISSUANCE=REPLACE_WITH_RETURNED_ISSUANCE_ID
cargo run -p fmine-cli -- reliance check --journal runs/reliance-demo/journal \
  --head "$FMINE_HEAD" --trust-host-clock --digest "$FMINE_DIGEST" --artifact runs/reliance-demo/report.json
cargo run -p fmine-cli -- reliance reissue --journal runs/reliance-demo/journal \
  --release-key runs/reliance-demo/release.key --head "$FMINE_HEAD" --trust-host-clock \
  --artifact runs/reliance-demo/report.json --output runs/reliance-demo/sponsor-copy.json \
  --source-issuance "$FMINE_ISSUANCE" --recipient-role sponsor --purpose review

FMINE_HEAD=REPLACE_WITH_INDEPENDENTLY_TRUSTED_POST_REISSUE_HEAD
cargo run -p fmine-cli -- reliance reuse --journal runs/reliance-demo/journal \
  --head "$FMINE_HEAD" --trust-host-clock --artifact runs/reliance-demo/report.json \
  --output runs/reliance-demo/working-copy.json
cargo run -p fmine-cli -- reliance withdraw --journal runs/reliance-demo/journal \
  --release-key runs/reliance-demo/release.key --head "$FMINE_HEAD" --trust-host-clock \
  --digest "$FMINE_DIGEST" --defect code-defect --all-claims \
  --reason "All report statements require review after a producer defect"

FMINE_HEAD=REPLACE_WITH_INDEPENDENTLY_TRUSTED_POST_WITHDRAWAL_HEAD
cargo run -p fmine-cli -- reliance recall --journal runs/reliance-demo/journal \
  --head "$FMINE_HEAD" --code-revision "$FMINE_REVISION"
```

Replace each head/digest/issuance placeholder with its full 64-character lowercase hexadecimal value. The revision is
a full 40-character Git SHA declared by the caller. Use `--issuer barrick` instead of `--synthetic` to issue a
registered public report. Relative paths use `--workspace`; all new artifact paths must be unused.

With `assure public --output`, `--format json|markdown` controls both the saved artifact and the separate stdout
receipt, defaulting to JSON. `reliance issue` remains available; only that command accepts `--artifact-format`
to select the stored format independently. The explicit-time `assure issue` always stores the JSON report;
its `--format` selects only the receipt rendering. Each issuance and recall entry exposes `issuance_id`, the
BLAKE3 digest of the canonical issuance record; explicit-time entries also retain the equal `issuance_digest`
field. This identifies one producer/recipient record; `output_digest` identifies the exact report bytes, and
`journal_head` identifies the status history to pin independently.

`reissue` checks the selected issuance's exact artifact and current status before creating another recipient
copy or appending its record. It preserves the original code revision, executable digest, input manifest,
Claims, anchor, lane and taint; only recipient, purpose and issuance time change. Its new issuance appears in
recall. A wrong key, missing or stale trust, withdrawn/superseded output or unknown issuance refuses before
creating the destination. It does not rerun the report or attest a new build identity.

The default freshness window is 300 seconds with a declared clock-skew bound of 1,000 ms, configurable at
`init`. An authorized `refresh` appends a fresh status cut using the same key/head/clock options; withdrawals
remain effective. `supersede` additionally takes `--digest` and `--replacement`, both already recorded outputs.
After withdrawal or supersession, current reuse refuses even while the original bytes still verify.
For scripts that only need the current-use gate, add `--require-current` to the host-clock form
`reliance check --digest ...`; denied reuse exits 3 and retains the full status diagnostics.
`reliance check --digest ... --as-of YYYY-MM-DDTHH:MM:SSZ` reads historical status
under the same fresh head/clock inputs and always reports `current_reuse_allowed: false`. It cannot be combined
with `--require-current`. Checking an artifact without trust inputs still verifies its original bytes, while
reporting reliance as unknown. Special files and symlinks are refused before opening them; issuance and reuse
create private files and sync their parent directories as well as their contents.
Withdrawal requires `--claims clm_…,clm_…` or an explicit `--all-claims` declaration when every statement is affected.
`reuse` makes a gated local copy without recording a new issuance. `recall --claim clm_…` or the revision query
lists recorded issuances only; no command claims delivery or contacts recipients. Ordinary stdout emissions,
including shell redirection, and other report families remain unregistered. External copies are not tracked.
If artifact creation succeeds but the final journal append fails, no confirmed new issuance receipt or recipient
registration exists. Retain any destination artifact and resolve the journal before using that copy; an earlier
issuance of the same digest may still be current.

### Export evidence challenges

```bash
cargo run -p fmine-cli -- assure challenges --issuer barrick --through 2026Q2 > challenges.json
cargo run -p fmine-cli -- assure challenges --issuer barrick --through 2026Q2 --format markdown > challenges.md
```

DESIGN (BD-349): these packets turn visible AISC and Mine Stats exceptions, including joint inconsistencies,
into cited review material. Each preserves the original finding, source filenames and hashes, displayed values,
Claim references, checked arithmetic, correction alternatives and the evidence needed to close the question.
Packet ids and a packet-set digest bind their content separately from the unchanged assurance root. They are
internal-review drafts: human checks remain unfilled and external use remains disabled. Cross-vintage packets
retain the earliest, previous and current canonical assertions, both comparison results and any applicable
verified note. Periods, units and ownership bases remain distinct. The renderer rechecks the classifications
against the canonical comparison engine before exporting them. On the registered corpus through 2026Q2,
all nine known unexplained changes and all 60 ownership-conflict findings appear once in the exported packets;
E474 retains both the original 1,479 and later 1,474 USD/oz assertions with their source cells. Disclosed-only
changes and non-comparable region boundaries stay in the assurance report. Use `--synthetic` in place of the
issuer selector for an invented known-answer demonstration.

Identity-transition packets additionally preserve corrected, broken or reclassified AISC calculations across
releases, including a change in classification with identical printed values. They keep the original states,
operands, certificates and source Claims for both appearances, and request the evidence or inclusion rule that
explains the transition. Ambiguous earliest releases retain every assertion with no selected first assertion.
Transition classifications and chronology are rechecked against the canonical identity ledger before export.

`assure challenges --issuer barrick --through 2026Q2` also exports `mine_stats_identity_transition` packets
for corrected, broken and reclassified Mine Stats calculations. Each retains the earliest registered sources,
previous bound identity and current identity, plus competing assertions from intervening ambiguous releases.
Recorded missing inputs and original refused or unresolved states keep their typed reasons. The exporter
rechecks the complete history, registered subject-label interpretation and cited source operands. These
findings supply review questions, with no issuer pass score or selection of a true vintage.

PDF transcription conflicts also render as packets when the local two-reader transcription registry is present.
Run `assure challenges --issuer barrick` without `--through` to include that document evidence; the existing
quarter-bounded assurance snapshot excludes PDF transcriptions. Each packet retains the agreed printed tokens,
page, table, row and column labels, units, ownership basis, period, reader roles and verified document hashes.
The exporter recomputes the rounding-convention comparison before reporting a numerical conflict. Incompatible
quantity contexts are reported separately and never treated as evidence that two comparable numbers disagree.
Neither assertion is chosen as correct, and a later document is not assumed to be an issuer correction.

### Calculate guidance completion requirements

```bash
cargo run -p fmine-cli -- guidance completion --synthetic
cargo run -p fmine-cli -- guidance completion --issuer barrick --site north-mara --through 2026Q2 --as-of 2026-10-31
cargo run -p fmine-cli -- guidance completion --issuer barrick --site north-mara --through 2026Q2 --as-of 2026-10-31 --format markdown
```

DESIGN (BD-342): the public command requires registered, hash-verified documents and two agreeing reader
entries in the local, ignored `registries/transcriptions/<issuer>.toml`. Use the existing transcription schema,
an annual period such as `2026FY`, and an explicit ownership basis (`100%` or `attributable:n/d`). Supported
quantity suffixes after `guidance_<site_key_with_underscores>_` are:

| Metal / selected metric | Production suffix and unit | Cost suffix and unit | Additional cost basis |
|---|---|---|---|
| Gold | `production_koz`, `koz` | `aisc_usd_per_oz`, `usd_per_oz` | `;aisc=issuer-reported-per-sold-oz` |
| Gold / `--metric tcc` | `production_koz`, `koz` | `tcc_usd_per_oz`, `usd_per_oz` | `;tcc=issuer-reported-per-sold-oz` |
| Copper | `production_kt`, `kt` | `aisc_usd_per_lb`, `usd_per_lb` | `;aisc=issuer-reported-per-sold-lb` |
| Copper / `--metric c1` | `production_kt`, `kt` | `c1_usd_per_lb`, `usd_per_lb` | `;c1=issuer-reported-per-sold-lb` |

Both guidance rows must come from the same latest eligible registered document and identify one metal family.
Missing, conflicting or mixed-family evidence refuses; no real guidance values are bundled in the code.
For a copper site with this evidence, use the same command with its site key, such as `--site lumwana`.

DESIGN (BD-342): `--metric aisc` is the default. Select `--metric c1` to calculate copper C1 completion
from the registered C1 guidance and the Mine Stats C1 row. For example, with the corresponding evidence:

```bash
cargo run -p fmine-cli -- guidance completion --issuer barrick --site lumwana --through 2026Q3 --as-of 2026-11-20 --metric c1 --format markdown
```

C1 and AISC remain distinct typed definitions despite sharing USD per sold lb. A missing or disputed C1
assertion refuses; AISC cannot replace it. Historical windows likewise require original C1 observations.
The C1 JSON report uses `fmine.guidance.completion.v2`, `cost_metric: "c1"`, and C1-labelled requirements,
frontiers and historical witnesses. Existing AISC reports retain their v1 schema and interpretation.
Signed C1 net credits use the same exact endpoint arithmetic and separate sales assumption as AISC.

Select `--metric tcc` for gold total-cash-cost completion, using the corresponding registered guidance
and original-quarter Mine Stats TCC observations:

```bash
cargo run -p fmine-cli -- guidance completion --issuer barrick --site north-mara --through 2026Q3 --as-of 2026-11-22 --metric tcc --format markdown
```

The command requires the evidence described in the table above. TCC and AISC retain separate definitions,
source rows, Claim identities and spending/rate fields even though both are expressed per sold ounce.
Missing TCC guidance or YTD actuals refuse; missing historical TCC remains an explicit excluded window.
An AISC observation cannot fill either gap. Signed TCC net credits retain their exact bounds and the
same separately declared sales continuation. TCC reports use `fmine.guidance.completion.v3` with
`cost_metric: "tcc"`; existing AISC and C1 report versions remain unchanged. The technical scenario
comparison still concerns production only and does not establish joint production/TCC feasibility.

The result reports exact remaining production and a spending/rate frontier for the selected cost metric.
Cost rates use summed costs and sold metal; they never average quarterly rates or treat production as sales. Copper production stays in kt;
sales use million lb and rates use USD per sold lb. Explicitly labelled copper sales in kt are converted by
the declared exact rule `million_lb = kt × 100000000 / 45359237`, retaining the original source Claim and
the complete displayed rounding interval. The adapter accepts the registered site-sales labels only and
refuses competing sales rows. Consequently USD/lb times million lb gives USD millions directly; gold's
USD/oz times koz retains its separate division by 1000. Remaining sales explicitly assume
the preceding year's sales for the same remaining months, with source Claims and rounding intervals retained.
Net AISC may be negative, zero or cross zero within its rounding interval. The exact spending bounds consider
every sales/rate endpoint combination, including by-product credits. Physical production remains nonnegative,
and every sales interval must stay strictly above zero. Signed costs keep their declared metric definition.
The report also tests completion jointly against every usable contiguous historical quarter window of the
remaining duration, including windows crossing a year boundary. Production, sales and AISC come from each
quarter's own original release before the guidance year; later comparatives cannot replace a missing original.
The **T1 historical comparison** keeps each quarter's sales and costs coupled. Separate best-case production
and cost ranges cannot establish a feasible result. A positive result includes an independently checked exact
replay; an exclusion includes checked certificates and applies only to those historical windows under the
declared sales assumption. Missing or incompatible windows have explicit reasons, and no usable history stays
**T3 for the historical comparison**. Solver limits remain indeterminate.

A separate **T2 technical production comparison for gold or copper** binds the remaining requirement to a registered
`technical_report` PDF and three agreed, page-cited inputs. Use these quantity keys and units, with site
hyphens written as underscores:

| Quantity key | Unit | Meaning |
|---|---|---|
| `technical_<site>_remaining_dry_feed_mt` | `dry_mt` | Million dry metric tonnes over the remaining months |
| `technical_<site>_head_grade_g_per_t` | `g_per_dry_t` | Gold head grade per dry metric tonne |
| `technical_<site>_head_grade_percent` | `percent_dry_mass` | Copper mass as a percentage of dry feed; use instead of the gold grade row |
| `technical_<site>_recovery_percent` | `percent` | Recovery of the selected metal in explicit percent units |

All three rows must come from the same latest eligible document and declare the same basis:
`100%;scenario=declared_upper_bound`, `100%;scenario=plan`, or `100%;scenario=nameplate`.
For copper, append `;metal=copper` to every row's basis. Copper grade and recovery percentages divide by
100 explicitly; dry Mt times both fractions times 1000 gives copper kt. The gold calculation retains
the statutory troy-ounce conversion and produces koz. Physical factors from different metals cannot mix.
Their period must be the exact remaining support: `YYYYQ2-Q4` after Q1, `YYYYH2` after Q2, or `YYYYQ4`
after Q3. Full-mine inputs are converted exactly; the guidance ownership share scales production only.
No annual rate, average grade or life-of-mine figure is silently converted into a remaining-period bound.
Declared upper boundaries are exact; printed plan/nameplate points retain their rounding intervals.
The output includes the scenario production ceiling and optimistic required grade with exact Claims and
citations. Plan/nameplate comparisons remain conditional, and no T2 result supplies a joint production/AISC
witness. Missing, altered, disputed or inapplicable optional technical evidence gives a named **T3 technical
result** while preserving the arithmetic requirements and historical comparison. Newer incomplete inputs
cannot silently fall back to an older complete report. The synthetic command exercises the positive T2 path.
Copper reports its ceiling in kt and its optimistic required grade as a fraction of dry feed mass.
DESIGN known answer: 10 Mt at 0.5% copper and 90% recovery yields a 45 kt full-mine ceiling, or 36 kt at
an explicit 80% ownership share. These invented values illustrate the conversion; they are not issuer data.
The same production-only technical comparison applies alongside either selected copper cost definition;
it does not establish joint production/C1 feasibility or a probability of meeting guidance.

The report includes the guidance vintage, as-of selection and all source hashes. Each workbook uses its cited
publication date, with the registered retrieval upper date as a fallback where publication is unstated. Later
files are filtered before reading; missing eligible YTD inputs still prevent a completion calculation.
JSON preserves exact Claims,
source-quarter witnesses and certificates; Markdown presents requirements, comparison results and citations.
Its content digest creates no forecast registration or ledger certificate, and neither comparison gives a
probability or physical-impossibility conclusion. A real issuer's T2 result still needs applicable registered
technical-report evidence; this implementation does not bundle or invent those inputs. Prospective forecast
registration and the remaining BD-342/M0 acceptance gates stay open.

For a separately selected explicit upper-limit document, use `--capacity-document` and the schema below.
Its result appears alongside the automatic registered scenario; each retains its own input interpretation.

#### Add an explicit physical production ceiling

```bash
cargo run -p fmine-cli -- guidance completion --issuer barrick --site north-mara --through 2026Q2 --as-of 2026-10-31 --capacity-document Mine-technical-report.pdf --format markdown
```

DESIGN (BD-342): the optional `--capacity-document` selects a registered `kind = "technical_report"`
document. The filename above is illustrative; no new issuer facts or document values are bundled. Its bytes
and SHA-256, publication date at or before `--as-of`, and two agreeing readers are checked before use.
All three quantities must appear in that same document, for the selected mine and exactly the remaining
calendar-month period (for example `2026-07/2026-12`):

| Quantity key suffix after `capacity_<site_key_with_underscores>_` | Unit | Meaning |
|---|---|---|
| `remaining_dry_feed_mt` | `dry_mt` | Maximum remaining dry feed, in million metric tonnes |
| `head_grade_g_per_t` | `g_per_dry_t` | Upper gold head grade, grams per dry metric tonne |
| `recovery_fraction` | `fraction` | Upper gold recovery, greater than zero and at most one |
| `head_grade_percent` | `percent_dry_mass` | Upper copper dry-mass grade; replaces the gold grade row |
| `recovery_percent` | `percent` | Upper copper recovery; replaces the gold recovery row |

Gold rows require basis `100%;bound=explicit-upper;metal=gold`; copper rows require
`100%;bound=explicit-upper;metal=copper`. Each row has a single explicitly stated upper value,
and a printed locator label identifying a maximum, upper limit or at-most bound. Ordinary forecasts,
average grades, undeclared percentages, wet tonnes and annual nameplate values are not silently converted into
remaining-period physical limits. Missing, conflicting, incompatible or late evidence refuses the requested
capacity comparison.

The **T2 production-ceiling comparison** multiplies the explicit full-mine limits, uses the exact gold
troy-ounce or copper Mt-to-kt conversion and applies the guidance's stated attributable share when needed. It reports the
optimistic maximum production and required head-grade interval, with canonical Claims and citations.
A requirement above that optimistic ceiling is excluded by the stated limits. **Not excluded** establishes
neither simultaneous attainability of the maxima nor production-cost feasibility. Already delivered
requirements stay separately labelled. No probability, mine valuation or technical-report certification is
inferred. JSON binds the unchanged arithmetic/history report and the capacity report in one composite digest;
Markdown presents both sections. Full BD-342/M0 empirical and acceptance gates remain open.

### Assess guidance at an explicit evidence cut

```bash
cargo run -p fmine-cli -- track-record --issuer barrick --as-of 2026-11-01 --json
cargo run -p fmine-cli -- track-record --issuer barrick --site north-mara --as-of 2026-11-01 --format markdown
cargo run -p fmine-cli -- track-record --issuer barrick --site north-mara --as-of 2026-11-01 --price-subject barrick --format markdown
```

DESIGN (BD-341): `--as-of` selects a separate evidence-cut report, preserving the retrospective command and
its `--synthetic` demonstration above. It uses the same registered workbooks and local two-reader PDF
transcriptions. It keeps every registered guidance vintage, selects the earliest
agreed guidance for each site, fiscal year, metric and ownership basis, and compares it with the matching
annual outcome. A later comparative is displayed separately and cannot replace a missing first publication.
Divested, withheld and unavailable outcomes remain in the denominator with their reasons.

The quantities and basis declarations are the same as the retrospective report. Ownership, units, scope,
source hashes and exact source-cell anchors are checked before scoring. When original publication timing
is unestablished, the registered retrieval date is used conservatively. `--through` and `--as-of` are
mutually exclusive; neither invents an external timestamp proof.

The workbook publication cut is applied before opening source files. A future workbook remains visible
as an excluded registry declaration, but its absence or changed bytes cannot alter the historical report
or either report digest. Every eligible workbook still has to pass its registered size and hash checks.

The report gives exact range-normalized misses, their direction, source-rounding ambiguity, observed hit
rates and bounds that retain unresolved outcomes. Its Clopper–Pearson reference interval is explicitly
conditional on independent Bernoulli hits; common year or site shocks are not modelled. Guidance ranges
have no inferred probability level. The report is descriptive and makes no calibration or site-ranking
claim. Base cost comparisons remain unconditional on price: a miss alone does not establish an operating failure.
AISC rows add the same cited price sensitivity as the retrospective report, assessed separately against each
selected first-published and latest registered outcome. Annual royalty evidence must come from that outcome's
own release. Only price documents available by the cut can contribute; the quarterly population ends at the
last completed quarter within 2024Q1–2026Q2. Missing historical members remain explicit, even when their source
is unavailable. Site prices are the default; `--price-subject` explicitly selects and labels a proxy.

Each row retains its page or cell citation and file hash. The deterministic payload uses
`fmine.guidance.track-record.as-of.v1`, distinct from the retrospective `fmine.guidance.track-record.v1`.
The report retains its base comparison digest as `comparison_digest`; the top-level `digest` binds that
comparison and both price assessments. Coverage describes the registered transcription population; the
complete historical data gate, causal cost attribution and cluster-aware inference remain open. Source
documents and real transcription rows remain outside git.

### Compare Lumwana recovery with its historical grade relation

```bash
cargo run -p fmine-cli -- recovery gap --synthetic
cargo run -p fmine-cli -- recovery gap --issuer barrick --through 2026Q2 > recovery.json
```

The command fits two descriptive models to the annual head-grade and recovery observations in the
2013–2022 part of the Lumwana site-visit presentation's Appendix A, then compares both with the registered
quarterly Mine Stats. M-a holds implied tails grade constant; M-b fits a line relating implied tails grade
to head grade. Both use `tails = head_grade × (1 − recovery/100)`, with grade and recovery explicitly in
percent units. Their calculations and rounding propagation live in the
[recovery metric kernel](crates/fmine-metrics/src/recovery.rs).

The synthetic command runs without external data. To use the Barrick command:

1. Fetch the registered workbooks with `bash repro/barrick/fetch.sh`.
2. Download `Lumwana_Site_Visit_25092025.pdf` and `Barrick_AIF_2025.pdf` from their `[[document]]` URLs in
   [the source registry](registries/sources/barrick.toml), placing them in each row's registered `dir`.
   The command verifies their byte counts and SHA-256 digests. The workbook fetch script does not fetch PDFs.
3. Supply the two agreeing reader entries in the local, ignored `registries/transcriptions/barrick.toml`.
   Each annual head-grade and recovery field must cite the presentation's printed page 39, table
   `Appendix A: Past Production Records for Lumwana`, year row and printed column. The separate ownership
   entry cites PDF page 38 (printed page 37), table `Copper Mineral Reserves`, row
   `Lumwana surface (100%)`, column `Based on attributable tonnes`. The
   [public recovery contract](crates/fmine-public/CONTRACT.md) specifies the quantity keys, units and support;
   the [transcription schema](crates/fmine-registry/src/transcriptions.rs) defines the entry fields.

Only source metadata and hashes are committed. Historical row values and PDFs remain local while
OPEN-R7-1 is unresolved. Missing or conflicting evidence produces a typed refusal; the real command never
substitutes synthetic inputs.

For every available quarter, the report retains the earliest registered visible workbook appearance and
prints both models' expected recovery, signed gap in percentage points, implied copper difference in kt,
and that difference as a fraction of reported production. A fraction can be multiplied by one hundred to
express it as a percentage. The original source Claims, PDF citations, ownership interpretation and model
limitations accompany the results. An unusable quarter remains in the report with its refusal; a later
comparative does not replace it. The available 2023 observations are explicitly labelled as comparative
appearances in the 2024 releases, rather than first-published 2023 results.

The exact rational points have conservative enclosures over the declared input-rounding boxes. These bounds
do not assert statistical coverage. The fit also distinguishes the descriptive residual sample SD, using
`SSE/(n−1)`, from the conventional regression residual-error SD, using `SSE/(n−2)`; their square-root bounds
cover numerical evaluation only. The models omit ore type, grind, throughput effects and concentrate mass
pull, and apply annual training to quarterly observations. Operational attribution, recoverable production
and forecasts remain outside this output.

#### Apply explicit copper-price scenarios

DESIGN (bd-srqc): repeat `--price SCENARIO=USD_PER_LB` to value each signed quarterly model difference
under named constant nominal price assumptions. These example prices are illustrative declarations:

```bash
cargo run -p fmine-cli -- recovery gap --synthetic \
  --price low=4.00 --price high=5.50 --format markdown
cargo run -p fmine-cli -- recovery gap --issuer barrick --through 2026Q2 \
  --price low=4.00 --price high=5.50 --json
```

Both models and every declared scenario retain exact USD-million points and all input-rounding bounds.
The conversion uses the statutory avoirdupois pound, keeps negative and cross-zero differences, and
retains the original full-site quarter. For an independent unit example, `0.45359237 kt` is exactly one
million pounds, so USD 4/lb gives USD 4 million. This is a hypothetical gross metal-value sensitivity;
it does not estimate recoverable copper, sales revenue, profit or monetary downside and is not annualized.

The `fmine.recovery.price-sensitivity.v1` payload embeds the unchanged recovery report and base digest,
plus canonical price declarations and derived Claims with their parent identities and source anchors.
Scenario names are unique; up to sixteen nonnegative plain decimal prices are accepted, including zero.
No price is fetched or inferred. Reordering scenarios keeps output bytes unchanged, while changing a price
changes the sensitivity digest. Unusable quarters remain explicit refusals with the full result population.

**`--through` limits workbook releases for a retrospective comparison.** The command still reads the current
verified historical model documents, so the bound does not establish what was knowable at that earlier date.
Omit it to use all registered workbook releases. The payload's `fmine.recovery.gap.v1` digest binds the model,
source Claims and results; the CLI envelope has no ledger anchor or certificate. An unbounded
`assure public --issuer barrick` run also includes the optional `recovery` section when these transcriptions
are supplied. The existing bounded assurance command continues to skip PDF transcriptions.

---

## TL;DR

**The problem.** Mining runs on single numbers. A reserve is one tonnage at one grade, and a plan is one schedule.
A grade-control model silently replaces the resource model it was meant to test. Reconciliation factors are
reported but rarely attributed. Capex overruns average about +14%, with about half outside the claimed ±15%
(plan §1). The shocks that actually moved capital in 2025–26 sit outside single-entity spreadsheet models:
- host-state disputes and the loss and return of control of a mine;
- asset exits;
- JV disputes;
- an IPO carve-out.

**What already exists.** The methods are known: geostatistics, pit optimisation, metallurgical accounting,
Bayesian search and sequential testing. The enterprise systems are mature: ERP, fleet management, geological
modelling and mine planning.

**What nobody has composed.** One evidence substrate in which each of those numbers is a `Claim`:
- with its support and evidence class;
- with a calibration record and a typed unknown-unknown term;
- frozen and scored when it is a forecast;
- carried through reconciliation, accounting and the capital decision without losing any of that.

**FrankenMining** is that substrate and the engines that use it. It is written in Rust on the
[asupersync](https://github.com/Dicklesworthstone/asupersync) runtime. It reuses the
[FrankenSuite](https://github.com/Dicklesworthstone) siblings: frankensim for geometry and solvers, and
franken_accounting as the book of record. At a company that already runs an ERP, the ERP stays the statutory
ledger and franken_accounting reconciles to it.

---

## Alongside your systems, and a nerve centre for agents

A major miner has spent years, and often hundreds of millions of dollars, on SAP S/4HANA or another ERP, fleet
management, historians, laboratory systems and geology and planning tools. FrankenMining is designed to sit beside
them, not to replace them (plan §1.5, NONGOAL-001).
- **Read-only connectors.** ERP extracts (flat file, IDoc or OData), content-hashed fleet and historian snapshots,
  and modelling-tool exports. Nothing writes back to a transactional or control system.
- **The ERP stays the ledger.** franken_accounting rebuilds the ERP's trial balance from extracts and must agree
  with it, and every difference is a cited register item. Estimates that move money reach the controllers as
  workpapers for entries they post in their own ERP.
- **Incremental adoption.** The public demonstration needs no system access. A pilot needs a handful of read-only
  extracts, and each further source is one more registered dialect, never a migration.

On top of those systems, FrankenMining is designed to be the **agentic nerve centre**: the one place AI agents read
the operation from (plan §1.6).
- **One typed model of the business.** Sites, ventures, ore, metal, costs, plans, forecasts and decisions are typed
  Claims with units, ownership basis and provenance.
- **A robot-first surface.** One JSON envelope, typed refusals, `next_actions` and `robot-docs`, also served over
  MCP.
- **Safe by construction.** Agents read and prepare, and humans authorize. Agent forecasts are frozen and scored
  like anyone's, so trust in an agent is earned on its record.

The ERP keeps running the transactions. People and agents get one legible, checked and cited view of the business.

---

## How it knows what it knows

- **The universal Claim.** Every number that crosses a crate boundary is a Claim (INV-001). It carries:
  - support: point, interval, composite, block or SMU, and larger mining and accounting units;
  - evidence class: measured, derived, modelled (calibrated or not), elicited, transferred, assumed or asserted;
  - knowledge state and calibration flag;
  - validity domain;
  - provenance down to a sheet cell or a truck ticket;
  - exactly one admissible **unknown-unknown term**. There are three forms: a reference-class ε-contamination, a
    catch-all hypothesis with a reset floor, or a flip margin whose probability is typed as *not stated*.

  No probability is fabricated.
- **Known knowns, known unknowns, unknown unknowns.** A layered epistemic stack keeps:
  - what is measured;
  - what is modelled with a calibration record;
  - what is modelled without one;
  - what lies outside every model.

  An executive sees them on one page (plan §9).
- **Register before resolve.** Forecasts are hashed before their outcome exists and scored by proper rules after.
  Calibration is reported per family, segment and author, whether model, person or agent (§10). Anytime-valid
  monitors watch for drift: coverage e-processes, and a sequential PIT along the mining front that alarms in
  months rather than years (GB-08).
- **Refuse, never plug.** Conservation failures, unit or basis mismatches, averaging across supports and assay
  look-ahead are typed refusals (`FMINE-REF-*`), never silently clamped numbers.
- **Four time axes.** Every record carries:
  - when the physical state held;
  - when it was sampled;
  - when the result became visible to a decision-maker;
  - when the ledger committed it.

  A backtest therefore never sees an assay before its certificate existed (INV-016).

---

## Subsystems

| Subsystem | What it does | Plan |
|---|---|---|
| **Bedrock** | Append-only authority cells, content-addressed objects, certified sync, asupersync regions | §26 |
| **Plumb** | Claims, evidence classes, KK/KU/UU, the calibration ledger, surprise monitors | §7–§10 |
| **Lodestar** | Exploration: thinned point processes over exploration effort, typed negative evidence, drill-portfolio VOI | §11 |
| **Corebox** | Drilling, sampling theory, QA/QC as sequential evidence, assays | §12 |
| **Strata** | The subsurface belief ledger: regenerable, seeded realizations at a declared support | §13 |
| **Highwall** | Rock mass, slopes, ground control, TARP automata, pore-pressure sensitivity | §14 |
| **Pushback** | Plans with a three-gap certificate (optimization, sampling, calibration); ore mix at best unit cost | §15 |
| **Headframe** | The read-only operations twin: drill and blast, load and haul, autonomous-haulage queueing, energy | §16 |
| **Crucible** | Comminution, flotation, leach, refractory circuits, residence-time deconvolution, metallurgical accounting | §17 |
| **Freeboard** | Tailings evidence state (never "safe"), GISTM traceability, water balance, ARD, closure | §18 |
| **Muster** | Rosters, fatigue, critical-control verification, driver-based labour budgets | §19 |
| **Touchstone** | Reconciliation as a joint posterior over the material-flow graph; F-factors as posteriors | §20 |
| **Bullion** | Metal accounting over franken_accounting; AISC, AIC, C1, GEO and reserve replacement as versioned definitions | §21 |
| **Helm** | DecisionCards; one `CapitalProgram` over a shared scenario index, JV waterfalls, juniors and deal structures | §22–§23 |
| **Hallmark** | Resource and reserve register, QP/CP attestation, JORC/NI 43-101/S-K 1300 renderers | §24 |
| **Portal** | Vendor formats, CRS, quarantine on import, the public-filings lane | §32 |
| **Adit** | Robot CLI, daemon, MCP, TUI and reports | §30 |
| **Testpit** | Synthetic-truth mines and districts, pinned oracles, hindcasts, the offline verifier | §33 |

---

## The four claims

| Claim | Meaning | What establishes it |
|---|---|---|
| **Parity** | A published number or reference tool is reproduced from the same inputs | Pinned oracle fixtures; public filings |
| **Known answers** | Seeded truth is recovered on synthetic data, with calibrated intervals | `fmine-gen` replicates and coverage |
| **Reconciliation** | Forecasts agree with mined and processed reality, scored after the fact | The calibration ledger |
| **Performance** | A workload meets a target on named hardware | A benchmark with machine, data size and spread |

They are never averaged into one number. Reproducing a published AISC does not show the AISC is right. Recovering
a synthetic deposit does not show a real one behaves like the generator.

---

## Architecture

```text
 soil, geophysics, drilling ─► Lodestar ─► Corebox ─► Strata (belief ledger, regenerable projections)
                                                        │
                                  Highwall ◄────────────┤
                                                        ▼
 FMS, historian, LIMS exports ─► Headframe ─► Pushback (plans with three-gap certificates)
                                     │            │
                                     ▼            ▼
                                 Crucible ──► Touchstone (reconciliation posterior) ─► Bullion ─► franken_accounting
                                 Freeboard       Muster                                 Hallmark (register)
                                                   │
                     Helm: DecisionCards and the CapitalProgram over one scenario index ─► the board

 Plumb (Claims, KK/KU/UU, calibration ledger, monitors) and Bedrock (ledger, sync, runtime) sit under all of it.
```

Dependencies point downward only, checked by `xtask check-layers` from the first commit (GATE-LAYERS-00):

```text
T   Testpit: verification; reaches anything, depended on by nothing
U   Adit surfaces: fmine, fmined, fmine-mcp, fmine-tui
V   services and adapters: importers, projections, the franken_accounting subprocess
E   engines: seeded tiles and solvers; no IO, no clock
K   domain kernels K0–K4: pure functions under Cx<cap::None>
S1  runtime and authority: asupersync regions, ledger, CAS, sync
S0  substrate: std-only types and durable formats (FMT-*)
```

The design has hard boundaries:
- No process holds a write path to plant or fleet control (INV-011).
- Four envelope flags are false in every output and cannot be set: `reserve_disclosure_claim`,
  `execution_authorized`, `geotechnical_signoff` and `regulatory_compliance_claim` (INV-002).

---

## The wedge: Guidance & Reserve Assurance

The wedge pass (Brenner B5) tested seven candidate first products. The one that is useful with **no data** and decisive
with **some data** is assurance of the numbers behind guidance and disclosure: AISC, GEO, reserve replacement and
grade and recovery by site (plan §37.1).

- **M0, Public Mirror plus Spine (Nov 2026–Jan 2027).** `fmine assure public --issuer barrick` will:
  - reproduce every per-site value in Barrick's published quarterly Mine Stats workbooks (2024Q1–2026Q3),
    each cell cited by `<file-period>:<Sheet>!<Cell>` and file hash;
  - reproduce every cut-off grade stated in a technical report;
  - keep a discrepancy register;
  - hash FY2026 per-site forecasts, with 80% intervals, *before* the February 2027 release.

  Its gate, GATE-BULL-01, has three parts (plan §21.6): every numeric cell in a named denominator extracted equal
  to the published value against an independent read; every identity instance placed in one of five states; and
  issuer consistency across vintages. Zero uncited numbers and byte-identical reruns still apply.
- **M1–M2.** Synthetic truth, reconciliation known answers, then a site assurance pilot in shadow mode: the
  12-month demonstrator.
- **M3–M6.** Group metric and reserve assurance with the accounting bridge. Then exploration and capital
  allocation, multi-site rollout with a tailings evidence state, and planning under calibrated uncertainty.

The program gate at month 12 re-scopes everything if no executive meeting has cited a FrankenMining number or
card (§34.5).

---

## Explain an AISC change between selected quarters

DESIGN (BD-333). Select two original quarterly releases to inspect the source-bound cost bridge:

```bash
cargo run -p fmine-cli -- metrics waterfall --issuer barrick \
  --from 2026Q1 --to 2026Q2 --site "North Mara" --format markdown
```

The selection also accepts Q4 to the following Q1, or quarters in nonadjacent years. Omit `--site`
to retain every subject observed at either endpoint, including named refusals when its counterpart
is missing. The ordinary assurance report continues to use its same-quarter year-on-year population.

The bridge uses each selected quarter's own registered AISC and Mine Stats workbooks. Earlier original
Mine Stats releases from the selected years support the cumulative identity checks; a later comparative
never fills a missing original. The files must match their registered lengths and SHA-256 hashes.
Unavailable evidence, incompatible ownership and unsupported copper bases remain explicit.

An exact registered region name or `--site "Total Gold"` also selects an additive accounting bridge
for that aggregate. Both endpoints must have the same declared members and each member's original
printed ownership share; company membership must cover every original gold summary member, including
zero and nil rows. Changed or incomplete populations and ambiguous sources refuse. The output retains
both reporting perimeters and their source labels. Aggregate grade, recovery and a blended ownership
percentage are not inferred; the report does not establish complete accounting consolidation.

The output shows the recomputed and printed rates, component effects, rounding enclosures, and source
Claims with cell locators. It keeps the printed-rate gap separate from the decomposition. These are
descriptive arithmetic effects, not identified operating causes or confidence intervals. Use the default
JSON format for the complete source inputs and the selected result's deterministic digest.

## Read HTML filing tables with source provenance

The I/O layer provides a bounded HTML table reader for explicitly closed filing tables, including
`rowspan` and `colspan` headers. It retains the complete source hash, original cell markup and byte
locations, exact decoded numeric tokens, and merged-cell origins:

```rust
use fmine_io::HtmlDocument;

let bytes = br#"<table><tr><th>Production</th><td>1,250.50</td></tr></table>"#;
let document = HtmlDocument::from_bytes("filing.html", bytes)?;
let table = &document.tables()[0];
let cell = table.cell(1, 2).expect("the declared second cell");
let number = cell.number().expect("one supported exact number");
assert_eq!(number.value.mantissa, 125050);
assert_eq!(number.value.scale, 2);
let anchor = document.make_anchor(0, 1, 2).expect("source origin");
```

Covered positions in a merged cell resolve to one source origin and anchor. They do not create additional
numeric observations. The reader preserves placeholders and refuses malformed or overlapping spans and
excessive grid expansion. It does not concatenate footnote digits, separate text runs or malformed grouping
into a different quantity. Table indices are zero-based; cell coordinates are one-based.

This API records a cell's source bytes and location. Interpreting its metric, period, ownership, units and
disclosure basis remains the public-source adapter's responsibility. Only a single full-cell bare number is
promoted; explicit currencies, units, ranges and annotated values remain text. It supports a documented subset of HTML rather
than browser layout, CSS or inline XBRL transformations. Existing callers of `extract_html_tables`
receive a compatibility projection; use the fallible API for source evidence and refusal diagnostics.

---

## Workspace and budget

The crate map has 59 plan crates plus gated `fmine-simbridge` (`60` registered crate manifests and `xtask`) in 7 layers, each with a LOC budget (`registries/loc_budget.toml`; see `xtask check-loc-includes` for external `include!()` / `#[path]` test lines). All 60 crate manifests and contracts exist in `crates/`; `fmine-cli` currently links 34 workspace crates and 2 direct crates.io dependencies (`lz4_flex =0.14.2`, `rustix =1.1.6`), and `registries/verbs.toml` registers 117 verbs (90 read-only, 27 mutating). Production binaries (`fmine`, `fmine-verify`, `fmine-mcp`, `fmine-tui`, `fmined`) run synchronously on `std` for M0–M2 auditability (`docs/adr/ADR-RUNTIME-POSTURE-01.md`), while `asupersync =0.6.2` verifies protocol determinism in `fmine-lab` / `fmine-verify` and powers `fsqlite =0.5.1` in `fmine-projection`. Key initial M0–M1 slices include:
- the S0 substrate: `fmine-core`, `-units`, `-time`, `-crs`, `-evidence`, `-claim`, `-registry`, `-array`;
- `fmine-runtime` (host wall clock, bounded subprocess runner, capability-scoped effects, durable obligation registry);
- `fmine-numerics` and `fmine-calib` (including empirical and exact rational site-shrunk quarterly ratio forecast candidates);
- `fmine-geom`, the Strata geometry kernel: exact predicates and the sparse `VdbGrid`, lifted from frankensim;
- `fmine-optimize` (`pitflow`, pseudoflow UPIT matching MineLib's 11 instances up to 2.1M blocks, nested revenue-factor pit shells, slope-sector precedence arcs, PCPSP scheduling, and PDLP);
- the public lane: `fmine-io`, `fmine-public` (including optional `<issuer>.enrich.toml` sidecars and bounded `--ndjson` citation streaming), `fmine-metrics`;
- `fmine-decide`, `fmine-report`, `fmine-cli`, `fmine-mcp`, `fmine-tui`, `fmine-service`, `fmine-verify`;
- `xtask`.

The workspace runs under these rules:
- `unsafe_code = "forbid"` everywhere.
- asupersync is the only async runtime.
- tokio, arrow, polars, petgraph, rusqlite and C solver features are banned (plan §28.5).
- Numerical code lifted from [frankensim](https://github.com/Dicklesworthstone/frankensim) carries a provenance
  header per file.

---

## Command surface

```bash
fmine assure public --issuer barrick    # M0: reproduce, cite or refuse every published site metric
fmine claim show <id>                   # a Claim with its evidence class, knowledge state, UU term and provenance
fmine claim why <id>                    # evidence, colour, admission guards and unassessed fields
fmine claim trace <id>                  # source anchors, registered files and unresolved parent IDs
fmine doctor                            # hash chains, pins, LOC budgets, obligations
fmine robot-docs                        # machine-readable docs and NDJSON schemas for agents
```

Every verb is registered in `registries/verbs.toml`. Every command prints human text and, with `--format json`, a stable
NDJSON envelope with documented exit codes. Agents get certified numbers or typed refusals, never prose.

---

## Oracles and pins

| Reference | Pin | Role |
|---|---|---|
| asupersync | `=0.6.2` | Sole async runtime (known defects and mitigations: plan §31.4) |
| Rust toolchain | `nightly-2026-08-31` | Suite-wide pin |
| frankensim | commit per lifted file (`registries/lifts.toml`) | Geometry, sparse solvers, exact predicates |
| franken_accounting | revision in `franken-stack.lock` | Book of record, reached as a subprocess |
| Issuer filings | sha256 per file in the source registry | Public-lane parity fixtures |

Fixtures are captured from references and never regenerated from the candidate. A mismatch is a defect until
proven otherwise.

---

## Data, confidentiality and privacy

- **No site data, MNPI or personal data in this repository.** Confidentiality is monotone (INV-007): MNPI-derived
  bytes never reach a public export, and there is no global index over embargoed data.
- **Ownership basis is part of every figure.** 100% project basis vs attributable, at the stated interest, for
  example NGM 61.5/38.5 or Pueblo Viejo 60/40.
- **Source documents are not committed.** The repository carries evidence notes that cite them by file, page and
  cell. One note is held back pending owner review (`planning/corpus/C5`).

---

## Scope boundaries

Not a control system. Not a reserve classifier, a dam sign-off or a compliance certificate. Not a general ledger.
Not a replacement for ERP, fleet management, geological modelling or mine-planning packages in years 1–2: it reads
their exports. Not a general MILP solver. Not an aggregate ESG score.

---

## Repository layout

```text
COMPREHENSIVE_PLAN_FOR_THE_DESIGN_OF_FRANKENMINING.md   the technical constitution
AGENTS.md                                               the operating contract for agents
planning/mor/MOR_CASE.md                                the evidence register (E001–E876)
planning/corpus/                                        evidence notes on the source documents (C1–C6)
planning/research/                                      research R1–R8 and primary-source passes W1–W5
planning/brenner/                                       hypothesis passes B1–B6
planning/mor/audits/                                    AUDIT_1–AUDIT_5
crates/                                                 59 registered fmine-* workspace crates plus xtask (60 members total)
fuzz/                                                   coverage-guided fuzz targets: decoders, CLI (scripts/fuzz.sh)
registries/                                             verbs, units, CRS, calendars, refusals, lifts, budgets, topology
docs/                                                   ADRs, delivery notes, CONTRACT template
.beads/                                                 the work graph (JSONL is truth)
```

---

## Reading paths

- **What and why:** this README, then plan §1–§5.
- **The epistemics:** §7–§10, then the galaxy-brain cards (Appendix D).
- **The first deliverable:** §21.6, §31.1 and §37.
- **A subsystem:** its section (§11–§24), its guards and proof obligations, then its beads in §39.
- **Implementing:** `AGENTS.md`, plan §28–§29, the crate's `CONTRACT.md`, then `br ready`.

---

## FAQ

**Is this a Barrick product?** No. It is independent, and it uses Barrick's public disclosures as its
demonstration data because they are detailed, public and auditable.

**Does it replace Leapfrog, Whittle, Deswik or the ERP?** No. It reads their exports and makes their outputs
evidence: cited, versioned, scored and reconciled.

**Will it tell me a dam is safe?** No. It reports the evidence state of each failure mode. Missing, stale or
conflicting instrumentation is shown as such, and humans sign.

**Why Rust and a custom runtime?** Every certificate must replay bit-identically offline (INV-010). One audited
async runtime with structured concurrency, cancellation and a deterministic lab makes that testable.

**Why so much planning before code?** The expensive mistakes in this domain are false certainty and wrong
architecture. Examples are a number that reaches a reserve disclosure without its uncertainty, or a substrate
that cannot scale to 10⁸–10⁹ blocks. The plan names its kill gates so those mistakes surface early.

---

## License

MIT with the OpenAI/Anthropic rider. See [LICENSE](LICENSE).
