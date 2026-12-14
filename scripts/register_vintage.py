"""Helper of scripts/register_vintage.sh (bd-s9j3.2). Standard library only; reads no fmine code.

Subcommands, each printing one JSON line per step:
  row <issuer> <url_prefix> <url> <bytes> <sha256> <utc> [<filing-pdf-url> <filing-sha256> <page> [<accession>]]
  log-fetch <dir> <url> <effective-url> <path> <bytes> <sha256> <utc>  record a completed fetch
  rows <workspace> <dir> [--dry-run]                     candidate rows for dir/fetch.jsonl into dir/rows.toml
  oracle <workspace> <dir>                               the independent reader on the fetched files, blind
  sealed <workspace> <dir> <bound> [<blind-record> <binary-sha256>]   verify the census and trial before launch
  binary <path> <blind-record> <sha256>                  check and report the binary identity before launch
  diff <workspace> <dir> <bound> [<blind-binary-sha256> [<blind-record>]]   replay both receipts and the trial

The oracle step runs scripts/oracle/fidelity.py and census2.py. The diff prints the independent
displayed-value baseline and the product's ledger counts. Registered share and other evidence rules can
change those counts. census2.py reads
<root>/corpus_of_input_docs/downloaded/mine_stats, so the step builds that layout in <dir>/oracle_root with
verified copies of the registered files present in the corpus and the fetched files under their candidate names. Its
output, dir/oracle.jsonl, is written and its sha256 and time are recorded in dir/log.jsonl before any fmine
run; --run checks the sha256 before it runs fmine.
"""
import datetime, hashlib, json, os, re, sys
from collections import Counter

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "oracle"))
FILING_FIELDS = ("filing_pdf_url", "filing_pdf_sha256", "filing_page", "filing_accession")
CENSUS_COUNTS = {
    "visible": "visible_sheets", "hidden": "hidden_sheets", "numeric": "numeric_cells",
    "placeholder": "placeholder_cells", "error": "formula_error_cells", "text": "text_cells",
}
# FACT (scripts/oracle/census2.py, fmine-public/aisc): equivalent independent and product family names.
AISC_FAMILIES = {
    "TCC": "tcc_footing", "AISC": "aisc_footing", "COS/oz": "cos_per_oz",
    "TCC/oz": "tcc_per_oz", "AISC/oz": "aisc_per_oz",
}
AISC_STATES = ("i", "ii", "iii", "iv", "v", "np")
AUTHORITY_FLAGS = {"reserve_disclosure_claim", "execution_authorized",
                   "geotechnical_signoff", "regulatory_compliance_claim"}


def line(**kw):
    print(json.dumps(kw, ensure_ascii=False, separators=(",", ":")))
    sys.stdout.flush()


def refuse(msg, code=2):
    print("register_vintage: " + msg, file=sys.stderr)
    sys.exit(code)


def text_lines(path):
    with open(path, encoding="utf-8") as h:
        return h.readlines()


def unique_fields(pairs):
    # DESIGN. A later false flag must never hide an earlier grant in the same receipt.
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise ValueError("duplicate JSON field")
    return obj


def no_authority(flags):
    return (isinstance(flags, dict) and flags.keys() == AUTHORITY_FLAGS
            and all(flag is False for flag in flags.values()))


def jsonl(path):
    try:
        return [json.loads(s, object_pairs_hook=unique_fields) for s in text_lines(path) if s.strip()]
    except (OSError, ValueError) as error:
        refuse(f"cannot read JSON lines from {path}: {error}", 1)


def registry(ws):
    """Top-level keys, [[source]] rows, and SHA-256 of the same registry bytes."""
    path = os.path.join(ws, "registries", "sources", "barrick.toml")
    with open(path, encoding="utf-8", newline="") as h:
        lines = h.readlines()
    sha = hashlib.sha256("".join(lines).encode("utf-8")).hexdigest()
    top, rows, table, row = {}, [], None, None
    for n, raw in enumerate(lines, 1):
        s = raw.strip()
        if not s or s.startswith("#"):
            continue
        m = re.fullmatch(r"\[\[\s*([a-z_]+)\s*\]\]", s)
        if m:
            table = m.group(1)
            row = {}
            if table == "source":
                rows.append(row)
            continue
        m = re.fullmatch(r'([a-z_][a-z0-9_]*)\s*=\s*(?:"([^"\\]*)"|([0-9_]+))\s*(?:#.*)?', s)
        if not m:
            refuse("%s line %d is outside the subset this helper reads" % (path, n))
        value = m.group(2) if m.group(2) is not None else int(m.group(3).replace("_", ""))
        (top if table is None else row)[m.group(1)] = value
    return top, rows, sha


def grouped(n):
    return "{:,}".format(n).replace(",", "_")


def retrieval_upper(utc):
    """Conservative whole-second registry bound; keep the exact fetch time in the log and comment."""
    if not re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]{1,6})?Z", utc):
        refuse("retrieval time must be an ISO UTC timestamp: " + utc)
    try:
        when = datetime.datetime.fromisoformat(utc.replace("Z", "+00:00"))
        if when.microsecond:
            when = when.replace(microsecond=0) + datetime.timedelta(seconds=1)
        return when.isoformat(timespec="seconds").replace("+00:00", "Z")
    except (ValueError, OverflowError):
        refuse("invalid retrieval time: " + utc)


def candidate(issuer, prefix, url, nbytes, sha, utc):
    """(row dict, TOML text, warnings) for one fetched file; refuses when the kind or quarter cannot be read."""
    base = url.rsplit("/", 1)[-1]
    low = base.lower()
    if "aisc" in low:
        kind, suffix = "aisc_reconciliation", "AISC"
    elif "mine_stats" in low or "minestats" in low:
        kind, suffix = "mine_stats", "Mine_Stats"
    else:
        refuse("cannot tell the kind of %s from its name (AISC or Mine_Stats)" % url)
    m = re.search(r"Q([1-4])_(20[0-9]{2})", base, re.I) or None
    if m:
        q, year = m.group(1), m.group(2)
    else:
        m = re.search(r"/(20[0-9]{2})/q([1-4])/", url, re.I)
        if not m:
            refuse("cannot read the quarter of %s" % url)
        year, q = m.group(1), m.group(2)
    warnings = []
    if url.startswith(prefix):
        path = url[len(prefix):]
    else:
        path = url
        warnings.append("outside url_prefix: path is the full URL; registry-check refuses it until resolved")
    row = {"file": "%s_Q%s_%s_%s.xlsx" % (issuer.capitalize(), q, year, suffix), "kind": kind,
           "quarter": "%sQ%s" % (year, q), "path": path,
           "retrieved_utc": retrieval_upper(utc), "url_basis": "fetched and verified " + utc[:10],
           "bytes": nbytes, "sha256": sha}
    text = ("# retrieved_utc %s; kind read from the URL name (confirm); evidence OPEN\n[[source]]\n" % utc
            + "".join('%s = "%s"\n' % (k, row[k]) for k in
                      ("file", "kind", "quarter", "path", "retrieved_utc", "url_basis"))
            + "bytes = %s\nsha256 = \"%s\"\n" % (grouped(nbytes), sha))
    return row, text, warnings


def fetched(dir_):
    return jsonl(os.path.join(dir_, "fetch.jsonl"))


def cmd_log_fetch(dir_, url, effective_url, path, nbytes, sha, utc):
    with open(os.path.join(dir_, "fetch.jsonl"), "a", encoding="utf-8") as h:
        receipt = dict(url=url, url_effective=effective_url, path=path, bytes=nbytes, sha256=sha, utc=utc)
        h.write(json.dumps(receipt, separators=(",", ":")) + "\n")
    line(stage="fetch", url=url, url_effective=effective_url, bytes=nbytes, sha256=sha, dir=dir_)


def filing_toml(row):
    return "".join("%s = %s\n" % (key, json.dumps(row[key])) for key in FILING_FIELDS if key in row)


def cmd_rows(ws, dir_, dry_run):
    top, rows, _ = registry(ws)
    known = {r.get("sha256"): r for r in rows}
    out = []
    for f in fetched(dir_):
        row, text, warnings = candidate(top["issuer"], top["url_prefix"], f["url"], f["bytes"], f["sha256"],
                                        f["utc"])
        registered = known.get(f["sha256"])
        already = registered is not None
        if not already and top.get("workbook_filing") == "required":
            warnings.append("add the reviewed filed PDF URL, SHA-256 and page before registry-check")
        line(stage="row", file_name=row["file"], quarter=row["quarter"], already_registered=already,
             warnings=warnings)
        if registered is not None:
            if not dry_run:
                print("already registered: %s" % registered["file"], file=sys.stderr)
                continue
            # A dry run can repeat reviewed metadata for the exact same source identity.
            publication = ("published_at", "published_at_basis")
            if all(row[key] == registered.get(key) for key in ("file", "kind", "quarter", "path", "bytes")):
                if all(registered.get(key) for key in publication):
                    text += "".join('%s = "%s"\n' % (key, registered[key]) for key in publication)
                text += filing_toml(registered)
        out.append(text)
    with open(os.path.join(dir_, "rows.toml"), "w", encoding="utf-8") as h:
        h.write("\n".join(out))
    sys.stderr.write("\n".join(out))
    line(stage="rows", path=os.path.join(dir_, "rows.toml"), count=len(out))


def sha256_file(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


def snapshot_workbook(source, snapshot, expected_bytes, expected_sha256, changed):
    """Give the readers the same bytes that were checked, even if the source is later replaced."""
    copied = 0
    digest = hashlib.sha256()
    try:
        with open(source, "rb") as input_file, open(snapshot, "xb") as output_file:
            for chunk in iter(lambda: input_file.read(1 << 16), b""):
                copied += len(chunk)
                if copied > expected_bytes:
                    refuse(changed)
                digest.update(chunk)
                output_file.write(chunk)
    except OSError as error:
        refuse(f"cannot snapshot {source}: {error}")
    if copied != expected_bytes or digest.hexdigest() != expected_sha256:
        refuse(changed)


def cmd_oracle(ws, dir_):
    import census2, fidelity
    top, rows, _ = registry(ws)
    root = os.path.join(dir_, "oracle_root")
    corpus = os.path.join(root, "corpus_of_input_docs", "downloaded", "mine_stats")
    os.makedirs(corpus)
    digests = {}
    registrations = {row["file"]: row for row in rows}
    for f in fetched(dir_):
        row, _, _ = candidate(top["issuer"], top["url_prefix"], f["url"], f["bytes"], f["sha256"], f["utc"])
        if row["file"] in digests:
            refuse("two fetched files would both be %s" % row["file"])
        snapshot_workbook(f["path"], os.path.join(corpus, row["file"]), f["bytes"], f["sha256"],
                          "download changed before the oracle read: " + row["file"])
        digests[row["file"]] = f["sha256"]
        registrations[row["file"]] = row
    # Registered files present in the corpus, except a name a fetched file already takes (a dry run).
    registered = os.path.join(ws, top["corpus_dir"])
    source_sha256 = dict(digests)
    for r in rows:
        src = os.path.join(registered, r["file"])
        if r["file"] not in digests and os.path.exists(src):
            snapshot_workbook(src, os.path.join(corpus, r["file"]), r["bytes"], r["sha256"],
                              "registered workbook changed before the oracle read: " + r["file"])
            source_sha256[r["file"]] = r["sha256"]
    identity_cells = []
    table_refusals = []
    aisc_sheets = {}
    for name in source_sha256:
        source = registrations[name]
        if source["kind"] == "aisc_reconciliation":
            year, _, quarter = source["quarter"].partition("Q")
            aisc_sheets[name] = f"Q{quarter} {year}"
    _, res = census2.run(root, displayed=True, identity_cells=identity_cells, table_refusals=table_refusals,
                         release_sheets=aisc_sheets)
    counts = Counter(row[5] for row in res)
    identities = {name: [] for name in digests}
    # DESIGN. Join by the reader's column and family before sealing exact cells. An
    # unregistered header is a column refusal and contributes no individual targets.
    states = {}
    for file, sheet, column, _, family, state, reason in res:
        if file in identities and family != "column":
            key = file, sheet, column, family
            if key in states:
                refuse(f"ambiguous census state for {key}")
            states[key] = state, reason if state == "v" else None
    for file, sheet, cell, family in identity_cells:
        if file in identities:
            key = file, sheet, workbook_column(cell), family
            if key not in states:
                refuse(f"missing census state for {key}")
            identities[file].append((sheet, cell, AISC_FAMILIES[family], *states.pop(key)))
    if states:
        refuse(f"missing census cell for {next(iter(states))}")
    out = os.path.join(dir_, "oracle.jsonl")
    with open(out, "w", encoding="utf-8") as h:
        for name, digest in digests.items():
            o = fidelity.read(os.path.join(corpus, name))
            cells = sorted(row[:3] for row in identities[name])
            h.write(json.dumps({"file": name, "sha256": digest, **o,
                                "aisc_identities": sorted((sheet, workbook_column(cell), family)
                                                          for sheet, cell, family in cells),
                                "aisc_identity_cells": cells,
                                "aisc_identity_states": sorted(identities[name]),
                                "instances": sum(1 for x in res if x[0] == name)}, separators=(",", ":")) + "\n")
        ledger = {"ledger": dict(sorted(counts.items())), "instances": len(res),
                  "files": sorted(source_sha256), "source_sha256": dict(sorted(source_sha256.items()))}
        ledger["historical_census"] = {
            name: fidelity.read(os.path.join(corpus, name)) for name in sorted(source_sha256.keys() - digests.keys())
        }
        ledger["aisc_table_refusal_files"] = sorted(aisc_sheets)
        ledger["aisc_table_refusals"] = table_refusals
        h.write(json.dumps(ledger, separators=(",", ":")) + "\n")
    digest = sha256_file(out)
    utc = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")
    with open(os.path.join(dir_, "log.jsonl"), "a", encoding="utf-8") as h:
        h.write(json.dumps({"stage": "oracle_sealed", "oracle_sha256": digest, "utc": utc,
                            "protocol_sha256": protocol_digest()}) + "\n")
    for o in jsonl(out):
        if "file" in o:
            line(stage="oracle", file=o["file"], numeric=o["numeric"], digest=o["digest"],
                 instances=o["instances"], oracle_sha256=digest, utc=utc)
    for item in table_refusals:
        line(stage="oracle_table_refusal", **item, oracle_sha256=digest)
    line(stage="oracle_ledger", counts=dict(sorted(counts.items())), instances=len(res), oracle_sha256=digest)


def sealed(dir_, log):
    """Decode exactly the census bytes that matched the recorded seal."""
    seals = [o for o in log if o.get("stage") == "oracle_sealed"]
    if len(seals) != 1:
        refuse("expected one oracle_sealed record in %s/log.jsonl, found %d" % (dir_, len(seals)))
    with open(os.path.join(dir_, "oracle.jsonl"), "rb") as h:
        contents = h.read()
    if hashlib.sha256(contents).hexdigest() != seals[0]["oracle_sha256"]:
        refuse("oracle.jsonl changed after it was sealed")
    try:
        records = [json.loads(s, object_pairs_hook=unique_fields) for s in contents.splitlines() if s.strip()]
    except ValueError:
        refuse("the sealed oracle is not valid JSON Lines")
    return seals[0], records


def count_value(value):
    return type(value) is int and value >= 0


def cited_count(value, rule, selector):
    if (isinstance(value, dict) and value.keys() == {"v", "rule", "rules_version", "of"}
            and value["rule"] == rule and value["rules_version"] == "m0-ledger/1" and value["of"] == selector
            and count_value(value["v"])):
        return value["v"]
    return None


def check_sealed_census(name, row):
    if (not isinstance(row, dict) or not all(count_value(row.get(key)) for key in CENSUS_COUNTS)
            or not isinstance(row.get("digest"), str) or not re.fullmatch(r"[0-9a-f]{64}", row["digest"])):
        refuse(f"invalid sealed extraction census for {name}", 1)


def check_sealed_states(source):
    if "aisc_identity_states" not in source:
        return
    rows = source["aisc_identity_states"]
    error = f"invalid sealed AISC identity states for {source['file']}"
    if not isinstance(rows, list):
        refuse(error, 1)
    keys = set()
    for row in rows:
        if not isinstance(row, list) or len(row) != 5 or not all(isinstance(s, str) and s for s in row[:3]):
            refuse(error, 1)
        sheet, cell, family, state, reason = row
        if (not valid_workbook_cell(cell) or family not in AISC_FAMILIES.values() or state not in AISC_STATES
                or (state == "v" and (not isinstance(reason, str) or not reason))
                or (state != "v" and reason is not None)):
            refuse(error, 1)
        keys.add((sheet, cell, family))
    if len(keys) != len(rows) or [list(k) for k in sorted(keys)] != source.get("aisc_identity_cells"):
        refuse(error, 1)


def sealed_population(oracle, registered, bound):
    sealed_files = [o for o in oracle if "file" in o]
    if not sealed_files:
        refuse("the sealed oracle contains no fetched workbooks", 1)
    ledgers = [o for o in oracle if "ledger" in o]
    if len(ledgers) != 1:
        refuse("the sealed oracle must contain exactly one ledger census", 1)
    ledger = ledgers[0]
    expanded = sorted((r["file"], r["sha256"]) for r in registered)
    if ledger.get("files") != [name for name, _ in expanded] or ledger.get("source_sha256") != dict(expanded):
        refuse("the sealed census workbook population or hashes do not match the expanded registry", 1)
    added = sorted((r["file"], r["sha256"]) for r in registered if r["quarter"] > bound)
    if added != sorted((o["file"], o["sha256"]) for o in sealed_files):
        refuse("the sealed new workbook population does not match the registry after " + bound, 1)
    for row in sealed_files:
        check_sealed_census(row["file"], row)
        check_sealed_states(row)
    if any("aisc_identity_states" in row for row in sealed_files) and not all(
            "aisc_identity_states" in row for row in sealed_files):
        refuse("partial sealed AISC classification population", 1)
    if "historical_census" in ledger:
        historical = {r["file"] for r in registered if r["quarter"] <= bound}
        census = ledger["historical_census"]
        if not isinstance(census, dict) or census.keys() != historical:
            refuse("sealed historical extraction census population does not match the registry", 1)
        for name, row in census.items():
            check_sealed_census(name, row)
    if "aisc_table_refusal_files" in ledger:
        aisc_files = sorted(r["file"] for r in registered if r["kind"] == "aisc_reconciliation")
        if ledger["aisc_table_refusal_files"] != aisc_files:
            refuse("sealed AISC table refusal population does not match the registry", 1)
        if not isinstance(ledger.get("aisc_table_refusals"), list):
            refuse("invalid sealed AISC table refusal list", 1)
    return sealed_files, ledger, expanded


def protocol_digest():
    # Bind the two readers, their local imports, the sealing/comparison code and its launcher.
    paths = ("oracle/census.py", "oracle/census2.py", "oracle/fidelity.py", "oracle/formats.py",
             "oracle/xl.py", "register_vintage.py", "register_vintage.sh")
    return hashlib.sha256("".join(f"{p}\t{sha256_file(os.path.join(HERE, p))}\n" for p in paths).encode()).hexdigest()


def trial_binding(record, ws, bound, registry_sha, seal, pin, binary_sha):
    """A prospective trial may add only the target's two source rows to the rehearsed registry bytes."""
    if record is None:
        return {}
    import tomllib
    try:
        with open(record, "rb") as handle:
            raw = handle.read()
        trial = json.loads(raw)
        if not isinstance(trial, dict):
            refuse("invalid blind record", 1)
        if "schema" not in trial:  # Earlier records pin the executable alone.
            return {}
        if trial["schema"] != "fmine.blind_vintage.v1":
            refuse("unrecognized blind trial schema", 1)
        year, quarter = int(bound[:4]), int(bound[-1])
        target = f"{year + int(quarter == 4)}Q{quarter % 4 + 1}"
        if trial["historical_through"] != bound or trial["target_quarter"] != target:
            refuse("the blind trial is for a different release", 1)
        if trial["binary_sha256"] != binary_sha:
            refuse("the blind trial's executable differs from the recorded binary", 1)
        if trial["protocol_sha256"] != protocol_digest() or seal.get("protocol_sha256") != trial["protocol_sha256"]:
            refuse("the blind trial requires its frozen readers and comparison protocol at seal and replay", 1)
        if trial["historical_root"] != pin["state_root"] or trial["historical_anchor"] != pin["anchor_id"]:
            refuse("the historical pin differs from the rehearsed blind trial", 1)
        with open(os.path.join(ws, "registries", "sources", "barrick.toml"), "rb") as handle:
            registry_bytes = handle.read()
        size = trial["base_registry_bytes"]
        if (type(size) is not int or size <= 0 or size >= len(registry_bytes)
                or hashlib.sha256(registry_bytes[:size]).hexdigest() != trial["base_registry_sha256"]
                or hashlib.sha256(registry_bytes).hexdigest() != registry_sha):
            refuse("the registry must extend the exact rehearsed registry bytes", 1)
        additions = tomllib.loads(registry_bytes[size:].decode())
        if set(additions) != {"source"} or not isinstance(additions["source"], list):
            refuse("the blind trial admits only appended source rows", 1)
        rows = additions["source"]
        allowed = {"file", "kind", "quarter", "path", "retrieved_utc", "url_basis", "bytes", "sha256",
                   "published_at", "published_at_basis", *FILING_FIELDS}
        if (len(rows) != 2 or any(not isinstance(row, dict) or row.keys() - allowed
                                   or row.get("quarter") != target for row in rows)
                or {row.get("kind") for row in rows} != {"mine_stats", "aisc_reconciliation"}):
            refuse("the blind trial requires one Mine Stats and one AISC source for its target with frozen fields", 1)
    except (OSError, KeyError, ValueError, TypeError) as error:
        refuse(f"invalid blind trial record or registry extension: {error}", 1)
    return {"trial_sha256": hashlib.sha256(raw).hexdigest(), "trial_target": target}


def cmd_sealed(ws, dir_, bound, record=None, binary_sha=None):
    seal, oracle = sealed(dir_, jsonl(os.path.join(dir_, "log.jsonl")))
    _, registered, registry_sha = registry(ws)
    sealed_population(oracle, registered, bound)
    pin, _ = historical_pin(ws, bound, registered)
    binding = trial_binding(record, ws, bound, registry_sha, seal, pin, binary_sha)
    line(**preflight_event(seal, pin, registry_sha), **binding)


def preflight_event(seal, pin, registry_sha=None):
    event = dict(stage="oracle_check", oracle_sha256=seal["oracle_sha256"], oracle_utc=seal["utc"], intact=True,
                 historical_epoch=pin["registry_epoch"], historical_pin_root=pin["state_root"],
                 historical_pin_anchor=pin["anchor_id"])
    if registry_sha is not None:
        event["registry_sha256"] = registry_sha
    return event


def cmd_binary(path, record, got):
    try:
        with open(record, encoding="utf-8") as h:
            blind = json.load(h)
    except (OSError, json.JSONDecodeError, UnicodeDecodeError) as e:
        refuse(f"cannot read blind record: {e}", 1)
    want = blind.get("binary_sha256") if isinstance(blind, dict) else None
    if not isinstance(want, str) or not re.fullmatch(r"[0-9a-f]{64}", want):
        refuse("blind record needs a valid binary_sha256", 1)
    line(stage="binary", path=path, sha256=got, blind_sha256=want, equal=got == want)
    if got != want:
        refuse("binary differs from the recorded blind binary", 1)


def historical_pin(ws, bound, registered):
    try:
        import tomllib
    except ImportError:
        refuse("--run needs Python 3.11 or newer to read historical pins", 1)

    historical = sorted((r["file"], r["sha256"]) for r in registered if r["quarter"] <= bound)
    if not historical:
        refuse("no registered historical workbooks through " + bound, 1)
    # BD-339.S1 binds pins to an epoch of registered file names and hashes, not the latest quarter.
    epoch = hashlib.sha256("".join(f"{file}\t{sha}\n" for file, sha in historical).encode()).hexdigest()
    path = os.path.join(ws, "repro", "barrick", "expected.toml")
    try:
        with open(path, "rb") as h:
            pins = tomllib.load(h)
    except (OSError, tomllib.TOMLDecodeError) as e:
        refuse(f"cannot read historical pins: {e}", 1)
    if pins.get("schema") != "fmine.expected_roots.v1" or pins.get("issuer") != "barrick":
        refuse("invalid historical pin registry: " + path, 1)
    for pin in reversed(pins.get("expected", [])):
        if pin.get("registry_epoch") == epoch:
            for field, pattern in (("state_root", r"[0-9a-f]{64}"), ("anchor_id", r"anc_[0-9a-f]{32}")):
                value = pin.get(field)
                if not isinstance(value, str) or not re.fullmatch(pattern, value):
                    refuse(f"invalid historical pin {field} through {bound} for registry epoch {epoch}", 1)
            return pin, historical
    refuse(f"no historical pin through {bound} for registry epoch {epoch}", 1)


def check_invocation_log(log, seal):
    events = [r for r in log if r.get("stage") in ("fmine", "fmine_exit")]
    expected = [("fmine", "through"), ("fmine_exit", "through"), ("fmine", "all"), ("fmine_exit", "all")]
    if [(r.get("stage"), r.get("mode")) for r in events] != expected or log.index(events[0]) <= log.index(seal):
        refuse("the fmine invocation log must show both ordered starts and exits after the seal", 1)
    stamps = [seal.get("utc"), events[0].get("utc"), events[2].get("utc")]
    if not all(isinstance(stamp, str) and stamp.endswith("Z") for stamp in stamps):
        refuse("the fmine invocation log must show UTC timestamps for the seal and both starts", 1)
    try:
        seal_time, through_time, all_time = (datetime.datetime.fromisoformat(stamp) for stamp in stamps)
    except ValueError:
        refuse("the fmine invocation log contains an invalid UTC timestamp", 1)
    if not seal_time < through_time < all_time:
        refuse("the fmine invocation log must show increasing start times after the seal", 1)
    exits = (events[1], events[3])
    exit_codes = [event.get("exit") for event in exits]
    if any(type(code) is not int or code != 0 for code in exit_codes):
        refuse("the fmine invocation log must show both successful exits", 1)

    binary_sha = None
    if any("binary_sha256" in event for event in events):
        binary_sha = events[0].get("binary_sha256")
        if (not isinstance(binary_sha, str) or not re.fullmatch(r"[0-9a-f]{64}", binary_sha)
                or any(event.get("binary_sha256") != binary_sha for event in events[1:])):
            refuse("the fmine invocation log must show the same valid binary digest at both starts and exits", 1)

    receipt_digests = {}
    if binary_sha is not None or any("receipt_sha256" in event for event in exits):
        for event in exits:
            sha = event.get("receipt_sha256")
            if not isinstance(sha, str) or not re.fullmatch(r"[0-9a-f]{64}", sha):
                refuse("the fmine invocation log must show a valid receipt digest for both exits", 1)
            receipt_digests[event["mode"]] = sha
    through, expanded = events[0], events[2]
    if binary_sha is None and "preflight" not in through and "preflight" not in expanded:
        return None, receipt_digests, binary_sha  # Earlier receipts lack the preflight pin.
    preflight = through.get("preflight")
    if not isinstance(preflight, dict) or preflight != expanded.get("preflight"):
        refuse("the fmine invocation log must show the same preflight at both starts", 1)
    if binary_sha is not None and "registry_sha256" not in preflight:
        refuse("the fmine invocation log must show the source registry digest in preflight", 1)
    return preflight, receipt_digests, binary_sha


def read_run_receipt(dir_, mode, sha):
    try:
        with open(os.path.join(dir_, f"run_{mode}.json"), "rb") as h:
            contents = h.read()
    except OSError as e:
        refuse(f"cannot read the {mode} run receipt: {e}", 1)
    if sha is not None and hashlib.sha256(contents).hexdigest() != sha:
        refuse(f"the {mode} run receipt differs from its logged SHA-256", 1)
    try:
        receipt = json.loads(contents, object_pairs_hook=unique_fields)
    except ValueError as error:
        refuse(f"the {mode} run receipt is not valid JSON: {error}", 1)
    if not isinstance(receipt, dict):
        refuse(f"the {mode} run receipt must be a JSON object", 1)
    return receipt


def valid_workbook_cell(cell):
    address = re.fullmatch(r"([A-Z]{1,3})([1-9][0-9]{0,6})", cell)
    if address is None:
        return False
    column, row = address.groups()
    return (len(column) < 3 or column <= "XFD") and int(row) <= 1_048_576


def workbook_column(cell):
    return cell.rstrip("0123456789")


def workbook_locator(at):
    """Split an exact workbook address. A filename may contain colons and a sheet may contain exclamation marks."""
    if not isinstance(at, str):
        return None
    path, bang, cell = at.rpartition("!")
    file, colon, sheet = path.rpartition(":")
    if not (bang and colon and file and sheet and valid_workbook_cell(cell)):
        return None
    return file, sheet, cell


def identity_keys(payload, aisc_files, mode):
    instances = payload.get("instances")
    if not isinstance(instances, list):
        refuse(f"the {mode} receipt does not list the AISC identities needed for comparison", 1)
    keys = Counter()
    for instance in instances:
        at = instance.get("at") if isinstance(instance, dict) else None
        location = workbook_locator(at)
        family = instance.get("family") if isinstance(instance, dict) else None
        if location is None or location[0] not in aisc_files or family not in AISC_FAMILIES.values():
            refuse(f"invalid AISC identity in the {mode} receipt at {at!r}", 1)
        keys[(*location, family)] += 1
    return keys


def identity_coverage(identities, sealed_files, registered):
    """Compare exact new AISC cells and families. Older seals compare columns with the same multiplicity."""
    aisc_files = {row["file"] for row in registered if row["kind"] == "aisc_reconciliation"}
    expected = {}
    complete = True
    for source in sealed_files:
        name = source["file"]
        if name not in aisc_files:
            continue
        exact = "aisc_identity_cells" in source
        field = "aisc_identity_cells" if exact else "aisc_identities"
        if field not in source:
            line(stage="aisc_identity_coverage", file=name, status="not_sealed", equal=None)
            complete = False
            continue
        keys = source[field]
        if not isinstance(keys, list) or any(
            not isinstance(key, list) or len(key) != 3
            or not all(isinstance(part, str) and part for part in key)
            or (not exact and workbook_column(key[1]) != key[1])
            or not valid_workbook_cell(key[1] if exact else key[1] + "1")
            or key[2] not in AISC_FAMILIES.values()
            for key in keys
        ):
            refuse(f"invalid sealed AISC identity keys for {name}", 1)
        expected[name] = (exact, Counter(tuple(key) for key in keys))
    if not expected:
        return None
    actual = {name: Counter() for name in expected}
    for (file, sheet, cell, family), count in identities.items():
        if file in actual:
            location = cell if expected[file][0] else workbook_column(cell)
            actual[file][(sheet, location, family)] += count
    equal = True
    for file, (exact, want) in expected.items():
        got = actual[file]
        scope = "cell" if exact else "column"
        for kind, differences in (("missing", want - got), ("unexpected", got - want)):
            for (sheet, location, family), count in sorted(differences.items()):
                line(stage="aisc_identity_difference", file=file, sheet=sheet, **{scope: location},
                     family=family, difference=kind, count=count)
        line(stage="aisc_identity_coverage", file=file, status="compared", scope=scope,
             expected=want.total(), observed=got.total(), equal=want == got)
        equal = equal and want == got
    if not equal:
        return False
    return True if complete else None


def table_refusal_coverage(sealed_refusals, reported_refusals, aisc_files, sealed_scope=None, *, mode="all"):
    """Compare complete modern coverage, or the recorded workbooks from an older partial seal."""
    if sealed_refusals is None and sealed_scope is None:
        return None, None
    if sealed_scope is not None and sealed_scope != sorted(aisc_files):
        refuse("sealed AISC table refusal population does not match the registry", 1)

    def by_file(records):
        if not isinstance(records, list):
            refuse("invalid AISC table refusal list", 1)
        groups = {}
        for item in records:
            if (not isinstance(item, dict)
                    or not all(isinstance(item.get(k), str) and item[k] for k in ("file", "sheet", "reason"))
                    or item["file"] not in aisc_files):
                refuse(f"invalid {mode} AISC table refusal record", 1)
            groups.setdefault(item["file"], []).append((item["sheet"], item["reason"]))
        return groups

    expected = by_file(sealed_refusals)
    if sealed_scope is None and not expected:
        return None, None
    observed = by_file(reported_refusals)
    scope = "all_workbooks" if sealed_scope is not None else "refusals_only"
    files = sealed_scope if sealed_scope is not None else sorted(expected)
    equal = True
    for file in files:
        want = sorted(expected.get(file, []))
        got = sorted(observed.get(file, []))
        if want or got:
            line(stage="aisc_table_refusal_coverage", mode=mode, file=file, expected=want, observed=got, equal=want == got)
        equal = equal and want == got
    return equal, scope


def release_comparisons(payload, registered, bound):
    """Report the importer's cited comparison findings for newly admitted releases."""
    consistency = payload.get("issuer_consistency", {})
    if not isinstance(consistency, dict):
        refuse("invalid issuer_consistency comparison report", 1)
    for scope, kind in (("mine_stats", "mine_stats"), ("aisc", "aisc_reconciliation")):
        sources = {source["file"]: source for source in registered if source["kind"] == kind}
        releases = sorted({source["quarter"] for source in sources.values() if source["quarter"] > bound})
        if not releases:
            continue
        key = scope + "_vintages"
        if key not in consistency:
            for release in releases:
                line(stage="release_comparisons", scope=scope, release=release, status="not_reported",
                     counts=None, listed_findings=None)
            continue
        report = consistency[key]
        if (not isinstance(report, dict) or report.get("scope") != scope
                or not isinstance(report.get("by_vintage"), dict) or not isinstance(report.get("items"), list)):
            refuse(f"invalid {key} comparison report", 1)
        findings = dict.fromkeys(releases, 0)
        for item in report["items"]:
            try:
                current = item["current"]
                release = current[0]["vintage"]
                if release <= bound:
                    continue
                if release not in findings:
                    refuse(f"{key} finding has an unregistered release {release}", 1)
                for role in ("first", "previous", "current"):
                    claims = item[role]
                    if not isinstance(claims, list) or (role != "previous" and not claims):
                        refuse(f"invalid {role} assertions in {key} for {release}", 1)
                    for claim in claims:
                        location = workbook_locator(claim["at"])
                        source = sources.get(location[0]) if location else None
                        if (source is None or source["sha256"] != claim["sha256"]
                                or source["quarter"] != claim["vintage"]
                                or (role == "current" and claim["vintage"] != release)):
                            refuse(f"{key} finding has an unbound {role} citation for {release}", 1)
                line(stage="release_finding", scope=scope, release=release,
                     against_first=item["against_first"], against_previous=item["against_previous"],
                     first=item["first"], previous=item["previous"], current=current)
            except (KeyError, IndexError, TypeError, AttributeError):
                refuse(f"malformed finding in {key}", 1)
            findings[release] += 1
        for release, listed in findings.items():
            counts = report["by_vintage"].get(release)
            if counts is not None and not isinstance(counts, dict):
                refuse(f"{key} has invalid release counts for {release}", 1)
            if listed and counts is None:
                refuse(f"{key} has findings without release counts for {release}", 1)
            line(stage="release_comparisons", scope=scope, release=release,
                 status="reported" if counts is not None else "no_projected_claims",
                 counts=counts, listed_findings=listed, rules_version=report.get("rules_version"),
                 input_claims_digest=report.get("input_claims_digest"), disclosure_check=report.get("disclosure_check"))


def compare_states(sealed_files, prior, expanded, digests):
    """DESIGN. Only compare matching populations. A change of evidence rule may change a state."""
    def indexed(rows):
        result = {}
        for row in rows:
            key = (*workbook_locator(row["at"]), row["family"])
            if key in result:
                refuse(f"ambiguous AISC classification at {key}", 1)
            result[key] = row["state"]
        return result

    current = indexed(expanded)
    historical = indexed(prior)
    changes = 0
    for key, state in sorted(historical.items()):
        if state != current[key]:
            file, sheet, cell, family = key
            line(stage="historical_state_change", file=file, sha256=digests[file], sheet=sheet,
                 cell=cell, family=family, through=state, expanded=current[key])
            changes += 1
    additions = [source for source in sealed_files if source["file"] in digests]
    if not additions or any("aisc_identity_states" not in source for source in additions):
        return changes, None
    compared = differences = 0
    for source in sorted(additions, key=lambda s: s["file"]):
        file = source["file"]
        for sheet, cell, family, state, reason in sorted(source["aisc_identity_states"]):
            actual = current[file, sheet, cell, family]
            compared += 1
            if state != actual:
                line(stage="aisc_state_difference", file=file, sha256=digests[file], sheet=sheet, cell=cell,
                     family=family, reader=state, reader_refusal=reason, importer=actual)
                differences += 1
    return changes, dict(compared=compared, agreed=compared - differences, different=differences)


def visible_ledger_counts(payload, mode):
    """Replay the visible totals used by the diff from the receipt's own records."""
    ledger = payload.get("identity_ledger")
    rows = payload.get("instances")
    if not isinstance(ledger, dict) or not isinstance(rows, list):
        refuse(f"the {mode} receipt is missing its visible identity ledger or records", 1)
    totals = dict.fromkeys(AISC_STATES, 0)
    families = set(AISC_FAMILIES.values())
    family_counts = Counter()
    for row in rows:
        state = row.get("state") if isinstance(row, dict) else None
        if not isinstance(state, str) or state not in totals:
            refuse(f"the {mode} receipt has an identity record without a valid state", 1)
        family = row.get("family")
        if not isinstance(family, str) or family not in families:
            refuse(f"the {mode} receipt has an identity record without a valid family", 1)
        totals[state] += 1
        family_counts[family, state] += 1

    submitted_total = ledger.get("instances")
    cited = isinstance(submitted_total, dict)

    def verify(value, expected, selector, field):
        actual = cited_count(value, "ledger.instance_count", selector) if cited else value
        if type(actual) is not int or actual != expected:
            refuse(f"the {mode} receipt has an invalid identity count at identity_ledger.{field}", 1)

    verify(submitted_total, len(rows), "instances", "instances")
    submitted = ledger.get("totals")
    if not isinstance(submitted, dict) or submitted.keys() != totals.keys():
        refuse(f"the {mode} receipt has an invalid identity count at identity_ledger.totals", 1)
    for state, count in totals.items():
        verify(submitted[state], count, f"instances[state={state}]", f"totals.{state}")
    if cited or "by_family" in ledger:
        groups = ledger.get("by_family")
        if not isinstance(groups, dict) or groups.keys() != families:
            refuse(f"the {mode} receipt has an invalid identity count at identity_ledger.by_family", 1)
        for family in sorted(families):
            group = groups[family]
            if not isinstance(group, dict) or group.keys() - {"basis"} != totals.keys():
                refuse(f"the {mode} receipt has an invalid identity count at identity_ledger.by_family.{family}", 1)
            for state in totals:
                verify(group[state], family_counts[family, state], f"instances[family={family},state={state}]",
                       f"by_family.{family}.{state}")
    return len(rows), totals


def visible_identity_details(payload, aisc_digests, mode):
    """Reconcile exceptions, refusals and not-published groups with visible identity rows."""
    ledger = payload["identity_ledger"]
    rows = payload["instances"]
    exception_states = ("ii", "iii", "iv")
    expected_exceptions = Counter((row["at"], row["family"], row["state"])
                                  for row in rows if row["state"] in exception_states)
    exceptions = ledger.get("exceptions")
    if not isinstance(exceptions, list):
        refuse(f"the {mode} receipt has an invalid identity_ledger.exceptions list", 1)
    observed_exceptions = Counter()
    for item in exceptions:
        fields = ("file", "sheet", "cell", "subject", "family", "state", "sha256")
        if not isinstance(item, dict) or not all(isinstance(item.get(key), str) and item[key] for key in fields):
            refuse(f"the {mode} receipt has a malformed identity_ledger.exceptions row", 1)
        file, sheet, cell = item["file"], item["sheet"], item["cell"]
        at = f"{file}:{sheet}!{cell}"
        if aisc_digests.get(file) != item["sha256"] or workbook_locator(at) != (file, sheet, cell):
            refuse(f"the {mode} receipt has an unbound identity_ledger.exceptions citation at {at}", 1)
        observed_exceptions[at, item["family"], item["state"]] += 1
    if observed_exceptions != expected_exceptions:
        refuse(f"the {mode} receipt's identity_ledger.exceptions do not match its visible identity rows", 1)

    sections = {"refused": "v", "not_published": "np"}
    groups = {section: ledger.get(section, []) for section in sections}
    for section, entries in groups.items():
        if not isinstance(entries, list):
            refuse(f"the {mode} receipt has an invalid identity_ledger.{section} list", 1)
    cited = any(isinstance(group, dict) and isinstance(group.get("count"), dict)
                for entries in groups.values() for group in entries)
    details = {}
    for section, state in sections.items():
        expected = Counter((row["at"], row["family"]) for row in rows if row["state"] == state)
        observed = Counter()
        details[section] = []
        for index, group in enumerate(groups[section]):
            members = group.get("instances") if isinstance(group, dict) else None
            path = f"identity_ledger.{section}[{index}]"
            value = group.get("count") if isinstance(group, dict) else None
            count = cited_count(value, "ledger.instance_count", f"{path}.instances") if cited else value
            if (not isinstance(members, list) or not members or type(count) is not int or count != len(members)
                    or not all(isinstance(group.get(key), str) and group[key] for key in ("reason", "reason_code"))):
                refuse(f"the {mode} receipt has an invalid {path} group", 1)
            for entry in members:
                at, colon, family = entry.rpartition(":") if isinstance(entry, str) else ("", "", "")
                location = workbook_locator(at)
                if not colon or not location or location[0] not in aisc_digests or family not in AISC_FAMILIES.values():
                    refuse(f"the {mode} receipt has an invalid {path} citation {entry!r}", 1)
                file, sheet, cell = location
                observed[at, family] += 1
                details[section].append(dict(file=file, sheet=sheet, cell=cell, sha256=aisc_digests[file], family=family,
                                             state=state, reason=group["reason"], reason_code=group["reason_code"]))
        if observed != expected:
            refuse(f"the {mode} receipt's identity_ledger.{section} groups do not match its visible identity rows", 1)
    return exceptions, details["refused"], details["not_published"]


def cited_census(payload):
    extraction = payload.get("extraction")
    return isinstance(extraction, dict) and isinstance(extraction.get("workbooks"), dict)


def source_count(source, field, cited):
    value = source.get(field)
    if cited:
        rule = "registry.bytes" if field == "bytes" else "io.census." + field
        return cited_count(value, rule, f"file:{source['file']}@{source['sha256']}")
    return value if count_value(value) else None


def census_matches(expected, source, cited, expected_bytes):
    if source is None:
        return False, False
    counts_match = {key: source_count(source, field, cited) == expected[key]
                    for key, field in CENSUS_COUNTS.items()}
    numeric_equal = counts_match["numeric"] and source.get("numeric_digest") == expected["digest"]
    bytes_equal = not cited or source_count(source, "bytes", cited) == expected_bytes
    return numeric_equal and all(counts_match.values()) and bytes_equal, numeric_equal


def extraction_totals_match(payload, mode):
    """Check the declared totals against the source rows in this receipt."""
    if "extraction" not in payload:
        return None
    totals = payload["extraction"]
    if not isinstance(totals, dict):
        line(stage="extraction_total_difference", mode=mode, field="extraction", expected="object", reported=totals)
        return False
    sources = payload["sources"]
    cited = cited_census(payload)
    expected = {"workbooks": len(sources)}
    for key, field in CENSUS_COUNTS.items():
        if key != "hidden":
            counts = [source_count(source, field, cited) for source in sources]
            expected[field] = sum(counts) if all(count is not None for count in counts) else None
    equal = True
    for field, want in expected.items():
        submitted = totals.get(field)
        rule = "registry.workbook_count" if field == "workbooks" else "io.census." + field
        got = cited_count(submitted, rule, "sources") if cited else submitted
        if want is None or not count_value(got) or got != want:
            line(stage="extraction_total_difference", mode=mode, field=field, expected=want, reported=submitted)
            equal = False
    return equal


def cmd_diff(ws, dir_, bound, expected_binary_sha=None, record=None):
    log = jsonl(os.path.join(dir_, "log.jsonl"))
    seal, oracle = sealed(dir_, log)
    preflight, receipt_digests, binary_sha = check_invocation_log(log, seal)
    if expected_binary_sha is not None and binary_sha != expected_binary_sha:
        refuse("the logged binary digest differs from the recorded blind binary", 1)
    if binary_sha is not None:
        try:
            retained_binary_sha = sha256_file(os.path.join(dir_, "run-binary", "fmine"))
        except OSError as e:
            refuse(f"cannot read the retained executable: {e}", 1)
        if retained_binary_sha != binary_sha:
            refuse("the retained executable differs from its logged SHA-256", 1)
    _, registered, registry_sha = registry(ws)
    sealed_files, oracle_ledger, expanded_population = sealed_population(oracle, registered, bound)
    pin, historical = historical_pin(ws, bound, registered)
    registry_logged = preflight is not None and "registry_sha256" in preflight
    if registry_logged and preflight["registry_sha256"] != registry_sha:
        refuse("the source registry changed after preflight", 1)
    binding = trial_binding(record, ws, bound, registry_sha, seal, pin, binary_sha)
    expected = {**preflight_event(seal, pin, registry_sha if registry_logged else None), **binding}
    if (binding or preflight is not None) and preflight != expected:
        refuse("the historical pin or oracle seal changed after preflight", 1)
    runs = {mode: read_run_receipt(dir_, mode, receipt_digests.get(mode)) for mode in ("all", "through")}
    for k, v in runs.items():
        if not isinstance(v.get("payload"), dict):
            refuse("the fmine run on %s has no payload (status %s, exit %s)" % (k, v.get("status"),
                                                                                 v.get("exit_code")), 1)
        p = v["payload"]
        code = v.get("exit_code")
        if v.get("status") != "ok" or type(code) is not int or code != 0:
            refuse("the fmine run on %s reported %s (exit %s)" % (k, v.get("status"), code), 1)
        if (v.get("schema_version") != "fmine.env.v1" or v.get("verb") != "assure public"
                or "refusal" not in v or v["refusal"] is not None):
            refuse(f"the {k} receipt must be a successful assure public v1 envelope without a refusal", 1)
        if not no_authority(v.get("flags")):
            refuse(f"the {k} receipt must carry exactly four false authority flags (INV-002)", 1)
        if p.get("issuer") != "barrick" or p.get("lane") != "public":
            refuse("the fmine run on %s is outside the Barrick public lane" % k, 1)
        through = bound if k == "through" else None
        if "through" not in p or p["through"] != through:
            refuse("the fmine run on %s reported through %s (expected %s)" % (k, p.get("through"), through), 1)
        if (not v.get("certificate") or v["certificate"] != p.get("state_root")
                or not v.get("anchor_id") or v["anchor_id"] != p.get("anchor_id")):
            refuse("the fmine run on %s has inconsistent root or anchor evidence" % k, 1)
    pay = {k: v["payload"] for k, v in runs.items()}
    prior = pay["through"]
    if sorted((s["file"], s["sha256"]) for s in prior["sources"]) != historical:
        refuse("the historical workbook population does not match the registry through " + bound, 1)
    pin_equal = prior["state_root"] == pin["state_root"] and prior["anchor_id"] == pin["anchor_id"]
    expanded_sources = pay["all"]["sources"]
    expanded_equal = expanded_population == sorted((s["file"], s["sha256"]) for s in expanded_sources)
    sources = {s["file"]: s for s in expanded_sources}
    source_counts = Counter(s["file"] for s in expanded_sources)
    registered_bytes = {source["file"]: source["bytes"] for source in registered}
    all_cited = cited_census(pay["all"])
    through_cited = cited_census(prior)
    census_equal = True
    source_bytes_equal = True
    numeric_expected = 0
    numeric_verified = 0
    for o in sorted(sealed_files, key=lambda o: o["file"]):
        name = o["file"]
        s = sources.get(name)
        equal, numeric_equal = census_matches(o, s, all_cited, registered_bytes[name])
        same_bytes = (source_counts[name] == 1 and s is not None
                      and bool(o.get("sha256")) and s.get("sha256") == o["sha256"])
        census_equal = census_equal and equal
        source_bytes_equal = source_bytes_equal and same_bytes
        verified = o["numeric"] if same_bytes and numeric_equal else 0
        numeric_expected += o["numeric"]
        numeric_verified += verified
        line(stage="census", file=name, registered=s is not None, equal=equal, source_bytes_equal=same_bytes,
             numeric_expected=o["numeric"], numeric_verified=verified)
    historical_census = oracle_ledger.get("historical_census")
    historical_census_equal = None
    if historical_census is not None:
        prior_sources = {s["file"]: s for s in prior["sources"]}
        historical_census_equal = True
        for name, expected in sorted(historical_census.items()):
            through_equal, _ = census_matches(expected, prior_sources.get(name), through_cited, registered_bytes[name])
            all_equal, _ = census_matches(expected, sources.get(name), all_cited, registered_bytes[name])
            line(stage="historical_census", file=name, through_equal=through_equal, all_equal=all_equal)
            historical_census_equal = historical_census_equal and through_equal and all_equal
    historic_files = {row["file"] for row in registered if row["kind"] == "aisc_reconciliation" and row["quarter"] <= bound}
    aisc_digests = {row["file"]: row["sha256"] for row in registered if row["kind"] == "aisc_reconciliation"}
    historical_keys = identity_keys(prior, historic_files, "historical")
    expanded_keys = identity_keys(pay["all"], aisc_digests, "expanded")
    retained_keys = Counter({key: count for key, count in expanded_keys.items() if key[0] in historic_files})
    historical_identity_equal = historical_keys == retained_keys
    for kind, differences in (("missing", historical_keys - retained_keys), ("unexpected", retained_keys - historical_keys)):
        for (file, sheet, cell, family), count in sorted(differences.items()):
            line(stage="historical_identity_difference", file=file, sheet=sheet, cell=cell, family=family,
                 difference=kind, count=count)
    coverage_equal = identity_coverage(expanded_keys, sealed_files, registered)
    all_count, all_totals = visible_ledger_counts(pay["all"], "all")
    _, prior_totals = visible_ledger_counts(prior, "through")
    exceptions, refusals, not_published = visible_identity_details(pay["all"], aisc_digests, "all")
    visible_identity_details(prior, aisc_digests, "through")
    changes = comparison = None
    if historical_identity_equal and coverage_equal is not False and expanded_equal and source_bytes_equal:
        changes, comparison = compare_states(sealed_files, prior["instances"], pay["all"]["instances"], aisc_digests)
    ledger = pay["all"]["identity_ledger"]
    sealed_table_refusals = oracle_ledger.get("aisc_table_refusals")
    sealed_refusal_scope = oracle_ledger.get("aisc_table_refusal_files")
    table_refusals_equal, table_refusal_scope = table_refusal_coverage(
        sealed_table_refusals, ledger["table_refusals"], aisc_digests, sealed_refusal_scope,
    )
    historic_table_refusals = [item for item in sealed_table_refusals or [] if item["file"] in historic_files]
    historic_refusal_scope = sorted(historic_files) if sealed_refusal_scope is not None else None
    historic_refusals_equal, historic_refusal_coverage = table_refusal_coverage(
        historic_table_refusals, prior["identity_ledger"].get("table_refusals"), historic_files,
        historic_refusal_scope, mode="through",
    )
    extraction_totals_equal = {mode: extraction_totals_match(pay[mode], mode) for mode in ("through", "all")}
    new_files = {o["file"] for o in sealed_files}
    new_exceptions = [e for e in exceptions if e["file"] in new_files]
    new_refusals = [r for r in refusals if r["file"] in new_files]
    new_not_published = [r for r in not_published if r["file"] in new_files]
    for e in new_exceptions:
        line(stage="new_instance", file=e["file"], sha256=e["sha256"], sheet=e["sheet"], cell=e["cell"], subject=e["subject"],
             family=e["family"], state=e["state"])
    for r in new_refusals:
        line(stage="new_refusal", **r)
    for r in new_not_published:
        line(stage="new_not_published", **r)
    for k in ("unregistered_headers", "table_refusals"):
        for item in ledger[k]:
            line(stage=k, item=item)
    line(stage="diff", bound=bound, root_all=pay["all"]["state_root"], root_through=pay["through"]["state_root"],
         census_equal=census_equal, source_bytes_equal=source_bytes_equal,
         historical_census_equal=historical_census_equal,
         extraction_totals_equal=extraction_totals_equal,
         new_numeric_cells={"expected": numeric_expected, "verified": numeric_verified,
                            "unverified": numeric_expected - numeric_verified},
         aisc_identity_population_equal=coverage_equal,
         aisc_table_refusal_coverage_equal=table_refusals_equal,
         aisc_table_refusal_scope=table_refusal_scope,
         historical_aisc_table_refusal_coverage_equal=historic_refusals_equal,
         historical_aisc_table_refusal_scope=historic_refusal_coverage,
         receipt_bytes_equal=True if receipt_digests else None,
         registry_bytes_equal=True if registry_logged else None,
         binary_sha256=binary_sha,
         expanded_population_equal=expanded_equal, sealed_census_population_equal=True,
         sealed_new_population_equal=True,
         historical_epoch=pin["registry_epoch"], historical_pin_root=pin["state_root"],
         historical_pin_anchor=pin["anchor_id"], historical_pin_equal=pin_equal,
         historical_identity_population_equal=historical_identity_equal,
         historical_state_changes=changes, new_aisc_states=comparison,
         counts={"through": prior_totals, "all": all_totals,
                 "oracle_census2": oracle_ledger["ledger"]},
         new_instances=all_count - retained_keys.total(),
         new_exceptions=len(new_exceptions), new_refusals=len(new_refusals), new_not_published=len(new_not_published))
    if not census_equal or not source_bytes_equal:
        refuse("the fmine run disagrees with the sealed workbook bytes or extraction census", 1)
    if coverage_equal is False:
        refuse("the new AISC identity population disagrees with the sealed reader", 1)
    if table_refusals_equal is False:
        refuse("AISC table refusals disagree with the sealed reader", 1)
    if historic_refusals_equal is False:
        refuse("historical AISC table refusals disagree with the sealed reader", 1)
    if not historical_identity_equal:
        refuse("the expanded historical AISC identity population disagrees with the bounded run", 1)
    if not expanded_equal:
        refuse("the expanded workbook population does not match the registry", 1)
    if not pin_equal:
        refuse(f"the historical assurance root or anchor changed through {bound}", 1)
    if historical_census_equal is False:
        refuse("the fmine runs disagree with the sealed historical workbook extraction census", 1)
    if False in extraction_totals_equal.values():
        refuse("the fmine run's extraction totals disagree with its workbook rows", 1)
    release_comparisons(pay["all"], registered, bound)
    if binding:
        line(stage="trial_comparison", **binding, binary_sha256=binary_sha, protocol_sha256=seal["protocol_sha256"])


if __name__ == "__main__":
    a = sys.argv[1:]
    if a[:1] == ["row"] and len(a) in (7, 10, 11):
        _, text, warnings = candidate(a[1], a[2], a[3], int(a[4]), a[5], a[6])
        if len(a) > 7:
            filing = dict(zip(FILING_FIELDS, a[7:]))
            try:
                filing["filing_page"] = int(filing["filing_page"])
            except ValueError:
                refuse("filing-page must be an integer")
            text += filing_toml(filing)
        sys.stdout.write(text)
    elif a[:1] == ["log-fetch"] and len(a) == 8:
        cmd_log_fetch(a[1], a[2], a[3], a[4], int(a[5]), a[6], a[7])
    elif a[:1] == ["rows"] and len(a) in (3, 4):
        cmd_rows(a[1], a[2], a[3:] == ["--dry-run"])
    elif a[:1] == ["oracle"] and len(a) == 3:
        from xl import WorkbookPartsError
        try:
            cmd_oracle(a[1], a[2])
        except WorkbookPartsError as error:
            refuse(f"cannot read independent workbook inputs: {error}")
    elif a[:1] == ["sealed"] and len(a) in (4, 6):
        cmd_sealed(*a[1:])
    elif a[:1] == ["binary"] and len(a) == 4:
        cmd_binary(a[1], a[2], a[3])
    elif a[:1] == ["diff"] and len(a) in (4, 5, 6):
        cmd_diff(*a[1:])
    else:
        sys.exit(__doc__)
