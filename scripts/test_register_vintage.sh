#!/usr/bin/env bash
# Offline test of scripts/register_vintage.sh (bd-s9j3.2). A scratch workspace registers one invented row; two
# small synthetic workbooks are served through file:// under issuer-style URL paths. No network, no corpus.
#
# Cases:
# - the happy path prints two rows spelled as the registry spells them, and seals the oracle;
# - per-source retrieval bounds retain whole seconds and round fractional seconds up, including year rollover;
# - every reused incoming directory refuses (exit 2), including an empty claim;
# - an already-registered sha256 prints no row, and with --dry-run it does;
# - --run refuses a binary whose sha256 differs from the blind record (exit 1) and runs nothing;
# - --run refuses an oracle.jsonl changed after its seal (exit 2);
# - --run with the recorded binary runs it after the seal and refuses its output when it has no payload (exit 1).
# - --run retains the prior bound's registered bytes, pinned root and anchor across a new quarter.
# - --run checks the complete expanded receipt and sealed census populations.
# - --run checks both historical extraction receipts against the sealed copy of each prior workbook.
# - --run checks the receipt totals and reports the new numerical denominator even when a digest differs.
# - --run compares sealed AISC identity cells with multiplicity, including equal-count row and column shifts.
# - --run prints the new release's cited comparisons and refuses claims from another workbook or vintage.
# - sealing refuses changed historical workbook bytes.
# - later source changes leave the verified reader inputs intact.
#
# Output: one JSON line per case, then {"cases": N, "failures": M}. Exits 1 if any case fails. The scratch
# directory is left in place and named in the first line.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
script="$here/register_vintage.sh"
scratch="$(mktemp -d "${TMPDIR:-/tmp}/fmine-vintage-test.XXXXXX")"
srv="$scratch/served"
echo "{\"scratch\":\"$scratch\"}"

if command -v sha256sum >/dev/null 2>&1; then
  digest() { sha256sum "$1" | cut -d' ' -f1; }
else
  digest() { shasum -a 256 "$1" | cut -d' ' -f1; }
fi
size() { wc -c <"$1" | tr -d ' '; }
# Digit groups of three joined by "_", as the registry writes bytes (1524 -> 1_524).
group() {
  awk -v n="$1" 'BEGIN { s = ""; while (length(n) > 3) { s = "_" substr(n, length(n) - 2) s; n = substr(n, 1, length(n) - 3) } print n s }'
}
zeros=0000000000000000000000000000000000000000000000000000000000000000

# Synthetic one-sheet workbooks, byte-stable (fixed zip times), holding different numbers.
mkdir -p "$srv/2026/q3" "$srv/2027/q1" "$srv/2027/q2" "$srv/incomplete/2026/q3"
stats="$srv/2026/q3/Barrick_Q3_2026_Mine_Stats.xlsx"
aisc="$srv/2026/q3/AISC_Q3_2026.xlsx"
prior_aisc="$scratch/Barrick_Q2_2026_AISC.xlsx"
alternate_aisc="$scratch/alternate-historical.xlsx"
python3 -I - "$stats" "$aisc" "$prior_aisc" "$alternate_aisc" \
    "$srv/2027/q1/AISC_Q1_2027.xlsx" "$srv/2027/q2/AISC_Q2_2027.xlsx" "$srv/incomplete/2026/q3/AISC_Q3_2026.xlsx" <<'PY'
import sys, zipfile
main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
pkg = "http://schemas.openxmlformats.org/package/2006/relationships"
for n, path in enumerate(sys.argv[1:], 1):
    parts = {
        "[Content_Types].xml": '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>',
        "_rels/.rels": '<Relationships xmlns="%s"><Relationship Id="rId1" Type="%s/officeDocument" '
                       'Target="xl/workbook.xml"/></Relationships>' % (pkg, rel),
        "xl/workbook.xml": '<workbook xmlns="%s" xmlns:r="%s"><sheets><sheet name="S" sheetId="1" r:id="rId1"/>'
                           '</sheets></workbook>' % (main, rel),
        "xl/_rels/workbook.xml.rels": '<Relationships xmlns="%s"><Relationship Id="rId1" Type="%s/worksheet" '
                                      'Target="worksheets/sheet1.xml"/></Relationships>' % (pkg, rel),
        "xl/worksheets/sheet1.xml": '<worksheet xmlns="%s"><sheetData><row r="1"><c r="A1"><v>%d</v></c></row>'
                                    '</sheetData></worksheet>' % (main, n),
    }
    if n == 1:
        parts["xl/workbook.xml"] = parts["xl/workbook.xml"].replace('name="S"', 'name="Ops &amp;amp; QA"')
        parts["xl/sharedStrings.xml"] = (
            f'<sst xmlns="{main}" count="1" uniqueCount="1">'
            '<si><r><t>N/</t></r><r><t>A</t></r><rPh sb="0" eb="1"><t>annotation</t></rPh></si></sst>')
        parts["xl/worksheets/sheet1.xml"] = (
            f'<worksheet xmlns="{main}"><sheetData>'
            '<row r="1"><c r="A1"><v>1</v></c></row>'
            '<row r="2"><c r="A2"><v>&#52;2</v></c></row>'
            '<row r="3"><c r="A3" t="inlineStr"><is><r><t>N</t></r><r><t>/A</t></r>'
            '<rPh sb="0" eb="1"><t>annotation</t></rPh></is></c></row>'
            '<row r="4"><c r="A4" t="s"><v>0</v></c></row>'
            '<row r="5"><c r="A5"><v>&amp;#52;2</v></c></row>'
            '<row r="6"><c r="A6"><f>1+2</f><v>&#x33;</v></c></row>'
            '<row r="7"><c r="A7" t="e"><v>#VALUE!</v></c></row>'
            '<row r="8"><c r="A8" t="inlineStr"><is><t>42</t></is></c></row>'
            '</sheetData></worksheet>')
    if n in (3, 4):
        parts["xl/workbook.xml"] = parts["xl/workbook.xml"].replace('name="S"', 'name="Q2 2026"')
    if n in (2, 5, 6, 7):
        header = 201 if n == 5 else 1
        col = "ZZ" if n == 6 else "B"
        labels = ["Cost of sales applicable to gold production", "Total cash costs", "All-in sustaining costs",
                  "Ounces sold", "Cost of sales per ounce", "Total cash costs per ounce", "All-in sustaining costs per ounce"]
        labels[0] = "Cost of &#115;ales applicable to gold production"
        rows = [f'<row r="{header}"><c r="{col}{header}" t="inlineStr"><is><r><t>Car</t></r><r><t>lin</t></r>'
                '<rPh sb="0" eb="1"><t>annotation</t></rPh></is></c></row>']
        for row, (label, value) in enumerate(zip(labels, [2, 2, 2, 10, 200, 200, 200]), header + 1):
            raw = "&#50;" if row == header + 1 else str(value)
            rows.append(f'<row r="{row}"><c r="A{row}" t="inlineStr"><is><t>{label}</t></is></c>'
                        f'<c r="{col}{row}"><v>{raw}</v></c></row>')
        parts["xl/worksheets/sheet1.xml"] = f'<worksheet xmlns="{main}"><sheetData>{"".join(rows)}</sheetData></worksheet>'
        if n == 7:
            parts["xl/workbook.xml"] = parts["xl/workbook.xml"].replace('name="S"', 'name="Q3 2026"').replace(
                "</sheets>", '<sheet name="Incomplete" sheetId="2" r:id="rId2"/></sheets>')
            parts["xl/_rels/workbook.xml.rels"] = parts["xl/_rels/workbook.xml.rels"].replace(
                "</Relationships>", f'<Relationship Id="rId2" Type="{rel}/worksheet" Target="worksheets/sheet2.xml"/>'
                '</Relationships>')
            parts["xl/worksheets/sheet2.xml"] = f'<worksheet xmlns="{main}"><sheetData>{rows[0]}{rows[1]}</sheetData></worksheet>'
    with zipfile.ZipFile(path, "w") as z:
        for name, body in parts.items():
            z.writestr(zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0)), body)
PY
urls=(https://example.org/files/2026/q3/Barrick_Q3_2026_Mine_Stats.xlsx https://example.org/files/2026/q3/AISC_Q3_2026.xlsx)

# registry WS SHA256_OF_THE_ONE_REGISTERED_ROW
registry() {
  mkdir -p "$1/registries/sources"
  printf 'schema = "fmine.sources.v1"\nissuer = "barrick"\ncorpus_dir = "corpus"\nretrieved_utc = "invented"\n' \
    >"$1/registries/sources/barrick.toml"
  printf 'url_prefix = "https://example.org/files/"\n\n[[source]]\nfile = "Barrick_Q2_2026_AISC.xlsx"\n' \
    >>"$1/registries/sources/barrick.toml"
  printf 'kind = "aisc_reconciliation"\nquarter = "2026Q2"\npath = "2026/q2/AISC_Q2_2026.xlsx"\n' \
    >>"$1/registries/sources/barrick.toml"
  printf 'url_basis = "W1 naming rule"\n' \
    >>"$1/registries/sources/barrick.toml"
  printf 'bytes = %s\nsha256 = "%s"\n' "$(size "$prior_aisc")" "$2" >>"$1/registries/sources/barrick.toml"
}

cases=0
failures=0
# check NAME DETAIL CONDITION...
check() {
  local name="$1" detail="$2"
  shift 2
  cases=$((cases + 1))
  if "$@"; then
    printf '{"case":"%s","ok":true}\n' "$name"
  else
    failures=$((failures + 1))
    python3 -I -c 'import json, sys; print(json.dumps(dict(case=sys.argv[1], ok=False, detail=sys.argv[2])))' "$name" "$detail"
  fi
}
# vintage WS STAMP [ARGS...]: runs the script; sets out, code, err
vintage() {
  local w="$1" stamp="$2"
  shift 2
  code=0
  out="$(FMINE_WORKSPACE="$w" FMINE_FETCH_BASE="file://$srv/" FMINE_FETCH_SLEEP=0 FMINE_INCOMING_STAMP="$stamp" \
    bash "$script" "$@" 2>"$scratch/err")" || code=$?
  err="$(cat "$scratch/err")"
}
has() { grep -qF -- "$2" "$1"; }
count() { grep -cF -- "$2" <<<"$1"; }

ws1="$scratch/ws1"
prior_sha="$(digest "$prior_aisc")"
registry "$ws1" "$prior_sha"
mkdir -p "$ws1/corpus"
cp "$prior_aisc" "$ws1/corpus/"
vintage "$ws1" t1 "${urls[@]}"
dir1="$ws1/corpus_of_input_docs/incoming/t1"
rows="$dir1/rows.toml"
happy() {
  [[ $code -eq 0 ]] && (($(count "$out" '"stage":"fetch"') == 2)) && (($(count "$out" '"stage":"oracle"') == 2)) &&
    has "$rows" 'file = "Barrick_Q3_2026_Mine_Stats.xlsx"' && has "$rows" 'file = "Barrick_Q3_2026_AISC.xlsx"' &&
    has "$rows" 'kind = "aisc_reconciliation"' && has "$rows" 'kind = "mine_stats"' &&
    has "$rows" 'path = "2026/q3/AISC_Q3_2026.xlsx"' && (($(grep -c 'quarter = "2026Q3"' "$rows") == 2)) &&
    has "$rows" "bytes = $(group "$(size "$aisc")")" &&
    has "$rows" "sha256 = \"$(digest "$aisc")\"" && has "$rows" 'url_basis = "fetched and verified ' &&
    has "$dir1/log.jsonl" '"stage": "oracle_sealed"' && [[ "$out" == *'"stage":"rows"'*'"count":2'* ]]
}
check happy_path "rows, oracle seal and log lines" happy

decoded_census() {
  python3 -I - "$dir1/oracle.jsonl" <<'PY'
import hashlib, json, pathlib, sys
rows = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines()]
census, = (row for row in rows if row.get("file") == "Barrick_Q3_2026_Mine_Stats.xlsx")
expected = dict(numeric=3, text=2, placeholder=2, error=1, visible=1, hidden=0,
                digest=hashlib.sha256(b"Ops &amp; QA\tA1\t1\nOps &amp; QA\tA2\t42\nOps &amp; QA\tA6\t3\n").hexdigest())
assert {field: census[field] for field in expected} == expected, census
PY
}
check oracle_reads_xml_values_once 'encoded numbers and rich-text placeholders match the sealed known answer' decoded_census

inline_identity_census() {
  python3 -IB - "$here/oracle" "$dir1" <<'PY'
import json, pathlib, sys
sys.path.insert(0, sys.argv[1])
import census2
import formats
import xl

directory = pathlib.Path(sys.argv[2])
rows = [json.loads(line) for line in (directory / "oracle.jsonl").read_text().splitlines()]
aisc, = (row for row in rows if row.get("file") == "Barrick_Q3_2026_AISC.xlsx")
assert aisc["aisc_identity_cells"] == [
    ["S", "B3", "tcc_footing"], ["S", "B4", "aisc_footing"], ["S", "B6", "cos_per_oz"],
    ["S", "B7", "tcc_per_oz"], ["S", "B8", "aisc_per_oz"],
], aisc
assert aisc["numeric"] == 7 and aisc["instances"] == 5
assert aisc["aisc_identity_states"] == [key + ["i", None] for key in aisc["aisc_identity_cells"]]
ledger, = (row for row in rows if "ledger" in row)
assert ledger["ledger"] == {"i": 5}, ledger

stats_path = directory / "fetched" / "Barrick_Q3_2026_Mine_Stats.xlsx"
assert xl.visible(stats_path) == ["Ops &amp; QA"]
stats = xl.load(stats_path)["Ops &amp; QA"]
assert stats["A3"] == stats["A4"] == "N/A"
assert stats["A5"] == "&#52;2"
assert census2.val(stats, "A5") == ("text", "&#52;2")
display = {}
formats.read_displayed(stats_path, False, display)
shown = {cell: value for (_, cell), value in display.items()}
assert census2.val(stats, "A2", shown) == ("num", 42)
assert census2.val(stats, "A8", shown) == ("text", "42")
PY
}
check inline_aisc_labels_preserve_exact_identities 'all five inline-table identity cells and verdicts reach the seal' inline_identity_census

vintage "$ws1" shifted-layout https://example.org/files/2027/q1/AISC_Q1_2027.xlsx https://example.org/files/2027/q2/AISC_Q2_2027.xlsx
shifted_layout() {
  [[ $code -eq 0 ]] || return 1
  python3 -I - "$ws1/corpus_of_input_docs/incoming/shifted-layout/oracle.jsonl" <<'PY'
import json, pathlib, sys

rows = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines()]
families = ["tcc_footing", "aisc_footing", "cos_per_oz", "tcc_per_oz", "aisc_per_oz"]
expected = {
    "Barrick_Q1_2027_AISC.xlsx": ["B203", "B204", "B206", "B207", "B208"],
    "Barrick_Q2_2027_AISC.xlsx": ["ZZ3", "ZZ4", "ZZ6", "ZZ7", "ZZ8"],
}
files = {row["file"]: row for row in rows if "file" in row}
assert files.keys() == expected.keys()
for file, cells in expected.items():
    expected_keys = [["S", cell, family] for cell, family in zip(cells, families)]
    assert files[file]["aisc_identity_cells"] == expected_keys, files[file]
    assert files[file]["numeric"] == 7 and files[file]["instances"] == 5
ledger, = (row for row in rows if "ledger" in row)
assert ledger["ledger"] == {"i": 10}, ledger
PY
}
check relocated_aisc_tables_preserve_identities "exit $code: $err" shifted_layout

# One known-answer table, repackaged without changing the numbers that appear on it.
mkdir -p "$srv/alias/2026/q3" "$srv/linked/2026/q3" "$srv/missing-part/2026/q3"
python3 -I - "$aisc" "$srv" <<'PY'
import pathlib, sys, zipfile
main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
with zipfile.ZipFile(sys.argv[1]) as workbook:
    original = {part: workbook.read(part).decode() for part in workbook.namelist()}
sheet_part = "xl/worksheets/sheet1.xml"
links = "xl/_rels/workbook.xml.rels"
for variant in ("alias", "linked", "missing-part"):
    parts = dict(original)
    parts["xl/workbook.xml"] = parts["xl/workbook.xml"].replace('name="S"', 'name="Q3 2026"')
    if variant == "alias":
        parts["xl/workbook.xml"] = parts["xl/workbook.xml"].replace('xmlns:r=', 'xmlns:link=').replace(
            'r:id="rId1"', "link:id='rId1'")
        parts[links] = parts[links].replace("worksheets/sheet1.xml", "worksheets/../../tables/costs.xml")
        parts["tables/costs.xml"] = parts.pop(sheet_part)
    if variant == "linked":
        header = ('<c r="B1" t="inlineStr"><is><r><t>Car</t></r><r><t>lin</t></r>'
                  '<rPh sb="0" eb="1"><t>annotation</t></rPh></is></c>')
        assert header in parts[sheet_part]
        parts[sheet_part] = parts[sheet_part].replace(header, '<c r="B1" t="s"><v>0</v></c>').replace(
            '<c r="B2"><v>&#50;</v></c>', '<c r="B2" s="1"><v>2.1</v></c>')
        parts[links] = parts[links].replace("</Relationships>",
            f'<Relationship Id="rIdStrings" Type="{rel}/sharedStrings" Target="parts/site&amp;names.xml"/>'
            '</Relationships>')
        parts["xl/parts/site&names.xml"] = f'<sst xmlns="{main}"><si><t>Carlin</t></si></sst>'
        parts["metadata/rounded.xml"] = (
            f'<styleSheet xmlns="{main}"><cellXfs count="2">'
            '<xf numFmtId="0"/><xf numFmtId="3"/></cellXfs></styleSheet>')
    if variant != "alias":
        parts[links] = parts[links].replace("</Relationships>",
            f'<Relationship Id="rIdStyles" Type="{rel}/styles" Target="/metadata/rounded.xml"/>'
            '</Relationships>')
    path = pathlib.Path(sys.argv[2]) / variant / "2026/q3/AISC_Q3_2026.xlsx"
    with zipfile.ZipFile(path, "w") as workbook:
        for part, body in parts.items():
            workbook.writestr(zipfile.ZipInfo(part, (1980, 1, 1, 0, 0, 0)), body)
PY

packaged_table() {
  [[ $code -eq 0 ]] || return 1
  python3 -I - "$ws1/corpus_of_input_docs/incoming/package-$1/oracle.jsonl" "$1" <<'PY'
import hashlib, json, pathlib, sys
records = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines()]
table, = (item for item in records if item.get("file") == "Barrick_Q3_2026_AISC.xlsx")
ledger, = (item for item in records if "ledger" in item)
values = ["2.1" if sys.argv[2] == "linked" else "2", "2", "2", "10", "200", "200", "200"]
listing = "".join(f"Q3 2026\tB{row}\t{value}\n" for row, value in enumerate(values, 2))
assert table["numeric"] == 7 and table["visible"] == 1 and table["text"] == 8, table
assert table["digest"] == hashlib.sha256(listing.encode()).hexdigest(), table
assert [(sheet, cell) for sheet, cell, _ in table["aisc_identity_cells"]] == [
    ("Q3 2026", f"B{row}") for row in (3, 4, 6, 7, 8)]
assert ledger["ledger"] == {"i": 5}, ledger
PY
}
for package_case in alias linked; do
  vintage "$ws1" "package-$package_case" "https://example.org/files/$package_case/2026/q3/AISC_Q3_2026.xlsx"
  check "workbook_package_$package_case" "exit $code: $err" packaged_table "$package_case"
done

vintage "$ws1" package-missing "https://example.org/files/missing-part/2026/q3/AISC_Q3_2026.xlsx"
missing_linked_styles_refused() {
  [[ $code -eq 2 && "$err" == *"missing workbook part"* && "$err" == *"metadata/rounded.xml"* &&
    ! -e "$ws1/corpus_of_input_docs/incoming/package-missing/log.jsonl" ]]
}
check missing_linked_styles_refused "exit $code: $err" missing_linked_styles_refused

damaged_url=https://example.org/files/incomplete/2026/q3/AISC_Q3_2026.xlsx
ws_refusal="$scratch/ws-table-refusal"
registry "$ws_refusal" "$prior_sha"
mkdir -p "$ws_refusal/corpus"
cp "$prior_aisc" "$ws_refusal/corpus/"
vintage "$ws_refusal" incomplete-layout "${urls[0]}" "$damaged_url"
incomplete_layout() {
  [[ $code -eq 0 && "$out" == *'"stage":"oracle_table_refusal"'*'"sheet":"Incomplete"'* ]] || return 1
  python3 -I - "$ws_refusal/corpus_of_input_docs/incoming/incomplete-layout/oracle.jsonl" <<'PY'
import json, pathlib, sys

records = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines()]
file = "Barrick_Q3_2026_AISC.xlsx"
aisc, = (item for item in records if item.get("file") == file)
assert aisc["numeric"] == 8 and aisc["visible"] == 2 and aisc["instances"] == 5
assert len(aisc["aisc_identity_cells"]) == 5
assert all(key[0] == "Q3 2026" for key in aisc["aisc_identity_cells"])
ledger, = (item for item in records if "ledger" in item)
prior = "Barrick_Q2_2026_AISC.xlsx"
assert ledger["aisc_table_refusal_files"] == [prior, file]
assert ledger["aisc_table_refusals"] == [
    {"file": prior, "sheet": "Q2 2026", "reason": "no cost-of-sales row on the release's own quarter sheet"},
    {"file": file, "sheet": "Incomplete", "reason": "no 'Total cash costs' row"},
]
PY
}
check incomplete_table_preserves_extraction_evidence "exit $code: $err" incomplete_layout

quoted_ws="$scratch/operator\"copy\\q"
registry "$quoted_ws" "$prior_sha"
mkdir -p "$quoted_ws/corpus"
cp "$prior_aisc" "$quoted_ws/corpus/"
vintage "$quoted_ws" quoted-workspace "${urls[@]}"
quoted_workspace_receipts() {
  [[ $code -eq 0 && "$out" == *'"stage":"oracle_ledger"'* ]] || return 1
  python3 -I - "$quoted_ws/corpus_of_input_docs/incoming/quoted-workspace" "$out" <<'PY'
import json, sys
from pathlib import Path
directory = Path(sys.argv[1])
rows = [json.loads(line) for line in (directory / "fetch.jsonl").read_text().splitlines()]
assert len(rows) == 2 and all(Path(row["path"]).is_file() for row in rows)
assert all(Path(row["path"]).parent == directory / "fetched" for row in rows)
fetches = [row for row in map(json.loads, sys.argv[2].splitlines()) if row["stage"] == "fetch"]
assert len(fetches) == 2 and all(Path(row["dir"]) == directory for row in fetches)
PY
}
check quoted_workspace_keeps_valid_json "exit $code: $err" quoted_workspace_receipts

ws_bad="$scratch/ws-changed-prior"
registry "$ws_bad" "$prior_sha"
mkdir -p "$ws_bad/corpus"
cp "$aisc" "$ws_bad/corpus/Barrick_Q2_2026_AISC.xlsx"
vintage "$ws_bad" changed "${urls[@]}"
changed_prior() {
  [[ $code -eq 2 && "$err" == *"registered workbook changed before the oracle read: Barrick_Q2_2026_AISC.xlsx"* ]] &&
    [[ ! -e "$ws_bad/corpus_of_input_docs/incoming/changed/oracle.jsonl" ]]
}
check changed_workbook_cannot_be_sealed "exit $code: $err" changed_prior

retrieval_bounds() {
  python3 -I - "$here/register_vintage.py" "$dir1" <<'PY'
import contextlib, datetime, io, json, os, runpy, sys
helper = runpy.run_path(sys.argv[1])
upper = helper["retrieval_upper"]
assert upper("2026-11-09T11:00:00Z") == "2026-11-09T11:00:00Z"
assert upper("2026-11-09T11:00:00.000000Z") == "2026-11-09T11:00:00Z"
assert upper("2026-12-31T23:59:59.000001Z") == "2027-01-01T00:00:00Z"
for bad in ("2026-11-09", "2026-11-09T11:00:00+01:00", "2026-02-30T11:00:00Z"):
    with contextlib.redirect_stderr(io.StringIO()):
        try:
            upper(bad)
        except SystemExit as e:
            assert e.code == 2
        else:
            raise AssertionError("accepted invalid retrieval time " + bad)
rows = open(os.path.join(sys.argv[2], "rows.toml")).read()
for raw in open(os.path.join(sys.argv[2], "fetch.jsonl")):
    utc = json.loads(raw)["utc"]
    bound = upper(utc)
    elapsed = datetime.datetime.fromisoformat(bound) - datetime.datetime.fromisoformat(utc)
    assert datetime.timedelta() <= elapsed < datetime.timedelta(seconds=1)
    assert 'retrieved_utc = "%s"' % bound in rows
    assert "# retrieved_utc " + utc in rows
PY
}
check source_retrieval_bounds "each fetched source retains its conservative retrieval time" retrieval_bounds

vintage "$ws1" t1 "${urls[@]}"
reuse() { [[ $code -eq 2 && "$err" == *"an incoming directory is never reused"* ]]; }
check reused_directory_refused "exit $code: $err" reuse

empty_claim="$ws1/corpus_of_input_docs/incoming/claimed-empty"
mkdir "$empty_claim"
vintage "$ws1" claimed-empty "${urls[@]}"
preserved_claim() {
  [[ $code -eq 2 && "$err" == *"an incoming directory is never reused"* && ! -e "$empty_claim/fetch.jsonl" ]]
}
check empty_directory_cannot_be_reclaimed "exit $code: $err" preserved_claim

ws2="$scratch/ws2"
registry "$ws2" "$(digest "$aisc")"
printf 'published_at = "2026-08-10"\npublished_at_basis = "different source"\n' \
  >>"$ws2/registries/sources/barrick.toml"
printf 'filing_pdf_url = "https://example.invalid/q2-fixture.pdf"\nfiling_pdf_sha256 = "%s"\nfiling_page = 1\n' "$zeros" \
  >>"$ws2/registries/sources/barrick.toml"
vintage "$ws2" t2 "${urls[@]}"
dir2="$ws2/corpus_of_input_docs/incoming/t2"
duplicate() {
  [[ $code -eq 0 && "$out" == *'"count":1'* && "$err" == *"already registered: Barrick_Q2_2026_AISC.xlsx"* ]] &&
    [[ "$out" == *'"file_name":"Barrick_Q3_2026_AISC.xlsx","quarter":"2026Q3","already_registered":true'* ]] &&
    ! has "$dir2/rows.toml" 'file = "Barrick_Q3_2026_AISC.xlsx"'
}
check registered_sha256_prints_no_row "exit $code" duplicate

vintage "$ws2" t3 --dry-run "${urls[@]}"
dry() {
  [[ $code -eq 0 && "$out" == *'"count":2'* ]] &&
    ! has "$ws2/corpus_of_input_docs/incoming/t3/rows.toml" 'published_at' &&
    ! has "$ws2/corpus_of_input_docs/incoming/t3/rows.toml" 'filing_'
}
check dry_run_prints_registered_row "exit $code" dry

ws3="$scratch/ws3"
registry "$ws3" "$zeros"
cat "$dir1/rows.toml" >>"$ws3/registries/sources/barrick.toml"
printf 'published_at = "2026-11-09"\npublished_at_basis = "invented release marker"\n' \
  >>"$ws3/registries/sources/barrick.toml"
printf 'filing_pdf_url = "https://example.invalid/q3-fixture.pdf"\nfiling_pdf_sha256 = "%s"\nfiling_page = 47\n' "$zeros" \
  >>"$ws3/registries/sources/barrick.toml"
vintage "$ws3" t4 --dry-run "${urls[@]}"
publication_evidence() {
  [[ $code -eq 0 ]] && python3 -I - "$ws3/corpus_of_input_docs/incoming/t4/rows.toml" <<'PY'
import sys
from pathlib import Path
_, stats, aisc = Path(sys.argv[1]).read_text().split("[[source]]")
assert "published_at" not in stats
assert "filing_" not in stats
assert 'published_at = "2026-11-09"\n' in aisc
assert 'published_at_basis = "invented release marker"\n' in aisc
assert 'filing_pdf_url = "https://example.invalid/q3-fixture.pdf"\n' in aisc
assert 'filing_pdf_sha256 = "' + "0" * 64 + '"\n' in aisc
assert "filing_page = 47\n" in aisc
PY
}
check dry_run_retains_reviewed_publication_evidence "exit $code: $err" publication_evidence

fake="$scratch/fake-fmine"
printf '#!/bin/sh\necho "{}"\n' >"$fake"
chmod +x "$fake"
printf '{"binary_sha256":"%s"}\n' "$zeros" >"$scratch/record-other.json"
printf '{"binary_sha256":"%s"}\n' "$(digest "$fake")" >"$scratch/record-fake.json"
# run WS DIR RECORD: --run 2026Q2 with the fake binary; sets out, code, err
run() {
  code=0
  out="$(FMINE_WORKSPACE="$1" FMINE_BIN="${4:-$fake}" FMINE_BLIND_RECORD="$3" VINTAGE_TEST_CASE="${5:-}" \
    VINTAGE_TEST_ORIGINAL_BIN="${4:-$fake}" \
    VINTAGE_TEST_DIR="$2" bash "$script" --run 2026Q2 "$2" \
    2>"$scratch/err")" || code=$?
  err="$(cat "$scratch/err")"
}
# DESIGN: exercise the shell and comparison boundary with invented CLI receipts. Real-workbook
# reproduction uses an unmodified native binary separately.
mkdir -p "$ws1/repro/barrick"
prior_epoch="$(printf 'Barrick_Q2_2026_AISC.xlsx\t%s\n' "$prior_sha" | python3 -I -c 'import hashlib, sys; print(hashlib.sha256(sys.stdin.buffer.read()).hexdigest())')"
cat >"$ws1/repro/barrick/expected.toml" <<EOF
schema = "fmine.expected_roots.v1"
issuer = "barrick"
through = "2026Q3"
[[expected]]
registry_epoch = "$prior_epoch"
state_root = "$zeros"
anchor_id = "anc_11111111111111111111111111111111"
[[expected]]
registry_epoch = "$prior_epoch"
state_root = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
anchor_id = "anc_22222222222222222222222222222222"
[[expected]]
registry_epoch = "$zeros"
state_root = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
anchor_id = "anc_33333333333333333333333333333333"
EOF
cp "$ws1/registries/sources/barrick.toml" "$scratch/historical.toml"
cat "$rows" >>"$ws1/registries/sources/barrick.toml"
mkdir -p "$ws_refusal/repro/barrick"
cp "$ws1/repro/barrick/expected.toml" "$ws_refusal/repro/barrick/"
if [[ -f "$ws_refusal/corpus_of_input_docs/incoming/incomplete-layout/rows.toml" ]]; then
  cat "$ws_refusal/corpus_of_input_docs/incoming/incomplete-layout/rows.toml" >>"$ws_refusal/registries/sources/barrick.toml"
fi
for pin_case in missing_pin invalid_pin; do
  mkdir -p "$scratch/$pin_case/registries/sources"
  cp "$ws1/registries/sources/barrick.toml" "$scratch/$pin_case/registries/sources/"
done
mkdir -p "$scratch/invalid_pin/repro/barrick"
sed 's/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/not-a-root/' \
  "$ws1/repro/barrick/expected.toml" >"$scratch/invalid_pin/repro/barrick/expected.toml"
run "$ws1" "$dir1" "$scratch/record-other.json"
other_binary() {
  [[ $code -eq 1 && "$err" == *"binary differs from the recorded blind binary"* ]] &&
    [[ ! -e "$dir1/run_all.json" && ! -e "$dir1/run_through.json" ]]
}
check other_binary_refused "exit $code: $err" other_binary

printf '{"binary_sha256":false}\n' >"$scratch/record-invalid.json"
run "$ws1" "$dir1" "$scratch/record-invalid.json"
invalid_binary_record() {
  [[ $code -eq 1 && "$err" == *"valid binary_sha256"* && ! -e "$dir1/run_through.json" ]]
}
check invalid_binary_record_refused_before_launch "exit $code: $err" invalid_binary_record

vintage "$ws1" t-empty-payload "${urls[@]}"
dir_empty_payload="$ws1/corpus_of_input_docs/incoming/t-empty-payload"
run "$ws1" "$dir_empty_payload" "$scratch/record-fake.json"
no_payload() {
  [[ $code -eq 1 && "$err" == *"has no payload"* && "$out" == *'"stage":"oracle_check"'* ]] &&
    [[ "$out" == *'"stage":"binary"'*'"equal":true'* ]] &&
    (($(grep -c '"stage":"fmine"' "$dir_empty_payload/log.jsonl") == 2))
}
check recorded_binary_runs_after_seal "exit $code: $err" no_payload

ws_partial="$scratch/ws-partial-seal"
mkdir -p "$ws_partial/registries/sources" "$ws_partial/repro/barrick"
cp "$ws1/registries/sources/barrick.toml" "$ws_partial/registries/sources/"
cp "$ws1/repro/barrick/expected.toml" "$ws_partial/repro/barrick/"
ws_pin_changed="$scratch/ws-pin-changed"
mkdir -p "$ws_pin_changed/registries/sources" "$ws_pin_changed/repro/barrick"
cp "$ws1/registries/sources/barrick.toml" "$ws_pin_changed/registries/sources/"
cp "$ws1/repro/barrick/expected.toml" "$ws_pin_changed/repro/barrick/"
ws_registry_changed="$scratch/ws-registry-changed"
mkdir -p "$ws_registry_changed/registries/sources" "$ws_registry_changed/repro/barrick"
cp "$ws1/registries/sources/barrick.toml" "$ws_registry_changed/registries/sources/"
cp "$ws1/repro/barrick/expected.toml" "$ws_registry_changed/repro/barrick/"
ws_stale="$scratch/ws-stale-seal"
registry "$ws_stale" "$(digest "$alternate_aisc")"
mkdir -p "$ws_stale/corpus"
cp "$alternate_aisc" "$ws_stale/corpus/Barrick_Q2_2026_AISC.xlsx"
receipt="$scratch/receipt-fmine"
cat >"$receipt" <<'PY'
#!/usr/bin/env python3
import hashlib
import json
import os
import pathlib
import sys
import tomllib

directory = pathlib.Path(os.environ["VINTAGE_TEST_DIR"])
case = os.environ["VINTAGE_TEST_CASE"]
through = sys.argv[sys.argv.index("--through") + 1] if "--through" in sys.argv else None
workspace = pathlib.Path(sys.argv[sys.argv.index("--workspace") + 1])
registered = tomllib.loads((workspace / "registries/sources/barrick.toml").read_text())["source"]
hashes = {pathlib.Path(row["path"]).name: row["sha256"]
          for row in map(json.loads, (directory / "fetch.jsonl").read_text().splitlines())}
census = [row for row in map(json.loads, (directory / "oracle.jsonl").read_text().splitlines())
          if "file" in row]
sources = []
for row in census:
    name = row["file"]
    fetched = name if "Mine_Stats" in name else "AISC_Q3_2026.xlsx"
    sources.append(dict(file=name, sha256=hashes[fetched], visible_sheets=row["visible"],
                        hidden_sheets=row["hidden"], numeric_cells=row["numeric"],
                        placeholder_cells=row["placeholder"], formula_error_cells=row["error"],
                        text_cells=row["text"], numeric_digest=row["digest"]))
if case == "wrong_hash":
    sources[0]["sha256"] = "0" * 64
if case == "wrong_census":
    sources[0]["numeric_cells"] += 1
if case == "wrong_new_digest":
    sources[0]["numeric_digest"] = "d" * 64
if case == "wrong_new_placeholder_count":
    sources[0]["placeholder_cells"] += 1
prior = {k: registered[0][k] for k in ("file", "sha256")}
# The historical fixture contains only Q2 2026!A1 = 3.
prior.update(visible_sheets=1, hidden_sheets=0, numeric_cells=1, placeholder_cells=0,
             formula_error_cells=0, text_cells=0,
             numeric_digest=hashlib.sha256(b"Q2 2026\tA1\t3\n").hexdigest())
if through and case == "historical_bounded_count":
    prior["numeric_cells"] = 2
if not through and case == "historical_expanded_digest":
    prior["numeric_digest"] = "d" * 64
if case == "historical_shared_error":
    prior["text_cells"] = 2
    prior["numeric_digest"] = "d" * 64
if through and case == "historical_boolean_count":
    prior["numeric_cells"] = True
if case == "unsealed_new":
    sources.append({k: registered[-1][k] for k in ("file", "sha256")})
sources = [prior] if through else [prior, *sources]
if through and case == "wrong_prior_source":
    prior["sha256"] = "1" * 64
if not through and case == "omitted_prior":
    sources.pop(0)
if not through and case == "duplicate_prior":
    sources.append(prior)
root = "b" * 64 if not through or case in ("wrong_prior_root", "historical_pin_changed") else "a" * 64
anchor = "anc_ffffffffffffffffffffffffffffffff" if through and case == "wrong_prior_anchor" else "anc_22222222222222222222222222222222"
if case == "wrong_bound":
    through = None
families = [("tcc_footing", 3), ("aisc_footing", 4), ("cos_per_oz", 6), ("tcc_per_oz", 7), ("aisc_per_oz", 8)]
instances = [dict(at=f'{prior["file"]}:S!B3', family="tcc_footing", state="i")]
if not through:
    aisc_sheet = "Q3 2026" if case.startswith("table_") else "S"
    instances += [dict(at=f"Barrick_Q3_2026_AISC.xlsx:{aisc_sheet}!B{row}", family=family, state="i")
                  for family, row in families]
    if case == "shifted_historical_identity":
        instances[0]["at"] = instances[0]["at"].replace("B3", "B4")
    if case == "missing_historical_identity":
        instances.pop(0)
    if case == "extra_historical_identity":
        instances.append(dict(instances[0], at=f'{prior["file"]}:S!C3'))
    if case == "unknown_identity_source":
        instances[0]["at"] = "Unregistered.xlsx:S!B3"
    if case == "invalid_identity_cell":
        instances[0]["at"] = f'{prior["file"]}:S!XFE1'
    if case == "historical_state_change":
        instances[0]["state"] = "iv"
if not through and case == "missing_identity":
    instances.pop()
if not through and case == "shifted_identity":
    instances[-1]["at"] = instances[-1]["at"].replace("!B", "!C")
if not through and case == "shifted_identity_row":
    instances[-1]["at"] = instances[-1]["at"].replace("!B8", "!B9")
if not through and case == "duplicate_identity":
    instances.append(instances[-1].copy())
reporting_cases = ("identity_reporting", "omitted_exception", "wrong_exception_state", "wrong_exception_hash",
                   "omitted_refusal", "wrong_refusal_cell")
group_cases = ("cited_groups", "legacy_groups", "legacy_missing_unpublished", "missing_unpublished_group", "wrong_unpublished_cell",
               "wrong_unpublished_count", "wrong_unpublished_selector", "duplicate_unpublished_cell",
               "mixed_group_counts")
if not through and case in reporting_cases + group_cases:
    instances[-1]["state"] = "iv"
    instances[-2]["state"] = "v"
if not through and case in group_cases:
    instances[-3]["state"] = "np"
states = ("i", "ii", "iii", "iv", "v", "np")
totals = {state: sum(row["state"] == state for row in instances) for state in states}
by_family = {family: dict(basis="synthetic", **{
    state: sum(row["family"] == family and row["state"] == state for row in instances)
    for state in states}) for family, _ in families}
exceptions = []
for instance in instances:
    if instance["state"] in ("ii", "iii", "iv"):
        file, locator = instance["at"].rsplit(":", 1)
        sheet, cell = locator.rsplit("!", 1)
        sha = next(row["sha256"] for row in registered if row["file"] == file)
        exceptions.append(dict(file=file, sheet=sheet, cell=cell, sha256=sha, subject="Carlin",
                               family=instance["family"], state=instance["state"]))
refusals = [f'{row["at"]}:{row["family"]}' for row in instances if row["state"] == "v"]
refused = [dict(count=len(refusals), instances=refusals, reason="test refusal", reason_code="test_reason")] if refusals else []
table_refusals = [dict(file=prior["file"], sheet="Q2 2026", reason="no cost-of-sales row on the release's own quarter sheet")]
if not through and not case.startswith("table_"):
    table_refusals.append(dict(file="Barrick_Q3_2026_AISC.xlsx", sheet="Q3 2026", reason="the release's own quarter sheet is missing"))
ledger = dict(totals=totals, instances=len(instances), by_family=by_family, exceptions=exceptions,
              refused=refused, table_refusals=table_refusals, unregistered_headers=[])
if not through and case in group_cases:
    unpublished = [f'{row["at"]}:{row["family"]}' for row in instances if row["state"] == "np"]
    ledger["not_published"] = [dict(count=len(unpublished), instances=unpublished,
                                    reason="total not published", reason_code="total_not_published")]
    if case not in ("legacy_groups", "legacy_missing_unpublished"):
        for key in ("refused", "not_published"):
            ledger[key][0]["count"] = dict(v=1, rule="ledger.instance_count", rules_version="m0-ledger/1",
                                          of=f"identity_ledger.{key}[0].instances")
    if case in ("missing_unpublished_group", "legacy_missing_unpublished"):
        del ledger["not_published"]
    if case == "wrong_unpublished_cell":
        unpublished[0] = refusals[0]
    if case == "wrong_unpublished_count":
        ledger["not_published"][0]["count"]["v"] += 1
    if case == "wrong_unpublished_selector":
        ledger["not_published"][0]["count"]["of"] = "identity_ledger.refused[0].instances"
    if case == "duplicate_unpublished_cell":
        unpublished.append(unpublished[0])
        ledger["not_published"][0]["count"]["v"] += 1
    if case == "mixed_group_counts":
        ledger["not_published"][0]["count"] = 1
if not through and case in ("table_match", "table_wrong_reason", "table_extra_file"):
    reason = "no 'Ounces sold' row" if case == "table_wrong_reason" else "no 'Total cash costs' row"
    table_refusals.append(dict(file="Barrick_Q3_2026_AISC.xlsx", sheet="Incomplete", reason=reason))
if not through and case in ("unexpected_refusal_clean", "table_extra_file"):
    file = prior["file"] if case == "table_extra_file" else "Barrick_Q3_2026_AISC.xlsx"
    ledger["table_refusals"].append(dict(file=file, sheet="S", reason="no 'Ounces sold' row"))
if through and case == "historical_table_omitted":
    table_refusals.clear()
if through and case == "historical_table_wrong_reason":
    table_refusals[0]["reason"] = "no 'Ounces sold' row"
if through and case == "historical_table_future_source":
    table_refusals.append(dict(file="Barrick_Q3_2026_AISC.xlsx", sheet="Q3 2026", reason="no 'Ounces sold' row"))
if not through and case == "omitted_exception":
    ledger["exceptions"] = []
if not through and case == "wrong_exception_state":
    exceptions[0]["state"] = "iii"
if not through and case == "wrong_exception_hash":
    exceptions[0]["sha256"] = prior["sha256"]
if not through and case == "omitted_refusal":
    ledger["refused"] = []
if not through and case == "wrong_refusal_cell":
    refusals[0] = refusals[0].replace("!B7:", "!B8:")
if case in ("cited_counts", "wrong_count_selector", "boolean_ledger_count", "wrong_family_count", "wrong_family_selector"):
    def cited(count, selector):
        return dict(v=count, rule="ledger.instance_count", rules_version="m0-ledger/1", of=selector)
    ledger["instances"] = cited(len(instances), "instances")
    ledger["totals"] = {state: cited(value, f"instances[state={state}]") for state, value in totals.items()}
    ledger["by_family"] = {family: dict(basis=counts["basis"], **{
        state: cited(counts[state], f"instances[family={family},state={state}]") for state in states})
        for family, counts in by_family.items()}
if not through and case == "wrong_count_selector":
    ledger["totals"]["ii"]["of"] = "instances[state=iii]"
if not through and case == "boolean_ledger_count":
    ledger["totals"]["ii"]["v"] = False
if not through and case == "wrong_ledger_count":
    ledger["instances"] += 1
if not through and case == "wrong_family_count":
    ledger["by_family"]["tcc_footing"]["i"]["v"] += 1
if not through and case == "wrong_family_selector":
    ledger["by_family"]["tcc_footing"]["ii"]["of"] = "instances[family=aisc_footing,state=ii]"
if case == "legacy_without_family_counts":
    del ledger["by_family"]
payload = dict(issuer="barrick", lane="public", through=through, sources=sources,
               state_root=root, anchor_id=anchor, identity_ledger=ledger, instances=instances)
if case != "legacy_without_extraction_summary":
    counts = ("visible_sheets", "numeric_cells", "placeholder_cells", "formula_error_cells", "text_cells")
    payload["extraction"] = dict(workbooks=len(sources), **{
        field: sum(source.get(field, 0) for source in sources) for field in counts
    })
    if through and case == "wrong_bounded_extraction_summary":
        payload["extraction"]["numeric_cells"] = 0
    if not through and case == "wrong_expanded_extraction_summary":
        payload["extraction"]["workbooks"] = 2
    if through and case == "boolean_extraction_count":
        payload["extraction"]["numeric_cells"] = True
    if case.startswith("cited_census"):
        def cited_count(value, rule, selector):
            return dict(v=value, rule=rule, rules_version="m0-ledger/1", of=selector)

        registry_sizes = {row["file"]: row["bytes"] for row in registered}
        for source in sources:
            selector = f"file:{source['file']}@{source['sha256']}"
            source["bytes"] = cited_count(registry_sizes[source["file"]], "registry.bytes", selector)
            for field in (*counts, "hidden_sheets"):
                source[field] = cited_count(source[field], "io.census." + field, selector)
        for field, value in payload["extraction"].items():
            rule = "registry.workbook_count" if field == "workbooks" else "io.census." + field
            payload["extraction"][field] = cited_count(value, rule, "sources")
        if not through and case == "cited_census_wrong_bytes":
            sources[1]["bytes"]["v"] += 1
        if not through and case == "cited_census_wrong_file":
            sources[1]["hidden_sheets"]["of"] = sources[0]["hidden_sheets"]["of"]
        if through and case == "cited_census_wrong_total_scope":
            payload["extraction"]["numeric_cells"]["of"] = prior["numeric_cells"]["of"]
        if through and case == "cited_census_mixed_formats":
            payload["extraction"]["numeric_cells"] = payload["extraction"]["numeric_cells"]["v"]
if not through and case == "unlisted_identities":
    del payload["instances"]
if not through and case in ("comparatives", "unbound_comparative", "mixed_current_vintage"):
    def assertion(source, cell, displayed):
        return dict(sha256=source["sha256"], at=source["file"] + ":QTD!" + cell,
                    vintage=source["quarter"], period="2026Q1", subject="Carlin",
                    value=dict(kind="number", stored=displayed, displayed=displayed))
    before = assertion(registered[0], "G9", "105")
    previous = assertion(registered[0], "H9", "109")
    current = [assertion(registered[2], "I9", "111"), assertion(registered[2], "J9", "112")]
    if case == "unbound_comparative":
        before["sha256"] = registered[2]["sha256"]
    if case == "mixed_current_vintage":
        current[1] = previous
    old = dict(first=[before], previous=[], current=[before],
               against_first=dict(state="conflict"), against_previous=None)
    new = dict(first=[before], previous=[previous], current=current,
               against_first=dict(state="conflict"), against_previous=dict(state="not_comparable"))
    payload["issuer_consistency"] = {
        "aisc_vintages": dict(scope="aisc", rules_version="public-vintages/2", items=[old, new],
            by_vintage={"2026Q3": dict(appearances=4, comparisons=3,
                by_state={"unchanged":2, "conflict":1, "first_registered":1})}),
        "mine_stats_vintages": dict(scope="mine_stats", rules_version="public-vintages/2", items=[],
            by_vintage={"2026Q3": dict(appearances=7, comparisons=5,
                by_state={"unchanged":5, "first_registered":2})}),
    }
exit_code = False if not through and case == "boolean_receipt_exit" else 0
flags = dict(reserve_disclosure_claim=False, execution_authorized=False,
             geotechnical_signoff=False, regulatory_compliance_claim=False)
envelope = dict(schema_version="fmine.env.v1", verb="assure public", status="ok", exit_code=exit_code,
                certificate=root, anchor_id=anchor, flags=flags, refusal=None, payload=payload)
if through and case == "authority_grant":
    flags["execution_authorized"] = True
if not through and case == "numeric_flag":
    flags["reserve_disclosure_claim"] = 0
if through and case == "missing_flag":
    del flags["geotechnical_signoff"]
if not through and case == "extra_flag":
    flags["unexpected"] = False
if not through and case == "wrong_verb":
    envelope["verb"] = "check tables"
if through and case == "wrong_schema":
    envelope["schema_version"] = "fmine.env.v2"
if not through and case == "simultaneous_refusal":
    envelope["refusal"] = {"code": "FMINE-REF-506"}
encoded = json.dumps(envelope)
if not through and case == "duplicate_flag":
    key = '"regulatory_compliance_claim": '
    assert encoded.count(key) == 1
    encoded = encoded.replace(key, key + "true, " + key)
print(encoded)
if not through and case == "registry_changed":
    source = workspace / "registries/sources/barrick.toml"
    source.write_text(source.read_text().replace("2026/q2/AISC_Q2_2026.xlsx", "2026/archive/AISC_Q2_2026.xlsx"))
if through and case == "original_binary_replaced":
    # Replace only this test's copy of the requested executable, after the through invocation began.
    pathlib.Path(os.environ["VINTAGE_TEST_ORIGINAL_BIN"]).write_text("#!/bin/sh\nexit 7\n")
if through and case == "historical_pin_changed":
    pins = workspace / "repro/barrick/expected.toml"
    pins.write_text(pins.read_text().replace('state_root = "' + "a" * 64, 'state_root = "' + root))
if (through and case == "retained_binary_changed") or (not through and case == "expanded_binary_changed"):
    with pathlib.Path(sys.argv[0]).open("a") as executable:
        executable.write("\n# changed test executable\n")
sys.exit(7 if case == "child_failed" else 0)
PY
chmod +x "$receipt"
printf '{"binary_sha256":"%s"}\n' "$(digest "$receipt")" >"$scratch/record-receipt.json"
rehearse() {
  local scenario="$1" seal_ws="$ws1" run_ws="$ws1" selected_bin="$receipt"
  local inputs=("${urls[@]}")
  if [[ $scenario == partial_seal ]]; then
    seal_ws="$ws_partial"
    run_ws="$ws_partial"
  elif [[ $scenario == stale_prior_seal ]]; then
    seal_ws="$ws_stale"
  elif [[ $scenario == missing_pin || $scenario == invalid_pin ]]; then
    run_ws="$scratch/$scenario"
  elif [[ $scenario == historical_pin_changed ]]; then
    run_ws="$ws_pin_changed"
  elif [[ $scenario == registry_changed ]]; then
    run_ws="$ws_registry_changed"
  elif [[ $scenario == original_binary_replaced ]]; then
    selected_bin="$scratch/replaced-fmine"
    cp -p "$receipt" "$selected_bin" || return 1
  elif [[ $scenario == quoted_binary ]]; then
    selected_bin="$scratch/fmine\"copy\\q"
    cp -p "$receipt" "$selected_bin" || return 1
  elif [[ $scenario == unsealed_new ]]; then
    cp "$aisc" "$ws1/corpus/Barrick_Q3_2026_AISC.xlsx"
    inputs=("${urls[0]}")
  elif [[ $scenario == table_* ]]; then
    seal_ws="$ws_refusal"
    run_ws="$ws_refusal"
    inputs=("${urls[0]}" "$damaged_url")
  fi
  rehearsal_dir="$seal_ws/corpus_of_input_docs/incoming/case-$scenario"
  vintage "$seal_ws" "case-$scenario" "${inputs[@]}"
  [[ $code -eq 0 ]] || return 1
  run "$run_ws" "$rehearsal_dir" "$scratch/record-receipt.json" "$selected_bin" "$scenario"
}
rehearse table_match
matched_table_refusal() {
  [[ $code -eq 0 && "$out" == *'"stage":"aisc_table_refusal_coverage"'*'"equal":true'* &&
    "$out" == *'"stage":"diff"'*'"aisc_identity_population_equal":true'* ]]
}
check incomplete_table_refusal_matches "exit $code: $err" matched_table_refusal

table_refusal_scopes() {
  python3 -IB - "$here" <<'PY'
import contextlib, io, sys
sys.path.insert(0, sys.argv[1])
from register_vintage import sealed_population, table_refusal_coverage

first = {"file": "one.xlsx", "sheet": "Q1", "reason": "missing label"}
extra = {"file": "two.xlsx", "sheet": "Q2", "reason": "missing header"}
scope = ["one.xlsx", "two.xlsx"]
files = set(scope)
with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
    assert table_refusal_coverage(None, [extra], files) == (None, None)
    assert table_refusal_coverage([first], [first, extra], files) == (True, "refusals_only")
    assert table_refusal_coverage([], [], files, scope) == (True, "all_workbooks")
    assert table_refusal_coverage([], [extra], files, scope) == (False, "all_workbooks")
    assert table_refusal_coverage([first], [first, extra], files, scope) == (False, "all_workbooks")
    try:
        table_refusal_coverage([first], [first], files, scope[:1])
    except SystemExit as failure:
        assert failure.code == 1
    else:
        raise AssertionError("a partial workbook list cannot claim complete coverage")

    registry = [dict(file=name, sha256=digest * 64, quarter=quarter, kind="aisc_reconciliation")
                for name, digest, quarter in [(scope[0], "a", "2026Q1"), (scope[1], "b", "2026Q2")]]
    baseline = {"files": scope, "ledger": {}, "source_sha256": {r["file"]: r["sha256"] for r in registry}}
    new_source = dict(file=scope[1], sha256="b" * 64, digest="c" * 64, visible=1, hidden=0, numeric=1,
                      placeholder=0, error=0, text=0)
    for invalid in (dict(aisc_table_refusal_files=None, aisc_table_refusals=[]),
                    dict(aisc_table_refusal_files=scope[:1], aisc_table_refusals=[]),
                    dict(aisc_table_refusal_files=scope)):
        try:
            sealed_population([new_source, dict(baseline, **invalid)], registry, "2026Q1")
        except SystemExit as failure:
            assert failure.code == 1
        else:
            raise AssertionError("invalid modern refusal metadata must fail preflight")
    sealed_population([new_source, baseline], registry, "2026Q1")
PY
}
check table_refusal_scope_is_explicit 'complete, partial and unknown coverage are distinct' table_refusal_scopes

wrong_table_refusal() {
  [[ $code -eq 1 && "$err" == *"table refusals disagree"* && "$out" == *'"aisc_table_refusal_coverage_equal":false'* ]]
}
for scenario in table_missing table_wrong_reason unexpected_refusal_clean table_extra_file; do
  rehearse "$scenario"
  check "$scenario" "exit $code: $err" wrong_table_refusal
done

historical_table_refusal_disagrees() {
  [[ $code -eq 1 && "$err" == *"historical AISC table refusals disagree"* &&
    "$out" == *'"aisc_table_refusal_coverage_equal":true'* &&
    "$out" == *'"historical_aisc_table_refusal_coverage_equal":false'* ]]
}
for scenario in historical_table_omitted historical_table_wrong_reason; do
  rehearse "$scenario"
  check "$scenario" "exit $code: $err" historical_table_refusal_disagrees
done

rehearse historical_table_future_source
historical_table_source_is_bounded() {
  [[ $code -eq 1 && "$err" == *"invalid through AISC table refusal record"* && "$out" != *'"stage":"diff"'* ]]
}
check historical_table_future_source_refused "exit $code: $err" historical_table_source_is_bounded

historical_census_disagrees() {
  [[ $code -eq 1 && "$err" == *"historical workbook extraction census"* &&
    "$out" == *'"stage":"historical_census","file":"Barrick_Q2_2026_AISC.xlsx","through_equal":'"$1"',"all_equal":'"$2"* &&
    "$out" == *'"historical_census_equal":false'* ]]
}
rehearse historical_bounded_count
check wrong_historical_bounded_count_refused "exit $code: $err" historical_census_disagrees false true
rehearse historical_expanded_digest
check wrong_historical_expanded_digest_refused "exit $code: $err" historical_census_disagrees true false
rehearse historical_shared_error
check shared_historical_census_error_refused "exit $code: $err" historical_census_disagrees false false
rehearse historical_boolean_count
check boolean_historical_count_refused "exit $code: $err" historical_census_disagrees false true

extraction_summary_disagrees() {
  [[ $code -eq 1 && "$err" == *"extraction totals disagree"* &&
    "$out" == *'"stage":"extraction_total_difference","mode":"'"$1"'","field":"'"$2"'"'* &&
    "$out" == *'"new_numeric_cells":{"expected":10,"verified":10,"unverified":0}'* ]]
}
rehearse wrong_bounded_extraction_summary
check bounded_extraction_summary_disagrees "exit $code: $err" extraction_summary_disagrees through numeric_cells
rehearse wrong_expanded_extraction_summary
check expanded_extraction_summary_disagrees "exit $code: $err" extraction_summary_disagrees all workbooks
rehearse boolean_extraction_count
check boolean_extraction_count_refused "exit $code: $err" extraction_summary_disagrees through numeric_cells
rehearse legacy_without_extraction_summary
legacy_extraction_summary_unreported() {
  [[ $code -eq 0 && "$out" == *'"extraction_totals_equal":{"through":null,"all":null}'* &&
    "$out" == *'"new_numeric_cells":{"expected":10,"verified":10,"unverified":0}'* ]]
}
check legacy_extraction_summary_unreported "exit $code: $err" legacy_extraction_summary_unreported

rehearse cited_census
cited_census_matches() {
  [[ $code -eq 0 && "$out" == *'"historical_census_equal":true'* &&
    "$out" == *'"extraction_totals_equal":{"through":true,"all":true}'* &&
    "$out" == *'"new_numeric_cells":{"expected":10,"verified":10,"unverified":0}'* ]]
}
check cited_census_reaches_release_diff "exit $code: $err" cited_census_matches

cited_census_disagrees() {
  [[ $code -eq 1 && "$out" == *'"census_equal":false,"source_bytes_equal":true'* &&
    "$out" == *'"new_numeric_cells":{"expected":10,"verified":10,"unverified":0}'* ]]
}
for census_case in cited_census_wrong_bytes cited_census_wrong_file; do
  rehearse "$census_case"
  check "$census_case" "exit $code: $err" cited_census_disagrees
done
for census_case in cited_census_wrong_total_scope cited_census_mixed_formats; do
  rehearse "$census_case"
  check "$census_case" "exit $code: $err" extraction_summary_disagrees through numeric_cells
done

# Exercise the predeclared-release path on the same known-answer files. A changed selector,
# new schema, wrong quarter or substituted reader must be refused before invoking the importer.
trial_dir="$ws1/corpus_of_input_docs/incoming/frozen-trial"
vintage "$ws1" frozen-trial "${urls[@]}"
python3 -I - "$scratch" "$here" "$receipt" <<'PY_TRIAL'
import hashlib, json, pathlib, sys
scratch, scripts, binary = map(pathlib.Path, sys.argv[1:])
sys.path.insert(0, str(scripts))
from register_vintage import protocol_digest
base = (scratch / "historical.toml").read_bytes()
record = dict(schema="fmine.blind_vintage.v1", historical_through="2026Q2", target_quarter="2026Q3",
              binary_sha256=hashlib.sha256(binary.read_bytes()).hexdigest(), protocol_sha256=protocol_digest(),
              historical_root="a"*64, historical_anchor="anc_"+"2"*32, base_registry_bytes=len(base),
              base_registry_sha256=hashlib.sha256(base).hexdigest())
for variant, changes in (("valid", {}), ("reader", {"protocol_sha256":"0"*64}),
                         ("target", {"target_quarter":"2026Q4"})):
    (scratch / ("trial-"+variant+".json")).write_text(json.dumps({**record, **changes}))
PY_TRIAL
trial_refused() { [[ $code -eq 1 && ! -e "$trial_dir/run_through.json" ]]; }
for variant in reader target; do
  run "$ws1" "$trial_dir" "$scratch/trial-$variant.json" "$receipt"
  check "trial_refuses_changed_$variant" "exit $code: $err" trial_refused
done
trial_ws="$scratch/trial-ws"
mkdir -p "$trial_ws/registries/sources" "$trial_ws/repro/barrick"
cp "$ws1/repro/barrick/expected.toml" "$trial_ws/repro/barrick/"
trial_registry="$trial_ws/registries/sources/barrick.toml"
for variant in historical_metadata selector unknown_source_key; do
  cp "$ws1/registries/sources/barrick.toml" "$trial_registry"
  case "$variant" in
    historical_metadata) sed 's/W1 naming rule/changed basis/' "$ws1/registries/sources/barrick.toml" >"$trial_registry" ;;
    selector) printf '\n[[subject]]\nalias = "invented"\n' >>"$trial_registry" ;;
    unknown_source_key) printf '\nfuture_field = 12\n' >>"$trial_registry" ;;
  esac
  run "$trial_ws" "$trial_dir" "$scratch/trial-valid.json" "$receipt"
  check "trial_refuses_changed_$variant" "exit $code: $err" trial_refused
done
run "$ws1" "$trial_dir" "$scratch/trial-valid.json" "$receipt"
matches_trial() {
  [[ $code -eq 0 && "$out" == *'"stage":"trial_comparison"'* &&
    "$out" == *\"trial_sha256\":\"$(digest "$scratch/trial-valid.json")\"* && "$out" == *'"trial_target":"2026Q3"'* ]]
}
check prospective_trial_replays_the_predeclared_release "exit $code: $err" matches_trial

rehearse positive
matching_receipts() {
  [[ $code -eq 0 && "$out" == *'"stage":"diff"'*'"census_equal":true,"source_bytes_equal":true'* &&
    "$out" == *'"historical_census_equal":true'* &&
    "$out" == *'"extraction_totals_equal":{"through":true,"all":true}'* &&
    "$out" == *'"new_numeric_cells":{"expected":10,"verified":10,"unverified":0}'* &&
    "$out" == *'"historical_pin_equal":true'* && "$out" == *'"receipt_bytes_equal":true'* &&
    "$out" == *'"registry_bytes_equal":true'* &&
    "$out" == *'"stage":"diff"'*"\"binary_sha256\":\"$(digest "$receipt")\""* &&
    "$out" == *'"expected":5,"observed":5,"equal":true'* &&
    "$out" == *'"aisc_table_refusal_coverage_equal":true,"aisc_table_refusal_scope":"all_workbooks"'* &&
    "$out" == *'"historical_aisc_table_refusal_coverage_equal":true,"historical_aisc_table_refusal_scope":"all_workbooks"'* &&
    "$out" == *'"aisc_identity_population_equal":true'* ]]
}
check matching_receipts_accepted "exit $code: $err" matching_receipts
dir_ok="$ws1/corpus_of_input_docs/incoming/case-positive"

historical_census_preflight() {
  python3 -IB - "$here" "$ws1" "$dir_ok" <<'PY'
import pathlib, sys
sys.path.insert(0, sys.argv[1])
from register_vintage import jsonl, registry, sealed_population

_, rows, _ = registry(sys.argv[2])
oracle = jsonl(pathlib.Path(sys.argv[3]) / "oracle.jsonl")
ledger = oracle[-1]
name = "Barrick_Q2_2026_AISC.xlsx"
prior = ledger["historical_census"][name]
assert set(ledger["historical_census"]) == {name}, ledger
assert prior["numeric"] == 1, prior
for bad in (None, {}, {name: prior, "Barrick_Q3_2026_AISC.xlsx": prior},
            {name: dict(prior, numeric=True)}, {name: dict(prior, digest="unbound")}):
    try:
        sealed_population([*oracle[:-1], dict(ledger, historical_census=bad)], rows, "2026Q2")
    except SystemExit as failure:
        assert failure.code == 1, failure
    else:
        raise AssertionError(f"accepted an incomplete or invalid historical census: {bad!r}")
PY
}
check incomplete_historical_seal_refused 'a declared census must cover exactly the historical population with valid counts and digests' historical_census_preflight

new_census_preflight() {
  python3 -IB - "$here" "$ws1" "$dir_ok" <<'PY'
import pathlib, sys
sys.path.insert(0, sys.argv[1])
from register_vintage import jsonl, registry, sealed_population

_, rows, _ = registry(sys.argv[2])
first, *rest = jsonl(pathlib.Path(sys.argv[3]) / "oracle.jsonl")
partial = {k: v for k, v in first.items() if k != "aisc_identity_states"}
for bad in (dict(first, numeric=-1), dict(first, numeric=True), dict(first, digest=None), partial):
    try:
        sealed_population([bad, *rest], rows, "2026Q2")
    except SystemExit as failure:
        assert failure.code == 1, failure
    else:
        raise AssertionError(f"accepted an invalid extraction census: {bad!r}")
PY
}
check invalid_new_census_refused 'the sealed denominator requires valid counts and digests' new_census_preflight

legacy_comparatives() {
  python3 -I -c 'import sys, json
rows = [event for event in map(json.loads, sys.stdin) if event["stage"] == "release_comparisons"]
assert {event["scope"] for event in rows} == {"mine_stats", "aisc"}
assert all(event["status"] == "not_reported" and event["counts"] is None
           and event["listed_findings"] is None for event in rows)' <<<"$out"
}
check older_receipt_marks_comparisons_unreported "exit $code: $err" legacy_comparatives

rehearse comparatives
new_release_findings() {
  [[ $code -eq 0 ]] || return 1
  python3 -I -c 'import sys, json
events = list(map(json.loads, sys.stdin))
finding, = [event for event in events if event["stage"] == "release_finding"]
assert finding["scope"] == "aisc" and finding["release"] == "2026Q3"
assert finding["against_first"]["state"] == "conflict"
assert finding["against_previous"]["state"] == "not_comparable"
assert finding["first"][0]["value"]["displayed"] == "105"
assert finding["previous"][0]["value"]["displayed"] == "109"
assert [claim["at"].split("!")[1] for claim in finding["current"]] == ["I9", "J9"]
summaries = {event["scope"]: event for event in events if event["stage"] == "release_comparisons"}
assert summaries["aisc"]["counts"]["comparisons"] == 3 and summaries["aisc"]["listed_findings"] == 1
assert summaries["mine_stats"]["counts"]["by_state"]["unchanged"] == 5
assert summaries["mine_stats"]["listed_findings"] == 0' <<<"$out"
}
check new_release_preserves_earliest_previous_and_all_current_assertions "exit $code: $err" new_release_findings

rehearse unbound_comparative
unbound_comparative() {
  [[ $code -eq 1 && "$err" == *"unbound first citation"* && "$out" != *'"stage":"release_finding"'* ]]
}
check comparative_refuses_digest_from_another_workbook "exit $code: $err" unbound_comparative

rehearse mixed_current_vintage
mixed_current_vintage() {
  [[ $code -eq 1 && "$err" == *"unbound current citation"* && "$out" != *'"stage":"release_finding"'* ]]
}
check comparative_refuses_another_vintage_as_current "exit $code: $err" mixed_current_vintage

rehearse missing_identity
missing_identity() {
  [[ $code -eq 1 && "$err" == *"AISC identity population disagrees"* &&
    "$out" == *'"family":"aisc_per_oz","difference":"missing","count":1'* &&
    "$out" == *'"expected":5,"observed":4,"equal":false'* ]]
}
check missing_aisc_identity_refused "exit $code: $err" missing_identity

rehearse shifted_identity
shifted_identity() {
  [[ $code -eq 1 && "$err" == *"AISC identity population disagrees"* &&
    "$out" == *'"cell":"B8","family":"aisc_per_oz","difference":"missing"'* &&
    "$out" == *'"cell":"C8","family":"aisc_per_oz","difference":"unexpected"'* &&
    "$out" == *'"expected":5,"observed":5,"equal":false'* &&
    "$out" == *'"aisc_identity_population_equal":false'* ]]
}
check same_count_wrong_aisc_column_refused "exit $code: $err" shifted_identity

rehearse shifted_identity_row
shifted_identity_row() {
  [[ $code -eq 1 && "$err" == *"AISC identity population disagrees"* &&
    "$out" == *'"cell":"B8","family":"aisc_per_oz","difference":"missing"'* &&
    "$out" == *'"cell":"B9","family":"aisc_per_oz","difference":"unexpected"'* &&
    "$out" == *'"scope":"cell","expected":5,"observed":5,"equal":false'* &&
    "$out" == *'"aisc_identity_population_equal":false'* ]]
}
check same_count_wrong_aisc_row_refused "exit $code: $err" shifted_identity_row

rehearse duplicate_identity
duplicate_identity() {
  [[ $code -eq 1 && "$err" == *"AISC identity population disagrees"* &&
    "$out" == *'"cell":"B8","family":"aisc_per_oz","difference":"unexpected","count":1'* &&
    "$out" == *'"expected":5,"observed":6,"equal":false'* ]]
}
check duplicate_aisc_identity_refused "exit $code: $err" duplicate_identity

rehearse unlisted_identities
unlisted_identities() {
  [[ $code -eq 1 && "$err" == *"expanded receipt does not list the AISC identities"* ]]
}
check unlisted_aisc_population_refused "exit $code: $err" unlisted_identities

aisc_seal_formats() {
  python3 -B - "$here" "$dir_ok/oracle.jsonl" <<'PY'
import contextlib, io, json, sys
sys.path.insert(0, sys.argv[1])
import register_vintage
name = "Barrick_Q3_2026_AISC.xlsx"
source = next(row for row in register_vintage.jsonl(sys.argv[2]) if row.get("file") == name)
assert source["aisc_identity_cells"] == [
    ["S", "B3", "tcc_footing"], ["S", "B4", "aisc_footing"], ["S", "B6", "cos_per_oz"],
    ["S", "B7", "tcc_per_oz"], ["S", "B8", "aisc_per_oz"],
]
registered = [{"file": name, "kind": "aisc_reconciliation"}]
states = source["aisc_identity_states"]
digests = {name: source["sha256"]}
for invalid in (None, states[:-1], states + states[:1], [*states[:-1], states[0]],
                [*states[:-1], states[-1][:3] + ["unknown", None]],
                [*states[:-1], states[-1][:3] + ["v", None]]):
    with contextlib.redirect_stderr(io.StringIO()) as error:
        try:
            register_vintage.check_sealed_states(dict(source, aisc_identity_states=invalid))
        except SystemExit as failure:
            assert failure.code == 1 and "invalid sealed AISC identity states" in error.getvalue()
        else:
            raise AssertionError("malformed state seal passed")

# DESIGN. Exchange two states without changing totals, then reverse the receipt order.
states[2] = states[2][:3] + ["v", "attributable share needed"]
register_vintage.check_sealed_states(source)
submitted = [dict(at=f"{name}:{sheet}!{cell}", family=family, state=state)
             for sheet, cell, family, state, _ in states]
submitted[0]["state"], submitted[2]["state"] = "v", "i"
with contextlib.redirect_stdout(io.StringIO()) as output:
    assert register_vintage.compare_states([source], [], submitted[::-1], digests) == (
        0, dict(compared=5, agreed=3, different=2))
first, last = map(json.loads, output.getvalue().splitlines())
assert first == dict(stage="aisc_state_difference", file=name, sha256=digests[name], sheet="S", cell="B3",
                     family="tcc_footing", reader="i", reader_refusal=None, importer="v")
assert last == dict(stage="aisc_state_difference", file=name, sha256=digests[name], sheet="S", cell="B6",
                    family="cos_per_oz", reader="v", reader_refusal="attributable share needed", importer="i")
del source["aisc_identity_states"]
assert register_vintage.compare_states([source], [], submitted, digests) == (0, None)
shifted_rows = {(name, sheet, "B9" if cell == "B8" else cell, family): 1
                for sheet, cell, family in source["aisc_identity_cells"]}
bad_cells = dict(source, aisc_identity_cells=[["S", "XFE1", "tcc_footing"]])
error = io.StringIO()
with contextlib.redirect_stderr(error):
    try:
        register_vintage.identity_coverage(shifted_rows, [bad_cells], registered)
    except SystemExit as failure:
        assert failure.code == 1
    else:
        raise AssertionError("malformed exact key must refuse even with valid legacy keys")
assert "invalid sealed AISC identity keys" in error.getvalue()

del source["aisc_identity_cells"]
output = io.StringIO()
with contextlib.redirect_stdout(output):
    equal = register_vintage.identity_coverage(shifted_rows, [source], registered)
assert equal is True
assert json.loads(output.getvalue()) == dict(stage="aisc_identity_coverage", file=name, status="compared",
                                             scope="column", expected=5, observed=5, equal=True)

del source["aisc_identities"]
output = io.StringIO()
with contextlib.redirect_stdout(output):
    equal = register_vintage.identity_coverage({}, [source], registered)
assert equal is None
assert json.loads(output.getvalue()) == dict(stage="aisc_identity_coverage", file=name, status="not_sealed", equal=None)
PY
}
check aisc_seal_formats_preserve_evidence_scope 'new seals bind exact cells and older seals report only their original scope' aisc_seal_formats

rehearse quoted_binary
quoted_binary_receipt() {
  [[ $code -eq 0 && "$out" == *'"receipt_bytes_equal":true'* ]] || return 1
  python3 -I - "$scratch/fmine\"copy\\q" "$out" <<'PY'
import json, sys
binary, = (row for row in map(json.loads, sys.argv[2].splitlines()) if row["stage"] == "binary")
assert binary["path"] == sys.argv[1] and binary["equal"]
PY
}
check quoted_binary_keeps_valid_json "exit $code: $err" quoted_binary_receipt

invocation_log_refused() {
  local variant="$1" copy="$scratch/log-$1" diagnostic="invocation log"
  local expected=()
  mkdir -p "$copy/run-binary" || return 1
  cp "$dir_ok/oracle.jsonl" "$dir_ok/run_through.json" "$dir_ok/run_all.json" "$copy/" || return 1
  cp "$dir_ok/run-binary/fmine" "$copy/run-binary/" || return 1
  local log="$dir_ok/log.jsonl"
  case "$variant" in
    absent) grep '"stage": "oracle_sealed"' "$log" ;;
    failed) sed 's/"stage":"fmine_exit","mode":"all","exit":0/"stage":"fmine_exit","mode":"all","exit":7/' "$log" ;;
    reordered) awk 'NR == 3 { exit_event = $0; next } { print } NR == 4 { print exit_event }' "$log" ;;
    bad_time) sed '/"stage":"fmine","mode":"all"/s/"utc":"[^"]*"/"utc":"z"/' "$log" ;;
    boolean_exit) sed 's/"stage":"fmine_exit","mode":"all","exit":0/"stage":"fmine_exit","mode":"all","exit":false/' "$log" ;;
    mismatched_preflight) sed '/"stage":"fmine","mode":"all"/s/"intact":true/"intact":false/' "$log" ;;
    missing_receipt_digest) sed '/"stage":"fmine_exit","mode":"all"/s/,"receipt_sha256":"[^"]*"//' "$log" ;;
    missing_receipt_digests) sed 's/,"receipt_sha256":"[^"]*"//' "$log" ;;
    missing_preflight) sed 's/,"preflight":{[^}]*}//' "$log" ;;
    missing_registry_digest) sed 's/,"registry_sha256":"[^"]*"//' "$log" ;;
    mismatched_binary_digest)
      sed '/"stage":"fmine_exit","mode":"all"/s/"binary_sha256":"[^"]*"/"binary_sha256":"'"$zeros"'"/' "$log" ;;
    removed_binary_digests)
      expected=("$(digest "$receipt")")
      diagnostic="logged binary digest differs from the recorded blind binary"
      sed 's/,"binary_sha256":"[^"]*"//' "$log" ;;
    edited_binary)
      printf ' ' >>"$copy/run-binary/fmine" || return 1
      diagnostic="the retained executable differs from its logged SHA-256"
      cat "$log" ;;
    replaced_receipt)
      sed 's/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc/g' \
        "$dir_ok/run_all.json" >"$copy/run_all.json" || return 1
      diagnostic="all run receipt differs from its logged SHA-256"
      cat "$log" ;;
    edited_receipt)
      printf ' ' >>"$copy/run_through.json" || return 1
      diagnostic="through run receipt differs from its logged SHA-256"
      cat "$log" ;;
  esac >"$copy/log.jsonl"
  local comparison_code=0
  python3 -I "$here/register_vintage.py" diff "$ws1" "$copy" 2026Q2 ${expected[@]+"${expected[@]}"} \
    >"$copy/out" 2>"$copy/err" || comparison_code=$?
  [[ $comparison_code -eq 1 ]] && has "$copy/err" "$diagnostic" && ! has "$copy/out" '"stage":"diff"'
}
check missing_invocations_cannot_qualify 'a seal and two JSON receipts alone must fail' invocation_log_refused absent
check failed_invocation_cannot_qualify 'successful receipts with a failed logged exit must fail' invocation_log_refused failed
check reordered_invocations_cannot_qualify 'the all run cannot start before through exits' invocation_log_refused reordered
check invalid_invocation_utc_cannot_qualify 'an arbitrary string cannot prove UTC ordering' invocation_log_refused bad_time
check boolean_invocation_exit_cannot_qualify 'a false Boolean is not a logged success code' invocation_log_refused boolean_exit
check differing_preflights_cannot_qualify 'both starts must refer to the same preflight' invocation_log_refused mismatched_preflight
check replaced_expanded_receipt_cannot_qualify 'a different root with matching sources and census must fail' invocation_log_refused replaced_receipt
check edited_bounded_receipt_cannot_qualify 'the digest binds even a whitespace-only receipt edit' invocation_log_refused edited_receipt
check only_one_receipt_digest_cannot_qualify 'both exits must name a digest if either does' invocation_log_refused missing_receipt_digest
check current_log_needs_receipt_digests 'binary hashes require both receipt digests' invocation_log_refused missing_receipt_digests
check current_log_needs_preflight 'binary hashes require preflight at both starts' invocation_log_refused missing_preflight
check current_log_needs_registry_digest 'binary hashes require the registry digest in preflight' invocation_log_refused missing_registry_digest
check differing_binary_digests_cannot_qualify 'the same artifact must start and exit both runs' invocation_log_refused mismatched_binary_digest
check new_log_needs_binary_digests 'a new run requires all four binary digests' invocation_log_refused removed_binary_digests
check replaced_retained_binary_cannot_qualify 'later comparisons verify the retained executable' invocation_log_refused edited_binary

legacy_binary_log_replays() {
  local comparison
  # The previous case's log has the same layout as a log written before binary digests were recorded.
  comparison="$(python3 -I "$here/register_vintage.py" diff "$ws1" "$scratch/log-removed_binary_digests" 2026Q2)" &&
    [[ "$comparison" == *'"stage":"diff"'*'"binary_sha256":null'* ]]
}
check older_log_leaves_binary_digest_unreported 'an older log can replay with an unknown binary digest' legacy_binary_log_replays

legacy_invocation_log_replays() {
  local copy="$scratch/legacy-invocations" comparison
  mkdir "$copy" &&
    cp "$dir_ok/run_through.json" "$dir_ok/run_all.json" "$copy/" &&
    python3 -I -c 'import json, sys
for line in sys.stdin:
    record = json.loads(line)
    record.pop("historical_census", None)
    print(json.dumps(record))' <"$dir_ok/oracle.jsonl" >"$copy/oracle.jsonl" &&
    sed -e 's/,"preflight":{[^}]*}//;s/,"receipt_sha256":"[^"]*"//;s/,"binary_sha256":"[^"]*"//' \
      -e "s/$(digest "$dir_ok/oracle.jsonl")/$(digest "$copy/oracle.jsonl")/g" \
      "$dir_ok/log.jsonl" >"$copy/log.jsonl" &&
    comparison="$(python3 -I "$here/register_vintage.py" diff "$ws1" "$copy" 2026Q2)" &&
    [[ "$comparison" == *'"stage":"diff"'*'"historical_census_equal":null'* &&
      "$comparison" == *'"receipt_bytes_equal":null,"registry_bytes_equal":null,"binary_sha256":null'* ]]
}
check oldest_log_marks_bindings_unreported 'an older log without byte bindings remains readable' legacy_invocation_log_replays

rehearse boolean_receipt_exit
boolean_receipt_exit_refused() {
  [[ $code -eq 1 && "$err" == *"fmine run on all reported ok (exit False)"* &&
    "$out" == *'"stage":"fmine_exit","mode":"all","exit":0'* && "$out" != *'"stage":"diff"'* ]]
}
check boolean_receipt_exit_cannot_qualify 'a false Boolean is not a successful receipt exit code' boolean_receipt_exit_refused

invalid_envelope_refused() {
  [[ $code -eq 1 && "$err" == *"$1"* && "$out" != *'"stage":"diff"'* && "$out" != *'"stage":"census"'* ]]
}
for scenario in authority_grant numeric_flag missing_flag extra_flag; do
  rehearse "$scenario"
  check "$scenario" "exit $code: $err" invalid_envelope_refused "four false authority flags"
done
for scenario in wrong_verb wrong_schema simultaneous_refusal; do
  rehearse "$scenario"
  check "$scenario" "exit $code: $err" invalid_envelope_refused "assure public v1 envelope"
done
rehearse duplicate_flag
check duplicate_flag "exit $code: $err" invalid_envelope_refused "duplicate JSON field"

rehearse cited_counts
cited_counts_match() {
  [[ $code -eq 0 && "$out" == *'"new_instances":5'* && "$out" == *'"all":{"i":6,"ii":0,'* ]]
}
check cited_ledger_counts_reach_the_release_diff "exit $code: $err" cited_counts_match
rehearse legacy_without_family_counts
check legacy_without_family_counts_reaches_the_release_diff "exit $code: $err" cited_counts_match

bad_ledger_count_refused() {
  [[ $code -eq 1 && "$err" == *"the all receipt has an invalid identity count at"* && "$out" != *'"stage":"diff"'* ]]
}
for count_case in wrong_count_selector boolean_ledger_count wrong_ledger_count wrong_family_count wrong_family_selector; do
  rehearse "$count_case"
  check "$count_case" "exit $code: $err" bad_ledger_count_refused
done

historical_identity_refused() {
  [[ $code -eq 1 && "$err" == *"expanded historical AISC identity population"* &&
    "$out" == *'"historical_identity_population_equal":false'* ]]
}
for history_case in shifted_historical_identity missing_historical_identity extra_historical_identity; do
  rehearse "$history_case"
  check "$history_case" "exit $code: $err" historical_identity_refused
done

invalid_identity_refused() {
  [[ $code -eq 1 && "$err" == *"invalid AISC identity"* && "$out" != *'"stage":"diff"'* ]]
}
for location_case in unknown_identity_source invalid_identity_cell; do
  rehearse "$location_case"
  check "$location_case" "exit $code: $err" invalid_identity_refused
done

rehearse historical_state_change
historical_keys_retained() {
  [[ $code -eq 0 && "$out" == *'"historical_identity_population_equal":true'* &&
    "$out" == *'"stage":"historical_state_change"'*'"cell":"B3","family":"tcc_footing","through":"i","expanded":"iv"'* &&
    "$out" == *'"historical_state_changes":1,"new_aisc_states":{"compared":5,"agreed":5,"different":0}'* &&
    "$out" == *'"new_instances":5'* && "$out" == *'"iv":1'* ]]
}
check historical_state_change_preserves_membership "exit $code: $err" historical_keys_retained

rehearse identity_reporting
identity_reporting() {
  [[ $code -eq 0 && "$out" == *'"stage":"new_instance"'*'"cell":"B8"'*'"family":"aisc_per_oz","state":"iv"'* &&
    "$out" == *'"historical_state_changes":0,"new_aisc_states":{"compared":5,"agreed":3,"different":2}'* &&
    "$out" == *'"stage":"new_refusal"'*'"cell":"B7"'*'"family":"tcc_per_oz","state":"v"'* &&
    "$out" == *'"reason_code":"test_reason"'* && "$out" == *'"new_exceptions":1,"new_refusals":1'* ]]
}
check new_exceptions_and_refusals_keep_their_cells "exit $code: $err" identity_reporting

unreconciled_identity_report() {
  [[ $code -eq 1 && "$err" == *"identity_ledger.$1"* && "$out" != *'"stage":"diff"'* ]]
}
for report_case in omitted_exception wrong_exception_state wrong_exception_hash; do
  rehearse "$report_case"
  check "$report_case" "exit $code: $err" unreconciled_identity_report exceptions
done
for report_case in omitted_refusal wrong_refusal_cell; do
  rehearse "$report_case"
  check "$report_case" "exit $code: $err" unreconciled_identity_report refused
done

unpublished_identity_reporting() {
  [[ $code -eq 0 && "$out" == *'"stage":"new_not_published"'*'"cell":"B6"'*'"family":"cos_per_oz","state":"np"'* &&
    "$out" == *'"new_not_published":1'* ]]
}
for report_case in legacy_groups cited_groups; do
  rehearse "$report_case"
  check "$report_case" "exit $code: $err" unpublished_identity_reporting
done
for report_case in legacy_missing_unpublished missing_unpublished_group wrong_unpublished_cell wrong_unpublished_count wrong_unpublished_selector duplicate_unpublished_cell mixed_group_counts; do
  rehearse "$report_case"
  check "$report_case" "exit $code: $err" unreconciled_identity_report not_published
done

punctuated_workbook_locators() {
  python3 -B - "$here" <<'PY'
import contextlib, io, json, sys
sys.path.insert(0, sys.argv[1])
import register_vintage as vintage

prior, current, sheet = "Q2: Costs.xlsx", "Q3!Costs: exact.xlsx", "Ledger! Adjustments"
old_at, new_at = f"{prior}:{sheet}!B3", f"{current}:{sheet}!XFD1048576"
assert vintage.workbook_locator(new_at) == (current, sheet, "XFD1048576")
for bad in ("A0", "A01", "A1048577", "XFE1", "$A$1", "a1", "A1:B2", ""):
    assert vintage.workbook_locator(f"{current}:{sheet}!{bad}") is None

families = [{"at": new_at, "family": "tcc_footing", "state": "i"}]
keys = vintage.identity_keys({"instances": families}, {current}, "expanded")
sources = [{"file": name, "kind": "aisc_reconciliation", "quarter": quarter, "sha256": digest * 64}
           for name, quarter, digest in [(prior, "2026Q2", "a"), (current, "2026Q3", "b")]]
sealed = [{"file": current, "aisc_identities": [[sheet, "XFD", "tcc_footing"]]}]
item = {"first": [dict(at=old_at, sha256="a" * 64, vintage="2026Q2")], "previous": [],
        "current": [dict(at=new_at, sha256="b" * 64, vintage="2026Q3")],
        "against_first": {"state": "conflict"}, "against_previous": None}
payload = {"issuer_consistency": {"aisc_vintages": {"scope": "aisc", "items": [item],
                                                    "by_vintage": {"2026Q3": {}}}}}
output = io.StringIO()
with contextlib.redirect_stdout(output):
    assert vintage.identity_coverage(keys, sealed, sources) is True
    vintage.release_comparisons(payload, sources, "2026Q2")
coverage, finding, summary = map(json.loads, output.getvalue().splitlines())
assert coverage["equal"] and coverage["observed"] == 1
assert finding["current"][0]["at"] == new_at and finding["first"][0]["at"] == old_at
assert summary["listed_findings"] == 1
PY
}
check punctuated_workbook_locators_preserve_release_citations 'both comparison paths preserve exact workbook locators' punctuated_workbook_locators

before="$(digest "$dir_ok/run_through.json")"
run "$ws1" "$dir_ok" "$scratch/record-receipt.json" "$receipt" wrong_census
receipts_preserved() {
  [[ $code -eq 2 && "$err" == *"already has a run receipt"* && "$(digest "$dir_ok/run_through.json")" == "$before" ]]
}
check existing_run_receipts_preserved "exit $code: $err" receipts_preserved

census_disagrees() {
  [[ $code -eq 1 && "$out" == *'"stage":"diff"'*'"census_equal":false'* &&
    "$out" == *'"new_numeric_cells":{"expected":10,"verified":'"$1"',"unverified":'"$2"'}'* ]]
}
rehearse wrong_census
check mismatched_census_refused "exit $code: $err" census_disagrees 7 3
rehearse wrong_new_digest
check mismatched_digest_leaves_workbook_cells_unverified "exit $code: $err" census_disagrees 7 3
rehearse wrong_new_placeholder_count
check placeholder_mismatch_does_not_erase_matching_numeric_evidence "exit $code: $err" census_disagrees 10 0

rehearse wrong_hash
hash_disagrees() {
  [[ $code -eq 1 && "$out" == *'"source_bytes_equal":false'* &&
    "$out" == *'"new_numeric_cells":{"expected":10,"verified":7,"unverified":3}'* ]]
}
check same_census_wrong_source_refused "exit $code: $err" hash_disagrees

rehearse wrong_bound
bound_disagrees() { [[ $code -eq 1 && "$err" == *"reported through"* ]]; }
check wrong_rehearsal_bound_refused "exit $code: $err" bound_disagrees

rehearse wrong_prior_source
prior_source_disagrees() { [[ $code -eq 1 && "$err" == *"historical workbook population"* ]]; }
check changed_historical_source_refused "exit $code: $err" prior_source_disagrees

rehearse wrong_prior_root
prior_root_disagrees() { [[ $code -eq 1 && "$out" == *'"historical_pin_equal":false'* ]]; }
check changed_historical_root_refused "exit $code: $err" prior_root_disagrees

rehearse wrong_prior_anchor
prior_anchor_disagrees() { [[ $code -eq 1 && "$out" == *'"historical_pin_equal":false'* ]]; }
check changed_historical_anchor_refused "exit $code: $err" prior_anchor_disagrees

expanded_population_disagrees() { [[ $code -eq 1 && "$err" == *"expanded workbook population"* ]]; }
rehearse omitted_prior
check expanded_receipt_cannot_drop_history "exit $code: $err" expanded_population_disagrees

rehearse duplicate_prior
check expanded_receipt_cannot_repeat_history "exit $code: $err" expanded_population_disagrees

rehearse partial_seal
no_invocation() {
  [[ ! -e "$rehearsal_dir/run_through.json" && ! -e "$rehearsal_dir/run_all.json" ]] &&
    ! has "$rehearsal_dir/log.jsonl" '"stage":"fmine"'
}
partial_seal_refused() { [[ $code -eq 1 && "$err" == *"sealed census workbook population"* ]] && no_invocation; }
check sealed_census_requires_the_historical_population "exit $code: $err" partial_seal_refused

rehearse missing_pin
missing_pin_refused() { [[ $code -eq 1 && "$err" == *"cannot read historical pins"* ]] && no_invocation; }
check missing_pin_refused_before_launch "exit $code: $err" missing_pin_refused

rehearse invalid_pin
invalid_pin_refused() { [[ $code -eq 1 && "$err" == *"invalid historical pin state_root"* ]] && no_invocation; }
check invalid_pin_refused_before_launch "exit $code: $err" invalid_pin_refused

rehearse original_binary_replaced
both_runs_use_verified_copy() {
  [[ $code -eq 0 && "$out" == *'"historical_pin_equal":true'* ]] &&
    [[ "$(digest "$rehearsal_dir/run-binary/fmine")" == "$(digest "$receipt")" ]] &&
    [[ "$(digest "$scratch/replaced-fmine")" != "$(digest "$receipt")" ]]
}
check source_binary_replacement_does_not_change_the_second_run "exit $code: $err" both_runs_use_verified_copy

rehearse historical_pin_changed
historical_pin_change_refused() {
  [[ $code -eq 1 && "$err" == *"changed after preflight"* && "$out" != *'"stage":"diff"'* ]] &&
    (($(grep -c '"stage":"fmine_exit"' "$rehearsal_dir/log.jsonl") == 2))
}
check historical_pin_cannot_change_after_preflight "exit $code: $err" historical_pin_change_refused

rehearse registry_changed
registry_change_refused() {
  [[ $code -eq 1 && "$err" == *"source registry changed after preflight"* && "$out" != *'"stage":"diff"'* ]] &&
    (($(grep -c '"stage":"fmine_exit"' "$rehearsal_dir/log.jsonl") == 2))
}
check source_metadata_cannot_change_after_preflight "exit $code: $err" registry_change_refused

rehearse retained_binary_changed
retained_binary_change_refused() {
  [[ $code -eq 1 && "$err" == *"executable copy differs"* && -s "$rehearsal_dir/run_through.json" &&
    ! -e "$rehearsal_dir/run_all.json" ]] && ! has "$rehearsal_dir/log.jsonl" '"stage":"fmine","mode":"all"'
}
check retained_binary_is_verified_before_second_launch "exit $code: $err" retained_binary_change_refused

rehearse expanded_binary_changed
expanded_binary_change_refused() {
  [[ $code -eq 1 && "$err" == *"executable copy differs from the recorded blind binary after the all run"* &&
    "$out" != *'"stage":"diff"'* &&
    -s "$rehearsal_dir/run_through.json" && -s "$rehearsal_dir/run_all.json" ]]
}
check retained_binary_is_verified_after_expanded_exit "exit $code: $err" expanded_binary_change_refused

rehearse stale_prior_seal
check sealed_census_must_bind_the_historical_bytes "exit $code: $err" partial_seal_refused

rehearse unsealed_new
unsealed_new_refused() { [[ $code -eq 1 && "$err" == *"sealed new workbook population"* ]] && no_invocation; }
check added_workbooks_require_a_sealed_per_file_census "exit $code: $err" unsealed_new_refused

rehearse child_failed
child_fails() { [[ $code -eq 7 && "$out" == *'"exit":7'* && "$out" != *'"stage":"diff"'* ]]; }
check child_failure_preserved "exit $code: $err" child_fails

snapshot_keeps_verified_bytes() {
  local reader_inputs="$dir_ok/oracle_root/corpus_of_input_docs/downloaded/mine_stats"
  local historical="$reader_inputs/Barrick_Q2_2026_AISC.xlsx" added="$reader_inputs/Barrick_Q3_2026_AISC.xlsx"
  # Change only the source files in this invented workspace after the independent read.
  cp "$alternate_aisc" "$ws1/corpus/Barrick_Q2_2026_AISC.xlsx" &&
    cp "$alternate_aisc" "$dir_ok/fetched/AISC_Q3_2026.xlsx" &&
    [[ -f "$historical" && -f "$added" ]] &&
    [[ "$(digest "$historical")" == "$prior_sha" && "$(digest "$added")" == "$(digest "$aisc")" ]]
}
check snapshot_preserves_verified_reader_inputs "the historical and incoming workbook copies must survive source changes" snapshot_keeps_verified_bytes

printf ' ' >>"$dir1/oracle.jsonl"
run "$ws1" "$dir1" "$scratch/record-fake.json"
tampered() { [[ $code -eq 2 && "$err" == *"changed after it was sealed"* ]]; }
check changed_oracle_refused "exit $code: $err" tampered

printf '{"cases":%d,"failures":%d}\n' "$cases" "$failures"
((failures == 0))
