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
- [`GATE-BULL-01.md`](./GATE-BULL-01.md) — M0 public-lane Barrick assurance run (`2024Q1`–`2026Q3`, `bd-jm5a`): **CONDITIONAL — PENDING HUMAN & PROSPECTIVE GATES** (all known-file technical criteria measured PASS on 2026-12-08, including 0/465 uncited findings on unbounded 88.9 MB envelope and 2,595/2,595 live leaf perturbations; `bd-i7d6.3` human filed-page check and `bd-s9j3.4` Feb 2027 Q4 blind trial remain open).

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
