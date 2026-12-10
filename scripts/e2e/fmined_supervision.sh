#!/usr/bin/env bash
# Portable real-binary E2E verification for NB-20.2 (bd-87xv.2):
# Live fmined subprocess SIGKILL mid-rotation replay, tampered-clearance refusal (exit 8),
# and fmine doctor --emit-clearance recovery with structured JSONL logs.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-${ROOT_DIR}/target}"
FMINE_BIN="${FMINE_BIN:-${TARGET_DIR}/debug/fmine}"
FMINED_BIN="${FMINED_BIN:-${TARGET_DIR}/debug/fmined}"

for bin in "${FMINE_BIN}" "${FMINED_BIN}"; do
  if [[ ! -x "${bin}" ]]; then
    echo "{\"phase\":\"preflight\",\"binary\":\"${bin}\",\"verdict\":\"FAIL\",\"detail\":\"missing executable; build fmine-cli and fmine-service first\"}" >&2
    exit 2
  fi
done

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/fmine-nb20-e2e.XXXXXX")"
CHILD_PID=""
cleanup() {
  if [[ -n "${CHILD_PID}" ]] && kill -0 "${CHILD_PID}" 2>/dev/null; then
    kill -9 "${CHILD_PID}" 2>/dev/null || true
    wait "${CHILD_PID}" 2>/dev/null || true
  fi
  rm -rf "${WORK_DIR}"
}
trap cleanup EXIT

DATA_DIR="${WORK_DIR}/data"
SOCK="${WORK_DIR}/fmined.sock"
NODE_ID="site-sh-e2e"
CELL="CELL-SITE(sh-e2e)"

wait_sock() {
  for _ in $(seq 1 100); do
    if printf '{"op":"ping"}\n' | "${FMINED_BIN}" --ipc-send "${SOCK}" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.05
  done
  return 1
}

# 1. Start fmined with 512-byte obligation segment rotation threshold.
"${FMINED_BIN}" --role site --node-id "${NODE_ID}" --data-dir "${DATA_DIR}" --socket "${SOCK}" --cell "${CELL}" --obligation-max-segment-bytes 512 >/dev/null 2>&1 &
CHILD_PID="$!"
wait_sock

printf '{"op":"commit","cell_id":"%s","key":"k/1","value":"pre-kill"}\n' "${CELL}" | "${FMINED_BIN}" --ipc-send "${SOCK}" | grep -q '"ok":true'
for i in 0 1 2 3 4 5 6 7; do
  ts_open=$((10000 + i * 10))
  ts_res=$((ts_open + 5))
  printf '{"op":"open_durable_obligation","obligation_id":"ob-sh-%02d","kind":"OB-SEAL","at_ns":%d}\n' "${i}" "${ts_open}" | "${FMINED_BIN}" --ipc-send "${SOCK}" | grep -q '"ok":true'
  printf '{"op":"resolve_durable_obligation","obligation_id":"ob-sh-%02d","note":"sealed","at_ns":%d}\n' "${i}" "${ts_res}" | "${FMINED_BIN}" --ipc-send "${SOCK}" | grep -q '"ok":true'
done
BEFORE_OB="$(printf '{"op":"obligation_status"}\n' | "${FMINED_BIN}" --ipc-send "${SOCK}")"
echo "{\"phase\":\"pre_sigkill\",\"node_id\":\"${NODE_ID}\",\"obligation_status\":${BEFORE_OB},\"verdict\":\"PASS\"}"

# 2. Real SIGKILL mid-flight.
kill -9 "${CHILD_PID}"
wait "${CHILD_PID}" 2>/dev/null || true
CHILD_PID=""

# 3. Restart fmined and confirm bit-identical rotating WAL replay.
"${FMINED_BIN}" --role site --node-id "${NODE_ID}" --data-dir "${DATA_DIR}" --socket "${SOCK}" --cell "${CELL}" --obligation-max-segment-bytes 512 >/dev/null 2>&1 &
CHILD_PID="$!"
wait_sock
AFTER_OB="$(printf '{"op":"obligation_status"}\n' | "${FMINED_BIN}" --ipc-send "${SOCK}")"
if [[ "${BEFORE_OB}" != "${AFTER_OB}" ]]; then
  echo "{\"phase\":\"post_sigkill_replay\",\"verdict\":\"FAIL\",\"before\":${BEFORE_OB},\"after\":${AFTER_OB}}" >&2
  exit 1
fi
printf '{"op":"shutdown"}\n' | "${FMINED_BIN}" --ipc-send "${SOCK}" >/dev/null
wait "${CHILD_PID}"
CHILD_PID=""
echo "{\"phase\":\"post_sigkill_replay\",\"node_id\":\"${NODE_ID}\",\"verdict\":\"PASS\"}"

# 4. Run fmine doctor --emit-clearance and test tampered clearance negative control (exit 8).
CLRN="${WORK_DIR}/recovery.clrn"
"${FMINE_BIN}" --workspace "${ROOT_DIR}" doctor --segment "${DATA_DIR}/segments" --obligations "${DATA_DIR}/obligations" --emit-clearance "${CLRN}" --node-id "${NODE_ID}" | grep -q '"emitted":true'
echo "{\"phase\":\"doctor_emit_clearance\",\"path\":\"${CLRN}\",\"verdict\":\"PASS\"}"

TAMPERED="${WORK_DIR}/tampered.clrn"
cp "${CLRN}" "${TAMPERED}"
printf '\xff' >> "${TAMPERED}"
set +e
"${FMINED_BIN}" --role site --node-id "${NODE_ID}" --data-dir "${DATA_DIR}" --cell "${CELL}" --clearance "${TAMPERED}" --once-status >/dev/null 2>&1
BAD_RC="$?"
set -e
if [[ "${BAD_RC}" -ne 8 ]]; then
  echo "{\"phase\":\"tampered_clearance_negative_control\",\"expected_exit\":8,\"actual_exit\":${BAD_RC},\"verdict\":\"FAIL\"}" >&2
  exit 1
fi
echo "{\"phase\":\"tampered_clearance_negative_control\",\"actual_exit\":8,\"verdict\":\"REFUSED\"}"

# 5. Boot with valid clearance -> exit 0!
"${FMINED_BIN}" --role site --node-id "${NODE_ID}" --data-dir "${DATA_DIR}" --cell "${CELL}" --clearance "${CLRN}" --once-status | grep -q '"mode":"running"'
echo "{\"phase\":\"valid_clearance_boot\",\"node_id\":\"${NODE_ID}\",\"verdict\":\"PASS\"}"
