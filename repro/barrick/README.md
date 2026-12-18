# Reproducing the Barrick public-lane run

This kit lets anyone check FrankenMining's public-lane run on Barrick's quarterly workbooks. The repository holds
no workbook bytes. You fetch the files from the issuer's own host, a script checks each against the size and
SHA-256 registered in this repository, and the tests check that the run gives the expected state root and counts.

FrankenMining is not affiliated with Barrick; these are Barrick's public files, fetched from Barrick's host.

## What a passing run shows

- With `--through 2026Q3`, the 20 registered files and this code revision give the state root, anchor and instance counts
  in the latest `[[expected]]` row for that `registry_epoch` in [`expected.toml`](expected.toml). The historical
  `--through 2026Q2` run retains its 18-source epoch and its own regression pin. Without a cutoff, the CLI can
  include local filing evidence in the root. `tests/e2e/m0_public.sh --issuer barrick` replays the full saved
  envelope and still checks the registered workbook population, numerical census and AISC totals.
- Extraction censuses and Mine Stats family counts are checked against the independent Python readers of the
  same cells (`scripts/oracle/`). The two corrected Q3 Kibali AISC outcomes differ from the frozen aggregator as
  documented below. The root is a reproducibility pin, not a second oracle: it moves whenever the code's output
  moves. Each move appends a
  row to `expected.toml` with its reason and evidence id. Rows are never edited.
- Two values in each row can be recomputed without this code: `registry_epoch` (sha256 over the sorted
  `file<TAB>sha256` lines of the registry) and `census_digest_of_digests` (sha256 over `file<TAB>numeric digest`
  lines in registry order, with the digests from `python3 -I scripts/oracle/fidelity.py`).

## Prospective 2026Q4 intake

**FACT (bd-flsk).** The [original trial](blind_2026Q4.json) uses two revisions. Preserve the unmodified ZIP
from [artifact 15325856520](https://github.com/Dicklesworthstone/franken_mining/actions/runs/46235868175/artifacts/15325856520)
outside build storage. The [run](https://github.com/Dicklesworthstone/franken_mining/actions/runs/46235868175)
built macOS arm64 `fmine` at `6d933570d13790e2360558b574914ce3f6284cf0` on November 29, 2026. Its separate
[SBOM](https://github.com/Dicklesworthstone/franken_mining/actions/runs/46235868175/artifacts/15325602460)
records the same binary SHA-256. GitHub lists expiry on February 27, 2027. The binary has an ad hoc linker
signature. Publisher authentication, the actual disclosure clock and eligibility remain separate checks.

From the repository root, with the 20 registered workbooks already present and the Git objects for
`3977d7f72cad80d4902e36a73123113374f6c122` available locally, set `archive` to the ZIP path and `trial` to a
new absolute directory outside the checkout. These commands work offline with Python 3.11+ and recent Git.

```sh
python3 -IB repro/barrick/test_restore_q4.py "$archive" -v
python3 -IB repro/barrick/restore_q4.py "$archive" "$trial"
codesign --verify --strict "$trial/fmine"
```

The test runs a separate Q3 control and compares the exact envelope, extraction digests and AISC identity
keys. It reports classification differences separately. **FACT (bd-flsk, December 14 replay).** Of 2,915
unique identities, 2,489 had the same state. For the other 426 cost-of-sales-per-ounce identities the
reader refused for lack of an attributable share. The importer classified 343 as consistent and 83 as
undecidable. The restore command verifies the ZIP, binary, registry prefix,
seven reader files and workbook bytes before writing the intake directory. Keep its original record intact.

**FACT (bd-prmn.10, historical Q3 only).** The test separately runs the site and region readers from
`3977d7f7` on those 426 cells. They agree with the importer on 373 of 375 site rates and all 51 regional
rates, bringing the historical comparison to 2,913 of 2,915. Both remaining refusals are Kibali
(`Barrick_Q3_2026_AISC.xlsx`, `Q3 2026!L19` and `YTD Q3 2026!L19`). The test prints their source hash
and checks [E860](../../planning/mor/MOR_CASE.md) directly. The operating adjustment is zero and the
sustaining adjustment comes after total cash costs. Both rates fit the printed amounts and fail if
ownership is applied again. The original refusals stay in the comparison. The Q4 protocol is unchanged.

**DESIGN (bd-s9j3.4).** After disclosure, use the restored launcher for both steps. Clear any inherited
`FMINE_WORKSPACE`, `FMINE_BLIND_RECORD` and `FMINE_FETCH_BASE` overrides. Supply the two issuer URLs directly.

```sh
export FMINE_FETCH_UA='OpenAI File Downloader, XaiImageApiFetch/1.0'
"$trial/scripts/register_vintage.sh" "$mine_stats_url" "$aisc_url"
```

Review the two rows and add the filed-page evidence as described below. Append them to
`$trial/registries/sources/barrick.toml`. Copy the two sealed inputs from the incoming directory's
`oracle_root/corpus_of_input_docs/downloaded/mine_stats/` to the restored corpus under their registered
names. Set `incoming` to that intake's absolute directory. Preserve all receipts, including refusals.

```sh
FMINE_BIN="$trial/fmine" "$trial/scripts/register_vintage.sh" --run 2026Q3 "$incoming"
```

The `trial_comparison` event confirms the frozen comparisons. Inspect table refusals separately. Partial
agreement requires a cell-by-cell comparison. A rehearsal cannot establish a prospective Q4 outcome.

## Check a saved report

**DESIGN (bd-yyoi).** From the repository root, use Python 3.11+ with openpyxl 3.1.5 and the
registered workbooks. A reviewer needs the saved JSON and the original workbooks through its cutoff.
The comparison runs offline. To prepare an example, save the report in a new private directory.

```sh
review="$(mktemp -d "${TMPDIR:-/tmp}/fmine-review.XXXXXXXX")"
fmine assure public --issuer barrick --through 2026Q3 --json > "$review/assurance.json"
python3 -IB repro/barrick/check_assurance.py "$review/assurance.json" --through 2026Q3 \
  --cell 'Barrick_Q3_2026_AISC.xlsx:Q3 2026!L19'
```

Use the same `--through` on each command. Omit it on both for an expanded report. Omit `--cell`
to check the workbook population without printing a selected value. The JSON result on stdout
identifies the exact report by SHA-256. Diagnostics go to stderr. A mismatch exits nonzero.
With a cached copy of openpyxl, the Python command can be prefixed with
`uv run --offline --no-project --no-python-downloads --with openpyxl==3.1.5`.

**FACT.** The comparison checks the source census, Mine Stats claims, identities and reprints.
It checks each visible AISC table's cash-cost and sustaining-cost totals and the three per-ounce
rates against the workbook rows, including their units, ownership evidence, operands and states.
Every line of the reconciliation table, including ounces sold and co-product rates, is checked
against its source. Each reprint must cite the earliest registered observation. Withheld zeros
stay outside the numeric comparisons. A changed basis, publication status or displayed amount
requires review. Try `L9` and `L16` in the example to distinguish the two non-controlling interest
rows. Inputs without their own identity have null family and state. Supporting schedules outside
the table, appended filings, signatures and the overall M0 verdict remain outside this comparison.
See [E860](../../planning/mor/MOR_CASE.md) for the Kibali example.

**FACT (E451–E452).** The 2024Q1 and 2024Q2 cuts contain only Mine Stats. The first AISC workbook
appears in 2024Q3. An earlier cut must have zero AISC targets, while each registered AISC workbook
through a later cutoff must contribute visible identities.

**DESIGN.** On real runs `tests/e2e/m0_public.sh` reads the originals before running the executable,
then repeats that read and requires the same population digest before opening the measured report.
Set `FMINE_ORACLE_PYTHON` to an interpreter with openpyxl, or use the default Python or offline uv
cache. The synthetic command does not use the workbook reader. Keep extracts and reports out of git.

### Review differences offline

**DESIGN (bd-504e.6).** To make a standalone review from the saved report above, use a new output path.

```sh
python3 -IB repro/barrick/check_assurance.py "$review/assurance.json" --through 2026Q3 \
  --review "$review/review.html"
```

Open the HTML file in a browser with JavaScript enabled. It embeds the selected evidence and makes
no network requests. The command prints the page's SHA-256 alongside the report and workbook population
hashes. Keep that output separately if you want to check the page bytes later. A real run of
`tests/e2e/m0_public.sh --issuer barrick --through 2026Q3 --run-dir "$review/m0"` also writes
`review.html` in its run directory after the checks pass. Use a fresh directory for each run.

- Search **Total Gold 2024Q1 AISC** for E474. Compare the original QTD!G23 and later QTD!N22.
  A printed change alone cannot identify the correct figure.
- Search **Veladero 2025Q4 J19** for the quarter, or **Veladero vintage:2025Q4** to include earlier
  periods printed in that release. The two amount ranges answer separate questions. What sales
  volume would fit the printed cost and rate? What cost would fit the printed sales volume and rate?
  Expand each release to see the calculation and the cells for all three rates.
- **INFERENCE (E691).** In `Barrick_Q4_2025_AISC.xlsx`, sheet `Q4 2025`, J5 prints USD 67 million,
  J18 prints 47 thousand ounces sold and J19 prints USD 1,526/oz. Allowing half a unit on both
  cost and rate gives 43.563–44.248 thousand ounces, rounded outward. Asking for the underlying
  sales series is justified. The arithmetic cannot establish which figure or basis changed.
- **DESIGN (bd-prmn.11).** The reader independently checks the separate one-cell cost-of-sales
  records and their failure intervals. It applies the registered share only when the operating
  adjustment calls for it. Regional weights use member rates and ounces. The three-rate comparison
  treats each total as rounded once and intersects the possible sales ranges before rounding for
  display. The component-sum classification stays in force. The same checks and evidence requests
  appear in `--cell` output for unresolved cost of sales.
- Select **Totals to reconcile**. Each subject, period and cost calculation appears once. Expand
  the inputs for each release. A repeated finding requires the same state, reason and arithmetic
  inputs even when the workbook column moved. A line whose sign would close the difference is a
  hypothesis to check with the issuer.
- Filter for **Ownership conflict** to compare the printed and registered Porgera shares. **Regional
  boundary** shows the E461 filing note. Neither comparison generates a numeric change.
- **Print finding** includes the selected evidence, workbook hashes and coverage limits. The review
  covers Mine Stats changes, groups of incompatible Mine Stats figures, cost-table exceptions and
  year-over-year changes in gold-site all-in sustaining costs (AISC).
  It supplies no independent human confirmation or external-use clearance.

#### Explain a change in cost per ounce

**DESIGN (bd-kr93.4).** Select **AISC changes** and search for **North Mara 2026Q2**. To open
that comparison directly, pass the later quarter's original AISC rate cell when creating the review.

```sh
python3 -IB repro/barrick/check_assurance.py "$review/assurance.json" --through 2026Q3 \
  --cell 'Barrick_Q2_2026_AISC.xlsx:Q2 2026!M21' --review "$review/north-mara.html"
```

**INFERENCE (E877).** North Mara's printed rate rose from USD 1,292 to USD 2,577 per ounce sold.
Recomputing both rates from the displayed costs and ounces explains USD 1,233.51 of the USD 1,285
change. The remaining USD 51.49 is the change in the gap between printed and recomputed rates.
The six effects split only the recomputed amount. The grade illustration shows why even a breakdown
that adds up cannot establish what caused the change.

- **FACT (E877).** Veladero reports recovery as `n/a`. Its comparison uses total cash costs, signed
  sustaining adjustments and sales volume. A range containing zero leaves the direction uncertain.
  Search **Hemlo 2025Q3 vintage:2024Q3** for a refusal where the site header omits the ownership share.
- **FACT (E878).** On **AISC changes**, expand the excluded copper comparisons and select **Zaldívar**.
  Each comparison shows both original worksheet titles and workbook hashes. Copper sales cannot
  supply the gold ounces needed for this rate. The seven Zaldívar comparisons through 2026Q3
  carry `FMINE-REF-105` and stay outside the 98 gold-site comparisons.
- **DESIGN.** The checker reads the original same-quarter site populations through the cutoff.
  For gold it checks input Claims and cells, exact rates and gaps, signed contributions, closure
  and rounding ranges. For copper it checks each exclusion against the two source worksheets.
  It recounts company and regional rows without independently checking their arithmetic.
  The `gold_aisc` summary is separate from visible and hidden worksheet findings.
- **FACT (E860, E877, E878).** The standalone historical census retains its earlier Kibali refusal. For
  `Barrick_Q3_2026_AISC.xlsx`, sheet `Q3 2026`, the registered check uses operating non-controlling
  interests at L9 for the cost-of-sales test. The sustaining adjustment at L16 belongs to a later
  subtotal. This admits the Kibali comparison without applying the ownership share twice.

#### Check a total on a hidden worksheet

**DESIGN (bd-prmn.12).** Switch to **Hidden sheets** to see exceptions on worksheets the issuer
hid in the source files. The reader checks the original cells, recomputes each state and checks
the exception arithmetic, labels and citations. The `hidden_aisc` summary and its findings stay
outside visible totals, first publications and restatement histories. Each appearance is separate.
For a hidden exception, `--cell` opens that finding in the local page.

```sh
python3 -IB repro/barrick/check_assurance.py "$review/assurance.json" --through 2026Q3 \
  --cell 'Barrick_Q4_2024_AISC.xlsx:Q4 2023!J11' --review "$review/north-america.html"
```

**INFERENCE (E815, E821).** On the hidden `Q4 2023` sheet in the Q4 2024 workbook, North America
total cash costs in J11 are USD 541 million. J5 through J10 give 1,167 − 280 − 40 + 0 + 0 − 307
= USD 540 million. The USD 1 million difference fits a total rounded once from unrounded amounts.
It fails the declared sum of displayed components. Confirm the rounding method before interpreting
that difference. The cell supplies no evidence of what readers saw in the original Q4 2023 release.

#### Trace a production discrepancy across quarters

**DESIGN (bd-504e).** Select **Linked discrepancies** or open the group containing a particular cell.
Use the same cutoff as the saved assurance report. The page keeps every finding available.

```sh
python3 -IB repro/barrick/check_assurance.py "$review/assurance.json" --through 2026Q3 \
  --cell 'Barrick_Q2_2026_Mine_Stats.xlsx:QTD!B8' --review "$review/phoenix.html"
```

The JSON target lists each identity using the cell. When a group of ownership, cumulative and
site-sheet checks fails, `linked_conflict` includes the source workbooks, hashes, individual checks
and every smallest set of printed bounds that could be set aside to make the equations fit. Each
range is conditional on keeping the other bounds and all equations. A null group conveys no verdict
on other checks, including regional subtotals.

- **INFERENCE.** Search **Phoenix 2026Q2**. Compare the Q1 and Q2 Mine Stats workbooks at
  `QTD!B8:C8` with `YTD!B8:C8` in the Q2 workbook. Both quarterly ownership checks fail under
  whole-koz rounding at the printed share. The half-year ownership check fits. Ask for unrounded
  project and attributable output by quarter and the sequence of ownership and rounding operations.
- **INFERENCE (E113–E114).** Compare **Carlin 2026Q1** and **Turquoise Ridge 2026H1** in reviews
  through Q2 and through Q3. The Q3 workbook adds quarterly and nine-month constraints. For
  Turquoise Ridge, the lower bound on the Q2 workbook's `YTD!B7` rises because Q3 `YTD!C7` sets a
  floor on nine-month attributable production and Q3 `QTD!B7` limits third-quarter project output.
  Use the earlier review to see what could have been inferred at the time.
- **INFERENCE.** Search **Nevada 2024Q4**. Every individual check fits, yet the combined equations
  cannot all hold. Compare the original 2024 columns with the 2025 comparatives. A repeated
  calculation keeps both sets of citations. Matching requires the same periods, roles, displayed
  inputs, units, scope and bases even when the cells move. The arithmetic cannot decide which
  reported figure to change or establish the legal ownership terms.

From the repository root, with the web dependencies, Chrome and Poppler installed, exercise exports
from 2024Q1 through 2026Q3 offline with `bun web/tests/workbook-review.ts "$review/review.html"`.
For 2026Q2 and 2026Q3 the test reads selected printouts in memory with `pdftotext`.

## Run it

You need git, bash, awk, curl, `sha256sum` or `shasum`, Python 3.11 or newer, and Rust through rustup.
The repository's `rust-toolchain.toml` picks the Rust version.

```sh
git clone https://github.com/Dicklesworthstone/franken_mining
cd franken_mining
repro/barrick/fetch.sh
cargo test --locked -p fmine-public -p fmine-cli --lib -- --ignored \
  --skip barrick_pdf_packets_cover_registered_conflicts
cargo test --locked -p xtask --test cli_public_contract \
  --test public_corpus --test public_exact_feas_blame --test public_laap_2023 \
  --test public_keys_aisc --test public_keys_mine_stats --test public_consistency \
  --test public_mine_stats_inventory --test public_mine_stats_vintages -- --ignored \
  --skip test_real_recovery_is_embedded_in_assurance_with_separate_digest
```

`cli_public_contract` checks the historical Q2 CLI pin. `public_corpus` checks the Q3 pin and the sealed
reader results. The separate recovery and PDF-conflict tests require local two-reader transcriptions or a
local technical-report extraction.

### Verifying Hemlo's operating share

DESIGN (bd-504e.4). The AISC and Mine Stats sheets omit Hemlo's percentage. To qualify the six
original releases from 2024Q3 through 2025Q4, use the registered MD&A PDFs for 2024Q3 and all four
2025 quarters, plus the 2024Q4 results release. That release identifies operating ownership on page 12.
Year-end reserve interests have a different scope.

Keep these PDFs in the registered corpus directory locally. The workbook fetcher skips PDFs. With
Poppler's `pdftotext` and MuPDF's `mutool` on PATH, run the following from the project root. Set
`$scratch` to a private directory outside Git.

```sh
python3 -I scripts/oracle/hemlo_ownership.py "$scratch/barrick.toml"
```

The new file includes the current local readings, if any. The command checks each linked document's
bytes, page, operating context and printed share before writing. It refuses an existing output file.
Both readers are software and use the same filing. They provide no human sign-off.
The ordinary `fmine assure public --issuer barrick --json` run reads
`registries/transcriptions/barrick.toml` in its workspace. Use the merged file there after checking
the original registry is still its exact prefix. Keep all transcription files outside Git.
Look for the page citations under `workbook_comparisons.rows[].basis_citations`. The original Claim keys
remain unprinted. Historical `--through` runs deliberately skip local PDF evidence.

### Compare annual gold production and sales across joint ventures

**DESIGN (bd-xzvb.1, bd-xzvb.3). JV-sensitive.** From public filings. No affiliation with
either issuer implied. Keep the output private. Start at the repository root with the registered
Barrick workbooks, FY2024 and FY2025 MD&A PDFs, `pdftotext` and `mutool` on PATH, and the original
FY2023–25 10-K and 20-F files under
`corpus_of_input_docs/downloaded/partners/`. The [Newmont](../../registries/sources/newmont.toml)
and [AngloGold Ashanti](../../registries/sources/anglogold_ashanti.toml) registers give the names
and SHA-256 digests. Use a fresh private `$scratch` directory and set `$original` to the
[FY2023 workbook](2023Q4.toml) from the historical replay below.

```sh
set -e
fmine assure public --issuer barrick --through 2025Q4 --json > "$scratch/assurance.json"
uv run --with openpyxl==3.1.5 python3 -IB repro/barrick/jv_review.py "$scratch/assurance.json" \
  --as-of 2026-03-26 --original-2023 "$original" --review "$scratch/jv.html" > "$scratch/jv.json"
uv run --with openpyxl==3.1.5 python3 -IB repro/barrick/test_jv_review.py "$scratch/assurance.json" "$original" -v
```

Choose a measure in the offline HTML to see both reports, ownership fractions and rounding
ranges on a common project basis. JSON preserves the exact fractions. The cutoff uses SEC filing
dates and inferred workbook release dates. Omitting `--original-2023` leaves that year unavailable.
The review checks original cells against the supplied assurance report for FY2024–25. Two software
readers check the FY2023 workbook and each partner table. These are conditional comparisons.
Confirm the operating scope and obtain independent human readings before using a MirrorCard.

To isolate a difference by quarter, supply the six original Newmont 10-Q filings for Q1–Q3 of
2025 and 2026 and the seven AngloGold Ashanti operating statistics 6-Ks from 2025Q1 to 2026Q3.
The quarterly view checks the Barrick QTD sheets. The December 6-K reports standalone Q4 figures
for Kibali. Newmont's annual column cannot stand in for Q4. The view shows printed 2026Q3 Nevada
amounts without assuming an effective date for the agreement. Use the same private paths as above.

**DESIGN (bd-xzvb.3).** When the two Barrick production ranges disagree and its scope note names
the four Nevada operations without Long Canyon, the review checks the original project and share
cells for each mine. It shows both column sums and the mine-level ranges. This can narrow a question
to one row even when the columns add up. The inquiry leaves the joint-venture verdict unchanged.

```sh
fmine assure public --issuer barrick --through 2026Q3 --json > "$scratch/through-q3.json"
uv run --with openpyxl==3.1.5 python3 -IB repro/barrick/jv_review.py "$scratch/through-q3.json" \
  --as-of 2026-12-15 --quarters --review "$scratch/quarters.html" > "$scratch/quarters.json"
uv run --with openpyxl==3.1.5 python3 -IB repro/barrick/test_jv_review.py \
  "$scratch/through-q3.json" "$original" --quarters -v
```

### Compare both partners directly in the terminal

**DESIGN (bd-xzvb.1, bd-xzvb.3).** Use the registered Mine Stats workbook and the partner's original
10-K or 20-F for a calendar year, or 10-Q or 6-K for a quarter. The reader covers FY2023–25 and
2025Q1–2026Q3. Run from the directory containing the registries and originals.

```sh
fmine mirror --asset ngm --period 2025 --as-of 2026-03-26 --format markdown
fmine mirror --asset pueblo-viejo --period 2026Q3 --as-of 2026-12-15 --format markdown
fmine mirror --asset kibali --period 2026Q3 --metric production --as-of 2026-12-15 --format markdown
fmine mirror --asset kibali --period 2026Q3 --metric sold --as-of 2026-12-15 --json
```

The production comparison asks whether one project total could round to all three prints. Sales
use just the two attributable prints. At Kibali each issuer reports 45% of the project. The remaining 10%
belongs to SOKIMO (E560). Each whole-koz print allows half a koz on either side before division by
its interest. A conflict identifies incompatible assertions without choosing a correct reporter.

For Nevada Gold Mines, read the cited Barrick scope note before interpreting a conflict. Confirm
whether each partner included Long Canyon for that period. The Q3 2026 comparison refuses pending
dated ownership terms. Newmont excludes Pueblo Viejo from attributable sales and reports no
standalone Q4 10-Q. The command refuses those requests instead of substituting annual values.

To check every native result against the independent readers, create a private FY2023 directory
under the fresh scratch path used above and put the build under test first on PATH.
Keep actual copies inside the directory because the
reader checks that each source resolves within its workspace. This leaves the M0 population unchanged.

```sh
set -e
old=$(mktemp -d "${scratch:?}/jv.XXXXXXXX")
docs=corpus_of_input_docs/downloaded
mkdir -p "$old/registries/sources" "$old/$docs/partners" "$old/$docs/mine_stats"
cat registries/sources/barrick.toml repro/barrick/2023Q4.toml >> "$old/registries/sources/barrick.toml"
cp registries/sources/newmont.toml registries/sources/anglogold_ashanti.toml "$old/registries/sources/"
cp -L "$original" "$old/$docs/mine_stats/Barrick_Q4_2023_Mine_Stats.xlsx"
cp "$docs/partners/nem-20231231.htm" "$docs/partners/au-20231231.htm" "$old/$docs/partners/"
uv run --with openpyxl==3.1.5 python3 -IB repro/barrick/test_jv_review.py \
  "$scratch/through-q3.json" "$original" --quarters --native "$old" -v
```

The publication cutoff uses the dates and evidence labels in today's registry, including inferred
workbook dates. These automated checks are JV-sensitive and carry no human review credit. To use
the separate transcription route, specify both issuers and both documents explicitly.

### Review a site's guidance at a quarterly cutoff

**DESIGN (bd-230t.5).** From the repository root use the registered Mine Stats workbooks and
original guidance PDFs for the selected site. The checked-in transcription register names those
documents. Keep the originals in the private corpus. Run with `fmine` on PATH, or specify its
path with `--fmine`. An optional `--workspace` selects a separate registry and corpus.

```sh
python3 -IB repro/barrick/guidance_review.py --site north-mara --metric aisc \
  --through 2026Q2 --as-of 2026-08-10 --out north-mara-h1.html
python3 -IB repro/barrick/guidance_review.py --site lumwana --metric c1 \
  --through 2026Q3 --as-of 2026-11-09 --out lumwana-q3.html
```

Open the new local file with JavaScript enabled. The reader runs `guidance completion` and
`track-record --as-of` at the same cutoff. Earlier quarters use their own registered release dates.
If the selected guidance postdates the quarter’s results, the review stops and gives the
release date to use. This keeps later revisions out of the earlier decision.
The annual table keeps the earliest registered guidance in matching units and only original
annual outcomes. An absent original remains missing even if a later comparative prints a number.
The default workbook set lacks the original FY2023 release. The FY2023 replay below shows how to add it.

**DESIGN.** The cost ceiling uses the upper annual rate H, year-to-date sold volume Y,
year-to-date unit cost R and a positive remaining sales volume S. The remaining cost allowance
is H × S + (H − R) × Y. Use the same Y in both terms. For gold, divide the result by 1,000 to
convert thousand USD to million USD. For copper, million pounds times USD per pound already
gives million USD. When the full year-to-date rate range exceeds a positive H, the sales volume
at zero remaining spend is (R − H) × Y / H. The reader compares both spending endpoints with
the native calculation before writing the page. Entering a volume never changes the historical
matches or the earlier guidance. Print to include the active assumption and source hashes.

The available metrics are gold AISC or TCC and copper AISC or C1. Only a checked joint result
counts as a match. Missing sequences, seasonal context and production-only technical evidence
are shown separately. These retrospective comparisons establish neither historical registry
completeness nor a probability of meeting guidance.

With Bun, the web dependencies, Chrome and Poppler installed, run
`bun web/tests/guidance-review.ts "$scratch/new-reviews"` with a fresh destination. It invokes
the public commands, checks the release boundary, then opens and prints the reports offline.

### Compare site costs and test a remaining budget

**DESIGN (bd-230t.6).** Repeat `--site` to see which operations need the largest dollar
reduction to meet the upper end of annual unit-cost guidance. Use AISC across gold and copper,
TCC for gold or C1 for copper. Keep each row on its printed ownership basis.

```sh
python3 -IB repro/barrick/guidance_review.py --site north-mara --site lumwana --site cortez \
  --metric aisc --through 2026Q3 --as-of 2026-11-09 --out cost-pressure.html
```

**FACT.** Expand a site's sources for the annual guidance, year-to-date figures, sales
assumption, workbook cells, PDF locators and document hashes. A missing assertion or unusable
cell leaves the site listed with its refusal. An integrity failure stops the report.

**INFERENCE.** The starting case repeats last year's remaining sales at this year's
year-to-date unit cost. The gap is (R − H) × (Y + S), divided by 1,000 for gold. Rows are
ordered by the lower end of this gap in USD millions. Positive values measure the reduction
in the cost numerator needed to reach the ceiling. Negative values show room under it.
Production and sales have separate requirements. Do not add sites or interpret the amounts
as forecast overruns, cash savings or the probability of a miss.

Select a site to change sales or enter fixed remaining spend in USD millions. Zero is a
budget and negative spend means net credits. Leave spend blank to keep the year-to-date
rate. With fixed spend, compare the sales threshold under favorable rounding with the
volume that covers every rounding case. Decisions use exact fractions before the display
rounds outward. Print to retain the assumptions and evidence. Edits leave the table and
the original historical comparisons intact.

### Replaying operating guidance against the original FY2023 outcomes

DESIGN (bd-bi9f.13). Keep the M0 registry at 20 workbooks. The 2024 annual workbook gives a later
comparison for FY2023. To score the original release, add [the historical workbook](2023Q4.toml)
in a separate data directory. From the repository root, start with the registered workbooks and
16 MD&A PDFs from 2022Q4 through 2026Q3 under the corpus path below. Use the same PDF readers as
above, a private absolute `$scratch` path outside Git and `fmine` on PATH.

```sh
set -e
replay=$(mktemp -d "${scratch:?}/guidance.XXXXXXXX")
corpus=corpus_of_input_docs/downloaded/mine_stats
mkdir -p "$replay/registries/sources" "$replay/registries/transcriptions" "$replay/$corpus"
cat registries/sources/barrick.toml repro/barrick/2023Q4.toml >> "$replay/registries/sources/barrick.toml"
ln -s "$PWD/$corpus"/Barrick_Q*.xlsx "$PWD/$corpus"/Barrick_Q*_MD-A.pdf "$replay/$corpus/"
FMINE_WORKSPACE="$replay" FMINE_FETCH_UA='OpenAI File Downloader, XaiImageApiFetch/1.0' bash repro/barrick/fetch.sh
python3 -I scripts/oracle/barrick_guidance.py --workspace "$replay" "$replay/registries/transcriptions/barrick.toml"
fmine track-record --issuer barrick --workspace "$replay" --json
fmine track-record --issuer barrick --workspace "$replay" --as-of 2026-12-13 --json
```

FACT (bd-bi9f.13). The 628 ranges include repeated guidance. The 148 FY2023 ranges resolve against
40 distinct annual cells on the inferred 2024-02-14 publication date. Compare `--as-of 2024-02-13`
with `--as-of 2024-02-14`. The undated report retains 12 header refusals for copper in millions
of pounds outside the kt series. The two software readers provide no human review or evidence
of advance registration.

To include the two FY2026 examples in E586 and E587, link the registered annual information form
before the Python step and add `--include-aif` to that step.

```sh
ln -s "$PWD/corpus_of_input_docs/downloaded/Barrick_AIF_2025.pdf" "$replay/corpus_of_input_docs/downloaded/"
```

FACT (bd-bi9f.14). The six extra ranges on PDF pages 31–32 (printed pages 30–31) first appear in
the 2026-02-27 cut. Page 102 records the Lumwana ownership chain and page 153 incorporates the
MD&A cost reconciliations. North Mara reaffirms earlier guidance. The annual form alone cannot
supply a missing ownership label for the Lumwana workbook in `guidance completion`.

FACT (bd-bi9f.15). Add `--include-lumwana` to the Python step to read 13 operating summaries and
38 more guidance ranges from the same MD&As. The FY2023 Q3 filing contributes two rates only.
Each later filing contributes production in kt, C1 and AISC. The original guidance row says
“Lumwana”. The separate operating heading supplies the share. For example, Q3 2026 PDF pages
10 and 27 give the ranges and the share respectively. Both options may be used together.

```sh
fmine guidance completion --workspace "$replay" --issuer barrick --site lumwana --through 2026Q3 --as-of 2026-12-13 --metric c1 --json
```

### Comparing FY2023 copper production in millions of pounds

DESIGN (bd-bi9f.19). In a fresh FY2023 replay directory, replace the transcription step with
the first command below. The second command selects the original workbook's inferred availability
date. Try `2024-02-13` to see the same forecasts before the original outcomes are available.

```sh
python3 -I scripts/oracle/barrick_guidance.py --workspace "$replay" --include-mlb --include-lumwana "$replay/registries/transcriptions/barrick.toml"
fmine track-record --workspace "$replay" --issuer barrick --as-of 2024-02-14 --json
```

FACT. The Q4 2022 and Q1–Q3 2023 MD&As give attributable production in M lbs on PDF pages
12, 13, 14 and 14. Compare `production_mlb` against the Q4 2023 Mine Stats workbook.

| Site | Disclosures | Range (Mlb) | Original (Mlb) | Annual site cell | Attributable cross-check |
|---|---:|---:|---:|---|---|
| Jabal Sayid | 4 | 65–75 | 71 | `Minestats4!H49` | `YTD!C29` |
| Lumwana | 3 | 260–290 | 260 | `Minestats4!D49` | `YTD!C28` |
| Zaldívar | 4 | 100–110 | 89 | `Minestats4!F49` | `YTD!C27` |

DESIGN. Count one earliest registered range per site. Lumwana's displayed 260 sits at the lower
bound and its rounding interval crosses that bound. Its Q4 2022 forecast lacks an admitted
operating share, so the series starts with Q1 2023. All three reports cite the Q4 2023 MD&A
on PDF page 46 for the annual outcome's 100% interest. Early consolidated copper sales cannot
supply the attributable C1 or AISC denominator.
Keep these production scores separate from the later kt series.

### Replaying 2024 completion on the release date

DESIGN (bd-230t.2). Use the FY2023 recipe above in a fresh replay directory. Before running
`fetch.sh`, append the three [interim workbook pins](2023-interim.toml) to the replay registry.
Then run the fetch and Python steps, adding `--include-lumwana` to the Python command.
The default assurance registry stays at 20 workbooks.

```sh
# Before fetch.sh
cat repro/barrick/2023-interim.toml >> "$replay/registries/sources/barrick.toml"
```

```sh
# After fetch and transcription
fmine guidance completion --workspace "$replay" --issuer barrick --site lumwana --through 2024Q1 --as-of 2024-05-01 --metric c1 --json
fmine guidance completion --workspace "$replay" --issuer barrick --site north-mara --through 2024Q1 --as-of 2024-05-01 --metric aisc --json
```

FACT (bd-230t.2, bd-230t.3). The Q1 2023 workbook prints North Mara sales on `Summary QTD!D20`.
Lumwana sales are on `Minestats4!D16`. The Q1 MD&A states the share in endnote 2 on PDF page 68.
The Q2 and Q3 summaries print it on PDF page 37. The sales scenario subtracts prior YTD from prior
FY in million pounds for copper and thousand ounces for gold.

FACT (bd-230t.4). In each original 2023 quarter, `Minestats4!D15`, `F15` and `H15` report production
in million pounds for Lumwana, Zaldívar (50%) and Jabal Sayid (50%). Row 16 reports sales separately.
For the historical comparison, multiply both production rounding bounds by 45359237/100000000 to
obtain kt. The JSON retains the source cell, hash, ownership and conversion factor. The 2024 site rows
already represent kt under W1-DR-02. Those quarters use the kt summary directly.

For Q2 and Q3 use `2024Q2` with
`2024-08-12` and `2024Q3` with `2024-11-07`, respectively.
Porgera retains `FMINE-REF-208` for both gold cost metrics at each cut. The preceding FY sales
cell, `Barrick_Q4_2023_Mine_Stats.xlsx:YTD!D15`, contains a dash.

### Hemlo guidance and the November 2025 sale

DESIGN (bd-bi9f.17). Use the 2024 completion recipe above in a fresh directory. Before the Python
step, link the registered companion release and include Hemlo in the same extraction.

```sh
ln -s "$PWD/$corpus/Barrick_Q4_2024_Results.pdf" "$replay/$corpus/"
python3 -I scripts/oracle/barrick_guidance.py --workspace "$replay" --include-hemlo --include-lumwana "$replay/registries/transcriptions/barrick.toml"
fmine guidance completion --workspace "$replay" --issuer barrick --site hemlo --through 2024Q1 --as-of 2024-05-01 --json
fmine track-record --workspace "$replay" --issuer barrick --site hemlo --as-of 2026-02-05 --json
```

FACT. The 11 guidance tables from 2023Q1 through 2025Q3 each give three Hemlo ranges. The reader
checks the ownership separately. The Q4 2023 MD&A and Q4 2024 results release give the operating
share on PDF pages 24 and 12 respectively. The FY2025 workbook footnote at `YTD!A32` limits
the results to the November 26 closing date. The 12 guidance rows for that year remain unscored.
The Q4 2025 MD&A lists Hemlo under divested sites and supplies no FY2026 ranges.

### Comparing operating cost of sales per ounce or pound sold

DESIGN (bd-bi9f.20). Start a fresh FY2023 replay as above. After fetching the workbooks, link
the Q4 2024 results release for Hemlo and use these commands in place of the transcription and
report steps. The default reader leaves cost of sales out.

```sh
ln -s "$PWD/$corpus/Barrick_Q4_2024_Results.pdf" "$replay/$corpus/"
python3 -I scripts/oracle/barrick_guidance.py --workspace "$replay" --include-hemlo --include-lumwana --include-cos "$replay/registries/transcriptions/barrick.toml"
fmine track-record --workspace "$replay" --issuer barrick --as-of 2026-12-13 --json
fmine track-record --workspace "$replay" --issuer barrick --site jabal-sayid --as-of 2024-02-14 --format markdown
```

FACT. Footnote a in each Operating Division Guidance table defines cost of sales on an
attributable sold basis. Compare the Q4 2022 MD&A on PDF page 12 with the Q4 2023 Mine Stats
workbook. Jabal Sayid's $1.60/lb at `YTD!E29` fell below $1.80–2.10/lb. Carlin's $1,254/oz at
`YTD!E5` exceeded $1,030–1,110/oz. The report includes each file's SHA-256 and the printed range.

FACT (16 registered MD&As, 2022Q4–2026Q3). Count each `cos_usd_per_oz` or `cos_usd_per_lb`
disclosure once after reader agreement. The last column counts only the earliest registered
disclosure for each site and year.

| Fiscal year | Gold ranges | Copper ranges | Ranges scored against original | Site-years scored / covered |
|---|---:|---:|---:|---:|
| 2023 | 51 | 11 | 62 | 16 / 16 |
| 2024 | 52 | 12 | 64 | 16 / 16 |
| 2025 | 48 | 12 | 52 | 13 / 15 |
| 2026 | 40 | 12 | 0 | 0 / 13 |

DESIGN. The eight FY2025 Hemlo and Tongon disclosures lack full-year outcomes after disposal.
FY2026 remains open. Four FY2026 Loulo-Gounkoto ranges exclude purchase price allocation and
stay outside this comparison.
Leaving out the original FY2023 workbook keeps all 62 original scores unresolved, even though
56 later comparisons are available. These are descriptive comparisons of issuer reports.

### Checking the same original outcome across reports

DESIGN (bd-bi9f.21). Use the FY2023 replay and Q4 2024 results release above. To include all
the annual series and the price evidence, run the transcription command once in a fresh replay.

```sh
python3 -I scripts/oracle/barrick_guidance.py --workspace "$replay" --include-hemlo --include-lumwana --include-mlb --include-cos --include-prices "$replay/registries/transcriptions/barrick.toml"
fmine track-record --workspace "$replay" --issuer barrick --site hemlo --as-of 2026-12-13 --json
fmine track-record --workspace "$replay" --issuer barrick --site hemlo --cohort-as-of 2026-12-13 --json
fmine track-record --workspace "$replay" --issuer barrick --site hemlo --format markdown
```

FACT. Hemlo's FY2024 AISC is $1,769/oz at `Barrick_Q4_2024_Mine_Stats.xlsx:YTD!G11`.
The Q4 results release on PDF page 12 gives the 100% interest. Look for `operating_share`
in the dated report, `original.outcome.sources` in the cohort and the operating share in the
retrospective citations. The raw workbook Claim retains its unprinted basis. This citation
cannot resolve the FY2025 disposal or qualify a price adjustment.

### Checking the price explanation for an AISC miss

DESIGN (bd-bi9f.18). Use a fresh FY2023 replay directory as above. In place of its transcription
step, request the assumptions and company prices. Select the proxy explicitly when scoring.

```sh
python3 -I scripts/oracle/barrick_guidance.py --workspace "$replay" --include-prices "$replay/registries/transcriptions/barrick.toml"
fmine track-record --workspace "$replay" --issuer barrick --site north-mara --price-subject company --as-of 2026-12-13 --format markdown
fmine track-record --workspace "$replay" --issuer barrick --site porgera --price-subject company --as-of 2026-12-13 --json
(cd scripts/oracle && FMINE_WORKSPACE="$replay" FMINE_REAL_FILES=1 python3 -B -m unittest test_mine_stats_vintage_census.OperatingGuidanceTest.test_royalty_proportionality_gate_real_quarters)
```

**DESIGN (bd-vmse).** Before accepting new guidance readings, run the full oracle suite with the private replay,
the registered reports, both PDF readers and `fmine` on PATH. Check that no cases were skipped.

```sh
(cd scripts/oracle && FMINE_WORKSPACE="${replay:?}" FMINE_REAL_FILES=1 python3 -B -m unittest -v test_mine_stats_vintage_census)
```

For the full workbook run, `FMINE_GUIDANCE_REPLAY="$replay" bash repro/barrick/ci_real_files.sh` enables the same
checks without changing where the fetcher puts the registered workbooks. With no replay supplied the workbook
run still exercises the self-contained oracle tests.

FACT. Each of the 16 MD&As has its own gold and copper assumptions. Annual reports give next
year's assumptions in the outlook sensitivity table. Interim reports give the current year's
assumptions under company guidance. Financial and Operating Highlights gives realized prices for
FY2023–FY2025 and the ten quarters from 2024Q1 through 2026Q2. On page 6 of the Q4 2024 MD&A,
the quarter and the year both end on December 31. Their realized gold prices are $2,657/oz and
$2,397/oz respectively.

DESIGN. The comparison uses the company's realized price as a proxy for the site's price.
The guidance assumption and realized price retain separate citations. Omitting `--price-subject`
requires site prices. The report keeps the unconditional score when evidence is missing or no
single royalty percentage fits every quarter within printed rounding. For North Mara, compare
the bounds for 2024Q1 and 2026Q1 under `ProportionalityRefuted`. This test cannot establish
what caused the miss.

FACT (bd-bi9f.22). For Porgera FY2024, the 2024Q1 royalty is unavailable. In the 2024Q2
and 2025Q1 Mine Stats workbooks, `Minestats2!F33` gives $93/oz and $83/oz. The corresponding
MD&As give company realized prices of $2,344/oz and $2,898/oz on page 5. The report's
`evidence` lists the source files and SHA-256 hashes.

INFERENCE. Even allowing half a dollar of rounding on each input, 92.5/2344.5 exceeds
83.5/2897.5. Look for these disjoint bounds under `quarterly_conflict`. The missing quarter
stays in `missing` and `paired_report` stays null.

### First-registered AISC counts

To reproduce the first-registered AISC counts independently of Rust after fetching the workbooks:

```sh
python3 -I repro/barrick/first_vintage_aisc_census.py
```

This aggregates the existing Python displayed-value, share and region readers, keeping all-file counts
beside first-registered counts and the cited Kibali/Porgera histories. It prints computed counts rather than
a pass/fail verdict. For Q3 2026 the unchanged aggregator retains two Kibali missing-share refusals in the
E859 baseline. E860 separately establishes that these columns have zero operating NCI and nonzero sustaining
NCI: the later sustaining adjustment cannot change the earlier cost-of-sales numerator's basis. Independent
exact interval arithmetic admits both direct rates and excludes applying ownership again. The corrected
candidate therefore has two more consistent outcomes and two fewer refusals than the frozen aggregator:
`(i, ii, iii, iv, v, np)` is `(2737, 3, 4, 101, 0, 70)`, versus `(2735, 3, 4, 101, 2, 70)` in that baseline.
The original reader outputs and expected-root row are retained; tests check the two named corrections and
all remaining census and family-count expectations.

From Q3 2026, the Mine Stats summaries report Rest of World as the combination of Africa & Middle East
and South America & Asia Pacific, consistent with the filed Q3 MD&A, p. 7. The release-dated map applies
to both displayed years. The independent Mine Stats reader checks the new footings and sold-weighted
rates, including the refusals for Loulo-Gounkoto's withheld 2025 comparisons.

To check the Mine Stats identities, cross-vintage pairs and classifications (E867), Mine Stats Claim keys
and values, and visible AISC identities and citations (E868) through 2026Q3, use Python 3.11 or newer
and openpyxl 3.1.5.
Run from the repository root after fetching the registered files.
Choose an empty scratch directory for `$scratch`.

```sh
wb=corpus_of_input_docs/downloaded/mine_stats
python3 -I scripts/oracle/mine_stats_extract3.py "$scratch/extract.json" \
  "$wb"/Barrick_Q[1-4]_2024_Mine_Stats.xlsx "$wb"/Barrick_Q[1-4]_2025_Mine_Stats.xlsx \
  "$wb"/Barrick_Q[1-3]_2026_Mine_Stats.xlsx
python3 -B scripts/oracle/mine_stats_vintage_census.py registries/sources/barrick.toml \
  "$wb" "$scratch/extract.json" --site-quarters "$scratch/sites.json"
cargo run -q -p fmine-cli -- assure public --issuer barrick --through 2026Q3 --json > "$scratch/assurance.json"
python3 -B scripts/oracle/mine_stats_vintage_census.py registries/sources/barrick.toml \
  "$wb" "$scratch/extract.json" "$scratch/assurance.json" --site-quarters "$scratch/sites.json"
```

For the historical Q2 comparison, use `--through 2026Q2` and limit the 2026 extractor inputs to `Q[12]`.

DESIGN (bd-272.7). The first census creates a new file and prints its SHA-256 before assurance runs.
Keep that digest with the independent read. Each workbook, sheet and cell locator maps to
`[category, site, physical period, W1 value]`. Only `numeric` enters the site-quarter denominator.
The file also names every `placeholder`, `post_disposal_zero` and `not_published` cell, including
numbers the issuer printed in a withheld period. Both years of comparison columns are in scope.
The second census checks the file byte for byte before opening the receipt. Omitting `--site-quarters`
on a comparison computes the population in memory without verifying an earlier copy.

DESIGN (bd-272.8). The checker compares each Mine Stats Claim with W1 and the issuer profile. It checks
the printed and effective ownership, metric, unit, regional membership version and evidence, including
the registered Porgera share and copper label corrections. It compares numeric values with the stored
OOXML decimal and the independent displayed text or refusal. It reports differences by locator.
It requires a successful public receipt with all four authority flags false. It does not issue a gate verdict.
`mine_stats_display` counts numeric comparisons across all scopes and periods. The narrower
`mine_stats_site_quarters` count is independent of receipt contents. Neither count scores identities.

DESIGN (bd-272.15). The comparison runs the independent extraction reader on each authenticated workbook.
It checks the visible and hidden sheet counts, cell counts, numeric digest and the file and hash selected
by each citation before checking aggregate totals. `verified_workbooks` and `numeric_cells` cover both
Mine Stats and AISC. For the earlier importer with uncited counts, use the archived Q3 control above.

DESIGN (bd-272.9). Sealing uses only Mine Stats files. Comparing also requires the registered AISC
workbooks through the same cutoff. The checker verifies their bytes, compares visible AISC Claim values
and checks each cited whole amount against its workbook display. `visible_operand_amounts` counts references,
including repeats, Mine Stats components and numeric year labels. A zero displayed as a dash retains its
stored zero even when its Claim is withheld.

DESIGN (bd-272.10). Before reading the receipt the checker locates the five identity families in every
recognized visible AISC table. It compares their exact target cells, subjects, input cells and roles,
including whole unpublished columns, ownership notes, regional members and registered reconstructions.
It reads cited text directly from the visible sheets. It also reconciles the receipt's state and family
counts, exceptions, refusals and unpublished groups with the individual records.

DESIGN (bd-272.11). `visible_aisc_states` reports the workbook calculation for each visible target.
The component sum determines the score. The checker separately tests rounding once, checks signed
residuals and sign-flip witnesses, and uses exact intervals for rates before rounding the displayed
bounds outward. It uses the same-release share label, member weights or registered reconstruction
where applicable. A reconstruction requires the printed inputs alone to miss and the extra component
to close the interval. These results cover the known whole-amount tables. Unsupported operands stop
the comparison. Hidden sheets, independent human review and the prospective blind run remain separate.

DESIGN (bd-272.12). The same comparison uses `mine_stats_census.py` to check all eight Mine Stats
families under their rounded-once construction. It checks each target cell, family and state, refusal
counts by reason, discrepancies and unresolved rates. For ownership, quarter sums and summary-to-site
comparisons, it also checks jointly infeasible groups, minimum correction sets and exact implied ranges.
An identity can pass alone while its group fails. A correction set identifies cells to investigate.

The two `mine_stats_site_quarter_*_coverage` lines count distinct numeric locators in the sealed population.
`anchor` uses the target cell of each equation. `participating` includes its inputs as well, excluding
rates removed from a weighted average because the member reported nil sales. Each view
counts reconstructed restatements and basis conflicts on the later cell only. Reprinting an unchanged
value gives no arithmetic credit. Display refusals count as refused. Cells with none of the five outcomes
count as extraction only. A cell with several outcomes appears in each applicable count and once in
`multiple_states`, so the outcome counts can overlap. Joint decisions are reported separately.

### Checking site rates against reported quantities

DESIGN (bd-272.13, W1 T7 and E846). Add `--site-checks "$scratch/rates.json"` to the comparison
command above. After the receipt checks pass, the census writes a new file and prints a summary.
Use `checks` for individual results and look up each operand in `inputs` by workbook, sheet and cell
to see its file hash, receipt Claim ID, period, ownership and display. Keep the file local.

- Strip ratio uses open-pit waste divided by open-pit ore in the same block.
- For H1, 9M and FY, the previous release's year-to-date rate and this quarter's rate must reproduce
  the cumulative rate. Compare the same physical year, site, metal and ownership, even across sheet moves.
  Each stream must also reproduce its cumulative quantity using the very same weights.
- Weight grades by ore or processed tonnes, G&A by processed tonnes, processing costs by the named stream
  and mining costs by tonnes mined. Open-pit cost uses ore plus waste. The Phoenix grade footnote (W1 T9)
  limits processed grades to the oxide mill. The mine reports no separate mined tonnes destined for that
  mill, so its mined grade stays unresolved.
- Following the C1 site-sheet dictionary and E110, weight royalties and depreciation by sales. Copper
  quantities stay in kt throughout. The scale factor to pounds cancels from the mean.
- HYPOTHESIS (bd-272.14). Recovery can be checked if production P and implied feed metal P/R both add
  across periods. Then the reciprocal of cumulative recovery is the production-weighted mean of 1/R.
  Match the same circuit throughout. A timing difference between production and processing could break
  this assumption. No estimate of actual feed or stockpile movements follows.
- Bounds are exact fractions in the input unit. Allow half a displayed digit on either side, including
  endpoints. For a strip ratio printed with fewer than two decimals, test the point alone and report
  unknown precision if it misses. Missing, ambiguous, withheld or unprinted support earns no credit.

INFERENCE. A fit shows that one equation is possible under those assumptions. A miss can reflect a
different weighting rule or a change of scope. Neither result changes the scored ledger. `by_family`
counts equations. `distinct_cells` and `cells_by_result` cover only the original participating view's
extraction-only site quarters. A locator counts once per result. A numeric quarter with a nil cumulative
rate has an `unavailable` comparison citing that nil. `no_check` counts cells outside all the checks,
and `multiple_results` reports overlap.

### Historical files and cutoffs

For the historical through-2026Q2 counts in E861, pass a separate workspace root to
`repro/barrick/first_vintage_aisc_census.py`.
Place `registries/sources/barrick.toml` from revision `08b06594558d635e09efe5183b38a3d6b6ab7431` in that root,
link the repository's `scripts/` directory, and link only the 18 sources from that registry under
`corpus_of_input_docs/downloaded/mine_stats/`. Verify their recorded sizes and SHA-256 digests before running.

`fetch.sh` reads `registries/sources/barrick.toml`. It downloads only the files that are missing, two seconds
apart, and installs verified downloads atomically on a filesystem that supports hard links. If another run
installs a file during the download, the script verifies that copy in place. A size or SHA-256 mismatch
causes a refusal and leaves the existing file in place. The script prints one JSON line per file and a summary.

Both commands accept the same inclusive cutoff to reproduce the historical Q2 run with its 18
registered workbooks.

```sh
repro/barrick/fetch.sh --through 2026Q2
cargo run --locked -q -p fmine-cli -- assure public --issuer barrick --through 2026Q2 --json
```

The fetcher checks size and SHA-256 for every selected file. Add `--list` to the fetch command to see
the selected files, URLs, sizes and digests without downloading them.

To see the root and anchor yourself:

```sh
cargo run --locked -q -p fmine-cli -- assure public --issuer barrick --through 2026Q3 --json
```

The envelope's `certificate` is the state root and `anchor_id` is the anchor. Compare them with the latest row of
`expected.toml` for that source epoch. `cargo run -q -p fmine-cli -- doctor` lists each registered file as present and verified, or
not. `repro/barrick/ci_real_files.sh` runs the local workbook checks, including the forecast baseline and
timestamp tests. It uses one release executable for both cutoffs, repeat runs, citation verification and
the two missing or altered source controls. Each cutoff must match the latest pin for its own registry epoch.

The same script runs `test_numtok_mda` when `corpus_of_input_docs/labelled/lint_sentences.tsv` is present.
The workbook fetcher does not supply it. To reconstruct it from the ten registered 2024Q1–2026Q2
MD&A PDFs, follow the Poppler instructions in `crates/fmine-io/tests/numtok_mda.rs`. Run the test
on the machine holding the local capture. The script reports an absent capture as `unavailable`
and fails on a changed capture or an empty test selection. The counts measure agreement with one
reader. Independent labelling and adjudication remain open under bd-vnik.1.

## If something does not match

| Symptom | Meaning |
|---|---|
| `fetch.sh` reports a mismatch | The issuer re-posted the file: a new vintage. Never edit the digest; register the new file as a new row. |
| Root mismatch while every fetch verified | The code changed without a new `expected.toml` row, or the run is not deterministic. File a defect. |
| Counts mismatch | An extraction or ledger defect. File a defect. |

## Registering a new quarter

A new quarter is data: two `[[source]]` rows in `registries/sources/barrick.toml`, run by a binary built before
the files existed (bd-s9j3; GATE-BULL-01's blind-layout clause). Barrick's Quarterly Reports feed lists the Q3
2026 release on 2026-11-09; the registered workbooks were retrieved on 2026-11-10 (E859).

1. **Before the release.**
   - Run `repro/barrick/fetch.sh` against the current registry to verify every historical workbook for the
     independent census.
   - Push the revision that will run.
   - Build and sign the blind binary via `/dsr` (Doodlestein Self-Releaser, per
     `docs/delivery/DECISION-2026-12-08-owner-gate-approvals.md`; hosted GitHub Actions workflows were retired on
     `2026-12-08`), producing a locked release `fmine` binary for `aarch64-apple-darwin` from the pushed commit with
     an external release/timestamp digest.
   - Write a **new** pin file for a new trial with the commit, `/dsr` release
     provenance, and `binary_sha256`, and pass that binary to step 5 as `FMINE_BIN`. *(Historical Q3 2026 record in
     `repro/barrick/blind_record.json` preserves legacy GitHub run `41222758273` at `6a46b96`, E854, untouched.)*
2. **On release day, take each URL** from the issuer's quarterly results page. Never construct one: the naming
   rule has already changed once (`Barrick_Q3_2024_AISC.xlsx`, then `AISC_Q1_2025.xlsx`, and Q1 2025 sits under
   `2025/01/`).
3. **Run `scripts/register_vintage.sh <url>...`.** It fetches the files into a new
   `corpus_of_input_docs/incoming/<stamp>/`. Each intake needs its own stamp, even if a previous directory is
   empty. The script snapshots and verifies the workbook bytes for the independent readers and seals their
   output before any fmine run. It then prints candidate `[[source]]` rows with conservative `retrieved_utc`.
   Each sealed extraction census includes the fetched workbook's SHA-256 and the independently enumerated
   AISC identities by sheet, cell and family. Current seals also retain the displayed-value reader's
   state and any refusal reason for each target in `aisc_identity_states`. A dry run carries forward
   reviewed publication evidence and filed-page references when the candidate matches the registered source identity.
   Keep the registry's historical retrieval default unchanged.
4. **Commit the rows alone.** Paste them into `registries/sources/barrick.toml`, then confirm each `kind`. Edit
   the candidate rows to add the same-quarter MD&A PDF URL, the digest of the retrieved PDF and the one-based
   PDF page where the reconciliation starts. Record its SEC accession when available. Keep the frozen subjects
   and labels. Then run `repro/barrick/fetch.sh`.
5. **Run `scripts/register_vintage.sh --run "$prior_quarter" "$incoming_dir"`.** Set `prior_quarter` to the
   latest already pinned quarter before the new release (`2026Q2` when adding `2026Q3`), and `incoming_dir`
   to the sealed directory from step 3. The script checks the sealed workbook population, historical pin,
   and `blind_record.json` binary digest before opening run receipts. It verifies the SHA-256 of the retained
   `run-binary/fmine` copy before and after each invocation. The comparison checks the retained executable and
   reports its SHA-256 in `binary_sha256`. Logs with binary hashes also require the original preflight at
   both starts, including the source registry hash, and a receipt hash at each exit. The comparison verifies
   both ordered starts after the seal, the exact registry and receipt bytes, and integer exit codes of zero.
   Historical logs without these bindings report the missing checks as `null`. A child failure or disagreement
   in the workbook hashes or census returns nonzero. The expanded run and sealed census must
   match every registered workbook by name and SHA-256. Both runs must match the sealed extraction census
   for each historical workbook. The expanded run also checks the sealed per-file census for every addition.
   Archived seals without historical extraction counts and digests report `historical_census_equal` as `null`.
   The comparison reconciles each receipt's reported extraction totals against its workbook rows. An absent
   summary in an archived receipt is recorded as `null` in `extraction_totals_equal`. The `new_numeric_cells`
   counts cover the sealed visible numeric cells in new workbooks. Matching workbook bytes, numeric counts
   and numeric digests verify a workbook's numeric cells. A missing or mismatched digest leaves those cells
   unverified and gives no count of individual errors.
   For each new AISC workbook, the replay lists missing, extra and duplicate identities by sheet, cell and
   family. Any identity population mismatch returns nonzero, even when the total counts agree. A complete
   matching population reports `aisc_identity_population_equal: true`. Each coverage record names its `scope`.
   Older column-only seals report `scope: "column"`. Seals without identity keys report `null` for equality.
   **DESIGN (bd-s9j3.5).** For matching populations, `new_aisc_states` counts agreements and differences
   against the sealed reader. Each `aisc_state_difference` gives the workbook hash, sheet, cell, family,
   both states and any reader refusal. Earlier seals without states report `null`. A different classification
   warrants review because the importer can use additional ownership evidence. It does not fail extraction.
   Separately, `historical_state_change` shows each retained cell whose state changed between the bounded and
   expanded runs. These comparisons apply to the current script. Use the original readers for the Q4 trial.
   The replay checks both receipts' exception and refusal lists against their visible identity rows. The output
   names each new exception and each new refused identity. `new_refusal` includes the workbook digest, cell,
   family and reason. Table-level refusals have their own output records.
   The bounded run uses the historical workbook population. Its root and anchor must match
   the latest pin for that source epoch in `expected.toml`. Use Python 3.11 or newer. The two invocation
   receipts stay in the incoming directory. After the workbook and historical pin checks pass,
   `release_comparisons` reports totals for each new release's Mine Stats and AISC appearances, including
   unchanged figures. `release_finding` shows the importer's comparisons against the earliest registered
   release and the preceding registered release. It retains the workbook hash and cell for every assertion,
   including multiple assertions in a conflict. Older binaries that omit comparison data report
   `not_reported` with null counts. If an earlier seal lacks the complete workbook hashes, repeat
   step 3 in a fresh directory and preserve the original seal and receipts.
6. **Record a new E id** with the blind record, the rows, the sealed readers' numbers and the printed diffs.

E859 records the Q3 2026 source admission and a known-file run with unchanged source selectors. In the later
native replay, the pre-release Apple binary refused `[[subtotal_member]]` in the admitted Q3 registry. It also
refused `retrieved_utc` when only the new source rows were supplied. The blind-layout gate and human census
remain open. See the [delivery record](../../docs/delivery/README.md#two-tests-that-change-the-m0-decision).

## Check the filed HTML cost tables

FACT (BD-057). SEC accession 0001193125-26-453391 contains the Q3 2026 MD&A as Exhibit 99.2.
The offline test verifies the SHA-256 of the complete submission and the original exhibit inside its
`<TEXT>` body. The complete submission supplies a stable snapshot across the observed downloads.
The exhibit web page can include a changing delivery script.

```bash
scratch="$(mktemp -d "${TMPDIR:-/tmp}/fmine-sec.XXXXXX")"
submission="$scratch/0001193125-26-453391.txt"
curl --fail --location --user-agent 'OpenAI File Downloader, XaiImageApiFetch/1.0' \
  --output "$submission" \
  https://www.sec.gov/Archives/edgar/data/756894/000119312526453391/0001193125-26-453391.txt
FMINE_SEC_2026Q3_SUBMISSION="$submission" cargo test -p fmine-io --lib \
  html_sec_filed_cost_cells_match_reviewed_tokens_and_origins -- --ignored
```

Run on the host holding the submission. The file SHA-256 is
`7f90d89d438975b418d05151e15f49b9738429f0e2cfeaf605724396e73d9acc`. The checked denominator is every
numeric origin in nine per-unit cost rows across the two gold panels and one copper panel. The
test checks their printed tokens, decimal precision, table/cell anchors and original byte ranges.
The [reviewed fixture](../../crates/fmine-io/testdata/sec_exhibit_2026q3.tsv) contains these facts.

## Check the filed reserve tables

Use the registered Q4 2024 MD&A (PDF page 77), Q4 2025 MD&A (page 71) and Fourmile deck (page 14).
Place the MD&As in `corpus_of_input_docs/downloaded/mine_stats/` and the deck in `corpus_of_input_docs/`.
Use agreeing readings in the local `registries/transcriptions/barrick.toml`. The GEO recipe uses the
existing `rr_geo_net_*` keys. For Copper, use the recipe's quantity keys, periods, units and basis when
adding readings. Each entry carries the printed token, source hash and page, table, row and column labels.
Run the commands from the repository root.
[Source registry](../../registries/sources/barrick.toml) · [Transcription schema](../../crates/fmine-registry/src/transcriptions.rs)

```sh
cargo run --locked -p fmine-cli --bin fmine -- check tables --issuer barrick \
  --definitions repro/barrick/e692_geo_totals.toml --as-of 2026-02-05 --format markdown
cargo run --locked -p fmine-cli --bin fmine -- check tables --issuer barrick \
  --definitions repro/barrick/fy2024_gold_roll_forward.toml --as-of 2025-02-12 --format markdown
cargo run --locked -p fmine-cli --bin fmine -- check tables --issuer barrick \
  --definitions repro/barrick/e144_copper_roll_forward.toml --as-of 2026-04-16 --format markdown
cargo run --locked -p fmine-cli --bin fmine -- check tables --issuer barrick \
  --definitions repro/barrick/e698_roll_forwards.toml --as-of 2026-04-16 --format markdown
```

The GEO recipe checks the cumulative total in each filing using its own printed annual members (E692).
The Copper recipe uses the 2019 closing stock as the 2020 opening. It checks all six annual balances and
the cumulative depletion and net-change totals (E144, E857). Use the 21 printed reserve and movement cells
as observations. Each movement enters its annual balance and its column total with the original sign.
The report gives the checked conflict and the implied interval conditional on the indicated cell correction
and the other printed rounding intervals.

INFERENCE (E144, Fourmile p. 14). The printed copper balance gives 40,201 − 708 + 131 − 39,361 = 263 Mlb.
Look for `movement_sign_conflicts` in the component. Changing +131 to −131 would leave a 1 Mlb gap in the
annual balance and change the net-change subtotal's gap from 0 to −262 Mlb. The trial has its own conflict
certificate. The deck remains a cross-check, and the result leaves the cause open.

### Follow the filed gold balances from 2019 through 2025

FACT (FY2024 MD&A, PDF p. 77, note 15). The [historical recipe](fy2024_gold_roll_forward.toml)
uses 21 attributable gold quantities. Record each twice in `Moz` on basis `attributable_gold`, using the
printed year as period for annual cells and `2019-2024` for the three totals. Preserve the parentheses
and decimal places. Omit dashes and N/A from the arithmetic.

| Printed column | Annual quantity keys | Total key |
|---|---|---|
| P&P gold | `rr_gold_pp_2019` through `rr_gold_pp_2024` | None |
| Acquisitions and divestments | `rr_gold_ad_2020`, `rr_gold_ad_2021` | `rr_gold_ad_total_2019_2024` |
| Depletion | `fy24_gold_depletion_2020` through `fy24_gold_depletion_2024` | `fy24_gold_depletion_total` |
| Net change | `fy24_gold_net_2020` through `fy24_gold_net_2024` | `fy24_gold_net_total` |

FACT (FY2024 MD&A p. 77 and FY2025 MD&A p. 71). Both filings print 89 Moz for 2024. The FY2025
balance also needs the divestiture magnitude on p. 19, described below.

DESIGN (BD-070). Set `opening_from = "gold_balance_2024"` on the FY2025 MD&A identity to require
one underlying balance at both locators. From the repository root, assemble the two declarations
from the existing recipes. Set `FMINE_PAGES` to the workspace containing the registered PDFs and
agreed readings, including the 21 historical cells above. The first run excludes the later investor
deck. The second includes the deck as a separate cross-check.

```sh
pages=${FMINE_PAGES:-"$PWD"}
work=$(mktemp -d) || exit 1
for mode in filed with_deck; do
  awk -v mode="$mode" '
    NR == FNR { print; next }
    FNR == 1 { print "" }
    /^\[\[identity\]\]/ { ++n }
    mode == "filed" && /^\[\[reserve_row\]\]/ { exit }
    n >= (mode == "filed" ? 2 : 1) { print }
    /^id = "e698_fy2025_mda_gold_balance"$/ { print "opening_from = \"gold_balance_2024\"" }
  ' repro/barrick/fy2024_gold_roll_forward.toml repro/barrick/e698_roll_forwards.toml >> "$work/$mode.toml"
done
fmine --workspace "$pages" check tables --issuer barrick \
  --definitions "$work/filed.toml" --as-of 2026-02-05 --format markdown
fmine --workspace "$pages" check tables --issuer barrick \
  --definitions "$work/with_deck.toml" --as-of 2026-04-16 --format json
```

TARGET (two filed pages plus the p. 19 adjustment). Look for 26 cells, zero refusals and one
checked witness covering eight historical identities, the FY2025 balance and
`e698_fy2025_mda_gold_balance:opening`. Check `checks.refused` even on exit zero. Either filing
can still have a result when the other lacks readings. The Fourmile component adds five cells and one identity.
With `assure public`, use the same definitions and pass the date as `--table-as-of`. That date
applies only to the declared tables.

DESIGN (BD-070). To see the copper and GEO discrepancies beside the gold result, use the same
workspace and add the E144 and E692 declarations. The 62 arithmetic cells should form five
components. Check that the copper and first-filed GEO components remain in state (iii), even
when the filed gold component is consistent. E147 tests a different rounding hypothesis below.

```sh
combined=$(mktemp "$work/combined.XXXXXX") || exit 1
{
  cat "$work/with_deck.toml"
  for name in e144_copper_roll_forward e692_geo_totals; do
    printf '\n'
    sed -n '/^\[\[identity\]\]/,$p' "repro/barrick/$name.toml"
  done
} >> "$combined"
fmine --workspace "$pages" check tables --issuer barrick \
  --definitions "$combined" --as-of 2026-04-16 --format markdown
```

INFERENCE (same two filings, pp. 77 and 71, and FY2025 MD&A p. 19). A way to check continuity without
choosing a rounding tie is to start at 71.1 Moz in 2019 and use 11.8 Moz for the 2022 net change.
Keep every other annual movement at its printed value. The six calculated year ends are 67.6, 69.39,
76.39, 76.79, 89.19 and 85.09 Moz. The first five years sum to −3.11, −24.9 and 46.1 Moz in the three
movement columns. The last three years give −12.9 Moz depletion and 23.8 Moz net change. Each lies
inside its printed rounding interval. This is one feasible arithmetic example. The actual unrounded
figures remain unknown.

### Compare the two filings and the investor deck

The gold balance recipe uses the signed Fourmile movement and the reduction magnitude from the Q4 2025
MD&A (PDF page 19). Record the magnitude under `rr_gold_ad_reduction_2025` with two agreeing readers.
The recipe applies the reduction when it calculates the MD&A balance (E698).

To compare vintages, enter two readings of each price below. Keep the printed dollar sign and decimal
places. Use basis `reserve_prices`, unit `usd_per_oz` for gold and `usd_per_lb` for copper. The period is
the price year, including when a later filing quotes a prior year.

| Source and PDF page | Period | Price quantity keys |
|---|---|---|
| FY2024 MD&A p. 77, note 15, 2024f | 2024 | `rr_gold_price_2024`, `rr_copper_price_2024` |
| FY2025 MD&A p. 71, note 15, footnote a (ii) | 2024 | `rr_gold_price_2024`, `rr_copper_price_2024` |
| FY2025 MD&A p. 71, note 15, footnote a (I) | 2025 | `rr_gold_price_2025` |
| Fourmile p. 14, note 16, 2025g | 2025 | `rr_gold_price_2025` |

In the JSON output, check `issuer_reserves.refused` as well as `pdf_tables`. The balances can close even
when the price needed to compare two filings is missing. E692 compares the same `rr_geo_net_2024` cells
as the two totals. E698 compares signed depletion and net change separately. A `tie_point_only` result
means that the rounding intervals meet at a single endpoint. It leaves the issuer's convention open.
Only a filed report can supply `current_id`. To include the comparison in `assure public`, pass the same
`--definitions` and use `--table-as-of` for the date. Supply both options again to `check citations` when
verifying the saved report.

The E147 recipe checks Fourmile's 2024 reserve balances and net changes under each of the four distinct
price decks on page 14. Use a separate workspace with the source registry, the registered Fourmile PDF
and agreeing readings under the recipe's quantity keys. The reserve readings use the
`<metal>;issuer_attributable;contained` basis and the fiscal periods in the recipe. Include the printed
dollar signs in the price readings, with the `usd_per_oz` or `usd_per_lb` unit and `reserve_prices` basis.
The report shows the declared truncation hypothesis and the alternative-deck results.

```sh
cargo run --locked -p fmine-cli --bin fmine -- check tables --issuer barrick \
  --workspace /path/to/fourmile-workspace --definitions "$PWD/repro/barrick/e147_geo_price_decks.toml" \
  --as-of 2026-04-16 --format markdown
```

## Do not redistribute the files

RISK-31: do not redistribute the files; fetch them from the issuer. Do not mirror them, commit them or attach
them to issues. `.gitignore` keeps `corpus_of_input_docs/` and `*.xlsx` out of git, and CI fails if a workbook
is ever committed.

## Selectors

This section records how the run finds what it reads. It is generated from the code and
`registries/sources/barrick.toml`, and a test fails if the two differ.

<!-- BEGIN GENERATED SELECTORS -->
### Row anchors

A sheet's column-A labels are read lower-cased with whitespace collapsed. Each row below is the first label, top to bottom, that matches one of its labels. A sheet with no cost-of-sales row holds no AISC table; one that has it but lacks another row is refused as a table, naming the row.

| Row | Labels | Match |
|---|---|---|
| Cost of sales | `cost of sales applicable to gold production` | equals |
| Total cash costs | `total cash costs` | equals |
| All-in sustaining costs | `all-in sustaining costs` | equals |
| Ounces sold | `ounces sold` | starts with |
| Cost of sales per ounce | `cost of sales per ounce`, `cos/oz` | equals |
| Total cash costs per ounce | `total cash costs per ounce`, `tcc/oz` | equals |
| All-in sustaining costs per ounce | `all-in sustaining costs per ounce`, `aisc/oz` | equals |

### Subjects

A column header names a subject when it equals a registered subject, or is the subject followed by one lower-case footnote letter. Any other header is reported as unregistered. Regions are segment roll-ups.

- Nevada Gold Mines
- Carlin
- Cortez
- Turquoise Ridge
- Phoenix
- Long Canyon
- Hemlo
- Pueblo Viejo
- Veladero
- Porgera
- Loulo-Gounkoto
- Kibali
- North Mara
- Tongon
- Bulyanhulu
- North America (region)
- Latin America & Asia Pacific (region)
- Africa & Middle East (region)
- South America & Asia Pacific (region)
- Rest of World (region)

### Region members

A region's cost-of-sales rate, where its sheet states an attributable basis, is checked against the members registered for the table's release, weighted by attributable ounces sold. A member the sheet does not print is named as absent; no last release means the row still holds.

| Region | Member | First release | Last release |
|---|---|---|---|
| North America | Nevada Gold Mines | 2024Q1 |  |
| North America | Hemlo | 2024Q1 |  |
| Latin America & Asia Pacific | Pueblo Viejo | 2024Q1 | 2025Q3 |
| North America | Pueblo Viejo | 2025Q4 |  |
| Latin America & Asia Pacific | Veladero | 2024Q1 | 2025Q3 |
| South America & Asia Pacific | Veladero | 2025Q4 | 2026Q2 |
| Latin America & Asia Pacific | Porgera | 2024Q1 | 2025Q3 |
| South America & Asia Pacific | Porgera | 2025Q4 | 2026Q2 |
| Africa & Middle East | Loulo-Gounkoto | 2024Q1 | 2026Q2 |
| Africa & Middle East | Kibali | 2024Q1 | 2026Q2 |
| Africa & Middle East | North Mara | 2024Q1 | 2026Q2 |
| Africa & Middle East | Tongon | 2024Q1 | 2026Q2 |
| Africa & Middle East | Bulyanhulu | 2024Q1 | 2026Q2 |
| Rest of World | Veladero | 2026Q3 |  |
| Rest of World | Porgera | 2026Q3 |  |
| Rest of World | Loulo-Gounkoto | 2026Q3 |  |
| Rest of World | Kibali | 2026Q3 |  |
| Rest of World | North Mara | 2026Q3 |  |
| Rest of World | Tongon | 2026Q3 |  |
| Rest of World | Bulyanhulu | 2026Q3 |  |

### Reconstructions

An identity that closes only when a component published elsewhere is added. The run re-reads the component cell and checks that each listed cell's text starts with the listed prefix; if any check fails, the instance stays undecidable.

| Evidence | Table | Subject | Family | Component | Label checks | Basis |
|---|---|---|---|---|---|---|
| E816 | `Barrick_Q1_2025_AISC.xlsx Q1 2025` | Africa & Middle East | aisc_per_oz | `Barrick_Q1_2025_Mine_Stats.xlsx Minestats3!B32` | `A32` starts `Minesite sustaining`; `B2` starts `Loulo-Gounkoto`; `A3` starts `For the three months ended March 31`; `B3` starts `2025` | reconstructed |
| E816 | `Barrick_Q2_2025_AISC.xlsx Q1 2025` | Africa & Middle East | aisc_per_oz | `Barrick_Q1_2025_Mine_Stats.xlsx Minestats3!B32` | `A32` starts `Minesite sustaining`; `B2` starts `Loulo-Gounkoto`; `A3` starts `For the three months ended March 31`; `B3` starts `2025` | reconstructed |
| E816 | `Barrick_Q2_2025_AISC.xlsx YTD Q2 2025` | Africa & Middle East | aisc_per_oz | `Barrick_Q2_2025_Mine_Stats.xlsx Minestats3!B74` | `A74` starts `Minesite sustaining`; `B44` starts `Loulo-Gounkoto`; `A45` starts `For the six months ended June 30`; `B45` starts `2025` | reconstructed |

### Registered files

| File | Kind | Quarter | URL | URL basis | Bytes | SHA-256 |
|---|---|---|---|---|---|---|
| `Barrick_Q1_2024_Mine_Stats.xlsx` | mine_stats | 2024Q1 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2024/q1/Barrick_Q1_2024_Mine_Stats.xlsx | W1 table | 43668 | `e2e1243ec0549f4c487c773869876e2acade401a0b6cd1141adf4b9296aec840` |
| `Barrick_Q2_2024_Mine_Stats.xlsx` | mine_stats | 2024Q2 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2024/q2/Barrick_Q2_2024_Mine_Stats.xlsx | W1 table | 109832 | `1a73d6d7d4658f923757e873eec147ccc74aa8aada6a439f3c98da8540ff68d5` |
| `Barrick_Q3_2024_Mine_Stats.xlsx` | mine_stats | 2024Q3 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2024/q3/Barrick_Q3_2024_Mine_Stats.xlsx | W1 table | 110573 | `d8786ce96f7129bf4cc240e01d2fe7840bfde0df4082517975578e69d73ead3b` |
| `Barrick_Q4_2024_Mine_Stats.xlsx` | mine_stats | 2024Q4 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2024/q4/Barrick_Q4_2024_Mine_Stats.xlsx | W1 table | 110614 | `f5e7db7c4657927f96e8684b40f9b50c0061fa2e0c22912aa480babdb49ef4cd` |
| `Barrick_Q1_2025_Mine_Stats.xlsx` | mine_stats | 2025Q1 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2025/01/Barrick_Q1_2025_Mine_Stats.xlsx | W1 table | 45695 | `ec5158f8b4624643ee83d0099e4f3354dc550729ebb443a2dbfacfc29315998b` |
| `Barrick_Q2_2025_Mine_Stats.xlsx` | mine_stats | 2025Q2 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2025/q2/Barrick_Q2_2025_Mine_Stats.xlsx | W1 table | 107135 | `599864f9958b5a109530c321e9481fa7d59c53ed2c730be96f51035390a2d822` |
| `Barrick_Q3_2025_Mine_Stats.xlsx` | mine_stats | 2025Q3 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2025/q3/Barrick_Q3_2025_Mine_Stats.xlsx | W1 table | 108497 | `b55b857766195fe90464cf813e7a71a5112439d606a6fc96ec3b6c5f01b58715` |
| `Barrick_Q4_2025_Mine_Stats.xlsx` | mine_stats | 2025Q4 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2025/q4/Barrick_Q4_2025_Mine_Stats.xlsx | W1 table | 117396 | `94f6692acfa5f133b97ae028f172cc9c5e7527945788da7bd9a06ffd11c7eec4` |
| `Barrick_Q1_2026_Mine_Stats.xlsx` | mine_stats | 2026Q1 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2026/q1/Barrick_Q1_2026_Mine_Stats.xlsx | W1 table | 55644 | `ddef08dd544f0df511fc30f53c1dd889bb6878257d394b8baad7ac3dbfa8c5d2` |
| `Barrick_Q2_2026_Mine_Stats.xlsx` | mine_stats | 2026Q2 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2026/q2/Barrick_Q2_2026_Mine_Stats.xlsx | W1 table | 131296 | `cf0d3f4fea9c96f967c138d0aca549f4ff4f4a233bd2c5946c4035bf96c3df8e` |
| `Barrick_Q3_2024_AISC.xlsx` | aisc_reconciliation | 2024Q3 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2024/q3/Barrick_Q3_2024_AISC.xlsx | fetched and verified 2026-10-30 | 40977 | `d063ea7c1cd667a6db9c9de1b3aa4cb0ff2dba4a8cb24f6ce889e56af2fd0ef7` |
| `Barrick_Q4_2024_AISC.xlsx` | aisc_reconciliation | 2024Q4 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2024/q4/Barrick_Q4_2024_AISC.xlsx | fetched and verified 2026-10-30 | 42141 | `f842696915b7a44d00194e01a3bdf4a76d1e52d0e31c2610a91be70afb4b1b4d` |
| `Barrick_Q1_2025_AISC.xlsx` | aisc_reconciliation | 2025Q1 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2025/01/AISC_Q1_2025.xlsx | fetched and verified 2026-10-30 | 32587 | `06951434c3a3e325553dbe25018544c7329bc1a8b6e01ab0d3fcdeba2bb4388e` |
| `Barrick_Q2_2025_AISC.xlsx` | aisc_reconciliation | 2025Q2 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2025/q2/AISC_Q2_2025.xlsx | fetched and verified 2026-10-30 | 41599 | `1cbd6b739a276d64e4752ebbc67c369720ccb8eec16845a4858dccd04fd6d178` |
| `Barrick_Q3_2025_AISC.xlsx` | aisc_reconciliation | 2025Q3 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2025/q3/AISC_Q3_2025.xlsx | fetched and verified 2026-10-30 | 41020 | `62901aaab21d64057422a950e29e0ad2ecebad525e0c2b8b9185e4843d9ecfd3` |
| `Barrick_Q4_2025_AISC.xlsx` | aisc_reconciliation | 2025Q4 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2025/q4/AISC_Q4_2025.xlsx | fetched and verified 2026-10-30 | 40336 | `2ce7b8e46b36d745228487e683b221101c4db3019ba67acedea96967486d6755` |
| `Barrick_Q1_2026_AISC.xlsx` | aisc_reconciliation | 2026Q1 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2026/q1/AISC_Q1_2026.xlsx | fetched and verified 2026-10-30 | 43718 | `dbe567e90730b4ef87330b1eaa539c7289a92781e452b949c24f7b705464ef28` |
| `Barrick_Q2_2026_AISC.xlsx` | aisc_reconciliation | 2026Q2 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2026/q2/AISC_Q2_2026.xlsx | fetched and verified 2026-10-30 | 49738 | `66515a4ae4305de130b72fa1a3a78bf6aa51ac5a10350fc43732bb621c6d0e99` |
| `Barrick_Q3_2026_Mine_Stats.xlsx` | mine_stats | 2026Q3 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2026/q3/Barrick_Q3_2026_Mine_Stats.xlsx | fetched and verified 2026-11-10 | 117080 | `0de125d64fb11c7f29b345336c10c16194597ec2b0d7056061f1eeb0e88caaac` |
| `Barrick_Q3_2026_AISC.xlsx` | aisc_reconciliation | 2026Q3 | https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/2026/q3/AISC_Q3_2026.xlsx | fetched and verified 2026-11-10 | 36406 | `bf3a2a6cb54938cd101191b8bc4edb514200969259b1498201672226cedec604` |
<!-- END GENERATED SELECTORS -->
