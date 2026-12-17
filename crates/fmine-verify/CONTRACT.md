# CONTRACT.md — `fmine-verify`

## 1. Purpose
Std-only offline auditor verifier (`BD-140`, `GOAL-024`, plan §33.6). Verifies certificates, CAS object bundles, MMR prefix-consistency proofs, and ledger segments offline without running any FrankenMining service or network stack:
- `FMT-CERT-1` execution certificates (`fmine_core::cert::Certificate`), including optional on-disk re-hashing of every `InputDigest` in the certificate's closure;
- `FMT-PCERT-1` three-gap mine-plan certificates (`fmine_core::plan_cert::PlanCertificate`, BD-253,
  plan §15.2). The optimizer checks its feasibility and bound witnesses when building the frame.
  The offline reader checks the encoded bound and gap arithmetic, declared sampling-set identities,
  calibration rules, all four false authority flags, and optional on-disk `--inputs-dir` hashes;
- `FMT-CAS-1` content-addressed object manifests, fanout-16 Merkle roots, and every chunk hash on disk (`PO-BED-3`);
- `SyncCert` (`FMNE` + `SCER`) RFC 6962 MMR prefix-consistency proofs (`PO-BED-2`);
- `FMT-SEG-1` append-only ledger segment hash chains, per-record CRC32C checksums, and sealed MMR peak footers.

- **Crate:** `fmine-verify`
- **Layer:** T
- **Subsystem:** Testpit
- **LOC budget:** 12,000 planned / 14,000 ceiling
- **Allowed Module Families:** `["checks"]`

## 2. Inputs
- Read-only local files or directories passed on the command line or to the library functions in `checks`:
  - DESIGN (bd-k9sj). `aisc <directory> <trusted-certificate-digest>` reads a single
    internal review of monthly gold AISC. The supplied digest must come from
    the custodian separately. The directory contains `certificate.fmne` (FMT-CERT-1),
    `post-NNNN.fmne` (FMT-POST-1, zero-based contiguous parts), `activity.json`,
    `map.fmne` (ACMP), `profile.fmne` (ASCP) and `sold.oz`. The total limit is 64 MiB.
  - DESIGN (bd-m23m). `cost DEFINITION DIR PIN` supports `aisc@wgc-2018` and `aic@wgc-2018`
    with `sold.oz`, plus `c1.copper@barrick-q2-2026` and `aisc.copper@barrick-q2-2026` with
    `sold.lb`. The subject, profile, Rule, input list and output digest must agree with the
    selected definition and unit. `aisc` selects `aisc@wgc-2018`. Only that definition permits drafts.
    `tcc.gold@barrick-q2-2026` and `aisc.gold@barrick-q2-2026` require an attributable
    subject with `sold.oz`. Their two certificate subjects are distinct from the WGC subjects.
    The attributed subject requires an ASCP v2 interest in (0, 1] in lowest
    terms. Full-project activity and drafts require ASCP v1. Every interest is checked against
    the approved account map's Rule tag. `--expect-cost VALUE` additionally compares the Rule,
    USD cents and whole sold units with `payload.cost_expectation` from an independent monthly
    `fmine metrics cost` worksheet. A match does not reconcile individual line allocations.
  - DESIGN (bd-m23m). `cost DEFINITION --subtotal DIR PIN DIR PIN ...` checks 2–16 separately pinned
    retained activity packets (64 MiB each), with no drafts. The issuer, month, accounting
    basis, definition tag and ownership class must agree. Interests can differ between sites.
    Site, local book, native book, FA certificate and ledger batch identities must be disjoint.
    Sum exact USD cents and sold units in site order before division. All amounts are already
    on the stated basis. Corporate adjustments, eliminations and group completeness are outside
    this subtotal. An incompatible or failed input yields no total.
  - DESIGN (bd-m23m). `cost DEFINITION --close STATEMENT SHA256 DIR PIN DIR PIN ...`
    applies the same 2–16 member, scope and overlap checks. Supply an independently pinned
    controller statement, a regular UTF-8 TSV file up to 64 KiB. The first row is
    `fmine.cost-close.v1 DEFINITION UNIT` with tabs between fields. UNIT is `oz` or `lb` sold.
    All amount fields use canonical base-ten integers. Costs are USD cents on the same basis
    as the retained site amounts. No automatic rescaling of interests occurs.
    - `site NAME BOOK EXPECTATION` once per supplied member. Use the exact local site and
      book identifiers and `payload.cost_expectation` from its independent worksheet.
    - `corporate REF corporate_general_and_administrative CENTS` optionally adds positive
      corporate G&A under gold AISC/AIC or copper AISC. Refuse for TCC, C1 or when any member
      already carries this item as cost, since disjointness cannot be established.
    - `eliminate REF SELLER BUYER ACCOUNT CENTS UNITS` optionally removes a positive cost
      from the buyer and nonnegative internal sales from the seller. Use distinct site names.
      Cumulative removals cannot exceed the buyer's net positive debit-normal cost on that
      account or the seller's sold volume. A service charge may remove zero units.
    - `reported REF CENTS UNITS` exactly once with signed group cost and positive sales.
      Each REF names one distinct controller source, up to 128 ASCII letters, digits or
      `._:/-`. No additional row types, column labels, empty rows or comments are admitted.
    - Residuals are reported minus computed. A discrepancy in either amount returns exit 3,
      the two residuals, named adjustments and member pins with no rate. A statement digest
      mismatch returns exit 8. The controller attests to classification and counterparties
      outside the verifier. This check neither authenticates invoices nor infers missing
      members, JV adjustments or balancing entries.
  - DESIGN (bd-m23m). `cost FROM DIR PIN --bridge TO DIR PIN` replays both packets under
    distinct definitions with one sold unit. It requires identical retained activity, postings,
    sold inputs and sources, revision, scope, interest, native coordinate and account assignments.
    It returns the signed change (TO minus FROM) in cents and exact USD per sold unit with
    each change in treatment. The changes must sum to the numerator difference. No draft,
    operational improvement or savings inference is admissible.
  - DESIGN (bd-ucir). The calendar draft subject uses `draft.json` in place of
    `activity.json`. Its FA period `FYyyyy-Pmm` maps to calendar `yyyy-mm`. The
    `unposted_usd_dry_run` label and `draft_leg` indices distinguish its evidence.
    Optional `--compare <regenerated-directory>` replays the trusted reference first,
    then compares the referenced files in name order and finally the certificate,
    including the revision. A second directory has its own 64 MiB limit. Unreferenced
    files in either directory are outside the comparison. A difference reports the
    first path and both file hashes when available. Equality grants no posting authority.
  - `cert <file> [--inputs-dir <dir>]`: an `FMT-CERT-1` binary frame and optional directory containing the certificate's input closure;
  - `cas <cas-dir> <root-sha256-hex>`: a local `FMT-CAS-1` store directory and expected 64-hex-character Merkle root;
  - `synccert <file>`: an `FMNE` + `SCER` `SyncCert` frame;
  - `segment <file>`: an `FMT-SEG-1` ledger segment file.
- Dependencies: `fmine-core`, `fmine-evidence`, `fmine-ledger`, `fmine-object`, `fmine-sync` (strictly downward `T → S1/S0`, std-only, zero external crates).

## 3. Outputs
- Library (`checks`): typed verification receipts (`Certificate`, `CasManifest`, `SyncCert`, `SegmentVerification`) or `VerifyError`.
- Binary (`fmine-verify`): deterministic single-line JSON verdict on stdout and exit code:
  - `0` on full cryptographic verification;
  - `8` (`FMINE-REF-505`) on ANY tamper, CRC32C failure, digest mismatch, Merkle root mismatch, missing published chunk, torn tail, or MMR proof failure;
  - `5` (`FMINE-REF-506`) on missing or unreadable top-level input file/directory;
  - `3` (`FMINE-REF-105`) on incompatible review inputs, duplicate populations or an unrepresentable subtotal.
  - `2` on CLI usage error.
- Emits no `Claim`s and mutates no files. Monthly cost output includes internal account and
  movement details. Protect it as carefully as the input directory.

## 4. Invariants
- Any single-bit flip in a verified `FMT-CERT-1` certificate, referenced input file, `FMT-CAS-1` manifest or chunk, `SyncCert` proof, or `FMT-SEG-1` segment causes a refusal with exit code `8` (`FMINE-REF-505`).
- Read-only: `fmine-verify` never writes, creates, repairs, or deletes any file in the verified target.
- Path traversal guard: `--inputs-dir` verification refuses any `InputDigest.locator` containing `..` or absolute path components.
- Tests (`tests/tamper_exit_8.rs`):
  - `test_fmine_verify_cert_roundtrip_and_tamper_exits_8`;
  - `test_fmine_verify_cas_root_and_chunk_tamper_exits_8`;
  - `test_fmine_verify_synccert_mmr_proof_and_tamper_exits_8`;
  - `test_fmine_verify_segment_and_tamper_exits_8`.

## 5. Refusals
- `VerifyError::Incompatible` → `FMINE-REF-105` (exit `3`) for definition, worksheet, bridge, subtotal or close mismatch.
- `VerifyError::Tamper` → `FMINE-REF-505` (exit `8`): CRC32C mismatch, digest mismatch, non-canonical input order, Merkle root mismatch, missing chunk under published root, torn segment tail, or invalid RFC 6962 proof.
- `VerifyError::MissingOrUnreadable` → `FMINE-REF-506` (exit `5`): requested file or CAS directory does not exist or cannot be read.
- `VerifyError::Usage` → exit `2`: malformed CLI arguments or malformed 64-character hex digest.

## 6. Determinism class
Exact over read-only input bytes: identical files and arguments always produce byte-identical JSON stdout and identical exit codes. No clock, RNG, thread, or network APIs are used.

## 7. Evidence class of outputs
Not applicable: emits cryptographic verification verdicts rather than domain `Claim`s.

## 8. Validity domain
- Single-file / single-store offline verification up to `MAX_FRAME_BYTES` (64 MiB) per frame and `MAX_SEGMENT_BYTES` (256 MiB) per segment.
- DESIGN. The cost profiles independently check the posting limits, keyed splits, proof
  paths, exact leg and account sums, approved map binding and signed cost arithmetic.
  The result digest commits to the fanout-16 root over the ordered input SHA-256 values
  and the reduced USD per gold ounce or copper pound sold. Input failures skip arithmetic. A readable,
  correctly hashed input set can still fail arithmetic or proof checks.

## 9. Oracles
- Known-answer tamper tests in `tests/tamper_exit_8.rs` executing the compiled `fmine-verify` binary on valid and single-bit-flipped `FMT-CERT-1`, `FMT-CAS-1`, `SyncCert`, and `FMT-SEG-1` artifacts.
- Underlying RFC 6962 MMR (`fixtures/fmine-ledger/rfc6962_probes.txt`) and SHA-256 / CRC32C vectors in `fmine-core`.
- `tests/f7_lab.rs`: the `F7` lab test for `fmine-ledger` segments (`BD-088`), on `fmine-lab`'s `LabRuntime` (a dev-dependency). A crash at every byte of three writes in flight (an append into an empty segment, an append over two sectors long, and a seal), and seeds 0..999 that also lose sectors and cut the repair short; every state is detected, repaired with its evidence kept, and resumed to bytes identical to a crash-free segment.
- `tests/drill_rebuild/` (shared by `tests/gate_core_01.rs` and `tests/gate_store_01.rs`): the generator's drillhole campaign bridged to ledger records, written to sealed `FMT-SEG-1` segments and rebuilt from them into a sharded fsqlite drill projection, with an as-known-at answer at the anchor before a re-assay batch. The known answers are the generator's holes regenerated one at a time (`test_a_hole_generated_alone_is_the_hole_of_its_batch`). `GATE-CORE-01` (`BD-173`) composites every hole after the rebuild (`docs/delivery/GATE-CORE-01.md`); `GATE-STORE-01` (`BD-098`) loads the R-tree before the anchor so its answer includes box queries (`docs/delivery/GATE-STORE-01.md`).
- `tests/gate_sync_01.rs`: `GATE-SYNC-01` (`BD-109`, plan §26.12) 1,000-seed deterministic partition, link-drop, exact-wire duplicate retransmission, lease-rotation, `INV-012` gluing, and `OB-SEAL` crash-at-boundary matrix verified against all five `fmine-lab` Bedrock FM oracles plus five planted-fault negative controls (`docs/delivery/GATE-SYNC-01.md`).

## 10. Known gaps
- The bridge parses the supplied FA response and projects the account amounts and metric
  treatments. The offline reader checks those amounts against the actual posting proofs
  and binds the original response by hash. It relies on the custodian for native FA
  authenticity, rule approval, sales evidence and completeness. It cannot attest to a full
  ledger, issue a posting or extrapolate to a different basis. The example uses synthetic data.
- BitwisePortable full-snapshot re-execution check awaits engine runner integration in M1+.

## 11. Public API
- `checks::{VerifyError, verify_certificate_bytes, verify_certificate_file, verify_plan_cert_bytes, verify_plan_cert_file, verify_cas_root, verify_sync_cert_bytes, verify_sync_cert_file, verify_segment_file, verify_mmr_inclusion, parse_digest32_hex}`
- `run_cli(args: &[String]) -> (String, u8)`
- Binary `fmine-verify` (`cert | plancert | cas | synccert | segment | aisc | cost`).

## 12. Proof obligations
- `PO-BED-2` (offline MMR prefix-consistency verification): `test_fmine_verify_synccert_mmr_proof_and_tamper_exits_8`.
- `PO-BED-3` (published CAS root chunk integrity): `test_fmine_verify_cas_root_and_chunk_tamper_exits_8`.
- `PO-BED-9` / `BD-140` (`FMT-CERT-1` integrity + tamper exit 8): `test_fmine_verify_cert_roundtrip_and_tamper_exits_8`, `test_fmine_verify_segment_and_tamper_exits_8`.
- `BD-253` (`FMT-PCERT-1` three-gap `PlanCertificate` offline verification + tamper/forgery exit 8): `test_fmine_verify_plancert_pit_and_pcpsp_roundtrip_and_tamper_exits_8`.
- `GATE-SYNC-01` / `BD-109` (1,000-seed partition, duplicate replay, gluing, crash-at-boundary, and `PO-BED-1/2/3/4/10` oracle matrix): `test_gate_sync_01_1000_seed_partition_and_crash_matrix`, `test_gate_sync_01_planted_faults_fail_the_matrix`.
- `GATE-CORE-01` / `BD-173` (10⁵ holes / 2×10⁷ intervals rebuilt from segments, as known at one anchor, every hole composited, ≤ 15 min): `test_gate_core_01_full_rebuild` (ignored; release), `test_a_small_campaign_rebuilds_from_segments_and_answers_as_known_at`, `test_a_hole_generated_alone_is_the_hole_of_its_batch`, `test_the_bridged_campaign_commits_through_drill_law`.
- `GATE-STORE-01` / `BD-098` (10⁵ holes / 10⁷ intervals rebuilt into fsqlite, records and boxes from one anchor, ≤ 15 min): `test_gate_store_01_full_rebuild` (ignored; release), `test_a_small_campaign_answers_records_and_boxes_from_the_anchor`.
