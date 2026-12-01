# CONTRACT.md — `fmine-plant`

## 1. Purpose

DESIGN: Crucible accounts for elemental inventory and declared conservative plant flowsheets across
physical boundaries and intervals (plan §§17.2–17.5; BD-175/177/313). It keeps stocktake timing separate
from integrated flows and refuses unclosed unit or whole-plant balances. This is original code, using
the existing claim-admission pattern; no FrankenSim solver is copied or linked.
Inventory and joint-flowsheet adapters perform conditional measurement reconciliation through the shared
K0 numerical owner, preserving the original observations and a separately declared error model.

- **Crate:** `fmine-plant`
- **Layer:** K2
- **Subsystem:** Crucible
- **LOC budget:** 37,000 planned / 43,000 ceiling
- **Allowed Module Families:** `["inventory", "flowsheet", "grinding", "production", "reconciliation", "measurements", "raw_measurements", "cards", "custody", "rtd", "trajectory"]`

## 2. Inputs

DESIGN (bd-137.1). `measurements::two_product::evaluate` admits feed, concentrate and tailings through
the existing material-worksheet projection. Streams must be distinct and share a boundary and positive-duration
interval. It compares exact submitted dry and elemental mass with an assay-only split under two-outlet,
unchanged-inventory assumptions. Per-element reporting preserves missing assays, zero denominators, residuals
and infeasible or unidentifiable splits. Source worksheet hashes and stream roles are bound into the diagnostic Claim.
DESIGN (BD-137). `Balance::assay_pull_check` compares exact solved ratios for a common physical dry split
at the submitted precision. It names the first solved element and the first differing element in canonical
element order, counts individually infeasible and unresolved assays separately, and leaves the balance
and source Claim unchanged. Each solved ratio can also be compared with the submitted dry split.

Six `Claim<MetalBalanceInput>` values: an explicit complete-population declaration, opening stock, feed,
product, other outflow and closing stock. Every physical quantity is a nonnegative `ExactQty` of kilograms
of the same total elemental measurand in all phases, at the full physical boundary. Explicit zero totals
are required. Ore mass, grade, concentration, mass rate and ownership shares are not input units.

Every input names the same `BalanceScope`: boundary version, case-sensitive element identity, measurand
identity and positive-duration `ValidTime`. Flow totals and the declaration cover that exact interval;
stocktakes are instants at its endpoints. `PeriodAggregate` identifies their common accounting support.
Each input has a source artifact SHA-256 and locator, deterministic nominal representation, correct
additivity, usable state and a matching semantic value tag. The kernel performs no IO.

`inventory::worksheet::evaluate(text, source, Mode)` exposes the strict inventory worksheet admission
as a pure library API for exact balance or conditional Gaussian reconciliation. The supplied UTF-8 text
must fit the 1 MiB limit and match the source SHA-256 before parsing. `WorksheetResult` retains the
existing result JSON, source Claims and any refusal with available reconciliation diagnostics; rejected
results never acquire an admitted Claim. Submitted observations and error policies remain Assumed,
Internal and uncalibrated. This API reads no files and supplies no independent measurement audit.

`flowsheet::account_flowsheet` accepts `Claim<FlowsheetInput>` values: one complete declaration of units,
directed streams and elemental measurands; one integrated observation for every declared stream; and
opening and closing stocktakes for every unit. Explicit zero amounts are required. Each observation
contains exact kg of non-water dry matter (including dissolved matter), H2O, and every tracked element
in all phases. Elements overlap the carriers and are not added to them. Mechanical unit labels select
no equipment prediction. An internal edge has one shared observation and an explicit local outflow role.

## 3. Outputs

`account_interval` returns an immutable `MetalBalanceReceipt`, containing original admitted inputs,
a `Claim<MetalBalanceSummary>` and a BLAKE3 receipt digest. The summary reports all five mass totals,
signed inventory change, zero exact residual and optional product / same-interval feed diagnostic.
That ratio may exceed one during drawdown; zero feed produces `None`. It is not a recovery estimate.
The composite output claim is non-additive. A nonzero residual returns a refusal containing its exact
signed numerator/denominator, without a closed receipt or balancing stream.

The immutable `FlowsheetReceipt` retains original inputs and a `Claim<FlowsheetSummary>` over every unit
and the full boundary. Each element is projected through the existing `account_interval` owner; dry
matter and H2O close independently with exact arithmetic. Internal streams enter both endpoint accounts
but cancel from external feed/outflow totals. Every original source still participates in the final
evidence and confidentiality, including an internal observation that cancels from the outer balance.

## 4. Invariants

- INV-001: physical inputs and the output use Claims; sources remain parents and anchors
  (`exact_known_answer_retains_physical_inventory_and_source_claims`).
- INV-005: opening + feed = product + other outflow + closing exactly; neither residual sign is plugged
  (`exact_decimals_close_and_even_a_small_unbalanced_residual_refuses`).
- INV-006 / NL-2: arithmetic is at most Derived and meets every input, including completeness
  (`evidence_never_strengthens_and_assertions_keep_their_colour_refusal`).
- INV-007: all input confidentiality labels join; public export still refuses restricted results
  (`confidentiality_joins_every_input_including_the_completeness_declaration`).
- INV-014: mixed boundary, measurand or temporal support refuses; stock and flow supports differ explicitly
  (`boundary_element_measurand_and_interval_cannot_be_mixed`,
  `stocktakes_are_endpoint_instants_and_flows_cover_the_exact_interval`).
- Input values are independently rebound to their semantic tags, covering generic Claim hash omissions
  (`typed_value_mutation_is_caught_even_when_generic_claim_id_still_matches`).
- Unusable source states and failed calibration cannot supply totals
  (`unknown_refused_stale_and_uncertain_sources_cannot_supply_numeric_totals`).
- Flowsheet units close independently; offsetting hidden unit gains/losses cannot be masked by outer
  closure. Recycle uses one original observation at both endpoints, never an extra external feed.
- Every declared stream and both stocks per unit are required. Undeclared, duplicated, missing or
  temporally incompatible observations refuse; no missing channel becomes a measured zero.
- Nonnegative elemental masses sum to no more than dry matter plus H2O; non-H/O elements sum to no more
  than dry matter. Water cannot supply metal mass. Phase/species allocation is not inferred.

## 5. Refusals

- `FMINE-REF-101` (exit 3): any nonzero exact conservation residual.
- `FMINE-REF-102` (exit 3): boundary, measurand, interval, stocktake instant or accounting-support mismatch.
- `FMINE-REF-103` (exit 3): mass totals not extensive, or an additive completeness declaration.
- `FMINE-REF-105` (exit 3): duplicate/missing roles within a six-input set.
- `FMINE-REF-107` (exit 3): absent scope names or malformed case-sensitive elemental symbol.
- `FMINE-REF-109` (exit 3): negative physical total or nonpositive reporting interval.
- `FMINE-REF-201` (exit 3): incomplete role population, no completeness declaration, or missing source anchors.
- `FMINE-REF-202` (exit 3): unavailable knowledge state or a representation needing uncertainty reconciliation.
- `FMINE-REF-204` (exit 3): invalid or conflicting UU metadata.
- `FMINE-REF-205` (exit 3): failed calibration or invalid colour metadata.
- `FMINE-REF-207` (exit 3): unrepresentable exact arithmetic, including a diagnostic ratio.
- `FMINE-REF-502` (exit 6): stale input.
- `FMINE-REF-507` (exit 6): mutated claim identity, typed value tag mismatch or incompatible metric identity.

## 6. Determinism class

`lib`, `inventory` and `flowsheet`: Exact. Conserved quantities use reduced i128 rationals; inputs are ordered by role,
parents/anchors by ordered sets, and UU scenarios by identity. IEEE bits are retained only for supplied
epistemic metadata. `receipt_identity_is_input_order_independent_and_immutable` checks input permutations.
Flowsheet units, streams and elements have canonical identity order; declaration/input permutations
preserve the graph receipt. Generic claim-admission helper extraction preserves original inventory receipts.
`reconciliation` and `flowsheet::reconciliation`: DeterministicPerIsa. Their typed binary64 estimates and covariance come from the
shared LDLT-based numerical owner; source observations retain their original exact rational values.

## 7. Evidence class of outputs

The output class is `Derived` met with all six input classes. Knowledge state and epistemic status conjoin;
confidentiality joins; compatible UU scenarios are retained and duplicate identities with conflicting
definitions refuse. Assertions remain assertions with no colour. The composite balance receives no
validated regime or measurement-accuracy claim from successful arithmetic. It is not a decision output.

## 8. Validity domain

One full physical boundary, one declared conserved elemental measurand, one positive-duration interval,
two endpoint stocks and integrated nonnegative nominal mass totals. Element symbols are validated for
case/shape, not looked up or chemically interpreted. The completeness declaration is conditional input;
its truth is not independently audited. `inventory` and `flowsheet` closure is exact, with no measurement
tolerance or error-model adjustment. No sequence continuity, as-of availability or authority-ledger check is inferred.
The flowsheet is restricted to conservative mechanical transfer on the declared dry-matter/H2O basis.
Cycles and held inventory are admitted; reactions, phase changes that alter carrier definitions,
process prediction and estimated recoveries are outside this nominal-accounting interface.
Declared unit stocks must partition the outer inventory without overlap; geometry and source coverage
are conditional declarations rather than an independently audited partition.

## 9. Oracles

Hand-accounted synthetic totals in `inventory/tests.rs`: 10 + 100 = 72 + 8 + 30 kg; the decimal case
0.1 + 0.2 = 0.25 + 0.01 + 0.04 kg; and pulse/drawdown/shutdown/release cases. Perturbing the final stock
by 0.000000001 kg refuses with the signed exact residual. These are known-answer arithmetic checks,
not empirical plant observations. The runnable `inventory_pulse` example cites its own constructed
source schedule and labels every output synthetic.

`flowsheet/tests.rs` and runnable `flowsheet_recycle` construct a mill/classifier recycle with changing
inventories: external dry feed 100 kg, product 80 kg, other outflow 5 kg and stocks increasing 30→45 kg;
external H2O feed 200 kg, product 150 kg, other outflow 20 kg and stocks increasing 60→90 kg; Au feed 1 kg,
product 0.8 kg, other outflow 0.05 kg and stocks increasing 0.3→0.45 kg. Internal dry recycle is 60 kg,
not new external feed. `--hidden-gain` perturbs the shared mill-discharge observation and refuses with
no successful output although the outer account is unchanged. Source mutations, missing zero stocks,
impossible metal-in-water composition, identity order and internal confidentiality have regressions.

## 10. Known gaps

BD-175 now has a nominal conservative plant-flow graph and a joint conditional reconciliation adapter;
process-model prediction and shared cross-domain flow adapters remain. BD-177 now has covariance-aware
reconciliation of fully measured carrier and elemental totals, plus identifiable explicitly unmeasured
streams with measured endpoint stocks (§17), and identifiable unmeasured endpoint stocks (§22),
including cross-element, cross-stream and inventory covariance. Bounded single-boundary multi-period
linear inventory reconciliation is now available (§23). Nonlinear uncertainty propagation,
general R2 temporal/bias models, absolute sensor-bias identification, learned plant error-model
calibration and full P754 reconciliation remain. The bounded matched sampler/reference audit in §26
estimates a differential offset under a supplied covariance; it does not identify absolute sampler bias.
BD-287 now has source-bound, versioned nominal recovery-card evaluation (§18), with declared joint
input populations propagated per realization (§20); report ingestion, source-box qualification,
fitting and calibration remain. BD-313 now has source-bound forward RTD
transport and conditional lag alignment (§19), plus bounded known-kernel noisy inverse reconciliation
(§24), including measured active-opening stock uncertainty and identifiable entirely unmeasured active
opening stocks; kernel fitting, uncertain transport parameters and mixed measured/unmeasured active
openings remain. No real plant fixture, independent source verification, durable receipt decoder, site-format importer,
forecast registration, sequence authority or permission-to-operate claim is supplied. The declared CLI
worksheets expose nominal material conversion, elemental inventory accounting/reconciliation and joint flowsheet reconciliation;
their byte-bound declarations remain Assumed rather than verified plant measurements.
Generic Claim hashes omit some fields; this slice independently checks values and binds admitted
support, representation, UU, supersession and calibration metadata into its receipt.

## 11. Public API

`inventory::{BalanceScope, BalanceValue, MetalBalanceInput, MetalBalanceSummary, MetalBalanceReceipt,
account_interval, INPUT_METRIC, OUTPUT_METRIC, MASS_BASIS, NO_CLAIM}`. `MetalBalanceInput::canonical_tag`
binds typed source projections. `MetalBalanceReceipt::{inputs, summary, claim, digest}` exposes immutable
views. No physical public signature uses bare f64.

`flowsheet::{UnitId, StreamId, UnitKind, UnitSpec, OutflowRole, StreamRoute, StreamSpec, ElementKey,
MaterialAmounts, FlowsheetScope, StocktakeKind, FlowsheetValue, FlowsheetInput, CarrierBalance,
MaterialBalance, FlowsheetSummary, FlowsheetReceipt, account_flowsheet}`. `FlowsheetInput::canonical_tag`
binds the entire typed source projection; receipt accessors expose immutable original inputs and results.

## 12. Proof obligations

PO-UNIT-2: quantities enter as `Claim<MetalBalanceInput>` using exact kg values; `xtask check-claims`
checks public signatures. INV-005 is demonstrated by positive closure and both signs of a nonzero
residual; INV-007 by the label-join/export refusal test. Exact arithmetic establishes no calibration
or reconciliation proof obligation for a real plant.

### 13. Fully measured elemental inventory reconciliation (DESIGN)

`reconciliation::reconcile_inventory` takes the same six `Claim<MetalBalanceInput>` roles plus a
`Claim<InventoryErrorModel>`. The model binds the exact five observation claim IDs, boundary/element/
measurand/interval, a full 5×5 covariance in kg², an explicit unbiased-Gaussian assumption, a global
chi-square rejection threshold, an optional simultaneous normalized-adjustment policy and a kg closure
allowance. Physical public quantities use `Qty<Mass>` and `Qty<SquaredMass>`; test statistics are
dimensionless. The deterministic model envelope describes supplied parameters; the covariance inside
it describes measurement uncertainty. No independent-error assumption or variance is manufactured.

All source admission, source anchors, semantic tags, stale/calibration checks and exact role/time
checks still apply. The adapter retains the exact original imbalance and compares exact source
quantities with their binary64 representations. Conversion loss exceeding the smaller of one-millionth
of a declared sigma and one-fifth of the closure allowance refuses; so does an unrepresentable fitted
adjustment or loss of the original exact residual. Fitted values are never rounded into an exact
`MetalBalanceReceipt`. Full covariance remains present in the composite result; fitted coordinates
must not be interpreted as independent measurements.

`InventoryReconciliationOutcome::Admitted` contains an immutable `ReconciledInventoryReceipt` with
original observations, original error-model claim, result claim and digest. Output evidence meets
every source, confidentiality joins, compatible UU metadata survives, and knowledge is capped at
`Estimated`. The result is a conditional model calculation, not a calibrated observation.
`Rejected` retains the same originals, numerical diagnostics, refusal and digest but exposes no
admitted balance claim. Negative fitted mass rejects with `FMINE-REF-109`; excess global/normalized
discrepancy or domain closure error rejects with `FMINE-REF-101`. Malformed sources or numerically
unresolved covariance/constraints return a refusal without a candidate. No measurement is deleted,
no fitted negative is clamped, and a single balance cannot identify the uniquely faulty instrument.

`examples/reconcile_inventory.rs` declares synthetic observations [10,100,72,8,31] kg and diagonal
variances [1,4,1,1,9] kg². It obtains a -1 kg original residual, chi-square 0.0625, and fitted totals
[10.0625,100.25,71.9375,7.9375,30.4375] kg. Replacing closing stock by 50 kg produces chi-square 25
and rejection against the explicitly illustrative threshold 9. The example prints both outcomes.
`reconciliation/tests.rs` independently checks these weights and full covariance, correlated errors,
gross-error rejection, a negative candidate, exact-to-float precision loss, source/model tampering,
scoped observation identities and participation of model evidence/confidentiality.

This is plan §20.3's fully measured linear R1 slice using `fmine_numerics::reconciliation`; it does not
claim a real plant fixture, empirical confidence calibration, latent-state/bias R2 model,
reconciliation of grades as independent extensive totals, or P754 compliance. Joint flowsheet
reconciliation is a separate adapter described in §15. Original source families and receiver-side
permissions remain authoritative.

### 14. Nominal material projection (DESIGN; BD-177/336)

`measurements::project_material` converts Claims over one full physical material and time into exact
`MaterialAmounts`: all non-water dry matter, H2O and total elemental kilograms. Source masses explicitly
declare kg or metric tonnes; dry-basis assays declare mass fraction, mass percent or grams per tonne.
Two exclusive routes are admitted: dry mass plus explicit water mass, or wet mass plus wet-basis moisture
(H2O / wet mass). Missing water never defaults to zero. An instant may identify a stocktake. Assays refer
to all non-water dry matter, including dissolved residue; separated-solid, partial or speciated assays
cannot acquire that meaning through this arithmetic. H/O refuse because their total elemental content
would require an explicit water-stoichiometry model. Fractions outside the physical domain, overlapping
elemental assay identities, incompatible supports, conflicting routes and unrepresentable arithmetic refuse.

The immutable receipt retains original Claims and declared units. Source semantic tags and admitted
envelopes participate in its digest; evidence meets, confidentiality joins and compatible UU scenarios
survive. Every output is nominal arithmetic. No variance, independence, Gaussian law, measurement
accuracy, recovery or uncertainty interval is inferred from multiplying a mass and an assay.

FACT (constructed unit tests in `measurements/tests.rs`): 2.5 dry tonnes at 4 g/t Au and 2% Cu produce
0.01 kg Au and 50 kg Cu. A 1,000 wet-tonne input at 8% wet-basis moisture and 0.6% dry-basis Cu produces
920,000 kg dry matter, 80,000 kg H2O and 5,520 kg Cu. The BD-336 monthly example preserves its 25,000 kg
Cu imbalance; projection does not reconcile it. Tests cover declared unit equivalents, metadata and
source mutations, input-order determinism, exact overflow and physical/support refusals.

`fmine plant project --input tests/plant/material_projection.toml` exposes this nominal owner. Its
strict worksheet requires an explicit total-element assay basis and whole-material support declaration.
The CLI delegates parsing and presentation to `measurements::worksheet::evaluate(text, source)`, a pure
API that verifies the 1 MiB bound and exact source SHA-256 before constructing the original Claims.
Its `WorksheetResult` preserves the existing JSON schema, exact amounts, refusal details and evidence
labels. Source paths remain provenance; the owner performs no file IO or implicit assay conversion.
Inputs remain Assumed, Internal and uncalibrated; the exact submitted bytes are hashed. Site source
auditing, sampled-support conversion, full P754 qualification and the complete BD-177/336 gates remain open.

### 15. Joint conservative-flowsheet reconciliation (DESIGN; BD-149/175/177)

`flowsheet::reconciliation::observation_order` admits the original complete graph and returns a
canonical source-bound coordinate order. `reconcile_flowsheet` uses one full kg² covariance over
all dry-matter, H2O and elemental stream/stock quantities. `ObservationKey` binds the exact source
ClaimId, transfer or endpoint stock location, and channel. The error-model Claim binds the declaration,
scope, complete ordered keys, explicit unbiased-Gaussian assumption, gross-error policy and one kg
closure allowance for every channel. No block-diagonal or independent-error assumption is supplied.

Every unit/channel contributes a conservation row. Internal streams share a single observation at
both endpoints, including recycles; no redundant outer-boundary row enters the solve. The existing
`fmine_numerics::reconciliation` owner fits the fully measured graph under its 128-coordinate and
64-independent-row bounds. Exact source admission is shared with the nominal graph. Exact-to-binary64
conversion and closure checks refuse loss that exceeds the declared measurement/precision budget.

The immutable receipt retains originals, the error model, fitted amounts, adjustments, full posterior
and adjustment covariance, original exact unit residuals, fitted residuals and discrepancy diagnostics.
External opening/feed/product/other/closing totals are projected with their full cross-channel and
cross-role covariance. A separate whole-boundary audit checks aggregate closure and precision.
Each nominal and fitted role total also receives an independent exact precision check, with one-fifth
of its channel tolerance, so equal opening/closing rounding losses cannot cancel in the residual.
Fitted negatives, physically impossible elemental composition and declared gross-error failures keep
the originals and numerical diagnostics but expose no admitted balance Claim. Arithmetic never plugs
a stream, deletes an observation or turns a fitted float into an exact nominal balance receipt.

Evidence meets all sources, confidentiality joins, compatible UU scenarios remain, and output knowledge
is capped at Estimated. The graph remains conservative on the declared non-water/H2O carrier basis.
This fully measured API requires every observation. Section 17 adds explicitly unmeasured streams
with measured stocks. Missing-stock and correlated systematic-bias inference, chemical conversion,
process prediction, error-model calibration and empirical P754 qualification require separate models.

FACT (constructed known answers): `examples/reconcile_flowsheet.rs` fits a two-unit recycle with
27 coordinates, six constraints and correlated dry feed/product errors. Its global statistic is 32/133;
opening-stock variance is 550/399 kg². `--gross-error` refuses before any successful stdout.
Graph tests include an independent two-metal correlated stocktake solution and cases whose
exact aggregate closes but binary64 loses 1 kg, including equal losses in opening and closing totals.
Existing exact-flow receipt identities remain unchanged. These constructed oracles do not establish
real plant calibration or P754 qualification.

`fmine plant flowsheet --input tests/plant/flowsheet_reconcile.toml` exposes this owner through a bounded,
byte-bound worksheet. The input explicitly supplies topology, all extensive kg coordinates, temporal
supports, every covariance pair and per-channel tolerances. The output preserves the full graph, original
Claims and model, fitted covariance, unit/outer diagnostics and admitted or rejected receipt identity.
Worksheet declarations remain Assumed, Internal and uncalibrated.

DESIGN: `flowsheet::worksheet::parse` owns the pure measured and unmeasured worksheet admission.
It preserves original tokens, line locators, source Claims and explicit covariance declarations.
The CLI retains bounded file reads and response rendering; the existing reconciliation owners evaluate
the parsed model. The same admission selects v2 endpoint-stock support before later field refusals.

### 16. Lot-to-stream projection with first-order covariance (DESIGN; BD-151/155/177)

`raw_measurements::project_transfer` accepts an explicitly complete, nonoverlapping lot population
for one physical stream and interval. Each PlantLot supplies exact wet kg M, water/wet-mass fraction w
and every total dry-basis elemental fraction g. A named, matched moisture/assay dry state binds every
source. The declaration must identify moisture as H2O and assays as covering all non-water matter.
Drying mass loss alone establishes neither assumption. H/O assays require a separate water-composition
model and refuse here. This is distinct from `measurements`' single-material nominal unit conversion.

Each lot contributes exact D=M(1-w), W=Mw and E=M(1-w)g before any aggregation. Aggregate dry grade is
sum(E)/sum(D), never an average of assays or a product of separately averaged moisture and grade.
Missing roles, conflicting bases/times/supports, impossible fractions, duplicated elements and exact
overflow refuse. Every declared element is present for every lot; no missing value becomes zero.

A separate `RawTransferErrorModel` Claim binds the declaration and canonical observation IDs,
dimensioned mass/fraction standard uncertainties, and a full dimensionless correlation matrix including
cross-lot and cross-channel terms. All coefficients, including zero correlations and uncertainties,
are explicit. Correlation is finite, exactly symmetric, positive definite and unit diagonal; singular
raw correlations need a lower-dimensional declaration. The source must accept first-order applicability.
Exact derivatives are formed before conversion, preserving small 1-w values near complete moisture.
The shared numerical owner propagates J diag(sigma) R diag(sigma) J' into full extensive kg² covariance;
nonzero numerical range loss refuses. Output covariance may legitimately be singular.

The immutable `TransferProjectionReceipt` retains original sources, the error model, exact extensive
amounts/aggregate grades, channel order, covariance and full-envelope digest. Evidence meets all sources,
confidentiality joins and knowledge is capped at Estimated. Its nominal `Claim<FlowsheetInput>` uses
the projection Claim as its parent, preserving the moisture/basis/model provenance into the graph.
The approximate covariance does not automatically become a Gaussian WLS model. f(x) is not asserted
to equal E[f(X)], and this method supplies no nonlinear confidence bounds or empirical calibration.
First-order propagation follows [NIST TN1297 Appendix A](https://www.nist.gov/pml/nist-technical-note-1297/nist-tn-1297-appendix-law-propagation-uncertainty).

FACT (independent constructed example): `cargo run -p fmine-plant --example raw_lot_transfer` combines
100 kg at w=0.1 and g=0.01 with 200 kg at w=0.2 and g=0.02. Totals are 250 kg dry matter, 50 kg water
and 4.1 kg Cu, giving 1.64% aggregate dry Cu. With sigmas [1 kg,0.01,0.001] per lot, weight correlation
0.5 and explicitly zero remaining off-diagonals, covariance in [D,W,Cu] order is
[[7.17,-4.62,0.1217],[-4.62,5.07,-0.0842],[0.1217,-0.0842,0.035881]] kg².
Tests independently check this full matrix, near-one moisture derivatives, direct use by the existing
exact graph, source/basis/model refusals, numerical range and provenance/confidentiality retention.
Nominal quantities are Exact; covariance arithmetic is DeterministicPerIsa.

`fmine plant transfer --input tests/plant/raw_transfer.toml` exposes this owner through a strict,
byte-bound worksheet with explicit whole-lot declarations and every raw uncertainty/correlation.
The output preserves original observation tokens, canonical model binding, exact aggregate totals,
full first-order covariance and the parent-linked nominal transfer. It does not automatically adopt
that approximate covariance as a Gaussian reconciliation error model.

The optional dry-mass bridge (DESIGN, BD-155) requires a common planning moisture fraction and
an independent reference wet weight with identical physical support for every lot. It reports
the exact signed change from applying each measured lot moisture, followed by the signed
change from substituting each reference wet weight. The source-bound reference values are
declared inputs. The bridge leaves the nominal transfer and its first-order covariance separate.

### 17. Explicitly unmeasured flows (DESIGN; BD-149/175/177)

`flowsheet::reconciliation::unmeasured::reconcile_unmeasured_flowsheet` accepts the original graph
Claims and a separate `Claim<UnmeasuredFlowModel>`. The model binds the complete topology, scope,
canonical measured `ObservationKey`s, explicitly unmeasured stream IDs, full covariance of genuine
observations, Gaussian assumption, diagnostic policy and per-channel closure allowances.
`observation_order(inputs, &unmeasured_streams)` supplies the admitted measured ordering.

All carriers and elements of each named unmeasured stream are inferred together. Opening and closing
stocktakes for every unit remain measured. Missing stocktakes, undeclared omissions and a stream
supplied as both measured and unmeasured refuse. The original exact and fully measured entry points
retain their complete-observation requirements. No observation, variance or prior is supplied for
an unmeasured quantity.

The shared `fmine_numerics::reconciliation::partial` owner solves measured/latent GLS. Independent
measured stock coordinates support the measured-row covariance; the latent incidence must have full
column rank. Ambiguous unmeasured cycles, parallel unknown outlets and excess unknowns refuse
`FMINE-REF-104`. Bounds are 128 total measured/inferred coordinates and 64 unit/channel rows.
An internal inferred stream uses one coordinate at both endpoints.

The immutable admitted or rejected receipt retains original Claims, the model, measured adjustments,
full joint covariance in measured-then-inferred order, and source-bound diagnostics. Observed
contributions are distinguished from complete balance residuals. External totals involving an
unmeasured stream have no observed total; fitted totals retain full covariance and independent
precision/closure audits. Negative or impossible fitted compositions and gross-error failures expose
no admitted Claim. Evidence meets, confidentiality joins and output knowledge is capped at Estimated.

Redundancy is the number of unit/channel rows minus identifiable unmeasured coordinates.
`GrossErrorDiagnostic::NoRedundancy` explicitly supplies no gross-error test when this is zero;
a uniquely inferred flow does not establish that the measurements passed such a test.
The determinism class is DeterministicPerIsa. Missing-stock state estimation, temporal/bias R2
learning, bilinear grade/tonnage fitting, chemical conversion and empirical P754 qualification remain
outside this slice.

FACT (constructed known answers): unmeasured tails in a two-unit recycle infer 5.4 kg dry matter
with variance 4.2 kg², feed/tails covariance 0.4 kg², chi-square 0.2 and three redundant constraints.
`cargo run -p fmine-plant --example reconcile_unmeasured_flowsheet` infers product quantities
[30 kg dry matter, 15 kg H2O, 0.6 kg Au], variances [8, 2, 0.0008] kg² and dry/Au covariance
0.02 kg² from measured stock drawdown. It explicitly reports unavailable gross-error testing.
`--ambiguous` adds a second unmeasured outlet and refuses before successful stdout. Tests cover
these analytical answers, cross-scale correlated errors, observability, physical/policy rejection,
source/model mutation, missing roles and provenance/confidentiality retention.

`fmine plant infer --input tests/plant/flowsheet_infer.toml` exposes this owner through the shared graph
worksheet parser. The separate schema explicitly names unmeasured streams and supplies covariance only
for observed coordinates. The result retains source Claims, the full joint covariance, observed/inferred
distinctions and the explicit availability of gross-error testing. No missing stock or prior is invented.

### 18. Versioned nominal recovery cards (DESIGN; BD-176/287)

`cards::RecoveryModel::compile` admits four separately sourced layers: a test-work card,
an ordered sequence of operational factors, a correction with an optional explicit upper cap,
and an assumed processing route. Every dependent layer binds the exact test-work Claim ID.
Versions, source claims and intermediate values remain in the immutable model and evaluation
receipt. Updating one source requires compiling a new model; an old receipt retains its original
model and inputs.

A card names its circuit, material domain, dry basis and element, declares its valid period and
exact open or closed input bounds, and assigns each variable both a measurand and a numerical
unit. Supported coordinates distinguish grams per dry metric tonne, troy ounces per dry short
ton, dry mass percent/fraction, dry mass ppm, spike-test percent, micrometres and hours.
Evaluation never silently converts a coordinate or treats spike-test recovery as an assay.
Output scale is separately declared as fraction or percent. Exact bounds are checked before
conversion to binary64, including values whose floating-point representations coincide with a
boundary. Inputs require the same scope, complete declared variable set and period-aggregate
support. Physical input domains, failed calibration, stale or mutated source claims, missing
support and nonfinite or out-of-range results refuse.

The bounded formula compiler accepts arithmetic, parentheses, scientific numeric literals,
`exp`/`EXP`, `ln`/`LN` and integer powers from -16 through 16. It resolves declared variable
names once and uses the existing deterministic scalar numerical owner. The compiled program
evaluates on a fixed stack, without reparsing or allocating an expression tree on each call.
Limits are 4,096 ASCII formula bytes, 512 operations, 32 nesting levels, 32 inputs and eight
operational factors. Unknown names, unsupported syntax, domain errors, overflow and destructive
underflow refuse. This is a nominal scalar calculation with `DeterministicPerIsa` classification;
it is not an interval enclosure or a fitted response surface.

The evaluation receipt exposes the raw test-work fraction, the result after each nonnegative
operational multiplier, the result after the signed additive correction, whether the explicit cap
applied, the final recovery fraction and the selected route. Corrections use fractional units
(`0.02` means two percentage points). A positive raw test-work estimate may exceed one only
when the declared layers produce an admissible final fraction; an explicitly sourced cap can
supply that bound. No implicit clipping occurs. Source evidence, confidentiality, support and
unknown-unknown metadata are combined using the existing plant admission and receipt machinery;
outputs are never promoted beyond `Estimated`.

### Source-bound fitted recovery adjustments (DESIGN; plan §17.3 and §20.5)

`cards::fit::fit_correction` derives a separately versioned additive adjustment from 2 through 256
explicitly aligned historical recovery pairs. A baseline is the uncapped prediction **after** the
ordered operational factors and **before** any correction. Each residual is observed recovery minus
that baseline; the fitted adjustment is the exact unweighted residual mean. The receipt also retains
every residual and the exact descriptive sample variance with denominator `n - 1`. It does not turn
that variance into an uncertainty distribution, standard error, confidence interval or calibration claim.

Each pair has its own Claim, identifier, positive physical interval, availability time, exact fraction
values and explicit uncensored declaration. Observations lie in `[0,1]`; pre-correction baselines must
be nonnegative and may exceed one. Intervals cannot overlap, must lie inside the original card's validity,
and must finish before or at their availability time and the declared evidence cut. The evidence cut
must strictly precede the target interval, which also lies inside card validity. The source explicitly
declares common processing support or residence-time alignment; matching timestamps do not establish
either. Duplicate, incomplete, censored, future, conflicting or overflowing inputs refuse atomically.

The input binds the exact test-work Claim, scope, ordered operational-factor Claims and route Claim.
The output correction carries those identities, the evidence cut, target interval and fit receipt digest.
Both model compilation and `with_correction` enforce the identities; every evaluation enforces future
target support. Taking the fitted correction out of its receipt cannot remove these restrictions.
The original model remains immutable and fully retained. The new signed adjustment and explicitly
declared optional cap replace the original correction and cap; the original offset is never added twice.
Unfitted correction tags and calculations keep their original encoding and behavior.

The existing `plant recovery` worksheet accepts one optional `[[correction_fit]]` with `id`, `revision`,
`method = "unweighted_additive_residual_mean"`, `baseline = "post_operational_pre_correction"`,
`alignment = "same_processing_support"` or `"residence_time_aligned"`, `evidence_cut_ns` and optional
`upper_cap_fraction`. Its target is the worksheet's processing interval. Each `[[correction_pair]]`
supplies `id`, `start_ns`, `end_ns`, `available_ns`, `baseline_fraction`, `observed_fraction` and
`uncensored = "true"`. The nominal correction remains required as the retained original declaration;
simultaneous scenario correction overrides refuse. Successful fits feed the nominal evaluation and
every declared joint scenario, then the existing coupled production and saved-forecast path. JSON retains
the complete original model, raw pair tokens, source Claims, fit summary and applied correction. A kernel
refusal keeps parsed declarations while supplying no fit, recovery or ensemble result.

An explicit `baseline = "evaluated_post_operational_pre_correction"` mode derives each baseline from
the original historical inputs through `cards::fit::observations::derive_pair`. In this mode
`correction_pair` omits and forbids `baseline_fraction`. Each `[[correction_input]]` supplies `pair`,
`name`, `measurand`, `unit` and exact `value`; each declared pair must have precisely all card coordinates.
The original card formula, output scale and ordered operational factors are evaluated on that pair's
interval and the declared top-level scope. Exact applicability bounds, units, measurands, physical support,
card validity and finite numerical range are checked by the same evaluator as nominal recovery.
The original correction, cap and fitted future-use interval are excluded from this historical baseline
arithmetic; all original model layers and their complete source envelopes remain retained as evidence.

The computed binary64 baseline is represented exactly as a rational, with no decimal rounding before
residual fitting. This is exact representation of a numerical result, not a symbolic formula evaluation
or proof of measurement accuracy. Representation or rational fit arithmetic outside the supported range
refuses. Each derived pair binds the exact test-work, ordered operation and route Claims; attempting to
fit it under different model layers refuses. A baseline Claim additionally binds full model, input and
observation envelopes so source metadata remains represented in downstream pair and fit identities.
`correction_fit_result` retains the actual evaluated input Claim, every derived pair receipt, baseline
Claim, original input and observation Claims, and test-work/operational intermediates. Parsed historical
inputs remain visible after a kernel refusal. Supplied-baseline and no-fit paths retain their prior
canonical encodings and output shapes. Coupled production and saved plant forecasts use this same path;
offline verification re-evaluates the retained historical inputs without reopening their original files.

Known-answer controls cover exact residual moments, replacement without double counting, source/version
identity, future-only reuse and typed refusals. Actual CLI controls cover fitted physical output, independent
source edits with an unchanged mean, explicit cap replacement, nonlinear historical inputs, exact binary64
representation, model-binding refusal, retained-source forecast replay and atomic failure. These are
synthetic controls: historical inputs, observations, supplied baselines and alignment remain declared evidence, with no field validation,
automatic card promotion, empirical probability calibration or operating authority.

### Executable source-unit illustrations

```sh
cargo run -p fmine-plant --example process_recovery_cards
cargo run -p fmine-plant --example process_recovery_cards -- --wrong-unit
```

The example retains the Carlin, Cortez and Juniper Mega formula transcriptions already recorded
in corpus C2 section 3.4 (E171), including their different numeric input units and output scales.
Carlin retains its printed `0.029167` factor; this is not substituted for an exact statutory unit
conversion. Cortez explicitly selects the no-arsenic-impact regime. Juniper Mega's logarithmic
expression is interpreted as a fractional output despite its source heading. The original
technical reports have not been requalified by this example. All validity boxes, time intervals,
input claims, operational factors, corrections, caps and routes are authored illustrations,
classified `Assumed`; none establish plant applicability.

The normal command evaluates nine cases before emitting output. The wrong-unit variant refuses
with `FMINE-REF-107` and empty stdout. Thirteen tests include independent 60-digit Decimal
known answers for all three equations, exact boundary and unit/measurand checks, strict spike-test
bounds, four-layer intermediate values, explicit caps, source/version retargeting, metadata
retention, parser bounds, physical domains and mathematical refusal paths.

This completes typed nominal card evaluation, not all of BD-287. Report ingestion, source-box
qualification, parameter estimation, empirical uncertainty/covariance, forecast calibration,
automatic route selection and plant control remain outside this contract.

### 19. Throughput-volume residence time and lag alignment (DESIGN; bounded BD-313)

`rtd::propagate` admits a source-bound, equal-active-tank model, every initial tank inventory,
a declared nonexchanging dead stock and a complete contiguous feed history. Dry matter, water and
declared total elements are extensive channels. The caller explicitly assumes that all channels
share one passive transport response and that feed composition is constant per unit slurry volume
within each interval. Missing initial stocks never default to empty or steady state.

The model supports one through 64 active tanks. Bypass is a fraction of total slurry flow:
`Q_train = (1 - bypass) * Q_total`. Active volume is `(1 - dead_fraction) * V`. At constant
flow, active-path mean residence is active volume divided by actual train flow; the plan's
`V_active / Q` notation therefore uses `Q_train`. Bypass reduces flow through the train as
well as carrying its own immediate outlet. Dead stock remains present but does not exchange.

Propagation advances in cumulative throughput volume. Shutdown retains all stocks; changing the
duration of an interval with the same integrated volume does not silently reuse an old clock-time
kernel. Flow-domain admission applies to each observed interval mean. Integrated volume and elapsed
time do not establish pointwise bounds on unobserved within-interval flow excursions. The propagation
uses cumulative throughput volume under the declared fixed-kernel and constant-composition-per-volume
assumptions.

Positive Erlang/Poisson weights compute both retained inventory and integrated outlet independently.
Outlet is never filled from a balance remainder. All channels reuse the same transition weights.
Long intervals are subdivided into analytic steps of at most 32 single-tank turnovers; global limits
are 4,096 observed intervals and 65,536 kernel steps. Numerical range failure, exhausted work or
cancellation refuses the complete operation without a partial success receipt. At fixed tank and
channel counts the work and receipt storage grow linearly with interval count; the implementation
does not construct a dense whole-history convolution matrix.

Each interval records original feed-source identity, opening stock, incoming masses, bypass,
tank discharge, total outlet, closing stock and independently calculated conservation residuals.
The receipt additionally retains final individual tank stocks, dead stock, whole-window closure,
source claims and the source-envelope digest. Exact source masses are admitted through the existing
flowsheet amount validator, with explicitly bounded nominal conversion and channel-specific closure
allowances. Outputs preserve evidence, confidentiality and unknown-unknown metadata and cannot
exceed `Estimated`. This is `DeterministicPerIsa` nominal transport, not an uncertainty enclosure.

### Separate conditional recovery comparison

`rtd::recovery::compare_recovery` accepts a transport receipt, a source-bound declaration and
complete tail-element observations for its intervals. The declaration must bind that exact
transport Claim and element and state the delay-then-separation hypothesis, complete tail
population and the accounting assumption that all non-tail metal is recovered.

Under that hypothesis, observed tail metal is compared with transported feed-equivalent metal.
The receipt retains both the lag-aligned ratio and the ordinary same-interval ratio, together
with original tail sources and the immutable transport receipt. Zero denominators remain undefined;
a positive tail mass with no corresponding transported metal refuses. Tail mass exceeding aligned
metal also refuses. These transport inventories are passive feed-equivalent inventories; they do
not assert actual reactive CIL gold stocks or infer a spatial recovery process inside the tanks.

```sh
cargo run -p fmine-plant --example rtd_shift_pulse
cargo run -p fmine-plant --example rtd_shift_pulse -- --slow-shifts
cargo run -p fmine-plant --example rtd_shift_pulse -- --outside-flow
```

The GB-41 illustration supplies four independent literal tail observations from a separate
75-digit Decimal integration of the eight-tank Erlang pulse. Same-interval recovery appears as
95.932746025%, 81.703370314%, 76.201535391% and 83.198456772%; lag alignment returns the constructed
88% in every interval. Stretching alternating intervals retains the volume-based answer.
The outside-flow variant refuses with `FMINE-REF-203` and empty stdout.

Eight tests cover independent one-/two-tank solutions and the eight-tank pulse, channel
conservation, physical bypass, dead stock, complete bypass, shutdown, throughput-clock equivalence,
interval composition, source mutation, missing observations, conversion/domain refusal and
bounded work/cancellation. Together with §18 and existing plant tests, the actual plant library
passes 111 tests and all-target Clippy with warnings denied.

This is known-kernel forward transport and conditional lag alignment. The separate inverse owner in §24
adds conditional measurement-error inference. RTD fitting, mixed residence/reaction kinetics, empirical kernel qualification and recovery-card
calibration remain unimplemented. BD-313 remains open.

### Declared residence-time worksheet (DESIGN; BD-313)

`rtd::worksheet::evaluate` exposes §19's forward transport and optional separate recovery comparison
through strict `fmine.plant-rtd.v1` declarations. It is a pure parser/evaluator/renderer; the CLI owns
bounded file reads. `fmine plant rtd --input <worksheet.toml>` accepts one total elemental measurand plus
dry matter and water. Model dimensions, units, flow validity, work limits, every opening tank and dead
inventory, and complete contiguous feed intervals are explicit. Source bytes, their SHA-256, original
numeric tokens and admitted Claims remain in the receipt. A complete optional tail population must bind
the same intervals and declare all delay-then-separation assumptions; any recovery failure refuses the
entire operation without a successful transport receipt. Zero recovery denominators remain undefined.

Inputs remain Assumed, Internal and uncalibrated. JSON retains all three conservation channels, interval
and whole-window residuals, final inventories and both ordinary and lag-aligned recovery. The adapter
introduces no RTD fitting, inverse deconvolution, reactive-stock inference or plant qualification.
`xtask/tests/plant_rtd.rs` supplies independent one-tank and eight-tank pulse checks, bypass and
dead stocks, shutdown, changed clock durations at fixed throughput, atomic refusal and source identity.
The synthetic examples are `tests/plant/rtd_one_tank.toml` and `tests/plant/rtd_shift_pulse.toml`.

### 20. Joint recovery populations (DESIGN; plan §17.4, bounded BD-176/182)

`cards::RecoveryModel::evaluate_ensemble` propagates a `Claim<RecoveryPopulation>` through the
same compiled four-layer recovery model used by nominal evaluation. Each of 1–256 named scenarios
contains an exact positive probability and its original `Claim<RecoveryInputs>`. Every scenario
must supply the complete simultaneous processing-blend coordinates, units and measurands. All
scenarios share the same physical interval and the card's circuit, domain, dry basis and element.
The probabilities sum to one exactly; they are probabilities of alternative states, not weights
for physically blending lots or periods. Their source declaration remains distinct from each
scenario's input source. IDs preserve joint realization identity for downstream joins.

Every member passes the existing exact domain, source, time, version, physical and numerical
admission before any ensemble receipt is returned. One failed member refuses the whole population;
no probability mass is discarded, normalized or replaced with the nominal blend. No independent
coordinate draws, Gaussian approximation or stochastic sampling is inferred. Ordered operational
factors, corrections and explicit caps are applied separately in every realization before moments
are computed; a cap on the mean is not substituted for the mean of capped recoveries.

The immutable `RecoveryEnsembleReceipt` retains the compiled model, original population Claim,
canonical ID-ordered member receipts, result Claim and digest. Every member retains its complete
original inputs, source/version layers, intermediates and cap status through `RecoveryReceipt`.
The typed summary reports the weighted mean, population variance in squared recovery fractions,
minimum, maximum, P10/P50/P90 and exact probability of explicit cap application. Quantiles use the
inverse empirical CDF with exact cumulative probabilities, including exact boundary ties; there is
no interpolation. A nonnegative shifted compensated mean and a centered compensated second pass
avoid cancellation for constant populations and small spreads. Lost numerical range refuses.

The output uses `Representation::EnsembleSummary`, with evidence met across the population and
all member evaluations, confidentiality joined, compatible UU terms retained and knowledge capped
at `Estimated`. Sources and parents remain traceable through every member. Input envelopes and
typed values participate in canonical population identity; declaration permutation preserves
the result Claim and receipt digest. Fixed reduction order makes evaluation `DeterministicPerIsa`.
`to_json()` and `to_markdown()` expose the complete weighted results without printing; the nominal
`RecoveryReceipt::result_json()` is shared by individual and ensemble adapters.

The existing `plant recovery` worksheet accepts optional named scenario probabilities and complete
scenario input sets alongside its nominal processing inputs. Without scenarios its nominal schema
and output remain unchanged. `cards::worksheet::evaluate` admits the bounded source bytes, verifies
their SHA-256 anchor and preserves submitted numeric tokens, versioned source Claims and parsed
declarations even when the recovery kernel refuses. The CLI performs bounded file IO and constructs
the response envelope; kernel rendering retains exact normalized probabilities and inputs.

Known-answer tests use authored finite populations, not plant measurements. For `R(g)=g²/4` at
`g={0,2}` with equal probabilities, mean recovery is 1/2 and variance is 1/4, while the card at
mean input returns 1/4. For `R(x,y)=xy`, paired `{(0,0),(1,1)}` gives mean 1/2 and anti-paired
`{(0,1),(1,0)}` gives zero despite identical coordinate marginals. With recoveries `{0.6,1.2}`
and an explicit cap of 0.8, mean recovery is 0.7 and cap-event probability is 1/2. Tests additionally
exercise exact weighted-quantile boundaries, very rare states, small nonzero variance, canonical
identity, source metadata, malformed weights and refusal of any incompatible member.

These are conditional probabilities under a user-supplied finite population, explicitly marked
uncalibrated. Neither population completeness in reality nor fitted test-work parameter distributions, fitted
likelihoods, empirical recovery calibration, sample-to-blend transfer, forecast registration or
operating permission is established. Authentic source and prospective outcome gates remain open.

### Paired conditional correction layers (DESIGN; BD-176/181/182/287)

`RecoveryModel::evaluate_ensemble_with_corrections` additionally admits a
`Claim<RecoveryCorrections>` binding the exact input-population Claim and a complete
scenario-to-correction map. Every state replaces the nominal signed additive correction and explicit
cap with its own sourced `RecoveryCorrection`. The test-work formula, compiled program,
operational factors and route stay common. Scenario IDs preserve dependence between blend inputs,
corrections, grinding and production; probabilities still come from the original joint population.
There is no independent cross product, resampling, fitted distribution or fallback to a nominal
correction for a missing state.

The existing recovery worksheet accepts optional `scenario` on correction rows. Exactly one
correction without a scenario remains the nominal layer. If any conditional corrections are present,
each declared scenario needs exactly one; extra, missing, duplicate or unknown states refuse.
Correction target versions, source identity, admissibility and cap bounds are checked before that
state is evaluated, and the final fraction must remain physical. A failed state refuses the complete
nominal-plus-ensemble worksheet, without dropping probability mass.

Member receipts retain their actual correction Claims and exact parameters. JSON and Markdown show
each paired correction; the declaration and retained nominal layer participate in source ancestry,
confidentiality and UU propagation. The old common-correction path keeps its original receipt frame
and rendering; the optional path uses the RCES v2 receipt frame. Production and forecast registration
consume the same corrected member values, and retained-worksheet verification reconstructs the
correction population without opening original source paths.

Independent constructed answers in `cards::ensemble::tests` use `R(g)=g/2` at
`g={0.5,1.5}`: pairing corrections `{+0.25,-0.25}` yields constant recovery 0.5;
reversing them yields `{0,1}` with variance 0.25. An explicit high-state cap of 0.8 gives
mean 0.4, variance 0.16 and exact cap probability 1/2. Production and actual-binary journal controls
cover the paired metal calculation and offline replay. These are declared finite alternatives, not
estimated sampler biases, fitted parameter covariance, empirical calibration or qualified site data.

### 21. Bond grinding energy and throughput (DESIGN; plan §17.3, PO-CRUC-4; BD-176/181)

`grinding::evaluate` evaluates a versioned `Claim<BondModel>` and 1–4096 complete simultaneous
`Claim<GrindingScenario>` rows at one named boundary, circuit, processing blend and positive interval.
Wi and specific energy use kWh per **dry metric tonne**, F80/P80 use micrometres, installed circuit
power uses kW, utilization is a fraction, and throughput uses dry metric tonnes/hour. Physical public
values use `Qty` dimension/basis types. The card records its work-index test basis, including the
declared closing-screen/feed-preparation basis, and a separately declared validity basis. No
sample-to-blend transfer, metric/short-ton conversion or implicit unit conversion occurs.

The conditional equations are `E = 10 Wi (1/sqrt(P80) - 1/sqrt(F80))` and
`Q = installed_power * utilization / E`. A cancellation-resistant equivalent evaluates the size
term for nearby positive sizes. Wi and sizes must be positive and finite, F80 must exceed P80,
power is nonnegative and utilization lies in [0,1]. All five inputs must also lie in their explicitly
declared closed validity ranges. Zero power and/or zero utilization retain positive specific energy
and return zero throughput with an explicit shutdown reason. Physical failures refuse with
`FMINE-REF-109`, extrapolation with `FMINE-REF-203`, and numerical overflow or lost nonzero values
with `FMINE-REF-207`. There is no numerical clamp or inferred circuit-efficiency factor.

Scenario IDs are unique; exact positive probabilities sum to one without normalization. Each row
contains every simultaneous input of the same processing support, preserving dependence between
hardness, size, power and utilization. These are probabilities over alternative states, not physical
blending weights. Every row must be admitted before a receipt exists. Weighted means are computed
**after** evaluating each row; inverse-CDF P10/P50/P90 use exact cumulative probabilities and no
interpolation. Both specific-energy and throughput distributions retain their extrema; shutdown
probability is exact. Statistics describe the declared population, not confidence intervals.

The immutable `GrindingReceipt` retains the model, canonically ordered source scenarios, every
point result, and the derived summary Claim. Canonical value checks and the shared plant admission
guard reject mutated, stale, failed-calibration or incompatible-support sources. Receipt identity
also binds the input envelope fields omitted from generic Claim hashes, including UU terms and
supersession. Evidence is capped by `ModelledUncalibrated` and met with all inputs, knowledge is at
most `Estimated`, confidentiality joins monotonically, and ancestry/anchors remain available.
The summary's scalar `EnsembleSummary` representation describes throughput; specific energy has
separately typed distribution fields. Evaluation and rendering are `DeterministicPerIsa`.

`grinding::worksheet::evaluate(text, source)` supplies a strict pure adapter for
`fmine.plant-grinding.v1`, exposed by `fmine plant grinding --input <worksheet.toml>`.
It checks the actual UTF-8 source bytes against the supplied SHA-256, enforces a 1 MiB bound,
requires every field and unit declaration, and rejects unknown fields/tables or missing scenarios.
Quoted finite numerical coordinates retain their original tokens in `submitted_worksheet`; exact
weights admit plain decimals or rational strings. Model and row Claims carry the original artifact
and source locator. Inputs remain Assumed and Internal. JSON and Markdown retain every input,
declared domain, source Claim, result, probability, units and digest. No failed member is dropped.

Synthetic examples `tests/plant/grinding_bond.toml` and `tests/plant/grinding_joint.toml` have authored
analytic answers: Wi10/F80400/P80100/power1000/utilization0.8 gives E5 and Q160. Equal states with
Wi5 and Wi20 give mean energy6.25 and mean throughput200; evaluating mean Wi12.5 gives128 instead.
Unit tests also cover joint dependence with unchanged marginals, weighted-quantile ties, shutdown,
near-equal size precision against an independently evaluated Decimal result, size scaling, source
mutation, taint, envelope binding, malformed populations, numerical failure and strict source parsing.

This is a conditional energy-limited estimate. It establishes no actual plant throughput, empirical
validity, grinding-circuit correction, other bottleneck, calibration, frozen forecast, ledger authority
or operating permission. BD-181 still needs actual prospective registration and outcomes; this slice
does not assert that the broader process-card or uncertainty-propagation gates have passed.

### 22. Unmeasured endpoint inventories (DESIGN; bounded BD-154/177, plan §20.2–20.8)

`flowsheet::reconciliation::unmeasured::quantities::reconcile_unmeasured_quantities` extends the
same partial GLS owner to explicitly unmeasured opening or closing inventories. Its separate
`Claim<UnmeasuredQuantityModel>` names unknown `ObservationLocation`s: transfers, or a unit and
endpoint kind. `observation_order_for_quantities` admits only genuine observed coordinates.
There is no observation Claim, observation timestamp, covariance row or prior for an unknown stock.
The model binds the reporting interval, complete topology, unknown locations, source order and
error policy. Separate metrics and canonical frames preserve the existing flow-only receipt format.

All dry matter, H2O and declared elemental masses of an unknown stock are inferred together.
Opening inventory has coefficient +1 in its unit balance; closing inventory has coefficient −1.
At least one endpoint must remain observed for every unit. Both endpoints unknown have dependent
columns, so the balance cannot identify their levels and refuses `FMINE-REF-104`. An unknown stock
and an unresolved unknown discharge also refuse; the owner never supplies a balancing plug.
Missing undeclared stocks still refuse, as do contradictory measured/unknown locations, unknown
units, wrong measured endpoint times and covariance coordinates that pretend an unknown was observed.
The exact-accounting, fully measured and original stream-only owners keep their existing admission.

The result retains joint covariance among measured streams, inferred streams and inventories.
Shared transfers can therefore induce negative covariance between inferred stocks at adjacent units;
their two contributions cancel at the outer boundary. An outer opening or closing total containing
an inferred stock has `observed_totals_kg = None`, with genuine observed contributions, fitted totals
and full covariance retained separately. Negative or impossible inferred compositions return rejected
diagnostics without clipping or an admitted Claim. `NoRedundancy` remains an unavailable gross-error
test. All original source Claims and the error model participate in receipt identity and evidence meets.

`plant infer` accepts `fmine.plant-unmeasured.v2` worksheets with explicit
`[[unmeasured_stocktake]] unit,kind` rows, where kind is `opening` or `closing`. Existing
`[[unmeasured]] stream` rows can be combined with them. Covariance still covers observed coordinates
only. Results use `fmine.plant-unmeasured-result.v2`; inferred coordinates identify their actual
endpoint and have null `source_claim_id`. Existing v1 worksheets retain their streams-only contract.

This single-window conditional estimator supplies no across-period smoothing, latent sensor bias,
stockpile mixing, voxel provenance, leach dynamics or empirical P754 qualification. BD-154 and BD-177
remain open for those broader capabilities and their evidence gates.

### 23. Multi-period inventory trajectories (DESIGN; bounded BD-154/177, plan §§20.2–20.3, 20.8)

`trajectory::reconcile_trajectory` jointly estimates one conserved total elemental measurand in kg
inside one complete physical storage boundary across 2..32 contiguous periods. Each period's total
inflow and outflow is either a genuine observed Claim (including explicit zero totals) or a source-bound
`UnmeasuredInflow`/`UnmeasuredOutflow` declaration with no numeric mass. Every boundary stock is either
one genuine stocktake Claim or explicitly declared unmeasured. The same stock coordinate is used as
closing inventory of one period and opening inventory of the next; no second observation, fake
timestamp, covariance row, prior or balancing plug is created for a latent stock or flow.

The source-bound population declares the full scope, strictly increasing shared endpoints, completeness
and unmeasured states. `trajectory::observation_order` admits source identity, elemental mass basis,
exact physical time, support, evidence and usability before defining the full measurement covariance.
`Claim<TrajectoryErrorModel>` binds the exact population and ordered source Claims, complete covariance
including cross-period errors, named error basis, unbiased Gaussian assumption and diagnostic policy.
The existing linear/partial GLS owners solve all period balances simultaneously. An entirely unmeasured
stock trajectory has an unidentifiable common offset and refuses `FMINE-REF-104`. An interval with
both inflow and outflow unmeasured identifies only their difference and also refuses `FMINE-REF-104`.
The joint solver refuses any remaining rank deficiency, including unknown transfer totals that cannot
be separated by the available surveys. No rank is repaired. Coordinate order is measured stocks,
inflows and outflows, then unmeasured stocks, inflows and outflows, chronologically within each group.

`TrajectoryOutcome` retains immutable original Claims and the error model, every measured and inferred
estimate, full measured/latent posterior covariance, adjustment covariance, correlated normalized
adjustments, exact observed conservation contributions and fitted period residuals. A later stocktake
can change earlier inventory estimates and their covariance by creating a new retrospective receipt;
the earlier result is never mutated or represented as a forecast that knew that later observation.
Gross-error or negative-physical-state rejection retains the entire fitted candidate and a rejected
receipt digest, with no admitted Claim. Zero residual degrees of freedom is `NoRedundancy`, with no
available chi-square test, not a passed quality test. Source envelopes, support, UU, supersession,
calibration metadata, assumptions, numerical diagnostics and rejection all participate in identity.

`plant trajectory --input FILE` consumes the pure `trajectory::worksheet` owner. Schema
`fmine.plant-trajectory.v1` requires `[[period]]` integrated inflow/outflow rows, `[[stocktake]]` or
`[[unmeasured_stocktake]]` rows for every boundary, and every unordered `[[covariance]]` pair for genuine
observations, including explicit zero cross terms. Keys are `stock/<instant>`,
`inflow/<start>/<end>` and `outflow/<start>/<end>` in integer nanoseconds. Exact submitted UTF-8 bytes
are SHA-256 bound before parsing. Work is bounded to 1 MiB, 32 periods, 97 fitted coordinates and
32 conservation constraints before dense numerical allocation. The original worksheet, source Claims,
conditional stock standard deviations, all fitted flow coordinates and complete joint covariance appear
in the versioned JSON result; Markdown exposes the trajectory, adjustments and investigation diagnostics.
Worksheet inputs remain Assumed, Internal and uncalibrated.

The additive `fmine.plant-trajectory.v2` worksheet permits the exact string `"unmeasured"` for an
`inflow_kg` or `outflow_kg` total. Missing fields still refuse; a latent total must have no covariance
row. A result with absent flows uses `fmine.plant-trajectory-result.v2`, exposes `inferred_flows` with
null observed mass/source, its explicit declaration Claim ID and conditional variance/standard
deviation, and uses PTRR frame version 2. New declaration tags use PTIN frame version 2; existing
population, measured input, error-model and v1 receipt encodings remain unchanged. Markdown separates
inferred totals from genuine observations. Independent affine-map tests cover every joint covariance
entry for a missing inflow and stock with correlated measurement errors, outflow inference, retained
negative fits, declaration provenance and unidentifiable transfers.

`tests/plant/trajectory_survey.toml` is a synthetic worked example. Independent reduced-closure tests
check the complete covariance with independent and correlated flow errors, retrospective conditioning,
shared endpoints, no-redundancy semantics, source tampering and refusals; actual CLI tests live in
`crates/xtask/tests/plant_trajectory.rs`. This slice does not supply hierarchical measurement biases,
robust likelihoods, stockpile mixing, multiple elemental/carrier channels, voxel provenance, leach
kinetics, empirical state calibration or P754 fixture parity. The broad BD-154/177 gates remain open.

### 24. Known-kernel noisy residence-time inversion (DESIGN; bounded BD-313, plan §17.3)

`rtd::inverse::deconvolve` reconstructs one conserved total elemental feed history from complete
interval-integrated outlet observations and optional genuine feed observations. It reuses the existing
source-bound `RtdModel`, explicit `RtdOpening` and analytic tank transitions. The interval Claims fix
elemental basis, physical interval, total slurry throughput and each observed or explicitly unmeasured
feed. No zero, observation Claim, covariance row or regularization prior is invented for a missing feed.

The causal response matrix is constructed in cumulative throughput volume, retaining the contribution
of every initial tank. `OpeningTreatment::Fixed` conditions on those stocks. The explicit `Measured`
mode includes every active tank's elemental opening stock in the genuine observation population, ahead
of the chronological flows. Its covariance includes every opening/opening and opening/flow pair;
the kernel derives a separate outlet-response column for each tank. Bypass receives its immediate share and reduces active-train flow; dead stock
does not exchange. The numerical owner jointly minimizes the full correlated measurement-error
objective subject to outlet = opening response × opening stocks + feed response × feed. Fixed opening
contributions move to the right-hand side; measured stocks are jointly fitted coordinates. With unmeasured feeds it uses
the existing observable partial GLS solver; otherwise it uses the existing complete linear solver.
The error-model Claim binds the precise kernel, opening, canonical observation order, full covariance,
named error basis, conditional fixed-transport assumption and explicit diagnostic thresholds.

The result retains every original Claim and observation, all fitted opening/feed/outlet coordinates, full
joint measured/latent covariance, adjustment covariance, normalized diagnostics and the complete
response matrices. An independent scalar forward replay of the fitted opening stocks and feeds yields outlet and closing
inventory trajectories, per-interval transport/conservation residuals and whole-window closure.
Negative physical fits and failed gross-error or closure checks retain rejected diagnostics without an
admitted Claim. Rank-deficient inference refuses `FMINE-REF-104`, never a repaired rank. An identifiable
inverse with no redundant observation returns `NoRedundancy`; it has no passed gross-error test. Weak
transfer can produce large conditional uncertainty, which remains visible rather than regularized.

Work is bounded to 32 intervals, 128 fitted coordinates (including at most 64 active opening stocks),
32 constraints and 4,194,304 declared scalar-work
units for response construction plus replay. The supplied kernel-step budget covers both passes.
Cancellation or numerical-range failure returns no partial successful receipt. Inputs and outputs
retain their evidence and confidentiality, with output knowledge at most `Estimated`. Scope, source
envelopes, covariance, diagnostics and any rejection participate in receipt identity.

`fmine plant rtd-infer --input tests/plant/rtd_inverse.toml` exposes this owner through the strict
`fmine.plant-rtd-inverse.v1` worksheet. Each interval declares `feed_kg` as an exact mass or `unmeasured`,
and every outlet must be observed. Every covariance pair for genuine observations is explicit, including
zero cross terms. JSON retains the original worksheet, source Claims, fitted trajectory, full covariance
and investigation diagnostics; Markdown shows the reconstructed feeds, conditional standard deviations
and residuals. The checked-in example is synthetic and does not qualify a real plant response.

DESIGN: `tests/plant/rtd_inverse_opening.toml` uses `fmine.plant-rtd-inverse.v2`, requiring
`fixed_transport = "true"` and `opening_treatment = "measured"` in place of the v1 fixed-opening flag.
Covariance keys `opening/1` through `opening/N` name the measured active tanks. Their original exact
values remain in the opening Claim; fitted values, covariance, adjustments and response columns are
separate output fields. Missing covariance pairs refuse rather than assume independence. Measured
opening alone adds no redundant constraint, and negative fitted stock refuses even when the final
total inventory is positive. Dead stock stays fixed and does not receive a covariance coordinate.
The v2 input emits a v2 result and binds measured-opening semantics in RTIE/RTIR frame version 2;
fixed-opening v1 source/receipt encodings retain their existing ordering and bytes.

Independent one-/two-tank closed forms and explicit GLS formulas are the regression oracles for positive
inverse recovery and full correlated covariance, mixed measured/missing feeds, gross-error and
negative-fit rejection, correlated measured openings, separate tank-stock responses, throughput-clock
equivalence, complete bypass, dead stocks, shutdown, weak
transfer, source binding, work bounds and cancellation. This conditional slice does not fit RTD parameters,
model flow/kernel uncertainty, identify sensor biases, separate transport from reaction,
calibrate recovery cards or establish empirical P754/plant gates. BD-313 remains open for those broader
requirements.

### Explicitly unmeasured active opening stocks (DESIGN; BD-313)

`rtd::inverse::deconvolve_unmeasured_opening` accepts a separate
`Claim<UnmeasuredOpening>` naming the element, boundary, opening instant, active tank count and fixed
nonexchanging dead inventory. It contains no active-stock amount, observation, covariance or prior.
`OpeningTreatment::Unmeasured` adds one latent coordinate per active tank to the same partial GLS
solve used for missing feeds. Only genuine feed/outlet observations enter the supplied full covariance.
The latent order is missing feeds chronologically, then active opening stocks in flow order; the
original declaration, all measured sources, full joint covariance and fitted tank-stock response remain
in the immutable result. `InverseOutcome::opening()` returns an `InverseOpening` source enum with
`specified()` and `unmeasured()` accessors; the existing `deconvolve` entry point remains available.

An unobservable startup history, including complete bypass or more unknown stocks/feeds than independent
interval constraints, refuses `FMINE-REF-104`. No pseudo-observation or regularizer repairs the rank.
Negative fitted stock rejects with the full diagnostic candidate retained. The scalar forward replay
starts from the fitted active stocks and checks each interval and the whole-window elemental balance.
Zero residual degrees of freedom remains `NoRedundancy`, not a passed gross-error test.

`fmine.plant-rtd-inverse.v3` requires `fixed_transport = "true"` and
`opening_treatment = "unmeasured"`. Every active tank is unmeasured; only the explicit `tank = "dead"`
opening row is supplied. Active-opening amounts or covariance rows refuse rather than becoming known
zeros. In the v3 JSON result, inferred opening coordinates have null `source_claim_id` and an explicit
`declaration_claim_id`; Markdown distinguishes them from observed stocks. RTIE/RTIR frame version 3
binds this treatment while the v1/v2 source and receipt encodings retain their previous bytes.

The synthetic `tests/plant/rtd_inverse_unmeasured_opening.toml` declares one tank, observed first feed
10 kg and two integrated outlets. Independent one-tank closed forms identify an initial 2 kg stock and
the unmeasured second feed of 4 kg, retaining all correlations in the resulting 5×5 covariance.
Kernel tests additionally compare a redundant fit against an independently eliminated one-row GLS
system and recover two distinct tank stocks from Erlang survival formulas. These are conditional
known answers; they supply no real-plant validation, uncertain transport parameters or inferred dead inventory.

### Mixed measured and unmeasured active opening stocks (DESIGN; BD-313)

`rtd::inverse::deconvolve_mixed_opening` accepts `Claim<MixedOpening>` with one
`Option<MaterialAmounts>` per active tank. `Some` retains a genuine stock observation; `None` declares
an unmeasured stock without an amount, covariance entry or prior. Both kinds must be present.
`OpeningTreatment::Mixed` uses the same partial GLS and scalar replay as the other inference modes.
Measured stocks enter the genuine observation population in tank order before the chronological flows;
the latent order is missing feeds followed by unmeasured stocks in tank order. Every opening/flow
correlation remains in the supplied full covariance and the fitted joint covariance. Separate response
columns preserve each tank's physical position even when the measured tanks are not a leading group.

The strict `fmine.plant-rtd-inverse.v4` worksheet requires `fixed_transport = "true"`,
`opening_treatment = "mixed"` and a row for every active tank. An unmeasured row contains only `tank`
and `element_kg = "unmeasured"`; measured and dead rows require exact `dry_kg`, `water_kg` and
`element_kg`. Covariance keys `opening/<one-based-tank>` are admissible only for measured tanks.
The `RTIM/1` source declaration binds the complete measured/unmeasured pattern, its genuine amounts,
element, boundary, opening time and fixed dead inventory. `RTIE/4` and `RTIR/4` bind the mixed treatment
without changing v1–v3 source or receipt encodings. `InverseOpening::mixed()` exposes the immutable
original source; inferred JSON coordinates keep null observation-source IDs and a declaration Claim ID.

`tests/plant/rtd_inverse_mixed_opening.toml` is a synthetic two-tank example with measured second stock
3 kg and first feed 10 kg. Independent Erlang equations recover first stock 2 kg and missing second feed
4 kg; kernel regressions compare every entry of the 6×6 covariance with the analytical linear map.
A separate redundant example checks the full GLS posterior and gross-error statistic after analytic
elimination of the unknown stock. Rank deficiency refuses 104; negative fitted mass and gross-error
failures retain rejected diagnostics. Missing stocks never acquire zero observations or priors.
This remains conditional on fixed transport and the submitted error model; it does not infer dead
inventory, qualify a plant response or establish recovery calibration. Broader BD-313 gates remain open.

### 25. Shared-scenario processing production (DESIGN; BD-176/181/182, plan §17.4)

`production::evaluate` joins immutable admitted Bond-grinding and recovery-ensemble receipts with a
source-bound `Claim<ProductionInputs>`. All three populations must have the same unique scenario IDs
and exact positive weights. Their circuit and physical interval must agree. An explicit coupling basis
connects the grinding blend to the recovery material domain and dry state; no physical blending or
sample-to-blend transfer is inferred. Named recovery coordinates must use g per dry metric tonne for
grade and micrometres for product size, and match the production grade and grinding P80 respectively.

Within each shared state, dry tonnes = throughput × scheduled hours, contained elemental kg = dry
tonnes × grade / 1000, and recovered elemental kg = contained kg × recovery. Scheduled exposure is
bounded by the physical interval. Grinding throughput already includes utilization, so it is applied
once. Zero exposure and shutdown states remain in the full population with zero processed mass.
The kernel refuses mismatched populations, inputs, scopes, unsupported units and numerical range loss.
It never multiplies marginal means or substitutes independently sampled combinations.

The immutable receipt retains both complete parent receipts, coupling Claim, every paired state,
conditional weighted means, exact-weight inverse-CDF quantiles and source ancestry. Its output is an
uncalibrated, non-additive Claim with recovered kg as the explicitly named scalar representation.
Evidence and confidentiality can only weaken. Canonical input order is immaterial; a change to any
submitted source bytes, scope or coupling declaration changes source-bound receipt identity.

`production::worksheet` admits the strict `fmine.plant-production.v1` coupling grammar after source
SHA-256 verification and delegates to the same owner. It contains no IO or clock. The declared grade
and exposure retain exact rational values; JSON and Markdown show the complete paired calculation.
The synthetic `production_joint.toml`, `production_recovery.toml` and `grinding_joint.toml` examples
produce 200 dry tonnes, 0.32 kg contained Au and 0.24 kg recovered Au as conditional means. Independent
hand arithmetic and an opposite-dependence control exercise the distinction from the 0.375 kg result
of multiplying marginal means. Tests also cover scope/weight/coordinate refusals, source tampering,
zero states, interval limits, canonical order and evidence preservation.

This is a declared conditional production calculation. It supplies no transport lag, inventory draw,
feedback, payable-metal or monetary conversion, empirically validated model uncertainty, registered
forecast, calibration verdict or operating authority. The broader BD-176/181/182 field gates remain open.

DESIGN: the CLI now exposes this owner as `plant production`, retaining all three source snapshots.
The separate forecast-journal adapter can prospectively register every conditional target value and exact
scenario probability for full marginal-distribution scoring; legacy quantile records retain their meaning.
That upper layer owns clocks, durable history and later scoring. The plant kernel itself remains pure and read-only.
Raw-transfer worksheet parsing and presentation also live with their existing owner through
`raw_measurements::worksheet::evaluate(text, source)`. This pure boundary verifies source size and SHA-256,
preserves existing transfer schemas and rejected diagnostics, and performs no file IO. The CLI wrapper
continues to supply bounded source reads and envelopes; the underlying projection and covariance
calculation, Claims and receipts are unchanged.

### Explicit available feed (DESIGN; BD-176/181/182, plan §17 GB-19)

`production::evaluate_supply_limited` adds a separate source-bound `Claim<ProductionSupply>` to the
same shared-state join. Each state declares available dry metric tonnes of the identical blend and dry
state, with the same exact probability as its grinding, recovery and production inputs. Available feed
must already be present at processing start. The source explicitly adopts curtailment by reducing
exposure at the unchanged operating point; recovery, utilization, grade and P80 are not refitted.

Processed tonnes are `min(available feed, grinding throughput × scheduled hours)` in each state.
Contained and recovered kg and the existing commercial valuation then use those processed tonnes.
Operating throughput retains its capacity meaning, including for the existing throughput forecast
target. Per-state diagnostics separately retain capacity, available and unused dry tonnes, spare
capacity, used scheduled hours, effective production rate over the original scheduled exposure and
whether ore supply, grinding capacity or both bind. Zero supply, zero exposure and shutdown states
stay in the population. Effective rate and used exposure are zero when no material is processed.
An exact supply/capacity distinction below binary64 resolution refuses instead of becoming a tie.

`fmine.plant-production.v2` requires `supply_basis`, `supply_unit = "dry_metric_tonnes"`,
`supply_timing = "available_at_start"`,
`curtailment_policy = "reduce_exposure_at_declared_operating_point"`, and an
`available_dry_tonnes` field in every scenario. The original three-file `plant production` and
`decide production` commands accept it. Source evidence, assumptions and diagnostics are retained in
the v2 result and JPRD frame version 2; existing v1 input, result and receipt bytes are unchanged.
No missing supply, moisture conversion, arrival curve, stock carryover, downstream bottleneck or
rate-dependent recovery change is inferred.

The synthetic `production_supply_limited.toml` example caps each state's available feed at 100 t,
giving 90 t, 0.21 kg contained Au and 0.174 kg recovered Au as conditional means. Independent
kernel tests exercise both binding constraints, ties, zero supply/exposure, shutdown, exact weights,
source/scope changes and confidentiality. The actual command regression compares P80 100 and 144 µm:
the coarser mode wins with unconstrained feed, while the finer mode wins with common 50 t availability.
It verifies the monetary means through the existing valuation and decision owners. These calculations
remain declared and uncalibrated; they do not establish a real mine's ore availability or plant validity.

### Original raw-measurement likelihood with extensive conservation

DESIGN (BD-151/155/177; plan section 20.2): `raw_measurements::balance::evaluate` admits
a byte-bound `fmine.plant-raw-balance.v1` worksheet for one complete conservative mechanical
boundary, one non-H/O element and 2–16 whole-interval streams. Explicit exact endpoint stocks
are fixed conditional inputs. Every stream declares wet kg, water/wet mass and total element/dry
matter, positive raw uncertainties and complete cross-stream/channel correlation, including zeros.

Latent coordinates are extensive D/W/E; raw predictions are D+W, W/(D+W), E/D. The K0 nonlinear
owner minimizes the original full-correlated standardized residual objective under linear
extensive conservation, with analytic derivatives and a physical-domain merit line search.
Input conversion has an explicit numerical budget; a separate final kg audit verifies closure.
Grades are derived after fitting and never reconciled as conservation variables.

Results preserve the complete source text and Claim, scope/interval/dry basis, fixed stocks,
exact nominal imbalance, fitted quantities, standardized residuals/objective, full local kg²
covariance and convergence diagnostics. A declared misfit failure retains diagnostics and a
refusal but no admitted result Claim. Solver failure retains the source and refusal without
inventing a fitted result. Output Claims remain Assumed, Internal and uncalibrated.

The result is conditional and locally stationary. Gauss–Newton tangent covariance is a first-order
approximation, not a nonlinear posterior or confidence region; the objective has no supplied exact
chi-square law. No global optimum, active-inequality solver, missing-sensor inference, bias attribution
or real-plant validation is claimed. The synthetic fixture has independent fit D/W/E=(80,20,8) and
(40,10,2), fixed stock growth (40,10,6), raw misfit 0.818625 and a separately derived tangent covariance.

### 25. Product custody, dual-attested shipment release, Cu speciation and preg-rob cards (BD-179/180/182/288)

- `custody` (`BitwisePortable`, zero bare `f64`): IMSBC concentrate liquefaction gate (`prepare_concentrate_shipment`, refusing missing/stale/above-TML moisture with `FMINE-REF-403`), dual-human-attested shipment release wired to `fmine_authz::human_token::HumanTokenVerifier::verify_dual_attestation` (`release_shipment_with_dual_attestation`, re-checking moisture freshness before consuming tokens, setting `execution_authorized = false` per `INV-002`), append-only hash-chained `DoreVaultLog` with top/bottom pin spread validation, and `audit_refinery_outturn` flagging above-tolerance discrepancies as restricted `InvestigationCase`s.
- `cards::cu_speciation` (`BitwisePortable`, zero bare `f64`): speciation-weighted Cu heap/dump transfer card `TCu_rec = F1·ASCu/TCu + F2·CNCu/TCu + F3_eff·SCu/TCu` (Zaldívar `96/78/40` `E289`, `55%` insoluble-Cu cap `E290`), enforcing processing-support (`G-CRUC-2`, `FMINE-REF-102`), validity-box bounds (`G-CRUC-1`, `FMINE-REF-203`), and explicit priced-UU extrapolation (`FMINE-REF-204`).
- `cards::preg_rob` (`BitwisePortable`, zero bare `f64`): gold-adsorption spike-test preg-robbing card enforcing strict `< 40%` / `< 60%` source feed caps (`E173`/`E175`), optional Raman `CarbonType` covariate, `InputUnit::SpikeTestPercent` (`FMINE-REF-107`), and `render_preg_rob_validity_table`.
- `cards::calibration` (`BitwisePortable`, zero bare `f64`, `BD-289`, `FACT E177`): deterministic lab-vs-plant recovery calibration card (`RecoveryCalibrationCard`, `parse_markdown_lab_vs_plant_table`, `build_recovery_calibration_card`) computing exact rational mean bias, unbiased sample variance, `10^-6`-scaled exact integer-sqrt SD, asymmetric outlier counts (`> +5` / `< -5` pts), printed-diff rounding checks, strictly causal expanding-window coverage (`0..t -> t`), and `RecoveryCalibrationFlag` auto-classification (with synthetic CI proofs and an ignored real-file test reproducing Turquoise Ridge's 71 monthly BTAC-vs-plant lots + 12 missing lots from Table 13-2).

`cards::heap_inventory::estimate_heap_inventory` (DESIGN, BD-183, §20.8, GB-20) returns a conditional
recoverable-inventory Claim for one pad, element and as-of cut. Submit the complete lift population,
exact contained, recovered and lost metal kg, and positive relative weights for joint scenarios with one
ultimate-recovery fraction and first-order rate per day for every lift. Each lift may supply one cumulative
leach-curve observation and its standard deviation in fraction units. The observation must be available
at the cut. The likelihood assumes independent Gaussian measurement error on the admitted fractions.

Ultimate recoverable kg minus exact recovered and lost kg gives each lift's remaining inventory. A
scenario that cannot cover a lift's debits keeps its identity with zero weight. An empty feasible
population refuses. Quantiles use the joint pad totals and therefore retain dependencies between lifts.
The calculation preserves source evidence and confidentiality and reports an Estimated Claim without
calibration. Gaussian likelihood ratios compare predictions directly so shared observation terms
cancel. The prior remains outside the log transform, preserving exact cumulative percentile boundaries
when the feasible scenarios have equal likelihood. Field validation remains BD-264.

`cards::heap_inventory::panel::estimate_heap_inventory_from_panels` (DESIGN, BD-183) accepts a
complete partition of the lift masses and one optional matched interval of pregnant and entering
barren solution flow and grade per panel. The estimator subtracts entering metal from collected
metal in exact milligrams and converts the difference to kilograms. The supplied standard deviation is for
this net quantity and measurement errors are assumed independent. A lift with panel evidence cannot
also use its aggregate leach observation.

Each joint scenario names a fast-path share and mobile-water fraction per panel. The remaining share
arrives after the integrated application flux covers drainage depth times mobile-water fraction. The
likelihood maps both measurement boundaries backward through the declared positive, piecewise-constant
application history and integrates the first-order curve on that mobilization interval. Recorded lift
recoveries and losses determine the inventory debits. This model assumes uninterrupted irrigation and
a matched background solution balance over each measured interval.

`cards::heap_inventory::book::roll_forward_heap_book` (DESIGN, BD-290, GB-20) rolls a declared
opening balance through ordered periods in exact troy ounces. Every row uses the one declared
project-total or attributable basis. A placement contributes either
published recoverable ounces or contained ounces multiplied by a versioned, supplied book
recovery fraction (`R_card`). Production is a separately typed debit. The resulting stock is
recoverable ounces. The calculation carries its own close into the next period and retains the
comparison with any reported close at the caller's explicit rounding tolerance.

Lift and panel model inputs carry the ownership basis already applied to their quantities.
The basis is bound into their source identity and travels with the estimate for BD-264.

The pinned Veladero Table 13-3 replay (E275) opens with the observed 2013 year-end balance and
checks the four subsequent years. It uses the disclosed recoverable placements, so the inferred
physical ultimate recovery does not enter the book formula.

### 26. Matched sampler/reference bias and precision audit (DESIGN; BD-178)

`measurements::sampler::evaluate` admits a source-bound `fmine.plant-sampler-audit.v1` worksheet
with 2–64 distinct matched physical lots, one element/measurand and one explicitly named dry basis.
Assays use exact mass fractions. Both source locators and the matched physical interval are retained
for every pair. Completeness, matched support and a constant additive sampler-minus-reference
difference are explicit assumptions. The full raw observation covariance must be positive definite;
every unordered coordinate pair, including zero cross terms, must be supplied. A reference is never
silently treated as exact or independent of the sampler or other reference measurements.

For exact differences d, the K0 covariance owner computes C = D V Dᵀ. The existing constrained-WLS
owner fits one common difference by imposing d₀ = d₁ = … = dₙ₋₁. This is the GLS estimate
b = (1ᵀ C⁻¹ d)/(1ᵀ C⁻¹ 1), with conditional variance 1/(1ᵀ C⁻¹ 1). Original differences remain
unchanged; valid correlated GLS weights can put b outside their range. A fitted difference outside
the physical interval [−1,1] retains the unclamped diagnostics and refuses (`FMINE-REF-109`) without
admitting a result Claim. No clipping, omitted pairs, variance rescaling or automatic correction of
production observations occurs.

The receipt reports typed offsets and squared-offset covariance, conditional standard error and a
95% normal interval, each pair's residual and declared difference SD, plus the exact descriptive
paired mean and sample variance. Under the declared joint Gaussian error model, residual χ² has
n−1 degrees of freedom. Exceeding the supplied χ² limit retains all source data and diagnostics but
withholds the result Claim (`FMINE-REF-201`). Numerical/covariance failure retains the admitted input
without fabricated diagnostics (`207`). Incompatible units (`107`), physical fractions (`109`),
reused comparison identities (`104`), malformed declarations (`506`) and source-digest mismatches
(`505`) refuse. Exact-to-binary64 conversion is checked against a one-millionth-SD budget.

The receipt binds submitted bytes, scope, error assumptions, source locators, full covariance and
diagnostics. Its optional result is parent-linked, at most `Estimated`, and remains `Assumed`,
`Internal` and uncalibrated. The conditional interval does not establish empirical coverage.
Differential paired dispersion cannot separate sampler precision from reference precision or their
covariance. Absolute sampler calibration, learned error models and site qualification remain open.

The synthetic fixture `tests/plant/sampler_audit.toml` yields C = 10⁻⁶·[[4.5,3.5],[3.5,11]],
b = 9/4250, variance = 149/34,000,000 and χ² = 2/17 by an independent two-pair GLS calculation.
`measurements::sampler::tests` covers these answers, shared-reference uncertainty, signed offsets,
invalid covariance, failed statistical policy, source/support admission and the 64-pair bound.
`crates/xtask/tests/plant_sampler.rs` exercises the registered `plant sampler-audit` command and its
source-preserving success and refusal envelopes. The no-authority flags remain false.

## Finite-SMU geomet coverage (BD-300, bounded export-input slice)

`cards::coverage` consumes a source-bound complete point-valued SMU population and testwork for one
domain, route and primary coordinate. Fixed positive `SmuBlock` dimensions define equal-support units.
Percentiles use equal SMU counts, independently of the exact dry-tonne and contained-metal totals.
Five-percentile inverse-CDF cutpoints coalesce when equal; equal primary values cannot acquire different
coverage states through row order or identifiers. Every required percentile target retains its band
mapping, including the sparse-test 5/25/50/75/95 targets.

Sample support stays explicit and distinct from SMU support. A repeated physical origin adds no coverage
or sample count; conflicting observations for that origin refuse. Recovery intervals produce a hull,
without a standard error, confidence interpretation or automatic transfer to covered ore. Availability,
source digests, physical domains, completeness and the finite work limits are admission requirements.
The immutable receipt binds the source Claim, report and all source metadata.

`plant coverage --input <worksheet.toml>` exposes the report and original source declarations.
The opt-in `plant recovery --input <card.toml> --coverage <coverage.toml>` path checks the selected
coordinate's covered band before admitting a nominal recovery calculation, retaining both source
Claims. A gap remains `OutsideValidity`; a mismatched version, route, scope, unit or time refuses.
Multiple coordinates and scenario ensembles require a separate joint-coverage design.

This finite-export slice does not close BD-240's Strata generation/validation dependency or establish
sample-to-SMU applicability. Worksheets remain Assumed, Internal and uncalibrated; source binding does
not upgrade them to measured or calibrated evidence. The original recovery path is unchanged when no
coverage receipt is supplied.
