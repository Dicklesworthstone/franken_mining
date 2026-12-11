#!/usr/bin/env bash
# NB-20.4 (`bd-87xv.4`): 10^6 low-vocab scale, 500-batch compaction equivalence,
# 1,000-query cross-wall non-interference, and real OS subprocess SIGKILL ShardedDrillStore E2E.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

TARGET_DIR="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/rch_target_fmine"
LOG_FILE="$(mktemp "${TMPDIR:-/tmp}/fmine_projection_e2e.XXXXXX.log")"
trap 'rm -f "$LOG_FILE"' EXIT

if command -v rch >/dev/null 2>&1; then
  env RCH_TEST_SLOTS=1 rch exec -- env CARGO_TARGET_DIR="$TARGET_DIR" \
    cargo test --locked -j 1 -p fmine-verify --test projection_scale_e2e -- --nocapture | tee "$LOG_FILE"
else
  env CARGO_TARGET_DIR="$TARGET_DIR" \
    cargo test --locked -j 1 -p fmine-verify --test projection_scale_e2e -- --nocapture | tee "$LOG_FILE"
fi

for phase in scale_1m_low_vocab compaction_500_batches cross_wall_1000_queries sigkill_sharded_recovery; do
  if ! grep -q "\"phase\":\"${phase}\".*\"verdict\":\"PASS\"" "$LOG_FILE"; then
    echo "FAIL: missing PASS JSONL record for phase ${phase}" >&2
    exit 1
  fi
done

echo "PASS: all 4 NB-20.4 projection E2E phases verified (10^6 low-vocab, 500-batch compaction, 1000-query wall isolation, SIGKILL ShardedDrillStore)."
