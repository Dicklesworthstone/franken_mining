"""Check a saved public assurance report against the registered Barrick workbooks, offline."""

import argparse
import contextlib
import hashlib
import importlib.util
import json
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ORACLE = ROOT / "scripts/oracle"
PROFILE = ROOT / "registries/sources/barrick.toml"
sys.path.insert(0, str(ORACLE))
import mine_stats_vintage_census as census


def check(args, extract):
    profile = tomllib.loads(PROFILE.read_text(encoding="utf-8"))
    directory = ROOT / profile["corpus_dir"]
    books = []
    for row in profile["source"]:
        if row["kind"] != "mine_stats" or (args.through and row["quarter"] > args.through):
            continue
        path = directory / row["file"]
        if path.stat().st_size != row["bytes"] or hashlib.sha256(path.read_bytes()).hexdigest() != row["sha256"]:
            raise ValueError(f"unregistered workbook bytes for {path.name}")
        books.append(path)
    # DESIGN. W1 locates the Mine Stats cells independently of the submitted report.
    subprocess.run([sys.executable, "-IB", ORACLE / "mine_stats_extract3.py", extract, *books],
                   check=True, stdout=sys.stderr, timeout=120)
    with contextlib.redirect_stdout(sys.stderr):
        return census.compare(PROFILE, directory, extract, args.report, registered=True,
                              through_cut=args.through, expected_digest=args.expected_population,
                              report_digest=args.report_sha256, cell=args.cell, review=bool(args.review))


def write_review(path, result):
    review = result.pop("review")
    template = Path(__file__).with_name("review.html").read_text(encoding="utf-8")
    if template.count("<!--WORKBOOK_DATA-->") != 1:
        raise ValueError("expected a single workbook data block in review.html")
    # The JSON is inert, including when a workbook cell contains a closing script tag.
    summary = {k: v for k, v in result.items() if k != "target"}
    data = json.dumps(dict(review, summary=summary), allow_nan=False, sort_keys=True, separators=(",", ":"))
    html = template.replace("<!--WORKBOOK_DATA-->", data.replace("<", "\\u003c")).encode("utf-8")
    with path.open("xb") as output:
        output.write(html)
    result["review_cases"] = len(review["cases"])
    result["review_sha256"] = hashlib.sha256(html).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path, nargs="?", help="saved fmine assure public JSON")
    parser.add_argument("--through", help="same cutoff as the report, e.g. 2026Q3")
    parser.add_argument("--cell", help="trace a Mine Stats or AISC cell, including separately labelled hidden tables")
    parser.add_argument("--prepare", action="store_true", help="read originals first and print the population digest")
    parser.add_argument("--expected-population", help="require the earlier --prepare result before reading the report")
    parser.add_argument("--report-sha256", help="require these exact report bytes")
    parser.add_argument("--extract", type=Path, help="retain the W1 extraction at a new private path")
    parser.add_argument("--review", type=Path, help="write a new offline HTML review of workbook findings and gold AISC changes")
    args = parser.parse_args()
    if args.prepare == bool(args.report) or (args.prepare and any(
            arg is not None for arg in (args.cell, args.expected_population, args.report_sha256, args.review))):
        parser.error("provide either a report or --prepare alone with its cutoff")
    if args.report and not args.report.is_file():
        parser.error(f"missing saved report {args.report}")
    if importlib.util.find_spec("openpyxl") is None:
        parser.error("this reader requires openpyxl 3.1.5. See repro/barrick/README.md")
    try:
        if args.extract:
            result = check(args, args.extract)
        else:
            with tempfile.TemporaryDirectory(prefix="fmine-check-") as scratch:
                result = check(args, Path(scratch) / "extract.json")
        if args.review:
            write_review(args.review, result)
    except (ValueError, KeyError, TypeError, AttributeError, IndexError, OSError, subprocess.SubprocessError) as error:
        parser.exit(1, f"workbook check failed: {error}\n")
    if args.prepare:
        print(result["population_sha256"])
    else:
        print(json.dumps({"checked": "registered_workbook_comparison", **result}, sort_keys=True))


if __name__ == "__main__":
    main()
