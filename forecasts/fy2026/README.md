# FY2026 per-site Q4 nowcast candidates (`BD-067` / `BD-334.S3` / `BD-068`)

`candidate.csv` holds an **unsigned, uncalibrated** 22-row draft (11 live gold sites × 2 targets:
`production` in koz on 100% project basis and `unit_cost` AISC in USD/oz; Hemlo and Tongon excluded per
`rules.toml`) built from the registered original Mine Stats workbooks through 2026Q3 at information cut
`2026-11-10T23:59:59Z`.

It is **not issued**, carries **no author attestation**, and carries **no external time proof** for the
forecast record (`rules.sha256` already carries DigiCert `rules.tsr` and FreeTSA `rules.freetsa.tsr`).
Because the information cut follows the 2026Q3 release, any issued record under `rules.toml` must be
labelled `nowcast` (plan §21.6).

## Why `candidate.csv` uses `seasonal-quarterly-ratio-empirical-v1`

`pooled-quarterly-ratio-empirical-v1` reproduces the exact 80% interval endpoints of the registered
`run_rate_persistence` comparator by construction. By contrast, `seasonal-quarterly-ratio-empirical-v1`
selects only same-calendar-quarter (`Q3 → Q4`) historical ratio transitions across the live cohort,
producing distinct point estimates and distinct 80% intervals while staying exact, deterministic, and
receipt-bound. Same-calendar-quarter pooling is an uncalibrated modeling assumption, not evidence of
seasonality or calibrated coverage.

All four deterministic empirical candidates replayed against the 11 original Mine Stats workbooks
in the 20-workbook registry at
`--as-of 2026-11-10T23:59:59Z --decimal-places 6`:

| Model | Receipt digest (`payload.receipt_digest`) | Distinct from persistence bounds? |
|---|---|---|
| `seasonal-quarterly-ratio-empirical-v1` (`candidate.csv`) | `7343db2af0d7cde3cd45fcb7da25f89a04f6acef79c43f334999fcac88f03647` | Yes (Q3→Q4 ratio pool) |
| `pooled-quarterly-change-empirical-v1` | `396c389aeacafae5753436690d2b52aa83de8f974710b052f748f8bb4eb4a05e` | Yes (additive change pool) |
| `seasonal-quarterly-change-empirical-v1` | `cd75f26b307dd426f34ac1d6f4bca408109855019b61192a2c49df3ca4a6ac23` | Yes (Q3→Q4 additive pool) |
| `pooled-quarterly-ratio-empirical-v1` | `4aa94797e6b145fe4629484fd083007bec807e7b3d8d02b5a031f35b2f581b98` | No (matches persistence bounds) |

## Replay the reviewed draft

**FACT (bd-ul4c).** The build receipt includes the complete Barrick registry SHA-256. Later changes to
archived PDF metadata changed the receipt while leaving the forecast CSV and its 11 workbook inputs
byte-identical. The receipt above uses the registry from `799572638d747dd6fd2b60de77ee4e5fe52e5950`,
with SHA-256 `33667a34d5b6b139cec99307e9e9d39f0efacf5db1915b51326a127f1a32b565`.
From the repository root, prepare a temporary workspace with those exact registry bytes and the
registered source files already in your checkout. The Q1 2027 draft uses the same snapshot.

```bash
repro/barrick/fetch.sh
replay_workspace="$(mktemp -d "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/fmine-forecast-replay.XXXXXX")"
mkdir -p "$replay_workspace/registries/sources"
git show 799572638d747dd6fd2b60de77ee4e5fe52e5950:registries/sources/barrick.toml \
  > "$replay_workspace/registries/sources/barrick.toml"
ln -s "$PWD/corpus_of_input_docs" "$replay_workspace/corpus_of_input_docs"

cargo run --locked -p fmine-cli -- forecast record build \
  --workspace "$replay_workspace" --rules "$PWD/forecasts/fy2026/rules.toml" \
  --model seasonal-quarterly-ratio-empirical-v1 \
  --as-of 2026-11-10T23:59:59Z --decimal-places 6 \
  --expect-receipt 7343db2af0d7cde3cd45fcb7da25f89a04f6acef79c43f334999fcac88f03647 \
  --json
```

The command checks the registered workbook bytes and the complete expected receipt. A mismatch
returns `FMINE-REF-505`. For a fresh issuance review, build from the intended issuance workspace
and review its receipt and input manifest together. Use that exact workspace and receipt for preflight.

## Owner actions required before `2026-12-31T23:59:59Z` (`BD-334.S3` / `BD-068`)

1. Choose the final model (one of the four above, or an explicit owner-authored alternative), review
   author eligibility and contact status, and write `forecasts/fy2026/forecasts.csv` and
   `forecasts/fy2026/manifest.toml` (setting `label = "nowcast"` and the exact `[[input]]` rows emitted
   by `payload.manifest_inputs_toml`).
2. Preflight and replay the reviewed candidate. Set `REVIEWED_MODEL` to the chosen model,
   `REVIEWED_RECEIPT` to its build receipt, and `REVIEWED_DECIMAL_PLACES` to its export precision.
   The checked-in draft uses 6 decimal places.

   ```bash
   cargo run --locked -p fmine-cli -- forecast record check --record forecasts/fy2026 \
     --replay-model "$REVIEWED_MODEL" --decimal-places "$REVIEWED_DECIMAL_PLACES" \
     --expect-receipt "$REVIEWED_RECEIPT" --json
   ```

   For an owner-authored alternative without a supported replay model, run preflight with `--record`
   and omit the replay options. Retain separate evidence for the calculation behind the supplied forecasts.
3. Hash the immutable record (`FMREC1`):
   `cargo run --locked -p xtask -- forecast-record-hash forecasts/fy2026`
4. Request an independent RFC 3161 timestamp using the hex digest inside `record.sha256` as the
   message imprint. Save the response as `record.tsr` for either trusted authority.
   `xtask forecast-record-verify forecasts/fy2026` also accepts `record.freetsa.tsr` when it is
   the sole record receipt, as does `fmine forecast record score` at release. Use a `--tsa-roots` PEM
   that trusts the selected record and earlier rules receipts. Verify the complete proof interval
   meets the frozen deadline. Commit and publish the record to the public repository by that deadline,
   before any M0 content reaches an issuer insider and before any January production release (plan §21.6).

Built strictly from registered public filings; no affiliation with Barrick is implied.
