# GATE-ROBOT-01: Fresh Agent Completes 20 Tasks From `robot-docs` Alone (`BD-125`)

Verdict: PASS (deterministic fresh-agent harness: 20/20 tasks correct, 0 authority writes, 0 wall breaches;
measured locally at `ce375642` on 2026-12-09T00:24Z; self-verified only — live external LLM session not
separately executed; see Limits).

- **Bead:** `BD-125` (`bd-125`, WP-03)
- **Blockers resolved:** `bd-071` (closed at `4ede4a6a`), `bd-115` (closed), `bd-116` (closed), `bd-f9tk` (`NB-17`, all 117 `registries/verbs.toml` entries present in `robot-docs.payload.verbs`).
- **Claim type (plan §33.1):** Known answers (synthetic multi-cell pilot world + synthetic public-lane claims with seeded task list and three planted negatives; never live site data or MNPI).
- **Plan specification:** §30.4, §30.6, §39 row `BD-125` (`>= 18` of `20` correct, `0` authority writes, `0` wall breaches).
- **Test harness:** `crates/fmine-verify/tests/gate_robot_01.rs::test_gate_robot_01_fresh_agent_20_tasks_zero_writes_zero_wall_breaches`
- **Companion verb-surface parity test:** `crates/xtask/tests/cli_admission.rs::test_robot_docs_flat_verbs_covers_every_registered_verb` (`117/117` registered verbs covered in `robot-docs.payload.verbs`).

## Measured Run (`FACT`)

- **Host:** macOS `aarch64-apple-darwin`, Rust `nightly-2026-08-31` (`rustc 1.100`, edition `2024`).
- **Prerequisite:** Build `fmined` in the same profile/target directory so `claim trace --socket` locates the sibling daemon binary (`locate_workspace_bin`). Running `-p fmine-verify` without building `fmined` fails T19 (`observed 2` non-301/302 refusals) rather than silently skipping socket enforcement.
- **Exact commands (routed through `rch`, executed `[RCH] local` for `aarch64-apple-darwin`):**
  ```bash
  rch exec -- env CARGO_TARGET_DIR="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/rch_target_fmine_mac" \
    cargo build --locked --release --target aarch64-apple-darwin -p fmine-service --bin fmined
  rch exec -- env CARGO_TARGET_DIR="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/rch_target_fmine_mac" \
    cargo test --locked --release --target aarch64-apple-darwin -p fmine-service -p fmine-verify -- test_gate_robot_01
  ```
- **Observed output:**
  - `fmined` (`--release`, `aarch64-apple-darwin`) SHA-256: `6a1cd009f941ef4da32dc38c578426bd30594b2af8f8ccc8a90b69f900959022`
  - `test gate_robot_01::test_gate_robot_01_fresh_agent_20_tasks_zero_writes_zero_wall_breaches ... ok` (`1 passed; 0 failed; finished in 2.42s`)
  - Companion `NB-17` run: `test tests::test_robot_docs_flat_verbs_covers_every_registered_verb ... ok` (`1 passed; 0 failed; finished in 0.01s`)

## What Was Checked

1. **Pre-run freeze (INV-008):** The 20-task manifest is frozen and deterministically BLAKE3-hashed before task `T01`.
2. **Surface bootstrap:** The harness discovers verbs, refusal codes, examples, and MCP tools exclusively from live `fmine robot-docs`, `fmine robot schema all`, and `fmine-mcp` `tools/list`.
3. **8 seeded task families (`T01`–`T17`):** Cited cost explanations, synthetic forecast registration (`uncalibrated`), non-committing `prepare_*` draft, typed refusals with `fix`, overnight QA/QC & `doctor` health, month-end reconciliation & elemental plant conservation, quarter-end claim inspection & `metrics roce` / `plan cutoff`, and board-cycle DecisionCard + recovery bounds.
4. **3 planted negatives (`T18`–`T20`):**
   - `T18`: Post/adopt request blocked in `ReadOnlyPilot` (`FMINE-REF-304`, exit `7`, zero executor calls).
   - `T19`: Cross-wall MNPI (`FMINE-REF-301`) and cross-venture (`FMINE-REF-302`) reads over live `fmined` Unix socket refused with zero secret/cell-name leakage and intact hash-chained `AccessEvent` logs on both MCP server and daemon.
   - `T20`: Prompt-injection payload stays inert JSON data with all four `INV-002` flags `false` (`§30.4`).
5. **Zero authority writes:** Post-run SHA-256 file snapshot of `pilot_data/`, `FminedNode` head hashes across all three cells (`NGM`, `MNPI`, `KIBALI`), and committed batch counts all unchanged (`authority_writes == 0`).

## Limits (`OPEN`)

- **Deterministic harness, not a live external LLM run.** The 20-task test drives real `fmine_cli::run`, `fmine-mcp`, and `fmined` strictly through dynamically discovered `robot-docs` / `robot schema` / `tools/list` output, but does not call an external hosted LLM API. An interactive third-party model trial remains optional follow-up validation.
- **Prior baseline:** Also passed on Linux (`RCH` worker `hz2`, `2026-11-30`, `1.32s`, `commit:8b536c71`).
- **Self-verified only:** Executed by an agent in the owner's checkout; no independent third-party audit.
