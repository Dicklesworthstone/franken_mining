"""Read dated Barrick MD&A guidance into a new local registry (bd-bi9f.7).

python3 -I scripts/oracle/barrick_guidance.py NEW_REGISTRY [--workspace ROOT] [--include-aif] [--include-lumwana] [--include-hemlo] [--include-prices] [--include-mlb] [--include-cos]
Two software extractions, no human sign-off or evidence of advance registration.
The MD&A tables include NGM components and omit their aggregate, unlabelled
Hemlo and Lumwana, and dashes. --include-lumwana adds the latter only with
its same-filing operating share. --include-hemlo requires the operating evidence
from 2023Q1 through the 2025Q4 disposal, including the linked 2024Q4 results release.
--include-aif also reads North Mara and Lumwana
from FY2025 AIF PDF pages 31 and 32 with operating ownership checked separately.
--include-mlb keeps FY2023 copper production in M lbs, outside the kt series. Copper C1 and AISC
require a reconciliation labelling the pounds sold as attributable.
--include-cos uses the MD&A operating table's own cost of sales definition per sold unit.
It excludes the separately adjusted FY2026 Loulo-Gounkoto forecast.
--include-prices pairs each MD&A's guidance assumptions with the original
company price series. The CLI requires explicit --price-subject company.
"""

import re
import subprocess
import sys
from fractions import Fraction
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import hemlo_ownership as hemlo
from hemlo_ownership import page_texts, registry_parser, write_registry


# FACT. One-based PDF pages for operating guidance, gold and copper reconciliations.
# The registry records the SEC acceptance or dated issuer listing for each filing.
PAGES = {
    "2022Q4": ("2023-02-15", 12, 74, 85),
    "2023Q1": ("2023-05-03", 13, 57, 65),
    "2023Q2": ("2023-08-08", 14, 61, 72),
    "2023Q3": ("2023-11-02", 14, 62, 73),
    "2023Q4": ("2024-02-14", 11, 73, 84),
    "2024Q1": ("2024-05-01", 13, 57, 65),
    "2024Q2": ("2024-08-12", 13, 61, 72),
    "2024Q3": ("2024-11-07", 11, 49, 59),
    "2024Q4": ("2025-02-12", 10, 62, 72),
    "2025Q1": ("2025-05-07", 10, 41, 47),
    "2025Q2": ("2025-08-11", 11, 47, 57),
    "2025Q3": ("2025-11-10", 12, 46, 56),
    "2025Q4": ("2026-02-05", 12, 60, 66),
    "2026Q1": ("2026-05-11", 10, 39, 43),
    "2026Q2": ("2026-08-10", 10, 47, 53),
    "2026Q3": ("2026-11-09", 10, 47, 53),
}
GOLD = {"Carlin": "61.5", "Cortez": "61.5", "Turquoise Ridge": "61.5", "Phoenix": "61.5",
        "Pueblo Viejo": "60", "Veladero": "50", "Porgera": "24.5", "Loulo-Gounkoto": "80",
        "Kibali": "45", "North Mara": "84", "Bulyanhulu": "84", "Tongon": "89.7"}
COPPER = {"Zaldívar": "50", "Jabal Sayid": "50"}
TABLE = "Operating Division Guidance"
CONSOLIDATED_COPPER_SALES = {"2022Q4", "2023Q1", "2023Q2"}
OPERATING_TABLE = "Summary of Operating and Financial Data"
ATTRIBUTABLE_NOTE = "Endnote 2: Attributable basis"
HEMLO_PAGES = {"2023Q1": 68, "2023Q2": 36, "2023Q3": 36, "2023Q4": 24,
               "2024Q1": 35, "2024Q2": 36, **hemlo.PAGES}
LUMWANA_PAGES = {
    "2023Q3": 37, "2023Q4": 46,
    "2024Q1": 36, "2024Q2": 37, "2024Q3": 29, "2024Q4": 39,
    "2025Q1": 23, "2025Q2": 28, "2025Q3": 29, "2025Q4": 40,
    "2026Q1": 23, "2026Q2": 28, "2026Q3": 27,
}


def lumwana_share(quarter, text):
    """FACT (bd-230t.2). Q1 2023 defines the share in endnote 2. Later summaries date the first column."""
    flat = " ".join(text.split())
    if quarter == "2023Q1":
        sales = ("Copper cost of sales per pound is calculated as cost of sales across our copper operations "
                 "divided by pounds sold (both on an attributable basis using Barrick's ownership share). "
                 "References to attributable basis means our 100% share of Hemlo and Lumwana,")
        _, start, tail = flat.partition(" 2 Gold cost of sales per ounce ")
        note, end, _ = tail.partition(" 3 Total reportable ")
        if (not start or not end or sales not in note or flat.count("Lumwana") != 1
                or flat.count("References to attributable basis") != 1
                or "BARRICK FIRST QUARTER 2023 68 " not in flat):
            raise ValueError("2023Q1: missing or ambiguous Lumwana sales ownership in endnote 2")
        return "100%"
    date, span = {"1": ("3/31", ""), "2": ("6/30", "For the six months ended "),
                  "3": ("9/30", "For the nine months ended "), "4": ("12/31", "For the years ended ")}[quarter[-1]]
    heading = f"Lumwana (100%), Zambia {OPERATING_TABLE} For the three months ended {span}{date}/{quarter[2:4]} "
    _, found, rows = flat.partition(heading)
    if (not found or len(re.findall(r"\bLumwana\s*\(", flat)) != 1 or flat.count(OPERATING_TABLE) != 1
            or "Copper produced (" not in rows or "Copper sold (" not in rows or "C1 cash costs ($/lb)" not in rows
            or not re.search(r"(?:All-in sustaining costs|AISC) \(\$/lb\)", rows)):
        raise ValueError(f"{quarter}: missing or ambiguous Lumwana operating ownership")
    return "100%"


def hemlo_share(quarter, text):
    if quarter == "2023Q1":
        # FACT. The same sentence explicitly names both sites.
        if text.count("Hemlo") != 1:
            raise ValueError("2023Q1: ambiguous Hemlo ownership")
        return ATTRIBUTABLE_NOTE, lumwana_share(quarter, text)
    if quarter == "2023Q4":
        flat = " ".join(text.split())
        heading = hemlo.RESULTS + " For the three months ended For the years ended 12/31/23 "
        if (flat.count(heading) != 1 or len(re.findall(r"\bHemlo\s*\(", flat)) != 1
                or "Hemlo (100%) Gold produced (000s oz)" not in flat.partition(heading)[2]):
            raise ValueError("2023Q4: missing or ambiguous Hemlo operating summary")
        return hemlo.RESULTS, "100%"
    return hemlo.operating_share(quarter, text)


def check_header(text, year, copper):
    """Both engines emit headings in reading order outside layout mode."""
    volume, rate, cash, metal = (
        (r"(?:000s tonnes|kt)", "lb", "C1 cash costs", "Copper") if copper else
        (r"(?:000s ozs|koz)", "oz", "(?:TCC|total cash costs)", "Gold")
    )
    prefix = f"{year} forecast "
    unit = rf" \(\$/{rate}\)"
    if copper and year == 2023:
        volume = "M lbs"
    note = "j?" if copper and year == 2024 else ""
    header = rf"({prefix}attributable production{note} \({volume}\)h?)"
    for metric in ("(?:COS|cost of sales)a", cash + "b", "(?:AISC|all-in sustaining costs)b"):
        header += " (" + prefix + metric + unit + ")"
    matches = re.findall(r"(?<!\S)" + header + " " + metal + r"(?=\s|$)", text)
    if len(matches) != 1:
        raise ValueError(f"{year}: missing or ambiguous {metal} forecast columns")
    return matches[0]


def check_cos_basis(text):
    """FACT (bd-bi9f.20). Operating Division Guidance footnote a defines both COS denominators."""
    flat = " ".join(text.split()).replace("’", "'")
    share = " (both on an attributable basis using Barrick's ownership share)."
    _, total, notes = flat.partition("Total Copper")
    _, start, tail = notes.partition(" a. ")
    note, end, _ = tail.partition(" b. ")
    if not total or not start or not end or flat.count("Total Copper") != 1 or notes.count(" a. ") != 1:
        raise ValueError("missing or ambiguous operating cost of sales footnote")
    for gold, copper in (("cost of sales per ounce", "cost of sales per pound"), ("COS/oz", "COS/lb")):
        if note == (f"Gold {gold} is calculated as cost of sales across our gold operations "
                    "(excluding sites in closure or care and maintenance) divided by ounces sold" + share +
                    f" Copper {copper} is calculated as cost of sales across our copper operations "
                    "divided by pounds sold" + share):
            return
    raise ValueError("expected attributable gold and copper cost of sales per sold unit")


def forecasts(text, site, share, annual, copper, layout, *, missing_actual=False):
    # Poppler must have one complete physical line. MuPDF can break a single row
    # across many lines, so require a nonnumeric boundary after the fourth range.
    label = "(" + re.escape(f"{site} ({share}%)") + r"[a-z]?) "
    if share is None:
        if (site, copper) not in {("Lumwana", True), ("Hemlo", False)}:
            raise ValueError(f"{site}: missing forecast ownership")
        label = f"({site}) "
    if layout:
        lines = [" ".join(line.split()) for line in text.splitlines()]
        matches = [line for line in lines if line.startswith(site + " ")]
        if len(matches) != 1:
            raise ValueError(f"{site}: expected one physical row")
        text = matches[0]
    else:
        text = " ".join(text.split())
        if text.count(site + (" (" if share else " ")) != 1:
            raise ValueError(f"{site}: expected one labelled row")
    integer = r"[0-9]{1,3}(?:,[0-9]{3})*"
    price = r"[0-9]+\.[0-9]{2}" if copper else integer
    actual = " ".join([integer, price, price, price]) + " " if annual else ""
    if missing_actual:
        actual = "— — — — "
    production = rf"({integer} - {integer})"
    # FACT. Q4 2025 p12 and Q1 2026 p10 print a compact hyphen in Zaldívar COS.
    cos = rf"({price} - ?{price})" if copper else rf"({price} - {price})"
    cost = rf"({price} - {price})"
    pattern = label + actual + rf"{production} {cos} {cost} {cost}"
    row = re.fullmatch(pattern, text) if layout else re.search(r"\b" + pattern + r"(?=$| [A-Z])", text)
    if not row:
        raise ValueError(f"{site}: unexpected share, actuals or forecast columns")
    label, *tokens = row.groups()
    for token in tokens:
        lo, hi = token.replace(",", "").split(" -")
        if Fraction(lo) > Fraction(hi):
            raise ValueError(f"{site}: reversed guidance range")
    return label, tuple(tokens)


def check_sales(text, copper, quarter=None):
    basis = "pounds" if copper else "ounces"
    rate = r"c1 cash costs(?:/lb| per pound)" if copper else r"(?:tcc/oz|total cash costs per ounce)"
    aisc = r"(?:aisc/lb|sustaining costs per pound)" if copper else r"(?:aisc/oz|sustaining costs per ounce)"
    foot = " ".join(text.lower().split())
    # FACT. The earlier reconciliation headings differ by metal. Consolidated
    # copper sales cannot stand in for an attributable denominator.
    ownership = "attributable"
    if quarter in CONSOLIDATED_COPPER_SALES:
        ownership = "consolidated" if copper else "equity"
    if (basis + " sold - " + ownership + " basis" not in foot or not re.search(rate, foot)
            or not re.search(aisc, foot)):
        raise ValueError(f"missing {ownership} {basis} sold or rate definition")


def filing(profile, quarter):
    name = f"Barrick_{quarter[4:]}_{quarter[:4]}_MD-A.pdf"
    docs = [doc for doc in profile["document"] if doc["file"] == name]
    links = [s for s in profile["source"] if s["quarter"] == quarter and s["kind"] == "mine_stats"]
    date, _, _, last = PAGES[quarter]
    if (len(docs) != 1 or docs[0]["kind"] != "mda" or docs[0]["pages"] < last
            or docs[0]["published_at"] != date
            or not docs[0]["published_at_basis"].strip()):
        raise ValueError(f"{name}: expected one dated MD&A for {quarter}")
    if quarter < "2024Q1":
        # DESIGN. The original document listing precedes the M0 Mine Stats population.
        path = f"{quarter[:4]}/q{quarter[-1]}/{name}"
        if docs[0]["url"] != profile["url_prefix"] + path:
            raise ValueError(f"{name}: wrong historical MD&A URL")
    if (links or quarter >= "2024Q1") and (
            len(links) != 1 or docs[0]["url"] != links[0]["filing_pdf_url"]
            or docs[0]["sha256"] != links[0]["filing_pdf_sha256"]):
        raise ValueError(f"{name}: expected one matching workbook filing link")
    return docs[0]


def readings(root, profile, *, include_lumwana=False, include_hemlo=False, include_mlb=False, include_cos=False):
    if profile["issuer"] != "barrick" or profile["schema"] != "fmine.sources.v1":
        raise ValueError("expected the Barrick source profile")
    for quarter, (_, page, gold_page, copper_page) in PAGES.items():
        doc = filing(profile, quarter)
        annual = quarter.endswith("Q4")
        year = int(quarter[:4]) + annual
        # FACT. FY2025 p12 prints divested sites with dashes. The 2026
        # interim reports omit those rows entirely from the operating table.
        gold_sites = GOLD.copy()
        if year == 2023:
            gold_sites.update({"Long Canyon": "61.5", "Porgera": "47.5"})
        if quarter.startswith("2026"):
            del gold_sites["Tongon"]
        copper_sites = COPPER.copy()
        operating_basis = {}
        operating = LUMWANA_PAGES.get(quarter)
        # DESIGN. The filing supplies the forecast basis even before an outcome workbook is available.
        if quarter in {"2023Q1", "2023Q2"} and (include_mlb or include_cos or any(
                s["kind"] == "mine_stats" and s["quarter"] == quarter for s in profile["source"])):
            operating = 68 if quarter == "2023Q1" else 37
        if include_lumwana and operating is not None:
            table = ATTRIBUTABLE_NOTE if quarter == "2023Q1" else OPERATING_TABLE
            for reader, text in page_texts(root, profile, doc, operating):
                operating_basis["Lumwana", reader] = lumwana_share(quarter, text)
                yield {"doc": doc["file"], "doc_sha256": doc["sha256"], "page": operating, "table": table,
                       "row": "Lumwana", "col": "Ownership", "token": operating_basis["Lumwana", reader],
                       "quantity": f"workbook_ownership_lumwana_{quarter.lower()}", "unit": "percent",
                       "basis": "operating_site_ownership", "period": quarter, "reader": reader, "reader_kind": "agent"}
            # DESIGN. Keep the literal forecast row. Only the operating summary prints the share.
            if include_mlb or include_cos or quarter not in CONSOLIDATED_COPPER_SALES:
                copper_sites["Lumwana"] = None
        if include_hemlo and quarter in HEMLO_PAGES:
            proof = doc
            if quarter == "2024Q4":
                proof = hemlo.filing(profile, quarter)
                linked, = (s for s in profile["source"]
                           if s["quarter"] == quarter and s["kind"] == "aisc_reconciliation")
                if (linked["filing_pdf_sha256"] != doc["sha256"]
                        or proof["published_at"] != doc["published_at"]):
                    raise ValueError("2024Q4: companion results and guidance must share a filing and date")
            operating = HEMLO_PAGES[quarter]
            for reader, text in page_texts(root, profile, proof, operating):
                table, token = hemlo_share(quarter, text)
                operating_basis["Hemlo", reader] = token
                yield dict(doc=proof["file"], doc_sha256=proof["sha256"], page=operating, table=table,
                           row="Hemlo", col="Ownership", token=token,
                           quantity=f"workbook_ownership_hemlo_{quarter.lower()}", unit="percent",
                           basis="operating_site_ownership", period=quarter, reader=reader, reader_kind="agent")
            if quarter != "2025Q4":
                gold_sites["Hemlo"] = None
        tables = dict(page_texts(root, profile, doc, page, include_raw=True))
        if include_cos:
            for text in (tables["poppler_raw"], tables["mupdf_text"]):
                check_cos_basis(text)
                exclusion = "forecast cost of sales does not include the impact of the Loulo-Gounkoto purchase price allocation"
                if " ".join(text.split()).count(exclusion) != int(year == 2026):
                    raise ValueError(f"{quarter}: unexpected Loulo-Gounkoto cost of sales definition")
        # Keep Poppler's physical row boundaries and check its multiline column
        # labels separately, without borrowing MuPDF's reading of a heading.
        poppler_headers = " ".join(tables.pop("poppler_raw").split())
        for reader, text in tables.items():
            flat = " ".join(text.split())
            headings, start, rest = flat.partition(" Gold Carlin (")
            gold, _, remainder = (start + rest).partition(" Copper Lumwana ")
            copper_rows, end, _ = remainder.partition(" Total Copper")
            if (flat.count(TABLE) != 1 or f"{year} forecast gold and copper production" not in headings
                    or headings.count(f"{year} forecast") != 5 or gold.count(f"{year} forecast") != 4
                    or headings.count("($/oz)") != (6 if annual else 3)
                    or gold.count("($/lb)") != (6 if annual else 3) or not end
                    or any(site + (" (" if share else " ") not in gold for site, share in gold_sites.items())
                    or ("Tongon" in gold) != ("Tongon" in gold_sites)
                    or any(site + " (" not in copper_rows for site in COPPER)
                    or (f"Our {quarter[:4]} actual gold and copper production" in flat) != annual):
                raise ValueError(f"{quarter}: wrong guidance table or year in {reader}")
        for copper in (False, True):
            reconciliation = copper_page if copper else gold_page
            columns = check_header(poppler_headers, year, copper)
            if columns != check_header(" ".join(tables["mupdf_text"].split()), year, copper):
                raise ValueError(f"{quarter}: readers disagree on forecast column labels")
            for reader, text in page_texts(root, profile, doc, reconciliation):
                try:
                    check_sales(text, copper, quarter)
                except ValueError as error:
                    raise ValueError(f"{quarter} p{reconciliation} {reader}: {error}") from error
            volume, unit, metric = ("kt", "lb", "c1") if copper else ("koz", "oz", "tcc")
            if copper and year == 2023:
                volume = "Mlb"
            for site, share in (copper_sites if copper else gold_sites).items():
                if (site, year) in {("Porgera", 2023), ("Loulo-Gounkoto", 2025), ("Tongon", 2026)}:
                    # Only omit a row where the complete forecast block is four printed dashes.
                    missing = re.escape(f"{site} ({share}%)") + r"[a-z]? "
                    if annual:
                        missing += "— — — — " if year == 2023 else r"(?:[\d,]+ ){4}"
                    if any(len(re.findall(missing + "— — — —(?= [A-Z])", " ".join(t.split()))) != 1
                           for t in tables.values()):
                        raise ValueError(f"{quarter}: unexpected guidance for {site}")
                    continue
                stem = re.sub("[^a-z]+", "_", site.lower().replace("í", "i"))
                for reader, text in tables.items():
                    ownership = operating_basis[site, reader] if share is None else f"attributable:{Fraction(share) / 100}"
                    label, tokens = forecasts(text, site, share, annual, copper, reader == "poppler_layout",
                                              missing_actual=quarter == "2023Q4" and site == "Porgera")
                    for kind, token, column in zip(("production", "cos", metric, "aisc"), tokens, columns, strict=True):
                        if kind == "production" and volume == "Mlb" and not include_mlb:
                            continue
                        if kind == "cos" and (not include_cos or (site == "Loulo-Gounkoto" and year == 2026)):
                            continue
                        if kind in ("c1", "aisc") and copper and quarter in CONSOLIDATED_COPPER_SALES:
                            continue
                        measure = volume if kind == "production" else f"usd_per_{unit}"
                        definition = "" if kind == "production" else f";{kind}=issuer-reported-per-sold-{unit}"
                        yield dict(doc=doc["file"], doc_sha256=doc["sha256"], page=page, table=TABLE,
                                   row=label, col=column,
                                   token=token, quantity=f"guidance_{stem}_{kind}_{measure.lower()}", unit=measure,
                                   basis=ownership + definition, period=f"{year}FY", reader=reader, reader_kind="agent")


OUTLOOK = "Outlook Assumptions and Economic Sensitivity Analysis"
ASSUMPTIONS = "Key assumptions (used for guidance)"
HIGHLIGHTS = "Financial and Operating Highlights"
OUTLOOK_PAGES = {"2022Q4": 15, "2023Q4": 14, "2024Q4": 13, "2025Q4": 15}
METALS = (("Gold", "oz", r"[1-9],[0-9]{3}"), ("Copper", "lb", r"[1-9]\.[0-9]{2}"))


def assumed_prices(text, quarter):
    """FACT. Q4 gives next year's assumptions beside hypothetical changes. Interims print the current year."""
    flat = " ".join(text.split())
    annual = quarter.endswith("Q4")
    year = int(quarter[:4]) + annual
    if annual:
        table, col = OUTLOOK, f"{year} Guidance Assumption"
        impacts = ("Impact on EBITDAa (millions) Impact on TCC and AISCa" if year < 2025 else
                   "Consolidated impact on EBITDAa (millions) Attributable impact on EBITDAa (millions) "
                   "Attributable impact on TCC and AISCa")
        heading = f"{table} {col} Hypothetical Change {impacts} "
        body = flat.partition(heading)[2]
        if (flat.count(table) != 1 or not body.startswith("Gold price sensitivity ")
                or body.count("Gold price sensitivity") != 1 or body.count("Copper price sensitivity") != 1):
            raise ValueError(f"{quarter}: ambiguous outlook assumptions")
        for metal, unit, amount in METALS:
            row = f"{metal} price sensitivity"
            match = re.search(rf"{row} (\${amount})/{unit} ‘?\+/-", body)
            if not match:
                raise ValueError(f"{quarter}: missing {row} assumption")
            yield table, row, col, match[1], f"{year}FY", unit
    else:
        col = f"{year} Estimate"
        units = "ounce/pound" if year < 2025 else "oz/lb"
        heading = f"Guidance ($ millions, except per {units} data) {col} Gold production"
        body = flat.partition(heading)[2]
        pair = " ".join(rf"{metal} Price \(\$/{unit}\) ({amount})" for metal, unit, amount in METALS)
        pair += " Oil Price "
        match = re.match(pair, body.partition(ASSUMPTIONS + " ")[2])
        if (not match or flat.count(heading) != 1 or flat.count(ASSUMPTIONS) != 1
                or body.count("Gold Price (") != 1 or body.count("Copper Price (") != 1):
            raise ValueError(f"{quarter}: missing or ambiguous guidance assumptions")
        for (metal, unit, _), token in zip(METALS, match.groups(), strict=True):
            yield ASSUMPTIONS, f"{metal} Price ($/{unit})", col, token, f"{year}FY", unit


def realized_prices(text, quarter):
    """Bind the complete price row to its date columns. The fourth Q4 field is the FY price."""
    flat = " ".join(text.split())
    q, y = int(quarter[-1]), int(quarter[2:4])
    end = ("3/31", "6/30", "9/30", "12/31")
    date, prior = f"{end[q - 1]}/{y}", f"{end[q - 1]}/{y - 1}"
    change = "Change" if quarter == "2023Q4" else "% Change"
    prev = f"{end[q - 2]}/{y}" if q > 1 else f"12/31/{y - 1}"
    columns = f"{date} {prev} {change} {prior} {change}"
    span = ("", "For the six months ended ", "For the nine months ended ", "For the years ended ")[q - 1]
    if q == 4:
        columns = f"{date} {prev} {change} {date} {prior} {change} 12/31/{y - 2}"
    elif q > 1:
        columns += f" {date} {prior} {change}"
    heading = f"{HIGHLIGHTS} For the three months ended {span}{columns} Financial Results"
    if flat.count(HIGHLIGHTS) != 1 or heading not in flat:
        raise ValueError(f"{quarter}: wrong price period or column order")
    body = flat.partition(heading)[2]
    pct = r"(?:[0-9]+|\([0-9]+\)) ?%"
    for metal, unit, amount in METALS:
        label = f"Realized {metal.lower()} price"
        fields = rf"({amount}) {amount} {pct} "
        if q == 4:
            fields += rf"({amount}) {amount} {pct} {amount}"
        else:
            fields += rf"{amount} {pct}"
            if q > 1:
                fields += rf" {amount} {amount} {pct}"
        match = re.search(rf"({label}b,[fg] \(\$/{unit}\)) {fields} {metal} (?:COS|cost of sales)", body)
        if not match or flat.count(label) != 1:
            raise ValueError(f"{quarter}: missing or ambiguous {label}")
        if quarter >= "2024Q1":
            yield HIGHLIGHTS, match[1], f"For the three months ended {date}", match[2], quarter, unit
        if q == 4:
            yield HIGHLIGHTS, match[1], f"For the years ended {date}", match[3], quarter[:4] + "FY", unit


def price_readings(root, profile):
    for quarter, (_, page, _, _) in PAGES.items():
        doc = filing(profile, quarter)
        jobs = [(OUTLOOK_PAGES.get(quarter, page - 1), assumed_prices, "aisc_price_assumption_all_sites")]
        if "2023Q4" <= quarter <= "2026Q2":
            jobs.append((6 if quarter.endswith("Q4") else 5, realized_prices, "realized_price_company"))
        for number, parse, prefix in jobs:
            # Poppler's raw order keeps the guidance table separate from the adjacent narrative.
            raw = parse is assumed_prices
            for reader, text in page_texts(root, profile, doc, number, include_raw=raw):
                if raw and reader == "poppler_layout":
                    continue
                for table, row, col, token, period, unit in parse(text, quarter):
                    yield dict(doc=doc["file"], doc_sha256=doc["sha256"], page=number, table=table,
                               row=row, col=col, token=token, quantity=f"{prefix}_{period.lower()}_usd_per_{unit}",
                               unit=f"usd_per_{unit}", basis=f"Barrick USD/{unit} guidance vs company realized proxy",
                               period=period, reader=reader, reader_kind="agent")


def aif_ranges(text, site):
    """FACT. E586/E587 give production, COS, cash costs and AISC in that order."""
    gold = site == "North Mara"
    if gold:
        metal, volume, rate, cash = "gold", "ounces", "ounce", "total"
        amount = r"\$[0-9]{1,3}(?:,[0-9]{3})*"
        start = "At North Mara, the Company expects its equity share of "
        aisc = "Barrick expects all-in sustaining costs to be"
    elif site == "Lumwana":
        metal, volume, rate, cash = "copper", "tonnes", "pound", "C1"
        amount = r"\$[0-9]+\.[0-9]{2}"
        start = "At Lumwana, the Company expects "
        aisc = "All-in sustaining costs are expected to be in the range of"
    else:
        raise ValueError(f"{site}: unsupported AIF paragraph")
    price = rf"({amount} to {amount}) per {rate}"
    pattern = (start + rf"2026 {metal} production to be in the range of ([0-9]+ - [0-9]+) thousand {volume}, "
               rf"[^.]+\. In 2026, Barrick expects cost of sales attributable to {metal} to be in the range of "
               rf"{price} and {cash} cash costs are expected to be in the range of {price}, [^.]+\. {aisc} {price},")
    flat = " ".join(text.split())
    match = re.search(pattern, flat)
    if (not match or flat.count(f"At {site},") != 1
            or (gold and re.findall(r"North Mara \([^)]+ basis\)", flat[:match.start()]) != ["North Mara (84% basis)"])):
        raise ValueError(f"{site}: missing or ambiguous FY2026 AIF guidance")
    production, sales, cost, sustaining = match.groups()
    for token in (production, sales, cost, sustaining):
        lo, hi = re.split(" - | to ", token.replace("$", "").replace(",", ""))
        if Fraction(lo) > Fraction(hi):
            raise ValueError(f"{site}: reversed AIF guidance range")
    return production, cost, sustaining


def aif_readings(root, profile):
    doc, = (d for d in profile["document"] if d["file"] == "Barrick_AIF_2025.pdf")
    if (doc["kind"] != "aif" or doc["pages"] < 153 or doc["published_at"] != "2026-02-27"
            or not doc["published_at_basis"].strip()):
        raise ValueError("expected the dated FY2025 AIF")
    # FACT. PDF p102 gives the operating ownership chain. PDF p153 incorporates
    # the MD&A reconciliations whose attributable sold units the table reader checks.
    for page, phrase in [(102, "Lumwana is owned by LMC, a Zambian registered exploration and mining company "
                              "and wholly owned subsidiary of Barrick."),
                         (153, "incorporated by reference and provided on pages 59-67 of the MD&A")]:
        for reader, text in page_texts(root, profile, doc, page):
            if " ".join(text.split()).count(phrase) != 1:
                raise ValueError(f"AIF p{page}: missing operating basis in {reader}")
    for page, site, basis, volume, unit, cash, label in (
            (31, "North Mara", "attributable:21/25", "koz", "oz", "tcc", "total cash costs"),
            (32, "Lumwana", "100%", "kt", "lb", "c1", "C1 cash costs")):
        for reader, text in page_texts(root, profile, doc, page):
            tokens = aif_ranges(text, site)
            columns = ("2026 gold production" if page == 31 else "2026 copper production",
                       label, "all-in sustaining costs" if page == 31 else "All-in sustaining costs")
            for metric, col, token in zip(("production", cash, "aisc"), columns, tokens, strict=True):
                measure = volume if metric == "production" else f"usd_per_{unit}"
                definition = "" if metric == "production" else f";{metric}=issuer-reported-per-sold-{unit}"
                stem = site.lower().replace(" ", "_")
                yield dict(doc=doc["file"], doc_sha256=doc["sha256"], page=page, table=f"At {site},",
                           row=site, col=col, token=token, quantity=f"guidance_{stem}_{metric}_{measure}",
                           unit=measure, basis=basis + definition, period="2026FY", reader=reader, reader_kind="agent")


if __name__ == "__main__":
    try:
        parser = registry_parser(__doc__)
        parser.add_argument("--include-aif", action="store_true")
        parser.add_argument("--include-lumwana", action="store_true")
        parser.add_argument("--include-hemlo", action="store_true")
        parser.add_argument("--include-prices", action="store_true")
        parser.add_argument("--include-mlb", action="store_true", help="include FY2023 copper production in million lb")
        parser.add_argument("--include-cos", action="store_true", help="include operating cost of sales per sold unit")
        args = parser.parse_args()

        def selected(root, profile):
            yield from readings(root, profile, include_lumwana=args.include_lumwana, include_hemlo=args.include_hemlo,
                                include_mlb=args.include_mlb, include_cos=args.include_cos)
            if args.include_aif:
                yield from aif_readings(root, profile)
            if args.include_prices:
                yield from price_readings(root, profile)

        write_registry(args, selected)
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error)) from error
