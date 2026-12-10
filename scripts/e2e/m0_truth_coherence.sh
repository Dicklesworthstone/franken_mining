#!/usr/bin/env bash
# Unified M0 full-surface truth-coherence E2E script (NB-19.5, bd-c36z.5).
# Exercises live compiled binaries (`fmine`, `fmine-tui`, `fmine-mcp`, `xtask`) and emits one
# deterministic JSONL line per check. Expects binaries either in BIN_DIR or on PATH.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BIN_DIR="${BIN_DIR:-${CARGO_TARGET_DIR:-$ROOT/target}/debug}"

FMINE="${FMINE_BIN:-$BIN_DIR/fmine}"
FMINE_TUI="${FMINE_TUI_BIN:-$BIN_DIR/fmine-tui}"
FMINE_MCP="${FMINE_MCP_BIN:-$BIN_DIR/fmine-mcp}"
XTASK="${XTASK_BIN:-$BIN_DIR/xtask}"

emit_jsonl() {
  local check="$1" mode="$2" rc="$3" expected="$4" payload="$5"
  local verdict="FAIL"
  if [[ "$rc" -eq "$expected" ]]; then verdict="PASS"; fi
  local digest
  if command -v sha256sum >/dev/null 2>&1; then
    digest="$(printf '%s' "$payload" | sha256sum | awk '{print $1}')"
  else
    digest="$(printf '%s' "$payload" | shasum -a 256 | awk '{print $1}')"
  fi
  printf '{"check":"%s","mode":"%s","exit_code":%d,"expected_exit":%d,"digest":"%s","verdict":"%s"}\n' \
    "$check" "$mode" "$rc" "$expected" "$digest" "$verdict"
  if [[ "$verdict" != "PASS" ]]; then
    echo "FAILED check=$check rc=$rc expected=$expected" >&2
    exit 1
  fi
}

# 1. fmine doctor --json
doc_out="$("$FMINE" --workspace "$ROOT" --json doctor)"
printf '%s' "$doc_out" | grep -q '"telemetry_only":true'
printf '%s' "$doc_out" | grep -q '"reserve_disclosure_claim":false'
printf '%s' "$doc_out" | grep -q '"execution_authorized":false'
if printf '%s' "$doc_out" | grep -q 'budget:'; then
  echo "ERROR: retired LOC budget finding emitted by doctor" >&2
  exit 1
fi
emit_jsonl "fmine_doctor" "positive" 0 0 "$doc_out"

# 2. fmine-tui --check-gate (must emit honest INT-FTUI-001-STD-FALLBACK, never bare INT-FTUI-001)
tui_out="$("$FMINE_TUI" --workspace "$ROOT" --check-gate)"
printf '%s' "$tui_out" | grep -q '"gate":"INT-FTUI-001-STD-FALLBACK"'
printf '%s' "$tui_out" | grep -q '"frankentui_linked":false'
printf '%s' "$tui_out" | grep -q '"passed":true'
if printf '%s' "$tui_out" | grep -q '"gate":"INT-FTUI-001"'; then
  echo "ERROR: fmine-tui claimed bare INT-FTUI-001 pass without frankentui" >&2
  exit 1
fi
emit_jsonl "fmine_tui_check_gate" "positive" 0 0 "$tui_out"

# 3. fmine-mcp stdio initialize + tools/list (must expose all 128 verbs)
mcp_out="$(printf '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}\n{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}\n' | "$FMINE_MCP" --workspace "$ROOT")"
tool_count="$(printf '%s' "$mcp_out" | python3 -c 'import json,sys; lines=[json.loads(l) for l in sys.stdin if l.strip()]; print(len(lines[1]["result"]["tools"]))')"
if [[ "$tool_count" -ne 128 ]]; then
  echo "ERROR: expected 128 MCP tools, got $tool_count" >&2
  exit 1
fi
emit_jsonl "fmine_mcp_tools_list" "positive" 0 0 "$mcp_out"

# 4. fmine assure public --synthetic
syn_out="$("$FMINE" --workspace "$ROOT" --json assure public --synthetic)"
printf '%s' "$syn_out" | grep -q '"reserve_disclosure_claim":false'
emit_jsonl "fmine_assure_synthetic" "positive" 0 0 "$syn_out"

# 5. xtask check-all (includes check-int-honesty, check-docs-drift, check-loc-includes ratchet)
xtask_out="$("$XTASK" check-all)"
printf '%s' "$xtask_out" | grep -q '"check":"check-int-honesty"'
printf '%s' "$xtask_out" | grep -q '"check":"check-docs-drift"'
printf '%s' "$xtask_out" | grep -q '"ratchet_ok":true'
emit_jsonl "xtask_check_all" "positive" 0 0 "$xtask_out"
