# ADR-ERP-MIRROR-01: One Channel Per Amount for ERP-Mode FA Books

- **Status:** Accepted (2026-11-29; `bd-l7mc.4` / `NEW-fa-sap.S4`, `§21.1`, `§21.3.2`, `§21.3.4`, `§21.3.7`, `§34.2`, `§39`, `Appendix F.2`)
- **Decision authority:** Recorded under the owner's expert-judgment delegation for `bd-l7mc.4`; priority on upstream ask `FD-FA-17` remains `OPEN (owner)` (recommended `P1`) and the owner may revise any item.

## Context

`COMPREHENSIVE_PLAN_FOR_THE_DESIGN_OF_FRANKENMINING.md` §21.1 item 1 previously opened with "FA is FrankenMining's only book of record" and then stated that at a company running an ERP, the ERP stays the statutory ledger while FA reconciles to it, without scoping which accounting posture applies to which book (`INFERENCE`, `bd-l7mc`). For a miner running an ERP such as SAP S/4HANA (`FACT`, `E024`; no issuer affiliation is implied), if controllers post a FrankenMining-prepared estimate entry in the ERP and `fmine-fa-bridge` also posts that entry to FA trunk, FA counts the amount twice: once through the ERP mirror and once through the bridge. `franken_accounting`'s external-subledger check guards only against replay within a single `(book, feed, batch_key)` channel, not cross-channel duplication (`FACT`, `bd-l7mc`).

FrankenMining works alongside a miner's ERP and accounting systems; it never replaces the ERP and never writes to it (`DESIGN`, `§1.5`, `§4.2`).

## Verified Pin Facts (`FACT`, FA pin `41363acb` from `franken-stack.lock`)

Direct inspection of `franken_accounting` at the pinned revision `41363acb`:
- `41363acb:registries/formats.toml:79-84`: `oecd_saft_v2` is registered with `direction = "both"`.
- `41363acb:registries/formats.toml:105-110`: `csv_gl_v1` is registered with `direction = "both"`.
- `41363acb:crates/fa-cli/src/export.rs:847,921-922`: `verify_export` is the only CLI call site invoking `fa_formats::saft::read_saft_xml` (line 921) and `fa_formats::csv_gl::read_csv_gl` (line 922), solely to re-read FA's own exports rather than import recurring ERP mirrors into open periods.

## Decision

1. **Chosen rule (fail-closed single trunk channel; `DESIGN`):**
   - Every FA book carries a fixed `ledger_of_record` mode in `franken_accounting/registries/books.toml`: `"fa"` or `"erp:<system>"`.
   - In a `ledger_of_record = "fa"` book, FA is FrankenMining's only book of record and `fmine-fa-bridge` posts reviewed summaries and close entries directly to FA trunk.
   - In a `ledger_of_record = "erp:<system>"` book, the ERP stays the statutory ledger and FA is a reconciling analytical book:
     - **I1 (Trial-balance equality):** `FA_trunk(a, e, p) = ERP_TB(a, e, p)` in exact integer minor units, attested via `fa assert-balance`.
     - **I2 (Origin reconciliation):** every FrankenMining-prepared `Workpaper` attaches as evidence and is matched to its ERP posting by a deterministic 12-character origin token (`FM` + 10 RFC 4648 base32 characters of `BLAKE3`) or surfaced as a cited exception; candidate matches by amount/accounts/period are `Proposal`s only and require explicit human attestation.
     - **I3 (Single trunk channel):** the ERP mirror is the sole trunk channel. `fmine-fa-bridge` refuses any `BridgePost` of FM-origin money to an `erp:` book's trunk with a registered 1xx domain-law refusal (exit 3) before constructing any `fa` command.
2. **Plan amendment items 1–6 — ALL ACCEPTED:**
   - **Item 1 (§21.1 item 1):** Scope `"FA is FrankenMining's only book of record"` to `ledger_of_record = "fa"` books and state the `erp:` single-channel mirror posture.
   - **Item 2 (§21.3.2):** Specify `franken_accounting/registries/books.toml` carrying `(site, legal_entity) → books` and fixed `ledger_of_record = "fa" | "erp:<system>"`.
   - **Item 3 (§21.3.4):** Add the ERP posting-slot automaton branch (`Prepared → Imported → Reviewed → HandedToController{token} → MatchedInErp{sap_doc_refs} | Exception{kind}`), which never reaches `Planned@FA` or `Committed`.
   - **Item 4 (Appendix F.2 / F.2.2):** Add upstream ask `FD-FA-17` for recurring open-period ERP-mirror import accepting `oecd_saft_v2` and `csv_gl_v1`, with interim balanced mirror posting via `fa --json`, switch-over when the FA verb is accepted and `FA-ACC-14` passes, and priority `OPEN (owner)` (recommended `P1`).
   - **Item 5 (§21.3.7 & §34.2):** Add `FA-ACC-14` (`fa assert-balance` exact and ±1 minor-unit refusal `FA-REF-140` leaving fold digest unchanged) and update `INT-FA-001` from `FA-ACC-01…13` to `FA-ACC-01…14`.
   - **Item 6 (§39 WP-13):** Add row `NEW-fa-sap` (`bd-l7mc`, deps `BD-214, BD-215, BD-213`) and reference it in the `Depends on` lists of `BD-218` and `BD-221` without renumbering any existing `BD-*` id.

## Rejected Alternative

- **Alternative:** "The ERP mirror drops FM-tagged lines and `fmine-fa-bridge` posts the reviewed FM amount directly to FA trunk."
- **Why rejected:** It fails open. If a controller strips or omits the origin token (producing a `DocTypeWithoutToken` posting) or edits an amount when posting in the ERP, the mirror imports the ERP line while the bridge also posts the reviewed amount, creating a silent double count and breaking `FA_trunk = ERP_TB` (`I1`). Even if hardened to fail closed by refusing the entire period on any `DocTypeWithoutToken` item or unmatched tokened line, it couples trunk parity to tag preservation across an external ERP system we do not control, whereas the single-channel ERP-mirror rule makes double-counting structurally impossible by construction (`I3`).

## Consequences

- `bd-l7mc.1` (`books.toml` + `fmine-fa-bridge` trunk guard), `bd-l7mc.2` (origin token + 10-state integer-minor-unit matcher), `bd-l7mc.3` (mirror entry + `FA-ACC-14`), and `bd-214` (posting-slot automaton) are unblocked on a single, unambiguous posture.
- No existing `BD-*` or `FD-*` identifier is renumbered.
