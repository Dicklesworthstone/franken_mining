#!/usr/bin/env bash
# The local real-lane run (BD-339.S3).
# Fetch and verify the registered Barrick workbooks, run the ignored real-file tests, print the Q2 and Q3 roots,
# and check that no workbook is in git.
#
# Output: {"stage","ok","elapsed_s"} per executed stage, an explicit unavailable record for missing
# local MD&A sentences, plus fetch.sh's lines, {"stage":"root",...} and
# {"stage":"offline_root",...}. It stops at the first failed stage with exit 1.
# BD-338.S3's live-dependency proof runs in two places:
# - its file checks and the real M1, inside test_public_integration;
# - its leaf sample (one planned perturbation per instance, about 2,600 reruns of the pipeline), as the release-mode stage
#   live_leaves. The reruns reuse the Mine Stats section unless a leaf is in a Mine Stats file, and run on
#   every core (bd-r7lp). Release, 2026-10-30: 55 s on 36 cores, 751 s on one thread.
set -u -o pipefail
cd "$(dirname "$0")/../.." || exit 1

stage() {
  local name="$1" t0=$SECONDS ok=true
  shift
  "$@" || ok=false
  printf '{"stage":"%s","ok":%s,"elapsed_s":%d}\n' "$name" "$ok" $((SECONDS - t0))
  [[ $ok == true ]] || exit 1
}

root() {
  local through="$1" output_key="$2"
  FMINE_BIN="$bin" tests/e2e/m0_public.sh --issuer barrick --through "$through" \
    --binary-sha256 "$binary_sha" | python3 -I -c '
import json, os, sys
env = json.load(sys.stdin)
if env["ok"] is not True or env["through"] != sys.argv[1] or env["binary_sha256"] != sys.argv[3]:
    raise SystemExit("M0 did not verify the requested binary and cutoff")
root, anchor = env["certificate"], env["anchor"]
if not isinstance(root, str) or len(root) != 64 or any(c not in "0123456789abcdef" for c in root):
    raise SystemExit("assurance did not return a state root")
print(json.dumps({"stage": "root", "through": sys.argv[1], "root": root, "anchor_id": anchor,
                  "binary_sha256": env["binary_sha256"], "uncited_count": env["uncited_count"]}, separators=(",", ":")))
out = os.environ.get("GITHUB_OUTPUT")
if out:
    with open(out, "a") as f:
        f.write(f"{sys.argv[2]}={root}\n")
' "$through" "$output_key" "$binary_sha"
}

xlsx_guard() {
  test -z "$(git ls-files '*.xlsx' '*.xls')"
}

# bd-073: the release binary gives the same root with no network at all. A fresh network namespace (Linux, so CI
# only) holds just a down loopback; the run inside it drops back to this user. The control first shows that the
# namespace cannot open a connection, so an equal root is not a namespace that leaked.
offline() {
  local online isolated
  local cert='import json, sys; print(json.loads(sys.stdin.read())["certificate"])'
  if sudo -n unshare --net -- python3 -I -c 'import socket; socket.create_connection(("github.com", 443), 5)'; then
    echo "offline: the namespace reached the network" >&2
    return 1
  fi
  online="$("$bin" assure public --issuer barrick --through 2026Q2 | python3 -I -c "$cert")" || return 1
  isolated="$(sudo -n unshare --net -- setpriv --reuid "$(id -u)" --regid "$(id -g)" --clear-groups -- \
    "$bin" assure public --issuer barrick --through 2026Q2 | python3 -I -c "$cert")" || return 1
  printf '{"stage":"offline_root","online":"%s","no_network":"%s"}\n' "$online" "$isolated"
  [[ -n $online && $online == "$isolated" ]]
}

# DESIGN. Keep the historical price replay out of the workbook fetcher's workspace.
oracle() (
  if [[ -n "${FMINE_GUIDANCE_REPLAY:-}" ]]; then
    export FMINE_WORKSPACE="$FMINE_GUIDANCE_REPLAY" FMINE_REAL_FILES=1
  fi
  python3 -B -m unittest discover -s scripts/oracle -p test_mine_stats_vintage_census.py >&2
)

# A stale --exact selector exits successfully with zero tests.
require_one_pass() {
  awk -v name="$1" '{ print } $0 == "test " name " ... ok" { ran++ } END { exit ran != 1 }'
}

ignored_case() {
  cargo test --locked -p "$1" --lib -- --ignored --exact "$2" --format pretty | require_one_pass "$2"
}

numtok_mda() {
  local name=first_reading_50_disclosure_sentences
  cargo test --locked -p fmine-io --test numtok_mda -- --ignored --exact "$name" --format pretty --show-output |
    require_one_pass "$name"
}

stage fetch repro/barrick/fetch.sh
stage test_oracle oracle
stage test_forecast_baseline ignored_case xtask forecast::tests::test_fy2026_persistence_baselines_on_registered_files
stage test_timestamp ignored_case fmine-io forecast::timestamp::tests::timestamp_public_receipt_binds_digest_and_explicit_roots
# bd-vnik.1. The workbook fetcher does not supply the local sentence capture.
sentences=corpus_of_input_docs/labelled/lint_sentences.tsv
if [[ -e "$sentences" || -L "$sentences" ]]; then
  stage test_numtok_mda numtok_mda
else
  printf '{"stage":"test_numtok_mda","status":"unavailable","missing":"%s"}\n' "$sentences"
fi
stage test_public cargo test -p fmine-public -- --ignored --skip barrick_live_leaves_one_per_instance
# Recovery and PDF-conflict checks need local two-reader transcriptions, which are never in git. This workbook
# lane excludes public_recovery and the CLI recovery/PDF-conflict checks; they run with the supplied local inputs.
# The E177 recovery-audit check reads a local Markdown extraction of the Turquoise Ridge technical report, which is
# gitignored and not fetched here, so it is skipped too.
# The CLI's real-file tests run from xtask (cli_public_contract pins the --through 2026Q2 root and anchor through
# `fmine assure public`), as do claim show, draft lint, the AISC co-product keys and the annual track-record bindings.
# Each reads only the registered workbooks fetched above; the recovery check among them needs local transcriptions.
stage test_public_integration cargo test -p xtask \
  --test public_corpus --test public_exact_feas_blame --test public_laap_2023 \
  --test public_keys_aisc --test public_keys_mine_stats --test public_mine_stats_inventory \
  --test public_mine_stats_vintages --test public_transcriptions \
  --test public_consistency --test public_waterfall --test public_manifest --test public_lint \
  --test public_report_contract --test public_workbook_reading \
  --test cli_public_contract --test public_aisc_coproduct --test public_claim_inspection \
  --test public_lint_commands --test track_record_binding \
  -- --ignored --skip barrick_live_leaves_one_per_instance \
  --skip test_real_recovery_is_embedded_in_assurance_with_separate_digest
# fmine-gen's two twin-parity checks (Lumwana, North Mara) read the same registered Mine Stats workbooks.
stage test_gen cargo test -p fmine-gen --lib -- --ignored
stage live_leaves cargo test --release -p xtask --test public_report_contract -- --ignored --exact \
  tests::live_dependency::barrick_live_leaves_one_per_instance --nocapture
stage live_leaves_q3 cargo test --release -p xtask --test public_report_contract -- --ignored --exact \
  tests::live_dependency::barrick_live_leaves_one_per_instance_q3 --nocapture
stage test_cli cargo test -p fmine-cli -- --ignored \
  --skip test_real_recovery_is_embedded_in_assurance_with_separate_digest \
  --skip barrick_pdf_packets_cover_registered_conflicts \
  --skip recovery_audit_cli_reproduces_the_registered_e177_history
# DESIGN. One release executable for both bounds, citation checks and refusal controls.
target_dir="${CARGO_TARGET_DIR:-target}"
stage build_cli cargo build -q --release --locked -p fmine-cli --bin fmine --target-dir "$target_dir"
bin="$target_dir/release/fmine"
binary_sha="$(python3 -I -c 'import hashlib, sys
with open(sys.argv[1], "rb") as f:
    print(hashlib.file_digest(f, "sha256").hexdigest())' "$bin")" || exit 1
stage root root 2026Q2 root
stage root_q3 root 2026Q3 root_q3
stage xlsx_guard xlsx_guard
if [[ "$(uname -s)" == Linux ]]; then
  stage offline offline
fi
