#!/usr/bin/env bash
# Synthetic 3-period ERP SAP-mirror & FA-ACC-14 live E2E driver (ADR-ERP-MIRROR-01, bd-l7mc.3).
# Runs against pinned franken_accounting binaries (git:41363acb via FMINE_FA_BIN_DIR) inside
# BD-213's FA conformance job; uses synthetic data only (BK-SYN-USD-IFRS, SYN1, FY2027-P01..P03).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

FA_BIN_DIR="${FMINE_FA_BIN_DIR:-}"
if [[ -z "${FA_BIN_DIR}" ]]; then
  if [[ -x "${REPO_ROOT}/../franken_accounting/target/release/fa" && -x "${REPO_ROOT}/../franken_accounting/target/release/fad" ]]; then
    FA_BIN_DIR="${REPO_ROOT}/../franken_accounting/target/release"
  elif [[ -x "${REPO_ROOT}/../franken_accounting/target/debug/fa" && -x "${REPO_ROOT}/../franken_accounting/target/debug/fad" ]]; then
    FA_BIN_DIR="${REPO_ROOT}/../franken_accounting/target/debug"
  else
    echo "error: set FMINE_FA_BIN_DIR to a directory containing pinned franken_accounting 'fa' and 'fad' binaries (git:41363acb)" >&2
    exit 2
  fi
fi

if [[ ! -x "${FA_BIN_DIR}/fa" || ! -x "${FA_BIN_DIR}/fad" ]]; then
  echo "error: missing executable 'fa' or 'fad' in FMINE_FA_BIN_DIR=${FA_BIN_DIR}" >&2
  exit 2
fi

LOG_PATH="${FMINE_E2E_LOG_PATH:-}"
TMP_LOG=""
cleanup() {
  if [[ -n "${TMP_LOG}" && -f "${TMP_LOG}" ]]; then
    rm -f "${TMP_LOG}"
  fi
}
trap cleanup EXIT

if [[ -z "${LOG_PATH}" ]]; then
  TMP_LOG="$(mktemp "${TMPDIR:-/tmp}/fa_sap_mirror.XXXXXX.ndjson")"
  LOG_PATH="${TMP_LOG}"
fi

export FMINE_FA_BIN_DIR="${FA_BIN_DIR}"
export FMINE_E2E_LOG_PATH="${LOG_PATH}"

cd "${REPO_ROOT}"

# 1. Proposed FA-ACC-14: exact RegisterEquals and +-1 minor-unit FA-REF-140 refusal with unchanged fold digest.
cargo test --locked -p fmine-fa-bridge --lib \
  mirror::tests::test_fa_acc_14_assert_balance_exact_and_pm1 -- --ignored --exact --nocapture

# 2. Three synthetic periods end-to-end through fad and fa --json with per-account I1 attestation.
cargo test --locked -p fmine-fa-bridge --lib \
  mirror::tests::test_e2e_fa_sap_mirror_three_periods -- --ignored --exact --nocapture

if [[ ! -s "${LOG_PATH}" ]]; then
  echo "error: expected NDJSON log at ${LOG_PATH}" >&2
  exit 1
fi

SUMMARY_LINE="$(tail -n 1 "${LOG_PATH}")"
case "${SUMMARY_LINE}" in
  *'"periods":3'*'"double_counts":0'*'"fa_ref_140_on_pm1":true'*)
    ;;
  *)
    echo "error: unexpected E2E summary line: ${SUMMARY_LINE}" >&2
    exit 1
    ;;
esac

if [[ -n "${TMP_LOG}" ]]; then
  cat "${LOG_PATH}"
fi
