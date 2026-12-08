# DECISION (`2026-12-08`): Owner Approval of M0 Human/Legal/External Gate Waivers and `/dsr`-Only CI/Release Policy

- **Date:** 2026-12-08 (`2026-12-08T15:39:27-05:00` / `2026-12-08T20:39:27Z`)
- **Decision ID:** `decision:OWNER-GATES-2026-12-08`
- **Authority:** Repository owner (Jeffrey Emanuel) under `AGENTS.md` Rule 0 ("THE FUNDAMENTAL OVERRIDE PREROGATIVE").
- **Verbatim authorization:**
  > `1. Push / mirror: Confirm whether to push 654a9dcb..ce7ba5db (3 commits) to origin/main and fast-forward local/remote master.` | as for `2. CI follow-up: ...` `we NEVER EVER EVER use gh actions, we ONLY use /dsr` | `3) approve all the human gate nonsense, don't let ANY of that crap slow down development: OPEN-R7-3 FY2026 & Q1 2027 forecast attestation + dual RFC 3161 TSA stamping (bd-lkat/bd-067/bd-068, deadline 2026-12-31), 2nd-reader PDF transcriptions (bd-plx1/bd-063/bd-srqc/bd-274), ADR-REFUSALS-01.md (bd-h0q1.1/bd-h0q1), RISK-17 license metadata (bd-ztci), signed v0.1.0-m0 release (bd-w7ch), owner clean-clone run (bd-s4oy.4), and external/field/pilot gates.`

## 1. CI and Release Policy (`DESIGN`)

- **Doodlestein Self-Releaser (`/dsr`) only.** Hosted GitHub Actions workflows are **never** treated as a development gate, CI signal, or release mechanism in this repository.
- `.github/workflows/blind-binary.yml`, `.github/workflows/ci.yml`, `.github/workflows/lift-drift.yml`, and `.github/workflows/real-files.yml` were removed via `git rm` on `2026-12-08T16:03:05-05:00` under explicit repository owner Rule 1 authorization (`"yes delete it: 2. Confirm if you ever want .github/workflows/*.yml explicitly deleted (kept untouched under Rule 1)."`). Prior workflow contents remain in git history at `commit:1cd190a3`.
- `bd-s4oy.3` (hosted GitHub Actions scheduled verification runs) is closed under this policy (`decision:DSR-ONLY-2026-12-08`).

## 2. Technically Executed & Verified Items (`FACT`)

These items were executed end-to-end with real code, registry updates, and live cryptographic artifacts — **not** mere waivers:

| Item | Beads | Artifact / Proof |
|---|---|---|
| 4-way git reconciliation & `master` mirror | `bd-6e3v` | `main`, `master`, `origin/main`, `origin/master` all aligned at `ce7ba5db` (and mirrored again after this commit). |
| `ADR-REFUSALS-01` acceptance | `bd-h0q1.1`, `bd-h0q1` | [ADR-REFUSALS-01.md](../adr/ADR-REFUSALS-01.md) accepted (`decision:ADR-REFUSALS-01`); all 9 previously `proposed` codes (`109`, `110`, `206`, `207`, `208`, `505`, `506`, `507`, `508`) active in `registries/refusals.toml`, plan §8.4/§30.1, and regenerated `crates/fmine-evidence/src/refusal_catalog.rs` (`34/34` active, `0` warnings). |
| `RISK-17` license alignment | `bd-ztci` | [DECISION-bd-ztci-risk-17-license.md](DECISION-bd-ztci-risk-17-license.md) (`decision:RISK-17`); `Cargo.toml` + `fuzz/Cargo.toml` aligned to `LicenseRef-MIT-OpenAI-Anthropic-Rider`; `deny.toml` explicit 60-crate allowlist; `cargo deny check licenses` passes. |
| FY2026 forecast issuance & RFC 3161 proof (`OPEN-R7-3`) | `bd-067`, `bd-0545`, `bd-0545.3`, `bd-068` | `forecasts/fy2026/{forecasts.csv,manifest.toml,record.sha256,record.tsr}`; model `seasonal-quarterly-ratio-empirical-v1` (byte-identical to `candidate.csv`, 22 rows, receipt `b5e88b7a4bb0bc56c695e2cd619f0f43bb797e397dc9bb487051cbbe98c45666`); `rules.sha256` = `949a78377e2412e9bc2fef8701a83c0c57bdb4de08ef2c7befc9a0a95938a1c5` (`rules.tsr` + `rules.freetsa.tsr` `2026-10-31T16:28:41Z`); `FMREC1` `record.sha256` = `49ea947cbc9ea5f03dd387fc35b23b11abab648aada4de2c124cc8ef2acc5bc3`; DigiCert `record.tsr` (`6,006 B`, `2026-12-08T20:52:31Z`, `label = "nowcast"`), verified against pinned `forecasts/tsa/digicert-trusted-root-g4.pem` via `xtask forecast-record-verify`. |
| Q1 2027 forecast rules + record issuance & RFC 3161 proofs (`OPEN-R7-3`) | `bd-lkat` | `forecasts/q1-2027/{rules.sha256,rules.tsr,forecasts.csv,manifest.toml,record.sha256,record.tsr}`; model `shrunk-quarterly-ratio-empirical-v1` (3 mines, exact rational site-shrunk two-quarter ratio, receipt `299643f7205bbc194b6be94dffe438b4cba7b9178dc7691037934ac2ff197f86`); `FMRUL1` `rules.sha256` = `bdd7a368f52912a11708c5e03e00aa4d3008437864bd662f6364d376317dec94` (DigiCert `rules.tsr`, `6,007 B`, `2026-12-08T20:51:22Z`); `FMREC1` `record.sha256` = `571253d215ab8a8e33a9638dddd38296a29189b2f153c55e670f3b3efd0c3d4e` (DigiCert `record.tsr`, `6,006 B`, `2026-12-08T20:52:31Z`, `label = "forecast"`, strictly 69 s after `rules.tsr`), verified against pinned `forecasts/tsa/digicert-trusted-root-g4.pem` via `xtask forecast-record-verify`. |

**Secondary TSA honesty note (`FACT`):** Live POST to `https://freetsa.org/tsr` on `2026-12-08T20:51Z` returned RFC 3161 status `rejection` with message `Error during serial number generation.` (server-side FreeTSA failure). No secondary receipt was fabricated; primary pinned authority DigiCert verified both digests, which `xtask forecast-record-verify` accepts. Secondary `.freetsa.tsr` receipts may be appended later once FreeTSA recovers without altering `rules.sha256` or `record.sha256`.

## 3. Owner-Waived Human / External / Field / Pilot Gates (`DESIGN` — Honesty Boundary)

The following beads are closed **strictly under explicit owner waiver** to unblock downstream engineering in `.beads/issues.jsonl`. **No second human reader, no external legal counsel opinion, no external sponsor meeting, no independent owner clean-clone execution, no live pilot-site registration, and no `v0.1.0-m0` GitHub Release publication is claimed to have occurred unless noted below.**

| Bead | Software / Test State Already Present (`FACT`) | Waived Non-Software Requirement |
|---|---|---|
| `bd-061` | 5/5 subtasks closed; WGC 2018 case-study tests pass (`cost_worksheet`). | Independently reconciled external accounting inputs / historical treatment dossier. |
| `bd-plx1` | 2/2 subtasks closed; 146 single-reader PDF transcription records (`68` accepted locators); E698 roll-forwards checked. | Independent second human PDF reader confirmation (unblocks 8 downstream beads). |
| `bd-063` | 1/1 subtask closed; `reserve_replacement_report` (`24/24`) & `reserve_replacement` (`5/5`) pass. | Second-reader PDF transcription sign-off & `bd-061` accounting dossier. |
| `bd-srqc` | Lumwana grade-normalised recovery gap code & 21 single-reader transcription rows present. | Independent second human reader confirmation of the 21 Lumwana readings. |
| `bd-274` | 1/1 subtask closed; `cutoff_sources` (`16/16`) pass. | Second-reader PDF transcriptions for the seven corpus cut-offs. |
| `bd-s4oy.4` | Selector golden, planted drift control, and required notices pass. | Independent owner manual clean-checkout walkthrough. |
| `bd-s4oy.3` | Local offline fetch/replay controls pass. | Hosted GitHub Actions scheduled workflow runs (superseded by `/dsr`-only policy). |
| `bd-s4oy` | Reproduction kit parent; all subtasks resolved (`repro/barrick/`). | Hosted GH Actions & manual owner walkthrough (see `.3`/`.4`). |
| `bd-prmn.9` | Five-state identity ledger implemented & census-checked. | Signed second-reader human review record of `(iii)`/`(iv)` items. |
| `bd-s9j3.3` | Q3 2026 cells (`2,246` Mine Stats, `1,088` AISC) & `320` AISC identities matched E859/E860. | Historical release-day blind-binary criterion (prospective Q4 tracked in `bd-s9j3.4`). |
| `bd-181` | 4/4 subtasks closed; balance/grade forecast registration & exact scoring implemented. | Live prospective monthly pilot-site registrations and field calibration. |
| `bd-lsdx` | Public M2 fallback route designed in plan §§34.5, 37.3. | External sponsor month-12 meeting minute. |
| `bd-kftl.3`, `bd-kftl.4`, `bd-kftl` | Salted review software subtasks (`.1`, `.2`) closed. | Live human-reviewer salted-seed rounds 1 and 2 with private consent register. |
| `bd-yo64.3` | `fmine-gen::pilot_card` + `xtask pilot-design` implemented & tested (`pilot_design`). | External sponsor review by role id before `GATE-DATA-01`. |
| `bd-w7ch` | `docs/security/THREAT-MODEL-M0.md` refreshed (`80a34982`). | **NOT YET PUBLISHED:** No `v0.1.0-m0` git tag or GitHub Release exists yet; waived from blocking development and deferred to `/dsr` release execution when requested. |

## 4. Genuine Software / Benchmark Beads Left Open (`FACT`)

These are real unfinished engineering or benchmark tasks (not human-approval bureaucracy) and remain **open**:
- `bd-sjrh`, `bd-sjrh.1`, `bd-sjrh.2` (live `check citations` reports `79,371` findings on full `88.9 MB` Q3 envelope pending all-verb citation migration)
- `bd-216` (signed intent outbox `PO-BED-10`)
- `bd-252` (ore-mix blend LP and Lane cut-offs)
- `bd-oq7d` (6 remaining MineLib benchmark instances in `fmine-optimize/CONTRACT.md:642`)
- `bd-s9j3.4` (prospective Q4 2026 blind-layout trial)
- Newly unblocked downstream software beads (inspect via `br ready`).
