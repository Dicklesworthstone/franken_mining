# INT-FSEARCH-001: `frankensearch` Closure Audit & Wall-Scoped `fsqlite` FTS5 Fallback Record (`BD-262`)

Verdict: **FALLBACK TAKEN FOR M1–M2** (drop to physically wall-isolated `fsqlite =0.5.1` FTS5 indexes in `fmine-projection::search::WallSearchStore`; do not link `frankensearch` until `FD-FSEARCH-00` pin alignment and criterion-9 thread/rayon audit complete)

- **Bead:** `BD-262` (`bd-262`, WP-06 Surfaces and projections)
- **Date:** 2026-11-29
- **Foundation Row:** `FD-FSEARCH-00` (`franken-stack.lock`, `pin = "=0.7.1"`, `confined_to = ["fmine-projection"]`, `fallback = "Drop to fsqlite FTS5 with wall-scoped indexes."`)
- **Plan specification:** §27.4 (`INT-FSEARCH-001`), §31.1–§31.2 (`PO-SEC-1`, `PO-SEC-2`, `INV-007`), §34.2
- **Tracked `Cargo.lock` SHA-256 (FACT):** `5c9ff3e63e9e93a89c840307b85ea483ce151d47939bfcb7b315b257bb3dbd82`
  - Single `asupersync =0.6.2` package ID in both native closures; absent from `wasm32` (`xtask check-all` PASS).
  - Zero `ort`, `fastembed`, or `tantivy` crates in `Cargo.lock` (`L-5` clean; verified by `int_fsearch_001.rs` and `xtask check-deps`).
- **Claim types:**
  - **Closure & Dependency Audit (FACT):** verified against `franken-stack.lock` (`=0.7.1`), local `frankensearch` HEAD (`173ec419`, `0.8.0`), and workspace `Cargo.lock`.
  - **Known answers & Non-interference (FACT):** physical disk-file isolation, differential `PO-SEC-1` non-interference, product-lattice `FMINE-REF-301`/`-302` refusals, per-wall overflow isolation, disk reopen, and `Projection::rebuild` parity verified in `crates/fmine-verify/tests/int_fsearch_001.rs`.
  - **Performance (FACT, dev profile on named hardware):** measured warm wall-scoped FTS5 latency on RCH worker `vmi1152480` (`x86_64-unknown-linux-gnu`, `dev` profile).

---

## 1. `frankensearch` Admission Audit (`FACT`)

1. **Pinned `=0.7.1` fails `INT-AS-001a` Check A (`SINGLE_ID`):**
   `FD-FSEARCH-00` pins `frankensearch = "=0.7.1"`, which requires `asupersync ^0.5.0`. FrankenMining's `Cargo.lock` pins `asupersync = "=0.6.2"` (`a5d23e8d`, required by `fsqlite =0.5.1`). Linking `0.7.1` introduces a second `asupersync` package ID and immediately fails `xtask check-int-as-001a`.
2. **Local HEAD (`173ec419`, `frankensearch 0.8.0`) feature & criterion-9 findings:**
   - `frankensearch 0.8.0` updates to `asupersync = "0.6.2"` (`/Users/jemanuel/projects/frankensearch/Cargo.toml:72`), which would require an owner-approved `FD-FSEARCH-00` pin move (~25 additional packages in `Cargo.lock`).
   - **Banned-crate feature traps (`L-5`):** In `frankensearch/Cargo.toml:55-58`, `semantic = ["hash", "model2vec", "fastembed"]` and `hybrid = ["semantic", "lexical"]` pull `fastembed = "=7.1.0"` with `ort-download-binaries-rustls-tls` (`ort` + `fastembed` are both banned by `L-5`), and `lexical-tantivy` pulls `tantivy = "=0.26.2"` (also banned by `L-5`). Only `default-features = false, features = ["quill", "hash"]` (or `+ model2vec`) stays clear of `L-5`.
   - **Detached thread pools / `std::thread::spawn` (`INT-AS-001` criterion 9):** Even under `quill + hash/model2vec`:
     - `crates/frankensearch-embed/src/hash_embedder.rs:256` calls `texts.par_iter().map(...).collect()` (unconditional `rayon` global thread pool);
     - `crates/frankensearch-embed/src/model2vec_embedder.rs:662` calls `texts.par_iter().map(...).collect()` (`rayon`);
     - `crates/frankensearch-embed/src/bundled_default_models.rs:313` calls `thread::spawn(...)`.
   - Additionally, `frankensearch`'s `IndexBuilder` and `QuillIndex` are async on `asupersync::Cx`, requiring `fmine-runtime` integration.

---

## 2. Shipped Fallback: Physically Wall-Isolated `fsqlite` FTS5 (`WallSearchStore`)

Per plan §27.4 and `bd-262`'s explicit fallback clause (*"Admission record, or fallback to fsqlite FTS5"*), we implemented **`crates/fmine-projection/src/search.rs`** (`WallSearchStore` implementing `fmine_projection::Projector` over `fsqlite =0.5.1` + `fmine_claim::Confidentiality`, zero new external crates):

- **Physical per-wall FTS5 isolation (`§31.1`):**
  Every distinct `Confidentiality` scope (`Public`, `Internal`, `Venture(v)`, `Mnpi(w)`, or any product-lattice join such as `Venture(ngm)+Mnpi(W-fourmile)`) gets its **own physically separate SQLite file** (`wall_<blake3_16>.db`) with its own `wall_fts USING fts5(body)` virtual table. No FTS5 table ever mixes tokens from two confidentiality walls.
- **Zero BM25/IDF and existence side channels (`PO-SEC-1`):**
  `search(&clearance, query)` iterates **strictly** over walls satisfying `wall.scope.leq(clearance)`. Unauthorized walls are never opened, queried, or inspected for overflow/failure status.
- **Explicit cross-wall refusal (`PO-SEC-1` / `§31.1–§31.2`):**
  `search_in_scope(&clearance, &target_scope, query)` evaluates `target_scope.refusal_over(clearance)` before touching SQLite, refusing unauthorized MNPI/internal scopes with `FMINE-REF-301` (`MnpiWall301`) and unauthorized venture scopes with `FMINE-REF-302` (`VentureWall302`).
- **Per-wall safe `fsqlite` FTS5 ceiling (`INT-FSQL-001`):**
  Each wall enforces `TEXT_INDEX_MAX_ROWS = 100_000` (configurable via `with_max_rows_per_wall`). If one wall exceeds its cap or hits an FTS5 write error, **only** that wall enters `WallIndexState::Withheld` / `Failed` (`FMINE-REF-502` citing `INT-FSEARCH-001`); other walls—especially lower-clearance walls—observe zero side effects and continue serving.
- **Supersession, reclassification, tombstones, and compaction:**
  Append-only `tid` pointers in `meta.db` (`search_doc`) ensure superseded, reclassified (e.g., `Venture(ngm) -> Venture(ngm)+Mnpi(W-fourmile)`), or tombstoned documents immediately stop answering in the old wall; `rebuild_wall_index(&scope)` drops and recreates that wall's isolated FTS5 table to reclaim dead rows.

---

## 3. Verification & Measured Results (`FACT`)

Verified across `search::tests::test_wall_scoped_search_non_interference_reclassification_and_overflow_isolation` and `crates/fmine-verify/tests/int_fsearch_001.rs` (`test_int_fsearch_001_physical_wall_isolation_non_interference_and_closure_hygiene`):

- **Physical raw-byte isolation:** Inspecting raw bytes of `wall_<Public>.db` on disk after ingesting 335 venture/MNPI/composite documents confirmed **0 occurrences** of `CANARY_NGM_SECRET`, `CANARY_PV_SECRET`, `CANARY_FOURMILE_MNPI`, or `CANARY_COMBO_SECRET`.
- **Differential `PO-SEC-1` non-interference:** Querying `Public` for `"refractory"` before vs. after ingesting 335 cross-wall documents (and overflowing `Mnpi(W-fourmile)` past its cap) produced bit-identical `WallSearchReport` (`hits`, `walls_queried = {"Public"}`, BLAKE3 digest `5006d5fcb6d2d0bcbd61d687ce7954eee25b7e722dc0e52c3963739b2cd5f5ef`).
- **Disk reopen & certified `Projection::rebuild` parity:** Reopening `WallSearchStore::open(&store_dir, reg)` and rebuilding into a fresh store via `Projection::rebuild` matched `Venture(ngm)` digest `54ae66573b19ca6aee744f3dae69cd3f908e920da4090a4c5ee74efc9fdd960f` bit-for-bit; raising the cap and calling `rebuild_wall_index(&fourmile_scope)` recovered all `160` embargoed docs.
- **Malformed payload negative control:** Corrupt `SRCD` frame rolled back cleanly (`FMINE-REF-506`) without moving `projection_mark`.
- **Warm query latency (`vmi1152480`, `dev` unoptimized profile, 50 warm iterations over 385 docs / 5 walls, 335 cleared hits across 4 walls):** `p50 = 21.1 ms`, `p99 = 27.7 ms`.

### Verification Commands (all exit `0`, RCH `x86_64-unknown-linux-gnu`)

| Command | Worker / Job | Result |
|---|---|---|
| `cargo fmt --check` | local | **PASS** |
| `cargo test -p fmine-projection --lib search --locked -j 4 -- --nocapture` | `vmi1264463` (`j-30130950578897489`) | **PASS** (`1 passed; 0 failed`, `0.15s`) |
| `cargo test -p fmine-verify --test int_fsearch_001 --locked -j 4 -- --nocapture` | `vmi1152480` (`j-30130950578897493`) | **PASS** (`1 passed; 0 failed`, `4.91s`) |
| `cargo clippy -p fmine-projection -p fmine-verify --test int_fsearch_001 --locked -j 4 -- -D warnings` | `vmi1167313` (`j-30130950578897530`) | **PASS** |
| `cargo run -p xtask --locked -j 4 -- check-all` | `vmi1293453` (`j-30130950578897559`) | **PASS** |
| `cargo run -p xtask --locked -j 4 -- contracts` | `vmi1167313` (`j-30130950578897563`) | **PASS** |

---

## 4. Validity Boundary & Revisit Trigger (`DESIGN`)

- **Valid domain of the `fsqlite` FTS5 fallback:** Wall-scoped document search where each confidentiality wall holds `<= 10^5` active documents (`INT-FSQL-001` measured safe bound). Past `10^5` active documents in a single wall, that wall fails closed (`Withheld`, `FMINE-REF-502`).
- **Revisit trigger for admitting `frankensearch` (`quill + hash/model2vec`):**
  1. Owner approves moving `FD-FSEARCH-00` from `=0.7.1` to `>=0.8.0` (aligned to workspace `asupersync =0.6.2`);
  2. `rayon` / `std::thread::spawn` paths in `frankensearch-embed` / `quill` pass an `INT-AS-001` criterion-9 audit (or a single-threaded/Cx-scoped embed path lands upstream);
  3. A real or campaign-scale corpus exceeds `10^5` documents within a single wall (e.g., `10^7`-interval logging search noted in `INT-FSQL-001.md`).
