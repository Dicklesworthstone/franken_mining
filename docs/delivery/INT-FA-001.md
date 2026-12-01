# INT-FA-001: FrankenAccounting Subprocess Conformance Record (`BD-213`, `FA-ACC-01`…`FA-ACC-14`)

Verdict: **PARTIAL / PRE-M3 BASELINE — NOT YET FULL M3 ADMISSION**
(`10 PASS`, `2 PARTIAL`, `1 PENDING_UPSTREAM`, `1 PENDING_RELEASE_SCALE`, `0 FAIL` against `franken_accounting` debug rev `6c367651`; `OPEN-B4-03` resolved empirically to per-entry posting; `FA-ACC-14` live-verified)

- **Bead:** `BD-213` (`bd-213`, WP-13 Bullion and Hallmark — intentionally left **OPEN** pending release-scale `FA-ACC-09`, `FA-ACC-04` row/byte spec reconciliation, `FA-ACC-12` 1,000-seed campaign, and pinned-rev confirmation)
- **Date:** 2026-11-30
- **Foundation row:** `FD-FA-00` (`franken-stack.lock`): posture `subprocess` (`fad` + `fa --json` + `fa-verify`), confined to `fmine-fa-bridge` (`L-4`).
- **Revision disclosure (`FACT`):**
  - `franken-stack.lock` pins `FD-FA-00` to `git:41363acb`.
  - Live binaries tested in this baseline run are local debug builds at `/Users/jemanuel/projects/franken_accounting/target/debug/{fa,fad,fa-verify}` built from `franken_accounting` HEAD **`6c367651`** (ahead of `41363acb`). Re-verification against the exact pinned release build is required before M3 trunk posting (`§21.3.7`, `§34.2`).
- **Workspace isolation (`FACT`, `L-4`, `Cargo.lock`):**
  - Root `Cargo.lock` contains **0** `franken_accounting` crates in the workspace closure (verified by `xtask check-all`).
  - The conformance harness lives in its own standalone pure-`std` Cargo workspace at `tools/fa-conformance/` (`fmine-fa-conformance`, zero external crates, `#![forbid(unsafe_code)]`), invoking `fa`, `fad`, and `fa-verify` strictly over `argv` subprocesses.
- **Claim types (§33.1):**
  - `FA-ACC-01`…`08`, `10`…`14`: **Parity** (subprocess protocol & refusal-law conformance against live `franken_accounting` binaries on synthetic test books).
  - `FA-ACC-09`: **Performance** (**NOT MET / PENDING** — only a 20-post debug smoke probe was executed; no `10^5`-entry release claim is made).

## Live Conformance Matrix (`FACT`, 2026-11-30)

Command executed locally on `aarch64-apple-darwin` against `/Users/jemanuel/projects/franken_accounting/target/debug` (`6c367651`):

```bash
rustc --edition 2024 -O tools/fa-conformance/src/main.rs -o "$OUT_DIR/fmine-fa-conformance"
"$OUT_DIR/fmine-fa-conformance" \
  --fa-bin-dir /Users/jemanuel/projects/franken_accounting/target/debug \
  --fa-repo /Users/jemanuel/projects/franken_accounting \
  --crash-seeds 5 --scale-probe 20 --json
```

| ID | Plan §21.3.7 Test | Verdict | Live Measured Evidence (`6c367651`, debug) |
|---|---|---|---|
| `FA-ACC-01` | Robot NDJSON envelope & exit dictionary (`0`, `2..=8`; never `1`) | **PASS** | `160` live `fa --json` invocations across `20` distinct verbs; `100%` emitted valid v1 9-key envelopes (`authority`, `book`, `certificate`, `coordinate`, `data`, `event`, `next_actions`, `v=1`, `warnings`) and allowed exits `[0:140, 2:2, 3:10, 6:6, 7:2]`; exit `1` count = `0`. |
| `FA-ACC-02` | Identical `PostBatch` twice | **PASS** | 1st call `already_recorded=false`, 2nd call `already_recorded=true`; identical batch outcome digest and 2 member `(vid, entry_digest)` pairs; `known_at` stayed `7`. |
| `FA-ACC-03` | Same batch key, different members | **PASS** | Refused with `FA-REF-032` (exit `6`); `known_at` stayed `7` (nothing posted). |
| `FA-ACC-04` | External Workpaper: 128 rows, 129 rows, non-folding summary | **PARTIAL** | **Spec clash found live:** `128` rows refused with `FA-REF-192` (exit `3`, 8,192-byte wire bound exceeded); `112` balanced rows also refused (`FA-REF-192`, exit `3`); **`110` balanced rows (`8,098 B`)** succeeded and passed `fa subledger feed` + `fa subledger verify-feed` (exit `0`). `129` rows refused (exit `2`, `"1 through 128 source rows"`). Non-folding (unbalanced) detail refused at `fa subledger feed` with `FA-REF-001` (exit `3`). |
| `FA-ACC-05` | Generated-only / Agent profile on trunk | **PASS** | Issued `Agent`-profile capability token (`fa capability issue --profile agent`) refused on trunk with `FA-REF-013` (exit `7`); unreviewed self-sourced `AgentUpload` evidence also refused with `FA-REF-086` (exit `3`). |
| `FA-ACC-06` | `Original` into Closed period; `Adjusting` with approval | **PASS** | `Original` into Closed `FY2026-P03` refused with `FA-REF-010` (exit `7`). `Adjusting` via `--review-out`, independent `fa approve --as controller_bob`, and `fa post --review ... --approval ... --grant post_closed --grant post --yes` accepted (exit `0`). |
| `FA-ACC-07` | `fa replay` of certified trial balance | **PASS** | Certified `FY2026-P03` trial balance replayed twice to exact byte-identical output (`346` bytes). |
| `FA-ACC-08` | `fa bundle produce` → `fa-verify`; one-byte tamper | **PASS** | Clean `.fab` bundle (`4,382 B`) verified offline with `fa-verify bundle --key ... --receipt ...` (exit `0`, `verdict=verified`); 1-bit flip at offset `2,191` refused (exit `8`, `verdict=failed`). |
| `FA-ACC-09` | Release build, `10^5` entries, 300 summaries (`p99 <= 2s`, `slope <= 0.02 ms/entry`) | **PENDING_RELEASE_SCALE** | **Not run at `10^5` release scale.** 20-post debug smoke probe via `fad` (0 seeded entries): `p50=209.4 ms`, `p99=484.5 ms`, `slope=-6.0540 ms/entry`. Release-build `10^5`-entry gate (`KILL-1a`) remains open. |
| `FA-ACC-10` | Unbalanced metal leg → `FA-REF-001` (`FD-FA-01`) | **PENDING_UPSTREAM** | `XAU_OZ` rejected at `fa chart import` (exit `2`; `franken_accounting/registries/units.toml` ships 13 units without `XAU_OZ`/`CU_LB`, so `FD-FA-01` is still open). Non-fiat `BTC` proxy unbalanced leg refused with `FA-REF-001` (exit `3`). Interim §21.3.6 money-only legs posture remains active. |
| `FA-ACC-11` | Second `fad` on same book | **PASS** | Second `fad serve` refused fail-closed with `FA-REF-018` (exit `6`); primary writer lease intact. |
| `FA-ACC-12` | Kill `fad` between dry-run and commit (`1,000` LabRuntime seeds) | **PARTIAL** | `5/5` live OS `SIGKILL` crash-and-replan cycles passed: stale plan refused `FA-REF-034` (exit `6`) carrying `detail.fresh_plan.bytes`; committing `fresh_plan` succeeded (exit `0`); replay returned `already_recorded=true` (`0` duplicates). Full `1,000`-seed LabRuntime campaign runs in M3 `fmine-fa-bridge` (or via `--crash-seeds 1000`). |
| `FA-ACC-13` | `PostBatch` with external-subledger summaries (`OPEN-B4-03`) | **PASS** | **`OPEN-B4-03` resolved to per-entry posting (`FD-FA-15` fallback):** `PostBatch` posts an ordinary `Original` member citing the Workpaper, but `fa subledger verify-feed` refuses it with `FA-REF-192` (exit `3`: *"entry is not an external subledger summary"*). Per-entry `fa subledger feed` succeeds and passes `fa subledger verify-feed` (exit `0`). |
| `FA-ACC-14` | `fa assert-balance` exact and `±1` minor unit (`ADR-ERP-MIRROR-01`, `bd-l7mc.3`) | **PASS** | Exact debit (`+1500.00 USD` on `1200`) and credit (`-1500.00 USD` on `1000`) recorded `RegisterEquals` attestations (exit `0`). All four `±1` minor-unit perturbations (`1500.01`, `1499.99`, `-1500.01`, `-1499.99`) refused with `FA-REF-140` (exit `3`); `known_at` (`9`) and read-only TB fold bytes (`1,376 B`) stayed byte-identical. |

## Pinned Linux Debug Run (`FACT`, 2026-12-01)

RCH build `30132400197471645` compiled `fa`, `fad`, and `fa-verify` from the clean pin
`41363acbed08ddb42dacf397cc21c2f130f629a2` (Git tree `45538b7c8b086b7aac89a4373a6ffd767a99e914`)
with `cargo build --locked -j 1 -p fa-cli -p fad -p fa-verify --bins`. Cargo and the RCH wrapper
both exited 0. RCH job `30132400197471888` ran the harness source from `83e453fb` on x86-64 Linux
(`ovh-b`) with `--crash-seeds 5 --json`. It verified each copied executable against the SHA-256
of the recovered build artifact before opening the isolated synthetic books.

| Executable | SHA-256 |
|---|---|
| `fa` | `ba87740e95d6b2e5861bd8d2d9f139795e629c90d06f9e7a8f7df97af93a9d0e` |
| `fad` | `1885ef44fbf15c3c7cf0d7f5e3e413c82b2b172087905013a41f490d915b79f6` |
| `fa-verify` | `374742ad8c23db7bac80276b475ac2c41ee18bd245548a4a16f5903bec6b4c25` |

- **FA-ACC-01 PASS.** All 165 invocations across 21 verbs emitted valid v1 envelopes and allowed
  exits `[0:145, 2:2, 3:10, 6:6, 7:2]`. Exit `1` count was zero.
- **FA-ACC-12 PARTIAL.** Five of five live two-crash cycles completed. FA refused the stale plan
  with `FA-REF-034`. After the second crash, lookup found the original entry and replay retained
  its digest, plan and certificate digests, recorded sequence and trunk head. Zero duplicates.
- The pinned debug run returned 10 `PASS`, 2 `PARTIAL`, 1 `PENDING_RELEASE_SCALE`, 1
  `PENDING_UPSTREAM`, and zero `FAIL`. The 1,000-seed LabRuntime campaign and release-scale
  latency run remain open.

## Actionable Findings for `fmine-fa-bridge` & Upstream (`FACT`)

1. **`FA-ACC-04` row/byte cap clash (`110` vs `128` rows):** `fa subledger detail` enforces BOTH a 128-row cap (exit `2` at 129 rows) AND an 8,192-byte canonical wire cap (`FA-REF-192`, exit `3`). Because each canonical row encodes `~73` bytes (`source_digest` + account + side + amount + framing), `110` balanced rows encode to `8,098 B` (accepted), while `112` balanced rows and `128` rows both exceed `8,192 B` and refuse with `FA-REF-192`. **Bridge rule (`DESIGN`):** `fmine-fa-bridge` MUST split external subledger detail batches by encoded byte budget `<= 8,192 B` (practically `<= 110` rows for balanced USD rows) rather than assuming 128 rows always fit.
2. **`OPEN-B4-03` resolved (`FD-FA-15`):** Until FA adds native external-subledger summary members to `PostBatch`, `fmine-fa-bridge` MUST post external-subledger summaries per-entry via `fa subledger feed --document D:<oid> --date ... --key ...` so every posted summary passes `fa subledger verify-feed` and `fa subledger reconcile-feed`.
3. **Daemon socket & `--files-root` mechanics:**
   - `fad serve --files-root <dir>` rejects symlinked paths (on macOS `/var/folders/...` must be canonicalized to `/private/var/folders/...`).
   - `fad status --book <dir> --json` exits `0` even when no daemon is running (`data.serving = false`, `data.pid = null`); clients MUST wait for `data.serving == true` (and matching `pid` after restarts) rather than checking exit code `0` or socket-file existence alone.
4. **Evidence grading triple (§21.3.5):** `fa document add --grade Generated` refuses at intake with `FA-REF-084` (exit `3`) because `Generated` requires a verified receipt chain; uploaded workpapers enter with default `HumanUpload` (or `AgentUpload`) and require an independent `fa document attest review <oid> --as <reviewer>` (otherwise `FA-REF-086`, exit `3`).

## Harness Verification (`FACT`, 2026-11-30)

- `cargo fmt --manifest-path tools/fa-conformance/Cargo.toml --check`: **PASS**.
- `cargo clippy --manifest-path tools/fa-conformance/Cargo.toml --all-targets -j 2 -- -D warnings` (RCH `hz2`, job `j-30130950578898599`): **PASS** (zero warnings).
- `rustc --edition 2024 --test tools/fa-conformance/src/main.rs`: **`6 passed; 0 failed`** (`json` parser + depth bound + number strictness, `FA-ACC-01` envelope & exit-code dictionary checks, `FA-ACC-09` percentile & OLS slope known answers).
- Live conformance binary run against `/Users/jemanuel/projects/franken_accounting/target/debug` (`6c367651`, `--crash-seeds 5 --scale-probe 20 --json`): **`10 PASS`, `2 PARTIAL`, `1 PENDING_UPSTREAM`, `1 PENDING_RELEASE_SCALE`, `0 FAIL`** (`FA-ACC-01`…`FA-ACC-14`).

## Remaining Requirements for Full M3 `INT-FA-001` Admission (`OPEN`)

1. Run `tools/fa-conformance` against a **release** build of `franken_accounting` at the pinned `franken-stack.lock` revision (or update the pin deliberately) with `--scale-entries 100000 --scale-summaries 300 --release-verified` (`FA-ACC-09` / `KILL-1a`).
2. Resolve `FA-ACC-04`'s 128-row vs 8,192-byte clash (either upstream compacting/raising the detail cap or amending plan §21.3.4/§21.3.7 to `<= 8 KiB` / `<= 110` rows).
3. Track upstream `FD-FA-01` (`XAU_OZ`/`CU_LB`) for `FA-ACC-10`, or formally exercise §21.3.6 interim money-only posture through M3 (`KILL-1b`).
4. Run the 1,000-seed `FA-ACC-12` crash-and-replan campaign (`fmine-fa-bridge` LabRuntime + `--crash-seeds 1000`).
