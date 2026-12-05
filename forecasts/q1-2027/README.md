# Q1 2027 gold production candidate

`candidate.csv` contains an **unsigned, uncalibrated** pre-quarter estimate of gold produced at Carlin, Pueblo Viejo and Veladero, in thousands of ounces on a 100% project basis. Its information cut is 2026-11-29 00:00:00 UTC. The three mines form the complete cohort in `rules.toml`. No issuer-wide production estimate is implied.

The candidate uses the pooled quarterly ratio model as a neutral reference for review. The inputs are the eleven original Mine Stats releases from 2024Q1 through 2026Q3 in `registries/sources/barrick.toml`. The workbook size and SHA-256 of every original were independently checked. An independent reader matched the three named rows on the original QTD summary in each workbook and used displayed whole thousands of ounces from the 100% gold production column.

The history through 2026Q2 yields eight complete two-quarter changes per mine. Among the 24 pooled ratios, the inverse empirical CDF uses ranks 3, 12 and 22 for the lower bound, point and upper bound. The respective ratios are 3/4, 113/115 and 143/113. Multiplying each mine's 2026Q3 observation by these ratios gives the Q1 2027 estimates. Points round to nearest at six decimal places and interval bounds round outward. The exact bounds coincide with the run-rate persistence comparator by construction. The overlapping windows and the small cohort do not establish 80% coverage.

To compare the native model export with the independent calculation, run from the repository root:

```bash
repro/barrick/fetch.sh
cargo test --locked -p fmine-cli --test forecast_candidate \
  q1_2027_source_draft_matches_independent_three_mine_calculation -- --ignored --exact
```

For the individual workbook digests, source Claims, exact rational forecasts and reproducible candidate receipt:

```bash
cargo run --locked -p fmine-cli -- forecast record build \
  --rules forecasts/q1-2027/rules.toml --model pooled-quarterly-ratio-empirical-v1 \
  --as-of 2026-11-29T00:00:00Z --decimal-places 6 --json
```

**FACT (bd-ul4c).** The original receipt uses the same frozen Barrick registry as the FY2026 draft.
From the repository root, prepare `replay_workspace` with the
[registry and workbook setup](../fy2026/README.md#replay-the-reviewed-draft), then run:

```bash
cargo run --locked -p fmine-cli -- forecast record build \
  --workspace "$replay_workspace" --rules "$PWD/forecasts/q1-2027/rules.toml" \
  --model pooled-quarterly-ratio-empirical-v1 \
  --as-of 2026-11-29T00:00:00Z --decimal-places 6 \
  --expect-receipt 4d7d3f2256a8dae8f1d92de67b09162d7fcd3d78779d5a23da21cead7518fbaf --json
```

A changed receipt causes `FMINE-REF-505`, even when the CSV matches. For a fresh issuance review,
retain the receipt and input manifest from the intended issuance workspace and use that workspace for preflight.

Review the model, source scope and author eligibility before preparing an issued record. External time proofs for rules and record, author attestation and contact status are outstanding. The rules require proof by 2026-12-31 23:59:59 UTC. The outcome resolves against the first-published Q1 2027 Mine Stats QTD release.
