#!/usr/bin/env bash
# NB-22.3 (bd-vlhi.3) Live End-to-End Pushback BZ + Offline PlanCertificate Verification Script.
#
# Runs real `fmine plan schedule --solver bz` on a committed PCPSP fixture, extracts the sealed
# FMT-PCERT-1 certificate, verifies it offline with `fmine-verify plancert` (expecting exit 0),
# flips 1 byte in the certificate (expecting exit 8 tamper refusal), and verifies INV-002 flags.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FMINE_BIN="${FMINE_BIN:-${ROOT}/target/debug/fmine}"
VERIFY_BIN="${VERIFY_BIN:-${ROOT}/target/debug/fmine-verify}"

if [[ ! -x "${FMINE_BIN}" || ! -x "${VERIFY_BIN}" ]]; then
  echo "error: set FMINE_BIN and VERIFY_BIN to built fmine and fmine-verify binaries" >&2
  exit 2
fi

WORKDIR="$(mktemp -d "${TMPDIR:-/tmp}/fmine-pushback-bz-e2e.XXXXXX")"
trap 'rm -rf "${WORKDIR}"' EXIT

OUT_JSON="${WORKDIR}/schedule_bz.json"
PCERT_BIN="${WORKDIR}/schedule_bz.pcert"
TAMPER_BIN="${WORKDIR}/schedule_bz_tampered.pcert"

"${FMINE_BIN}" --json --workspace "${ROOT}" plan schedule \
  --pcpsp tests/planning/complementary_blend.pcpsp \
  --prec tests/planning/complementary_blend.prec \
  --solver bz \
  --bz-iterations 64 \
  --lp-iterations 100000 \
  --certificate-currency USD \
  --certificate-horizon strategic \
  > "${OUT_JSON}"

python3 - "${OUT_JSON}" "${PCERT_BIN}" "${TAMPER_BIN}" <<'PY'
import json, sys

env = json.load(open(sys.argv[1]))
assert env["status"] == "ok" and env["exit_code"] == 0, env
flags = env["flags"]
for flag in (
    "reserve_disclosure_claim",
    "execution_authorized",
    "geotechnical_signoff",
    "regulatory_compliance_claim",
):
    assert flags[flag] is False, f"envelope flags.{flag} must be false"

payload = env["payload"]
bz = payload["bz_decomposition"]
assert bz["solver"] == "bz" and bz["verdict"] == "PASS" and bz["converged"] is True, bz
assert bz["relative_gap"] <= 1e-6, bz
for flag in (
    "reserve_disclosure_claim",
    "execution_authorized",
    "geotechnical_signoff",
    "regulatory_compliance_claim",
):
    assert bz[flag] is False, f"bz_decomposition.{flag} must be false"

raw = bytes.fromhex(payload["plan_certificate"]["bytes_hex"])
open(sys.argv[2], "wb").write(raw)

tampered = bytearray(raw)
tampered[len(tampered) // 2] ^= 0x01
open(sys.argv[3], "wb").write(tampered)
PY

"${VERIFY_BIN}" plancert "${PCERT_BIN}" --inputs-dir "${ROOT}" > "${WORKDIR}/verify_ok.json"
python3 - "${WORKDIR}/verify_ok.json" <<'PY'
import json, sys

ver = json.load(open(sys.argv[1]))
assert ver["status"] == "verified", ver
for flag in (
    "reserve_disclosure_claim",
    "execution_authorized",
    "geotechnical_signoff",
    "regulatory_compliance_claim",
):
    assert ver[flag] is False, f"verify_ok {flag} must be false"
PY

set +e
"${VERIFY_BIN}" plancert "${TAMPER_BIN}" --inputs-dir "${ROOT}" > "${WORKDIR}/verify_tamper.json"
TAMPER_RC=$?
set -e

if [[ "${TAMPER_RC}" -ne 8 ]]; then
  echo "error: expected exit 8 on 1-byte tampered FMT-PCERT-1, got ${TAMPER_RC}" >&2
  cat "${WORKDIR}/verify_tamper.json" >&2
  exit 1
fi

echo '{"instance":"complementary_blend","solver":"bz","status":"verified_and_tamper_checked","tamper_exit":8,"verdict":"PASS"}'
