import io
import json
import os
import subprocess
import tomllib
import unittest
from collections import Counter
from contextlib import redirect_stdout
from copy import deepcopy
from decimal import Decimal
from fractions import Fraction
from pathlib import Path

import barrick_guidance as guidance
import hemlo_ownership as hemlo
from mine_stats_census import Op, analyse
from mine_stats_extract3 import detail_metal
from mine_stats_vintage_census import (
    ORE,
    OXIDE,
    PROCESSED,
    RECOVERY,
    STRIP,
    WASTE,
    aisc_key,
    aisc_period,
    aisc_reprints,
    aisc_result,
    aisc_targets,
    assurance_payload,
    check_aisc_keys,
    check_arithmetic,
    check_census,
    check_claims,
    check_cost_rates,
    check_exception,
    check_gold_bridges,
    check_gold_pair,
    check_hidden_aisc,
    check_histories,
    check_mine_components,
    check_mine_exceptions,
    check_mine_identities,
    check_pair_totals,
    check_sources,
    check_targets,
    identity_history,
    independent_cells,
    locator,
    mine_conflicts,
    original_site_pairs,
    rate_difference,
    receipt_pairs,
    regional_note,
    review_cases,
    row_metadata,
    site_box,
    site_checks,
    site_coverage,
    site_quarters,
    weighted_site_bounds,
)


def reported_differences(log):
    return [json.loads(line) for line in log.getvalue().splitlines() if line.startswith("{")]


class OperatingOwnershipTest(unittest.TestCase):
    def test_headers_distinguish_quarter_operating_results_and_divestiture(self):
        text = ("Other Mines - Gold Summary of Operating and Financial Data For the three months ended "
                "9/30/24 6/30/24 Hemlo (100%), Ontario, Canada")
        self.assertEqual(hemlo.operating_share("2024Q3", text), ("Operating Performance", "100%"))
        for bad in (text * 2, text.replace("100%", "95%"), text.replace("9/30/24", "9/30/25"),
                    text.replace("Hemlo", "Other"), text + " Hemlo (50%)", "Gold Reserves Hemlo (100%)"):
            with self.assertRaises(ValueError):
                hemlo.operating_share("2024Q3", bad)
        results = (hemlo.RESULTS + " For the three months ended For the years ended 12/31/24 "
                   "Hemlo (100%) Gold produced")
        self.assertEqual(hemlo.operating_share("2024Q4", results), (hemlo.RESULTS, "100%"))
        divested = "Operating Division Guidance Our 2025 actual gold and copper production Divested Sites Hemlo (100%)"
        self.assertEqual(hemlo.operating_share("2025Q4", divested), (hemlo.DIVESTED, "100%"))
        with self.assertRaises(ValueError):
            hemlo.operating_share("2025Q4", results)

    def test_companion_requires_its_own_registered_link(self):
        source = dict(kind="aisc_reconciliation", quarter="2024Q4", filing_pdf_sha256="a" * 64,
                      operating_ownership_pdf_sha256="b" * 64)
        doc = dict(file="Barrick_Q4_2024_Results.pdf", kind="results_release", sha256="b" * 64, pages=12)
        profile = dict(source=[source], document=[doc])
        self.assertEqual(hemlo.filing(profile, "2024Q4"), doc)
        for change in (dict(file="Other.pdf"), dict(kind="mda"), dict(pages=11), dict(sha256="a" * 64)):
            with self.assertRaises(ValueError):
                hemlo.filing(dict(profile, document=[dict(doc, **change)]), "2024Q4")
        with self.assertRaises(ValueError):
            hemlo.filing(dict(profile, source=[source, source]), "2024Q4")
        with self.assertRaisesRegex(ValueError, "document link"):
            hemlo.filing(dict(profile, source=[dict(source, operating_ownership_pdf_sha256=None)]), "2024Q4")

    def test_append_preserves_existing_bytes_and_does_not_relabel_readers(self):
        base = b'# existing evidence\nschema = "fmine.transcriptions.v1"\nissuer = "barrick"\n'
        a = dict(doc="sample.pdf", doc_sha256="a" * 64, page=1, table="Operating Performance", row="Hemlo",
                 col="Ownership", period="2024Q3", token="100%", quantity="workbook_ownership_hemlo_2024q3",
                 reader="a", reader_kind="agent", basis="operating_site_ownership", unit="percent")
        b = dict(a, reader="b")
        one = hemlo.merge(base, [a])
        paired = hemlo.merge(one, [a, b])
        self.assertTrue(paired.startswith(one))
        self.assertEqual(tomllib.loads(paired.decode())["entry"], [a, b])
        self.assertEqual(hemlo.merge(paired, [a, b]), paired)
        self.assertEqual(hemlo.merge(base, [a, a, b]), paired)
        other = dict(a, row="Lumwana", quantity="workbook_ownership_lumwana_2024q3", page=29)
        both = hemlo.merge(paired, [other])
        self.assertEqual(hemlo.merge(both, [a, other]), both)
        with self.assertRaises(ValueError):
            hemlo.merge(both, [dict(other, quantity="other", page=30)])
        for change in (dict(page=2), dict(reader_kind="human"), dict(token="101%"), dict(quantity="other")):
            with self.assertRaises(ValueError):
                hemlo.merge(paired, [dict(a, **change)])


class OperatingGuidanceTest(unittest.TestCase):
    @unittest.skipUnless(os.environ.get("FMINE_REAL_FILES") == "1" and os.environ.get("FMINE_WORKSPACE"),
                         "needs fmine on PATH and the --include-prices replay")
    def test_royalty_proportionality_gate_real_quarters(self):
        root = Path(os.environ["FMINE_WORKSPACE"]).resolve(strict=True)

        def report(*flags, site="north-mara"):
            output = subprocess.check_output(
                ["fmine", "track-record", "--workspace", root, "--issuer", "barrick", "--site", site,
                 "--as-of", "2026-12-13", "--json", *flags], timeout=120)
            return json.loads(output)["payload"]

        local, proxy = report(), report("--price-subject", "company")
        self.assertEqual(local["comparison_digest"], proxy["comparison_digest"])
        self.assertEqual(local["rows"], proxy["rows"])
        self.assertNotEqual(local["digest"], proxy["digest"])
        for row in local["price_sensitivity"]["rows"]:
            self.assertFalse(row["first_published"]["explicit_proxy"])
            self.assertIsNone(row["first_published"]["paired_report"])
        # FACT. North Mara Minestats3!H26 and Financial and Operating Highlights p5
        # give (royalty, realized price) of (159, 2075) and (314, 4823) in the two Q1 releases.
        low, high = Fraction(2 * 159 - 1, 2 * 2075 + 1), Fraction(2 * 314 + 1, 2 * 4823 - 1)
        self.assertGreater(low, high)
        scored = [r for r in proxy["price_sensitivity"]["rows"] if r["year"] == 2024]
        self.assertEqual(len(scored), 4)
        for row in scored:
            first = row["first_published"]
            self.assertTrue(first["explicit_proxy"])
            self.assertEqual(len(first["required_quarters"]), 10)
            self.assertIsNotNone(
                first["paired_report"],
                "North Mara FY2024 needs a replay built with --include-prices. "
                f"Reason {first.get('unsplit_reason')}, missing {first.get('missing')}",
            )
            scores = first["paired_report"]["scores"]
            self.assertEqual(scores["gate"]["witness_quarters"], ["2024Q1", "2026Q1"])
            left, right = scores["gate"]["bounds"]
            for raw, expected in ((left["lo"], low), (right["hi"], high)):
                self.assertEqual(Fraction(int(raw["num"]), int(raw["den"])), expected)
            self.assertEqual(scores["unconditional"]["side"], "inside")
            self.assertIsNone(scores["adjustment"])

        # FACT. Original Mine Stats royalty cells and the same quarter's MD&A Financial and
        # Operating Highlights (p5 for Q1/Q2, p6 for Q4). Keep the gaps beside the two witnesses.
        for site, cell, gaps, lower, upper in (
            ("porgera", "Minestats2!F33", ["2024Q1"], ("2024Q2", 93, 2344), ("2025Q1", 83, 2898)),
            ("tongon", "Minestats3!F26", ["2026Q1", "2026Q2"], ("2025Q1", 236, 2898), ("2024Q4", 77, 2657)),
            ("loulo-gounkoto", "Minestats3!B26", ["2025Q1", "2025Q2", "2025Q3"],
             ("2025Q4", 609, 4177), ("2024Q1", 124, 2075)),
        ):
            with self.subTest(site=site):
                rows = report("--price-subject", "company", site=site)["price_sensitivity"]["rows"]
                year = [r for r in rows if r["year"] == 2024]
                self.assertEqual(len(year), 4)
                for row in year:
                    for selection in ("first_published", "latest_registered"):
                        price = row[selection]
                        self.assertIsNone(price["paired_report"])
                        self.assertEqual(price["unsplit_reason"], "incomplete_price_evidence")
                        self.assertEqual([m.split()[1] for m in price["missing"]], gaps)
                        gate = price["quarterly_conflict"]
                        self.assertEqual(gate["witness_quarters"], [lower[0], upper[0]])
                        cells = {c["role"]: c["cell"]["at"] for c in price["evidence"]["cells"]}
                        for (q, royalty, realized), interval in zip((lower, upper), gate["bounds"], strict=True):
                            self.assertTrue(cells[f"royalty {q} source release {q}"].endswith(":" + cell))
                            for side, sign in (("lo", -1), ("hi", 1)):
                                raw = interval[side]
                                self.assertEqual(Fraction(int(raw["num"]), int(raw["den"])),
                                                 Fraction(2 * royalty + sign, 2 * realized - sign))

    def test_price_assumptions_are_bound_to_year_unit_and_filing(self):
        table = ("Guidance ($ millions, except per oz/lb data) 2025 Estimate Gold production "
                 "Key assumptions (used for guidance) Gold Price ($/oz) 2,400 Copper Price ($/lb) 4.00 Oil Price ")
        gold, copper = guidance.assumed_prices(table + "80", "2025Q1")
        self.assertEqual(gold[3:], ("2,400", "2025FY", "oz"))
        self.assertEqual(copper[3:], ("4.00", "2025FY", "lb"))
        for bad in (table + table, table.replace("2025", "2024"), table.replace("oz)", "lb)"),
                    table.replace("4.00", "4.0"), table.replace("2,400", "2,400 2,450")):
            with self.assertRaises(ValueError):
                list(guidance.assumed_prices(bad + "80", "2025Q1"))
        base = b'schema = "fmine.transcriptions.v2"\nissuer = "barrick"\n'
        row = dict(doc="q1.pdf", page=9, table=gold[0], row=gold[1], col=gold[2], token=gold[3],
                   quantity="aisc_price_assumption_all_sites_2025fy_usd_per_oz", period="2025FY",
                   reader="a", unit="usd_per_oz")
        revised = dict(row, doc="q2.pdf", token="2,450")
        both = hemlo.merge(base, [row, revised])
        self.assertEqual(tomllib.loads(both.decode())["entry"], [row, revised])
        with self.assertRaises(ValueError):
            hemlo.merge(both, [dict(revised, page=10)])

    def test_full_year_prices_cannot_borrow_quarter_comparative_or_market_columns(self):
        table = ("Financial and Operating Highlights For the three months ended For the years ended "
                 "12/31/24 9/30/24 % Change 12/31/24 12/31/23 % Change 12/31/22 Financial Results "
                 "Market gold price ($/oz) 2,663 2,474 8% 2,386 1,941 23% 1,800 "
                 "Realized gold priceb,g ($/oz) 2,657 2,494 7% 2,397 1,948 23% 1,795 Gold cost of sales "
                 "Realized copper priceb,g ($/lb) 3.96 4.27 (7)% 4.15 3.85 8% 3.85 Copper cost of sales")
        rows = list(guidance.realized_prices(table, "2024Q4"))
        self.assertEqual([r[3:] for r in rows], [
            ("2,657", "2024Q4", "oz"), ("2,397", "2024FY", "oz"),
            ("3.96", "2024Q4", "lb"), ("4.15", "2024FY", "lb")])
        for bad in (table.replace("Realized gold", "Market gold"), table + " Realized gold price",
                    table.replace("12/31/23", "12/31/22"), table.replace("2,494 ", ""),
                    table.replace("4.15", "4.15 4.16"), table.replace("($/lb)", "($/oz)")):
            with self.assertRaises(ValueError):
                list(guidance.realized_prices(bad, "2024Q4"))

    @unittest.skipUnless(os.environ.get("FMINE_REAL_FILES") == "1", "needs registered reports and both readers")
    def test_two_price_readings_per_original_period_and_guidance_document(self):
        root = Path(__file__).resolve().parents[2]
        profile = tomllib.loads((root / "registries/sources/barrick.toml").read_text())
        rows = list(guidance.price_readings(root, profile))
        self.assertEqual(len(rows), 116)
        # FACT. Financial and Operating Highlights, Q4 PDF p6 and interim PDF p5.
        actual = {"2023FY": ("1,948", "3.85"), "2024FY": ("2,397", "4.15"), "2025FY": ("3,501", "4.72"),
                  "2024Q1": ("2,075", "3.86"), "2024Q2": ("2,344", "4.53"), "2024Q3": ("2,494", "4.27"),
                  "2024Q4": ("2,657", "3.96"), "2025Q1": ("2,898", "4.51"), "2025Q2": ("3,295", "4.36"),
                  "2025Q3": ("3,457", "4.39"), "2025Q4": ("4,177", "5.42"), "2026Q1": ("4,823", "5.79"),
                  "2026Q2": ("4,417", "6.15")}
        assumptions = {2023: ("1,650", "3.50"), 2024: ("1,900", "3.50"),
                       2025: ("2,400", "4.00"), 2026: ("4,500", "5.50")}
        for q in guidance.PAGES:
            doc = guidance.filing(profile, q)
            annual = q.endswith("Q4")
            year = int(q[:4]) + annual
            periods = [(f"{year}FY", "aisc_price_assumption_all_sites", assumptions[year])]
            for period in (q, q[:4] + "FY" if annual else ""):
                if period in actual:
                    periods.append((period, "realized_price_company", actual[period]))
            for period, prefix, tokens in periods:
                assumed = prefix.startswith("aisc_")
                for unit, token in zip(("oz", "lb"), tokens, strict=True):
                    key = f"{prefix}_{period.lower()}_usd_per_{unit}"
                    a, b = [r for r in rows if r["doc"] == doc["file"] and r["quantity"] == key]
                    self.assertEqual(dict(a, reader=b["reader"]), b)
                    self.assertEqual({a["reader"], b["reader"]},
                                     {"mupdf_text", "poppler_raw" if assumed else "poppler_layout"})
                    self.assertEqual(a["doc_sha256"], doc["sha256"])
                    self.assertEqual(a["period"], period)
                    self.assertEqual(a["token"], ("$" if assumed and annual else "") + token)

    def test_hemlo_needs_the_original_operating_context(self):
        heading = hemlo.RESULTS + " For the three months ended For the years ended 12/31/23 "
        row = "Hemlo (100%) Gold produced (000s oz)"
        full = heading + row
        self.assertEqual(guidance.hemlo_share("2023Q4", full), (hemlo.RESULTS, "100%"))
        for bad in (row, full + " " + row, full.replace("100%", "80%"), full.replace("23", "24"),
                    full.replace("Gold produced", "Gold reserves")):
            with self.assertRaises(ValueError):
                guidance.hemlo_share("2023Q4", bad)
        line = "Hemlo 140 - 160 1,470 - 1,570 1,210 - 1,290 1,600 - 1,700"
        for layout in (True, False):
            self.assertEqual(guidance.forecasts(line, "Hemlo", None, False, False, layout),
                             ("Hemlo", ("140 - 160", "1,470 - 1,570", "1,210 - 1,290", "1,600 - 1,700")))
            for bad in (line + "\n" + line, line.replace("140", "(50%) 140"), line + " 3"):
                with self.assertRaises(ValueError):
                    guidance.forecasts(bad, "Hemlo", None, False, False, layout)

    @unittest.skipUnless(os.environ.get("FMINE_REAL_FILES") == "1", "needs registered reports and both readers")
    def test_hemlo_ranges_keep_their_own_release_and_disposal_boundary(self):
        root = Path(__file__).resolve().parents[2]
        profile = tomllib.loads((root / "registries/sources/barrick.toml").read_text())
        rows = [r for r in guidance.readings(root, profile, include_hemlo=True) if r["row"] == "Hemlo"]
        self.assertEqual(len(rows), 2 * (12 + 33))
        for quarter, page in guidance.HEMLO_PAGES.items():
            proof = [r for r in rows if r["period"] == quarter]
            a, b = proof
            self.assertEqual({a["reader"], b["reader"]}, {"poppler_layout", "mupdf_text"})
            self.assertEqual(dict(a, reader=b["reader"]), b)
            self.assertEqual((a["page"], a["token"]), (page, "100%"))
            doc = guidance.filing(profile, quarter)
            expected = hemlo.filing(profile, quarter) if quarter == "2024Q4" else doc
            self.assertEqual(a["doc_sha256"], expected["sha256"])
            for reader in (a["reader"], b["reader"]):
                ranges = [r for r in rows if r["doc"] == doc["file"] and r["reader"] == reader
                          and r["quantity"].startswith("guidance_")]
                self.assertEqual(len(ranges), 0 if quarter == "2025Q4" else 3)
                for r in ranges:
                    self.assertEqual(r["basis"].split(";")[0], a["token"])
                    self.assertEqual(r["page"], guidance.PAGES[quarter][1])

    def test_whole_share_requires_dated_operating_summary_and_exact_forecast_row(self):
        text = ("Lumwana (100%), Zambia Summary of Operating and Financial Data For the three months ended "
                "For the nine months ended 9/30/26 Copper produced (kt) Copper sold (kt) "
                "C1 cash costs ($/lb) AISC ($/lb)")
        self.assertEqual(guidance.lumwana_share("2026Q3", text), "100%")
        for bad in (text * 2, text.replace("100%", "50%"), text.replace("9/30/26", "9/30/25"),
                    text.replace("Copper sold", "Copper reserves"), text.replace("Lumwana", "Another"),
                    text.replace("AISC", "COS"), text + " Lumwana (80%)"):
            with self.assertRaises(ValueError):
                guidance.lumwana_share("2026Q3", bad)
        row = "Lumwana 130 - 150 2.85 - 3.15 2.05 - 2.30 3.40 - 3.75"
        for layout in (True, False):
            self.assertEqual(guidance.forecasts(row, "Lumwana", None, False, True, layout),
                             ("Lumwana", ("130 - 150", "2.85 - 3.15", "2.05 - 2.30", "3.40 - 3.75")))
            for bad in (row + "\n" + row, row.replace("130", "(50%) 130"), row + " 3"):
                with self.assertRaises(ValueError):
                    guidance.forecasts(bad, "Lumwana", None, False, True, layout)

    @unittest.skipUnless(os.environ.get("FMINE_REAL_FILES") == "1", "needs registered MD&As, Poppler and MuPDF")
    def test_lumwana_ranges_have_an_independent_operating_locator_in_each_filing(self):
        root = Path(__file__).resolve().parents[2]
        profile = tomllib.loads((root / "registries/sources/barrick.toml").read_text())
        rows = [r for r in guidance.readings(root, profile, include_lumwana=True) if r["row"] == "Lumwana"]
        for quarter, page in guidance.LUMWANA_PAGES.items():
            digest = guidance.filing(profile, quarter)["sha256"]
            for reader in ("poppler_layout", "mupdf_text"):
                share, *ranges = [r for r in rows if r["doc_sha256"] == digest and r["reader"] == reader]
                self.assertEqual((share["page"], share["period"], share["token"]), (page, quarter, "100%"))
                self.assertEqual(len(ranges), 2 if quarter == "2023Q3" else 3)
                for r in ranges:
                    self.assertEqual(r["page"], guidance.PAGES[quarter][1])
                    self.assertEqual(r["basis"].split(";")[0], share["token"])
        self.assertEqual(len(rows), 2 * (13 + 38))

    @unittest.skipUnless(os.environ.get("FMINE_REAL_FILES") == "1", "needs registered MD&As, Poppler and MuPDF")
    def test_2023_interim_sales_add_only_the_original_share_evidence(self):
        root = Path(__file__).resolve().parents[2]
        profile = tomllib.loads((root / "registries/sources/barrick.toml").read_text())
        extra = tomllib.loads((root / "repro/barrick/2023-interim.toml").read_text())["source"]
        profile["source"].extend(extra)
        rows = [r for r in guidance.readings(root, profile, include_lumwana=True)
                if r["row"] == "Lumwana" and r["doc"].startswith(("Barrick_Q1_2023_", "Barrick_Q2_2023_"))]
        self.assertEqual(len(rows), 4)
        for release, page, table in (("2023Q1", 68, "Endnote 2: Attributable basis"),
                                     ("2023Q2", 37, "Summary of Operating and Financial Data")):
            a, b = [r for r in rows if r["period"] == release]
            self.assertEqual({a["reader"], b["reader"]}, {"poppler_layout", "mupdf_text"})
            self.assertEqual(dict(a, reader=b["reader"]), b)
            self.assertEqual((a["page"], a["table"], a["token"], a["quantity"]),
                             (page, table, "100%", f"workbook_ownership_lumwana_{release.lower()}"))
        doc = guidance.filing(profile, "2023Q1")
        for _, text in guidance.page_texts(root, profile, doc, 68):
            flat = " ".join(text.split())
            for bad in (flat.replace("100%", "50%"), flat.replace("pounds sold", "pounds produced"),
                        flat.replace("FIRST QUARTER", "SECOND QUARTER"), flat.replace(" 3 Total", " 4 Total"),
                        flat + " Lumwana"):
                with self.assertRaises(ValueError):
                    guidance.lumwana_share("2023Q1", bad)
        extra[0]["filing_pdf_sha256"] = extra[1]["filing_pdf_sha256"]
        with self.assertRaises(ValueError):
            guidance.filing(profile, "2023Q1")

    @unittest.skipUnless(os.environ.get("FMINE_REAL_FILES") == "1", "needs the FY2025 AIF and MD&A")
    def test_aif_minimum_sites_keep_dollar_ranges_and_original_page_numbers(self):
        root = Path(__file__).resolve().parents[2]
        profile = tomllib.loads((root / "registries/sources/barrick.toml").read_text())
        pairs = {}
        for r in guidance.aif_readings(root, profile):
            pairs.setdefault(r["quantity"], []).append(r)
        self.assertEqual(len(pairs), 6)
        for a, b in pairs.values():
            self.assertEqual({a["reader"], b["reader"]}, {"poppler_layout", "mupdf_text"})
            self.assertEqual(dict(a, reader=b["reader"]), b)
            self.assertEqual((a["reader_kind"], a["period"]), ("agent", "2026FY"))
        # FACT. E586 and E587 use printed pages 31 and 30, one behind PDF page numbers.
        for key, page, token, basis in (
                ("north_mara_production_koz", 31, "200 - 230", "attributable:21/25"),
                ("north_mara_aisc_usd_per_oz", 31, "$1,520 to $1,680", "attributable:21/25"),
                ("lumwana_aisc_usd_per_lb", 32, "$3.40 to $3.75", "100%")):
            row = pairs["guidance_" + key][0]
            self.assertEqual((row["page"], row["token"], row["basis"].split(";")[0]), (page, token, basis))

    def test_aif_sentence_cannot_borrow_another_sites_or_years_rates(self):
        text = ("North Mara (84% basis) At North Mara, the Company expects its equity share of 2026 gold "
                "production to be in the range of 42 - 55 thousand ounces, as planned. In 2026, Barrick expects "
                "cost of sales attributable to gold to be in the range of $1,100 to $1,200 per ounce and "
                "total cash costs are expected to be in the range of $930 to $940 per ounce, higher. "
                "Barrick expects all-in sustaining costs to be $1,000 to $1,040 per ounce, higher.")
        self.assertEqual(guidance.aif_ranges(text, "North Mara")[-1], "$1,000 to $1,040")
        for bad in (text * 2, text.replace("84%", "80%"), "North Mara (80% basis) " + text,
                    text.replace("2026", "2024"),
                    text.replace("per ounce", "per pound"), text.replace("to $1,040", "to $940"),
                    text.replace("Barrick expects all-in", "At Another Mine, Barrick expects all-in")):
            with self.assertRaises(ValueError):
                guidance.aif_ranges(bad, "North Mara")

    @unittest.skipUnless(os.environ.get("FMINE_REAL_FILES") == "1", "needs registered MD&As, Poppler and MuPDF")
    def test_registered_tables_keep_every_supported_site_and_vintage(self):
        root = Path(__file__).resolve().parents[2]
        profile = tomllib.loads((root / "registries/sources/barrick.toml").read_text())
        base = b'schema = "fmine.transcriptions.v2"\nissuer = "barrick"\n'
        rows = tomllib.loads(hemlo.merge(base, guidance.readings(root, profile)).decode())["entry"]
        # FACT. FY2023 includes Long Canyon, excludes Porgera and prints copper
        # in M lbs. Only Q3 has attributable copper sales for the two rates.
        # FY2025 excludes Loulo-Gounkoto and FY2026 excludes Tongon.
        self.assertEqual(Counter(r["period"] for r in rows),
                         {"2023FY": (4 * 12 * 3 + 2 * 2) * 2, "2024FY": 4 * 14 * 3 * 2,
                          "2025FY": 4 * 13 * 3 * 2, "2026FY": 4 * 13 * 3 * 2})
        self.assertEqual(len({r["doc"] for r in rows}), 16)
        pairs = {}
        for row in rows:
            pairs.setdefault((row["doc"], row["quantity"]), []).append(row)
        self.assertEqual(len(pairs), 628)
        self.assertEqual(pairs["Barrick_Q4_2022_MD-A.pdf", "guidance_long_canyon_production_koz"][0]["token"],
                         "0 - 10")
        self.assertEqual(pairs["Barrick_Q4_2023_MD-A.pdf", "guidance_porgera_production_koz"][0]["token"],
                         "50 - 70")
        for a, b in pairs.values():
            self.assertEqual({a["reader"], b["reader"]}, {"poppler_layout", "mupdf_text"})
            self.assertEqual(dict(a, reader=b["reader"]), b)
            self.assertEqual(a["reader_kind"], "agent")
            self.assertTrue(a["col"].startswith(a["period"][:4] + " forecast "))
            self.assertNotIn(a["row"].split(" (")[0], ("Nevada Gold Mines", "Hemlo", "Lumwana"))
            if a["period"] == "2023FY":
                self.assertNotEqual(a["unit"], "kt")
                if a["unit"] == "usd_per_lb":
                    self.assertEqual(a["doc"], "Barrick_Q3_2023_MD-A.pdf")

    def test_pre_workbook_pdf_has_its_own_dated_listing(self):
        profile = tomllib.loads((Path(__file__).resolve().parents[2] / "registries/sources/barrick.toml").read_text())
        doc = guidance.filing(profile, "2023Q4")
        self.assertEqual(doc["published_at"], "2024-02-14")
        for change in (dict(url=doc["url"].replace("q4/", "q3/")), dict(published_at="2024-02-13"),
                       dict(published_at_basis=""), dict(kind="aif")):
            with self.assertRaises(ValueError):
                guidance.filing(dict(profile, document=[dict(doc, **change)]), "2023Q4")

    def test_legacy_copper_volume_and_sold_basis_are_not_interchangeable(self):
        header = ("2023 forecast attributable production (M lbs) 2023 forecast COSa ($/lb) "
                  "2023 forecast C1 cash costsb ($/lb) 2023 forecast AISCb ($/lb) Copper")
        self.assertIn("M lbs", guidance.check_header(header, 2023, True)[0])
        for bad, year in [(header.replace("M lbs", "kt"), 2023), (header.replace("2023", "2024"), 2024)]:
            with self.assertRaises(ValueError):
                guidance.check_header(bad, year, True)
        gold = "Ounces sold - equity basis Total cash costs per ounce All-in sustaining costs per ounce"
        guidance.check_sales(gold, False, "2023Q1")
        with self.assertRaises(ValueError):
            guidance.check_sales(gold, False, "2024Q1")
        copper = "Pounds sold - consolidated basis C1 cash costs per pound All-in sustaining costs per pound"
        guidance.check_sales(copper, True, "2023Q2")
        with self.assertRaises(ValueError):
            guidance.check_sales(copper, True, "2023Q3")

    @unittest.skipUnless(os.environ.get("FMINE_REAL_FILES") == "1", "needs registered MD&As and both readers")
    def test_attributable_mlb_is_separate_from_consolidated_copper_costs(self):
        root = Path(__file__).resolve().parents[2]
        profile = tomllib.loads((root / "registries/sources/barrick.toml").read_text())
        rows = list(guidance.readings(root, profile, include_lumwana=True, include_mlb=True))
        volumes = [r for r in rows if r["quantity"].endswith("_production_mlb")]
        self.assertEqual(len(volumes), 22)
        # FACT. Operating Division Guidance, PDF pages 12, 13, 14 and 14 respectively.
        for q, page in (("2022Q4", 12), ("2023Q1", 13), ("2023Q2", 14), ("2023Q3", 14)):
            doc = guidance.filing(profile, q)
            items = [r for r in rows if r["doc"] == doc["file"]]
            if q != "2023Q3":
                self.assertFalse(any(r["unit"] == "usd_per_lb" for r in items))
            for site, token in (("Zaldívar (50%)", "100 - 110"), ("Jabal Sayid (50%)", "65 - 75"),
                                ("Lumwana", "260 - 290")):
                pair = [r for r in items if r["row"] == site and r["unit"] == "Mlb"]
                if site == "Lumwana" and q == "2022Q4":
                    self.assertEqual(pair, [])
                    continue
                a, b = pair
                self.assertEqual(dict(a, reader=b["reader"]), b)
                self.assertEqual({a["reader"], b["reader"]}, {"poppler_layout", "mupdf_text"})
                self.assertEqual((a["token"], a["page"], a["doc_sha256"]), (token, page, doc["sha256"]))
                self.assertEqual((a["period"], a["col"]), ("2023FY", "2023 forecast attributable production (M lbs)"))
                self.assertEqual(a["basis"], "100%" if site == "Lumwana" else "attributable:1/2")

    def test_q4_actuals_are_never_forecasts_or_cost_denominators(self):
        row = "Alpha (84%)c 194 1,111 901 1,213 210 - 220 1,200 - 1,300 990 - 999 1,400 - 1,500"
        for layout in (True, False):
            text = row if layout else row + " Beta (50%) 1 2 3 4"
            label, values = guidance.forecasts(text, "Alpha", "84", True, False, layout)
            self.assertEqual(label, "Alpha (84%)c")
            self.assertEqual(values, ("210 - 220", "1,200 - 1,300", "990 - 999", "1,400 - 1,500"))
            for bad in (row * 2, row.replace("84%", "48%"), row.replace("194 ", ""),
                        row.replace("990 - 999 ", ""), row + " 1 - 2", row.replace("220", "200")):
                with self.subTest(bad=bad, layout=layout), self.assertRaises(ValueError):
                    guidance.forecasts(bad, "Alpha", "84", True, False, layout)
        with self.assertRaises(ValueError):
            guidance.forecasts(row, "Alpha", "84", False, False, True)

    def test_copper_keeps_decimal_scale_and_compact_cos_column(self):
        row = "Beta (50%) 10 - 12 3.10 -3.20 1.50 - 2.00 3.00 - 3.20"
        self.assertEqual(guidance.forecasts(row, "Beta", "50", False, True, True),
                         ("Beta (50%)", ("10 - 12", "3.10 -3.20", "1.50 - 2.00", "3.00 - 3.20")))
        for bad in (row.replace("3.10 -3.20 ", ""), row.replace("1.50", "1,500"), row.replace("2.00", "2"),
                    row.replace("3.10", "3.21"), row.replace("3.10", "3.1")):
            with self.assertRaises(ValueError):
                guidance.forecasts(bad, "Beta", "50", False, True, True)

    def test_forecast_header_binds_date_metric_order_metal_and_denominator(self):
        text = ("2027 forecast attributable production (koz) 2027 forecast COSa ($/oz) "
                "2027 forecast TCCb ($/oz) 2027 forecast AISCb ($/oz) Gold")
        self.assertEqual(guidance.check_header(text, 2027, False),
                         ("2027 forecast attributable production (koz)", "2027 forecast COSa ($/oz)",
                          "2027 forecast TCCb ($/oz)", "2027 forecast AISCb ($/oz)"))
        for bad in (text * 2, text + " " + text, text.replace("2027", "2026", 1), text.replace("koz", "kt"),
                    text.replace("TCCb", "AISCb"), text.replace("$/oz", "$/lb"),
                    text.replace("attributable", "total")):
            with self.assertRaises(ValueError):
                guidance.check_header(bad, 2027, False)

    def test_cos_needs_the_operating_tables_own_attributable_sales_note(self):
        share = " (both on an attributable basis using Barrick’s ownership share)."
        text = ("Total Copper 10 - 20 a. Gold COS/oz is calculated as cost of sales across our gold operations "
                "(excluding sites in closure or care and maintenance) divided by ounces sold" + share +
                " Copper COS/lb is calculated as cost of sales across our copper operations divided by pounds sold"
                + share + " b. Further information")
        guidance.check_cos_basis(text)
        for bad in (text * 2, text.replace("ounces sold", "ounces produced"), text.replace("COS/lb", "COS/oz"),
                    text.replace("attributable", "consolidated", 1), text.replace("pounds sold", "pounds produced"),
                    text.replace(" a. ", " z. "), text.replace(" b. ", " except Zaldívar b. ")):
            with self.assertRaises(ValueError):
                guidance.check_cos_basis(bad)

    @unittest.skipUnless(os.environ.get("FMINE_REAL_FILES") == "1", "needs registered filings and both readers")
    def test_cos_stays_separate_from_cash_costs_and_discontinued_or_adjusted_definitions(self):
        root = Path(__file__).resolve().parents[2]
        profile = tomllib.loads((root / "registries/sources/barrick.toml").read_text())
        rows = list(guidance.readings(root, profile, include_hemlo=True, include_lumwana=True, include_cos=True))
        cos = [r for r in rows if "_cos_" in r["quantity"]]
        self.assertEqual(Counter((r["period"], r["unit"]) for r in cos),
                         {(f"{yr}FY", unit): 2 * n for yr, gold, copper in
                          [(2023, 51, 11), (2024, 52, 12), (2025, 48, 12), (2026, 40, 12)]
                          for unit, n in [("usd_per_oz", gold), ("usd_per_lb", copper)]})
        for a, b in zip(cos[::2], cos[1::2], strict=True):
            self.assertEqual({a["reader"], b["reader"]}, {"poppler_layout", "mupdf_text"})
            self.assertEqual(dict(a, reader=b["reader"]), b)
            self.assertTrue(a["basis"].endswith(";cos=issuer-reported-per-sold-" + a["unit"][-2:]))
            self.assertNotEqual((a["period"], a["quantity"]), ("2026FY", "guidance_loulo_gounkoto_cos_usd_per_oz"))
        self.assertEqual([r["doc"] for r in cos[::2] if r["token"] == "4.80 -5.10"],
                         ["Barrick_Q4_2025_MD-A.pdf", "Barrick_Q1_2026_MD-A.pdf"])
        first = [r for r in rows if r["doc"] == "Barrick_Q4_2022_MD-A.pdf" and r["reader"] == "mupdf_text"]
        self.assertEqual([(r["row"], r["token"]) for r in first if r["unit"] == "usd_per_lb"],
                         [("Zaldívar (50%)", "3.40 - 3.70"), ("Jabal Sayid (50%)", "1.80 - 2.10")])
        self.assertEqual(next(r["token"] for r in first if r["quantity"] == "guidance_carlin_cos_usd_per_oz"),
                         "1,030 - 1,110")

    def test_sales_basis_requires_the_right_metal_and_both_rates(self):
        text = "Pounds sold - attributable basis (Mlb) C1 cash costs/lb AISC/lb"
        guidance.check_sales(text, True)
        for bad in (text.replace("sold", "produced"), text.replace("attributable", "project"),
                    text.replace("AISC/lb", "AISC/oz"), text.replace("C1", "TCC")):
            with self.assertRaises(ValueError):
                guidance.check_sales(bad, True)
        with self.assertRaises(ValueError):
            guidance.check_sales(text, False)

    def test_publication_is_bound_to_the_linked_filing(self):
        doc = dict(file="Barrick_Q4_2025_MD-A.pdf", kind="mda", pages=140, sha256="a" * 64, url="https://issuer/a",
                   published_at="2026-02-05", published_at_basis="acceptance")
        source = dict(kind="mine_stats", quarter="2025Q4", filing_pdf_sha256="a" * 64, filing_pdf_url=doc["url"])
        profile = dict(document=[doc], source=[source])
        self.assertEqual(guidance.filing(profile, "2025Q4"), doc)
        for change in (dict(sha256="b" * 64), dict(pages=12), dict(published_at_basis=""),
                       dict(kind="aif"), dict(published_at="2025-02-05"), dict(url="https://issuer/b")):
            with self.assertRaises(ValueError):
                guidance.filing(dict(profile, document=[dict(doc, **change)]), "2025Q4")
        with self.assertRaises(ValueError):
            guidance.filing(dict(profile, source=[source, source]), "2025Q4")

    def test_vintages_coexist_but_a_changed_read_at_one_filing_refuses(self):
        base = b'schema = "fmine.transcriptions.v2"\nissuer = "barrick"\n'
        a = dict(doc="a.pdf", doc_sha256="a" * 64, page=1, table="Forecast", row="Alpha",
                 col="Production", period="2027FY", token="20 - 25", quantity="guidance_alpha_production_koz",
                 reader="poppler_layout", reader_kind="agent", basis="attributable:21/25", unit="koz")
        b = dict(a, doc="b.pdf", doc_sha256="b" * 64, token="22 - 25")
        data = hemlo.merge(base, [a, b])
        self.assertEqual(hemlo.merge(data, [a, b]), data)
        for change in (dict(token=b["token"]), dict(page=2), dict(basis="100%"), dict(period="2026FY")):
            with self.assertRaises(ValueError):
                hemlo.merge(data, [dict(a, reader="mupdf_text", **change)])


class VisibleIdentitiesTest(unittest.TestCase):
    def setUp(self):
        self.prefix = "Barrick_Q3_2026_AISC.xlsx:Q3 2026!"
        self.sheet = {"B2": "Carlin", "C2": "Kibali", "A5": "Cost of sales applicable to gold production",
                      "A11": "Total cash costs", "A17": "All-in sustaining costs", "A18": "Ounces sold",
                      "A19": "COS/oz", "A20": "Total cash costs per ounce", "A21": "AISC/oz"}
        self.targets = aisc_targets(self.prefix, self.sheet, {}, "2026Q3", {}, {})
        self.rows, self.claims = [], {}
        for col, subject in (("B", "Carlin"), ("C", "Kibali")):
            for row, family, refs in (
                (11, "tcc_footing", [(11, "total"), (5, "line")]),
                (17, "aisc_footing", [(17, "total"), (11, "line"), (5, "counted")]),
                (19, "cos_per_oz", [(19, "rate"), (5, "numerator"), (18, "ounces")]),
                (20, "tcc_per_oz", [(20, "rate"), (11, "numerator"), (18, "ounces"), (5, "counted")]),
                (21, "aisc_per_oz", [(21, "rate"), (17, "numerator"), (18, "ounces"), (5, "counted")]),
            ):
                at = self.prefix + col + str(row)
                operands = [{"at": self.prefix + col + str(r), "role": role} for r, role in refs]
                self.rows.append({"at": at, "family": family, "state": "i", "cited": {"operands": operands}})
                for operand in operands:
                    self.claims[operand["at"]] = {"subject": subject}

    def test_aisc_keys_detect_same_total_swaps_and_deleted_claims(self):
        keys = {}
        aisc_targets(self.prefix, self.sheet, {}, "2026Q3", {}, {}, keys=keys)
        left, right = self.prefix + "B19", self.prefix + "C19"
        claim = {"subject": "Carlin", "vintage": "2026Q3", "period": "2026Q3",
                 "line": "cost of sales per ounce", "occurrence": 0, "unit": "usd_per_oz",
                 "scope": {"kind": "site"}, "ownership_basis": {"kind": "unprinted"},
                 "printed_basis": {"kind": "unprinted"}, "basis_evidence": None, "status_evidence": None,
                 "value": {"kind": "number"}, "evidence": "issuer_assertion", "knowledge": "known"}
        pair = {left: claim, right: dict(claim, subject="Kibali")}
        expected = {at: keys[at] for at in pair}
        check_aisc_keys(expected, pair)
        with self.assertRaisesRegex(ValueError, "subject.*B19"):
            check_aisc_keys(expected, {left: pair[right], right: pair[left]})
        with self.assertRaisesRegex(ValueError, "missing.*C19"):
            check_aisc_keys(expected, {left: claim})
        for field, changed in (("unit", "usd_m"), ("period", "2026Q2"), ("line", "total cash costs"),
                               ("status_evidence", "E818"), ("evidence", "measured"), ("knowledge", "unknown"),
                               ("scope", {"kind": "region"}), ("occurrence", False),
                               ("ownership_basis", {"kind": "attributable", "share": "9/20"}),
                               ("printed_basis", {"kind": "consolidated100"}), ("basis_evidence", "E457")):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, field + ".*B19"):
                check_aisc_keys(expected, {left: {**claim, field: changed}, right: pair[right]})

    def test_reprinted_share_requires_observation_and_publication_labels(self):
        profile = {"share": [{"subject": "Carlin", "num": 123, "den": 200, "evidence": "E457"}]}
        prefix = "Barrick_Q3_2026_AISC.xlsx:YTD Q2 2025!"
        labels = {(q, "Carlin"): f"{q}:QTD!A5" for q in ("2025Q1", "2025Q2", "2026Q3")}

        def derive(hits):
            return aisc_key(prefix, "COS/oz", "Carlin", "2026Q3", "A32", profile, hits)

        key = derive(labels)
        self.assertEqual(key["period"], "2025H1")
        self.assertEqual(key["ownership_basis"], {"kind": "attributable", "share": "123/200", "source": "registry"})
        self.assertEqual(key["basis_evidence"], f"E457 at {prefix}A32. Confirmed by "
                         "2025Q1:QTD!A5, 2025Q2:QTD!A5, 2026Q3:QTD!A5")
        for missing in labels:
            unresolved = derive({k: v for k, v in labels.items() if k != missing})
            self.assertEqual(unresolved["ownership_basis"], {"kind": "unprinted"})
            self.assertIsNone(unresolved["basis_evidence"])
        for name, period in (("2024", "2024FY"), ("YTD Dec 31 2023", "2023FY"),
                             ("YTD Sept 30 2023", "20239M"), ("YTD Q3 2026", "20269M")):
            self.assertEqual(aisc_period(name), period)
        with self.assertRaisesRegex(ValueError, "unknown AISC"):
            aisc_period("Q9 2026")
        with self.assertRaisesRegex(ValueError, "future AISC"):
            aisc_key(prefix, "TCC", "Carlin", "2025Q1", None, profile, labels)

    def test_first_release_follows_moved_columns_and_excludes_withheld_zeros(self):
        keys, claims, sources, refs = {}, {}, {}, []
        for q, col in enumerate("BEH", 1):
            file, vintage = f"book{q}.xlsx", f"2025Q{q}"
            prefix = f"{file}:Q1 2025!"
            at = prefix + col + "19"
            keys[at] = aisc_key(prefix, "COS/oz", "Carlin", vintage, None, {}, {})
            sources[file] = str(q) * 64, vintage
            claims[at] = dict(keys[at], claim_id=col, value={"kind": "number", "displayed": "0"})
            refs.append(dict(at=at, claim_id=col, release=vintage, sha256=sources[file][0]))
        first, middle, last = refs
        entries = [dict(subject="Carlin", period="2025Q1", metric="cost of sales per ounce",
                        state="i", exclusion=None, first=[first], current=[ref],
                        comparison=dict(reason=None, state="unchanged", token_glyph_changed=False))
                   for ref in (last, middle)]

        def compare(rows):
            return aisc_reprints(keys, claims, sources, {"entries": rows})

        self.assertEqual(len(compare(entries)), 2)
        for invented in (dict(entries[0], disclosed=True),
                         dict(entries[0], comparison=dict(entries[0]["comparison"], rounding_only=True))):
            with self.assertRaisesRegex(ValueError, "unsupported AISC reprint explanation"):
                compare([invented, entries[1]])
        for wrong in (entries[:1], [dict(entries[0], first=[middle]), entries[1]],
                      [entries[0], entries[0]], [dict(entries[0], state="iv"), entries[1]]):
            with self.assertRaisesRegex(ValueError, "reprint|duplicate receipt"):
                compare(wrong)
        claims[last["at"]]["value"]["displayed"] = "1"
        with self.assertRaisesRegex(ValueError, "changed AISC rate"):
            compare(entries)
        for claim in claims.values():
            claim["value"] = {"kind": "nil", "token": "0", "reason": "withheld"}
        with self.assertRaisesRegex(ValueError, "classification"):
            compare(entries)
        withheld = [dict(e, state=None, exclusion="non_numeric_comparison") for e in entries]
        self.assertEqual([result[0] for result in compare(withheld).values()], [None, None])

    def test_exact_population_and_primary_citation(self):
        check_targets(self.rows, self.targets, self.claims)
        for rows in (self.rows[1:], self.rows[1:] + [self.rows[1]],
                     [dict(self.rows[0], family="aisc_footing")] + self.rows[1:]):
            with redirect_stdout(io.StringIO()), self.assertRaisesRegex(ValueError, "identity population"):
                check_targets(rows, self.targets, self.claims)
        first = self.rows[0]
        for citations in ([], first["cited"]["operands"][:1], first["cited"]["operands"] * 2,
                          [first["cited"]["operands"][0], self.rows[5]["cited"]["operands"][1]],
                          self.rows[5]["cited"]["operands"],
                          [{"at": first["at"], "role": "rate"}]):
            with self.assertRaisesRegex(ValueError, "target.*B11"):
                check_targets([dict(first, cited={"operands": citations})] + self.rows[1:], self.targets, self.claims)
        self.claims[first["at"]]["subject"] = "Kibali"
        with self.assertRaisesRegex(ValueError, "subject.*B11"):
            check_targets(self.rows, self.targets, self.claims)

    def test_reprint_summary_cannot_swap_states_or_count_withheld_as_numeric(self):
        pairs = {("a", "b"): ("i", None, None, False),
                 ("c", "d"): (None, "non_numeric_comparison", None, False)}
        states = dict(i=1, ii=0, iii=0, iv=0, v=0)
        ledger = dict(comparisons=2, instances=1, excluded=1, by_state=states, ii_reconstructed=0, ii_stated=0)
        self.assertEqual(check_pair_totals("aisc", ledger, pairs), {"i": 1, "non_numeric_comparison": 1})
        for change in (dict(by_state=dict(states, i=0, iii=1)), dict(by_state=dict(states, i=True)),
                       dict(instances=2, excluded=0), dict(comparisons=1), dict(ii_stated=1)):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "incorrect aisc"):
                check_pair_totals("aisc", dict(ledger, **change), pairs)

    def test_moved_total_needs_identical_semantic_inputs_to_persist(self):
        claims, rows = {}, []
        for vintage, col in (("2024Q3", "B"), ("2025Q2", "G")):
            prefix = vintage + "!" + col
            row = dict(at=prefix+"11", family="tcc_footing", state="iii", cited={"operands": []})
            rows.append(row)
            for r, name, amount in ((5, "cost of sales", 12), (6, "depreciation", -2), (11, "total cash costs", 9)):
                at = prefix + str(r)
                claims[at] = dict(subject="Example", period="2024Q2", vintage=vintage, sha256=col.lower() * 64,
                                  line=name, occurrence=0, unit="usd_m", scope={"kind": "site"},
                                  ownership_basis={"kind": "unprinted"})
                row["cited"]["operands"].append(dict(at=at, role="line" if r < 11 else "total", v=amount))
        first, later = rows
        steps = identity_history(rows, claims, {})["steps"]
        self.assertEqual(steps, [{"from": "/sequence/0", "to": "/sequence/1",
                                  "kind": "persisted", "operands_changed": False}])
        later["cited"]["operands"].reverse()
        self.assertEqual(identity_history(rows, claims, {})["steps"], steps)
        claims["2025Q2!G6"]["occurrence"] = 1
        self.assertEqual(identity_history(rows, claims, {})["steps"][0]["kind"], "reclassified")
        claims["2025Q2!G6"]["occurrence"] = 0
        a, b = later["cited"]["operands"][1:]
        a["v"], b["v"] = b["v"], a["v"]
        self.assertTrue(identity_history(rows, claims, {})["steps"][0]["operands_changed"])
        later["state"] = "i"
        self.assertEqual(identity_history(rows, claims, {})["steps"][0]["kind"], "corrected")
        self.assertEqual(identity_history([first], claims, {})["steps"][0]["kind"], "single_vintage")

    def test_deleted_or_relabelled_history_cannot_count_as_the_first_observation(self):
        claims = {k: dict(subject="Example", period="2024Q2", vintage=q, sha256=k * 64)
                  for k, q in (("a", "2024Q3"), ("b", "2025Q2"))}
        rows = [dict(at=k, family="tcc_footing", state="iii", cited={"operands": []}) for k in claims]
        history = identity_history(rows, claims, {})
        for changed in ([], [history, history], [dict(history, subject="Other")],
                        [dict(history, first_registered=history["sequence"][1])],
                        [dict(history, sequence=history["sequence"][::-1])],
                        [dict(history, steps=[dict(history["steps"][0], operands_changed=0)])]):
            section = dict(unkeyed=[], transitions=changed)
            with self.assertRaisesRegex(ValueError, "AISC history"):
                check_histories(dict(instances=rows, issuer_consistency=section), claims, {("a", "b"): None}, {})

    def test_review_keeps_a_token_change_and_a_basis_conflict_out_of_arithmetic(self):
        def claim(shown, kind="number"):
            return dict(subject="Example", period="2024Q1", line="summary:aisc_usd_per_oz",
                        vintage="2025Q1", unit="usd_per_oz", ownership_basis={"kind": "unprinted"},
                        printed_basis={"kind": "unprinted"}, value=dict(kind=kind, displayed=shown, token=shown))
        claims = dict(a=claim("25"), b=claim("20"), c=claim("—", "nil"), d=claim("n/a", "not_applicable"))
        changed = {("a", "b"): ("ii", None, "value", False),
                   ("c", "d"): (None, "non_numeric_comparison", "token", False),
                   ("b", "a"): ("iii", None, "registered_basis_correction", False)}
        by_kind = {case["category"]: case for case in review_cases(claims, changed, {}, {}, {}, {})}
        self.assertEqual(by_kind["value"]["change"], "-5")
        self.assertNotIn("change", by_kind["registered_basis_correction"])
        self.assertNotIn("change", by_kind["token"])
        self.assertEqual([v["shown"] for v in by_kind["token"]["observations"]], ["—", "n/a"])
        for later in (claim("—"), claim("25%"), dict(claim("20"), unit="usd_m"),
                      dict(claim("20"), ownership_basis={"kind": "consolidated100"})):
            pairs = {("a", "b"): ("ii", None, "value", False)}
            with self.subTest(later=later):
                self.assertNotIn("change", review_cases(dict(claims, b=later), pairs, {}, {}, {}, {})[0])

    def test_region_change_requires_the_covered_period_and_the_original_note(self):
        note = dict(id="E461", file_name="A.xlsx", locator="QTD!A33", from_quarter="2025Q4",
                    quoted_text="Boundary changed", evidence="E461")
        scope = dict(note="E461", subject="Region", line="gold", period_from="2024Q1", period_to="2025Q4")
        profile = dict(restatement_note=[note], restatement_scope=[scope])
        claim = dict(at="B!X1", subject="Region", line="gold", period="2024H1", unit="koz", occurrence=0, vintage="2026Q2")
        receipt = dict(note_id="E461", at="A.xlsx:QTD!A33", sha256="a" * 64, source_release="2025Q4",
                       from_quarter="2025Q4", quoted_text="Boundary changed", evidence="E461",
                       scope=dict(subject="Region", line="gold", period_from="2024Q1", period_to="2025Q4",
                                  unit="koz", occurrence=0))

        def verify(source=claim, text="Boundary changed", submitted=receipt):
            return regional_note({"comparison": {"disclosures": [submitted]}}, source, profile,
                                 {"A.xlsx:QTD!A33": text}, {"A.xlsx": ("a" * 64, "2025Q4")})

        self.assertEqual(verify()["text"], "Boundary changed")
        for wrong in (dict(source=dict(claim, vintage="2025Q3")), dict(source=dict(claim, period="2023FY")),
                      dict(text="Different text"), dict(submitted=dict(receipt, at="A.xlsx:QTD!B33"))):
            with self.assertRaisesRegex(ValueError, "regional disclosure"):
                verify(**wrong)

    def test_sustaining_interest_cannot_replace_operating_interest_on_reprint(self):
        keys, claims, sources, entries = {}, {}, {}, []
        for q, rows in ((1, (9, 16)), (2, (8, 15))):
            file, vintage = f"book{q}.xlsx", f"2026Q{q}"
            prefix = f"{file}:Q1 2026!"
            sheet = dict(self.sheet, A22="All-in sustaining costs per ounce (on a co-product basis)",
                         A26="Non-controlling interest", A27="All-in sustaining costs per ounce (on a co-product basis)")
            for r in rows:
                sheet[f"A{r}"] = "Non-controlling interests"
            table = {}
            aisc_targets(prefix, sheet, {}, vintage, {}, {}, keys=table)
            self.assertEqual(table[prefix + "B22"]["unit"], "usd_per_oz")
            self.assertNotIn(prefix + "B26", table)
            sources[file] = str(q) * 64, vintage
            for occurrence, r in enumerate(rows):
                at = f"{prefix}B{r}"
                keys[at] = table[at]
                self.assertEqual(keys[at]["occurrence"], occurrence)
                claims[at] = dict(keys[at], claim_id=at, value={"kind": "number", "displayed": "0"})
                ref = dict(at=at, claim_id=at, release=vintage, sha256=sources[file][0])
                if q == 1:
                    entries.append(dict(subject="Carlin", period="2026Q1", metric="non-controlling interests",
                                        state="i", exclusion=None, first=[ref],
                                        comparison=dict(reason=None, state="unchanged", token_glyph_changed=False)))
                else:
                    entries[occurrence]["current"] = [ref]
        self.assertEqual(len(aisc_reprints(keys, claims, sources, {"entries": entries})), 2)
        a, b = entries
        a["current"], b["current"] = b["current"], a["current"]
        with self.assertRaisesRegex(ValueError, "missing or unexpected AISC reprint"):
            aisc_reprints(keys, claims, sources, {"entries": entries})

    def test_original_and_reprinted_ounces_cite_different_basis_evidence(self):
        profile = {"share": [{"subject": "Carlin", "num": 123, "den": 200, "evidence": "E457"}]}
        sheet = dict(self.sheet, A18="Ounces sold - attributable basis (000s ounces)")
        labels = {("2026Q2", "Carlin"): "earlier:QTD!A5", ("2026Q3", "Carlin"): "later:QTD!A5"}

        def ounces(period, hits):
            prefix = f"book.xlsx:{period}!"
            keys = {}
            aisc_targets(prefix, sheet, {}, "2026Q3", profile, hits, keys=keys)
            return keys[prefix + "B18"]

        original = ounces("Q3 2026", {})
        self.assertEqual((original["unit"], original["line"]), ("koz", "ounces sold"))
        self.assertEqual(original["basis_evidence"], "E457; book.xlsx:Q3 2026!A18")
        self.assertEqual(ounces("Q2 2026", labels)["basis_evidence"],
                         "E457 at book.xlsx:Q2 2026!A18. Confirmed by earlier:QTD!A5, later:QTD!A5")
        del labels["2026Q2", "Carlin"]
        self.assertEqual(ounces("Q2 2026", labels)["ownership_basis"], {"kind": "unprinted"})

    def test_unpublished_column_requires_its_own_whole_column(self):
        column = {"B5": "line", "B11": "total", "B17": "total", "B18": "ounces",
                  "B19": "rate", "B20": "rate", "B21": "rate"}
        self.sheet.update(dict.fromkeys(column, "0"))
        targets = aisc_targets(self.prefix, self.sheet, dict.fromkeys(column, ("token", "-")), "2026Q3", {}, {})
        with self.assertRaisesRegex(ValueError, "all-zero"):
            check_targets(self.rows, targets, self.claims)
        for item in self.rows[:5]:
            item["state"] = "np"
            item["cited"]["operands"] = [{"at": self.prefix + ref, "role": role} for ref, role in column.items()]
        check_targets(self.rows, targets, self.claims)
        self.rows[1]["cited"]["operands"].pop()
        with self.assertRaisesRegex(ValueError, "target.*B17"):
            check_targets(self.rows, targets, self.claims)

    def test_share_basis_depends_on_operating_nci_and_same_release(self):
        self.sheet.update(A9="Non-controlling interests", A15="Non-controlling interests",
                          B9="1", C9="0", C15="1",
                          A31="Gold cost of sales per ounce is calculated as cost of sales "
                              "divided by ounces sold (both on an attributable basis using Barrick's ownership share)")
        label = "Barrick_Q3_2026_Mine_Stats.xlsx:QTD!A5"
        targets = aisc_targets(self.prefix, self.sheet, {}, "2026Q3", {}, {("2026Q3", "Carlin"): label})
        carlin = targets[self.prefix + "B19", "cos_per_oz"][1]
        kibali = targets[self.prefix + "C19", "cos_per_oz"][1]
        self.assertEqual({at for at, role in carlin if role == "label_check"}, {label, self.prefix + "A31"})
        self.assertFalse(any(role == "label_check" for at, role in kibali))
        self.assertEqual(kibali[self.prefix + "C15", "nci_line"], 1)
        with self.assertRaisesRegex(ValueError, "ownership label.*Carlin"):
            aisc_targets(self.prefix, self.sheet, {}, "2026Q3", {}, {("2026Q2", "Carlin"): label})

    def test_footing_receipt_binds_amounts_inputs_and_declared_construction(self):
        row = self.rows[0]
        line = self.prefix + "B5"
        displayed = {row["at"]: ("shown", "228"), line: ("shown", "228")}
        row.update(alternate_consistent=True, relaxation_only=False)
        total = {"name": "component_sum", "v": 228, "rule": "aisc.footing.component_sum",
                 "rules_version": "m0-ledger/1", "in": [line]}
        residual = {**total, "name": "residual", "v": 0, "rule": "aisc.footing.residual", "in": [row["at"], line]}
        row["cited"]["derived"] = [total, residual]

        def count(n, selector):
            return {"v": n, "of": f"instances[{selector}]", "rule": "ledger.instance_count",
                    "rules_version": "m0-ledger/1"}

        alt = {"construction": "rounded_once", "scored": False,
               "footing_consistent": count(1, "alternate_consistent=true,kind=footing"),
               "rate_consistent_of_declared_consistent": count(0, "alternate_consistent=true,kind=rate,state=i")}
        ledger = {"construction": "component_sum", "alternate_construction": alt,
                  "relaxation_only": count(0, "relaxation_only=true")}

        def check(item=row):
            with redirect_stdout(io.StringIO()):
                check_arithmetic({"instances": [item], "identity_ledger": ledger}, self.targets, displayed, {})

        check()
        for change in ({"v": 229}, {"in": [row["at"]]}, {"rule": "ledger.count"}, {"rules_version": "old"}):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "component_sum.*B11"):
                check(dict(row, cited={"derived": [dict(total, **change), residual]}))
        for values in ([], [total, total], [total, dict(residual, v=False)]):
            with self.assertRaisesRegex(ValueError, "B11"):
                check(dict(row, cited={"derived": values}))
        for change in ({"state": "np"}, {"alternate_consistent": 1}, {"relaxation_only": True}):
            with self.assertRaisesRegex(ValueError, "result.*B11"):
                check(dict(row, **change))
        alt["footing_consistent"]["v"] = 0
        with self.assertRaisesRegex(ValueError, "alternate construction count"):
            check()
        alt["scored"] = True
        with self.assertRaisesRegex(ValueError, "declared AISC construction"):
            check()


class GoldChangesTest(unittest.TestCase):
    def test_copper_refusals_must_match_originals_even_after_recounting(self):
        key = ("Copper Site", "2030Q2", "2031Q2")
        titles = [dict(at=f"{year}.xlsx:Mine!A1", sha256=digit * 64)
                  for year, digit in [(2030, "a"), (2031, "b")]]
        reason = "Basis mismatch: copper_site: cannot interpret copper sales as ounces of gold"
        row = {"subject": key[0], "from": key[1], "to": key[2], "scope": "copper_site",
               "kind": "refused", "reason": reason, "refusal": dict(code="FMINE-REF-105", what=reason),
               "inputs": [], "context": titles, "bars": [], "printed_rate_gap": None}

        def check(*rows):
            # Recompute all affected totals so a bad row cannot fail on the count check alone.
            counts = dict(gold_site_pairs=0, copper_site_pairs=0, company_pairs=0, region_pairs=0,
                          pairs=len(rows), bars=0, lmdi=0, additive_fallback=0, refused=0, sign_not_determined=0)
            for item in rows:
                counts[item["scope"] + "_pairs"] += 1
                counts[item["kind"]] += 1
            report = dict(schema="fmine.waterfall.v1", rules_version="m0-waterfall/1", pairs=list(rows),
                          descriptive_only=True, identifying=False, interpretation="non_identifying", counts=counts)
            return check_gold_bridges(report, {}, {}, {key: titles})

        self.assertEqual(check(row)[1]["pairs"], 0)
        for rows in [(), (row, row), (dict(row, subject="Other"),), (dict(row, scope="company"),),
                     (dict(row, context=[titles[0], titles[0]]),), (dict(row, total_delta=1),),
                     (dict(row, kind="lmdi", refusal=None, reason=None),),
                     (dict(row, refusal=dict(row["refusal"], code="FMINE-REF-104")),)]:
            with self.subTest(rows=rows), self.assertRaisesRegex(ValueError, "copper exclusion"):
                check(*rows)

    def test_cut_with_no_annual_pairs_still_requires_a_descriptive_report(self):
        report = dict(schema="fmine.waterfall.v1", rules_version="m0-waterfall/1", pairs=[],
                      descriptive_only=True, identifying=False, interpretation="non_identifying",
                      counts=dict(gold_site_pairs=0, copper_site_pairs=0, company_pairs=0, region_pairs=0,
                                  pairs=0, bars=0, lmdi=0, additive_fallback=0, refused=0, sign_not_determined=0))
        self.assertEqual(check_gold_bridges(report, {}, {}, {})[1]["bars"], 0)
        for change in [dict(identifying=0), dict(descriptive_only=False), dict(interpretation="causal"),
                       dict(counts=report["counts"] | dict(gold_site_pairs=False)),
                       dict(counts=report["counts"] | dict(bars=1))]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                check_gold_bridges(report | change, {}, {}, {})

    @unittest.skipUnless(os.environ.get("FMINE_REAL_FILES") == "1", "needs fmine and registered workbooks")
    def test_original_cost_changes_reject_altered_amounts_intervals_and_evidence(self):
        root = Path(__file__).resolve().parents[2]
        profile = tomllib.loads((root / "registries/sources/barrick.toml").read_text())
        # E877. These three controls have no affected iii/v identities. Read only their four releases.
        profile["source"] = [s for s in profile["source"] if s["quarter"] in ("2024Q3", "2025Q3", "2025Q2", "2026Q2")]
        expected, copper = original_site_pairs(profile, root / profile["corpus_dir"], [], {}, {})
        raw = subprocess.check_output(["fmine", "assure", "public", "--issuer", "barrick", "--through", "2026Q3",
                                       "--json"], cwd=root, timeout=250)
        payload = json.loads(raw, parse_float=Decimal)["payload"]
        rows = {(r["subject"], r["from"], r["to"]): r for r in payload["waterfall"]["pairs"]}
        self.assertIn(("Zaldívar", "2025Q2", "2026Q2"), copper)
        for key, titles in copper.items():
            self.assertEqual(rows[key]["context"], titles)
            self.assertEqual(rows[key]["refusal"]["code"], "FMINE-REF-105")
        claims = {v["at"]: v for v in payload["public_claims"]["cells"]}
        north = ("North Mara", "2025Q2", "2026Q2")
        veladero = ("Veladero", "2025Q2", "2026Q2")
        hemlo = ("Hemlo", "2024Q3", "2025Q3")
        case = check_gold_pair(rows[north], expected[north], claims)
        self.assertEqual((case["printed"], case["delta"], case["gap"]), (1285, 45640 / 37, 1905 / 37))
        self.assertAlmostEqual(case["grade_shift"], -174.21850713853705)
        additive = check_gold_pair(rows[veladero], expected[veladero], claims)
        self.assertEqual(len(additive["effects"]), 8)
        self.assertEqual(check_gold_pair(rows[hemlo], expected[hemlo], claims)["code"], "FMINE-REF-105")
        for key, path, bad in [
            (north, ("total_delta", "exact"), "1285"), (north, ("printed_rate_gap", "v"), 0),
            (north, ("bars", 2, "v"), 0), (north, ("bars", 0, "in"), []),
            (north, ("context", 0, "sha256"), "0" * 64), (north, ("inputs", 0, "vintage"), "2026Q2"),
            (north, ("inputs", 0, "ownership_basis"), dict(kind="consolidated100")),
            (north, ("closure_residual", "v"), 1), (north, ("bars", 1, "interval", 0), 24),
            (veladero, ("bars", -1, "exact"), None), (veladero, ("bars", 0, "sign_not_determined"), False),
            (veladero, ("bars", -1, "interval", 1), 9999), (hemlo, ("total_delta",), 0),
            (hemlo, ("refusal", "code"), "FMINE-REF-104"),
        ]:
            with self.subTest(site=key[0], path=path), self.assertRaisesRegex(ValueError, "gold AISC"):
                row = target = deepcopy(rows[key])
                for name in path[:-1]:
                    target = target[name]
                target[path[-1]] = bad
                check_gold_pair(row, expected[key], claims)


class AiscArithmeticTest(unittest.TestCase):
    def test_hidden_sheet_states_are_bound_to_source_cells_and_never_counted(self):
        def count(value, path):
            return dict(v=value, of="hidden_scope." + path, rule="report.record_count", rules_version="m0-ledger/1")

        scope = "sheet not displayed to readers"
        table = dict(file="f", sheet="s")
        family = "tcc_footing"
        records = [dict(table, cell="B4", family=family, state="iii"), dict(table, cell="C4", family=family, state="i")]
        totals = {s: count(int(s in ("i", "iii")), f"records[state={s}]") for s in ("i", "ii", "iii", "iv", "v", "np")}
        hidden = dict(scope=scope, counted=False, tables=[table], aisc_tables=count(1, "tables"),
                      instances=count(2, "records"), records=records, by_state=totals,
                      table_refusals=count(0, "table_refusal_records"), table_refusal_records=[],
                      unregistered_headers=count(0, "unregistered_header_records"), unregistered_header_records=[])
        targets, shown = {}, {}
        for col, total in (("B", 9), ("C", 10)):
            at = "f:s!" + col
            required = Counter([(at + "4", "total"), (at + "2", "line"), (at + "3", "line")])
            targets[at + "4", family] = ("Site", required, False)
            shown.update({at + "4": ("shown", str(total)), at + "2": ("shown", "10"), at + "3": ("token", "—")})
        # The single-unit difference fits a rounded-once total but fails component summation.
        printed = dict(at="f:s!B4", sha256="hash", v=9)
        lines = ["f:s!B2", "f:s!B3"]
        operands = [dict(printed, role="total"), dict(at=lines[0], role="line", sha256="hash", v=10),
                    dict(at=lines[1], role="line", sha256="hash", v=0)]
        total = {"v": 10, "in": lines, "rule": "aisc.footing.component_sum", "rules_version": "m0-ledger/1"}
        residual = {**total, "v": -1, "in": [printed["at"]] + lines, "rule": "aisc.footing.residual"}
        cert = dict(printed=printed, component_sum=total, residual=residual, total_cell="B4",
                    line_cells=["B2", "B3"], sign_flip_witness=None, alternate_consistent=True)
        cited = dict(operands=operands, derived=[dict(total, name="component_sum"), dict(residual, name="residual")])
        item = dict(records[0], scope=scope, subject="Site", sha256="hash", source="issuer", evidence="Assertion",
                    label="issuer_discrepancy", certificate=cert, cited=cited)
        hidden["exceptions"] = [item]

        def replay(**changes):
            return check_hidden_aisc(dict(hidden, **changes), targets, shown, {}, {"f": "hash"}, {})

        summary, rows, _ = replay()
        self.assertIs(summary["counted"], False)
        self.assertEqual([rows[k]["state"] for k in ("f:s!B4", "f:s!C4")], ["iii", "i"])
        for change in (dict(scope="visible"), dict(counted=0), dict(instances=count(2, "tables")),
                       dict(by_state=dict(totals, iii=count(1, "records[state=i]"))),
                       dict(tables=[dict(table, sheet="other")]), dict(records=[records[0]] * 2),
                       dict(records=[dict(records[0], state="i"), dict(records[1], state="iii")]),
                       dict(exceptions=[]), dict(exceptions=[item, item]), dict(exceptions=[dict(item, subject="Other")])):
            with self.subTest(field=next(iter(change))), self.assertRaises(ValueError):
                replay(**change)
        for change in (dict(sha256="other"), dict(v=False), dict(v=1), dict(role="total"), dict(at="f:s!C3")):
            wrong = dict(cited, operands=operands[:2] + [dict(operands[2], **change)])
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "citations.*B4"):
                replay(exceptions=[dict(item, cited=wrong)])

    def test_closed_intervals_precede_display_rounding(self):
        self.assertIsNone(rate_difference(1, Fraction(-1), Fraction(1, 2)))
        self.assertIsNone(rate_difference(-1, Fraction(-1, 2), Fraction(1)))
        sliver = rate_difference(1, Fraction(-1, 7), Fraction(1000, 2001))
        self.assertEqual(sliver, dict(rate_usd_oz=["-0.143", "0.500"], direction="above",
                                     gap_usd_oz="1/4002", gap_floor="0.000"))
        self.assertEqual(rate_difference(-1, Fraction(-1000, 2001), Fraction(1))["direction"], "below")

    def test_replay_cost_bounds_from_cells_and_reject_a_changed_k4_diagnostic(self):
        def count(value, suffix=""):
            return dict(v=value, rule="report.record_count", rules_version="m0-ledger/1",
                        of="one_cell_cos.records" + suffix)

        def row(site, column, state):
            return dict(file="f", sheet="s", subject=site, column=column, state=state)

        def failure(entry, basis, implied, at_share):
            return dict({k: v for k, v in entry.items() if k != "state"},
                        basis=basis, at_share=at_share, at_full=False, implied_oz=implied)

        # FACT. E691 and E819 on a compact sheet. The comparison rows are synthetic.
        records = [row("Veladero", "J", "fail"), row("North Mara", "M", "fail"),
                   row("North Mara", "N", "pass"), row("Region", "R", "refused")]
        failing = [failure(records[0], "1/1", ["43.563", "44.248"], None),
                   failure(records[1], "21/25", ["35.761", "36.082"], False)]
        report = {"records": records, "failing": failing, "columns": count(4), "pass": count(1, "[state=pass]"),
                  "fail": count(2, "[state=fail]"), "refused": count(1, "[state=refused]")}
        profile = {"share": [dict(subject="North Mara", num=21, den=25)]}
        targets, shown = {}, {}

        def add(site, family, rate, numerator, ounces, *extra):
            refs = Counter([("f:s!" + rate, "rate"), ("f:s!" + numerator, "numerator"),
                            ("f:s!" + ounces, "ounces"), *extra])
            targets["f:s!" + rate, family] = site, refs, False

        add("Veladero", "cos_per_oz", "J19", "J5", "J18")
        add("Veladero", "tcc_per_oz", "J20", "J10", "J18")
        add("Veladero", "aisc_per_oz", "J21", "J17", "J18")
        add("North Mara", "cos_per_oz", "M19", "M5", "M18", ("f:s!A1", "label_check"))
        add("North Mara", "cos_per_oz", "N19", "N5", "N18")  # E860, no operating adjustment
        add("Region", "cos_per_oz", "R19", "R5", "R18", ("f:s!N19", "member_rate"),
            ("f:s!N18", "member_ounces"), ("f:s!P19", "member_rate"), ("f:s!P18", "member_ounces"))
        for cell, value in dict(J5=67, J10=39, J17=84, J18=47, J19=1526, J20=886, J21=1915,
                                M5=117, M18=37, M19=2736, N5=10, N18=10, N19=1000,
                                P19=0, P18=0, R5=9, R18=10, R19=900).items():
            shown["f:s!" + cell] = ("shown", str(value))
        checks, counts = check_cost_rates(report, targets, shown, profile)
        self.assertEqual(counts, {"columns": 4, "fail": 2, "pass": 1, "refused": 1})
        self.assertNotIn("f:s!N19", checks)
        veladero = checks["f:s!J19"]
        self.assertEqual(veladero["rate_usd_oz"], ["1400.000", "1451.613"])
        self.assertEqual(veladero["gap_usd_oz"], "4581/62")
        self.assertEqual(veladero["implied_cost_usd_m"], ["70.935", "72.509"])
        self.assertEqual(veladero["rounded_once"]["common_koz"], ["43.591", "44.137"])
        self.assertEqual(checks["f:s!M19"]["implied_cost_usd_m"], ["118.863", "122.166"])
        self.assertNotIn("rounded_once", checks["f:s!M19"])
        self.assertEqual(checks["f:s!R19"], dict(rate_usd_oz=["999.500", "1000.500"], direction="below",
                                                gap_usd_oz="99", gap_floor="99.000", members=["f:s!N19"],
                                                excluded=["f:s!P19"]))
        shown["f:s!J20"] = ("shown", "500")
        self.assertIsNone(check_cost_rates(report, targets, shown, profile)[0]["f:s!J19"]["rounded_once"]["common_koz"])
        for change in ({"records": records[:3]}, {"records": [records[1], *records[1:]]},
                       {"fail": count(2, "[state=pass]")}, {"failing": []},
                       {"failing": [dict(failing[0], implied_oz=["43.564", "44.248"]), failing[1]]},
                       {"failing": [failing[0], dict(failing[1], basis="1/1")]},
                       {"failing": [failing[0], dict(failing[1], at_share=0)]}):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "one_cell_cos"):
                check_cost_rates(dict(report, **change), targets, shown, profile)

    def score(self, share=None, **groups):
        refs, displayed = Counter(), {}
        for role, amounts in groups.items():
            for i, value in enumerate(amounts):
                at = f"{role}{i}"
                refs[at, role] += 1
                displayed[at] = ("token", "-") if value is None else ("shown", str(value))
        return aisc_result(("Site", refs, False), displayed, {"Site": share})

    def test_tcc_and_aisc_signed_residual_and_half_unit_boundary(self):
        state, alt, values = self.score(total=[9], line=[11, -1])
        self.assertEqual((state, alt, [v["v"] for v in values]), ("iii", True, [10, -1]))
        self.assertEqual(self.score(total=[12], line=[10, None])[:2], ("iii", False))
        self.assertEqual(self.score(total=[12], line=[10, None], counted=[7, 3])[:2], ("iii", True))
        self.assertEqual(self.score(total=[13], line=[10, None], counted=[7, 3])[:2], ("iii", False))

    def test_rounded_once_never_overrides_the_scored_rate(self):
        state, alt, values = self.score(rate=[110], numerator=[10], ounces=[100], counted=[10, None])
        self.assertEqual((state, alt), ("i", False))
        self.assertEqual([v["v"] for v in values], [2, Decimal("89.552"), Decimal("110.553")])
        self.assertEqual(values[2]["in"], ["ounces0", "numerator0", "counted0", "counted1"])
        self.assertEqual(self.score(rate=[0], numerator=[1], ounces=[0]), ("np", None, []))
        self.assertEqual(self.score(rate=[1], numerator=[1], ounces=[0]), ("v", None, []))
        # 1000/2001 rounds out to 0.500, but the exact high bound misses the rate's box.
        state, _, values = self.score(rate=[1], numerator=[0], ounces=[1001])
        self.assertEqual((state, values[2]["v"]), ("iv", Decimal("0.500")))
        self.assertEqual(self.score(rate=[1], numerator=[0], ounces=[1000])[0], "i")

    def test_ownership_and_reconstruction_each_need_their_own_evidence(self):
        rate = {"rate": [500], "numerator": [100], "ounces": [100]}
        self.assertEqual(self.score(**rate)[:2], ("iv", None))
        self.assertEqual(self.score(**rate, label_check=[1], share=Fraction(1, 2))[:2], ("i", True))
        self.assertEqual(self.score(**rate, label_check=[1], share=Fraction(3, 5))[:2], ("iv", None))
        rate = {"rate": [1602], "numerator": [312], "ounces": [202], "counted": [26] * 12}
        self.assertEqual(self.score(**rate, component=[10])[:2], ("ii", None))
        self.assertEqual(self.score(**rate, component=[1])[:2], ("iv", None))
        self.assertEqual(self.score(**dict(rate, rate=[1545]), component=[10])[:2], ("i", True))

    def test_region_weights_refutation_and_missing_ounces(self):
        region = {"numerator": [100], "member_rate": [100, 300, None], "member_ounces": [10, 30, None]}
        self.assertEqual(self.score(**region, rate=[250], ounces=[40])[:2], ("i", True))
        self.assertEqual(self.score(**region, rate=[200], ounces=[40])[:2], ("iv", None))
        self.assertEqual(self.score(**region, rate=[250], ounces=[41])[:2], ("v", None))
        result = self.score(numerator=[100], member_rate=[0, 0, 0, 40], member_ounces=[1, 2, 3, 1],
                            rate=[11], ounces=[7])
        self.assertEqual(result[:2], ("i", False))

    def test_exception_must_preserve_the_signed_certificate_and_witness(self):
        printed = {"at": "f:s!B4", "sha256": "a" * 64, "v": 9}
        operands = [dict(printed, role="total"), {"at": "f:s!B2", "role": "line", "v": 10},
                    {"at": "f:s!B3", "role": "line", "v": 1}]
        lines = ["f:s!B2", "f:s!B3"]
        total, residual = {"v": 11, "in": lines}, {"v": -2, "in": [printed["at"]] + lines}
        cited = {"operands": operands, "derived": [dict(total, name="component_sum"), dict(residual, name="residual")]}
        row = {"at": printed["at"], "state": "iii", "alternate_consistent": False, "cited": cited}
        cert = {"printed": printed, "component_sum": total, "residual": residual, "total_cell": "B4",
                "line_cells": ["B2", "B3"], "sign_flip_witness": "B3", "alternate_consistent": False}
        item = {"cited": cited, "cell": "B4", "certificate": cert, "label": "issuer_discrepancy"}
        check_exception(item, row, {})
        for change in ({"residual": dict(residual, v=2)}, {"sign_flip_witness": "B2"}, {"alternate_consistent": 0}):
            with self.assertRaisesRegex(ValueError, "certificate.*B4"):
                check_exception(dict(item, certificate=dict(cert, **change)), row, {})
        with self.assertRaisesRegex(ValueError, "citations.*B4"):
            check_exception(dict(item, cited=dict(cited, derived=[])), row, {})

    def test_the_specific_missing_fact_cannot_be_replaced_by_report_prose(self):
        row = dict(at="f:s!J19", state="iv", cited=dict(operands=[dict(role="rate")]))
        rule = dict(subject="Veladero", family="cos_per_oz", evidence="E691, E836",
                    text="the ounce series behind the per-ounce rows")
        profile = dict(missing_fact=[rule])
        item = dict(subject="Veladero", family="cos_per_oz", label="undecidable_from_public_data",
                    reason_code="rate_outside_interval", cited=row["cited"], closing_document=None,
                    missing_fact="the ounce series behind the per-ounce rows (E691, E836)")
        check_exception(item, row, profile)
        for change in (dict(missing_fact="the numerator or denominator the issuer used"),
                       dict(subject="Other"), dict(closing_document="unregistered")):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "undecidable rate"):
                check_exception(dict(item, **change), row, profile)


class MineStatsLedgerTest(unittest.TestCase):
    def test_reprinted_joint_failure_keeps_both_choices_and_separate_sources(self):
        # DESIGN. A share of 50% and a site print impose disjoint halves of the same rounding box.
        files = {"2024Q1": "first", "2025Q1": "later"}
        claims, items = {}, []
        for vintage, file in files.items():
            ops = []
            for col, value, line in (("A", 5, "share"), ("B", 10, "project"), ("C", 6, "site")):
                addr = "Sheet!" + col + ("1" if file == "first" else "2")
                op = Op(vintage + ":" + addr, "num", Fraction(value), Fraction(1, 2), str(value))
                ops.append(op)
                basis = (dict(kind="consolidated100") if col == "B" else
                         dict(kind="attributable", source="printed", share="1/2"))
                claims[file + ":" + addr] = dict(
                    value=dict(kind="number", displayed=str(value)), line=line, unit="koz", vintage=vintage,
                    period="2024Q1", subject="Mine", scope=dict(kind="site"), occurrence=0, sha256=file,
                    ownership_basis=basis, printed_basis=basis, basis_evidence=None)
            a, b, s = ops
            common = dict(anchor=a.loc, state="i", period="2024Q1", group="current" if file == "first" else "prior",
                          field="prod", certificate=None)
            items.extend([dict(common, family="ownership", cells=[b.loc, a.loc], _ops=[b, a], _s=Fraction(1, 2)),
                          dict(common, family="site_sheet", cells=[a.loc, s.loc], _ops=[a, s])])
        _, failures = analyse(items, with_values=True)
        first, later = mine_conflicts(failures, items, files, claims)
        self.assertTrue(first["joint_only"])
        self.assertEqual(first["same_calculation"], ["2024Q1:Sheet!A1", "2025Q1:Sheet!A2"])
        self.assertEqual(first["same_calculation"], later["same_calculation"])
        self.assertTrue(all(o["sha256"] == "later" for o in later["observations"]))
        self.assertEqual(first["alternatives"], [
            [dict(ref="2024Q1:Sheet!B1", exact=["11", "11"], bounds=["11.000", "11.000"])],
            [dict(ref="2024Q1:Sheet!C1", exact=["19/4", "21/4"], bounds=["4.750", "5.250"])]])
        key = "later:Sheet!A2"
        for change in (dict(occurrence=1), dict(scope=dict(kind="region")), dict(line="other")):
            changed = {**claims, key: {**claims[key], **change}}
            self.assertTrue(all(len(c["same_calculation"]) == 1 for c in mine_conflicts(failures, items, files, changed)))
        for change in (dict(period="2025Q1"), dict(unit="kt"), dict(vintage="2024Q1"),
                       dict(value=dict(kind="number", displayed="5.0")), dict(subject="Other"),
                       dict(ownership_basis=dict(kind="attributable", share="3/4"))):
            with self.subTest(change=change), self.assertRaises(ValueError):
                mine_conflicts(failures, items, files, {**claims, key: {**claims[key], **change}})
        with self.assertRaises(KeyError):
            mine_conflicts(failures, items, files, {k: v for k, v in claims.items() if k != key})

    def test_joint_failure_needs_both_minimum_corrections_and_their_exact_bounds(self):
        # A = B/2 permits A up to 5.25, A = S needs at least 5.5. Each alone fits A = 5 ± 0.5.
        a, b, s = [Op(k, "num", Fraction(v), Fraction(1, 2)) for k, v in (("A", 5), ("B", 10), ("S", 6))]
        base = {"anchor": "A", "state": "i", "group": "current", "field": "prod", "certificate": None}
        items = [dict(base, family="ownership", cells=["B", "A"], _ops=[b, a], _s=Fraction(1, 2)),
                 dict(base, family="site_sheet", cells=["A", "S"], _ops=[a, s])]
        corrections = [{"cells": ["B"], "implied": {"B": "[11, 11]"}},
                       {"cells": ["S"], "implied": {"S": "[19/4, 21/4]"}}]
        component = {"component": "A", "cells": ["A", "B", "S"], "anchors": ["A", "A"],
                     "joint_only": True, "minimum": True, "corrections": corrections}
        ledger = {"components": 1, "joint_only": 1, "infeasible_components": 1, "indeterminate": [],
                  "infeasible": [component]}
        with redirect_stdout(io.StringIO()):
            check_mine_components(ledger, items)
        self.assertEqual([x["state"] for x in items], ["i", "i"])
        for change in ({"minimum": 1}, {"anchors": ["A"]}, {"corrections": corrections[:1]},
                       {"corrections": [corrections[0], dict(corrections[1], implied={"S": "[4, 6]"})]}):
            with self.assertRaisesRegex(ValueError, "joint evidence"):
                check_mine_components(dict(ledger, infeasible=[dict(component, **change)]), items)

    def test_unresolved_rate_keeps_its_operands_and_missing_fact(self):
        row = {"family": "sold_weighted_rate", "field": "cost", "subject": "Region", "group": "prior",
               "anchor": "q:s!A2", "cells": ["q:s!A1", "q:s!A2"], "certificate": None}
        items = [dict(row, state="iv", period="2024 H1", reason="cost_totals_unpublished")]
        entry = dict(row, period="2024H1", needs="cost_totals_unpublished")
        ledger = {"discrepancies": [], "unresolved": [entry]}
        check_mine_exceptions(ledger, items)
        for rows in ([], [dict(entry, cells=[])], [dict(entry, needs="unknown")]):
            with self.assertRaisesRegex(ValueError, "unresolved"):
                check_mine_exceptions(dict(ledger, unresolved=rows), items)

    def test_same_counts_cannot_hide_swaps_missing_rows_or_invalid_reasons(self):
        families = ("ownership", "quarter_sum", "site_sheet", "sites_to_region", "region_to_total",
                    "sites_to_subtotal", "sold_weighted_rate", "site_quarter_sum")
        groups = [{"family": f, "n": 0, "i": 0, "iii": 0, "iv": 0, "v": 0, "np": 0, "v_by_reason": {}}
                  for f in families]
        groups[0].update(n=2, i=1, v=1, v_by_reason={"withheld": 1})
        rows = [{"family": "ownership", "at": "f:QTD!C1", "state": "i"},
                {"family": "ownership", "at": "f:QTD!C2", "state": "v"}]
        identities = [{"family": "ownership", "anchor": "2026Q2:QTD!C1", "state": "i"},
                      {"family": "ownership", "anchor": "2026Q2:QTD!C2", "state": "v", "reason": "excluded_e818"}]
        ledger = {"records": rows, "construction": "rounded_once", "families": groups}

        def check(**changes):
            with redirect_stdout(io.StringIO()):
                check_mine_identities(dict(ledger, **changes), identities, {"2026Q2": "f"})

        check(records=rows[::-1])
        for records in (rows[:1], rows + rows[:1], [dict(rows[0], state="v"), dict(rows[1], state="i")]):
            with self.assertRaisesRegex(ValueError, "records differ"):
                check(records=records)
        for change in ({"n": 1}, {"i": True}, {"v_by_reason": {"blank_operand": 1}}, {"v_by_reason": {"withheld": True}}):
            with self.assertRaisesRegex(ValueError, "counts for ownership"):
                check(families=[dict(groups[0], **change)] + groups[1:])
        with self.assertRaisesRegex(ValueError, "family population"):
            check(families=groups[:-1] + groups[:1])
        with self.assertRaisesRegex(ValueError, "construction"):
            check(construction="component_sum")

    def test_site_coverage_counts_distinct_cells_and_keeps_overlapping_outcomes(self):
        population = {f"f:s!C{i}": ["numeric"] for i in range(1, 7)}
        population["f:s!C7"] = ["not_published"]
        displayed = dict.fromkeys(population, ("shown", "10"))
        displayed["f:s!C6"] = ("refused", "unsupported")
        identities = [{"anchor": "q:s!C1", "cells": ["q:s!C1", "q:s!C2", "q:s!C7"], "state": "i"},
                      {"anchor": "q:s!C1", "cells": ["q:s!C1", "q:s!C2"], "state": "iii"},
                      {"anchor": "q:s!C1", "cells": ["q:s!C1", None], "state": "v"}]
        pairs = {("f:s!C3", "f:s!C4"): ("ii", None, "value", False),
                 ("f:s!C3", "f:s!C5"): ("i", None, None, False)}
        args = population, identities, {"q": "f"}, pairs, displayed
        expected = {"numeric": 6, "passing_identity": 1, "discrepancy": 1, "refused": 2, "explained": 1,
                    "undecidable": 0, "multiple_states": 1, "extraction_only": 3}
        self.assertEqual(site_coverage(*args, anchors=True), (expected, {"f:s!C2", "f:s!C3", "f:s!C5"}))
        self.assertEqual(site_coverage(*args, anchors=False),
                         (dict(expected, passing_identity=2, discrepancy=2, multiple_states=2, extraction_only=2),
                          {"f:s!C3", "f:s!C5"}))

    def test_zero_weight_rate_gets_no_arithmetic_credit(self):
        population = {"f:s!A1": ["numeric"], "f:s!A2": ["numeric"], "f:s!B2": ["numeric"]}
        ops = [Op("q:s!A1", "num"), Op("q:s!B1", "nil"), Op("q:s!A2", "num"), Op("q:s!B2", "num"),
               Op("q:s!A3", "num")]
        identity = {"anchor": "q:s!A3", "cells": [o.loc for o in ops], "family": "sold_weighted_rate",
                    "state": "i", "certificate": "nil_token", "_ops": ops}
        counts, uncovered = site_coverage(population, [identity], {"q": "f"}, {},
                                          dict.fromkeys(population, ("shown", "10")), anchors=False)
        self.assertEqual((counts["passing_identity"], counts["extraction_only"]), (2, 1))
        self.assertEqual(uncovered, {"f:s!A1"})


class SiteRatesTest(unittest.TestCase):
    def setUp(self):
        self.cells, self.shown, self.labels, self.claims = {}, {}, {}, {}

    def add(self, block, line, unit, text, *, status=None, col="B"):
        # Comparative Q1 on a different sheet, current release Q2 and H1.
        vintage, period, sheet, row = (("2025Q1", "2024Q1", "A", 1), ("2025Q2", "2024Q2", "B", 1),
                                       ("2025Q2", "2024H1", "B", 51))[block]
        prefix = f"{vintage}.xlsx:{sheet}!"
        self.labels[prefix + "A1"] = "Mine Statistics (Gold)"
        at = f"{prefix}{col}{row + len(self.cells)}"
        owner = {"kind": "attributable", "share": "3/5"}
        self.cells[at] = (dict(subject="X", scope={"kind": "site"}, line=line, unit=unit,
                               vintage=vintage, period=period, ownership_basis=owner, sha256="a" * 64), status)
        self.claims[at] = {"claim_id": f"claim-{at}"}
        self.shown[at] = "shown", text
        return at

    def report(self, *uncovered):
        return site_checks(self.cells, self.shown, self.labels, self.claims, set(uncovered))

    def test_strip_precision_and_positive_tonnes(self):
        self.assertEqual(site_box("0.60%", "mass_fraction"), (Fraction(119, 20000), Fraction(121, 20000)))
        with self.assertRaises(ValueError):
            site_box("0.60", "mass_fraction")
        ratio = self.add(0, STRIP, "ratio", "2.00")
        ore = self.add(0, ORE, "kt", "1000")
        self.add(0, WASTE, "kt", "2000")
        report = self.report(ratio)
        self.assertEqual(report["cells_by_result"]["fits"], [ratio])
        self.assertEqual(report["checks"][0]["implied"], ["1333/667", "4001/1999"])
        for text, expected in (("2.01", "infeasible_rate"), ("2.1", "unavailable"), ("2.0", "fits")):
            self.shown[ratio] = "shown", text
            self.assertEqual(self.report()["checks"][0]["result"], expected)
        self.shown[ore] = "shown", "0"
        self.assertEqual(self.report()["checks"][0]["reason"], "nonpositive_weight")

    def test_rate_and_tonne_sum_need_the_same_weights(self):
        # Independently variable weights in [1,3] would allow means in [1,3].
        # A total of five restricts them to [2,3] with one shared solution.
        zero, four = (Fraction(0),) * 2, (Fraction(4),) * 2
        w = (Fraction(1), Fraction(3))
        stream = (w, w, (5, 5))
        self.assertEqual(weighted_site_bounds(zero, four, [stream]), (Fraction(8, 5), Fraction(12, 5)))
        self.assertIsNone(weighted_site_bounds(zero, four, [stream, (w, w, (7, 8))]))
        self.assertEqual(weighted_site_bounds(four, zero, [stream, (w, w, (6, 6))]),
                         (Fraction(20, 11), Fraction(24, 11)))

    def test_comparative_period_sheet_move_and_citations(self):
        line = "site:average grade (grams per tonne):processed"
        rates = []
        for block, (rate, tonnes) in enumerate((("1.00", "100"), ("3.00", "300"), ("2.50", "400"))):
            rates.append(self.add(block, line, "g_per_t", rate))
            self.add(block, PROCESSED, "kt", tonnes)
        report = self.report(*rates[:2])
        self.assertEqual(report["cells_by_result"]["fits"], sorted(rates[:2]))
        self.assertEqual(report["inputs"][rates[0]]["claim_id"], self.claims[rates[0]]["claim_id"])
        self.assertEqual(report["checks"][0]["operands"]["previous"][line], [rates[0]])
        self.shown[rates[2]] = "shown", "2.00"
        self.assertEqual(self.report()["checks"][0]["result"], "infeasible_rate")
        self.cells[rates[0]][0]["period"] = "2025Q1"
        self.assertEqual(self.report()["checks"][0]["reason"], "missing")

    def test_open_pit_cost_needs_both_streams_and_cannot_net_tonne_errors(self):
        line = "site:cost per tonne mined ($/tonne):open pit"
        for block, (rate, ore, waste) in enumerate((("2.00", "50", "50"), ("5.00", "50", "150"),
                                                      ("4.00", "100", "200"))):
            at = self.add(block, line, "usd_per_t", rate)
            pit_ore = self.add(block, ORE, "kt", ore)
            pit_waste = self.add(block, WASTE, "kt", waste)
        other = self.add(1, RECOVERY, "mass_fraction", "90%")
        report = self.report(other)
        self.assertEqual(report["checks"][0]["result"], "fits")
        self.assertEqual(report["cells_by_result"]["no_check"], [other])
        self.assertIn(other, report["inputs"])
        self.shown[pit_ore], self.shown[pit_waste] = ("shown", "102"), ("shown", "198")
        self.assertEqual(self.report()["checks"][0]["result"], "infeasible_tonnes")
        self.cells[at][0]["period"] = "2024FY"
        with self.assertRaisesRegex(ValueError, "invalid cumulative period"):
            self.report()

    def test_circuit_tonnes_do_not_borrow_from_another_stream_or_metal(self):
        for block in range(3):
            self.add(block, "site:cost per tonne processed ($/tonne):autoclave", "usd_per_t", "3.00")
            self.add(block, PROCESSED, "kt", "300")
            self.add(block, "site:tonnes processed (thousands):heap leach", "kt", "100")
        self.assertEqual(self.report()["checks"][0]["reason"], "missing")
        for block, tonnes in enumerate(("100", "100", "200")):
            self.add(block, "site:tonnes processed (thousands):autoclave", "kt", tonnes)
        self.assertEqual(self.report()["checks"][0]["result"], "fits")
        self.labels["2025Q1.xlsx:A!A1"] = "Mine Statistics (Copper)"
        self.assertEqual(self.report()["checks"][0]["reason"], "missing")

    def test_nil_tonnes_remain_a_cited_token(self):
        self.add(0, STRIP, "ratio", "2.00")
        self.add(0, ORE, "kt", "100")
        at = self.add(0, WASTE, "kt", "— ")
        self.shown.pop(at)
        self.claims[at]["value"] = {"kind": "nil", "token": "— "}
        report = self.report()
        self.assertEqual(report["checks"][0]["reason"], "nil")
        self.assertEqual(report["inputs"][at]["text"], "— ")

    def test_grade_footnote_requires_oxide_and_cannot_cross_a_header(self):
        line = "site:average grade (grams per tonne):processed"
        for block, (grade, tonnes) in enumerate((("1.00", "100"), ("3.00", "300"), ("2.50", "400"))):
            self.add(block, line, "g_per_t", grade)
            self.add(block, OXIDE, "kt", tonnes)
            self.add(block, PROCESSED, "kt", ("300", "300", "600")[block])
        for cell, _ in self.cells.values():
            cell["subject"] = "Phoenix"
        note = "4 At Phoenix, stated grades relate to material slated for processing at the oxide mill."
        self.labels.update({"2025Q1.xlsx:A!A21": note, "2025Q2.xlsx:B!A40": "For the six months",
                            "2025Q2.xlsx:B!A90": note})
        self.assertEqual(self.report()["checks"][0]["reason"], "missing_oxide_note")
        self.labels["2025Q2.xlsx:B!A20"] = note
        report = self.report()
        self.assertEqual(report["checks"][0]["result"], "fits")
        self.assertEqual(report["inputs"][report["checks"][0]["anchor"]]["support_note"]["at"],
                         "2025Q2.xlsx:B!A90")
        for cell, _ in self.cells.values():
            if cell["line"] == line:
                cell["line"] = "site:average grade (grams per tonne):open pit mined"
        self.assertEqual(self.report()["checks"][0]["reason"], "missing_oxide_ore_mined")

    def test_royalty_requires_sales_even_when_production_matches(self):
        for block, (rate, ounces) in enumerate((("100", "100"), ("200", "300"), ("175", "400"))):
            heading = "costs per ounce ($/oz)" if block else "costs per ounce"
            total = self.add(block, f"site:{heading}:royalties", "usd_per_oz", rate)
            self.add(block, "site::production (thousands of ounces)", "koz", ounces)
        self.assertEqual(self.report()["checks"][0]["reason"], "missing")
        for block, ounces in enumerate(("100", "300", "400")):
            sales = self.add(block, "site::sales (thousands of ounces)", "koz", ounces)
        self.assertEqual(self.report()["checks"][0]["result"], "fits")
        self.shown[sales] = "shown", "402"
        self.assertEqual(self.report()["checks"][0]["result"], "infeasible_sales")
        self.cells[sales][0]["unit"] = "kt"
        self.assertEqual(self.report()["checks"][0]["reason"], "wrong_weight_unit")
        self.shown.pop(total)
        self.claims[total]["value"] = {"kind": "nil", "token": "—"}
        self.assertEqual(self.report()["checks"][0]["reason"], "nil")

    def test_copper_sales_use_tonnes_for_both_rate_periods(self):
        for block, (amount, cost) in enumerate((("10", "1.00"), ("30", "3.00"), ("40", "2.50"))):
            self.add(block, "site:costs per pound:depreciation", "usd_per_lb", cost)
            self.add(block, "site::sales (thousands of tonnes)", "kt", amount)
        self.labels = dict.fromkeys(self.labels, "Mine Statistics (Copper)")
        self.assertEqual(self.report()["checks"][0]["result"], "fits")

    def test_recovery_uses_implied_feed_and_the_matching_circuit(self):
        for block, pct in enumerate(("40%", "80%", "53%")):
            rate = self.add(block, "site:recovery rate (percent):roasters", "mass_fraction", pct)
            self.add(block, "site::production (thousands of ounces)", "koz", "800")
        self.assertEqual(self.report()["checks"][0]["reason"], "missing")
        for block, ounces in enumerate(("400", "400", "800")):
            production = self.add(block, "site:production (thousands of ounces):roasters", "koz", ounces)
        # Equal production, feeds of 1000 and 500. The overall recovery is 8/15.
        self.assertEqual(self.report()["checks"][0]["result"], "fits")
        self.shown[rate] = "shown", "60%"
        self.assertEqual(self.report()["checks"][0]["result"], "infeasible_rate")
        self.shown[production] = "shown", "900"
        self.assertEqual(self.report()["checks"][0]["result"], "infeasible_production")
        self.shown[rate] = "shown", "0%"
        self.assertEqual(self.report()["checks"][0]["reason"], "recovery_domain")

    def test_incomplete_or_conflicting_inputs_never_get_credit(self):
        ratio = self.add(0, STRIP, "ratio", "2.00")
        self.add(0, ORE, "kt", "100")
        usage = self.add(0, WASTE, "kt", "200", status="withheld")
        cell, _ = self.cells[usage]
        self.assertEqual(self.report()["checks"][0]["reason"], "withheld")
        self.cells[usage] = cell, None
        cell["ownership_basis"] = {"kind": "unprinted"}
        self.assertEqual(self.report()["checks"][0]["reason"], "unprinted_basis")
        cell["ownership_basis"] = {"kind": "attributable", "share": "1/2"}
        self.assertEqual(self.report()["checks"][0]["reason"], "changed_basis")
        cell["ownership_basis"] = self.cells[ratio][0]["ownership_basis"]
        self.shown[usage] = "refused", "REFUSED:unknown_format_id"
        self.assertEqual(self.report()["checks"][0]["reason"], "refused")
        self.shown[usage] = "shown", "200"
        self.add(0, WASTE, "kt", "200")
        self.assertEqual(self.report()["checks"][0]["reason"], "duplicate")
        self.add(0, ORE, "kt", "100", col="C")
        self.assertEqual(self.report()["checks"][0]["reason"], "ambiguous_site_column")
        self.assertEqual(self.report(ratio)["cells_by_result"]["unavailable"], [ratio])


class MineStatsDetailTest(unittest.TestCase):
    def test_registered_corrections_preserve_the_printed_unit_and_share(self):
        profile = {
            "printed_share_correction": [{"subject": "Porgera", "printed": "47.5",
                                          "num": 49, "den": 200, "evidence": "W1-DR-01"}],
            "mine_stats_label_alias": [{"label": "Sales (millions of pounds)", "first": "2024Q1",
                                        "last": "2024Q4", "reads_as": "Sales (Thousands of tonnes)",
                                        "evidence": "W1-DR-02"}],
        }
        row = {"view": "summary", "site_raw": "Porgera (47.5%)4", "field": "au_prod_attr_koz",
               "fy": 2024, "fq": 2, "metric": "Gold produced (000s ozs attributable share)"}
        key = row_metadata(row, profile, "Porgera")
        self.assertEqual(key["printed_basis"], {"kind": "attributable", "source": "printed", "share": "19/40"})
        self.assertEqual(key["ownership_basis"], {"kind": "attributable", "source": "registry", "share": "49/200"})
        self.assertEqual(key["basis_evidence"], "W1-DR-01")
        full = row_metadata(dict(row, field="au_prod_100_koz"), profile, "Porgera")
        self.assertEqual(full["ownership_basis"], {"kind": "consolidated100"})
        self.assertIsNone(full["basis_evidence"])
        row.update(view="minestats", site_raw="Lumwana", field=None, section=None, metric="Sales (millions of pounds)")
        copper = row_metadata(row, profile, "Lumwana")
        self.assertEqual(copper["label_as_printed"], row["metric"])
        self.assertEqual((copper["unit"], copper["unit_evidence"]), ("kt", "W1-DR-02"))
        later = row_metadata(dict(row, fy=2025), profile, "Lumwana")
        self.assertEqual((later["unit"], later["unit_evidence"]), ("Mlb", None))

    def test_refused_synthetic_or_authorizing_receipts_cannot_qualify(self):
        flags = dict.fromkeys(("reserve_disclosure_claim", "execution_authorized",
                               "geotechnical_signoff", "regulatory_compliance_claim"), False)
        payload = {"issuer": "barrick", "lane": "public"}
        receipt = {"schema_version": "fmine.env.v1", "verb": "assure public", "status": "ok",
                   "refusal": None, "exit_code": 0, "flags": flags, "payload": payload}
        self.assertIs(assurance_payload(receipt), payload)
        for change in ({"status": "refused"}, {"refusal": {}}, {"verb": "doctor"}, {"exit_code": False},
                       {"flags": dict(flags, execution_authorized=0)}, {"flags": dict(flags, geotechnical_signoff=True)},
                       {"flags": {}}, {"flags": dict(flags, unexpected=False)}, {"flags": None},
                       {"payload": dict(payload, lane="synthetic")}):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "successful Barrick"):
                assurance_payload(dict(receipt, **change))

    def test_same_tab_can_report_different_metals_across_releases(self):
        self.assertEqual(detail_metal("Mine Statistics (Gold)", "Minestats3"), "au")
        self.assertEqual(detail_metal("Mine Statistics (Copper)", "Minestats3"), "cu")
        self.assertEqual(detail_metal("Mine Statistics (Copper)", "Minestats4"), "cu")
        for title in (None, "Mine Statistics", "Mine Statistics (Other)"):
            with self.assertRaisesRegex(SystemExit, "Minestats3!A1"):
                detail_metal(title, "Minestats3")


class MineStatsClaimDisplayTest(unittest.TestCase):
    def setUp(self):
        file = "Barrick_Q3_2026_Mine_Stats.xlsx"
        self.digest = "a" * 64
        self.sources = {file: (self.digest, "2026Q3")}
        self.rows = []
        self.claims = []
        self.displayed = {}
        self.stored = {}
        for cell, stored, independent, shown, refusal in (
            ("B6", "203", ("shown", "203"), "203", None),
            ("B7", "131", ("shown", "131"), "131", None),
            ("B8", "0.915", ("shown", "91.50%"), "91.50%", None),
            ("B9", "1.25", ("refused", "REFUSED:general_non_integer"), None, "general_non_integer"),
            ("B10", "0", ("token", "—"), "—", None),
        ):
            metric = "Recovery rate (percent)" if cell == "B8" else "Production (Thousands of ounces)"
            row = {"file": "Q3_2026", "fy": 2026, "fq": 3, "sheet": "QTD", "cell": cell,
                   "site_raw": "Example Mine (61.5%)", "view": "minestats", "field": None,
                   "metric": metric, "section": None, "fmt": "0.00%" if cell == "B8" else "0",
                   "site": "Example Mine", "period": "2026Q3", "value": float(stored)}
            basis = {"kind": "attributable", "source": "printed", "share": "123/200"}
            at = locator(row)
            self.rows.append(row)
            self.displayed[at] = independent
            self.stored[at] = stored
            self.claims.append({
                "at": at, "issuer": "barrick", "claim_id": cell, "sha256": self.digest, "subject": row["site"],
                "period": row["period"], "vintage": "2026Q3", "ownership_basis": basis,
                "printed_basis": basis.copy(), "basis_evidence": None, "unit_evidence": None,
                "scope": {"kind": "site"}, "unit": "mass_fraction" if cell == "B8" else "koz",
                "line": "site::" + metric.lower(), "occurrence": 0, "label_as_printed": metric,
                "evidence": "issuer_assertion", "knowledge": "known", "status_evidence": None,
                "value": {"kind": "number", "stored": stored, "displayed": shown,
                          "display_refusal": refusal, "under_status": None},
            })

    def independent(self, statuses=()):
        profile = {"share": [], "subject_status": statuses, "subject": [
            {"name": "Example Mine"}, {"name": "Rest of World", "kind": "region"}]}
        return independent_cells(self.rows, profile, self.sources, self.stored)

    def check(self, statuses=()):
        cells, population = self.independent(statuses)
        site_quarters(population, self.displayed, None, True)
        payload = {"public_claims": {"cells": self.claims}, "instances": [], "sources": []}
        return check_claims(self.rows, payload, cells, self.stored, self.displayed, {})

    def test_same_numbers_cannot_change_units_shares_labels_or_evidence(self):
        self.claims[0]["ownership_basis"] = {"kind": "consolidated100"}
        self.claims[1]["printed_basis"]["share"] = "1/2"
        self.claims[2]["unit"] = "percent"
        self.claims[3]["line"] = "site::sales (thousands of ounces)"
        self.claims[4]["evidence"] = "measured"
        log = io.StringIO()
        with redirect_stdout(log), self.assertRaisesRegex(ValueError, "5 Claim differences"):
            self.check()
        errors = reported_differences(log)
        self.assertEqual([e["at"] for e in errors], [locator(r) for r in self.rows])
        self.assertEqual(errors[0]["expected"]["ownership_basis"]["share"], "123/200")
        self.assertEqual(errors[2]["expected"]["unit"], "mass_fraction")

    def test_coordinated_aisc_hash_change_still_conflicts_with_registered_source(self):
        cells, _ = self.independent()
        file = "Barrick_Q3_2026_AISC.xlsx"
        at = file + ":Q3 2026!C20"
        ref = {"at": at, "sha256": self.digest, "claim_id": "rate"}
        claim = dict(ref, issuer="barrick", vintage="2026Q3", subject="Example Mine", period="2026Q3",
                     value={"kind": "number", "stored": "1478", "displayed": "1478",
                            "display_refusal": None, "under_status": None})
        self.stored[at] = "1478"
        self.displayed[at] = ("shown", "1478")
        payload = {"public_claims": {"cells": self.claims + [claim]}, "sources": [{"file": file, "sha256": self.digest}],
                   "instances": [{"cited": {"operands": [dict(ref, role="rate", v=1478)]}}]}
        with redirect_stdout(io.StringIO()):
            check_claims(self.rows, payload, cells, self.stored, self.displayed, {file: (self.digest, "2026Q3")})
            for source in (("b" * 64, "2026Q3"), (self.digest, "2026Q2")):
                payload["sources"][0]["sha256"] = source[0]
                with self.assertRaisesRegex(ValueError, "AISC.*C20"):
                    check_claims(self.rows, payload, cells, self.stored, self.displayed, {file: source})

    def test_numeric_label_is_cited_even_without_a_claim_id(self):
        cells, _ = self.independent()
        file = next(iter(self.sources))
        at = file + ":Minestats3!B3"
        self.stored[at] = "2026"
        self.displayed[at] = ("shown", "2026")
        label = {"role": "label_check", "at": at, "v": 2026, "sha256": self.digest}
        payload = {"public_claims": {"cells": self.claims}, "sources": [{"file": file, "sha256": self.digest}],
                   "instances": [{"cited": {"operands": [label]}}]}
        args = (self.rows, payload, cells, self.stored, self.displayed, {})
        with redirect_stdout(io.StringIO()):
            check_claims(*args)
            label["v"] = 2025
            with self.assertRaisesRegex(ValueError, "operand amount.*B3"):
                check_claims(*args)
            label["v"] = 2026
            label["sha256"] = "b" * 64
            with self.assertRaisesRegex(ValueError, "operand source.*B3"):
                check_claims(*args)
            label.update(at=file + ":QTD!A5", sha256=self.digest, token="Example Mine (61.5%)")
            del label["v"]
            labels = {label["at"]: label["token"]}
            check_claims(*args, labels=labels)
            label["token"] = "Example Mine (100%)"
            with self.assertRaisesRegex(ValueError, "operand label.*A5"):
                check_claims(*args, labels=labels)

    def test_aisc_amount_and_operand_must_each_match_the_workbook(self):
        cells, _ = self.independent()
        file = "Barrick_Q3_2026_AISC.xlsx"
        at = file + ":Q3 2026!C8"
        ref = {"at": at, "sha256": self.digest, "claim_id": "cost"}
        claim = dict(ref, issuer="barrick", vintage="2026Q3", subject="Example Mine", period="2026Q3",
                     value={"kind": "number", "stored": "0", "displayed": "-",
                            "display_refusal": None, "under_status": None})
        self.stored[at] = "0"
        self.displayed[at] = ("token", "-")
        operand = dict(ref, role="line", v=0)
        payload = {"public_claims": {"cells": self.claims + [claim]}, "sources": [{"file": file, "sha256": self.digest}],
                   "instances": [{"cited": {"operands": [operand]}}]}
        args = (self.rows, payload, cells, self.stored, self.displayed, {file: (self.digest, "2026Q3")})
        with redirect_stdout(io.StringIO()):
            check_claims(*args)
            statuses = [{"subject": "Example Mine", "first": "2026Q3", "status": "withheld"}]
            with self.assertRaisesRegex(ValueError, "incorrect AISC Claim value"):
                check_claims(*args, statuses)
            numeric = claim["value"]
            claim["value"] = {"kind": "nil", "reason": "withheld", "token": "0"}
            check_claims(*args, statuses)
            claim["value"] = numeric
            for bad in (False, "0", 1):
                operand["v"] = bad
                with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, "operand.*C8"):
                    check_claims(*args)
        claim["value"].update(displayed="1", stored="1")
        log = io.StringIO()
        with redirect_stdout(log), self.assertRaisesRegex(ValueError, "AISC.*C8"):
            check_claims(*args)
        self.assertEqual([d["expected"] for d in reported_differences(log)], [
            {"kind": "number", "stored": "0", "displayed": "-", "display_refusal": None, "under_status": None},
            {"v": 0},
        ])

    def test_independent_population_rejects_reused_or_misdated_cells(self):
        self.rows.append(dict(self.rows[0], field="second_metric"))
        with self.assertRaisesRegex(ValueError, "duplicate independent locator .*QTD!B6"):
            self.independent()
        self.rows.pop()
        self.rows[0]["fq"] = 2
        with self.assertRaisesRegex(ValueError, "independent release .*QTD!B6"):
            self.independent()

    def test_named_exclusions_do_not_depend_on_claims(self):
        self.claims.clear()
        self.rows[0]["period"] = self.rows[1]["period"] = "2025Q3"
        for row, token in zip(self.rows[1:4], (None, "—", "n/a")):
            row["value"] = token
            del self.stored[locator(row)]
        self.rows[-1].update(site="Sold Mine", view="minestats")
        _, population = self.independent([
            {"subject": "Example Mine", "status": "withheld", "first": "2025Q1", "last": "2025Q3"},
            {"subject": "Sold Mine", "status": "disposed", "closed": "2026-06-30"},
        ])
        self.assertEqual([population[locator(row)] for row in self.rows], [
            ["not_published", "Example Mine", "2025Q3", 203],
            ["not_published", "Example Mine", "2025Q3", None],
            ["placeholder", "Example Mine", "2026Q3", "—"],
            ["placeholder", "Example Mine", "2026Q3", "n/a"],
            ["post_disposal_zero", "Sold Mine", "2026Q3", 0],
        ])

    def test_stored_decimal_uses_exact_workbook_text_even_for_same_float(self):
        at = locator(self.rows[0])
        self.stored[at] = "203.000000000000001"
        with redirect_stdout(io.StringIO()), self.assertRaisesRegex(ValueError, "incorrect Claim value"):
            self.check()
        self.claims[0]["value"]["stored"] = self.stored[at]
        with redirect_stdout(io.StringIO()):
            self.check()

    def test_receipt_cannot_choose_the_cut_or_relabel_a_workbook(self):
        source = {"file": next(iter(self.sources)), "kind": "mine_stats", "quarter": "2026Q3",
                  "sha256": self.digest, "bytes": 123}
        profile = {"source": [source]}
        size = {"v": 123, "rule": "registry.bytes", "rules_version": "m0-ledger/1",
                "of": f"file:{source['file']}@{self.digest}"}
        item = dict(source, bytes=size)
        payload = {"sources": [item], "through": "2026Q3"}
        self.assertEqual(check_sources(payload, profile, "2026Q3"), {})
        with self.assertRaisesRegex(ValueError, "cutoff"):
            check_sources(payload, profile, "2026Q2")
        for invalid in (None, [None], [], [item, item], [dict(item, kind="aisc_reconciliation")],
                        [dict(item, sha256="b" * 64)], [dict(item, bytes=dict(size, v=124))],
                        [dict(item, bytes=dict(size, of="sources"))], [dict(item, bytes={"v": 123})],
                        [dict(item, bytes=dict(size, rule="io.census.bytes"))],
                        [dict(item, bytes=dict(size, rules_version="m0-ledger/2"))]):
            with self.assertRaisesRegex(ValueError, "receipt sources"):
                check_sources(dict(payload, sources=invalid), profile, "2026Q3")
        with self.assertRaisesRegex(ValueError, "uncited byte counts"):
            check_sources(dict(payload, sources=[source]), profile, "2026Q3")

    def test_workbook_censuses_precede_aggregate_equality(self):
        def count(value, rule, selector="sources"):
            return dict(v=value, rule=rule, rules_version="m0-ledger/1", of=selector)

        fields = ("visible_sheets", "hidden_sheets", "numeric_cells", "placeholder_cells",
                  "formula_error_cells", "text_cells")
        totals = {"workbooks": count(2, "registry.workbook_count")}
        sources, expected = [], {}
        for file, numeric in (("first.xlsx", 2), ("second.xlsx", 3)):
            selector = f"file:{file}@{self.digest}"
            source = dict(file=file, sha256=self.digest, bytes=count(123, "registry.bytes", selector),
                          numeric_digest="b" * 64)
            for field, value in zip(fields, (1, 0, numeric, 0, 0, 1), strict=True):
                source[field] = count(value, "io.census." + field, selector)
                if field != "hidden_sheets":
                    totals.setdefault(field, count(0, "io.census." + field))["v"] += value
            sources.append(source)
            expected[file] = dict(visible=1, hidden=0, numeric=numeric, placeholder=0, error=0, text=1,
                                  digest="b" * 64), 123
        payload = dict(sources=sources, extraction=totals)
        first, second = sources
        with redirect_stdout(io.StringIO()) as log:
            check_census(payload, expected)
            self.assertIn("verified_workbooks=2 numeric_cells=5", log.getvalue())
            with self.assertRaisesRegex(ValueError, "extraction totals"):
                check_census(dict(payload, extraction=dict(totals, numeric_cells=count(5, "other"))), expected)
        for change in (dict(numeric_digest="c" * 64), dict(hidden_sheets=dict(first["hidden_sheets"], v=False)),
                       dict(visible_sheets=second["visible_sheets"])):
            with self.assertRaisesRegex(ValueError, "first.xlsx"):
                check_census(dict(payload, sources=[dict(first, **change), second]), expected)
        first["numeric_cells"]["v"], second["numeric_cells"]["v"] = 3, 2
        with self.assertRaisesRegex(ValueError, "first.xlsx"):
            check_census(payload, expected)

    def test_extra_release_missing_refusal_and_stored_changes_all_reported(self):
        extra = "Barrick_Q4_2026_Mine_Stats.xlsx:QTD!B6"
        self.claims.append(dict(self.claims[0], at=extra, claim_id="extra", vintage="2026Q4"))
        self.claims[0]["value"]["stored"] = "203.000000000000001"
        self.claims[1]["value"]["stored"] = True
        self.claims.pop(3)
        log = io.StringIO()
        with redirect_stdout(log), self.assertRaisesRegex(ValueError, "4 Claim differences"):
            self.check()
        diffs = {item["at"]: item for item in reported_differences(log)}
        self.assertEqual(diffs[extra]["reason"], "extra Claim")
        self.assertEqual(diffs[locator(self.rows[0])]["expected"]["stored"], "203")
        self.assertIs(diffs[locator(self.rows[1])]["actual"]["stored"], True)
        missing = diffs[locator(self.rows[3])]
        self.assertIsNone(missing["actual"])
        self.assertEqual(missing["expected"]["display_refusal"], "general_non_integer")

    def test_display_error_does_not_hide_a_later_bad_value_or_missing_cell(self):
        self.claims[0]["value"]["displayed"] = "204"
        self.claims[1]["value"]["stored"] = "131.000000000000001"
        self.claims.pop(2)
        log = io.StringIO()
        with redirect_stdout(log), self.assertRaisesRegex(ValueError, "2 Claim differences, 1 additional display"):
            self.check()
        diffs = reported_differences(log)
        self.assertEqual([d["at"] for d in diffs], [locator(row) for row in self.rows[:3]])
        self.assertEqual(diffs[2]["expected"]["displayed"], "91.50%")

    def test_site_quarter_scope_changes_cannot_hide_behind_matching_displays(self):
        self.rows[0]["site"] = self.claims[0]["subject"] = "Rest of World"
        with self.assertRaisesRegex(ValueError, "scope.*QTD!B6"):
            self.check()
        self.claims[0]["scope"] = {"kind": "region", "map_version": "fixture"}
        with self.assertRaisesRegex(ValueError, "scope.*QTD!B6"):
            self.check()
        self.claims[0]["scope"]["map_version"] = "unregistered:2026Q3"
        for scope in ({"kind": "company"}, "site", None):
            self.claims[1]["scope"] = scope
            with self.assertRaisesRegex(ValueError, "scope.*QTD!B7"):
                self.check()
        del self.claims[1]["scope"]
        with self.assertRaisesRegex(ValueError, "scope.*QTD!B7"):
            self.check()
        self.claims[1]["scope"] = {"kind": "site"}
        self.rows[1]["period"] = self.claims[1]["period"] = "2026H1"
        log = io.StringIO()
        with redirect_stdout(log):
            self.check()
        self.assertIn('mine_stats_site_quarters={"display_refused": 1, "numeric": 3}', log.getvalue())

    def test_withheld_number_and_disposed_zero_remain_outside_site_count(self):
        self.rows[0]["period"] = self.claims[0]["period"] = "2025Q3"
        self.claims[0]["value"]["under_status"] = "withheld"
        self.claims[0]["status_evidence"] = "withholding"
        self.rows[-1]["site"] = self.claims[-1]["subject"] = "Sold Mine"
        self.rows[-1]["view"] = "minestats"
        self.claims[-1]["value"] = {"kind": "nil", "reason": "disposed", "token": "0"}
        self.claims[-1].update(evidence="assumed", knowledge="unknown", status_evidence="sale")
        log = io.StringIO()
        with redirect_stdout(log):
            self.check([{"subject": "Example Mine", "status": "withheld",
                         "first": "2025Q1", "last": "2025Q3", "evidence": "withholding"},
                        {"subject": "Sold Mine", "status": "disposed", "closed": "2025-12-01", "evidence": "sale"}])
        self.assertIn('mine_stats_site_quarters={"display_refused": 1, "numeric": 3}', log.getvalue())

    def test_each_vintage_reference_must_name_its_own_claim(self):
        sources = {"first.xlsx": ("a" * 64, "2025Q3"), "later.xlsx": ("b" * 64, "2026Q3")}
        refs = [{"at": file + ":QTD!B6", "claim_id": name, "sha256": digest, "release": release}
                for name, (file, (digest, release)) in zip(("original", "comparison"), sources.items())]
        key = {"subject": "Example Mine", "period": "2025Q3"}
        claims = {ref["at"]: dict(ref, **key, line="production") for ref in refs}
        ledger = {"entries": [{
            **key, "metric": "production",
            "first": refs[:1], "current": refs[1:], "state": "i", "exclusion": None,
            "comparison": {"state": "unchanged", "reason": None, "token_glyph_changed": False},
        }]}
        self.assertEqual(len(receipt_pairs(ledger, sources, claims)), 1)
        changed = dict(ledger["entries"][0]["comparison"], token_glyph_changed=0)
        with self.assertRaisesRegex(TypeError, "token change flag"):
            receipt_pairs({"entries": [dict(ledger["entries"][0], comparison=changed)]}, sources, claims)
        for field in ("subject", "period", "metric"):
            changed = dict(ledger["entries"][0], **{field: "different"})
            with self.assertRaisesRegex(ValueError, "incorrect vintage"):
                receipt_pairs({"entries": [changed]}, sources, claims)
        for ref, other in (refs, refs[::-1]):
            for key in ("claim_id", "at"):
                original = ref[key]
                ref[key] = other[key] if key == "claim_id" else ref[key] + "0"
                with self.assertRaisesRegex(ValueError, "invalid citation"):
                    receipt_pairs(ledger, sources, claims)
                ref[key] = original

    def test_exact_display_admits_numbers_tokens_and_refusals(self):
        log = io.StringIO()
        with redirect_stdout(log):
            self.check()
        self.assertIn('mine_stats_display={"checked": 5, "mismatched": 0, "refused": 1, '
                      '"shown": 3, "token": 1}', log.getvalue())

    def test_display_changes_report_every_cited_cell(self):
        first, second, percent, refused, token = (claim["value"] for claim in self.claims)
        first["displayed"], second["displayed"] = second["displayed"], first["displayed"]
        percent["displayed"] = "91.5%"
        refused["display_refusal"] = "unsupported_format"
        del token["display_refusal"]
        log = io.StringIO()
        with redirect_stdout(log), self.assertRaises(SystemExit) as result:
            self.check()
        self.assertEqual(result.exception.code, 1)
        mismatches = reported_differences(log)
        self.assertEqual([item["at"] for item in mismatches], [locator(row) for row in self.rows])
        self.assertTrue(all(item["sha256"] == self.digest for item in mismatches))
        self.assertEqual(mismatches[0]["expected"]["displayed"], "203")
        self.assertEqual(mismatches[0]["actual"]["displayed"], "131")

    def test_displayed_value_cannot_compensate_for_an_incorrect_stored_value(self):
        self.claims[0]["value"]["stored"] = "131"
        with self.assertRaisesRegex(ValueError, r"incorrect Claim value for .*QTD!B6"):
            self.check()
