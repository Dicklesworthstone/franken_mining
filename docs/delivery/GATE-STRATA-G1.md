# GATE-STRATA-G1: `DeclaredOk`, Minimum-Curvature Desurvey & Drillhole Compositing Parity (`BD-238`)

Verdict: PASS (measured locally on `aarch64-apple-darwin` on 2026-12-10; self-verified only; no external CI run, see Limits)

- **Gate (plan §13.1, §13.11 line 2018, §39 WP-16):** `DeclaredOk` vs. reference OK: estimates and kriging
  variances `≤ 1e-6` relative; desurvey `≤ 1 mm/1,000 m`; identical composite intervals.
- **Claim type (plan §33.1):** **Parity** (each subsystem reproduces its pinned independent reference
  outputs from the same inputs to within declared tolerance; parity with a reference implementation does not
  validate geological stationarity or site reconciliation).
- **Related beads:** `bd-238` (closed).

## Measured (`FACT`)

Host: macOS `aarch64-apple-darwin`, Rust `nightly-2026-08-31` (`rustc 1.100`, edition `2024`).

| Clause | Independent reference & capture record (`§33.2`) | Coverage & measured error | Verification test |
|---|---|---|---|
| `DeclaredOk` ordinary kriging (`≤ 1e-6` relative) | Unmodified `GSLIB kt3d` (`opengeostat/pygslib@c26c3bf`, GCC 16.2 `-O0 -fdefault-real-8 -fdefault-double-8`), `fixtures/fmine-geostat/kt3d_ok.txt` (`sha256:9aa77963…`) + `.capture.toml` | `6` cases, `155` estimates + `17` unestimated targets; worst relative error `1.5e-10` (estimates), `1.1e-10` (kriging variances), `6.8e-11` (weights); `3` planted mutants fail | `fmine-geostat::tests/krige.rs::test_declared_ok_reproduces_kt3d_ordinary_kriging` + `test_the_fixture_is_the_recorded_capture` (`2/2 PASS`) |
| Minimum-curvature desurvey (`≤ 1 mm/1,000 m`) | Unmodified `wellpathpy 0.5.2` (PyPI wheel, LGPL-3.0), `fixtures/fmine-drill/wellpathpy_desurvey.txt` (`sha256:fcc4fd34…`) + `.capture.toml` | `7` holes (`300 m`–`2,000 m`), `991` depths; worst position error `9.3e-10 m` (`≤ 1 mm/1,000 m + 10 nm`); `2` planted mutants fail | `fmine-drill::tests/desurvey_wellpathpy.rs::test_desurvey_reproduces_wellpathpy_minimum_curvature` + `test_the_fixture_is_the_recorded_capture` (`2/2 PASS`) |
| Downhole compositing (identical intervals) | Clean-room Python `fractions.Fraction` compositor (`scripts/oracle/drill_composite_oracle.py`, zero shared Rust code), `fixtures/fmine-drill/composite_intervals.json` (`sha256:0462fc4e…`) + `.capture.toml` | `8` scenarios, `41` composites + `1` dropped piece (`Keep`, `MergeBelow`, `DropBelow`, `Distribute`, `Length` & `Mass` weighting, unsampled gaps, censored bounds, `ExtensiveAdditive`); exact `mm` spans, `domain`, `sampled_mm`, and `inputs`; weights & `[lo, hi]` bounds `≤ 1e-13` relative; conservation `≤ 1e-12` | `xtask::tests/drill_composite_oracle.rs::test_composite_intervals_match_independent_exact_rational_oracle` + `test_composite_oracle_fixture_matches_recorded_capture` (`2/2 PASS`) |

- **Verified suites:**
  - `cargo test --locked --target aarch64-apple-darwin -p fmine-drill`: `67/67 PASS` (incl. `2/2` `desurvey_wellpathpy`, `5/5` `composite`, `3/3` `composite_inputs`).
  - `cargo test --locked --target aarch64-apple-darwin -p fmine-geostat`: `48/48 PASS` + `2/2` doctests (incl. `2/2` `krige`, `6/6` `validate`, `8/8` `sim`, `4/4` `multisupport`).
  - `cargo test --locked --target aarch64-apple-darwin -p xtask --test drill_composite_oracle`: `2/2 PASS`.

## Limits

- `kt3d` was sourced from `opengeostat/pygslib` rather than Statios's commercial GSLIB distribution; Gaussian
  range convention `exp(-(3h/a)²)` is mapped by `a / √3` as recorded in `kt3d_ok.txt.capture.toml`.
- Open-source compositors inspected (`pygslib.__composite1dh` and `dhcomp 0.4.7`) do not implement domain-run
  compositing with declared `Keep`/`MergeBelow`/`DropBelow`/`Distribute` residual rules, mass weighting, and
  interval censoring; the composite reference is therefore an independent clean-room exact-rational Python
  `fractions.Fraction` implementation (`scripts/oracle/drill_composite_oracle.py`) rather than an external
  vendor package.
- Measured locally on `aarch64-apple-darwin` without independent second-machine CI execution (`GATE-ORACLE-01`
  confirms `0` oracle packages in workspace dependency closure).
