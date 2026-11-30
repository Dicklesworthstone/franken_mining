# CONTRACT.md — `fmine-mcp`

## 1. Purpose
Adit Model Context Protocol (MCP) surface and registry parity gate (`BD-244`, `INT-FMCP-001`, `PO-ADIT-1`, `PO-ADIT-2`, plan §30.2–§30.4). Projects `registries/verbs.toml` into task-oriented MCP tool clusters of at most 7 tools (`MAX_CLUSTER_TOOLS = 7`), serves standard JSON-RPC 2.0 MCP over stdio (`fmine-mcp` binary), delegates read-only tool calls to the `fmine` robot CLI envelope (`FMT-ENV-1`) with live `INV-002` flag enforcement, converts `mutates_authority = true` verbs strictly into non-committing `prepare_*` drafts requiring a `HumanAuthorityToken` (`FMINE-REF-304` in `--read-only` pilot mode), enforces `Confidentiality` wall clearance (`INV-007`), and implements the `INT-FMCP-001` / `PO-ADIT-2` parity gate diffing MCP tool schemas, clusters, and refusal codes against `registries/verbs.toml` and `fmine_evidence::CATALOG`.

- **Crate:** `fmine-mcp`
- **Layer:** U
- **Subsystem:** Adit
- **LOC budget:** 10,000 planned / 12,000 ceiling
- **Allowed Module Families:** `["json", "catalog", "parity", "server"]`

## 2. Inputs
- `registries/verbs.toml` (schema version 1: `path`, `subsystem`, `mutates_authority`, `description`).
- Compiled refusal catalogue `fmine_evidence::CATALOG` (`registries/refusals.toml`).
- JSON-RPC 2.0 MCP requests over stdio (`initialize`, `notifications/initialized`, `ping`, `tools/list`, `tools/call`) bounded to `MAX_JSON_BYTES` (4 MiB) and `MAX_JSON_DEPTH` (64).
- Server session policy: [`ExposureMode`] (`FullPrepare` vs. `ReadOnlyPilot`), optional cluster filter, session [`Confidentiality`] clearance (`fmine-claim`), and workspace root path.
- Dependencies: `fmine-core`, `fmine-evidence`, `fmine-claim`, `fmine-authz`, `fmine-runtime` (`U -> S1/S0`, strictly downward per `L-1`; bounded subprocess execution confined to `fmine-runtime::process::run_program` per `BD-073` / `THREAT-MODEL-M0 T4`).

## 3. Outputs
- [`McpCatalog`] and [`McpCluster`] projections with canonical `MCPC` v1 BLAKE3 `catalog_digest`.
- [`ParityReport`] (`INT-FMCP-001`, `PO-ADIT-1`, `PO-ADIT-2`) with structured [`ParityViolation`]s and canonical `MCPP` v1 BLAKE3 `parity_digest`.
- JSON-RPC 2.0 MCP responses with Draft 2020-12 `inputSchema` / `outputSchema` (all four `INV-002` flags pinned `const: false`, refusal `code.enum` bound to `fmine_evidence::CATALOG`) and verified `FMT-ENV-1` or `fmine.mcp.prepare.v1` structured payloads.

## 4. Invariants
- `PO-ADIT-1` (`INV-002`): Every MCP tool `outputSchema` pins `reserve_disclosure_claim`, `execution_authorized`, `geotechnical_signoff`, and `regulatory_compliance_claim` to `const: false`, and live `tools/call` responses verify all four flags are `false` before returning bytes.
- `PO-ADIT-2` (`INT-FMCP-001`): Exact 1-to-1 bijection between `registries/verbs.toml` and the projected MCP tool catalogue; zero missing or ghost tools; refusal code enum equals `fmine_evidence::CATALOG`.
- §30.3 cluster legibility cap: Every MCP task cluster satisfies `1 <= tools.len() <= 7` (`MAX_CLUSTER_TOOLS = 7`), with deterministic overflow chunking for future registry growth.
- §30.3 / §30.4 read-mostly agent boundary: `mutates_authority = true` verbs map strictly to `prepare_fmine_*` tools with `requires_human_authority_token = true`, NEVER commit authority state directly, and are withheld completely in `ExposureMode::ReadOnlyPilot` (`FMINE-REF-304`).
- `INV-007`: Session confidentiality clearance is checked before tool execution (`FMINE-REF-301` / `FMINE-REF-302`), and `BD-348` (`bd-rxeb`) wall-crossing non-interference checks (`McpServer::check_wall_crossing` + optional `DisclosureCalendar` blackout gate) verify full-vs-purged digest equality while logging inclusion-minimal hidden influencer IDs exclusively inside the internal hash-chained `AccessLog`.
- `INV-010`: Bitwise-identical catalogue, schemas, parity reports, and JSON serializations (`BTreeMap` canonical key order).

## 5. Refusals
- `FMINE-REF-109` (exit 3): malformed `registries/verbs.toml`, unknown cluster/tool name, forbidden CLI override flag (`--workspace`, `--format`, `--output`, `--clearance-token`, `--now-ns`, `--fmined-bin`, NUL byte), unpinned `clearance_token_path` without `allowed_fmined_socket`, duplicate or mismatched `--socket` redirect, missing `idempotency_key` on `prepare_*`, or JSON size/depth/syntax error.
- `FMINE-REF-207` (exit 3): `INT-FMCP-001` parity gate failure, non-JSON/malformed `FMT-ENV-1` envelope from `fmine`, missing or `true` `INV-002` flag in a live response, or unregistered refusal code in a live response.
- `FMINE-REF-301` (exit 7): caller session lacks required MNPI wall clearance (`INV-007`).
- `FMINE-REF-302` (exit 7): caller session lacks required venture clearance (`INV-007`).
- `FMINE-REF-304` (exit 7): agent attempted to invoke a `mutates_authority = true` tool under `ReadOnlyPilot` or direct-commit mode without a human authority token.

## 6. Determinism class
- `src/lib.rs`, `src/json.rs`, `src/catalog.rs`, `src/parity.rs`, `src/server.rs`, `src/main.rs`: `BitwisePortable` for all parsing, clustering, schema generation, JSON canonicalization, parity verification, and protocol routing (subprocess CLI invocation in `SubprocessFmineExecutor` inherits the determinism of the invoked `fmine` verb).

## 7. Evidence class of outputs
- Tool metadata and parity certificates are `Derived` from `registries/verbs.toml` and `fmine_evidence::CATALOG`; `prepare_*` drafts carry `AgentUpload` / `REVIEW_REQUIRED` preparation semantics (`§30.4`) and never upgrade evidence (`INV-006`).

## 8. Validity domain
- Valid `registries/verbs.toml` (schema version 1) files and RFC 8259 JSON-RPC 2.0 MCP messages up to 4 MiB and nesting depth 64. Direct authority commits and `HumanAuthorityToken` minting are outside scope (`§30.4`, `FMINE-REF-304`).

## 9. Oracles
- Live workspace `registries/verbs.toml` (107+ verbs) and compiled `fmine_evidence::CATALOG` verified by `INT-FMCP-001` parity tests (`tests/bd_244_mcp_parity.rs`), including planted drift mutants (missing verb, ghost tool, oversized `> 7`-tool cluster, direct mutating tool without `prepare_` prefix, `INV-002` flag flipped `true`, missing refusal code) that MUST fail the parity gate.
- Live stdio JSON-RPC 2.0 end-to-end execution against the real `fmine` CLI (`robot schema`, `doctor`, and refusal parity).

## 10. Known gaps
- `fastmcp-rust =0.13.0` (`FD-FMCP-00`) currently pins `asupersync =0.5.0`, which conflicts with the workspace single-package-id `asupersync =0.6.2` invariant (`INT-AS-001`); `fmine-mcp` implements the standard MCP JSON-RPC 2.0 stdio transport directly over the `fmine` robot envelope (`FD-FMCP-00` fallback posture) until `fastmcp-rust` aligns on `asupersync =0.6.2`.
- Streaming progress notifications and `fmined` Unix-socket multiplexing (when `fmined` is active) remain future M5 slices.

## 11. Public API
- `json`: `MAX_JSON_BYTES`, `MAX_JSON_DEPTH`, `JsonValue`, `parse_json`, `to_canonical_json`, `escape_json_str`
- `catalog`: `MAX_CLUSTER_TOOLS`, `VerbRow`, `ToolKind`, `ExposureMode`, `McpToolAnnotations`, `McpToolSpec`, `McpCluster`, `McpCatalog`, `parse_verbs_registry`, `project_mcp_catalog`, `load_workspace_mcp_catalog`
- `parity`: `ParityViolation`, `ParityReport`, `verify_mcp_parity`, `verify_workspace_mcp_parity`
- `server`: `MCP_PROTOCOL_VERSION`, `MCP_NO_CLAIM`, `McpCallAuditRecord`, `ToolInvocationOutput`, `ToolExecutor`, `SubprocessFmineExecutor`, `McpServerConfig`, `McpServer`, `validate_fmt_env_1_json`, `validate_safe_cli_args`

## 12. Proof obligations
- `BD-244`, `INT-FMCP-001`, `PO-ADIT-1`, `PO-ADIT-2`: full 107-verb `registries/verbs.toml` parity gate passes with every cluster `1 <= len <= 7`, exact `fmine_evidence::CATALOG` refusal parity, all 4 `INV-002` flags pinned `const: false`; 6 planted drift mutants each fail parity; `ReadOnlyPilot` hides and refuses `prepare_*` tools (`FMINE-REF-304`); `FullPrepare` produces non-committing `fmine.mcp.prepare.v1` drafts requiring `idempotency_key` without invoking the mutating binary; wall clearance refuses unauthorized reads (`FMINE-REF-301`); live stdio JSON-RPC 2.0 tests verify `initialize`, `tools/list`, and `tools/call` against both a mock executor and the real `fmine` binary.
