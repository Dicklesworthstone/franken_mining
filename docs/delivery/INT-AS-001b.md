# INT-AS-001b: `asupersync` (`=0.6.2`) Runtime Admission Record — Criteria 1–8 (`BD-257`, `BD-337`)

Verdict: **PASS** (criteria 1–8 verified against pinned `asupersync =0.6.2` rev `a5d23e8dd2c8d776bd02e2da8e38e6296600e84c`; typed `FMT-LEDGER-1` admission batch recorded in `CELL-DEC`; `OPEN-SUITE-1` closed)

- **Beads:** `BD-257` (`bd-257`, WP-05, M1 admission record `INT-AS-001b`); `BD-337` (`bd-sffy`, WP-05, criterion 8 invariance matrix)
- **Date:** 2026-11-29
- **Foundation Row:** `FD-AS-00` (`franken-stack.lock`, `pin = "=0.6.2"`, `git_rev = "a5d23e8dd2c8d776bd02e2da8e38e6296600e84c"`, `confined_to` includes `fmine-lab`)
- **Claim type:** Known answers & Parity (live `asupersync =0.6.2` `LabRuntime` + `RuntimeBuilder` determinism, oracle checks, planted-fault negative controls, and mutation controls; no performance claim)
- **Tracked `Cargo.lock` SHA-256 (FACT):** `191c843142404587819898273eca770f0aa5274dab5e354ca771d8e2f444f451`
  - Single `asupersync =0.6.2` package ID in both native closures (`x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`); absent from `wasm32-unknown-unknown` (`xtask check-int-as-001a` PASS inside `xtask check-all`).
  - `fmine-lab` links `asupersync =0.6.2` (`default-features = false`, `features = ["runtime-core", "native-runtime"]`) under `[target.'cfg(not(target_arch = "wasm32"))'.dependencies]` only; `fmine-verify` links it only under native `dev-dependencies` (production `fmine-verify` remains `std`-only).
- **`OPEN-SUITE-1` status (FACT):** **CLOSED** (plan §27.5 / §27.7). `franken-evidence`, `franken-decision`, and `franken-kernel` `0.6.0` resolve cleanly in `Cargo.lock` as transitive dependencies of `asupersync =0.6.2` (`fmine-lab` / `fmine-verify` dev-dep); `fmine-decide` itself has zero external crates.io dependencies (pure workspace crates, leaving S0 crates `std`-only; corrected 2026-12-07 from earlier note that named `fmine-decide` directly).
- **Companion admission & gate records:**
  - `docs/delivery/INT-AS-001.md` (`INT-AS-001a` closure & criterion 9: PASS)
  - `docs/delivery/INT-ATP-001.md` (`BD-110` criterion 7 ATP/QUIC/CAS/residency: PASS)
  - `docs/delivery/GATE-SYNC-01.md` (`BD-109` 1,000-seed partition & crash matrix: PASS)
  - `docs/delivery/GATE-WALL-01.md` (`BD-258` 10,000 cross-wall query pairs: PASS)

---

## 1. Upstream Source Audit at `asupersync =0.6.2` (`a5d23e8d`, FACT — `BD-337` Subtask 1)

Direct read-only inspection of the pinned `asupersync =0.6.2` (`a5d23e8dd2c8d776bd02e2da8e38e6296600e84c`) source resolved both open questions from `BD-337`:

1. **Trace sampler RNG isolation (`src/observability/mod.rs:917`):**
   `ObservabilityConfig::should_sample(key)` evaluates a pure deterministic hash ratio (`sample_unit_interval(key) < self.sample_rate`). It draws from **no** shared scheduler RNG and mutates no runtime state.
2. **Scheduler adaptation wiring (`src/runtime/scheduler/three_lane.rs:3056,4350`, `src/runtime/builder.rs:3176`):**
   `ThreeLaneScheduler` wires `governor: if enable_governor { Some(LyapunovGovernor::with_defaults()) } else { None }` via `RuntimeBuilder::enable_governor(bool)`, while `LabRuntime` exposes `LyapunovGovernor::with_defaults().suggest(&StateSnapshot::from_runtime_state(&lab.state))` returning `SchedulingSuggestion::{NoPreference, DrainObligations, DrainRegions, MeetDeadlines}`.

---

## 2. Criteria 1–8 Verification Matrix (Plan §34.2, FACT)

| # | Criterion (plan §34.2, inlined from FSS-DD §2.9) | Live Verification Harness & Evidence | Result |
|---:|---|---|---|
| 1 | Same end-to-end scenario passes under production and lab time | `fmine-verify::tests/int_as_001b::test_int_as_001b_criteria_1_through_8_and_cell_dec_admission_record` & `fmine-lab::invariance::tests::test_asupersync_062_criterion_8_four_protocols_1000_seeds_and_mutations`: all 4 protocols execute on live `asupersync::lab::LabRuntime` AND production `asupersync::runtime::RuntimeBuilder::current_thread().enable_governor(false|true)` with byte-identical authoritative BLAKE3 digests | **PASS** |
| 2 | No owned work survives region close | Live `asupersync::lab::LabRuntime` clean region close verifies `report.quiescent == true`, `report.lab_test_passed() == true`, `task_leak.passed == true`, and `obligation_leak.passed == true`; deliberate `task_leak` negative control (`RegionState::Closed` with uncompleted task) fails `task_leak` fail-closed | **PASS** |
| 3 | Every non-trivial drain emits a progress certificate | `fmine_sync::receipt::ResumableTransfer` (`request -> drain -> finalize`) emits non-zero `QuiescenceProof` (`published_root == manifest.root_digest`, `total_chunks == 2`, non-zero `proof_digest`) after mid-transfer drop & resume | **PASS** |
| 4 | Every obligation reaches a terminal or an explicit indeterminate state | Live `asupersync::lab::LabRuntime` deliberate `SendPermit` leak fails `obligation_leak` fail-closed; `fmine_runtime::obligations::DurableObligationRegistry` persists `OB-POST` & `OB-SEAL` to an `FMNE` ledger segment, survives simulated restart (`DurableObligationRegistry::open`), blocks `check_region_close` while `Open`, and admits region close only after terminal `Resolved` / `Aborted` transitions (`PO-BED-5`) | **PASS** |
| 5 | Capability narrowing tested statically and dynamically (`check-caps` + runtime-mask lab test) | Static: `xtask check-caps` inside `xtask check-all` PASS (enforces `S3(a)` single region-open boundary). Dynamic: `fmine_lab::cap_audit::audit_all_runtime_capability_profiles()` PASS (`roles_verified = 4`, all runtime region capability masks audited, `PO-BED-8`, `BD-097`) | **PASS** |
| 6 | Routing cannot cross unauthorized site, venture or MNPI scopes | Live `registries/residency.toml` loaded via `ResidencyRegistry::load_from_root` refuses raw `PK -> CA` geoscience (`CELL-SITE(reko_diq)`) with `FMINE-REF-303` exit `7` (`BD-107`); cross-venture & MNPI wall non-interference verified over `10,000` query pairs with `0` leaks in `docs/delivery/GATE-WALL-01.md` (`BD-258`) | **PASS** |
| 7 | ATP corruption, truncation, reordering, path-failure, resume and repair campaigns preserve root integrity | `ResumableTransfer` mid-drain crash & resume verified in `int_as_001b.rs`; full 2,048-chunk `GB-36` manifest, `S3(d)` plaintext ban (`FMINE-REF-505` exit `8`), corruption/truncation/reordering/repair, and forged-prefix negative control verified in `docs/delivery/INT-ATP-001.md` (`BD-110`, commit `769b61c8`) and `docs/delivery/GATE-SYNC-01.md` (`BD-109`) | **PASS** |
| 8 | Scheduler or diagnostic adaptation cannot alter authoritative results | `fmine_lab::invariance::asupersync_c8::verify_asupersync_criterion_8_matrix`: **24,000 live `asupersync =0.6.2` `LabRuntime` runs** (4 protocols × 1,000 seeds `0..1000` × 3 `ObservabilityConfig` levels × 2 `LyapunovGovernor` modes) + 24 trace-fingerprint replays + 4 mutation controls `(a)`–`(d)` + `n_seeds == 0` fail-closed guard + 4 pinned golden digests (§3 below) | **PASS** |

---

## 3. Criterion 8 Authoritative vs. Diagnostic Specification & Archived Digests (`BD-337`)

### 3.1 Authoritative vs. Diagnostic Boundary (`DESIGN`)

- **Authoritative outputs (hashed via canonical `BTreeMap` key order, explicit LE integer widths, BLAKE3):**
  per-cell ledger batch digests and MMR roots, anchors, sync/posting/effect/ingest continuity receipts, typed refusal codes, and `OB-*` obligation terminal states.
- **Diagnostic outputs (excluded from authoritative digests):**
  `ObservabilityConfig` log lines, spans, `sample_rate` sampling counts (`0` at `Off`, `4` at `Full`), metrics flags, timing fields, and `asupersync` `trace_fingerprint` values.
- **Signed non-authoritative exemptions:** **None** (`0` items). Every protocol canonicalizes task completions by `canonical_key` (`BTreeMap`) prior to digesting, so arrival order never alters an authoritative digest.

### 3.2 Full Live `asupersync =0.6.2` Matrix & Pinned Golden Digests (`FACT`)

Matrix: `4 protocols × 1,000 seeds (0..1000) × D ∈ {Off (LogLevel::Error, sample_rate=0.0, metrics=false), Default (LogLevel::Info, sample_rate=0.1, metrics=true), Full (LogLevel::Trace, trace_all_symbols=true, sample_rate=1.0, metrics=true)} × A ∈ {governor_disabled, governor_enabled}` = **24,000 live runs** (`6,000` per protocol), plus `6` `trace_fingerprint` replay checks per protocol (`24` total) and `8` production `RuntimeBuilder` parity checks.

| Protocol | Seeds | Live Runs | Trace Replays | `Off` / `Full` Sampled | Pinned Authoritative BLAKE3 Digest (`GOLDEN_DIGESTS`) | Verdict |
|---|---:|---:|---:|---:|---|---|
| `sync` | `0..1000` | `6,000` | `6 / 6` | `0` / `4` | `e2ea06f4e34a92ef073dfc9c23d4fcf3593d152d7b85cfb11eaec054ade73049` | **PASS** |
| `posting` | `0..1000` | `6,000` | `6 / 6` | `0` / `4` | `45ec5cf5883a46b63428fd7a5ea6c2b7b34b3baae2fb7ed39af2f89e1f0fc58c` | **PASS** |
| `effect` | `0..1000` | `6,000` | `6 / 6` | `0` / `4` | `e6cc2660f0f83ae6b326936b1e9a8b6eb220f2f6cd61d9cb412a47619529cdfa` | **PASS** |
| `ingest_backpressure` | `0..1000` | `6,000` | `6 / 6` | `0` / `4` | `b1857b1a2fc4d50e855891a05e148f8477f56b7ebb1c2710e3adbad107da004e` | **PASS** |

### 3.3 Mutation Controls `(a)`–`(d)` (`FACT`)

All four deliberate defect injections turned the matrix **red** (`observed != expected`) and produced a canonical, SHA-256-verified `CrashPack` surviving `encode_bytes` / `decode_bytes` round-trip:

- `(a) Criterion8Mutation::LogCountLeak` — leaking `sampled_diagnostics` into authoritative bytes fails between `D = Off` (`0`) and `D = Full` (`4`).
- `(b) Criterion8Mutation::UnsortedArrivalOrder` — digesting task completions in arrival/schedule order fails under governor priority reordering and seeded task interleavings.
- `(c) Criterion8Mutation::GovernorBranch` — branching authoritative bytes on `LyapunovGovernor::suggest(...)` fails between `A = governor_disabled` and `A = governor_enabled`.
- `(d) Criterion8Mutation::SharedSamplerRng` — mixing `ObservabilityConfig::should_sample` bitmask into authoritative output fails between `D = Off` and `D = Full`.

---

## 4. Typed `CELL-DEC` Admission Record (`BD-257` Done-When, FACT)

`test_int_as_001b_criteria_1_through_8_and_cell_dec_admission_record` commits a typed `FMT-LEDGER-1` `DeltaBatch` (`key = "admission/INT-AS-001b/v1"`, `WitnessKind::Signature`, `epoch = 1`, `seq = 0`) into `"CELL-DEC"` via `fmine_ledger::l0::L0Ledger`:

- **`CELL-DEC` `batch_digest` (pinned golden):** `82734c4875665e34816ad63067976966f1571e7723c0eb0b1813ebc1333d3d99`
- **`CELL-DEC` `mmr_root` (pinned golden):** `4991624f07931f225869cfb319fc21907b100ba209f0cd7d3d43aedb36a781a3`
- **Post-commit state check:** `committed_count("CELL-DEC") == 1`, `live_keys.contains_key("admission/INT-AS-001b/v1") == true`, `open_obligations.is_empty() == true`.

---

## 5. Measured Verification Runs (`FACT`)

Toolchain: `rustc 1.100` (`nightly-2026-08-31`), `dev` profile, `--locked`, executed remotely on RCH `x86_64-unknown-linux-gnu` workers (digests cross-checked bit-identical across workers `vmi1264463` and `vmi1293453`):

| Command | RCH Worker / Job | Result |
|---|---|---|
| `cargo fmt --check` | local | **PASS** (exit `0`) |
| `cargo clippy -p fmine-lab -p fmine-verify --test int_as_001b --locked -j 4 -- -D warnings` | `vmi1293453` (`j-30130950578897185`) | **PASS** (exit `0`) |
| `cargo test -p fmine-lab --locked -j 4 -- --nocapture` | `vmi1227854` (`j-30130950578897187`) | **PASS** (`8 passed; 0 failed`, `36.24s`) |
| `cargo test -p fmine-verify --test int_as_001b --locked -j 4 -- --nocapture` | `vmi1293453` (`j-30130950578897203`) | **PASS** (`1 passed; 0 failed`, `33.98s`) |
| `cargo run -p xtask --locked -j 4 -- check-all` | `vmi1227854` (`j-30130950578897217`) | **PASS** (exit `0`; includes `check-int-as-001a`, `check-layers`, `check-deps`, `check-caps`, `check-det`, `check-refusals`, `check-lifts`, `check-stack-lock`) |
| `cargo run -p xtask --locked -j 4 -- contracts` | `vmi1293453` (`j-30130950578897183`) | **PASS** (exit `0`) |
| `cargo check --locked --manifest-path fuzz/Cargo.toml --all-targets -j 4` | `vmi1293453` (`j-30130950578897219`) | **PASS** (exit `0`) |

---

## 6. Validity Boundary & Open Downstream Scope

- **What this record proves:** Criteria 1–8 of `INT-AS-001` hold over live `asupersync =0.6.2` (`a5d23e8d`) on `x86_64-unknown-linux-gnu` across `LabRuntime`, production `RuntimeBuilder`, `ObservabilityConfig`, `LyapunovGovernor`, `DurableObligationRegistry`, `ResumableTransfer`/`CasStore`, `ResidencyRegistry`, `WallScopedCatalog` (via `GATE-WALL-01`), and `L0Ledger` (`CELL-DEC`).
- **What remains outside `INT-AS-001b` (tracked by downstream gates):**
  - Cross-ISA CI execution on `aarch64-apple-darwin` (the pinned `GOLDEN_DIGESTS` constants use architecture-independent canonical UTF-8 + little-endian `u32`/`i64` + BLAKE3 and will enforce exact parity automatically when macOS CI executes `fmine-lab` / `int_as_001b`).
  - Live multi-host QUIC/TLS network throughput and 7-day multi-site catch-up timing (`GATE-SYNC-02`, `BD-267`).
  - Protected third-party macaroon caveats (`INT-AS-SEC-001`, upstream ask `FD-AS-01`; FrankenMining remains confined to first-party caveats per §31.4).
