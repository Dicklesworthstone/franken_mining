# CONTRACT.md — `fmine-metalacct`

## 1. Purpose

DESIGN (BD-219, plan §21). Close one site's physical inventory from declared openings and
recorded receipts, transfers and issues. This close supports reconciliation and subsequent costing.

- **Crate:** `fmine-metalacct`
- **Layer:** E
- **Subsystem:** Bullion
- **LOC budget:** 30,000 planned / 35,000 ceiling
- **Allowed Module Families:** `[lib, shipment_restatement]`

## 2. Inputs

A complete, deterministic `Claim<StockInput>` with source anchors, one site, one ownership
basis, opening accounts and ordered movements in a half-open interval `[start, end)`.
Dry solids and water use metric tonnes. Contained elements use kilograms by canonical symbol,
and every quantity includes all declared element channels, including explicit zeros.
The source supplies array order for simultaneous movements.

## 3. Outputs

A `Claim<StockClose>` preserves the basis and interval, with per-account openings and closes,
plus the site's exact openings, external receipts, external issues and closes. The source Claim
is the parent.

## 4. Invariants

An internal transfer posts the same dry solids, water and elemental masses to both endpoints.
Receipts and issues require a counterparty outside the internal account set.
Every intermediate account balance is nonnegative. Missing opening accounts never default to
zero. Movement IDs are unique within a close. The posted history is immutable through the
input Claim's canonical tag.

## 5. Refusals

FMINE-REF-101 for insufficient stock, 102 for mismatched support, 103 for mismatched additivity,
105 for invalid interest, 107 for undeclared accounts or malformed movements, 109 for invalid
quantities, 201 for missing source anchors, 202 for unsupported input state or representation,
205 for failed calibration, 207 for arithmetic overflow, 502 for stale sources, and 507 for
source mutation. No partial close is returned.

## 6. Determinism class

Exact rational arithmetic and canonical account order. Identical declared inputs produce the same digest.

## 7. Evidence class of outputs

Evidence meets the source class with Derived. The output retains source anchors, epistemic and
knowledge states, unknown-unknown terms and confidentiality.

## 8. Validity domain

Declared nominal physical stock and flow on one ownership basis. Contained physical inventory
and recoverable heap book inventory are different measures. Each period requires a complete
source population. The caller supplies the opening for that period.

## 9. Oracles

The exact multi-metal close test independently fixes expected account and boundary quantities
for two internal transfers, a receipt and an issue. Refusal tests include a temporarily negative
balance with a positive final balance, which a period-end-only check would miss.

## 10. Known gaps

Operational evidence feeds, stock costing and NRV, controller attestation and FA posting are
subsequent integration work. This calculation produces physical quantities for a close.

## 11. Public API

`close_stocks` accepts `StockInput` and returns `StockClose`. Supporting types are
`StockBasis`, `StockClass`, `AccountOpening`, `AccountClose`, `Movement`, and `Route`.

`shipment_restatement::compare` matches provisional and settled shipment observations by lot
and physical interval. Each matched result separates the copper adjustment in tonnes into dry-weight
and settlement-assay effects. Unmatched observations retain their source row and vintage.

DESIGN (bd-7ehc, §17.6). `Comparison::invoices` reconstructs a copper-only net amount per
observed shipment vintage in exact USD. Payable tonnes equal dry tonnes × settlement copper
fraction × payable fraction. Treatment uses dry tonnes. Gross value and refining use payable
tonnes. Deduct other charges once per lot. Fractions lie in [0,1], prices and charges are
nonnegative, and stated and calculated nets may be signed. A gross change replaces dry weight,
assay, payable fraction and price in that order, allocating interactions to the later factor.
Each deduction contributes its provisional amount less its settled amount. The seven effects
must sum to the calculated change. Adding the change in stated-minus-calculated residuals must
recover the stated change. Terms are assumed. No payment, posting or rounding rule is inferred.

## 12. Proof obligations

INV-005 exact conservation over the declared period and no unsupported end-of-period plug.
`test_exact_multimetal_close_pins_accounts_and_external_flows` checks the site and account totals.
`test_incomplete_and_double_posted_stocks_refuse` checks missing channels and intermediate overdraws.
