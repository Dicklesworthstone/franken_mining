# DEC-BD-058: `CELL-DEC` Source-Selection Decision — Per-Site TCC→AISC Components in Filed MD&A vs. Mine Stats (`BD-058`)

- **Decision ID:** `dec/bd-058/per-site-tcc-to-aisc-source-selection`
- **Bead:** `BD-058` (`bd-058`, WP-03, plan §21.6 & §39, B5 open question 2)
- **Authority Cell:** `CELL-DEC` (S0 `fmine_evidence::{EvidenceRow, DecisionRow}`, `FMT-LEDGER-1` / `FMT-SEG-1`)
- **Date Recorded:** `2026-12-10`
- **Headline Colour (`NL-1`):** `Validated` (weakest of backing `Validated` Mine Stats census and `Verified` EDGAR HTML panel extraction)
- **INV-002 Non-Authority Boundary (`NoClaimBoundary`):** `reserve_disclosure_claim = false`, `execution_authorized = false`, `geotechnical_signoff = false`, `regulatory_compliance_claim = false`

## Decision (`DESIGN`)

1. **Mine Stats workbooks are residual-only for TCC→AISC.** Per-site `Mine Stats` workbooks publish CoS, royalties/oz, depreciation/oz, TCC, AISC, and cash-basis sustaining/project capex, leaving TCC→AISC reconciliation only as a residual (`AISC − TCC − sustaining capex/oz = $5–80/oz` "other"; Bulyanhulu `−$12` to `−$14/oz` from cash-vs-accrual rounding). They do **not** publish per-site G&A `$/oz`, sustaining leases, minesite exploration, reclamation accretion, or by-product credits (`planning/corpus/C1_barrick_public_stats.md` item 10, `E111`).
2. **Filed quarterly MD&A HTML reconciliations are the sole public source for per-site TCC→AISC components.** Confirmed on SEC EDGAR accession `0001193125-26-453391` (Barrick Q3 2026, three months ended `2026-09-30`), Exhibit 99.2 Tables 273 and 274: all **7 component rows × 12 reported columns = 84/84 printed figures** (including the Nevada Gold Mines subtotal) are present in USD millions (by-products, G&A, exploration, sustaining capital, sustaining leases, rehabilitation, and non-controlling interests), alongside attributable ounces and per-ounce totals supplying explicit bases.
3. **Mandatory split-accounting-sign binding.** In Tables 273–274, **21/84** cells are negative amounts whose closing parenthesis sits in an adjacent HTML cell (e.g. `Table273!F11`, `G11`). Any semantic importer reading filed MD&A HTML tables **must** bind opening amount and adjacent closing-parenthesis cells explicitly through `fmine_io::HtmlSourceTable::split_accounting_number` (retaining both original cell locators, byte ranges, and source hashes) and refuse unannotated/displaced fragments rather than guessing signs.
4. **Scope boundary.** Verification covers the registered Q3 2026 EDGAR exhibit (`09518b63…`); earlier quarters (`Q1`/`Q2 2026`, `2024`–`2025`) must each register and byte-verify their own filed MD&A HTML exhibit before emitting per-site component Claims.

## Backing Evidence Rows (`FACT`, Canonical `CELL-DEC` Digests)

| Row ID (`EVDR` v1) | Source & Locator | Source SHA-256 | Canonical Row Digest (`EVDR`) | Colour Rank |
|---|---|---|---|---|
| `evid/bd-058/mine-stats-residual-c1-item10` | `planning/corpus/C1_barrick_public_stats.md` item 10 (`E111`, T11 `98/98`); `Barrick_Q2_2026_Mine_Stats.xlsx` | `cf0d3f4fea9c96f967c138d0aca549f4ff4f4a233bd2c5946c4035bf96c3df8e` | `9ba492b6abf5dc79fbfcf4d881a8ddf85103ab856d0372b08949a3beed3df961` | `Validated` |
| `evid/bd-058/edgar-2026q3-ex99-2-tables-273-274` | SEC EDGAR `0001193125-26-453391` Ex.99.2 Tables 273–274 (`rows 11,19,21,23,25,27,29 × 12 cols`, `84/84` cells, `21` split negatives) | `09518b635655ce60a2a8b10b24f9136031cdb02fe44bb21c45af42c57ea93a85` | `57f5b4add1c7ef0c1d4de0acc36adbcd716852d7fc9d82ebe745f64be60321fd` | `Verified` |

- **Canonical `DecisionRow` (`DECR` v1) digest:** `b0c1843cadb2215154c8a3b4f1fd4372a71dca2ddec7ef357ec0011520c50541`

## Verification Proofs (`FACT`)

- **HTML extraction & split-accounting-sign verification (`84/84` components, `21` split negatives, `0` false matches):**
  - `test:fmine-io::tests::html_sec_filed_cost_cells_match_reviewed_tokens_and_origins`
  - `test:xtask::public_html_claims::registered_html_claims_pass_independent_exact_source_scenarios`
- **S0 `CELL-DEC` schema, `NL-1` anti-laundering, `INV-002` flag rejection, `FMT-SEG-1` persistence/replay, and `INV-003`/`INV-004` supersession/fencing:**
  - `test:fmine-evidence::rows::tests::test_evidence_row_canonical_roundtrip_and_digest_stability`
  - `test:fmine-evidence::rows::tests::test_decision_row_roundtrip_nl1_and_inv002_flag_rejection`
  - `test:fmine-ledger::tests/cell_dec_decision_rows.rs::test_bd058_source_selection_decision_commits_and_replays_on_cell_dec`
  - `test:fmine-ledger::tests/cell_dec_decision_rows.rs::test_cell_dec_supersession_and_stale_lease_quarantine`
  - `test:fmine-decide::card::tests::test_evaluated_card_converts_to_cell_dec_evidence_and_decision_rows`
