# CONTRACT.md — `xtask`

## 1. Purpose
The T-layer verifier of the workspace (GATE-LAYERS-00, BD-015). `check-all` checks the structural rules over the source tree and `registries/*.toml`: L-1 to L-7, PO-NUM-2, GATE-ORACLE-01 and the §28.4 LOC budget. Other commands do five jobs:
- generate the refusal catalogue;
- capture oracle fixtures;
- check contracts and beads;
- hash, verify, score and order the FY2026 forecast record;
- write the `fmine` binary's bill of materials (`sbom`, BD-073).

`tests/` (39 files) also holds the public lane's cross-crate integration tests. No production crate links it.

- **Crate:** `xtask`
- **Layer:** T
- **Subsystem:** Testpit
- **LOC budget:** not budgeted (dev-only tool; no row in registries/loc_budget.toml)
- **Allowed Module Families:** `["loc", "layers", "deps", "caps", "lifts", "scope", "claims", "det", "kernels", "oracle", "forecast", "refclass", "refusals", "verbs", "int_as", "beads", "contracts", "sbom", "overlay", "pilot", "review", "junior", "reserves", "report"]`

## 2. Inputs
- **The tree.** Member `Cargo.toml` files, `crates/**/*.rs` and `crates/*/CONTRACT.md`. Also:
  - `fixtures/` and their capture records;
  - `docs/delivery/` (BUDGET-AMEND and GATE records);
  - `.beads/issues.jsonl`, `deny.toml` and `franken-stack.lock`;
  - `Cargo.lock` and `rust-toolchain.toml`, for `sbom`;
  - the plan's §8.4 codes and its Appendix F.1 rows.
- **Registries.** `registries/`: `loc_budget.toml`, `lifts.toml`, `lift_drift.toml`, `refclass.toml`, `refusals.toml`, `l6_allow.toml`, `kernels.toml`, `sources/*.toml`, `calendars.toml`, `zones.toml`, `residency.toml` and `pilot_twins.toml`.
- **External programs, read-only:**
  - `cargo tree`, for `check-int-as-001a`, `check-oracle` and `sbom`;
  - `git rev-parse`, `diff`, `ls-files`, `ls-tree` and `show`, for `check-amend`, `check-lifts --upstream`, `check-lift-drift` and `forecast-rules-order`;
  - `openssl ts` (OpenSSL 1.1 or 3.x), for `forecast-record-verify` and `forecast-record-score`, through `fmine-io`'s verifier.
- **Library dependencies:**
  - `fmine-registry`, for the source registries, its TOML subset and the calendars;
  - `fmine-calib`, for the pure forecast record and its scoring;
  - `fmine-io`, for the shared offline RFC 3161 verifier (`fmine_io::forecast::timestamp`);
  - `fmine-public`, for the label-anchored Mine Stats reader that `forecast-baseline` and `forecast-record-score` use;
  - `fmine-claim`, for `refclass::check_refclass` (`GATE-PLUMB-E4`);
  - `fmine-authz`, for `overlay::check_overlay_patch_files` (`check-overlay-patch`, `bd-ou9p`);
  - `fmine-evidence` and `fmine-gen`, for `pilot::run_pilot_design` (`pilot-design`, `bd-yo64`), `review::run_salted_review` (`salted-review`, `bd-kftl`), and `junior::run_junior_campaign` (`junior-campaign`, `bd-gqu3.4`);
  - `fmine-reserves`, for `reserves::run_reserves_check` (`reserves-check`, `BD-222`/`BD-293`/`BD-294`);
  - `fmine-report`, for `report::run_render_report` (`render-report`, `BD-123`/`BD-124`/`bd-072`);
  - `fmine-core` and `fmine-time`.
- **Root.** The workspace is the checkout xtask was built from (`CARGO_MANIFEST_DIR`'s grandparent), not the current directory.

## 3. Outputs
- **Lines and exit codes.** `<check>: PASS` or `<check> FAIL: <path:line …>` lines, and the JSON log lines named under Public API. The exit code is 0 on a pass and 2 on any failure; a usage error is also 2. `sbom` prints its CycloneDX document on stdout and nothing else there; its failures go to stderr.
- **Files written** (every other command writes nothing):
  - `gen-refusals`: `crates/fmine-evidence/src/refusal_catalog.rs`;
  - `capture-fixture`: a fixture and its capture record;
  - `forecast-rules-hash` and `forecast-record-hash`: `rules.sha256` and `record.sha256`;
  - `contracts --write-budget`: the three registry lines of each contract's section 1;
  - `salted-review build-packet`: the sanitized reviewer packet directory (`review-packet.toml` + `items/*.txt`) and the isolated sealed `fmine.review-key.v1` TOML file outside that directory;
  - `junior-campaign --export-docs <dir>`: blind synthetic `fmine.drill-release-check.v1` TOML worksheets (`SYN-JUN-DOC-*.toml`), refusing protected directories and overwrites;
  - `render-report ... --out <report.md> [--meta-out <meta.json>]`: canonical LF-terminated UTF-8 Markdown and single-line metadata JSON, refusing protected directories and overwrites.
- **No Claims.** It emits none.

## 4. Invariants
- **A writer writes all or nothing**, and a second run changes nothing:
  - `gen-refusals` writes only when the text changes: `test_stale_or_hand_edited_catalogue_fails`.
  - `capture-fixture` writes nothing on any refusal: `test_capture_refusals_write_nothing`.
  - `contracts --write-budget` checks every contract before writing one: `test_write_budget_is_idempotent`.
  - A forecast digest is replaced only while no proof stands beside it: `test_digest_frozen_only_once_stamped`.
- **A failed program is an error, never a pass.** An external program that does not run (`cargo tree`, `git`, `openssl`) fails its check, with one exception: inside `check-all`, a root that is not a git work tree's top level makes `check-amend` warn instead.
- **Each check has a seeded negative test**, beside the workspace pass `test_workspace_check_all_gate_layers_00_passes`. Seeded negatives:
  - `check_layers`: `test_seeded_upward_layer_edge_fails`;
  - `check_caps`: `test_seeded_open_child_region_fails`, `test_seeded_detached_worker_or_timer_fails_outside_the_runtime`, `test_seeded_host_capability_fails_outside_its_owner`, `test_test_module_paths_follow_cfg_test_declarations`;
  - `check_deps`: `test_seeded_tokio_fails_check_deps_in_every_declaration_form`;
  - `check_claims`: `test_seeded_bare_f64_quantity_fails`, `test_l6_any_bare_f64_parameter_fails_on_one_line_or_several`, `test_l6_allow_rows_excuse_their_sites_and_refuse_stale_or_empty_ones`;
  - `check_det`: `test_seeded_std_transcendental_in_bitwise_portable_fails`;
  - `check_scope`: `test_seeded_smuggled_module_fails_check_scope`;
  - `check_oracle`: `test_seeded_oracle_outside_the_workspace_fails_the_closure_but_not_check_deps`;
  - `check_sources_registry`: `test_registry_check_on_workspace_and_on_a_broken_copy`;
  - `loc::check_amend`: `test_synthetic_overrun_blocks_a_merge`;
  - `beads`: `test_golden_negative_control`;
  - `sbom`: `undescribable_closures_are_refused`.
  `check_calendars` has none here.

## 5. Refusals
Exit 2, naming each finding. The findings are:
- an upward layer edge (L-1);
- a banned dependency (L-5);
- `open_child_region` outside `fmine-runtime`, or a banned capability (L-3);
- a lift provenance mismatch (L-7);
- an undeclared module family (§28.4);
- a parameter typed bare `f64` in a K/E `pub fn` that no `registries/l6_allow.toml` row names, or a row that names no such parameter (L-6);
- a K/E file without a determinism class, or a std transcendental in a BitwisePortable module (PO-NUM-2);
- a change adding LOC to a crate over its ceiling, or over planned without an approved amendment (§28.4);
- an oracle crate in a production closure, or a fixture without its capture record (GATE-ORACLE-01);
- a `franken-stack.lock` id set that differs from plan Appendix F.1 (BD-326.S1);
- the refusal, lift, bead and contract rules under Public API.

Except for `check-overlay-patch`, `pilot-design`, `salted-review`, `junior-campaign`, `reserves-check`, and `render-report` (which surface registered `FMINE-REF-101`, `FMINE-REF-105`, `FMINE-REF-107`, `FMINE-REF-109`, `FMINE-REF-201`, `FMINE-REF-202`, `FMINE-REF-208`, `FMINE-REF-301`, `FMINE-REF-302`, `FMINE-REF-303`, `FMINE-REF-304`, `FMINE-REF-505`, `FMINE-REF-506`, and `FMINE-REF-507` refusals as human text on stderr or single-line JSON on stdout under `--json`/`--format json`), no `FMINE-REF-nnn` code is emitted: `check-refusals` checks those codes, it does not raise them.

## 6. Determinism class
Undeclared: `xtask check-det` requires a header only in the K and E layers. A check's result depends on the tree and, for `check-amend`, `check-lift-drift`, `check-lifts --upstream` and `forecast-rules-order`, on git history. Source files (`collect_rs_files`) and source registries are visited in sorted path order. `capture-fixture` records today's UTC date and the host's `<arch>-<os>`. `sbom` writes no timestamp or serial number, sorts its components and edges, and writes paths relative to the root, so its bytes depend only on the closure, `Cargo.lock`, `rust-toolchain.toml` and the binary (`rendering_is_cyclonedx_and_independent_of_lock_order`).

## 7. Evidence class of outputs
Not applicable: no Claims are emitted.

## 8. Validity domain
- The static checks read text, not a Rust syntax tree:
  - `check-det` matches `.name(` and `f64::name(` outside comments and test code.
  - `check_scope` matches the `mod` lines of `src/lib.rs`.
  - `check_claims` (L-6, `bd-bsb8`) reads each `pub fn` parameter list, `pub fn` return type, and `pub struct` / `pub enum` public field in the production code of the K and E crates except `fmine-numerics`. Test code, line/block comments, and string/char literal bodies are stripped. Any bare `f64` parameter fails unless listed in `registries/l6_allow.toml`; any crate exceeding its baseline ceiling of bare `f64` return types or `pub struct`/`pub enum` fields (outside `Claim<...>`) in `registries/l6_struct_debt.toml` fails.
  - An allow row matches by crate, file, function name and parameter, not by `impl` type, so two `pub fn new` in one file share their rows.
- `check-amend` needs the root to be a git work tree's top level. Without one it is a warning in `check-all`, and an error with `--base`.
- `check-lifts --upstream` and `check-lift-drift` need a frankensim checkout. CI runs only the drift check, each quarter (`.github/workflows/lift-drift.yml`). `test_upstream_known_answers_when_a_checkout_is_given` passes without running when `FRANKENSIM_PATH` is unset.
- `sbom` describes the closure over all targets (`--target all`), so a crate used only on another platform is listed too. A path package has no purl, since `pkg:cargo/<name>` would name a crates.io crate. A licence is the manifest's declared `license` field: the workspace declares MIT, but `LICENSE` reads "MIT License (with OpenAI/Anthropic Rider)" (E681), so the bill's MIT is the declaration, not necessarily the full terms, until the owner decides (RISK-17). The output is checked by its tests and parses as JSON; it has not been validated against the official CycloneDX schema.
- `forecast-record-verify` and `forecast-record-score` need OpenSSL 1.1 or 3.x as `openssl` on PATH, with Unix `/dev/stdin`. Before f44d600, OpenSSL 1.1 could not build the chain from the committed DigiCert rules proof to its pinned root and refused it (macos-15 CI, run 41322629628). Since f44d600, the shared verifier passes the receipt's embedded certificates to OpenSSL only as an untrusted chain, and its commit message reports OpenSSL 1.1.1w and 3.0.13 passing. LibreSSL 3.3.6 (`/usr/bin/openssl` on macOS) has no `ts -verify -attime`. An unsupported `openssl` fails closed, which says nothing about the proof.
- `forecast-baseline` needs the registered workbooks under `corpus_of_input_docs/`, so it never runs in CI (RISK-31). Its test is `#[ignore]` for that reason. So are 33 tests in `tests/`, which need registered workbooks, PDFs or the local transcription registry. The gold and copper record-score integration tests are ignored because they need OpenSSL 3.x and a host clock between 2026-10-03 and 2026-12-31.

## 9. Oracles
- The plan text: §8.4 for `check-refusals` (`test_committed_registry_catalogue_and_plan_agree`) and Appendix F.1 for `check-stack-lock` (`test_lock_ids_match_appendix_f1`).
- The frankensim checkout, whose blobs `check-lifts --upstream` and `check-lift-drift` hash through `git show` (`test_rule_e_upstream_digest_and_overlap`, `test_rule_g_drift_against_a_seeded_upstream`).
- `openssl ts -verify` against the checked-in DigiCert or FreeTSA root, whose sha256 is pinned in `TSA_ROOTS` (`tsa_chain.pem` adds only untrusted intermediates), for a forecast record's time. The parser's tests are in `fmine-io` (`timestamp_accuracy_rounds_outward_without_floating_point`, `timestamp_text_refuses_ambiguous_malformed_and_overflowing_fields`).
- The other checks have no external oracle: their tests are seeded violations.

## 10. Known gaps
- **L-6 debt (bd-u56b).** All `debt` rows in `registries/l6_allow.toml` have been retired: `fmine-calib`'s `SpatialFrontPitMonitor::new` takes `Qty<Length>`, `fmine-decide`'s `from_linear_sensitivity` and `build` retired their debt rows, and `fmine-metrics`'s `compute_geo`, `ReserveReplacementBridge::compute` and `solve_cutoff_grade` now take typed `ExactQty` wrappers (`GoldKoz`, `CopperMlb`, `ReserveMoz`, `UnitCostPerTonne`, `NetMetalPrice`, `CutoffGrade`). Only `generic` rows remain in `registries/l6_allow.toml`. Bare `f64` return types are not checked.
- **Gaps in check-all and CI:**
  - `check-all` does not run `contracts`, which waits for bd-2a73.2 to rewrite every contract, nor `check-beads`. CI runs `check-all`, `check-amend --base`, `loc` and the quarterly drift check, so neither of the two runs there.
  - `check_scope` still holds the older rule of sections 1 to 10, which a twelve-section contract also meets.
- **No calendars negative test.** `check_calendars` has no seeded negative test in xtask.
- **BD-015 (bd-015) stays open.** It waits behind its blockers, bd-012 (an owner decision) first.

## 11. Public API
- `check_loc_budget(root: &Path) -> Result<LocReport, Vec<String>>` (BD-003, BD-012; commands `loc` and `check-budget`).
- `loc::{check_amend, evaluate, measure, read_amendments, budget_rows}`. These implement BD-012 (§28.4) through the command `check-amend [--base <rev>]`. Per `docs/delivery/DECISION-2026-12-08-loc-budget-telemetry.md` (owner standing waiver in `BUDGET-AMEND-017` plus 2026-12-08 Rule 0 authorization), `check-all` prints `loc::check_amend` as non-blocking telemetry instead of failing the gate, while standalone `xtask check-amend` retains strict overrun errors (`test_synthetic_overrun_blocks_a_merge`).
- `check_auxiliary_licenses(root: &Path) -> Result<(), Vec<String>>` (`RISK-17`, `NB-16`): ensures root `Cargo.toml`, `fuzz/Cargo.toml`, `web/wasm/Cargo.toml`, and `tools/fa-conformance/Cargo.toml` all declare `LicenseRef-MIT-OpenAI-Anthropic-Rider` (`test_check_auxiliary_licenses_rejects_plain_mit`).
- `check_loc_budget` also asserts `program_planned_loc == sum(planned_loc)` and `program_ceiling_loc == sum(ceiling_loc)` (`NB-15`, `test_check_loc_budget_rejects_mismatched_or_missing_header`).
  - **Measuring a change.** A change is the diff from the merge-base of the base and `HEAD` to the working tree, untracked files included. It covers the `.rs` files git lists, and counts non-blank lines as `check_loc_budget` does.
  - **Over planned.** A change that adds LOC to a crate over its planned budget fails, unless the crate has an approved `docs/delivery/BUDGET-AMEND-nnn….md` record:
    - the record reads `Approval: approved by <who>, YYYY-MM-DD`;
    - its `New planned` is at least the crate's actual LOC.
    A change with net LOC ≤ 0 needs no record (§28.4.4).
  - **Over the ceiling.** A change that adds LOC to a crate over its ceiling fails, record or not. Net LOC ≤ 0 passes with a warning (§28.4.4). With no change measured, a crate over its ceiling fails.
  - **Budget rows.** A crate's row in `registries/loc_budget.toml` that differs from the base's fails, unless an approved record for that crate has `New planned` equal to the new number. So a change cannot move budget between crates.
  - **Warnings.** These are warnings, not failures:
    - a crate over planned that nothing adds to;
    - a crate at 80% of planned. §28.4.2 puts this warning in `fmine doctor`, and `check-all` prints it until that verb reads the budget;
    - an approval added by the change under test, which names the record: the check cannot tell who wrote it.
  - **Failures on records.** A malformed record name, a missing field, a repeated id, or a record for a crate the budget does not list, fails.
  - **Git root and renames.** A root that is not a git work tree's top level is a warning in `check-all`; with `--base`, which CI passes over the pushed range, it fails. A crate directory renamed in the change counts as wholly added.
  - The form is `docs/templates/BUDGET-AMEND.md`. `check_loc_budget` reports `over_ceiling` and no longer fails on it.
- `check_layers(root: &Path) -> Result<(), Vec<String>>` (L-1, BD-004): dependencies point only down the layers.
- `check_deps(root: &Path) -> Result<(), Vec<String>>` (BD-005): no member names a `deny.toml` crate in any dependency table.
  - The tables are normal, build and dev, each also under `target.<spec>`. A crate counts whether named inline or dotted, by key or through `package = "..."`, quoted either way.
  - The banned crates are the `[bans] deny` rows, one per line. A row with `wrappers` still bans its crate here, and `skip` rows ban nothing.
  - A `deny.toml` with no readable rows, or one unreadable deny row, fails.
  - Transitive closures are B(i), and `cargo deny` in CI (BD-326).
- `check_caps(root: &Path) -> Result<(), Vec<String>>` (L-3, BD-006): bans `open_child_region` outside `fmine-runtime`, and bans `std::fs`, `std::net`, `std::process` and `SystemTime::now` in S0, K and E production files. It also bans `thread::spawn`, `thread::Builder`, `thread::sleep`, `Instant::now` and `SystemTime::now` in production code outside `fmine-runtime` and `fmine-lab`. In every crate (BD-073, THREAT-MODEL-M0 T4), it bans IP sockets (`std::net`, `TcpStream`, `TcpListener`, `UdpSocket`, `ToSocketAddrs`) and environment reads (`env::var`, `env::var_os`, `env::vars`, `env::vars_os`, `env::home_dir`). It bans Unix-domain sockets outside `fmine-service`, subprocesses (`process::Command`, `process::Child`, `process::Stdio`, `Command::new`) outside `fmine-runtime` and `fmine-io`'s `src/forecast/timestamp.rs`, and `env::temp_dir` outside that file. A path counts only with no identifier character on either side, or as the last segment in a `use` group. A file that a top-level `#[cfg(test)] mod name;` brings in, with everything under `name/`, is test code and is not checked.
- `int_as::{check_int_as_001a, evaluate, parse_tree_line}` (BD-325; command `check-int-as-001a [--json]`, and `check-all` prints its line). Each production closure must have:
  - one package id for each crate in `SINGLE_ID`;
  - none of `BANNED_RUNTIMES`, with a finding naming the path that brought one in;
  - asupersync, when present, through `[patch.crates-io]` at `franken-stack.lock`'s rev.
  It prints `NOT_APPLICABLE` while asupersync is absent, and the two other checks still fail. A `cargo tree` that does not run is an error, never a pass. Criteria 1 to 8 belong to INT-AS-001b.
- `lifts::{check_lifts, check_upstream}` (bd-5vex; command `check-lifts`, run by `check-all`, and `check-lifts --upstream <path>`, local only) check `registries/lifts.toml` schema 2. `check_lifts` fails on:
  - (a) a missing target;
  - (b) a header without all four §27.1 fields, or one disagreeing with its row;
  - (c) a `guard_test` not in the target's test module;
  - (d) a malformed `commit` or `sha256_at_lift`, or a licence other than `UPSTREAM_LICENCE`;
  - (f) a provenance line with no `[[lift]]` row, or an `[[analogue]]` not opening with `ORIGINAL_HEADER`.
  `check_upstream` (e) recomputes each sha256 through `git show`, and flags a target under `MIN_OVERLAP_PERCENT`. CI has no frankensim checkout, so it never runs there.
- `lifts::{check_drift, parse_drift}` (bd-d2l5, GATE-FSIM-DRIFT; command `check-lift-drift --upstream <path> [--head <rev>]`). `.github/workflows/lift-drift.yml` runs it each quarter against frankensim main.
  - It compares each `[[lift]]` source's blob at its pinned commit with the same path at `<rev>` (default HEAD), from committed objects only.
  - It prints one JSON line per lift: `unchanged`, `changed` (lines added and deleted, the hunk ranges, the commits that touched it) or `missing`.
  - It fails on a changed or missing source without a `registries/lift_drift.toml` decision whose `upstream` commit holds the same blob. A decision is `relift`, with its bead, or `no-op`, with a reason.
  - It also fails on a decision naming no `[[lift]]` row.
- `check_stack_lock(root: &Path) -> Result<StackLockReport, Vec<String>>` and the pure `compare_lock_to_f1(lock, plan)` (BD-326.S1; command `check-stack-lock`, and `check-all` prints its line `{"check":"stack-lock","lock_ids","f1_ids",…}`).
  - The `id` set of `franken-stack.lock` must equal the `| FD-… |` rows from plan heading `### F.1 ` to the next heading. F.2's `-01` upstream asks are outside it.
  - It fails on a missing or extra id, a lock id not ending `-00`, a malformed or repeated id, or an empty set.
- `check_scope(root: &Path) -> Result<(), Vec<String>>` (BD-002, BD-008): every crate has a `CONTRACT.md` with sections 1 to 10. Every module `src/lib.rs` declares, at any visibility and outside `#[cfg(test)]`, is listed in its Allowed Module Families.
- `contracts::{check_contract_text, findings, rewrite_budget_lines, check_contracts, write_budget}` (BD-327.S1). The commands are `contracts` and `contracts --write-budget`.
  - `contracts` prints `{"crate","headings_ok","budget_ok","layer_ok","subsystem_ok","unregistered_codes"}` per contract, then `{"contracts","errors","warnings"}`.
  - A contract fails when its level-2 headings are not exactly the twelve of `docs/templates/CONTRACT.md`, in order, or when a section is empty.
  - It fails when its section 1 `Layer`, `Subsystem` or `LOC budget` line differs from the crate's `registries/loc_budget.toml` row (`26,000 planned / 30,000 ceiling`), or names a subsystem outside §0.5's eighteen.
  - `xtask` has no row, so its LOC budget line reads `not budgeted (dev-only tool; no row in registries/loc_budget.toml)`.
  - A `FMINE-REF-nnn` with no row in `registries/refusals.toml` is a warning until BD-328 closes.
  - `--write-budget` rewrites those three lines from the registry and no other byte, and a second run changes nothing. A contract without exactly one of each line in section 1 is refused, with nothing written.
- `beads::{check_beads, evaluate}` (BD-324; command `check-beads`, which prints `{"check":"check-beads","rows","closed","distinct"}`) runs over `.beads/issues.jsonl`. A closed bead fails when:
  - its normalised reason is shared with another closed bead (R-SHARED);
  - it holds no `test:`, `record:`, `ci:`, `decision:` or `commit:` reference (R-TYPED);
  - it cites one that does not resolve (R-RESOLVE);
  - it cites a `GATE-…` token with no `docs/delivery/<token>*.md` record holding a `Verdict: PASS` line (R-GATE);
  - it is closed over a `blocks` dependency that is not closed (R-BLOCKED).
  A `test:` reference's last `::` segment must be a `fn` anywhere under `crates/`. It is not looked up in the named crate, because tests have moved between crates since they were cited. A `record:` reference must be a file, and `ci:` and `commit:` are format-checked only. Ten closes within 60 s is a warning (R-WINDOW). The JSONL reader is hand-written (no serde), and a malformed line is an error naming its number.
- `check_claims(root: &Path) -> Result<(), Vec<String>>` (L-6, BD-009, bd-u56b, bd-bsb8): deny by default on `pub fn` bare `f64` parameters (`registries/l6_allow.toml`), plus a non-regressing per-crate baseline ratchet on bare `f64` return types and `pub struct`/`pub enum` fields (`registries/l6_struct_debt.toml`, excluding `Claim<...>`).
  - A row is `[[allow]]` with `crate`, `file` (relative to the crate), `fn`, `params` (comma-separated), `kind` and `reason`.
  - `kind` is `generic` (dimensionless, or a statistical function over values in the caller's own unit) or `debt` (a physical quantity or money passed bare).
  - A row fails when a field is missing, unknown or not a string, the kind is neither, the reason or `params` is empty, a parameter is listed twice in the file, or a parameter matches no site. A key or table outside `[[allow]]` fails too, and a missing file reads as empty.
  - `check_bare_quantity_signature(path, prod_code)` fails on the first bare `f64` parameter of one source, with no allow-list.
- `claims::{bare_f64_params, bare_f64_returns, bare_f64_fields, contains_bare_f64, parse_allow, evaluate, parse_debt, evaluate_debt, BareParam, BareReturn, BareField, AllowRow, DebtRow, DebtCounts, Site, ALLOW_PATH, DEBT_PATH, KINDS}`: the scanner, allow-list, and debt-ratchet reader/matcher behind `check_claims`.
- `check_det(root: &Path) -> Result<DetReport, Vec<String>>` (bd-hp2j.1; command `check-det`, and `check-all` prints its line `{"check":"check-det","files","headers_missing":0,"violations":0,"bitwise_files"}`).
  - Every production file of a K or E crate declares `//! Determinism: <class>`, with a §29.2 class (`DET_CLASSES`).
  - A `BitwisePortable` file calls none of `BANNED_TRANSCENDENTALS`, as `.name(` or `f64::name(`, outside comments and test code (`banned_transcendental_calls`).
  - Only `DET_EXEMPT` (`crates/fmine-core/src/det.rs`) is exempt, and an unreadable file is an error.
- `check_oracle(root: &Path) -> Result<oracle::Report, Vec<String>>` and `oracle::{check, closure_findings, check_capture_records, record_errors}` (GATE-ORACLE-01, BD-013, §33.2). The command is `check-oracle`; `check-all` runs `oracle::check` and prints `{"check":"gate-oracle-01","closure_packages","fixtures","oracles_in_closure":0}`.
  - **Closure.** It runs `check_deps`' direct check, then `cargo tree -e normal,build` over the workspace without `xtask` and the member oracle crates. Any `ORACLE_CRATES` package at any depth fails, naming the path. This catches an oracle reached through a crate outside the workspace, which the direct check cannot see. Dev-dependencies are not in the closure.
  - **Capture records.** Every file under `fixtures/` needs `<file>.capture.toml` beside it, with the nine §33.2 fields once each. Its `outputs_digest` must be the fixture's sha256, and a record with no fixture fails. The form is `docs/templates/CAPTURE-RECORD.md`.
- `oracle::{capture, parse_capture_args, inputs_digest, host_platform, utc_date_today, Capture}` (BD-136). The command is `capture-fixture <fixture> --oracle --version --captured-by --licence --input <path>... [--note] [--replace] -- <command>...`.
  - It runs the command from the root without a shell, writes its stdout as the fixture, and writes the record beside it.
  - The record holds:
    - `platform` as `<arch>-<os>`;
    - `date` as today in UTC;
    - `inputs_digest`, which is one input's sha256, or for several inputs the sha256 of their sorted `sha256:<hex> <path>` manifest;
    - the command as run.
  - The record must pass `record_errors` before either file is written.
  - It writes nothing when:
    - the command fails or prints nothing;
    - a value holds a quote, a backslash or a line break;
    - without `--replace`, the fixture or its record exists.
- `check_sources_registry(root: &Path) -> Result<Vec<String>, Vec<String>>` (`registry-check`): on success, one `{"stage":"registry",…}` JSON log line per `registries/sources/*.toml`.
- `check_calendars(root: &Path) -> Result<String, Vec<String>>` (BD-029). `check-all` runs it and prints `{"check":"calendars","sites","tzdata"}`. `fmine_registry::calendars::load_site_calendars` must join `registries/calendars.toml` with the zone snapshot `registries/zones.toml`.
- `check_books(root: &Path) -> Result<String, Vec<String>>` (`bd-l7mc.1`). `check-all` runs it and prints `{"registry":"books.toml","rows","fa","erp"}`. `fmine_registry::books::BooksRegistry::load_from_root` validates `franken_accounting/registries/books.toml`.
- `check_disclosure_calendar(root: &Path) -> Result<String, Vec<String>>` (`BD-348`, `bd-rxeb`). `registry-check` and `check-all` run it and print `{"check":"disclosure_calendar","rows","digest"}`. `fmine_authz::wall::DisclosureCalendar::load_from_workspace` validates `registries/disclosure_calendar.toml`.
- `check_posting_automaton(root: &Path) -> Result<String, Vec<String>>` (`BD-214`, `§26.9 A1`). `check-all` runs it and prints `{"check":"a1-posting","states","transitions","reachable","fa_reachable","erp_reachable","non_terminal","max_live_obligations","max_live_originals"}`. `fmine_fa_bridge::check_a1` validates `registries/automata/posting.toml`.
- `refusals::{check_refusals, gen_refusals}` (BD-328). The commands are `check-refusals` and `gen-refusals`; `check-all` runs the check and prints `{"check":"check-refusals","rows","active","proposed","reserved",…}`.
  - `gen_refusals` renders `registries/refusals.toml` (schema 2) into the `RefusalCode` enum and `CATALOG`, and writes the file only when its text changes.
  - `check_refusals` fails unless all of these hold:
    - (e) the committed catalogue equals the rendered text;
    - (a) every `active` code is in plan §8.4, and every §8.4 code is `active`;
    - (b) each exit code follows the §30.1 family rule or a listed exception (504→7, 506→5), and no exception is unused;
    - (c) every `FMINE-REF-nnn` token in `crates/**/*.rs` and `crates/*/CONTRACT.md` is a registry code, named `path:line`;
    - (d) no fix text says "clamp".
- `verbs::{check_verbs, gen_verbs}` (BD-113). The commands are `check-verbs` and `gen-verbs`; `check-all` runs `check-verbs` and prints `{"check":"check-verbs","rows","mutating","read_only"}`.
  - `gen-verbs` renders `registries/verbs.toml` (schema 1) into `crates/fmine-cli/src/verb_catalog.rs` (`VerbSpec`, `VERB_CATALOG`, `lookup_verb`), writing only when bytes change.
  - `check-verbs` validates schema, unique lowercase paths, plan §0.5 subsystems, boolean `mutates_authority`, and byte-for-byte parity with the committed catalogue.
- `check_all(root: &Path) -> Result<LocReport, Vec<String>>` (BD-015): every check above (including `check-beads`, BD-324, and `contracts`, BD-327) except `check-lifts --upstream`, `check-lift-drift` and the forecast commands.
- `forecast::{rules_hash, record_hash, record_verify}` (BD-334.S1). The commands are `forecast-rules-hash <rules.toml>`, `forecast-record-hash <dir>` and `forecast-record-verify <dir>`: the IO around the pure `fmine_calib::record`.
  - They write `rules.sha256` and `record.sha256`. A sibling `.tsr`, `.freetsa.tsr` or `.ots` freezes
    the digest slot against replacement or recreation. An exact re-hash preserves the existing file.
  - `record_verify` uses the signed `record.tsr`, or `record.freetsa.tsr` when `record.tsr` is absent,
    verified against the compiled SHA-256 pins for the checked-in DigiCert or FreeTSA root PEM (`TSA_ROOTS`).
    A supplied `tsa_chain.pem` contributes only untrusted intermediates. Certificate validity is evaluated at the token's signed time, and a separately authenticated rules proof must strictly precede the record proof including both accuracy bounds. The shared `fmine_io::forecast::timestamp` verifier checks one snapshot of the receipt and refuses changed root or intermediate fingerprints; xtask also matches the returned root fingerprint to its compiled pin. `forecast::proof_times_from_text` re-exports that crate's parser, which reads signed time and accuracy; duplicate or malformed fields and an overflowing interval refuse.
  - `rules_hash` refuses rules that do not parse or still carry an `OPEN` marker.
  - The record is validated against the dates its rules state, and its `forecasts.csv` against their universe and targets.
  - The manifest's advisory registry-hash binding includes registered documents as well as workbooks. This authenticates the frozen declarations and detects conflicting registered digests; it does not prove actual input use or replay a generator. Source adapters separately verify the bodies they consume.
- DESIGN (BD-334/BD-068): `forecast::record_score` (command `forecast-record-score <dir>`) shares that verifier and scores the already loaded frozen manifest/CSV/rules against registered original-release Mine Stats Claims. It writes nothing.
  - It verifies time proofs before opening outcome workbooks. Shared `fmine_calib::record::TargetMetric` semantics admit gold production in koz and copper production in kt as the signed exact difference between original FY and original nine-month totals on the explicit 100% basis; gold AISC per sold ounce and copper C1/AISC per sold pound use the original Q4 QTD rate directly. Cost observations require explicit ownership evidence and retain their printed rate without scaling. Later comparatives never fill missing originals. Published numeric observations, including zero and source-status flags, retain their declared measurement meaning and source evidence. A Q2 ownership-label reference is used only when its exact registered bytes occur in the frozen manifest.
  - DESIGN (bd-067.1): opt-in `quarter_qtd` rules score the quarter following their common persistence point,
    including Q4 to Q1 rollover. Only the original QTD sheet supplies production and cost observations;
    a same-period Q1 YTD sheet and later comparatives cannot substitute. Guidance must name that exact
    `YYYYQn`; production divides by its declared ownership share without subtracting cumulative actuals,
    and sold-metal cost rates remain unscaled. Quarterly verification and scoring require the complete
    signed proof interval to precede quarter completion. An unavailable quarterly point workbook refuses
    its persistence members while original outcome scores and independent quarterly guidance remain visible.
    Quarterly guidance locators are selected before reader agreement, retaining every reader at each selected
    locator. Annual rows elsewhere in the same filing cannot create a quarterly quantity clash or pending-reader
    veto; same-locator disagreements and globally invalid registry identities still refuse.
    The existing annual rules and frames are unchanged.
  - Every frozen site/target remains visible, with unresolved and not-forecast states. The deterministic JSON assessment includes exact losses, observed and full-cohort coverage/loss bounds, the declared iid reference interval and rho sensitivity, source Claims/digests/locators, proof bounds and an assessment digest. It creates no forecast or timestamp and claims no calibration.
  - `forecast::scoring::benchmarks` supplies the frozen issuer-guidance and persistence comparators to `fmine_calib::record::scoring::compare`. Guidance uses the latest agreed pre-cut document; same-day publication metadata needs exact manifest-bound bytes and an earlier declared retrieval, whose declared status is retained. No older guidance substitutes for an uncertain latest candidate. Original nine-month displayed production supplies the signed annual-guidance remainder; cost rates are never subtracted.
  - The fixed original Q3 point and consecutive-quarter persistence pool are separate registered benchmark information sets, with manifest membership disclosed. Missing/unreadable required history refuses the comparator rather than shortening its pool. Printed zero and signed points remain valid; only historical ratio pairs carry the frozen positive-number restriction. Source Claims retain stored and displayed values.
  - All three means and both differences use one identical complete member set, retaining every exclusion. Per-target arithmetic refusal retains that population and the other target; the final optional adapter boundary preserves unconditional forecast/outcome scores. `benchmark_assessment` serializes statuses, exact results, source/timing evidence and pool exclusions. Issuer guidance has no inferred nominal probability, and no same-information-set, skill or calibration claim is made.
  - Its `issuer_guidance_completion` and `run_rate_persistence_completion` objects report exact mean-loss-difference bounds over every frozen live member, pending outcomes included. They keep the full denominator and name pending outcomes or unavailable comparators. A missing comparator gives null bounds; a completion overflow refuses only that completion. The bounds allow every real unresolved outcome and carry no probability meaning. Their deterministic JSON enters the assessment digest.
- `forecast::persistence_baselines` (command `forecast-baseline`) computes each `run_rate_persistence` baseline of the FY2026 rules from the registered Mine Stats workbooks.
  - The workbooks are read through `fmine-public` under the registered vocabulary, and a workbook with a refused cell refuses.
  - Each baseline gives the pool's size, the pairs left out and the two ratio quantiles. Once the point quarter's workbook is registered, it also gives each live site's exact interval.
  - It needs the corpus, so it never runs in CI (RISK-31).
  - `forecast-baseline --as-of YYYY-MM-DD` adds `forecast::guidance::run`'s issuer-guidance baseline to that persistence output. It selects the latest registered two-reader annual guidance at the inclusive date cut; ties and pending newer readings stay unavailable. Production divides by its stated attributable share before subtracting the original Q3-release nine-month Claim; gold AISC and copper C1/AISC retain their sold-metal rate intervals unchanged. Guidance quantity keys, exact units and the issuer-reported sold-ounce or sold-pound cost-definition suffix must match the target; C1 and AISC are distinct. All frozen sites and targets remain visible, including excluded sites and missing originals. Negative remainders are retained. The report binds rules, exact intervals, source Claims, PDF locators/digests/readers and availability evidence. This baseline uses workbook retrieval as its conservative availability bound, including when per-workbook publication dates are registered; earlier cuts refuse. No forecast, time proof or calibration claim is created. Actual registered-file integration controls are `tests/forecast_guidance_baseline.rs`.
  - Copper controls in `tests/forecast_guidance_baseline.rs` and `forecast::scoring::tests` exercise both cost definitions, original cumulative production, signed remainders, missing originals, unit mismatches and missing ownership. `tests/forecast_record_score.rs::copper_candidate_is_frozen_and_scores_original_outcomes_with_both_baselines` builds a draft, freezes its exact CSV, verifies real local TSA receipts, checks guidance/persistence scores and rejects changed bytes. Its synthetic authority demonstrates the workflow, not independent historical issuance.
  - `scripts/forecast_record_e2e.sh` checks synthetic digest/mutation failures and verifies that a throwaway local TSA (CN=test_tsa) cannot authenticate a public record. The committed rules proof is independently checked under the pinned public authority in unit tests, including wrong-digest refusal. `scripts/verify_rules_timestamp.sh` checks the rules' proofs with openssl and ots alone.
- `sbom::{sbom, build, render, parse_lock}` (BD-073; command `sbom [--binary <path>]`). The bill is CycloneDX 1.5 JSON for `fmine-cli`'s normal and build closure, as `cargo tree --locked -e normal,build --target all` resolves it, so dev-dependencies and `xtask` stay out.
  - Each component has its name, version and licence expression. A path package has its relative path, a crates.io package its purl and the lock's SHA-256 checksum, and a git package a purl whose `vcs_url` holds the lock's full commit.
  - `dependencies` lists every component's direct edges. The metadata records the toolchain channel, `Cargo.lock`'s sha256 and the `cargo tree` command. With `--binary`, the root component also carries the binary's file name and sha256.
  - It refuses a package the lock lacks or holds more than once, a path outside the workspace, a registry other than crates.io, a crates.io package without a checksum, a git source without a commit, and a tree whose single root is not `fmine-cli`.
  - `the_workspace_bill_is_the_manifest_closure` checks the real bill against the closure read from the member manifests without cargo. `.github/workflows/blind-binary.yml` uploads the bill beside the blind binary.
- `forecast::rules_order` (BD-334.S2; command `forecast-rules-order`): the commit adding `forecasts/fy2026/rules.toml` is a strict ancestor of every commit touching `forecasts/fy2026/forecasts.csv`. It refuses a shallow clone, whose history cannot show the order.
- `kernels::{check_kernels, parse_kernels_toml, KernelRow, KernelCheckReport}` (`PO-NUM-3`, `bd-dm2z`; command `check-kernels`, run by `check-all`): validates `registries/kernels.toml`, verifies K/E `//! Determinism:` header agreement and referenced regression test existence, and refuses any unlisted `std::thread::` kernel in S0/K/E library code.
- `refclass::{check_refclass, RefClassCheckReport}` (`GATE-PLUMB-E4`, `bd-050`; command `check-refclass`, run by `check-all`): validates `registries/refclass.toml` via `fmine_claim::refclass::RefClassRegistry::parse` and verifies the baseline verified `REFCLASS-CAPEX-GREENFIELD` row.
- `overlay::{parse_overlay_manifest_toml, parse_approval_register_toml, parse_check_overlay_args, check_overlay_patch_files, CheckOverlayArgs, OverlayCheckOutcome, OverlayGateError}` (`bd-ou9p`; command `check-overlay-patch --manifest <overlay.toml> --approvals <approvals.toml> --patch <patch.diff> [--approval-id <id>] [--host-country <CC>] [--data-class <class>] [--instrument <id>]... [--json]`): strictly parses an overlay manifest and approval register (refusing unknown keys with `FMINE-REF-109`), enforces `registries/residency.toml` when `--host-country` is given (defaulting to `DataClass::Personal`, refusing illegal transfers with `FMINE-REF-303`), and runs `fmine_authz::overlay::prepare_public_handoff` to verify approval status (`FMINE-REF-304`), patch diff structure (`FMINE-REF-505`), and zero site-taint/secret leaks (`FMINE-REF-301`). Writes nothing.
- `pilot::{PilotSite, PilotFormat, PilotDesignArgs, PilotDesignOutput, parse_pilot_design_args, run_pilot_design, refusal_to_json_line}` (`bd-yo64.3`, `bd-yo64.4`; command `pilot-design --site lumwana|north-mara --code-rev <rev> --registered-ns <i64> --first-request-ns <i64> [--seed <u64>] [--replicates <usize>] [--top-n <usize>] [--power-bar <f64>] [--synthetic] [--format json|markdown]`): reads `registries/pilot_twins.toml`, loads registered public Mine Stats workbooks (or declared `--synthetic` benchmark inputs when explicitly requested; never substitutes synthetic data silently), builds and parity-verifies Lumwana recovery-led or North Mara grade-led misspecified twin families, enforces `INV-008` pre-registration (`registered_ns < first_request_ns`, refusing late plans with `FMINE-REF-202`), evaluates multi-twin power envelopes and §37.3 early-kill rules, and emits deterministic NDJSON (all `INV-002` flags `false`) or Markdown. Writes nothing.
- `review::{PACKET_SPEC_SCHEMA, REVIEW_KEY_SCHEMA, MAX_REVIEW_FILE_BYTES, SaltedReviewCommand, parse_salted_review_args, parse_packet_spec_toml, render_review_key_toml, parse_review_key_toml, run_salted_review}` (`bd-kftl.1`, `bd-kftl.2`; command `salted-review estimate|build-packet|verify-key ...`): computes exact Clopper–Pearson intervals via `fmine_gen::review::clopper_pearson` (`estimate`), builds reviewer-safe shuffled salted packets with OS entropy and isolated sealed `fmine.review-key.v1` TOML files (`build-packet`, refusing `--key-out` inside `--out-dir` or protected workspace directories `.beads`/`corpus_of_input_docs`/`.git` and `basis-switch` seeds with `FMINE-REF-301` per `RISK-32`, writing keys `0600` on Unix, and refusing overwrite of existing files or dangling symlinks with `FMINE-REF-507`), and verifies sealed keys (including any embedded `commitment_hex` header) against BLAKE3 commitments (`verify-key`, refusing tamper with `FMINE-REF-505`).
- `junior::{DEFAULT_JUNIOR_SEED, DEFAULT_REPLICATES_PER_CLASS, DEFAULT_HOLES_PER_RELEASE, JuniorCampaignArgs, JuniorCampaignOutput, parse_junior_campaign_args, run_junior_campaign}` (`BD-350.S5`, `bd-gqu3.4`; command `junior-campaign [--seed <u64>] [--replicates <u32>] [--holes <u32>] [--export-docs <dir>] [--json]`): executes a deterministic sealed-truth synthetic junior drill-release campaign via `fmine_gen::junior::JuniorScoringHarness` across all 6 selective-reporting classes, emits 90% Clopper–Pearson detection rates, clean false-alarm count, and `HoleSequenceGap` hypothesis scoring against sealed later full releases, and optionally exports blind `fmine.drill-release-check.v1` TOML worksheets for offline `fmine screen target --docs <dir>` verification (refusing protected directories with `FMINE-REF-301` and overwrites with `FMINE-REF-507`).
- `reserves::{ROLLFORWARD_SCHEMA, OWNERSHIP_SCHEMA, RENDER_SCHEMA, MAX_RESERVES_FILE_BYTES, ReservesCheckCommand, parse_reserves_check_args, parse_exact_ratio, run_reserves_check}` (`BD-222`/`BD-293`/`BD-294`, `bd-070`/`bd-063`; command `reserves-check rollforward|ownership|render --spec <file.toml> [--json]`): executes `fmine-reserves` in pure `ExactRatio` (`i128`) arithmetic with `reserve_disclosure_claim = false` hard-wired — exact `PO-HALL-2` statement roll-forward reconciliation (zero plugs, `FMINE-REF-101`), named reserve replacement ratios, order-independent `2^k` Shapley factor attribution, `BD-294` bitemporal ownership share conservation / conflict detection / `G-HALL-6` tenure flags (`decides_classification = false`), and `PO-HALL-1` disclosure table rendering enforcing `G-HALL-2..5`. Writes nothing.
- `report::{REPORT_SPEC_SCHEMA, MAX_REPORT_FILE_BYTES, RenderReportCommand, parse_render_report_args, parse_report_spec_toml, build_m0_report_spec, run_render_report}` (`BD-123`/`BD-124`/`bd-072`; command `render-report from-spec|public-m0|verify ...`): renders deterministic plain-Markdown reports (`FD-FMD-00` fallback) with anchors, certificates, checked `Claim` rows (`INV-007` clearance, `G-EXEC` numeric suppression), `NO_CLAIM_BANNER`, and all four `INV-002` flags `false`; bridges `fmine-public` `PublicAssuranceReport` into `fmine-report` for M0 public/synthetic reports (enforcing `refuse_if_salted` on public issuer runs); and verifies rendered Markdown files against recorded SHA-256 and BLAKE3 digests (`FMINE-REF-505` on single-byte tamper).

## 12. Proof obligations
- GATE-PLUMB-E4 (reference-class registry schema and completeness): `refclass::check_refclass`. Tests: `test_workspace_refclass_registry_passes_gate_plumb_e4`, `test_seeded_broken_refclass_registry_fails`.
- PO-NUM-3 (kernel determinism class and thread-count verification on certified paths, no unlisted threaded kernel): `kernels::check_kernels`. Tests:
  - `kernels::tests::test_workspace_kernels_registry_passes`;
  - `kernels::tests::test_unlisted_threaded_kernel_is_refused`;
  - `kernels::tests::test_order_sensitive_reduction_negative_control_detects_unsafe_parallel_sum`.
- PO-NUM-2 (no std transcendental in a BitwisePortable module): `check_det`. Tests:
  - `test_seeded_std_transcendental_in_bitwise_portable_fails`;
  - `test_seeded_method_call_ln_in_bitwise_portable_fails`;
  - `test_seeded_ufcs_f64_exp_in_bitwise_portable_fails`;
  - `test_workspace_check_det_passes_and_logs`.
- PO-UNIT-2 (no K or E public function exposes bare `f64` for a physical quantity) is enforced for parameters (`registries/l6_allow.toml`) and ratcheted for return types and `pub struct`/`pub enum` fields (`registries/l6_struct_debt.toml`, `bd-bsb8`) by `check_claims` in `check-all`; existing debt conversion (including `fmine-recon`) remains open under `bd-bsb8`. Tests:
  - `test_l6_any_bare_f64_parameter_fails_on_one_line_or_several`;
  - `test_l6_typed_private_and_commented_parameters_pass`;
  - `test_l6_allow_rows_excuse_their_sites_and_refuse_stale_or_empty_ones`;
  - `test_seeded_bare_f64_quantity_fails`;
  - `test_workspace_check_all_gate_layers_00_passes`.
- GATE-ORACLE-01 (no oracle crate in a production closure; every fixture has its capture record). Tests:
  - `test_seeded_oracle_outside_the_workspace_fails_the_closure_but_not_check_deps`;
  - `test_every_fixture_needs_a_record_with_its_digest`.
- §28.4 (a change cannot pass a crate's ceiling, or its planned budget without an approved amendment). Tests:
  - `test_synthetic_overrun_blocks_a_merge`;
  - `test_over_planned_change_needs_an_approved_amendment`;
  - `test_ceiling_blocks_only_changes_that_add_to_the_crate`;
  - `test_budget_moved_between_crates_in_a_change_refuses`.
