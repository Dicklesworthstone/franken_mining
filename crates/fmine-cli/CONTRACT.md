# CONTRACT.md — `fmine-cli`

## 1. Purpose
The `fmine` CLI binary and command-execution library (`WP-06`, `BD-111`–`BD-118`, `BD-071`) exposes the verbs in `registries/verbs.toml` over the `FMT-ENV-1` response envelope, including `doctor` diagnostics, `robot-docs` / `robot schema`, and `repair plan` / `repair apply <digest>` (`PO-ADIT-1`..`PO-ADIT-3`).

- DESIGN (bd-87xv.1). `doctor --segment <directory> --obligations <directory>` verifies complete
  rotating chains and replays obligation lifecycles without modifying inspected files. The optional
  `--emit-clearance <new-path>` requires at least one authority chain and exactly one distinct
  obligation chain, and delegates verification and publication to `fmine-runtime::recovery`.
  It refuses unresolved authority or journal obligations, corrupt/torn chains, duplicate inventories,
  existing outputs and outputs inside inspected chains. It publishes a standalone `CLRN` receipt
  with exact verified file roots, a logical obligation head and four false authority flags. This
  receipt does not clear daemon degradation or authorize execution. Legacy file inspection remains.

- **Crate:** `fmine-cli`
- **Layer:** U
- **Subsystem:** Adit

- DESIGN (bd-o7rb, plan §13.7, PO-STRATA-7). Run
  `strata update --before <worksheet.toml> --after <worksheet.toml> [--verify-full]`
  on complete, explicitly declared active sample inventories in one hard domain. The
  `fmine.strata-bricks.v1` examples in `tests/strata/update_before.toml` and
  `update_after.toml` specify metre coordinates, physical g/t grades, the fixed normal-score
  transform, covariance/search/grid recipe, realization count, source pages and data cutoff.
  Assays unavailable or unrecorded at their worksheet's cutoff refuse. Unknown fields and
  tables refuse. The after cutoff cannot precede the before cutoff.
  - The adapter binds the exact SHA-256 of both worksheets, constructs an immutable before
    snapshot, and invokes the incremental engine. The report retains old/new anchors, affected
    sample/page IDs and causes, removed coordinates, rebuilt/reused counts and physical
    cutoff summaries. Declared code/specification identities are inputs, not authentication
    of a compiler or a geological interpretation.
  - `--verify-full` independently invokes fresh generation on the after inventory and refuses
    any mismatch in the complete snapshot report. Results remain ModelledUncalibrated.
  - This bounded read-only command reconstructs its baseline in memory. It does not persist a
    brick cache or establish the 100-million-block, out-of-core or performance gates.
    Page IDs name declared source dependencies; they are not measured disk reads.

- DESIGN (BD-345). Registered HTML disclosure lint uses the printed attributable company perimeter for
  Total Gold AISC and sales and supported Total Copper AISC, C1 and production equalities. It retains
  source Claim IDs and ownership-label anchors without inventing a scalar ownership fraction. Company
  gold AISC can be reconstructed for quarters and cumulative periods from same-filing rates and sales
  through the existing exact rounding-interval engine. Missing sales, competing assertions, direct
  reported values and insufficient precision stay explicit. Cross-filing company aggregation requires
  perimeter-continuity evidence and currently refuses. Synthetic HTML fixtures cover both equality
  modes, exact weighted arithmetic, publication cuts, mapping changes and draft privacy.

- DESIGN (BD-353 / bd-dvp6, plan §3, §23.6). `decide scheme (--input <scheme.toml> | --public-circular-2026)`
  evaluates exact piecewise compensation-formula exposure over admitted metric definitions and rounding intervals via `fmine-decide::bounds::scheme`. Refuses personal remuneration/identity keys (`FMINE-REF-303`), safety/critical-control metrics (`G-HELM-1`, `FMINE-REF-109`), and wrong metric vintages (`FMINE-REF-502`). Undisclosed adjustment bridges (`--public-circular-2026` citing `E605–E608`, `OPEN-BULL-1`) emit `ambiguity_warning` without fabricating a factor. Ranges straddling thresholds never collapse to points (`SCHEME_NO_CLAIM`, all `INV-002` authority flags `false`).

- DESIGN (BD-336 / bd-chwo, plan §17.5, §32.1, §34.4). `plant met-import --cas <dir> --balance <csv> [--sampler <csv>] [--assay <csv>] [--shipment <csv>] [--feed-tag <csv>] [--strip-personal]`
  quarantines recovery-led metallurgical balance, sampler, laboratory assay, concentrate shipment, and ore feed-tag CSV exports into `FMT-CAS-1` (`CasStore`, root-last) against `registries/io_dialects.toml`, `units.toml`, and `crs.toml`, then evaluates exact-rational monthly recovery parity (`mass_measured` vs `two_product` on exact half-ULP printed rounding intervals, plus separate check-in/check-out MCF). Unregistered columns refuse (`FMINE-REF-107`); personal columns refuse by default (`FMINE-REF-303`, Zambia DPA s.70 `E514`) and are excluded before record construction only under `--strip-personal`; quarantined rows refuse (`FMINE-REF-208`). Parity states (i/ii/iii/iv) are data with exit 0; parity with a biased site statement is never physical truth (`MET_IMPORT_PARITY_NO_CLAIM`, all `INV-002` authority flags `false`).

- DESIGN (bd-7ehc). In `plant met-import`, `COMPOSITE_SAMPLE_ID` on the balance requests a
  separate `composite_review` for each period and species. Supply one site and circuit at 100%
  project basis. This identifier declares one representative full-period sample per measured
  stream, matched to `SAMPLE_ID` in the sampler and assay files. See `tests/plant/composite_*.csv`.
  Require identical physical intervals, collection at or after period end, a unique available
  sampler and same-species assay at the last required statement row's availability, and a
  quantifiable assay. Missing or conflicting support holds the comparison with a typed refusal
  and null result. A held month is a finding in a successful report. The submitted snapshot's
  timestamps are declarations, without independent proof of historical completeness.
  Signed stream differences are composite minus statement metal in metric tonnes. Residuals
  are feed less concentrate and tail before inventory changes. Any difference prompts review,
  even if it cancels in recovery. `table_digest` remains specific to the original parity table.
  Source hashes and row numbers identify the inputs to this conditional comparison. The review
  is null for legacy exports without the optional balance column.

- DESIGN (bd-7ehc, §17.6). Any invoice column on either shipment CSV requests an exact
  copper-only invoice review for every supplied lot at 100% project basis. Each supplied row
  needs `CU_PAYABLE_FRACTION` of contained copper, `PRICE_USD_PER_PAYABLE_CU_T`,
  `TC_USD_PER_DRY_T`, `RC_USD_PER_PAYABLE_CU_T`, `OTHER_DEDUCTIONS_USD` and the signed
  `NET_INVOICE_USD`. Supply explicit zeros. One row per lot and physical interval per vintage.
  The provisional statement must precede settlement. `shipment_restatement.lots[].invoice`
  is null when no invoice columns were submitted. An unpaired row has no change. Invalid
  terms in an admitted row hold the change while retaining the physical comparison and any
  valid counterpart. Malformed numeric tokens fail file quarantine before calculation. A nonzero
  difference on either invoice requires review, including sub-cent differences. Source files,
  hashes and row numbers identify the observations. No claim of payment, regulatory treatment,
  plant-to-shipment lineage, or price attribution to a plant residual.

- DESIGN (bd-7ehc). With `--shipment`, `plant met-import --concentrate-stock <toml>` adds
  `concentrate_stock` to the payload. Use the cost-only openings and movements of a single
  `fmine.stock-value.v1` Cu concentrate account and append one `[[custody]]` row as in
  `tests/plant/concentrate_close.toml`. Bind the original CSV bytes by `balance_sha256` and
  `shipment_sha256`. The period selects one CuT statement. Its physical interval must equal the
  stock interval. Supply receipts from `plant:<period>` and one issue per settled row with
  `id = LOT_ID`. Use only that period's whole settled lots. Provisional rows are never issues.
  Give the separate count ID, end instant, dry tonnes and Cu kg. The retrospective `review_ns`
  declares when the worksheet was available and must cover the statement, count and settlements.
  Missing links or invalid support refuse the request. Any signed difference prompts review,
  including offsetting differences. Costs stay on book quantities. This assumes a common site
  and complete input population. It authenticates neither custody nor the count.
  Repeat `--next-stock <toml> <settled-csv>` in period order using the same balance CSV and
  contiguous, exactly matching books. Each pair adds one `following_periods` entry with its own
  `concentrate_stock` and `shipment_restatement`. Provisional matching covers the first CSV only.
  The shipment list and counts include every settled CSV. Each linked period includes a separate
  `settlement_sensitivity` with replay minus book costs, count minus replay quantities and
  dispatches preceding final evidence for earlier adjustments. A broken link refuses the whole
  comparison. See `tests/plant/concentrate_march.toml` and `tests/plant/shipment_march.csv`.
  With `--quarterly-review-usd <amount>`, each stock period must cover the full UTC calendar
  month named by `YYYY-MM`. The positive threshold applies to the magnitude of the difference
  in carrying cost. In `quarterly_review.quarters`, link `decision.source_period` to the latest
  worksheet available at `start_ns` and `outcome.through` to the eventual closing worksheet.
  The decision is null without available history. Partial quarters show only the supplied span
  and have null `reached_threshold`. At a quarter boundary the next quarter has a pending row
  with a null outcome. Only complete quarters with an opening decision enter `scored`.
  The trigger concerns an extra settlement check. Independent count and plant findings still stand.

- DESIGN (bd-bud6, NS-10). To check stockpile evidence, append one `[[stockpile]]` followed by
  `[[reading]]` rows to the stock worksheet or to a production v2 worksheet with
  `supply_basis = "NS-10"`. The example in `crates/xtask/tests/forecast_plant_outcome.rs`
  exercises both commands and immutable forecast verification. Existing worksheets without
  this evidence remain conditional on their declared inventory. They have no NS-10 result.
  - The header names `site`, `pile`, `element`, `policy`, integer UTC `from_ns`, `to_ns`,
    `decision_ns`, `receipt_ns`, `reclaim_ns` and exact quoted decimals `tolerance_dry_t`,
    `max_dispatch_offset_t`, `opening_g_per_t`, `receipt_g_per_t`, `cutoff_g_per_t`.
    For supply, site and pile must match the grinding boundary and blend. Supply must be
    available by production start and by the earliest forecast registration time.
  - Each reading declares a unique `id`, `site`, `channel`, `boundary`, comma-separated
    instrument `roots`, integer `from_ns`, `to_ns`, `collected_ns`, `available_ns`, `recorded_ns`,
    and quoted `wet_t`, `moisture` (fraction), `error_dry_t`. The opening and closing channels
    are instants on the pile. The receipt, reclaim and belt channels span the shift on the
    receipt, reclaim and reclaim streams respectively. Append corrections in record order with
    `supersedes` naming the prior reading. The worksheet owner supplies the instrument ancestry
    and error bounds. The command does not authenticate them.
  - Signed residuals use dry metric tonnes. The two margin extrema keep the paired retained
    and reclaimed tonnes in opening-lot then receipt-lot order. Opposite signs mean that a
    choice based on the declared grade cutoff depends on the unknown lot split. Conflicts
    return FMINE-REF-101 with a stable investigation key and withhold supply and cost.
- DESIGN (BD-295, plan §20.8). `metrics stock-value --input <worksheet.toml>` reads one SHA-256-bound
  one-metal USD worksheet. It joins explicit opening costs and ordered stock movements to selected
  manual or scheduled recovery terms through the existing custody and valuation engines. The exact
  amount and range, ownership, source and parent Claim IDs stay visible. Without valuation rows the
  output is a carrying-cost close. The synthetic command proof covers scheduled recovery, signed
  headroom, stable JSON and Markdown, and schema discovery. Output is Internal and conditional on the
  supplied inputs. Each optional reclaim timing row selects one scheduled account and varies its
  exact UTC instant against the same stock close, price terms and costs. Options report individually
  bound exact NRV changes and signed headroom. Markdown renders full UTC instants and uses an
  exact ratio when a dollar amount cannot be rendered as an exact decimal within integer bounds.
  Scheduled rows classify coverage at the outward-rounded class bounds, with zero headroom covering
  carrying cost. A range spanning a shortfall and break-even or better has status `coverage_uncertain`.
  An option that precedes the close, exceeds the recovery card domain or fails exact valuation
  or comparison carries a row-level refusal and an attempted terms Claim ID. The baseline and
  other options remain available. Invalid worksheet structure, unsupported account references
  and an invalid baseline refuse the worksheet.

- DESIGN (BD-188, plan §12.2). `drill desurvey --input <manifest.toml> --cas <directory>`
  joins quarantined acQuire collar, survey and assay exports to Corebox minimum-curvature geometry.
  The `fmine.drill-desurvey.v1` declaration explicitly supplies metre-grid CRS, collar provenance,
  instruments, grid-bearing reference, one-sigma accuracies and random or systematic angle-error model.
  Export paths resolve relative to the manifest; each CSV or named XLSX sheet passes the same import
  quarantine. Any rejected source row refuses the entire geometry projection while retaining the
  row-specific diagnostics. Exact assay values, censoring and placeholders remain unchanged.
  JSON includes stations, assay endpoints and hole bottoms, total/collar/per-term ENU covariance,
  extrapolation and suspect flags, and an Assumed, Internal, uncalibrated Claim per hole. Claims bind
  the exact manifest, export and interpretation-registry hashes. The explicitly selected CAS retains
  original export bytes; no authority records are written. The caller retains the hash-bound manifest
  and registries for replay. The synthetic fixture and native command tests independently check straight-hole
  random/systematic variance, source/CAS identity, changed-input binding and whole-projection refusals.
  This is first-order declared-model geometry; it supplies no lab QA/QC, custody, qualified instrument
  calibration, resource classification or execution authority.

- DESIGN (BD-166, BD-188). `drill composite --input <manifest.toml> --cas <directory>` shares the
  source import and geometry declarations with desurvey, using schema `fmine.drill-composite.v1`.
  One explicit column/method/unit/basis/length/residual policy and complete domain runs feed the
  existing length-weighted compositor. The original import report must declare matching registered
  unit, basis and PointCore support. Methods present in source rows must match; missing method
  labels remain assumptions. Censor bounds, original exact readings, placeholders and uncovered
  lengths are preserved. Domains tile each whole hole; no output crosses a contact. Kept and dropped
  pieces conserve grade-length bounds, with a 20,000-piece preflight bound across all holes.
  Each piece has its own typed Claim with its actual composite support and anchored source
  interpretation, contributor overlap lengths, and endpoints with total/collar/per-term covariance.
  Grades refer only to sampled support. Neither missing grade nor density or mass weighting is inferred.
  The synthetic command controls cover hand-worked grades and censor bounds, all four residual
  policies, missing coverage, support/method/unit refusals, source identity and spatial locations.

- DESIGN (BD-167, BD-284). `drill_quality` exposes `drill blanks` and `drill duplicates` over
  `fmine-qaqc`. Bounded source declarations retain one analyte/method/unit/basis, explicit versioned
  policy, all input rows, source hashes and diagnostic Claims. Blank rules preserve censor bounds,
  unknown predecessors and AND/OR semantics, with definite pass/failure/indeterminate outcomes and
  confirmed/possible rates over every supplied blank. Duplicates group by stage and grade band;
  required masses/types, exclusion identities, actual fit denominators, unavailable groups and
  incomplete stage decomposition remain visible. No implicit conversion or DL/2 substitution occurs.
  Native synthetic tests cover known answers, raw-row identity, exclusions, censoring, thresholds,
  source/policy changes, deterministic output and malformed-input refusal.

- DESIGN (NB-23.6, bd-s7mp.6, plan §12.3–§12.4). `drill_umpire` exposes `drill umpire (--synthetic | --input <umpire.toml>)`
  over `fmine-qaqc::umpire::evaluate_umpire_bias`. Source-bound `fmine.drill-umpire.v1` worksheets
  (checked-in example `tests/drill/umpire_pairs.toml`) evaluate primary-vs-umpire Reduced Major Axis
  (RMA) structural slope/intercept against attenuated OLS and DerSimonian–Laird hierarchical batch
  random-effects posteriors while counting and excluding `<DL`/`>UL` censored pairs without `DL/2`
  substitution (`G-CENS`). Outputs remain `ModelledUncalibrated` (`calibrated = false`), emit an `UMPR`
  v1 BLAKE3 digest binding source SHA-256 and per-batch posteriors, and carry all `INV-002` flags `false`.

- DESIGN (BD-169, BD-283). `drill_monitor` exposes `drill monitor` over the sequential CRM engine.
  One fixed external reference and explicit policy replay 1..4096 ordered observations. Each prefix
  retains source line, sample identity, log wealth and new alarms; dispersion collapse is integrity
  scope. Only the e-process has an anytime-valid threshold under its declared independent Gaussian
  null; repeated pattern/sign/dispersion tests have no familywise guarantee. The source declaration
  does not verify chronology, certificate authenticity or policy preregistration, and no durable
  investigation or monitor state is written. Native tests cover prefix replay and known alarm steps.

- DESIGN (BD-168). `drill_censored` exposes `drill censored` over the existing lognormal MLE and
  ROS engines. Positive measured values and individual below-detection limits retain raw tokens,
  source rows and a common declared population/lab/analyte/method/unit/basis. Both methods report
  their outcome independently; partial comparisons retain the refused method and warn, while two
  failed fits refuse the command. The report includes untruncated fitted mass above one and keeps
  descriptive quantiles separate from absent estimation intervals. Lost positive model quantities
  refuse; tiny representable ROS dispersion remains positive. Native tests use independent likelihood
  and ROS references, exact uncensored moments, partial failure and numerical boundary controls.

- DESIGN (BD-174, plan §24.5). `drill_verify_index` exposes `drill verify-index --input <verification-index.toml>`
  over `fmine-qaqc::verification_index`. Renders a deterministic, non-classifying (`G-HALL-1`, `INV-002`)
  per-item technical-report Data-Verification Evidence Index skeleton (`ni43101_current`, `ni43101_proposed`
  with mandatory `G-HALL-2` draft banner, `sk1300`, `jorc2012_table1`) linking CAS SHA-256 signed originals
  and explicitly synthesizing `C2 §4.5f` rules-only, `E168` absent-control, `E382` `< 5%` density lab check,
  `E383` sparse density grid, and uncertified-batch gaps.

- DESIGN (bd-7ehc.1, §20.4). `recon run --input tests/recon/gold_pack.toml` checks a read-only
  `fmine.gold-pack.v1` worksheet and binds both it and `registries/ffactors.toml` by SHA-256.
  Declare one matching mine and mill stream, `open_pit_standard`, `project_100_pct`, versioned
  keys and consecutive quarters in contained kg Au. Supply decimal ratios (1 means 100%).
  Delivery equals grade control plus opening stock less closing stock. Adjacent balances must
  join exactly. The composite is (grade control / depleted resource) × (mill feed / delivery).
  Its equivalent denominator is algebraic and supplies no estimate of stock provenance.
  R0 compares exact declared points within the pack's absolute tolerance in basis points.
  Separately, the composite definition's review band flags opposing component deviations
  hidden inside a near-unity product. Every mismatch remains in the successful comparison
  result. Unsupported bases, unmatched streams, missing stock and nonpositive denominators
  refuse the worksheet. This supplies no fitted interval, calibration, attestation or close.

- DESIGN (bd-1k70.2, §10.4 / §20.4). The live journal can score a quarterly F2 interval
  directly from that worksheet. Use the existing `forecast journal register`, `freeze` and
  `outcome` commands with `--journal`, the current `--head`, `--request` and `--trust-host-clock`.
  Each request contains exactly one table. Registration and freeze must precede the first
  instant of the relevant UTC calendar quarters, including clock uncertainty.
  1. `[[gold_forecast]]` takes quoted `id`, `model_key`, `author_role`, `site`, `stream`,
     `quarter` (YYYYQn), `lo`, `hi` and `nominal`. Use ratios, with 1 denoting 100%.
     Registration retains the registry bytes. The forecast identity binds the registry SHA-256,
     open-pit F2 metal Au v1 convention, project basis, site, stream and quarter.
  2. `[[cohort]]` takes the usual name, members, alpha and coverage monitor fields. Set
     `resolution_rule = "gold-pack-f2/v1"`, `eligible_sources = "gold-pack"` and
     `monitor_support = "<site> / <stream> / project_100_pct / F2_metal_au@v1"`.
     List consecutive quarters in `monitor_order` and supply `monitor_alarm_alpha` and
     `monitor_conditional_null`. Each member belongs to one such cohort. Nominal coverage
     must equal 1 − alpha. The conditional assumption remains unverified.
  3. `[[gold_outcome]]` takes quoted `forecast`, `cohort`, `input` (pack path), `available_at`
     and `vintage`. A correction needs a new vintage and integer `supersedes` event sequence.
     Availability must follow the target quarter, cover the entire worksheet and precede
     or equal the earliest possible writer time. Stock must join across adjacent admissions,
     including retained revisions. Scoring uses the binary64 projection of exact mill feed
     over stock-adjusted delivery. A printed mismatch remains visible. The original alarm
     continues to use the first publication after a restatement.
  DESIGN (bd-1k70.4). Registration uses v20. New v21 outcomes bind a computed Claim ID
  in the retained operation and the event citation. Replay checks it before scoring.
  Compare a quarter's `f2_claims.root` from `recon run --json` with the same field on the
  journal admission. Four worksheet fields cite exact lines. Delivery depends on grade
  control, opening and closing stock in that order. F2 depends on mill feed and delivery.
  These exact fractions describe the submitted figures only. The Claims remain internal,
  assumed and uncalibrated. A file move preserves IDs. A change to the pack or registry
  bytes changes the root, even at the same ratio. In a coverage case, join each
  `trigger.at_first_crossing.original_f2` item to `source_admissions` by `forecast_id`
  and `event_seq`. The list ends at the original crossing. Older v20 outcomes replay
  with their original citations and a null Claim link in this list.
  A v21 restatement's `f2_revision` compares the selected quarter with the exact event it
  supersedes. It lists changes to the four masses and the printed comparator, even if
  they cancel in the ratio. An empty list means those five values stayed the same.
  Changes elsewhere in the worksheet may still change its digest and every Claim ID.
  This comparison does not establish a cause or approve a correction.
  Both versions retain hex-encoded evidence within 64 KiB per operation. Replay reads no
  mutable registry or worksheet. Source declarations, availability and host clocks remain
  unverified. The invented historical example in `xtask/tests/forecast_investigations.rs`
  uses a synthetic clock. A current live writer refuses to backdate that exercise.
  DESIGN (bd-1k70.3). Journal inspection groups the consumed original observations of
  digest-bound assessments by site and quarter. Reassessments and overlapping streams
  share the same site-quarter denominator. Each coverage monitor contributes at most
  one first crossing. The logged rate counts explicit \`false_alarm_logged\` decisions
  and reports pending reviews separately. The rate is unavailable without exposure.
  It does not estimate a true false-alarm probability or verify reviewer identity.

- DESIGN (BD-162, plan §20.9). `recon run --input <worksheet.toml>` supports `fmine.matched-cohorts.v1`
  screening and `fmine.recon-posterior.v1` Touchstone WLS, gross-error, F-factor (`G-TOUCH-4`), hierarchical
  bias, identifiability (`G-TOUCH-2`), and Measurement VOI runs. Only posterior runs emit a replay-stable
  `review_target_digest` without writing files. `recon close --input <recon-posterior.toml> --out-dir <dir>` enforces `INV-005`
  (`FMINE-REF-101` gross-error gate), `G-TOUCH-4` (`FMINE-REF-107`), human digest attestation (`FMINE-REF-505`
  on stale `--against-digest` unless `--allow-draft`), append-only non-overwrite, and seals canonical
  `recon_certificate.rcrt` + `recon_certificate.cert` (`FMT-CERT-1`) + `inputs/<locator>`.
  `fmine-verify cert <cert> --inputs-dir <dir>` checks the outer certificate and copied input hashes.

  DESIGN (bd-7ehc.5). `recon run --replay-close <dir> [--expected-cert-digest <hex>]` checks the two
  binary records and the single copied worksheet, then refits with the current evaluator and enforces
  the close gates. It derives the draft review target before restoring the recorded attestation and
  comparing every byte of the rebuilt RCRT. No Markdown, original input path or issuer workspace is
  needed. The optional digest is the separately retained `fmt_cert_digest` of the final close. Without
  it a coherent replacement bundle could also replay. `fmine.recon-replay-result.v1` includes the
  recomputed findings and separate integrity, calculation and digest comparison results. A mismatch
  returns `FMINE-REF-505`. A missing file returns `FMINE-REF-506`. The code revision and reviewer role
  are recorded labels. Replay neither authenticates them nor writes a new close.

  DESIGN (bd-7ehc.6). For a posterior worksheet, supply the same optional `--code-revision <rev>`
  on `recon run --input` and `recon close`. This label overrides the worksheet value and is part of the
  digest reviewed before close. A different label requires a new review even for identical worksheet
  bytes. Replay takes the recorded revision from the certificate and accepts no override.

  DESIGN (bd-7ehc.3). Each posterior `[[voi_candidate]]` needs an explicit worksheet `unit_error_value_usd`
  (zero is allowed). For each refused pair, `selection` is `lowest_cost` or `lowest_cost_nonpositive_net`
  when an independent candidate identifies both biases under the declared model. Ties favor higher net
  value then lexical ID. Net VOI covers all bias targets once per campaign. Keep `FMINE-REF-104` in force.
  For `no_candidates` or `no_resolving_candidate` the measurement ID, cost and net value are JSON null.
  The corresponding RCRT v1 IDs `none_declared` and `none_resolving` are reserved for no action with
  zero incremental value. An absent pair-only contrast is shown as `none`. No spend is authorized.

  DESIGN (bd-7ehc.4). `identifiability.attribution_status` reports `no_model`, `prior_only`, `unresolved`,
  `partially_identifiable` or `fully_identifiable`. Read `withheld_parameters` and `attribution_refusal_code`
  even when `refused_pairs` is empty. The balance disposition is independent of bias attribution.

- DESIGN (BD-161, plan §20). `recon hindcast --input <worksheet.toml>` reads the bounded,
  SHA-256-bound `fmine.recon-hindcast.v1` declaration and refits the existing hierarchical Gaussian
  bias model from its original prior at every historical origin. An observation must have completed
  its physical window, become available and reached the origin's declared ledger anchor. Complete
  temporal ancestry of the model, prediction recipe and admitted observations must pass that cut.
  Forecasts retain full covariance, explicit future observation noise, prior-predictive baselines and
  deterministic identities that exclude withheld future rows. Current-file source hashes and Claim
  identities still describe the full supplied worksheet. All clocks, parents and anchors are declared.
  `--outcomes <outcomes.toml> --against-digest <frozen-set-digest>` checks the exact forecast population
  before opening outcomes, then binds each outcome's target, unit, material boundary and physical
  window. Gaussian CRPS, negative log density and interval scores compare learned and prior forecasts
  on identical outcomes; missing outcomes remain unresolved in the original population. JSON and
  Markdown are read-only, Assumed, Internal and uncalibrated. Neither output establishes external
  registration, authentic site history, calibrated skill, factor-multiplier authority or issuance.
  DESIGN (bd-7ehc.7). Markdown shows both intervals and their hits or misses, paired coverage counts
  and mean CRPS. The denominator is the number scored. With no outcomes both measures are unavailable.
  Native-binary controls use `tests/recon/hindcast.toml` and `hindcast_outcomes.toml` as invented
  conjugate known answers, with late-ancestor, stale-pin, future-edit and mismatched-outcome refusals.

- DESIGN (BD-167, BD-282). `drill_qaqc` exposes `drill qaqc --input <batch.toml>` over the numerical
  CRM engine. A bounded `fmine.crm-batch.v1` declaration supplies CRM, lab, analyte, method, unit,
  certificate-source label, evidence lane, omitted uncertainty, certified mean, all three named SD
  bases, policy multipliers and confidence. All 2..4096 ordered observations have unique source IDs.
  Every supplied observation appears under each SD basis; warning counts include failures.
  The separate CANMET check uses certified between-lab SD and supplied lab running SD; the signed
  Student-t bias interval uses observed sample SD, conditional on independent normal replicates and
  fixed reference mean. Censoring, missing values, nonfinite numbers and nonzero textual underflow
  refuse the whole assessment. JSON/Markdown retain source SHA-256, line locators and all assumptions.
  A source-bound typed Claim remains Assumed, Internal and uncalibrated. Certificate contents and
  signature are unverified. This supplies no whole-batch acceptance, release, sequential monitor,
  custody or authority write. Native-command controls cover numerical known answers, source identity,
  all SD bases, zero SD, input bounds and strict declaration refusals.

- DESIGN (BD-350). `check drill-release <worksheet.toml>` reads local `fmine.drill-release-check.v1`
  with one document and named grade basis. It admits bounded verbatim phrase trees and manually cited rows
  with earlier parent identifiers. It checks sibling positions before subtraction and refuses the whole
  worksheet when any row needs clarification. Each canonically ordered output carries worksheet line
  indices and supplied source locators. JSON retains the exact remainder point, rounding interval and
  nested results. `inconsistent_metal_balance` flags a strictly negative upper bound on a
  length-weighted remainder, independent of the disclosed cutoff.
  Quoted true-width measurements and explicit overrides apply to their own intervals.
  An override on a phrase applies to its host. Markdown shows the headline arithmetic and flags.
  The worksheet hash binds the local input. Original provenance and disclosure context are caller declarations. Arithmetic
  flags have no resource, reserve, execution, geotechnical or regulatory authority.

- DESIGN (BD-350.S4). `check developer-npv <worksheet.toml>` reads bounded
  `fmine.developer-npv.v1` and applies the existing developer cash-flow replay with exact NPV
  bounds. It requires a consecutive year-zero schedule, source locators and a stated rounding
  and tax basis. After-tax replay applies a complete separately cited tax schedule, taken as
  exact, to pre-tax inputs. A unique compatible convention retains exact NPV intervals for every
  tested rule.
  The optional numeric IRR requires exact cash flows and an explicit bracket. The result
  preserves a successful NPV replay when the IRR solver refuses. A local worksheet digest
  identifies the transcription supplied by the reader.
  `year_zero_timing` defaults to `valuation_date`. The explicit `end_of_first_period` basis
  discounts every flow by one additional year. `auto` tests both origins and accepts only one
  fit across the six combinations. Complete comparisons survive a no-match or ambiguous refusal.
  Public transcriptions require a declared source URL
  and PDF digest. The E876 worksheet preserves the source and independently checked Taguas replay.

- DESIGN (BD-350.S3/S5). `screen target --docs <directory>` evaluates drill-release, resource-check (`fmine.resource-check.v1`), and developer
  NPV worksheets and the PDF table definitions used by `check tables`. Each worksheet is read
  once. Table definitions use their declared issuer and the same workspace source checks and
  transcription agreement as the standalone command. `--table-as-of YYYY-MM-DD` passes the same
  inclusive publication-date cut to every registered table worksheet and records it as `table_as_of`.
  A later table document refuses and other results remain available. The default is retrospective.
  The cut supplies no publication or transcription chronology for drill or NPV worksheets. The ordered `fmine.target-screen.v1`
  report retains source identity and the individual results. It refuses a missing, empty or oversized
  pack. The first refused worksheet in filename order supplies the process exit code and the report
  retains each accepted worksheet and each refusal. The command writes no files and reads no sealed
  campaign labels or truth.

- DESIGN (BD-054). `decide card <model> --brief` selects the executive Markdown view of the same evaluated
  Claim, with the worksheet path and SHA-256. An explicit JSON format or a different verb refuses the flag.
  The ordinary JSON and analyst Markdown retain the full comparison.

- DESIGN (BD-230). `decide hindcast freeze <approval>` reads `fmine.capital-approval.v1` and calls
  the capital library's approval-only freeze. The JSON and Markdown report retain both choices, all
  action-level exact risk and liquidity calculations, the approval cutoff, and the worksheet hash.
  `score <approval> --outcome <outcome> --approval-digest <digest>` recomputes the frozen approval
  and validates the retained semantic digest before opening the outcome. The separate
  `fmine.capital-outcome.v1` worksheet must declare the same case ID. The library checks physical
  resolution and declared availability. The score retains the approval digest, outcome digest, actual
  input file hashes and exact conditional payoff and regret results. Whole-second UTC timestamps,
  clock classes, case links and evidence identifiers remain caller declarations. Outcome payoffs for
  unchosen actions are supplied counterfactuals. Both commands are read-only and retain all authority
  flags as false. The native binary workflow is exercised by the capital hindcast T-layer contract.
  To register a prospective approval, pass an explicit digest-bound choice from the freeze report's
  `journal_actions` to `decide journal record`, with a rationale. The journal retains the exact approval
  bytes and evaluated receipt using its existing record format. Its earliest possible write time must
  reach the approval cut. `decide hindcast score-recorded <journal> --head <digest> --decision <id>
  --outcome <outcome>` reads the retained bytes, verifies the digest before loading the outcome and
  requires physical resolution strictly after the selected record's latest possible write time. The
  score includes the final and selected record heads, declared clock bounds and recorded choice. This
  establishes the relationship in the pinned local transcript under the supplied time declarations.

- DESIGN (bd-4hg5, bd-rn1q, bd-3a2a, bd-jg7w, bd-zabr). `decide program` admits
  `fmine.executive-decision.v1` for source-bound committee comparisons. Each worksheet declares owner,
  scope, decision date, evidence lane, omitted uncertainty and a reconsideration trigger. Every table
  names its source and reported availability date. The parser refuses future evidence, unknown fields,
  invalid dates, duplicate options and mismatched scopes. JSON retains original bytes as UTF-8 and SHA-256.
  Markdown identifies the source rows. None of the modes mutates an authority ledger.
  - DESIGN (bd-84gk). [Gold deal](../../tests/capital/executive_deal.toml) uses `decision = "gold_deal"`
    with a single dated offer, resource basis and versioned technical screen plus one to thirteen
    joint scenarios. Use quoted decimals or fractions for quantities and weights. Gold price must match
    the positive screen deck in every scenario. Each weight is positive and all sum to one. Scenario
    IDs are unique. Up to four signals can recur. The offer declares `basis = "public_only"` and
    `insider_list = "none"`. These declarations do not check actual access rights or make private
    inputs safe to use. The worksheet is retained verbatim. Costs, availability dates and probability
    weights are assumptions. See [the capital contract](../fmine-capital/CONTRACT.md) for valuation.
    The brief compares downside and upfront limits. JSON `payload.deal.result` retains exact ratios
    for the four alternatives, exercise policy, paired state payoffs and screen distances.
    Only a funded `walk`, `buy`, `stake` or `earn` with its reviewed digest from `journal_actions`
    can be recorded. The full clock uncertainty interval must fit from the start of the worksheet day
    through the end of the offer expiry day in UTC. A revision changes the digest. The journal retains
    the reviewed inputs and result under the existing size cap. This local record supplies neither an
    authenticated live deal nor evidence of subsequent exercise or financial performance.
  - Procurement uses whole nominal USD and two checkpoints at one expressly named paying entity. Cash
    balances exclude **both** proposed expenditures at both dates. The deposit is credited on purchase.
    Total cancellation cost includes forfeiture and is settled net of the deposit at review; a negative
    settlement is a declared refund. DESIGN (bd-3bxg.2). The optional `preserves_slot_through_expiry = "yes"`
    on the cited `[[order]]` row declares that the price and delivery remain firm through the inclusive
    expiry with no prior commitment. If expiry reaches review, the company can defer, then pay the full
    order price at review or decline at zero supplier cost. The comparison applies the same two floors and
    competing expenditure. An omitted field or an explicit `"no"` supplies no deferral option.
    A hold preserves the reserved delivery. The optional quoted whole-USD
    `exercise_price_usd` on `[[hold]]` gives the supplier's firm price before the credit. When the field is
    absent, the hold preserves the immediate-order price. The credit applies only on exercise and cannot
    exceed either the hold fee or the exercise price. Full remaining supplier amounts settle on review in
    this bounded model. Break-even comparisons use the separate prices and can favor the hold below a
    cancellation probability threshold when it costs less to exercise and more to cancel.
    Delay exposure is separate from cash at review. Cash headroom uses the same primitive as capital-program
    opening checkpoints. The minimum upfront payment and the minimum cancellation loss each require
    preserving the competing expenditure and both floors under proceed and cancel. Named scenario
    arithmetic supplies no probabilities or engineering validation. `procurement_limits` carries the
    largest replacement price consistent with both floors and the competing project, and the latest
    delivery that fits inside float. For a live hold it gives the maximum affordable fee at the fixed
    exercise credit and includes `fixed_exercise_price_usd` when that price was declared on the hold row.
    USD limits are whole decimal strings. Zero is attainable; null means no feasible
    price or fee, or no applicable live hold terms. A null delivery limit means the stated float extends
    past the four-digit worksheet calendar. Cancelled branches have no commissioning milestone to delay.
    DESIGN (bd-5xc1). `decide journal record --model <purchase worksheet> --action <id>` accepts the
    commercially available choices listed by that worksheet. `order-now` and `hold-slot` require
    live terms at the worksheet date. `defer-order` requires the explicit guarantee through review.
    `let-lapse` remains available with or without a priced replacement.
    The writer records the explicit choice even if the displayed cash or schedule comparison is adverse.
    The worksheet date must be no later than the earliest possible UTC date under the journal's declared
    host-clock skew. The existing operation stores the original model bytes, complete comparison envelope,
    calculation Claim identity and rationale. Pinning the head allows offline replay after changes to the quote.
  - DESIGN (BD-225, bd-0ln4). Operating-review worksheets also admit explicit journal choices.
    Qualified action IDs distinguish `operating:continue|suspend|close` from `care:restart|remain|close`.
    Only the declared actual starting state, available route terms and a zero upfront cash-floor
    shortfall enter the admissible action set. The complete both-state comparison and original source
    bytes remain in the saved envelope, including adverse and counterfactual alternatives.
    The existing decision-date/host-clock-skew check applies before append. A separate
    `decision.operating-review/1` Claim identity binds the calculation; procurement identities and
    all journal encodings remain unchanged. This is an upfront funding screen, not future-liquidity
    assurance or transition authority. Direct command and atomic-refusal controls are in
    `xtask/tests/decision_journal.rs`.
  - DESIGN (BD-225/229). Directly declared static `fmine.capital-program.v1` models expose
    `journal_actions` with eligible bundle IDs and candidate membership. The decision journal admits
    any such explicit choice, including a lower-ranked bundle or hold when permitted. Admission
    preserves structural, nominal primary/secondary tail-risk and declared robust tail-risk limits.
    The full model and command comparison, including rejected alternatives and the existing output
    Claim ID, remain in the snapshot under the capital command's canonical source locator.
    The existing 65,536-byte operation cap applies. Complete receipts that exceed it refuse atomically.
    Direct CLI replay, lower-ranked choices, risk/funding refusals and oversize atomicity are covered by
    `capital_bundle_` controls in `xtask/tests/decision_journal.rs`.
  - DESIGN (bd-229.1). Source-derived investments offer `bundle_id@comparison_digest` actions. Recording
    recomputes the sources before checking the reviewed digest and existing portfolio admission. The
    original manifest, exact evaluated summary, selected bundle, result Claim and source receipt hashes
    are retained subject to the existing cap. The full comparison export carries the original source worksheets.
  - DESIGN (bd-229.2). KPI-constrained programs offer the same action syntax. Admission uses the
    evaluator's combined original and KPI feasibility. Recording binds the KPI comparison digest and
    retains the full original envelope and KPI result Claim within the operation cap. Pinned replay
    uses the saved worksheet and comparison. A changed digest, an infeasible bundle or an empty feasible
    set refuses before append. `xtask/tests/decision_journal.rs` exercises the native workflow.
  - DESIGN (bd-w770). Staged models list eligible `journal_actions` using `policy_id@comparison_digest`.
    Recording requires that exact selector, a policy passing all structural, nominal and declared
    robust tail limits, and a writer clock interval entirely before midnight UTC on the observation
    date. The existing action operation retains the original worksheet, selected evaluated policy and
    all its branches and ledgers, units and valuation basis, eligible IDs, nominal winners, the exact
    comparison digest and Claim ID.
    The complete comparison stays available through the evaluation command. Pinned replay validates
    the retained bindings and clock interval without opening the live worksheet or observing a clock.
    Initial commitments and contingent actions are recorded intent. Each realized branch still needs
    its own observed evidence and human authorization.
  - DESIGN (bd-sk59). `decide journal record --action observe-stage` takes a
    `fmine.capital-stage-observation.v1` worksheet. Its `initial_decision` and `initial_head` must
    identify the same earlier staged-policy record. The worksheet names the source and its evidence
    class and supplies whole-second UTC observation and availability times. The observation must be on
    or after the original review date at midnight UTC. The source must be available by the earliest
    possible journal write time. One observation per initial record is permitted. If the policy bought
    the information gate, the observation label matches its archived branch exactly. An unexpected
    label is retained with `outside_policy` and no modeled continuation. A policy with a single common
    continuation takes no observation label. The receipt links the original Claim and comparison,
    retains the exact observation worksheet and reproduces the mapping on replay. It records a supplied
    observation, and authority flags remain false.
  - Rehabilitation compares mutually exclusive, owner-eligible packages at one horizon. Work is paid on
    its declared date; releases, replacement requirements and cumulative cash fee savings are conditional
    on the declared acceptance date. Cash, credit and surety have separate columns. An unknown release
    date leaves the net outcome unresolved once work is due.
    DESIGN (bd-3a2a.1). Optional `cash_headroom_usd` on the dated `[[horizon]]` row declares constant
    whole-USD cash available above the paying entity's floor for this package after other commitments.
    It enables a peak cash requirement and ranks fully quantified eligible packages within that headroom.
    Optional `cash_repost_date` on a package dates its replacement cash posting separately. It requires
    the headroom declaration and cannot precede the decision. Without a separate date, the repost and cash
    fee saving are netted at release. Work and separately dated postings reserve cash before same-day
    receipts. The inclusive horizon applies to each cash movement. A pending release is excluded from the
    funding calculation and leaves the ranking unresolved for that package once work is due. Cash needed
    then reflects the dated debits. Credit and surety release remain on the acceptance date in their own
    columns. This is a conditional cash comparison of the named alternatives under the declared headroom.
  - DESIGN (bd-3ikw, synthetic slice of BD-354). `interruption_indemnity` admits synthetic evidence and
    one insured entity and perimeter with whole, nominal USD and whole interruption days. One dated policy
    interpretation requires explicit waiting, indemnity, deductible and limit clauses. Both time
    periods start at occurrence under this model. Economic and policy-eligible loss have separate
    bounds. Apply the two monetary clauses in the declared order, with a zero floor under the
    deductible. Exclusions are explicitly absent or individually listed with dated states. An unresolved
    exclusion preserves the zero and otherwise payable branches. An applying exclusion restricts all
    conditional recovery to zero. The reported bounds use independent day and loss-rate intervals.
    A driver flag means fixing that premise at its opposite endpoints changes the bounds of an admitted
    branch. Terms, clause calculations and alternative branches remain visible in JSON. A confirmed
    amount and payment date are separate Treasury inputs. Real policy interpretation and historical
    loss baselines remain BD-354 work.
  - DESIGN (bd-ijwb.1). Use one constant `loss_rate` or dated `loss_phase` rows partitioning the longest
    admitted outage from day zero. Whole-day intervals start inclusively and end exclusively. Each
    phase has a matching USD basis, source and independent nonnegative daily loss bounds. Sum loss over
    the full outage and the intersection with the policy day window separately. The result preserves
    each phase's contribution and original worksheet line before ordered monetary adjustments.
  - DESIGN (bd-9bsy, synthetic slice of BD-297). `permit_early_works` compares a separately documented
    early-work package with waiting for main approval. The declared start plus whole calendar days and
    observed pauses gives the deadline. Pauses are half-open intervals and an open pause leaves the
    deadline unresolved. Only a dated written grant or documented confirmation of deeming admits the
    original scope. The material-change threshold is inclusive on the declared measurement basis, and
    reaching it sends main scope back to review. The early package requires current scope coverage,
    unexpired terms, a future approval deadline and unrestricted cash at or above the floor after payment.
    Compare the value of time saved minus unreused spend with late or abandoned recovery minus spend.
    Cash, reuse and recovery are whole nominal USD. The comparison treats stated branch values as
    directly comparable and returns a break-even input conditional on those values. Permission odds and
    legal or execution authority are outside the calculation. The same clock and disposition review runs
    in `fmine-capital` when a staged capital program binds a recourse candidate to main-work permission.
  - DESIGN (bd-ftw5). Executive worksheets accept `decide program <worksheet> --brief`. The meeting
    view retains the findings, decision alternatives, uncertainty, revisit condition and worksheet digest.
    Full Markdown and JSON give the line-by-line evidence and both treasury checkpoint ledgers.
  - DESIGN (bd-u91v). The same flag accepts evaluated two-stage capital programs in total USD or USD/share.
    It shows all current co-winners, their initial and follow-on commitments, the best precommitted choice,
    exact net adaptive value and risk cost, minimum policy cash slack, and any declared permit or weight
    sensitivity results. The brief distinguishes structural infeasibility from tail-limit refusal and includes
    the same worksheet SHA-256 and comparison digest as the complete reports.
  - DESIGN (bd-g5nh). The same flag renders total-USD static and source-derived investment programs.
    The brief retains the engine's nominal co-winners, budget, available minimum cash slack and the
    first representable tail-loss cap admitting a higher-value or first feasible package. It reports
    declared weight stresses and resampling results with the comparison digest.
  - DESIGN (bd-229.3). The KPI brief retains the original and constrained co-winners, available exact
    expected values and the opportunity cost in the reported objective unit. For each declared cap
    or floor it selects the first looser evaluated threshold that improves the value or admits a
    first feasible bundle. The worksheet SHA-256 and comparison digest agree with the full report.
  - DESIGN (bd-229.4). A static equity brief names the primary share class and expected ΔNAV per
    actual share, before and after all nominal tail caps. For each declared entity cap it gives the
    first exact threshold with higher primary value or a first feasible bundle subject to the other
    constraints. The full report carries the declared stressed and resampled results.
  - DESIGN (bd-xm5k). `common_price_deck` compares two distinct source investment alternatives and
    holding cash by weighted, discounted incremental pre-tax USD over the declared periods. A dated
    `comparison` declares one element, a shared ownership/cash counterfactual basis and
    `fixed_plan_flat_royalty_pre_tax`. Two dated `candidate` rows name investment manifest paths and
    alternative IDs. The `price` rows cover every period and scenario once in exact USD per payable kg.
    Matching element, dates, periods, discount factors, cash conventions and scenario meanings and weights
    are checked; the operator attests the shared ownership and group counterfactual. Projects on one
    circuit require identical do-nothing cash by period and state. The replay replaces only the price in
    each source's existing commercial terms, then reruns the original margin and discounted investment
    engines over the same production. Recomputed royalties use the original flat rates. The investment's
    monetary rounding and each state's weight determine the exact reported means and co-winners.
    This comparison covers fixed operating plans and supports up to 13 deck rows within the executive
    worksheet limit. Separate risk screens, contingent actions and price-dependent mine plans or fiscal
    terms require a separate valuation. JSON binds paired price rows and both source calculations to a
    comparison digest, including complete original worksheet bytes and the original/repriced cash flows.
  - DESIGN (bd-xm5k.1). The common committee price deck offers digest-bound journal actions for either
    investment or hold cash. Admission replays the comparison and checks the reviewed digest before
    append. The existing journal retains the original worksheet, paired prices, exact before/after
    results and SHA-256 hashes of the full original and repriced source calculations. The full
    `decide program --json` export carries the nested valuation and source worksheets.
  - DESIGN (bd-ftw5). `hedge_liquidity` admits one entity's unrestricted USD cash, one committed
    facility and a fixed net cargo receipt. Declare every calendar day after the opening date through the
    horizon, including zero-flow days (up to 14). The undrawn line is available from the opening of its
    first date through the close of its last date. A draw is assumed immediately available and repayable,
    so any capacity reduction must be funded at the next open. Opening cash excludes the undrawn line,
    shipment and daily flows. Daily broker calls and other payments settle at the calls checkpoint.
    Broker credits and other receipts settle at close. The shipment enters exactly once, either before
    calls or at close on its collection date. A date beyond the horizon contributes no cash.
    The two scenarios differ only in the collection date. Broker flows are supplied in whole USD and
    any fees or interest must already be in the other flows. The `liquidity` result retains the first
    breach, first occurrence of maximum shortfall, peak draw required, and largest amount needed above
    the effective line. It also tests each possible collection date against every checkpoint. The
    result describes dated funding requirements under the submitted cash terms. For a delayed invoice
    with a feasible earlier collection date, the peak uncovered amount is the minimum single advance
    required by that date at the same cutoff. Deduct the advance from the delayed settlement. Zero
    denotes an already-funded delayed case; advancing the entire invoice can also be insufficient.
  - DESIGN (bd-0ln4). `operating_review` compares one decision through a future review date. The
    submitted actual and counterfactual starting states use the same ownership basis, opening cash,
    floor and nonnegative net realized price per payable tonne. Each of the six routes must have
    dated terms or a dated reason it is unavailable. A feasible route with unknown costs or terminal
    obligations cannot be priced. Each route points to the same basis ID.
    Window cash equals payable tonnes × net price less upfront and period cash costs. Upfront cash is
    paid before receipts. Period costs exclude upfront cash and costs already deducted in the net
    price. Care and closure sell zero tonnes in this model. The comparable value adds the signed
    net residual at review, including retained rights, aftercare and remaining obligations. Submit
    each cash flow once and express all amounts on the same undiscounted basis. This is a single
    review-period comparison. Cash sufficiency after the transition requires a dated treasury schedule.
    The result retains the economic and upfront-funded winners, ties, the advantage over the next
    funded route and each funding shortfall. It computes the exact price at which producing ties
    the best funded nonproducing route and the first qualifying whole price, holding every other
    term fixed. A zero-output ramp, no eligible comparator, and an unfunded restart have distinct
    results. At the submitted metal price, the restart quote ceiling is the lesser of opening cash
    above the floor and the restart's pre-upfront advantage over the best funded nonproducing route.
    Without a funded comparator, only the cash ceiling applies. A negative ceiling means even a
    free restart cannot qualify. `--brief` retains both starting states and every alternative.
  - Tenure compares renew, farm out and surrender on stated costs, option bounds and linked rights. A
    zero interest cannot specify retained option upside. Survey sensitivity uses the exploration kernel's
    cover attenuation. No presence probability follows from a sensitive negative result.
  - Group recovery applies each site's ownership fraction once to 100%-project production for the same
    remaining period, unit and commodity. Distinct sites and the declared common capacity basis are
    required. A lapsed intervention contributes only its baseline plan. Site ceilings are supplied bounds.
    DESIGN (bd-jg7w.1). Optional `shared_incremental_project_capacity` on the dated `[[group]]` row
    declares a single remaining 100%-project output allowance above all baseline plans in the same unit.
    Every additional project unit consumes one unit of that allowance. Site increments are independently
    divisible up to their declared dated ceilings, within this common limit. The maximum assigns slack
    to the highest attributable interest first and then proceeds in decreasing interest. The card recomputes
    it without each site's uplift and reports a site and its deadline if that counterfactual misses the
    target. Individual ceilings shown in the table precede the shared limit.
    DESIGN (bd-rh5q). With a shared limit, `shared_capacity_plan` gives the exact minimum physical draw
    that supplies the attributable target above baseline and one allocation. Equal interests prioritize
    later decision dates, then site ID. The earliest date applies to this allocation. The card shows
    the extra capacity required beyond the submitted allowance and the least sufficient whole-unit
    input, or the attributable gap if even
    unlimited shared capacity cannot overcome the dated local ceilings. A covered baseline needs zero
    additional capacity and has no action date. Quantities are reduced rational strings in the declared
    unit. All results are conditional on the existing one-for-one, divisible capacity model.
    DESIGN (bd-hp5q). The plan's `wait_window` gives the latest inclusive date on which remaining
    interventions can still reach the target at the submitted allowance, the minimum draw using those
    sites, and the attributable group gap if no intervention is made by that date. The search uses
    the same capacity and ownership model and holds the baseline fixed. The field is null when the
    allowance cannot already cover the gap or when the baseline covers the target.
    DESIGN (bd-bo04). An optional `review_date` on the group row uses the submitted shared
    allowance and must fall between `as_of` and the reporting date, inclusive. It admits site
    ceilings whose action deadlines still hold on that date. The `review_check` retains the
    attributable gap at the submitted allowance, the exact minimum additional capacity and one
    dated allocation, or the irreducible gap when local ceilings are insufficient. Source
    availability still uses the original `as_of` cut.
  - Project estimates retain the complete declared cohort and hold out a latest approval. Only comparable
    completed cost outcomes known strictly before that approval enter the lower-median actual/approval
    ratio. The held-out error uses the reported comparable actual. Selection, original scope and price
    normalization remain the submitter's declarations. The ratio has no calibration claim.
- **LOC budget:** 75,400 planned / 75,400 ceiling
- **Allowed Module Families:** `["cli", "envelope", "assure_report", "assure_figures", "assure_replay", "assure_tables", "assure_html", "citation_check", "claim_inspection", "compare", "cost", "doctor", "drill", "drill_qaqc", "drill_quality", "drill_umpire", "drill_monitor", "drill_censored", "drill_verify_index", "triage", "geo", "geotech", "tailings", "workforce", "ops", "strata", "explore", "view", "acct", "investment", "pit", "plan_certificate", "recon", "repair", "robot", "verb_catalog", "schedule", "lane_cutoff", "route_blend", "plant", "worksheet_input", "html", "decision", "capital", "capital_return", "packet", "guidance", "guidance_capacity", "track_record", "track_record_as_of", "track_record_binding", "track_record_clusters", "track_record_data", "track_record_price", "recovery", "lint", "lint_publicness", "lint_guidance", "lint_html", "lint_reserve", "mirror", "forecast", "spatial", "reliance", "reliance_binding", "reliance_explicit", "reserve", "issued", "tables", "screen_target", "stock_value", "waterfall"]`

- DESIGN (BD-225, plan §§17.8/22.3/23.4): `decide production --manifest <comparison.toml>`
  compares two to sixteen complete source-bound production/valuation alternatives plus one common
  do-nothing action. The strict `fmine.production-comparison.v1` manifest declares common scenario meaning,
  model/question and physical/commercial support, and names all four source files per action. Paths
  resolve against the workspace root. This form is mutually exclusive with the existing individual
  source flags, whose command output remains unchanged. All alternatives must have identical states,
  exact weights, commercial bridge, rounding and unrounded do-nothing cash; unmatched support or any
  rejected member refuses the whole comparison. The metrics owner recomputes the complete joint ranking,
  regret, quantiles, signed-loss CVaR and ties. JSON retains the complete manifest, source worksheets,
  original valuations and losing alternatives; Markdown reports the same conditional comparison and
  source ancestry. Shared scenario meaning remains an explicit assumption. This does not combine actions
  into a portfolio or supply calibration, physical authorization, causal identification or project NPV.
  The runnable example is `tests/decisions/production_comparison.toml`; direct binary, renderer, source
  retention and refusal controls are in `fmine-cli/tests/production_comparison.rs`.
  An optional single `[[downside_limit]]` section declares exact `floor_usd` and
  `max_breach_probability` values. The source-bound limit passes through the existing decision engine;
  every action, including do-nothing, retains its strict-below-floor breach probability and eligibility.
  Nominal and eligible winners, ties and the expected-value cost of the limit remain separate. No eligible
  action yields no fallback. The screen adds no calibration or operating authority.

## 2. Inputs
### Command grammars and domain formulation

- DESIGN (bd-l7mc.5, §21.1). `acct check --input <worksheet.toml>` reviews every folded workpaper.
  For an ERP worksheet set `schema = "fmine.acct-check.v1"`, `ledger_of_record = "erp:sap"`,
  `trunk_channel = "erp_mirror"`, `book_id`, `site_id`, `company_code`, `period`, `effective_date`,
  `currency`, integer `decimals` and the reserved document type `fm_doc_type`. Each `[[movement]]`
  supplies `movement_id`, `debit_account`, `credit_account` and positive integer `amount_minor`.
  With movements alone, `erp_match.basis` is `no_extract`. Review the `origin_token` of each
  `merkle_fold.batches` entry. Append independently sourced, sanitized `[[sap_line]]` rows
  repeating `book_id`, `company_code`, `period`, `currency` with `doc_ref`, `doc_type`, optional
  `token`, `account` and integer `signed_minor` (debit positive, credit negative). Each document
  must balance. This worksheet accepts ordinary postings only and refuses reversal metadata.
  The declared extract totals include ERP-native entries once. Each match item shows document
  references and workpaper minus ERP amounts by account as exact minor-unit strings.
  Check `i2_closed` even on exit 0. A missing token can yield advisory `proposals` for human review.
  Worksheets default to `assumed` evidence. Set `evidence_class = "synthetic"` for generated examples.
  The certificate hashes the canonical JSON payload excluding `source`, which separately identifies
  the exact worksheet bytes. `--synthetic` and explicit FA-only `sap_delta_minor` controls use
  simulated observations. No mode attests FA balances, signs a review or submits a posting.

- DESIGN (bd-137.1). `plant balance --feed <material> --concentrate <material> --tailings <material>`
  compares three `fmine.plant-material.v1` worksheets. JSON and Markdown report feed-minus-outlets dry and
  elemental kg, concentrate/feed ratios and assay-implied splits. The CLI preserves source hashes, full
  measurand identity and missing components. This is a conditional diagnostic for a two-product circuit.
  `assay_pull_check` diagnoses incompatible solved splits at the submitted precision, with their exact
  fractions and measurands. Per-element comparison reports matches, differences or unavailable values
  against the submitted dry split. Individually infeasible and unresolved elements retain separate counts.

- DESIGN (BD-162). `recon run --input <matched-cohorts.toml>` screens declared planned and actual dry tonnes
  and contained kg for a common site, period, element, ownership basis and matching material support.
  `fmine.matched-cohorts.v1` requires unique supports and a tolerance of 1–9,999 basis points. Positive
  planned masses define the denominators. A zero denominator leaves its ratio undefined. Unplanned
  movement and unplanned metal carry the signed difference in dry tonnes and contained kg. The `fmine-flow`
  compensation detector flags opposite tonnes and grade deviations. Ordinary breaches also remain visible.
  Per cohort, `metal_split` reports the change in dry tonnes times mean grade and the change in grade times
  mean dry tonnes. Together they equal the contained-kg difference. The symmetric split is
  arithmetic on declared quantities. Zero dry mass gives `undefined_grade`. An unrepresentable intermediate
  gives `outside_exact_range`. Both retain the total difference and leave the two components null.
  JSON binds exact ratios and worksheet line numbers to the source hash. Markdown rounds for display.
  Inputs are internal assumptions. Posterior uncertainty, inventory matching and period close remain open.
The `fmine` binary and library surface (`WP-06`, `BD-111`–`BD-117`, `BD-071`).

- DESIGN (BD-048/049, plan §10.2): `forecast journal compare --score crps` also admits homogeneous
  Gaussian forecasts through `fmine.forecast-gaussian-crps-comparison.v1` and GCRP/v1. JSON declares
  `arithmetic = "approximate"`; JSON and Markdown retain every frozen mean/standard deviation, selected
  source citation, missing/mismatched member and arithmetic failure. Missing-outcome completion uses
  approximate analytic global extrema, explicitly not certified numerical enclosures. Mixed
  Gaussian/finite populations and unsupported distributions refuse instead of selecting a subset.
  This read-only projection samples no clock, rereads no source and appends no journal operation.
  Existing exact finite CRPS and default interval schemas/identities remain unchanged. Independent
  kernel controls and `xtask`'s saved Gaussian comparison lifecycle exercise the numerical and durable
  boundaries. The projection supplies no calibration, independence or predictive-skill claim.

- DESIGN (BD-059/067/076): the frozen forecast-record workflow additionally admits
  `tcc_usd_per_oz` for `q4_qtd` and `quarter_qtd` targets. Candidate generation, original-release
  outcomes and persistence all consume the printed gold total cash-cost field. Its guidance comparator
  requires an agreed `tcc_usd_per_oz` quantity with `;tcc=issuer-reported-per-sold-oz`; gold AISC cannot
  substitute. Signed and zero costs keep their literal values, subject to existing source, ownership
  and status checks. Cost rates are not subtracted or scaled by ownership. Existing rule files,
  canonical records and target interpretations remain unchanged when TCC is absent.

- DESIGN (BD-342): `guidance completion --metric aisc|c1` defaults to AISC and permits explicit copper
  C1 completion. The source owner selects matching guidance, YTD actuals and original-quarter history;
  no AISC/C1 substitution is allowed. JSON uses C1 names and schema `fmine.guidance.completion.v2`
  for C1, while AISC keeps its existing v1 bytes. Markdown labels C1 requirements and joint witnesses
  in USD per sold pound. Signed costs, printed rounding, source citations and named missing-history
  exclusions remain visible. Automatic and explicitly selected technical scenarios remain independent
  production-only comparisons. Unsupported or repeated metrics and metric selection with the fixed
  synthetic example are usage errors. No forecast registration or full gate acceptance is supplied.

- DESIGN (BD-225/229): `decide investment --manifest <investment.toml>` optionally screens final
  discounted incremental cash after initial capex using one `[[downside_limit]]` with `floor_usd`
  and `max_breach_probability`. The exact floor must fit 0.0001 USD without rounding. JSON and Markdown
  retain nominal and eligible winners, every rejection, probability-cap equality and an explicit empty
  selection with no fallback. This horizon-wide loss-probability screen does not imply interim cash
  sufficiency, calibrated scenarios or a bound on loss severity. The shared source loader recomputes and
  retains every declared physical/commercial bundle before returning any investment receipt.

- DESIGN (BD-225/229): `decide program <model-file>` also accepts the source-bound
  `fmine.capital-investments.v1` schema. Candidate mappings name an investment manifest and alternative;
  the shared loader recomputes complete underlying production/commercial receipts before deriving costs
  and state returns. Explicit shared-scenario and additivity declarations, identical state IDs/weights and
  valuation periods/discounts, and same-operation exclusion groups govern admission. Exact initial capex
  constrains the budget without being deducted again from already-net cash returns. Exhaustive subsets,
  dependencies, exclusions and joint signed-loss CVaR use the existing capital engine, preserving every
  source alternative, rejection, full source bytes/hash and Claim ancestry. The distinct
  `additive_discounted_incremental_cash` convention identifies a declared cash window; source-local
  downside screens and unsupported aggregate/entity funding, equity and recourse
  modes refuse. No lifetime NAV, terminal value, independence or interaction model is inferred.
  Controls: `xtask/tests/capital_investments.rs`; example: `tests/capital/production_investments.toml`.
  Optional `[[funding_schedule]]` requires `cash_basis`, `opening_date`,
  `settlement_convention = "source_period_increment_at_cash_period_close"` and
  explicit `cash_rounding = "exact_0_0001_usd"` or `"nearest_ties_even_0_0001_usd"`.
  Supply `[[cash_period]]` with `id`, `cash_period` and
  `minimum_cash` for each source investment period; `[[opening_cash]]` with `state`, `value` for
  every shared state; and `[[baseline_cash_flow]]` with `period`, `state`, `value` for every pair,
  including zeroes. Baseline flows exclude candidate increments and initial capital. Inclusive UTC cash
  windows are contiguous from the valuation date; the derived source-period increment settles at the
  matching window's close, which cannot precede that source interval's exclusive end. Nominal cash comes
  from the unrounded original operating increments, without discounting. Exact mode refuses
  sub-0.0001-USD fractions; the explicit nearest mode rounds each increment once using the same
  implementation as source valuation. JSON `source_cash` rows retain every original rational,
  settled amount and signed rounding delta, bound in the command digest. Opening cash, baseline flows
  and floors always require exact minor units. Initial capital leaves opening cash once before receipts. Every original state must meet the
  opening and period-close floors; later recovery cannot erase an earlier shortfall. Existing discounted
  returns and joint tail risk are unchanged. Complete sources and schedule Claims remain bound. Omitting
  the declaration explicitly reports that liquidity is not assessed. These checks do not establish
  intra-period solvency or infer actual payment terms.
  Optional `[[robustness]]` requires `method = "wasserstein_1"`, nonnegative exact `radius`,
  `metric_basis`, `radius_basis`, `support = "declared_shared_scenarios"` and
  `distance_unit = "dimensionless"`. Supply exactly one `[[transport_distance]]` row with `from`, `to`
  and `value` for every ordered pair of original shared states, including zero diagonals and both
  directions. Values accept exact decimals or `n/d`; distances must form a proper metric with positive
  off-diagonal values, symmetry and the triangle inequality. The existing 64-state and transport work
  limits apply within the source manifest byte limit. Complete sources and declared geometry remain
  bound to the robustness Claim. The report retains nominal winners and original cash outcomes while
  separately comparing worst-case mean and expected regret over nominally feasible bundles. Explicit
  portfolio tail-loss caps also receive exact worst-CVaR certificates and separate robust-tail eligibility
  and filtered co-winners; equality passes, and no cap is inferred. Every original state remains subject
  to all opening and period-close cash floors, including states assigned zero adversarial probability.
  These source-supported weight stresses do not supply new outcomes, fitted probabilities, confidence
  coverage or lifetime NAV.
  Optional `[[selection_stability]]` requires `method = "weighted_multinomial"`, a quoted unsigned
  64-bit `seed`, `replicates` in `200..2000`, `draws_per_replicate` in `1..4096`, `sampling_basis`,
  `support = "declared_shared_scenarios"` and `resampling_unit = "complete_joint_state"`. Seeded draws
  preserve all candidates and periods in each original state; the existing selector reweights already-net
  cash and recomputes every declared portfolio tail limit. Original budget, dependency, exclusion and
  all-state cash-floor failures remain binding when a state receives zero draws. Reports retain exact
  co-winners, no-winner replicates, runner-ups, conditional selection frequencies and nominal co-winner
  fragility below `4/5`. Nominal choices, original source cash and separate Wasserstein comparisons are
  unchanged. Full declaration and investment ancestry bind the receipt. Existing limits of 8,000,000
  total draws and 32,000,000 state/law/alternative work apply. Frequencies and draw counts describe the
  declared sensitivity experiment; no empirical sample size or calibrated optimality probability is inferred.
  DESIGN (bd-cp01). Capital JSON exposes `program.selection_review` for the nominal choice. The brief
  and full Markdown flag descriptive comparisons and explain missing support. A qualified comparison
  links to the same problem tag, candidate counts, denominator, tied and infeasible draws as the full
  result. Staged policy and precommitted results remain distinct.

- DESIGN (BD-061/225): `decide production --input <coupling> --grinding <worksheet>
  --recovery <worksheet> --terms <worksheet>` values each complete shared physical/commercial state
  before comparison, preserving price/production correlation and explicit do-nothing cash. Commercial
  support, element, interval, unknown exposures and final monetary rounding must be declared. Exact
  represented physical quantities feed rational revenue, royalty and cost arithmetic; unrounded cash
  margins and rounding deltas remain visible. The existing decision evaluator supplies the comparison.
  Authenticated source snapshots, Claims and weakest evidence are retained under an uncalibrated
  modelling cap. The scope is immediate one-period USD cash margin; no NPV is inferred.

- DESIGN (BD-355): `compare --metric aisc|gold-tcc|gold-production|copper-production|copper-c1|copper-aisc
  --issuers a,b,... --period YYYYFY
  --as-of YYYY-MM-DD --bindings <path>` admits each issuer's own registered financial filing and agreed
  actual point, authenticating bytes, two readers and FACT publication evidence. The selector file has
  no numeric or semantic overrides. Every issuer remains required. Identical source-declared definitions
  feed exact closed rounding intervals and competition ranks; ties share rank, and no favorable ordering
  is imposed. Optional `--claim-issuer` and `--claim lowest|highest|lowest:N|highest:N` report whether the
  declared rank-at-most-N assertion is supported, unsupported or indeterminate. JSON and Markdown retain
  source/result Claims, locators, publication dates and all rank directions. Missing peers or differing
  definitions refuse with the complete requested population visible. Copper production requires kt,
  copper metal and produced denominator. Gold and copper costs require a matching source-declared sold
  or produced denominator. Copper costs use USD/lb and require explicit matching royalty treatment.
  Signed copper costs are retained without unit
  conversion or substitution of gold definitions. Source-backed synthetic integration controls do not
  establish real peer-filing reproduction or arbitrary prose interpretation.
  `gold-tcc` separately admits signed gold total cash costs in USD/oz, with explicit royalty treatment
  and all other source-agreed cost fields required. Missing or conflicting royalties, credit location
  or inventory treatment refuse the complete peer comparison. No AISC-to-TCC substitution is inferred.

- DESIGN (BD-176/181/182): `plant production --input <coupling> --grinding <worksheet> --recovery <worksheet>`
  reads three bounded source snapshots, delegates admission to their existing plant owners, and exposes
  the joined production receipt in JSON/Markdown. The input snapshots, model digests and all output Claim
  ancestry remain visible. No numeric or scope inference occurs in the CLI. The source-bound raw-transfer
  parser likewise lives in `fmine_plant::raw_measurements::worksheet`; `plant transfer` keeps its existing
  IO/envelope behavior and exact schemas while the pure adapter becomes reusable without a CLI dependency.
- DESIGN (BD-181): `forecast journal register-plant` consumes that same admitted calculation for an explicit
  recovery, throughput, dry-tonnage, contained-metal or recovered-metal target. Every receipt point's
  target value and exact probability become a weighted empirical payload, with explicit quantity/unit,
  element, author role and complete physical support. The opt-in v14 `plant_forecast` operation retains
  a separate prestart registration bound
  and period-end outcome bound. Registration and cohort freeze use the writer's latest possible time;
  replay rechecks both boundaries and preserves existing operation semantics. Legacy v9 records retain
  their original evidence header, family and quantile-only scoring. Plant source evidence is retained
  as one hashed admission snapshot, bounded by the existing 64 KiB operation limit. Failed model, time,
  size or presentation admission does not append or advance the journal. Whole-second UTC Unix-nanosecond
  interpretation requires explicit acceptance; no rounding of arbitrary plant clock axes occurs.
  Existing cohort, supplied-outcome and assessment owners provide the lifecycle. New registrations
  support full marginal-distribution CRPS, central interval scores and unresolved-outcome bounds. The
  original scenario IDs and sample order remain in the complete source receipt, with exact probabilities
  beside every frozen sample; no uniform resampling or quantile surrogate is introduced. This supplies no
  joint-distribution score, external time proof, source re-evaluation on replay, validated plant outcomes
  or calibration/field-gate claim. Complete source and binary controls live in
  `xtask/testdata/forecast_plant_controls.rs` and `plant_forecast_command.rs`.
- DESIGN (BD-181/263): `forecast journal resolve-plant --journal <path> --head <hex> --cohort <name>
  --forecast <alias> --input <observation.toml> --trust-host-clock` admits a recovery outcome from three
  original `fmine.plant-material.v1` whole-material worksheets. The
  `fmine.plant-recovery-observation.v1` descriptor declares the eligible source, vintage, availability,
  exact target scope, total-element measurand, feed/concentrate/tailings paths and explicit
  `complete-two-product/no-inventory-change` basis. The existing pure two-product owner must establish
  exactly zero dry and selected-element residuals and positive feed metal. Recovery is the exact
  concentrate/feed elemental-mass ratio in [0,1], with a retained binary64 scoring projection.
  Only an original v9/v14 recovery registration is eligible; cohort membership and the
  `plant-two-product-recovery/v1` rule must be frozen before physical start. Source, boundary, complete
  UTC interval, circuit, blend, material domain, dry basis and element must match the frozen target.
  The observation dry basis must be `total-non-water-dry-matter/v1`, matching the material worksheets'
  whole-material assay interpretation; arbitrary matching labels do not establish a basis conversion.
  Availability must strictly follow physical end and not exceed the writer's earliest possible time.
  The opt-in v16 operation retains and rechecks the descriptor, all three worksheets, source hashes,
  complete diagnostic receipt, exact ratio and record binding under the unchanged 64 KiB cap. Replay
  reads no original files and leaves historical versions unchanged. Physical evidence identity excludes
  forecast/cohort identifiers so identical observations can support paired comparisons. Existing outcomes
  cannot be overwritten; failed admission appends nothing. JSON/Markdown label the result
  `source_derived_unverified`; measurement accuracy, stream mapping, completeness and availability remain
  supplied. This supplies no model-derived observation, tolerance, reconciliation, authentication,
  calibration or field-gate claim. Real-writer controls live in `xtask/tests/forecast_plant_outcome.rs`.
- DESIGN (bd-181.2). The opt-in v17 production outcome uses the separate
  `fmine.plant-production-observation.v1` descriptor and `plant-two-product-production/v1` cohort
  rule with the same observation fields and exact closure. A cohort must contain one original mass
  target and one element for metal. It admits dry feed metric tonnes (feed dry kg divided by 1,000),
  contained feed metal kg or recovered concentrate metal kg. The original forecast fixes the quantity
  and unit. The production rule requires retained source admission for numeric outcomes, so an ordinary
  caller-supplied scalar cannot substitute. Operating-capacity throughput has a different physical
  basis and is ineligible. The operation retains the original descriptors, worksheets, exact amount,
  binary64 scoring value and full balance. V16 recovery replay keeps its original receipt and rule.
- DESIGN (bd-181.3). The weighted plant target `period-throughput` registers `dry_feed_tonnes_per_elapsed_utc_hour`
  in `dry_metric_tonnes_per_hour`. Each complete v14 scenario divides realized dry tonnes after declared
  supply limits by the full elapsed UTC hours of the frozen support. Each schedule must fit inside that
  support by exact comparison. A v17 production outcome uses the exact feed dry kilograms divided by
  1,000 and the same elapsed hours. Its separate quantity identity prevents capacity and period rates
  from sharing a scoring basis. Legacy v9 quantiles do not accept this target. The existing `throughput`
  registration still represents operating capacity.
- DESIGN (bd-181.4). Weighted `head-grade` registers `dry_feed_head_grade:<element>` in `g_per_dry_t`.
  Each original joint scenario supplies its declared feed grade and must have positive processed dry
  feed. V17 resolves it through the production rule as total feed element kg divided by positive feed
  dry kg, multiplied by 1,000,000. Element and support remain bound to the frozen forecast and use the
  same exact dry and elemental closure. One zero-feed scenario refuses the entire forecast with its
  probability mass intact. This target requires weighted registration and has no legacy quantile mode.
- DESIGN (bd-t773). `forecast journal explain-plant-change` is a read-only comparison of two pinned,
  source-resolved recovered-metal outcomes. It reuses the replayed v17 material amounts, requires
  matching boundary/circuit/dry basis/element and ordered nonoverlapping equal-duration periods,
  and exposes both exact citations and the original blend/domain. It attributes the recovered kg change
  to dry tonnes, feed element mass per dry tonne and the recovered fraction by equally weighting all
  six orders. It checks exact footing, requires positive dry feed and feed element mass, and refuses
  caller-supplied scalars or unresolved members. It reads no clock or editable worksheet.
- DESIGN (bd-iqxc). The `--duration-adjusted` mode accepts different positive UTC durations with
  the same scope and evidence checks. It splits observed dry tonnes into elapsed UTC hours and
  realized dry tonnes per elapsed hour, then equally weights the 24 factor orders and requires
  exact closure to the observed recovered kg change. The `fmine.plant-change.duration-adjusted.v1`
  payload adds both quantities to each period. Its rate uses the entire support, including
  downtime and idle time.
- DESIGN (BD-276): `forecast journal register-assumption --journal <path> --head <hex> --input <path>
  --trust-host-clock` admits one `fmine.report-assumption.v1` request from a registered technical report.
  Hash/size-verified source bytes and complete two-reader agreement supply the printed point or finite
  range; request values cannot override it or invent a nominal probability. The source period, unit and
  basis must match exactly, calendar periods must match their entire UTC support, and noncalendar periods
  require the explicit `UTC [start,end)` source label. The full writer-clock interval must follow source
  publication and precede physical start. The v15 operation retains the raw token, source and registry
  hashes, locators, readers, input digest, target boundaries and immutable future document/quantity selector.
  Its canonical source Claim identifies the quoted assertion, not measured performance or calibrated belief.
  Cohorts freeze before physical start, contain only report assumptions, use
  `technical-report-assumptions/v1`, and declare their sole issuer as the eligible source.
  `resolve-assumption --journal <path> --head <hex> --forecast <alias> --trust-host-clock` admits exactly that
  source's later agreed point reading, with matching period/unit/basis and publication after target end.
  Missing or disputed readings leave the member unresolved. Caller-supplied outcomes, changed selectors,
  duplicate resolutions and schema downgrades refuse without appending. Source Claims and resolution
  evidence remain visible on replay without reopening source files. Unstated-level ranges remain intervals
  with `nominal: null`; generic interval scores are descriptive penalties under the frozen alpha, not proper
  probability scores. This slice supplies neither retrospective preregistration, restatement substitution,
  reader independence, external source authentication nor the real BD-276 longitudinal reproduction gate.
  Synthetic source/writer controls live in `xtask/tests/forecast_report_assumptions.rs`.
- DESIGN (BD-181/047): `forecast journal verify-plant --journal <path> --forecast <alias> [--head <hex>]`
  explicitly recomputes the three retained worksheets through the same pure grinding, recovery and
  joint-production owners used at admission. It checks the complete source/result receipt and the
  original forecast projection, including scenario identities, exact weights, target, support and
  metadata. Both legacy v9 quantiles and v14 weighted distributions retain their original interpretation.
  The command reads only the journal, takes no clock sample and appends nothing; archived source paths
  are provenance and are never reopened. Ordinary replay remains unchanged. Verification uses the current
  implementation in the `DeterministicPerIsa` class, so numerical differences refuse instead of rewriting
  historical values. This is conditional numerical reproduction, not an independent model oracle,
  externally authenticated source, calibrated prediction or timestamp proof. An independently retained
  head can authenticate the selected history; an unpinned, self-consistent replacement history cannot.

- DESIGN (BD-225/227): `decide journal init|record|show` retains explicit act-now choices or information
  options with an explicit expected-value or downside-optimized contingent policy, and their rationales,
  in the existing locked FJR1 operation store. A decision-specific genesis and canonical versioned
  operations separate this history from forecast journals. Recording evaluates the supplied model,
  requires a known action or admitted option/policy and a unique decision id, then compares the expected final head under the
  writer lock before appending and syncing. Each operation retains the exact source model and evaluated
  JSON card, both SHA-256 digests, the output Claim id and an explicitly declared Git revision. The
  optional `--expected-card-sha256` must match the exact evaluated JSON before append. The ordinary
  decision card and recovery card expose this digest as `payload.card_sha256` and in Markdown.
  This pins the comparison across worksheet edits that leave a choice ID valid. The
  existing 64 KiB encoded-operation limit bounds the complete snapshot; oversized records refuse
  before appending. `show` checks the chain, canonical operations and retained content digests without
  reading mutable source files or re-evaluating cards under newer code. It exposes original artifact
  bytes as an escaped JSON string; Markdown shows the same retained JSON. An independently retained
  `--head` checks the exact final prefix; unpinned inspection cannot detect rollback or a completely
  rewritten, self-consistent history. Stored byte integrity does not independently verify evaluation
  provenance, and `show` does not promote retained content into authenticated issuer or human evidence.

- DESIGN (bd-225.1). Named feed worksheets use `--action all-feed` or `--action hold-back:<lot-id>`.
  The writer admits the chosen row against the recovery comparison and retains the full original card.
  A shift decision can use the same prospective forecast commitments and subsequent assessment review.
- DESIGN (bd-zpu6.6). A partial minimum inside `(0,1)` exposes `payload.partial_holdback_action` and
  the same copyable action in Markdown when the ID fits the journal. The action binds the lot and
  reduced rational fraction. Existing act-now journal records retain the action, rationale and exact
  evaluated comparison. Changed or ineligible partial actions refuse before append.
- DESIGN (bd-225.2). A new unlinked act-now choice uses v1 when it fits. If its encoded size exceeds
  64 KiB the writer tries a v5 record with the original evaluated JSON as an escaped string. Both
  encodings retain the exact model, card and SHA-256 digests. The same 64 KiB limit applies to v5.
  Mutations use a declared bounded host clock. Records confer no human identity, external timestamp,
  approval, sign-off, execution authority or public disclosure permission. A nonoptimal known action
  may be recorded; the full unchanged comparison remains visible. Source retention, refusal atomicity,
  protocol separation and tamper controls are exercised in `xtask/tests/decision_journal.rs`.
  Information operations retain the exact signal mapping, cost/mean/risk quantities, source/card Claim
  identities and tie rule in a separately hashed opaque policy artifact. Expected-value selection keeps
  posterior ties and unreachable signals; downside-optimized selection requires an existing feasible
  optimizer result and retains its declared screen and exact co-optimal count. The two policies for the
  same option are never conflated, and no winner is selected implicitly. Original act-now v1 and
  information-choice v2 operation bytes remain supported. New information operations use v3 with
  quoted card/policy JSON instead of hex, keeping exact bytes and digests within the unchanged 64 KiB
  operation bound; model bytes remain hex-encoded. Histories containing information choices still use
  v2 reports. Replay checks byte integrity without re-evaluation or authenticated policy provenance.
- DESIGN (bd-225.7). An unlinked action whose v5 operation exceeds 64 KiB may use v6 with the original
  JSON card stored as lowercase hex over a size-prefixed LZ4 block. Replay checks the 96 KiB expanded
  card bound before allocation and verifies both original SHA-256 digests. It retains the compressed
  block for canonical operation verification. The 64 KiB encoded limit still applies. Replay and append
  also bound the total expanded model, card and policy bytes by the existing 64 MiB journal budget.
  The evaluated card retains its original source path and Claim identities.
- DESIGN (BD-225/227, plan §22.4–22.5): `decide card` admits an optional source-bound
  `[[policy_optimization]]` declaration with `exact_deterministic` method, nominal or Wasserstein
  probability screen, and explicit policy/work limits. The decision owner streams complete one-test
  mappings and maximizes nominal expected net payoff subject to the existing downside limit. Original
  fixed-policy results remain visible; the new section carries a canonical optimum, exact tie count,
  realized law, eligibility and act-now comparisons. Budgets refuse before enumeration; no feasible
  mapping means no optimum. The CLI supplies no new authority. The actual-binary Fraction oracle in
  `xtask/testdata/decision_policy_oracle.py` checks 29 nominal/two-state transport cases and work refusals.
- DESIGN (BD-176/181, plan §17.3): `plant grinding --input <worksheet.toml>` delegates bounded,
  source-bound `fmine.plant-grinding.v1` declarations to `fmine_plant::grinding::worksheet`. Explicit
  metric dry-tonne, kWh, micron and kW bases, processing support, test basis and validity limits accompany
  every complete joint scenario. JSON and Markdown preserve original source bytes, Claims, row energy
  and throughput, weighted distributions and shutdown probability. Invalid members refuse the entire
  result. Inputs and probabilities remain Assumed, Internal and uncalibrated; no circuit qualification,
  other-bottleneck model, registered forecast or operating authority is inferred. Known answers and
  command integration checks live in `tests/plant/grinding_*.toml` and `xtask/tests/plant_grinding.rs`.
- DESIGN (BD-351.S1): `decide recovery-bounds <model-file>` reads bounded source bytes and invokes
  `fmine_decide::bounds` for exact conditional two-stratum recovery bounds. JSON and Markdown retain
  source identity, witnesses, stability, decisive test conditions and Claim/UU metadata. Interactions and
  inadmissible inputs refuse. Examples and independent Fraction/real-binary checks live in
  `tests/decisions/untested_ore*.toml` and `xtask/tests/recovery_bounds.rs`.
- DESIGN (bd-300.2). `plant coverage --format markdown` shows band limits, dry tonnes, contained grams,
  tested origins and exclusions with the support and worksheet hash. The optional band test brief below
  includes this same table so a reviewer can identify the material behind each proposed test.
- DESIGN (BD-351.S2): `decide coverage-bounds --coverage <smu-worksheet.toml> --input <policy.toml>`
  shares the `plant coverage` loader. Policy testwork provides dated recovery bounds for named physical
  origins. Population revision, domain, route and element must agree. The exact solver derives the
  tested and untested metal shares, preserves the transfer and additive recovery assumptions, and
  retains both worksheets and the existing recovery card. Tested recovery for unknown or unavailable
  origins cannot enter the card. The command is conditional decision support on declared inputs.
  DESIGN (bd-zpu6.7). One optional `[[band_tests]]` row with a nonblank quoted `basis` asks which
  individual uncovered bands could resolve the choice. The basis must justify applying the untested
  recovery range separately to each band and treating a future test interval as representative of
  its band. The user supplies this assumption. Without the row the command gives only aggregate
  conditions. With it the `band_tests` Claim retains the original decision as parent. The hypothetical
  tests change neither coverage nor the original verdict. `minimum_to_meet` and `minimum_to_miss`
  name one smallest set of bands and the condition on its metal-weighted recovery. Count is zero
  for `already_stable` and null for `impossible`. See `xtask/tests/coverage_bounds.rs`.
  An optional `[[correction]]` uses the testwork interval and date fields with a unique new
  `origin_id`, a `supersedes` pointing to a covered physical testwork origin or a correction of
  that origin, a positive integer `vintage_rank` and a declared `reviewer_role`. Each step must
  advance the rank. Availability must be at or after every reading on the target path and no
  later than the coverage cut. Rows may arrive in any order. Only the highest rank per physical
  origin contributes, taking the hull of ties. All source rows remain cited. A role is a worksheet
  assertion and grants no authority.
- DESIGN (bd-o1oq): Repeated `partial_holdback` rows identify lots eligible for independent
  proportional splits. JSON and Markdown retain each minimum or infeasibility and the exact
  recovered and forgone quantities. All splits tied for the highest lower recovered-grams bound
  are shown as preferred. The listed action can be recorded by `decide journal record`.
- DESIGN (BD-313): `plant rtd --input <worksheet.toml>` reads strict `fmine.plant-rtd.v1` declarations
  and calls the pure `fmine_plant::rtd::worksheet` adapter. Reports preserve conservation, stocks and
  optional ordinary versus lag-aligned recovery. Any recovery failure refuses the complete result.
  Inputs remain Assumed and Internal; synthetic fixtures and direct CLI-library checks are in
  `tests/plant/rtd_*.toml` and `xtask/tests/plant_rtd.rs`.
- DESIGN (BD-313): `plant rtd-infer --input <worksheet.toml>` reads strict
  `fmine.plant-rtd-inverse.v1`, `.v2`, `.v3` or `.v4` declarations and calls the pure known-kernel inverse adapter.
  Up to 32 contiguous intervals declare outlet elemental kilograms and either a genuine measured
  feed or explicit `unmeasured`; unknown feeds receive no invented observation or prior variance.
  The complete covariance of genuine observations includes every cross-period pair. The declared
  RTD and throughput volumes are fixed and source-bound. V1 fixes opening inventory; v2 requires
  measured active-opening stocks and their complete covariance, including stock/flow correlations.
  V3 requires `opening_treatment = "unmeasured"` and only the fixed dead-stock opening row. It forbids
  active opening amounts and observation/covariance rows for unknown stocks. Identifiable opening stocks
  and missing feeds are inferred jointly without priors; unresolved attribution refuses `FMINE-REF-104`.
  V4 requires `fixed_transport = "true"`, `opening_treatment = "mixed"` and an explicit row for every
  active tank, with both measured and unmeasured stocks present. An unmeasured row contains only `tank`
  and `element_kg = "unmeasured"`; measured and fixed dead rows carry all exact mass fields. Only measured
  tanks receive `opening/<one-based-tank>` covariance coordinates, preceding the chronological flows.
  The mixed source and full correlated solve retain each tank's identity, with missing feeds and then
  unmeasured stocks in latent order. V4 has separate source/receipt encodings; v1–v3 remain unchanged.
  Inferred coordinates retain null observation-source IDs and their distinct declaration Claim reference.
  Dead stock remains fixed. JSON and Markdown
  retain conditional opening/feed estimates, full joint covariance, response matrices, independent forward
  replay, conservation and gross-error diagnostics. No redundancy is reported as unavailable,
  never a passing test. Negative or gross-error fits retain rejected diagnostics and no admitted
  Claim. Assumptions remain Assumed, Internal and uncalibrated; no uncertain-kernel fit, inferred dead
  inventory or empirical plant/recovery qualification is supplied. Synthetic independent analytic
  answers and strict refusal checks live in `tests/plant/rtd_inverse*.toml` and
  `xtask/tests/plant_rtd_inverse.rs`.

- DESIGN (BD-341): `track_record_binding` composes agreed, dated guidance transcriptions with annual
  Mine Stats Claims loaded by `fmine-public`. Supported quantity suffixes are `production_koz`,
  `production_kt`, `production_mlb`, `cos_usd_per_oz`, `cos_usd_per_lb`, `aisc_usd_per_oz`, `aisc_usd_per_lb`,
  `tcc_usd_per_oz` and `c1_usd_per_lb`, under
  `guidance_<site_key_with_underscores>_<suffix>` and period `YYYYFY`. The unit must match the suffix.
  Ownership is explicit `100%` or `attributable:n/d`; cost bases additionally name
  `;cos=issuer-reported-per-sold-oz`, `;cos=issuer-reported-per-sold-lb`,
  `;aisc=issuer-reported-per-sold-oz`, `;aisc=issuer-reported-per-sold-lb`,
  `;tcc=issuer-reported-per-sold-oz` or `;c1=issuer-reported-per-sold-lb`. No ownership, unit or metric
  conversion is implicit. Annual rates are read directly, never summed or averaged.
  DESIGN (bd-bi9f.21). When an eligible original cell omits ownership, all three workspace reports can
  use the same checked 100% operating heading from the linked filing. The cohort and retrospective views
  bind its anchor into the interpreted outcome, score and summary. The raw Claim stays `Unprinted`.
  The operating heading supplies no price or royalty evidence. In-memory projections use printed bases only.
  The original outcome is the corresponding year's Q4 release. Later appearances keep their own Claims
  and scores; they do not fill a missing original. Guidance must precede the annual close, and supplied
  workbook availability must precede the requested cohort date. Each metric, year, canonical basis and guidance
  publication date forms a separate descriptive cohort, so revisions cannot increase the original cohort's member count. Exact
  normalized range positions, printed hits and rounding-aware classifications come from the calibration
  kernel. Missing originals remain in whole-cohort bounds; a boundary-straddling outcome remains explicit.
  Retrospective cards use this same binder without asserting an as-of date.
  Their per-site, cross-year summaries keep guidance ordinals and comparative populations separate.
  Retrospective and cohort reports include a descriptive FY2023–25 guidance census over selected rows.
  It counts distinct site-years with an original annual outcome and sites present in all three years.
  One row per counted pair links to the agreed guidance and original cell. Revisions, multiple metrics,
  later comparatives and FY2026 cannot inflate the counts. Neither proposed rule authorizes a verdict.
  Negative production is unusable. A degenerate printed range is interpreted as a point target.
- **Envelope:** `FMT-ENV-1` (`schema_version: "fmine.env.v1"`).
- DESIGN (bd-m23m). `metrics cost` accepts one month (`YYYY-MM`). Complete unallocated gold
  TCC/AISC/AIC and copper C1/AISC worksheets expose `payload.cost_expectation` when the numerator
  is exact in cents and the sold amount in whole ounces or pounds. Pass this
  `rule-tag:usd-cents:whole-sold-units` value to `fmine-verify cost DEFINITION DIR PIN --expect-cost VALUE`.
  Only `aisc@wgc-2018` uses `payload.aisc_expectation` and the `aisc` shorthand. Obtain the pin independently.
  This compares the declared cost basis and amounts. It cannot authenticate a book or a site.
- DESIGN (bd-m23m). Use `tcc.gold@barrick-q2-2026` or `aisc.gold@barrick-q2-2026` on
  `tests/costs/carlin_q2_2026.toml` for a declared quarterly reconciliation. These require
  attributable ounces sold. The printed rates are held out and the quarter produces no monthly pin.
- DESIGN (BD-061): `metrics cost` also accepts `pounds_sold` for copper and explicitly selected
  `c1.copper@barrick-q2-2026` / `aisc.copper@barrick-q2-2026` definitions. Exactly one sold
  denominator is required; `gold_share` and `copper_share` must match that metal and require a
  co-product rule. Copper receipts expose `pounds_sold` and `usd_per_lb`; existing gold fields
  retain their names. A reconciliation deduction is subtracted once and survives co-product allocation.
  No tonne/pound, ownership or FX conversion is implicit. The invented copper worksheet and independent
  Python Fraction oracle exercise C1/AISC arithmetic, source binding and the refusal matrix; this does
  not establish authentic issuer-rate parity or complete the broader BD-061 gate.
- DESIGN (BD-048/049): forecast assessment JSON and saved-journal Markdown include the calibration
  kernel's immutable Gaussian PIT, Bernoulli reliability and empirical CDF rank diagnostics. The separate
  DGN1 digest binds the saved assessment, selected events, source evidence and diagnostic values. Empirical
  members retain exact below/equal/above counts and closed CDF fractions; unresolved counts remain null.
  Their decile bins show definite/possible counts and complete-population fraction bounds separately from
  Gaussian PIT. JSON fractions carry integer numerator/denominator pairs and Markdown prints those ratios.
  Weighted empirical members retain exact below/equal/above probability masses, closed CDF bounds and
  a separate definite/possible decile population in `fmine.forecast-diagnostics.v3` and DGN1/v3. Their
  rational numerators and denominators are JSON strings; no scenario resampling or probability rounding
  occurs. Reports without weighted members retain their v1/v2 bytes and shape. Parent forecast/cohort/
  assessment identities remain unchanged. Saved-journal JSON and Markdown exercise exact ties and
  missing weighted members in `xtask/tests/forecast_live.rs`; plant registration controls use the same path.
  Missing members remain in full-population completion bounds; resolved and full probability averages are
  separate. Empty bins have absent averages, and unsupported distributions remain explicit.
  DESIGN (BD-042, NL-8). An eligible Gaussian report adds `gaussian_calibration_score` alongside
  the diagnostics. JSON retains the parent and PIT digests, population, observed coverage fraction,
  PIT distance and saved flag. Markdown displays the same score and its inputs. Only cohorts with a
  single explicit model and full metadata key at the frozen 80% level get this view. The calculation
  uses the same saved outcome vintages when an earlier assessment is reopened.
  A sibling `interval_coverage` object (`fmine.forecast-coverage.v1`, CVG1/v1) adds central 50/80/95%
  coverage with per-member bounds, hits, miss sides and explicit unsupported-level reasons. Fractions use
  the complete supported population; unresolved and unsupported counts remain separate, and empty
  denominators are null. Explicit intervals/quantiles require exact declared levels; empirical ties may
  exceed nominal mass. JSON and Markdown delegate to the same kernel projection without changing DGN1.
  `robot-docs.forecast_diagnostics` documents exact edges, ties and descriptive scope; the surface performs
  no outcome selection, randomized PIT, uniformity inference or calibration verdict.
- **Verbs:**
  - DESIGN (plan §15.4, `UntrustedCandidate`): `plan schedule --pcpsp <file> --prec <file>`
    runs `fmine-optimize::toposort::pcpsp::planning` with bounded rounds and bound steps. Inputs are
    regular UTF-8 files of at most 1 GiB, SHA-256 bound. Exact value/resource/share scales are explicit;
    resource rounding is conservative and all counts are emitted. An optional external solution retains
    exact destination splits; infeasibility is diagnostic and never admits an incumbent. Structural errors
    refuse. Selected value and feasibility are recomputed, final Lagrangian prices replayed over every
    model block, and JSON emits exact rational value/gap plus the price witness. `--list-schedule` emits
    canonical reusable MineLib rows. When separate neighborhoods stall, whole-block search considers
    joint period/destination moves and alternative-route insertions, retaining only exact positive gains
    that preserve predecessor/dependent periods and every signed resource limit in both affected periods.
    `tests/planning/joint_route.pcpsp` is the synthetic discounted-value 5→6 example; zero rounds retains
    its initial schedule. Bounded price columns propose exact decimal-grid destination splits
    at fixed mining periods from internal and admitted external whole starts; only checked strict gains
    are retained, with genuine external splits preferred on equal value. The selected split incumbent,
    including an imported one, then receives bounded one-block period moves with every destination
    fraction and the mined set preserved. Both periods' signed resource rows and both precedence
    directions must remain feasible. `--rounds` and a 262,144-work-unit limit bound the pass; exhaustion
    retains its checked incumbent. Optional `fractional_period_search` JSON/Markdown reports the seed,
    exact before/after value and work counters, with that origin selected only on a strict gain. The
    original external candidate assessment remains unchanged. A bounded insertion pass then admits
    complete predecessor-ready blocks using one or two destinations, even from an empty schedule.
    When those insertions stall, three-route trials include exact resource/positive-share boundary
    intersections before the existing bounded sampling pass. Adjacent grid shares still pass every
    signed row; optional arithmetic overflow skips a candidate and supplies no infeasibility claim.
    The independent CLI oracle checks a uniquely feasible six-decimal blend and rejects its rounded
    five-decimal counterpart. Boundary-pair and global work limits keep this a bounded search.
    It preserves existing assignments, checks exact signed resource rows on the declared share grid,
    and accepts only strict positive gains. `fractional_insertion_search` retains seed, exact values,
    inserted count and work counters; a strict gain selects `fractional_insertion`. This pass has its
    own 262,144-work-unit limit and shares `--rounds`; zero rounds disables it. Nontrivial cycles,
    loss-making prerequisite bundles and simultaneous admissions are outside its search. The
    `tests/planning/split_only.*` example admits a block worth 10 through its only feasible 50/50
    split, with no external candidate. The existing independent CLI oracle checks this construction.
    A subsequent bounded joint pass searches
    each mined block's period and exact allocation between every destination pair. The optional
    `joint_period_route_search` report retains the immediate seed origin, before/after values, move and
    work counters; a strict gain selects that origin. Same-period rerouting is included. Both affected
    periods' signed rows and both precedence directions must hold, and the final independent candidate
    check and full-model bound replay remain mandatory. This pass has its own 262,144-work-unit limit,
    uses `--rounds`, and preserves the mined set and original candidate receipt. Zero rounds disables it.
    `tests/planning/joint_fractional.*` declares the synthetic 27.5→30 example checked by the existing
    independent CLI oracle. No external claimed bound, calibration, sampling confidence, reserve
    status or execution permission is inferred. `xtask/tests/plan_schedule.rs` invokes a Python Fraction
    oracle against the actual binary, including independent exhaustive primal and dual-price checks.
    Optional `--lp-guidance` solves the PCPSP relaxation in this upper layer with `fmine-lp` PDLP,
    then calls `planning::solve_with_guidance` for six threshold/release starts. Explicit iterations
    default to 100,000 and are bounded by 1,000,000; tolerance is 1e-6 with one worker. Preallocation
    limits bound columns/full-model block-period cells, rows and sparse entries. Finite `[0,1]` shares
    are advisory even at the iteration limit; no LP objective or tolerance becomes an exact certificate.
    The baseline and better or equal external splits survive unless a checked strict gain is found.
    Optional JSON/Markdown diagnostics retain solver termination and start/polishing counts; no-guidance
    output remains unchanged. The Fraction oracle checks actual LP-guided value 10→18, limit handling,
    signed-resource scope, external dominance, deterministic reruns and preallocation refusals.
  - DESIGN (BD-289): `plant recovery-audit --input <worksheet.toml>` verifies the source Markdown
    digest, selects one complete table-marker line and checks the declared lot count before invoking
    `fmine-plant::cards::calibration`. Input chronology and pairing are declared by the caller. The
    historical card reports exact bias, missing lab lots, earlier-lot-only coverage and per-lot
    diagnostics in JSON, with the coverage counts and classifications in Markdown. A hash mismatch
    refuses with FMINE-REF-505. Robot docs describe the read-only input and its scope.
  - DESIGN (BD-178): `plant sampler-audit --input <worksheet.toml>` reads a bounded, SHA-256-bound
    `fmine.plant-sampler-audit.v1` worksheet. For 2–64 matched physical lots, it estimates the
    sampler-minus-reference difference while retaining the full declared joint covariance,
    per-pair sources and residuals, and a conditional 95% interval. JSON and Markdown retain
    diagnostics when the declared model fails. Inputs remain Assumed, Internal and uncalibrated.
    The audit does not estimate absolute sampler bias or apply corrections. See
    `robot-docs.plant_sampler_audit` and the synthetic `tests/plant/sampler_audit.toml`.
  - DESIGN (BD-176/287): `plant recovery --input <worksheet.toml>` reads the bounded, byte-bound
    `fmine.plant-recovery.v1` worksheet and delegates source admission, parsing and evaluation to
    `fmine-plant::cards::worksheet`, which verifies the source hash before invoking `RecoveryModel`.
    One versioned test-work formula, exact input requirements, ordered operational factors, a correction,
    optional explicit cap and route retain their source Claims. Processing support, scope, validity and
    matching input units/measurands are explicit. Original numeric tokens and every intermediate fraction
    remain visible; parsed kernel refusals retain the model and inputs with no admitted result. All
    declarations remain Assumed, Internal and uncalibrated. Optional complete joint scenarios retain their
    exact weights and paired inputs, share the compiled model, and emit weighted moments, inverse-CDF
    quantiles, exact cap probability and every member receipt. A rejected member refuses the whole output;
    nominal-only worksheets retain their previous result shape and identities. No source qualification,
    inferred distribution, sample-to-blend conversion, forecast calibration or operating authorization is inferred. The schema is
    documented in `robot-docs.plant_recovery`; `tests/plant/recovery_card.toml` is synthetic, with real-binary
    checks in `crates/xtask/testdata/plant_recovery_contract.rs`, including nonlinear joint scenarios from
    `tests/plant/recovery_scenarios.toml` and independently authored correlation/cap cases.
    Optional `[[correction_fit]]` and 2..256 `[[correction_pair]]` rows fit an exact unweighted mean
    residual on explicitly aligned historical processing support. Baselines are uncapped and already
    include the ordered operational factors, before any prior correction. The fitted mean and explicitly
    declared optional cap replace the original correction and cap; raw pairs, exact descriptive sample
    variance, original model and applied replacement Claims remain separately visible. Pair intervals
    cannot overlap, all observations must be available by the evidence cut, and the cut must strictly
    precede the target inside the same card validity. Model identities and those future-support
    restrictions travel with the fitted correction. Censoring, incomplete samples, unsupported methods
    or alignment and simultaneous scenario correction overrides refuse. The shared fitted adjustment
    propagates through every joint scenario and the existing production/forecast path. Registering a
    plant forecast additionally requires the fit evidence cut at or before the registration clock's
    earliest bound; explicit `verify-plant` checks that same boundary after recomputing retained sources.
    A future cut refuses before any journal append. No-fit worksheets and old saved operations retain
    their existing semantics. The fit does not imply a standard error, calibrated probabilities or
    automatic model promotion. The exact schema is exposed in `robot-docs.plant_recovery`; real-binary
    tests cover direct fitting, coupled output, retained-source verification and atomic timing refusals.
    `baseline = "evaluated_post_operational_pre_correction"` instead derives each historical baseline
    from `[[correction_input]]` rows naming `pair`, `name`, `measurand`, `unit` and `value`.
    Each pair supplies all card coordinates and omits `baseline_fraction`; mixed, duplicate, orphan,
    unit-mismatched or out-of-applicability inputs refuse. The shared evaluator runs the original
    formula and ordered operational factors on each historical interval, excluding the old correction
    and cap. Its binary64 result is represented exactly as a rational before fitting; overflow refuses.
    Complete model, input and observation envelopes bind each baseline Claim, and each computed pair
    binds the actual test work, ordered operations and route. The result retains all intermediates,
    derived pair receipts and the actual fit-input Claim. Declared historical inputs remain visible on
    kernel refusal. Coupled production, forecast registration and offline retained-source verification
    all use the same computed-baseline path; numeric representation does not establish empirical accuracy.
  - DESIGN (BD-177): `plant transfer --input <worksheet.toml>` reads a source-bound
    `fmine.plant-transfer.v1` worksheet and invokes the raw-lot projection owner. It requires explicit
    complete/nonoverlapping whole-lot support, matched moisture/assay dry bases, wet mass in kg,
    moisture and total-element dry assays as mass fractions, times, dimensioned standard uncertainties,
    every raw correlation pair and acceptance of first-order applicability. Raw tokens and source
    Claims are retained while uncertainty coordinates are bound to the owner's canonical observation
    order. The output supplies exact extensive totals and weighted grades, full first-order kg²
    covariance, its channel order and a parent-linked nominal graph transfer. Missing lots/channels,
    unsupported bases, inadmissible correlations and numerical range loss refuse without clamping,
    inferred independence or an invented probability distribution. Gaussian WLS adoption requires a
    separate declaration. Inputs remain Assumed, Internal and uncalibrated. `robot-docs.plant_transfer`
    documents the schema; `tests/plant/raw_transfer.toml` is a constructed two-lot example with an
    independent covariance oracle. Actual-binary checks live in
    `crates/xtask/testdata/plant_transfer_contract.rs`.
  - DESIGN (BD-149/175/177): `plant infer --input <worksheet.toml>` extends the shared graph worksheet
    parser under the distinct `fmine.plant-unmeasured.v1` schema. `[[unmeasured]] stream` rows explicitly
    name complete stream observations to infer; all unit stocktakes remain measured. The covariance
    contains only genuine observed coordinates. The command calls the existing partial reconciliation
    owner and refuses non-identifiable cycles or splits, mixed observed/unmeasured declarations and
    undeclared missing data. The output distinguishes measured and inferred coordinate orders, retains
    full joint and boundary covariance, and reports null observed totals for boundary roles containing
    unmeasured streams. `no_redundancy` supplies no gross-error statistic or successful test verdict.
    Rejected candidates retain source observations, model and available diagnostics without an admitted
    Claim. Inputs remain Assumed, Internal and uncalibrated. `robot-docs.plant_inference` documents the
    schema; `tests/plant/flowsheet_infer.toml` is a constructed runnable example. Actual-binary checks
    live in `crates/xtask/testdata/plant_inference_contract.rs`.
  - DESIGN (bounded BD-154/177): `plant infer` also accepts `fmine.plant-unmeasured.v2` with
    `[[unmeasured_stocktake]] unit,kind` rows naming an opening or closing inventory. One endpoint
    per unit may be inferred jointly with identifiable streams through the existing partial GLS
    owner; both endpoints unknown or an unresolved discharge/inventory split refuse. Covariance
    contains genuine observations only. The v2 result retains full joint inventory covariance,
    typed endpoint coordinate names, null inferred source Claim IDs and null observed boundary
    totals where stocks are unknown. Missing undeclared stocks and impossible compositions refuse.
    V1 remains streams-only; `plant flowsheet` still requires complete observations. The synthetic
    `tests/plant/inventory_infer.toml` and `inventory_infer_transfer.toml` demonstrate endpoint
    inference and shared-transfer covariance. Actual-binary checks live in
    `crates/xtask/tests/plant_inventory_inference.rs`. No temporal state smoothing or calibrated
    inventory accuracy is supplied.
  - DESIGN (BD-149/175/177): `plant flowsheet --input <worksheet.toml>` reads a byte-bound
    `fmine.plant-flowsheet.v1` worksheet and invokes the joint flowsheet reconciliation owner.
    The worksheet declares units, directed streams, total elemental measurands, explicit dry-matter/H2O/
    elemental kg coordinates for every stream and both stocks per unit, one kg tolerance per channel,
    all unordered covariance pairs including zeros, and a named unbiased-Gaussian error policy.
    Stream coordinates cover the reporting interval; stocks are endpoint instants. Internal transfers
    are measured once and shared by their two endpoints. Unknown fields, missing observations or channels,
    omitted covariance entries, invalid topology, unsupported physical support and invalid policy refuse.
    The JSON result retains graph/source Claims, original exact values and tokens, canonical matrix order,
    the full model covariance, fitted quantities and full covariance, unit and whole-boundary residuals,
    chi-square, degrees of freedom and a receipt digest. Rejected candidates preserve their diagnostics
    and expose no admitted Claim. The bounded model admits at most 128 coordinates and 64 independent
    unit/channel equations. Sources remain Assumed, Internal and uncalibrated; the command infers no
    missing-stream values, assay uncertainty, sensor bias, recovery or P754 qualification.
    `robot-docs` exposes the strict schema as `plant_flowsheet`; the synthetic worksheet is
    `tests/plant/flowsheet_reconcile.toml` and real-binary tests live in
    `crates/xtask/testdata/plant_network_contract.rs`.
  - DESIGN (BD-177/336): `plant project --input <worksheet.toml>` binds the actual bytes of a bounded
    `fmine.plant-material.v1` declaration, then calls the pure `fmine-plant::measurements::worksheet`
    adapter over `measurements::project_material`. The owner verifies the supplied bytes and source SHA
    before parsing; the CLI owns bounded file IO and the command envelope. Existing source Claim
    locators, exact results, refusal details and JSON schemas remain unchanged.
    Explicit kg/metric-tonne masses, wet-basis moisture and fraction/percent/g-per-tonne assays become
    exact extensive kg. The worksheet must declare total-element assays over all non-water dry matter
    and common whole-material support. Original tokens, declared units, source locators, Claims and
    computed quantities remain available in the JSON result. No uncertainty propagation or reconciliation
    is inferred. Conflicting mass routes, missing water, unsupported assay bases/units and physical-domain
    violations refuse, with no admitted projection Claim. Inputs remain Assumed, Internal and uncalibrated.
    FACT: `crates/xtask/testdata/plant_projection_contract.rs` checks the actual binary against independent
    dry/wet material examples, equivalent declared units, source-byte mutations and the refusal matrix.
  - DESIGN (BD-177): `plant balance --input <worksheet.toml>` and
    `plant reconcile --input <worksheet.toml>` read bounded, SHA-256-bound declared worksheets through
    `worksheet_input`, then use the existing `fmine-plant` accounting/reconciliation owners. Five original
    elemental-kg roles and a completeness declaration remain Assumed, Internal and uncalibrated. Stocktakes
    must be endpoint instants and flows must cover the exact full reporting interval; wet tonnes, grades,
    ownership shares and unit inference are not admitted by this schema. `balance` requires exact closure
    and refuses error-model fields instead of ignoring them. `reconcile` requires all fifteen unordered
    covariance pairs (including explicit zero cross terms), an unbiased-Gaussian declaration, a named model
    basis and caller-supplied rejection/closure limits. Full observed and fitted vectors, posterior covariance,
    normalized adjustments, exact original residual and global statistic are returned. Gross-error or physical
    rejection keeps these diagnostics and every original observation, returns a nonzero exit code and exposes
    `admitted_claim: null`. No fitted numbers are converted to an exact closed receipt. The command appends no
    authority ledger and establishes no empirical calibration, recovery estimate or P754 compliance.
    FACT (constructed known answers in `crates/xtask/testdata/plant_inventory_contract.rs`): the exact example
    closes 10 + 100 = 72 + 8 + 30 kg; the measured example with closing stock 31 kg and variances
    [1,4,1,1,9] kg² fits [10.0625,100.25,71.9375,7.9375,30.4375] kg with chi-square 0.0625.
    Changing closing stock to 50 kg yields chi-square 25 and refusal against the illustrative limit 9.
    Byte mutation, time support, missing roles/covariances, unsupported units, duplicates and nonfinite inputs
    have real-executable regressions. `robot-docs` includes the strict input schema and example paths.
  - `metrics geo --input <worksheet.toml>` (BD-062, GB-27): reads a regular UTF-8 file bounded to 1 MiB,
    hashes the actual bytes and evaluates `fmine-metrics::definitions::geo::worksheet`. Schema
    `fmine.geo-worksheet.v1` requires explicit physical scope, included metals and reference deck/version;
    unknown, duplicate or missing fields refuse. Two to sixty-four named/versioned decks compare the
    same quantities, with gold/silver in oz, copper in lb and positive prices in matching major currency
    units per metal unit. Every included metal needs its price in every deck; no mass, ownership or FX
    conversion is implicit. JSON/Markdown retain exact contributions, totals and signed reference
    differences, complete input/output Claims, source hashes, field locators and a deterministic digest.
    Worksheet Claims remain Assumed, Internal and uncalibrated; omitted metals are outside the declared
    population. Differences describe price-ratio effects on unchanged physical production and supply no
    source audit, reserve classification or disclosure authority. The invented example at
    `crates/xtask/testdata/production_geo.toml` yields 3,860,000 and 3,640,000 GEO oz, a −220,000 oz difference.
    DESIGN (BD-062): the alternate mode `metrics geo --issuer <key> --document <registered.pdf>
    --series <key> --period YYYYFY|YYYYHn|YYYYQn --as-of YYYY-MM-DD` authenticates the explicitly
    selected financial filing's bytes and requires complete reader agreement before calling the
    same exact engine through `definitions::geo::source`. The evidence cut excludes later filings;
    period selection retains every reader at each selected locator, including a disagreeing reader.
    One declared metal population is compared under two named/versioned price decks. Exact oz/koz/Moz
    and lb/klb/Mlb scales retain the original tokens, precision and units; no tonne, currency or
    ownership conversion is inferred. The `fmine.production-geo.filing.v1` payload includes explicit
    selection metadata and the source report, whose digest binds every reading, reader and definition
    citation. JSON and Markdown retain the exact contributions and price-basis difference. Invented
    filing examples remain labelled synthetic, Assumed and Internal; actual filing values remain
    issuer assertions. This mode preserves worksheet output and does not complete authentic issuer
    coverage, independent population completeness or the wider M0 gate.
    Optional filing-only `--rounding closed-half-step` explicitly selects closed nearest-half-step
    operand boxes. The v2 payload retains the complete v1 point report and adds exact total and signed
    difference enclosures, original/admitted operand boxes and a separate digest. Production quantities
    and each deck's gold denominator remain shared throughout the calculation; the reference difference
    is exactly zero. Nonnegative production is an explicit domain intersection; unusable prices or
    arithmetic overflow refuse. These conditional enclosures are not confidence intervals or an inferred
    issuer rounding convention. Omitting the option preserves the v1 output.
  - DESIGN (bd-l66s). `plan refractory` compares optional worksheet cash flows on the same ordered
    realizations used to select the plan. Separate realizations with semicolons and periods with commas.
    Each row must cover the same nonempty period horizon. Set `reconciliation_calibrated = "false"`.
    The worksheet cannot establish calibration. A positive in-sample interval is descriptive only.
  - `plan pit --upit <file.upit> --prec <file.prec> [--decimals N] [--round] [--list-blocks] [--candidate <file>]`
    (bd-ip99, bd-nq06, BD-250):
    reads both files as regular UTF-8 files bounded to 1 GiB each and binds their SHA-256 hashes.
    `fmine-optimize::pitflow::minelib` scales values at `--decimals` places (default 6, at most 9). Extra
    non-zero places refuse unless `--round`, which rounds half away from zero, counts the values rounded and
    reports `value_bound` (count × ½ unit). `pitflow::solve` finds the pit; `pitflow::verify` checks its
    certificate again here, and a different value refuses `FMINE-REF-207`. Malformed pairs refuse
    `FMINE-REF-506`. Payload `fmine.plan-pit.v1`: exact decimal value, block, arc and pit counts, solver
    counters and, with `--list-blocks`, the in-pit ids. Values and arcs are taken as given: no price, cost,
    recovery or slope is derived, and the pit is not a reserve, schedule or mine plan.
    `crates/xtask/tests/plan_pit.rs` checks the value against brute force over all closed sets on forty
    generated pairs.
    `--candidate <file>` (plan §15.4 `UntrustedCandidate`) reads an external pit as whitespace-separated block
    ids (`%` comments; 1 GiB bound, SHA-256 bound) and adds `candidate`: its size, exact value, count of unmet
    requirements with up to ten `[block, required]` witnesses, `gap_to_optimum` against the certified value
    (null when not closed), and `verdict` `not_closed`, `optimal` or `suboptimal`. A closed candidate worth more
    than the certified optimum refuses `FMINE-REF-207`; a bad, out-of-range or repeated id refuses
    `FMINE-REF-506`. Any value or bound the candidate claims is ignored. The test compares every verdict, value,
    gap and witness list with brute force on 120 candidates (each pair's brute-force optimum, a random closed
    set and a random set).
    The alternate `--omf <file.omf> --block-model <name> --value-attribute <name> --per-unit N
    --slope-rise N --slope-run N --slope-levels N --round [--list-blocks]` path (bd-joiv, BD-194/250)
    reads a regular binary file bounded to 1 GiB and binds its exact SHA-256. It passes the explicitly
    selected regular parent-block model, numeric Primitives attribute and uniform finite-depth slope
    cone through `fmine-io::omf::pit::PitModel`; the existing solver verifies its final flow certificate.
    Scale, slope and selectors are mandatory, and mixed MineLib-only flags refuse. Explicit `--round`
    accepts binary64 scaling followed by nearest-integer rounding, halves away from zero. Payload
    `fmine.plan-pit.omf.v1` retains coordinate context, declarations, exact scaled value and ratio,
    block/arc counts, solver counters and certificate status. Listed IDs are converted back to OMF order
    (U fastest, V, W bottom-up). The certificate covers the integer model only; the raw-attribute
    optimality bound is null. Ambiguous names, null values, nonregular grids and tilted W refuse.
    Sector/domain slope tables and OMF candidate pits remain unsupported. Twenty-four small
    synthetic OMF fixtures are checked against independent geometric closure enumeration, alongside
    hand-worked cones, signed rounding, source perturbation, refusals and actual-binary execution in
    `crates/xtask/tests/plan_pit_omf.rs`.
    DESIGN (bd-wvgl): either form accepts `--certificate-currency CODE --certificate-horizon
    strategic|tactical|short_term` together. The producer independently checks the witness retained
    by the source-bound IO adapter and emits `payload.plan_certificate` with `FMT-PCERT-1` hex bytes
    and a canonical digest. The exact closure objective uses the report's value scale and the caller's
    declared currency. Inputs use workspace-relative locators for offline file verification. The optional
    MineLib candidate is bound for comparison provenance. Calibration is uncalibrated, with no SAA or VSS.
    DESIGN (bd-b8nq): both OMF certificate paths check any three-letter ASCII value-unit label against
    the requested currency, ignoring case and surrounding whitespace. A conflict refuses FMINE-REF-105.
    DESIGN: `plan schedule --omf <file.omf> --spec <schedule.json> [--list-schedule]` uses
    `fmine-io::omf::scheduling` for strict source-bound declarations, TopoSort/local search, imported
    candidate-period checks and an integer Lagrangian bound replay. The CLI only reads bounded regular
    files and renders the owner report. Payload `fmine.plan-schedule.omf.v1` retains both hashes,
    declared scales and slopes, exact integer discount factors, candidate findings, selected feasibility,
    resource use, bound prices and gap on that same objective. Listed periods use original OMF order.
    MineLib-only flags refuse. Uniform slope, single-destination, upper-limit and uncalibrated-input
    limits remain explicit. `omf::pit_report` also owns existing ultimate-pit composition and rendering.
    DESIGN (bd-zgqi): the shared certificate currency and horizon opt in to `FMT-PCERT-1` for
    OMF scheduling, including imported LP guidance. It binds exact OMF, declaration and LP value-file
    bytes with relative locators and carries the full-model integer bound from the report. An
    MPS-only export refuses certificate flags because it produces no selected schedule.
    DESIGN (plan §15.4, bd-06kg): `plan schedule --omf --export-lp` emits deterministic MPS text
    and its SHA-256 before scheduling; header comments bind the complete OMF/spec byte digests.
    Import requires `--lp-sha256` and at least one of `--lp-primal` or `--lp-dual`, using complete
    finite `C0...`/`R0...` name-value files. Bounded snapshots and their hashes are retained. Primal
    shares in [0,1] guide six checked starts and replace the exact incumbent only on strict improvement.
    Row multipliers are locally certified against the reconstructed stored-binary64 relaxation. That
    raw bound remains in scaled value units with `value_per_unit` explicit; it never replaces or
    tightens the integer-factor Lagrangian certificate or gap. Dual-only imports, including zero-row
    empty/comment files, are supported; absent finite bounds remain explicit. Source changes,
    malformed names and unsupported combinations refuse. Sparse dimensions and conservative serialized
    text are bounded before LP allocation, each value file/MPS is limited to 64 MiB, and no external
    solver is launched. Omission preserves the prior schedule payload. `omf_schedule_cli` tests use
    pinned HiGHS output, exact improving schedules, signed blend helpers, source/malformed controls
    and actual-binary parity.
    DESIGN: `plan shells --omf <file.omf> --spec <shells.json> [--list-blocks]` exposes
    `fmine-io::omf::shells_report` through the same bounded-reader adapter. Exact ascending factors,
    explicit integer scaling and uniform slopes, and matching nonempty revenue/cost units are required.
    Payload `fmine.plan-shells.omf.v1` binds both files and reports each certified scaled objective,
    nested block counts and additions; optional `first_shell` retains original OMF block order.
    No factor sorting, unit conversion, raw-float optimality or designed-pushback claim is inferred.
    The actual-binary Python Fraction oracle independently enumerates closed sets and nesting,
    including signed costs, ties, unreduced and neighboring i64 factors, and refusal boundaries.
    DESIGN: `plan design --omf <file.omf> --spec <design.json> [--list-blocks]` uses
    `fmine-io::omf::design_report` to compare an admitted closed design surface with the certified
    integer ultimate-pit shell. The strict declaration names value and optional material attributes,
    their integer scales, depth and uniform shell slopes. Payload `fmine.plan-design.omf.v1` retains
    both source hashes and exact shell/design/left/added/loss intervals, with optional original-order
    shell flags and sub-cell bounds. Geometric work is bounded before mesh construction. Neither
    design slope feasibility nor raw-float optimality is claimed; the report preserves signed losses
    and volcert's winding/sub-cell limitations. Common bounded regular-file reading now belongs to
    `fmine_io::source`; CLI envelopes and established input refusal text remain unchanged.
    MineLib UPIT report composition now lives in `fmine-io::minelib_report`; the CLI retains bounded
    file reads and envelopes while its existing payload and candidate semantics stay unchanged.
  - `metrics cost --input <worksheet.toml> --definition <registered-id> [--fit-driver <history.toml> ...]`
    (BD-061): reads the actual
    worksheet and workspace metric-registry bytes from regular UTF-8 files bounded to 4 MiB, binds their
    SHA-256 hashes, and evaluates `fmine-metrics::definitions::worksheet`. The explicit registered AISC/AIC
    rule determines each line's inclusion, exclusion or credit, including inherited rules. JSON schema
    `fmine.cost-worksheet.v1` retains exact numerator, sold ounces, USD/oz result, complete canonical Claim
    receipts, source metadata and definition successor; Markdown renders the same calculation. Imported
    values, cost classifications and completeness stay Assumed, Internal and uncalibrated. The adapter
    creates no ledger anchor or issuance certificate. The supplied `tests/costs/declared_aisc.toml` is an
    invented worksheet, not an issuer filing or independently verified complete cost population.
    Optional `[[driver_cost]]` rows supply a named physical driver, unit, exact quantity and USD rate, plus
    an optional fixed USD amount. The metrics kernel computes and validates those costs under the same
    selected definition; JSON and Markdown retain the operands and source locators. The runnable example
    `tests/costs/planned_drivers.toml` gives USD 10.0001/oz from invented assumptions, with no fitted rates.
    Repeatable `--fit-driver` admits up to 64 distinct fitted cost pools through the same definition owner;
    each history is bounded to 1 MiB and retains its source Claim population, exact OLS fit, prediction,
    monetary rounding boundary and conditional variances. Duplicate paths or pools, overlaps with direct
    or declared-driver rows, excluded fitted pools and mismatched scopes refuse the complete command.
    A single card retains the existing `fitted_driver` JSON shape; multiple cards use `fitted_drivers` in
    canonical item order with `joint_uncertainty.status = "not_estimated"`. Cross-pool error dependence
    is undeclared, so variances are not summed and no independent-errors or calibrated-forecast claim is
    made. The example combines `tests/costs/fitted_multi_costs.toml`, `fitted_driver.toml` and
    `fitted_labour_driver.toml` into exactly USD 855 over 100 sold ounces (171/20 USD/oz).
  - `html claims --issuer <registered> --definitions <mapping.toml> [--as-of YYYY-MM-DD]` (BD-057/BD-059):
    delegates to `fmine-public::html::run` to load registered HTML bytes and strict, value-free label mappings.
    The `fmine.html_claims.v1` payload returns full canonical Claim bodies and their semantic keys, exact
    decimal tokens/steps, value and label citations with original byte ranges and merged origins, mapping
    and registry hashes, selected source metadata and a separate Claims digest. Markdown renders the same
    values and evidence. The input mapping schema is `fmine.html-claims.v1`; it requires `id`, `file`,
    1-based `table`, A1 `cell` and the five `*_cell` / `*_label` pairs for subject, period, metric, unit and
    ownership. Unsupported semantic labels, missing or changed source bytes, duplicate numeric origins and
    duplicate semantic keys refuse. The optional inclusive publication cut is applied before any HTML
    source read; later mapped sources remain in `excluded_sources`, without fallback. No identity-ledger
    anchor, certificate, calibrated measurement or publication-timestamp authentication is created. HTML
    output is not gate-eligible, uses separate `html:` metric keys, and currently has synthetic test coverage
    rather than a registered live HTML corpus. Existing standalone Claim lookup selectors are unchanged;
    these Claim bodies and source interpretations are available directly in this command's receipt.
  - `decide card <model-file>`: a conditional monetary comparison on declared finite scenarios (BD-225).
    The adapter reads at most 4 MiB of UTF-8 from a regular file, hashes the actual bytes, and delegates parsing
    and exact evaluation to `fmine-decide::card`. The model supplies all weights, actions, payoffs and UU terms;
    every imported Claim remains Assumed and internal. JSON includes the source path/hash, complete core card,
    exact rankings, risk and regret. Optional information options add exact preposterior EVSI, EVPI, net value
    after declared test and delay costs, and every signal's posterior action ties (BD-227). Each option needs
    a complete state-by-signal likelihood matrix. Impossible signals remain explicit; no joint signal model
    or multi-test policy is inferred. All option evidence contributes to the card, including losing options.
    Exact enumeration reports Monte Carlo error as not applicable and supplies no Monte Carlo gate result.
    Markdown renders the same result and evidence. No issuance certificate,
    historical cut, calibration verdict, operational feasibility or execution authority is manufactured.
  - `decide program <model-file>` (BD-229): constructs all subsets of at most eight declared candidates
    on at most 256 shared states through `fmine-capital`. The bounded local model supplies exact USD costs,
    complete additive net delta-NAV payoffs, budget, prerequisites, exclusion groups, an exact tail mass
    and an optional signed-loss CVaR ceiling. Costs constrain spending without being subtracted again from
    net payoffs. Every bundle and rejection remains visible; risk is computed from the joint scenario sums.
    JSON and Markdown report exact co-winners, budget slack and the expected-value cost of the risk limit,
    with complete source-bound Claims and explicit reference-class adjustment bases. These conditional
    comparisons supply no entity waterfalls, empirical selection frequencies or execution authority.
    Optional equity mode requires `payoff_convention = "additive_equity_nav_with_share_changes"`, one
    `equity_basis` (entity, share class, positive initial share units and actual shares per unit), complete
    `baseline_equity_nav` state rows and complete `candidate_share_change` candidate/state rows. It values
    each whole bundle as ending equity NAV per actual share minus baseline NAV per actual share in that
    same state. Buybacks declare negative total-NAV and share changes; issuance declares net proceeds and
    new shares. Already-computed standalone accretion must not be reused as a total-NAV change. Shares,
    scale and the optional signed `max_tail_loss_per_share` use exact quoted `n/d` strings. The old USD
    `max_tail_loss` is forbidden in equity mode. Co-winners and risk use exact USD/share statistics;
    total-USD NAV statistics and cash constraints remain separate. Nonpositive ending shares reject the
    bundle with explicit undefined ratios. JSON and Markdown retain every bundle's state-level equity
    ledger, input Claim and source binding. `tests/capital/equity.toml` combines this mode with dated cash
    constraints: issuance plus project wins at 1/2 USD per share while the project alone breaches its floor.
    An optional complete funding Claim adds a declared cash window/basis, minimum cash, every state's
    available cash and every candidate-by-state cash requirement. Each subset retains exact cash used,
    remaining cash and slack, including rejected subsets. Any state shortfall excludes a subset before
    risk ranking. If even hold-cash breaches the floor, the report explicitly has no structurally feasible
    program. Cash requirements constrain financing without changing declared net NAV. This tests the
    declared cash window only; it does not establish every intra-period balance or a staged schedule.
    Alternatively, `funding_schedule` declares contiguous dated periods, state-specific opening cash and
    complete signed baseline and candidate cash flows, with positive receipts and negative expenditures.
    Each period carries its balance forward and checks its closing floor; the first floor also applies at
    initial opening. Every scenario/checkpoint shortfall remains visible, even after later recovery.
    Financing may leave a nonempty feasible set while hold is rejected; exact returns, risk and regret use
    the actual feasible alternatives. The report renders every bundle's cash timeline. At most 16 periods
    and 65,536 total checkpoints across all subsets are admitted; aggregate and scheduled funding cannot
    be combined. Both modes bind the complete source Claims without charging cash flows to net NAV again.
    Cash timing inside a declared period remains outside this comparison.
    Optional `recourse` declares a paid initial information candidate, observation date and information
    basis, with complete `candidate_stage` and `state_observation` mappings. `model::evaluate` dispatches
    to static or two-stage evaluation while preserving original source bytes; the old static parser
    refuses staged tables. Two-stage JSON uses mode `declared_two_stage_capital_comparison` and program
    schema `fmine.capital-recourse.v1`. It retains every policy's initial commitments, continuations and
    realized paths, full cash/equity ledgers and all rejections, together with the complete static report.
    A continuation depends only on its declared observation after the gate is bought; otherwise it is
    common to all states. Initial effects and sunk costs persist. All path constraints and unconditional
    global risk apply to the active USD or USD/share objective. Net adaptive value is reported separately,
    with explicit unavailable comparisons when either population has no eligible winner.
    At most four observations, 256 policies and 65,536 combined static/policy checkpoints are admitted.
    `tests/capital/recourse.toml` chooses study followed by issuance and construction only in Good,
    abandoning in Bad, at exactly 19/120 USD/share expected improvement and USD 120 total expected NAV change.
    Optional `kpi_constraint`, `kpi_baseline` and `kpi_increment` tables compare declared gold/copper AISC,
    ROCE and GEO limits over the original static population (plan §23.6). Every metric names its `reporting_period`,
    additive numerator/denominator basis, upper or lower threshold and aggregation rule, with complete
    baseline/state and candidate/state pairs as exact quoted `n/d`. Ratios use whole-bundle totals;
    `ratio_of_expected_totals` divides weighted totals, while `every_state` tests the worst state for the
    declared direction. Equality passes; an undefined denominator never supplies a ratio. Original cash,
    share-count, structural and risk failures remain binding. The `declared_kpi_capital_comparison` mode
    uses program schema `fmine.capital-kpi.v1`, retains the original static report and all KPI ledgers,
    and shows constrained co-winners and exact economic opportunity cost in USD or USD/share. Each
    threshold frontier holds all other KPI limits fixed; these discrete changes are not continuous dual
    prices. `tests/capital/kpi_constraints.toml` independently gives growth value 100, efficient value 80,
    a 20 USD opportunity cost at the 3/2 AISC cap and growth admissible at a relaxed cap of 2. Combining
    this initial KPI slice with recourse, scenario-weight robustness or selection stability refuses.
    Definitions remain supplied assumptions: no issuer reconciliation, calibration, safety pricing,
    automatic pay-rule adjustment or execution authority is inferred.
  - `lint <draft> --issuer <issuer> --html-definitions <mapping.toml> [--discover] [--as-of YYYY-MM-DD]`
    (BD-059/BD-345): checks only the mapped, registered HTML Claims through the existing exact equality
    kernel. The receipt retains full value, label, mapping and registry evidence. A separate source-publication
    assessment reports the registered dates; it does not establish historical availability of the current
    mapping. Future source bytes are excluded before reads. A filed gold TCC row explicitly labelled
    with a by-product or co-product basis can verify that same basis. Unqualified cost rows leave it unchecked. This source selector is exclusive with
    `--synthetic` and `--through`; ordinary workbook lint remains available through its existing selector.
    A separate `fmine.html_period_arithmetic.v1` receipt derives H1−Q1, 9M−H1 and FY−9M quarters and
    complete Q1-based H1/9M/FY sums for explicit gold/copper production and gold sales. Exact printed
    half-step bounds propagate through the existing quarter and public-derivation kernels; source Claims,
    dates, label/mapping/registry anchors and typed intermediate/result Claims remain inspectable.
    Every required period must have one admitted assertion on the same site, unit and ownership basis.
    Competing vintages remain ambiguous; missing, status-marked or placeholder operands never become zero.
    Direct assertions and explicit citations retain their equality verdicts. No rate subtraction, unit or
    ownership conversion, historical mapping proof or issuer disclosure is inferred. The receipt binds
    the draft digest, complete selected Claim population and arithmetic findings. Independent exact
    source/CLI cases extend `xtask/tests/html_lint.rs` and its Python Fraction oracle.
    DESIGN (BD-059/BD-345): the same receipt conditionally reconstructs quarterly gold AISC, basis-qualified TCC and CoS and
    copper AISC/C1/CoS from `(R_cumulative*Q_cumulative - R_prior*Q_prior)/(Q_cumulative-Q_prior)`.
    Gold rates require sold koz; copper rates require explicitly printed sold Mlb, without inferring
    production denominators or tonne/pound conversions. All four rate/sales Claims must be unique,
    share one filing and printed ownership basis, and
    cover H1/Q1, 9M/H1 or FY/9M. The whole incremental-sales enclosure must be positive. Exact
    vertex bounds preserve the repeated sales variables and signed rates. Same-definition/sold-denominator
    assumptions accompany every result; credit treatment, accounting equivalence, issuer disclosure and
    calibration remain unestablished. Missing or competing inputs retain source evidence without a result.
    A cumulative H1, 9M or FY rate uses all quarterly rates and their matching sales in the filing.
    The receipt gives the exact range of `sum(rate × sales) / sum(sales)`, identifies the quarter
    assigned to each parent Claim and compares the enclosure with the draft's printed precision.
    With `--quarterly-releases`, an operand is eligible when the document's registered release equals
    its printed quarter and its publication date falls on or after quarter end. A quarter's rate and
    sales must share a file digest. Competing eligible readings give an ambiguous verdict. Later
    comparatives remain visible with their exclusion reason. The result binds the cross-release
    cost-definition assumption. Earliest publication and amendment status are unverified.
  - `assure public --issuer <issuer> [--through YYYYQn]`: the gate-eligible run over the filings in
    `registries/sources/<issuer>.toml`, optionally only those at or before a quarter;
  - DESIGN (bd-kr93.2). `assure public --synthetic` reads the original Q1 controls plus
    2030Q2 and 2031Q2 workbooks. The JSON waterfall includes one factor decomposition, one
    signed additive fallback and two refusals. Claim inspection, tables and the Markdown review
    use the same synthetic data. No synthetic run is gate-eligible.
  - either assurance selector with `--format markdown`: a human-readable report from the same typed
    assurance result (BD-072), retaining all selected Claim vintages and exact printed tokens, all five
    identity states, visible evidence-challenge packets, consistency findings and source hashes.
    Hidden/template scope has its own appendix. PDF, recovery and optional published-cutoff results
    retain their separate evidence boundaries and do not enlarge the identity-ledger certificate.
    Packet-integrity failures refuse the report rather than presenting an unsupported challenge.
    JSON payloads, source state roots and Claim identities remain unchanged by presentation;
  - `assure replay <saved.json> (--issuer <issuer> [--through YYYYQn] | --synthetic)` opens a complete
    successful JSON envelope of at most 256 MiB and reruns the explicitly selected assurance path.
    Every field must match, with exact numeric tokens and array order. Object member order and
    whitespace may differ. The receipt binds the submitted and replayed SHA-256 digests and the
    replayed anchor and certificate. A mismatch returns FMINE-REF-505 with its first JSON path.
    Replay recomputes historical issuer-consistency, hidden-scope, one-cell, rounding, group, workbook
    census and visible-ledger count projections in the combinations emitted by prior versions.
    With explicit `--synthetic`, the former anchor `anc_47273a1403976978879c1757896d225d`
    selects the frozen single-quarter inputs for both assurance and challenge replay.
    It grants no match by itself. Replay reconstructs the entire envelope from built-in workbooks.
    Source refusals pass through. Replay gives reproducibility against current inputs and code.
    DESIGN (bd-3sbi). Only a full match emits `section_support`. Its paths refer to the submitted
    envelope bound by `submitted_sha256`. Workbook and hidden identity counts retain their original
    citations. The review points to unresolved identities, absent company quotations, reserve series
    and individual reference, source and declared-table cut-offs. An input lane cannot grant an
    independent verdict. `gate_verdict` remains null. A changed verdict is a replay mismatch.
  - DESIGN (bd-j4h4). `assure replay <saved.json> --challenges` requires the same explicit
    `--issuer` and optional `--through`, or `--synthetic`, used by `assure challenges`. The full
    envelope must match, including rate verdicts, packet order, review fields and source locators.
    A match returns the packet set digest and keeps external use disabled. Table and HTML
    appendices belong to public reports only. A numeric citation check alone cannot verify the
    packet's nonnumeric decisions.
    DESIGN (bd-qb0n). An explicit quarter is recorded in the challenge envelope's `payload.through`
    and Markdown. Unbounded exports omit the field. The packet digest covers the array, so two cuts
    can share that digest and still fail full replay. An older export without a cutoff cannot verify
    a bounded run. DESIGN (bd-p9bi). The shared parser rejects repeated evidence selectors on
    assurance, challenge, report, table, guidance, recovery, track-record, forecast assessment,
    claim and lint commands. A site or file value cannot consume a following flag. Independent
    cuts such as a track-record cohort date and workbook quarter may still be combined.
    DESIGN (bd-koef). Add `--packets md|json` to `assure replay <saved.json> --challenges` to
    check the existing `target/packets` directory after the saved challenge envelope matches.
    The exact filenames and all bytes must match the regenerated drafts, including whitespace.
    Only a successful check sets `verified_packet_files` to the requested format. A different set
    or linked path refuses (505), as does a changed file. Missing or unreadable directories
    refuse (506). Replay never creates directories or writes files.
  - `check citations <citations.json> [--issuer <issuer>] [--ndjson]` audits a complete assurance envelope,
    a streaming newline-delimited JSON record sequence (`--ndjson`, schema `fmine.citation-check.ndjson.v1`,
    16 MiB per line, unbounded stream length; `NB-4`, `bd-8vsj`), or a
    selected citation object of at most 128 MiB. Source mode uses the named registry and verifies
    workbook bytes, visible cell values and four `m0-ledger/1` equations. Findings retain their
    exact JSON paths on `FMINE-REF-508`. Issuer-consistency excerpts retain their `sources`,
    `instances` and `mine_stats_ledger.records` populations. `assure replay` checks reproducibility.
  - DESIGN (BD-349.S3). `assure public` with `--synthetic` or `--issuer <issuer> [--through YYYYQn]`
    accepts `--packets md|json` for internal review. After both citation checks pass, each visible packet
    goes to `target/packets/<id>.<format>` under the selected workspace. Standard output stays identical.
    Use a new directory or rerun with the identical file set. A different set, changed bytes or a
    linked destination refuses (507). A write failure (506) may leave an incomplete set. Preserve it
    and retry in a fresh workspace. Packet drafts confer no authorization and cannot accompany
    `--output`, table or HTML appendix selection.
    DESIGN (BD-357.S2, bd-j2a1). A salted or invalid workspace review marker refuses
    public assurance and summary reports, `check tables`, challenge exports, replay, issuance, reissue and
    artifact reuse (301), including explicit synthetic runs. Historical inspection and
    withdrawal remain available. This check covers the selected workspace.
  - either assurance selector with `--output <new-path>` and the host-clock issuance options below: save and
    register the exact report artifact, returning a separate issuance receipt;
  - `assure issue`: owner-authorized issuance of a freshly verified public or explicitly synthetic assurance
    report to a new local file, binding exact JSON bytes, canonical Claims, ledger anchor, source manifest,
    build-time revision, executable digest, generic recipient role and purpose (BD-347);
  - `reliance init|check|withdraw|supersede|refresh`: create, inspect and append local reliance events with
    explicit owner key, expected head and bounded time where the operation changes the journal;
  - `reliance export`: retrieve an existing artifact only after a pinned current-use check, keeping the
    journal lock through the exact-byte write. It does not create a new recipient record;
  - `recall [--revision <revision>] [--claim <id>]`: list known affected copies and generic recipient roles.
    Supplying both returns the union in journal order, once per issuance. The same read and optional head pin
    apply to both selectors. `reliance recall` uses `--code-revision` for the revision selector. Recall emits
    read-only metadata and the union selector when both are supplied.
  - `assure challenges --issuer <issuer> [--through YYYYQn]` or `--synthetic`: content-addressed internal-review
    packets from visible assurance exceptions, with JSON or readable `--format markdown` output (BD-349);
  - `report public --issuer <issuer> [--through YYYYQn]` or `--synthetic`: renders and digest-verifies an M0
    public-lane Markdown report via `fmine-report` (`FD-FMD-00` plain-Markdown fallback) with verified workbook
    anchors, `M0AS` state-root certificate, checked summary `Claim`s, `NO_CLAIM_BANNER`, and all four `INV-002`
    flags `false` (`BD-072`, `BD-123`, `BD-124`);
  - `reserves rollforward --worksheet <path>`: evaluates a declarative strict-TOML Hallmark reserve/resource
    roll-forward worksheet (`fmine.reserves-rollforward.v1`) via `fmine-reserves`, enforcing `G-HALL-3` human
    `CompetentPersonAct` coverage (`FMINE-REF-304`), exact zero-plug `ExactRatio` conservation (`FMINE-REF-101`),
    optional `1..=4`-factor order-independent Shapley attribution (`PO-HALL-2`), and net/gross reserve-replacement
    ratios with `reserve_disclosure_claim = false` (`INV-002`, `BD-222`);
  - `reserves render --worksheet <path> [--price-as-of YYYY-MM-DD]` renders a strict-TOML resource/reserve table draft
    (`fmine.reserves-render.v1`) via `fmine-reserves` (`PO-HALL-1`), summing unrounded multi-metal rows first before
    display rounding, enforcing `G-HALL-1`..`G-HALL-5` (`DRAFT_STANDARD_BANNER`, `FMINE-REF-304`, `FMINE-REF-109`
    S-K 1300 cut-off, `FMINE-REF-301` public-lane MNPI/sensitivity wall) and `reserve_disclosure_claim = false`
    (`INV-002`, `BD-293`).
    DESIGN (bd-m23m). For the [internal example](../../tests/decisions/reserve_price_change.toml), compare
    `--price-as-of 2026-03-09` with the declared 2026-03-10 review. The revised gold price holds four
    gold-silver inputs for review. The copper inputs, worksheet SHA-256 and table digest stay fixed.
    The option selects only the price review. It cannot change the statement, extend the review window,
    authorize a reserve or set the cut for `reserves rollforward`.
  - `guidance completion --issuer <issuer> --site <site> --through YYYYQn --as-of YYYY-MM-DD`
    with optional `--capacity-document <registered file>`, or `--synthetic`:
    cited remaining-production and AISC requirements plus joint historical-window comparisons under an explicit
    historical-sales scenario, in JSON or readable `--format markdown` (BD-342);
    gold displays koz and USD per sold oz; copper displays production kt, sales million lb and USD per sold lb,
    including correctly labelled original-quarter witnesses. Source-declared copper sales in kt retain their
    exact conversion and source ancestry. Copper technical capacity accepts explicitly declared copper
    dry-feed, dry-mass grade and recovery inputs, with kt ceilings and fraction-valued required grades.
    Selected gold factors refuse in copper calculations, and missing technical evidence stays T3;
  - `track-record --issuer <issuer> [--site <site>] [--through YYYYQn | --as-of YYYY-MM-DD] [--price-subject <subject>]` or `--synthetic`: cited issuer
    guidance against first-published annual outcomes, with separate comparative assessments, retained missing
    members, exact descriptive scores and JSON or readable Markdown output (BD-341);
  - `track-record --issuer <issuer> --cohort-as-of YYYY-MM-DD [--site <site>] [--through YYYYQn]` or
    `track-record --synthetic --cohort-as-of YYYY-MM-DD`: separate cohorts for each guidance publication,
    retaining original-outcome denominators and separate later appearances. This mode is distinct from
    `--as-of`, which selects earliest registered guidance with first-published and latest-at-cut assessments.
    The two date selectors are mutually exclusive; only `--cohort-as-of` rejects `--price-subject`.
    Both select eligible workbooks before reading bytes. Missing or changed future files leave historical
    report bytes and digests unchanged; admitted files still require their registered size and hash;
  - `recovery gap --issuer <issuer> [--through YYYYQn]` or `--synthetic`, optionally with repeated
    `--price SCENARIO=USD_PER_LB`: two cited historical
    grade-normalised recovery comparisons for Lumwana, with exact points and input-rounding enclosures
    (bd-srqc). The bound filters workbook releases for a retrospective computation using current verified
    historical documents; it does not establish a historical information cutoff;
  - `lint <draft> --issuer <issuer> [--through YYYYQn] [--discover]` or `--synthetic [--discover]`: bounded
    equalities checked against one verified canonical Claim snapshot, with JSON or readable Markdown output.
    Discovery searches for uncited matches while preserving ambiguous candidate sets (BD-345);
  - `mirror --asset <ngm|pueblo-viejo|kibali> --period <YYYY|YYYYQn> --as-of YYYY-MM-DD [--metric production|sold]`
    reads the registered Mine Stats workbook and partner filing (bd-xzvb.1, bd-xzvb.3).
  - `mirror --asset <slug> --period <YYYY|YYYYQn|YYYYHn> --as-of YYYY-MM-DD
    --left-issuer <issuer> --left-document <file> --right-issuer <issuer> --right-document <file>
    [--metric production|sold|copper-production|copper-sold]` or `--synthetic`: exact gold/copper production
    or sales compatibility under
    independently cited ownership and a common dated perimeter; production is the default (BD-346);
  - `forecast assess --ledger <path> --cohort <name> --as-of YYYY-MM-DDTHH:MM:SSZ
    [--selector first-published|latest-as-of] [--provenance <path>]`: read-only ordered transcript replay and
    cohort assessment through `fmine-calib`; first-published is the default (BD-343). An optional provenance
    bundle checks all declared ancestors at each frozen forecast's registration cut (BD-344);
  - `forecast journal init|register|freeze|outcome|resolve|restate|assess|inspect|report|compare --journal <path>`: durable forecast admission,
    cohort freezing, append-only resolution and persisted assessment seals with runtime-assigned times (BD-047);
  - `forecast record score --record <directory> --as-of YYYY-MM-DDTHH:MM:SSZ --tsa-roots <pem>`:
    authenticated frozen-record assessment and common-population baseline comparison in JSON or Markdown (BD-076);
  - `forecast record check --record <directory>`: read-only preflight of prepared rules, manifest, complete
    forecast rows and declared source bytes before timestamping, with canonical digests in JSON or Markdown
    (BD-334). Optional `--replay-model <model> [--decimal-places 6]` uses the existing candidate builder at the
    manifest cutoff. It checks byte-identical CSV output and the complete matching source declarations, including
    publication and retrieval evidence, then returns the reproduced candidate receipt. External timestamp
    verification remains a separate step;
  - `reliance init|issue|reissue|check|reuse|withdraw|supersede|refresh|recall --journal <path>`: local issued-output
    status and exact artifact reuse, with capability-authorized mutations and generic recipient roles (BD-347);
  - `doctor`: per registered issuer, `sources_registered`, `sources_present`, `sources_verified` and one row
    per file, `{file, present, bytes_ok, digest_ok}` against the registry's size and sha256 (BD-339.S2).
    Missing, unreadable and unverified workbooks produce named findings and mark the workspace unhealthy.
    Source findings keep exit 0 and status ok for this read-only command;
  - a Barrick workbook refusal that finds an empty registered path in the requested vintage scope lists
    `repro/barrick/fetch.sh` after `fmine doctor`. A historical request carries the same inclusive
    `--through YYYYQn` cutoff into the fetch command and its verification scope;
  - bare `fmine` (no verb; only `--json`, `--format` or `--workspace`): triage, envelope verb `triage`,
    payload schema `fmine.triage.v1` (BD-114, plan §30.2). From doctor's checks, `attention` holds one row per
    issuer whose `assure public --issuer` run would refuse (a registered source missing or failing its length or
    digest check, or a registry that does not load); `issuers` and `forecasts` summarise; `not_covered` names
    the plan's five triage items and what each lacks today. Exit 0, status ok;
  - `claim show <id>`: the canonical public Claim;
  - `claim why <id>`: its recorded evidence, interpretation, computed color and admission guards;
  - `claim trace <id>`: its source anchors and the available provenance boundary;
  - `robot-docs`.

All three Claim commands accept `--issuer <issuer> [--through YYYYQn]` or `--synthetic` to select the same
verified source snapshot as assurance. Without a selector they search the current canonical projections.
`--json` is an alias for `--format json`.

DESIGN (BD-115): an explicit selector also resolves the recovery report's retained ownership, training,
fit, operating and projection Claims. Canonical identity and public clearance are checked before emission.
Typed values, canonical body bytes, value tags, parents, source anchors, recorded evidence and actual color/UU
guards remain visible. The trace walks the retained closure and names unresolved parents or unanchored leaves.
The recovery digest is separate from `source_identity_anchor_id` and `source_identity_state_root`;
`recovery_in_identity_certificate` is false, and the derived read's envelope anchor and certificate stay null.
This is a current verified projection, not a historical Claim store, calibration or freshness assessment.
Workbook Claim reads retain their established payload and identity-ledger certificate.

DESIGN (bd-063.1). The unbounded Barrick snapshot also resolves public reserve-replacement inputs and
cumulative Claims through all three Claim verbs. The read binds the reserve report digest under the same
assurance certificate. Headline traces cite the verified filing and exact locator. Cumulative traces
retain every source parent and the exact annual and aggregate results.

### Durable forecast registration (BD-047)

DESIGN (BD-049, plan §10.1): optional forecast fields `family`, `author_role`, `domain`, `horizon`, `site`,
`quantity` and `unit` must be supplied together. All labels are nonempty, trimmed, control-free and at most
256 bytes. They are frozen into a new forecast identity; earlier untagged forecast and cohort encodings stay
unchanged. Tagged cohorts require one family/quantity/unit and cannot mix legacy members with unknown labels.
Source-bound public cohorts also require metadata site/quantity/unit to match the frozen source target.
Metadata describes supplied authorship and context; source verification does not authenticate those labels.

Assessments with metadata include a separately digested `segmented_assessment`, derived only from the saved
assessment and partitioned by every declared field plus model key. Member IDs and missing outcomes remain in
each segment; coverage, CRPS, interval/Brier and optional capped log scores use the existing scoring kernel.
No effective-sample estimate or calibration verdict is inferred for a subgroup. JSON and saved-report Markdown
retain the original parent assessment, selector and cut. Later restatements do not rewrite that report.
Metadata registrations use operation v7 under the existing host-clock upper-bound policy. Older stored
operation versions reject metadata; v7 refuses a non-forecast operation or missing/partial metadata.
The `forecast_live` integration tests exercise independent interval-score answers, refusal without append,
retained missing members, saved-report replay, schema downgrade and metadata changes against checkpoints.

DESIGN: `forecast journal init` binds a cell id and operator-declared clock uncertainty to a new journal.
`register`, `freeze`, `outcome`, `resolve`, `restate` and `assess` require an exact predecessor `--head`; all mutations require
`--trust-host-clock`. The runtime clock is sampled under the journal's exclusive lock. The captured nanoseconds
remain in the journal frame's `observed_ns`; new admissions assign `ForecastLedger` registration, freeze and
recording times to the upper bound, `observed_ns + clock_skew_ns`. A caller cannot supply those times.
A registration or cohort freeze must precede every affected deadline even at that upper bound. Outcome
availability and assessment cuts must be at or before the lower bound. Clock rollback is refused, never clamped.

Requests still contain one permitted TOML table with no top-level fields, using the frozen
`fmine.forecast-ledger.v1` row grammar with the three assigned-time fields prohibited. The writer validates
an ordinary request, then adds `schema = "fmine.forecast-operation.v2"` to the stored operation; the public-bound
freeze and resolution operations described below use v3, and explicit vintage policies and comparative
restatements use v4. Cohort freezes opting into sequential coverage monitoring or bounded event log loss
use v5, including when the same freeze declares a public vintage policy. Finite-domain Gaussian CRPS
freezes use v6, including a simultaneous coverage monitor or public vintage policy. Gaussian CUSUM
cohort freezes use v8, including simultaneous coverage, Gaussian bounds and public vintage policies. The `FJR1`
frame format is unchanged. Replay dispatches per operation: legacy rows without top-level fields retain
their original observed-time semantics and identities; v2 rows use the upper bound. Unknown schemas or extra
top-level fields refuse.
Replay requires v4 or an opt-in v5/v6/v8 cohort freeze for explicit `public_vintages`; v4 admits only a vintage
freeze or a `registered_restatement`. V5 admits only a cohort freeze with a monitor declaration or
`event_log_floor`. V6 admits only a cohort freeze declaring `gaussian_crps_bounds`; older versions reject
that declaration unless v8 declares the CUSUM extension. Older operation versions reject CUSUM fields,
and v8 requires a CUSUM cohort freeze. Older operation versions also reject the v5 scoring policies before mutating state.
Relabeling an ordinary operation or downgrading a new permission field refuses. Mixed journals preserve
the earlier policies and identities without rewriting operations.

DESIGN (BD-051, plan §10.4): replay and live cohort requests can freeze `monitor_alarm_alpha`,
`monitor_support`, `monitor_conditional_null` and `monitor_order`. All four fields are required together;
the order is a comma-separated complete permutation of existing forecast aliases, converted to immutable
forecast IDs. The kernel requires an exact conditional point null, P(interval hit | past) = 1-alpha, at
the declared support. The declaration is retained as an assumption, not verified by marginal coverage or
effective sample size. Gaussian forecasts, intervals with an explicit matching nominal probability and
exact central quantiles are supported; Bernoulli and empirical distributions refuse this continuous null.

The cohort JSON exposes the frozen monitor policy. Assessment JSON and journal Markdown retain original
publication values, intervals, hits, citations, event digests and source-admission evidence even under
`latest-as-of` scoring. Monitoring consumes the contiguous resolved prefix in frozen order, retaining the
first unresolved member, its missing reason/event evidence, and counts of later deferred and already
resolved members. Finite log evidence, its running maximum, the threshold and the first alarm are reported;
exponentiated values are null if they cannot be represented as finite positive numbers. An alarm remains
visible and does not recalibrate. Neither new monitor output nor policy bytes appear when monitoring is omitted.

DESIGN (bounded BD-051): `cusum_reference_value`, `cusum_threshold`, `cusum_support`,
`cusum_reference_assumption`, `cusum_tuning_basis` and `cusum_order` freeze a complete Gaussian residual
CUSUM policy. All six fields are required; k/h are finite and positive and the order is a complete member
permutation. The ledger owns standardization, both recurrences, first crossings, maxima and the contiguous
original-publication prefix. JSON preserves per-observation member/source evidence and snapshots; saved
journal Markdown shows the same residuals, source citations, digests, blocked member and deferred counts.
An alarm can suppress a positive calibration label but never recalibrates or authorizes action. Reference
and tuning assumptions remain unverified; false-alarm probability and average run length are null.
The fixture `tests/forecasts/cusum_synthetic.toml` and direct transcript, live journal and real-binary
regressions cover hand-derived sums, missing-prefix blocking, restatement persistence, failed-write
atomicity, version downgrade refusal and saved-report replay. This does not close GATE-PLUMB-E5.

DESIGN (BD-048, plan §10.2): `event_log_floor = "0.01"`, for example, freezes a finite floor strictly
between zero and 0.5 in an all-Bernoulli cohort. The reported loss is
`-ln(max(P(observed outcome), floor))` in nats, alongside the unchanged proper Brier score. The floor caps
extreme losses and removes strict propriety in the floored tails; it does not change forecast probabilities
or establish calibration. JSON retains the floor, units, cap interpretation, observed mean and full-cohort
completion bounds; Markdown renders the same interpretation. Every unresolved member contributes both
possible binary losses to those bounds. Continuous forecasts and simultaneous continuous-coverage monitoring
refuse. Omission preserves existing output and record identities; later restatements never rewrite saved scores.

DESIGN (BD-048/BD-343): `gaussian_crps_bounds = "registered-domain"` freezes Gaussian completion bounds
over finite `outcome_lo` and `outcome_hi`. Only Gaussian/empirical cohorts containing a Gaussian qualify.
For example, after registering synthetic Gaussian forecasts `f1` and `f2`, a live freeze request can contain:

```toml
[[cohort]]
name = "bounded-demo"
members = "f1, f2"
resolution_rule = "Synthetic annual output on a fixed basis"
eligible_sources = "synthetic:issuer"
outcome_lo = "-1"
outcome_hi = "2"
gaussian_crps_bounds = "registered-domain"
```

`fmine forecast journal freeze --journal forecasts.journal --head <hex> --request cohort.toml --trust-host-clock`
freezes that request before the forecasts' deadlines. A later assessment reports finite CRPS lower/upper
completion bounds even while an outcome is pending. The cohort JSON retains the mode and domain. Both the
original distribution and observed scores are unchanged; an outcome outside the domain refuses, rather than
being clamped. Omission preserves legacy Gaussian summaries and checkpoint digests, including their unbounded
missing-member scores under an old finite domain. The opt-in uses `COH1`/v4 and `ASM1`/v4; old journal operations
keep their previous meanings. The live regressions pin a pre-change Gaussian checkpoint through a later v6
append and refuse schema downgrade or removal of the mode. No new time proof or calibration claim is made.

DESIGN: a public-bound freeze adds `public_issuer`, `public_metric`, `public_period`, `public_ownership`
and `public_members` to the cohort request, with `resolution_rule = "registered-public-cell"`.
The member string maps existing aliases to exact source subjects (`alias=Subject,other=Other Subject`).
The adapter converts aliases to immutable forecast IDs and embeds the canonical
`fmine_calib::ledger::binding::PublicResolutionPolicy` in the cohort's hashed resolution rule.
The complete member set, sole eligible issuer, metric/unit, original reporting release and ownership
basis are fixed before any outcome. Supported metrics are site-level gold `production_koz`, copper
`production_kt`, gold `aisc_usd_per_oz` and `tcc_usd_per_oz`, and copper `aisc_usd_per_lb` and `c1_usd_per_lb`,
over calendar years (`YYYYFY`), January–June (`YYYYH1`), January–September (`YYYY9M`) or individual calendar
quarters; ownership is `100%` or `attributable:n/d`. H1 resolves from the original Q2 workbook and nine months
from Q3. The source must explicitly state six months ended June 30 or nine months ended September 30.
A same-release quarterly amount or rate cannot substitute for a cumulative target; no summing, averaging,
annualizing or differencing is inferred. Original and comparative receipts retain the full cumulative support,
including status-overlap checks and immutable saved assessments. The same periods apply to the physical and
capital targets below. Existing year/quarter policy encodings remain unchanged.
The four cost metrics
retain separate issuer-reported definitions per sold gold ounce or sold copper pound, with no subtraction
of annual and year-to-date rates or implicit ownership conversion. Admission requires the exact cost name
and dollar unit; numeric footnotes and an explicit matching sold-unit suffix are accepted. Adjusted,
co-product, produced-unit and mixed-denominator labels refuse. Explicit sold-unit cost headers remain rates
in the Mine Stats reader, which preserves the printed definition for this check.
Copper production retains the printed kilotonnes and the same exact source-Claim, original-release and
ownership checks. Gold figures, pounds, and unsupported copper cost definitions never substitute for that
target. Both production metrics refuse negative values during admission and semantic replay; an unmarked
printed zero remains valid. Gold/copper AISC, TCC and C1 retain signed cost values and displayed decimal precision through
original admission, permitted comparative restatement, scoring and offline report replay. Existing target
and receipt encodings remain unchanged.

Reported-capital targets `capex_usd_m`, `capex_sustaining_usd_m` and `capex_projects_usd_m` select the
printed total-capital, minesite-sustaining and project rows in `usd_m`, for either gold or copper sites.
They retain exact displayed decimals, signed monetary credits and additive source-Claim typing, with the
same explicitly printed ownership as the frozen target. A total is never reconstructed from its components;
a source-label alias cannot substitute an adjusted or differently scoped capital definition. No cash/accrual,
lease, FX or ownership bridge is inferred. These site-row targets use clean Minestats reads while remaining
outside the physical nonnegativity checks. Original-release resolution, prospective comparative permission,
saved first/latest assessments and offline receipt replay use the existing protocols without changing prior
policy or receipt identities.

Site physical targets select detailed Minestats rows: `processed_kt` is the top-level
`Tonnes processed (thousands)` row, `processed_grade_g_per_t` is `Processed` under
`Average grade (grams per tonne)`, `processed_grade_fraction` is `Processed` under `Average grade`, and
`recovery_fraction` is the top-level `Recovery rate (percent)` row. The complete section is frozen;
mined grades, individual circuits and summary production cannot fill one of these targets. Units are
exactly `kt`, `g_per_t` and `mass_fraction`. An Excel percentage such as `91%` scores as exact `91/100`,
retaining its source's stored token, displayed token, canonical Claim and printed precision. No unprinted
precision becomes the outcome. Both stored and displayed physical values must be nonnegative, and fractions
must be at most one. Site-sheet tonnes remain attributable where the header says so; no gross-up is inferred.
Grade and recovery are intensive and are never multiplied by the ownership share. Unprinted or mismatched
ownership context, wrong units, duplicate source assertions and Minestats reader refusals reject admission.
These targets reuse original/comparative receipts, saved assessments, diagnostic projections and offline
replay without changing existing target or journal encodings. They are quarterly/yearly public observations,
not the monthly site forecasts or twelve-month field validation required by BD-181/BD-263.

`forecast journal resolve --journal <path> --head <hex> --cohort <name> --forecast <alias>
--trust-host-clock` takes no outcome value, target override, source locator or availability timestamp.
Under the exclusive writer lock it loads the original registered Mine Stats release, verifies source
bytes and the canonical Claim, and matches the exact frozen issuer, subject, period, metric, unit, scope
and ownership. It uses the displayed decimal, retaining the stored value and exact rational separately;
the existing score kernel receives that rational's deterministic floating-point projection.
Ambiguous, absent-file, stale, altered and incompatible sources refuse without appending.
A source-native dash (`NilReason::Unknown`) at the exact frozen target in the authenticated original release is
different: `resolve` appends a source-verified `NotPublished` missing event, retaining the dash token, canonical
source Claim, workbook hash and publication evidence. It remains in the cohort denominator and cannot later be
reinterpreted as a numeric original. An absent or `n/a` assertion still refuses. Candidate cardinality is checked
before canonical-key projection. For summary targets, a reader refusal on either QTD/YTD
sheet blocks admission; detailed site-row targets instead require clean Minestats reads. An unusable competing row cannot
disappear and leave a false singleton. Unrelated views do not replace the target. A later comparative cannot
fill a missing original. An unmarked printed zero
remains valid. Cross-crate forecast replay controls retain their CLI harness and all
assertions in `crates/xtask/testdata/forecast_replay_controls.rs`.
The six cross-crate forecast-record source fixture tests likewise retain their CLI harness and unchanged
assertions in `crates/xtask/testdata/forecast_record_sources.rs`.
Publication date and its registered FACT/INFERENCE basis are mandatory; that date must fall after the
complete target period. Retrieval never substitutes for a missing publication date, and the stated basis
is retained metadata rather than independent proof of publication time. Conservative source availability is
midnight after that date, checked against the sampled clock's lower bound before admission.

Public-bound freezes and generated numeric/dash `registered_outcome` / `registered_missing` operations use
`schema = "fmine.forecast-operation.v3"`; their authority time uses the same upper-bound policy as v2.
The raw `outcome` route refuses every public-bound member, including members shared with other cohorts.
A numeric generated operation retains the frozen cohort digest, source Claim ID and canonical body, exact and
displayed values, ownership provenance, source anchor and publication evidence. A registered missing operation
retains the same frozen/source bindings plus the exact dash token and its `not_published` reason, never an invented
numeric value. Replay reconstructs the original source Claim from the frozen policy and retained evidence,
checking its complete canonical body and identity before restoring either event. This prevents value, placeholder,
subject, period, basis or anchor substitution.
`source_admissions` and each selected member's `source_admission` distinguish recorded source verification
from unverified supplied outcomes. A source-verified missing member carries `source_locator` and `source_sha256`
in that admission, so a saved report shows which workbook and cell established the non-resolution.
Replay does not re-read source files or assert present file availability.
The journal head binds admission evidence; the existing assessment digest binds the cohort, numeric event
and citations. Refused resolutions leave members unresolved in the frozen denominator.

DESIGN (plan §§10.1, 21.6; BD-047/BD-059/BD-076): a uniquely matched original source assertion may remain
unresolved when a registered subject status affects the frozen target. A full disposed period becomes
`Divested`; a full withholding period becomes `NotPublished`; any overlapping partial period, including a
disposal closing month, becomes `DefinitionChanged`. Care-and-maintenance and statuses outside the target
do not make a numeric outcome missing. The printed source Claim remains unchanged, including a partial-period
number or a full-status numeric flag. Status interprets the frozen target; it does not prove that a printed
cell was absent. Missing files, absent assertions, `n/a`, ambiguous candidates and incompatible source Claims
still refuse. No comparative release substitutes for an original.
New status receipts use `fmine.forecast-operation.v10` and retain the complete subject/kind/first/last/evidence
tuple plus SHA-256 of the exact registry bytes parsed at admission. Their availability is the persisted
admission clock upper bound; source publication date/basis remain separate and cannot backdate the interpretation.
Replay checks complete metadata, status-to-period/reason consistency and the unchanged source Claim without
reopening source files. The retained hash identifies the admitted registry snapshot; replay does not independently
reauthenticate unavailable registry bytes. Legacy v3 numeric/dash and v4 comparative receipts retain their bytes
and semantics. Missing members remain in coverage and score completion denominators. Source boundary tests and
`forecast_registered_outcome` cover full/partial periods, clock skew, offline reports and semantic replay tampering.

DESIGN (BD-343): `public_vintages = "registered_comparatives"` is an optional pre-freeze permission for
source-bound restatements. Omission or `original_only` retains the existing version-one policy bytes;
opting in uses the canonical version-two policy. A shared forecast ID cannot acquire different vintage
permissions through another cohort. `forecast journal restate --journal <path> --head <hex>
--cohort <name> --forecast <alias> --release YYYYQn --trust-host-clock` requires an already admitted,
source-verified original outcome. Under the writer lock it selects the latest numeric predecessor and
resolves a strictly later registered reporting quarter against the same physical target, subject, metric,
unit, ownership and sold-unit cost definition. The registered publication day must follow both the target
period and selected reporting quarter; availability remains midnight after that day. Neither the numeric
value, source Claim, publication evidence nor superseded sequence is accepted from the caller.

Explicit `public_vintages` fields require a v4 cohort operation, or v5/v6 when opting into the scoring policies
above, during admission and replay; an older operation version cannot acquire the newer policy grammar.
Omitting these opt-in fields preserves existing v3 freezes.
The generated `registered_restatement` operation uses `fmine.forecast-operation.v4` and retains the
predecessor sequence alongside the same complete source evidence as an original admission. Replay checks
the frozen permission, original admission, chronological predecessor and reconstructed canonical source
Claim before appending `OutcomeKind::Restated`. The kernel retains the original event for `first-published`
and selects a later event for `latest-as-of` only within both its availability and recording cuts. Saved
reports retain their first checkpoint's prefix, operation-version counts and selected source admission.
No source files are re-read during report replay. Unknown versions, repeated or earlier releases, changed
ownership/denominators, missing originals and altered source bytes refuse without a journal append.
Automatic status events remain outside the supported domain.

The existing calibration kernel requires an outcome's availability and recording time to be at or before the
assessment cut. For example, an observed recording at `12:00:01.500Z` with a one-second skew bound is assigned
`12:00:02.500Z`; an otherwise eligible outcome remains unresolved at a later assessment's `12:00:02Z` cut.
This closes the interval in which an outcome's recording uncertainty could cross its historical information cut.

Every new assessment operation binds the actual computed result in its existing `expected_digest` field,
even when the caller supplies no expectation; that field is mandatory for v2 replay. The digest is computed
under the writer lock; a caller's conflicting expectation refuses, and the append callback still checks clock
bounds and replays the complete semantic transition before any write. The callback also prepares the complete
receipt and report against the candidate record and head, so a rendering refusal leaves the journal unchanged.
Success is returned only after append and sync. Reopening verifies each bound result, global seals, frozen
membership, missing outcomes and original/restated selection. Legacy unbound checkpoints remain readable and
retain their explicit weaker binding status; existing frame bytes and semantic identities do not change.

The `fmine.forecast-journal.v1` payload reports the cell, exact head, clock bounds, operation schema, inventories
and checkpoints. `operation_schema` continues to identify the row grammar. `operation_version_counts` contains
`legacy_v1` and `v2` counts excluding genesis, plus `v3` through `v6` when present; their sum is `n_operations`. `record_time_policy` is `none`,
`legacy_observed`, `clock_upper_bound` or `mixed`. An assessment adds `report` with mode `durable_journal`;
its version counts and time policy describe the prefix through its first persisted checkpoint. A v2 checkpoint
over legacy operations remains mixed and does not upgrade the earlier time evidence. `inspect` is read-only
and can verify an independently retained head; an unpinned read establishes internal consistency only.
Its `assessments` rows include the saved `calibration_flag`, `n_resolved` and `n_members`. Markdown shows
those values with the cohort, cut, selector, digest and binding in append order, including duplicate cuts.
These are whole-cohort results under the frozen policy. Segment diagnostics keep their own denominators.
`report --assessment <digest> [--head <hex>] [--provenance <path>]` retrieves one existing persisted assessment
under the journal's shared lock. It accepts no new cohort/cut/selector and samples no clock. The saved tuple
selects the existing kernel result, whose digest must match; missing assessments refuse `FMINE-REF-201`, wrong
head pins retain `FMINE-REF-502`, and digest mismatches retain `FMINE-REF-505`. It appends nothing and creates no
new persistent seal. The payload identifies `persisted_assessment` retrieval, the selected digest, read-only status and
`result_digest_binding` (`persisted_checkpoint` or `caller_requested_digest_only`), using the first matching
checkpoint's binding even if a later checkpoint pins the same digest. Its `record_time_basis` is
`observed_host_clock_with_declared_uncertainty`, `clock_upper_bound_with_declared_uncertainty` or
`mixed_versioned_record_times`, according to that first checkpoint's prefix.

Without a supplemental provenance bundle, the complete nested `payload.report` is reconstructed at the first
matching checkpoint, retaining its original `journal_head`, `durable_journal` mode, checkpoint prefix,
time-policy labels and `expected_digest_matched` values. Under the same implementation, this JSON is byte-identical
to the original checkpoint's report after later appends, restatements and reopening. Repeating an assessment
does not replace its first report. The outer
payload's head and inventories describe the currently opened journal, including any later checkpoints; its
retrieval metadata remains separate from the historical report. The stored digest binds the assessment result;
this contract does not freeze report presentation across software versions. Source admissions retain their
recorded verification evidence; other supplied citations remain unverified;
`--trust-host-clock` declares an operator's bound and provides no independent timestamp proof. Without an
explicit timestamp receipt, external time proof is not verified. Envelope authority anchors/certificates remain null.
An optional provenance bundle checks every frozen member at its exact recorded registration time, including
unresolved members, using the existing temporal-cone verifier. Provenance timestamps alone accept strict UTC
fractions of one through nine digits with checked nanosecond conversion. A leakage refusal retains the structured
frontier and shortest paths. The supplied bundle digest and temporal result are supplemental: the saved
assessment digest and journal bytes remain unchanged. This does not bind the bundle into the original
registration, authenticate its declared times or perform generator replay.

DESIGN (BD-047, BD-068): every journal receipt exposes `timestamp_commitment` with schema
`fmine.forecast-journal-prefix.v1`, head, sequence and `imprint_sha256`. The imprint is SHA-256 of exact ASCII
`fmine.forecast-journal-prefix.v1\nhead=<64 lowercase BLAKE3 hex>\nsequence=<unpadded decimal>\n`, including final LF;
it is not the BLAKE3 head relabelled as SHA-256. Mutations prepare this commitment before append and release it
only after sync. It is suitable for `openssl ts -query -digest <imprint> -sha256 -cert`.

`report` additionally accepts the complete group `--timestamp-head <hex> --timestamp-receipt <path>
--timestamp-roots <pem>`, with optional `--timestamp-intermediates <pem>`. Partial, empty, duplicate or
mutation-side proof options are usage errors. No caller-provided sequence or imprint is accepted. Verification
holds the journal's shared lock, locates the exact retained prefix, authenticates its SHA-256 commitment using
the existing offline RFC 3161 verifier and replays that prefix with its original operation-version semantics.
The selected assessment's exact cohort and every member must exist there, with no selected-member outcome
events (including Missing) yet recorded. The authenticated upper bound must strictly precede all frozen-member
registration deadlines, including a retained physical start for plant/report-assumption admissions, and all
current recorded Published/Restated availability times, including events beyond the saved
assessment cut. Comparisons retain nanosecond precision through i128; equality refuses `FMINE-REF-206`.
An absent prefix refuses `FMINE-REF-502`; invalid receipt/imprint/trust fails `FMINE-REF-505`. Explicit proof
failure never falls back to success without proof.

Proof success adds outer `timestamp_verification` and `external_time_proof: verified_caller_selected_roots`,
including the exact prefix, cohort, member count, receipt/root fingerprints and authenticated time bounds.
The historical nested report is unchanged by timestamp verification, and verification reads no clock and
writes no journal bytes. Evidence is scoped to caller-selected roots and current journal declarations; host
timestamps, publication completeness and source truth remain unverified. The attested prefix is independent
of optional `--head`, which pins the final opened history and still detects suffix rollback.

Malformed inputs, stale heads and semantic refusal cannot append. A failed write/sync poisons the writer and
retains unconfirmed bytes for inspection. No command repairs, truncates or deletes journal history.

DESIGN (BD-048/049): `forecast journal compare --journal <path> --left <assessment-digest>
--right <assessment-digest> [--head <hex>] [--format json|markdown]` reads two assessments already persisted
in the same journal. It samples no clock, reads no source workbooks and appends no operation. The saved cuts,
selectors and frozen public target/ownership/vintage/alpha must match. The `fmine.forecast-comparison.v1`
projection retains both assessment identities, each subject in their union, both selected source citations
and admissions, exact rational interval-loss differences and whole-population completion bounds. Negative
left-minus-right differences favor the left cohort. Missing forecasts and incompatible outcome selections
prevent a whole-population bound; unresolved pairs contribute their global common-alpha difference bounds.
Unrepresentable exact arithmetic remains explicit, with no member dropped or rounded result substituted.
Markdown includes the actual cut, selector, alpha and both source selections. The comparison digest is
separate from its immutable parents. These are descriptive arithmetic results; registration times and
information sets may differ, and the output supplies no significance or predictive-skill claim. Parser,
read-only replay and publication-evidence checks are in `xtask/testdata/forecast_saved_comparison.rs`, loaded
by `xtask/tests/forecast_registered_outcome.rs`; this is synthetic test evidence.

The opt-in `--score crps` compares complete empirical and weighted empirical distributions on that same
saved public-source pairing. Default and explicit `--score interval` retain their existing output and
digest. The distinct `fmine.forecast-crps-comparison.v1` / PCRP/v1 projection keeps each forecast's original
support values, exact weights, selected events and source admissions. JSON and Markdown expose exact
left-minus-right CRPS differences, observed means and full-union completion bounds. Unresolved pairs
use global extrema at the union of support atoms; both tails are constant because both distributions
have total mass one. No outcome range, density, resampling or probability normalization is invented.
Unsupported distributions refuse even when their subjects are unmatched. Rational capacity failures stay
explicit and prevent affected means; compatible members are never dropped to manufacture a result.
The command still samples no clock, rereads no original workbook and appends nothing. These bounds are
arithmetic results, not confidence intervals or sequential evidence of model superiority. The existing
source-to-journal fixture includes analytical weighted/uniform results, missing-outcome bounds, retained
sources, offline replay, CLI selection/refusal and legacy-default checks.

### Explicit supplied-target comparisons (BD-048/181, plan §10.2)

`forecast journal compare --targets supplied` enables paired interval, finite CRPS or Gaussian CRPS
comparison of registered plant and other prospectively tagged supplied-outcome cohorts. Omitted `--targets` and
explicit `--targets public` retain the public admission path. The supplied path requires the same frozen
resolution rule, eligible sources, quantity, unit, alpha, saved assessment cut and outcome selector.
Matching uses the complete unique domain/site/horizon/quantity/unit tuple and equal outcome deadlines.
Duplicate targets, untagged legacy forecasts and public-bound cohorts refuse. Equal observed numbers
are insufficient: both selected values and complete citations must match. Missing forecasts, unresolved
outcomes and source mismatches remain visible; whole-population bounds require a compatible pair for
every target. `--score crps` requires either finite empirical distributions throughout both cohorts or
Gaussian distributions throughout, including unmatched targets. Mixed Gaussian/finite populations refuse.

The separate `fmine.forecast-supplied-comparison.v1` (SINT/v1) and
`fmine.forecast-supplied-crps-comparison.v1` (SCRP/v1) receipts retain frozen distributions, model/author
metadata, selected events and full citations. JSON and Markdown explicitly identify declarations and
citations as supplied and unverified. The command samples no clock, opens no original source file,
creates no assessment and appends nothing; public comparison and journal encodings remain unchanged.
Supplied Gaussian comparison uses `fmine.forecast-supplied-gaussian-crps-comparison.v1` / SGCR/v1 and
explicitly declares approximate arithmetic. It reuses the Gaussian CRPS owner for full-distribution
losses and analytic completion extrema; those numerical extrema are not certified enclosures or
confidence intervals. Existing public and exact supplied receipt encodings remain unchanged.
Independent kernel tests live in `xtask/tests/forecast_supplied_comparison.rs`; saved Gaussian CLI replay
without clock access or writes is exercised in `xtask/tests/forecast_live.rs`. The actual plant command
control registers original and fitted forecasts, freezes cohorts before physical start, saves supplied
outcomes and assessments, and compares them after original source paths disappear. Its exact synthetic
example improves CRPS from `7/32` to `3/32`, with preceding unresolved difference bounds `[-1/8, 1/8]`.
These scores and arithmetic completion bounds establish no calibration or statistical model superiority.

DESIGN (BD-048): `--score brier --targets supplied` compares saved Bernoulli cohorts using their original
probabilities and binary outcomes. Every member must be a Bernoulli forecast, including unmatched targets.
For an unresolved matched event, the exact loss-difference extrema occur at outcomes zero and one.
The result retains observed scores separately from whole-population completion bounds, with no dropped
unresolved events or probability clipping. `fmine.forecast-supplied-brier-comparison.v1` uses SBRI/v1;
the existing schemas and journal bytes are unchanged. Brier with default or explicit public targets
refuses, so a requested score cannot silently fall through to interval scoring. JSON and Markdown
retain the same target, source, missingness and arithmetic-capacity checks as the supplied interval path.

### Explicit forecast correction proposals (BD-049, plan §10.3)

`forecast journal correction --journal <path> --assessment <digest> --forecast <alias> [--head <hex>]`
reads an already persisted complete training assessment and a later unresolved raw Gaussian forecast.
The kernel requires the same model and every prospectively declared segment dimension, strictly positive
training values, compatible alpha and chronological separation. JSON and Markdown retain the raw and
corrected distributions, dimensionless geometric-bias factor and empirical scale inflation that cannot
narrow the bias-rescaled width (a factor below one can still shrink absolute raw width),
sample log dispersion, complete selected source evidence and the separate COR1/v1 digest. Fitted coverage
is labelled in-sample only; every output says unissued and uncalibrated. The command neither samples a clock
nor appends, re-registers or replaces any forecast. Optional `--head` pins the journal history; the existing
saved-assessment check rejects unknown report digests. No source reread or retrospective outcome selection
is introduced. This provides a visible proposal, not a hierarchical correction, external time proof or
automatic calibration. Independent known-answer and refusal tests live in the calibration module; the
existing forecast-live integration suite verifies saved-journal replay, source rendering and unchanged bytes.

`--assessments <digest,digest,...>` is mutually exclusive with the legacy singular selector. It invokes
the complete saved-assessment series API, verifies every parent is persisted, and renders all training
and target cohort policies, members, cuts, selected source events and fitted values. Reordered parents
produce canonical output; duplicate assessments, cohorts, forecasts or observations refuse. Public
training requires advancing nonoverlapping support of the same calendar kind and a compatible frozen
public target. Its distinct `fmine.forecast-correction-series.v1` / COR2/v1 identity preserves legacy
single-assessment bytes. Selected reports establish neither independence nor complete historical coverage.

`--method multiplicative-log|additive-residual` selects the error model for either proposal selector.
Omission preserves the original positive-only logarithmic method and all v1 presentation/digest bytes.
Explicit additive residuals admit finite signed and zero means/outcomes, while keeping positive Gaussian
standard deviations and every existing population, chronology, metadata and source-policy guard. The
shift is the mean of `actual - raw_mean` in the declared unit; corrected mean adds that shift and standard
deviation is multiplied by empirical inflation floored at one. Zero residual dispersion never collapses
predictive width. Additive JSON uses `fmine.forecast-correction.v2` or
`fmine.forecast-correction-series.v2`, COR1/v2 or COR2/v2, explicit residual/shift fields and
`adjustment_unit`. Rendering does not infer a method from failed logarithmic admission.

`forecast journal register-correction` takes the raw alias, singular or plural saved assessments, exact
`--expected-proposal`, new `--id`, declared `--model-key`, `--author-role`, expected journal head and
`--trust-host-clock`. Operation v11 retains a compact reference to the immutable training and target
history plus exact fitted distribution bits. The writer reconstructs the proposal under its lock;
replay reconstructs it at the historical prefix, then caches admission rendering independently of later
outcomes. It registers a distinct forecast at the clock upper bound, before the raw deadline and any
earlier physical-start bound. The raw forecast stays unchanged. The new model key differs from raw but
may identify the same corrected model across future periods. All other segment labels and the deadline
are inherited, with the author role explicitly declared. Raw target cohort policies must already be
frozen and compatible. Later corrected cohorts retain source eligibility, exact alpha and public target
semantics; inherited public binding prohibits supplied outcomes even before that freeze. Inspect and
saved reports expose raw/correction/corrected lineage. This is explicit registration, not automatic
approval, external timestamp evidence or a calibration claim. Existing operation v1–v10 meanings remain
unchanged. Additive registration additionally requires the same explicit `--method additive-residual`
as the reviewed proposal and uses operation v12 with the exclusive `correction_method` tag. Its admission
schema is `fmine.forecast-correction-admission.v2`, retaining the method, dimensioned shift and unit.
Replay rejects missing, altered, incompatible or downgraded method tags, including otherwise valid
recomputed frame chains. Legacy v11 registration and replay stay logarithmic. Focused public and supplied
journal lifecycle tests cover both methods, signed/zero inputs, admission, later resolution, assessment,
replay, stale requests, source-policy refusals and preservation of the raw journal prefix.

### Decision-linked forecast assessment (BD-225/BD-047)

DESIGN (BD-225/BD-047, plan §22): decision `record` optionally accepts the complete group
`--forecast-journal`, `--forecast-head`, and `--forecast-cohorts`. It verifies the source journal's current
pinned head and retains the cell, prefix, complete frozen cohorts and member identities in opt-in decision
operation v4. A shared forecast lock remains held through append. Prefix clock upper < decision clock
lower and decision clock upper < every member deadline and plant or report-assumption physical start
are enforced on admission. Any recorded member outcome prevents admission. Legacy v1/v2/v3 decision
encodings remain unchanged. DESIGN (bd-2u9x.2). Both pinned comparison and assessment recheck the
original decision clock against the reconstructed cutoff. Older v4 report cohorts can retain the exact
earliest period end only if the decision strictly preceded the earliest physical start. Plain single-journal
inspection shows the retained declaration and cannot independently check a forecast period.
`decide journal assess` is read-only and requires both current heads, a decision ID and saved assessment
digests. It reconstructs the retained prefix, verifies its ancestry and identities, then retrieves only
persisted digest-bound reports for the original cohorts. Every committed cohort remains visible, including
unassessed cohorts. Markdown shows each selected digest once at its first saved checkpoint. Each row
names the cohort, cut, selector, flag and resolved/total count before the full reports.
Neither journal is changed and no outcomes are invented. Relevance is operator-declared;
there is no automatic payoff-model linkage, causal decision-quality conclusion or external time proof.

DESIGN (bd-2u9x.1). `decide journal show --journal <choices> --head <decision-head>
--forecast-journal <forecasts> --forecast-head <forecast-head>` compares every retained choice
with one pinned forecast history. JSON schema `fmine.decision-forecast-coverage.v1` lists choices
in decision sequence order and registrations in forecast ID order. Each link is checked at its
original prefix before later outcomes enter replay. A missing or different prefix refuses the
comparison. An empty history with the `fmine.decision/v1:` cell prefix cannot serve as a
forecast journal. Unlinked decisions remain visible, with eligibility unknown. Within a choice, a
member of two cohorts counts once. Registrations unused by any recorded choice have zero uses.
Each registration shows its exclusive decision cutoff `prospective_until_ns` alongside `outcome_due_ns`.
An explicit missing event differs from no event. Restatements keep the first publication digest
and its availability and recording instants. Times are signed Unix nanoseconds encoded as strings.
The view omits names, rationale, source paths, raw outcomes and scores. These local pins cannot
prove that the journals contain every decision or that every resolvable claim has a forecast.

DESIGN (bd-2u9x.3). Add `--obligations <toml> --obligations-sha256 <hex>` to that two-head
comparison to detect choices missing even from the decision journal. Pin the list independently.
The 4 MiB UTF-8 file contains only `[[obligation]]` tables. Each row names `decision_id`,
`code_revision`, the reviewed card's `claim_id`, and an exact forecast target using the registration
fields `model_key`, `family`, `author_role`, `domain`, `horizon`, `site`, `quantity`, `unit` and
`outcome_due`. Include `physical_start` for a plant or report target. Use quoted strings and UTC
`YYYY-MM-DDTHH:MM:SSZ` instants. Empty or repeated obligations refuse. Use anonymous role and site IDs.

DESIGN (bd-2u9x.6). Both plant families require `physical_start`, including corrections. A direct
`plant-production:<target>:<receipt-sha256>` key requires the original plant operation and a consistent
retained scope. A generic registration with identical labels cannot supply it. A correction retains its
own model key and inherits the earlier cutoff. Comparison does not recompute the production worksheets.

DESIGN (bd-2u9x.5). For `technical-report-assumptions/v1`, require `physical_start` and
`model_key = "technical-report:<source-claim-id>"`. The source Claim belongs to the original admission,
distinct from the decision card's `claim_id`. Optionally pin the report bytes with
`assumption_source_sha256`. A unique candidate with a different document hash yields
`assumption_source_mismatch` with no match credit. The row's `report_assumption` preserves the admitted
lane, Claim ID and hashes of the document, registration input and two registries. Replay reads the
retained journal without reopening those files. Generic forecast labels alone confer no report evidence.

The `obligations` object cites the file digest, each table's source line and the first unmatched line.
Only one distinct matching forecast ID in the decision's original cohorts counts. Missing decisions,
different revisions or claims, unlinked choices, missing targets and duplicate forecasts remain in the
denominator. Untagged forecasts cannot supply a segment. Later publications update resolution separately.
A match establishes local linkage under the declared clocks and labels. It does not certify authorship,
eligibility or complete coverage of the underlying decisions.

DESIGN (bd-2u9x.4). With both journals pinned, submit `obligations.timestamp_commitment.imprint_sha256`
to a timestamp authority before the first declared cutoff. The SHA-256 input is the exact ASCII frame
`fmine.decision-obligations.v1\ndecision_head=<hex>\nsequence=<decimal>\nobligations_sha256=<hex>\n`
including the final LF. Both digests are lowercase. The unpadded sequence comes from the retained
decision record. Its head binds the originally selected forecast prefixes. The current forecast head
is pinned separately so later outcomes can be read without changing this commitment.

To verify the receipt offline, add `--timestamp-head <original-decision-head> --timestamp-receipt <tsr>
--timestamp-roots <pem>` and optionally `--timestamp-intermediates <pem>` to the same comparison, keeping
`--head` and `--forecast-head` at the retained final heads. Only choices at or before that decision prefix
can match the supplied list. The outer journal counts cover the full histories. A missing prefix refuses
502, a mismatched imprint or untrusted chain 505. The authenticated upper bound must strictly precede
every declared cutoff, even for missing choices, and the first publication of each match (206).
`obligations.timestamp_verification` is null without a receipt. Verification under caller-selected roots
establishes existence of these bytes by that time. Host clocks and issuer publication dates remain declarations.

### Issued-output reliance (BD-347)

`assure public --output <new-path>` requires `--journal`, `--head`, `--release-key`, `--trust-host-clock`,
`--recipient-role`, `--purpose` and `--code-revision`. Its `--format json|markdown` controls both the saved
artifact and stdout receipt rendering, with JSON as the default; the receipt is separate from the stored
report bytes. `--artifact-format` belongs only to `reliance issue`, which retains independent artifact formatting.
Both host-clock issuance routes render the existing assurance envelope and bind its exact bytes, sorted output Claim IDs, actual
ledger anchor, source/transcription/cutoff registry bytes and optional-file absence, consumed workbook/PDF
hashes, lane and public label. The runtime executable is hashed; `--code-revision` is explicitly caller-declared.
DESIGN: Issuance parses the captured transcription registry with the same independent-period rules as the
ordinary assurance run, retains source-validated company figures and their original-workbook comparisons,
and includes typed consolidation comparison Claims and their input parents in recall. Comparative annual
readings cannot disappear or collide merely because the report is being saved. The existing RINP v1 input
manifest encoding and the selected workbook identity certificate remain unchanged.
DESIGN: Both host-clock issuance routes accept the same explicit table and HTML appendix selections as
the ordinary report: --definitions/--table-as-of and --html-definitions/--html-as-of. Definitions,
transcriptions, optional reserve metrics and checked source bytes enter the input manifest. RINP v2 wraps
that captured input root with the exact appendix paths and independent cuts; the no-appendix path keeps
RINP v1. Tables compose before HTML, with the same separate appendix digests and workbook certificate scope.
Every emitted HTML and source-cutoff Claim, including derived cutoff inputs and parent IDs, enters recall.
Incomplete evaluated operands remain findings; changed source bytes or invalid selectors prevent issuance.
Issued artifacts are bounded to 256 MiB, matching saved-report replay and accommodating the documented
87,646,882-byte complete public envelope. Journal byte, frame and Claim-count bounds are unchanged.
Public clearance, explicit staleness and canonical Claim IDs are checked without declassification. `init` binds
a private raw 32-byte release key to the journal's role and freshness policy; capability possession proves no
human review or regulatory authority. Host-clock mutations require that key, an exact independently trusted `--head`
and `--trust-host-clock`. That clock flag declares the operator's bound; it supplies no external time proof.
Missing, mismatched or stale trust inputs leave `check` unknown and refuse current `reuse` or `reissue`.
`reissue` takes `--artifact`, `--output`, `--source-issuance`, `--recipient-role` and `--purpose`, plus the
journal/key/head/clock options. It selects one existing issuance by its canonical `issuance_id`, checks exact
bytes and current freshness before creating a destination or appending, and preserves the original code revision,
binary, input manifest, Claims, anchor, lane and taint; only recipient, purpose and issuance time change.
Authorization failure, unknown status, staleness, withdrawal or supersession refuses before destination creation.
Issuance and recall results expose `issuance_id` (BLAKE3 of the canonical IssuanceRecord frame), distinct from
`output_digest` (exact artifact bytes) and `journal_head` (the status history). Explicit-time results retain the
equal `issuance_digest` compatibility field. Identical artifact bytes need not identify one producer issuance.
All artifact writes use create-new semantics. `reuse` holds the journal read lock through its status check and
local copy; it appends no issuance and cannot track that copy. `recall` covers recorded issuances only and sends
no notifications. Ordinary stdout report emissions and other report families remain unregistered; this is not
complete BD-347 coverage or proof of delivery.
Withdrawal names affected Claim IDs, or explicitly declares that all statements are affected; it preserves
historical digest verification. Supersession names an already recorded replacement;
refresh records a new status cut without reviving withdrawn or superseded outputs. If artifact creation succeeds
but the final journal append fails, no confirmed new issuance receipt or recipient registration exists. Retain
any destination artifact and resolve the journal before using that copy; an earlier issuance of the same digest
may still be current.

In the host-clock grammar, `check --digest ... --require-current` returns `FMINE-REF-202` (exit 3) when current
reuse is denied, retaining the complete status and byte-verification payload.
`check --digest ... --as-of YYYY-MM-DDTHH:MM:SSZ` inspects historical status under
the same fresh trust inputs and never grants current reuse; the two flags are mutually exclusive. The payload
includes the effective `reliance.as_of_ns`. Without a trusted clock, or if that clock fails, historical artifact
bytes can still be verified while reliance remains unknown. No historical timestamp can enter a mutation.
Issuance and reuse delegate to the canonical I/O adapter: they keep the journal lock through create-new writes,
use private file permissions, and sync both the artifact and its parent directory. Artifact checks reject
symlinks, FIFOs and other special files before opening them, so they cannot block a withdrawal behind a reader.
FACT (BD-347, `tests/reliance.rs`): actual-binary regressions exercise exact report bytes, two recipient copies,
withdrawal and replacement, refused current reuse, stale heads, wrong keys, tampered artifacts, private file modes,
and a FIFO that must refuse before it can hold a journal lock indefinitely.

## 3. Outputs

- DESIGN (BD-330.S1): unbounded Barrick assurance emits the FY2025 company gold AISC and attributable
  ounces sold when the local registry supplies two agreeing readings for both
  `fy2025_company_gold_aisc` and `fy2025_company_gold_sold`. Both entries select the checked FY2025 MD&A PDF
  p. 60 and its annual column. The filed amounts must match the keyed `Total Gold` workbook displayed amounts
  at `YTD!G22` and `YTD!D22`, with their original labels. Incomplete or conflicting readings refuse the pair.
  The `M0FQ` v1 root binds the original workbook root and the emitted `company_figures` JSON.
  Assurance, replay, issuance, public reports and challenge exports share this binding. Bounded reports omit document readings.
- DESIGN (BD-063, BD-330.S1). The Barrick reserve-replacement headline readings opt into the same projection.
  Assurance uses the selected, byte-checked PDF readings of that run and the existing replacement rules
  and selectors. The `company_figures` entries preserve the two Circular pages, metal and reserve-price
  bases, window, ownership, and each printed qualifier. The `reserve_replacement` section retains exact
  separate annual and aggregate points, joint rounding bounds, comparison findings, and source Claims.
  Its digest enters the same assurance root. Issuance binds both rule files and every emitted replacement
  Claim. A missing or rejected series supplies a refusal and no quotation for that series.

### `FMT-ENV-1` envelope, authority, epistemics & representation
- Every JSON invocation prints exactly one `FMT-ENV-1` envelope on stdout, a usage error included (`BD-329.S3`).
  Markdown wraps that envelope in a JSON fence, except successful challenge exports, which render the cited
  packets as readable sections with the source root, packet-set digest and internal-review boundary. Successful
  guidance reports also render readable requirements, historical comparisons, checked replays and source citations.
  Track-record Markdown presents guidance vintages, original outcomes, later comparatives, missing members,
  descriptive aggregates and source citations.
- After `anchor_id` every envelope has, in this order:
  - `flags`: the four INV-002 flags, all false, from one constant (no field or setter can set one);
  - `certificate`: the report's ledger state root (hex), or null when no ledger snapshot is registered;
  - `warnings` (an array) and `next_actions` (`[{command, why}]`; every command parses with `parse_args`);
  - `no_claim`, on report envelopes only;
  - then `payload` and `refusal`.
- A successful assurance run carries the run's `anc_…` anchor id, and the report as payload: `lane`,
  `gate_eligible`, sources with SHA-256, the extraction census, the identity ledger with cited exceptions, the
  quarantine and the state root. The payload holds no flags, no `no_claim` and no `next_actions`.
- The `waterfall` payload (BD-333) reports first-published year-on-year public AISC bridges, signed additive
  fallbacks and named refusals. Bars carry rounding intervals and source citations; exact printed-rate gaps
  remain separate. It is descriptive and non-identifying, and its digest is bound into the M0AS v8 certificate.
- DESIGN (BD-333): `metrics waterfall --issuer <issuer> --from <period> --to <period> [--site <subject>]`
  exposes the same checked bridge for increasing, nonoverlapping, equal-length quarters, H1, nine-month
  or full-year periods (`YYYYQn`, `YYYYH1`, `YYYY9M`, `YYYYFY`), including Q4 to Q1 and nonadjacent years.
  H1 uses its original Q2 release, nine months Q3 and FY Q4; the physical period remains distinct from
  that release. It loads their original registered workbooks and preceding same-year
  Mine Stats originals needed by cumulative identity checks. Later comparatives never replace a missing
  original. All subjects observed at either endpoint remain in the result unless an exact named site is
  requested; missing counterparts, incompatible ownership and unsupported copper bases retain
  named refusals. JSON (`fmine.selected-waterfall.v1`) and Markdown retain source Claim IDs, locators,
  hashes, rounding enclosures, arithmetic methods and the separate printed-rate gap. The selected result
  has its own digest and does not change the normal assurance population or claim M0 acceptance.
  DESIGN: explicit region and `Total Gold` selections use an exact additive accounting bridge over the
  same nonempty declared member population and each member's original printed share. Company membership
  must cover every matching original QTD/YTD gold site/subtotal row, including zero and nil rows. Missing or changed
  members, status-qualified periods and ambiguous sources refuse. JSON and Markdown retain both
  perimeters; the digest binds them and the source labels. No single aggregate ownership percentage,
  grade or recovery is inferred, and the result does not establish complete accounting consolidation.
  Cumulative selections require consistent printed ownership in every original quarter and full-period
  subtotal membership. Direct registered-XLSX controls cover H1/9M/FY, LMDI balance/sales-timing effects,
  signed fallback, aggregate membership, missing originals, altered source bytes and period-key mutation.
- DESIGN (BD-064/BD-333): the selected bridge also accepts `--metric aisc|tcc`, defaulting to AISC.
  TCC uses its own reported total, per-sold-ounce rate and signed first-block reconciliation components.
  Sustaining adjustments do not enter its arithmetic; unrelated AISC and cost-of-sales identity failures
  cannot block it. Original-source, ownership and physical-input guards remain in force. TCC JSON uses
  `fmine.selected-waterfall.v2` and `fmine.waterfall.v2` with `metric:"tcc"`; Markdown names TCC.
  Explicit or default AISC retains the existing v1 output and digest. The new source-backed regression
  cases in `xtask/tests/public_waterfall.rs` cover independent exact answers, signed NCI, omitted
  adjustments, source mutations, unavailable selected inputs and default compatibility. This option
  still requires the existing gold reconciliation layout and claims no complete issuer-corpus acceptance.
- DESIGN (BD-273): assurance JSON adds `aisc_component_comparisons` (`fmine.aisc_component_comparisons.v1`),
  with the same registered region/subtotal comparisons in Markdown. The adapter binds complete selected
  columns from one AISC table, full-period membership, original numeric Claims, labels and workbook hashes;
  the pure metrics kernel computes signed component differences, numerator and sold gaps, column footings
  and an unexplained remainder with exact bounds from each cell's printed step, including decimals.
  A numeric zero formatted as a dash retains its zero and display step. An absence token or percentage
  in a selected amount refuses with its cell locator. Source knowledge, support, additivity,
  representation, units and semantic keys must admit the arithmetic. Missing members and unlabelled numeric
  rows refuse even if omitted amounts cancel; known observations and locators remain visible. UU scenarios
  survive in the derived result. Printed arithmetic closes only with zero nominal unexplained remainder,
  zero column footings and matching sold quantities. The separate comparison digest does not enlarge the
  identity-ledger certificate. `accounting_reconciliation_verified` is always false; no residual is labelled
  a corporate/JV allocation and no ownership conversion is inferred. The nested per-ounce result includes
  recomputed aggregate and pooled-member rates, named component contributions, an explicit unexplained
  numerator contribution and a separate sales-denominator term. Exact point closure and each term's rounding
  bounds remain distinct from an accounting explanation and the issuer's printed per-ounce rates.
  Nonpositive sales bounds refuse the rate calculation while retaining the dollar comparison. Source
  admission checks the live metric label, repeated-line occurrence, locator, scope and complete currency
  token; Australian dollars cannot enter as USD. Company-level reconciliation still needs separately
  source-bound company evidence. The adapter now compares a printed gold company Total with the retained
  same-release, same-period regional population, using canonical `Total Gold` source Claims. Missing or
  conflicting declarations, absent columns, duplicate Total aliases, unclassified numeric columns and
  overlapping site/subtotal leaves refuse; every consumed subtotal policy participates in the digest.
  The selected population remains explicit and is not asserted to be the full company perimeter.
  Tests in `crates/xtask/tests/public_consolidation.rs` exercise the
  invented-source pipeline, including unequal sales, unexplained amounts, zero sales, currency and semantic
  mutations. These additions do not claim a complete BD-273/M0 gate.
- A successful `recovery gap` envelope carries a `fmine.recovery.gap.v1` payload and the model's explicit
  `no_claim` text. Its own digest binds source rows, source Claims, the fit and quarterly outcomes. Both
  `anchor_id` and `certificate` remain null; no ledger snapshot or forecast registration is created. Each
  quarter retains its earliest registered release and comparative status, both model outputs or a named
  refusal, citations and input-rounding bounds. The residual sample and regression-error SDs retain their
  separate denominator conventions and numerical-evaluation bounds.
  Explicit price scenarios instead emit `fmine.recovery.price-sensitivity.v1`, retaining the complete
  unchanged base recovery report and its digest. Each scenario and both models retain exact signed
  USD-million points and input-rounding enclosures, canonical parent Claims and sources. A new digest
  binds the base report, scenario names, original decimal tokens and all resulting Claims. JSON and
  Markdown keep refused quarters; any refused sensitivity produces a nonzero envelope with the complete
  result population. Authority flags remain false, and the envelope has no ledger anchor or certificate.
- DESIGN (bd-xzvb.3). The filing shortcut emits `fmine.jv_kibali.v1` or `fmine.jv_newmont.v1` with automated prints,
  their date bases and cell citations, and the exact comparison below. It grants no human review credit.
- A successful document `mirror` emits `fmine.jv_mirror.v1` with both reporters' raw readings, source metadata,
  ownership Claims, source/perimeter anchors, normalized 100% Claims and an exact common interval or a
  checked exclusion certificate. The proof retains original closed rounding cells and Scale identities;
  checked minimal source sets are explicitly non-exhaustive, and indeterminate attribution keeps its reason.
  Source-set indices address the canonical `inputs` array; proof cells retain their scope for digest replay.
  `physical_nonnegative` constrains the common quantity without erasing a printed zero's negative half-step.
  The canonical payload digest binds evidence and selection; `anchor_id` and envelope `certificate` stay null,
  `gate_eligible` is false, and the four authority flags stay false. Markdown renders the same sources and
  result. Synthetic inputs and their derived Claims remain Assumed; no affiliation or physical-truth claim is made.
- DESIGN (BD-341): the retrospective `track-record` payload retains `fmine.guidance.track-record.v1`; optional
  `--cohort-as-of` selects `fmine.guidance.track_record.v1` dated cohorts through `track_record_binding` and the
  Claim scoring path. Its digest binds evidence and computation; `anchor_id` and `certificate` remain null.
  Synthetic runs reject issuer, site and release selectors and may take an explicit date for the dated example.
  Dated summaries preserve missing original outcomes and separate later scores; retrospective summaries retain
  per-site histories and comparative populations. Exact normalized positions, rounding bounds and certified
  rational IID reference endpoints remain exact in JSON; any display approximation is marked.
- An issuer run's payload ends with `published_cutoffs` (BD-274), `fmine_metrics::cutoff::section` over
  `registries/published_cutoffs.toml` when that registry's `issuer` is the run's: the registry's sha256, the count
  of cut-offs reproduced, within input rounding and in conflict, and one row per cut-off. It is not in the state
  root, so the certificate is the same with or without it. No registry means no field; a registry that does not
  read, or a row that cannot be computed, refuses the run with `FMINE-REF-506` before any workbook is read. The
  synthetic lane never carries it.
- DESIGN (BD-274). An unbounded registered run can also read `registries/cutoff_definitions/<issuer>.toml`
  using the existing table-identities schema with only cutoff declarations. Its `source_cutoffs` appendix
  uses the report's byte-checked documents and agreeing readings. Each declared row retains the exact checked
  result and its Claims or its refusal. The appendix carries its own digest outside the workbook certificate.
  Issuance binds the definition bytes and all reported cutoff Claims. A `--through` report reads workbook vintages.
- A refusal carries `{code, exit_code, what, fix}` and a null payload.
- Field names are this crate's. Renaming them to FMT-ENV-1's (`v`, `event`, `node`, `anchor`, `data`) and
  bumping `schema_version` are open for the FMT-ENV-1 owner.

## 4. Invariants
### Surface API contracts and adapter invariants
- `OutputFormat`, `CliCommand`, `Envelope`, `NextAction`
- `run` (what `fmine` prints, and its exit code), `invoke`, `parse_args`, `execute_command`
- `forecast_journal::{Command, execute, execute_with_clock}`: the actual host-clock adapter or an explicitly
  injected clock capability for callers/tests. Trust in an injected clock belongs to its caller, not request data.
- `forecast_record::{Command, execute}`: a read-only adapter over exact frozen record bytes, explicit RFC 3161
  trust roots and registered original sources; numerical scoring delegates to `fmine-calib`.
- DESIGN (BD-334): `forecast_preflight::{Command, execute}` validates prepared `rules.toml`, `manifest.toml`
  and `forecasts.csv` through the existing parsers, complete-cohort and baseline-declaration checks.
  Declared manifest inputs must agree with their registry identity, publication metadata, size and source
  bytes. The information cut must leave time for a proof before the frozen deadline. The reported framed
  digests describe the exact supplied record bytes. No source attestation is inferred or authenticated,
  no future outcome is read, and no model or baseline values are recomputed. External timestamp proofs
  and issuance remain unverified; an existing receipt is not treated as evidence by this command.
- DESIGN (BD-067/BD-334): `forecast_candidate::{Command, execute}` exposes `forecast record build` with
  required rules, explicit `--model` (`pooled-quarterly-ratio-empirical-v1`,
  `seasonal-quarterly-ratio-empirical-v1`, `pooled-quarterly-change-empirical-v1`,
  `seasonal-quarterly-change-empirical-v1`, or `shrunk-quarterly-ratio-empirical-v1`), and an explicit UTC evidence cut. It uses
  the public source adapter and pure candidate kernel, retaining the complete live site/target population,
  exact model rows, actual decimal CSV rows, historical ratio/exclusion audits and canonical source Claims.
  JSON schema `fmine.forecast-record-candidate.v1` and Markdown label the draft uncalibrated and identify
  synthetic inputs. The receipt binds rules and registry bytes, source observations and the information cut.
  `--expect-receipt <digest>` rebuilds the candidate and checks it against a previously reviewed build digest.
  A changed digest refuses with `FMINE-REF-505` before returning candidate rows.
  The command writes no files and leaves attestation, timestamp proof, certificate and issuance absent.
  A missing or unusable required original release or point observation refuses instead of shrinking the
  candidate. Positive production observations remain required; supported cost targets also admit signed
  or zero printed live observations with verified ownership and no overlapping site status. The historical
  ratio pool still uses positive adjacent observations only. Negative live costs reverse the two tail products;
  the point remains the live cost times the pooled-ratio median. CSV decimal precision is explicit (0–12,
  default 6), with lower-down, upper-up, nearest-point rounding, point ties toward positive infinity and
  unsigned zero. The all-season model's exact bounds equal the persistence comparator before rounding; its median
  point is not evidence of independent skill. The output manifest preserves retrieval evidence separately
  from declared publication dates. `manifest_inputs_toml` supplies the consumed workbook input rows in
  the record manifest's syntax when all publication dates are present. The rows use the registered retrieval
  upper bound, which can precede the conservative availability bound. The export is null if a required source
  has no date. The reviewed author and contact declarations, attestation and time proof remain separate.
  The explicitly seasonal model selects positive adjacent historical transitions whose destination
  calendar quarter matches the common validated outcome horizon, including Q4-to-next-year-Q1.
  It retains the frozen live-site population and every required original source, observation and Claim.
  Seasonal pool JSON adds `seasonal_destination_quarter` and `off_season_pairs`; these pairs retain both
  endpoints, while unusable selected pairs remain in `excluded_pairs`. Markdown identifies the selected
  quarter and omitted-season audit count. An empty selected pool refuses without an all-season fallback.
  Model identity and the complete source corpus remain receipt-bound, including when models produce
  identical CSV values or a source affects only other seasons. The all-season candidate keeps its model fields,
  CSV and receipt encoding; the registered persistence comparator is also
  unchanged. Seasonal bounds can differ from that comparator and retain exact signed-cost ordering and
  outward decimal enclosure. The seasonal scope text makes no claim of seasonality, calibrated coverage,
  independent skill, attestation or issuance.
- DESIGN (BD-067/BD-076): annual public records support `cu_prod_100_kt` with `fy_minus_9m` and
  `c1_usd_per_lb` / `aisc_usd_per_lb` with `q4_qtd`, alongside the original gold targets. The shared
  `fmine_calib::record::TargetMetric` defines source units, guidance quantity and the required cost
  denominator. Candidate JSON names kt and the sold copper pound explicitly. Copper production outcomes
  subtract original Q3 nine-month totals from original Q4 full-year totals, retaining signed discrepancies;
  a printed Q4 production figure or later comparative cannot substitute. Copper cost outcomes use original
  Q4 printed rates, with no annual-minus-nine-month arithmetic. Issuer production guidance uses its own
  explicitly stated share to derive 100% production before subtraction. C1 requires
  `;c1=issuer-reported-per-sold-lb`, and copper AISC requires `;aisc=issuer-reported-per-sold-lb`;
  rates are never ownership-scaled. Wrong units, metric definitions, missing original evidence and
  pending readers remain unavailable or refuse as appropriate. These additional interpretations neither
  change existing frozen gold records nor create real issuer forecasts or external time evidence.
  Direct source controls live in `forecast_record_sources.rs`; the actual CLI candidate test checks
  record-parseable CSV and target metadata. The separately invoked OpenSSL test
  `copper_candidate_is_frozen_and_scores_original_outcomes_with_both_baselines` builds a synthetic
  candidate, freezes its exact CSV with local time receipts, scores it with original source Claims and
  both baselines, retains missing/excluded sites, and refuses changed frozen bytes. Its local TSA proves
  cryptographic plumbing only, not independent historical existence.
- `packet::{packets_from_report, ChallengePacket}`; immutable packet accessors, `validate`, `to_json`,
  `to_markdown`. The existing assurance engine computes the states; this module packages their evidence.
- `track_record_binding::{run, assess, assess_snapshot, synthetic, synthetic_as_of, TrackRecordInput,
  TrackRecordSnapshot, TrackRecordReport, TrackRecordRow, OutcomeAssessment, TrackRecordSummary,
  NO_CLAIM}` (BD-341). `run(root, issuer, site, through, as_of)` uses `fmine-public` loaders to check
  registered source bytes and the local two-reader transcription registry. Registered runs require complete
  agreement across the guidance namespace; optional price reader failures remain separate. `assess` performs
  the same projection over caller-supplied checked evidence and can retain pending guidance diagnostics,
  without establishing byte or timestamp authenticity.
  `to_json` emits `fmine.guidance.track_record.v1` with source Claims, original and later outcomes, distinct
  guidance vintages, pending/unsupported rows, sparse-data gate counts and a content digest. The digest
  commits to the selection, publication-date evidence, source/basis interpretation, outputs and limitations.
  `assess_snapshot(profile, transcriptions, claims, site)` returns only source-bound rows and pending or
  unsupported transcriptions; its internal unbounded date is never emitted as a user information cut.
  Both operators reuse `TrackRecordRow::to_json`; the dated report also carries the full input Claim digest
  and source mapping refusals. Rules version `guidance.track_record/2` exposes the certified rational
  `binomial_90_exact` interval beside its approximate display. `synthetic_as_of(date)` applies an explicit
  cut to the same invented fixture; `synthetic()` retains its fixed deterministic date.
  A canonical numeric source under the reserved synthetic issuer may remain Assumed/Unknown through its
  interpreted outcome and descriptive score; arithmetic never promotes its evidence state. The source Claim
  remains unchanged and parented in the score chain. Guidance targets retain their published-statement parent
  and publication metadata. Synthetic handling never applies to real issuers, placeholders or explicit negative
  evidence states and does not bypass identity, support, ownership, confidentiality, staleness or calibration checks.
  The binder rejects mismatched synthetic/issuer labels, mixed issuers and any non-public input before retaining
  rows. Unmatched document hashes and conflicting guidance readers refuse. Unusable, ambiguous, divested or
  partially withheld annual outcomes remain unresolved; later releases cannot erase the original reason.

## 5. Refusals

- DESIGN (BD-346.S5): `mirror --metric cash-costs|aisc|cost-of-sales` reuses the two-issuer verified
  document loader and exact evidence cut. It selects original `_100_usd_m`/`_attr_usd_m` rows and all
  named adjustment rows, retaining reader disagreements at selected locators. Exactly one original
  cost assertion per reporter is required. Every amount has explicit metal, denominator, allocation,
  credits, inventory, G&A, reclamation and accounting fields plus its own definition-page citation.
  Adjustments use `_<field>_adjustment_<100|attr>_usd_m`, retain the original definition and append a
  `target` treatment. The kernel requires both reporters' own source amounts for every applied layer;
  primary-metal, denominator and allocation differences refuse, and accounting layers apply only to
  cost of sales. Source tokens/readers enter canonical source Claims and the receipt. JSON includes
  complete source/derived Claim views and exact compatibility or separation; Markdown retains signed
  readings and citations. Arithmetic conflicts have exit zero; missing/changed documents, disputed
  readings and incompatible definitions keep typed refusals. No per-ounce rate, accounting
  reconciliation, disclosure authority or authentic partner-corpus acceptance is asserted.
- DESIGN (bd-xzvb.1). With all four reporter selectors absent, 2023–25 annual and 2025Q1–2026Q3 quarterly
  gold comparisons use both issuer registries and the dated pair. FY2023 needs the private historical
  workbook extension. The inclusive publication cut retains the workbook date inference. Production
  includes Barrick's 100% print. Kibali's two 45% interests stay unscaled. Newmont has no standalone
  Q4 10-Q and excludes Pueblo Viejo attributable sales (201). Unresolved NGM ownership in 2026Q3
  refuses (104). The NGM comparison tests a common operating scope conditionally and cites the
  workbook scope note. It cannot attribute a difference to Long Canyon.
- DESIGN (BD-346): The transcription route selects two distinct issuer profiles and explicit documents, without default
  partners, shares or asset boundaries. Documents-only profiles use the existing sources/transcription
  schemas and required `[[subject]]`; workbook consumers retain their no-workbook refusal. Selected documents
  must be `mda`, `aif` or `partner_filing`, with a `FACT: ` publication basis and a publication date between
  the reporting-period end and the requested as-of cut, inclusive. Registered byte/hash failures retain
  `FMINE-REF-506`/`505`; incomplete selected reader agreement retains `202`, including a differing quantity
  key at a selected locator. All supplied selected assertions participate; unrelated documents are excluded.
  Keys are `mirror_<asset_underscored>_<lowercase_period>_gold_produced_100_koz`, `_gold_produced_attr_koz`
  and `_ownership_percent`, replacing `gold_produced` with `gold_sold` for sold ounces. Entry periods are
  uppercase `YYYYFY`, `YYYYQn` or `YYYYHn`; numeric units are `koz`, ownership is an exact point in `percent`.
  Attributable inputs require a separately cited ownership row; full-mine inputs require no invented share.
  Every basis has the fixed grammar
  `<100%|attributable|equity>;perimeter=<slug>;members=<slug+slug>;valid=<YYYY-MM-DD/YYYY-MM-DD>;scope_page=<page>;scope_table=<label>;scope_row=<label>;scope_col=<label>`.
  Operation lists are complete and duplicate-free, both reporters' perimeter IDs and member sets must match,
  and validity covers the entire requested period. Scope locators reference the same checked document.
  The ownership row must match its attributable row's dated perimeter. Missing scope/share evidence refuses
  `104`; incompatible units, bases or non-point quantities refuse `105`; no calendar, perimeter or cost bridge
  is inferred. Quantity intervals retain closed half-last-place precision; exact ownership scaling and the
  independently checked feasibility/certificate come from `fmine_metrics::mirror`.
- DESIGN (BD-347): the explicit-time grammar never samples the host clock or trusts a journal head it just
  read. The existing host-clock grammar requires its separate `--trust-host-clock` declaration; flags from
  the two grammars cannot be mixed. Unpinned, stale, future or insufficiently bounded status is `unknown`, never permission to reuse.
  A historical `--as-of` result never grants current reuse. Check and recall emit metadata, not artifact bytes.
  Mutation keys are exact nonzero private binary files. Append uses a caller-supplied expected head under an
  exclusive lock; wrong keys, stale writers and invalid transitions cannot overwrite an artifact or journal.
  `assure issue` uses the same verified source projection and JSON envelope as `assure public`, including its final
  newline; its `--format` affects only receipt rendering. Inputs are bound separately from exact output bytes.
  Source errors retain their original refusal.
  For `assure issue`, build revision is embedded by `build.rs`; a dirty build is marked and an unknown or
  unrelated enclosing-repository revision refuses issuance. The opened Linux `/proc/self/exe` image is
  hashed with BLAKE3, preserving identity across pathname replacement. DESIGN: executable hashing streams
  through a fixed-size buffer and verifies the opened file's exact metadata length, including an EOF check.
  Report-artifact byte limits do not constrain the executable; empty, shortened or growing images refuse.
  Platforms without a supported executing-image handle refuse this command with `FMINE-REF-202`.
  A runtime checkout cannot relabel an installed executable. For `assure issue`, no supplied revision, Claim list
  or artifact digest substitutes for the producer's verified report. Owner-key possession is local release capability,
  not a human signature, disclosure clearance or an independent time proof.
  New-report issuance routes share `reliance_binding` for the exact envelope, Claim closure and input manifest,
  and use `Journal::issue_bytes`; `reliance reuse` and `reliance export` use `Journal::export_current`. This preserves
  cross-command artifact identity, private create-new writes, parent-directory synchronization and journal
  locking throughout the status check and copy. Shared record rendering labels revision evidence as
  recorded; only the immediate `assure issue` receipt attests build-time capture.
- **Exit 0:** ok.
- **Exit 2:** a usage error with no refusal code. This covers:
  - an unknown verb or flag, a surplus word, or a flag the verb does not take (none is ignored);
  - a missing `--issuer`;
  - an unregistered issuer (no `registries/sources/<issuer>.toml` in the workspace);
  - a malformed `--through` bound, or `--through` with `--synthetic`;
  - `--issuer` together with `--synthetic`.
- **Exit 3–8:** the catalog refusal's own exit code. For example, `FMINE-REF-506` (exit 5) means a registered
  file is missing or unreadable, and `FMINE-REF-505` (exit 8) that one is altered.
- **Exit 5, no envelope** (BD-112): stdout could not take the envelope (a closed pipe, as under `| head -c 1`,
  or a full disk). `fmine` writes one line to stderr and exits 5, the I/O-error code, instead of panicking
  with exit 101. Exit 1 is never emitted.
- `claim show|why|trace <id>` resolve public Mine Stats and AISC Claims by re-reading the registered, hash-verified workbook
  inputs (BD-332.S3, BD-115). It returns the semantic key, both stored and displayed text, ownership and
  status evidence, and the source locator/digest. Mine Stats uses its direct reader; AISC uses the existing
  assurance projection. Exact IDs emitted by `assure public --synthetic` also resolve by rebuilding that
  existing fixture projection; their evidence remains synthetic, and no real claim is replaced by one.
  No view creates a parallel claim store. An invalid or absent id refuses with
  `FMINE-REF-201`; missing or altered source files retain
  their typed input refusals. Source assertions remain issuer assertions and are not decision-ready.
- DESIGN (BD-115): an explicit `--issuer` or `--synthetic` selector rebuilds that source projection after verifying every registered
  workbook's size and SHA-256. Its `fmine.claim_read.v1` payload includes the original keyed Claim, lane,
  `claims_digest`, staleness and calibration-failure flags, and whether a decision UU term exists. The envelope
  carries the original ledger anchor and state root; the separate projection digest binds interpretation.
  Selected `why` and `trace` views add their inspection object to that same payload. Their next actions retain
  the issuer, through bound or explicit synthetic selector. A Claim absent from the selected snapshot refuses
  with `FMINE-REF-201`, without searching another lane. Source failures retain their original refusal.
  This is a current projection read, not a durable historical store or a decision-calibration claim.
- `why` delegates to `fmine_public::key::inspect::why_json`. It calls `Claim::color`,
  `verify_uu_slot_for_decision` and `verify_export_clearance(Public)`, preserving their typed refusals in
  the successful inspection payload. The decision result is scoped to the color and UU guards used by
  `DecisionCard::build`, not a completed decision or authority grant. Actual UU terms are shown; an absent
  term, calibration assessment, decision context or flip margin is never invented. Infinite estimated
  dispersion is represented as `null` with `dispersion_status: unbounded`, not as zero. The recorded stale
  flag is shown separately from freshness, which has not been assessed by a clock or dependency replay.
- `trace` delegates to `fmine_public::key::inspect::trace_json`. Public projection leaves carry exact
  artifact paths, SHA-256 digests and cell locators, plus matching registered source URLs and release metadata.
  Built-in synthetic anchors have no invented registry row. Parent IDs remain explicit and unresolved if
  supplied: the trace is then partial and never claims a complete derived provenance DAG. Both views return
  the unchanged canonical Claim alongside their explanation and link to the other inspection commands.
- Claim kinds not produced by the registered public projection refuse; the verb never
  fabricates a claim.
- `doctor` refuses `FMINE-REF-506` when the registries cannot be read, and so does bare `fmine` triage.
- DESIGN (BD-349): challenge packets cover visible AISC states ii–v, Mine Stats states iii–v and infeasible
  joint components, preserving each finding's original state, operands, Claim references, source hashes,
  certificates, alternatives and missing-fact request. Source resolution or operand mismatches refuse.
  Packet ids bind their content, and `packet_set_sha256` binds the deterministic ordered set separately from
  the unchanged assurance root. `human_check` is null and external use is hardwired false; generation cannot
  manufacture review or identify a culprit from a sign-flip witness or correction alternative.
  - DESIGN (BD-349.S3). The Markdown brief lists hidden worksheet exceptions (ii–iv) separately,
    with their exclusion reason, cell locator and workbook digest. They correspond to
    `assure public`'s `hidden_scope.exceptions` and contribute to neither packet count nor packet digest.
  - DESIGN (BD-349.S2). For a disputed footing, `other_printed_evidence` compares each available printed
    cost rate on ounces sold with the printed numerator and its line-sum alternative. It binds the rate,
    ounces, both numerators and the counted lines to one release, sheet and subject column. A TCC
    alternative reaches AISC only through an independently agreeing AISC footing. The exact closed-box
    tests report rounded-once and component-sum fits separately. Markdown ranges round outward. These
    are unscored inferences. They change neither the original certificates nor the source state root.
  - Unresolved Mine Stats/AISC vintage changes and ownership or ambiguous-release conflicts also produce
    packets. Each finding retains first registered, immediately previous and current canonical Claims,
    both comparison states and any verified disclosure note. Grouping keeps period, unit, ownership,
    scope and line occurrence distinct. The builder recomputes each document family's comparison once
    from canonical Claims, refusing forged verdicts, predecessor chronology or disclosure metadata.
    Disclosed-only changes, unchanged/first/single appearances and non-comparable scope boundaries remain
    in the assurance report without becoming challenges. No vintage is selected as true; silence means
    no applicable note in registered documents. Packet IDs and immutable draft restrictions apply unchanged.
  - `identity_transition` packets cover exceptional adjacent AISC identity histories, including corrected,
    broken and reclassified calculations with unchanged printed operands. The builder recomputes the histories
    from canonical Claims and the original identity ledger, rejecting forged states, classifications or chronology.
    Both original appearances retain their states, certificates, operands and source Claims. An ambiguous earliest
    release has `first_registered: null` and every `earliest_registered_assertions` entry is retained. Closing
    requests name both compared locators and the missing rule or evidence; the transition itself assigns no
    disclosure classification. Persisted and single-vintage histories add no transition packet.
  - `mine_stats_identity_transition` packets cover exceptional Mine Stats identity histories through the same
    `assure challenges` command. The builder recomputes the complete projection from canonical Claims and the
    original ledger, including counts, bindings and registered subject labels. Findings retain earliest sources,
    the previous bound identity, current identity and all intervening ambiguous source assertions. Ambiguity
    before or at the earliest bound appearance leaves `first_registered` null; ambiguity between appearances
    prevents a persistence or correction conclusion. Recorded missing inputs and typed refused/unresolved
    states remain visible; absent source bytes or altered operands refuse export. The transition supplies no
    issuer pass score or disclosure classification.
  - `transcription_conflict` packets preserve agreed PDF assertions with page/table/row/column locators,
    raw tokens, exact decimals, units, basis, period, reader roles and checked document metadata. The exporter
    recomputes the registered rounding-convention comparison and checks the retained conflict population.
    A mismatched quantity context is reported as such, never as a numerical issuer discrepancy. Truncation
    remains among the candidate conventions; nearest-rounding failure alone does not establish a conflict.
    The packet digest binds this evidence separately from the workbook ledger root. Reader agreement does
    not supply the packet's independent human review. Quarter-bounded assurance runs retain their existing
    behavior of excluding PDF transcriptions; the unbounded issuer run includes the local registry when present.
- DESIGN (BD-342): guidance delegates acquisition to `fmine_public::guidance` and arithmetic to
  `fmine_metrics::guidance`. Its payload digest binds the cited inputs and explicit scenario. `anchor_id` and
  `certificate` remain null because this is not a registered forecast or ledger snapshot. Missing two-reader
  guidance, incompatible ownership/support, future evidence and unusable sales refuse; synthetic evidence is
  available only through the explicit synthetic lane.
  Signed and zero net AISC, including zero-crossing rounding intervals, are admitted under the unchanged
  explicit gold/copper cost definition. YTD and historical spending bounds use exact four-corner products;
  physical production stays nonnegative and every sales interval stays strictly positive. The quarterly
  solver retains each signed cost/sales wedge and independently checks any completion witness.
  T1 output retains exact source-quarter/replay-quarter points and checked exclusion certificates under the
  separately declared sales scenario. No usable historical window remains T3. Markdown retains exact fractions
  when a decimal would round, labels display approximations and escapes source text; it never adds authority.
  The independent `technical` section renders a T2 production-only comparison when registered, agreed
  same-period technical inputs exist; otherwise it retains a typed T3 reason without hiding the requirements
  or history. Declared upper bounds, plan and nameplate scenarios remain distinct. Exact input limits,
  scenario production ceiling, optimistic required grade, evidence classes and page citations survive both
  JSON and Markdown. The historical tier is labelled separately; neither technical non-exclusion nor a
  historical witness establishes joint technical production/cost feasibility.
  Optional `--capacity-document` binds a selected registered `technical_report` through
  `guidance_capacity`: verified bytes, publication at/before the cut and two agreeing readings for the same
  mine and remaining months. Source checks select its three capacity roles within the named document while
  retaining every reader at each selected locator; unrelated technical inputs cannot block that comparison.
  The full-mine gold limits must explicitly state maximum remaining dry feed,
  grade and recovery, with exact units and `100%;bound=explicit-upper;metal=gold` basis; ordinary averages or
  annual nameplate values do not qualify. DESIGN (BD-342): copper declares the analogous
  `100%;bound=explicit-upper;metal=copper` basis, with `head_grade_percent` in `percent_dry_mass`
  alongside dry Mt and recovery percent. Grade and recovery convert to distinct copper fraction types;
  the exact production ceiling is in kt and the required grade is a fraction of dry feed mass.
  The adapter delegates ceiling and required-grade arithmetic to
  `fmine_metrics::capacity`. The T2 result is a production-only exclusion test; NotExcluded supplies no
  feasibility witness or probability. Its Claims retain source anchors and interpretation. A composite digest
  binds both the arithmetic/history and capacity reports; the envelope still has no authority certificate.
- DESIGN (bd-srqc): recovery delegates source acquisition and selection to `fmine_public::recovery` and
  fitting/projection to `fmine_metrics::recovery`. The public path needs registered, byte-verified PDFs,
  agreed local historical/ownership transcriptions and verified workbook Claims. Missing model inputs
  refuse with `FMINE-REF-201`; document disagreement, source failures and incompatible support retain
  their typed refusals. With valid training, unusable quarters remain explicit refused rows in an otherwise
  successful report. The explicit synthetic selector runs invented inputs through the same adapter/kernel.
  `--synthetic` is exclusive with `--issuer` and `--through`; recovery accepts neither `--site` nor `--as-of`.
  The existing `assure public --through` path continues to skip PDF transcriptions, independently of
  the dedicated recovery command's retrospective workbook bound.
- DESIGN (bd-srqc): optional repeated `--price NAME=USD_PER_LB` declares one to sixteen distinct
  constant nominal price scenarios. Names use 1–64 ASCII letters, digits, dots, underscores or hyphens;
  prices use nonnegative plain decimal syntax, including zero. Duplicate names, unknown options,
  repeated source selectors, spare positional arguments, exponents and unavailable exact arithmetic
  refuse. Scenarios sort by name, preserving byte-identical reruns across argument order. Source selection
  and both recovery models remain unchanged; `fmine_metrics::recovery::sensitivity` applies the exact
  statutory pound/gram conversion to the signed copper difference on its original full-site quarter.
  Prices are explicitly Assumed declarations, not market observations, and no expected price, FX,
  annualization, recoverable production, revenue, profit or monetary downside is inferred. Unit tests and
  `xtask/tests/public_recovery.rs::cli_contract` check exact points, every bound, retained source/parent
  identities, invalid arguments, changed scenarios and the actual binary with independent Python fractions.
- DESIGN (BD-345): lint bounds its local UTF-8 draft read, verifies the selected sources once, and delegates
  workbook findings to `fmine_public::lint`. Its certificate identifies the source assurance snapshot; the lint
  payload separately binds the draft and canonical Claim population. Only number spans and findings are
  emitted, never the draft's full prose. Drafts are never written or sent over a network. A completed check
  exits zero even when findings report mismatches; invalid syntax is exit two and source failures retain
  their typed refusals. Explicit `--discover` delegates uncited equalities to the public discovery engine;
  existing links retain their cited checks. Multiple semantic matches are exposed and never resolved by the
  draft's amount. The selected source snapshot is verified in either mode; supported discovery grammar is
  not a general-prose accuracy claim.
- DESIGN (BD-345.S4): `lint --issuer <issuer> --as-of YYYY-MM-DD` adds a dated public-record companion
  report without changing the equality assessment. Optional source publication dates and their cited
  FACT/INFERENCE bases come from the same single registry parse as the numerical source projection.
  Earliest means earliest matching dated registered assertion. Every finding retains exact canonical
  source Claims, byte spans, locators, file hashes, date bases and rejected or later evidence. Ambiguous
  attributable shares stay unresolved even when one amount matches. Unknown publication dates remain
  unknown; retrieval dates never establish publication. Changing dates or their basis changes the report
  digest while the numerical Claim remains unchanged. JSON and Markdown retain both assessments, and
  neither grants disclosure permission or a regulatory-compliance claim. Synthetic/unknown evidence cannot
  become a public disclosure assertion.
  `lint_publicness` also delegates Q2 = H1 − Q1, Q3 = 9M − H1 and Q4 = FY − 9M to the exact
  `fmine_metrics::roll_forward::quarter` kernel for gold production/sales (`koz`) and copper production (`kt`).
  The shared equality target binds the original draft's subject, metric, year, unit and ownership syntax;
  no target-period Claim is invented. All relevant cumulative candidates retain their provenance. Only
  dated, usable public issuer Claims available by the cut can supply values, and every admitted pair must
  share explicit normalized ownership, occurrence and registered perimeter. Missing display precision,
  placeholders, changing scope, incompatible bases and conflicting vintages cannot establish a derivation.
  Closed displayed-number intervals propagate exactly; rates are excluded by the typed quantity API.
  The `derivation` object retains every pair and exact enclosure, input evidence and the new-information
  warning. `derivable` never overrides a direct disclosed or contradictory assertion. Derived values
  remain arithmetic assessments rather than new issuer Claims, forecasts, calibration or disclosure authority.
  `lint_publicness::sums` additionally binds complete Q1/Q2 sums for H1, Q1/Q2/Q3 sums for nine months,
  and Q1/Q2/Q3/Q4 sums for FY
  to `fmine_metrics::public_derivation`. The same extensive quantity, source-admission and dated-cut
  constraints apply. Exactly one eligible source is required per quarter; competing vintages stay
  ambiguous without selecting by their amounts. Unusable operands with unknown publication dates
  block the derivation; only positively post-cut operands may be excluded before usability checks.
  The `quarter_sum` object retains every candidate, exact bounds, canonical interpreted input Claims,
  derived Claim bodies and source ancestry. Its full enclosure must fit the draft's displayed interval
  before `derivable` is reported. Direct disclosures and contradictions retain priority, while missing
  quarters, unknown dates, insufficient precision and arithmetic refusals remain visible. These Claims
  establish arithmetic over source assertions, never an additional issuer disclosure or permission.
  DESIGN (bounded BD-345.S4): `lint_publicness::ownership` binds one dated full-mine or attributable production/sales
  amount to printed ownership witnesses from that exact source vintage, subject, period and perimeter.
  It delegates conversion in either direction to the Claim-typed exact metrics kernel. Inverse conversion
  requires the amount's declared share to match every witness and retains its own printed basis as evidence. The
  `ownership_scaling` object retains every candidate, admitted amount/share Claims, exact enclosure,
  derived Claim and refusal; same-fraction witnesses keep their individual ancestry. Competing amounts
  or conflicting shares stay ambiguous, and future, undated, unusable or registry-corrected witnesses
  cannot authorize scaling. The full enclosure must fit the draft precision; direct disclosures and
  contradictions retain priority. Scaling of intensive rates remains unsupported. Source-to-command
  and kernel regressions live in `xtask/tests/public_lint_derivations.rs`; share-parser boundary regressions
  in `xtask/tests/public_key_contract.rs` keep 0.100% distinct from 100% and reject 1100%.
  DESIGN (bounded BD-345.S4): `lint_publicness::rates` derives gold AISC and explicitly by-product TCC
  per sold ounce from a unique same-source, same-table, same-column US$M numerator and attributable koz
  denominator under the declared identity family. The exact kernel computes `1000*N/Q` over each
  independently printed integer or decimal operand's half-step box; the complete denominator box must be positive.
  The `cost_rate` result retains its formula and identity basis, exact draft/result intervals, both original
  operands and a derived Claim whose evidence is no stronger than either source. A declared interpretation
  never changes a printed ownership assertion. Signed numerators remain signed; competing, undated,
  unusable or incompatible operands cannot establish a derivation, and direct disclosures retain priority.
  A separate copper identity derives AISC, C1 and cost of sales `USD/lb` as `N/Q` from explicitly registered detailed
  `Costs ($ millions)` numerator rows and `Sales (millions of pounds)` in the same table column. Both copper
  operands require identical explicit ownership; no mass or ownership conversion is inferred. JSON and
  Markdown preserve the metal-specific formula, unit, family and all source evidence. Gold cost of sales
  separately uses detailed Mine Stats `Costs ($ millions)` and `Sales (thousands of ounces)` rows from
  the same file, sheet and column, with identical explicit printed ownership on both operands. Its
  `cos_per_oz` family uses `1000*N/Q` and admits full or attributable figures without scaling either.
  Gold AISC-reconciliation cost of sales also admits an explicit same-release site ownership bridge.
  The existing AISC owner authenticates the source title, attributable ounces, printed ownership and
  formula footnote. Nonzero operating NCI selects the confirmed share as numerator factor; explicitly
  zero operating NCI preserves the printed numerator. Sustaining NCI never changes this factor. The
  original numeric Claims remain unchanged; an interpreted numerator Claim retains their parents,
  evidence, UU terms and all dated basis-witness anchors. The exact kernel evaluates `1000*f*N/Q` with
  each amount's displayed half-step interval. JSON and Markdown expose the factor, rule, original
  operands, interpreted Claim, witness text, publication dates and source hashes. Missing operating NCI,
  mixed regional ownership, comparative-period ownership and ambiguous or unavailable witnesses refuse.
  Share scaling requires a complete supported affirmative formula statement, with only recorded heading,
  footnote-marker and clause forms. Recognized same-rate denials, ownership/basis/applicability exceptions
  and unsupported formula qualifications refuse with exact note locators; case/whitespace-identical repeats
  remain admissible. Unrestricted source prose and cross-cell references are outside this interpretation.
  Unresolved ownership, co-product rates and produced-metal denominators remain outside these rules.
  Synthetic XLSX regression
  cases exercise the source-to-command path; they do not establish actual issuer numerator coverage.
  Every public-record source now retains its keyed projection and checked canonical Claim companion, binding
  UU terms, parents, supersedes and recorded flags even when the numerical Claim ID is unchanged. Canonical
  export failures remain structured refusals. Generic Claim inspection and typed recovery codecs live with
  their owning Claim/metrics crates; the CLI retains source selection and domain-specific interpretation.
  DESIGN: direct-publication and cumulative-difference checks retain conflicting copies of one Claim ID
  in deterministic order and mark every copy unusable. A stale, differently supported or different-UU copy
  cannot disappear through ID deduplication. Exact duplicate bodies deduplicate normally, and an independent
  dated assertion may still establish a disclosure while the conflicting identity remains visible.
  Both modes include processed/head grade (`g/t`, `grams per tonne` or percent) and whole-site recovery
  (percent), with explicit subject, dated period and ownership. Percent-format fractions use the source's
  displayed percentage-point interval while retaining the stored fraction. Bare/mined grade and circuit recovery
  remain outside the workbook discovery grammar. Reserve replacement requires the explicit source-bound
  companion described below. Copper C1 requires explicit per-pound-sold
  and `US$/lb` or `$/lb` tokens; copper production requires `kt`. C1 does not inherit gold TCC's credit
  convention, and historical site production in millions of pounds remains unchecked.
- DESIGN (bounded BD-345.S3/BD-063): `lint --issuer <issuer> --as-of YYYY-MM-DD
  --reserve-bindings <bindings.toml>` adds a separate reserve-replacement assessment using the same
  authenticated annual selectors and exact Claims as `reserve replacement`. Each standalone equality
  must name the company, attributable gold or GEO basis, complete annual window, exclusion of acquisitions
  and divestments, and backtick-quoted definition; GEO also names its registered deck definition.
  Cited mode requires the cumulative derived Claim ID. Discovery retains all definition/window matches,
  including refused series; multiple matches stay ambiguous even when their amounts agree. The entire
  exact source rounding enclosure must fit the draft's printed half-step interval before `verified`;
  disjoint intervals mismatch, and overlap alone leaves precision unestablished. Approximate prose and
  missing semantic qualifiers stay unchecked. JSON and Markdown retain the complete source report,
  canonical Claims, annual decks, source hashes, reader roles, publication cut and local source refusals.
  The shared loader also keeps the standalone command's output unchanged. Neither result authenticates
  the issuer assertion, classifies reserves or permits disclosure. Invented source-to-command regressions
  in `xtask/tests/reserve_replacement_report.rs` cover both metals, cited/discovered checks, competing
  series, exact rounding, pending readers, byte mutation, future publication and issuer rebinding.
  Real issuer coverage and the broader BD-345/BD-063 gates remain open.
- DESIGN (BD-345.S4): `lint --as-of` also supplies an independent `forward_guidance` assessment for a
  standalone line explicitly marked `forecast` or `guidance`, with one equality, registered site, fiscal
  year, ownership basis and unit. Gold/copper production, gold/copper AISC, TCC and C1 reuse the canonical
  guidance transcription binder. The latest matching publication at or before the cut supplies the
  comparison; same-date ties, distinct attributable shares and pending readers remain unresolved.
  Draft point/range endpoints are compared exactly, with no implied probability or rounding tolerance.
  Canonical source and interpreted Claims, ancestry, date basis, hash and page locator remain in the report.
  Guidance is selected by quantity and date before document bytes are read. Its source failures remain
  local findings and cannot discard the workbook equality result. A document-only registry is supported;
  it emits no workbook state root, authority anchor or certificate. Pending readers conservatively block
  the same quantity even across other years or ownership bases. Unrestricted prose, explicit share syntax,
  real issuer coverage and disclosure permission remain outside this predicate.
- DESIGN (BD-343): forecast assessment replays transcript rows in their supplied order using the existing
  calibration kernel. No alternate scoring formula, default time proof or hidden denominator is introduced.
  Saved assessment rows enforce the kernel's sealed-cut rules across replay. Both envelope authority fields
  remain null: transcript and assessment digests identify content, not a durable authority ledger or an
  external timestamp. The adapter does not verify supplied source citations or issue a forecast.
- DESIGN (BD-047/BD-048): transcript and live journal registration also accept `kind = "empirical"` with
  `samples` as a quoted comma-separated list of one through 4096 finite numbers. Samples have uniform
  weights, repeated values retain their mass, and original order remains in the frozen identity. JSON retains
  every sample and names the inverse-ECDF quantile convention. CRPS, central interval scores and missing-member
  completion bounds come from the calibration kernel; no Gaussian fit or interpolation is introduced.
  Registered gold/copper source resolution and immutable assessment retrieval use the existing target and
  receipt checks unchanged. The 64 KiB live operation limit applies independently of the sample-count limit.
  This representation is univariate and supplies neither joint-realization semantics nor calibration evidence.
- DESIGN (BD-047/BD-048): `kind = "weighted_empirical"` also freezes a matching `weights` list of
  positive exact decimal or numerator/denominator probabilities. The complete mass must sum to exactly
  one; invalid, missing or overflowed weights refuse without normalization. JSON preserves every atom
  and its reduced rational weight. CRPS and central intervals use the full supplied distribution, and
  unresolved members remain in completion bounds. Weighted inverse-CDF levels interpret policy alpha
  through its canonical shortest decimal spelling, so alpha 0.2 uses exact 1/10 and 9/10 endpoints.
  The kernel retains original atom order in the identity and sorts only for evaluation. Discrete
  intervals do not assert exactly nominal coverage or qualify for the continuous coverage monitor.
  Durable registration uses operation v13, with or without prospective metadata; v1-v12 cannot admit
  this new kind. Existing payload encodings, operation meanings and saved assessments stay unchanged.
  Direct controls: `crates/xtask/testdata/weighted_forecast_journal_contract.rs`.
- DESIGN (BD-076): `forecast record score` binds the manifest, forecast CSV and rules to their exact framed
  SHA-256 digests and verifies both timestamp signatures through `fmine_io::forecast::timestamp`. Complete
  proof intervals enforce rules-before-record, the frozen registration deadline, the scored-year boundary
  and the explicit assessment cut. Trust roots are caller-selected and fingerprinted; a successful signature
  check does not grant public authority to a local root. This path does not weaken xtask's compiled root pins.
  `record.freetsa.tsr` is accepted when `record.tsr` is absent. The scorer admits `rules.freetsa.tsr`
  when it verifies under the selected roots and supplies an earlier rules proof where the canonical
  one cannot. Optional `tsa_chain.pem` supplies untrusted intermediates to both verifications.
  Original FY-minus-nine-month production retains signed residuals; unit costs use Q4 QTD values directly.
  Source hashes, exact displayed values, raw tokens and canonical Claims remain bound to the report.
  Guidance uses the latest pre-cut publication and two-reader agreement; fixed Q3/history benchmark inputs
  follow the frozen rule and may postdate the forecast cut. Their availability and manifest membership are
  explicit. Missing originals, unknown guidance and incomplete history retain the full cohort and named
  unavailable comparators. Only historical ratio pairs require strictly positive values; a printed zero
  point remains valid. Every mean in the paired comparison uses the same complete member set.
  Publication-date availability is bounded at end of day, with an explicitly labelled retrieval fallback;
  frozen source retrieval times come from the manifest. JSON and Markdown expose completion bounds, the
  conditional iid reference and rho sensitivity separately. The assessment digest binds record/rules hashes,
  proof metadata, source evidence and scores. All authority flags remain false, anchor/certificate stay null,
  and no sample size promotes the descriptive report to a calibration claim.
  Markdown retains every frozen member in a per-target table with its exact point, interval, outcome,
  named baseline bounds, publication status and paired membership. Missing values carry explicit reasons;
  signed and zero values retain their declared units, and the point is never reconstructed from the bounds.
- DESIGN (BD-067/076/334): explicit `quarter_qtd_nowcast` rules support post-quarter, prepublication
  candidates and authenticated record scoring. Every target shares the mode; the frozen rules declare
  quarter-end `nowcast_from_utc`, a later proof deadline, and the earliest outcome release with a stated
  basis covering preliminary announcements. The full authenticated record proof follows its post-quarter
  information cut, meets that deadline, and strictly precedes every registered original workbook/HTML
  publication day. Retrieval time cannot establish nonpublication. Missing publication facts refuse;
  missing outcome bytes remain unresolved in the original scoring denominator. Candidate and assessment
  schemas identify nowcasts separately from advance forecasts and disclose the release declaration's
  unverified status and registry-completeness limitation. Existing ordinary forecast timing stays strict.
  The legacy xtask verifier directs this mode to `fmine forecast record score`, which enforces the original
  publication checks. No author attestation, external timestamp, release-calendar completeness or issued
  forecast is fabricated by candidate generation. Parser, source, proof and actual CLI controls live in
  the existing quarterly-record and forecast-candidate suites.
- DESIGN (BD-067/076): a separate `quarter_qtd` record uses the original next-quarter QTD value for
  every supported gold/copper production or sold-metal cost target. A common frozen persistence point
  determines the quarter, including year rollover. Quarterly guidance must name that exact period;
  annual guidance never substitutes. Original releases, matching pre-cut guidance, missing members,
  source hashes and exact printed precision retain the existing scoring policies. Mixed annual/quarterly
  outcomes, conflicting points and a complete timestamp interval reaching quarter end refuse. The JSON
  adds `outcome_quarter` only for these records. The annual FY2026 rules, frame tags and output fields
  retain their original interpretation. The xtask record verifier and scorer enforce the same quarterly
  proof boundary and original-QTD source policy. This extends the protocol without issuing any actual
  forecasts, providing an external timestamp or establishing calibration.
- DESIGN (BD-344): `--provenance` reads a strict `fmine.forecast-provenance.v1` bundle, binds exact forecast
  IDs, and checks every cohort member's complete declared ancestry at its registration time. The scoring
  `--as-of` time cannot admit later evidence. Forecast roots must be derived, name inputs and have a performed
  time equal to registration. Availability and cell/sequence anchor checks delegate to `fmine_claim::dag`.
  Source observations may add `physical_valid_from`, `physical_valid_through` (inclusive UTC endpoints) and
  `collected_at` together. The four-time constructor checks collection against both availability and recording.
  Each forecast lists its source observations with their supplied timestamps and ledger coordinates, or a null
  stamp for older bundles. The bundle SHA-256 binds the full stamps. The cone digest covers decision visibility.
  Missing members, missing times/parents, cycles, backdating and future ancestors refuse. Future-input
  refusals include structured frontier nodes and shortest paths in the envelope payload, without a score
  report. Successful payloads bind the bundle's SHA-256 and each cone digest. Without a bundle the status
  is `not_checked`; the CLI always reports generator replay as `not_performed`. Supplied metadata remains
  unauthenticated evidence. The pure replay API is a separate caller-mediated operation.
- DESIGN (BD-341): `track-record --as-of` delegates source selection to `fmine_public::guidance::track_record` and
  all scoring to `fmine-calib`. The explicit calendar-date cut prevents an implicit wall-clock information
  set. The payload digest binds guidance, source Claims, selection and results; the envelope's authority
  anchor and certificate remain null. Only the earliest registered agreed guidance per subject, metric,
  fiscal year and ownership basis enters each denominator; all revisions remain visible. First publication
  and comparatives are reported separately, and unresolved outcomes retain their members and reasons.
  Unknown issuers, empty sites, non-date cuts and conflicting selectors are usage errors. Source integrity
  and transcription failures keep their typed refusals. The explicit-cut schema is
  `fmine.guidance.track-record.as-of.v1`; the existing retrospective command and its synthetic lane retain
  `fmine.guidance.track-record.v1`. `--through` and `--as-of` are mutually exclusive; synthetic selection
  remains retrospective and accepts neither filter. Both real-source modes accept `--price-subject`.
  The explicit-cut report retains the base digest as `comparison_digest`; its top-level `digest` binds the
  base comparison and separately selected first-published/latest-registered price assessments in a framed
  `GTAP` version 1 encoding. Price documents are restricted to the same evidence cut; annual royalty Claims
  must belong to the corresponding selected outcome release. Required quarterly history ends at the last
  completed quarter within the declared 2024Q1–2026Q2 range; unavailable members remain explicit. Later price
  documents cannot change the earlier-cut result. The borrowed pricing view reuses the exact public selector
  and preserves canonical Claim chains without manufacturing replacement inputs.
- `robot-docs` lists every catalogue row as `{code, exit_code, status, summary}`, `status` being `active` or
  `proposed` (`docs/adr/ADR-REFUSALS-01.md`).

## 6. Determinism class
Every JSON envelope, `robot schema` document, `repair plan` digest, and delegated public/synthetic assurance run is byte-identical across reruns on identical inputs (`INV-010`). Local journal and segment commands read/write local files under advisory locks (`LockedFile`).

## 7. Evidence class of outputs
Preserves the delegated kernel's evidence class and knowledge state without promotion (`NL-1`, `NL-2`). Every envelope pins all four `INV-002` authority flags (`reserve_disclosure_claim`, `execution_authorized`, `geotechnical_signoff`, `regulatory_compliance_claim`) to `false` via one constant `FLAGS_JSON`.

## 8. Validity domain
Every failure is a usage error (exit 2) or a typed `Refusal` (exits 3–9). Unknown flags, unknown verbs, missing mandatory selectors, or mismatched `repair apply` plan digests refuse without mutating state. Depends strictly downward (`U → V/E/K/S1/S0`) on workspace crates including `fmine-ledger` for `FMT-SEG-1` verification and `F7` repair.

## 9. Oracles
- `tests/e2e_envelope.sh` (`PO-ADIT-1` envelope verification across verbs).
- `crates/fmine-cli/tests/*` and `crates/xtask/tests/cli_*` (including Python `Fraction` independent binary oracles for capital, decision, valuation, reserve replacement, mirror, and cutoff verbs).
- `fuzz/fuzz_targets/{cli,cli_run}.rs` (`PO-ADIT-4`).

### Declared gold and copper cost waterfalls (BD-064 / BD-333)

DESIGN (bd-064.1). `metrics waterfall --from-worksheet <file.toml> --to-worksheet <file.toml> --definition <registered-cost-id>`
evaluates two complete `fmine.cost-worksheet.v1` files and applies the signed additive bridge to the cost
receipts. Registered CashCost and AllInCost definitions use USD/oz with gold ounces sold, or USD/lb with
copper pounds sold. Both worksheets require identical issuer, subject, ownership, accounting basis,
primary-metal allocation, definition tag and included item/treatment sets. Enter an explicit zero for
a counted component with zero cost. Periods must be chronologically increasing, nonoverlapping and of equal duration.

Each component sums exact signed numerator contributions for one item and treatment. Its locator
explicitly identifies this aggregate; both original receipts retain all project, sale, cost and
excluded-input Claims. Net costs may be zero or negative. The `fmine.gold-waterfall.worksheets.v1` and
`fmine.copper-waterfall.worksheets.v1` payloads carry exact rational rates and bars in the applicable unit,
outward numeric enclosures, both worksheet hashes, the registry hash, both receipts, every component
dependency and a deterministic digest. Markdown shows the periods and bridge, followed by both receipts.
Reported-rate fields and gaps are null for worksheets, which supply declared costs and quantities.

The adapter preserves Assumed/Internal/uncalibrated evidence and all four false authority flags.
Worksheet decimals are exact declarations; numeric enclosures do not establish measurement
uncertainty, calibrated intervals, issuer-source authenticity or causal attribution.
`fmine-cli/src/waterfall/worksheets.rs` tests parsing and mixed-mode refusal;
`xtask/tests/cost_worksheet.rs` exercises known-answer bridges, signed costs, incompatible
populations, immutable evidence and repeated project contributions.

## 10. Known gaps
- DESIGN (BD-051, plan §10.5): `forecast journal investigate`, `resolve-investigation` and
  `rearm-investigation` persist owned cases under operation v18. Opening requires a saved, result-bound
  assessment and derives its original coverage/CUSUM first crossing, member and outcome digest.
  DESIGN (bd-1k70.1). For coverage cases, `trigger.at_first_crossing` replays the original hits
  only through the crossing. It shows the declared conditional null, support, assessment cut,
  interval, hit count, exposure, log evidence and threshold. Unrepresentable exponentials
  render as null. Later hits can lower the current statistic while the case retains the
  original crossing evidence. No new journal fields, authentication or retraining. Repeated
  views of the same alarm cannot create duplicate cases. The deadline, HYP-labelled alternatives and
  probe priority order are explicit declarations. Resolution requires the explicit `human_review = "human"`
  declaration, a role, rationale and evidence reference; identity and corrective-action completion are not
  authenticated. A resolved case can link to a distinct, newly frozen prospective cohort of the same monitor
  kind before any outcomes. Existing alarms, forecast records, calibration flags and saved assessment bytes
  remain unchanged. Pinned inspection renders the case, resolution and successor digests without reading a
  clock. `xtask/tests/forecast_investigations.rs` exercises the actual durable commands, clock boundaries,
  refused-write atomicity and operation-version checks. Spatial alarms, authenticated human authorization,
  automatically computed probe VOI and application of corrective actions remain separate work.
- `fmined` daemon HWMs, durable obligations, and Little's-law queue monitors are reported honestly as `"not_deployed"` in `fmine doctor` until the daemon lands (`WP-05`/`WP-06`).
- Bare `fmine` triage shows no live obligations, stale cells, refusal journal, gate thresholds or runtime
  budgets: they need `fmined`, an obligation registry or a gate registry. Its `not_covered` field says so.
- `FMT-ENV-1` wire field names (`schema_version`/`verb`/`payload`) vs plan §30.1 (`v`/`event`/`node`/`anchor`/`data`) remain open under `BD-111`.
- Complete `GATE-BULL-01` corpus acceptance and FY2026 forecast timestamped record issuance remain open.

## 11. Public API
- `OutputFormat`, `CliCommand`, `Envelope`, `NextAction`, `run`, `invoke`, `parse_args`, `execute_command`
- bare `fmine` triage, `doctor` (`fmine doctor [--segment <file-or-directory>]... [--journal <path>]... [--obligations <file-or-directory>]... [--emit-clearance <new-path>] [--hwm <cell>=<seq>]... [--little-queue ...]... [--socket <fmined.sock> [--fmined-bin <path>]]`), `robot` (`fmine robot schema [target]`), `repair` (`fmine repair plan|apply ...`), `robot-docs`
- All delegated surface modules (`assure_report`, `capital`, `compare`, `cost`, `decision`, `forecast`, `geo`, `guidance`, `html`, `investment`, `issued`, `lint`, `mirror`, `packet`, `pit`, `plant`, `recovery`, `reliance`, `reserve`, `schedule`, `tables`, `track_record`).

## 12. Proof obligations
- `PO-ADIT-1`: `Envelope` pins all four `INV-002` flags `false` (`tests/e2e_envelope.sh`, `test_po_adit_1_golden_every_verb`).
- `PO-ADIT-3`: `repair apply` refuses any mismatched `plan_digest` (`FMINE-REF-505`, exit 8) with zero bytes written, archives full original torn bytes before truncating, and re-verifies from byte 0 (`repair::tests::test_po_adit_3_repair_plan_and_apply_on_torn_segment_and_journal`). Evidence goes through `fmine_ledger::verify::retain_repair_evidence` for segments and journals alike: a retry after a crash keeps an archive that already holds the same bytes, and a different file, a symbolic link or (on Unix) a hard link at the evidence path is refused (`FMINE-REF-505`) with the target untouched. `repair plan` refuses, and never truncates, a last record written whole that does not verify: a segment frame with a readable length prefix, or a newline-terminated journal line, whose frame CRC verifies, such as a duplicated record or a newer record version (`repair::tests::test_f7_journal_repair_refuses_a_whole_final_line_it_cannot_verify`).
- `BD-116`: `robot schema` emits Draft 2020-12 JSON Schema pinning all four `INV-002` flags `const: false` and enumerating live `CATALOG` refusals and `registries/verbs.toml` (`robot::tests::test_robot_schema_emits_all_targets_pins_inv_002_and_includes_live_catalogs`).

### Detailed command proof controls (`PO-*`)
- FACT (BD-345.S4, `xtask/tests/public_lint_derivations.rs`): actual minimal workbook bytes and registered
  source metadata exercise quarter differences, exact displayed rounding, all competing vintages, date cuts,
  unknown dates, tampering, signed/zero/placeholder behavior, direct contradictions and ownership/perimeter
  admission. JSON and Markdown preserve the source Claims and warning; authority flags remain false.
- DESIGN (BD-346, `tests/mirror.rs` and `xtask/testdata/mirror_oracle.py`): documents-only synthetic reporters
  exercise registered byte and reader
  verification, exact common intervals and point contact, checked witnesses/minimal conflict sets, 45%+45%
  ownership, physical zero, scope/date/unit refusals, isolated optional sources and same-named partner files.
  Python's standard rational arithmetic independently checks serialized normalization, witness equations and
  minimal interval conflicts. Real-binary JSON/Markdown, false flags, canonical ordering and evidence-bound
  digests are exercised without claiming real partner-filing coverage.
- FACT (BD-347, `tests/reliance_lifecycle.rs`): real-binary synthetic workflows cover issuance, exact ordinary
  report bytes, multiple recipient roles, pinned checks, recall, withdrawal, supersession and current retrieval.
  Wrong keys, stale writers, unsafe trust, altered registered workbooks and existing destinations refuse while
  preserving evidence. Withdrawn and superseded bytes still authenticate but cannot pass current reuse.
- `PO-CLI-1`: `assure public --synthetic` exits 0 with `lane` `synthetic`, `gate_eligible` false and the seeded
  totals.
- `PO-CLI-2`: `assure public --issuer barrick` without the registered files exits 8 and names them.
- `PO-CLI-3` (real files, ignored test): with the files it exits 0 with 34 tables, 2,595 instances and totals
  `{i 2120, ii 3, iii 4, iv 17, v 391, np 60}`.
- `PO-ADIT-1`: every verb's envelope matches a hand-written frame (`test_po_adit_1_golden_every_verb`; payload,
  anchor, certificate and refusal text masked), and `tests/e2e_envelope.sh` checks the printed line of each.
- `PO-CLI-4` (BD-115, T `public_claim_inspection`): `test_claim_show_why_trace_golden` compares all three synthetic inspection payloads
  with hand-written expected output. Default tests preserve guard failures, explicitly partial provenance,
  exact-ID lookup and altered-source refusal for every view. The ignored real source test checks E474's
  issuer assertion, refused color and registered source trace without upgrading its evidence.
- FACT (BD-115, T `public_claim_inspection`): `test_claim_show_reads_reported_claims_and_refuses_invented_ids` round-trips numeric
  and placeholder Claim ids, projection digest and ledger root through all three selected views. The corpus test
  `test_claim_show_reads_real_mine_stats_and_aisc_claims` covers both adapters. `test_claim_show_rechecks_registered_source_bytes`
  exercises the registered-file path, preserves a through bound despite a later altered source, and refuses
  altered in-scope sources and Claim IDs from another selected lane.
- FACT (BD-342/349, CLI and packet tests): known-answer end-to-end tests cover exact rational guidance,
  preserved assumptions/citations, deterministic JSON and Markdown, missing evidence, mixed selectors,
  seeded discrepancy witnesses, joint-only conflicts and immutable review restrictions. The ignored real-corpus
  packet test retains the known Kibali and Porgera findings across both registered vintages.
- `PO-ADIT-4` (BD-112, `tests/exit_codes.rs`): 400 seeded argument lists (Philox; half are edits of a
  well-formed command for each verb) and every verb in both formats exit 0 or 2–9, with the envelope's
  `exit_code` and `status` matching. The generator must reach ok, usage, exit-3 and other refusals. The built
  binary, given a closed stdout, exits 5 with a line on stderr. This is a seeded generative test, not a
  coverage-guided fuzzer, and no registry is present, so issuer runs past file loading are not reached.
- `PO-ADIT-4` under coverage-guided fuzzing (BD-112, `fuzz/fuzz_targets/cli_run.rs`, run by
  `scripts/fuzz.sh`): `invoke` (parse, then execute) on argument lists drawn from a fixed vocabulary of every
  path in `registries/verbs.toml`, every option, option–value pairs and junk values. Each must exit 0 or 2–9
  with one line of JSON whose schema, `exit_code` and `status` agree. The workspace is always a missing
  directory and no vocabulary entry holds a `/`, so every file a verb opens is missing and nothing is written
  (every writer joins its path to the workspace). The seeds include a command each parser accepts for the forecast-journal, reliance, assure-issue,
  record-score and lint verbs. Three registered paths (`repair plan`, `repair apply`, `robot schema`) have no
  implementation and exit 2. No CI run has executed the target; it has run locally for minutes (see BD-112).
- `PO-CLI-RECOVERY` (bd-srqc): the synthetic command must return both cited model outputs with deterministic
  JSON, false authority flags and null ledger anchor/certificate. Invalid selector combinations are usage
  errors. The registered command preserves missing-input and altered-source refusals and the explicit
  retrospective meaning of `--through`; successful per-quarter results retain their source and model bounds.
- FACT (BD-349, `packet::tests`): four transition regressions cover corrected/broken footings, unchanged values
  reclassified by a later source-bound reconstruction, forged history, ordering and ambiguous earliest releases.
  The real-corpus packet test asserts complete coverage of the existing exceptional identity-transition population.

- FACT (BD-341, `tests/track_record_binding.rs`): the invented `[100,120]` target against `125` yields
  exact normalized position `3/2`. Regressions distinguish printed hits from rounding-boundary ambiguity,
  retain missing originals beside usable comparatives, keep revisions in separate cohorts, reject mutated
  source identities and incompatible bases, and verify deterministic ordering and digest sensitivity.
  Further regressions retain Unknown synthetic sources without promoting their evidence state, reject
  negative production, preserve certified binomial bounds and omit future appearances in dated demos.
  The registered-workbook regression uses explicitly hypothetical guidance and synthetic assumed copies
  parented by authenticated workbook Claims, preserving their source anchors, to test real source binding:
  original North Mara production/AISC and Lumwana production, comparative-only FY2023, and the FY2025
  disposal/withholding exclusions. It does not establish actual issuer guidance history. Without the
  linked operating citation, Lumwana annual AISC's unprinted ownership remains a basis refusal.
- FACT (`tests/track_record_as_of.rs`): cohort command regressions cover explicit dates, incompatible selectors, deterministic
  synthetic output, false authority flags, absent ledger certificates, valid next actions, readable Markdown and
  machine-readable command discovery. Source binding is checked in `tests/track_record_binding.rs`; numerical
  known answers remain in the calibration crate.

### Failure modes, dependencies and detailed scope notes
None: every failure is a usage error or a typed refusal.
- `GATE-BULL-01`
- Depends on `fmine-core`, `fmine-units`, `fmine-time`, `fmine-crs`, `fmine-evidence`, `fmine-claim`,
  `fmine-ledger`, `fmine-runtime`, `fmine-registry`, `fmine-array`, `fmine-numerics`, `fmine-calib`,
  `fmine-decide`, `fmine-capital`, `fmine-io`, `fmine-public`, `fmine-metrics`, `fmine-optimize`, `fmine-lp`, `fmine-plant`.

### Gold total cash-cost guidance

- DESIGN (BD-342): `guidance completion --metric tcc` explicitly selects gold total cash cost.
  Registered guidance requires its own sold-ounce definition, and YTD/history require original
  TCC observations. The command retains exact signed numerator/rate requirements, source Claims,
  checked joint historical witnesses and a separate v3 JSON report with `cost_metric: "tcc"`.
  JSON and Markdown label the selected cost metric throughout. Optional technical comparisons
  concern production only. The command refuses missing or incompatible required evidence rather
  than substituting AISC; authentic issuer TCC acceptance and calibration remain open.
- DESIGN (BD-341.S4): `track-record clusters --issuer <issuer> --as-of YYYY-MM-DD --axis year|site|crossed|crossed-observed`
  optionally selects one site and delegates to the registered evidence-cut loader plus the separate
  cluster projection. `--synthetic --axis year|site|crossed|crossed-observed` uses explicitly invented evidence. The axis is
  mandatory; `both`, implicit axis selection, through/cohort/price selectors and duplicate options refuse
  as usage errors. JSON retains the complete unchanged source report, both outcome vintages, citations,
  year/site partitions, nominal 90% conditional bootstrap intervals and explicit unavailable reasons;
  Markdown exposes the same counts, source comparison and digests. Populations that fail the selected
  mode's admission rules retain descriptive results without a sampling interval. Selected source tampering
  retains its typed refusal. No authority flag is enabled, and legacy track-record commands are unchanged.
  The explicit crossed selection uses the v2 schema and equal-cell point, with complete-panel support
  metadata and its own digest/no-claim statement. Pigeonhole resampling retains simultaneous shared
  site and year effects under declared assumptions; nominal percentile coverage is approximate and
  can be conservative. Sampling inference requires at least 20 distinct sites and 20 distinct years,
  a complete rectangular panel, resolved outcomes and varying values; bias needs range targets
  throughout. Unbalanced panels and short public histories retain descriptive output without a
  sampling interval. The existing year/site v1 calculations and report formats are unchanged.
  The separate `crossed-observed` selection uses v3 and the mean of registered site/year cells,
  permitting structural absence while requiring every declared member to resolve. It divides each
  product-weighted replicate by its actual declared-cell weight sum, retains source rounding with
  the same weights, and reports attempted and zero-weight counts independently for hit rate and bias.
  Any zero-weight draw withholds that statistic's interval; no draw is discarded or retried. The
  minimum remains 20 sites and 20 years, with varying values and range guidance for bias. Existing
  year/site/crossed modes and their identities remain unchanged; full empirical qualification is open.
- DESIGN (BD-063): `reserve replacement --issuer <issuer> --bindings <path> [--as-of YYYY-MM-DD]`
  authenticates explicitly selected PDF operands and delegates complete annual-window arithmetic to
  `fmine-metrics::reserve_replacement`. Exact ratios of sums retain independently printed aggregate points,
  joint closed rounding bounds, separately qualified headlines and each GEO year's registered deck.
  Approximate language supplies no tolerance. The command verifies the full declared document population
  before loading readings, rejects post-cut documents before file IO, and refuses accepted quantities with
  competing pending locators within the selected period. Annual and aggregate windows load separately,
  allowing one filing to repeat its quantity labels across years. Unselected-period readings neither fill
  missing operands nor block the selected window; every reader at a selected locator remains for agreement,
  including readers who disagree about its period or quantity. Missing operands leave the declared series
  visible with a nonzero202 result; other complete series remain present. Incompatible rounded headlines
  are findings, not loader failures. Direct command and canonical lint controls in
  `xtask/tests/reserve_replacement_report.rs` include
  `comparative_filing_reuses_annual_and_total_labels_for_complete_gold_and_geo_windows`,
  `an_unselected_period_does_not_change_the_selected_report_or_supply_a_missing_year` and
  `reserve_lint_verifies_canonical_claims_from_comparative_period_columns`.
  JSON and Markdown retain signed tokens, definition metadata, source hashes/locators, publication evidence
  and reader roles. The wrapper digest also binds exact binding/rule-file bytes, the cut and pending readings.
  Computed series expose canonical source and result Claims after source-bound recomputation; JSON retains
  exact typed values, parents, anchors and canonical bodies, while Markdown names the same Claim IDs.
  Synthetic library callers must select `ClaimBasis::Synthetic`; the registered public command retains
  issuer-assertion evidence. The existing numeric check report and its digest remain unchanged; the wrapper
  digest also binds the Claims. Refused series remain in `checks` and receive no numeric Claim.
  No workbook population or implicit source/basis conversion is needed. The report uses current rules,
  carries no ledger certificate, remains public and `gate_eligible:false`, and leaves all authority flags false.
  An explicit date checks selected document availability, not full hindcast closure. The committed Barrick
  bindings contain no values; PDF bytes and real transcription inputs remain ignored pending OPEN-R7-1.
  Source-bound arithmetic and AI reading checks do not close the authentic independently reviewed data gate.
- The mirror supports produced and sold gold in koz, copper in kt, and sustaining, project or total capital in USD millions
  from explicitly selected, agreed document assertions. It neither selects a correct reporter nor establishes
  physical truth or disclosure permission. Actual NGM, Pueblo Viejo and Kibali filing coverage, resolved NGM
  vend-in boundaries and definition/cost/accounting bridges remain open; synthetic/source-adapter checks do
  not close full BD-346 acceptance.
- DESIGN (BD-346.S4): `mirror --metric capex-sustaining|capex-project|capex-total` binds each monetary row's
  explicit cash/accrual timing, included/excluded lease treatment and separately cited definition locator.
  Missing, unstated or unequal bases refuse instead of applying an inferred bridge. `--metric capex` requires
  all three scopes from both selected reporters and reports their independent rounding-box comparisons beside
  the joint component-sum assessment. Joint totals must foot exactly from printed components; their underlying
  bounds then come from those components. Every supplied complete ownership-basis triple participates, and an
  absent unambiguous triple keeps the joint result unavailable. Signed monetary values retain their sign;
  neither a physical nonnegativity clamp nor a currency conversion is applied. JSON `interval_usd_m` fields
  remain distinct from physical `interval_koz`, and definition citations survive into source and derived Claims.
  An explicit `--synthetic --metric capex` demonstration uses invented, Assumed evidence. Integration tests
  exercise the executable with generated source bytes and independently calculated rational expectations;
  it proves the adapter, not authentic issuer filing coverage or the full BD-346 gate.
- DESIGN (BD-070/BD-071/BD-335): `assure public --issuer <issuer> --definitions <path>` retains the normal
  workbook assurance and appends the unchanged source-checked `check tables` assessment under
  `declared_tables.assessment`. Its separate digest binds the full baseline payload, table results,
  identity anchor and certificate. The workbook certificate does not cover the appendix. Optional
  `--table-as-of YYYY-MM-DD` dates only the declared table evidence, with no dropped future documents;
  `--through` and `--synthetic` are incompatible. Sources and agreement failures refuse the whole
  combined run; exact infeasibility and missing individual operands remain findings. The same explicit
  definitions and table cut are supported by `assure replay`, which compares the complete envelope.
  DESIGN (bd-lw9d). For a single current combined report, `check citations <file> --issuer <issuer>
  --definitions <path> [--table-as-of YYYY-MM-DD]` reconstructs the whole envelope with those inputs.
  Only a matching report proceeds to an independent citation audit of its workbook baseline. The
  receipt binds the submission hash and names the selected definitions and date. No submitted path
  selects a local input. The definitions option is incompatible with streaming NDJSON.
  Comparative same-name quantities remain distinct through full-period admission. Integration and
  actual-binary parity checks use invented sources in `public_assure_tables`; no real-source gate closes.
- DESIGN (BD-330.S1): `assure public --issuer <issuer> --html-definitions <path>` retains the full
  registered HTML Claim assessment and same-release workbook comparisons under `declared_html`.
  Gold AISC and sales compare exact displayed values and closed rounding intervals only after issuer,
  subject, scope, physical period, release, unit and printed-basis admission. Company Total Gold
  requires explicit attributable labels and the AISC row's same-block sold context. Missing,
  ambiguous, unsupported and unpublished counterparts remain visible; no scalar company share is inferred.
  `--html-as-of YYYY-MM-DD` cuts only eligible HTML sources and lists unopened future sources.
  Optional `--definitions` / `--table-as-of` still apply separately to document tables, which attach
  before HTML. The HTML digest binds its complete assessment, comparisons and preceding payload;
  the workbook identity certificate remains unchanged and covers neither appendix. One shared workbook
  snapshot feeds both comparisons and report rendering; registry changes between reads refuse.
  `assure replay` regenerates the same explicit selections and compares the whole envelope.
  `--through` and `--synthetic` cannot be combined with these appendices. Direct integration and
  binary-parity scenarios in `public_assure_html` use generated workbooks and invented HTML/PDF bytes.
  They are not authentic issuer evidence or a closed real-source acceptance gate.
- DESIGN (bd-4wvl.9). Workbook `check tables` adds `payload.shared_ounces.columns` beside the original
  assurance report. Each visible site column has a source and one of `fits_printed`, `outside_printed`,
  `no_common_volume` or `not_assessed` with a reason. Assessed rows include exact rational endpoints,
  the cells, cost multipliers and individual checks. `joint_only` identifies a collective mismatch
  despite three individual passes. A null implied range means no common volume. An unassessed column
  omits the range. Markdown presents differences first. The certificate continues to cover the ledger.
- DESIGN (BD-340.S5/S8): `check tables` exposes the existing workbook identity ledger, or checks a strict
  `--definitions` registry of PDF sums, reserve roll-forwards, named reserve-replacement ratios and
  dry-tonnage/grade/contained-metal checks for gold and copper. The PDF mode verifies every declared
  document's bytes, even when its values have no readings, and selects only the declared quantities while
  retaining all readers at their locators. It delegates exact arithmetic, joint consistency, checked
  certificates and correction sets to `fmine-metrics::roll_forward`; it selects no corrected value.
  DESIGN (BD-070). A filed roll-forward may name a prior close with `opening_from`. Markdown names
  the earlier identity and JSON binds the declaration, both sources and the `:opening` equality
  in the checks digest. The publication cut applies to both filings.
  DESIGN (BD-070). When a hypothetical movement reversal improves one printed gap and worsens
  another, a checked joint rejection appears separately from successful sign trials. Markdown
  reports the signed gaps for each affected identity. JSON also carries the trial certificate.
  For declared identities, `pdf_tables` links each result to `checks` by the full list of identity IDs.
  A checked witness yields (i). A checked conflict with minimal cell evidence yields (iii).
  Missing inputs and incomplete proofs yield (v) with a reason. Joint states describe the whole
  connected system. They do not assign blame to every member. The outer digest covers this projection.
  Infeasibility is a reported finding with exit zero. Missing or altered source bytes and disagreeing readers
  retain their typed refusals. Missing agreed operands remain explicit unresolved identities, including
  their available evidence. PDF report digests bind definitions, readings, results and pending readers;
  they are not authority-ledger anchors or external timestamps. Workbook mode retains its existing ledger
  anchor and certificate. All authority flags remain false. JSON and Markdown retain signed source tokens,
  period, unit, basis, document vintage and citations. Optional `reserve_row` declarations also collect their
  same-document price readings and render `fmine-metrics::reserves` under `payload.issuer_reserves`.
  Definitions and every selected source remain hash-bound. The arithmetic slice does not classify reserves,
  infer table membership or complete the real-PDF acceptance population. The separate declared reserve-row
  projection selects the latest dated MD&A/AIF filing, keeps older vintages and investor-deck cross-checks
  visible, and retains ambiguous or unusable latest filings rather than falling back to an older assertion.
  An accepted value or price with a competing pending location refuses `FMINE-REF-202` with both citations;
  ordinary missing second readings remain visible as unavailable rows and pending evidence.
  Optional `--cost-bridge before_id,after_id` selects two comparable gold/copper cost-rate identities
  from those same verified inputs. It requires equal declared subject, exact ownership, cost definition,
  family and quantity keys, plus advancing nonoverlapping calendar periods of the same support kind.
  The metrics adapter rechecks connected source identities and computes exact symmetric aggregate
  cost/sales effects with conservative rounding enclosures and separate printed-rate gaps. Unusable
  selected evidence refuses the requested bridge; it cannot silently disappear. JSON includes the full
  bridge in the outer digest and Markdown retains its sources. Omitting the option preserves existing
  output. This supplies descriptive arithmetic, with no inferred cost numerator or causal attribution.
  Replacement declarations additionally load the selected workspace's metric registry and bind the selected
  definition metadata into the report. Gold/GEO metal, attributable contained basis, ex-A&D scope, three-year
  window, operand units, signs and price-deck key are explicit. Signed depletion must remain strictly positive
  throughout its rounding interval. Shared amounts are checked jointly; shared quoted-rate reuse refuses as
  unsupported. Replacement ratios consume already-converted GEO amounts; they do not perform a conversion
  or establish the complete real reserve-replacement gate.
- DESIGN (BD-340.S4, BD-070): the same definitions path accepts `geo_check` and linked `geo_candidate`
  declarations over existing reserve rows. `payload.issuer_reserves.geo_checks` retains the exact stated-deck
  calculation under the declared convention, its proper/point-only/empty fit, and a separate strict-convention
  comparison across explicit candidate decks. Candidate prices are verified independently of their unrelated
  reserve amounts. An unusable candidate prevents discovery instead of disappearing from the population;
  any usable stated-deck result stays visible. Equal-ratio distinct decks remain ambiguous, and identical
  economic parameters retain every source provider. `checked` and `unavailable` are separate from arithmetic
  fit. No finding replaces an issuer value, registered deck, current filing or document convention.
- DESIGN (BD-274): `cutoff` and linked `cutoff_input` declarations use the same verified document/reader
  loader and delegate to `fmine-metrics::cutoff::source`. Every input comes from the declared technical report,
  with matching period, explicit role units, physical/model basis and separate gold-price basis. Constant
  recovery and TCM-over-gold recovery use the existing reproduction kernel; the gold price is an exact quoted
  parameter and other inputs retain displayed rounding bounds. `payload.checks.cutoffs.rows` distinguishes
  `reproduced`, `within_input_rounding` and `conflict` from `refused` inputs. Markdown renders the same evidence,
  exact results and bounds. Arithmetic conflicts are inspection findings with exit zero; source failures keep
  their typed refusals. This does not select an operating cutoff or classify a resource or reserve.
  `--as-of YYYY-MM-DD` is optional only with `--issuer` and `--definitions`. Every declared document must
  have a registered publication date at or before that cut; a later document refuses the command rather
  than silently reducing the declared population. Default inspection remains retrospective. The outer
  digest binds the selected cut, verified-document inventory and publication-date evidence as well as the
  arithmetic reports. These are current registered metadata, not external time proofs or a reconstruction
  of historical transcription entry dates. Pending second readings remain visible and leave their cases
  refused; source-byte failures and reader disagreements retain the existing command-level refusals.
  Assurance can also emit a source-bound appendix from explicit issuer cutoff definitions.
- DESIGN (BD-341): `track-record --issuer <issuer> [--site <subject>] [--through YYYYQn] [--price-subject <subject>]` is a read-only
  adapter over agreed PDF transcriptions, canonical annual Mine Stats Claims and `fmine-calib::guidance_scores`.
  `--synthetic` uses invented inputs through the same adapter. JSON is the default (`--json` is an explicit
  alias); Markdown renders the same selected values, unresolved reasons, later appearances and source hashes.
  Original annual releases and comparative-only selections have separate populations, including unresolved
  members. Every guidance document is retained; its ordinal is registered order, not proof of initial guidance.
  Source-byte failures preserve their typed refusals. The payload digest binds the selected source inventory
  and report; it is not a ledger anchor, forecast registration or external timestamp. All authority flags stay
  false. Unsupported guidance metrics and incomplete guidance agreement refuse instead of disappearing from the report.
  Both retrospective and explicit-as-of entry paths load the `guidance_` population before source-byte and
  reader checks. Both CLI modes also retain `aisc_price_assumption_` and `realized_price_` for their
  paired price sensitivities. Missing, altered, pending or disputed optional technical rows do not change a valid
  guidance report. Conflicting guidance readers, unsupported guidance and invalid registered identities remain visible
  or refused according to each mode's existing rules; quantity selection never discards a reader at a selected locator.
  Unresolved outcomes retain every selected canonical source Claim, including simultaneous conflicting cells,
  so refusal does not erase its reported token, interpretation, locator or source hash. Later appearances stay
  separate. JSON and Markdown both expose that rejected evidence without scoring it or dropping its member.
  Before numerical use, the adapter rechecks the Claim identity, metric and complete canonical public value
  tag, including the semantic key and typed interpretation. Mutated source assertions remain unresolved
  members with `FMINE-REF-507`; numeric placeholders refuse with `FMINE-REF-208`.
  The retrospective adapter computes through canonical `guidance_scores::claims` inputs, scores and site-history
  summaries. Guidance statement IDs bind publication date, printed token, interpretation, locator and document
  hash. Interpreted outcomes retain the original source Claim as a parent. JSON v1 adds `guidance.source_claim`,
  `guidance.claim`, `interpreted_outcome_claim`, `score.claim` and each summary's `claim`; existing numeric fields
  and the row-level `claims` object are projections of those Claims under `guidance-track-record/2`. The Claims
  retain canonical body bytes, value tags, source ancestry, evidence, knowledge state, confidentiality and UU
  terms. Markdown exposes their links, included years and certified rational binomial bounds. Explicit numeric
  Unknown/Assumed synthetic inputs stay Unknown in derived Claims; other admission failures retain typed
  refusals. Unresolved years remain in the history denominator. This wiring creates neither a calibration
  verdict nor a probability for guidance.
  Registered-file integration tests construct invented workbooks and two-reader document entries, then check
  exact scores, original/comparative selection, ownership separation, source tampering, missing bytes,
  transcription disagreement, deterministic replay and actual JSON/Markdown executable output.
  The adapter supports gold/copper production and explicit issuer-reported per-sold-unit AISC, TCC and C1;
  automatic cost-definition reconciliation, transcription, year-effect estimation and full BD-341 data/coverage
  gates remain outside this slice. Actual calculations live in the calibration kernel.
- DESIGN (BD-341.S5): `track_record_price` binds agreed, hash-verified price readings and canonical original
  Mine Stats royalty Claims to the exact paired sensitivity kernel. Every expected quarter from 2024Q1 through
  2026Q2 is required, truncated by an explicit `--through` bound or the last completed quarter at `--as-of`;
  missing releases or unusable inputs leave the row unsplit with its reason and evidence.
  DESIGN (bd-bi9f.22). With a verified annual score, two usable quarters can still disprove a constant
  royalty percentage. In this case `quarterly_conflict` gives the quarters and exact bounds alongside
  `incomplete_price_evidence`, the full missing list and a null `paired_report`. A compatible subset
  cannot establish support or authorize a split. Price assumptions must come from the same guidance document.
  Realized-price documents must be dated at or after the end of their stated period.
  DESIGN (bd-bi9f.18). Price transcriptions use the point rechecked against the printed token and its
  declared unit. Keep dollar signs in the evidence and reject ranges as price inputs.
  An explicitly transcribed `all_sites` assumption can serve several guidance rows from that same document
  without duplicating its physical locator; overlapping site/shared assumptions are retained as ambiguous.
  Site prices are the default. `--price-subject` explicitly chooses a differently named price series and the
  result identifies that proxy. Commodity-price conventions are retained separately from site ownership.
  AISC sensitivity also requires the scored period's royalty/price interval to meet the historical coefficient.
  JSON and Markdown retain the unconditional score beside every conditional result, exact input-rounding
  bounds and source citations. TCC and C1 remain unsplit. No controllability or causal claim is created.
  Numeric royalty Claims must be Known or Estimated, except explicitly synthetic deterministic Assumed/Unknown
  inputs. That exception never overrides Conflicted, NotObservable, Redacted, Stale or other negative states.
  Incomplete optional price transcriptions preserve the unconditional report, while pricing returns
  `incomplete_transcription_agreement` with pending/conflicting locators, reader roles, quantity identities
  and checked source hashes. The complete report digest binds these diagnostics. Guidance completeness
  remains mandatory; mixed guidance/price identity disagreements and unknown rejection identities refuse.
  Missing or altered selected guidance/price document bytes still refuse before either report can be produced.
- Computes nothing itself: all calculation is delegated to the `V`/`E`/`K`/`S0` crates.
- Track records retain descriptive projections. They do not issue forecasts, authenticate an external time proof,
  estimate dependence or effective sample size, or satisfy the full BD-341 data/coverage gates. Ordinary and
  cohort reports retain source-rounding bounds for bias; the separately selected `clusters` path adds nominal
  90% sampling intervals conditional on its declared independent axis and equal-cluster estimand. Ordinary
  binomial intervals retain their IID reference label. Sparse
  evidence and unprinted outcome bases remain explicit; real guidance transcriptions are local inputs.
  Point and one-sided targets have no normalized range position. Agreed inclusive `AtMost`/`AtLeast`
  transcriptions retain their original token and direction in canonical Claims and JSON/Markdown, and use
  the existing bound scorer in ordinary, dated and cohort projections. Production targets require
  nonnegative thresholds for points, ranges and both directions; signed cost thresholds remain admissible.
  Strict inequalities and approximate wording are not interpreted as inclusive targets. Point-only and
  finite-interval consumers refuse directional tokens; a newest one-sided guidance row cannot fall back
  to an older finite baseline. Total, minesite-sustaining and project capex now use shared explicit
  reported-line definitions in ordinary, dated and publication-cohort modes. Each requires `usd_m` and
  matching ownership, preserves signed annual source amounts and canonical Claim ancestry, and keeps
  the scopes separate. Missing originals remain unresolved; no component reconstruction, cash/accrual,
  lease, FX, ownership or royalty-price bridge is inferred. Registered gold/copper workbook tests exercise
  all three modes and the actual JSON/Markdown executable path.
- Writes only explicitly requested local reliance journals and artifact files; never sends messages or writes
  to an external system. Recall covers recorded copies; local retrieval does not prove remote delivery or
  recall every detached copy. The local journal is not a replicated authority service.
- Challenge packets do not cover hidden or not-published instances. Human review and external-release
  sequencing remain open for every packet, including PDF transcription conflicts.
- Guidance completion supplies a T1 finite historical comparison when usable original-quarter evidence exists,
  otherwise historical T3, under a declared sales scenario. Its independent T2 technical comparison is
  conditional on cited dry-feed, head-grade and recovery inputs for the exact remaining months. It supplies
  no probability of meeting guidance, physical-impossibility conclusion, joint technical production/AISC
  witness or completed M0 gate.
- Recovery outputs describe model differences with an annual historical relation. They make no causal,
  recoverable-production or forecast claim, emit no dollar sensitivity, and do not turn comparative-only
  observations into first-published outcomes. Input-rounding bounds are not confidence or prediction intervals.
- Track-record coverage is the registered two-reader transcription population, not a complete historical
  issuer census. Guidance has no inferred probability level. The binomial reference interval is conditional
  on independent trials; source-rounding and missing-outcome bounds have separate meanings. Evidence-cut
  reports retain their unconditional scores alongside separate first-published and latest-registered price
  sensitivities. The opt-in `clusters` projection adds conditional one-axis or complete-panel crossed
  inference; unbalanced inference, empirical qualification and the full guidance data gate remain open. These track-record paths
  neither attribute controllable cost causes nor register forecasts.

### Quarterly capex record sources

DESIGN (BD-059/067/076): record build/score support original-quarter total, minesite-sustaining
and project capex in `usd_m`. Source resolution matches the exact Mine Stats capital line,
three-month period, site, unit, original release and printed ownership. Numeric signed/zero
amounts are admitted only without status flags; status-derived Nil is unavailable.
Shared persistence pools retain every quarter slot and block on ownership drift. Original-quarter
outcomes and guidance must match the usable frozen point's ownership; guidance additionally
requires the target's explicit `;capex=issuer-reported-...` suffix and exact quarter.
No cumulative subtraction, component substitution or ownership conversion is supplied.

### Raw-measurement plant reconciliation command

DESIGN (BD-151/155/177): `plant reconcile-raw --input <worksheet.toml>` performs bounded
source reading and delegates physical admission, numerical fitting and result rendering to
`fmine_plant::raw_measurements::balance`. JSON and Markdown expose the same source-bound
result. Refused fitted candidates retain diagnostics without an admitted Claim. The verb is
nonmutating, registered under Crucible and available in robot-docs with all required units,
basis declarations, raw correlations and solver limits. Existing plant commands are unchanged.

### Spatial mining-front assessment

DESIGN (BD-051, BD-311; plan §10.4): `forecast spatial-monitor --input FILE` reads a bounded,
SHA-256-bound `fmine.spatial-monitor.v1` worksheet through the shared regular-file reader and
`fmine_calib::spatial::evaluate`. The model and every observation declare the same target unit,
coordinate frame and physical support. Declared policy/forecast registration precedes the outcomes,
whose availability order is strictly increasing. These are checked declarations, not external time proof.

JSON and Markdown retain the complete ordered observation population, source anchors, conditional
predictions, residuals, PIT values, two monitor evidence processes and sticky first alarm. Outputs stay
Assumed and Internal. A diagnostic does not classify the cause of a miss, recalibrate the model, open
an authoritative InvestigationCase or authorize any physical action. Source/parse/domain refusals
produce the normal structured envelope without writing the input.

DESIGN (bd-5tjn): `--as-of-ns` selects an inclusive declared availability cutoff in nonnegative UTC
Unix nanoseconds. The source-bound `fmine.spatial-assessment.as-of.v1` assessment includes the cutoff
as an exact decimal string and retains only admitted inputs and diagnostics. The policy must have been
declared by that time. The worksheet must parse and every row must have a timestamp in strictly
increasing order. The full worksheet hash remains bound to the receipt, and all times are operator declarations.

The synthetic command fixture is `tests/forecasts/spatial_synthetic.toml`. Actual-binary controls in
`crates/xtask/testdata/spatial_monitor_command.rs`, included by the CLI test target, cover deterministic
replay and source mutation, time ordering, scope/unit mismatch, nonfinite observations, usage errors and
robot registration. The broader control-mine acceptance and human investigation lifecycle remain open.

### Definition-bound capital return

DESIGN (BD-061, plan §21.6): `metrics roce --input FILE` reads a bounded, SHA-256-bound
`fmine.capital-return-worksheet.v1` declaration. The alternative selectors `--issuer`, `--document`,
`--series`, `--period` and `--as-of` use the existing registered-document loader and agreeing-reader
transcriptions. The pure `fmine_metrics::definitions::capital_return` kernel owns both calculations.
The source adapter requires matching filing identity, publication cut, scope, monetary unit and the
complete cited earnings/capital definition. Opening and closing capital use exact reporting boundaries;
reported averages cover the full target window. Unused balances never substitute for a missing basis.

JSON and Markdown retain original inputs, the selected capital-base Claim, period return, separately
declared annualized return and exact closed source-rounding enclosures. Signed or zero earnings are
admissible; a capital enclosure touching or crossing zero refuses. Issuer exclusions retain a typed
refusal. Declared worksheets remain Assumed/Internal; accepted filing assertions retain their source
classification and confidentiality through derivation. Neither mode authenticates accounting judgment,
establishes comparability across definitions or grants physical/disclosure authority. The registered
read-only Bullion verb and robot-docs expose both input modes. `tests/metrics/capital_return.toml` is an
invented example; no authentic issuer ROCE coverage is claimed.

### Project assumptions in declared cost worksheets

DESIGN (BD-060/061): `metrics cost` accepts optional `project_cost` rows in the existing
`fmine.cost-worksheet.v1` format. The metrics owner classifies explicit existing-operation or
extension inputs against the chosen inherited registry rule and feeds the selected cost line through
the same AISC/AIC calculation. JSON and Markdown preserve project assumptions, source Claims,
registered thresholds, condition results and included/excluded treatment. The command continues to
bind the worksheet and registry hashes and retain all four authority flags as false. Missing facts,
unsupported rules and overlapping direct/driver/project items refuse. These are conditional declared
classifications, not authenticated accounting decisions or completed WGC reproduction gates.

### Observed schedule compliance and carried stripping debt (bd-uxg1)

DESIGN (plan §15.8): `plan compliance --input <worksheet.json>` reads a bounded 4 MiB,
SHA-256-bound `fmine.schedule-compliance.v1` declaration and delegates accounting to
`fmine_plan::stochastic::compliance::evaluate_compliance`. All masses are dry metric tonnes,
contained metal is grams of one declared element, and ownership is 100% project. Every block
is a remaining period-start inventory assigned once to current obligations, opening backlog
or unscheduled inventory. Partial movements preserve exact decimal mass conservation.
The input's original decimal must survive the quantity interface unchanged, including equivalent
scientific notation. Mass, metal and debt outputs must likewise retain their exact decimal value;
otherwise the result refuses with `FMINE-REF-207`. Dimensionless ratios remain approximations.

The approved schedule and its availability must precede the decision cut at or before the
physical period. The separate review cut covers the complete half-open period and every
supplied movement's availability. These checks establish temporal admissibility, not approval
authentication or completeness of the supplied movements. `face_available` is a fixed
whole-period declaration; extraction from an unavailable face is a reported finding.

JSON separates spatial, total-volume, contained-metal and sequence ratios. It retains
current/backlog/unscheduled extraction, opening/cleared/new/closing debt and
closing stripping debt, per-block balances, unfinished predecessors and source anchors.
Markdown summarizes quantities, ratios, finding counts and source/result digests.
Equal-time movements cannot establish predecessor completion order. Unknown or duplicate
records, cycles, impossible inventory, unsupported bases and arithmetic overflow refuse.
Zero planned metal or zero supplied extraction leaves the relevant ratio undefined (`null`).
Canonical declarations and exact results bind the digest; the command does not mutate inputs.

The report remains Assumed, uncalibrated and without an estimated uncertainty interval.
Source hashes do not authenticate mine observations, approval or completeness. Actual metal
may differ from planned metal; observed aggregates do not establish a surveyed residual metal
inventory. No hierarchical compliance probability, future forecast, calibrated planning-value
claim or physical/disclosure authority is inferred. The invented worksheet in
`tests/planning/schedule_compliance.json` exposes volume substitution, sequence failure,
unavailable faces and carried stripping debt through the public CLI router.

### Registered HTML mirror inputs (BD-346.S1 / bd-xzvb.1)

`mirror` accepts optional `--left-html-definitions <mapping.toml>` and
`--right-html-definitions <mapping.toml>` alongside the existing explicit issuer and document
selectors. Each supplied mapping uses `fmine.html-claims.v1` and the authenticated HTML Claims
loader. It must select only the requested registered file, site, period and native metric, with
at most one 100% assertion and one attributable assertion. Gold production/sold use koz; copper
production/sold use kt. Full HTML and mixed HTML/document comparisons use the same exact mirror
solver. PDF inputs retain the existing independent transcription agreement requirements.

Admission is limited to registered single-site Kibali or Pueblo Viejo perimeters for the requested
period. Every ownership basis must be printed in the mapped source labels. An attributable share
must equal that reporter's exact dated pair-registry share; no complementary interest is inferred.
Publication dates need a `FACT: ` citation, must be no earlier than the reporting period's end, and cannot exceed the
explicit as-of cut. The future-document guard executes before opening its source bytes. Group
membership, unregistered assets, capital/cost definitions, ambiguous bases, missing/flagged values,
mismatched labels, unsupported units and changed source bytes refuse rather than borrowing other
evidence. HTML remains bounded to 32 MiB with the existing table, cell and grid limits.

The output retains the original HTML Claims, exact decimals, source and interpretation labels,
byte ranges, real `TableN!A1` anchors, mapping and registry digests, and derived mirror parent IDs.
The HTML source block has `readings: []` and `html_evidence.independent_reader_review: "not_recorded"`;
it does not synthesize PDF pages or transcription readers. The dated single-site perimeter policy,
pair-registry digest and perimeter evidence are explicit in `html_evidence`. Markdown identifies
HTML extraction and its unrecorded independent review. Mathematical witness/certificate checking
continues to be separate from source review. These results remain conditional public assertion
comparisons with `gate_eligible: false` and no authorization, ledger anchor or issuance certificate.

Validation uses invented local HTML and document fixtures in `xtask/testdata/mirror_oracle.py`.
The controls cover both source formats together, original provenance, values beyond floating-point
integer precision, native gold/copper units, conflicts, reporter-order determinism, explicit shares,
source corruption, label mismatches, publication cuts and admission refusals. They do not establish
historical partner figures or independent readings of the registered live filings.

### Conditional paired schedule execution (bd-uxg1)

DESIGN (plan §15.8): `plan execution --input <worksheet.json>` reads a bounded 4 MiB
`fmine.schedule-execution.v1` worksheet and evaluates every declared plan under every named
execution scenario through `fmine_plan::stochastic::execution::evaluate_execution`. One plan
is the paired baseline. Inputs explicitly use dry metric tonnes, contained grams, 100% project
ownership, USD and `period_block_net_contribution`; block values are homogeneous remaining
inventory contributions, including negative waste costs. No conversion, fixed-cost model,
discounting or accounting certification is implied.
Each plan must contain a current obligation as well as any carried backlog; an all-backlog
plan has no current-period compliance denominator and is refused.

The source-bound input names remaining blocks, opening backlog, ordered target blocks,
predecessors, face availability, crew roles, and ordered adjacent alternatives. A scenario names
unavailable faces and roles and a share in [0,1] limiting each original block's attainable mass.
Every case starts from the same physical inventory. Substitutes use their own finite mass,
contained metal and value, and do not clear the missed target's sequence debt. Preconditions
must finish before a block can be extracted. Source labels declare adjacency; the kernel does
not infer geometry, geotechnical approval or crew competence.

Plan approval, plan availability and scenario availability must be no later than the decision
cut, which precedes the physical period. Generated movement instants encode ordering only;
all movement and review timestamps in the nested compliance result are hypothetical. The
command preserves the original worksheet, plan/scenario source anchors, exact monetary
deltas, per-block balances, metal, opening/new/closing debt, stripping debt, blockages and
digests. Values that cannot retain exact decimal arithmetic in the quantity interface refuse.

`brittle` is a strict paired reversal: a candidate beats the baseline in nominal contribution
and loses to that same baseline under the same declared scenario. Named scenarios have no
fitted probabilities or weights. No mean winner, expected NPV, VSS, calibrated interval or
registered forecast is reported. Outputs remain Assumed and uncalibrated; all four authority
flags are false. The synthetic fixture `tests/planning/schedule_execution.json` and public
router tests retain a nominal USD 200 advantage reversing to minus USD 600 while 100 dry
tonnes of deferred target inventory remain debt.

DESIGN (bd-uxg1). The optional `crew_offer` in
[`tests/planning/crew_offer.json`](../../tests/planning/crew_offer.json) names one `role`, the
offer's `available_at_ns`, `regular_hours`, `extra_hours`, a fixed incremental `fee_usd` and
`block_hours` rows with `block_id` and `hours` per entire remaining block. Include each block of
that role exactly once, including substitutes. Net block values exclude the extra fee. Availability
and qualifications are assumptions at the decision cut. Neither roster can override a closed face,
missing role or unfinished predecessor.

With the offer, `cases` uses regular hours. `crew_offer.expanded_cases` repeats the allocation with
the extra hours. Both show gross period contributions, `crew_hours_used`, `crew_limited_blocks` and
the full physical record. Match by scenario and plan ID. In `crew_offer.comparisons`,
`same_plan_gain_usd` is the gross change for that plan. `break_even_fee_usd` instead compares its
expanded contribution with the best regular plan in that scenario. Null means even free coverage
falls short. `after_fee_usd` deducts the quote once regardless of utilization.
`margin_vs_best_regular_usd` compares that net figure to the same regular alternative. In the
synthetic clear case these are USD 140,000, 100,000, 365,000 and 25,000 respectively.

### Which qualification would cover a shift shortage? (bd-k0zp, NS-19)

**DESIGN.** Run the synthetic example from the repository root.

```sh
fmine workforce roster --risk repro/muster/plan.toml --input repro/muster/availability.toml --json
```

Omit `--json` for the shift warnings. The first shift needs a shift boss and a shotfirer.
One pool holds both qualifications. If only that pool is present, each role appears
covered in isolation and one seat still goes empty. In the four shared cases, a shortage
affects 4 of 10 units of weight on the first shift and 3 on the second. The second shift's
short cases overlap the first's completely. A qualified shotfirer would fully repair 3
units on either shift. An additional shift boss would repair 2 on the first and 0 on the
second. These counterfactuals each assume a fresh, independently eligible specialist.
They are alternatives. Never allocate the same relief across shifts from this report.

**DESIGN.** Before the roster decision, retain the complete eligible shift set as an
immutable `fmine.crew-plan.v1` worksheet. Record its exact file SHA-256 in the availability
worksheet. The command verifies that binding and declared times. It cannot authenticate
the registration time or whether the planner omitted a shift from the original plan.

- Use UTC minutes for instants and whole minutes for durations. Set `registered_at` and
  `observed_at` no later than `as_of`, strictly before `decision_at`. Start at or after the
  decision. The plan fixes `max_age` of the observation at cutoff, `max_minutes` per shift,
  `min_rest` and `max_nights` including the proposed shift.
- A `[[shift]]` covers [start, end). Use ordered, non-overlapping shifts. Each position in
  `required` names a distinct role, starting at 1. Keep appointment and deputy seats separate.
- In `fmine.crew-availability.v1`, `review` is either `synthetic` or the lowercase SHA-256
  reference to the upstream review authorizing aggregate use. The caller must hold that
  authorization. The command checks the reference format only. Never supply person-level
  data, free text or individual fatigue records. Keep real inputs in the authorized tenancy.
- Supply disjoint aggregate `[[pool]]` rows per shift start. Split groups by hours eligibility
  and qualifications. Use minimum prior rest and maximum consecutive nights within each
  group. In `expires`, give the earliest exclusive expiry of ticket and required appointment
  for each role, or zero for no eligibility. Check validity from shift start upstream.
  A role valid through the shift end qualifies. The caller reconciles people across shifts.
- Use identical scenario columns throughout. `weights` are positive integers. `available`
  gives remaining headcount in each case, up to `count`. A missing shift or stale observation
  refuses with FMINE-REF-202. A measured zero available is an explicit zero in a column.

**DESIGN.** In `fmine.crew-risk.v1`, `missing_by_scenario` gives the minimum simultaneous
unfilled seats. `bottleneck` identifies one set of roles competing for too little shared
capacity in a worst case. `isolated_short_weight` tests each role alone. `relief_weight`
counts previously short cases fully covered by one more eligible specialist in that role.
Weights never become fitted absence probabilities. The report leaves `probability` null
with FMINE-REF-205 and makes no approval, safety or field calibration claim.
