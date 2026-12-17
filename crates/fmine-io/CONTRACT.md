# CONTRACT.md — `fmine-io`

## 1. Purpose
Pure-Rust ZIP/DEFLATE, XLSX workbook, HTML table, OMF 2 / Parquet subset, draft tokenizer, MineLib report, local reliance/forecast journal, and OpenSSL RFC 3161 timestamp adapter crate (Portal, layer `V`).

- **Crate:** `fmine-io`
- **Layer:** V
- **Subsystem:** Portal
- **LOC budget:** 40,000 planned / 46,000 ceiling
- **Allowed Module Families:** `["acquire", "xlsx", "zip_inflate", "styles", "numfmt", "numtok", "reliance", "forecast", "omf", "minelib_report", "source", "cas_ingest", "dialects", "quarantine", "redact", "strings", "import_rules", "intercept", "dxf", "las", "lab_certificate", "met_balance"]`

## 2. Inputs
### Mathematical & Domain Formulation
Pure-Rust ZIP and RFC 1951 DEFLATE (`zip_inflate`); `.xlsx` workbook, shared-string and worksheet extraction
(`xlsx`); `G-BULL-1` quarantine of formula errors and hidden sheets; `G-BULL-2` placeholder preservation (`"-"`,
`"N/A"` become `CellValue::Placeholder`, never `0.0`); byte-bound HTML table extraction (`HtmlDocument`).

DESIGN (BD-271): Worksheet anchors require one worksheet per ASCII case-insensitive name and one sheet declaration
per resolved ZIP part, across both visible and hidden sheets. Duplicate relationship IDs or binding attributes,
missing sheet names and external sheet targets refuse extraction. A workbook with no relationship part may use
the legacy positional sheet ordering. A present relationship part must resolve every declared sheet.
An unclosed worksheet cell or a repeated cell attribute refuses the sheet with its cell locator or ordinal.
DESIGN (bd-2zbf): Worksheet and citation readers accept only literal uppercase A1 addresses from `A1`
through `XFD1048576`, so an address with padded digits or formula markers cannot resolve at another coordinate.
Closing-tag whitespace and a quoted `>` in an opening tag preserve the original cell boundaries.
Inline and shared rich strings preserve visible runs and their whitespace in order. Phonetic runs
are excluded from the label. An unclosed text run refuses extraction at the cell or shared-string index.

DESIGN (`T1`): the reader scans XML text, so each part it opens is first put in the form an XML parser delivers
(`xlsx::parser_view`). Comments and processing instructions are removed and line ends read as LF. A CDATA
section, a document type or other declaration, a comment containing `--`, a `<` inside an attribute value, a bare
`&` or a reference it cannot decode refuses the part, named. A sheet's relationship ID is its `id` in the
relationships namespace (transitional or strict) under whatever prefix the `<workbook>` element binds, or the
literal `r:id` when none is bound. A namespace declaration on `<sheets>` or `<sheet>`, or two bound IDs on one
sheet, refuses. A present `_rels/.rels` must name exactly one officeDocument, at `xl/workbook.xml`. A legacy
`xl/`-prefixed target keeps its legacy reading only while its standard resolution names no part, and refuses when
both parts exist. Of the 462 parts this reader opens in the 42 local corpus workbooks, none holds refused markup;
their references are `&amp;` and `&quot;` only; every root names `xl/workbook.xml`; and no relationship target is
legacy or absolute. Reading line ends as LF changes the text of the 92 shared strings that hold a literal
CR LF; no registered extraction moves (the ignored `fmine-public` and `xtask` real-file tests pass).

`Workbook::cell_census` counts cells by kind over visible sheets and computes the numeric-cell digest: SHA-256 over
`"{sheet}\t{cell_ref}\t{value}\n"` for every numeric cell, sheets in workbook order, cells in `(row, col)` order,
values in `f64` `Display` form. The format is fixed so an independently written reader can reproduce it
(`GATE-BULL-01` part 1).

`build_minimal_xlsx` writes a minimal valid workbook (stored ZIP, inline strings) so tests and the synthetic lane
can use a real filing's layout without shipping any issuer's bytes. `build_minimal_xlsx_styled` (bd-jg43.3) adds a
styles part (`MinimalStyles`: custom formats and `cellXfs`) for `MinimalCell::Styled` cells; with `None` its bytes
are exactly `build_minimal_xlsx`'s (golden test).

`omf` (BD-194) reads Open Mining Format 2 files: block models with regular, octree, full or free-form sub-blocks,
surfaces, line sets, point sets, grid surfaces and composites, with every attribute type. An OMF 2 file is a ZIP of
stored members whose comment names the format; its index is gzipped JSON, each array is a Parquet file and each
image a PNG or JPEG. omf-rust needs the `parquet` crate and imports `chrono`, both banned (L-5, E858), so the
reader is its own: `omf::json` (RFC 8259, numbers kept as written), `omf::gzip` (RFC 1952 over `inflate_raw`) and
`omf::parquet`, the subset omf-rust writes. That subset is a Thrift compact footer; a flat schema or one level of
groups; definition levels 0 or 1; BOOLEAN, INT32, INT64, FLOAT, DOUBLE and BYTE_ARRAY; the string, date, UTC
microsecond timestamp and integer logical types; v1 and v2 data pages; PLAIN values; RLE/bit-packed levels; and
no codec or GZIP. `read` decodes every array the index names and returns typed values: 32-bit floats are widened
exactly, nulls are `None`, dates are days and date-times microseconds since 1970. Every check the vendor reader
makes when reading, and every error its validator raises, refuses the file (§5).

`omf::proportions_in_surface` (bd-aqfl, plan §13.9) gives each parent block of a BlockModel element its proportion
inside a closed Surface element, as `fmine_geom::volcert` sure and band sub-cell counts at a chosen depth. Elements
are found by name, at the top level or inside composites. A surface's positions are its element origin plus its
vertices; a block model's grid starts at its frame origin. The project origin, which both share, is left out: it
changes no proportion. `surface_mesh` certifies the surface closed and outward (`ClosedMesh::certify`), and
`parent_grid` takes a regular grid (`BlockGrid::new`). Sub-blocks are not considered.
- Proportions are computed in the block model's own frame (bd-wn57), so models turned, tilted or mirrored are
  taken. `parent_grid` places the blocks from zero along u, v and w. `surface_mesh_in` maps the surface there:
  `M⁻¹(p − origin)`, with `M`'s columns the axes and the inverse the adjugate over the determinant. For axes x, y and
  z that is one subtraction. Otherwise each coordinate is rounded a few times more, and the certificate is for the
  surface so placed. A mirrored frame reverses each triangle so the surface stays outward.

`omf::pit::PitModel` (bd-joiv, plan §15.4) turns a regular OMF block model into `fmine_optimize::pitflow`'s
problem: precedence arcs from slope templates (`slope_arcs`), with each block's slope domain taken from a Category
attribute, then a certified ultimate pit (`solve`) or nested shells by revenue factor (`nested_shells`).
- Values come from Number attributes on the parent blocks (`Primitives`). Integer attributes scale exactly;
  float attributes use binary64 multiplication by `per_unit` before nearest-integer rounding, halves away from
  zero. The certificate proves optimality for these integer weights; no raw-float optimality bound is supplied.
  `value_attribute` admits the unique model, attribute, parent-block location and numeric type before a caller
  allocates per-block slope domains or arcs; `PitModel::weights` checks nulls, finiteness and scaled range.
- OMF orders parent blocks U first, then V, then W upward (omf-rust `block_model.rs`); `pitflow` puts layer 0 on
  top. So the layers are reversed on the way in, and `omf_order` reverses them back.
- W must be (0, 0, 1) with V counterclockwise of U. A model turned about W is taken, and its slope sectors are then
  measured from U toward V.
- Block sizes are scaled by the smallest power of two up to 2^32 that makes them integers below 2^32. This is exact;
  the cone test is homogeneous in size.
- `PitModel::schedule` (bd-fr8x) builds `toposort`'s `ScheduleProblem` from the values, the arcs and capacities
  whose per-block uses are Number attributes, rounded up so that a schedule within the scaled limits is within the
  true ones. It places blocks in the caller's rank order with TopoSort (`greedy`) and improves the schedule by local
  search at the discount rate (`improve`); both refuse a schedule that fails `toposort::check`. The result is
  feasible and locally improved, not proved best.
- DESIGN: `omf::scheduling::evaluate` reads a strict `fmine.omf-schedule.v1` JSON declaration and exact
  OMF bytes, checks both source hashes and composes the existing schedule/candidate kernels. It retains
  the empty schedule and only feasible incumbents, checks the selected schedule again, and replays the
  integer Lagrangian bound at its reported prices. Objective, bound and gap use the same floored `2^40`
  discount factors. Capacity limits are explicitly scaled integers; uses round up, values nearest with
  halves away from zero. Original candidate findings and OMF block order survive rendering. Bounded
  periods, resources and time-expanded nodes are admitted before slope allocation. The retained-arc
  allowance is passed into `PitModel::new_bounded`; each CSR append and target-buffer reservation checks
  that allowance before growth. This admits reduced graphs that a full rectangular-cone estimate would
  reject, without allowing excess allocation. Independent archive, schedule and price-witness controls
  are in `xtask/tests/omf_schedule_cli.rs`. This is a
  deterministic declared-model certificate, with no LP-guidance, multi-destination or operational claim.
  `omf::pit_report` similarly owns the source-bound ultimate-pit report used by the CLI.
- DESIGN (bd-zgqi): `omf::scheduling::evaluate_with_witness` retains the exact scaled problem,
  integer factors, selected whole-block incumbent and Lagrangian prices for a portable certificate.
  It uses the same selected plan when imported primal guidance wins. The binary64 LP bound remains
  a distinct report value and never enters the portable integer certificate.
- DESIGN: `omf::shells_report::evaluate` binds an OMF archive and strict `fmine.omf-shells.v1`
  declaration, admits matching nonempty revenue/cost unit labels, and runs `PitModel::shells` for
  1..64 strictly increasing exact positive rational factors. No unit conversion or factor sorting is
  inferred. Scaled revenue is nonnegative; costs may be signed. Each objective is
  `sum(num * scaled_revenue - den * scaled_cost) / (per_unit * den)`. The existing solver verifies
  each flow, then checks that the running union is closed and preserves that factor's optimum.
  The report retains both source hashes, per-factor counts and exact objectives; optional `first_shell`
  uses original OMF order with null for never-mined blocks. The shared admission guard bounds
  blocks times factors at one million and `(retained_arcs + blocks) * factors` at eight million;
  `PitModel::new_bounded` enforces the retained-arc allowance before CSR appends and reservations.
  Tied shells need not be minimal or maximal; flow witnesses are checked internally, not exported.
  No raw-float optimum, geotechnical approval, designed pushback or operational claim is supplied.
- `minelib_report::evaluate` owns the existing MineLib UPIT report and optional candidate comparison.
  All source hashes are rechecked; final flow verification, exact decimal rounding bounds, candidate
  closure witnesses and optimum gaps retain the existing CLI payload semantics.
- DESIGN (bd-wvgl): the MineLib and OMF pit report adapters expose the same exact scaled closure problem
  and verified solution with the report, so the caller can seal it without rereading or solving again.
- `PitModel::lp_schedule` (bd-djb7) takes its starts from an LP instead of the caller's ranks. It builds the same
  `ScheduleProblem` and its relaxation (`toposort::lp::relaxation` at decimals 0, so the LP is in units of
  `1 / per_unit`, discounted by `(1 + rate)^-t` in `f64`), solves it with fmine-lp's PDLP, then searches from
  `toposort::lp`'s six TopoSort starts and keeps the best (`starts`, `incumbent`). `LpSchedule::upper_bound` is
  minus PDLP's certified dual bound: no schedule of the scaled problem is worth more at those factors, so the
  schedule's gap to the best possible is known, though not closed.
- Outside solvers (bd-06kg, plan §15.4 `UntrustedCandidate`). `PitModel::schedule_lp` hands out the same relaxation
  as an `LpProblem`. Column `t·n + b` is block `b`'s share, in `pitflow`'s order, mined by period `t`.
  `fmine_lp::mps::write` gives it as MPS, and an outside solver's solution comes back under `write`'s names through
  `fmine_lp::mps::read_values`. `guided_schedule` runs `lp_schedule`'s starts and search from any shares `x`.
  `schedule_bound` is minus `certified_bound` of any row multipliers `y`. Neither trusts the solver. `x` only ranks
  and releases blocks, and TopoSort and the search refuse a schedule that fails `check`. Every `y` bounds by weak
  duality, so a poor one only bounds loosely.
- DESIGN (plan §15.4, bd-06kg): `omf::scheduling::evaluate_with_lp` exposes that exchange through
  `plan schedule --omf`. `--export-lp` returns deterministic MPS text and its SHA-256 before any heuristic
  scheduling or Lagrangian search. Its fixed-name header comments bind the complete OMF and declaration
  byte digests, including edits that do not change a coefficient. Column `C(t*n+b)` is block `b`'s share
  mined by period `t`, in pitflow's top-down order, and every original block remains in the relaxation.
  This includes negative-value helpers for signed resource constraints.
  `--lp-sha256` with `--lp-primal` and/or `--lp-dual` admits complete finite named value files through the
  existing MPS parser. `external_lp::ValueFiles` retains bounded original text and SourceAnchors; the pure
  adapter rechecks their digests. Primal values only guide six checked starts. A strict improvement of
  the exact integer-factor incumbent is required, preserving earlier candidates and presentation ties.
  Final schedule feasibility and the integer Lagrangian bound/gap still use the original independent checks.
  The imported dual certificate applies **only to the exported stored-binary64 LP**, with raw scaled-value
  units and `value_per_unit` reported separately. Attribute/constraint casts and floating discount factors
  can differ from the integer model; no division or cross-objective gap is asserted. Arbitrary row signs
  can weaken the bound, and overflow can leave no finite bound. Neither case fabricates a certificate.
  Export/import additionally bounds columns to 1,000,000, rows to 2,000,000, nonzeros to 8,000,000 and a
  conservative 64 MiB serialized-text estimate before sparse allocation. Each imported file and actual
  MPS text is limited to 64 MiB. The estimate covers coefficients and up to three row/column lines at
  128 bytes each. No outside solver is launched, and omission preserves the previous schedule payload.
- Candidates (bd-jfg4, plan §15.4 `UntrustedCandidate`). A client's own schedule, such as the mining period its
  planning tool exported as a Number attribute on the parent blocks, comes in through `PitModel::periods`. The value
  `first` is period 0, and a null leaves a block out. `PitModel::candidate_schedule` checks it with
  `toposort::check`: the requirements and limits it breaks, with witnesses (`omf_index` names them in OMF's
  numbering), and the exact value it mines in each period, with its discounted value. A candidate that breaks
  nothing is improved by `improve`; one that breaks something is reported, not repaired. Uses are rounded up as for
  any schedule. So a candidate within the scaled limits is within the true ones. With uses from floats, one over a
  scaled limit by less than the number of blocks it mines that period may still be within the true limit.
- Designs (bd-hq5y, plan §15.5 shell-to-design loss). An engineer's designed pit, as a closed Surface in the same
  project, comes in through `PitModel::design`, which uses `proportions`' frame and `volcert::block_proportions`.
  Each parent block has between `inside` and `inside + band` of `8^depth` sub-cells inside the design.
  `Design::against` compares the design with any shell (one flag per block, such as `PitSolution::in_pit`) for any
  per-block quantity in integers (`weights`: value, tonnes or metal). It gives four totals, each an exact integer
  enclosure in units of a weight over `8^depth`:
  - the shell's total;
  - the design's total;
  - `left`, the part of the shell the design leaves;
  - `added`, the part of the design outside the shell.
  The loss is `shell − design`, which is `left − added`. For a positive weight the least is `inside` sub-cells and
  the most `inside + band`, and the other way round for a negative one. So the true total, with the design as
  placed and each block's quantity spread evenly through it, lies within the enclosure. A design reaching outside
  the block model's blocks is refused, since nothing values that part. The design is not checked against the
  slopes, so its loss can be negative when it breaks them.

DESIGN (plan §15.5): `omf::design_report::evaluate` composes that comparison with the certified integer
ultimate-pit solver and binds both supplied OMF and declaration bytes to checked SHA-256 anchors. The strict
`fmine.omf-design.v1` JSON declaration names `block_model`, `value_attribute`, `value_per_unit`,
`value_rounding=nearest_integer_half_away_from_zero`, `surface`, `depth`, `slope{rise,run,levels}` and
`quantities[{attribute,per_unit}]`. All fields are required. Zero to 16 additional unique attributes are admitted;
all numeric attributes must be on parent blocks, complete, and carry explicit nonempty unit labels. No semantic
unit conversion is inferred. Every quantity rounds nearest, halves away from zero, at its declared scale;
signed weights and negative shell-minus-design losses are retained. Output endpoints are exact integer strings
over a shared `per_unit * 8^depth` denominator. The response separates shell, design, shell left outside the
design, design added outside the shell, and their signed loss. Optional flags and sub-cell intervals are in
OMF U/V/W bottom-up order.

Before mesh or slope-graph allocation, the adapter enforces the existing one-million-block/eight-million-graph
work bounds and a conservative geometry bound: at most 100,000 vertices and triangles, at most two million
`blocks*(1+8^depth)` labels, and at most 64 million `triangles*blocks*8^depth` work units. Depth is 0..6;
excessive geometry refuses with 207 and asks for a smaller depth or partition. These bounds include unreferenced
vertices and pre-refinement triangle binning. The geometric enclosure has the existing volcert assumptions:
nominal binary64 sub-cell boundaries and winding labels accepted near zero or one, without a proof of correct
rounding or a global non-self-intersection check. Design slopes are not checked. Source-hash mismatches refuse
with 505; missing units with 107; malformed declarations with 506. This is a geometric comparison, not a
reserve, geotechnical approval, calibrated uncertainty statement or operational plan.

`source::{read,read_bytes,read_model}` owns the common bounded regular-file reader previously in the CLI.
UTF-8 text and binary reads hash the exact submitted bytes; model reads retain the established 4 MiB limit,
locator and refusal wording. The path must be UTF-8. A metadata check precedes a `max_bytes+1` bounded read,
which rejects a file that grows past the bound; malformed limits, unreadable/non-regular files and invalid
text refuse with 506. This transfer changes ownership, not existing command input behavior.

`reliance` is the filesystem adapter for the S0 reliance model (BD-347). A journal is one canonical
`fmine_claim::reliance::JournalRecord` frame per lowercase hexadecimal line, ending in LF. Each record's
`previous` field binds BLAKE3 of the complete preceding line, including LF; genesis uses the zero digest.
The S0 codec and transition rules remain the durable-format authority.

DESIGN (BD-047): `forecast` stores S0 `forecast_journal::Record` lines without interpreting their operation
schema. A live append samples an injected `fmine_runtime::WallClock` while holding the exclusive journal lock,
assigns the next sequence and previous head, checks monotone observed time and declared skew bounds, then calls
the consumer's semantic validator. No caller-supplied record timestamp enters this API. Only after successful
validation, complete write and `sync_all` does the committed in-memory snapshot/head advance.

DESIGN (BD-076): `forecast::timestamp` is the shared offline RFC 3161 verifier for the CLI and xtask. It
authenticates a SHA-256 message imprint against an explicitly supplied PEM root bundle using OpenSSL 1.1 or 3.x.
Text decoding, embedded-certificate extraction and signature verification use the same bounded receipt snapshot.
`fmine-runtime::process` owns the scoped pipe workers, bounded stdout/stderr capture, and child cleanup;
the IO layer retains OpenSSL configuration, trust-input fingerprints and typed verification refusals.
The decoded generation time is provisional until verification succeeds; certificate validity is checked at
that signed time with `-attime`, without disabling certificate checks or sampling the host clock.

DESIGN (BD-068): `forecast::prefix::{PrefixCommitment, commitment, verify, VerifiedPrefix}` binds a retained
FJR1 prefix to SHA-256 of the exact ASCII frame `fmine.forecast-journal-prefix.v1\nhead=<head>\nsequence=<seq>\n`.
The head is 64 lowercase BLAKE3 hex digits; the sequence is unpadded unsigned decimal, derived from the matching
validated record. `PrefixCommitment::for_record` can prepare a receipt before sync but establishes no journal
membership or durability. `commitment` and `verify` require a healthy retained snapshot and refuse an absent
prefix with `FMINE-REF-502`. Verification delegates to the existing RFC 3161 verifier under caller-selected
roots and returns its conservative time bounds and receipt/root fingerprints. It neither authenticates the
original host-clock times nor asserts forecast preregistration: the caller must check exact cohort/member
definitions, absence of selected outcomes in the prefix, and all applicable deadline/availability bounds.

## 3. Outputs
### Authority, Epistemics & Representation
Every workbook carries the SHA-256 of its bytes; `Workbook::make_anchor` gives a `SourceAnchor`
(`artifact_path`, sha256, `sheet!cell`).

DESIGN (BD-057, BD-059): `HtmlDocument::from_bytes` binds the complete original UTF-8 byte snapshot to its
SHA-256 and artifact path. Immutable tables retain each source cell once, its original inner HTML and byte
range, decoded text, exact numeric token and printed step when supported, and its row/column span. Logical
covered slots refer to the same origin instead of creating repeated observations. `make_anchor` uses
`Table1!B3`-style locators and returns that origin's anchor even when queried through a covered slot.
Table indices are zero-based in the API; row and column coordinates are one-based.
Defined legacy C1 numeric character references follow the HTML Standard mapping before text
classification. A bullet or currency sign retains the original HTML bytes and decoded text.
Undefined controls continue to refuse.
Inline `font` and `span` runs preserve the source's spelling, including a word split across tags.
Paragraphs, divisions and line breaks separate text. This text assembly never promotes a number
split across multiple runs: numeric admission still requires one unannotated run. Original HTML,
byte ranges and file hashes remain unchanged. The focused synthetic control is
`html_inline_label_runs_preserve_words_without_admitting_split_numbers`.

A reliance journal's header registers a release role and SHA-256 commitment to a private, raw 32-byte key.
The key is never written to the journal or exposed by Debug. Possession is a local release capability, not
proof of a human identity, signature, notification or attestation. Every append checks the capability and
explicit `TrustedTime` supplied under the owner's policy. The adapter never infers trusted time from a
system clock, journal timestamp or network service. An independently trusted exact final-head pin is required
for current reuse; an unpinned replay establishes only internal consistency of the inspected bytes.

## 4. Invariants
### Reader, journal and OMF invariants
- DESIGN (bd-xzvb.1). `source::jv::read` checks both publication dates before reading bytes,
  verifies whole-file pins and checks the QTD or annual YTD period, metric, unit and ownership cells.
  For SEC 10-K, 10-Q and 20-F documents, t/r/c count source tables, rows and cells from one before span
  expansion. An empty XHTML cell occupies one source position. The exact self-closing Newmont spacer
  with colspan 3 and display none contains no value. Hidden content still refuses. Each table is bounded by the
  ordinary HTML byte and grid limits. The annual file containing the tables is bounded at 32 MiB.
  For a 6-K, only the prefix through the named operating table is parsed. The 2025Q1 reader recognizes the exact empty
  page-header spacer in tables 1, 3 and 6. Selected tables are unchanged. Citations bind the entire file.
  These automated readings supply no human transcription, historical availability proof or issuer endorsement.
- `IoError`, `HtmlTable`, `extract_html_tables`
- `HtmlDocument::{from_bytes, artifact_path, bytes, sha256, tables, make_anchor}`;
  `HtmlSourceTable::{table_index, rows, columns, cells, cell, split_accounting_number}`;
  `HtmlSourceCell::{row, column, row_span, column_span, byte_range, raw_html, text, value, number}`.
  The rich types expose no mutable fields or mutable cell access. A numeric cell retains `numtok::NumberToken`
  with its exact `Dec`, printed precision and lexeme; `CellValue::Number` remains only a floating-point
  compatibility projection. Only a single full-cell bare number is promoted; explicit currencies, units,
  percentages, scale words, annotations and split text runs remain text for a semantic adapter. Token spans index decoded cell text; `byte_range` indexes the original document.
  An explicit split accounting read accepts an unannotated opening amount and a single-cell closing
  parenthesis immediately to its right, both in the same row. Its token span indexes the joined
  decoded text. The original byte ranges, locators and ordinary cell reads remain separate.
  `HTML_MAX_BYTES` (32 MiB), `HTML_MAX_CELLS` (100,000 origins) and `HTML_MAX_SLOTS` (1,000,000 expanded grid slots)
  bound document ingestion. The slot budget is global and includes padding.
- `zip_inflate::{read_zip_entries, write_stored_zip, ZipError, MAX_ENTRY_BYTES, MAX_ARCHIVE_BYTES}`. The inflater,
  CRC-32, stored-member reader and archive comment are crate-private, for `omf`.
- `omf::{read, read_path, Project, Element, Geometry, Orient2, Orient3, Grid2, Grid3, BlockModel, Subblocks,
  SubblockMode, RegularSubblock, FreeformSubblock, Location, Attribute, AttributeData, Numbers, Vectors,
  Boundaries, Colormap, MAX_MEMBER_BYTES, MAX_ARCHIVE_BYTES, MAX_INDEX_BYTES}` and `omf::json::{parse, Json,
  MAX_DEPTH}` (BD-194). `Project` holds every element with its arrays decoded; metadata and a continuous
  colormap's range stay `Json` as written. `Grid3::count` and `blocks`, `Subblocks::len` and
  `AttributeData::item_count` give the counts the location lengths follow from.
- `omf::{surface_mesh, parent_grid, proportions_in_surface}` (bd-aqfl) and `omf::surface_mesh_in` (bd-wn57),
  returning `fmine_geom::volcert`'s `ClosedMesh`, `BlockGrid` and `Proportions`.
- `dxf::DxfDocument::{to_triangle_soup, certify_closed_mesh, proportions_in_surface}` (`BD-195`, `PO-STRATA-8`):
  bridges metric (`$INSUNITS == 6`, refusing non-metric/unitless with `FMINE-REF-107`) ASCII DXF 3DFACE/polyface
  surfaces directly into `fmine_geom::volcert::block_proportions` (`crates/xtask/tests/dxf_volcert_proportions.rs`).
- `omf::pit::{PitModel, value_attribute, MAX_SIZE_SCALE}` (bd-joiv). `PitModel::{new, new_bounded, grid, size_scale, arc_count, weights,
  ultimate_pit, shells, omf_order}` return `fmine_optimize::pitflow`'s `BlockGrid`, `PitSolution` and
  `NestedShells`.
- `omf::pit::{Capacity, ScheduleSpec, OmfSchedule}` and `PitModel::{uses, schedule}` (bd-fr8x).
  `OmfSchedule::{problem, factors, improvement}` give `toposort`'s `ScheduleProblem`, the discount factors and
  `search::Improvement`.
- `omf::pit::LpSchedule` and `PitModel::lp_schedule` (bd-djb7). `LpSchedule::{problem, factors, lp, upper_bound,
  incumbent}` give the `ScheduleProblem`, the discount factors, fmine-lp's `PdlpSolution`, minus its dual bound,
  and `toposort::lp::Incumbent`.
- `PitModel::{schedule_lp, guided_schedule, schedule_bound}` and `omf::pit::GuidedSchedule` (bd-06kg).
  `GuidedSchedule::{problem, factors, incumbent}` give the same as `LpSchedule`'s.
- `omf::scheduling::{evaluate, evaluate_with_lp, Report}` and
  `omf::scheduling::external_lp::{Request, ValueFiles, MAX_TEXT_BYTES, NO_CLAIM}`.
  `Request` is an export or a source-bound primal/dual import. `ValueFiles::{read, request}` supplies
  retained file snapshots; `evaluate_with_lp` also accepts already supplied text/anchors directly.
  The schedule, shell and design `Report` names re-export the common `omf::pit_report::Report` type.
- `PitModel::{periods, candidate_schedule, omf_index}` and `omf::pit::CandidateSchedule` (bd-jfg4).
  `CandidateSchedule::{problem, factors, schedule, check, value, improvement}` give the `ScheduleProblem`, the
  discount factors, the candidate in `pitflow`'s order, `toposort::ScheduleCheck`, its discounted value, and
  `search::Improvement` when it is feasible.
- `PitModel::design` and `omf::pit::{Design, ShellToDesign}` (bd-hq5y). `Design::{cells_per_block, cells, total,
  against}`. `ShellToDesign`'s public fields are `shell`, `design`, `left`, `added` and `loss`.
- `xlsx::{CellValue, ExtractedCell, QuarantineItem, Sheet, Workbook, CellCensus, FormatCount, MinimalCell,
  MinimalSheet, MinimalStyles, build_minimal_xlsx, build_minimal_xlsx_styled, col_index_to_letters,
  parse_a1_ref}`; `Workbook::format_census`;
  `ExtractedCell::{style, format}` (bd-jg43.1). `Sheet` and `Workbook` implement `PartialEq` over every field
  (bd-r7lp), so two parsed workbooks are equal only when every cell is equal, whatever their `sha256`.
- `styles::{Styles, NumberFormat, BUILTIN_FORMATS, builtin_code, parse_styles, styles_part_name,
  decimal_is_non_integer}` (bd-jg43.1): a cell's `s` resolves through `cellXfs` to a `numFmts` code or an
  ECMA-376 §18.8.30 built-in. Without `s` it uses xf 0, and with no styles part every cell is General. An index
  past `cellXfs` is `BadStyleIndex` and an id neither listed nor built in is `Unknown`; neither is clamped. A
  styles part that does not parse, or an `s` that is not an unsigned integer, refuses the workbook.
  DESIGN (bd-wc79): style list end tags accept XML whitespace. Duplicate lists, duplicate custom format IDs
  and unclosed lists refuse the workbook.
- `numfmt::{parse_format, display, FormatSpec, Section, Displayed, DisplayRefusal, Unsupported}` and the refusal
  codes; `ExtractedCell::displayed`, `Workbook::displayed_census`, `DisplayedCensus` (bd-jg43.2). The displayed
  value comes from the stored decimal text by exact digit arithmetic, never `f64`. The section is chosen by the
  stored sign. The value, x100 for `%`, is rounded half away from zero to 15 significant digits and then to the
  section's decimals. Section choice and both roundings are hypotheses that the LibreOffice cross-check decides.
  Every format construct outside the supported subset refuses the code by name.
  DESIGN (bd-272.3): General can display positive decimals below 1,000 with one or two fractional places
  after the 15-significant-digit step, in the verified plain Arial 8 centered layout with visible explicit
  column width ≥ 6.5 in Calibri 11 Normal-style width units. A themed Normal font must resolve to Calibri.
  This uses the shortest decimal text and retains the exact original stored text. Formulas, merges,
  layout overrides and cells outside this domain retain the existing General non-integer refusal.
  FACT (bd-272.3): LibreOffice 26.2.7.3 matched all 167 previously refused strip-ratio tokens at original
  widths in eleven hash-verified Mine Stats workbooks. Narrowing the Q3 2026 `Minestats1!C8` column group
  produced overflow marks without changing the cached value. The real-files as-shown check exercises every
  admitted General decimal.
- `numtok::{tokenize, Token, NumberToken, Dec, BasisTok, PeriodTok, UnitTok, Currency, ScaleWord, Hedge, Span}`
  (BD-345.S1): pure lexical inputs for cited disclosure lint. Numbers use exact `i128` mantissa and decimal
  scale, with their own printed step and UTF-8 byte spans into the original text. Comma grouping, accounting
  parentheses, signs, percentages, explicit scale words and ranges retain their printed information. An explicit
  scale word scales the number and step; a unit such as `koz` never converts its value. Percent values remain
  percentage points. `g/t` and `grams per tonne` retain grade values and their printed precision unchanged.
  DESIGN (bd-vnik.1) — After a quantity, `mm`, `cm`, `m`, `km`, `ha`, `m²`, `km²` and `m³` preserve their
  units and printed steps. ASCII exponents `m2`, `km2` and `m3` have the same meaning. In the numeric grammar,
  `12m` and `12 m` mean metres. Uppercase `M`, a currency prefix (`US$12m`) or an explicit following unit
  (`12m USD`, `12m tonnes`) preserves the millions reading. Dated `9M` still denotes nine months.
  An explicit dimension makes `1200–1500 m` a measured range. Mixed spatial units are unsupported.
  A range keeps both endpoint precisions. The token span includes its prefix and suffix.
  `$` alone remains an unspecified dollar currency; `US$` explicitly names USD.
- `numtok::equality::{Context, Metric, context}` is the shared bounded one-number equality grammar for
  cited checks and derived-value queries. Callers supply known subjects and citation spans; the parser
  retains the same explicit metric, period, ownership and unit requirements and refuses residual prose.
  It creates no Claim, selects no source vintage and supplies no missing semantic or evidence metadata.
- Basis and period tokens are finite lexical matches, not a sentence interpretation. Explicit ownership,
  per-ounce/per-pound sold or produced denominators, credit convention and definition words stay separate.
  `BasisTok` classifies ownership, denominator and credit tokens lexically without supplying a missing basis.
  Only `ownership basis unprinted`
  or `unprinted ownership` supplies the unprinted marker. Quarter/half and spelled nine-month tokens without a year keep `None`;
  no current year is supplied. Explicit period and ownership metadata do not become extra numerical amounts.
  Nine-month abbreviations require an explicit year (`9M 2030`, `9M2030` or `20309M`); an undated `9M`
  retains its existing meaning as the numeric amount nine million. `nine months of 2030` and
  `first nine months of 2030` identify the same cumulative calendar support, never Q3 or a full year.
- `reliance::{Journal, ReleaseKey, ReissueRequest, MAX_JOURNAL_BYTES, MAX_JOURNAL_RECORDS}`. `Journal::create` uses
  `create_new`, validates genesis, writes and syncs it, and on Unix syncs its existing parent directory.
  `open_read(path, optional_pin)` retains a shared OS file lock; `open_write(path, expected_head)` retains
  an exclusive lock through replay, expected-head comparison and all subsequent appends. `ledger` and `head`
  expose the committed snapshot. `validate_append` stages the same checks without writing; `append` publishes
  its new head only after the complete line is written and synced. A new head is not automatically marked
  externally pinned. Dropping the handle releases the lock.
- DESIGN (BD-347): `Journal::issue_bytes` verifies the exact artifact digest and validates the owner capability,
  clock and append before creating a new output. It syncs the output and parent directory before committing
  the issuance, retaining its exclusive journal lock throughout. `export_current` reads bounded bytes once,
  verifies their issuance and current-use status, and creates a byte-identical local copy while retaining
  an independently pinned journal lock. Retrieval does not register a new recipient or assert receipt.
- DESIGN (BD-347): `Journal::reissue_current` registers a new generic recipient and purpose for the exact
  `ReissueRequest::source_issuance` identity, not an arbitrary issuance with the same output digest. It requires
  a healthy, independently pinned exclusive writer, reads the artifact once, verifies its selected output
  digest and gates current status before creating a destination or advancing the status cut. It preserves
  every selected producer field, changing only recipient, purpose and issuance time, then uses `issue_bytes`
  for capability/transition validation, private `create_new`, sync and append. Neither a stale status cut nor
  withdrawn/superseded bytes can be refreshed by forwarding. The new record establishes a local registered
  copy; it does not establish delivery or carry forward a human sign-off.
- `ReleaseKey::read` accepts an exact-size, nonzero regular, non-symlink file. On Unix it refuses group/other access;
  on platforms where this private-file policy is unsupported it refuses. `sha256` exposes only its public
  header commitment. The adapter does not generate keys or choose an operator's state directory.
- `forecast::{Journal, MAX_JOURNAL_BYTES, MAX_JOURNAL_RECORDS, MAX_REQUEST_BYTES}`. `create(path, cell_id,
  clock_skew_ns, clock)` uses create-new semantics, a private Unix mode, exclusive lock, runtime-stamped genesis
  and file/parent-directory sync. `open_read(path, optional_head)` retains a shared lock; `open_write(path,
  expected_head)` retains an exclusive lock through complete replay, final-head comparison and append.
  `records`, `header`, `head` and `is_pinned` expose the committed snapshot. `append(request, clock, validate)`
  invokes the validation closure before writing; its caller replays `ForecastLedger` semantics on staged state.
  A successful append clears the old pin status; the newly returned head must be retained independently.
- `forecast::timestamp::{verify_rfc3161, verify_rfc3161_with_intermediates, VerifiedTimestamp,
  proof_times_from_text, receipt_entry_exists, record_receipt_name, record_intermediates_path}`.
  Receipt lookup preserves canonical precedence even for a broken filesystem entry. The optional
  `tsa_chain.pem` lookup retains broken entries so the verifier can refuse them. Verification takes
  receipt and trust-root paths plus the expected digest, returning `fmine_calib::record::ProofTimes` and
  SHA-256 fingerprints of both input files. The text parser is exposed for known-answer tests and performs
  no authentication by itself. Each stated accuracy component rounds upward to whole seconds; a nonzero
  fractional generation time widens the upper endpoint by one second. Unspecified components add zero,
  preserving the existing frozen-record verifier's rule.
  The intermediate-aware entry point combines the receipt's embedded certificates with an optional bounded
  PEM file, passed only as `-untrusted`. An exclusively created private temporary input supplies that chain
  while the receipt stays on stdin; its owned files are cleaned up after use. These certificates can complete
  a chain but never become additional trust anchors. Supplied intermediate fingerprints are checked before
  and after verification as for the explicitly selected root bundle.

## 5. Refusals
- `G-BULL-1`: formula-error cells and `hidden`/`veryHidden` sheets go to `Workbook::quarantined`. Hidden sheets are
  parsed into `Workbook::hidden_sheets` (BD-331.S2, for the hidden scope), never into `sheets`, `sheet()`,
  `cell_census` or the numeric digest; their formula errors are not logged.
- `G-BULL-2`: placeholders are typed, never zero. A placeholder keeps its token exactly as stored, surrounding
  whitespace included (`"— "` and `"—"` stay distinct); a number keeps its stored text in
  `ExtractedCell::number_text`.
- `Workbook::from_file` on a missing or unreadable path returns `IoError::FileRead` naming the path. There is no
  fallback content of any kind (`BD-321`).
- Workbook relationships name the shared-string and style parts, including nonstandard internal paths. The
  standard paths remain the default when their relationship is absent. Missing explicitly referenced parts and
  unresolved shared-string indexes refuse the workbook, with the part or cell locator in the error (`BD-271`).
- No cell is dropped or re-typed silently. The worksheet scanner reads every `<c>` start tag, line-wrapped or with
  single-quoted attributes included. A reference given twice in one worksheet refuses, even when one copy is empty.
  So does a tag with no usable `r`, located by sheet and cell ordinal. A boolean (`t="b"`) refuses because
  `CellValue` has no boolean variant: its stored `1` would otherwise read as the number 1. So does a stored
  number that is not finite (`1e999`, `NaN`, `inf`), with its locator. None of these occurs in the 42 local corpus
  workbooks (422,875 cell tags), so no registered extraction moves.
- Hostile archives (BD-073). `read_zip_entries` refuses, before allocating, an entry declaring more than
  `MAX_ENTRY_BYTES` (64 MiB) uncompressed or an archive declaring more than `MAX_ARCHIVE_BYTES` (256 MiB):
  `ZipError::Limit`. Inflation stops at the declared size, and an entry that inflates to any other length is refused,
  so an 840-to-1 stream declared at 1,000 bytes never grows past 1,000. A stored entry whose two sizes differ, and a
  name that appears twice, are `ZipError::InvalidArchive`: a spreadsheet program and this reader cannot take
  different parts under one name. The registered workbooks peak at 0.4 MB an entry. CRC-32 is not checked; a
  registered file's integrity is its SHA-256 against the source registry.
- OMF files (BD-194) refuse with `FMINE-REF-506` and a detail beginning `OMF: ` that names the element and attribute
  path. A member is at most `MAX_MEMBER_BYTES` (1 GiB), the members together `MAX_ARCHIVE_BYTES` (2 GiB) and the
  inflated index `MAX_INDEX_BYTES` (64 MiB); Parquet pages, decoded bytes and rows are bounded too, and JSON
  nests at most 128 deep. Refused:
  - a comment other than "Open Mining Format 2.x"; a compressed member; a member whose CRC-32 is wrong; no index;
  - gzip with a bad header, CRC-32 or size; JSON with duplicate keys, a bad number, escape or surrogate, or trailing
    text;
  - Parquet outside the subset: dictionary pages, other codecs, repetition, deeper nesting, encryption, INT96 and
    fixed-length types, or a page CRC that does not match;
  - an array whose columns, types or nullability are not those OMF gives it, or whose length is not the index's
    `item_count`; a member the index names that is absent;
  - the vendor reader's checks: category indices below the names count, segment and triangle indices below the
    vertex count, sizes above zero, boundaries that do not decrease, sub-block parents inside the grid, corners
    with `min < max <= count` (free-form in [0, 1]), and sub-block sizes of the mode, octree ones aligned;
  - the vendor validator's errors: finite origins and sizes, unit axes, orthogonal axes, counts above zero, octree
    counts that are powers of two, an attribute at a location its element does not have, a length other than the
    location's, and a projected texture anywhere but `Projected`.
  The vendor validator compares u with v three times (omf-rust 64d3057); this reader checks all three pairs, and
  refuses a NaN size or boundary, which the vendor lets through. Its warnings are not checked: two elements may
  share a name. Images are checked by signature only, and members the index never names are not read.
- OMF block proportions (bd-aqfl) refuse with `FMINE-REF-506` a name that no element, or more than one, carries
  (composites searched too), and an element of the wrong kind; with `FMINE-REF-109` a tensor grid, or axes whose
  determinant is zero or not finite (the reader already holds axes to unit length and right angles within 1e-6,
  so only a hand-built `Project` reaches it); then with `ClosedMesh::certify`'s, `BlockGrid::new`'s and
  `block_proportions`' refusals (`109`, `207`), among them a surface that is not closed and outward.
- OMF pits (bd-joiv) refuse with `FMINE-REF-506`:
  - a block model name that no element, or more than one, carries, or an element of another kind;
  - a value or domain attribute that is missing or ambiguous, is not on the parent blocks, is the wrong type
    (values are integer or float Numbers, domains are Categories), or has a null.
- They refuse with `FMINE-REF-109`:
  - a tensor grid, a W that is not straight up, or a mirrored frame;
  - sizes no power of two up to 2^32 makes integers;
  - `per_unit` 0, a value that is not finite, or a weight outside `i64`;
  - a category above 65,535.
- Then `pitflow`'s own refusals (`207`) apply: among them a domain the slope table lacks, a negative revenue for
  shells, and the value-sum guard.
- Schedules (bd-fr8x) refuse a capacity attribute as values are refused. DESIGN (bd-m4zs, bd-ynwq): capacity
  coefficients can be signed for blend rows. Their exact scaled ceiling must fit in `i64`, or they refuse
  (`109`). Float scaling uses the represented binary64 value. `toposort`'s refusals (`207`) cover limits
  that are not one per period or are negative, a rank that is not one per block, a negative discount rate, and a
  schedule that fails `check`.
- LP schedules (bd-djb7) refuse as schedules do, then pass on the refusals of `relaxation`, `LpProblem::new`,
  PDLP's `solve` (among them options out of range), `Shares::new`, `starts` and `incumbent`.
- Outside solutions (bd-06kg): `guided_schedule` refuses through `Shares::new` (`FMINE-REF-207`) a share outside
  `[0, 1]`, even by one ulp, rather than clamp it, and a count that is not one per block and period.
  `schedule_bound` passes on `certified_bound`'s refusal of a `y` that is not one finite value per row.
- Candidates (bd-jfg4): `periods` refuses an attribute as values are refused (`506`), but a null is a block left
  out. It refuses (`109`), naming the block, a value that is not a whole number (`2.5`, NaN, infinity), or lies
  below `first` or more than `u32::MAX` above it. It never rounds or clamps. `candidate_schedule` refuses as
  schedules do (`207`), and refuses a candidate that is not one entry per parent block or puts a block past the last
  period, naming the block. Breaking a requirement or a limit is not a refusal: `check` reports it.
- Designs (bd-hq5y): `design` passes on the refusals of `surface_mesh_in` (`506` for a missing element or one that
  is not a Surface, and `ClosedMesh::certify`'s for a surface that is not closed) and of `block_proportions`
  (`109` for a depth above 6). It refuses (`109`) a design whose bounding box leaves `[0, size · count]` on any
  axis of the block model's frame. In a turned frame, rounding may refuse a design that only touches the model's
  side. `against` and `total` refuse (`207`) a shell or weights that are not one per block.
- XML text and attribute values decode once, where they are read, as an XML parser delivers them: the five
  predefined entities and every decimal or hexadecimal character reference to an XML 1.0 character (`&#160;` is
  U+00A0, and `<v>&#52;2</v>` is the number 42). In an attribute value a literal tab or line break is a space. No
  DTD or entity declaration is read, so nothing expands; a part holding one refuses (`T1` above).
- `numtok` keeps malformed grouping, unsupported attached notation, decimal overflow and ambiguous standalone
  dash signs as `UnsupportedNumber`, allowing the consumer to remain unchecked. It never rounds an overflowing
  input into range. Trailing zeros retain the finest printed step; hedge words are qualifiers and do not invent
  a wider tolerance. Claim IDs embedded in words are not quantities. Unrecognised prose remains for the caller's
  supported-predicate check; tokenisation alone never produces a verification verdict.
- Reliance reads are bounded to 64 MiB and 100,000 records; each decoded frame is bounded by the S0 4 MiB
  limit. Empty, odd-length, uppercase or overlong hex lines, incomplete final lines, invalid frames, illegal
  transitions and wrong final-head pins refuse. An ancestor pin never accepts a newer untrusted suffix.
  Journal integrity/head/locking failures use `FMINE-REF-502`; unreadable paths use `FMINE-REF-506`;
  missing release authority or unsupported private-key protection uses `FMINE-REF-304`.
- No repair, truncation, replacement or fallback journal is attempted. A failed write or sync poisons its
  writer handle and retains all bytes for inspection. OS locks coordinate cooperating local writers and
  readers; filesystem access controls and the external pin remain necessary against file replacement.
- Forecast journals enforce the same 64 MiB and 100,000-record storage limits with a 64 KiB operation limit.
  The S0 codec rejects corrupt/truncated/noncanonical chains. Runtime clock failures, rollback, wrong final heads,
  lock conflicts and changed file lengths refuse with `502`; unavailable paths use `506`, malformed fields `107`.
  A validator refusal preserves its original code and leaves disk bytes, sequence and committed head unchanged.
  A failed write/sync poisons the handle; no retry or repair is attempted. Creation failures may leave an
  uninitialized path, which is retained for inspection rather than overwritten by a second create.
- Timestamp inputs must be nonempty regular, non-symlink files of at most 4 MiB. Duplicate time/accuracy
  fields, malformed fractions, invalid subsecond accuracy components, overflow, wrong imprint algorithm,
  failed signature/chain checks and changed root fingerprints refuse. Missing/unreadable inputs use `506`,
  unavailable OpenSSL uses `202`, and invalid proofs use `505`. OpenSSL runs with `LC_ALL=C`, an empty local
  configuration and explicit `-CAfile`; `SSL_CERT_FILE` names that same file and `SSL_CERT_DIR`
  names the non-directory file, preventing an ambient hashed trust directory. No network store is selected.
  Both the original and resolved root paths are fingerprinted again before a verified result is returned.

- HTML requires an explicit, well-formed table subset. Malformed, ambiguous or unsupported table structure
  returns a typed refusal without returning partial numeric tables. Row and column spans retain their origins;
  overlapping spans, spans crossing row groups, and expansion beyond the bounded grid refuse. Comments and
  script content cannot create tables, and attribute quotes are respected while scanning tags.
- HTML numeric recognition never removes arbitrary separators or joins adjacent text runs into a new number.
  Footnote-marked or unsupported tokens remain text. Placeholders retain their printed text and never become
  zero. Entity decoding occurs once; decoded text is never reparsed as markup.
- The legacy `extract_html_tables` projection retains its original signature, emits each merged origin once,
  and leaves covered positions empty. On a refused document it returns an empty vector; consumers requiring
  diagnostics and source evidence must use the fallible `HtmlDocument::from_bytes` API.

## 6. Determinism class
`forecast/prefix.rs` is `BitwisePortable`. Pure byte-slice parsers (`xlsx`, `html`, `omf`, `numfmt`, `numtok`, `zip_inflate`) produce deterministic outputs for identical input bytes; local journal and TSA adapters perform bounded filesystem or OpenSSL subprocess I/O.

## 7. Evidence class of outputs
Binds source bytes and SHA-256 digests (`SourceAnchor`) without promoting evidence or interpreting issuer financial semantics (`fmine-public` owns semantic classification).

## 8. Validity domain
Missing files, corrupt ZIP/DEFLATE streams, malformed workbooks, oversized journals, OMF 1 files, and unsupported Parquet writers fail closed with `IoError` or registered `Refusal`s. Depends on `fmine-core`, `fmine-evidence`, `fmine-claim`, `fmine-runtime`, `fmine-geom`, `fmine-optimize`, `fmine-lp`, and `fmine-calib`.

### Failure modes and deterministic fallbacks
Missing files, corrupt ZIP or DEFLATE streams and malformed workbooks fail closed with `IoError`. No fallbacks.
Reliance failures return registered `Refusal`s. A caller issuing a new artifact holds the writer lock, validates
its entry first, creates and syncs the exact artifact with `create_new`, then appends the issuance. If that final
append fails, a previously unissued digest cannot pass the current-use gate. Failed forwarding of an already
issued digest adds no recipient record or successful issuance receipt; its existing status remains unchanged.
A current-use export keeps its
pinned shared journal handle alive through its exact-byte copy; checking and dropping the handle before copying
would permit a concurrent withdrawal race.

## 9. Oracles
- `GATE-BULL-01` (part 1 extraction fidelity) and `KILL-6` (OMF purity, 923-line Parquet subset, 2,877-line OMF reader).
- `testdata/sec_exhibit_2026q3.tsv` records the printed tokens and original byte ranges of all
  63 numeric origins in nine selected cost rows of SEC accession 0001193125-26-453391, Exhibit
  99.2 (BD-057). `html_sec_filed_cost_cells_match_reviewed_tokens_and_origins` checks the
  pinned complete submission, original embedded exhibit and every selected cell.
- `fixtures/fmine-io/omf_section_schedule_highs_{columns,rows}.txt`: HiGHS solution of `testdata/omf_section_schedule.mps` via `scripts/oracle/highs_lp.py` (`scipy 1.18.1`, independent parser).
- `fixtures/fmine-io/ezdxf_dxf.txt`: nine DXF files written by ezdxf 1.4.5 and its reading of each, via
  `scripts/oracle/ezdxf_dxf/assemble.py` (pinned PyPI wheels, BD-195). `tests/dxf_ezdxf.rs` requires every entity
  exactly in WCS, the skipped types, and the named refusals; closed layers' certified volumes hold the exact
  rational volume, which ezdxf's binary64 sum misses by 0.2 m³ at UTM coordinates.
- `fixtures/fmine-io/laspy_las.txt`: fifteen LAS files written by laspy 2.7.0 and its reading of each, via
  `scripts/oracle/laspy_las/assemble.py` (pinned PyPI wheel, BD-196; the plan's PDAL and LAStools are not installed).
  `tests/las_laspy.rs` requires LAS 1.4 point formats 0 to 10, WKT, Extra Bytes and an EVLR field for field, and
  refuses the LAS 1.2 and 1.3 files by version.
- `fixtures/fmine-io/python_csv_dialects.txt`: nine CSV inputs spanning all six CSV dialects registered in
  `registries/io_dialects.toml` plus RFC 4180 edge cases (CRLF/LF/CR-only, quoted commas, doubled quotes,
  embedded newlines, UTF-8 BOM, missing trailing newline, strict post-quote and unterminated-quote rejections),
  parsed by Python 3.15 stdlib `csv.reader(..., strict=True)` via `scripts/oracle/python_csv_dialects/assemble.py`
  (`BD-198`, `GATE-PORT-01`). `tests/csv_dialects_oracle.rs` verifies exact cell parity, quarantine dialect
  semantics, BOM transparency, PII redaction, and EOF `MAX_QUARANTINE_ROWS` budget enforcement.
- Fuzz targets `fuzz/fuzz_targets/{xlsx,numfmt,html,journal,omf,dxf,las,csv,numtok,quarantine,acquire,strings}.rs`.
  The last three run the CAS-backed importers against `quarantine::DigestOnlyStore` (feature `fuzzing`, enabled
  only by the fuzz workspace), which digests each source as `CasStore` would publish it and writes nothing.

## 10. Known gaps
Reads cells and adapts the reliance model to local files; does not interpret tables (`fmine-public`) or compute
metrics (`fmine-metrics`).
The DXF reader reads model-space POINT, LINE, 3DFACE, LWPOLYLINE, POLYLINE and polyface meshes from ASCII DXF. It
refuses arcs (bulges), fit polylines and polylines tilted from world XY, and skips polygon meshes, blocks, paper
space and other entity types, naming them in `skipped_entity_types`.
The OMF reader reads; it does not write OMF, decode images, transform geometry into world coordinates, or turn a
block model into the engines' types beyond the parent grid that block proportions take. It reads OMF 2 only: OMF 1
files and Parquet from other writers outside the subset are refused, not converted. Block proportions do not handle
tensor grids, sub-blocks, or surfaces that are open or intersect themselves (the last is not checked).
OMF pits take block values as given in attributes. They hold no price deck or cost model, do not value sub-blocks,
and do not write the pit back to OMF. Schedules have no destinations (PCPSP). `schedule` takes the caller's
ranking; `lp_schedule` searches from the LP's starts and reports its gap to the bound, but proves no schedule best.
No outside solver runs in CI or at run time: HiGHS ran once in the lab and its output is pinned.
`plan schedule --omf` exports source-bound MPS and imports named primal/dual values, retaining separate
binary64-LP and integer-schedule certificates. The command also admits candidate period attributes. A candidate
comes only as periods per parent block, from an attribute or the caller. Periods as dates, a calendar, vendor
string files and partial blocks are not read, and a broken candidate is never repaired. The shell-to-design loss is
geometric: no grade uncertainty over realizations (no geostatistics here), no ramp-induced slope flattening, no
check of the design against the slopes, and no closing of an open design surface.
The bounded HTML reader is not a browser or DOM repair engine. It does not execute scripts, resolve CSS,
interpret inline XBRL transformations, or establish issuer, metric, period or ownership semantics. Its source
anchor records the inspected bytes and location, not the financial meaning, publisher authenticity or independent
publication time.
The draft tokenizer recognises a bounded ASCII-number and lexical-context grammar, not arbitrary mathematical
notation or prose semantics. It makes no publicness, calibration or legal conclusion. The two-reader issuer
sentence corpus and its precision/recall study remain separate work; synthetic lexer tests do not stand in for it.
The reliance file is a bounded local seam until the authority ledger is available. It is not a replicated
authority service, authentication signature, clock synchronisation service, key manager or notification system.
It cannot establish that all detached copies were recalled; it records only known issuances.
The forecast store provides local durable ordering, not external time authenticity, replication or a substitute
for forecast semantic replay. Its declared host-clock bound is an operator assumption. Advisory locks coordinate
cooperating processes; independently retained pins detect a changed final head but do not authenticate the writer.
The separate timestamp adapter authenticates the TSA's assertion under the caller's selected roots. It does
not select or endorse a TSA, fetch revocation information, perform network verification or establish that a
local test authority is an independent time witness. Its input fingerprints permit the trust choice to be audited.
- `lab_certificate` proves that the copy is the original a record names, not that the lab signed it: the
  original's own signature (signed PDF, lab PKI) is not checked. No importer reads certificates from a lab's
  delivery yet.

## 11. Public API
- `xlsx::{Workbook, CellValue, MinimalCell, MinimalSheet, build_minimal_xlsx, build_minimal_xlsx_styled}`
- `HtmlDocument`, `HtmlSourceTable`, `HtmlSourceCell`, `HtmlTable`, `extract_html_tables`, `IoError`
- `forecast::{Journal, prefix, timestamp}`, `reliance::{Journal, ReleaseKey, ReissueRequest, decode_journal, read_artifact}`
- `omf` (OMF 2 reader, block proportions, pit/shell/schedule/design adapters), `minelib_report`, `source`, `numfmt`, `numtok`, `styles`, `zip_inflate`.
- `lab_certificate::{CertificateOriginal, IngestedCertificate, CertificateError, ingest_certificate, verify_certificate}`
- `met_balance::{RecoveryLedFamily, PersonalColumnPolicy, VerifiedImportRow, RecoveryLedImportFile, printed_decimal_precision, import_recovery_led_csv, import_recovery_led_csv_from_workspace}` (`BD-336` / `bd-chwo`)
- DESIGN (bd-7ehc). `met_balance::import_one` reads a bounded regular file and refuses rejected
  rows. `check_composite_basis` checks the registered dry grade units and sample supports before
  matching balance `COMPOSITE_SAMPLE_ID` to sampler and assay `SAMPLE_ID`. No link is inferred.
  `check_shipment_basis` checks each registered shipment mass, assay and commercial column at
  plant-lot support. The `payable` basis identifies the denominator of copper price and refining
  rates. Treatment uses dry concentrate. Monetary amounts use USD, with no currency conversion.

## 12. Proof obligations
### Proof obligations and controls (`PO-*`)
- `PO-IO-1`: on the 18 registered Barrick workbooks, the per-workbook census (visible and hidden sheets; numeric,
  placeholder, error and text cells) and numeric digest equal an independent reader's (MOR_CASE E820; asserted in
  `fmine-public`'s ignored real-file test).
- `PO-IO-2`: writer-to-parser round trip on a synthetic workbook reproduces typed cells, quarantine, census and a
  digest computed from the fixed listing format (unit test).
- `PO-IO-3` (BD-345.S1): synthetic known answers check the documented decimal/step examples, accounting negatives,
  range endpoint precision, each basis/period class, explicit currency and unit distinctions, UTF-8 spans and
  malformed/overflowing numbers. Seeded Philox text checks totality and non-overlapping character-boundary spans.
- `PO-IO-4` (BD-347): synthetic filesystem tests preserve every previously committed byte through issuance
  and withdrawal, check exact line heads, reject wrong keys before append, verify shared/exclusive lock
  exclusion and expected-head CAS under concurrent writers, refuse corrupted/torn/reordered/replayed journals,
  retain committed state after an I/O failure, and refuse insecure or malformed key files. These tests exercise
  local filesystem behavior; they do not establish partner receipt or hardware power-loss durability.
- `PO-IO-5` (BD-073, threat T1): `tests/reader_mutations.rs` mutates two synthetic workbooks, one stored and one
  deflated with dynamic-Huffman, fixed-Huffman and stored blocks, under fixed Philox keys: 4,000 mutants each,
  split between byte edits to the archive, edits to one entry re-zipped intact, and overwrites inside the deflated
  payloads. Through `read_zip_entries`, `Workbook::from_bytes`, the three censuses and every displayed text, no
  mutant panics and an accepted archive stays within both bounds. Each seed must be refused and accepted at least
  one time in twenty and reach display refusals, and the deflated seed's inflater refusals meet the same floor, so
  the search is not vacuous. This is a bounded random search, not a proof and not a coverage-guided fuzzer. The
  coverage-guided targets for the same code are `fuzz/fuzz_targets/xlsx.rs` and `numfmt.rs` (`scripts/fuzz.sh`).
- `PO-IO-6` (BD-194): `omf::tests` builds OMF files member by member, with Parquet from the crate's own test
  writer (`omf::parquet::testkit`, v1 and v2 pages, GZIP and none, split pages and row groups, both level
  encodings). One file holding every geometry and attribute type reads back equal to the values written, and each
  refusal of §5 is reached by a file with that one defect. The test writer shares its author with the reader, so
  `tests/omf_samples.rs` reads the files omf-rust publishes (tree 64d3057, MIT), written by parquet-rs. The files
  are not committed; it is `#[ignore]`d and reads them from `FMINE_OMF_DIR`. On 2026-11-03 its five tests passed:
  - `one_of_everything.omf`: every element, attribute, value and null equals the vendor test's constants, and
    omf-python's copy of it equals it element for element;
  - pyramid and bunny: the vendor examples' values, and the bunny's 69,634 vertices and 69,630 triangles read;
  - the octree bunny: each of 5,123 sub-blocks gives its source CSV's centroid within 9.1e-13 m, and its size and
    category exactly; the 1,774 body centroids, computed in the vendor's order of operations, equal the vendor
    reader's output bit for bit;
  - omf-python's test files: nullable numbers, dates, date-times, categories, booleans and colors, continuous
    colormap ranges, element metadata and a duplicate name read as generated; `missing_parquet` and
    `array_length_mismatch` are refused, as the vendor refuses them.
  - The bunny surface against the octree bunny (bd-wn57, `omf::proportions_in_surface` at depth 3, in the model's
    frame turned 10° about Z).
    - The surface certifies closed. Its volume encloses 6,039,237,580.3241 m³ in both the model's frame and the
      world's.
    - Of 384 parent blocks, 170 are certified wholly outside and hold no Body sub-block, 23 wholly inside and hold
      no Air, and 191 are crossed.
    - The vendor's Body sub-blocks, a classification independent of `volcert` whose rule is not published, total
      6.044e9 m³ (0.08% above the volume). Every parent's Body share lies within its certified bounds. That was
      observed on the first run and is kept as a regression check, not derived.
  Two bugs planted in turn (nulls inverted, octree alignment unchecked) each failed the unit tests, and the first
  failed three of the four sample tests; both were reverted. `mutated_files_are_read_or_refused_and_never_panic`
  edits one member of the every-kind file at a time, the index as JSON text and other members as bytes, rezips it
  with true CRC-32s and reads it: 1,000 mutants in each of three page forms (GZIP v2, and v1 and v2 without a
  codec). None panicked and every refusal was `FMINE-REF-506`; the forms read 36, 40 and 55 and refused the rest,
  over a floor of one in fifty each way. Its floor was one in twenty until the GZIP form read 50 of 1,500, because
  the gzip CRC-32 refuses most edits to a page. It is a bounded random search, not a proof. The coverage-guided
  target is `fuzz/fuzz_targets/omf.rs`. It takes the members, not the archive, so that a mutation is not stopped by
  a CRC-32, and it checks every project it reads for in-range vertex, category and sub-block indices. Its seeds
  (`fuzz/seeds.py`) are the every-kind file in four uncompressed page forms, plus the omf-rust samples under
  64 KiB when `FMINE_OMF_DIR` is set. Its first 24 h run started 2026-11-03 03:07Z; its result belongs on BD-197.
  Not checked: files from writers other than omf-rust.
- `PO-IO-7` (bd-aqfl): `omf::tests::a_wireframe_against_a_block_model_gives_each_parent_block_its_proportion`
  writes a box Surface as an element origin plus vertices from zero, inside a composite, and 3 × 1 × 2 unit
  blocks that the box covers in quarters. The surface's volume enclosure holds the box's volume. At depths 0 to 3
  each block's exact proportion lies within its bounds;
  from depth 2 the bounds equal it, and the sure volume is the box's 1.96875. Depth 99 is refused. With the element
  origin dropped (planted, reverted) the first block's 0.375 fell outside its bounds [0, 0].
  `proportions_refuse_missing_ambiguous_and_unsuitable_elements` reaches each refusal of §5 on the every-kind file.
  `a_turned_or_mirrored_block_model_gives_the_box_its_proportions_in_its_own_frame` (bd-wn57) places the same box
  through the model's axes in three frames: x, y and z; a turn that also tilts; and a mirror. The x, y and z frame
  and the mirror give the exact proportions from depth 2. In the tilted frame, which rounds every coordinate, each
  proportion lies within its bounds and the band narrows with depth (total 3.25, 1.92, 0.98 at depths 1 to 3).
  Axes that span no volume are refused. Planted, reverted: without the mirror's triangle reversal the mirrored box
  was refused as inward; with the origin left out, the first block's 0.375 fell outside [0, 0].
  The real files are in PO-IO-6's `omf_samples.rs`.
- `PO-IO-8` (bd-joiv): `omf::tests::an_omf_block_model_gives_its_certified_ultimate_pit_and_shells` writes a
  5 × 1 × 3 section of 12.5 m blocks (sizes scale to 25) with its ore at the bottom centre.
  - At 45° and 4 per unit, ore at 9.25 pays for its 9-block cone (value 5 quarter-units), and ore at 7.75 does not
    (the pit is empty). At 1 per unit, 9.25 rounds to 9 (value 1).
  - Two domains, the lower ones at 2:1, narrow the cone to 5 blocks, which 7.75 pays for (value 15).
  - Shells at revenue factors 1/2, 3/2 and 2 hold 1, 9 and 9 blocks, worth 1, 19 and 16 in units of their
    denominators.
  - Every in-pit flag and first shell is checked block by block in OMF order, all against hand counts.
  - A model turned about W is taken.
  `omf_pits_refuse_unsuitable_models_and_attributes` reaches each refusal of §5. With the layer reversal dropped
  (planted, reverted), the ore sat on top and was mined alone, `(37, [2])`.
  Not checked: a real OMF block model; models larger than the test's 15 blocks.
- `PO-IO-9` (bd-fr8x): `omf::tests::an_omf_block_model_gives_a_feasible_discounted_schedule` schedules the same
  section over 3 periods at 10%, ranked by its ultimate pit.
  - Blocks of 1.2 t round up to 2 units, so 10 units a period hold five blocks.
  - The result is the hand optimum: four waste blocks in period 0, then the fifth, the three middle blocks and the
    ore in period 1, worth `-16 · 2^40 + 21 · ⌊2^40 · 10/11⌋`.
  - TopoSort filled period 0 with five blocks, and one "later" move deferred one of them.
  - An independent `toposort::check` passes, with period values [-16, 21, 0], uses [8, 10, 0] and the blocks
    outside the pit unmined.
  With uses rounded to nearest (planted, reverted), all nine blocks fit period 0 and the test failed. Limits for
  the wrong number of periods and a missing capacity attribute are refused.
- `PO-IO-10` (bd-djb7): `omf::tests::an_lp_guided_omf_schedule_lies_under_its_certified_bound` schedules PO-IO-9's
  section and capacities from PDLP's solution of the relaxation (ε = 1e-6).
  - The incumbent reaches the same hand optimum and passes an independent `toposort::check` with period values
    [-16, 21, 0].
  - The relaxation's optimum is `25/9 + 20/9.9`: 5/9 of the cone in period 0, all a period holds, and 4/9 in
    period 1. PDLP's certified bound lies at or above it and within 1e-3 of it (4.7979798173 against
    4.7979797980), and above the schedule's own `-16 + 21/1.1`.
  - Planted, reverted: shares from a zero vector in place of PDLP's `x` left every start empty and the search at
    0, and the bound without its sign change fell below the optimum; the test failed on each.
  Limits for the wrong number of periods are refused. Not checked: a real OMF block model; the gap on models
  larger than the test's 15 blocks.
- `PO-IO-11` (bd-06kg): the schedule LP goes out as MPS, and an outside solution comes back checked.
  - `omf::tests::the_schedule_lp_goes_out_as_mps_and_its_solution_comes_back_as_a_checked_schedule_and_bound`:
    - PO-IO-10's relaxation (111 rows, 45 columns) is written as MPS and read back to the same text.
    - PDLP's `x` and bound multipliers, written as solution files and read back, give `lp_schedule`'s incumbent,
      problem and factors, and its bound, bit for bit.
    - Shares of zero give a checked schedule worth no more. Multipliers of zero give a weaker bound (37 against
      4.7979798173).
    - Refused: a share one ulp above 1, and wrong counts of shares and multipliers.
  - `omf::tests::highs_solution_of_the_exported_schedule_lp_comes_back_as_a_checked_schedule_and_bound`:
    - The exported text equals the pinned `testdata/omf_section_schedule.mps`, the input HiGHS solved. A change to
      the relaxation fails here until both fixtures are captured again.
    - HiGHS's shares violate no row or bound (0). The guided schedule passes `check` and reaches the hand optimum.
    - HiGHS's multipliers certify 4.7979797979797985 against the hand optimum `25/9 + 20/9.9`
      (4.797979797979798), held within 1e-6. PDLP's bound at ε = 1e-6 is 4.7979798173.
  - Planted, reverted: the bound without its sign change. Both tests failed.
  - Not checked: a client's commercial solver; any model but this 15-block section; an outside primal solution
    whose shares lie outside `[0, 1]` by the solver's tolerance, which `guided_schedule` refuses (HiGHS's did not).
- `PO-IO-12` (bd-jfg4): a client's schedule in the OMF is checked, then improved.
  `omf::tests::a_clients_schedule_in_the_omf_is_checked_then_improved_and_a_broken_one_is_reported` reads the
  section's "plan" attribute, floats in years from 1: the top layer in year 1, the middle three and the ore in year 2.
  - `check` passes it, with period values [-20, 25, 0] and uses [10, 8, 0]. Its discounted value is
    `-20 · 2^40 + 25 · ⌊2^40 · 10/11⌋`.
  - Local search reaches PO-IO-9's hand optimum in one "later" move (2.7272727 to 3.0909091 quarter-units), and an
    independent `check` passes the result. Both lie under PDLP's certified bound, 4.7979798.
  - The ore alone in year 1 breaks its three requirements, with witnesses (2, 6), (2, 7) and (2, 8) in OMF's
    numbering. The whole cone in year 1 uses 18 of period 0's 10. Neither is improved.
  - An Integer attribute reads too. Refused: 9.25, a value below `first`, 1e19, a period past `u32::MAX` or
    overflowing `i64`, a Category, a missing attribute, one on Vertices, a short candidate, and a period past the
    last.
  - Planted, reverted: the candidate taken without reversing its layers. The test failed.
  - Not checked: a vendor's own export; any model but this 15-block section; the refusal of periods as dates.
- `PO-IO-13` (bd-hq5y): a designed pit against the certified shell gives its loss in exact enclosures.
  `omf::tests::a_designed_pit_against_the_certified_shell_gives_its_loss_in_exact_enclosures` compares boxes
  through the section's full width with PO-IO-9's ultimate pit (values at 4 a unit, tonnes at 10).
  - "design" covers the middle three columns and half of each corner column. At depth 1 every block is exact
    (4 or 8 of 8 sub-cells). In quarter-units:
    - the pit is worth 5 and the design −7;
    - the design leaves −4 (half the pit's top corners) and adds −16;
    - so the loss is 12, with each enclosure a single value.
  - Tonnes: 14.4 t designed against the pit's 10.8 t.
  - "deep design" leaves the top layer out. It is worth 9, so its loss is −4: the slopes are not checked.
  - "rough design" has its sides off the sub-cell faces, so the corner columns are 0.52 inside, worth −7.48. Depths
    1 to 4 enclose that in [−19, −7], [−13, −7], [−10, −7] and [−8.5, −7], each half as wide as the one before.
  - At each depth `loss` equals `shell − design` as an interval.
  - Refused: a design 1 m past the model's side, a missing element, a BlockModel, depth 99, and shells and weights
    of the wrong length.
  - Planted, reverted: proportions left in OMF's layer order. The deep design failed; the full-height boxes, the
    same in every layer, did not.
  - Not checked: a vendor's own design export (an open pit surface must be closed before it is read); turned
    models; grade uncertainty.
- FACT (BD-347, `reliance::tests`): exact artifact issuance and current-use retrieval preserve bytes and
  refuse after withdrawal; invalid digest, key, time, stale or absent trust, and an existing destination
  cannot create an authorized output. A failed final append retains the unissued artifact and poisons its
  writer. Artifact reads refuse special files and inputs over the separate 256 MiB bound. This matches
  saved-report replay and accommodates the complete 87,646,882-byte 2026Q3 public envelope documented in
  fmine-cli::assure_replay; journal and record bounds remain unchanged.
- `reliance::tests` checks that forwarding selects the requested producer when different revisions emitted
  identical bytes, preserves its full provenance and adds only that revision's new recipient to recall.
  Missing/wrong receipt identity, pin, writer authority, key, bounded clock, current status, exact bytes or
  an available destination cannot create a new forwarding record or alter the previous head.
- BD-047 direct filesystem tests reopen exact operations and pinned heads, preserve prefixes across appends,
  exercise shared/exclusive lock contention, reject stale pins, corrupt/truncated/rolled-back files and clock
  rollback, and prove validator failures do not write. A real read-only descriptor triggers append failure and
  verifies poisoning while retaining the previous committed snapshot. Oversized and special files refuse.
- Timestamp parser tests retain exact whole/fractional-second and per-component rounding behavior, refusing
  ambiguous, malformed and overflowing fields. The separately invoked OpenSSL test checks the committed
  DigiCert rules receipt against its expected digest and selected root, and refuses a changed digest or
  unrelated FreeTSA root, including when the correct root is supplied only as an untrusted certificate.
  It is an offline integration test, not evidence that caller-chosen roots are trusted.

- HTML synthetic controls cover merged origins and anchors, exact decimals and UTF-8 byte ranges, one-pass
  entity decoding, fake tables in comments/raw-text contexts, ambiguous numeric markup, malformed spans and
  row groups, hidden content, invalid encodings and global expansion including rectangular padding.
- `cas_ingest` (`BD-056`, offline filing ingest into `FMT-CAS-1` `CasStore`): `ingest_file_into_cas`,
  `ingest_file_into_cas_with_chunk_size`, and `ingest_registered_filings` verify offline SHA-256 pins and
  optional byte lengths before root-last CAS publication (`FMINE-REF-505` on mismatch, `FMINE-REF-506` on
  unreadable file, `FMINE-REF-107` on invalid metadata/digest hex), emitting order-independent `CIB1` batch
  digests and digest-stable zero-write re-ingests (`test_cas_reingest_is_digest_stable`,
  `test_cas_batch_registered_filings_atomic_preflight_and_order_invariant_reingest`).
- `lab_certificate` (`BD-171`, lab certificate originals in CAS): `ingest_certificate` stores the original
  root-last in `FMT-CAS-1` and returns the `fmine_drill` `LabCertificate` record, which names it by the
  original's SHA-256 and by the copy's root. A digest the lab states is checked first; a mismatch
  (`FMINE-REF-505`), an empty original (`FMINE-REF-506`) or a record the drill checks refuse stores nothing.
  The same bytes again give the same root and write no chunk. `verify_certificate` reads the root back and
  refuses a copy that is missing or damaged (the CAS code), swapped for another certificate's, or stored under
  another media type (`FMINE-REF-505`)
  (`lab_certificate::test_an_ingested_certificate_is_linked_to_its_copy_by_digest_and_root`,
  `lab_certificate::test_the_same_original_again_gives_the_same_root_and_writes_no_chunk`,
  `lab_certificate::test_an_original_that_cannot_be_linked_is_refused_and_nothing_is_stored`,
  `lab_certificate::test_a_swapped_damaged_missing_or_retyped_copy_does_not_verify`).
- `acquire` (`BD-188`, `WP-11`, acQuire GIM Suite drillhole export dialect): `import_acquire_export_bundle`
  imports multi-table collar (`acquire_collar_v1`), survey (`acquire_survey_v1`), and assay
  (`acquire_assay_v1`) CSV or `.xlsx` exports through root-last `FMT-CAS-1` quarantine, dialect unit/basis/CRS
  resolution (`PO-PORT-3`), PII redaction on ingest (`BD-292`), exact rational (`ExactQty`) parsing with
  overflow-free continued-fraction comparison, left-censored `<DL` (`AssayReading::BelowDetection`) and
  placeholder preservation, Porgera-class mass-fraction upper bounds (`wt_pct <= 100`, `g_per_t <= 1_000_000`),
  cross-table collar referential integrity, and non-overlapping interval enforcement (`FMINE-REF-102`)
  (`acquire::tests::test_acquire_sample_export_bundle_import_and_domain_rejections`,
  `acquire::tests::test_acquire_xlsx_and_csv_export_parity`).
  Decimal grouping is checked before numeric conversion: commas denote three-digit integer groups,
  never an inferred decimal separator. Censored limits use the same rule. Malformed row-width and
  unvalidated physical/numeric failure diagnostics redact raw text, while the original bytes remain
  available through the source CAS locator. Contact tokens in refusal prose are scrubbed; this is not
  a claim that arbitrary source headers or every free-text field contain no personal information.
- DESIGN (BD-188, bd-zx57): `acquire::drill::prepare_geometry` joins an imported bundle to explicit
  per-hole geometry declarations and returns Corebox collars, surveys and exact millimetre assay spans.
  Accuracy, instrument, run direction, drilling type, actual/planned collar role and grid-north reference
  are supplied declarations. No instrument name supplies a default accuracy. A printed survey-type label
  must match the canonical instrument code or an explicitly declared exact source-label mapping.
  Geometry requires registered WGS84 UTM metre frames, `m` depth/coordinate columns, `deg` angle columns,
  `none` basis and `point_core` support. Sub-millimetre depths, depths beyond the binary64 exact-integer
  range, redacted identities, missing/duplicate/extra declarations and unsurveyed holes refuse. Any
  quarantined source row refuses the entire geometry projection; the caller retains its complete import
  report. This prevents an omitted bad survey station from silently changing a complete-looking trace.
  Output order is canonical by hole and depth, original row indices and all exact/censored/placeholder
  assay readings survive, and source-hash/row survey identifiers preserve source identity. No assay,
  custody, dispatch or certificate records are fabricated, and this adapter writes no authority.
  Synthetic controls in `tests/acquire_drill.rs` check the positive imported trace, known coordinates,
  source-order invariance, source retention and the admission/refusal cases above; authentic vendor parity
  and declaration accuracy remain unestablished.
- DESIGN (BD-166, BD-188): `acquire::composite::prepare_composites` connects prepared assay intervals to
  the existing length-weighted kernel. Explicit domain runs tile every hole from zero through MAXDEPTH,
  without overlaps or gaps; composites never cross a domain contact. One selected column, method, unit,
  basis, length and residual rule govern the projection. Present method labels and numeric unit/basis
  declarations must agree; absent method labels are marked as supplied assumptions. The caller checks
  the selected column's PointCore support in the original import report, where that metadata resides.
  Censored observations contribute `[0, DL]`; placeholders and absent selected cells remain source
  observations without numeric weight. Sampled and unsampled lengths include gaps with no source row,
  and every numeric contributor retains its exact original readings and source index. The selected column
  must occur in at least one source observation, so a typo cannot silently produce an all-missing result.
  Kept and dropped residuals conserve weighted value bounds to the kernel's 1e-12 relative tolerance.
  All holes together are limited to 20,000 pieces, including dropped residuals, before kernel allocation.
  `tests/acquire_composite.rs` checks hand-worked grades and bounds, coverage, domain contacts, every
  residual rule, source-order invariance, metadata refusals and the allocation boundary. This projection
  does not establish assay QA/QC, estimate eligibility or a whole-interval grade across missing support.
