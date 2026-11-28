# GATE-STORE-01: ledger → fsqlite projection rebuild of 10⁵ holes / 10⁷ intervals in ≤ 15 min (BD-098)

Verdict: PASS (measured locally at `11c5ca27` on 2026-11-28, two runs: 695.6 s and 573.3 s against 900 s, on the
host below; the reference site node is not yet named (OPEN-B4-10); self-verified only, no CI run). The claim is
Performance (plan §33.1): a rebuild of the stated size within the budget on a named host. The checks a run must
pass first are listed under "What a run checks"; they are not a separate claim.

- **Bead:** BD-098 (`bd-098`, WP-07) (plan §26.12, Bedrock gates)
- **Threshold (plan §26.12, TARGET):** ledger → fsqlite projection rebuild of 10⁵ holes / 10⁷ intervals in
  ≤ 15 min on the reference site node; as-known-at and bbox answers from one anchor.
- **Kill:** KILL-4 (owned ledger persistence) fires if this gate fails. It does not fire.
- **Code:** the rebuild is `crates/fmine-verify/tests/drill_rebuild/mod.rs` (`Gate::Store`), shared with
  GATE-CORE-01; the test is `gate_store_01::test_gate_store_01_full_rebuild` (ignored by default; run in release).
  The store is `crates/fmine-projection/src/drill/sharded.rs` over `src/drill.rs`, the ledger
  `crates/fmine-ledger/src/segment.rs`.
- **Command:** `FMINE_GATE_STORE_SHARDS=12 cargo test --release -p fmine-verify --test gate_store_01 -- --ignored
  --nocapture`, run as the built test binary (SHA-256 prefix `203bcbc2449357b8`). Every file on the drill path is
  `11c5ca27`'s; the tree also held another session's uncommitted `fmine-gen` module (`company_walls`), which this
  path does not call.

## The run

The campaign is `fmine-gen`'s drillhole generator (BD-131, `DrillholeCampaignConfig::benchmark_10e5_10e7`), seed
root `0x00C04E01`: 10⁵ vertical holes of 100 m on a 25 m grid. Each metre of core becomes a logged interval, a
half-core sample of it and the sample's fire-assay gold result; each hole adds its collar, one gyro station, a
dispatch of its samples and the lab certificate its results cite. That is 1,000 batches of 100 holes and
30.4 × 10⁶ records. A last batch re-assays every thousandth hole from hole 7: its 10,000 measured results are
superseded at 1.25 times the value.

1. **The ledger (not timed).** The 1,001 batches are chained and written to 32 sealed `FMT-SEG-1` segments of at
   most 192 MiB (5,961,070,492 bytes), each continuing the chain and MMR of the one before.
2. **The rebuild (timed),** from opening the first segment to the head with its R-tree current:
   - a reader thread opens each segment (`SegmentReader::open` checks each batch frame, the hash chain and the
     footer's MMR peaks), checks that it is sealed and continues the one before, and hands its batches on;
   - `Projection::feed` applies them to a `ShardedDrillStore` of 12 fsqlite stores with deferred indexes. Each hole
     is desurveyed (minimum curvature, `fmine_drill::desurvey`) and its intervals boxed as its batch is applied;
   - with the 1,000 campaign batches applied, the R-tree is loaded on every shard and the anchor's answer is read
     (below);
   - the re-assay batch is applied with the indexes kept current.
3. **The head checks (not timed).**

## Measured

Host: Apple M5 Ultra, 36 cores (12 performance, 24 efficiency), 256 GiB, macOS 27.0.1, rustc 1.100.0-nightly
(2026-08-30), release build; store and ledger on an external SANDISK SSD (APFS, PCI-Express). rch ran the build
locally. Other work on the machine held the one-minute load average between 228 and 949 during the runs; a
sample of the harness's CPU during run 1's feed read 194%, where its 12 shard writers could use twelve cores. The
times include that contention.

| | Run 1 | Run 2 |
|---|---|---|
| Ledger written (not timed) | 280.5 s | 187.1 s |
| Feed: 10⁷ intervals, 1,001 batches (time in `feed`) | 592.9 s (16,867 intervals/s) | 506.1 s (19,758 intervals/s) |
| R-tree load at the anchor, 12 shards | 43.6 s | 19.6 s |
| Anchor answer: records and boxes, 150 holes | 9.46 s | 6.63 s |
| **Rebuild** | **695.6 s** | **573.3 s** |
| Resident memory after the R-tree load | 11.7 GiB | 17.2 GiB |
| Head checks, 150 holes and the whole-campaign box (not timed) | 249.4 s | 237.2 s |
| Load average before / after | 228.5 / 949.3 | 297.0 / 284.1 |

The rebuild is longer than the sum of its phases because the reader thread, which verifies and decodes the
segments, also waited for CPU. After run 1 the shard stores held 15 GiB on disk. At 10⁴ holes (10⁶ intervals, 12
shards, load average near 290) the rebuild took 42.9 s; there each shard held under 10⁵ intervals, so the text
index loaded as well.

The JSON lines of both runs (progress lines left out, long lines wrapped):

```
run 1
{"phase":"ledger","batches":1001,"records":30410000,"reassayed_results":10000,"segments":32,"bytes":5961070492,
 "seconds":280.5}
{"phase":"indexes","seconds":43.6,"boxes":"Current","texts":"Withheld(\"the store holds 833431 intervals, past
 the 100000 its text index is kept for in fsqlite 0.5.1; text search over a full campaign is INT-FSEARCH-001's\")",
 "rss_mib":12017}
{"phase":"feed","shards":12,"holes":100000,"intervals":10000000,"batches":1001,"seconds":592.9,
 "intervals_per_second":16867,"as_known_at_holes":150,"as_known_at_seconds":9.46,"rss_mib":12395}
{"phase":"rebuild","seconds":695.6,"budget_seconds":900}
{"phase":"head","checked_holes":150,"seconds":249.4}

run 2
{"phase":"ledger","batches":1001,"records":30410000,"reassayed_results":10000,"segments":32,"bytes":5961070492,
 "seconds":187.1}
{"phase":"indexes","seconds":19.6,"boxes":"Current","texts":"Withheld(\"the store holds 833431 intervals, past
 the 100000 its text index is kept for in fsqlite 0.5.1; text search over a full campaign is INT-FSEARCH-001's\")",
 "rss_mib":17584}
{"phase":"feed","shards":12,"holes":100000,"intervals":10000000,"batches":1001,"seconds":506.1,
 "intervals_per_second":19758,"as_known_at_holes":150,"as_known_at_seconds":6.63,"rss_mib":18201}
{"phase":"rebuild","seconds":573.3,"budget_seconds":900}
{"phase":"head","checked_holes":150,"seconds":237.2}
```

## What a run checks

A run fails, and records no rebuild time, unless all of these hold.

- **As known at one anchor, records and boxes together.** With the 1,000 campaign batches applied and the R-tree
  loaded, one `Projection::answer` reads, stamped with the projection's marks:
  - for 150 holes (every 2,000th and the 100 re-assayed), the records the store returns and the composites made
    from them, which must equal the generator's before the re-assay;
  - for the same holes, a column 1 m either side of the collar, which must return exactly the hole's 100
    intervals, and a point query where the generator places the midpoint of its first, middle and last interval,
    which must return exactly that interval.

  The stamp must be the ledger's anchor at that point: 1,000 batches applied, the digest of the last campaign
  batch as head. A box query on a stale R-tree refuses (`IndexStale`), so the anchor's box answers come from the
  loaded index or the run fails; a mutant that skips the load fails the small run with that refusal.
- **The head.** The projection ends with 1,001 batches applied and the last batch's digest as head, its R-tree
  current (a mutant that keeps the indexes deferred through the re-assay fails the small run here). At the head:
  - the same holes equal the generator's after the re-assay;
  - each measured result of a re-assayed hole has two versions, the second written by the re-assay batch with
    its reason, and every other checked result one;
  - no collared hole is unlocated and the column and midpoint queries return what they did at the anchor;
  - the store lists 10⁵ holes, and a box around the whole campaign returns all 10⁷ intervals, each once.

`gate_store_01::test_a_small_campaign_answers_records_and_boxes_from_the_anchor` runs the same pipeline at 24
holes of 40 m over several segments and 3 shards, checking every hole, on every test run.
`gate_core_01::test_a_hole_generated_alone_is_the_hole_of_its_batch` shows that one hole regenerated alone, the
known answer the checks use, is the hole the ledger holds.

## Limits

- **Not the reference site node.** The plan sets this budget on the reference site node, whose hardware is open
  (OPEN-B4-10), so the threshold stays a TARGET for it. This record measures a 36-core, 256 GiB workstation under
  load from other work; a node with fewer cores or less memory is not measured. The store's resident memory after
  the R-tree load was 11.7 GiB and 17.2 GiB in the two runs.
- **Text search is not part of the pass.** Each shard holds about 8.3 × 10⁵ intervals, past the 10⁵ its FTS5
  index is kept for in fsqlite 0.5.1, so the text index is withheld and `text` refuses (`FMINE-REF-502`,
  INT-FSQL-001). Text search at campaign scale is INT-FSEARCH-001's.
- **The as-known-at answer is read while the rebuild stands at the anchor.** The projection holds one state. An
  answer at an earlier anchor after the head has moved is a replay to that anchor
  (`drill::tests::test_replaying_a_prefix_gives_the_projection_as_of_it`), which this run does not time.
- **Records are checked in full for 150 holes,** and for all 10⁵ by the hole count and the whole-campaign box.
- **The generator's holes are vertical** with one survey station, so desurvey here is a straight line. Curved
  traces are covered by PO-CORE-1's tests (`crates/fmine-drill/tests/desurvey.rs`) and
  `drill::boxes::tests::test_every_point_of_a_curved_trace_lies_in_its_box`.
- **One host, no CI run.**
