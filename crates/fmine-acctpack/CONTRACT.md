# CONTRACT.md — `fmine-acctpack`

## 1. Purpose

DESIGN (BD-220, plan §21.5). Carry exact dry-tonne moving-average stock costs and compute point
net realizable value (NRV) under an explicitly declared inventory price policy.
DESIGN (BD-264, GATE-CRUC-03). Render a month-end comparison of a sourced heap
posterior and recoverable book stock.
DESIGN (BD-295, plan §20.8). Value stockpile metal at modeled recovery on its scheduled
reclaim date when the policy supplies a degradation card.

- **Crate:** `fmine-acctpack`
- **Layer:** E
- **Subsystem:** Bullion
- **LOC budget:** 22,000 planned / 25,000 ceiling
- **Allowed Module Families:** `[lib, heap, reclaim, composites, custody]`

DESIGN (bd-7ehc, §17.6 and §21.5). `custody::review` compares a single project-total copper
concentrate account with that period's CuT output, whole settled shipments and a separate
end count. The same physical close and moving-average replay as `value_stocks` provide the
cost consumed at each issue. The store receives only plant concentrate. A ledger issue ID
must identify one settled lot covering that instant. Duplicate, unpaired, unavailable or
off-period observations refuse the comparison. No count or settlement changes the postings.
Differences are external minus book in dry tonnes and tonnes of contained Cu. The separate
residual is count − opening − plant output + settled shipments. A zero residual can coexist
with offsetting differences. Opening inventory prevents inferring production-batch lineage.

DESIGN (bd-7ehc). `custody::carry::RollForward` links adjacent reviews of the same account and
site. Each book opens at the exact previous dry, water, Cu and USD close. Review instants cannot
move backwards. Count and lot IDs cannot recur. In a separate retrospective sensitivity, substitute
settled dry mass and Cu at issue, hold water and receipts fixed and carry the exact moving-average
pool across periods. Reject physically impossible intermediate stock. The opening cost difference
equals the sum of issued and closing differences. Each issue before a changed prior settlement
names the latest outstanding availability. The count never feeds the pool. This comparison gives
neither a journal entry nor an estimate of what a dispatcher knew.

DESIGN (bd-7ehc). `RollForward::quarter_reviews` evaluates one positive USD threshold across
full UTC calendar months. At quarter start, use only prior months reviewed by that instant.
Compare the magnitude of the latest known closing cost difference with the threshold, including
equality. A flag names the latest changed dry weight as a first check. Score against the absolute
closing difference after all three monthly reviews. Sum issued cost differences across months.
Use the first opening and last closing differences once. No outcome enters the decision, and
no missing month or unobserved decision counts as below threshold. Evidence is conditional on
the initial book and declared availability. This historical rule has no forecast calibration.

DESIGN (bd-7ehc). `composites::Evidence` compares a monthly statement with its declared
full-period composite assays on the same project dry tonnes. The cut is the latest availability
of the three required statement rows. Only unique, visible, same-stream and same-window samples
and same-species lab results qualify. A composite needs at least two cuts. Treat the declared
interval as fixed. More cuts than fit the half-open period invalidate the comparison. Fewer
prompt an operating-hours check. This is a conditional arithmetic check on supplied records.
It does not establish laboratory independence, representativeness, inventory change or physical loss.
Unresolved months retain the statement and a refusal. No result posts to the stock ledger.

## 2. Inputs

One physical stock source from `fmine-metalacct` and a separate source Claim that binds it.
Terms cover each opening cost and external receipt, one common currency, and each selected
account's named policy revision, pricing basis, recovery terms and costs to complete and
sell. For scheduled recovery, the terms bind the pile, the age at the physical close,
the sulphur-class degradation card and the UTC reclaim instant.
Carrying costs can close independently of valuation quotes.

DESIGN (bd-bud6). `stockpile::Shift` accepts one project-total account with two homogeneous lots
and one dated receipt and issue. The stock path fixes opening and posted movements, including wet
mass and contained kilograms, to the declared quantities. The supply path fixes the admitted
closing dry tonnes. Each path recomputes feasible metal at its fixed quantities before use.
The independent belt reading remains subject to its stated error. Neither path substitutes
another reading or interprets an investigation as permission to post.

`heap::monthly_heap_report` takes a UTC calendar month, an anchored lift or panel
input, a book snapshot ending at that close, and a choice of carried or reported ounces.

## 3. Outputs

Per-account carrying amounts, total closing and issued costs, optional per-account NRV
checks and signed headroom. Single-metal positive-recovery checks also give cost per
recoverable troy ounce. Money results use exact rationals in the currency's Money units.
Scheduled recovery retains the card and reclaim instant, the conditional mean and
standard deviation, the sulphur-class recovery range and the recoverable kilograms.
Scheduled account checks include exact lower and upper NRV and carrying-cost headroom
over those recovery ranges, with declared quantities, price and costs held fixed.
The monthly heap Claim carries the book row, exact threshold in kilograms, posterior
percentiles and conditional probability strictly below book. Its text format labels
ownership and calibration and flags book discrepancies outside tolerance.

## 4. Invariants

Internal stock transfers carry their cost with them. Opening and receipt costs equal
closing and issued costs in exact arithmetic. Carrying cost moves by dry tonnes. The
physical replay validates the source and quantity balances before valuation.
Positive metal requires a dry-tonne carrier on openings, movements and every resulting
pool balance.
Scheduled recovery uses the close-time age plus elapsed time to reclaim. It applies the
conditional mean fraction to the exact closing contained kilograms of the same element.
The point statistics round to the nearest billionth of a fraction before exact valuation. The class
range encloses subtraction of the modeled oxidation penalty, then rounds outward on the same grid.
All modeled elements in one stockpile account share one reclaim instant. The monetary
bounds sum the lowest or highest proceeds for each element and deduct the costs once.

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
Reclaim recovery refuses a different pile or a pre-close reclaim (102), invalid close-time
metallurgy or a schedule beyond the linear card's recovery domain (109).
Conflicting reclaim instants within a stockpile refuse (102), and positive expected
recovery below the representable rounding threshold refuses (207).

## 6. Determinism class

Costing and declared-quantity NRV are Exact. Scheduled recovery and the heap report are
DeterministicPerIsa, inheriting the underlying statistical computation.

## 7. Evidence class of outputs

Derived restricted by both source classes. The combined Claim retains both parents,
anchors, uncertainty metadata and the confidentiality join. The state is at most Estimated.
The reclaim valuation and heap report meet the source evidence with ModelledUncalibrated.

## 8. Validity domain

Declared moving-average custody pools supported by dry solid tonnes and explicit
recovery and price assumptions. Long-term pricing is admitted only for a declared stockpile
with a named policy revision. Signed NRV can be negative. No allocation of joint cost to
individual elements or determination of a write-down is attempted.
Scheduled recovery uses a single close-time state per stockpile and saleable element,
with constant exposure rate and linear loss. All three class recoveries must remain in
the physical range. The reported range varies the sulphur class under the supplied card.
The monetary bounds are conditional on the supplied cards and pricing. For multiple
metals they are outer bounds, with no assumed joint class probabilities.

## 9. Oracles

Hand-computed synthetic ROM and stockpile costs, issue cost, recovery-price proceeds,
completion and selling deductions, troy-ounce cost, and fractional Money conservation.
The synthetic reclaim known answer holds price, contained gold and carrying cost fixed
and compares independently calculated NRV at two scheduled dates.

## 10. Known gaps

Controller-reviewed posting, other costing policies, multi-period cost basis and
reversals, and calibrated downside distributions require other slices.
The heap report currently uses UTC calendar boundaries. Site-specific fiscal cuts,
field validation and controller workflow integration remain open.
Observed degradation, parcel-level reclaim sequencing and calibrated reclaim uncertainty
remain open.

## 11. Public API

`value_stocks`, `StockValuation`, `AccountValuation`, `ValuationTerms`, `NrvTerms`,
`NrvCheck`, `SaleableMetal`, `NrvRecovery`, `ReclaimRecovery`, `ReclaimEstimate`,
`ReclaimNrvBounds` and `PriceBasis`.
`heap::monthly_heap_report`, `HeapModel`, `UtcMonth`, `BookReference` and `MonthlyHeapReport`.

## 12. Proof obligations

Exact carrying cost conservation and declared NRV semantics are exercised by
`test_moving_average_stockpile_valuation_and_nrv_known_answer`,
`test_fractional_cost_conservation_and_signed_nrv` and
`test_nrv_refuses_missing_costs_fx_and_unsupportable_recovery`.
`test_cost_close_runs_before_valuation_quotes_are_available` checks the independent cost path.
`test_dry_tonne_costing_refuses_metal_without_a_carrier` checks opening and closing support.
`test_later_receipt_cannot_hide_an_exhausted_dry_carrier` checks support after each posting.
`test_scheduled_reclaim_changes_stockpile_nrv` checks two dates and the associated recovery
uncertainty. `test_reclaim_rejects_wrong_support_and_outside_card_domain` and
`test_reclaim_schedule_and_card_are_bound_in_valuation_terms` check source admission.
`test_same_pile_cannot_value_metals_at_different_reclaim_dates` checks temporal support.
`test_reclaim_bounds_add_declared_and_modeled_metals` checks proceeds and signed headroom,
and `test_reclaim_distinguishes_true_zero_from_subresolution_recovery` checks the rounding edge.
`test_monthly_heap_report_narrows_after_panel_evidence` exercises the lift and panel routes,
and the heap boundary tests cover exact equality, missing reported values and mismatches.
