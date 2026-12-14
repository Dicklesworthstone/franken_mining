# CONTRACT.md — `fmine-core`

## 1. Purpose
The S0 substrate every crate builds on: object identifiers, the `FMNE` binary codec, BLAKE3 and SHA-256 digests, deterministic elementary functions, counter-based random streams and the `FMT-ANCHOR-1` ledger anchor. It holds no domain quantities (`fmine-units`), no calendars (`fmine-time`), and no I/O or async runtime.

Three files are lifted from frankensim at `20463525d9775a18c1b237d2676f364f367175ab` under `LicenseRef-MIT-OpenAI-Anthropic-Rider` (`registries/lifts.toml`): `fs-math/src/det.rs` → `src/det.rs`, `fs-blake3/src/lib.rs` → `src/hash.rs`, `fs-rand/src/philox.rs` → `src/rand.rs`.

- **Crate:** `fmine-core`
- **Layer:** S0
- **Subsystem:** Bedrock
- **LOC budget:** 12,000 planned / 14,000 ceiling
- **Allowed Module Families:** `["id", "codec", "hash", "det", "rand", "anchor", "cert", "plan_cert", "outbox", "clearance", "obligation_event", "degradation"]`

## 2. Inputs
Byte slices (hashing, frame decoding), ID strings (`ObjectId` parsing), `f64` arguments (`det`), `RngKey` 6-tuples `(seed_root, partition, domain, var_group, realization, brick)` (`rand`), and `LedgerAnchor` fields. It reads no files and no registries.

## 3. Outputs
`Digest32` (BLAKE3, SHA-256, `mmr_parent`), `ObjectId` and its canonical text, `FMNE` frames (`Encoder::finish`), `f64` results, Philox blocks and Sobol/Owen points, and `LedgerAnchor` frames. None is a Claim.

- DESIGN (BD-216). `FaOutboxIntent` frames the exact FA-mode Original draft and its slot and book
  scope with the `FOUT` v1 tag. The bridge adds a 64-byte Ed25519 signature over this frame.
- DESIGN (bd-87xv.1). `RecoveryClearance` binds a complete, canonically ordered inventory of relative segment
  paths and verified file BLAKE3 roots to the obligation journal's logical head. The `CLRN` v1 frame has a
  BLAKE3 body digest, CRC32C, and four literal false `INV-002` flags. It does not authenticate its issuer or
  verify files; consumers verify the live chains and compare the exact inventory before using it for recovery.
- DESIGN (bd-87xv.1). `obligation_event::ObligationEvent` owns the bounded `OBEV` wire codec.
  Opened/Resolved/Aborted retain their exact v1 encoding; Indeterminate alone uses v2. Decoding borrows
  strings from the verified frame without allocating from an advertised count. Runtime consumers validate
  family names, region names and lifecycle transitions; S0 depends on none of those runtime types.
- DESIGN (bd-87xv.1). `degradation::DegradationEvent` is the bounded, canonical `DGRD` v1 codec for
  node-bound supervisor transitions. Severity cannot decrease through an escalation; only an explicit
  Recovered event names a clearance digest and returns to Running. S0 verifies event structure and
  severity rules; runtime verifies sequence continuity, persistence and the live clearance inventory.

## 4. Invariants
- A frame decodes only with its magic, tag, a supported version (N or N-1), in-bounds lengths, no trailing bytes and a matching CRC32C: `test_frame_roundtrip_and_tamper_detection`, `test_crc32c_iscsi_known_answer`.
- A set written with `put_canonical_seq` has one encoding, and reads back equal: `test_canonical_seq_round_trips_and_refuses_disorder`.
- ID text and bytes round-trip for all 16 prefixes, in a fixed order: `test_all_prefixes_roundtrip_and_order`, `test_id_display_and_parse_property_seeded` (10,000 seeded rounds).
- A version-0 (N-1) anchor still decodes: `test_anchor_v1_and_n_minus_1_roundtrip`.
- A recovery clearance refuses missing, extra, renamed or changed segment heads and a changed obligation head;
  its decoder bounds the inventory count against remaining frame bytes before allocating. The empty inventory
  matches only an empty live inventory, never every inventory (`clearance::tests`).

## 5. Refusals
No `FMINE-REF-nnn` code is emitted here; callers map these typed errors.
- `ClearanceError` separates malformed frames, invalid relative identifiers, duplicate/disordered inventory,
  nonzero authority flags, altered body digests, segment inventory mismatches, and obligation head mismatches.
- `IdParseError`: `UnknownPrefix`, `InvalidHexLength`, `InvalidHexChar` (`src/id.rs:111`); `test_invalid_ids_refused`.
- `CodecError`: `InvalidMagic`, `UnexpectedTag`, `UnsupportedVersion`, `UnexpectedEof`, `LengthOutOfBounds`, `InvalidUtf8`, `NonCanonicalOrder`, `TrailingBytes`, `CrcMismatch` (`src/codec.rs:14`). Each has a test that triggers it: `test_each_header_error_is_its_own_variant`, `test_each_body_error_is_its_own_variant`, `test_canonical_seq_round_trips_and_refuses_disorder`, `test_frame_roundtrip_and_tamper_detection`.
- `Encoder::put_canonical_seq` refuses elements that are not strictly ascending (`NonCanonicalOrder`) and writes nothing; `Encoder::try_put_bytes`, `try_put_str`, and `try_put_bytes_bounded` refuse slices exceeding `MAX_FRAME_BYTES` (or the tighter caller cap) with `LengthOutOfBounds` and write nothing (`test_try_put_bytes_and_str_roundtrip_and_refuse_oversized`). `Decoder::remaining` exposes unread body bytes so wire decoders can reject hostile counts before `Vec::with_capacity`. `Decoder::get_canonical_seq` refuses a count over its bound (`LengthOutOfBounds`) and a repeated or out-of-order element (`NonCanonicalOrder`), and reserves memory for no more elements than there are bytes left.

## 6. Determinism class
All seven files declare `//! Determinism: BitwisePortable`: `lib.rs`, `anchor.rs`, `codec.rs`, `det.rs`, `hash.rs`, `id.rs`, `rand.rs`. `xtask check-det` checks that none calls a std transcendental (PO-NUM-2); `det.rs` is its one exemption (`DET_EXEMPT`), being the replacement for them.

## 7. Evidence class of outputs
Not applicable: the crate emits digests, identifiers and numbers, not Claims, so it assigns no `EvidenceClass` or `KnowledgeState`.

## 8. Validity domain
- `det` is deterministic, not correctly rounded: `ln(2)` is `LN_2` exactly (`test_det_ln_2_equals_ln_2_constant`), `exp(1)` is within 1 ulp of `E` (`test_det_exp_1_within_one_ulp`), and `erf` is within 10 ulp of 60-digit references (`test_det_erf_within_ten_ulp_of_reference`).
- `norm_ppf(p)` is finite only for `p` in (0, 1). It returns NaN outside [0, 1] and ±∞ at 0 and 1, rather than refusing (`src/det.rs:316`); `test_norm_cdf_and_ppf_roundtrip` covers the round trip.
- Decoded frames are capped at `MAX_FRAME_BYTES` (64 MiB).

## 9. Oracles
- Official BLAKE3 test vectors: `test_official_blake3_vectors`; FIPS 180 SHA-256 vectors: `test_official_sha256_vectors`; the iSCSI CRC32C check value: `test_crc32c_iscsi_known_answer`.
- Random123 `Philox4x32-10` known answers: `test_philox4x32_known_answers`. The vectors' source was not re-checked (BD-323.S2 note on BD-020).
- `det` golden digest over 10^4 inputs, pinned in `test_golden_hash_10k_inputs` (`927a7106…1684`). Verified bit-identical across all three `PO-NUM-2` targets: `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, and `wasm32-unknown-unknown` (`crates/xtask/tests/po_num_2_wasm32.rs` + `web/src/engine.test.ts`, executing `web/wasm/pkg/engine.wasm` with zero imports).

## 10. Known gaps
- Recovery-clearance serialization and exact comparison alone do not discharge runtime recovery or prove that
  an inspector verified the chains. Daemon and `doctor` wiring remain part of `bd-87xv.1`.
- BD-017 (bd-017): the codec and certificate/outbox frames have coverage-guided fuzz targets (`fuzz/fuzz_targets/codec.rs`, `anchor.rs`, `journal.rs`, and `core_certs.rs` covering `FMT-CERT-1`, `FMT-PCERT-1`, `FOUT`, and `split_signed_fa_outbox`, run by `scripts/fuzz.sh`; `core_certs` 10 s release+debug-assertions smoke run: `3,428,561` executions, `cov 616`, `ft 835`, `29 MiB` peak RSS, `0` findings), but no 24 h `PO-PORT-1` run and no record of one yet.
- Legacy infallible `Encoder::put_bytes` / `put_str` retain clamping at `u32::MAX` for existing callers; new or untrusted callers should use the fallible `Encoder::try_put_bytes`, `try_put_str`, and `try_put_bytes_bounded` (capped at `MAX_FRAME_BYTES`, zero bytes written on refusal).
- BD-016, BD-018, BD-019, BD-020 (bd-016, bd-018, bd-019, bd-020): the code and tests exist, but each stays open behind the GATE-LAYERS-00 chain (bd-016 waits on bd-015, which waits on bd-012). BD-021 (bd-021) also waits on BD-017.
- Cross-ISA `PO-NUM-2` coverage on `wasm32-unknown-unknown` now exercises all ten `INT-NUM-001` `BitwisePortable` files (9 digests total: `fmine-core::det::golden_digest_10k`, `fmine-core::rand` Philox4x32-10/Box-Muller/Sobol witness, and all 7 downstream 10k digests across `fmine-numerics`, `fmine-calib`, and `fmine-metrics::lmdi`) bit-for-bit in `crates/xtask/tests/po_num_2_wasm32.rs` and `web/src/engine.test.ts`.
- No frame format uses `put_canonical_seq`/`get_canonical_seq` yet. `fmine-claim`'s reliance codec checks its Claim-id order by hand (`decode_claims`) and refuses disorder with FMINE-REF-107; moving it onto the shared reader would turn that into the 502 its codec errors map to, which is the reliance owner's call.

## 11. Public API
- `clearance::{RecoveryClearance, RecoverySegmentHead, ClearanceError, FMT_CLEARANCE_V1, TAG_CLEARANCE,
  MAX_CLEARANCE_SEGMENTS, MAX_CLEARANCE_ID_BYTES}`
- `outbox::{FaOutboxIntent, MAX_FA_OUTBOX_BYTES, signed_fa_outbox_bytes, split_signed_fa_outbox}`
- `id::{PrefixKind, ObjectId, IdParseError}`
- `codec::{MAGIC_FMNE, MAX_FRAME_BYTES, CodecError, Encoder, Decoder, crc32c}` (`Encoder::{try_put_bytes, try_put_str, try_put_bytes_bounded}` refuse slices above `MAX_FRAME_BYTES`; `Decoder::remaining` returns unread body bytes)
- `hash::{Blake3, Digest32, blake3_hash, sha256, mmr_parent}`
- `det::{exp, expm1, ln, sin, cos, sin_cos, tanh, atan, atan2, erf, norm_cdf, norm_ppf, powi, hypot, sqrt, golden_digest_10k}`
- `rand::{RngKey, PhiloxStream, philox4x32_10, sobol_owen_2d}`
- `anchor::{LedgerAnchor, SourceAnchor, FMT_ANCHOR_V1}`
- `cert::{Certificate, CertError, DeterminismClass, InputDigest, FMT_CERT_V1, FMT_CERT_MIN_VERSION, TAG_CERT, RecoveryClearance, VerifiedHeadBinding, FMT_CLEARANCE_V1, MAX_CLEARANCE_SEGMENTS, TAG_CLEARANCE}` (`BD-096`: `FMT-CERT-1` self-verifying execution certificate; `NB-20.1`: `FMT-CLRN-1` recovery clearance binding verified authority segment and obligation WAL heads with permanent `INV-002` all-false flags)
- `plan_cert::{PlanCertificate, PlanCertificateRequest, PlanCertError, PlanHorizon, BoundKind, CertifiedBound, SaaGap, VssCertificate, PlanCalibrationStatus, PlanColor, FMT_PLANCERT_V1, FMT_PLANCERT_MIN_VERSION, TAG_PLAN_CERT}` (`BD-253`: `FMT-PCERT-1` three-gap mine-plan certificate)

## 12. Proof obligations
- PO-NUM-2 (no std transcendental in a BitwisePortable module): `xtask check-det` in `check-all`; the pinned digest `test_golden_hash_10k_inputs` across `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, and `wasm32-unknown-unknown` (`crates/xtask/tests/po_num_2_wasm32.rs`).
- PO-BED-9 (same inputs, seed and revision give the same digest): `test_golden_hash_10k_inputs`, `test_philox4x32_known_answers`, `test_sobol_owen_stratification`, `crates/xtask/tests/po_num_2_wasm32.rs`.
