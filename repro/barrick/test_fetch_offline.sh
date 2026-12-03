#!/usr/bin/env bash
# Offline test of repro/barrick/fetch.sh (BD-339.S2). A scratch workspace registers three small invented files,
# served through file:// under URL names that differ from the registered names. The race control
# uses loopback HTTP with the same invented files. A list-only check also uses the full registered table.
# No external network or issuer corpus.
#
# Cases: the happy path; a second run that only verifies; a served file with one byte changed (exit 1, "issuer
# file changed", nothing saved); a present file with one byte changed (exit 1, "present file does not match the
# registry", the file left as it was); historical fetch and list cutoffs; a file name that is not a bare name.
#
# Output: one JSON line per case, then {"cases": N, "failures": M}. Exits 1 if any case fails. The scratch
# directory is left in place and named in the first line.
set -u
fetch="$(cd "$(dirname "$0")" && pwd)/fetch.sh"
scratch="$(mktemp -d "${TMPDIR:-/tmp}/fmine-fetch-test.XXXXXX")"
srv="$scratch/served"
echo "{\"scratch\":\"$scratch\"}"

if command -v sha256sum >/dev/null 2>&1; then
  digest() { sha256sum "$1" | cut -d' ' -f1; }
else
  digest() { shasum -a 256 "$1" | cut -d' ' -f1; }
fi
size() { wc -c <"$1" | tr -d ' '; }
# Replaces the first byte of a file in place; the size is unchanged.
flip() { printf 'X' | dd of="$1" bs=1 count=1 conv=notrunc 2>/dev/null; }

mkdir -p "$srv/q1" "$srv/q2"
printf 'invented workbook one\n' >"$srv/q1/AISC_Q1.xlsx"
printf 'invented workbook two, a little longer\n' >"$srv/q1/Stats_Q1.xlsx"
printf 'invented workbook three\n' >"$srv/q2/AISC_Q2.xlsx"

# registry WS [FILE_OF_FIRST_ROW]
registry() {
  local ws="$1" first="${2:-Invented_Q1_AISC.xlsx}"
  mkdir -p "$ws/registries/sources"
  {
    printf 'schema = "fmine.sources.v1"\nissuer = "barrick"\ncorpus_dir = "corpus"\n'
    printf 'url_prefix = "https://example.org/files/" # replaced by FMINE_FETCH_BASE\n'
    local row file rel quarter
    for row in "$first q1/AISC_Q1.xlsx" "Invented_Q1_Stats.xlsx q1/Stats_Q1.xlsx" \
      "Invented_Q2_AISC.xlsx q2/AISC_Q2.xlsx"; do
      IFS=' ' read -r file rel <<<"$row"
      quarter=2024Q1
      [[ "$rel" != q2/* ]] || quarter=2024Q2
      printf '\n[[source]]\nfile = "%s"\nkind = "aisc"\nquarter = "%s"\npath = "%s"\n' "$file" "$quarter" "$rel"
      printf 'bytes = %s\nsha256 = "%s"\n' "$(size "$srv/$rel")" "$(digest "$srv/$rel")"
    done
  } >"$ws/registries/sources/barrick.toml"
}

# run WS [ARGS] -> sets status, out, err
run() {
  local ws="$1"
  shift
  out="$(FMINE_WORKSPACE="$ws" FMINE_FETCH_BASE="file://$srv/" FMINE_FETCH_SLEEP=0 bash "$fetch" "$@" 2>"$scratch/err")"
  status=$?
  err="$(cat "$scratch/err")"
}

cases=0
failures=0
# check CASE CONDITION_STATUS DETAIL
check() {
  cases=$((cases + 1))
  local ok=true
  if [[ "$2" != 0 ]]; then
    ok=false
    failures=$((failures + 1))
  fi
  printf '{"case":"%s","ok":%s,"exit":%s,"detail":"%s"}\n' "$1" "$ok" "$status" "$3"
}
no_temp_left() {
  local tmp
  for tmp in "$1/corpus"/.fetch.*; do
    if [[ -e "$tmp" || -L "$tmp" ]]; then
      return 1
    fi
  done
}

ws="$scratch/ws"
registry "$ws"
run "$ws"
[[ $status == 0 && "$out" == *'{"stage":"fetch_summary","files":3,"ok":3,"failed":[]}'* &&
  "$(digest "$ws/corpus/Invented_Q1_AISC.xlsx")" == "$(digest "$srv/q1/AISC_Q1.xlsx")" &&
  -f "$ws/corpus/Invented_Q2_AISC.xlsx" && ! -e "$ws/corpus/AISC_Q1.xlsx" ]] && no_temp_left "$ws"
check happy_path $? "three files saved under their registered names"

run "$ws"
second_run=1
if [[ $status == 0 && "$(printf '%s\n' "$out" | grep -c '"ok":true,"cached":true')" == 3 ]]; then
  second_run=0
fi
check second_run_verifies "$second_run" "three present files verified, none downloaded"

ws2="$scratch/ws_changed"
registry "$ws2"
ws_slice="$scratch/ws_slice"
registry "$ws_slice"
flip "$srv/q2/AISC_Q2.xlsx"
run "$ws2"
[[ $status == 1 && "$err" == *"Invented_Q2_AISC.xlsx: issuer file changed: register a new vintage (do not edit the digest)"* &&
  "$out" == *'"failed":["Invented_Q2_AISC.xlsx"]'* && ! -e "$ws2/corpus/Invented_Q2_AISC.xlsx" &&
  -f "$ws2/corpus/Invented_Q1_AISC.xlsx" ]] && no_temp_left "$ws2"
check issuer_file_changed $? "one byte changed at the source: exit 1, nothing saved for that file"

run "$ws_slice" --through 2024Q1
[[ $status == 0 && "$out" == *'{"stage":"fetch_summary","files":2,"ok":2,"failed":[]}'* &&
  "$(digest "$ws_slice/corpus/Invented_Q1_AISC.xlsx")" == "$(digest "$srv/q1/AISC_Q1.xlsx")" &&
  "$(digest "$ws_slice/corpus/Invented_Q1_Stats.xlsx")" == "$(digest "$srv/q1/Stats_Q1.xlsx")" &&
  ! -e "$ws_slice/corpus/Invented_Q2_AISC.xlsx" ]] && no_temp_left "$ws_slice"
check historical_fetch $? "inclusive cutoff fetches valid Q1 while the Q2 source serves changed bytes"

run "$ws_slice" --list --through 2024Q1
list_status=1
[[ $status == 0 && "$(printf '%s\n' "$out" | wc -l | tr -d ' ')" == 2 &&
  "$out" == "Invented_Q1_AISC.xlsx	https://example.org/files/q1/AISC_Q1.xlsx	$(size "$srv/q1/AISC_Q1.xlsx")	$(digest "$srv/q1/AISC_Q1.xlsx")"* &&
  "$out" == *"Invented_Q1_Stats.xlsx	https://example.org/files/q1/Stats_Q1.xlsx	$(size "$srv/q1/Stats_Q1.xlsx")	$(digest "$srv/q1/Stats_Q1.xlsx")" ]] && list_status=0
check historical_list "$list_status" "the selected inputs retain their registered order, URLs, sizes and digests"
printf 'invented workbook three\n' >"$srv/q2/AISC_Q2.xlsx"

flip "$ws/corpus/Invented_Q1_Stats.xlsx"
before="$(digest "$ws/corpus/Invented_Q1_Stats.xlsx")"
run "$ws"
[[ $status == 1 && "$err" == *"Invented_Q1_Stats.xlsx: present file does not match the registry: register a new vintage (do not edit the digest)"* &&
  "$(digest "$ws/corpus/Invented_Q1_Stats.xlsx")" == "$before" ]]
check present_file_mismatch $? "one byte changed in a present file: exit 1, the file left as it was"

run "$ws" --through 2024Q1
[[ $status == 1 && "$out" == *'{"stage":"fetch_summary","files":2,"ok":1,"failed":["Invented_Q1_Stats.xlsx"]}'* &&
  "$err" == *"register a new vintage"* && "$(digest "$ws/corpus/Invented_Q1_Stats.xlsx")" == "$before" ]]
check historical_selected_mismatch $? "a cutoff still verifies every selected file without replacing it"

ws_empty="$scratch/ws_empty"
registry "$ws_empty"
run "$ws_empty" --through 2023Q4
[[ $status == 2 && -z "$out" && "$err" == *"no registered workbooks at or before 2023Q4"* &&
  ! -e "$ws_empty/corpus" ]]
check historical_empty $? "no qualifying files refuses before fetching"

run "$ws_empty" --through 2024Q5
[[ $status == 2 && -z "$out" && "$err" == *"YYYYQn"* && ! -e "$ws_empty/corpus" ]]
check historical_invalid_quarter $? "only the same quarter syntax as assure public is accepted"

run "$ws" --list
[[ $status == 0 && "$(printf '%s\n' "$out" | wc -l | tr -d ' ')" == 3 &&
  "$out" == "Invented_Q1_AISC.xlsx	https://example.org/files/q1/AISC_Q1.xlsx	$(size "$srv/q1/AISC_Q1.xlsx")	$(digest "$srv/q1/AISC_Q1.xlsx")"* ]]
check list $? "three rows: file, registry URL, bytes, sha256"

# The small fixture does not exercise the full registry size on macOS Bash 5.
python3 -I - "$BASH" "$fetch" <<'PY'
import os
from pathlib import Path
import signal
import subprocess
import sys

bash, fetch = sys.argv[1:]
root = Path(fetch).parents[2]
args = [bash, fetch, "--list", "--through", "2026Q2"]
with subprocess.Popen(args, env=dict(os.environ, FMINE_WORKSPACE=str(root)),
                      start_new_session=True, stdout=subprocess.PIPE,
                      stderr=subprocess.PIPE, text=True) as listing:
    try:
        out, err = listing.communicate(timeout=20)
    except subprocess.TimeoutExpired:
        os.killpg(listing.pid, signal.SIGKILL)
        listing.communicate()
        sys.exit("the historical list command stalled on the full registry")
if listing.returncode != 0 or len(out.splitlines()) != 18:
    sys.stderr.write(out + err)
    sys.exit("expected 18 registered workbooks through 2026Q2")
PY
status=$?
check historical_full_registry "$status" "the full registry lists the 18 selected files within 20 seconds"

ws3="$scratch/ws_escape"
registry "$ws3" "../escape.xlsx"
run "$ws3"
[[ $status == 2 && "$err" == *"is not a bare name"* && ! -e "$ws3/escape.xlsx" && ! -e "$ws3/corpus" ]]
check file_name_not_bare $? "a registered name with a path refuses before any download"

# Install a competing entry after curl requests the first file, before returning its bytes.
# Compare both bytes and inode so replacing an identical entry also fails the test.
for competing in matching changed; do
  race_ws="$scratch/ws_race_$competing"
  registry "$race_ws"
  python3 -I - "$fetch" "$race_ws" "$srv" "$competing" <<'PY'
import http.server
import json
import os
from pathlib import Path
import subprocess
import sys
import threading

fetch, workspace, served, competing = sys.argv[1:]
target = Path(workspace) / "corpus" / "Invented_Q1_AISC.xlsx"
expected = (Path(served) / "q1/AISC_Q1.xlsx").read_bytes()
competing_bytes = expected if competing == "matching" else b"X" + expected[1:]
installed_inode = None

class Handler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args):
        super().__init__(*args, directory=served)

    def do_GET(self):
        global installed_inode
        if self.path == "/q1/AISC_Q1.xlsx":
            with target.open("xb") as existing:
                existing.write(competing_bytes)
            installed_inode = target.stat().st_ino
        super().do_GET()

    def log_message(self, *args):
        pass

with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        outcome = subprocess.run(
            ["bash", fetch],
            env=dict(os.environ, FMINE_WORKSPACE=workspace, FMINE_FETCH_SLEEP="0",
                     FMINE_FETCH_BASE=f"http://127.0.0.1:{server.server_port}/",
                     FMINE_FETCH_UA="OpenAI File Downloader, XaiImageApiFetch/1.0",
                     NO_PROXY="127.0.0.1", no_proxy="127.0.0.1"),
            capture_output=True, text=True, timeout=20,
        )
    finally:
        server.shutdown()
        thread.join()

records = [json.loads(line) for line in outcome.stdout.splitlines()]
entry = next((record for record in records if record.get("file") == target.name), {})
matching = competing == "matching"
correct_result = (outcome.returncode == (0 if matching else 1)
                  and entry.get("cached") is True and entry.get("ok") is matching
                  and (matching or "register a new vintage" in outcome.stderr))
if not (correct_result and installed_inode is not None and target.is_file()
        and target.stat().st_ino == installed_inode and target.read_bytes() == competing_bytes
        and not list(target.parent.glob(".fetch.*"))):
    sys.stderr.write(outcome.stdout + outcome.stderr)
    sys.exit(f"{competing} concurrent entry was not preserved with the expected result")
PY
  status=$?
  check "concurrent_$competing" "$status" "the competing entry keeps its bytes and inode"
done

echo "{\"cases\": $cases, \"failures\": $failures}"
((failures == 0))
