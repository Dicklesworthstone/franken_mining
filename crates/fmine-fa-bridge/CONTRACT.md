# CONTRACT.md — `fmine-fa-bridge`

## 1. Purpose
The Bullion accounting bridge (`§21.3`, `ADR-ERP-MIRROR-01`, `bd-l7mc`): enforces the single-channel trunk posting invariant (`I3`) for `ledger_of_record = "erp:<system>"` FA books before any `fa` subprocess command is constructed, and hosts the posting-slot automaton, origin-token issuer, and ERP extract reconciliation matcher. FrankenMining works alongside a miner's ERP and never replaces or writes to it (`§1.5`, `§4.2`). No `franken_accounting` Rust crate is linked here (`§21.3.1`).

- **Crate:** `fmine-fa-bridge`
- **Layer:** V
- **Subsystem:** Bullion
- **LOC budget:** 15,000 planned / 17,000 ceiling
- **Allowed Module Families:** `["trunk_guard"]`

## 2. Inputs
- Validated `BookRow` entries from `fmine_registry::books::BooksRegistry` (`franken_accounting/registries/books.toml`, `schema_version = 1`).
- `TrunkChannel` (`BridgePost` or `ErpMirror`) and `TrunkPostIntent` (`book_id`, `period`, `idempotency_key` ≤ 64 bytes per FA `limits.toml`, `intent_path`, `workpaper_digest`).
- Dependencies: `fmine-core`, `fmine-evidence`, `fmine-registry` (`V -> S0`).

## 3. Outputs
- `Result<FaCommand, Refusal>` from `plan_trunk_post`: either an explicit `fa --json` argv specification (`FaCommand`) or a typed `fmine_evidence::Refusal` returned before any `FaCommand` exists. No `Claim`s are emitted directly by the trunk guard.

## 4. Invariants
- **Rule I3 (one channel per amount, `ADR-ERP-MIRROR-01`):** for any `BookRow` with `LedgerOfRecord::Erp(_)`, `plan_trunk_post(book, TrunkChannel::BridgePost, intent)` refuses before constructing any `FaCommand` (`trunk_guard::tests::test_erp_book_refuses_bridge_trunk_post_before_any_fa_command`).
- **Mode/channel exclusivity:** `LedgerOfRecord::Fa` accepts `TrunkChannel::BridgePost` and refuses `TrunkChannel::ErpMirror`; `LedgerOfRecord::Erp(_)` accepts `TrunkChannel::ErpMirror` and refuses `TrunkChannel::BridgePost` (`trunk_guard::tests::test_fa_book_bridge_post_planned`, `test_erp_book_mirror_post_planned`, `test_fa_book_refuses_erp_mirror_channel`).
- **Intent/book integrity:** mismatched `intent.book_id != book.book_id`, empty `period`/`intent_path`/`idempotency_key`, or `idempotency_key.len() > 64` are refused before constructing any `FaCommand` (`trunk_guard::tests::test_mismatched_book_id_and_overlong_key_refused`).
- **No ERP write path and no FA crate linkage:** pure command planning only; zero network or ERP write capability.

## 5. Refusals
- `FMINE-REF-101` (family `1xx`, exit `3`, active): rule `I3` violation when `TrunkChannel::BridgePost` is requested on a `LedgerOfRecord::Erp(_)` book (dedicated 1xx single-channel code is OPEN under `BD-328`).
- `FMINE-REF-105` (family `1xx`, exit `3`, active): `TrunkChannel::ErpMirror` requested on a `LedgerOfRecord::Fa` book, or `intent.book_id` does not match `book.book_id`.
- `FMINE-REF-109` (family `1xx`, exit `3`, proposed): empty `period`/`intent_path`/`idempotency_key` or `idempotency_key` exceeding FA's 64-byte limit (`limits.toml:34-35`).

## 6. Determinism class
`Exact` (`plan §29.2`): pure string/byte validation and deterministic `Vec<String>` command construction; zero floating-point operations and zero hash-map iteration. Every module carries `//! Determinism: Exact`.

## 7. Evidence class of outputs
Command-planning gate (`FaCommand` / `Refusal`); does not mint or upgrade evidence classes (`INV-006`). Workpapers remain `Generated` evidence bound by their 32-byte `workpaper_digest`.

## 8. Validity domain
- Books declared in `franken_accounting/registries/books.toml` (`schema_version = 1`) with fixed `ledger_of_record ∈ { "fa", "erp:[a-z0-9_-]+" }`.
- Idempotency keys in `1..=64` non-whitespace ASCII bytes.
- Synthetic fixtures only in repository tests (`BK-SYN-USD-IFRS`, `SYN`, `SYN1`).

## 9. Oracles
- Known-answer guard matrix in `src/trunk_guard.rs` (`test_erp_book_refuses_bridge_trunk_post_before_any_fa_command`, `test_fa_book_bridge_post_planned`, `test_erp_book_mirror_post_planned`, `test_fa_book_refuses_erp_mirror_channel`, `test_mismatched_book_id_and_overlong_key_refused`).

## 10. Known gaps
- Origin token issuer and 10-state integer-minor-unit SAP-line matcher (`bd-l7mc.2`).
- Mirror entry planner, `I1` `fa assert-balance` attestation, and `FA-ACC-14` (`bd-l7mc.3`).
- Posting-slot automaton (`BD-214`), `fa --json` subprocess client (`BD-215`), signed intent outbox (`BD-216`), and Merkle folding (`BD-217`).
- Recording immutable `ledger_of_record` mode in the book's first outbox record (`BD-216`).
- Dedicated 1xx refusal number for rule `I3` (`OPEN`, `BD-328`; currently emits active 1xx `FMINE-REF-101`, exit `3`).

## 11. Public API
- Re-exports from `fmine-registry`: `BookRow`, `BooksRegistry`, `LedgerOfRecord`.
- `trunk_guard::{TrunkChannel, TrunkPostIntent, FaCommand, FA_MAX_IDEMPOTENCY_KEY_BYTES, plan_trunk_post}`.

## 12. Proof obligations
- `ADR-ERP-MIRROR-01` / `I3` (`bd-l7mc.1`): `trunk_guard::tests::test_erp_book_refuses_bridge_trunk_post_before_any_fa_command`, `trunk_guard::tests::test_fa_book_bridge_post_planned`, `trunk_guard::tests::test_erp_book_mirror_post_planned`, `trunk_guard::tests::test_fa_book_refuses_erp_mirror_channel`, `trunk_guard::tests::test_mismatched_book_id_and_overlong_key_refused`.
