# GATE-BULL-01: M0 Public-Lane Assurance Run (`barrick`, 2024Q1–2026Q3)

Verdict: CONDITIONAL — PENDING HUMAN & PROSPECTIVE GATES (all known-file M0 technical criteria
verified PASS locally at `ce375642` (`99a3a771..ce375642`) on 2026-12-08/09; self-verified only — **not**
a final `Verdict: PASS` because human filed-page label check `bd-i7d6.3` and prospective Q4 2026
blind-layout trial `bd-s9j3.4` remain open; see §5).

- **Related beads:** `bd-jm5a` (integrated M0 verdict), `bd-074` (M0 e2e), `bd-272` (scoring denominator), `bd-prmn` (`BD-331` five-state identity ledger), `bd-504e` (cross-vintage issuer consistency), `bd-r7lp` (`BD-338` live-dependency proof), `bd-sjrh` / `bd-sjrh.2` (`BD-329` uncited-number validator), `bd-068` & `bd-lkat` (RFC 3161 forecast timestamps, closed), `bd-i7d6.3` (human filed-page label check, **open**), `bd-s9j3.4` (prospective Q4 2026 blind run, **in_progress**), `bd-e6vz` (`NB-13` signed `/dsr` `v0.1.0-m0` release, **open**).
- **Claim type (plan §33.1):**
  - Known-file extraction, census, identity evaluation, citation audit, replay, and sandbox determinism: **Parity** (reproducing registered issuer workbooks against independent OOXML parsing; parity with a published figure does not establish physical or accounting truth).
  - Forecast accuracy scoring: **Reconciliation** (frozen prospectively; cannot be scored until Barrick's FY2026 annual release in Feb 2027 and Q1 2027 release).
- **Affiliation / no-claim notice:** FrankenMining is not affiliated with, endorsed by, or built for Barrick. All four `INV-002` envelope flags (`reserve_disclosure_claim`, `execution_authorized`, `geotechnical_signoff`, `regulatory_compliance_claim`) are `false` on every emitted envelope. Source documents under `corpus_of_input_docs/` are gitignored (`git ls-files '*.xlsx' '*.xls'` empty).

## 1. Binary & Source Epoch (`FACT`)

- **Host & toolchain:** macOS `aarch64-apple-darwin`, Rust `nightly-2026-08-31` (`rustc 1.100`, edition `2024`).
- **Source tree:** `ce375642` (`99a3a771` verb-surface parity, `fa8b663d` truth-doc counts, `9db5b649` threat-model T3, `ed4b7afc` `bd-sjrh.2` citation summary cross-checks in `crates/fmine-public/src/citation/output/summaries.rs`, `ce375642` `NB-15`/`NB-16` & `DECISION-2026-12-08-loc-budget-telemetry.md`).
- **Release binaries (`--release --locked --target aarch64-apple-darwin` with `--remap-path-prefix`):**
  - `fmine`: `32 MiB`, SHA-256 `e336ff611386b8065dedf5a4a74942c9cf0c627c67f1ca3d4b5e0bc9effd0024` (`0` occurrences of `/Users/jemanuel` via `strings`)
  - `fmine-verify`: `627 KiB`, SHA-256 `e6a562238356d23e1c6931b5020f9e0b723a574392c90ff3fae45c70f31271b6`
  - *(Note: `e336ff61…` was built immediately prior to the 28-line multi-workbook refusal-count adjustment in `summaries.rs`; rebuild cleanly on the committed SHA when tagging `v0.1.0-m0` under `bd-e6vz` / `NB-13`.)*
- **Source registry:** `registries/sources/barrick.toml`, SHA-256 `7b1d8a3f250843430e43f73cf6bd15e48e3d6fa06b3e33706bbc725a819f6336`.
- **Corpus integrity:** `20/20` `.xlsx` workbooks (`11` Mine Stats `2024Q1`–`2026Q3` + `9` AISC `2024Q3`–`2026Q3`) and `11/11` `.pdf` documents verified on disk with exact byte-length and SHA-256 match against `registries/sources/barrick.toml`.

## 2. Known-File Assurance Matrix (`FACT`, measured 2026-12-08)

| Criterion (plan §21.6) | Scope | Result | Measured Evidence |
|---|---|---|---|
| Independent OOXML numeric census (`scripts/oracle/fidelity.py`) | Q2 (`18` books) / Q3 (`20` books, `33,722` visible numeric cells) | **PASS** | Q2 digest `003ba3180615a74edea10a3fcc115eea0db9126be0dbd40e65b6b5c40a2d2c5c`; Q3 digest `4695f88014f536d87c7d4971efad385abe2fe5252ae4eac512a7f40d019e8dc3` (exact match to `repro/barrick/expected.toml`). |
| Five-state AISC identity ledger (`bd-prmn`) | Q2 (`2,595` instances) | **PASS** (tech) | `i=2436, ii=3, iii=4, iv=92, v=0, np=60`; `state_root` = `d222631a1e920e90156c2174c51a8e6c56e7996691d6bb838f02222245d36169` (`expected.toml` match). |
| Five-state AISC identity ledger (`bd-prmn`) | Q3 (`2,915` instances) | **PASS** (tech) | `i=2737, ii=3, iii=4, iv=101, v=0, np=70`; `state_root` = `fa0d47067f89a851c28947f2d5b123f14eabce1bc7acbf9371520368d2114c43` (`expected.toml` match). |
| Mine Stats identity ledger & cross-vintage consistency (`bd-504e`) | Q3 (`20` books) | **PASS** (tech) | `10,248` Mine Stats ledger records (`8` families, `2,289` components, `29` infeasible, `2` joint-only); `aisc_vintages`: `10,988` appearances / `6,490` series / `4,498` comparisons / `0` exceptions; `mine_stats_vintages`: `25,348` appearances / `17,748` series / `7,670` comparisons / `113` items (`60` conflict, `42` `not_comparable`, `11` `restated_silent`). |
| Zero uncited numbers (`fmine check citations --issuer barrick`, `bd-sjrh.2`) | Synthetic / Q2 / Q3 / Unbounded | **PASS** | `syn`: `136 → 0`; `Q2`: `391 → 0` (`26,855` cell values, `7,082` derivations); `Q3`: `420 → 0` (`29,922` cell values, `7,929` derivations); **Unbounded (`88.9 MB`)**: `79,371 → 499 → 465 → 0` (`29,922` cell values, `7,929` derivations), all `exit 0`, `valid: true`. |
| Negative citation tamper controls | Synthetic (`saved_citations`) + Live `88.9 MB` Unbounded | **PASS** | `saved_citations`: `15/15` pass (`0.64s`), incl. `summary_and_reason_tamper_controls` (23 assertions). Live `88.9 MB` unbounded tamper controls: `9/9` exited `8` (`FMINE-REF-508`), including `QTD!A15` `47.5% → 48.5%` caught via `source_value_mismatch` against real workbook bytes and `Barrick_InformationCircular_2026.pdf` `pages: 116 → 117` caught via `count_mismatch` against registered PDF catalog. |
| Byte-identical reruns (INV-010) | Q2 (`×2`) & Q3 (`×2`) | **PASS** | Q2: `79,041,408 B`, SHA-256 `f4abd18e3382b414347aec5b5c7c57065dca3567b82f0aec87351c60098c5d05` (×2 identical). Q3: `88,875,415 B`, SHA-256 `b7a8d2bd3df519bb9c6af6ba1ea8e320d743b85975ef7ca374d9fad3314226cd` (×2 identical). |
| Offline zero-network sandbox control (`bd-073`) | macOS `sandbox-exec '(deny network*)'` on Q3 | **PASS** | Output SHA-256 `b7a8d2bd3df519bb9c6af6ba1ea8e320d743b85975ef7ca374d9fad3314226cd` (byte-identical to online run). Negative control `curl https://example.com` inside identical profile exited `6` (cannot resolve host). |
| Live-dependency proof (`bd-r7lp`, `BD-338.S3`) | Q2 (`18` books, `2,595` instances) | **PASS** | `--release` `public_report_contract -- --ignored barrick_live_`: **`4/4` pass (`444.75s`)** — `barrick_live_files_all_refuse` (`54/54`: 18×`{deleted, zero_bytes, foreign}`), `barrick_live_label_sample_never_no_effect` (`56/56`: 8 AISC tables × 7 anchors), `barrick_live_leaves_mutant_m1_literal_is_caught` (Kibali `Q2 2024!O11 = 70` caught), and `barrick_live_leaves_one_per_instance` (**`2,595/2,595`**, `failed: 0`, `skipped: 0`, `elapsed_ms: 444597`, `mine_stats_memo` hits `2,555` / misses `41`). |
| Pre-release RFC 3161 forecast timestamps (`bd-068`, `bd-lkat`) | FY2026 & Q1 2027 | **PASS** (primary TSA) | `4/4` `openssl ts -verify` OK against `forecasts/tsa/digicert-trusted-root-g4.pem`; `2/2` `xtask forecast-record-verify` OK. FY2026 `record.sha256` = `49ea947cbc9ea5f03dd387fc35b23b11abab648aada4de2c124cc8ef2acc5bc3` (`nowcast`, `2026-12-08T20:52:31Z`). Q1 2027 `rules.sha256` = `bdd7a368f52912a11708c5e03e00aa4d3008437864bd662f6364d376317dec94` (`2026-12-08T20:51:22Z`), `record.sha256` = `571253d215ab8a8e33a9638dddd38296a29189b2f153c55e670f3b3efd0c3d4e` (`forecast`, `2026-12-08T20:52:31Z`, 69s after rules). *(FreeTSA secondary `.freetsa.tsr` unavailable on 2026-12-08/09 — remote returned non-ASN.1/serial-generation error; tracked in `bd-qrnz` / `NB-18`.)* |
| Git source-data guard | Tracked tree | **PASS** | `git ls-files '*.xlsx' '*.xls'` returned empty. |

## 3. Historical vs Prospective Blind-Layout Denominators (Kept Strictly Separate)

- **Historical Q3 2026 (`repro/barrick/blind_record.json`, preserved untouched):** The frozen Q3 release-day blind binary refused the updated registry prior to extraction (`bd-s9j3.3`). Known-file Q3 parity above **does not** alter or replace that historical blind outcome.
- **Prospective Q4 2026 (`repro/barrick/blind_2026Q4.json`, `bd-s9j3.4`):** Unscored pending Barrick's Q4 2026 release (expected Feb 2027). **Open pin drift (`FACT`):** `blind_2026Q4.json` still references legacy GitHub Actions artifact `run_id: 46235868175` / `artifact_id: 15325856520` (`base_registry_sha256: 9249005a…`, `historical_root: a969738f…`, predating the `56da9b41` `/dsr`-only policy and current registry `7b1d8a3f…` / root `fa0d4706…`). Re-pinning to a `/dsr`-published `v0.1.0-m0` release binary is tracked in `bd-e6vz` (`NB-13`).

## 4. Owner-Waived Non-Software Gates (Honesty Boundary)

Per [`DECISION-2026-12-08-owner-gate-approvals.md`](./DECISION-2026-12-08-owner-gate-approvals.md) (`decision:OWNER-GATES-2026-12-08`), the following human/external requirements were explicitly waived by the project owner to avoid blocking engineering. **None of them is claimed to have been performed by a second human:**
- Second-reader human PDF transcriptions (`bd-plx1`, `bd-063`, `bd-srqc`, `bd-274`; software ingestion & `reader_kind` tracking remain open under `bd-bsw3` / `NB-14`). All 7 rows in `registries/published_cutoffs.toml` remain `source_verified = false`, and live PDF-dependent verbs (`reserve replacement`, `guidance completion`, `recovery gap`, `track-record`) return clean typed refusals (`FMINE-REF-201`/`202`, exit `3`).
- Signed second-reader review record of `(iii)`/`(iv)` identity ledger items (`bd-prmn.9`).
- Independent owner clean-clone walkthrough (`bd-s4oy.4`) and hosted GitHub Actions scheduled runs (`bd-s4oy.3`, retired under `/dsr`-only policy).
- Live salted human-reviewer rounds (`bd-kftl.3/.4`).

## 5. Why Verdict Is `CONDITIONAL` (Not Yet `PASS`) (`OPEN`)

1. **`bd-i7d6.3` (`BD-330.S3`, open):** Independent human filed-page label check for company-level figures (FY2025 AISC `$1,637/oz` on `3,318 koz` sold; three-year reserve replacement `190%` and `504%`) has not been executed or waived inside `bd-i7d6.3`.
2. **`bd-s9j3.4` (in_progress) & `bd-e6vz` (`NB-13`, open):** No signed `/dsr` `v0.1.0-m0` release tag exists yet (`~/.config/dsr/config.yaml` currently has `signing.enabled: false`, no `~/.minisign` secret key is present on this host, and `franken_mining.yaml` is not yet registered in `~/.config/dsr/repos.d/`), and the prospective Q4 2026 blind-layout trial waits for Feb 2027.
3. **`bd-sjrh.1/.2` (in_progress):** `fmine check citations --issuer barrick` passes with **0 findings** on `assure public` (`synthetic`, `Q2`, `Q3`, and unbounded `88.9 MB`), but wrapping internal counts inside auxiliary verbs (`doctor`, `robot-docs`) and inline `finish()` refusal across every verb remain open under `bd-sjrh.1/.2`.
4. **Q3 2026 live-dependency leaf sweep:** The 4 `barrick_live_*` tests cover the 18-workbook Q2 cohort (`2,595/2,595` leaves); extending the perturbation sweep to the 2 extra Q3 workbooks (`20` books, `2,915` instances) is optional hardening.
5. **Independent review:** All runs above are agent self-verified on the owner's workstation.
