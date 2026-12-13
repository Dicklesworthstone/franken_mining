"""Read the six Hemlo operating shares into a new local transcription registry (bd-504e.4).

Usage: python3 -I scripts/oracle/hemlo_ownership.py NEW_REGISTRY [--workspace ROOT]
The existing local registry, if present, is preserved byte for byte as a prefix.
Poppler and MuPDF are software readers of the same filing. Neither is human review.
"""

import argparse
import hashlib
import json
import re
import subprocess
import tomllib
from pathlib import Path


# FACT (bd-504e). One-based PDF pages. FY2024 MD&A reserve interests do
# not establish operating ownership. The companion results release does.
PAGES = {"2024Q3": 28, "2024Q4": 12, "2025Q1": 22, "2025Q2": 27, "2025Q3": 28, "2025Q4": 12}
RESULTS = "Production and Cost Summary - Gold (continued)"
DIVESTED = "Operating Division Guidance – Divested Sites"


def operating_share(quarter, text):
    text = " ".join(text.split())
    if quarter == "2024Q4":
        heading = RESULTS + " For the three months ended For the years ended 12/31/24"
        table, context = RESULTS, r"Hemlo \(([^)]+)\) Gold produced"
    elif quarter == "2025Q4":
        heading = "Operating Division Guidance Our 2025 actual gold and copper production"
        table, context = DIVESTED, r"Divested Sites Hemlo \(([^)]+)\)"
    else:
        date = {"1": "3/31", "2": "6/30", "3": "9/30"}[quarter[-1]]
        heading = "Other Mines - Gold Summary of Operating and Financial Data For the three months ended "
        heading += date + "/" + quarter[2:4]
        table, context = "Operating Performance", r"Hemlo \(([^)]+)\), Ontario, Canada"
    if text.count(heading) != 1 or len(re.findall(r"\bHemlo\s*\(", text)) != 1:
        raise ValueError(f"{quarter}: missing or ambiguous operating table or ownership label")
    match = re.search(context, text.split(heading, 1)[1])
    if not match or match[1] != "100%":
        raise ValueError(f"{quarter}: operating evidence does not establish a whole share")
    return table, match[1]


def filing(profile, quarter):
    sources = [s for s in profile["source"] if s["kind"] == "aisc_reconciliation" and s["quarter"] == quarter]
    if len(sources) != 1:
        raise ValueError(f"{quarter}: expected one AISC reconciliation, found {len(sources)}")
    companion = quarter == "2024Q4"
    digest = sources[0].get("operating_ownership_pdf_sha256" if companion else "filing_pdf_sha256")
    docs = [d for d in profile["document"] if d["sha256"] == digest]
    if len(docs) != 1:
        raise ValueError(f"{quarter}: missing or ambiguous operating document link")
    doc = docs[0]
    suffix = "Results" if companion else "MD-A"
    if (doc["file"] != f"Barrick_{quarter[4:]}_{quarter[:4]}_{suffix}.pdf"
            or doc["kind"] != ("results_release" if companion else "mda") or doc["pages"] < PAGES[quarter]):
        raise ValueError(f"{quarter}: wrong operating document or page")
    return doc


def page_texts(root, profile, doc, page, *, include_raw=False):
    """Keep one file open across both readers. Poppler raw and layout are one reader."""
    path = root / doc.get("dir", profile["corpus_dir"]) / doc["file"]
    commands = {
        "poppler_layout": ["pdftotext", "-layout", "-f", str(page), "-l", str(page), "-", "-"],
        "mupdf_text": ["mutool", "draw", "-q", "-F", "txt", "-o", "-", "/dev/stdin", str(page)],
    }
    if include_raw:
        commands["poppler_raw"] = ["pdftotext", "-raw", "-f", str(page), "-l", str(page), "-", "-"]
    with path.open("rb") as source:
        for reader, command in commands.items():
            source.seek(0)
            data = source.read(doc["bytes"] + 1)
            if len(data) != doc["bytes"] or hashlib.sha256(data).hexdigest() != doc["sha256"]:
                raise ValueError(f"unregistered bytes for {path}")
            source.seek(0)
            text = subprocess.check_output(command, stdin=source, encoding="utf-8", timeout=30)
            source.seek(0)
            if source.read(len(data) + 1) != data:
                raise ValueError(f"{path}: changed source during {reader} read")
            yield reader, text


def readings(root, profile):
    if profile["issuer"] != "barrick" or profile["schema"] != "fmine.sources.v1":
        raise ValueError("expected the Barrick source profile")
    for quarter, page in PAGES.items():
        doc = filing(profile, quarter)
        for reader, text in page_texts(root, profile, doc, page):
            table, token = operating_share(quarter, text)
            yield dict(doc=doc["file"], doc_sha256=doc["sha256"], page=page, table=table,
                       row="Hemlo", col="Ownership", token=token,
                       quantity=f"workbook_ownership_hemlo_{quarter.lower()}",
                       unit="percent", basis="operating_site_ownership", period=quarter,
                       reader=reader, reader_kind="agent")


def merge(base, additions):
    registry = tomllib.loads(base.decode())
    schemas = ("fmine.transcriptions.v1", "fmine.transcriptions.v2")
    if registry["issuer"] != "barrick" or registry["schema"] not in schemas:
        raise ValueError("expected a Barrick transcription registry")
    existing = list(registry.get("entry", []))
    new = []
    for row in additions:
        seen = set()
        for old in existing:
            if old["reader"] == row["reader"] and old.get("reader_kind", "agent") != "agent":
                raise ValueError(f"conflicting reader kind for {row['reader']}")
            same_cell = all(old[k] == row[k] for k in ("doc", "page", "table", "row", "col"))
            if row["quantity"].startswith(("guidance_", "aisc_price_assumption_")):
                # Each guidance vintage carries its own assumptions, even within a single FY.
                same_scope = old["doc"] == row["doc"] and old["quantity"] == row["quantity"]
            else:
                same_scope = old["quantity"] == row["quantity"] or (
                    old["quantity"].startswith("workbook_ownership_") and old["row"] == row["row"]
                    and old["period"] == row["period"])
            if not (same_cell or same_scope):
                continue
            if any(old[k] != v for k, v in row.items() if k not in ("reader", "reader_kind")):
                raise ValueError(f"conflicting operating evidence for {row['doc']} {row['quantity']}")
            if old["reader"] in seen or (old["reader"] == row["reader"] and old != row):
                raise ValueError(f"duplicate or ambiguous reader for {row['period']}")
            seen.add(old["reader"])
        if row["reader"] not in seen:
            existing.append(row)
            new.append("\n[[entry]]\n" + "".join(f"{k} = {json.dumps(v, ensure_ascii=False)}\n" for k, v in row.items()))
    return base + "".join(new).encode()


def registry_parser(description):
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("output", type=Path)
    parser.add_argument("--workspace", type=Path, default=Path(__file__).resolve().parents[2])
    return parser


def write_registry(args, read):
    root = args.workspace
    profile = tomllib.loads((root / "registries/sources/barrick.toml").read_text(encoding="utf-8"))
    current = root / "registries/transcriptions/barrick.toml"
    try:
        base = current.read_bytes()
    except FileNotFoundError:
        if current.is_symlink():
            raise
        base = b'schema = "fmine.transcriptions.v2"\nissuer = "barrick"\n'
    data = merge(base, read(root, profile))
    with args.output.open("xb") as target:
        target.write(data)
    print(f"sha256={hashlib.sha256(data).hexdigest()} bytes_added={len(data) - len(base)}")


if __name__ == "__main__":
    try:
        write_registry(registry_parser(__doc__).parse_args(), readings)
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error)) from error
