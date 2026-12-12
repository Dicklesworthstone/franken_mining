# FrankenMining Delivery & Gate Records (`docs/delivery/`)

This directory holds machine- and human-verifiable admission records (`INT-*`), milestone gate records (`GATE-*`), and budget amendments (`BUDGET-AMEND-*`). Per `§0.7` and `§28.4`, delivery logs live here rather than mutating the architecture specification.

## Admission records

- FACT. The `asupersync =0.6.2` dependency and adapter checks and the live criteria 1–8 matrix have separate
  PASS records. Plan §34.2 still labels the admission rows `0.5.0`. [Closure and adapters](./INT-AS-001.md) ·
  [Live runtime](./INT-AS-001b.md) · [Security S3(a)–S3(d)](./INT-AS-SEC-001.md) · [Coordinated 0.6.x bump](./GATE-PIN-06.md) ·
  [Current pins](../../franken-stack.lock)
- DESIGN. The numerics stack has its own closure and cross-ISA qualification scope. [INT-NUM-001](./INT-NUM-001.md)
- FACT. Lineage and scoped text search use the recorded `fsqlite` fallbacks. [Lineage](./INT-FGDB-001.md) ·
  [Search](./INT-FSEARCH-001.md)

## Gate records
- FACT. The layering checks passed locally at `2f87dfd` and on both operating systems in dev and release at `eddeb7d`. [GATE-LAYERS-00](./GATE-LAYERS-00.md)
- FACT. All 18 pinned families matched across the four hosted ISA/profile combinations at `26c065c`. [GATE-DET-01](./GATE-DET-01.md)
- FACT. No oracle crate is in the production closure (191 packages), and all 11 fixtures have capture records, measured locally at `e9400927`; check-all re-measures it in every CI job. [GATE-ORACLE-01](./GATE-ORACLE-01.md)
- [`GATE-GEN-01.md`](./GATE-GEN-01.md) — sealed synthetic-truth isolation (`SealedTruth<T>` compile-fail doctests + seeded recovery harness, `BD-127`): PASS (solo-verified at `1e2e958`).
- [`GATE-FSIM-DRIFT.md`](./GATE-FSIM-DRIFT.md) — upstream `frankensim` lift-drift governance (`xtask check-lift-drift`, `bd-d2l5`): PASS (solo-verified at `f89b738`; hosted cron retired under `/dsr`-only policy).
- [`GATE-BM-01.md`](./GATE-BM-01.md) — lifted `VdbGrid` at 10⁸ active cells (`BD-191`): PASS measured locally at `ef49fcf` (ratio 1.352 ≤ 2.5); self-verified; the test is ignored in CI.
- [`GATE-PUSH-PIT1.md`](./GATE-PUSH-PIT1.md) — MineLib UPIT exact with verified closure (`BD-250`): PASS measured locally at `ef49fcf` on all 11 instances; self-verified; MineLib's files are not committed, so CI cannot run it.
- [`GATE-CORE-01.md`](./GATE-CORE-01.md) — 10⁵ holes / 2 × 10⁷ intervals rebuilt from ledger segments, desurveyed and composited (`BD-173`): PASS measured locally at `a2fb2bc0`, rebuild 652.8 s and 633.2 s against 900 s on a loaded host; self-verified; the test is ignored in CI.
- [`GATE-STORE-01.md`](./GATE-STORE-01.md) — ledger → fsqlite projection rebuild of 10⁵ holes / 10⁷ intervals, with as-known-at and bbox answers from one anchor (`BD-098`): PASS measured locally at `11c5ca27`, rebuild 695.6 s and 573.3 s against 900 s on a loaded workstation, not the reference site node (OPEN-B4-10); KILL-4 does not fire; self-verified; the test is ignored in CI.
- [`GATE-ROBOT-01.md`](./GATE-ROBOT-01.md) — fresh agent 20-task suite bootstrapped from live `robot-docs` / `robot schema` / `fmine-mcp` (`BD-125`, `bd-125`): PASS measured locally at `ce375642` on 2026-12-09 (20/20, 0 authority writes, 0 wall breaches, 2.42 s in release with sibling `fmined`); deterministic harness, self-verified only (live external LLM session not separately run).
- FACT. [GATE-BULL-01](./GATE-BULL-01.md) remains **CONDITIONAL**. The December 8–9 record covers 2,595/2,595
  live dependency perturbations through Q2 and 2,915/2,915 through Q3. See the December 11 review below for
  competing denominators, filing evidence and the prospective trial (`bd-jm5a`).

## Kill-gate records
- [`KILL-PUSH-PDLP.md`](./KILL-PUSH-PDLP.md) — PDLP to a 1e-4 certified gap on real-size non-closure LPs (`BD-251`). PASS, so the kill does not fire, measured locally at `9b9fe28`:
  - all 10 MineLib CPIT LP relaxations, up to 9.5×10⁷ nonzeros, at ε = 1e-6 within 30 minutes;
  - at the default 1e-4, 5 of 10 miss;
  - self-verified, and CI cannot run it.

## Decisions
- [`DECISION-BD-012-direct-push-blocking.md`](./DECISION-BD-012-direct-push-blocking.md) — what "CI blocks merges" (§28.4.4) means when every change is pushed straight to `main` (`BD-012`).
- [`DECISION-bd-lf4q-confidentiality-product-lattice.md`](./DECISION-bd-lf4q-confidentiality-product-lattice.md) — the owner's acceptance of confidentiality labels as a product of an internal flag, venture set and wall set, so that ventures and walls stay incomparable (§31.1, `bd-lf4q`).
- [`DECISION-bd-uua9-qp-roles-only.md`](./DECISION-bd-uua9-qp-roles-only.md) — roles-only qualified-person entries in tracked evidence notes (`E671`, `C1 §3.2`, `bd-uua9`).
- [`DECISION-2026-12-08-loc-budget-telemetry.md`](./DECISION-2026-12-08-loc-budget-telemetry.md) — retires hard per-crate LOC amendment gating in `xtask check-all` to non-blocking telemetry under the owner's standing waiver (`BUDGET-AMEND-017` + 2026-12-08 Rule 0 authorization).
- [`DECISION-2026-12-08-owner-gate-approvals.md`](./DECISION-2026-12-08-owner-gate-approvals.md) — owner approval of M0 human/legal/external gate waivers and `/dsr`-only CI/release policy under `AGENTS.md` Rule 0.
- [`DECISION-bd-ztci-risk-17-license.md`](./DECISION-bd-ztci-risk-17-license.md) — retains `MIT License (with OpenAI/Anthropic Rider)` and aligns workspace Cargo license metadata (`LicenseRef-MIT-OpenAI-Anthropic-Rider`, `bd-ztci`, `RISK-17`).

## Budget amendments

FACT (updated 2026-12-08). **38** `BUDGET-AMEND-001`..`038` records exist in `docs/delivery/` (historical; hard amendment blocking in `xtask check-all` retired to telemetry per `DECISION-2026-12-08-loc-budget-telemetry.md`):
- **001–005** (2026-11-20 original approvals): `fmine-public`, `fmine-cli`, `fmine-metrics`, `fmine-calib`, `fmine-capital`.
- **006–034** (subsequent crate expansions; records citing the `BUDGET-AMEND-017` standing waiver pending any future owner change to the rule): `006` (`fmine-cli`), `007` (`fmine-plant`), `008` (`fmine-metrics`), `009` (`fmine-calib`), `010` (`fmine-cli`), `011` (`fmine-cli`), `012` (`fmine-capital`), `013` (`fmine-calib`), `014` (`fmine-metrics`), `015` (`fmine-cli`), `016` (`fmine-registry`), `017` (`fmine-cli`), `018` (`fmine-public`), `019` (`fmine-cli`), `020` (`fmine-registry`), `021` (`fmine-plant`), `022` (`fmine-decide`), `023` (`fmine-metrics`), `024` (`fmine-fa-bridge`), `025` (`fmine-gen`), `026` (`fmine-verify`), `027` (`fmine-metrics`), `028` (`fmine-cli`), `029` (`fmine-public`), `030` (`fmine-registry`), `031` (`fmine-public`), `032` (`fmine-cli`), `033` (`fmine-cli` → 75,000, HTML assurance), `034` (`fmine-public` → 31,000, cumulative/annual waterfalls).
- **035–038** (2026-12-07/08 merge reconciliation and citation strengthening): [`035`](./BUDGET-AMEND-035-fmine-public.md) (`fmine-public` → 32,200), [`036`](./BUDGET-AMEND-036-fmine-cli.md) (`fmine-cli` → 75,400), [`037`](./BUDGET-AMEND-037-fmine-registry.md) (`fmine-registry` → 9,200, renumbered from unpushed `034-fmine-registry.md`), [`038`](./BUDGET-AMEND-038-fmine-public.md) (`fmine-public` → 32,600, `bd-sjrh.2`).
- See `xtask check-loc-includes` (printed by `xtask check-all`, `bd-7o8o`) for external `include!()` / `#[path = "..."]` Rust LOC stored outside owning crate directories.

## Project reality check, December 11, 2026

**INFERENCE.** A finance analyst can replay Barrick workbooks, trace an exception and challenge a changed
number today. The same analyst cannot yet obtain an independently verified company bridge or assess forecast
skill. Keep M0 conditional. No entire M0–M6 milestone has all seven §0.2 proofs here. Use this review to decide
what to demonstrate and what to withhold until `bd-jm5a` records an independently reviewed run.

### What the public run establishes

- **FACT.** At intake local `main` was `bc260ce9`, 38 ahead and 8 behind `ba528487`. The GitHub API confirmed
  both remote branches at `ba528487` with zero tags and zero releases on December 11. The eight remote-only
  commits include PDF identity binding and runtime recovery. Their integrated behavior remains untested.
  Concurrent edits included CLI dispatch, verb descriptions and a 44th fuzz target. The native debug CLI
  (`764742bf176fb048c82bea98a3f2fc6f265d9e01564804bc59417423605bfebf`, SHA-256) came from that shared tree.
  No signed release or deployed site was verified. The plan header's 15-crate scaffold is historical.
- **FACT.** `fmine assure public --issuer barrick --json` with Q2, Q3 and no bound, followed by `check citations`
  and `assure replay`, exercised three distinct scopes. Each repeated byte-for-byte. The earlier local release
  executable also returned the same bytes. The counts below use [pinned epochs](../../repro/barrick/expected.toml)
  and the independent [OOXML reader](../../scripts/oracle/fidelity.py). Digest prefixes identify each run.
  Saved bytes include the final line feed. Removing only that byte matched the replay hash in all three scopes.

| Scope | Visible numeric census | AISC population | Report bytes | Report SHA-256 | Certificate |
|---|---:|---:|---:|---|---|
| Through 2026Q2 | 30,388 in 18/18 books | 2,595 | 79,041,408 | `f4abd18e` | `d222631a` |
| Through 2026Q3 | 33,722 in 20/20 books | 2,915 | 88,875,415 | `b7a8d2bd` | `fa0d4706` |
| Default with local reserve appendix | Same Q3 books | 2,915 | 88,894,639 | `0f6210bd` | `206e2c12` |

- **FACT.** Use `--through 2026Q3` for the workbook pin. The default can bind additional reserve evidence
  ([selection](../../crates/fmine-cli/src/reserve.rs), [M0FQ frame](../../crates/fmine-cli/src/assure_report/figures.rs)).
  The README's unqualified command therefore needs a scope check. Q3 returned states i–v of 2,737 / 3 / 4 / 101 / 0
  plus 70 unpublished. Six hidden AISC tables (435 instances) were outside the visible scope. The Mine Stats
  ledger retained 10,248 records, 29 infeasible components and two joint-only conflicts.
- **FACT.** Q3 and default citation checks passed for 29,922 workbook values and 7,929 derivations each.
  Changing state i from 2,737 to 2,738 in a saved copy triggered `FMINE-REF-508` and `FMINE-REF-505`, both exit 8.
  **OPEN.** These checks cannot detect a population omitted on both sides. Reconcile all visible numeric cells,
  the eligible numeric site-quarter keys and named exclusions independently (`bd-272`). Repeat the historical
  leaf perturbations on the accepted build. The four state-iii cases need challenge packets (`bd-urub.2`).
- **FACT.** The [real Q3 script](../../tests/e2e/m0_public.sh) passed 5/5 on the shared-tree binary.
  It logged 20 workbooks, 13,163 identities, 12,168 vintage comparisons, zero uncited values and the same
  `b7a8d2bd` report hash. The absent and altered workbook cases gave `FMINE-REF-506` (exit 5) and
  `FMINE-REF-505` (exit 8). Its log records checkout `8e07241f`, which does not attest to the binary build.
- **FACT.** The [W1 extractor](../../scripts/oracle/mine_stats_extract3.py) with openpyxl 3.1.5 and
  [paired reader](../../scripts/oracle/mine_stats_vintage_census.py) matched 25,348 locations in 11 Mine Stats
  books, including 20,925 displayed numbers, 1,410 nil, 3,007 inapplicable and six missing. All 7,670 pairs
  matched. Following [E866–E868](../../planning/mor/MOR_CASE.md), the [AISC reader](../../scripts/oracle/vintage_census.py)
  yielded 4,388 pairs plus 110 located on the separate co-product row. All 4,498 matched by both locators
  and stored values, including 141 Loulo-Gounkoto withheld pairs. In-memory removal, duplication, changed
  state and changed value were each detected. These populations overlap the cell census. Do not add them.
- **FACT.** All 2,915 AISC identity keys matched over 39 visible tables in nine books. Comparing the
  [displayed census](../../scripts/oracle/census2.py), [share](../../scripts/oracle/share_census.py) and
  [region](../../scripts/oracle/region_census.py) rules to the run left **two classification differences**.
  In `Barrick_Q3_2026_AISC.xlsx` on both `Q3 2026` and `YTD Q3 2026`, L9 is zero before total cash costs,
  L16 is three in the sustaining block and L19 is the cost-of-sales rate. The earlier reader tests either
  adjustment and refuses. [The operating-block rule](../../crates/fmine-public/src/aisc.rs) introduced in
  `f9f6a33d` admits both. **INFERENCE.** Applying half-unit bounds to L5 and L18, the ranges of
  1,000 × 144/93 and 1,000 × 409/233 overlap the printed 1,555 and 1,756 intervals respectively. Applying
  Kibali's 45% again misses both. Keep E859 intact and disclose the rule change (`bd-oqgl`).
- **FACT.** For `clm_b738da181404ff36975b4684c7e56436`, the quarterly L19 rate in USD/oz,
  `claim show`, `why` and `trace` through Q3 returned root `fa0d4706`. The trace stops at the source
  cell (workbook SHA-256 prefix `bf3a2a6c`), with the leaf's ownership basis marked unprinted. The identity
  calculation above uses additional rows. The same ID through Q2 refused with `FMINE-REF-201` (exit 3).
  Read-only MCP listed 102 tools and zero prepare actions. All four MCP replies matched the corresponding
  CLI JSON after canonical ordering. Raw key order differs, consistent with the
  [MCP serializer](../../crates/fmine-mcp/src/server.rs). This comparison used a local subprocess.
- **FACT.** All 11 registered PDF byte/hash pairs matched. Only 10/11 distinct filing link filenames were
  located locally. `Barrick_Q3_2026_MD-A.pdf` was missing by that name. The default report lists 146 readings,
  68 accepted items, ten single-reader keys and two ties. No `company_figures` block was present. Its seven
  cutoff cases use reference arithmetic (six exact, one within rounding, zero source-verified). The cutoff
  and reserve sections each report `gate_eligible=false` despite the workbook run's top-level `true`.
- **FACT.** North Mara's 2026Q1→Q2 waterfall produced six bars, four with indeterminate sign. The selected
  Barrick reserve replacement refused with `FMINE-REF-202`. Q2 recovery gap, North Mara guidance completion
  as of October 31 and the Q2 track record refused with `FMINE-REF-201` for missing supporting reads.
  Each exited 3. The last three synthetic controls ran. These refusals leave the requested answers unavailable.
- **FACT.** The [FY2026 nowcast](../../forecasts/fy2026/manifest.toml) (22 rows) and
  [Q1 2027 forecast](../../forecasts/q1-2027/manifest.toml) (three rows) passed record verification. Their
  primary RFC 3161 record receipts both verified at 2026-12-08 20:52:31 UTC. The Q1 README's outstanding-proof
  text predates issuance. In the synthetic cohort two of three resolved and both were inside, giving whole-cohort
  coverage bounds of [2/3, 1]. **OPEN.** Actual outcomes and performance against both frozen baselines.

### Vision checklist and next decisive tests

**INFERENCE.** Each row assesses the full §4.1 goal. Partial means useful pieces exist. Unproven marks a
missing demonstration of the claimed result. The middle column gives observed or recorded evidence. The right
column gives the next test or decision, with §5 scenario numbers. Field work needs an authorized tenancy.

| Goal | Status and evidence | Next decisive test |
|---|---|---|
| 001 Claims | Partial. Claim types and workbook replay work. Doctor citation testing fails. | Trace each admitted total and reject a one-unit change (`bd-xh5p`). |
| 002 Forecasts | Partial. Two dated public cohorts, no measured skill. | NS-04. Score original vintages and register Q2 on time (`bd-076`, `bd-zlqa`, `bd-8457`). Derive a range with common site shocks beside the track record (`bd-ikn5`, `bd-8j2c`). |
| 003 Uncertainty | Partial. Untested-blend bounds and paired alarms run on controls. | NS-12. Route the first F2 crossing to one dated review and test comprehension (`bd-1k70`, `bd-260`). |
| 004 Exploration | Unproven. Effort, detection and three-part models exist. | NS-08. Compare MapMark4 and measure held-out Nevada lift with nulls (`bd-235`, `bd-n5xw`). NS-09. Vary dry-hole detection without moving regional probability to unobserved ground (`bd-guus`). |
| 005 Drilling value | Partial. Synthetic EVSI, tree portfolios and sequential VOI exist. | Compare equal-accuracy holes used against myopic VOI, retain fallback below 20% saving (`bd-guus`). |
| 006 Sample custody | Partial. Desurvey, QA/QC and live umpire worksheet. | Verify format parity, embargoes and dated corrections through the pilot overlay (`bd-198`, `bd-ou9p`, `bd-204`). |
| 007 Subsurface | Partial. Grid and Strata G1 benchmarks are scoped. | Regenerate bricks, check panel coverage and independent QP replay within a day (`bd-240`, `bd-268`, `bd-269`). |
| 008 Simulation | Partial. [KILL-3](./INT-FSIM-001.md) retains lift-only geometry. | Check lift drift and validate each physical use independently (`bd-d2l5`, `bd-246`, `bd-318`). |
| 009 Geotechnics | Partial. Section calculations do not establish reliability. | NS-13. Exercise stale and conflicted triggers and one year of prospective mapping (`bd-248`, `bd-wpmy`). |
| 010 Plan gaps | Partial. Historical local pit parity on 11/11 MineLib cases. | NS-16. Report bound, sampling error and reconciliation bias on the site's plan (`bd-6rf8`, `bd-270`). |
| 011 Ore mix | Partial. The route-blend example runs. | Compare policy cost after disputed stock, untested ore and actual posting basis (`bd-bud6`, `bd-zpu6.2`, `bd-221`). |
| 012 Twin | Unproven. Read-only event and fleet models exist. | NS-17. Measure joined cycles, calibrated shifts and cited material lineage (`bd-sw2g`, `bd-255`, `bd-6xti`). |
| 013 Processing | Partial. Raw-balance example and scoped heap test. | NS-18. Run independent balance fixtures, mixed-lot controls and 12 months of scores (`bd-137`, `bd-177`, `bd-q7bu`, `bd-263`). |
| 014 Tailings | Partial. Evidence and water calculations exist. | NS-13. Review full matrices, pond predictions and closure liabilities (`bd-247`, `bd-0pnt`, `bd-301`–`305`). |
| 015 Workforce | Partial. Assigned-roster checks do not forecast shortfalls. | NS-19. Score joint absence risk with protected inputs and control evidence (`bd-g8t5`, `bd-k0zp`, `bd-ooix`, `bd-249`). |
| 016 Reconciliation | Partial. TOUCH-01/02 recorded 2,000 linear and 400 bias replicates. | NS-03. Test site parity and localize a sampler bias (`bd-206`–`210`). NS-10. Resolve or flag conflicting survey, dispatch and scale inputs (`bd-nss9`). |
| 017 Accounting | Partial. [FA admission](./INT-FA-001.md) still lacks release scale, crash and metal proof. | NS-14. Pinned FA, one ERP channel per amount and three sites × three synthetic months (`bd-213`, `bd-l7mc.3`, `bd-218`). |
| 018 Metrics | Partial. Descriptive waterfall works, source coverage limits the reserve bridge. | NS-01. Separate public cost bars from site-only causes (`bd-208`). NS-02. Render every reserve basis from one cited roll-forward (`bd-bsw3`, `bd-070`, `bd-xzvb`). |
| 019 DecisionCards | Partial. EVSI controls and dated replay exist. | NS-06. Replay two actual choices with all ancestors cut at decision time and seek a decision-changing review (`bd-226`, `bd-2jow`). |
| 020 Capital | Unproven. Scenario and option calculations run. | NS-07. Compare a live deal with walking away before commitment (`bd-84gk`). NS-20. Test joint constraints, tail risk and flip conditions on five hindcasts and paired synthetic decades (`bd-230`, `bd-leu7`). |
| 021 Disclosure | Partial. Register and verification index exist. | NS-05. Reproduce three filings and seek QP acceptance (`bd-22cw`, `bd-mtr4`). NS-11. Reprice dependent claims and preserve filed history (`bd-xoot`). |
| 022 Federation | Unproven. SYNC-01 and WALL-01 record bounded tests. | Measure residency, no egress, sustained intake and seven-day catch-up at two sites (`bd-203`, `bd-243`, `bd-267`). |
| 023 Interfaces | Partial. Doctor, CLI, std TUI and MCP agree on the tested surfaces. | NS-15. Qualify socket paths, release issuance and a real read-only pilot query (`bd-2l8y`, `bd-7obe`, `bd-onu6`). |
| 024 Replay | Partial. CLI replay works. Offline verifier handles certificates, segments and CAS. | NS-14. Recompute AISC from folded postings without services and reject a same-sum substitution (`bd-k9sj`, `bd-ucir`). |
| 025 Testpit | Partial. Sealed synthetic truth and selected recovery gates exist. | Exercise plant, district and panel misspecification against independent controls (`bd-184`, `bd-guus`, `bd-268`). |

### What would change the verdict

**INFERENCE.** On the full [§4.1 promises](../../COMPREHENSIVE_PLAN_FOR_THE_DESIGN_OF_FRANKENMINING.md),
all 25 are partial under §0.2. The table distinguishes 21 with bounded demonstrations from four where the
central result remains unproven. None has all seven §0.2 proofs. Every goal has some
tracked work. That count hides missing tests *within* goals, including a census of unregistered decisions,
incremental recomputation at scale and planning with imperfect execution. A source scan using Rust AST
patterns found zero `todo!` or `unimplemented!` calls in `crates/*/src`. Missing behavior can live outside
a fully functioning API.

**DESIGN.** Use the following work order within each row above. Paths start at `crates/fmine-*/src`, with
the crate suffix first. The middle column identifies a reproducible control or the limit of current evidence.
The last column names the prerequisite and the additional proof. **Critical** blocks independent use of
the public result or its scoring. Other rows are major gaps for the named later use. S is one local change,
M crosses modules, L crosses engines and XL requires external data, hardware, elapsed time or review.

| Goal / plan | Code and current control | Required change after the prerequisite |
|---|---|---|
| 001 §8 | `claim/dag`, `cli/doctor`. PLUMB-E1 exercised 100k DAGs. | **Critical S**. Bind both counter sources, then mutate each count and its supporting record independently. |
| 002 §10 | `claim/forecast_journal`, `calib/ledger`. A dated ledger can be internally consistent and incomplete. | **Critical L**. Start from the decision population, join to registrations and outcomes, then challenge omissions and late ancestors. |
| 003 §9 | `claim/refclass`, `calib/ledger`. E3–E5 controls passed on synthetic inputs. | M. Bind alarm to review and recovery after the reference class is frozen. Keep a null stream and an out-of-model stream. |
| 004 §11 | `infer` Cox fit, `explore/three_part`. Synthetic P1 and the scale case below ran. | XL. Secure licensed coverage, compare both baselines by effort, suppress absolute probabilities below the area floor. |
| 005 §11 | `prospect/portfolio`, `pomdp_voi`. Sequential CLI control ran. | L. After detection calibration compare ≤20-hole trees with enumeration, include setup and wedge costs, withhold VOI sign within two standard errors. |
| 006 §12 | `drill/embargo`, `qaqc/monitors`. Both CORE-02 alarm tests passed. | L. Follow admitted lab files through an embargo, resurvey and correction. Re-query the old anchor and check conserved metal. |
| 007 §13 | `estimate/scheduler`, `geostat/sim`. Eight-brick test and four G3 controls passed. | XL. After repeatable generation, test paging, incremental equality and full independent replay separately. |
| 008 §27 | `geom` sparse grid, `gen/det_families`. The 18 pinned families matched locally. | M. Recheck lift origin before comparing topology, units and conservation on each physical path. Retain lift-only on failed admission. |
| 009 §14 | `geotech/lem`, `geotech/tarp`. Planar and coupled trigger controls passed. | XL. Require benchmark FoS within 0.01 and every registered trigger obligation before comparing prospective mapped events. |
| 010 §15 | `optimize/toposort/stochastic`, `optimize/plan_cert`. Paired VSS controls exist. | XL. Bind actual realization membership and schedule compliance before comparing feasible plans out of sample. |
| 011 §15 | `plan/routes`, `plan/blend`. Horizon routing and fractional schedule inputs replayed. | L. Require admitted feed and price bases. Compare against HiGHS at 1e−7 and bins against McCormick within 1%. |
| 012 §16 | `ops/haul`, `ops/depletion`. Synthetic haul with ventilation and depletion ran. | XL. After export rights, join ≥95% of tonnes, check median shift error within 5% over 12 months, score one vendor. |
| 013 §17 | `plant/flowsheet`, `plant/inventory`. Synthetic biased-sampler and annual balance controls passed. | XL. Reconcile raw and measured plant inputs, then score recovery and throughput together over 24 monthly outcomes. |
| 014 §18 | `tailings/gistm`, `tailings/water`. Combined closure and water control ran. | XL. Review document coverage and stale instruments before a 12-month pond test. Keep closure scenarios separate. |
| 015 §19 | `workforce/roster`, `workforce/ccv`. Synthetic productivity path ran. | XL. After privacy review confirm every historical gap and attested freshness for ≥3 major events. Admit only aggregates otherwise. |
| 016 §20 | `recon/stockpile`, `recon/bias`. TOUCH-06 public controls and posterior example ran. | XL. After site conventions, distinguish shared sampler bias from process loss. Compare parity, historical scores and prospective findings separately. |
| 017 §21 | `fa-bridge/merkle_fold`, `erp_match`. Synthetic cent and posting tests passed. | XL. After pinned admission exercise crashes across send and acknowledgement. Require zero duplicates, ≤128 rows per workpaper and replay. |
| 018 §21 | `metrics/lmdi/waterfall`, `cli/assure_report`. Published cells and unsupported causes coexist. | **Critical L**. Tie the eligible key set to citations and independent intervals before assigning a discrepancy or its cause. |
| 019 §22 | `decide/card`, `decide/bounds`. Downside, investment and coverage examples ran. | XL. After temporal admission, keep losses, regret, flip conditions and the cheapest decisive observation visible to the panel. |
| 020 §23 | `capital/model`, `capital/hindcast`. Independent fractions test and 12 program examples ran. | L. Verify ≤20 binary choices and exact weighted tails before reporting stability per card. Historical and live decisions remain separate XL tests. |
| 021 §24 | `reserves/register`, `reserves/replay`. One public replacement request refused. | XL. Preserve original basis, deck and attestation before rerendering. Show every residual and submit the index for independent review. |
| 022 §26 | `sync/catchup`, `sync/residency_plan`. Both feasible and impossible modelled backlogs tested. | XL. After residency admission measure actual seven-day catch-up within two hours at the stated link rate, including interruptions. |
| 023 §30 | `cli/lib`, `mcp`, `service`. Malformed calls and the robot control have different populations. | **Critical M**. Match versioned artifacts, qualify Linux lifecycle and sockets, then repeat 20 tasks with ≥18 correct and zero writes or wall breaches. |
| 024 §§29,33 | `verify/checks`, `ledger/as_of_replay`. Old-anchor replay passed. | **Critical L**. First bind the saved public result to its source closure. After accounting admission extend offline verification through individual signed rows. |
| 025 §33 | `gen/harness`, `gen/district`. Sealed truth replay and synthetic coverage passed. | L. Link real binary scripts to the acceptance cases at each milestone. Include missing evidence, alternate worlds and retained failing inputs. |

### Decisions in time order

1. **DESIGN. Protect the blind trial now.** The Q3 importer refused `subtotal_member` before extraction.
   There is no measured blind percentage. The [Q4 record](../../repro/barrick/blind_2026Q4.json) pins a 41,027-byte
   registry prefix `9249005a`, prior root `a969738f` and protocol `506aef28`. The current prefix, bounded root and
   protocol are `8f369bbb`, `fa0d4706` and `9b4cd38c`. Preserve the recovered combination below and test the
   sealed extension (`bd-flsk` → `bd-ravk`). §37.3 requires public commit and binary hash before disclosure.
   The final release `bd-e6vz` depends on `bd-jm5a`. Waiting for it risks losing the trial. Record the M1
   deferral and actual outcome separately (`bd-s9j3.4`), including a late or inadmissible run.
2. **DESIGN. Finish one reviewable M0 package.** Bind the exact executable, eligible keys, missing pages,
   two independent readings, company labels, issuer conflicts and replay to the same cut (`bd-272`, `bd-504e`,
   `bd-066`, `bd-bsw3`, `bd-i7d6.1`–`.3`, `bd-074`). Keep development [waivers](./DECISION-2026-12-08-owner-gate-approvals.md)
   distinct from observed reviews. A measured blind result below 80% or two finance reviewers reporting
   nothing new (`bd-075`) moves the public engine to fixtures and shifts priority to reconciliation and exploration.
3. **DESIGN. Preserve the scoring clock.** Register Q2 before April 1 UTC if eligible. Score FY and Q1 on
   their original publications even if Q2 is unavailable. Start guidance with `bd-bi9f.1`, then check completion,
   JV differences and cited disclosure (`bd-230t`, `bd-xzvb`, `bd-vnik`). Carry nulls and unresolved cases.
4. **DESIGN. Test the business premise.** Pursue a recovery-led Lumwana shadow pilot and fund the public
   alternative from M1. Require agreement, security, no egress, 8–12 historical quarters, two forward quarters,
   a reviewed new finding (≥1% contained metal or the agreed monetary threshold) and ≥50% effort reduction or
   co-signature (`bd-199`–`212`, `bd-chwo`, `bd-waw3`). No agreement by month four triggers M2′ preparation.
   Without data by month seven use public assurance, Nevada and deal cards. One null allows one more site.
   At month 12 require a cited executive use on either path or rescope before M3 spending (§34.5).
5. **DESIGN. Expand only the qualified uses.** Preserve the FA draft fallback, the no-lift exploration
   fallback and the vendor optimizer on any parity miss. M5 needs three adopting sites, 24 site-quarters
   and three complete facility matrices (`bd-2jfn`). M6 needs a calibrated plan comparison with intervals
   and an actual external agent citing a certificate (`bd-kj90`). No system signature or operational control.

### Acceptance decisions that can change the work order

**FACT.** [PublicAssuranceReport::gate_eligible](../../crates/fmine-public/src/lib.rs) tests only
`lane == Lane::Public`. The [public report subtitle](../../crates/fmine-report/src/public_m0.rs) displays the
boolean. It says nothing about missing keys, a reviewer's signature, a cutoff source or a reserve bridge.

**DESIGN.** Make the analyst's first question answerable for a single number. Starting at the filed value,
show its key, inclusion rule, ownership basis, integer or rounding interval, identity state, reader disagreement
and raw location. Start the second reader from the original source list before running the importer. Reconcile
the union in both directions, including hidden, unpublished and repeated keys. Drop one key from both derived
lists and replace another with an equal value on the wrong basis. Either defect must survive the comparison
as a named exception. Present the lane, each section's evidence and the reviewed gate decision separately.
Preserve the sealed bytes and scope of old reports.

**DESIGN.** Run the trial and review on separate clocks. Before disclosure restore the pinned executable,
prefix and protocol without the build machine, then admit only the new files as data. After disclosure keep
the very first attempt even on failure. Publish a blind percentage only with admissible timing and an
independent denominator. Work on today's importer and company bridge can continue in parallel. A corrected
importer may repair known-file fidelity but can never repair the first-attempt result.

**DESIGN.** Test the decisions below through existing binaries. Reuse [the M0 script](../../tests/e2e/m0_public.sh),
the [event writer](../../tests/e2e/harness.py), [integration tests](../../crates/fmine-verify/tests/) and
[specialist scripts](../../scripts/e2e/). Only M0 has a milestone script in `tests/e2e` here. Extend the
closest test for each missing case. A generated world can establish correct handling of absent human evidence.
It cannot stand in for that evidence.

| Decision | Positive control | Single change that must affect the decision |
|---|---|---|
| M0, dispute a published identity (`bd-074`) | Rebuild one cited cell, its interval and challenge packet on the selected cut. | Exchange equal-valued cells across ownership bases. Reject the packet even if the amount still agrees. |
| M1, trust a retrospective decision (`bd-cewj`) | Reproduce a sealed bias, original vintage and dated loss comparison. | Supply a later fitted parameter. Return the leakage path. Removing the later input must restore the original bytes. |
| M2, propose an investigation (`bd-7ehc`) | Rebuild a shadow monthly pack with site definitions, causal alternatives and a predeclared materiality test. | Substitute a shared biased sampler for independent measurements. Require ambiguity or refusal. Use M2′ without authorized data. |
| M3, rely on group AISC (`bd-m23m`) | Rebuild a signed month and reserve history offline from attributed rows. | Exchange equal-cost JV entries between entities. The group sum stays fixed but the affected ownership trace fails. |
| M4, buy information (`bd-h04g`) | Score an effort-adjusted district and compare a dated earn-in with waiting on the same scenarios. | Change only a discovery made after the cutoff. Prior choices must be unchanged. Insufficient positives withdraw the lift claim. |
| M5, rely on a group pack (`bd-8j2c`) | Join distinct site periods, current instrumentation and explicit review of alerts. | Repeat one site under an alias or age a reading. Neither adoption nor affirmative evidence may increase. |
| M6, prefer one plan (`bd-k92y`) | Reproduce a feasible plan, disjoint paired valuation and an external read-only citation. | Rename a reused training realization. Reject the out-of-sample claim even when every set ID differs. |

**DESIGN.** Save the command, before/after anchors, input and executable hashes, refusals, exits, digests and
timings in the existing NDJSON. Retain a replayable failure in its original tenancy. Repeat bitwise-portable
families across instruction sets and profiles. Compare machine-bound digests within the declared class.
Any missing criterion remains open even if its script exits zero.

**DESIGN.** Issue pairs below name the change followed by the independent challenge. The check on the
reviewed executable (`bd-ptrg`) joins the bill of materials, authority and citation repairs. It can run
before issuer review. The later tests have separate clocks.

| Capability | Change → challenge |
|---|---|
| Public reliance and decision completeness | `bd-3sbi` → `bd-oqgl`, `bd-2u9x` → `bd-g7pv` |
| Incremental estimation | `bd-o7rb` plus regeneration `bd-240` → `bd-i7ny` |
| Capital scale and stability | `bd-oul0` → `bd-uzcq`, `bd-cp01` → `bd-ivt7` |
| Execution and held-out valuation | `bd-uxg1` → `bd-pu75`, `bd-tzgq` → `bd-n9k9` → site evaluation `bd-270` |

### Quantitative checks before using a ranking

- **INFERENCE.** With a frozen population of N, k hits and m unresolved, the possible coverage is
  [k/N, (k+m)/N] as in [the cohort scorer](../../crates/fmine-calib/src/cohort.rs). At the §17.9 and §15.11
  70–90% band, 24 resolved observations require 17–21 hits. At 16 hits with two still unknown, 16/22 appears
  acceptable while 16/24 fails. Report the range and defer the verdict. Pond levels at 12 require 9–10 hits.
  These are exact counting limits. They say nothing about sampling uncertainty. Keep months paired across
  recovery and throughput, preserve common site shocks and show effective sample size alongside raw counts.
- **DESIGN.** For a disputed pile, minimize and maximize the releasable dry tonnes and metal over all balances
  consistent with survey, scale, dispatch, shared biases and error bounds. An empty set is a conflict. If two
  feasible allocations reverse the preferred blend, expose both witnesses and the measurement needed to choose.
  Test with identical mass but different grades. Do not pass a midpoint downstream as measured inventory.
- **INFERENCE.** For synthetic losses of 0, 10 and 30 units with respective masses 0.7, 0.2 and 0.1, the
  worst fifth has mean 20. It uses half of the middle atom. Check that result independently by minimizing
  t + 5 E[max(loss − t, 0)]. Enumerating 20 binaries means 1,048,576 subsets before feasibility filters.
  [The current limit](../../crates/fmine-capital/src/lib.rs) is eight. [Selection stability](../../crates/fmine-capital/src/stability.rs)
  is optional and uses a 16-bit mask. Neither an increased limit alone nor a count of emitted cards suffices.
- **FACT.** [PCPSP evidence](../../crates/fmine-optimize/CONTRACT.md) reports nine nonzero best-known
  comparisons within 3% and a zero reference for w23. Against certified bounds the counts are 7/10 within
  3% and 9/10 within 5%, with zuck_medium at 7.1%. The [test](../../crates/xtask/tests/pcpsp_schedule.rs)
  prints its verdict. A successful process exit cannot decide the threshold. No new MineLib run here.
- **DESIGN.** For §15 fix the optimization population, then pair both feasible plans by identical held-out
  realization keys (≥200). Keep optimization gap, sampling error and reconciliation bias distinct. Test the
  calibrated arm against underdispersion and systematic bias. Require both bad arms to trigger M-PUSH-1
  before publication. A positive lower confidence bound, independently supported calibration and robustness
  to execution are required to recommend switching. Otherwise retain the deterministic default. For correlated
  realizations, resample independent worlds with their shared shocks intact and report sensitivity to grouping.

### Verification boundary

- **FACT.** With network and writes denied, 37 worksheet examples and 21 additional invocations each
  returned success twice with identical bytes and all four authority flags false. The latter included
  synthetic operational examples and `robot schema all`. Appending an invalid option to each of the
  129 registered paths returned 129 structured usage errors, exit 2 and all flags false. In 42 cases the
  [verb hint](../../crates/fmine-cli/src/lib.rs) differed from the full registered path, including journal
  families. A usage error proves neither valid execution of that verb nor a fresh agent's success.
- **FACT.** Native release tests via RCH on Apple M5 Ultra, aarch64, 256 GiB, shared checkout. The
  [P6 fixture](../../crates/fmine-infer/tests/bd_233_spde_cox.rs) has 1,000,000 nodes and 25 fixed observations.
  Three runs took 1.383, 1.357 and 1.438 s to fit, and 1.324, 1.324 and 1.572 ms to query. The
  [column test](../../crates/fmine-array/tests/fmt_col_1_bench.rs) processed 10 million intervals in
  122.37 ms for the timed operation. The [grid test](../../crates/fmine-geom/tests/gate_bm_01.rs) measured
  a 1.351 RSS-delta to payload ratio at 100,544,625 active cells. These are fixture results. G4 requires
  full estimation and incremental update, including peak memory, on a different workload.
- **FACT.** The [Corebox rebuild](../../crates/fmine-verify/tests/gate_core_01.rs) missed its 900 s budget
  on the same host. One run with the default eight shards and 16 compositing threads took **1,320.0 s** for
  100,000 holes and 20 million intervals. Feed took 969.2 s, indexes 126.1 s and 10 million composites
  214.1 s. The wall clock includes other overhead. Ledger generation (243.8 s) and subsequent head checks
  are outside the target. All 150 head checks ran before exit 101 on elapsed time. Worst relative
  conservation error was 2.18 × 10⁻¹⁶. The binary SHA-256 begins `3a7f37b1535a62fc`. [Earlier runs](./GATE-CORE-01.md)
  used 12 shards and 24 threads at a different revision. **OPEN.** Compare identical inputs at matched
  load, storage and concurrency before attributing the difference to a change in the code (`bd-0mha`).
- **FACT.** The [storage rebuild](../../crates/fmine-verify/tests/gate_store_01.rs) timed 360.4 s against
  900 s on eight shards for 100,000 holes and 10 million intervals. Its historical query checked 150 holes
  in 2.26 s. All 150 head checks passed, exit 0. The test binary SHA-256 begins `70548a8a4c2acb44`.
  This is a workstation measurement.
  Reference-site performance remains open.

- **FACT.** Recovered [artifact 15325856520](https://github.com/Dicklesworthstone/franken_mining/actions/runs/46235868175/artifacts/15325856520)
  from `6d933570` on December 11. The archive and Mac executable matched both SHA-256 pins. GitHub reports expiry
  on **February 27, 2027 at 06:58:42 UTC**. Use the registry, expected values and seven protocol files from
  `3977d7f7`. All four historical bindings matched. With network denied, the original executable read the 20
  hash-verified workbooks twice and produced the exact pinned Q3 root and anchor. Both reports were 87,644,090
  bytes, SHA-256 `65b63e48f1bf528e982c18f9e1dbdea46dc8ce2019ba819975dd80c78f14a6a8`. This establishes the
  historical control only. Separately, `/bin/bash scripts/test_register_vintage.sh` passed 132/132 offline
  synthetic cases with today's readers. Durable custody, signed release qualification and Q4 scoring remain open.
- **FACT.** [Runtime posture](../adr/ADR-RUNTIME-POSTURE-01.md) specifies synchronous std binaries. Two of
  15 foundation entries are linked, `asupersync` 0.6.2 and `fsqlite` 0.5.1 (two of 11 marked for consumption).
  Adapter parity cannot confer sibling admission (`bd-s7mp.5`).
  The [LOC decision](./DECISION-2026-12-08-loc-budget-telemetry.md) makes the ceiling
  telemetry despite older §0.2 wording. Of 25 gate files, 23 describe passes of varying scope. BULL-01 and
  PIN-06 remain conditional. Prior host measurements and owner waivers stay scoped to their records.
- **FACT.** At intake 635 of 764 issues were closed. The 49 issues labelled `reality-check-2026-12-11` include
  the parity repair and 48 open follow-ups. **INFERENCE.** Existing tasks alone left gaps between
  capabilities, particularly independent trial retention, quarterly scoring, stockpile admission, deck changes,
  offline posting replay, district lift, live deals, alarm review, feed lineage and crew risk. Even full
  implementation cannot supply an independent reviewer, a future outcome or an adopting site.
- **FACT.** The revised graph has 813 issues, 636 closed, 139 open, 35 in progress and three explicitly
  blocked. `br ready --limit 0` returned 51, including 29 from this review. No blocking cycles. The 13
  tracks in `bv --robot-plan` put `bd-240` first by work unblocked. Triage favors `bd-bi9f.1`,
  `bd-i7d6.1` and `bd-22cw`. **INFERENCE.** Start guidance and assurance evidence alongside Q4 custody.
  The graph forecast places all 177 unfinished issues by December 12. That cannot include next quarter's
  outcomes or a year of prospective mapping. Use the decision dates above for scheduling.
- **FACT.** All 357 plan rows map to issues. The deeper pass at `8e07241f` added 23 issues and revised
  15 by appending evidence or dependencies. No status changed. The 49 review issues have distinct
  acceptance texts. The five refinement passes covered missing decisions, dependency order, independent
  tests, failure evidence and a final check against all 25 goals and 20 scenarios. The last found no
  further issue changes. `xtask check-beads` passed 813 records with 636 distinct closure reasons and
  two historical close-window warnings.
- **FACT.** Clean baseline `bc260ce9`, RCH Linux `trj` build `30149093326061618`, recovered exit 101.
  `cargo test --workspace --locked --no-fail-fast` reported 5,425 passed, 16 failed and 88 ignored across
  439 summaries. Six issuance paths refused an unavailable build revision. A seventh rejected `unknown` as
  the caller-supplied Git SHA. Two tests hit Unix socket path limits.
  Four concerned a stale inventory, two count assertions and invalid close references. Three more exposed
  the SBOM expectation (`bd-fd2z`), a compile-fail example flagged as a write (`bd-ca4l`) and two unsupported
  doctor counts (`bd-xh5p`). The last finding is outside the Barrick report.
- **FACT.** Clean Linux retest at `8e07241f9e92b7b804228974e588d24b4f9cfb16` on `trj`, RCH job
  `30149093326061734`, returned **101** after same-job recovery and terminal acknowledgement.
  `cargo test -j 2 --workspace --locked --no-fail-fast` gave **5,429 passed, 12 failed, 88 ignored** across
  439 summaries. The tool catalogue, documentation drift, workspace checks and M0 integration failures
  cleared. All 12 remaining failures were present at intake. They comprise seven issuance cases, two
  socket paths and the three individual failures above. An earlier worker refused disk admission before
  running tests. It contributes zero results.
- **FACT.** `0696d523` and the receipt corrections under `bd-17y1` preserve the original gate verdicts.
  Native Mac checks passed 111 registry/MCP tests, two documentation tests, two M0 integration tests and
  all five shell steps. An equal-count tool substitution failed at 129/129. A short temp path passed both
  socket suites and five supervision tests. Both applicable issuance tests passed on Mac. Six require Linux.
- **FACT.** `cargo fmt --check` passed. Via RCH, `cargo clippy -j 2 --workspace --all-targets -- -D warnings`
  passed on the four-file overlay (`ts1`, `30149093326061664`). `cargo check -j 2 --locked --manifest-path
  fuzz/Cargo.toml --all-targets` passed on 43 committed targets (`vmi1152480`, `30149093326061634`).
  `cargo run -j 3 --target aarch64-apple-darwin --locked -p xtask -- check-all` and its focused regression
  passed on the shared workspace (60 contracts, 129 verbs, 44 fuzz sources counted, two closure-window warnings
  and non-blocking LOC warnings). `cd web && bun test src` passed 19/19 with 17,924 assertions.

## Project reality check, December 10, 2026

**INFERENCE.** FrankenMining has crossed a substantial engineering threshold since the December 5 review: all 60
workspace crates (`614,147` Rust LOC, 60 contracts, `0/0` `L-6` bare-`f64` debt on K/E signatures, 41 compiling
libFuzzer targets) execute live domain workflows across every subsystem, M0 Barrick workbook assurance reproduces its
pinned `2026Q3` state root byte-identically, both FY2026 and Q1 2027 forecast records carry offline-verified DigiCert
RFC 3161 timestamps, `GATE-ROBOT-01` (20/20), `GATE-STRATA-G1`, and `GATE-PUSH-BLEND` passed, and GitHub Actions has
been removed in favor of `/dsr`. However, live binary execution and `CONTRACT.md` §10 inspection uncovered two
immediate M0 surface defects (`fmine doctor` returning `healthy: false` on retired LOC ceilings; `fmine-tui
--check-gate` emitting `INT-FTUI-001` `passed: true` without `frankentui` in `Cargo.lock`), six drifted truth docs,
four unrecorded verified gates, an unratcheted rise in exiled `include!()` tests (`98` files / `45,796` LOC), and
untracked deep-architecture gaps in `fmine-runtime`, `fmine-projection`, `fmine-geostat`, `fmine-lp`/`fmine-optimize`,
and M4–M6 operational engines. Supersede this snapshot once `NB-19` (`bd-c36z*`) closes, `/dsr` signs `v0.1.0-m0`,
and the remaining M0 human/prospective gates (`bd-i7d6.3`, `bd-s9j3.4`) resolve.

### Evidence from this review

- **FACT.** Source baseline `1e23a73a` (clean `main`, 60 crates, 60 contracts, 128 verbs, 34 active refusals) passed
  `cargo fmt --check`, the cached release `xtask check-all` (`GATE-LAYERS-00`, `check-det` 871 files / 0 violations,
  `stack-lock` 15/15, `gate-oracle-01` 0 oracles in closure, `check-refusals` 0 warnings, `check-verbs` 128,
  `INT-AS-001a`, `contracts` 60/0/0, `check-beads`), RCH Linux `cargo check --locked --manifest-path fuzz/Cargo.toml
  --all-targets --offline` (41 fuzz targets on worker `vmi1227854`), `cd web && bun test src` (19/19 tests, 17,924
  assertions including 3-ISA `wasm32` `PO-NUM-2`; `web/out/plan.md` = `842,526` B matching HEAD), and independent
  `python3 -I scripts/oracle/fidelity.py` across all 20 registered Barrick Mine Stats workbooks (20/20 PASS).
- **FACT.** Live `fmine assure public --issuer barrick --through 2026Q3 --json` exited `0` (`88,875,415` B, SHA-256
  `b7a8d2bd3df519bb9c6af6ba1ea8e320d743b85975ef7ca374d9fad3314226cd`, certificate
  `fa0d47067f89a851c28947f2d5b123f14eabce1bc7acbf9371520368d2114c43`, anchor `anc_d22409f6582f4c2124d8936a135cd8ac`,
  all four `INV-002` flags `false`). `xtask forecast-record-verify` passed both `forecasts/fy2026` and
  `forecasts/q1-2027` against DigiCert (`2026-12-08T20:52:31Z`; secondary FreeTSA receipts remain absent). Thirteen
  synthetic domain verbs (`geotech tarp`, `tailings gistm`, `workforce roster`, `ops haul`, `ops blast`, `acct check`,
  `explore portfolio`, `strata krige`, `strata estimate`, `plan refractory`, `view export`, `robot-docs`, `assure
  public --synthetic`), `metrics waterfall`, `fmine-mcp` (`initialize` + `tools/list`, 128/128 verbs), and
  `fmine-tui --demo --once --plain` all returned exit `0` with `INV-002` all-false; `recovery gap` and `track-record`
  cleanly returned exit `3` (`refused`) pending PDF second-read ingestion.
- **FACT.** Live verification caught two concrete M0 surface bugs and three governance drifts:
  1. `fmine doctor --json` returned `"healthy": false, "findings_count": 2` on clean `HEAD` because
     `crates/fmine-cli/src/doctor.rs:435-441` still fails on retired LOC ceilings contrary to
     [DECISION-2026-12-08-loc-budget-telemetry.md](./DECISION-2026-12-08-loc-budget-telemetry.md).
  2. `fmine-tui --check-gate` emitted `{"gate":"INT-FTUI-001","passed":true}` (`crates/fmine-tui/src/gate.rs:90`)
     while `frankentui` is absent from `Cargo.lock` (only 2/15 `franken-stack.lock` foundations — `asupersync =0.6.2`
     and `fsqlite =0.5.1` — are currently linked), violating Plan §34.2 (`R7-C017`) and `ADR-RUNTIME-POSTURE-01.md`.
  3. External `include!()` / `#[path]` test files in `crates/xtask/testdata/` grew from `67` files / `31,709` LOC
     (Dec 8) to `98` files / `45,796` LOC (Dec 10); six truth docs (`GATE-BULL-01.md`, `repro/barrick/README.md`,
     `THREAT-MODEL-M0.md`, `README.md`, `AGENTS.md`, `docs/delivery/README.md`) drifted post-Dec-8 (notably
     `repro/barrick/README.md` still instructing deleted `.github/workflows/blind-binary.yml`); and four verified
     gates (`GATE-GEN-01`, `GATE-FSIM-DRIFT`, `GATE-PIN-06`, `INT-AS-SEC-001`) lack `docs/delivery/` records.
- **FACT (disclosed checks not run).** Full workspace `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace` were not re-run locally during this audit (host load average ~120 and `sbh check --need
  20G` flagged `/System/Volumes/Data` at 4.9% / 183.5 GiB free); `scripts/test_register_vintage.sh` was cancelled
  under heavy host contention. No claim of fresh full-workspace test pass at `1e23a73a` is made here.

### Bridge plan & newly created beads (27 beads under 5 epics, 5 refinement rounds)

**DESIGN.** Eleven `NO_BEAD` gaps (`NB-A`..`NB-K`) complementing the 127 pre-existing non-closed beads were mapped into
five epics (`NB-19`..`NB-23.7`, all labeled `reality-check-2026-12-10`) and refined across five plan-space convergence
rounds to zero audit findings, zero `L-1..L-6` violations, zero priority inversions, and zero cycles:

1. **Epic 1 `bd-c36z` (`NB-19`, P1 — M0 Truth Coherence & Zero-Drift Governance):** `bd-c36z.1` (`fmine doctor` fix +
   shared S0 `fmine-registry` LOC scanner + 4 planted-fault controls), `bd-c36z.2` (`fmine-tui` `INT-FTUI-001` honesty
   fix + `xtask check-int-honesty`), `bd-c36z.3` (sync 6 truth docs, emit 4 missing `docs/delivery/` gate records, add
   `xtask check-docs-drift`), `bd-c36z.4` (`xtask check-loc-includes` ratchet ≤ 98 / 45,796, feeding `bd-qrnz`), and
   `bd-c36z.5` (companion M0 full-surface E2E gating `bd-e6vz` and `bd-074`).
2. **Epic 2 `bd-87xv` (`NB-20`, P1 — Bedrock Supervision, Obligation WAL & High-Scale Projections):** `bd-87xv.1`
   (S0 `CLRN` clearance + S1 `RegionHost`/`BudgetMeter`/supervisor/rotating WAL + V `fmined` + U `doctor` wiring),
   `bd-87xv.2` (256-seed `LabRuntime` + `SIGKILL` E2E gating `bd-202`, `bd-267`), `bd-87xv.3` (S0 `FMT-POSTIDX-1`
   Elias–Fano/Roaring `WallPostingIndex` curing the `fsqlite` 10⁵-row low-vocab FTS5 crash, shadow-swap compaction,
   structured assay sub-tables, multi-segment catch-up), and `bd-87xv.4` (10⁶-row scale, compaction property,
   1,000-query wall non-interference & `SIGKILL` `ShardedDrillStore` E2E gating `bd-204`).
3. **Epic 3 `bd-049v` (`NB-21`, P2 — Strata Scalability, Exact Hermite DGM/UC/LUC & Multivariate ILR/MAF/PPMT):**
   `bd-049v.1` (anisotropic whitened-metric Morton/Ball-Tree, maximin Vecchia DAG sparse Cholesky, `fmine-estimate`
   brick scheduler), `bd-049v.2` (Hermite DGM/UC/LUC + E029 conditional-bias certificate + ILR/MAF/PPMT +
   `G-STRATA-11`), and `bd-049v.3` (companion parity/analytic/conservation/Vecchia E2E gating `bd-268`).
4. **Epic 4 `bd-vlhi` (`NB-22`, P2 — Pushback Certified Optimization):** `bd-vlhi.1` (`fmine-lp` Ruiz+Pock–Chambolle
   equilibration, presolve, Halpern rPDHG, Neumaier–Shcherbina outward-interval safe duals, Farkas infeasibility and
   unboundedness rays), `bd-vlhi.2` (`fmine-optimize` Bienstock–Zuckerberg via `RmpLpOracle` over `pitflow` + TopoSort
   primal polishing), and `bd-vlhi.3` (netlib 8/8, 1,000-LP safe-dual, MineLib 10/10 CPIT & BZ E2E gating `bd-270`).
5. **Epic 5 `bd-s7mp` (`NB-23`, P3 — M4–M6 Deep-Physics Engines & Sibling Re-Admission, §34.5 Gated; Corebox M2 P2):**
   `bd-s7mp.1` (Highwall Morgenstern–Price/Spencer GLE + IFT Jacobian + ACADS + 3D S² Fisher/Bingham MC), `bd-s7mp.2`
   (Headframe strictly convex Atkinson co-content ventilation + 3D LiDAR `volcert` depletion), `bd-s7mp.3` (Muster
   Callaway–Sant'Anna staggered DiD + Empirical-Bayes productivity, zero PII), `bd-s7mp.4` (Lodestar POMDP sequential
   VOI via K1 `fmine-explore::posterior_grid` + `(1 − 1/e)` cert), `bd-s7mp.5` (governed FrankenSuite sibling
   re-admission tracker), `bd-s7mp.6` (P2 Corebox `DRLR` v1 sibling kinds 15..18 in `fmine-drill/src/records.rs` + pure
   K1 `lab.rs` `OB-LAB` SLA + umpire RMA bias, gating `bd-178` & `bd-204`), and `bd-s7mp.7` (companion cross-subsystem
   E2E).

**FACT.** The updated graph in `.beads/issues.jsonl` contains **764** records (`610` closed, `116` open, `35` in
progress, `3` explicitly blocked; `842` blocking edges, `1,228` total edges). `br dep cycles --blocking-only
--include-closed`, `bv --robot-insights`, `bv --robot-triage`, `bv --robot-plan` (5 parallel tracks, 60 actionable),
and `xtask check-all` (`check-beads`: 764 rows, 0 errors) all passed with zero cycles.

## Project reality check, December 5, 2026

**INFERENCE.** FrankenMining already runs useful public-file assurance and bounded planning and decision
workflows. The strongest evidence is reproduction of registered issuer workbooks and exact answers on
invented inputs. M0's acceptance decision still needs an independent, source-matched evidence package.
The operating-site, accounting and adoption milestones remain partial. The sponsor can use this review
to order the next M0 work and judge when to commit pilot effort. Supersede it when the M0 verdict and
December forecast dispositions are recorded.

### Evidence from this review

- **FACT.** Source baseline `a6af331a7fbdce751fdf61892ce121996733b735` had 60 crate manifests and 60
  contracts. It was 39 commits ahead of public `main` and `master`, both verified at `8c038390`.
  Hosted CI at `8c038390` passed workspace tests and `xtask check-all` on both operating systems in dev
  and release. Strict Clippy, locked fuzz-target compilation and CLI fuzz smoke passed. The latest
  real-file push run at `1a156106` passed Ubuntu with LibreOffice. Mac and cross-OS comparison were skipped.
  The latest scheduled run failed the real-file step on both systems. GitHub listed zero Releases and the
  public site returned HTTP 200. [CI](https://github.com/Dicklesworthstone/franken_mining/actions/runs/47434092073) ·
  [Real-file push](https://github.com/Dicklesworthstone/franken_mining/actions/runs/47417119730) ·
  [Scheduled run](https://github.com/Dicklesworthstone/franken_mining/actions/runs/46494831690)
- **FACT.** Native checks used the retained arm64 Mac CLI with executable SHA-256
  `8bc98b027606c8f29393e0828c3fce0ccf2d59a897c133a37177efc6f0db108c`. The Q2 and Q3 bounded
  `assure public --issuer barrick` runs each produced two byte-identical outputs, passed `assure replay`,
  and matched certificates `0effa0b4…d0e2f264` and `a969738f…8ddf025a`. Each report and all sampled
  command envelopes left the four authority flags false. The default unbounded command also returned
  the Q3 certificate and no Lumwana recovery projection. [Pinned roots](../../repro/barrick/expected.toml)
- **FACT.** An independent Python OOXML reader matched every registered file's SHA-256, byte count,
  all six census fields and its numeric digest against those native receipts. Q2 covered 18 workbooks and
  30,388 visible numeric cells. Q3 covered 20 and 33,722. Q3 emitted 25,348 Mine Stats Claims and 36,336
  canonical source-cell Claims across both families. It classified 2,915 AISC instances, with
  states i–v of 2,737 / 3 / 4 / 101 / 0 and 70 not published. It emitted the workbook and identity
  consistency histories. The visible-cell census includes comparative contexts outside the
  plan's numeric site-quarter population. The exact gate denominator, complete independent
  classification, signed (iii)/(iv) review and filed-page checks remain open. The seven cutoff reference
  calculations still report `source_verified=false` and `gate_eligible=false`. [Reproduction kit](../../repro/barrick/README.md) ·
  [Acceptance definition](../../COMPREHENSIVE_PLAN_FOR_THE_DESIGN_OF_FRANKENMINING.md#216-the-metric-engine-fmine-metrics-aisc-aic-c1-geo-reserve-replacement-roce)
- **FACT.** `bash scripts/test_register_vintage.sh` passed all 112 offline cases. The existing Q4
  rehearsal records 3,334 verified new visible numeric cells and 320 AISC identities on the **known Q3**
  corpus. The older pre-release Q3 binary refused the admitted registry before reading the workbooks.
  That invocation has no measured blind fidelity. The unmodified prospective Q4 artifact and dated
  reference population still need their release-time test under `bd-s9j3.4`. [Q3 disposition evidence](../../repro/barrick/README.md#registering-a-new-quarter) ·
  [Q4 rehearsal artifact](https://github.com/Dicklesworthstone/franken_mining/actions/runs/46235868175)
- **FACT.** Fifteen synthetic CLI workflows and `doctor` returned exit 0 on the retained executable.
  Samples covered procurement and capital, drill QA/QC and release arithmetic, plant production and
  balance, matched-cohort reconciliation, routing and schedule, forecast scoring, cost, tables, JV
  capital, guidance and recovery. The reconciliation example reported 83.33% of planned grade with
  100% of planned metal. The checked fractional schedule returned value 30. The weighted forecast
  produced CRPS 0.625. In real-source invocations, reserve replacement retained an
  `FMINE-REF-202` population refusal, and North Mara guidance completion and Lumwana recovery returned
  `FMINE-REF-201` for missing agreeing readings. [Runnable examples](../../README.md#honest-status)
- **FACT.** Both draft forecasts rebuilt from 11 original Mine Stats workbooks. Their 22 and three CSV
  rows matched the checked-in drafts. The previously reviewed receipts `7343db2a…f03647` and
  `4d7d3f22…8fbaf` reproduced against the original registry, SHA-256 `33667a34…a32b565`. On the newer
  registry, the complete envelopes differed only in registry and receipt digests. Checking either
  old receipt on that registry refused with `FMINE-REF-505`. Both live preflights returned
  `FMINE-REF-506` for an absent `manifest.toml`. The two FY2026 rules timestamp files verified.
  The Q1 draft still needs a separate rules proof and both cohorts need attested issuance and an
  independent record proof. [FY2026 handoff](../../forecasts/fy2026/README.md) ·
  [Q1 2027 handoff](../../forecasts/q1-2027/README.md)
- **FACT.** `cargo fmt --check` passed on the audited checkout. Rust keyword and AST scans found no
  literal `todo!()` or `unimplemented!()` in crate source. The RCH full command
  `cargo test --workspace --locked -j 4` returned 103 on worker selection. A focused
  `cargo test --locked -j 2 -p fmine-io -p fmine-public -p fmine-cli --lib` request exceeded the assigned
  worker's slot count. The `-j 1` retry reached source sync and returned 103 on a worker namespace
  conflict before Cargo. The laptop and external target volume returned critical pressure from
  `sbh check --need 20G`. Workspace tests, strict Clippy, locked fuzz compilation and
  `xtask check-all` have no fresh result on this local revision. The hosted and retained native results
  above establish their own scopes.

### Vision and remaining acceptance

| Plan goals | FACT about the current slice | Remaining proof and owner |
|---|---|---|
| 001, 003 · Claims, basis, time and unpriced uncertainty | Typed Claim receipts and public citations preserve provenance. Checked resistance to fabricated authority and numeric claims is scoped to exercised paths. | Apply the existing uncited-number and no-look-ahead controls to the full M0 output. Prove coverage across published verbs and used quantities. `bd-sjrh`, `bd-g507`, `bd-r7lp`. |
| 002 · Forecasts and calibration | Both source-bound drafts replay. Cohort, correction and scoring paths compute known answers on declared populations. | Issue eligible records by the frozen deadline. Score first-published outcomes against the frozen baselines, preserve unresolved members, and report by family and segment. `bd-067`, `bd-0545.3`, `bd-068`, `bd-lkat`, `bd-076`, `bd-263`. |
| 004–005 · Prospectivity and drill VOI | Effort/absence checks, three-part and portfolio slices exist under Lodestar. | Independently reproduce the public tract oracle, run the dated Nevada district comparison with positive counts and uncertainty, and demonstrate useful drill allocation. `bd-233`, `bd-235`, `bd-237`. |
| 006–008 · Drill, Strata and geometry | Desurvey, composites, sequential QA/QC and lifted geometry are executable or have scoped known answers. The restartable ten-million-interval store and 20-million-interval Corebox records have named workloads. | Admit genuine instrument and assay evidence, preserve authority across re-assay, and qualify support-aware, regenerable estimates on an operator dataset. `bd-163`, `bd-178`, `bd-188`, `bd-240`, `bd-315`. |
| 009, 014–015 · Highwall, Freeboard and Muster | Bounded TARP, slope, water, GISTM, closure, critical-control and roster modules exist. | Run actual facility streams and privacy-approved workforce evidence in shadow mode. Keep stale readings, missing requirements and human disposition visible. `bd-247`, `bd-248`, `bd-249`, `bd-2jfn`. |
| 010–012 · Planning and the operating twin | The recorded ultimate-pit gate matches 11/11 MineLib optima. Checked scheduling and blend examples run. The operations crate has telemetry, fleet and geometry slices. | Prove a field-linked stochastic plan with all three gaps and measured stochastic value. Show scored shift predictions and a real external client citing the certificate. `bd-253`, `bd-255`, `bd-270`, `bd-sw2g`, `bd-kj90`. |
| 013, 016, 025 · Plant, reconciliation and synthetic truth | Known-answer plant and Touchstone records, source-bound worksheets and exact synthetic flow and material comparisons establish usable kernels. | Reproduce an authorized site's original pack including unidentifiable effects, record a material finding or a null, and score the original forward outcomes. `bd-177`, `bd-200`, `bd-204`, `bd-206`, `bd-210`, `bd-263`. |
| 017 · Accounting through FA | The debug-subprocess baseline records 10 pass, 2 partial, 1 pending upstream and 1 pending scale out of 14 checks. The actual Workpaper wire limit admitted 110 rows in that test, versus the plan's 128-row target. | Run exact-release posting and recovery with a cited month, resolve the row/byte contract and exercise the documented FA fallback if necessary. `bd-213`, `bd-216`, `bd-221`. [Conformance record](./INT-FA-001.md) |
| 018, 021 · Public metrics and reserves | The workbook path, reported-definition arithmetic and reserve/disclosure adapters exist. Authentic PDF and reviewer coverage remain incomplete. Waterfalls calculate source-bound arithmetic contributions. | Complete M0's independent site-quarter and identity proof. Source-bind the cutoffs, qualify the public company figures and run the three-year reserve and QP replay. `bd-272`, `bd-prmn.9`, `bd-i7d6.3`, `bd-274`, `bd-jm5a`, `bd-224`. |
| 019–020 · DecisionCards and capital | Procurement, constrained bundles, downside and staged-choice paths run on declared assumptions, with synthetic known answers. | Retain the incumbent decision and preparation effort on a real case, reproduce the deciding amount independently, and record actual use or refusal. Run historical cases at their original cuts and qualify the reference class. `bd-50m6`, `bd-230`, `bd-212`, `bd-lsdx`. |
| 022–024 · Federation, agent surfaces and offline replay | The workspace has `fmine`, `fmined`, MCP, TUI, the verifier and scoped lab, wall and cross-ISA records. The lock links one asupersync 0.6.2 pin. | Qualify the distributed artifact, real read-client access and on-prem rebuild without egress. Complete live federation and independent offline acceptance. `bd-073`, `bd-125`, `bd-202`, `bd-203`, `bd-267`, `bd-309`. |

**FACT.** The introductory crate counts in `AGENTS.md` and the README describe earlier scopes.
The current plan contains 357 numbered tasks and the workspace has 60 crate contracts.
The plan's older asupersync 0.5.0 gate labels refer to historical admission criteria. The current lock
and dated runtime admission records document 0.6.2. The service contract describes a working local
daemon and its remaining reach. [Runtime lock](../../Cargo.lock) · [Service contract](../../crates/fmine-service/CONTRACT.md)

### Bridge to acceptance

1. **DESIGN. Protect December issuance first.** The FY2026 draft is a Q4 nowcast with 11 live sites and
   two targets. Q1 2027 is an advance forecast for three named mines. Separately review their source
   workspace, known-at cut, model and author eligibility. Require the actual attestation, original
   input manifest and verified record time within each frozen deadline. Only then publish the approved
   record. Keep first-published outcomes, unscored members and both baselines for the later result.
   Measure forecast value on those outcomes. Matching persistence bounds give the same interval loss
   on the same outcomes.
2. **DESIGN. Close the known-file assurance proof.** On one nominated artifact, independently seal the
   site-quarter population and exclusions. Require the candidate to report every missing, extra or unequal
   cell. Keep the existing swapped-value control, which preserves locators and must fail extraction.
   Independently reproduce the five-state ledger and bind the signed exception and filed-page checks to
   that run. Require the live-dependency controls and fully cited outputs alongside the valid forecast
   evidence. Use `bd-jm5a` for the overall verdict.
3. **DESIGN. Rehearse the exact Q4 artifact and its input contract.** Keep the pre-reading Q3 refusal and
   the successful known-file replay. Address admission before extraction. Seal the independent reader
   before a prospective run, verify executable and registry hashes, and use a per-cell diff when a digest
   disagrees. Preserve the plan's blind threshold and qualified disposition. The real-file scheduled
   cross-platform check stays under `bd-s4oy.3`.
4. **DESIGN. Measure use before widening scope.** Use the existing `bd-50m6` operator experiment: obtain
   a real bounded input set, retain the incumbent decision and preparation time, independently recompute
   its deciding value, and record the sponsor's use, objection or rejection. Follow `bd-lsdx` if the
   site agreement or snapshot deadline triggers the public fallback. Keep M3 spending behind §34.5's
   recognized-use decision. The M4–M6 work still needs its own market, site and longitudinal observations.

**INFERENCE.** All 357 numbered plan rows map to the tracker. That coverage includes the core
architecture and later milestone paths. The audit found two narrower omissions: the original registry
snapshot in the forecast replay handoffs and one owner for the complete M0 verdict across independent
receipts. `bd-ul4c` records the verified handoff repair, `bd-jm5a` owns the integrated gate, and
`bd-272` now spells out the exact denominator and per-cell failure evidence. A completed engineering
queue still leaves genuine author attestations, elapsed outcomes, independent human reads, signed
operator access and observed use as external requirements. Whether reconciliation or a new decision
card changes an actual decision remains open.

**FACT.** The updated graph contains 711 records (521 closed, 125 open, 61 in progress and 4 explicitly
blocked) and 807 blocking edges. `br sync --flush-only` exported all records and cleared the three edited
rows. `bv --robot-triage`, `bv --robot-insights` and `br dep cycles --blocking-only --include-closed`
found no dependency cycle. The only new close is the verified draft replay repair.

## Project reality check, December 3, 2026

**INFERENCE.** FrankenMining can reproduce a substantial public workbook population and run useful
source-bound planning and decision calculations. M0 remains open. The nearest irreversible opportunity is
the December forecast deadline. The largest remaining product uncertainty is whether an operator can use
one of these answers in an actual decision with less effort or a better understanding of the tradeoff.
This update supports the sponsor's M0 work order and the month-12 spending decision. Supersede it when
the M0 verdict and the forecast disposition are recorded.

### What ran

- **FACT.** At intake, public `main` and `master` resolved to `f55ce63d`. The checkout has 60 workspace crate
  manifests and 60 corresponding contracts. Hosted CI passed formatting, strict Clippy, fuzz-target
  compilation and the CLI fuzz smoke test. The workspace tests and `xtask check-all` passed on Ubuntu and
  macOS in dev and release. The exact-revision runner evidence is hosted. A fresh RCH focused test job
  refused during source sync due to a worker namespace collision. A separate clean `check-all` job timed
  out during worker selection. Both stopped before Cargo. The laptop disk check
  `sbh check --need 20G` returned exit 1 with critical volume pressure.
  A concurrent ledger and telemetry change advanced both refs to `8f62a9f3` during the audit. Its CI
  was queued at the follow-up check.
  [Audited run](https://github.com/Dicklesworthstone/franken_mining/actions/runs/47098541713) ·
  [Follow-up run](https://github.com/Dicklesworthstone/franken_mining/actions/runs/47167305207)
- **FACT.** Local native results below used the cached Mac executable SHA-256
  `ab11152a06a783981cc18bf1d8dbc9a54edaaa89535bfc66a8bfdcd5bc9957ba`, whose embedded base is
  `be4fa23a+dirty`. The no-cut `fmine assure public --issuer barrick` returned exit 0 and the Q3
  root. Each bounded Q2 and Q3 invocation produced two byte-identical outputs. Both saved envelopes
  matched on `assure replay`. Certificates matched the 18- and 20-workbook pins, respectively
  `0effa0b4…d0e2f264` and `a969738f…8ddf025a`. Changing the saved Q3 execution-authority flag
  caused replay to refuse with `FMINE-REF-505` at that field. `report public` rendered the Q3 anchor.
  The audited source wires the renderer through `fmine-report`. [Expected roots](../../repro/barrick/expected.toml)
- **FACT.** All 20 workbook lengths and SHA-256 digests matched the registry. The independent OOXML census
  counted 33,722 visible numeric cells and produced the sealed aggregate digest. The separate openpyxl
  reader and vintage comparator checked 25,348 Mine Stats source locations, 7,670 cross-vintage comparisons
  with zero missing, extra or mismatched comparisons, and 29,142 AISC operand references. The comparison
  kept 71 display refusals visible. AISC classified all 2,915 Q3 instances, with ordinal states i–v of
  2,737 / 3 / 4 / 101 / 0 and 70 unpublished. M0 still requires independent fidelity on the numeric
  site-quarter denominator, an independent census of every identity state, and a second reader's
  confirmation of every state-(iii) and state-(iv) item under §21.6.
  [Reproduction commands](../../repro/barrick/README.md)
- **FACT.** Six native synthetic entry points ran on supplied fixtures: the hold-slot procurement brief,
  CRM batch checks, matched-cohort reconciliation, joint plant production, fractional scheduling and
  weighted forecast assessment. The reconciliation example reproduced 83.33% of plan grade with 100%
  of plan metal. The schedule reported value 30 after the checked joint move. These runs exercise the same
  public command paths an operator can call with their own admissible inputs.
- **FACT.** The seasonal FY2026 candidate reproduced all 22 CSV rows and its pinned build receipt
  `7343db2a…f03647`. The Q1 2027 candidate reproduced all three rows and receipt `4d7d3f22…8fbaf`.
  Both FY2026 rules proofs verified. A changed build receipt refused with `FMINE-REF-505`.
  Issuance is still pending for both drafts. The corrected FY2026 preflight reaches `FMINE-REF-506` on the absent
  manifest. [FY2026 handoff](../../forecasts/fy2026/README.md) · [Q1 2027 handoff](../../forecasts/q1-2027/README.md)
- **FACT.** The hosted real-file run at `b2206f6e`, parent of `f55ce63d`, passed Ubuntu workbook and
  LibreOffice checks. Both macOS and the cross-OS root comparison were skipped on that push. The latest
  scheduled run failed the real-file step on both platforms. The public website returned HTTP 200.
  GitHub listed zero Releases. [Real-file push](https://github.com/Dicklesworthstone/franken_mining/actions/runs/47089308685) ·
  [Scheduled run](https://github.com/Dicklesworthstone/franken_mining/actions/runs/46494831690) ·
  [Public demo](https://frankenmining.com/) · [Releases](https://github.com/Dicklesworthstone/franken_mining/releases)

### Vision and acceptance map

| Plan goals | Product status | Remaining acceptance and work |
|---|---|---|
| 001, 003, 022, 024 · Claim integrity, walls, federation and replay | **Partial.** Claim and refusal envelopes, ledger, source challenge packets, historical lineage, the offline verifier and scoped runtime/wall/sync/cross-ISA records exist. | Prove the output and evidence paths of the released package, actual site rebuild and no-egress, and extended multi-site recovery. `bd-073`, `bd-135`, `bd-202`, `bd-203`, `bd-267`, `bd-309`. |
| 002 · Prospective forecasts and calibration | **Partial.** Exact draft reconstruction, frozen cohorts and journal scoring work in their admitted domains. | Review and time-prove the two separate records by December 31. Score original outcomes against both frozen baselines, retain missing members, and report interval performance on the paired population. `bd-067`, `bd-0545.3`, `bd-068`, `bd-lkat`, `bd-076`, `bd-263`. |
| 018, 021 · Metrics and reserve/disclosure evidence | **Partial.** Known-file workbook assurance, named metric arithmetic, PDF/HTML adapters, reserve checker and bounded lint exist. | Reconcile the named site-quarter denominator, independently review exceptions and filed pages, finish live-leaf proof, source-bind cutoffs and complete QP acceptance. The actual reserve invocation refused on the absent Circular. Actual North Mara guidance and Lumwana recovery queries refused on missing agreeing readings. `bd-272`, `bd-prmn.9`, `bd-i7d6.3`, `bd-r7lp`, `bd-plx1`, `bd-224`. |
| 006, 013, 016, 025 · Drill, plant, reconciliation and synthetic truth | **Partial.** Drill and plant worksheet commands, imported geometry, reconstruction, bias recovery and reconciliation known answers run. Scoped store/Corebox performance and Touchstone gates have records. | Replay an authorized operator's pack, preserve physical support and measurements, fit or refuse identifiability, and obtain witnessed findings and longitudinal outcomes. `bd-163`, `bd-178`, `bd-chwo`, `bd-200`, `bd-204`, `bd-207`, `bd-210`, `bd-263`. |
| 023 · CLI, daemon, MCP and TUI | **Partial.** Local interfaces exist. `bd-sa9g` now has a built-client pinned lineage regression. The latest doctor queries the live daemon socket. | Qualify the distributed binary and read-only site deployment. Run the separate 20-task agent test and the independent-client acceptance under real clearance. `bd-073`, `bd-125`, `bd-onu6`, `bd-kj90`. |
| 017 · Accounting | **Partial.** The FA protocol record has 10 pass, 2 partial, 1 pending upstream and 1 pending release-scale check out of 14. Recent ERP mirror tests bind exact extract, Workpaper and approved posting evidence. | Finish pinned-release-scale/crash and book coverage, then certify one month's summary close or retain the FA fallback decision. `bd-213`, `bd-216`, `bd-218`, `bd-221`, `bd-l7mc`. [FA conformance](./INT-FA-001.md) |
| 019, 020 · DecisionCards and capital | **Partial.** Purchase, funding, debt, equity, risk, staged policy and scenario comparisons are runnable on conditional inputs. | Retain one actual decision with its frozen incumbent and reasons, measure operator preparation and independent review, and run the five historical capital cases at their original cuts. Use or rejection is a result. `bd-50m6`, `bd-230`, `bd-212`, `bd-lsdx`. |
| 004, 005, 007, 008 · Exploration, geology and numerical lifts | **Partial.** Trial portfolios, prospectivity kernels, OMF/geometry and support-bound estimation exist. The lift-only fallback is documented. | Reproduce the three-part USGS oracle, run the temporal district comparison with effort, publish positive counts and held-out coverage, and prove reproducible authority at the target support. `bd-233`, `bd-235`, `bd-237`, `bd-240`, `bd-315`. |
| 009, 014, 015 · Highwall, Freeboard and Muster | **Partial.** Current crates implement bounded TARP, slope, water, GISTM, closure, CCV and roster checks with test fixtures. | Bring authorized, dated facility and roster data through a read-only shadow path. Carry staleness, requirement denominators, no safety claim and site dispositions through rollout. `bd-247`, `bd-248`, `bd-249`, `bd-g8t5`, `bd-2jfn`. |
| 010, 011, 012 · Planning and the operating twin | **Partial.** Ultimate-pit parity has its own 11-instance record. Schedule, routing, telemetry and viewer slices are real. | Connect calibrated stochastic LOM output to a checked incumbent and field/shift inputs. Show all three planning gaps and a real external client citing the certificate. `bd-253`, `bd-255`, `bd-270`, `bd-sw2g`, `bd-kj90`. |

### Work order and falsifiers

1. **DESIGN · Protect both December records.** Author eligibility, model selection, the immutable
   attested manifest and independent proof are the remaining issuance work. FY2026 is a post-Q3
   nowcast. Q1 2027 is an advance forecast with a separate bounded population and source rules.
   Issue each only if its complete proof interval meets the frozen deadline and the declaration
   is eligible. Test a changed source or receipt, a future input and a timestamp crossing its admissible
   boundary. Compare both candidates with persistence on comparable historical origins when available.
   Equal bounds imply equal interval scores on the same outcomes. Different bounds leave predictive
   value to be measured. Report the original-source outcome, the full cohort and the information-set gap.
2. **DESIGN · Admit one defensible public result.** Use the same source epoch and candidate revision for
   the named denominator, refusal inventory, checked discrepancy packets, signed exception and filed-page
   review, and independent arithmetic checks. Retain separate cited results for each of the seven
   reference cutoffs. A swapped value must fail even with intact locators. File corruption must name
   the source, and a supporting-cell change must demonstrate its predicted downstream effect. The frozen
   Q3 binary refused the Q3 registry before extraction. Preserve that result and rehearse the Q4 binary,
   its accepted registry vocabulary and the independently sealed reader under `bd-s9j3.4`.
   Apply §21.8 to an observed blind result. Keep the external finance reviewer verdict distinct.
3. **DESIGN · Test whether a decision improves.** With admitted access, use the smallest already-dated
   supplier or site decision that has a real threshold and a genuine competing action. Obtain the incumbent's
   answer and its time cost before producing the card. Ask a separate reviewer to reproduce the decisive
   amount from original evidence. Retain a material reversal, confirmation, missing input and no use as
   distinct outcomes. Follow the site-data clock and the M2′ public route under `bd-lsdx` if it fires.
   Require the minute or sponsor's written equivalent before treating §34.5 as satisfied.
4. **DESIGN · Sequence later gates behind their own observations.** The scoped M1 known answers and
   foundational receipts enable the next stage of testing. M2 needs the operator's inputs, attestation and
   two forward quarters. M3 needs the accounting close and reserve reviewer. M4 needs the temporal district
   baseline and a live prospective deal. M5 needs the three-site, 24-site-quarter and three-facility acceptance
   in `bd-2jfn`. M6 needs stochastic value and external read proof in `bd-kj90`. Preserve each original
   gate and published fallback if its counterexample or access condition occurs.

**INFERENCE.** The engineering graph can improve reproducibility and coverage. Independent event times,
observed predictive skill, operator use and cross-site adoption still require external evidence.
The three added tasks give those explicit milestone outcomes a dedicated acceptance path while preserving
the site evidence pack for M2. Closure requires observed evidence, with documented nulls and refusals
when a prerequisite fails.

**FACT.** After updating Beads there were 703 records, with 510 closed, 126 open, 63 in progress and
4 explicitly blocked. `bv --robot-triage` reported 800 blocking-graph edges with no cycles, and
`br dep cycles` found none. `xtask check-beads` passed on 703 rows and 510 distinct close reasons,
with a warning about a 14-close burst in the existing history. The flush covered all 703 records.

## Project reality check, November 29, 2026

**INFERENCE.** FrankenMining delivers useful public arithmetic and a set of source-bound decision tools. Its
largest remaining gaps are an independently accepted public assurance run, a time-proved forecast that can be
scored, and a decision an operator uses before the outcome. More synthetic choices are a poor proxy for
progress on any of those three. This snapshot supports the next M0 funding and work-order decision. Supersede
it when the M0 verdict and forecast are recorded.

**FACT.** Audited public `main` and `master` both resolved to `93756df8` at intake, with 50 workspace members and
50 contracts. The local source review extends through `f585788a`, which records wall-scoped search. The hosted
website responded with the product demonstration. GitHub listed zero Releases at intake. The web demonstration,
native tools and signed offline distribution have distinct acceptance evidence. [Live demonstration](https://frankenmining.com/) ·
[Release list](https://github.com/Dicklesworthstone/franken_mining/releases)

**FACT. Fresh public checks.** All 20 local registered workbook files matched their sizes and SHA-256 values.
The existing Mac binary (SHA-256 `af90cdebb7803f224e92d625ecd1b09d3e8ca888defd77b22fbdfe708550c0fa`, build
revision unverified) reproduced the two pinned assurance certificates: Q2 `0effa0b4…d0e2f264`, Q3
`a969738f…8ddf025a`. In a fresh Q3 comparison, `scripts/oracle/fidelity.py` matched all six counts and the
numeric digest on each of the 20 files, covering 33,722 visible numeric cells. Its ordered aggregate digest
matched the pinned census. Hosted run `46030538380@91ad1eac` passed Ubuntu real files and its LibreOffice
displayed-value comparison. It was a push run, so both macOS and the cross-host comparison were skipped. The
last two scheduled runs failed.
The published revision's new run was pending at intake. [Expected roots](../../repro/barrick/expected.toml) ·
[Ubuntu run](https://github.com/Dicklesworthstone/franken_mining/actions/runs/46030538380) ·
[Current-revision run](https://github.com/Dicklesworthstone/franken_mining/actions/runs/46319909700)

**FACT. Fresh forecast and decision checks.** The same Mac binary built 22 unissued, uncalibrated FY2026 draft
rows at `2026-11-10T23:59:59Z`. The model's interval endpoints equal persistence's on those inputs. Both
checked-in RFC 3161 rules receipts verified. The directory contains neither the reviewed forecast CSV and
manifest nor a time proof of a record. A clean RCH run at `93756df8`,
`cargo test --locked -j 2 -p fmine-cli --test executive`, passed 21/21 tests that invoke the real binary on
synthetic decision inputs. The copper and potash cases choose different actions. Operator preparation time,
sponsor use and realized outcomes remain unmeasured. [Frozen rules](../../forecasts/fy2026/rules.toml) ·
[Decision tests](../../crates/fmine-cli/tests/executive.rs) · [Pilot fixtures and limits](./EXECUTIVE_DECISION_PILOT.md)

**FACT. Fresh native integration checks.** At `f585788a`, a clean Linux RCH run on `vmi1293453` passed 4/4 tests
with `cargo test --locked -j 2 -p fmine-verify --test bd_244_mcp_cli_e2e --test int_as_001b --test int_fgdb_001
--test int_fsearch_001 --no-fail-fast`. It exercised the actual MCP/CLI path and the runtime, lineage and
wall-search tests. The native lineage and search tests call their projections directly. Verification of the
complete workspace suite and a signed distribution remains open on this revision.

### Vision and acceptance map

**DESIGN.** Group the plan's 25 goals by the result a consumer can verify. A passing component gate is evidence
for that component. Full `implemented` status still requires the seven conditions in plan §0.2.

| Plan goals | Current evidence and status | Next decision and Beads |
|---|---|---|
| 001, 003, 022, 024 · Evidence, walls, sync and replay | **Working slices.** Typed Claims, append-only stores, offline verification, live lab/runtime admission, sync and wall negative controls, and the 18-family cross-ISA pass. Site scale, actual IT isolation and hardware coverage remain partial. | Rebuild and verify a fixed anchor from the selected site export. Run the no-egress check on the site node and apply the existing split-cell and data preconditions. `bd-202`, `bd-203`, `bd-135`, `bd-107`. |
| 002 · Prospective forecasts and calibration | **Partial.** Source-bound draft, authenticated rules, original/revised outcome separation, scoring and durable journals. The real forecast, elapsed original publication and any skill inference are open. | Deliver FY2026 and Q1 2027 as separate cohorts before their respective cutoffs. Score originals and frozen comparators on the full denominator. `bd-067`, `bd-0545.3`, `bd-068`, `bd-lkat`, `bd-076`, `bd-263`. |
| 018, 021 · Metrics, reserves and disclosure | **Working arithmetic, partial M0.** Matched known workbooks, cited discrepancies, reserve/cut-off adapters and bounded lint. Signed filed-page and second-reader checks, full live-leaf proof, real PDF coverage and QP workflow are open. | Close the remaining evidence against the same Q3 epoch. Call the Q3 frozen-artifact refusal a failed blind path and adjudicate §21.8 without awarding a fidelity percentage to an invocation that refused before extraction. `bd-prmn.9`, `bd-i7d6.3`, `bd-r7lp`, `bd-plx1`, `bd-s9j3.3`, `bd-s9j3.4`, `bd-074`, `bd-224`. |
| 006, 013, 016, 025 · Corebox, Crucible, Touchstone and synthetic truth | **Partial.** acQuire/QC, plant balances and source-bound production reports run. Corebox rebuild, synthetic balance, bias recovery, sampler power and monitor gates have scoped records. Field sampling, ore-response and actual monthly reconciliation remain unproven. | Reproduce one operator's original pack on admitted read-only exports, freeze the hypotheses that explain its material residual, obtain metallurgist disposition, then score forward. `bd-163`, `bd-184`, `bd-204`, `bd-207`, `bd-210`, `bd-263`. |
| 023 · CLI, daemon, MCP, TUI and agent read path | **Working slices.** CLI commands, local daemon IPC, MCP parity and TUI exist. Lineage and search projections have library and integration-test callers. The intended client cannot yet fetch a pinned historical lineage from that store. Customer integration and a packaged offline release remain open. | Require one authorized historical trace with the same retained anchor and digest through a real client. Qualify the signed offline package and run the existing 20-task agent acceptance test separately. `bd-sa9g`, `bd-073`, `bd-125`, `bd-onu6`. |
| 017 · Accounting | **Partial.** Report packs and a live FA conformance harness exist. The FA baseline recorded 9 passes, 2 partial checks and 2 pending checks out of 13. The newer ERP-mirror ADR adds an exact trial-balance gate and keeps the ERP mirror as the single posting channel in ERP mode. | Exercise the per-entry fallback for FA-mode books. For ERP mode, verify the exact minor-unit mirror, test a one-unit mismatch and preserve unmatched workpapers for controller review. Then certify a month of summary output or record the remaining FA blockers. `bd-213`, `bd-215`, `bd-221`, `bd-l7mc`. [ERP-mirror decision](../adr/ADR-ERP-MIRROR-01.md) |
| 019, 020 · Helm decisions and capital | **Working conditional calculators, unproven adoption.** Purchase, equity, contingent investment, operating review and interruption tools show exact reversals and preserve alternatives. The reference-class fit, original-cut hindcasts and live committee use remain open. | Run one dated, operator-controlled purchase comparison with a genuine cross-project effect and the current process as baseline. Keep the sponsor's use or no-use result. Do the five-case historical capital test separately. `bd-50m6`, `bd-2jow`, `bd-230`, `bd-212`. |
| 004, 005, 007, 008 · Exploration, geology and lifted science | **Partial.** Typed absence, exploration kernels, drill import, geometry, OMF and bounded kriging/volume paths exist. USGS parity, a temporal district hindcast and regenerable authority at the full support remain open. The separate-clone simulation dependency spike failed. | Run effort-aware holdout with complete positives, geography/time cuts, calibrated intervals and the declared fallback. Use pinned lifts until re-convergence qualifies more. `bd-233`, `bd-235`, `bd-237`, `bd-240`, `bd-315`. [Lift-only decision](./INT-FSIM-001.md) |
| 009, 014, 015 · Highwall, Freeboard and Muster | **Not started as operational subsystems.** Plans and fixtures exist. Dated closure funding arithmetic exists in Helm. | Establish one cited physical evidence state with staleness and review evidence, then test the named shadow trigger, water outcome and competency denominator on their separate lanes. `bd-247`, `bd-248`, `bd-249`, `bd-0pnt`, `bd-g8t5`. |
| 010, 011, 012 · Planning and operating twin | **Partial.** Ultimate-pit parity passed on 11/11 MineLib instances. Scheduling bounds, ore routing and stockpile known answers run on declared inputs. Telemetry primitives and views exist. Field calibration, all three planning gaps and fleet/historian joins remain open. | Prove the same-plan stochastic decision against the deterministic oracle, replay a matched shift and verify a read-only answer from an external client. `bd-253`, `bd-255`, `bd-256`, `bd-sw2g`. |

### Work order

1. **DESIGN · Deadline first.** Choose and review the FY2026 candidate under the existing frozen rules. Replay
   the admitted original inputs and report the information-set difference and the unchanged interval baseline.
   Prepare the manifest and complete independent proof by December 31, before issuer-insider access and before
   the applicable first outcome. `bd-067` now relates to the blind Q3 task without waiting for its verdict. Its
   registered-input and sealed-rules prerequisites remain. Run `bd-lkat` in parallel: the current quarterly
   builder couples Q1 to a Q4 persistence point. A pre-January record needs a prospectively frozen admissible
   earlier source or a compatible source-bound journal. Exercise exact start-boundary and original-vintage
   controls. The December clock governs both issuance tasks, with their own declarations and proofs.
2. **DESIGN · Finish the public wedge.** Use the existing reader/reproduction tasks for the remaining cited
   review. Retain refusals, blinded source integrity and the signed independent read on one revision and epoch.
   Complete hosted paired roots and the corruption control. Rehearse the frozen Q4 binary and registry
   together. Keep the public review decision and blind acceptance honest if either criterion fails.
3. **DESIGN · Try one operator decision once the evidence is available.** Use the existing synthetic buy-hold-
   wait examples for rehearsal. `bd-50m6` requires an approved operator workspace and an actual sponsor decision.
   Compare one card with the incumbent process using the same dated supplier, schedule and treasury evidence.
   Take agreement, a material reversal, a missing assumption, and no use as distinct outcomes. Extend this
   test to other phases only if the first comparison warrants it. Apply the original month-12 stop rule before
   M3 spending. [Program gate](../../COMPREHENSIVE_PLAN_FOR_THE_DESIGN_OF_FRANKENMINING.md#345-the-program-gate-month-12)
4. **DESIGN · Connect the smallest complete evidence read.** `bd-sa9g` uses the existing lineage projection
   to reproduce an authorized historical Claim after supersession from a retained anchor. Check that current,
   stale and inaccessible histories yield the intended result through a real client. Keep the signed offline
   package, robot, operator shadow, accounting and QP readiness tests on their existing paths.

## Project reality check, November 22, 2026, historical snapshot

**INFERENCE.** A reviewer can reproduce Barrick workbook values, trace their source cells, and challenge
inconsistent identities today. The open M0 deliverable is an independently reviewable assurance report and an
externally time-proved FY2026 forecast record. M1–M6 have substantial individual components and no recorded
milestone acceptance. Use this snapshot to choose work for the M0 gate. Supersede it when the gate record lands.

**FACT.** The audited local source was `6b53adbcc27d8a7e4db6447fdbddc8c9e0dadbf7`. Public
`main` and `master` both pointed to `f87e84d55057192c5c0c8a94aa426abbc2923496`, with 48 local-only
and 22 public-only commits. GitHub listed no Releases. The corpus runs below used an existing arm64 macOS
executable with SHA-256 `4892d5b77ef1d423c92e72d59a8795d660fa0fd402d4e741602ddf1653a3e7a3`.
Its exact build revision was unverified. The October blind artifact has a separately verified identity.
The local workspace contains 35 members and 35 crate contracts. The README's 22,732 Mine Stats Claims describe
the Q2 epoch. Its default example now reads Q3. Plan §0.2 defines seven conditions for an implemented
capability, including the crate budget and protocol tests. The README's shorter checklist omits those details.

### Public workbook parity

| FACT measured on the registered sources | Result |
|---|---|
| File identity | All 20 files matched their registered lengths and SHA-256 hashes. The two Q3 files were retrieved from the registered issuer URLs. |
| Workbook extraction | All 20 per-file numeric digests and all six census fields matched the independent `fidelity.py` reader. It counted 112 visible sheets, 6 hidden sheets, 33,722 visible numeric cells, 4,411 placeholders, 1,092 formula errors and 7,197 text cells. |
| Semantic Mine Stats inventory | The separate openpyxl reader and CLI emitted the same 25,348 unique file/sheet/cell locations and reporting periods. All 20,932 source numeric tokens matched the original OOXML value text exactly, including seven zeros the Claim layer classified as disposed. All text placeholders and blanks matched. This population spans 11 Mine Stats workbooks. |
| Source citations | All 36,336 emitted source-cell Claims had a cell locator and the matching registered workbook hash. Tracing Carlin's Q1 2024 open-pit cost returned `Minestats1!B10`, the exact source hash, attributable share 123/200 and the printed 3.87 USD/t. Coverage of derived numbers in every verb remains a separate test. |
| AISC identities | 2,915 instances. States i–v counted 2,737 / 3 / 4 / 101 / 0, plus 70 not published. The ledger retained 108 exceptions, with zero unregistered headers or table refusals. |
| AISC derivation citations | All 29,954 operand references carried the registered file hash. All 10,411 distinct cited cells existed in the actual worksheet XML across 50 sheets. All 7,397 derived fields named a rule and version, and all 52,311 input references resolved to an operand of the same instance. |
| Mine Stats consistency | The report retained 52 discrepancies and 33 unresolved entries. Its cross-vintage projection counted 11 silently restated, 60 conflicting and 222 non-comparable states. These describe the registered evidence and its rules. |
| Reference cut-offs | Seven reference-input cases produced six reproductions and one agreement within input rounding. The local report set `source_verified=false` and `gate_eligible=false` for this section. The two-reader PDF inputs were absent here. |
| Determinism | Two full default Q3 outputs were byte-identical, SHA-256 `445c0b17c20bdd931eb1a562aa2e8b8e89c673d2f1eef61c1e752ea182e24018`. The Q3 certificate matched `a969738f…8ddf025a`. The same binary through Q2 matched `0effa0b4…d0e2f264`. |

FACT. The report's top-level `gate_eligible=true` records that the source lane is public. Individual
sections describe their own evidence, and milestone acceptance requires the delivery record.
[Eligibility predicate](../../crates/fmine-public/src/lib.rs)

FACT. `fmine assure challenges --issuer barrick --through 2026Q3` exported 601 distinct packets. Every
packet carried the Q3 root, cited operands and named a closing document. All 601 had an empty human check and
`external_use_allowed=false`. A reviewer can therefore start with a specific disagreement and the evidence
needed to resolve it. There is no recorded reviewer verdict in this packet set.

FACT. Reproduce with `fmine assure public --issuer barrick` and the same command with `--through 2026Q2`.
Run `python3 -I scripts/oracle/fidelity.py corpus_of_input_docs/downloaded/mine_stats/*.xlsx` for the
independent census. The independent semantic reader accepts a fresh output path followed by all Mine Stats files.
[Reader and provenance](../../scripts/oracle/mine_stats_extract3.py) · [Epoch pins](../../repro/barrick/expected.toml)

**FACT. Source integrity and arithmetic dependence have different tests.** Changing one byte in a scratch
copy of the Q3 AISC workbook preserved its length. The CLI reported the exact file and both hashes,
returned `FMINE-REF-505` (exit 8), and withheld the payload and certificate. The earlier Q2 dependency
exercise recorded 54/54 file checks, 56/56 label checks and 2,492 passing sampled leaves, with 103 skips.
The Q3 check above exercised one file. Coverage of every scored value is still open in `bd-r7lp`.
[Public crate contract](../../crates/fmine-public/CONTRACT.md)

**FACT. The same Q3 command under the macOS sandbox with network access denied produced the identical
full-output digest.** `xtask sbom --binary` generated a CycloneDX 1.5 bill with 23 components from the
checkout and recorded the exact Mac binary hash above. Independent security-pack review and a signed
release are still open. [M0 threat model](../security/THREAT-MODEL-M0.md)

### Two tests that change the M0 decision

1. **FACT. The pre-release importer refused the admitted Q3 registry.** GitHub artifact 13051824556 had exactly
   the recorded SHA-256 `58818c06c39df09de19eeba93d2a4b4b9c0fb72e24bb88afbc5fd5bf1b36bd82`.
   With the registry from its own commit `6a46b96`, it reproduced the 18-file control certificate
   `d37903cf…e66ef15c`. With the byte-identical Q3 admission registry from `8c3bbf8`, it returned exit 5,
   `FMINE-REF-506`, unknown table `[[subtotal_member]]` at line 451, and a null certificate. This November 22
   replay produced no blind-file extraction percentage. In a diagnostic control, appending only the two
   verbatim Q3 source rows to the frozen registry also returned exit 5. The old parser refused the new
   per-source `retrieved_utc` field. Both the table vocabulary and the source-row schema matter.
   Record the failed invocation, retain E859/E860 as
   known-file results, and adjudicate the blind clause and kill rule on that evidence. The prospective Q4
   rehearsal has its own task, `bd-s9j3.4`. [Frozen binary identity](../../repro/barrick/blind_record.json)
2. **FACT. A forecast candidate exists and the December deadline still matters.** The documented
   `forecast record build` invocation at `2026-11-10T23:59:59Z` returned 22 uncalibrated rows for 11 live
   sites and two targets, with Hemlo and Tongon excluded by name. The receipt had `issued=false`, no attestation
   and no timestamp proof. Both RFC 3161 **rules** receipts verified with `bash scripts/verify_rules_timestamp.sh`.
   The committed forecast directory contains the rules and their proofs. The actual forecast values, final
   manifest and record proof are outstanding. The pooled ratio model uses the persistence baseline's interval
   endpoints, so its median alone cannot improve the interval score. The rules require post-Q3 timing to remain
   visible, and set the proof deadline at December 31, 23:59:59 UTC. [Frozen rules](../../forecasts/fy2026/rules.toml)

**FACT. Public CI has a reproducible vintage-selection problem.** Its Ubuntu real-files job verified all
20 downloads. The historical corpus test target then reported 11 passed, 3 failed and 1 filtered. The Rust
population was bounded to Q2 while the oracle calls enumerated the directory containing Q3. Mine Stats compared
9,102 with 10,228, the COS reader compared 519 with 583, and the E823 test compared 2,915 with 2,595.
The scheduled cross-host root check also names Q2 explicitly. Preserve its control and compare the current
epoch separately. On the same public revision, the forecast-and-production job passed, rustfmt failed and all
four layer-check jobs failed. The Ubuntu dev log reports 18 unresolved test references and two unrecorded gate
claims. [Real files](https://github.com/Dicklesworthstone/franken_mining/actions/runs/45037117855) ·
[CI](https://github.com/Dicklesworthstone/franken_mining/actions/runs/45037120367)

### Vision checklist and route to acceptance

The evidence column describes observed code or records at the named dates. The final column names the next
acceptance test and its owner in the tracker. The [milestone ladder](../../COMPREHENSIVE_PLAN_FOR_THE_DESIGN_OF_FRANKENMINING.md#373-the-ladder-about-36-months-from-november-2026)
sets the full criteria.

| # | Deliverable | FACT about present evidence | TARGET and tracker |
|---|---|---|---|
| 1 | M0 Portal and Bullion | Known-file workbook parity, five-state ledger, cross-vintage comparisons and cited challenges run. The two-reader PDF and recovery sections were absent locally. | Same-epoch independent readers, live-leaf proof, filed-page human check, zero uncited output and clean reproducible run. `bd-s4oy.3`, `bd-r7lp`, `bd-i7d6.3`, `bd-sjrh`, `bd-272`, `bd-504e`, `bd-074`. |
| 2 | M0–M1 Plumb forecasts | Real-source draft, rules proof, forecast journal, cohort scoring and correction code. A completed issuer-year score awaits original outcomes. | Issue and time-prove the record, then score the original and both baselines with missing outcomes visible. `bd-067`, `bd-0545.3`, `bd-068`, `bd-076`. |
| 3 | Bedrock and Adit | CLI, Claims, authority ledger, obligations, lab replay, sync primitives and an offline verifier exist. Cargo.lock has no asupersync package. The daemon, MCP, TUI and projection crates are absent. | Admit the runtime, exercise cancellation/crash/partition and serve the same certified read from the intended client. `bd-257`, `bd-109`, `bd-119`, `bd-121`, `bd-244`, `bd-245`. |
| 4 | M1 Testpit and Touchstone | Synthetic worlds, balances, F-factors and reconciliation kernels exist. The 18-family determinism record is pending. | Recover seeded biases with coverage and false-alarm controls, report all replicates, then reproduce the ISA/profile matrix. `bd-157`, `bd-141`, `bd-dm2z`. |
| 5 | M2 Corebox, Crucible and site assurance | Plant mass balance, RTD inversion, grinding and production commands run on supplied worksheets. Drill/QC authority and a site reconciliation history need their own proof. | Signed access, authorized exports, known-answer plant gate, a shadow card and subsequent monthly forecasts. Use the public M2′ alternative on the plan's data trigger. `bd-163`, `bd-184`, `bd-200`, `bd-204`, `bd-211`, `bd-263`. |
| 6 | M3 Bullion and Hallmark | Cost and reserve arithmetic, source lint and JV comparisons exist. FA conformance, posting detail, and QP acceptance remain open. | Replay the pinned accounting subprocess and produce an index that a pilot QP accepts. `bd-213`, `bd-221`, `bd-224`, `bd-xzvb`. |
| 7 | M3–M4 Helm | DecisionCards and capital bundles compute conditional results on declared scenarios, including downside, information value and entity funding. | Fit the historical reference class, hindcast at least five approvals at their original information cuts, and retain actual decision use. `bd-225`, `bd-229`, `bd-230`, `bd-2jow`, `bd-212`. |
| 8 | M4 Lodestar and Strata | Exploration effort/absence types, geometry, lifted grids and OMF are present. District inference, calibrated hindcast and subsurface belief updates remain partial. | Three-part parity, a time-cut district hindcast with positive counts and intervals, and incremental block updates at the stated scale. `bd-233`, `bd-235`, `bd-237`, `bd-240`, `bd-315`. |
| 9 | M5 Freeboard, Highwall and Muster | The workspace has no corresponding operational crates. Synthetic and planning evidence describes future site use. | Shadow instrument triggers with staleness, prospective pond and bench outcomes, privacy approval and site-confirmed competency coverage. `bd-247`, `bd-248`, `bd-249`, `bd-0pnt`, `bd-g8t5`. |
| 10 | M6 Pushback and Headframe | MineLib ultimate-pit parity is recorded on 11/11 instances. Scheduling, telemetry primitives and a viewer exist. A site-calibrated stochastic plan and live twin remain open. | A three-gap plan certificate, actual shift calibration, fleet join coverage and an external consumer scoring predictions. `bd-253`, `bd-255`, `bd-256`, `bd-sw2g`. |

**FACT. Performance evidence has named workloads.** In addition to MineLib, the recorded 10-million-interval
compositing benchmark took 156.28–213.16 ms across three runs on hz3. The PDLP record reports 10/10 within
the certified gap at solver epsilon 1e-6 and 5/10 misses at the default 1e-4, with the rule change disclosed.
Cross-ISA proof, sustained site ingest and end-to-end site latency have separate gates.
[Compositing benchmark](./bench-bd-310-fmt-col-1.md) · [PDLP record](./KILL-PUSH-PDLP.md)

**FACT. README smoke tests.** Of 182 documented shell invocations identified, a read-only subset of 81
distinct CLI examples used checked-in inputs or built-in synthetic data. Using the existing debug binary,
all 81 exited zero. The 40 JSON envelopes reported success and four false authority flags. The other 41
produced the requested nonempty Markdown. The sample included 35 decision, 18 plant, seven metrics, six
forecast, five JV mirror, four scheduling, three guidance track-record, two recovery-gap and one table-check
invocations. A missing plant worksheet produced exit 5 and
`FMINE-REF-506`. These checks establish CLI reachability. Numerical parity and site performance have their
own denominators above.

**FACT. The GB-30 capital example has an independently checkable result.** Re-enumerating all eight
subsets from the worksheet's five equally weighted scenarios reproduced spend, budget status, and the mean
and worst-fifth loss for every affordable bundle. A+E had the largest mean at USD 372M. Applying the
USD 150M loss limit selected A+D at USD 241.18M mean and USD 130.6M tail loss. This is a known answer on
invented payoffs. The real-approval hindcasts and sponsor decisions in row 7 remain outstanding.
[Scenario inputs](../../tests/capital/gb30.toml)

**FACT. Checkout verification.** `cargo fmt --check` exited zero. The freshly linked Linux `xtask check-all`
exited zero at the audited revision, including 522 Beads, 204 distinct closes, nine oracle fixtures and
zero oracle packages in the product closure. Its source archive had no Git metadata, so the amendment
check could not measure the pushed range. The corpus checks above used the separately identified Mac
executable. No Rust files changed in the audit and Clippy was not rerun. To repeat the Linux checks:

```sh
revision=6b53adbcc27d8a7e4db6447fdbddc8c9e0dadbf7
target_dir="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/rch_target_fmine"
rch exec --require-remote --clean-overlay --base "$revision" --no-overlay -- \
  env CARGO_TARGET_DIR="$target_dir" cargo test --workspace --locked
rch exec --require-remote --clean-overlay --base "$revision" --no-overlay -- \
  env CARGO_TARGET_DIR="$target_dir" cargo run --locked -p xtask -- check-all
```

FACT. The full workspace invocation on `trj` ended with exit 137 during compilation when the RCH
free-space monitor timed out. The `-j2` retry on `vmi1153651` ended with exit 120 at disk admission.
Neither produced a workspace test verdict. The separately scheduled Cargo wrapper for `xtask` also
failed at source handoff (recovered exit 1). The check-all result above came from running the newly linked
binary directly on the exact source while it was still available.

FACT. Seven library test executables from that Linux build completed individually. Passing tests by crate
were public 62, metrics 247, calibration 249, capital 160, plant 192, claim 60 and decide 112. Across the
seven, **1,082 passed, zero failed and two were ignored**. Two public tests initially failed after RCH
removed the source archive. Both passed with the pinned Barrick registry and expected roots restored as
read-only fixtures, and the full public library rerun passed 62 with two ignored. These results cover seven
libraries. The remaining workspace targets and doc tests have no complete current-run result.

**INFERENCE. Completing the original queue would still leave holes.** All 357 numbered §39 rows map to
tracker entries. The initial 522 Beads were 268 open, 50 in progress and 204 closed. Checking actual acceptance
text exposed missing ownership for per-kernel thread-count proof, the capital prior, pond-level coverage,
roster confirmation and pilot fleet/vendor scoring. The Q4 fallback was mentioned but lacked its own executable
work package. Six new tasks and six refined tasks brought the inventory to 528 (274 open, 50 in progress,
204 closed), with zero dependency cycles. Existing tasks carry the observed Q3 refusal, historical CI
denominators, outstanding forecast, and the QP, shadow TARP and capital checks. The review leaves every
pre-existing status intact. A signed site agreement, elapsed outcomes and the sponsor's meeting minute or
written equivalent still require external evidence. The month-12 decision controls M3 spending.

**DESIGN. Work order.** Complete the FY2026 record by December 31 and before any M0 content reaches an
issuer insider, in parallel with the Q2/Q3 CI repair. The forecast task currently depends on disposition
of the Q3 blind run (`bd-s9j3.3`). Record the Q3 result promptly so the February Q4 contingency cannot
consume the December issuance window. Have the independent ex-major finance reviewer assess
the historical reproduction and cited discrepancies. Any issuer review follows the plan's disclosure sequence
and counsel clearance. Score the time-proved forecast against the original release in February 2027. In the
next blind run, rehearse the exact artifact against the registry it must
accept before release. Admit the runtime and run M1 synthetic gates on their own evidence. Activate M2 onward
when the relevant data, review and adoption gates are met.
