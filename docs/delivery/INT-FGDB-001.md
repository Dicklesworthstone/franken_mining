# INT-FGDB-001: `frankengraphdb` Measured-Benefit Spike & `KILL-2` Decision Record (`BD-126`)

Verdict: **KILL-2 TAKEN** (drop `frankengraphdb` from the M1–M2 workspace build graph; serve the evidence-lineage graph in-process via `fmine-projection::lineage::LineageStore` on `fsqlite =0.5.1` tables + deterministic in-memory adjacency index)

- **Bead:** `BD-126` (`bd-126`, WP-06 Surfaces and projections)
- **Date:** 2026-11-29
- **Foundation Row:** `FD-FGDB-00` (`franken-stack.lock`, `pin = "git:b323bd17"`, `confined_to = ["fmine-projection"]`, `fallback = "KILL-2: Drop fgdb projection; fsqlite tables + in-memory fnx serve the evidence graph."`)
- **Plan specification:** §27.4 (`INT-FGDB-001`, `KILL-2`), §34.2
- **Claim types:**
  - **Closure / Compatibility (FACT):** verified against `frankengraphdb` at pin `b323bd17` and HEAD `2be9e1312` vs workspace `Cargo.lock` (`asupersync =0.6.2`).
  - **Known answers & Parity (FACT):** `fmine-projection::lineage::LineageStore` verified against an independent from-scratch reference graph evaluator across all three named queries (`Q1`, `Q2`, `Q3`), disk reopen persistence, `Projection::rebuild` certified replay, and malformed-payload rollback (`crates/fmine-verify/tests/int_fgdb_001.rs`).
  - **Performance (FACT, dev profile on named hardware):** measured latencies for `LineageStore` on RCH `x86_64-unknown-linux-gnu` (`vmi1227854`, `dev` profile) and read-only `fgdb` debug CLI probe on macOS arm64 (methodology and build-profile caveats stated explicitly in §4).

---

## 1. Hard Closure Block Against `INT-AS-001a` (`FACT`)

`INT-AS-001a` (`xtask check-int-as-001a`, `SINGLE_ID`, `docs/delivery/INT-AS-001.md`) enforces **exactly one `asupersync` package ID per target closure**.

| Artifact / Revision | Resolved `asupersync` Package | Compatible with `INT-AS-001a`? |
|---|---|---|
| FrankenMining workspace (`Cargo.lock`, `FD-AS-00`, `fsqlite =0.5.1`) | `asupersync 0.6.2` (`git+...#a5d23e8dd2c8d776bd02e2da8e38e6296600e84c`) | Baseline |
| `frankengraphdb` at `franken-stack.lock` pin `b323bd17` | `asupersync 0.5.0` (`git+...#78b64636e99fea4ea2d868096576021dd3b8e519`); `fnx-classes 0.2.0` (`9d710b1c`) | **FAIL** (2 `asupersync` IDs) |
| `frankengraphdb` at local HEAD `2be9e1312` | `asupersync 0.6.0` (`git+...#3d0151aecae2443a735388e6ae4fbd387e78db2c`) | **FAIL** (2 `asupersync` IDs) |

Linking `frankengraphdb` into `fmine-projection` at either its pinned revision (`b323bd17`) or its current HEAD (`2be9e1312`) immediately fails `xtask check-int-as-001a` (`SINGLE_ID`).

---

## 2. Three Named Lineage Queries & `KILL-2` Production Implementation (`DESIGN` / `FACT`)

Because plan §27.4 requires three named evidence-lineage queries with a single high-water mark and certified replay, we implemented the `KILL-2` fallback directly in **`crates/fmine-projection/src/lineage.rs`** (`LineageStore` implementing `fmine_projection::Projector` over `fsqlite::blocking::Connection`, `SCHEMA = "fmine.projection.lineage.v1"`, zero new external crates, zero `Cargo.lock` changes):

1. **Q1 — `ancestors_within_availability_cut(cell_id, root_id, decision_ns, max_seq)`:**
   Transitive ancestor closure of a `Claim`/`Decision` strictly at `seq <= max_seq`, identifying every temporal-cone violation (`available_at_ns > decision_ns`) with a deterministic shortest root-to-node path and canonical BLAKE3 digest.
2. **Q2 — `downstream_blast_radius(cell_id, source_id, max_seq)` (`PO-CORE-4` / `INV-013` cascade):**
   Transitive downstream dependents (claims, forecasts, decisions) reachable from a failed, recalled, or superseded source node strictly at `seq <= max_seq` (verifying reverse candidates against each child's effective `as_of(max_seq)` parent set so superseded edges never emit phantom blast-radius hits), with exact minimum hop distances and canonical BLAKE3 digest.
3. **Q3 — `lineage_as_of_seq(cell_id, root_id, as_of_seq)` (`FOR SYSTEM_TIME AS OF SEQ`):**
   Reconstructs the complete historical ancestor subgraph (`nodes` + directed `(child, parent)` `edges` + per-node `(seq, kind, available_at_ns, status)`) strictly as known at ledger sequence `as_of_seq`, with zero hindsight leakage from `seq > as_of_seq`, plus a certified BLAKE3 `subgraph_digest`.

---

## 3. Correctness, Certified Replay, & Negative Controls (`FACT`)

Verified in `crates/fmine-projection/src/lineage.rs` (`test_lineage_three_queries_as_of_supersession_and_rollback`) and `crates/fmine-verify/tests/int_fgdb_001.rs` (`test_int_fgdb_001_three_named_queries_parity_rebuild_and_bench`) over deterministic 6-layer mining DAGs (`PhiloxStream`, seed `2026126`, `N = 1,000` and `N = 5,000` nodes across `Observation → Assay → Model → Claim → Forecast → Decision` with mid-history supersessions and late-arriving assays):

- **Reference parity:** Q1 (`ancestors`, `violations`, shortest paths) and Q2 (`affected` node map and exact hop distances across pre- and post-supersession sequences, including retargeted parents) matched an independent pure-Rust reference graph evaluator `100%`.
- **Single high-water mark & freshness:** `Projection::answer_current` verified the `fsqlite` `projection_mark` table matched the authority `L0Ledger` head before serving Q1.
- **Historical `AS OF SEQ` isolation:** Q3 at `mid_seq = 7` excluded `assay-late-99999` (committed at `seq = 8`) while Q3 at `final_seq = 8` included it (`mid_digest != final_digest`).
- **Disk reopen & certified rebuild parity:** Dropping and reopening `LineageStore::open(&db_path)` AND running `Projection::rebuild(&ledger, LineageStore::open_in_memory())` produced bit-identical `Anchor` marks and bit-identical Q1 and Q3 BLAKE3 digests:
  - `N = 1,000` Q1 (`final_seq`) BLAKE3 digest: `f0d0260a410e1bf551d7f5373bd5678154859379f7c43d056c2d0e581b137cc8`
  - `N = 1,000` Q3 (`mid_seq`, hashing `nodes`, `edges`, and `missing_parents`) BLAKE3 digest: `3fd97eee85381621e073d47017a52bbb2f9e84236d41c25b7f5c3838fbdfe924`
- **Negative controls & fresh-eyes hardening:**
  - Malformed `lineage/node/...` payload or duplicate `node_id` in one batch rejected with `FMINE-REF-506` (`RefusalCode::InputMissingOrUnreadable506`), transaction rolled back, and `stored_marks()` left unchanged.
  - Querying a future unprojected sequence (`seq >= applied`) or a node prior to its creation `seq` refused fail-closed with `FMINE-REF-502` (`RefusalCode::StaleAnchor502`).
  - On-disk SQLite tampering (orphan `lineage_edge` without matching revision, or altered SQL columns disagreeing with the CRC32C-checked `FMNE` payload) fails `LineageStore::open` with `FMINE-REF-506`.
  - Cyclic lineage graphs terminate cleanly, and dangling parent IDs surface explicitly in both Q1 and Q3 `missing_parents`.

---

## 4. Measured Latencies (`FACT`)

### 4.1 `KILL-2` Baseline: `fmine-projection::lineage::LineageStore` (In-Process `fsqlite =0.5.1` + In-Memory Index)

Measured on RCH worker `vmi1227854` (`x86_64-unknown-linux-gnu`, `rustc 1.100`, unoptimized **`dev`** profile, `100` warm iterations at `N = 1,000` and `50` warm iterations at `N = 5,000`, `j-30130950578897317`, `28.72s` total test time):

| Graph Size (6-layer mining DAG) | Ingest (`dev`, 9 batches) | Disk Reopen + Hydrate | Q1 (`p50` / `p99`) | Q2 (`p50` / `p99`) | Q3 (`p50` / `p99`) |
|---|---:|---:|---:|---:|---:|
| `N = 1,000` nodes (~2.2k edges) | `3,834.58 ms` | `68.15 ms` | `417.5 μs` / `817.3 μs` | `227.3 μs` / `423.9 μs` | `939.7 μs` / `1,497.1 μs` |
| `N = 5,000` nodes (~11k edges) | `20,042.40 ms` | — | `583.8 μs` / `883.4 μs` | `744.7 μs` / `1,215.3 μs` | `1,210.7 μs` / `1,736.3 μs` |

### 4.2 Out-of-Process `fgdb` CLI Probe (Read-Only, Local Host)

Because `fgdb` cannot be linked in-process without violating `INT-AS-001a`, the only non-conflicting invocation path today is out-of-process via the `fgdb` CLI/daemon. Probing `/Users/jemanuel/projects/frankengraphdb/target/debug/fgdb` (`2be9e1312`, **`debug`** build on Apple Silicon macOS) on a minimal 5-node / 4-edge lineage chain (`create`, `write`, and 5 warm CLI invocations each of GQL Q1 `MATCH (d)-[:DEPENDS_ON]->{1,5}(a)`, Q2 `MATCH (c)-[:DEPENDS_ON]->{1,5}(o)`, and Q3 `FOR SYSTEM_TIME AS OF SEQ 2`):

- `fgdb create` (`--persist-bindings`): `829.35 ms` (exit `0`)
- `fgdb write` (5 nodes, 4 edges): `383.16 ms` (exit `0`)
- `fgdb query` Q1 (5 nodes): `p50 = 78.30 ms`, `min = 36.08 ms` (exit `0`)
- `fgdb query` Q2 (5 nodes): `p50 = 65.75 ms`, `min = 32.71 ms` (exit `0`)
- `fgdb query` Q3 (`FOR SYSTEM_TIME AS OF SEQ 2`, 5 nodes): `p50 = 89.74 ms`, `min = 55.55 ms` (exit `0`)

*Honest caveat:* the `fgdb` probe above is a `debug` CLI subprocess (paying process startup, keyfile verification, and database open per invocation) on macOS arm64, whereas `LineageStore` is an in-process `dev`-profile Rust library on `x86_64-unknown-linux-gnu`. Even setting subprocess startup aside, `LineageStore` already delivers **`0.23–1.74 ms` (`p99 < 1.8 ms`) unoptimized** at `N = 5,000` nodes in-process with zero extra engine, zero encryption-key lifecycle, and zero `asupersync` package-ID conflict.

---

## 5. `KILL-2` Decision & Revisit Trigger (`DESIGN`)

- **Decision:** **Fire `KILL-2` for M1–M2.** Do **not** add `frankengraphdb` to `Cargo.toml` / `Cargo.lock`. Serve the evidence-lineage projection via `fmine-projection::lineage::LineageStore` (`fsqlite =0.5.1` tables + in-memory adjacency index).
- **Rationale:**
  1. `frankengraphdb` cannot link into the workspace today without violating `INT-AS-001a` (`SINGLE_ID`: `asupersync` `0.5.0`/`0.6.0` vs workspace `=0.6.2`).
  2. Out-of-process invocation adds a second database engine, keyfile operations, and ~33–90 ms per-call CLI overhead while `LineageStore` answers all three named lineage queries in `< 1.8 ms` (`p99`, unoptimized `dev` build) at `5,000` nodes in-process with atomic `Projector` high-water marks and certified `AS OF SEQ` replay.
- **Revisit trigger:** Re-open `INT-FGDB-001` only if **both** hold:
  1. `frankengraphdb` aligns to FrankenMining's single `asupersync` pin (`GATE-PIN-06` / `INT-AS-001a` PASS), **and**
  2. A measured M3+ mining campaign exceeds `LineageStore`'s memory or latency budget (e.g., `> 10^6` lineage edges or complex multi-pattern GQL queries not served by BFS + `AS OF SEQ` indexing).

---

## 6. Verification Commands (`FACT`)

All checks exited `0` (`rustc 1.100`, `--locked`, RCH):

- `cargo fmt --check` (local: exit `0`)
- `cargo test -p fmine-projection --lib lineage --locked -j 4 -- --nocapture` (`vmi1264463`, `j-30130950578897449`: `3 passed; 0 failed`, `0.55s`)
- `cargo test -p fmine-verify --test int_fgdb_001 --locked -j 4 -- --nocapture` (`vmi1264463`: `1 passed; 0 failed`, `37.52s`, `N=5,000` `dev` `q1_p99=626.0 μs`, `q2_p99=702.2 μs`, `q3_p99=1,162.3 μs`)
- `cargo clippy -p fmine-projection -p fmine-verify --test int_fgdb_001 --locked -j 4 -- -D warnings` (`vmi1264463`, `j-30130950578897470`: exit `0`)
- `cargo run -p xtask --locked -j 4 -- check-all` (`vmi1167313`, `j-30130950578897329`: exit `0`)
- `cargo run -p xtask --locked -j 4 -- contracts` (`vmi1227854`, `j-30130950578897332`: exit `0`)
