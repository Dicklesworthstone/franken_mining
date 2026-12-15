"""JV-sensitive offline comparison of public gold production and sales (BD-346.S1/S3)."""

import argparse
import hashlib
import json
import math
import re
import subprocess
import sys
import tomllib
from datetime import date
from fractions import Fraction as F
from html import escape
from html.parser import HTMLParser
from io import BytesIO
from itertools import combinations
from pathlib import Path
from xml.etree import ElementTree as ET

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts/oracle"))
import xl
from hemlo_ownership import page_texts

# FACT. Pre-2026 pairs from fmine-public/src/mirror.rs (E457, E672, E560).
# SOKIMO's 10% is outside the two Kibali readings. Never renormalize the shares.
NGM, PV, KIBALI = "Nevada Gold Mines", "Pueblo Viejo", "Kibali"
NGM_SITES = ("Carlin", "Cortez", "Turquoise Ridge", "Phoenix")
PAIRS = {NGM: ("newmont", "61.5", "38.5"), PV: ("newmont", "60", "40"),
         KIBALI: ("anglogold_ashanti", "45", "45")}
YEARS = (2023, 2024, 2025)
ENDS = ("March 31", "June 30", "September 30", "December 31")
QUARTERS = ((2025, 1), (2025, 2), (2025, 3), (2025, 4), (2026, 1), (2026, 2), (2026, 3))
NOTICE = ("JV-sensitive · From public filings. No affiliation with either issuer implied. "
          "Automated review only. Human transcription and operating scope require confirmation.")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def registered(path, pin):
    if not path.is_file():
        raise ValueError(f"FMINE-REF-506 · missing {pin['file']}")
    require(path.stat().st_size == pin["bytes"], f"FMINE-REF-505 · size differs for {pin['file']}")
    raw = path.read_bytes()
    require(hashlib.sha256(raw).hexdigest() == pin["sha256"], f"FMINE-REF-505 · digest differs for {pin['file']}")
    return raw


def original(rows, name, year, q=4):
    matches = [r for r in rows if r["file"] == name]
    require(len(matches) == 1, f"expected one registered original for {name}")
    pin = matches[0]
    require(pin.get("release", pin.get("quarter")) == f"{year}Q{q}"
            and date.fromisoformat(pin["published_at"]) > date(year, q*3, (31, 30, 30, 31)[q-1]),
            f"invalid period for {name}")
    return pin


def clean(text):
    return " ".join(text.split())


class Rows(HTMLParser):
    """Read one original HTML table in source order, counting unexpanded cells."""

    def __init__(self):
        super().__init__()
        self.rows = []
        self.cell = None

    def handle_starttag(self, tag, attrs):
        if tag == "tr":
            self.rows.append([])
        if tag in ("td", "th"):
            self.cell = []

    def handle_data(self, data):
        if self.cell is not None:
            self.cell.append(data)

    def handle_endtag(self, tag):
        if tag in ("td", "th"):
            self.rows[-1].append(clean("".join(self.cell)))
            self.cell = None


def xml_grid(table):
    return [[clean("".join(c.itertext())) for c in row if c.tag.rsplit("}", 1)[-1] in ("td", "th")]
            for row in table.findall(".//{*}tr")]


def filing(raw, wanted):
    # DESIGN. SEC inline XBRL is XHTML. Compare a namespace-aware parse of the
    # complete filing with HTML tokenization of independently located tables.
    body = ET.fromstring(raw).find("{*}body")
    tables = body.findall(".//{*}table")
    starts = list(re.finditer(rb"<table\b", raw, re.IGNORECASE))
    require(len(starts) == len(tables), "FMINE-REF-202 · table counts disagree")
    result = {}
    for t in wanted:
        start = starts[t - 1].start()
        stop = raw.index(b"</table>", start) + len(b"</table>")
        parser = Rows()
        parser.feed(raw[start:stop].decode("utf-8"))
        parser.close()
        grid = xml_grid(tables[t - 1])
        require(grid == parser.rows, f"FMINE-REF-202 · HTML and XML readings disagree at table {t}")
        result[t] = grid
    return result, clean(" ".join(body.itertext()))


def token(value):
    require(re.fullmatch(r"(?:0|[1-9]\d*|[1-9]\d{0,2}(?:,\d{3})+)", value), "expected integer koz")
    return int(value.replace(",", ""))


def reading(pin, at, amount, share, basis, **context):
    token(amount)
    return dict(file=pin["file"], sha256=pin["sha256"], published=pin["published_at"],
                published_basis=pin["published_at_basis"], at=at, raw=amount,
                percent=share, basis=basis, **context)


def row_for(table, label):
    hits = [(i, row) for i, row in enumerate(table, 1) if row and row[0] == label]
    require(len(hits) == 1, f"expected one row for {label}")
    return hits[0]


def newmont(pin, raw, year, q=None):
    # FACT. The production summary reports Pueblo Viejo below the equity
    # method heading. Its ounces do not belong to the consolidated sales table.
    if q:
        prod, detail = {2025: ((63, 76), (71, 85), (70, 84)),
                        2026: ((60, 69), (65, 75), (65, 75))}[year][q-1]
        tables, text = filing(raw, (13, prod, detail))
    else:
        scope, prod = {2023: (24, 80), 2024: (22, 81), 2025: (23, 74)}[year]
        tables, text = filing(raw, (13, scope, 25, prod))
    # FACT. The 10-Q and FY2025 summaries continue onto t14 before the notes.
    summary = tables[13]
    heading, _ = row_for(summary, "Attributable gold ounces (thousands):")
    note_table = 14 if q or year == 2025 else 13
    sale_row, _ = row_for(summary, "Sold (2)")
    exclusion = "Attributable gold ounces sold excludes ounces related to the Pueblo Viejo mine"
    before, found, _ = raw.partition(exclusion.encode())
    require(summary[2][5 if year == 2023 or q == 1 else 1] == str(year)
            and summary[sale_row-2][0].startswith("Produced") and sale_row > heading
            and text.count("(2) " + exclusion) == 1 and found and before.count(b"<table") == note_table,
            "FMINE-REF-202 · expected the Pueblo Viejo attributable sales exclusion")
    results = tables[prod]
    require(results[1][1] == "Gold or Other Metals Produced" and results[2][1] == str(year)
            and results[3][:2] == ["Gold", "(ounces in thousands)"], "wrong gold column")
    pi, pv = row_for(results, "Pueblo Viejo (40%)")
    require(results[pi-2][0].startswith("Attributable gold from equity method investments")
            and results[pi-2][1] == "(ounces in thousands)", "Pueblo Viejo equity basis is missing")
    ni, ngm = row_for(results, "NGM")
    readings = {
        (PV, "production"): reading(pin, f"t{prod} r{pi} c2", pv[1], "40", f"t{prod} r{pi} c1 · equity method"),
        (PV, "sales_note"): {"file": pin["file"], "sha256": pin["sha256"], "published": pin["published_at"],
                             "at": f"t13 r{sale_row} c1 · note 2 after t{note_table}"},
    }
    if q:
        end = ENDS[q-1]
        sales = tables[detail]
        si, amounts = row_for(sales, "NGM")
        require(results[2][0] == f"Three Months Ended {end},"
                and sales[1][0] == f"Three Months Ended{end}, {year}" and sales[2][0] == "Gold"
                and sales[1][17] == "Ounces (000) Sold", "wrong quarter or sales column")
        owner = "38.5% interest in NGM"
        require(text.count(owner) == 1 and raw.count(owner.encode()) == 1, "FMINE-REF-104 · NGM interest")
        readings[NGM, "production"] = reading(pin, f"t{prod} r{ni} c2", ngm[1], "38.5", owner)
        readings[NGM, "sales"] = reading(pin, f"t{detail} r{si} c26", amounts[25], "38.5", owner,
                                         scale=f"t{detail} r2 c18 · thousands sold")
        return readings
    description = tables[scope][1][0]
    require(description.startswith("NGM, Nevada, U.S. (38.5% owned)")
            and all(s in description for s in ("proportionate consolidation", "Carlin", "Cortez",
                                                "Turquoise Ridge", "Phoenix", "Long Canyon")),
            "FMINE-REF-104 · NGM ownership or property description changed")
    detail = tables[25]
    di, quantities = row_for(detail, "NGM")
    sold = {2023: 34, 2024: 33, 2025: 31}[year]
    require(detail[1][1] == "Mining and Production Detail (1)" and detail[2][0].endswith(f"December 31, {year}")
            and detail[2][9] == "Ounces Produced" and detail[2][11] == "Ounces Sold"
            and detail[3][-1] == "Consolidated" and len(quantities) == sold + 1
            and "amounts are reported in thousands" in text.partition("Mining and Production Detail (1)")[2][:2000]
            and quantities[27] == ngm[1], "NGM production, sales or scale is inconsistent")
    owner = f"t{scope} r2 c1 · proportionate consolidation · property list includes Long Canyon"
    return {
        (NGM, "production"): reading(pin, f"t{prod} r{ni} c2", ngm[1], "38.5", owner,
                                    corroboration=f"t25 r{di} c28"),
        (NGM, "sales"): reading(pin, f"t25 r{di} c{sold}", quantities[sold-1], "38.5", owner,
                               scale="t25 note 1 · thousands"),
        **readings,
    }


class OperatingTables(Rows):
    """Locate the original 6-K tables independently of the XML byte ranges."""

    def __init__(self):
        super().__init__()
        self.tables = []
        self.inside = False

    def handle_starttag(self, tag, attrs):
        if tag == "table":
            require(not self.inside, "FMINE-REF-202 · nested operating table")
            self.rows = []
            self.inside = True
        elif self.inside:
            super().handle_starttag(tag, attrs)

    def handle_endtag(self, tag):
        if tag == "table":
            require(self.inside and self.cell is None, "FMINE-REF-202 · incomplete operating table")
            self.tables.append(self.rows)
            self.inside = False
        elif self.inside:
            super().handle_endtag(tag)


def kibali_quarter(pin, raw, year, q):
    # FACT. The 6-K wrappers use HTML void elements. Parse the selected original
    # table bytes as XML without repairing them or normalizing markup first.
    parser = OperatingTables()
    parser.feed(raw.decode("utf-8"))
    parser.close()
    tables = re.findall(rb"<table\b.*?</table>", raw, re.DOTALL | re.IGNORECASE)
    require(not parser.inside and len(tables) == len(parser.tables), "FMINE-REF-202 · 6-K table count")
    prod = 4 if year == 2025 and q in (2, 3) else 5
    readings = {}
    for t, metric, title in ((prod, "production", "gold production"), (prod+3, "sales", "gold sold")):
        grid = xml_grid(ET.fromstring(tables[t-1]))
        require(grid == parser.tables[t-1], f"FMINE-REF-202 · 6-K readers disagree at table {t}")
        require([s.lower() for s in grid[1][:3]] == [title + " (000 ounces)", "", "quarter"],
                "FMINE-REF-202 · wrong 6-K measure or scale")
        require([r[1] for r in grid[2:5]] == ["ended", ENDS[q-1][:3], str(year)],
                "FMINE-REF-202 · wrong 6-K quarter")
        i, data = row_for(grid, "Kibali - Attributable 45%(1)")
        readings[KIBALI, metric] = reading(pin, f"t{t} r{i} c3", data[2], "45", f"t{t} r{i} c1 · attributable")
    return readings


def anglogold(pin, raw, year):
    sold = {2023: 67, 2024: 74, 2025: 84}[year]
    tables, _ = filing(raw, (27, sold))
    prod, sales = tables[27], tables[sold]
    require(prod[1][1].lower() in ("attributable gold production(000oz)", "gold production(000oz)")
            and sales[2][0] == f"For the year ended 31 December {year}" and sales[6][2] == "Kibali",
            "wrong AngloGold production, year or sales column")
    pi, data = row_for(prod, "Kibali (Attr. 45%)")
    si, ounces = row_for(sales, "Gold sold - oz (000)" + ("(2)" if year == 2023 else ""))
    owner = f"t27 r{pi} c1 · attributable"
    return {
        (KIBALI, "production"): reading(pin, f"t27 r{pi} c2", data[1], "45", owner),
        (KIBALI, "sales"): reading(pin, f"t{sold} r{si} c3", ounces[2], "45", owner,
                                   column=f"t{sold} r7 c3 · Kibali"),
    }


def claims(report, tab="YTD"):
    envelope = json.loads(report)
    flags = {"reserve_disclosure_claim", "execution_authorized", "geotechnical_signoff", "regulatory_compliance_claim"}
    require(envelope["schema_version"] == "fmine.env.v1" and envelope["verb"] == "assure public"
            and envelope["status"] == "ok" and envelope["exit_code"] == 0 and envelope["refusal"] is None
            and set(envelope["flags"]) == flags and all(v is False for v in envelope["flags"].values()),
            "expected a successful public assurance report with no authority")
    p = envelope["payload"]
    require(p["issuer"] == "barrick" and p["lane"] == "public"
            and p["public_claims"]["schema"] == "fmine.public_claims.v1", "expected Barrick public Claims")
    result = {}
    for item in p["public_claims"]["cells"]:
        if ((item["subject"] in PAIRS or item["subject"] in NGM_SITES)
                and f":{tab}!" in item["at"] and item["line"].startswith("summary:au_")):
            require(item["at"] not in result, f"duplicate Claim at {item['at']}")
            result[item["at"]] = item
    return result


def barrick(pin, raw, year, cells, q=None):
    tab = "QTD" if q else "YTD"
    period = f"{year}Q{q}" if q else f"{year}FY"
    span = f"three months ended {ENDS[q-1]}" if q else "twelve months ended December 31"
    sheet = xl.load(BytesIO(raw))[tab]
    columns = {"B": ("prod_100", "produced (000s ozs 100% basis)"),
               "C": ("prod_attr", "produced (000s ozs attributable share)"),
               "D": ("sold_attr", "sold (000s ozs attributable share)")}
    require(sheet["A3"] == f"For the {span}," and sheet["B3"] == str(year)
            and all(sheet[c+"4"] == "Gold " + label for c, (_, label) in columns.items()),
            f"wrong gold unit, basis or period in {pin['file']}")
    if year == 2023:
        # DESIGN. The registered extension is outside the M0 assurance population.
        from openpyxl import load_workbook
        book = load_workbook(BytesIO(raw), data_only=True, read_only=True)
        try:
            second = {c.coordinate: str(c.value) for row in book["YTD"] for c in row if c.value is not None}
        finally:
            book.close()
    result = {}

    def extract(asset, share):
        four_sites = False
        label = (asset + " LLC" if asset == NGM else asset) + f" ({share}%)"
        refs = [k for k, v in sheet.items() if re.fullmatch(r"A\d+", k) and re.fullmatch(re.escape(label)+r"\d*", v)]
        require(len(refs) == 1, f"FMINE-REF-104 · expected one {label} in {pin['file']}")
        ref = refs[0]
        scope = f"{tab}!{ref}"
        if asset == NGM:
            footnote = sheet[ref][len(label):]
            notes = [k for k, v in sheet.items() if v.startswith(footnote+" ") and "61.5% interest in Carlin" in v]
            require(len(notes) == 1, f"FMINE-REF-104 · missing NGM perimeter in {pin['file']}")
            note = sheet[notes[0]]
            require(all(site in note for site in NGM_SITES),
                    "FMINE-REF-104 · NGM operating scope changed")
            if "Long Canyon" not in note:
                four_sites = True
                membership = "four operations named, Long Canyon omitted"
            elif "care and maintenance" in note:
                membership = "Long Canyon through end of 2023"
            else:
                membership = "five operations including Long Canyon"
            scope += f" · {tab}!{notes[0]} · {membership}"
        for col, (line, _) in columns.items():
            if asset in NGM_SITES and col == "D":
                continue
            addr = col + ref[1:]
            key = f"{pin['file']}:{tab}!{addr}"
            value = sheet[addr]
            owner = "100" if col == "B" else share
            if year == 2023:
                keys = [addr, ref, "A3", "B3", col+"4"]
                if asset == NGM:
                    keys.extend(notes)
                require(all(sheet[k] == second[k] for k in keys),
                        f"FMINE-REF-202 · workbook readers differ at {key}")
            else:
                claim = cells.get(key)
                basis = ({"kind": "consolidated100"} if col == "B" else
                         {"kind": "attributable", "share": str(F(share)/100), "source": "printed"})
                require(claim and claim["issuer"] == "barrick" and claim["subject"] == asset
                        and claim["line"] == f"summary:au_{line}_koz" and claim["ownership_basis"] == basis
                        and claim["period"] == period and claim["vintage"] == f"{year}Q{q or 4}"
                        and claim["sha256"] == pin["sha256"] and claim["unit"] == "koz"
                        and claim["value"]["kind"] == "number" and claim["value"]["displayed"] == value
                        and claim["value"]["stored"] == value and claim["label_as_printed"] == sheet[col+"4"],
                        f"FMINE-REF-202 · missing or inconsistent assurance Claim at {key}")
            result[asset, col] = reading(pin, f"{tab}!{addr}", value, owner, f"{scope} · {tab}!{col}4")
        return four_sites

    operations = {}
    for asset, (_, share, _) in PAIRS.items():
        if not extract(asset, share):
            continue
        # DESIGN. Localize an internal separation without changing the partner verdict.
        totals = {"project": result[asset, "B"], "barrick": result[asset, "C"]}
        if compare(totals)["status"] == "separated":
            for site in NGM_SITES:
                extract(site, share)
                pair = {"project": result[site, "B"], "barrick": result[site, "C"]}
                operations[site] = {"sources": pair, **compare(pair)}
    return result, operations


def compare(sources):
    """Intersect the closed half-step boxes on the common project basis in thousand ounces."""
    require(len(sources) >= 2, "FMINE-REF-201 · need at least two readings")
    boxes = {}
    for role, src in sorted(sources.items()):
        factor = F(src["percent"]) / 100
        require(0 < factor <= 1, "FMINE-REF-104 · expected positive ownership up to 100%")
        center = token(src["raw"])
        boxes[role] = (max(0, 2*center-1) / (2*factor), (2*center+1) / (2*factor))
    lo, hi = max(b[0] for b in boxes.values()), min(b[1] for b in boxes.values())
    if lo <= hi:
        return {"status": "overlap", "bounds": boxes, "common": (lo, hi)}
    # DESIGN. In one dimension a disjoint pair is already an inclusion-minimal conflict.
    pairs = [(a, b) for a, b in combinations(boxes, 2)
             if boxes[a][1] < boxes[b][0] or boxes[b][1] < boxes[a][0]]
    return {"status": "separated", "bounds": boxes, "separation": lo-hi, "disjoint_pairs": pairs}


def conditional_ranges(row):
    """Keep Barrick's project interval intact when testing alternate partner prints and scope."""
    pct = F(row["sources"]["partner"]["percent"]) / 100
    bounds = [v for key, v in row["bounds"].items() if key != "partner"]
    lo, hi = max(b[0] for b in bounds), min(b[1] for b in bounds)
    if lo > hi:
        return {"compatible_prints": None}
    result = {"compatible_prints": (math.ceil(lo*pct - F(1, 2)), math.floor(hi*pct + F(1, 2)))}
    low, high = row["bounds"]["partner"]
    if "exclusion" in row and hi < low:
        # DESIGN. Difference of project ranges, never an attributed site amount.
        result["extra_scope_if_only_cause"] = (low-hi, high-lo)
    return result


def exclusion(root, profile, book, cutoff, year, metric):
    docs = [d for d in profile["document"] if d["sha256"] == book["filing_pdf_sha256"]]
    require(len(docs) == 1 and docs[0]["file"] == f"Barrick_Q4_{year}_MD-A.pdf" and docs[0]["kind"] == "mda",
            "FMINE-REF-505 · expected the companion annual MD&A")
    doc = docs[0]
    require(doc["published_at"] <= cutoff, "FMINE-REF-108 · MD&A after cutoff")
    if metric == "production":
        page = {2024: 72, 2025: 66}[year]
        anchor = "Starting Q1 2024, we have ceased to include production or non-GAAP cost metrics for Long Canyon"
        finding = "Barrick excludes Long Canyon production starting in Q1 2024."
    else:
        page = {2024: 62, 2025: 60}[year]
        anchor = ("Ounces sold - attributable basis - Excludes Pierina, which was producing incidental ounces "
                  "until December 31, 2023 while in closure. It also excludes Long Canyon which is producing "
                  "residual ounces from the leach pad")
        finding = "Barrick excludes residual Long Canyon ounces from attributable sales."
    readers = {reader for reader, text in page_texts(root, profile, doc, page) if clean(text).count(anchor) == 1}
    require(readers == {"poppler_layout", "mupdf_text"},
            f"FMINE-REF-202 · unconfirmed exclusion at {doc['file']}:p{page}")
    return {"file": doc["file"], "sha256": doc["sha256"], "published": doc["published_at"],
            "page": page, "finding": finding}


def build(report, cutoff, archive=None, root=ROOT, *, quarters=False):
    require(date.fromisoformat(cutoff).isoformat() == cutoff, "expected a YYYY-MM-DD cutoff")
    def profile(issuer):
        reg = tomllib.loads((ROOT / "registries/sources" / f"{issuer}.toml").read_text(encoding="utf-8"))
        require(reg["issuer"] == issuer and reg["schema"] == "fmine.sources.v1", "wrong issuer registry")
        return reg

    main = profile("barrick")
    partners = {name: profile(name) for name in ("newmont", "anglogold_ashanti")}
    extra = tomllib.loads(Path(__file__).with_name("2023Q4.toml").read_text(encoding="utf-8"))
    cells = claims(report, "QTD" if quarters else "YTD")
    rows = []
    for year, q in QUARTERS if quarters else [(year, None) for year in YEARS]:
        old = year == 2023
        book = original((extra if old else main)["source"], f"Barrick_Q{q or 4}_{year}_Mine_Stats.xlsx",
                        year, q or 4)
        left, operations = {}, {}
        if book["published_at"] <= cutoff and (not old or archive):
            path = archive if old else root / main["corpus_dir"] / book["file"]
            left, operations = barrick(book, registered(path, book), year, cells, q)
        for name, prefix, reader in (("newmont", "nem", newmont), ("anglogold_ashanti", "au", anglogold)):
            reg = partners[name]
            if q and name == "anglogold_ashanti":
                matches = [d for d in reg["html"] if d["release"] == f"{year}Q{q}"
                           and d["published_at_basis"].startswith("FACT: SEC 6-K ")]
                require(len(matches) == 1, "FMINE-REF-201 · expected one operating statistics 6-K")
                pin = original(reg["html"], matches[0]["file"], year, q)
            else:
                end = ("0331", "0630", "0930", "1231")[(q or 4)-1]
                pin = original(reg["html"], f"{prefix}-{year}{end}.htm", year, q or 4)
            missing_q4 = q == 4 and name == "newmont"
            eligible = pin["published_at"] <= cutoff
            right = {}
            if eligible and not missing_q4:
                raw = registered(root / reg["corpus_dir"] / pin["file"], pin)
                if q:
                    quarter_reader = newmont if name == "newmont" else kibali_quarter
                    right = quarter_reader(pin, raw, year, q)
                else:
                    right = reader(pin, raw, year)
            for asset, (issuer, _, share) in PAIRS.items():
                if issuer != name:
                    continue
                for metric in ("production", "sales"):
                    sources = {}
                    row = {"year": year, "asset": asset, "metric": metric, "partner": name, "sources": sources}
                    if q:
                        row["quarter"] = f"{year}Q{q}"
                    if left:
                        if metric == "production":
                            sources["project"] = left[asset, "B"]
                        sources["barrick"] = left[asset, "C" if metric == "production" else "D"]
                    if partner := right.get((asset, metric)):
                        require(partner["percent"] == share, f"FMINE-REF-104 · unexpected share for {asset}")
                        sources["partner"] = partner
                    if book["published_at"] > cutoff or (not eligible and not missing_q4):
                        row.update(status="unavailable", reason="FMINE-REF-108 · filing after cutoff")
                    elif missing_q4:
                        row.update(status="unavailable", reason="FMINE-REF-201 · no standalone Q4 10-Q. "
                                   "An annual figure cannot substitute for a quarter.")
                    elif asset == NGM and (year, q) == (2026, 3):
                        row.update(status="unavailable", reason="FMINE-REF-104 · confirm the effective date and "
                                   "equity terms of the NGM agreement before comparing this quarter. "
                                   "The percentages shown are reported interests.")
                    elif not left:
                        row.update(status="unavailable", reason="FMINE-REF-201 · supply the original " + book["file"])
                    elif not partner:
                        require((asset, metric) == (PV, "sales"), "FMINE-REF-201 · missing partner reading")
                        row.update(status="unavailable", reason="FMINE-REF-201 · Newmont explicitly excludes "
                                   "Pueblo Viejo from attributable gold ounces sold. A separate sales figure "
                                   "is needed.", context=right[asset, "sales_note"])
                    else:
                        row.update(compare(sources))
                        if asset == NGM and metric == "production" and operations:
                            row["operations"] = operations
                        if asset == NGM and not old and not q:
                            row["exclusion"] = exclusion(root, main, book, cutoff, year, metric)
                        row.update(conditional_ranges(row))
                    rows.append(row)
    return {"notice": NOTICE, "as_of": cutoff, "unit": "koz", "rows": rows,
            "review_status": "automated_conditional", "assurance_sha256": hashlib.sha256(report).hexdigest()}


def decimal(x, upper=False):
    ticks = (math.ceil if upper else math.floor)(x * 1000)
    return f"{ticks // 1000:,}.{ticks % 1000:03d}".rstrip("0").rstrip(".")


def display(bounds):
    lo, hi = bounds
    a, b = decimal(lo), decimal(hi, True)
    return a if a == b else f"{a}–{b}"


def render(data):
    rows = data["rows"]
    quarterly = "quarter" in rows[0]
    period_type = "quarterly" if quarterly else "annual"
    summary, evidence = [], []
    questions = []
    if quarterly and any("bounds" in r and r["asset"] == NGM for r in rows):
        questions.append("Check whether the Nevada Gold Mines totals cover the same operations and dates. "
                         "If the two Barrick ranges are disjoint, check the ownership calculation first.")
    elif not quarterly and any(r["asset"] == NGM and "partner" in r["sources"] for r in rows):
        questions.append("For Nevada Gold Mines, check which operations and closing dates each figure covers, "
                         "especially Long Canyon. A property description alone cannot establish which ounces "
                         "entered the total. A gap alone cannot identify an error or its cause.")
    if any("context" in r for r in rows):
        questions.append("For Pueblo Viejo, seek separate attributable sales.")
    if any(r["asset"] == KIBALI and "bounds" in r for r in rows):
        questions.append("For Kibali, each reporter holds 45%. Their shares do not exhaust the project.")
    prompts = f'<aside><h2>What to ask the operators</h2>{" ".join(questions)}</aside>' if questions else ""
    roles = {"project": "Barrick · project", "barrick": "Barrick · share", "partner": "Partner · share"}
    largest, focus = 0, ""
    internal = []
    for i, row in enumerate(rows):
        state = row["status"]
        partner = "Newmont" if row["partner"] == "newmont" else "AngloGold Ashanti"
        period = row.get("quarter", f'FY{row["year"]}')
        heading = f'{row["asset"]} · {period} · {row["metric"].title()}'
        title = f'<a href="#case{i}">{row["metric"].title()}</a>'
        if state == "unavailable":
            result = "Unavailable"
            explanation = escape(row["reason"])
        else:
            common = state == "overlap"
            result = ("Overlap · " + display(row["common"]) if common else
                      "Gap ≥ " + decimal(row["separation"]))
            prints = row["compatible_prints"]
            explanation = ("No common quantity fits the Barrick rows. Check the ownership calculation first."
                           if prints is None else
                           f"At the stated share, the Barrick figures are compatible with {partner} reporting "
                           f"<b>{display(prints)} koz</b> under this rounding rule.")
            if not common:
                if row["metric"] == "production" and row["separation"] > largest:
                    largest = row["separation"]
                    focus = (f'<aside><b>Largest production gap · <a href="#case{i}">{row["asset"]}, '
                             f'{period}</a></b><p>At least {decimal(largest)} koz separate the project ranges '
                             f'if both companies count the same operations. {explanation} '
                             f'{partner} reported {row["sources"]["partner"]["raw"]} koz. Check scope first.</p></aside>')
                explanation += " Separated pairs include " + ", ".join(
                    roles[a] + " / " + roles[b] for a, b in row["disjoint_pairs"]) + "."
        cells, lines = [], []
        for role, name in roles.items():
            src = row["sources"].get(role)
            if src is None:
                cells.append("<td>—</td>")
                continue
            raw = f'{token(src["raw"]):,} <small>({src["percent"]}%)</small>'
            cells.append(f"<td>{raw}</td>")
            normalized = display(row["bounds"][role]) + " koz" if "bounds" in row else "—"
            at = " · ".join(src[k] for k in ("at", "basis", "corroboration", "column", "scale") if k in src)
            timing = "Inferred release" if src["published_basis"].startswith("INFERENCE") else "Filed"
            lines.append(f'<div class="line"><b>{name if role != "partner" else partner} · {raw}</b>'
                         f'<strong>{normalized}</strong><code>{escape(src["file"])} · {escape(at)}</code>'
                         f'<code>{timing} {src["published"]} · SHA-256 {src["sha256"]}</code></div>')
        if "context" in row:
            src = row["context"]
            lines.append(f'<code>Sales exclusion · {src["file"]} · {src["at"]} · SHA-256 {src["sha256"]}</code>')
        if "operations" in row:
            sites = row["operations"]
            separated = [site for site, check in sites.items() if check["status"] == "separated"]
            if separated:
                internal.append(f'<aside><b>Check Barrick’s own figures first · <a href="#case{i}">'
                                f'{period} · {", ".join(separated)}</a></b><p>The project and attributable '
                                'ranges disagree even before including Newmont. Follow the link to see the '
                                'mine rows and how they add up.</p></aside>')
            totals = []
            for role in ("project", "barrick"):
                total = sum(token(s["sources"][role]["raw"]) for s in sites.values())
                totals.append(f'{total:,} vs {row["sources"][role]["raw"]} koz')
            lines.append(f'<h4>Barrick production by operation</h4><p>Sum of printed rows vs reported NGM total '
                         f'· project {totals[0]} · attributable {totals[1]}. '
                         'Each row below tests the two Barrick cells alone. Confirm how interests and rounding '
                         'were applied before attributing a difference.</p>')
            for site, check in sites.items():
                a, b = (check["sources"][role] for role in ("project", "barrick"))
                outcome = "Overlap" if check["status"] == "overlap" else "Separated"
                lines.append(f'<div class="line"><b class="{check["status"]}">{site} · {outcome}</b>'
                             f'<span>{a["raw"]} koz at 100% · {b["raw"]} koz at {b["percent"]}%</span>'
                             f'<code>{escape(a["file"])} · {a["at"]} · {b["at"]} · SHA-256 {a["sha256"]}</code>'
                             f'<span>Project ranges in koz · {display(check["bounds"]["project"])} '
                             f'and {display(check["bounds"]["barrick"])}</span></div>')
        if "exclusion" in row:
            note = row["exclusion"]
            explanation += f' {note["finding"]} Newmont’s treatment is unconfirmed.'
            if "extra_scope_if_only_cause" in row:
                explanation += (f' If scope alone explains the gap, Newmont’s total would have to include '
                                f'<b>{display(row["extra_scope_if_only_cause"])} koz</b> more on a project basis. '
                                'This range does not measure Long Canyon output.')
            lines.append(f'<code>{note["file"]} · p{note["page"]} · SHA-256 {note["sha256"]}</code>')
        if i % 6 == 0:
            summary.append(f'<tr><th colspan="5">{period}</th></tr>')
        if ("barrick", "project") in row.get("disjoint_pairs", ()):
            result += " · Check Barrick rows"
        summary.append(f'<tr><td>{row["asset"]} · {title}</td>{"".join(cells)}'
                       f'<td class="{state}"><b>{result}</b><small> · {partner}</small></td></tr>')
        evidence.append(f'<article id="case{i}"><h3>{heading}</h3><p>{explanation}</p>'
                        f'{"".join(lines)}<a href="#top">Back to comparison</a></article>')
    counts = []
    for metric in ("production", "sales"):
        group = [r["status"] for r in rows if r["metric"] == metric]
        counts.append(f'<div><b>{metric.title()} · {len(group)} cases</b><br>{group.count("overlap")} overlap · '
                      f'{group.count("separated")} separated · {group.count("unavailable")} unavailable</div>')
    method = ("Barrick QTD cells are checked against the supplied assurance run. Newmont figures use the "
              "original three-month columns of each 10-Q. AISC reconciliation tables supply NGM ounces sold. "
              "Kibali uses the quarter column of AngloGold Ashanti’s operating statistics in each 6-K."
              if quarterly else
              "FY2024–25 Barrick cells are checked against the supplied assurance run. FY2023 uses two workbook\n"
              "readers when the original is supplied. The partner sources are first annual 10-K and 20-F filings only.")
    return f"""<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none';style-src 'unsafe-inline';base-uri 'none'">
<title>Gold joint ventures · {data["as_of"]}</title>
<style>
*{{box-sizing:border-box}}body{{margin:0;background:#f5f5f0;color:#163b39;font:16px/1.45 system-ui,sans-serif}}
main{{max-width:1060px;margin:auto;padding:clamp(14px,3vw,32px)}}header{{background:#103633;color:white;padding:24px}}
h1,h2,h3{{font:normal 2.25em/1.12 Georgia,serif;margin:.4em 0}}h2{{font-size:1.65em}}h3{{font-size:1.4em}}
header b{{color:#ffce89;letter-spacing:.035em}}p{{margin:.6em 0}}a{{color:#08665e;text-underline-offset:3px}}
.stats,.line{{display:flex;flex-wrap:wrap;gap:5px 24px;justify-content:space-between;padding:12px 0}}
.stats{{padding:16px;background:#dfebe7}}.scroll{{overflow-x:auto}}table{{width:100%;border-spacing:0;background:white}}
th,td{{text-align:left;padding:8px 12px;border-bottom:1px solid #d5ded9;font-variant-numeric:tabular-nums}}
th{{background:#e6ede7}}td:not(:first-child){{white-space:nowrap}}small{{color:#536661}}
.separated{{background:#fff0d9;color:#7e3c10}}.overlap{{color:#006055}}.unavailable{{color:#56625f}}
aside,article{{background:white;padding:18px;margin:15px 0}}aside{{border-left:4px solid #b37530}}
.line{{border-top:1px solid #d5ded9}}code{{display:block;width:100%;overflow-wrap:anywhere;font-size:.8em}}
@media(max-width:690px){{thead{{display:none}}table,tbody,tr,th,td{{display:block}}td{{padding:6px 12px}}
td:not(:first-child){{white-space:normal}}td:nth-child(2):before{{content:"Project · "}}
td:nth-child(3):before{{content:"Barrick · "}}td:nth-child(4):before{{content:"Partner · "}}}}
@media print{{body,header{{font-size:9pt;background:white;color:#163b39}}main,header,aside,article{{padding:0}}
aside{{border:0}}.sources{{break-before:page}}
header b{{color:#163b39}}tr,article{{break-inside:avoid}}h2,h3{{break-after:avoid}}a{{text-decoration:none}}
th,td{{padding:3px 6px}}.line,.stats{{padding:6px 0}}article a{{display:none}}.scroll{{overflow:visible}}}}
</style>
<main id="top"><header><b>FrankenMining · Joint ventures · {data["as_of"]}</b>
<h1>Do the joint-venture figures agree?</h1><p>{NOTICE}</p></header>
<div class="stats">{"".join(counts)}</div>
{"".join(internal)}
{focus}
<p>All figures in thousand ounces (koz). Compare original {period_type} reports under a common operating scope.
The first three amounts are printed figures. The last column shows the common project range or the minimum
gap after rounding. Select a measure for the arithmetic and sources.</p>
<div class="scroll"><table><thead><tr><th>Asset and measure</th><th>Project</th><th>Barrick</th>
<th>Partner</th><th>Project basis · koz</th></tr></thead><tbody>{"".join(summary)}</tbody></table></div>
{prompts}
<h2 class="sources">Evidence and calculation</h2>
<p>Each whole-koz amount allows half a unit either way, with a physical lower bound of zero.
Divide by its own ownership fraction. Overlap requires one value common to every range.
Bounds display outward to three decimals. A gap is rounded down. Sales and production are separate.</p>
<p>{method}
Table, row and original cell numbers start at one, including blank cells. No later comparative fills a gap.</p>
<code>Supplied assurance SHA-256 {data["assurance_sha256"]}</code>
{"".join(evidence)}</main></html>
"""


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("report", type=Path, help="saved fmine assure public --issuer barrick JSON")
    cli.add_argument("--as-of", type=date.fromisoformat, required=True)
    mode = cli.add_mutually_exclusive_group()
    mode.add_argument("--original-2023", type=Path, help="original FY2023 Mine Stats matching 2023Q4.toml")
    mode.add_argument("--quarters", action="store_true", help="10-Q and 6-K review from 2025Q1 to 2026Q3")
    cli.add_argument("--review", type=Path, help="write a new offline HTML file")
    args = cli.parse_args()
    try:
        data = build(args.report.read_bytes(), args.as_of.isoformat(), args.original_2023,
                     quarters=args.quarters)
        text = json.dumps(data, default=str, sort_keys=True, separators=(",", ":"), allow_nan=False)
        if args.review:
            page = render(data)
            with args.review.open("x", encoding="utf-8") as output:
                output.write(page)
        print(text)
    except (ValueError, OSError, KeyError, TypeError, AttributeError, IndexError, ET.ParseError,
            ImportError, subprocess.SubprocessError) as exc:
        cli.exit(1, f"JV review failed · {exc}\n")


if __name__ == "__main__":
    main()
