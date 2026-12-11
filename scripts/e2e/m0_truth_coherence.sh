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

check_flags() {
  python3 -c '
import json, sys
flags = json.load(sys.stdin)["flags"]
for name in ("reserve_disclosure_claim", "execution_authorized", "geotechnical_signoff", "regulatory_compliance_claim"):
    if flags.get(name) is not False:
        sys.exit(f"Expected false INV-002 flag: {name}")
'
}

# 1. fmine doctor --json
doc_out="$("$FMINE" --workspace "$ROOT" --json doctor)"
printf '%s' "$doc_out" | check_flags
[[ "$doc_out" == *'"telemetry_only":true'* ]]
if [[ "$doc_out" == *'budget:'* ]]; then
  echo "ERROR: retired LOC budget finding emitted by doctor" >&2
  exit 1
fi
emit_jsonl "fmine_doctor" "positive" 0 0 "$doc_out"

# 2. fmine-tui --check-gate (must emit honest INT-FTUI-001-STD-FALLBACK, never bare INT-FTUI-001)
tui_out="$("$FMINE_TUI" --workspace "$ROOT" --check-gate)"
[[ "$tui_out" == *'"gate":"INT-FTUI-001-STD-FALLBACK"'* ]]
[[ "$tui_out" == *'"frankentui_linked":false'* ]]
[[ "$tui_out" == *'"passed":true'* ]]
if [[ "$tui_out" == *'"gate":"INT-FTUI-001"'* ]]; then
  echo "ERROR: fmine-tui claimed bare INT-FTUI-001 pass without frankentui" >&2
  exit 1
fi
emit_jsonl "fmine_tui_check_gate" "positive" 0 0 "$tui_out"

# 3. PO-ADIT-2 requires one tool per verb, including the prepare-only authority boundary.
mcp_out="$(printf '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}\n{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}\n' | "$FMINE_MCP" --workspace "$ROOT")"
printf '%s' "$mcp_out" | python3 -c '
import json, sys, tomllib
with open(sys.argv[1], "rb") as source:
    verbs = tomllib.load(source)["verb"]
expected = [("prepare_fmine_" if v["mutates_authority"] else "fmine_") +
            v["path"].replace(" ", "_").replace("-", "_") for v in verbs]
init, listing = [json.loads(line) for line in sys.stdin if line.strip()]
if init["id"] != 1 or "result" not in init or listing["id"] != 2:
    sys.exit("Invalid MCP handshake")
actual = [t["name"] for t in listing["result"]["tools"]]
if not expected or len(set(expected)) != len(expected) or sorted(actual) != sorted(expected):
    sys.exit(f"MCP parity failed: {len(actual)}/{len(expected)} tools, "
             f"missing={sorted(set(expected)-set(actual))}, extra={sorted(set(actual)-set(expected))}")
' "$ROOT/registries/verbs.toml"
emit_jsonl "fmine_mcp_tools_list" "positive" 0 0 "$mcp_out"

# 4. fmine assure public --synthetic
syn_out="$("$FMINE" --workspace "$ROOT" --json assure public --synthetic)"
printf '%s' "$syn_out" | check_flags
emit_jsonl "fmine_assure_synthetic" "positive" 0 0 "$syn_out"

# 5. xtask check-all (includes check-int-honesty, check-docs-drift, check-loc-includes ratchet)
xtask_out="$("$XTASK" check-all)"
[[ "$xtask_out" == *'"check":"check-int-honesty"'* ]]
[[ "$xtask_out" == *'"check":"check-docs-drift"'* ]]
[[ "$xtask_out" == *'"ratchet_ok":true'* ]]
emit_jsonl "xtask_check_all" "positive" 0 0 "$xtask_out"
