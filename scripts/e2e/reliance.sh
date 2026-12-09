#!/usr/bin/env bash
# End-to-end verification script for BD-347 (bd-7o4e: Reliance status for issued outputs).
#
# Exercises the real `fmine` binary through the cross-platform reliance protocol:
#   1. init journal + issue synthetic report via `assure public --synthetic --output`
#   2. `reliance check` -> current (`artifact_bytes_verified: true`, `current_reuse_allowed: true`)
#   3. `reliance recall` by `--code-revision` and by `--claim` -> exact copy count
#   4. offline `reliance check` without trusted head / clock -> `unknown` (never `current`)
#   5. `reliance withdraw` -> `withdrawn`, `reliance reuse` refused (`FMINE-REF-202`), while
#      `artifact_bytes_verified: true` and historical `--as-of` check still verifies
#   6. `reliance supersede` (JSON -> Markdown replacement) -> `superseded`, then withdraw replacement -> `withdrawn`
#   7. unauthorised withdrawal with wrong release key -> refused (`FMINE-REF-304`, exit 7)
#   8. tamper with a hash-chained journal line -> refused (`FMINE-REF-502`, exit 6)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FMINE_BIN="${FMINE_BIN:-}"
if [[ -z "$FMINE_BIN" ]]; then
  if [[ -n "${CARGO_TARGET_DIR:-}" && -x "${CARGO_TARGET_DIR}/debug/fmine" ]]; then
    FMINE_BIN="${CARGO_TARGET_DIR}/debug/fmine"
  elif [[ -x "${ROOT}/target/debug/fmine" ]]; then
    FMINE_BIN="${ROOT}/target/debug/fmine"
  else
    echo "reliance.sh: set FMINE_BIN=/path/to/fmine (or build fmine-cli first)" >&2
    exit 2
  fi
fi
if [[ ! -x "$FMINE_BIN" ]]; then
  echo "reliance.sh: FMINE_BIN is not executable: $FMINE_BIN" >&2
  exit 2
fi

WORK="$(mktemp -d "${TMPDIR:-/tmp}/fmine_reliance_e2e.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

# Generate isolated 32-byte private release keys (0600).
python3 - "$WORK/owner.key" "$WORK/wrong.key" <<'PY'
import os, sys
for path, byte in [(sys.argv[1], 7), (sys.argv[2], 8)]:
    with open(path, "wb") as fh:
        fh.write(bytes([byte]) * 32)
    os.chmod(path, 0o600)
PY

CODE_REV="1111111111111111111111111111111111111111"

log_step() {
  local step="$1" issuance="$2" digest="$3" st="$4" head="$5" refusal="$6"
  printf '{"step":"%s","issuance_id":"%s","output_digest":"%s","status":"%s","head":"%s","refusal_code":"%s"}\n' \
    "$step" "$issuance" "$digest" "$st" "$head" "$refusal"
}

run_expect() {
  local want_rc="$1"
  shift
  local out rc
  set +e
  out="$("$FMINE_BIN" "$@" --workspace "$WORK")"
  rc=$?
  set -e
  if [[ "$rc" -ne "$want_rc" ]]; then
    echo "reliance.sh: expected exit $want_rc, got $rc for: $*" >&2
    echo "stdout: $out" >&2
    exit 1
  fi
  printf '%s' "$out"
}

json_field() {
  python3 - "$1" "$2" <<'PY'
import json, sys
doc = json.loads(sys.argv[1])
cur = doc
for part in sys.argv[2].split("."):
    if isinstance(cur, list):
        cur = cur[int(part)]
    else:
        cur = cur[part]
if isinstance(cur, bool):
    print("true" if cur else "false")
elif cur is None:
    print("null")
else:
    print(cur)
PY
}

# Step 0: initialize append-only hash-chained reliance journal.
init_out="$(run_expect 0 reliance init \
  --journal "$WORK/reliance.log" \
  --release-key "$WORK/owner.key")"
HEAD="$(json_field "$init_out" payload.journal_head)"

# Step 1: issue a report from `fmine assure public --synthetic --output`.
issue_out="$(run_expect 0 assure public --synthetic \
  --output "$WORK/sponsor.json" \
  --journal "$WORK/reliance.log" \
  --head "$HEAD" \
  --release-key "$WORK/owner.key" \
  --trust-host-clock \
  --recipient-role sponsor \
  --purpose review \
  --code-revision "$CODE_REV" \
  --format json)"
HEAD="$(json_field "$issue_out" payload.journal_head)"
DIGEST="$(json_field "$issue_out" payload.issuance.output_digest)"
ISSUANCE_ID="$(json_field "$issue_out" payload.issuance.issuance_id)"
FIRST_CLAIM="$(json_field "$issue_out" payload.issuance.output_claims.0)"
ISSUED_NS="$(json_field "$issue_out" payload.issuance.issued_at_ns)"
log_step "issue_synthetic" "$ISSUANCE_ID" "$DIGEST" "issued" "$HEAD" ""

# Step 2: consumer check -> current, artifact verified, reuse allowed, and reuse copy succeeds.
check_cur="$(run_expect 0 reliance check \
  --journal "$WORK/reliance.log" \
  --digest "$DIGEST" \
  --artifact "$WORK/sponsor.json" \
  --head "$HEAD" \
  --trust-host-clock)"
[[ "$(json_field "$check_cur" payload.reliance.status)" == "current" ]]
[[ "$(json_field "$check_cur" payload.reliance.current_reuse_allowed)" == "true" ]]
[[ "$(json_field "$check_cur" payload.artifact_bytes_verified)" == "true" ]]
run_expect 0 reliance reuse \
  --journal "$WORK/reliance.log" \
  --artifact "$WORK/sponsor.json" \
  --output "$WORK/current-copy.json" \
  --head "$HEAD" \
  --trust-host-clock >/dev/null
cmp -s "$WORK/sponsor.json" "$WORK/current-copy.json"
log_step "check_current" "$ISSUANCE_ID" "$DIGEST" "current" "$HEAD" ""

# Step 3: recall by code revision and by Claim id.
rec_rev="$(run_expect 0 reliance recall --journal "$WORK/reliance.log" --code-revision "$CODE_REV")"
[[ "$(json_field "$rec_rev" payload.known_copy_count)" == "1" ]]
rec_claim="$(run_expect 0 reliance recall --journal "$WORK/reliance.log" --claim "$FIRST_CLAIM")"
[[ "$(json_field "$rec_claim" payload.known_copy_count)" == "1" ]]
log_step "recall_revision_and_claim" "$ISSUANCE_ID" "$DIGEST" "recalled:1" "$HEAD" ""

# Step 4: offline consumer check without trusted pin/clock -> unknown (never current),
# and --require-current refuses cleanly.
check_offline="$(run_expect 0 reliance check \
  --journal "$WORK/reliance.log" \
  --digest "$DIGEST" \
  --artifact "$WORK/sponsor.json")"
[[ "$(json_field "$check_offline" payload.reliance.status)" == "unknown" ]]
[[ "$(json_field "$check_offline" payload.reliance.current_reuse_allowed)" == "false" ]]
offline_req="$(run_expect 3 reliance check \
  --journal "$WORK/reliance.log" \
  --digest "$DIGEST" \
  --artifact "$WORK/sponsor.json" \
  --require-current)"
OFFLINE_REF="$(json_field "$offline_req" refusal.code)"
log_step "check_stale_offline" "$ISSUANCE_ID" "$DIGEST" "unknown" "$HEAD" "$OFFLINE_REF"

# Step 5: withdraw output -> withdrawn, reuse refused FMINE-REF-202, historical --as-of verifies.
# Sleep 1 second so the integer-second UTC historical cut strictly separates issuance from withdrawal.
AS_OF_UTC="$(python3 - "$ISSUED_NS" <<'PY'
import datetime, sys
ns = int(sys.argv[1])
# Round up to the next whole second so issued_at_ns <= as_of < withdrawn_at_ns.
sec = (ns // 1_000_000_000) + 1
print(datetime.datetime.fromtimestamp(sec, tz=datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"))
PY
)"
sleep 2
wd_out="$(run_expect 0 reliance withdraw \
  --journal "$WORK/reliance.log" \
  --head "$HEAD" \
  --release-key "$WORK/owner.key" \
  --trust-host-clock \
  --digest "$DIGEST" \
  --claims "$FIRST_CLAIM" \
  --defect code-defect \
  --reason "synthetic defect for e2e")"
HEAD="$(json_field "$wd_out" payload.journal_head)"
check_wd="$(run_expect 0 reliance check \
  --journal "$WORK/reliance.log" \
  --digest "$DIGEST" \
  --artifact "$WORK/sponsor.json" \
  --head "$HEAD" \
  --trust-host-clock)"
[[ "$(json_field "$check_wd" payload.reliance.status)" == "withdrawn" ]]
[[ "$(json_field "$check_wd" payload.reliance.current_reuse_allowed)" == "false" ]]
[[ "$(json_field "$check_wd" payload.artifact_bytes_verified)" == "true" ]]
wd_reuse="$(run_expect 3 reliance reuse \
  --journal "$WORK/reliance.log" \
  --artifact "$WORK/sponsor.json" \
  --output "$WORK/forbidden-copy.json" \
  --head "$HEAD" \
  --trust-host-clock)"
[[ ! -e "$WORK/forbidden-copy.json" ]]
WD_REF="$(json_field "$wd_reuse" refusal.code)"
[[ "$WD_REF" == "FMINE-REF-202" ]]
hist_check="$(run_expect 0 reliance check \
  --journal "$WORK/reliance.log" \
  --digest "$DIGEST" \
  --artifact "$WORK/sponsor.json" \
  --head "$HEAD" \
  --trust-host-clock \
  --as-of "$AS_OF_UTC")"
[[ "$(json_field "$hist_check" payload.reliance.status)" == "current" ]]
[[ "$(json_field "$hist_check" payload.reliance.current_reuse_allowed)" == "false" ]]
[[ "$(json_field "$hist_check" payload.artifact_bytes_verified)" == "true" ]]
log_step "withdraw_output" "$ISSUANCE_ID" "$DIGEST" "withdrawn" "$HEAD" "$WD_REF"

# Step 6: supersede and withdraw replacement on a fresh journal with two distinct outputs.
WORK2="$WORK/supersede_pair"
mkdir -p "$WORK2"
cp "$WORK/owner.key" "$WORK2/owner.key"
chmod 600 "$WORK2/owner.key"
init2="$(run_expect 0 reliance init \
  --journal "$WORK2/reliance.log" \
  --release-key "$WORK2/owner.key")"
HEAD2="$(json_field "$init2" payload.journal_head)"
iss_a="$(run_expect 0 assure public --synthetic \
  --output "$WORK2/a.json" \
  --journal "$WORK2/reliance.log" \
  --head "$HEAD2" \
  --release-key "$WORK2/owner.key" \
  --trust-host-clock \
  --recipient-role sponsor \
  --purpose review \
  --code-revision "$CODE_REV" \
  --format json)"
HEAD2="$(json_field "$iss_a" payload.journal_head)"
DIG_A="$(json_field "$iss_a" payload.issuance.output_digest)"
run_expect 0 assure public --synthetic \
  --output "$WORK2/b.md" \
  --journal "$WORK2/reliance.log" \
  --head "$HEAD2" \
  --release-key "$WORK2/owner.key" \
  --trust-host-clock \
  --recipient-role reviewer-pool-1 \
  --purpose review \
  --code-revision "$CODE_REV" \
  --format markdown >/dev/null
rec2="$(run_expect 0 reliance recall --journal "$WORK2/reliance.log" --code-revision "$CODE_REV")"
HEAD2="$(json_field "$rec2" payload.journal_head)"
DIG_B="$(json_field "$rec2" payload.copies.1.output_digest)"
sup_out="$(run_expect 0 reliance supersede \
  --journal "$WORK2/reliance.log" \
  --head "$HEAD2" \
  --release-key "$WORK2/owner.key" \
  --trust-host-clock \
  --digest "$DIG_A" \
  --replacement "$DIG_B")"
HEAD2="$(json_field "$sup_out" payload.journal_head)"
chk_sup="$(run_expect 0 reliance check \
  --journal "$WORK2/reliance.log" \
  --digest "$DIG_A" \
  --artifact "$WORK2/a.json" \
  --head "$HEAD2" \
  --trust-host-clock)"
[[ "$(json_field "$chk_sup" payload.reliance.status)" == "superseded" ]]
[[ "$(json_field "$chk_sup" payload.reliance.replacement_digest)" == "$DIG_B" ]]
wd_b="$(run_expect 0 reliance withdraw \
  --journal "$WORK2/reliance.log" \
  --head "$HEAD2" \
  --release-key "$WORK2/owner.key" \
  --trust-host-clock \
  --digest "$DIG_B" \
  --all-claims \
  --defect scope-error \
  --reason "replacement also withdrawn")"
HEAD2="$(json_field "$wd_b" payload.journal_head)"
chk_b="$(run_expect 0 reliance check \
  --journal "$WORK2/reliance.log" \
  --digest "$DIG_B" \
  --artifact "$WORK2/b.md" \
  --head "$HEAD2" \
  --trust-host-clock)"
[[ "$(json_field "$chk_b" payload.reliance.status)" == "withdrawn" ]]
log_step "supersede_and_withdraw_replacement" "$DIG_A" "$DIG_B" "withdrawn" "$HEAD2" ""

# Step 7: unauthorised withdrawal attempt with wrong key -> FMINE-REF-304 (exit 7).
unauth="$(run_expect 7 reliance withdraw \
  --journal "$WORK/reliance.log" \
  --head "$HEAD" \
  --release-key "$WORK/wrong.key" \
  --trust-host-clock \
  --digest "$DIGEST" \
  --all-claims \
  --defect code-defect \
  --reason "unauthorized attempt")"
UNAUTH_REF="$(json_field "$unauth" refusal.code)"
[[ "$UNAUTH_REF" == "FMINE-REF-304" ]]
log_step "unauthorized_withdrawal_refused" "$ISSUANCE_ID" "$DIGEST" "refused" "$HEAD" "$UNAUTH_REF"

# Step 8: tamper with status-chain line -> FMINE-REF-502 integrity refusal (exit 6).
python3 - "$WORK/reliance.log" <<'PY'
import sys
p = sys.argv[1]
data = bytearray(open(p, "rb").read())
mid = len(data) // 2
data[mid] ^= 0x01
open(p, "wb").write(data)
PY
tamper="$(run_expect 6 reliance check \
  --journal "$WORK/reliance.log" \
  --digest "$DIGEST" \
  --artifact "$WORK/sponsor.json" \
  --head "$HEAD" \
  --trust-host-clock)"
TAMPER_REF="$(json_field "$tamper" refusal.code)"
[[ "$TAMPER_REF" == "FMINE-REF-502" ]]
log_step "tamper_chain_refused" "$ISSUANCE_ID" "$DIGEST" "integrity_refused" "$HEAD" "$TAMPER_REF"
