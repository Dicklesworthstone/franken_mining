#!/usr/bin/env bash
# End-to-end verification script for BD-355 (`fmine compare`, comparability engine).
#
# Runs the real `fmine` binary on an isolated synthetic 4-issuer workspace with
# SHA-256-authenticated filings, two independent readers, explicit WGC/AISC
# definitions, comparative claims, definition-mismatch refusals, and unbridged
# restatement refusals, emitting structured NDJSON logs.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FMINE_BIN="${FMINE_BIN:-}"
if [[ -z "$FMINE_BIN" ]]; then
  if [[ -n "${CARGO_TARGET_DIR:-}" && -x "${CARGO_TARGET_DIR}/debug/fmine" ]]; then
    FMINE_BIN="${CARGO_TARGET_DIR}/debug/fmine"
  elif [[ -x "${ROOT}/target/debug/fmine" ]]; then
    FMINE_BIN="${ROOT}/target/debug/fmine"
  else
    echo "compare.sh: set FMINE_BIN=/path/to/fmine (or build fmine-cli first)" >&2
    exit 2
  fi
fi
if [[ ! -x "$FMINE_BIN" ]]; then
  echo "compare.sh: FMINE_BIN is not executable: $FMINE_BIN" >&2
  exit 2
fi

WORK="$(mktemp -d "${TMPDIR:-/tmp}/fmine_compare_e2e.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
LOG_FILE="${FMINE_COMPARE_LOG:-$WORK/compare_e2e.ndjson}"
: > "$LOG_FILE"

mkdir -p "$WORK/documents" "$WORK/registries/sources" "$WORK/registries/transcriptions"

BASE_BASIS="metric=aisc;scope=company;ownership=attributable;operations=all;metal=gold;denominator=sold;allocation=by_product;credits=separate_line;inventory=included;ga=included;sustaining_leases=included;minesite_exploration=included;reclamation=operating_only;stripping=included;accounting=as_reported;definition_page=2;definition_table=Synthetic reconciliation;definition_row=AISC definition;definition_col=2030"

write_issuer() {
  local issuer="$1"
  local token="$2"
  local basis="$3"
  local pdf="$WORK/documents/${issuer}.pdf"
  printf '%%PDF-1.7 Synthetic BD-355 peer fixture %s; invented data only\n' "$issuer" > "$pdf"
  local hash bytes
  hash="$(python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$pdf")"
  bytes="$(wc -c < "$pdf" | tr -d ' ')"

  cat > "$WORK/registries/sources/${issuer}.toml" <<EOF
schema = "fmine.sources.v1"
issuer = "${issuer}"
corpus_dir = "documents"
retrieved_utc = "2031-03-01T00:00:00Z"
url_prefix = "https://example.invalid/"

[[subject]]
name = "Synthetic ${issuer}"

[[document]]
file = "${issuer}.pdf"
kind = "mda"
url = "https://example.invalid/${issuer}.pdf"
url_basis = "W1 table"
published_at = "2031-02-01"
published_at_basis = "FACT: synthetic E2E release date"
pages = 2
bytes = ${bytes}
sha256 = "${hash}"
EOF

  cat > "$WORK/registries/transcriptions/${issuer}.toml" <<EOF
schema = "fmine.transcriptions.v1"
issuer = "${issuer}"

[[entry]]
doc = "${issuer}.pdf"
doc_sha256 = "${hash}"
page = 1
table = "Synthetic annual results"
row = "Gold AISC"
col = "2030"
token = "${token}"
quantity = "peer_actual"
unit = "USD/oz"
basis = "${basis}"
period = "2030FY"
reader = "reader_a"

[[entry]]
doc = "${issuer}.pdf"
doc_sha256 = "${hash}"
page = 1
table = "Synthetic annual results"
row = "Gold AISC"
col = "2030"
token = "${token}"
quantity = "peer_actual"
unit = "USD/oz"
basis = "${basis}"
period = "2030FY"
reader = "reader_b"
EOF
}

write_issuer "peer_a" "1600" "$BASE_BASIS"
write_issuer "peer_b" "1600" "$BASE_BASIS"
write_issuer "peer_c" "1601" "$BASE_BASIS"
write_issuer "peer_d" "1700" "$BASE_BASIS"

cat > "$WORK/peers.toml" <<'EOF'
schema = "fmine.peer-comparison.bindings.v1"

[[issuer]]
issuer = "peer_a"
document = "peer_a.pdf"
quantity = "peer_actual"

[[issuer]]
issuer = "peer_b"
document = "peer_b.pdf"
quantity = "peer_actual"

[[issuer]]
issuer = "peer_c"
document = "peer_c.pdf"
quantity = "peer_actual"

[[issuer]]
issuer = "peer_d"
document = "peer_d.pdf"
quantity = "peer_actual"
EOF

BASE_ARGS=(
  compare
  --metric aisc
  --issuers peer_a,peer_b,peer_c,peer_d
  --period 2030FY
  --as-of 2031-03-01
  --bindings peers.toml
  --format json
  --workspace "$WORK"
)

run_ok() {
  local out="$1"
  shift
  set +e
  "$FMINE_BIN" "$@" > "$out"
  local rc=$?
  set -e
  if [[ "$rc" -ne 0 ]]; then
    echo "compare.sh: fmine exited $rc for: $*" >&2
    cat "$out" >&2
    exit "$rc"
  fi
}

# 1. Baseline comparison: byte-identical reruns, exact competition rank bounds, true-rank containment.
OUT1="$WORK/base1.json"
OUT2="$WORK/base2.json"
run_ok "$OUT1" "${BASE_ARGS[@]}"
run_ok "$OUT2" "${BASE_ARGS[@]}"
cmp -s "$OUT1" "$OUT2"

python3 - "$OUT1" "$LOG_FILE" <<'PY'
import json, sys

env = json.load(open(sys.argv[1]))
log_path = sys.argv[2]

assert env["exit_code"] == 0, env
assert env["status"] == "ok", env
flags = env["flags"]
for flag in (
    "reserve_disclosure_claim",
    "execution_authorized",
    "geotechnical_signoff",
    "regulatory_compliance_claim",
):
    assert flags[flag] is False, f"INV-002 violated on {flag}"

payload = env["payload"]
assert payload["schema"] == "fmine.peer-comparison.v1"
assert "from public filings; no affiliation implied" in payload["no_claim"]

res = payload["result"]["value"]
assert res["metric"] == "aisc"
assert res["peer_count"] == 4
peers = {p["issuer"]: p for p in res["peers"]}
expected_asc = {
    "peer_a": (1, 2),
    "peer_b": (1, 2),
    "peer_c": (1, 3),
    "peer_d": (4, 4),
}
true_sample = {
    "peer_a": 1599.8,
    "peer_b": 1600.2,
    "peer_c": 1600.6,
    "peer_d": 1700.1,
}
with open(log_path, "a") as lf:
    for issuer in ("peer_a", "peer_b", "peer_c", "peer_d"):
        p = peers[issuer]
        asc = (p["ascending_rank"]["min"], p["ascending_rank"]["max"])
        assert asc == expected_asc[issuer], f"{issuer}: {asc} != {expected_asc[issuer]}"
        t_val = true_sample[issuer]
        true_rank = 1 + sum(1 for v in true_sample.values() if v < t_val)
        assert asc[0] <= true_rank <= asc[1], f"{issuer}: true_rank {true_rank} outside {asc}"
        lf.write(json.dumps({
            "kind": "peer_rank",
            "issuer": issuer,
            "metric": res["metric"],
            "period": res["period"],
            "definition": res["definition"],
            "bridges_applied": [],
            "interval": p["interval"],
            "ascending_rank": p["ascending_rank"],
            "descending_rank": p["descending_rank"],
            "true_rank_sample": true_rank,
            "true_rank_contained": True,
            "source_claim": p["source_claim"],
            "status": "ok",
        }, sort_keys=True) + "\n")
PY

# 2. Comparative claim verdicts (indeterminate, supported, unsupported, top-2 supported).
check_claim() {
  local claim_issuer="$1"
  local claim_expr="$2"
  local expected_verdict="$3"
  local out="$WORK/claim_${claim_issuer}_${claim_expr//:/_}.json"
  run_ok "$out" "${BASE_ARGS[@]}" --claim-issuer "$claim_issuer" --claim "$claim_expr"
  python3 - "$out" "$claim_issuer" "$claim_expr" "$expected_verdict" "$LOG_FILE" <<'PY'
import json, sys

env = json.load(open(sys.argv[1]))
claim_issuer, claim_expr, expected, log_path = sys.argv[2:6]
assert env["exit_code"] == 0, env
res = env["payload"]["result"]
comp = res["value"]["comparative_claim"]
assert comp["issuer"] == claim_issuer
assert comp["verdict"] == expected, f"{claim_issuer} {claim_expr}: got {comp['verdict']} != {expected}"
src_claims = [c["claim_id"] for c in env["payload"]["source_claims"]]
with open(log_path, "a") as lf:
    lf.write(json.dumps({
        "kind": "claim_check",
        "metric": res["value"]["metric"],
        "claim_issuer": claim_issuer,
        "claim": claim_expr,
        "source_claims": src_claims,
        "result_claim": res["claim_id"],
        "verdict": comp["verdict"],
        "exit_code": env["exit_code"],
    }, sort_keys=True) + "\n")
PY
}

check_claim "peer_c" "lowest" "indeterminate"
check_claim "peer_d" "highest" "supported"
check_claim "peer_d" "lowest" "unsupported"
check_claim "peer_a" "lowest:2" "supported"

# 3. Definition mismatch without a registered bridge must refuse and name the differing field.
MISMATCH_BASIS="${BASE_BASIS/allocation=by_product/allocation=co_product}"
write_issuer "peer_d" "1700" "$MISMATCH_BASIS"
OUT_MISMATCH="$WORK/mismatch.json"
set +e
"$FMINE_BIN" "${BASE_ARGS[@]}" --claim-issuer peer_d --claim highest > "$OUT_MISMATCH"
RC_MISMATCH=$?
set -e
if [[ "$RC_MISMATCH" -ne 3 ]]; then
  echo "compare.sh: expected exit 3 for definition mismatch, got $RC_MISMATCH" >&2
  cat "$OUT_MISMATCH" >&2
  exit 1
fi
python3 - "$OUT_MISMATCH" "$RC_MISMATCH" "$LOG_FILE" <<'PY'
import json, sys

env = json.load(open(sys.argv[1]))
rc = int(sys.argv[2])
log_path = sys.argv[3]
assert env["status"] == "refused", env
assert env["refusal"]["code"] == "FMINE-REF-105", env
assert "definition mismatch allocation" in env["refusal"]["what"], env
assert env["payload"]["comparison"] is None, env
with open(log_path, "a") as lf:
    lf.write(json.dumps({
        "kind": "refusal_check",
        "case": "definition_mismatch_no_bridge",
        "metric": env["payload"]["metric"],
        "refusal_code": env["refusal"]["code"],
        "refusal_what": env["refusal"]["what"],
        "exit_code": rc,
    }, sort_keys=True) + "\n")
PY

# 4. Unbridged restatement / transferred-bridge injection must refuse (never turn refusal into verdict).
write_issuer "peer_d" "1700" "${BASE_BASIS};bridge=transferred"
OUT_BRIDGE="$WORK/unbridged.json"
set +e
"$FMINE_BIN" "${BASE_ARGS[@]}" --claim-issuer peer_d --claim highest > "$OUT_BRIDGE"
RC_BRIDGE=$?
set -e
if [[ "$RC_BRIDGE" -ne 3 ]]; then
  echo "compare.sh: expected exit 3 for unbridged restatement tag, got $RC_BRIDGE" >&2
  cat "$OUT_BRIDGE" >&2
  exit 1
fi
python3 - "$OUT_BRIDGE" "$RC_BRIDGE" "$LOG_FILE" <<'PY'
import json, sys

env = json.load(open(sys.argv[1]))
rc = int(sys.argv[2])
log_path = sys.argv[3]
assert env["status"] == "refused", env
assert env["refusal"]["code"] == "FMINE-REF-104", env
assert env["payload"]["comparison"] is None, env
with open(log_path, "a") as lf:
    lf.write(json.dumps({
        "kind": "refusal_check",
        "case": "unbridged_transferred_bridge_injection",
        "metric": env["payload"]["metric"],
        "refusal_code": env["refusal"]["code"],
        "refusal_what": env["refusal"]["what"],
        "exit_code": rc,
    }, sort_keys=True) + "\n")
PY

LINES="$(wc -l < "$LOG_FILE" | tr -d ' ')"
printf '{"kind":"summary","script":"scripts/e2e/compare.sh","checks_passed":7,"ndjson_lines":%s,"status":"ok"}\n' "$LINES"
