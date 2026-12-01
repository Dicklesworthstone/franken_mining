# CONTRACT.md — `fmine-projection`

## 1. Purpose
The projector framework (`BD-120`, plan §26.1) and its first production projector, the fsqlite drillhole projection (`BD-121`, plan §27.4). fsqlite, fgdb and frankensearch views are derived from the ledger: rebuildable, high-water-marked and never consulted as truth. A projector's store records each cell's high-water mark with the batch that moved it. A projection applies each cell's committed batches once, in order, and tells where it stands against the log. `drill::DrillStore` holds each drill record's current version, each logging interval's 3-D box in an R-tree and its logging text in FTS5. `drill::sharded::ShardedDrillStore` splits that projection over `n` such stores, each written by its own thread, and answers as one store does (`BD-173`, GATE-CORE-01).

- **Crate:** `fmine-projection`
- **Layer:** V
- **Subsystem:** Bedrock
- **LOC budget:** 20,000 planned / 23,000 ceiling
- **Allowed Module Families:** `["drill", "historical_read", "lineage", "mark", "projection", "search"]`

## 2. Inputs
- Committed `fmine_ledger::batch::DeltaBatch`es, from `L0Ledger::batches` or from a segment (`SegmentReader::open(..).batches`).
- A `projection::Projector`: the store being projected into.
- For `drill`: the `drill/<kind>/<id>` records `fmine-drill::store` writes (`Put` and `Supersede` ops; other keys are skipped), and a store path or an in-memory store.
- Dependencies: `fmine-claim`, `fmine-core`, `fmine-drill`, `fmine-evidence` and `fmine-ledger` (`V -> K1`, `V -> S0`, `V -> S1`). One external crate on native targets only: `fsqlite =0.5.1` (FD-FSQL-00), default features off, features `native`, `fts5` and `rtree`, through `fsqlite::blocking::Connection` alone (INT-FSQL-001 criterion 10). It brings asupersync `=0.6.2` (FD-AS-00), patched to the revision `franken-stack.lock` pins. wasm32 builds have no `drill`, `lineage` or `search` modules.

## 3. Outputs
- `mark::HighWaterMark` per cell (batches applied and the last one's digest) and `mark::Anchor`, the vector of them (FMT-ANCHOR-1's `(cell, seq, digest)` marks, plan §6.3).
- `mark::Stamped<T>`: an answer with the anchor it was read at.
- `mark::Status` of a cell against the ledger or a segment's digests: `Current`, `Behind { by }` or `Diverged`.
- A freshness-required read through `Projection::answer_current` compares persisted marks with the
  open projection's anchor and every cell of the authority ledger before invoking the read.
- `Projection::catch_up_with` checks the existing cell mark against the authority prefix and the store
  before selecting a suffix, including when the cell has no pending batches.
- A replacement through `Projection::rebuild` replays every cell into an empty projector and checks its anchor.
  The native `Projection::rebuild_drill_in` creates a new directory with its own `drill.db` and sidecars.
  An unsuccessful replay may leave staging data for inspection.
- `drill::DrillStore` answers: `bbox(crs, box)` (the intervals whose box meets a query box), `text(fts5_query)`, `record(cell, key)` (current version, version count and the batch that wrote it), `hole_records(cell, hole)` (the hole's collar, surveys and intervals, the samples whose first interval is one of them and the results of those samples), `hole_records_public(cell, hole, as_of_ns)` (fail-closed `PO-CORE-5` public projection joining each result against its sibling `ResultEmbargo`), `holes()` (the collared holes), `intervals()`, `unlocated_holes()` (collared holes with no trace, and why), `index_garbage()`, and `index_states()`: each index current, stale, failed with the engine's message, or (text) withheld past its row limit.
- `drill::sharded::ShardedDrillStore` lives for one call, `with_shards_at(dir, n, body)` or `with_shards_in_memory(n, body)`, which runs `body` with the store and joins the shards' threads before it returns (no detached worker, INT-AS-001 criterion 9). It answers the same questions as `DrillStore`, merged over its shards: a record from its key's shard, `holes()` and `unlocated_holes()` from shard 0, the rest gathered from every shard and sorted as `DrillStore` sorts them. `index_states()` gives the worst state over the shards and `index_garbage()` their sum.
- `drill::boxes::interval_box`: the axis-aligned box covering a desurveyed trace between two depths.

## 4. Invariants
- **Mark and state move together:** `Projector::apply` stores the batch's effect and the new mark both or neither; `Projection::open` starts from the marks the store holds (`high_water_marks::test_a_restarted_projection_resumes_from_its_stores_marks`).
- **In order, once:** batch `n` of a cell is applied only when `n` batches are applied and its `prev_hash` is the mark's head. Earlier batches are skipped, and the last applied one must match the mark's digest. Gaps and forks are refused, and the mark does not move (`high_water_marks::test_replays_are_skipped_and_gaps_and_forks_move_no_mark`).
- **The mark is the ledger's chain:** after batch `n` the mark's head is that batch's digest, the `prev_hash` of batch `n + 1` (`high_water_marks::test_marks_follow_the_ledger_batch_by_batch_across_cells`).
- **Checked marks:** after an apply the store must hold the new mark. After a failed apply the in-memory marks are reread from the store (`high_water_marks::test_a_failed_or_unrecorded_apply_moves_no_mark`).
- **Status:** a mark past the log, or with a head that is not the log's digest at that point, is `Diverged`; a prefix is `Behind`; the log's head is `Current` (`high_water_marks::test_status_reports_behind_current_and_diverged`).
- **Either rung:** a projection fed from a segment on disk reaches the same state and marks as one fed from L0 (`high_water_marks::test_a_segment_on_disk_projects_like_the_l0_ledger`).
- **Drill store equals its reference:** seeded campaigns move collars and surveys, relog intervals on their
  original holes and make holes undesurveyable and desurveyable again. After each batch the store and a
  from-scratch recomputation agree on records, interval rows, bit-identical boxes, unlocated holes and each
  hole's records (`drill::tests::test_the_store_matches_the_reference_after_every_batch`).
- **A hole's records follow their parents:** an interval keeps its hole through a relog. A sample relinked to the
  interval of another hole takes its results there. After each batch `hole_records` equals the definition computed
  from the current records for every hole and one never recorded
  (`drill::tests::test_a_holes_records_follow_their_intervals_and_samples`).
- **Exact bbox answers:** `bbox` returns exactly the intervals whose `f64` box meets the query box in the query's CRS: no phantom from the `f32` R-tree, a superseded box or an unlocated hole, and none missing; faces that touch count (same test, against brute force).
- **Boxes cover the trace:** every point of the minimum-curvature trace between two depths lies in `interval_box` (`drill::boxes::tests::test_every_point_of_a_curved_trace_lies_in_its_box`).
- **Batch or nothing:** a process killed at any write of an apply leaves the store at the batch before, or at the batch once `COMMIT` returned, with the mark saying which; one killed in `rebuild_indexes` leaves each index current and right, or stale and refusing (`drill::tests::test_a_crash_at_any_write_leaves_a_batch_wholly_applied_or_absent`, `drill::tests::test_a_crash_in_an_index_rebuild_leaves_them_current_or_refusing`). A commit does not wait for the disk (`PRAGMA synchronous = NORMAL`, read back in `drill::tests::test_a_store_on_disk_resumes_after_reopen`): a power loss or OS crash can drop the last committed batches, never part of one, and the store reopens at an earlier mark that catch-up continues from.
- **One index failing leaves the other serving:** a text write the engine fails marks the text index failed with its message and the batch is applied without it; a text load that fails in `rebuild_indexes` leaves the text index failed and the R-tree current. Ingest and `bbox` go on, `text` refuses, and a later rebuild loads the text index (`drill::tests::test_a_text_index_the_engine_cannot_write_fails_alone`, which meets fsqlite's limit in the engine itself).
- **The text index has a row limit:** a store holding more than `TEXT_INDEX_MAX_ROWS` (10⁵) intervals, or the limit `limit_text_index` sets, withholds its text index. Fed batch by batch, the index turns withheld at the batch that passes the limit; a rebuild past it loads no text. Withheld, it takes no writes and gains no garbage, `text` refuses and names `INT-FSEARCH-001`, and `bbox` and every other answer go on; a raised limit and a rebuild load it (`drill::tests::test_a_text_index_past_its_limit_is_withheld_and_the_rest_goes_on`). A rebuild loads the text index in statements of 10,000 rows.
- **Rebuild equals incremental:** a store fed with deferred indexes and rebuilt holds what a store fed batch by batch holds, and keeps up after (`drill::tests::test_a_deferred_rebuild_equals_the_incremental_store`).
- **Sharded routing is by key alone:** collars and surveys go to every shard, so each shard locates the intervals it holds; every other drill key goes to the shard an FNV-1a hash of the key names; other keys go nowhere. A record never moves between shards, so its version count is one store's (`drill::sharded::tests::test_routing_sends_collars_and_surveys_everywhere_and_the_rest_to_one_shard`).
- **A sharded store equals its reference:** after every batch of the seeded campaigns, a store of one shard and one of three hold the records, interval rows, unlocated holes, holes and hole records the reference gives, answer `bbox` as brute force and `text` as a token scan do, and every shard holds the store's marks; each of the three shards holds intervals. The lab campaign of samples, results and moves gives the same hole records through either store (`drill::tests::test_a_sharded_store_matches_the_reference_after_every_batch`, `drill::tests::test_a_holes_records_follow_their_intervals_and_samples`). Deferred on every shard and rebuilt in parallel, the indexes answer as the reference does and keep up after (`drill::tests::test_a_sharded_store_rebuilt_after_deferring_matches_the_reference`).
- **A sharded batch commits on every shard or on none:** each shard writes its share and the mark in a transaction left open (`DrillStore::prepare`), and all commit only when all have written (`DrillStore::finish`); a shard that refuses rolls every one back, and every shard keeps its mark (`drill::tests::test_a_batch_one_shard_refuses_moves_no_shard`, `drill::tests::test_a_prepared_batch_commits_or_rolls_back_whole`).
- **Shards apart refuse to answer:** a stop between the commits leaves some shards a batch ahead. The store's mark is the lowest of its shards', every answer refuses until all hold the batch, and catch-up applies it to the shards that lack it while those that hold it skip it, also after a reopen (`drill::tests::test_a_stop_between_shard_commits_is_finished_by_catch_up`).
- **A shard opens only as itself:** shard `i` of `n` records `"i/n"`; opened as a shard of another count or as a whole store it is refused, a whole store does not open as a shard, and a refused open creates no shard (`drill::tests::test_a_shard_is_opened_only_as_itself`).

## 5. Refusals
- `ProjectionError::Gap` → `FMINE-REF-502` (a batch past the next one).
- `ProjectionError::ChainBreak` and `ProjectionError::MarkNotRecorded` → `FMINE-REF-505` (a fork or a diverged projection; a store that did not keep its mark).
- `ProjectionError::Store` → `FMINE-REF-506` (the projector's store failed).
- `ProjectionError::Behind` → `FMINE-REF-502` for a freshness-required read, and
  `ProjectionError::Diverged` → `FMINE-REF-505` for a non-prefix mark. Equal-height shard forks
  refuse store reads and mark aggregation (`DrillStoreError::ShardFork`, `FMINE-REF-505`).
- `ProjectionError::Ledger` and `ProjectionError::Source` keep the ledger's codes.
- `drill::DrillStoreError::IndexStale { index, reason }` → `FMINE-REF-502`: that index was deferred or its rebuild stopped, or (text) the engine failed to write it or the store is past the text limit; its queries refuse, with the engine's message or the limit when there is one. `drill::DrillStoreError::ShardsApart { cell_id, behind, ahead }` → `FMINE-REF-502`: a sharded store's shards hold different numbers of the cell's batches, so its answers refuse until catch-up. `Sql`, `Record` (a drill key whose payload is another record, or no drill kind), `Schema` (another schema's store), `Shard` (a shard opened as another shard or as a whole store, or the reverse) and `Range` → `FMINE-REF-506`. Through `Projection::feed` a drill error is `ProjectionError::Store`.

## 6. Determinism class
`BitwisePortable` (plan §29.2): sequence numbers, digests and ordered maps only. A projector's own store states its own class. `drill`: `BitwisePortable` answers. Boxes use IEEE-754 arithmetic over `fmine_drill::desurvey` points; row, box and text ids follow the batches. The `f32` R-tree only proposes candidates. The store file's bytes are fsqlite's and not claimed.

## 7. Evidence class of outputs
Derived views; never evidence or authority (plan §26.1). An answer's anchor names the ledger state it reflects.

## 8. Validity domain
- One authority log per cell, as `fmine-ledger` commits it. Quarantined lower-epoch batches are not projected.
- Batches before the last applied one are skipped without a digest check. `status` compares the whole chain through the mark's head digest.
- Freshness checks use a caller-owned projection and an immutable authority snapshot. They check applied
  positions and digests. Individual index reads retain their own availability and integrity checks.

## 9. Oracles
- The ledger's own head hashes and `prev_hash_at`, and a segment's verified batch digests.
- An in-memory key-index projector in the tests, with switches for a failing store and for one that drops marks.
- `drill`: a from-scratch reference built from the campaign's current records with `fmine_drill::desurvey` and `interval_box`; brute-force box intersection; a token scan for FTS5 words, phrases and prefixes; trace points sampled every 5 mm for the box bound. Seven planted mutants are caught (a moved survey's old hole not recomputed, no stale-row removal, no exact refinement, no transaction, index hits looked up by row id).

## 10. Known gaps
- fgdb `INT-FGDB-001` (`BD-126`) took `KILL-2` (`docs/delivery/INT-FGDB-001.md`): `lineage::LineageStore` serves the three named evidence-lineage queries on `fsqlite =0.5.1` + in-memory adjacency index; frankensearch `INT-FSEARCH-001` (`BD-262`) took the wall-scoped `fsqlite` FTS5 fallback (`docs/delivery/INT-FSEARCH-001.md`: `search::WallSearchStore`, one physically isolated FTS5 DB per `Confidentiality` scope, up to `10^5` rows per wall).
- `drill` text search does not scale in fsqlite 0.5.1. An FTS5 `MATCH` or insert costs time in proportion to the index (100 hits: 59 ms at 10⁵ rows, 0.67 s at 10⁶; 10⁴ hits: 25 s at 10⁶). FTS5 also fails some segment writes ("pending hash produced no encodable segment leaves") when the text holds few distinct words repeated many times: intervals sharing four logging words fail between 10⁵ and 2.5 × 10⁵ rows. Text with a wider vocabulary loads further (5 × 10⁵ rows sharing two words loaded); where a real campaign meets the limit is not known. Undoing a failed FTS5 statement removes its documents one at a time: a single-statement text load of the 10⁷-interval scale campaign was still undoing itself 19 minutes into the index load, when the run was stopped. Hence the row limit, at the 10⁵ rows where the index was measured to load and answer. Text search over a full campaign is frankensearch's (`INT-FSEARCH-001`); `text` serves stores up to the limit.
- `drill` index rows are append-only. A changed box or text leaves its old row as garbage (`index_garbage`) until `rebuild_indexes`, because deleting rows from fsqlite 0.5.1's R-tree or FTS5 costs a pass over the whole index. Each statement that writes the R-tree copies it, so a batch writes it in few statements.
- `drill` projects collars, surveys and intervals into tables; samples and assay results are reached through `hole_records`, and dispatches, certificates and QA/QC records only by key (`record`). None has a table of its own yet.
- `ShardedDrillStore` applies the text row limit to each shard's own FTS5 index, so `n` shards keep text for up to `n` times as many intervals as one store. Its stop between commits is tested in process (a test switch commits the batch on one shard and rolls back the rest), not by killing the process as the single-store crash tests do.
- Multi-segment logs: a projection catches up from one segment's batches at a time.

## 11. Public API
- `mark::{HighWaterMark, Anchor, Stamped, Status}`
- `projection::{Projector, Fed, ProjectionError, Projection}`
- `drill::{DrillStore, DrillStoreError, HoleRecords, Index, IndexState, IndexStates, IntervalRef, IntervalRow, StoredRecord, UnlocatedHole, IndexGarbage, SCHEMA, RTREE_ROWS_PER_STATEMENT, TEXT_INDEX_MAX_ROWS}` (native only)
- `drill::sharded::ShardedDrillStore` (native only)
- **Public API (additions):** `lineage::{LineageStore, LineageStoreError, LineageNodeSpec, LineageNodeKind, LineageStatus, AvailabilityCutReport, AvailabilityViolation, BlastRadiusReport, HistoricalLineageReport, HistoricalNodeView, SCHEMA, KEY_PREFIX, node_key, encode_node, decode_node}` (native only, `BD-126` / `KILL-2` evidence-lineage projector over `fsqlite` tables + in-memory adjacency index); `historical_read::{AdmittedCellPolicy, HistoricalTraceQuery, VerifiedAnchor, HistoricalTraceResponse, HISTORICAL_TRACE_SCHEMA, MAX_HISTORICAL_TRACE_NODES, WALL_DENIED_DETAIL, execute_historical_trace, parse_digest32_hex}` (native only, `bd-sa9g` wall-authorized, anchor-verified read-only historical lineage query barrier); `search::{WallSearchStore, WallSearchError, SearchDocSpec, SearchHit, WallIndexState, WallSearchReport, SCHEMA, KEY_PREFIX, TEXT_INDEX_MAX_ROWS, doc_key, encode_doc, decode_doc}` (native only, `BD-262` / `INT-FSEARCH-001` physically wall-isolated `fsqlite` FTS5 document search projector).
- `drill::boxes::{Box3, interval_box, ROUNDING_M}`

## 12. Proof obligations
- `BD-122` (F5): `test_native_drill_projection_refuses_corruption_and_rebuilds_without_overwriting`,
  `test_current_answer_checks_every_cell_and_the_persisted_marks`, and
  `test_ledger_catch_up_refuses_a_nonprefix_even_without_a_suffix` in `tests/high_water_marks.rs`.
- `BD-120` (HWM tests, `tests/high_water_marks.rs`): `high_water_marks::test_marks_follow_the_ledger_batch_by_batch_across_cells`, `high_water_marks::test_replays_are_skipped_and_gaps_and_forks_move_no_mark`, `high_water_marks::test_status_reports_behind_current_and_diverged`, `high_water_marks::test_a_restarted_projection_resumes_from_its_stores_marks`, `high_water_marks::test_a_failed_or_unrecorded_apply_moves_no_mark`, `high_water_marks::test_a_segment_on_disk_projects_like_the_l0_ledger`.
- `BD-121` (fsqlite drill projection, INT-FSQL-001, `src/drill/tests.rs`, `src/drill/boxes.rs`, `tests/drill_scale.rs`): `drill::tests::test_the_store_matches_the_reference_after_every_batch`, `drill::tests::test_a_deferred_rebuild_equals_the_incremental_store`, `drill::tests::test_rebuilding_the_indexes_drops_their_garbage_and_keeps_every_answer`, `drill::tests::test_a_holes_records_follow_their_intervals_and_samples`, `drill::tests::test_replaying_a_prefix_gives_the_projection_as_of_it`, `drill::tests::test_a_store_on_disk_resumes_after_reopen`, `drill::tests::test_a_crash_at_any_write_leaves_a_batch_wholly_applied_or_absent`, `drill::tests::test_a_crash_in_an_index_rebuild_leaves_them_current_or_refusing`, `drill::tests::test_a_malformed_drill_record_is_refused_and_changes_nothing`, `drill::tests::test_a_store_of_another_schema_is_refused`, `drill::tests::test_a_text_index_the_engine_cannot_write_fails_alone`, `drill::tests::test_a_text_index_past_its_limit_is_withheld_and_the_rest_goes_on`, `drill::boxes::tests::test_every_point_of_a_curved_trace_lies_in_its_box`, `drill_scale::test_bbox_p99_over_ten_million_intervals` (ignored; release; `docs/delivery/INT-FSQL-001.md`).
- `BD-126` (`INT-FGDB-001` / `KILL-2` evidence-lineage projector): `lineage::tests::test_lineage_three_queries_as_of_supersession_and_rollback`, `lineage::tests::test_fresh_eyes_future_seq_duplicate_key_dangling_parent_and_cycle_guards`, `lineage::tests::test_fresh_eyes_hydrate_detects_orphan_edge_and_sql_payload_tampering`, and `fmine-verify::tests/int_fgdb_001::test_int_fgdb_001_three_named_queries_parity_rebuild_and_bench` (`docs/delivery/INT-FGDB-001.md`).
- `bd-sa9g` (pinned read-only historical claim lineage barrier, `src/historical_read.rs`): `fmine-cli::tests/historical_lineage_cli::test_built_fmine_binary_reads_pinned_historical_lineage_and_stays_invariant_after_supersession` and `fmine-verify::tests/bd_sa9g_historical_lineage_client::test_bd_sa9g_historical_lineage_cli_mcp_supersession_walls_and_zero_writes`.
- `BD-262` (`INT-FSEARCH-001` wall-scoped `fsqlite` FTS5 fallback): `search::tests::test_wall_scoped_search_non_interference_reclassification_and_overflow_isolation` and `fmine-verify::tests/int_fsearch_001::test_int_fsearch_001_physical_wall_isolation_non_interference_and_closure_hygiene` (`docs/delivery/INT-FSEARCH-001.md`).
- `BD-173` (the sharded drill projection GATE-CORE-01 ingests through, `src/drill/sharded.rs`, `src/drill/tests.rs`): `drill::sharded::tests::test_routing_sends_collars_and_surveys_everywhere_and_the_rest_to_one_shard`, `drill::tests::test_a_sharded_store_matches_the_reference_after_every_batch`, `drill::tests::test_a_sharded_store_rebuilt_after_deferring_matches_the_reference`, `drill::tests::test_a_batch_one_shard_refuses_moves_no_shard`, `drill::tests::test_a_stop_between_shard_commits_is_finished_by_catch_up`, `drill::tests::test_a_shard_is_opened_only_as_itself`, `drill::tests::test_a_prepared_batch_commits_or_rolls_back_whole`, `drill::tests::test_a_holes_records_follow_their_intervals_and_samples`.
