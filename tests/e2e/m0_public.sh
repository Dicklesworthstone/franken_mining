#!/usr/bin/env bash
# BD-074 [WP-03]: M0 public-lane end-to-end script with structured NDJSON logs (GATE-E2E-01 for M0).
#
# Runs against the real compiled `fmine` binary through `tests/e2e/harness.py` (BD-142), with zero
# mocks:
#   1. Executes `fmine assure public` twice and asserts byte-identical output (`--assert-stdout-sha256`,
#      GATE-BULL-01 rerun clause).
#   2. Executes `fmine check citations` (with `--issuer` on real lanes) and asserts zero uncited
#      numbers (BD-329 / FMINE-REF-508).
#   3. Checks the requested registry slice, citation coverage and pinned results before emitting
#      one NDJSON event per registered file (`m0_file`), per AISC/Mine Stats identity instance
#      (`m0_identity`), per Part 3 vintage comparison (`m0_vintage_comparison`), and per run (`m0_run`).
#   4. Replays an unbounded public report including any local appendices, then exercises
#      isolated negative controls without touching the real corpus:
#        - missing registered file -> exit 5 / FMINE-REF-506
#        - altered registered file (digest mismatch) -> exit 8 / FMINE-REF-505
#   5. Renders `summary.md` strictly from `events.ndjson` via `e2e_finish` and verifies log integrity.
#
# Usage:
#   tests/e2e/m0_public.sh --synthetic [--run-dir <dir>]
#   tests/e2e/m0_public.sh --issuer barrick [--through 2026Q2|2026Q3] [--run-dir <dir>]
#   A real run with --run-dir saves review.html after the final checks. Use a fresh directory.
#   Real runs require openpyxl 3.1.5 in FMINE_ORACLE_PYTHON (default python3).
#   Either mode accepts --binary-sha256 HEX to require a nominated build. Otherwise pin the local bytes.
set -euo pipefail

SELF_DIR="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=tests/e2e/lib.sh
source "$SELF_DIR/lib.sh"

MODE="synthetic"
ISSUER=""
THROUGH=""
OUT_RUN_DIR=""
STEP_TIMEOUT="120"
EXPECTED_SHA=""

while [ "$#" -gt 0 ]; do
    case "$1" in
        --binary-sha256)
            [ -n "${2:-}" ] || { echo "m0_public.sh: --binary-sha256 requires a value" >&2; exit 2; }
            EXPECTED_SHA="$2"
            shift 2
            ;;
        --synthetic)
            MODE="synthetic"
            ISSUER=""
            shift
            ;;
        --issuer)
            [ "$#" -ge 2 ] || { echo "m0_public.sh: --issuer requires a value" >&2; exit 2; }
            MODE="real"
            ISSUER="$2"
            shift 2
            ;;
        --through)
            [ "$#" -ge 2 ] || { echo "m0_public.sh: --through requires a value" >&2; exit 2; }
            THROUGH="$2"
            shift 2
            ;;
        --run-dir)
            [ "$#" -ge 2 ] || { echo "m0_public.sh: --run-dir requires a value" >&2; exit 2; }
            OUT_RUN_DIR="$2"
            shift 2
            ;;
        --timeout)
            [ "$#" -ge 2 ] || { echo "m0_public.sh: --timeout requires a value" >&2; exit 2; }
            STEP_TIMEOUT="$2"
            shift 2
            ;;
        -h|--help)
            sed -n '2,23p' "$0"
            exit 0
            ;;
        *)
            echo "m0_public.sh: unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

# Avoid mixing a previous public review with new logs, including a synthetic rerun.
if [ -n "$OUT_RUN_DIR" ] && { [ -e "$OUT_RUN_DIR/review.html" ] || [ -L "$OUT_RUN_DIR/review.html" ]; }; then
    echo "m0_public.sh: review.html already exists. Choose a fresh --run-dir." >&2
    exit 2
fi

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/fmine-bd074-m0.XXXXXX")"
cleanup() {
    if [ "${E2E_KEEP_TMP:-0}" != "1" ]; then
        rm -rf "$SCRATCH"
    fi
}
trap cleanup EXIT

if [ -n "$OUT_RUN_DIR" ]; then
    RUN_DIR="$OUT_RUN_DIR"
else
    RUN_DIR="$SCRATCH/run"
fi

SUITE_NAME="m0_public_${MODE}"
if [ -n "$ISSUER" ]; then
    SUITE_NAME="m0_public_${ISSUER}"
    if [ -n "$THROUGH" ]; then
        SUITE_NAME="${SUITE_NAME}_${THROUGH}"
    fi
fi

e2e_init "$SUITE_NAME" "$RUN_DIR"
if [ -z "$EXPECTED_SHA" ]; then
    EXPECTED_SHA="$(python3 -I -c 'import hashlib, sys
with open(sys.argv[1], "rb") as f:
    print(hashlib.file_digest(f, "sha256").hexdigest())' "$E2E_FMINE_BIN")"
fi

ASSURE_JSON="$SCRATCH/assure_run_1.json"
CITATION_JSON="$SCRATCH/citation_check.json"

ASSURE_ARGS=(assure public)
CIT_ARGS=(check citations "$ASSURE_JSON")
WORKBOOK_CHECK=null
if [ "$MODE" = "synthetic" ]; then
    ASSURE_ARGS+=(--synthetic)
    NEG_ISSUER="barrick"
else
    READER=("${FMINE_ORACLE_PYTHON:-python3}")
    if [ -z "${FMINE_ORACLE_PYTHON:-}" ] && command -v uv >/dev/null &&
        ! python3 -IB -c 'import importlib.util, sys; sys.exit(importlib.util.find_spec("openpyxl") is None)'; then
        READER=(uv run --offline --no-project --no-python-downloads --with openpyxl==3.1.5 python3)
    fi
    READER+=(-IB "$E2E_REPO_ROOT/repro/barrick/check_assurance.py")
    ASSURE_ARGS+=(--issuer "$ISSUER")
    if [ -n "$THROUGH" ]; then
        ASSURE_ARGS+=(--through "$THROUGH")
        READER+=(--through "$THROUGH")
    fi
    # DESIGN. Fix the expected population before the candidate can omit a key on both sides.
    POPULATION="$("${READER[@]}" --prepare --extract "$SCRATCH/before.json")"
    CIT_ARGS+=(--issuer "$ISSUER")
    NEG_ISSUER="$ISSUER"
fi

# ------------------------------------------------------------------------------
# 1. Double-run byte-identical assurance (`GATE-BULL-01` rerun clause)
# ------------------------------------------------------------------------------
e2e_step "assure_public_run_1" 0 ok - \
    --assert-binary-sha256 "$EXPECTED_SHA" \
    --cwd "$E2E_REPO_ROOT" \
    --timeout "$STEP_TIMEOUT" \
    --want-cert 1 \
    --stdout-out "$ASSURE_JSON" \
    -- "${ASSURE_ARGS[@]}"
RUN1_DIGEST="$E2E_LAST_DIGEST"

e2e_step "assure_public_run_2_rerun" 0 ok - \
    --assert-binary-sha256 "$EXPECTED_SHA" \
    --cwd "$E2E_REPO_ROOT" \
    --timeout "$STEP_TIMEOUT" \
    --want-cert 1 \
    --assert-stdout-sha256 "$RUN1_DIGEST" \
    -- "${ASSURE_ARGS[@]}"

# ------------------------------------------------------------------------------
# 2. Independent citation check (`BD-329` / `FMINE-REF-508`, uncited == 0)
# ------------------------------------------------------------------------------
e2e_step "check_citations" 0 ok - \
    --assert-binary-sha256 "$EXPECTED_SHA" \
    --cwd "$E2E_REPO_ROOT" \
    --timeout "$STEP_TIMEOUT" \
    --want-cert 0 \
    --stdout-out "$CITATION_JSON" \
    -- "${CIT_ARGS[@]}"

if [ "$MODE" = real ]; then
    WORKBOOK_CHECK="$("${READER[@]}" "$ASSURE_JSON" --report-sha256 "$RUN1_DIGEST" \
        --expected-population "$POPULATION" --extract "$SCRATCH/after.json" --review "$SCRATCH/review.html")"
fi

# Extract run-1 wall-clock timing from the harness step record for `m0_run`.
RUN1_WALL_MS="$(python3 -I - "$E2E_LOG_FILE" <<'PY'
import json, pathlib, sys
rows = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").splitlines() if line.strip()]
step = next(r for r in rows if r.get("event") == "e2e_step" and r.get("step") == "assure_public_run_1")
print(step["timing_ms"])
PY
)"

# ------------------------------------------------------------------------------
# 3. Emit structured BD-074 events (`m0_file`, `m0_identity`, `m0_vintage_comparison`, `m0_run`)
# ------------------------------------------------------------------------------
M0_RUN_EVENT="$(python3 -I "$SELF_DIR/m0_public_events.py" \
    --run-dir "$RUN_DIR" \
    --suite "$E2E_SUITE" \
    --git-sha "$E2E_GIT_SHA" \
    --assure-json "$ASSURE_JSON" \
    --citation-json "$CITATION_JSON" \
    --wall-clock-ms "$RUN1_WALL_MS" \
    --workbook-check "$WORKBOOK_CHECK" \
    --expected-lane "$MODE" --expected-issuer "$ISSUER" --expected-through "$THROUGH")"

# DESIGN. Without a cutoff, local filings can change the anchor for the same workbooks.
# Require a full saved-report comparison and bind the result to the measured input.
REPLAY_JSON="$SCRATCH/replay.json"
if [ "$MODE" = real ] && [ -z "$THROUGH" ]; then
    e2e_step "assure_replay" 0 ok - \
        --assert-binary-sha256 "$EXPECTED_SHA" --cwd "$E2E_REPO_ROOT" \
        --timeout "$STEP_TIMEOUT" --want-cert 0 --stdout-out "$REPLAY_JSON" \
        -- assure replay "$ASSURE_JSON" --issuer "$ISSUER" --json
fi

# ------------------------------------------------------------------------------
# 4. Negative controls in isolated temp workspaces (never mutating real corpus)
#    - Missing registered file -> exit 5 / FMINE-REF-506
#    - Altered registered file -> exit 8 / FMINE-REF-505
# ------------------------------------------------------------------------------
MISSING_WS="$SCRATCH/missing_registered_file_ws"
ALTERED_WS="$SCRATCH/altered_registered_file_ws"

python3 -I - "$E2E_REPO_ROOT" "$NEG_ISSUER" "$MODE" "$MISSING_WS" "$ALTERED_WS" <<'PY'
import pathlib, shutil, sys, tomllib

repo_root = pathlib.Path(sys.argv[1])
issuer = sys.argv[2]
mode = sys.argv[3]
missing_ws = pathlib.Path(sys.argv[4])
altered_ws = pathlib.Path(sys.argv[5])

reg_src = repo_root / "registries" / "sources" / f"{issuer}.toml"
if not reg_src.is_file():
    raise SystemExit(f"missing source registry: {reg_src}")

doc = tomllib.loads(reg_src.read_text(encoding="utf-8"))
corpus_rel = doc["corpus_dir"]
sources = doc.get("source") or []
if not sources:
    raise SystemExit(f"no [[source]] rows in {reg_src}")

# Workspace A: registered issuer TOML present, registered workbook files absent -> FMINE-REF-506 (exit 5).
(missing_ws / "registries" / "sources").mkdir(parents=True, exist_ok=True)
shutil.copy2(reg_src, missing_ws / "registries" / "sources" / f"{issuer}.toml")

# Workspace B: registered files present, first file altered -> FMINE-REF-505 (exit 8).
shutil.copytree(repo_root / "registries", altered_ws / "registries")
altered_corpus = altered_ws / corpus_rel
altered_corpus.mkdir(parents=True, exist_ok=True)

real_corpus = repo_root / corpus_rel
for idx, row in enumerate(sources):
    fname = row["file"]
    dst = altered_corpus / fname
    real_file = real_corpus / fname
    if mode == "real" and real_file.is_file():
        if idx == 0:
            data = bytearray(real_file.read_bytes())
            data[0] ^= 0xFF
            dst.write_bytes(bytes(data))
        else:
            dst.symlink_to(real_file)
    else:
        # Offline synthetic mode: write non-matching bytes at every registered path so loader
        # checks digests (FMINE-REF-505, exit 8) rather than missing-file (FMINE-REF-506, exit 5).
        dst.write_bytes(b"BD-074-altered-registered-file-negative-control\n")
PY

NEG_ARGS=(assure public --issuer "$NEG_ISSUER")
if [ "$MODE" = "real" ] && [ -n "$THROUGH" ]; then
    NEG_ARGS+=(--through "$THROUGH")
fi

e2e_step "refuse_missing_registered_file" 5 refused FMINE-REF-506 \
    --assert-binary-sha256 "$EXPECTED_SHA" \
    --cwd "$E2E_REPO_ROOT" \
    --timeout "$STEP_TIMEOUT" \
    --want-cert 0 \
    --file "${NEG_ISSUER}.toml" \
    --state "refused" \
    -- "${NEG_ARGS[@]}" --workspace "$MISSING_WS"

e2e_step "refuse_altered_registered_file" 8 refused FMINE-REF-505 \
    --assert-binary-sha256 "$EXPECTED_SHA" \
    --cwd "$E2E_REPO_ROOT" \
    --timeout "$STEP_TIMEOUT" \
    --want-cert 0 \
    --file "${NEG_ISSUER}.toml" \
    --state "refused" \
    -- "${NEG_ARGS[@]}" --workspace "$ALTERED_WS"

# ------------------------------------------------------------------------------
# 5. Finalize via harness (`summary.md` rendered strictly from `events.ndjson`)
#    and verify all BD-074 NDJSON log invariants.
# ------------------------------------------------------------------------------
SUMMARY_JSON="$(e2e_finish)"

python3 -I - "$E2E_LOG_FILE" "$E2E_SUMMARY_FILE" "$SUMMARY_JSON" "$M0_RUN_EVENT" "$MODE" "$REPLAY_JSON" \
    "$SCRATCH/review.html" "$OUT_RUN_DIR" <<'PY'
import hashlib, json, pathlib, sys

log_path = pathlib.Path(sys.argv[1])
summary_path = pathlib.Path(sys.argv[2])
summary_stdout = json.loads(sys.argv[3])
m0_run_stdout = json.loads(sys.argv[4])
mode = sys.argv[5]

def no_dup(pairs):
    d = {}
    for k, v in pairs:
        if k in d:
            raise AssertionError(f"duplicate JSON key {k!r} in NDJSON log")
        d[k] = v
    return d

rows = [
    json.loads(line, object_pairs_hook=no_dup)
    for line in log_path.read_text(encoding="utf-8").splitlines()
    if line.strip()
]

step_rows = [r for r in rows if r.get("event") == "e2e_step"]
file_rows = [r for r in rows if r.get("event") == "m0_file"]
id_rows = [r for r in rows if r.get("event") == "m0_identity"]
cv_rows = [r for r in rows if r.get("event") == "m0_vintage_comparison"]
run_rows = [r for r in rows if r.get("event") == "m0_run"]
summary_rows = [r for r in rows if r.get("event") == "e2e_summary"]

replay = mode == "real" and m0_run_stdout["through"] is None
steps = 6 if replay else 5
assert len(step_rows) == steps, f"expected {steps} e2e_step rows, got {len(step_rows)}"
assert len(run_rows) == 1, f"expected 1 m0_run row, got {len(run_rows)}"
assert len(summary_rows) == 1, f"expected 1 e2e_summary row, got {len(summary_rows)}"
assert summary_rows[0] == summary_stdout
assert summary_rows[0]["ok"] is True
assert summary_rows[0]["passed"] == steps and summary_rows[0]["failed"] == 0
assert summary_rows[0]["crashpacks"] == []

s1 = next(r for r in step_rows if r["step"] == "assure_public_run_1")
s2 = next(r for r in step_rows if r["step"] == "assure_public_run_2_rerun")
assert s1["digest"] == s2["digest"], "rerun digest mismatch"
assert s1["certificate_digests"] == s2["certificate_digests"] and len(s1["certificate_digests"]) == 1
assert s1["anchor_after"] == s2["anchor_after"] and s1["anchor_after"].startswith("anc_")

miss = next(r for r in step_rows if r["step"] == "refuse_missing_registered_file")
alt = next(r for r in step_rows if r["step"] == "refuse_altered_registered_file")
assert miss["exit_code"] == 5 and miss["refusal_code"] == "FMINE-REF-506"
assert alt["exit_code"] == 8 and alt["refusal_code"] == "FMINE-REF-505"

m0 = run_rows[0]
assert m0 == m0_run_stdout
assert all(r["binary_sha256"] == m0["binary_sha256"] for r in step_rows)
assert m0["assurance_sha256"] == s1["digest"]
if replay:
    raw = pathlib.Path(sys.argv[6]).read_bytes()
    step = next(r for r in step_rows if r["step"] == "assure_replay")
    assert hashlib.sha256(raw).hexdigest() == step["digest"]
    result = json.loads(raw, object_pairs_hook=no_dup)["payload"]
    assert result["matches"] is True and result["first_difference"] is None
    assert result["submitted_sha256"] == s1["digest"]
    assert result["replayed_anchor_id"] == m0["anchor"]
    assert result["replayed_certificate"] == m0["certificate"]
assert m0["lane"] == mode
assert m0["uncited_count"] == 0
assert len(file_rows) == m0["files_logged"] and len(file_rows) >= 2
assert len(id_rows) == m0["identities_logged"] and len(id_rows) >= 1
assert len(cv_rows) == m0["vintage_comparisons_logged"]
if mode == "real":
    assert m0["gate_eligible"] is True
    assert len(file_rows) >= 18
    assert len(cv_rows) >= 1000
else:
    assert m0["gate_eligible"] is False

# Verify required BD-074 keys on every structured event population.
req_file = {"file", "kind", "sha256", "bytes", "tables_located", "cells_read", "refusals", "digest"}
for r in file_rows:
    assert not (req_file - set(r.keys())), f"m0_file missing keys: {req_file - set(r.keys())}"
    assert set(r["cells_read"].keys()) == {"numeric", "placeholder", "formula_error", "text"}

req_id = {"ledger", "family", "table_locator", "operands", "state", "certificate_digest", "missing_fact", "refusal_code"}
for r in id_rows:
    assert not (req_id - set(r.keys())), f"m0_identity missing keys: {req_id - set(r.keys())}"
    assert r["state"] in {"i", "ii", "iii", "iv", "v", "np"}, f"unexpected state {r['state']!r}"

req_cv = {"scope", "series_key", "first_publication_value", "later_value", "rounding_only", "state"}
for r in cv_rows:
    assert not (req_cv - set(r.keys())), f"m0_vintage_comparison missing keys: {req_cv - set(r.keys())}"

md = summary_path.read_text(encoding="utf-8")
assert "the NDJSON log, not this summary, is the evidence" in md
for r in step_rows:
    assert f"`{r['step']}`" in md

out = {
    "event": "m0_public_e2e",
    "ok": True,
    "lane": m0["lane"],
    "issuer": m0["issuer"],
    "through": m0["through"],
    "gate_eligible": m0["gate_eligible"],
    "steps": steps,
    "files_logged": len(file_rows),
    "identities_logged": len(id_rows),
    "vintage_comparisons_logged": len(cv_rows),
    "uncited_count": m0["uncited_count"],
    "workbook_check": m0["workbook_check"],
    "rerun_digest": s1["digest"],
    "binary_sha256": m0["binary_sha256"],
    "state_root": m0["state_root"],
    "anchor": m0["anchor"],
    "certificate": m0["certificate"],
    "run_dir": str(log_path.parent),
}
if mode == "real" and sys.argv[8]:
    page = pathlib.Path(sys.argv[7]).read_bytes()
    if hashlib.sha256(page).hexdigest() != m0["workbook_check"]["review_sha256"]:
        raise ValueError("workbook review changed before export")
    target = log_path.parent / "review.html"
    with target.open("xb") as review:
        review.write(page)
    out["review"] = str(target)
print(json.dumps(out, separators=(",", ":"), ensure_ascii=False))
PY
