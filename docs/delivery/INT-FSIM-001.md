# INT-FSIM-001 / GATE-STRATA-G0: `frankensim` Separate-Clone Spike (`BD-236`)

Verdict: **FAIL (expected; `KILL-3` confirmed — remain lift-only, do NOT create `fmine-simbridge`)**

- **Bead:** `BD-236` (`bd-236`, WP-16 Strata)
- **Date:** 2026-11-29
- **Foundation row:** `FD-FSIM-00` (`franken-stack.lock`): posture `lift`, pinned at `git:20463525d9775a18c1b237d2676f364f367175ab`, fallback `KILL-3: Permanent lift-only with registries/lifts.toml provenance and golden-hash tests`.
- **Plan specification:** §13.9 (`GATE-STRATA-G0`), §27.1 (`GATE-FSIM-RECONV`, `KILL-3`), §34.2 (`INT-FSIM-001`), Appendix F.1 (`FD-FSIM-00`), Appendix F.2 (`FD-FSIM-06`).
- **Workspace lock (`FACT`, §34.2):** Root `Cargo.lock` SHA-256 `76fee5d7a954ff23338010bfc0613e5373c2cb0e1ad5c645013be4e15f535932` contains **0** `frankensim` crates and **1** `asupersync` package (`=0.6.2`, `a5d23e8dd2c8d776bd02e2da8e38e6296600e84c`).
- **Claim type (§33.1):** **Parity / dependency-closure admission gate** (`GATE-STRATA-G0`, `GATE-FSIM-RECONV`). No numerical or performance claim is made here.

## Spike Method (`FACT`, 2026-11-29)

Executed in an isolated temporary directory outside the `franken_mining` repository (no clone of `franken_mining`, no edits to `frankensim`):

1. **Case A (Separate archive at pinned commit `20463525d9775a18c1b237d2676f364f367175ab`):**
   - Extracted `frankensim @ 20463525d9775a18c1b237d2676f364f367175ab` via `git archive` into `<tmp>/frankensim`.
   - Built a standalone scratch crate depending on `asupersync = "=0.6.2"` (with FrankenMining's `[patch.crates-io]` pin `a5d23e8dd2c8d776bd02e2da8e38e6296600e84c`) plus `fs-rep-mesh`, `fs-topo`, and `fs-sparse` from `<tmp>/frankensim/crates/...`.
   - Ran `cargo metadata --format-version 1`.
2. **Case B (Live sibling-directory check at `frankensim HEAD` `aac31ceeb0`):**
   - Pointed the same standalone scratch crate (with FrankenMining's `asupersync = "=0.6.2"` `[patch.crates-io]` pin) at `/Users/jemanuel/projects/frankensim/crates/{fs-rep-mesh,fs-topo,fs-sparse}`, where sibling `/Users/jemanuel/projects/asupersync` (`c3b377c729c4`) is present on disk.
   - Ran `cargo metadata --format-version 1` and inspected the resolved `asupersync` package IDs.

## Measured Results (`FACT`)

### 1. `GATE-FSIM-RECONV` Four-Condition Assessment (§27.1)

| # | `GATE-FSIM-RECONV` Condition (§27.1) | Result at Pin (`20463525d`) | Result at HEAD (`aac31ceeb0`) | Evidence |
|---|---|---|---|---|
| 1 | `frankensim` pins `asupersync` by exact revision equal to suite pin (`=0.6.2`, `a5d23e8d`) with no out-of-repo paths | **FAIL** | **FAIL** | `10` out-of-repo relative path references across `fs-exec`, `fs-geom`, `fs-rep-mesh`, `fs-topo`, `fs-sparse` (`path = "../../../asupersync"`, `path = "../../../franken_networkx/..."`, `path = "../../../franken_numpy/..."`, `path = "../../../frankenscipy/..."`). `Cargo.lock` at `20463525d` itself holds **2** `asupersync` entries (`0.4.11` crates.io + `0.5.0` path). |
| 2 | `cargo check` / resolution succeeds on `fs-rep-mesh`, `fs-topo`, `fs-sparse` in a clean separate checkout | **FAIL** | **FAIL** | Case A `cargo metadata` exited **`101`**: `error: no matching package named 'asupersync' found / location searched: <tmp>/asupersync / required by package 'fs-exec v0.0.1' ... 'fs-rep-mesh v0.0.1'`. |
| 3 | Consumed crates' toolchain matches FrankenMining's `nightly-2026-08-31` (`rustc 1.100`) | **FAIL** | **FAIL** | `frankensim:rust-toolchain.toml` pins `channel = "nightly-2026-07-06"` (`rustc 1.99.0-nightly`) at both `20463525d` and `HEAD` (`aac31ceeb0`). |
| 4 | Separate-clone closure contains **one** `asupersync` package ID and builds a `Chart` round-trip | **FAIL** | **FAIL** | Even in Case B (with host sibling `/Users/jemanuel/projects/asupersync` @ `c3b377c729c4` present so `cargo metadata` exits `0`), the closure resolves **2 distinct `asupersync` package IDs**: `git+https://github.com/Dicklesworthstone/asupersync?rev=a5d23e8dd2c8d776bd02e2da8e38e6296600e84c#0.6.2` AND `path+file:///Users/jemanuel/projects/asupersync#0.7.0`. Because `fs-exec` uses a hardcoded `path` dependency (`../../../asupersync`), Cargo `[patch.crates-io]` cannot unify it, yielding two incompatible `Cx` and `Budget` types (`INT-AS-001a` violation). Because resolution already fails conditions 1–4, no `Chart` round-trip build is admissible. |

### 2. Verbatim Case A Failure Output (`FACT`)

```text
Case A `cargo metadata` exit=101
error: no matching package named `asupersync` found
location searched: /var/folders/.../int_fsim_001_spike_.../asupersync
required by package `fs-exec v0.0.1 (.../frankensim/crates/fs-exec)`
    ... which satisfies path dependency `fs-exec` of package `fs-rep-mesh v0.0.1`
    ... which satisfies path dependency `fs-rep-mesh` of package `int-fsim-001-spike v0.1.0`
```

### 3. Verbatim Case B Dual-`asupersync` Closure Output (`FACT`)

```text
Case C (against live sibling layout @ HEAD aac31ceeb0) `cargo metadata` exit=0
  asupersync package IDs in closure: 2
    1. git+https://github.com/Dicklesworthstone/asupersync?rev=a5d23e8dd2c8d776bd02e2da8e38e6296600e84c#0.6.2
    2. path+file:///Users/jemanuel/projects/asupersync#0.7.0
```

## Decision: `KILL-3` Triggered (`DESIGN`)

- **`GATE-STRATA-G0` verdict:** **FAIL** (expected per plan §13.9, §27.1, §34.2, and `BD-236`).
- **Action:** `KILL-3` fallback remains in effect:
  - Do **NOT** create `fmine-simbridge` and do **NOT** add any `frankensim` Cargo dependency.
  - Retain the **lift-only** architecture governed by `registries/lifts.toml` (`14` verified `[[lift]]` files at `20463525d9775a18c1b237d2676f364f367175ab` + `5` `[[analogue]]` files, verified in CI by `xtask check-lifts`).
  - Resource estimation, geometry (`fmine-geom`), sparse linear algebra (`fmine-numerics::sparse`), exact predicates (`fmine-geom::exact`), VDB grids (`fmine-geom::vdb`), and winding-number checks (`fmine-geom::winding`) suffer **zero impact** because every required Wave 0 and Wave 1 kernel is already lifted and tested in-tree.
  - Engineering consumers that would otherwise use a bridge (seepage, ventilation network, FEM plasticity) remain on in-house limit-equilibrium / correlation-card methods until upstream resolves `FD-FSIM-06` and re-runs `GATE-FSIM-RECONV`.
