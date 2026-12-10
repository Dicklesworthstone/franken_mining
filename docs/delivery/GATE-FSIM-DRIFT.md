# GATE-FSIM-DRIFT: Upstream `frankensim` Lift-Drift Governance Gate

Verdict: **PASS (solo-verified; local `xtask check-lift-drift` active; hosted GH Actions cron retired under `/dsr`-only policy)**

- **Bead:** `bd-d2l5` (WP-01) · recorded in `docs/delivery/` under `bd-c36z.3` (`NB-19.3`)
- **Date recorded:** 2026-12-10 (original implementation commits `1bd21dd`, `f89b738`, 2026-11-01)
- **Plan specification:** §27.1 (`GATE-FSIM-DRIFT`, `KILL-3` lift-only posture)
- **Claim type (§33.1):** `Parity` (exact git blob diff comparison between pinned lift revisions and upstream `frankensim`)

## Evidence (`FACT`)

- **Implementation (`crates/xtask/src/lifts.rs`, `registries/lifts.toml`, `registries/lift_drift.toml`):**
  - `cargo run -p xtask -- check-lift-drift --upstream <frankensim checkout> [--head <rev>]` compares each `[[lift]]` source's committed git blob at its pinned commit (`20463525d9775a18c1b237d2676f364f367175ab`) against `<rev>`, failing on any changed or missing file lacking an explicit decision row in `registries/lift_drift.toml`.
- **Unit & seeded negative-control tests (`crates/xtask/src/lifts.rs`):**
  - `xtask::lifts::tests::test_rule_g_drift_against_a_seeded_upstream` (14 planted mutants killed in `bd-d2l5`)
  - `xtask::lifts::tests::test_parse_drift_refuses_what_is_outside_the_schema`
  - `xtask::lifts::tests::test_committed_drift_decisions_name_lift_rows`
- **Historical upstream verification (`bd-d2l5`, 2026-11-01):** Checked against `frankensim` `b85dc5f` / `b0512b614861`: 6 lifted files unchanged; `crates/fs-sparse/src/direct.rs` changed (`c4d2ae1f9`, AVX2+FMA capsule excluded from lift) and covered by committed no-op decision row in `registries/lift_drift.toml`.

## Honesty limits & scope deviations (`FACT`)

- Solo-verified; not independently reviewed by a second human.
- Granularity is whole-file rather than symbol/line-range extraction (`registries/lifts.toml` stores whole-file digests; hunk ranges are reported diagnostically).
- Historical `.github/workflows/lift-drift.yml` was retired on `2026-12-08` under [`DECISION-2026-12-08-owner-gate-approvals.md`](./DECISION-2026-12-08-owner-gate-approvals.md); quarterly upstream drift checks now run locally via `cargo run -p xtask -- check-lift-drift --upstream <path>`.
