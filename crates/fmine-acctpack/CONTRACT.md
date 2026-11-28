# CONTRACT.md — `fmine-acctpack`

## 1. Purpose

DESIGN (BD-220, plan §21.5). Carry exact dry-tonne moving-average stock costs and compute point
net realizable value (NRV) under an explicitly declared inventory price policy.
DESIGN (BD-264, GATE-CRUC-03). Render a month-end comparison of a sourced heap
posterior and recoverable book stock.

- **Crate:** `fmine-acctpack`
- **Layer:** E
- **Subsystem:** Bullion
- **LOC budget:** 22,000 planned / 25,000 ceiling
- **Allowed Module Families:** `[lib, heap]`

## 2. Inputs

One physical stock source from `fmine-metalacct` and a separate source Claim that binds it.
Terms cover each opening cost and external receipt, one common currency, and each selected
account's named policy revision, pricing basis, recoverable metal kilograms and costs to
complete and sell.
Carrying costs can close independently of valuation quotes.

`heap::monthly_heap_report` takes a UTC calendar month, an anchored lift or panel
input, a book snapshot ending at that close, and a choice of carried or reported ounces.

## 3. Outputs

Per-account carrying amounts, total closing and issued costs, optional per-account NRV
checks and signed headroom. Single-metal positive-recovery checks also give cost per
recoverable troy ounce. Money results use exact rationals in the currency's Money units.
The monthly heap Claim carries the book row, exact threshold in kilograms, posterior
percentiles and conditional probability strictly below book. Its text format labels
ownership and calibration and flags book discrepancies outside tolerance.

## 4. Invariants

Internal stock transfers carry their cost with them. Opening and receipt costs equal
closing and issued costs in exact arithmetic. Carrying cost moves by dry tonnes. The
physical replay validates the source and quantity balances before valuation.
Positive metal requires a dry-tonne carrier on openings, movements and every resulting
pool balance.

The heap report matches pad, element, ownership basis and both UTC month boundaries.
It uses the terminal book period and compares exact scenario kilograms before adding
model weight. A scenario equal to the threshold contributes zero below-book weight.

## 5. Refusals

FMINE-REF-102 for mismatched support, FMINE-REF-103 for non-additivity, FMINE-REF-105 for
mixed currency or disallowed basis, FMINE-REF-109 for quantities outside domain,
FMINE-REF-201 for missing anchors, FMINE-REF-202 for missing terms or an unsupported
cost driver, FMINE-REF-204 for conflicting uncertainty metadata, FMINE-REF-205 for failed
calibration, FMINE-REF-207 for arithmetic failure, FMINE-REF-502 for stale terms and
FMINE-REF-507 for mutated terms. Physical replay refusals propagate.
The heap report propagates source refusals and requires exact support and basis alignment
and availability of the selected book reference.

## 6. Determinism class

Costing is Exact. The heap report is DeterministicPerIsa, inheriting the likelihood computation.

## 7. Evidence class of outputs

Derived restricted by both source classes. The combined Claim retains both parents,
anchors, uncertainty metadata and the confidentiality join. The state is at most Estimated.
The heap report meets the posterior and book evidence with ModelledUncalibrated.

## 8. Validity domain

Declared moving-average custody pools supported by dry solid tonnes and explicit
recovery and price assumptions. Long-term pricing is admitted only for a declared stockpile
with a named policy revision. Signed NRV can be negative. No allocation of joint cost to
individual elements or determination of a write-down is attempted.

## 9. Oracles

Hand-computed synthetic ROM and stockpile costs, issue cost, recovery-price proceeds,
completion and selling deductions, troy-ounce cost, and fractional Money conservation.

## 10. Known gaps

Controller-reviewed posting, other costing policies, multi-period cost basis and
reversals, and calibrated downside distributions require other slices.
The heap report currently uses UTC calendar boundaries. Site-specific fiscal cuts,
field validation and controller workflow integration remain open.

## 11. Public API

`value_stocks`, `StockValuation`, `AccountValuation`, `ValuationTerms`, `NrvTerms`,
`NrvCheck`, `SaleableMetal` and `PriceBasis`.
`heap::monthly_heap_report`, `HeapModel`, `UtcMonth`, `BookReference` and `MonthlyHeapReport`.

## 12. Proof obligations

Exact carrying cost conservation and declared NRV semantics are exercised by
`test_moving_average_stockpile_valuation_and_nrv_known_answer`,
`test_fractional_cost_conservation_and_signed_nrv` and
`test_nrv_refuses_missing_costs_fx_and_unsupportable_recovery`.
`test_cost_close_runs_before_valuation_quotes_are_available` checks the independent cost path.
`test_dry_tonne_costing_refuses_metal_without_a_carrier` checks opening and closing support.
`test_later_receipt_cannot_hide_an_exhausted_dry_carrier` checks support after each posting.
`test_monthly_heap_report_narrows_after_panel_evidence` exercises the lift and panel routes,
and the heap boundary tests cover exact equality, missing reported values and mismatches.
