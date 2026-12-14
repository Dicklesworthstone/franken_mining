# CONTRACT.md — `fmine-registry`

## 1. Purpose
Parses and validates the canonical TOML registries in `registries/` (`loc_budget`, `workspace_topology`, `lifts`, `units`, `crs`, `calendars`, `refusals`, `verbs`, `sources`, `metrics`, `reserve_replacement`, `table_identities`, `transcriptions`) and verifies 1:1 alignment between `registries/refusals.toml` and `fmine_evidence::CATALOG`.

- **Crate:** `fmine-registry`
- **Layer:** S0
- **Subsystem:** Bedrock
- **LOC budget:** 9,200 planned / 9,200 ceiling
- **Allowed Module Families:** `["books", "calendars", "catalog", "metrics", "parser", "reserve_replacement", "sources", "table_identities", "toml_subset", "transcriptions"]`

## 2. Inputs
Read-only TOML registry files under `registries/` (plus caller-supplied UTF-8 TOML slices for pure parsers). Depends on `fmine-core`, `fmine-units`, `fmine-time`, `fmine-evidence`.

## 3. Outputs
Validated `RegistryCatalog`, `SiteCalendars`, `MetricRegistry`, `SourcesRegistry`, `ReplacementRegistry`, `TableIdentityRegistry`, and transcription agreement projections (no `Claim`s emitted).

## 4. Invariants
- DESIGN (BD-060/BD-061): `metrics` admits cash-cost definitions alongside all-in cost and distinguishes
  by-product credits from mandatory reconciliation deductions. Cost definitions require USD/oz or USD/lb.
  Inherited cost definitions must use the same unit. The bundled copper C1/AISC
  rules name the Q2 2026 issuer reconciliation lines, without embedding issuer amounts.
  Unknown table names and fields refuse at their registry line before a cost rule can be used.
  DESIGN (BD-273): optional `byproduct_credit_location` values are `inside_selling_costs`,
  `separate_line` and `excluded`. The most-specific explicit declaration wins, and conflicting
  incomparable declarations require a descendant override. Co-product allocation accepts
  `excluded` or the legacy definition without this field.
  DESIGN (BD-273). `credit_basis` follows the same most-specific declaration rule. With no
  applicable declaration a cost definition uses `by_product`. The selected policy controls
  the allocation and is bound into the exact cost definition tag.
  DESIGN (BD-273): optional `per_oz_denominator` uses the same inheritance rule.
  `sold` and `produced` apply to the metal and unit declared in the definition. Absent declarations use sold units.
  DESIGN (BD-273): `includes_inventory_adjustments` inherits `"true"`, `"false"` or `"undeclared"`.
  `"undeclared"` overrides a known parent treatment. Register signed adjustment lines with
  `kind = "inventory_adjustment"`.
  Explicit descendant lines and exclusions override ancestor declarations through shared inheritance paths.
  Differing included lines from incomparable parents refuse unless a descendant resolves the item, and
  identical included lines coalesce once. An included line survives an exclusion on an incomparable
  branch, as in the WGC AIC combinations. A cost definition requires at least one surviving line.
- `sources::HtmlSourceRow`, `SourcesRegistry::html_sources` (BD-057/BD-059): optional `[[html]]` rows
  register HTML filings separately from workbook and PDF sources. Required fields are a bare `.html` or
  `.htm` `file`, `release` (`YYYYQn`), HTTPS `url`, registered `url_basis`, calendar `published_at`, cited
  `published_at_basis` (`FACT: ` or `INFERENCE: `), positive `bytes` and lowercase SHA-256. Optional `dir`
  defaults to `corpus_dir` and must be a plain relative path. No PDF page count or workbook kind is accepted.
  Filenames and digests are unique across all three source formats. HTML-only issuer profiles are valid;
  existing workbook and PDF rows retain their previous meanings. Registration identifies source bytes
  and stated publication evidence; runtime extraction independently verifies those bytes and label mappings.
- `metrics::{ReserveMetal, ReserveReplacementRule}`, `MetricRegistry::reserve_replacements`, and
  `MetricRegistry::reserve_replacement` (BD-063): optional strict `[[reserve_replacement]]` rows attach one
  explicit rule to a registered reserve-replacement definition. Metal is `gold` or `gold_equivalent`, the
  window is 1–100 years, the amount unit is `oz`, `koz`, or `Moz`, and the basis is nonempty. The
  `excludes_acquisitions_divestments` field accepts only the strings `"true"` and `"false"` and exposes a bool;
  the shared TOML subset is unchanged. Gold forbids `geo_definition`; GEO requires a registered definition
  in the GEO family. Duplicate rules, unknown fields, missing or mistyped fields, invalid windows/units,
  and wrong-family references refuse. Rules are not inferred or inherited for unconfigured definitions.
  The two existing Barrick definitions explicitly use three years, Moz, and exclusion of acquisitions and
  divestments, with their distinct attributable metal bases. No issuer numeric inputs are registered here.
- `reserve_replacement::{parse_replacement_registry, ReplacementRegistry}`, `ReplacementRegistry::validate`
  (BD-063): strict value-free `[[series]]` declarations link `[[year]]` rows and optional `[[aggregate]]` and
  `[[headline]]` rows. Each annual window is complete and contiguous, depletion sign is explicit, and rows
  are canonically sorted. Quantity, document, period, and basis fields are selectors, not numeric inputs.
  An operand is unique by document, quantity and exact period: annual rows use their declared year;
  aggregate/headline rows use their explicit window. Comparative periods can reuse quantity labels;
  two operands in one period cannot alias the same selector. Direct control:
  `comparative_years_and_aggregate_windows_can_reuse_their_printed_quantity_labels`.
  An approximate headline never supplies an invented tolerance.
- `table_identities::{parse_table_identities, load_table_identities, TableIdentityRegistry, TableIdentity,
  Term, Replacement, CostRate, IdentityKind, TermRole}` (BD-340.S5, BD-063): strict `fmine.table-identities.v1` declarations for source-bound
  PDF arithmetic, without source values. Every identity names its registered document, family, explicit
  kind, total quantity and period, unit, basis, construction and tie convention. Linked term rows
  explicitly name each member quantity, period, sign and role. A roll-forward has exactly one positive opening
  and at least one movement; signed printed values are multiplied by the explicit coefficient. Multi-year
  membership is declared rather than inferred. A quantity can recur across periods. Repeating a quantity
  within the same period, unknown documents/fields, orphan terms, missing periods and invalid signs/roles
  refuse. One construction applies per family and one tie convention
  per document, preventing selection of a rounding rule per instance. `validate` rechecks caller-built structs.
  DESIGN (BD-070). Optional `opening_from` names a roll-forward in an earlier MD&A or AIF. Both
  filings must have distinct hashes and increasing publication dates on or after their respective
  year ends. Each opens at the preceding year end and takes movements from its own closing year.
  Closing years must be consecutive. The earlier total and the later opening must name
  the same quantity and period. Both declarations share a family, unit, basis, tie convention and
  `rounded_once` construction. An investor deck cannot supply either side.
  DESIGN (bd-e8e1). The gold and copper contained-metal kinds declare fixed dry kilotonne, grade and
  contained scales. Each requires one `tonnage` and one `grade` term with sign +1, the total's period,
  and `rounded_once`. The same document, quantity and period grade cell may appear in only one identity.
  `reserve_replacement` identities require one numerator and denominator, a versioned gold-ounce or GEO
  definition, explicit matching ounce units, percentage factor 100 and a price-deck key. The percentage and
  both operands share a three-year `YYYY-YYYY` window. Basis is explicitly attributable contained gold/GEO,
  excluding acquisitions/divestments, with the same deck key. Gold requires `none`; GEO requires a named deck.
  Replacement metadata cannot decorate any other identity kind. Shared amount quantities remain permitted;
  reuse of the same document, quantity and period percentage in another identity refuses as unsupported
  nonlinear coupling.
  DESIGN (BD-331/340): `gold_cost_per_sold_oz` declares `1000 * usd_m / koz = usd_per_oz`;
  `copper_cost_per_sold_lb` declares `usd_m / Mlb = usd_per_lb`. `IdentityKind::cost_rate` exposes
  these fixed native scales. Each requires one numerator and denominator, `rounded_once`, identical
  periods and signs of +1 so signed printed costs are unchanged. The selected kind declares sold metal;
  source-basis agreement is checked by the consumer, with no inferred accounting definition, FX,
  mass or ownership conversion. The same document, quantity and period rate may appear in only one identity.
  DESIGN (BD-335): optional `[[reserve_row]]` entries add explicit subject, reserve item/year, period, metal,
  unit, ownership, support and convention. For contained or recoverable amounts, the agreed basis is exactly
  `<metal>;<ownership>;<support>` and the period is `YYYYFY`. For `movement_ex_ad` (E692, E698), only
  issuer-attributable gold or GEO depletion and net change in `Moz` qualify. These use the annual identities'
  exact `YYYY` period and `attributable_<metal>_ex_ad` basis. No conversion between the two forms is implied.
  Use `issuer_attributable` for an issuer-reported aggregate over asset-specific
  interests. An opening belongs to the preceding fiscal year. A quoted deck names the
  same-document gold and/or copper price quantities and their period/basis; GEO requires both. An unstated
  deck cannot carry price fields. Duplicate row ids, document/quantity aliases, incompatible units/periods,
  invalid ownership fractions and inconsistent document conventions refuse. `quantities_by_document` selects
  the sorted union of arithmetic operands, reserve assertions and price readings; reserve-only definitions run.
  DESIGN (BD-340.S4, BD-070): `GeoCheckDeclaration` binds `[[geo_check]]` gold/copper/GEO reserve-row ids
  and optional linked `[[geo_candidate]]` price-deck row ids. Amounts share one document, subject, reserve
  item/year, period, normalized ownership, support and convention, with gold/GEO in Moz and copper in Mlb.
  The GEO row supplies the primary quoted deck; every explicit candidate also declares both price readings.
  Duplicate/orphan candidates, implicit rescaling and mixed economic/source interpretations refuse.
- DESIGN (BD-274): `table_identities::cutoff::{CutoffDeclaration, CutoffInput, InputRole, RecoveryModel, Unit}`
  adds `[[cutoff]]` and linked `[[cutoff_input]]` declarations to `TableIdentityRegistry.cutoffs`. Each names
  one registered document, subject, period, physical/model basis, separate price basis, output unit and
  recovery model; numerical values come only from agreed source readings. Explicit roles require one
  published grade, one gold price, at least one cost and exactly the chosen recovery model's parameters.
  Cost roles bind `cost` to `usd_per_t` and `cost_per_short_ton` to `usd_per_short_ton`. A recipe can declare
  distinct costs on both bases.
  The TCM model requires one `recovery_slope` magnitude or one signed `recovery_coefficient`, in `g_per_t`,
  along with its intercept and TCM percentage.
  Optional deductions and an oz/short-ton row's metric equivalent remain separately named. Unknown fields,
  orphan inputs, duplicate quantity keys and incompatible roles/units refuse. `quantities_by_document`
  includes every required reading. Parsing, validation and ordering are Exact; document eligibility,
  point-value binding and numerical-domain checks belong to the metrics source adapter.
- `RegistryCatalog`, `RegistryError`
- `books::{BooksRegistry, BookRow, LedgerOfRecord, BOOKS_REGISTRY_REL_PATH, BOOKS_SCHEMA_VERSION}` (`bd-l7mc.1`, `ADR-ERP-MIRROR-01`): strict TOML-subset loader for `franken_accounting/registries/books.toml`; validates `schema_version = 1`, `ledger_of_record ∈ { "fa", "erp:[a-z0-9_-]+" }`, unique `book_id`, and at most one book per `(site, legal_entity, mode)`.
- `toml_subset::{parse_subset, TomlDoc, TomlRow, TomlField, TomlValue, SubsetError}`: a strict TOML subset (`[[table]]` rows, basic strings, integers, comments); anything else refuses naming the line (bd-s9j3.1)
- `sources::{parse_sources_registry, load_sources_registry, SourcesRegistry, SourceRow, ReconstructionRow, BasisRow, MissingFactRow, MineStatsLabelRow, ShareRow, RegionMemberRow, SourcesError, is_quarter, is_url_basis, URL_BASES, URL_BASIS_FETCHED}`, `SourcesRegistry::members_of`, `RegionMemberRow::holds_for`: issuer source registries (each `url_basis` is `"W1 table"`, `"W1 naming rule"` or `"fetched and verified YYYY-MM-DD"` with a calendar date, BD-339.S3; each `[[reconstruction]]` declares `basis = "reconstructed"`, or `"stated"` with `quote_doc` (a registered file), `quote_locator` (`sheet!cell`) and `quote_prefix`, BD-331.S2; optional `[[missing_fact]]` rows, BD-331.S2: `subject`, `family`, `text` (prose with no digits), `evidence`, optional `closing_document`, once per subject and family; optional `[[mine_stats_label]]` rows: `label`, optional `section`, duplicates refused; optional `kind = "site" | "region"` on `[[subject]]`; optional `[[share]]` rows, BD-331.S3: `subject` (a registered non-region subject, once), positive `num` ≤ `den`, `evidence`, optional Mine Stats `label`; optional `[[region_member]]` rows, BD-331.S4: `region` (a registered region), `member` (a registered non-region subject), release quarter `first` and optional `last` ≥ `first`, no two rows of one member over overlapping releases) `registries/sources/<issuer>.toml` (`fmine.sources.v1`), checked on load
  Reconstruction component cells, label checks and stated quote cells use one canonical, in-bounds
  A1 coordinate. A stated quote uses the final `!` to separate its worksheet name from the cell.
- `sources::SubtotalMemberRow`, `SourcesRegistry::subtotal_members` (BD-331.S4): optional
  `[[subtotal_member]]` rows define a flat sum separately from regional membership. Required `subtotal` and
  `member` name registered non-region subjects, `period_from` is an inclusive `YYYYQn`, optional `period_to`
  is at or after it, and `evidence` cites the membership and bounds. The bounds describe the physical period,
  including comparative columns, never the workbook release. `covers_period(first, last)` requires the whole
  period; `overlaps_period` exposes partial membership, which a sum must refuse. Both reject malformed or
  reversed query periods. Rows retain registry order; absent tables give an empty vector. Unknown fields or
  subjects, self-membership, overlapping rows for the same `(subtotal, member)`, and nested subtotal members
  (including cycles) refuse. Independent flat subtotals may share a member. Barrick registers four continuing
  NGM mines from 2023Q1 and Long Canyon only through 2023Q4, citing W1 §10 and the issuer's footnotes. This does
  not add the component mines to North America's regional sum or register a cost-weighting rule.
- `sources::PrintedShareCorrection`, `SourcesRegistry::printed_share_corrections` (bd-prmn.4): optional
  `[[printed_share_correction]]` rows, the share to use where a Mine Stats label prints a stale one: `subject`
  (a registered site, not a region), `printed` (the decimal inside `(…%)`, e.g. `"47.5"`), positive `num` ≤
  `den`, `evidence`; one row per subject and printed share. It is not a `[[share]]` row: the registered share
  holds for the AISC tables, while this one replaces only what the label prints, which stays reported beside.
- `sources::MineStatsLabelAlias`, `MineStatsLabelAlias::holds_for`, `SourcesRegistry::mine_stats_label_aliases`
  (BD-331.S4, W1-DR-02): optional `[[mine_stats_label_alias]]` rows, a `Minestats*` row label printed with a
  stale unit and read as a registered one in files released from `first` to `last`: `label` and `reads_as`
  (both registered `[[mine_stats_label]]` labels, never the same one), release quarters `first` and `last` ≥
  `first`, `evidence`; no two rows of one label over overlapping releases. Values are never converted.
- `sources::{RestatementNoteRow, RestatementScopeRow}`, `SourcesRegistry::{restatement_notes,
  restatement_scopes}` (BD-504e.2/.3): optional `[[restatement_note]]` rows bind an `id` to a registered
  workbook `file_name`, one `locator` (`sheet!cell`), exact `quoted_text`, release `from_quarter` and
  `evidence`. The row's `sha256` is derived from that workbook's registered source digest. Activation
  cannot precede the source's release. Each `[[restatement_scope]]` names a registered `note` and
  `subject`, an exact canonical `line`, inclusive `period_from` / `period_to` quarters, and optional
  zero-based `occurrence` (default `0`). Unknown fields, malformed or missing bindings, unused notes,
  duplicate note ids or cells, and overlapping scopes for the same note and selector refuse. Wildcards
  are not supported; registries without these rows retain empty vectors. Runtime additionally verifies
  the exact quote against the digest-bound workbook and each selector against observed canonical claims
  with one unit. A scope covers a claim only when its full period lies within the quarter bounds.
  `region_members` remains the sole regional membership map. The E461 golden test pins the source digest and quote
  plus all 18 region-summary selectors for 2024Q1 through 2025Q4.
- DESIGN (BD-345.S4): workbook `SourceRow` accepts optional `published_at` and `published_at_basis`
  together. The date must be a calendar date and the basis must cite a source after `FACT: ` or
  `INFERENCE: `. Both remain absent for older registries; neither quarter labels nor retrieval dates
  manufacture a publication date. These fields support dated public-record checks and do not authorize disclosure.
  Each source can also declare its own `retrieved_utc`; absent overrides retain the registry's batch value.
  Explicit overrides must be valid UTC/date evidence or monotone intervals, and malformed values refuse
  instead of silently falling back. A new release therefore cannot change the recorded retrieval of older
  sources. The upper endpoint controls undated availability; retrieval never manufactures publication.
- DESIGN (BD-341/BD-342): `sources::{RegisteredSource, SourceKind, PublicationCut}` preserves typed workbook
  identity and publication citations across public projections. `source_publication_cut` applies each
  source's effective retrieval evidence; `publication_cut` retains the legacy shared-evidence interface.
  Both admit a cited date on or
  before the requested calendar cut, using strict retrieval evidence only for undated workbooks. Exact UTC,
  date-only retrieval and monotone slash intervals (including same-day shortened endpoints) share one parser.
  Every source keeps its actual basis and eligibility; no eligible source yields a null aggregate bound.
  This does not establish historical registry existence. Forecast candidates continue to require the later
  of verified retrieval and publication-day end; the historical descriptive cut does not relax that rule.
- `sources::{DocumentRow, DOCUMENT_KINDS, PUBLISHED_AT_BASES}`, `SourcesRegistry::documents`, `sources::is_date`
  (bd-plx1): optional `[[document]]` rows, one PDF each: a bare `file` and a sha256 unique across workbooks and
  documents, optional `dir` (a plain relative path; default `corpus_dir`), `kind` (`mda`, `aif`,
  `investor_deck`, `partner_filing`, `technical_report` or `information_circular`), an `https://` `url` naming a file, a registered `url_basis`,
  `published_at` (a calendar date) with `published_at_basis` starting `"FACT: "` or `"INFERENCE: "` and citing
  its source, positive `pages` and `bytes`. A profile requires at least one validated `[[source]]` or
  `[[document]]`; document-only partner profiles use the same schema and still require `[[subject]]` rows.
  Document validation and cross-kind file/digest uniqueness are unchanged. No value is ever read from a document.
- `transcriptions::{parse_transcriptions, load_transcriptions, TranscriptionRegistry, EntryRow, Locator, Token,
  Decimal, parse_token, parse_token_for_unit, agree, Agreement, Accepted, Disagreement, TRANSCRIPTIONS_SCHEMA,
  MAX_SCALE}` (bd-plx1):
  `registries/transcriptions/<issuer>.toml` (`fmine.transcriptions.v1`; git-ignored pending OPEN-R7-1). Each
  `[[entry]]` is one reader's read of one cell: `doc` (a registered document) and `doc_sha256` (its registered
  digest, so a re-posted document is a new vintage), `page` (at most the document's `pages`), `table`, `row`,
  `col` (labels as printed), `token` (exactly as printed), `quantity` (a key two documents share when they print
  the same quantity), `unit`, `basis`, `period`, `reader` (a role id, never a name); one entry per reader and
  locator, and per reader, document and quantity. `parse_token` reads "(708)" as −708, "6.7" as 67 at scale 1
  (step 0.1), "1,423" as 1423, and "200 - 230" or "200–230" as a range. Price entries with `usd_per_oz` or
  `usd_per_lb` also admit dollar-prefixed points and ranges such as "$3.40 to $3.75" with both signs.
  DESIGN (bd-bi9f.20). Only `usd_per_lb` admits the compact separator in "4.80 -5.10". Both endpoints
  must be unsigned with exactly two decimal digits. The registry preserves the printed spacing and scale.
  `Accepted::reparse` applies these same unit rules to the exact printed token. Inclusive one-sided tokens
  `<=`, `≤`, `at most`, `>=`, `≥` and `at least` retain the exact decimal and their direction as
  `AtMost` or `AtLeast`; they never become a point or a finite interval. Strict inequalities and qualified
  estimates remain unsupported. A dash, "n/a" or bad grouping refuses
  with a reason that names no value. `agree` accepts a locator only when two or more readers entered it with
  the same token, quantity, unit, basis and period; a disagreement lists the readers and the differing fields
  (never their values) and is never resolved, a third reader included; a lone reader's locator is pending; one
  quantity agreed at two locators of one document accepts neither. `Agreement::digest` is the sha256 of the
  accepted rows without readers, so a third reader who agrees reproduces it. Locators are cited as
  `<doc>:p<page>:<table>:<row>/<col>`. Each field's terminating separator, percent signs and ASCII controls
  are written as uppercase percent hex in that citation. Digest metadata escapes percent signs and
  ASCII controls before joining the fields. The registry still stores the printed labels and tokens verbatim.
  `load_optional_transcriptions` returns absence only when there is no registry entry. Non-regular files,
  dangling links and read errors retain the unusable path. A readable link to a regular file is supported.
  `parse_transcriptions_for_period` and `load_transcriptions_for_period` select an explicitly requested
  period before applying per-reader/document/quantity uniqueness. All rows still undergo syntax,
  registered-document, digest, page and per-reader/locator validation. Selection retains every reader at
  each matching locator, including conflicting period or quantity assignments, so comparative columns
  cannot substitute for missing current values or conceal disagreement. Unscoped parsing and agreement
  remain conservative when a document presents one quantity at multiple locators.
  DESIGN (BD-070/BD-071): the opt-in `parse_transcriptions_all_periods`,
  `load_optional_transcriptions_all_periods` and `agree_all_periods` retain every comparative column.
  Quantity uniqueness is per document and explicitly named period, still per reader at admission.
  Agreement groups by physical locator before considering periods, so disagreeing period labels cannot
  split readers into separate accepted values. Same-period duplicate locations remain clashes; other
  periods survive in the diagnostic projection. Existing unscoped and selected-period APIs retain their
  original contracts. The full-period agreement does not establish equivalence between period spellings.
  DESIGN (BD-341): track-record adapters admit one-sided guidance into the existing bound scorer, with
  inclusive hit/rounding-boundary behavior and no midpoint or normalized range statistic. Finite-interval
  baselines and point-only physical/table consumers refuse these tokens. Tie discovery includes point
  readings only; source renderers preserve each bound's kind and raw token. Reader agreement still requires
  the exact printed token, so `<= 120` does not silently agree with `≤ 120`.
  DESIGN (BD-341.S5): `Agreement::rejected_quantities` retains every reader's quantity identity at each
  pending, disagreeing or clashing locator, without raw tokens. `is_complete_for_prefix` checks a named
  quantity namespace while treating missing, invalid or orphan identity metadata as incomplete. A mixed
  guidance/price identity disagreement still blocks guidance; the empty prefix requires global completeness.
  `is_consistent` and the accepted-row digest retain their existing meanings.
  DESIGN (BD-335): `accepted_pending_clashes` identifies accepted quantities that also have a pending
  location in the same document, including identical printed values. Diagnostics retain both locations
  and the pending reader; unknown rejection identity conservatively competes with accepted quantities in
  that document. Unrelated pending quantities remain available for per-row reporting.
- `calendars::{load_site_calendars, parse_site_calendars, SiteCalendars}` (BD-029): `registries/calendars.toml`
  (`site_id`, IANA `tz_name`, `day_start_local_hour` 0..=23, `shift_hours` 1..=24, `roster_pattern`) joined with
  the zone snapshot `registries/zones.toml` (header `tzdata`, span `[from_utc_s, to_utc_s)`; one `[[zone]]` per
  zone with its offset at the span's start and `tzif_sha256`; `[[transition]]` rows `tz_name`, `at_utc_s`,
  `offset_minutes`) into `fmine_time::SiteCalendar`s with `ZoneRules`. Every field is required and no other is
  accepted (a fixed `utc_offset_minutes` refuses); a calendar's zone must have a `[[zone]]` row and every zone
  must be named by a calendar. Outside `REQUIRED_FILES`, like `metrics`; `xtask check-all` runs it. The snapshot
  is generated by `scripts/oracle/zone_snapshot.py registry`.

DESIGN (BD-055). Issuer source registries can set `workbook_filing = "required"`. Each workbook
then carries a reconciling report's HTTPS PDF URL, SHA-256 and positive one-based page. The optional
SEC accession is checked for its hyphenated numeric format. Without the policy, references remain
optional and any supplied reference must be complete. Registry checks make no network calls.

DESIGN (NB-2, `bd-4w06`). `load_sources_registry` supports an optional sibling sidecar file
`<issuer>.enrich.toml` (`schema = "fmine.sources.enrich.v1"`, `SOURCES_ENRICH_SCHEMA`). When absent,
`SourcesRegistry::enrichment` is `None` and core registry semantics are unchanged. When present (regular
file `<= 4 MiB`, checked pre- and post-open with bounded read), each `[[source_enrichment]]` row binds by
`(file, sha256)` to an existing core `[[source]]` row, atomically merges optional typed enrichment fields
(starting with `operating_ownership_pdf_sha256`, checked against registered `results_release` PDFs and
conflicting core declarations; no partial mutation on error), refuses double application, and preserves
non-empty forward-compatible `ext_<name>` top-level/row fields (`top_extensions`, `source_extensions`) and
`[[ext_<name>]]` tables without relaxing strict fail-closed rejection of unknown core keys, bare `ext_`,
or non-`ext_` sidecar keys. The sidecar's SHA-256 is recorded in `SourcesEnrichment::sha256`.

## 5. Refusals
- `RegistryError::MissingEntry`, `RegistryError::CatalogMismatch`, `RegistryError::Io`. Missing or out-of-sync registry entries fail closed with `RegistryError`.

## 6. Determinism class
Pure TOML parsing and catalog validation are deterministic (`Exact` / `BitwisePortable` integer and string rules; filesystem loading reads declared paths in deterministic sorted order).

## 7. Evidence class of outputs
Not applicable: emits schema and registry metadata structs, not physical `Claim`s.

## 8. Validity domain
Read-only TOML subset validation for the workspace registries; never mutates registry files at runtime and refuses unknown keys, duplicate definitions, or invalid schema versions.

## 9. Oracles
- `crates/fmine-registry/testdata/catalog.golden` verified against an independent Python `tomllib` parse (`test_catalog_equals_the_golden_dump`).
- `scripts/oracle/zone_snapshot.py` for `registries/zones.toml` (`check-calendars`).

## 10. Known gaps
- `BD-050` (reference-class registry), `BD-094` (fail-closed residency registry), and `BD-113` (`verbs.toml` code generator) remain open.

## 11. Public API
- `RegistryCatalog::load_from_root`, `RegistryError`
- `catalog::{CrateLocRow, WorkspaceLocScan, count_rust_loc, scan_workspace_loc_budgets}` (`NB-19.1`, `bd-c36z.1`)
- `calendars::{load_site_calendars, parse_site_calendars, SiteCalendars}`
- `metrics::{MetricRegistry, ReserveMetal, ReserveReplacementRule}`
- `sources::{SourcesRegistry, SourcesEnrichment, HtmlSourceRow, SOURCES_ENRICH_SCHEMA, apply_sources_enrichment, enrichment_path}`
- `reserve_replacement::{parse_replacement_registry, ReplacementRegistry}`
- `table_identities::{parse_table_identities, load_table_identities, TableIdentityRegistry, TableIdentity, Term, Replacement, CostRate, IdentityKind, TermRole}`
- `transcriptions` and `toml_subset` parsers.

## 12. Proof obligations
- `PO-REG-1` / `GATE-LAYERS-00`: `RegistryCatalog::load_from_root` verifies all 8 workspace TOML registries and 100% refusal-code parity, in order, with `fmine_evidence::CATALOG` (`test_load_and_validate_workspace_registries`, `test_catalog_equals_the_golden_dump`).
