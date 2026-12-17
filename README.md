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


> **Worked CLI examples (`6,502` lines, verbatim):** Every end-to-end synthetic and public-lane CLI walkthrough — including committee decisions, drilling QA/QC, reconciliation, blend planning, forecast scoring, cost waterfalls, HTML filing lint, and recovery sensitivity — lives in [`docs/cli/WORKED_EXAMPLES.md`](docs/cli/WORKED_EXAMPLES.md) (`bd-0q9c` / `NB-8`).

---

## Honest status

**FACT.** The CLI runs on supplied mine worksheets. A mine geologist can reconcile dry tonnes and
contained metal, a plant planner can bound a blend with untested ore, and a technical services team
can assess forecasts against later outcomes. These three CLI examples run on checked-in synthetic inputs.
[Reconciliation](docs/cli/WORKED_EXAMPLES.md#find-a-grade-miss-hidden-by-on-plan-metal),
[blend planning](docs/cli/WORKED_EXAMPLES.md#bound-a-recovery-decision-with-untested-ore), and
[forecast assessment](docs/cli/WORKED_EXAMPLES.md#assess-a-frozen-forecast-cohort).

### Is an extra four hours of loading worth $75,000?

**DESIGN.** Run the [synthetic shift comparison](tests/planning/crew_offer.json) before committing to
extra coverage. The planner spends hours on each block actually mined, including substitutes. It
charges the full quote even if a closure leaves the crew idle.

```sh
fmine plan execution --input tests/planning/crew_offer.json --format markdown
fmine plan execution --input tests/planning/crew_offer.json --json
```

**INFERENCE from the example.** Stripping consumes four of the eight regular loading hours. On a clear
shift, four remaining hours cover half the rich ore. An adjacent bench makes up the tonnes but leaves
4,000 tonnes of rich ore behind. Extra hours increase that plan's contribution from $300,000 to $440,000.
The steady plan already earns $340,000 on regular hours, so the **break-even fee is $100,000**.

| Condition | Best regular plan | Rich-ore plan after $75,000 fee | Difference |
|---|---:|---:|---:|
| Clear | $340,000 | $365,000 | +$25,000 |
| Rich face closed | $340,000 | −$15,000 | −$355,000 |

The closure still binds with extra coverage. In that case the $355,000 gap includes $280,000 from
the plan choice and $75,000 from the fee. These are conditional period contributions in USD. The
worksheet assigns no odds to either condition and grants no authority to staff or operate a shift.

### How much can we offer for the right to drill first?

**DESIGN.** Compare an outright purchase, a minority stake, a staged earn-in and walking away using
[this synthetic gold deal](tests/capital/executive_deal.toml). The brief shows what the buyer could pay
upfront while matching its best funded alternative. JSON adds the cash limits and payoffs by scenario.

```sh
fmine decide program tests/capital/executive_deal.toml --brief
fmine decide program tests/capital/executive_deal.toml --json
```

**INFERENCE from the example.** A $35 million drilling fee buys the right to pay $160 million for half
the project after seeing the results. Exercising only on a positive signal gives $15.4 million in expected
net present value. The minority stake gives $1.28 million. Walking away gives zero. The earn-in can lose
the entire fee, compared with a worst modeled loss of $23.2 million on the stake.

In a copy, set `fee_usd` to `49120000`. The earn-in and stake tie. One dollar more puts the stake ahead.
Using walk-away alone as the benchmark would allow $50.4 million. Now set the positive case's
`review_room_usd` to `195000000`. The fee ceiling drops to $35 million because the buyer must still
fund the exercise payment. These are conditional values from invented scenarios. Use public inputs only.

**INFERENCE.** At the original terms, a positive drilling result needs an assumed probability of
at least 5/18 (27.78% rounded) for the earn-in to match walking away. Change `buy_usd` to
`370000000`. Now buying outright leads above 101/180 (56.11%). The worksheet assumes 40%.

### How much would you pay to study a mine before investing?

**DESIGN.** In [the offline review](#test-the-downloadable-mine-review), choose **Price a study before
investing**. Select **Break-even fee**, then **$1 above break-even**. Choose **Download this decision**
to take the revised worksheet into `fmine decide card <file.toml> --brief` or use `--json` for the
full calculation. The fee changes in the file. The delay and all other assumptions stay fixed.

**INFERENCE from two illustrative, uncalibrated models.** In [Lumwana](tests/decisions/lumwana_flotation.toml),
the study ties immediate investment at a $29.2 million fee after allowing $8 million for delay.
One dollar more makes acting now worth more, even though the study still passes the downside limit.
In [Loulo](tests/decisions/loulo_expansion.toml), enter `14900001`. The study still leads on expected
value, but its worst average under the modeled shift in cost probabilities trails by $1.
The public reports supply context. Both decisions use assumed payoffs and probabilities.

### Which decisions need another look when the gold price changes?

**DESIGN.** Try this [synthetic internal reserve review](tests/decisions/reserve_price_change.toml).

```sh
fmine reserves render --worksheet tests/decisions/reserve_price_change.toml --format markdown
fmine reserves render --worksheet tests/decisions/reserve_price_change.toml --json
```

**INFERENCE from the worksheet.** The gold assumption falls from $1,700 to $1,550 per troy ounce
effective March 1. The reviewer receives the revision on March 10. Set `price_as_of` to
`2026-03-09` in a copy to replay the day before. On March 10 the gold and silver domain needs a
new economic review. Four old inputs are held for review, covering reserves, depreciation,
depletion and amortization (DD&A), impairment headroom and the Tier One screen. The separate
copper domain keeps its original price dependencies.

**DESIGN.** The statement remains available for comparison. In the JSON, inspect
`payload.price_review.domains`. A held input has a null `current_id` and a refusal with the
next human action. A current ID covers only the price assumptions. The review produces no new
reserve classification, financial valuation or journal entry.

### What explains North Mara’s $1,285 increase per ounce?

**FACT ([E877](planning/mor/MOR_CASE.md#L2086)).** Barrick reported all-in sustaining costs (AISC)
of $1,292 per attributable gold ounce sold in Q2 2025 and $2,577 in Q2 2026.

**INFERENCE (E877).** Dividing $64 million by 50,000 oz and $93 million by 37,000 oz reproduces
$1,233.51/oz of the increase. The remaining $51.49/oz is the change in the gap between the printed
and recomputed rates. With production, sales and costs fixed, raising the assumed grade from 1.80 to
1.98 g/t moves $174.22/oz from grade to metal balance. The total stays the same.

**INFERENCE ([E819](planning/mor/MOR_CASE.md#L447), [E826](planning/mor/MOR_CASE.md#L551)).**
Applying the 84% share to gross cost of sales implies 35,761–36,082 oz in Q2 2026, outside the
36,500–37,500 oz allowed by rounded sales. The same check passes in Q2 2025. Ask finance for the
unrounded volumes behind each rate before drawing a conclusion about the difference.

**INFERENCE (E826 rule, original Q2 2025 and Q2 2026 sheets).** Of 16 mine checks with a nonzero
operating adjustment for non-controlling interests, only North Mara in Q2 2026 falls outside the
range, by at least 418 oz. The two Nevada Gold Mines totals also fit. They include four of the
mines already checked. North Mara’s displayed AISC rose $29 million, of which $24 million came
from cash costs and $5 million from the remaining lines (Q2 2025!P5:P18 and Q2 2026!M5:M17).

**DESIGN.** Open [the downloaded review](#test-the-downloadable-mine-review) and choose
**Trace North Mara’s cost increase**. Try **+10%**, check the four linked workbooks locally in
any order, then select **Print only North Mara** for the one-page brief. Choose **Compare the mines
and trace the cost lines** to inspect each sales calculation or **Print both pages** for the supporting
tables. The reader keeps both ownership adjustments and distinguishes the two by-product labels.

### Can you find the wrong cell in two quarterly spreadsheets?

**DESIGN.** In the mine review choose **Compare sample files**, then **Try sample G5 at 100%**.
The two synthetic CSVs list the same quarters in opposite orders.
The review matches the declared project, stream, ownership basis, profile and quarter before
comparing ratios. The reported file's G5 says 98% for 2025Q1. The balance gives 100%.

**FACT (synthetic example).** In the offline copy expand **Edit and recheck the two CSV files**.
Save the balance and original reported CSVs,
change only G5 in the reported file from `0.98` to `1` and select both together. Agreement rises
from 23/24 to 24/24. **Next exception** still takes you through three flagged quarters. The first
quarter's 180 kg discrepancy survives the reporting correction.

**DESIGN.** Use **View changed quarter** to inspect the correction. The review compares all
five gold amounts and three reported ratios by quarter, even when a ratio stays the same.
It shows each changed value at the old and new cell addresses. The original sample is the
default baseline. To compare two other submissions offline, select the earlier pair, choose
**Keep these files as baseline**, then select the later pair. The baseline stays in the tab
until you replace it, return to the original example or reload. A quarter outside the new
window never counts as a cleared flag. The baseline hash identifies the earlier worksheet.

**FACT (synthetic example).** Choose **Check next close**. The ninth quarter moves 2025Q1
from row 5 to row 6 in the report. Its F2 has reverted to 98%. The review separates this
reopened mismatch from the new 2026Q1 exception. All 40 earlier balance values stayed the same.

**DESIGN.** Use invented data for the Example Ridge exercise. Its offline templates accept
1–40 consecutive quarters, whole kilograms and decimal ratios, up to 64 KiB per UTF-8 CSV.
Set the first and last quarters from the close calendar before selecting the files.
Omit 2024Q1 from both copies and the default window catches the missing quarter. To include
the ninth quarter, set the last quarter to `2026Q1`. The browser checks the range you declare.
It cannot verify the calendar itself. An extra quarter, a different profile, a missing
counterpart, a duplicate quarter or a broken inventory join withholds the entire comparison.
Keep the two CSVs alongside the downloaded worksheet. Its comments record their original
SHA-256 hashes and cell locations. Run `fmine recon run --input gold_matched.toml --json`
with the matching factor registry. This replays the worksheet arithmetic. Checking the mapping
also requires the source CSVs. No site data, analyst time savings or operating results are implied.

### Can I check a different mine and mill stream offline?

**DESIGN.** Open the [downloadable reader](#test-the-downloadable-mine-review) and choose
**Check a coded stream**. Use invented or approved de-identified data only. Keep names and
confidential information out. Check that the open-pit F1, F2 and F3 definitions match your
records and that mine and mill cover the same material on a 100% project basis.

Enter the site and stream codes agreed outside the files. Each starts with A–Z and contains
1–24 uppercase ASCII letters, digits, underscores or hyphens. Set both ends of the expected
window (1–40 consecutive quarters). Download the two blank CSVs. Fill the balance in whole
kg of contained gold and the reported ratios from a separate record (`1` means 100%, up to
six decimal places). Select both UTF-8 files together, each at most 64 KiB.

The first pair has no prior close. Keep it as the baseline to check the next opening.
Changing either code clears the result and baseline. The review ZIP includes the original
CSVs, including any baseline. To replay it, enter the same codes and the submitted window,
then [check the ZIP and run the worksheet](#can-a-second-analyst-repeat-the-review-offline).
Inputs remain assumed and uncalibrated. The comparison cannot approve a close.

**FACT (invented case in [the offline test](web/tests/offline.test.ts)).** Grade control
of 900 kg plus 120 kg opening less 100 kg closing gives 920 kg expected. The mill reports
897 kg. F2 is 97.5%, so check the 100% in G2 of the reported ratios and the balance records
before drawing any conclusion about the 23 kg difference.

### Did the next quarter open at the previous close?

**FACT (separate synthetic example).** Expand **Can three matching ratios hide a stock discrepancy?**
Choose **Check quarter alone**. All three ratios agree because both opening and closing stock
read 280 kg. **Check against prior close** catches the change from 100 kg in I9 of the earlier
balance to 280 kg in H2 of the new one. It withholds the comparison. **Try 100 kg opening**
uses a separate copy with only H2 changed. Grade control plus opening stock less closing stock
now gives 820 kg expected. The mill reports 1,000 kg. Check both surveys and mill records
before assigning a cause. Neither opening figure is independently verified.

**DESIGN.** To repeat offline, keep the previous CSV pair as the baseline. Set both expected
quarters to `2026Q1` and select one of the two opening files with the shared report. A gap
between submissions requires the missing quarters. For a rolling revision, the check uses the
quarter immediately before the new window when present. A complete replacement starting at
the beginning of the kept history has no earlier balance to check.

**DESIGN.** The matched worksheet contains only the submitted window. After a successful
stock check, **Download with the preceding quarter** adds one row of context. Keep both sets
of CSVs. Run `fmine recon run --input gold_carry.toml --json` to check continuity. The CLI
counts that additional quarter in its totals. In the example, four of six ratios agree across
both quarters and one of three agrees in the new quarter alone.

### Can a second analyst repeat the review offline?

**DESIGN.** Choose **Download review ZIP** and print the selected quarter. The ZIP includes the
original synthetic CSVs, a row for every submitted quarter in `review.csv`, the matched worksheet
and the factor definitions. When you compare two submissions, it also includes the earlier
files. A successful opening stock check adds `gold_carry.toml`.

**FACT (synthetic example).** After **Try 100 kg opening**, save the ZIP. Open a fresh offline
review, expand **Edit and recheck the two CSV files or reopen a ZIP**, set **both** quarters
to `2026Q1`. Paste the ZIP SHA-256 from the sender’s separately supplied printout if available,
then choose the original ZIP. The reader rebuilds the files from the CSVs and compares every
byte. The result shows 1/3 ratios agreeing and a +180 kg difference. Replay alone cannot establish
authorship or detect substitution of another internally consistent package.

**DESIGN.** Keep the ZIP intact for the reader. To check the arithmetic separately, extract
a copy and run `FMINE_WORKSPACE="$PWD" fmine recon run --input gold_carry.toml --json` from
the extracted directory. Use `gold_matched.toml` for just the submitted window. The website
offers sample downloads. Only the standalone reader opens local files.

### Can a mine-to-mill result of 100% hide a 180 kg discrepancy?

**DESIGN.** In the [mine review](web/src/review.ts), choose **Synthetic case · Find the 180 kg gap**.
Compare 2024Q1 with 2025Q1. The first quarter needs a measurement check and the second needs a
check of the reported formula. The offline HTML includes the original worksheet and the hashes of
both inputs. Use **Reproduce the comparison with the CLI** to download the worksheet.

**DESIGN.** Choose **Try the next quarter**. The exercise carries 100 kg of closing stock into
2026Q1. If only the closing stock were wrong, a survey would need to support 400 kg instead of
220 kg. The tool leaves the recorded balance untouched. Change only reported F2 to `1`.
The same 180 kg gap now appears alongside a reporting
mismatch. Change mill feed to `1080` kg. Delivery balances and F2 matches, but reported F3 still
disagrees with the new product. Download all nine quarters and run
`fmine recon run --input gold_scenario.toml --json` with the same registry to trace the revised
inputs. The scenario has its own hash. Use **Print only the selected quarter** for a meeting
handout with the evidence and the specific measurement to check. Use invented figures only.

**FACT (synthetic example).** Run this [eight-quarter gold pack](tests/recon/gold_pack.toml)
from the repository root.

```sh
fmine recon run --input tests/recon/gold_pack.toml --format markdown
```

In 2024Q1, grade control calls for 1,200 kg of gold against a 1,000 kg resource model.
Stock rises from 100 to 220 kg, leaving 1,080 kg expected at the mill. The mill records 900 kg.
The two ratios, 120% and 83⅓%, multiply to exactly 100%. The report flags the offset and shows
the 180 kg shortfall. Check the stock surveys and mill measurements before assigning a cause.

In 2025Q1 the metal balances, but the supplied pack says 98% where the calculation gives 100%.
The report keeps that discrepancy separate. The example uses one declared stream at 100% project
ownership. It establishes neither site agreement nor measurement accuracy.

To trace the 83⅓%, replace `--format markdown` with `--json` and follow the first quarter’s
`f2_claims.root` through its parents. They lead to the mill feed and the delivery calculation
on [worksheet lines 18–21](tests/recon/gold_pack.toml#L18-L21). The [forecast journal](crates/fmine-cli/CONTRACT.md#L213)
uses that same ID when it scores the same worksheet and registry. A correction shows which
inputs changed in `f2_revision`. The investigation retains the original observations through
the first alarm, even if the corrected figure falls inside the forecast interval.

### Which measurement would tell grade control and the mill apart?

**FACT (synthetic example).** In this separate [two-bias worksheet](tests/recon/posterior_gb24.toml#L53-L79),
the only observation is a difference. Either bias could explain it. Repeating that measurement
can narrow the uncertainty about the difference while leaving its cause unresolved.

```sh
fmine recon run --input tests/recon/posterior_gb24.toml --format markdown
```

**DESIGN.** Compare the worksheet’s $50,000 stopped-belt audit with a less precise check by
appending these synthetic alternatives to a copy and running the same command on the copy.

```toml
[[voi_candidate]]
id = "repeat_gap"
kind = "check_assay_round_robin"
description = "Measure the same difference again"
terms = "b_gc:1,b_mill:-1"
obs_sd = "0.015"
cost_usd = "0"

[[voi_candidate]]
id = "small_audit"
kind = "sampler_audit"
description = "Independent sampler check"
terms = "b_mill:1"
obs_sd = "0.03"
cost_usd = "10000"
```

**INFERENCE (synthetic inputs).** The free repeat leaves the model at rank one. The $10,000
check is the cheapest option projected to distinguish both biases. It reduces the variance
of grade-control bias by 44.5% and mill bias by 59.9%. The $50,000 audit ranks higher on modeled
net value under the worksheet’s assumed exposure. The original attribution remains refused
(`FMINE-REF-104`). These are conditional estimates. A site would need its own costs, precision
estimates and independent measurements before drawing conclusions.

### Can a second reviewer reproduce the close?

**DESIGN.** To label the calculation with a build revision, use the same `--code-revision`
on the worksheet preview and close. The review target changes if you change the label.

Give the reviewer the two certificate files and the `inputs/` directory from
`recon close`. The reviewer can move them together and run the calculation again offline.

```sh
fmine recon run --replay-close ./close --format markdown
```

To check which close arrived, retain the original `fmt_cert_digest` separately and pass
it with `--expected-cert-digest`. Replay refits the copied worksheet and checks the balance,
audit choice and review target against the sealed records. A changed report cannot supply a
result. A draft stays a draft. Reproducing the calculation establishes neither who reviewed
it nor whether the site's measurements were accurate.

### Can an auditor reconstruct one month of AISC offline?

**DESIGN.** This synthetic March close has 65 movements, two posting batches and one
gold sales quantity. The example prints the certificate digest and writes a new directory.
Choose an unused path. For a real internal review, supply the digest to the reviewer separately.

```sh
review_dir="$(mktemp -d)/march"
pin=$(cargo run --quiet -p fmine-verify --example aisc_review -- "$review_dir" "$(git rev-parse HEAD)")
cargo run --quiet -p fmine-verify -- aisc "$review_dir" "$pin"
```

**INFERENCE (synthetic [inputs](crates/fmine-verify/examples/aisc_review.rs)).** Account
`6100` contributes 150,001 cents. The liability in `2100` offsets the expense and contributes
zero to AISC. Dividing $1,500.01 by 100 ounces sold gives exactly $15.0001 per ounce
(`150001/10000`). Follow `accounts` to `lines` by account code and inspect the movement,
ledger batch and Merkle root. The `sold_source` and `sold_locator` fields identify the denominator.

**DESIGN.** To check a regenerated close, keep the first digest and compare two exports.
This January example reads a [pinned FA dry run](fixtures/fmine-fa-bridge/aisc_jan_2027.json.capture.toml)
from a synthetic USD book. You can run both exports offline.

```sh
review="$(mktemp -d)"
revision="$(git rev-parse HEAD)"
pin=$(cargo run --quiet -p fmine-verify --example aisc_review -- "$review/first" "$revision" --draft)
cargo run --quiet -p fmine-verify --example aisc_review -- "$review/second" "$revision" --draft
cargo run --quiet -p fmine-verify -- aisc "$review/first" "$pin" --compare "$review/second"
```

**INFERENCE (synthetic [January close](crates/fmine-fa-bridge/tests/synthetic_close_and_aisc.rs)).**
Start with $16 million of debits. Exclude $1.9 million of non-sustaining costs and subtract
the $850,000 by-product credit. The remaining $13.25 million divided by 10,000 ounces sold
gives $1,325 per ounce. The ounces are a separate assumption. No metal or money was posted.
The verifier reports `first_differing_path` even if a change leaves that rate intact.

**DESIGN.** The recipient needs only `fmine-verify`, the directory and the trusted digest.
Keep all three and the detailed output internal. A successful replay checks the supplied
evidence and arithmetic. It does not authenticate the issuer, prove the book complete or
authorize a posting.

### Would a changed ownership share slip through at the same cost per ounce?

**DESIGN.** Compare a separately prepared [March worksheet](tests/costs/attributed_march.toml)
with retained activity for West, then add a second site. This synthetic example uses
already-attributed costs and sales. The reviewer must obtain each trusted digest separately
in an actual review. The shell example uses `jq` to extract the worksheet comparison value.

```sh
review="$(mktemp -d)"
revision="$(git rev-parse HEAD)"
expected=$(cargo run --quiet -p fmine-cli --bin fmine -- metrics cost \
  --input tests/costs/attributed_march.toml --definition aisc@wgc-2018 --json |
  jq -er '.payload.aisc_expectation')
west=$(cargo run --quiet -p fmine-verify --example aisc_review -- "$review/west" "$revision" --site west)
east=$(cargo run --quiet -p fmine-verify --example aisc_review -- "$review/east" "$revision" --site east)
cargo run --quiet -p fmine-verify -- aisc "$review/west" "$west" --expect-cost "$expected"
cargo run --quiet -p fmine-verify -- aisc --subtotal "$review/west" "$west" "$review/east" "$east"
```

**INFERENCE from the [example movements](crates/fmine-verify/examples/aisc_review.rs).**
West and East each contribute $1,500.01 on 100 and 200 ounces sold respectively.
Their subtotal is $3,000.02 over 300 ounces (`150001/15000` USD per ounce).
The calculation covers only those sites. Corporate adjustments and eliminations remain outside it.

**DESIGN.** Keep West's original packet. Present a new one with the same amounts and an
interest of 60% instead of 50%. Its own digest is valid. Comparing it with the original
worksheet should refuse the changed Rule with `FMINE-REF-105` (exit 3).

```sh
changed=$(cargo run --quiet -p fmine-verify --example aisc_review -- "$review/changed" "$revision" --site west-restated)
cargo run --quiet -p fmine-verify -- aisc "$review/changed" "$changed" --expect-cost "$expected"
```

### Why did copper AISC come out 12.5 cents per pound above C1?

**INFERENCE from the [synthetic March worksheet](tests/costs/attributed_copper_march.toml)
and [registered rules](registries/metrics.toml).** West sold 400 lb on its stated 50% basis.
Both definitions start with $1,350.01 and deduct $100 of depreciation and amortization.
Only copper AISC includes $50 of sustaining leases. That single account explains the
entire difference between $3.125025/lb and $3.250025/lb. The sales and postings stay fixed.
These are invented amounts under the named definitions, with no inference about issuer results.

```sh
review="$(mktemp -d)"
revision="$(git rev-parse HEAD)"
for rule in c1.copper@barrick-q2-2026 aisc.copper@barrick-q2-2026; do
  expected=$(cargo run --quiet -p fmine-cli --bin fmine -- metrics cost \
    --input tests/costs/attributed_copper_march.toml --definition "$rule" --json |
    jq -er '.payload.cost_expectation') || exit 1
  pin=$(cargo run --quiet -p fmine-verify --example aisc_review -- \
    "$review/$rule" "$revision" --site west --definition "$rule") || exit 1
  case "$rule" in c1.*) c1_pin="$pin" ;; aisc.*) aisc_pin="$pin" ;; esac
  cargo run --quiet -p fmine-verify -- cost "$rule" "$review/$rule" "$pin" --expect-cost "$expected" |
    jq -e 'select(.status == "verified") | {definition, sold_lb, usd_per_lb_sold, accounts}' || exit 1
done
c1=c1.copper@barrick-q2-2026
aisc=aisc.copper@barrick-q2-2026
cargo run --quiet -p fmine-verify -- cost "$c1" "$review/$c1" "$c1_pin" \
  --bridge "$aisc" "$review/$aisc" "$aisc_pin"
```

**DESIGN.** The last command reports the change from the first definition to the second.
Look for account `6300`, `delta_usd_cents` of `5000` and `delta_usd_per_lb_sold` of `1/8`.
A different ownership fraction, account assignment or source posting prevents that attribution.

**DESIGN.** Use `aic@wgc-2018` or `aisc@wgc-2018` with the gold worksheet for ounces.
Each review needs its own trusted digest. Use `cost "$rule" --subtotal DIR PIN DIR PIN` for
distinct sites under one definition. Mixing definitions fails even at identical rates.

### What took Carlin from $243 million of total cash costs to $341 million of AISC?

**FACT (E831, [worksheet with source cells and SHA-256](tests/costs/carlin_q2_2026.toml)).**
Barrick's Q2 2026 gold reconciliation shows two deductions for non-controlling interests.
The first removes $152 million from operating costs. The second removes $62 million from
the sustaining additions. The worksheet leaves the published totals out of the calculation.

| Carlin, Q2 2026 | Calculation from displayed USD millions | Published total | Implied USD/oz | Published USD/oz |
| --- | --- | ---: | ---: | ---: |
| Total cash costs | 524 − 119 depreciation − 8 by-products − 2 other − 152 | 243 | 1,404.62 | 1,405 |
| All-in sustaining costs | 243 + 156 sustaining capital + 4 rehabilitation − 62 | 341 | 1,971.10 | 1,971 |

**INFERENCE.** Both totals match cells C10 and C17. The implied rates divide by the
173,000 attributable ounces in C18. The 61.5% interest is already reflected in the reconciliation.
The calculated rates differ from C20 and C21 by −65/173 and +17/173 USD/oz respectively.
Note h in A33 warns that rounding can cause differences. The worksheet preserves them.

```sh
for rule in tcc.gold@barrick-q2-2026 aisc.gold@barrick-q2-2026; do
  cargo run --quiet -p fmine-cli --bin fmine -- metrics cost \
    --input tests/costs/carlin_q2_2026.toml --definition "$rule" --json |
    jq -e '.payload.receipt.summary | {definition, numerator_usd, ounces_sold, usd_per_oz}'
done
```

**DESIGN.** The quarterly worksheet checks arithmetic on transcribed inputs. To inspect
an account-level difference, use this separate retrospective example with synthetic March
postings and the [West gold worksheet](tests/costs/attributed_gold_march.toml).

```sh
review="$(mktemp -d)"
revision="$(git rev-parse HEAD)"
tcc=tcc.gold@barrick-q2-2026
aisc=aisc.gold@barrick-q2-2026
for rule in "$tcc" "$aisc"; do
  pin=$(cargo run --quiet -p fmine-verify --example aisc_review -- \
    "$review/$rule" "$revision" --site west --definition "$rule") || exit 1
  expected=$(cargo run --quiet -p fmine-cli --bin fmine -- metrics cost \
    --input tests/costs/attributed_gold_march.toml --definition "$rule" --json |
    jq -er '.payload.cost_expectation') || exit 1
  cargo run --quiet -p fmine-verify -- cost "$rule" "$review/$rule" "$pin" --expect-cost "$expected" || exit 1
  if [ "$rule" = "$tcc" ]; then cash_pin="$pin"; else all_pin="$pin"; fi
done
cargo run --quiet -p fmine-verify -- cost "$tcc" "$review/$tcc" "$cash_pin" \
  --bridge "$aisc" "$review/$aisc" "$all_pin"
```

**INFERENCE from the synthetic worksheet.** Account 6300 adds $50 of sustaining leases
on 100 ounces, a $0.50/oz difference. The group close below accepts both definitions.
Of these two, only AISC admits the corporate G&A addition.

### Would the group close catch two wrong totals at the right cost per ounce?

**INFERENCE from the synthetic March [West](tests/costs/attributed_march.toml) and
[East](tests/costs/attributed_east_march.toml) worksheets.** The sites contributed $3,000.02
on 300 ounces already on their respective ownership bases. The controller declares $149.98
of corporate G&A and identifies a $250 purchase by East from West covering 10 ounces.
The example removes the internal cost and sale once.

| March close | USD | Gold ounces sold |
| --- | ---: | ---: |
| West at 50% | 1,500.01 | 100 |
| East at 45% | 1,500.01 | 200 |
| Corporate G&A | +149.98 | 0 |
| Intercompany elimination | −250.00 | −10 |
| **Group** | **2,900.00** | **290** |

**DESIGN.** Both $2,900 on 290 ounces and $5,800 on 580 ounces give $10/oz.
Only the first pair agrees with these inputs. Run this example from the repository root with
`jq` and `shasum`. A real reviewer obtains the statement digest and site pins independently.

```sh
review="$(mktemp -d)"
revision="$(git rev-parse HEAD)"
rule=aisc@wgc-2018
west=$(cargo run --quiet -p fmine-verify --example aisc_review -- "$review/west" "$revision" --site west)
east=$(cargo run --quiet -p fmine-verify --example aisc_review -- "$review/east" "$revision" --site east)
west_cost=$(cargo run --quiet -p fmine-cli --bin fmine -- metrics cost \
  --input tests/costs/attributed_march.toml --definition "$rule" --json | jq -er '.payload.cost_expectation')
east_cost=$(cargo run --quiet -p fmine-cli --bin fmine -- metrics cost \
  --input tests/costs/attributed_east_march.toml --definition "$rule" --json | jq -er '.payload.cost_expectation')
{
  printf 'fmine.cost-close.v1\t%s\toz\n' "$rule"
  printf 'site\tWest\tWEST\t%s\n' "$west_cost"
  printf 'site\tEast\tEAST\t%s\n' "$east_cost"
  printf 'corporate\tHQ-1\tcorporate_general_and_administrative\t14998\n'
  printf 'eliminate\tIC-1\tWest\tEast\t6100\t25000\t10\n'
  printf 'reported\tGL-1\t290000\t290\n'
} > "$review/march.tsv"
digest=$(shasum -a 256 "$review/march.tsv" | cut -d' ' -f1)
cargo run --quiet -p fmine-verify -- cost "$rule" --close "$review/march.tsv" "$digest" \
  "$review/west" "$west" "$review/east" "$east"
```

**DESIGN.** Look for two zero residuals and `usd_per_oz_sold` of `10/1`.
Changing the statement breaks its pin. Even with its own valid pin, a statement reporting
580000 cents and 580 ounces returns exit 3, residuals of +290000 cents and +290 ounces
and no rate. Residuals are reported minus computed. The controller supplies the transaction
references, counterparties and amounts. The verifier checks capacity against the retained
buyer cost and seller volume. It cannot authenticate an invoice or establish group completeness.
See the [close input rules](crates/fmine-verify/CONTRACT.md#2-inputs) for the exact scope.

### Do the three costs per ounce use the same sales volume?

```sh
fmine check tables --synthetic --format markdown
```

**DESIGN.** For each eligible site, the report checks whether cost of sales, total cash costs
and all-in sustaining costs can share one volume of attributable ounces sold. It accounts for
rounding and the confirmed ownership basis. A mismatch can survive even when each rate passes
on its own. Look for `joint_only` in `payload.shared_ounces.columns` with `--format json`.

**FACT ([E691](planning/mor/MOR_CASE.md)).** In the public Veladero example,
`Barrick_Q4_2025_AISC.xlsx:Q4 2025!J18` prints 47 thousand ounces. **INFERENCE.** Under the
declared rounding rules, the three rates in J19–J21 and totals in J5, J10 and J17 admit a common
volume of about 43.56–44.25 thousand ounces. The workbook hash and exact fractions
are in the [known-answer test](crates/fmine-public/src/aisc.rs). The difference identifies a
question for the issuer. Its cause remains unknown.

### Which untested ore could change a recovery decision?

**FACT (synthetic example).** In the [five-block example](tests/plant/geomet_coverage.toml),
the untested material is 20% of dry tonnes but contains 60 of 140 grams of gold. The
[decision policy](tests/decisions/geomet_coverage_bounds.toml) asks whether recovery reaches 85%.
The tested material contributes 72 grams. Meeting the target takes 119 grams, leaving
47 grams to recover from the untested 60.

```sh
fmine plant coverage --input tests/plant/geomet_coverage.toml --format markdown
fmine decide coverage-bounds --coverage tests/plant/geomet_coverage.toml \
  --input tests/decisions/geomet_coverage_bounds.toml --format markdown
```

**DESIGN.** To see which percentile bands to investigate, append the following table to
a copy of the policy and use the copy as `--input`. A metallurgist would need to justify
both assumptions for a real plant.

```toml
[[band_tests]]
basis = "In this example the stated range holds in each band and a composite bounds its entire band."
```

**INFERENCE.** For the single uncovered band, a lower bound of at least 47/60 settles
the decision in favor of meeting the target. An upper bound strictly below 47/60 establishes
a miss. An interval spanning the cutoff leaves the decision open. These are conditions
on future evidence. No laboratory result or spending approval is implied.

If several bands are uncovered, the report also shows the fewest bands that could
settle each side of the decision. It gives one such set and the required bound on that
group’s metal-weighted recovery. Testing fewer bands need not cost less.

### Can the plant reproduce recovery from the lab records available at close?

**FACT (synthetic example).** A controller and a metallurgist can compare three monthly statements
with the sampler log and laboratory certificates. Run this from the repository root.

```sh
fmine plant met-import --cas runs/composite-review \
  --balance tests/plant/composite_balance.csv \
  --sampler tests/plant/composite_sampler.csv \
  --assay tests/plant/composite_assay.csv --format markdown
```

All three statements reproduce 91% using their own figures. January's assays agree. In February,
[certificate Check-201](tests/plant/composite_assay.csv#L5) gives 1.04% copper in
[10,000 dry tonnes of feed](tests/plant/composite_balance.csv#L5). That puts 104 tonnes of copper
in the feed against 91 in concentrate and 9 in tailings. Recovery becomes 87.5% at those weights.
The four-tonne difference calls for a check of the certificate, adjustments and inventory before
anyone attributes a loss. March's [feed assay](tests/plant/composite_assay.csv#L8) arrived two
days after close. The comparison stays on hold. Use `--json` in place of `--format markdown`
for the source hashes, exact amounts and per-month findings. This exercise assumes one circuit at
100% project ownership. It provides no evidence of savings or performance at an operating mine.

### Why did the final copper invoice change?

**FACT (synthetic example).** The controller sees an invoice increase of **$113,500**.
The [provisional terms](tests/plant/shipment_provisional.csv#L3) and
[settled terms](tests/plant/shipment_settled.csv#L2) imply an increase of **$116,000**.
Run the same review with both shipment exports to see where the figures diverge.

```sh
fmine plant met-import --cas runs/invoice-check \
  --balance tests/plant/composite_balance.csv \
  --sampler tests/plant/composite_sampler.csv \
  --assay tests/plant/composite_assay.csv \
  --shipment tests/plant/shipment_settled.csv \
  --provisional-shipment tests/plant/shipment_provisional.csv --format markdown
```

Lot A shipped at 980 dry tonnes and settled at 25% copper. The buyer owes for 96% of that
metal under the example terms, or 235.2 tonnes. At $9,250 per payable tonne, gross value is
$2,175,600. Subtract $83,300 for treatment, $49,392 for refining and $1,908 in other deductions.
The result is $2,041,000. The stated invoice is $2,038,500. Check the invoice lines and
deductions for the **$2,500 difference**. Lot B has only a provisional figure, so its change
stays unknown. The files do not connect either shipment to a specific month of production.

### Does the shipment explain the stock count?

**FACT (synthetic example).** Add the [February store book and count](tests/plant/concentrate_close.toml)
to the same review. The stock worksheet identifies both source exports by SHA-256.

```sh
fmine plant met-import --cas runs/custody-check \
  --balance tests/plant/composite_balance.csv \
  --sampler tests/plant/composite_sampler.csv \
  --assay tests/plant/composite_assay.csv \
  --shipment tests/plant/shipment_settled.csv \
  --provisional-shipment tests/plant/shipment_provisional.csv \
  --concentrate-stock tests/plant/concentrate_close.toml --format markdown
```

| February comparison | Dry tonnes | Contained copper (t) |
|---|---:|---:|
| Booked dispatch | 1,000 | 240 |
| Final shipment | 980 | 245 |
| Book closing stock | 1,200 | 151 |
| Physical count | 1,220 | 146 |

**INFERENCE.** Using the final shipment in the quantity calculation explains both count
differences exactly. Check the dispatch ticket and final assay before proposing a correction.
The issued cost stays at $1,300,000, using the $1,300 per dry tonne in the book at dispatch.
The later receipt cannot change that cost. The $2,500 invoice difference and the four tonnes
of copper under review inside the plant remain separate questions.

### Why does March still have a stock difference?

**FACT (synthetic example).** [March’s dispatch](tests/plant/shipment_march.csv) agrees with its
settlement down to the tonne. The [March count](tests/plant/concentrate_march.toml) still shows
20 more dry tonnes and 5 fewer tonnes of copper than the book. Lot M left on March 1. Lot A’s
final weight and assay became available on March 18.

```sh
fmine plant met-import --cas runs/roll-check \
  --balance tests/plant/composite_balance.csv \
  --sampler tests/plant/composite_sampler.csv \
  --assay tests/plant/composite_assay.csv \
  --shipment tests/plant/shipment_settled.csv \
  --concentrate-stock tests/plant/concentrate_close.toml \
  --next-stock tests/plant/concentrate_march.toml tests/plant/shipment_march.csv --format markdown
```

**INFERENCE.** Replaying final quantities at dispatch explains both counts. The $26,000
left in February stock splits between the cost of March’s shipment and the remaining stock.

| Moving-average cost | Book | Replay | Replay less book |
|---|---:|---:|---:|
| February closing stock | $1,380,000 | $1,406,000 | +$26,000 |
| March dispatch | $701,500 | $703,000 | +$1,500 |
| March closing stock | $1,678,500 | $1,703,000 | +$24,500 |

Check February’s adjustment history before investigating March handling losses. The replay
uses later evidence, leaves the original books intact and makes no claim about profit.
Repeat `--next-stock` with each subsequent worksheet and settled shipment CSV.

### Would the stock controller have flagged this at quarter start?

**DESIGN.** Add `--quarterly-review-usd 25000` to the command above. The controller wants to
know whether to check the shipment paperwork before the next close. The example uses $25,000
as an illustrative review threshold. Choose it before looking at outcomes.

**FACT (synthetic example).** On April 1, the latest available review covered February.
Its $26,000 difference triggers a check of Lot A’s dispatch ticket, final weight certificate
and adjustment history. March’s $24,500 difference would have fallen below the threshold.
That worksheet arrived on April 5. It cannot change the April 1 flag.

The report leaves January–March partial because January stock is missing. April–June is
pending. With a longer history, each complete quarter compares the opening flag with the
eventual closing difference. Confirmed flags, false alarms, misses and quarters below the
threshold are shown separately. The comparison measures the rule against a settlement
replay. It cannot establish a loss, savings or the effectiveness of an intervention.

### Can a reviewer trace a cost per ounce back to the original filing?

**FACT (public workbooks, E860).** A reviewer can check a saved Barrick report offline and inspect
one cost line without rerunning the Rust program. With the [registered originals and Python reader](repro/barrick/README.md#check-a-saved-report),
run this from the repository root against a report saved with `--through 2026Q3 --json`.

```sh
python3 -IB repro/barrick/check_assurance.py assurance.json --through 2026Q3 \
  --cell 'Barrick_Q3_2026_AISC.xlsx:Q3 2026!L19' --review review.html
```

The Kibali result shows why applying the ownership share again would be wrong. The operating
adjustment at L9 is zero. The adjustment at L16 comes after total cash costs. The reader checks
the rate against the reported numerator and ounces sold, then shows the source cells, workbook
hash and other appearances of the same figure. Historical differences remain in the original record.

**FACT (E474).** Open `review.html` offline and search for **Total Gold 2024Q1 AISC**. The page puts
the original figure beside the following year's comparative, with the workbook, cell and ownership
basis for each. Select **Totals to reconcile** to see how often a discrepancy appeared, which amounts
went into the sum and the residual. Print a selected finding to take its evidence into a review meeting.
The page records differences without deciding which figure to use.

### What would a mine still have to deliver to meet guidance?

**FACT (E587).** North Mara reported 68 thousand attributable ounces at midyear against
FY2026 guidance of 200–230 thousand. With the [original Barrick releases](repro/barrick/README.md#review-a-sites-guidance-at-a-quarterly-cutoff)
and `fmine` on PATH, compare the next release with what the earlier one required.

```sh
python3 -IB repro/barrick/guidance_review.py --site north-mara --metric aisc \
  --through 2026Q3 --as-of 2026-11-09 --out north-mara.html
```

**INFERENCE (Q3 Mine Stats, YTD!C18, D18 and G18, MD&A p. 10).** At the upper annual cost
target, try selling 55 and then 56 thousand ounces in Q4. The first volume requires net credits.
The second allows positive spending. The review keeps the production requirement separate, shows
which historical quarters satisfy both conditions and cites the source cells.
This calculation gives the controller a specific sales assumption to check. It cannot predict a miss.

### Delivery status

**FACT.** M0 public assurance remains open. The separate ultimate-pit gate records an exact match on
11 MineLib instances in a local run. Operating-site validation remains open.
The [delivery record](docs/delivery/README.md) lists the evidence and outstanding site tests by milestone.

| Question | Answer |
|---|---|
| Is there a design? | **Yes.** §0–§39 plus Appendices A–K. Every load-bearing statement is labelled FACT, DESIGN, HYPOTHESIS, TARGET or OPEN, and every FACT cites an evidence row |
| Is it evidenced? | **Yes, with a register.** [`planning/mor/MOR_CASE.md`](planning/mor/MOR_CASE.md) holds E001–E876. The corpus rows (E101–E399) were re-read by a second reader against the PDFs and workbooks: 273 exact, 18 confirmed with nuance, 3 page-locator fixes, 0 substantive errors. The research rows (E401–E655) still await a second reader |
| Has it been reviewed? | **Five audits and six hypothesis passes.** AUDIT_1–AUDIT_5 covered domain accuracy, suite fit, internal consistency, a corpus second read and a second-wave review of equations, guards and the bead graph. Brenner passes B1–B6 covered subsurface, prospectivity, planning and capital, substrate, wedge and pre-mortem, and operations, plant, tailings and workforce. Their corrections are folded in (plan Appendix H) |
| Is there a work plan? | **Yes.** The work packages and their dependencies are in Beads. Run `br ready` in this checkout for the current work queue. |
| Is there code? | **Yes, and the public lane runs.** `fmine assure public --issuer barrick --through 2026Q3` evaluates 2,915 AISC identities on 20 registered workbooks and reproduces the workbook pin in `repro/barrick/expected.toml`. `--through 2026Q2` retains the earlier 18-source root. Omitting the cutoff can bind additional local filing evidence and change the root. Q3 admission and its two source-grounded COS ownership corrections are recorded in E859–E860. The full M0 gate remains open |
| Has anything been benchmarked? | **No benchmark suite.** One machine has timed `fmine-optimize`'s certified ultimate pit: MineLib's 2.1M-block mclaughlin in about 1.2 s, and a synthetic 10⁷-block model in under a minute (`crates/fmine-optimize/CONTRACT.md` §8). Every other speed and scale number in the plan is a TARGET |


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
- **Try a missing posting reference** (synthetic, bd-l7mc.5). Run
  `fmine acct check --input tests/metrics/erp_review.toml` from the repository root.
  A survey adjustment of $412,000 appears in ERP document 100063 without its origin token.
  The report counts the posting once and asks the controller to check the proposed link.
  Add `--json` to inspect the signed account totals and the open match (`i2_closed = false`).
  This read-only example needs no ERP credentials and makes no ledger entries.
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

## Compare a schedule with actual block movements

DESIGN (`bd-uxg1`, plan §15.8). The period-compliance command separates scheduled mining, old backlog,
and unscheduled replacement material. It retains the approved schedule cut, observed movement times,
source hashes, precedence findings and remaining stripping debt:

```bash
cargo run -p fmine-cli -- plan compliance --input tests/planning/schedule_compliance.json --json
```

The checked-in worksheet is synthetic. It schedules 120 dry tonnes, then supplies 115 tonnes of
extraction: 70 from the current schedule, five from backlog and 40 from an unscheduled block.
Its spatial ratio is therefore 70/120 while its volume ratio is 115/120. Remaining debt is
55 tonnes, including 15 tonnes of stripping. The command also exposes 60 tonnes mined before
their declared predecessor finished and 40 tonnes taken from a face declared unavailable.

Inputs explicitly use dry metric tonnes, contained grams of one element and 100% project ownership.
A block belongs to exactly one current, backlog or unscheduled population. The tool rejects
over-extraction, duplicate movements, mixed bases, unknown or cyclic predecessors, future-approved
schedules and observations unavailable at the review cut. A same-instant movement cannot establish
that a predecessor finished earlier. Zero metal denominators remain unavailable.

This is arithmetic on supplied declarations. It does not establish an independently observed mine
record, a fitted compliance probability or a calibrated planning recommendation. See
`fmine robot-docs` under `plan_compliance` for the full worksheet contract.

## Check whether execution reverses a plan's advantage

DESIGN (`bd-uxg1`, plan §15.8). Compare candidate plans with one declared baseline under the same
named execution scenarios:

```bash
cargo run -p fmine-cli -- plan execution --input tests/planning/schedule_execution.json --json
```

The synthetic example gives the higher-grade plan a nominal USD 1,000 contribution against the
baseline's USD 800. When its rich face is unavailable, the only declared adjacent substitute supplies
100 dry tonnes and 50 contained grams, contributing USD 200. The plan is flagged brittle for that
scenario: its paired advantage reverses from USD 200 to minus USD 600, while the missed 100 tonnes
remain sequence debt. Substitution cannot erase that debt or create additional block inventory.

Every candidate starts from the same remaining inventory. The evaluator honors declared predecessor
completion, face and crew-role availability, ordered substitutes, and a scenario's per-block attainable
fraction. It retains hypothetical movements, physical balances, stripping debt, source hashes and exact
USD deltas for each case. These are conditional stress tests with assumed inputs; the command does not
fit scenario probabilities, publish an expected-value winner, register a forecast or claim calibration.
See `fmine robot-docs` under `plan_execution` for the worksheet contract.

## Explain an AISC change between selected quarters

**FACT (synthetic example, [BD-333](crates/xtask/tests/public_waterfall.rs)).** Two sites show the
same USD 300 increase per ounce sold. What can a reviewer explain at each site? Try this without
downloading any filings.

```sh
fmine assure public --synthetic --json |
  jq -r '.payload.waterfall.pairs[] | [.subject, .kind, (.total_delta.exact // .refusal.code)] | @tsv'
```

Lmdi Site has enough evidence for six effects. Heap Site publishes no recovery rate, so the
breakdown uses signed cost lines and sales volume. Basis Site has conflicting ownership shares
and Zero Site reports zero sales. Both return a refusal. Inspect `.payload.waterfall.pairs` for
the original cells, intervals and separate printed-rate gaps.

**DESIGN (BD-333).** With the [registered Barrick workbooks](repro/barrick/README.md), select
two releases to inspect a site's cost change.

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

The workspace has `60` member crates (`59` `fmine-*` plan crates plus `xtask`; gated `fmine-simbridge` was permanently retired under `KILL-3` in [`docs/delivery/INT-FSIM-001.md`](docs/delivery/INT-FSIM-001.md)) in 7 layers, each `fmine-*` crate tracked in `registries/loc_budget.toml` (telemetry-only per [`docs/delivery/DECISION-2026-12-08-loc-budget-telemetry.md`](docs/delivery/DECISION-2026-12-08-loc-budget-telemetry.md); see `xtask check-loc-includes` for the non-regressing external `include!()` / `#[path]` test ratchet). All `60` crate manifests and contracts exist in `crates/`; `fmine-cli` currently links `48` workspace crates and `3` direct crates.io dependencies (`ed25519-dalek =2.2.0`, `lz4_flex =0.14.2`, `rustix =1.1.6`; `83`-package Cargo closure, zero unlinked domain crates), `registries/verbs.toml` registers `132` verbs (`105` read-only, `27` mutating), and `fuzz/fuzz_targets/` contains `44` compiling libFuzzer targets. Production binaries (`fmine`, `fmine-verify`, `fmine-mcp`, `fmine-tui`, `fmined`) run synchronously on `std` for M0–M2 auditability (`docs/adr/ADR-RUNTIME-POSTURE-01.md`), while `asupersync =0.6.2` verifies protocol determinism in `fmine-lab` / `fmine-verify` and powers `fsqlite =0.5.1` in `fmine-projection`. Key initial M0–M1 slices include:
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

Every verb is registered in `registries/verbs.toml` (`132` verbs: `105` read-only, `27` mutating, including domain slices for geotech, tailings, workforce, haul, blast, refractory planning, kriging, estimation, HMC-NUTS exploration portfolio, 3D view export, and accounting readiness). Every command prints human text and, with `--format json` (or `--json`), a stable
NDJSON envelope with documented exit codes. Agents get certified numbers or typed refusals, never prose. For 6,400+ lines of worked CLI walkthroughs, see [`docs/cli/WORKED_EXAMPLES.md`](docs/cli/WORKED_EXAMPLES.md).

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

### Test the downloadable mine review

**DESIGN (bd-vmse).** In `web/`, `bun run test` checks the numerical engine and the review calculations.
Before upload, `bun run deploy` also runs `bun run test:release` against the just-built offline file in headless
Chrome. The release check needs the seven original workbook and filing pairs from 2025Q1 through 2026Q3 in
`corpus_of_input_docs/downloaded/{mine_stats,partners}/` and the Q2 2025 and Q2 2026 Barrick AISC
workbooks in `mine_stats/`. It reads them locally with the browser offline.
To check a build without publishing, use a new output directory after building the WASM engine.

```sh
cd web
export OUT_DIR="$(mktemp -d "${TMPDIR:-/tmp}/fmine-review.XXXXXXXX")"
bun run build && bun run test:release
```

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
