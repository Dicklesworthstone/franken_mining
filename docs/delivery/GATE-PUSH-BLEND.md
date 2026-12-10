# GATE-PUSH-BLEND: Exact Ore-Mix Blend LP, Lane Cut-offs & McCormick Stockpile Relaxation (`BD-252`)

Verdict: PASS (measured locally at `00bfc733` on 2026-12-10; self-verified only; no external CI run, see Limits)

- **Gate (plan §15.5 item 3, §15.11, §39 WP-19):** HiGHS parity `≤ 1e-7`; fixed-grade binned LP vs.
  McCormick bilinear relaxation gap `≤ 1%` on refined piecewise grade-bin classes.
- **Claim types (plan §33.1):**
  - HiGHS LP comparison: **Parity** (exact rational `fmine-optimize::cutoff::{blend, refractory, mccormick}`
    reproduces independent lab-lane `scipy 1.18.1` `linprog(method="highs")` objectives and binding dual
    shadow prices within `1e-7`; parity with an LP oracle does not establish site metallurgy).
  - Stockpile binning vs. McCormick envelope: **Known answers** (exact sandwich certificate
    `Z_binned_exact_replay ≤ Z_true_bilinear ≤ Z_mccormick` over seeded multi-period stockpile benchmarks).
- **Related beads:** `bd-252` (closed), `bd-306` (closed), `bd-319` (closed).

## Measured at `00bfc733` (`FACT`)

Host: macOS `aarch64-apple-darwin`, Rust `nightly-2026-08-31` (`rustc 1.100`, edition `2024`).

- **Independent lab-lane HiGHS oracle (zero shared Rust code, `GATE-ORACLE-01` `oracles_in_closure: 0`):**
  - Generator: `scripts/oracle/gate_push_blend_highs.py` (`sha256:c0d1bd86766ce830541fe0e04bdbb0cfae6c5daf5cb7535fa5ada30d8111a999`)
  - Pinned fixture: `fixtures/fmine-optimize/gate_push_blend_highs.json` (`sha256:0ed578b7a2ddb921855db962fb64167113eb5bfaa6a37155f65be92b9e2c4eca`)
  - Capture record: `fixtures/fmine-optimize/gate_push_blend_highs.json.capture.toml` (`§33.2`)

| Case | Solver path | Exact Rust vs. HiGHS (`≤ 1e-7`) | Binned-replay vs. McCormick gap |
|---|---|---|---|
| `lane_multi_blend_4parcel` | `cutoff::blend` | **PASS** (`obj = 216.0`, all 4 duals `14.4, 0, 1280, 0.48`) | — |
| `lane_multi_blend_8parcel` | `cutoff::blend` | **PASS** (`obj = 864.130435`, all 4 duals match) | — |
| `lane_multi_blend_16parcel` | `cutoff::blend` | **PASS** (`obj = 1806.712315`, all 4 duals match) | — |
| `carlin_goldstrike_roaster_table_13_7_4parcel` | `cutoff::refractory::solve_refractory_blend` | **PASS** (`obj = 112291.666667`) | — |
| `pueblo_viejo_pox_split_3parcel` | `cutoff::refractory::solve_pueblo_viejo_pox_split` | **PASS** (`obj = 89138.329646`) | — |
| `stockpile_dense_k1` (`4.0 g/t` wide bin) | `cutoff::mccormick` | **PASS** (`binned_lp` & `mccormick_ub`) | `21.8288%` (`> 1%`, honestly refused) |
| `stockpile_dense_k4` (`1.0 g/t` bins) | `cutoff::mccormick` | **PASS** (`binned_lp` & `mccormick_ub`) | `1.1215%` Rust / `2.2562%` HiGHS (`> 1%`, honestly refused) |
| `stockpile_dense_k8` (`0.5 g/t` bins) | `cutoff::mccormick` | **PASS** (`binned_lp` & `mccormick_ub`) | **`0.7928% ≤ 1%` (PASS)** |
| `stockpile_opening_partial_k4` (`1.0 g/t` bins) | `cutoff::mccormick` | **PASS** (`binned_lp` & `mccormick_ub`) | `1.3771%` (`> 1%`, honestly refused) |
| `stockpile_opening_partial_k8` (`0.5 g/t` bins) | `cutoff::mccormick` | **PASS** (`binned_lp` & `mccormick_ub`) | **`0.1746% ≤ 1%` (PASS)** |

- **Verified test runs:**
  - `cargo test --locked -p fmine-optimize --lib --test gate_push_blend_oracles --test refractory_oracles`: `195/195` lib + `3/3` `gate_push_blend_oracles` + `7/7` `refractory_oracles` **PASS**.
  - `cargo test --locked -p fmine-plan --test wp19_pushback`: `4/4` **PASS**.
  - `cargo clippy --locked -p fmine-optimize -p fmine-plan --all-targets -- -D warnings`: **PASS** (`0` warnings).
  - `xtask check-all`: **PASS** (`GATE-LAYERS-00`, `gate-oracle-01: 0` oracles in `1,003`-package closure, `22/22` non-`fmine-numerics` K/E crates locked at `0/0` L-6).

## Limits

- Benchmarks are synthetic multi-period and technical-report-parameterized instances; site-specific
  geometallurgical validity and empirical calibration remain separate reconciliation gates.
- Exact rational `cutoff::mccormick` is bounded to `MAX_VARIABLES = 256` (`1–6` periods, `1–12` grade
  bins, `1–16` parcels/period); larger multi-decade models route through `fmine-lp` / PDLP or MPS export.
- Measured locally on `aarch64-apple-darwin` without independent second-machine reproduction.
