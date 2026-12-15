"""JV-sensitive. Run with the public assurance JSON and the original FY2023 Mine Stats workbook."""

import sys
import tomllib
import unittest
from fractions import Fraction as F
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import jv_review as j

# FACT. Directly read annual YTD!B:D (Barrick), 10-K t80/81/74 and t25 (Newmont),
# 20-F t27 and t67/74/84 (AngloGold). Each year uses its own December filing.
# Values in koz. None means the selected table does not identify that sales line.
EXPECTED = {
    j.NGM: [(3032, 1865, 1860, 1170, 1167), (2684, 1650, 1646, 1039, 1036), (2587, 1591, 1602, 999, 1006)],
    j.PV: [(559, 335, 335, 224, None), (586, 352, 351, 235, None), (632, 379, 383, 253, None)],
    j.KIBALI: [(763, 343, 343, 343, 343), (686, 309, 309, 309, 309), (674, 303, 298, 303, 298)],
}


class IntervalChecks(unittest.TestCase):
    def test_closed_tie_zero_and_nonphysical_share(self):
        x = {"raw": "0", "percent": "100"}
        y = {"raw": "1", "percent": "100"}
        result = j.compare({"a": x, "b": y})
        self.assertEqual(result["common"], (F(1, 2), F(1, 2)))
        self.assertEqual(result["bounds"]["a"][0], 0)
        with self.assertRaisesRegex(ValueError, "104"):
            j.compare({"a": x, "b": {**y, "percent": "0"}})
        with self.assertRaisesRegex(ValueError, "201"):
            j.compare({"a": x})

    def test_three_way_single_point_and_one_step_disagreement(self):
        sources = {"project": {"raw": "100", "percent": "100"},
                   "barrick": {"raw": "62", "percent": "61.5"},
                   "partner": {"raw": "38", "percent": "38.5"}}
        self.assertEqual(j.compare(sources)["common"], (100, 100))
        sources["partner"]["raw"] = "37"
        conflict = j.compare(sources)
        self.assertEqual(conflict["status"], "separated")
        self.assertEqual(conflict["disjoint_pairs"], [("barrick", "partner"), ("partner", "project")])
        self.assertEqual(conflict["separation"], 100 - F(7500, 77))


class AnnualReview(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if __name__ != "__main__":
            raise unittest.SkipTest("Run directly with the private paths to the report and workbook")
        cls.raw = report.read_bytes()
        cls.data = j.build(cls.raw, "2026-03-26", workbook)
        cls.index = {(r["asset"], r["year"], r["metric"]): r for r in cls.data["rows"]}

    def test_all_original_amounts_and_absences(self):
        self.assertEqual(len(self.index), 18)
        for asset, periods in EXPECTED.items():
            for year, amounts in enumerate(periods, 2023):
                prod = self.index[asset, year, "production"]["sources"]
                sold = self.index[asset, year, "sales"]["sources"]
                entries = prod["project"], prod["barrick"], sold["barrick"], prod["partner"], sold.get("partner")
                self.assertEqual(tuple(int(e["raw"].replace(",", "")) if e else None for e in entries), amounts)
                for src in filter(None, entries):
                    self.assertIn(str(year), src["file"])
                    self.assertRegex(src["sha256"], "^[a-f0-9]{64}$")
                    self.assertRegex(src["at"], r"^(?:YTD![BCD]\d+|t\d+ r\d+ c\d+)$")
                self.assertNotIn("project", sold)
                if asset == j.PV:
                    missing = self.index[asset, year, "sales"]
                    self.assertEqual(missing["status"], "unavailable")
                    self.assertIn("explicitly excludes", missing["reason"])
                    self.assertEqual(missing["context"]["sha256"], prod["partner"]["sha256"])
                    self.assertEqual(missing["context"]["at"], "t13 r14 c1 · note 2 after t14" if year == 2025
                                     else "t13 r10 c1 · note 2 after t13")

    def test_joint_ranges_independently_by_cross_multiplication(self):
        # Use signed integer numerators at a common ownership denominator of 200.
        for (asset, _, _), row in self.index.items():
            if row["status"] == "unavailable":
                continue
            a, b = {j.NGM: (123, 77), j.PV: (120, 80), j.KIBALI: (90, 90)}[asset]
            shares = {"project": 200, "barrick": a, "partner": b}
            readings = row["sources"]
            values = {k: int(v["raw"].replace(",", "")) for k, v in readings.items()}
            disjoint = [(u, v) for u in values for v in values
                        if (2*values[u]-1)*shares[v] > (2*values[v]+1)*shares[u]]
            self.assertEqual(row["status"], "separated" if disjoint else "overlap")
            self.assertEqual({frozenset(p) for p in row.get("disjoint_pairs", [])},
                             {frozenset(p) for p in disjoint})
            lo, hi = row["compatible_prints"]
            for n in (lo-1, lo, hi, hi+1, values["partner"]):
                fits = all(abs(n*shares[k]-values[k]*b)*2 <= b+shares[k] for k in values if k != "partner")
                self.assertEqual(fits, lo <= n <= hi)
            self.assertEqual(j.compare(readings), j.compare(dict(reversed(readings.items()))))
        case = self.index[j.NGM, 2024, "production"]
        self.assertEqual(case["compatible_prints"], (1033, 1033))
        self.assertEqual(case["separation"], F(10385, 10)*200/77 - F(16505, 10)*200/123)
        self.assertEqual(self.index[j.PV, 2024, "production"]["common"], (F(2345, 4), F(1173, 2)))

    def test_cutoff_and_missing_original_never_use_later_comparatives(self):
        early = j.build(self.raw, "2024-02-13", workbook)
        self.assertTrue(all(not r["sources"] and "108" in r["reason"] for r in early["rows"]))
        self.assertNotIn("Long Canyon", j.render(early))
        self.assertNotIn("45%", j.render(early))
        prior = j.build(self.raw, "2026-03-25")
        for r in prior["rows"]:
            if r["year"] == 2023:
                self.assertNotIn("barrick", r["sources"])
                self.assertEqual(r["status"], "unavailable")
            if (r["year"], r["asset"]) == (2025, j.KIBALI):
                self.assertNotIn("partner", r["sources"])
                self.assertIn("108", r["reason"])
        self.assertNotIn("au-20251231.htm", j.render(prior))
        self.assertEqual(self.index[j.KIBALI, 2025, "sales"]["status"], "overlap")

    def test_mismatched_public_claims_refuse(self):
        pin = tomllib.loads((j.ROOT/"registries/sources/barrick.toml").read_text())
        book = j.original(pin["source"], "Barrick_Q4_2025_Mine_Stats.xlsx", 2025)
        raw = j.registered(j.ROOT/pin["corpus_dir"]/book["file"], book)
        cells = j.claims(self.raw)
        target = book["file"] + ":YTD!C9"
        for change in ({"value": {**cells[target]["value"], "displayed": "1592"}}, {"vintage": "2026Q2"},
                       {"ownership_basis": cells[book["file"] + ":YTD!C10"]["ownership_basis"]},
                       {"subject": "Pueblo Viejo"}, {"unit": "kt"}, {"sha256": "0"*64}):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "202 .*YTD!C9"):
                j.barrick(book, raw, 2025, {**cells, target: {**cells[target], **change}})

    def test_scope_evidence_stops_at_the_disclosed_exclusion(self):
        for (asset, year, metric), row in self.index.items():
            if asset != j.NGM or year == 2023:
                self.assertNotIn("exclusion", row)
                self.assertNotIn("extra_scope_if_only_cause", row)
                continue
            expected = {2024: (72, 62), 2025: (66, 60)}[year]
            self.assertEqual(row["exclusion"]["page"], expected[metric == "sales"])
            self.assertEqual(row["exclusion"]["file"], f"Barrick_Q4_{year}_MD-A.pdf")
            lo, hi = row["extra_scope_if_only_cause"]
            self.assertEqual(lo, row["separation"])
            self.assertGreater(hi, lo)
        case = self.index[j.NGM, 2024, "production"]
        self.assertEqual(case["extra_scope_if_only_cause"][1], 2700 - F(5367, 2))

    def test_originals_and_reader_disagreement(self):
        path = j.ROOT/"corpus_of_input_docs/downloaded/partners/nem-20251231.htm"
        with self.assertRaisesRegex(ValueError, "505 .*nem-20251231"):
            j.registered(path, {"file": path.name, "bytes": path.stat().st_size, "sha256": "0"*64})
        with self.assertRaisesRegex(ValueError, "506 .*nem-20251231"):
            j.registered(path/"absent", {"file": path.name})
        # XML normalizes a numeric control reference differently from HTML.
        with self.assertRaisesRegex(ValueError, "202 .*readings disagree"):
            j.filing(b"<html><body><table><tr><td>&#128;</td></tr></table></body></html>", [1])

    def test_review_is_repeatable_and_shows_the_unresolved_scope(self):
        page = j.render(self.data)
        self.assertEqual(page, j.render(j.build(self.raw, "2026-03-26", workbook)))
        self.assertIn("Long Canyon omitted", page)
        self.assertIn("property list includes Long Canyon", page)
        self.assertIn("13.662 koz", page)
        self.assertIn("1,033 koz", page)
        self.assertEqual(page.count("Inferred release "), 27)
        self.assertEqual(page.count("Filed "), 15)
        self.assertIn("Human transcription", page)
        self.assertNotIn("<script", page)
        self.assertEqual(page.count("<article "), 18)
        self.assertIn("13.662–16.5 koz", page)
        self.assertEqual(page.count("SHA-256 "), 50)


class QuarterlyReview(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if __name__ != "__main__" or not quarters:
            raise unittest.SkipTest("Use --quarters with the assurance run through 2026Q3")
        cls.raw = report.read_bytes()
        cls.data = j.build(cls.raw, "2026-12-15", quarters=True)
        cls.index = {(r["quarter"], r["asset"], r["metric"]): r for r in cls.data["rows"]}

    def test_printed_quarter_columns_are_not_ytd_or_comparatives(self):
        # FACT. QTD!B:D, 10-Q three-month production and gold AISC ounce denominator.
        # Each tuple gives NGM full/share/sold, PV full/share/sold, then partner
        # NGM produced/sold and PV produced. There is no standalone Q4 10-Q.
        expected = {
            "2025Q1": (556, 342, 345, 123, 74, 76, 216, 216, 49),
            "2025Q2": (620, 381, 376, 158, 95, 93, 239, 237, 63),
            "2025Q3": (654, 402, 406, 179, 107, 108, 251, 254, 72),
            "2025Q4": (757, 466, 475, 172, 103, 106, None, None, None),
            "2026Q1": (612, 376, 380, 135, 81, 82, 236, 239, 54),
            "2026Q2": (623, 382, 386, 186, 112, 108, 240, 242, 74),
            "2026Q3": (648, 400, 392, 161, 97, 96, 251, 247, 65),
        }
        self.assertEqual(len(self.index), 42)
        for period, amounts in expected.items():
            a, b, c, d = [self.index[period, asset, metric]["sources"]
                          for asset in (j.NGM, j.PV) for metric in ("production", "sales")]
            self.assertNotIn("partner", d)
            cells = (a["project"], a["barrick"], b["barrick"], c["project"], c["barrick"], d["barrick"])
            self.assertTrue(all(v["at"].startswith("QTD!") for v in cells))
            entries = (*cells, a.get("partner"), b.get("partner"), c.get("partner"))
            self.assertEqual(tuple(int(v["raw"]) if v else None for v in entries), amounts)
        self.assertEqual([self.index[q, j.NGM, "production"]["status"] for q in expected],
                         ["separated", "overlap", "separated", "unavailable", "overlap", "separated", "unavailable"])
        self.assertTrue(all(r["status"] == "unavailable" for (p, asset, _), r in self.index.items()
                            if p == "2025Q4" and asset in (j.NGM, j.PV)))

    def test_kibali_original_quarters_including_december(self):
        # FACT. QTD!B:D and the first quarter column in each original 6-K, including Q4.
        expected = {"2025Q1": (141, 63, 67), "2025Q2": (166, 75, 69), "2025Q3": (191, 86, 84),
                    "2025Q4": (176, 79, 78), "2026Q1": (129, 58, 69), "2026Q2": (168, 76, 71),
                    "2026Q3": (203, 91, 93)}
        for period, (full, share, sold) in expected.items():
            prod = 4 if period in ("2025Q2", "2025Q3") else 5
            for metric, value, table in (("production", share, prod), ("sales", sold, prod+3)):
                row = self.index[period, j.KIBALI, metric]
                self.assertEqual(row["status"], "overlap")
                src = row["sources"]
                if metric == "production":
                    self.assertEqual(src["project"]["raw"], str(full))
                self.assertEqual(src["barrick"]["raw"], str(value))
                self.assertEqual(src["partner"]["raw"], str(value))
                self.assertEqual(src["partner"]["at"], f"t{table} r9 c3")
                self.assertIn("SEC 6-K", src["partner"]["published_basis"])
        for day, status in (("2026-02-19", "unavailable"), ("2026-02-20", "overlap")):
            data = j.build(self.raw, day, quarters=True)
            q4 = [r for r in data["rows"] if r["asset"] == j.KIBALI and r["quarter"] == "2025Q4"]
            self.assertEqual([r["status"] for r in q4], [status, status])

    def test_operating_tables_reject_wrong_month_and_parser_disagreement(self):
        profile = tomllib.loads((j.ROOT/"registries/sources/anglogold_ashanti.toml").read_text())
        pin = j.original(profile["html"], "agaq3sep2026operatingstati.htm", 2026, 3)
        raw = j.registered(j.ROOT/profile["corpus_dir"]/pin["file"], pin)
        with self.assertRaisesRegex(ValueError, "wrong 6-K quarter"):
            j.kibali_quarter(pin, raw, 2026, 2)
        altered = raw.replace(b"Kibali", b"Kibali&#128;")
        self.assertNotEqual(raw, altered)
        with self.assertRaisesRegex(ValueError, "6-K readers disagree"):
            j.kibali_quarter(pin, altered, 2026, 3)

    def test_no_partner_print_can_fix_internal_separation(self):
        row = self.index["2026Q2", j.NGM, "production"]
        self.assertIn(("barrick", "project"), row["disjoint_pairs"])
        self.assertEqual(row["separation"], F(1245, 2) - F(76500, 123))
        self.assertIsNone(row["compatible_prints"])
        self.assertEqual(j.render(self.data).count("Check Barrick rows"), 1)

    def test_cutoff_and_unresolved_perimeter_are_separate(self):
        prior = j.build(self.raw, "2026-10-21", quarters=True)
        for r in prior["rows"]:
            if r["quarter"] == "2026Q3":
                self.assertNotIn("partner", r["sources"])
                self.assertIn("108", r["reason"])
        for metric in ("production", "sales"):
            row = self.index["2026Q3", j.NGM, metric]
            self.assertIn("104", row["reason"])
            self.assertIn("partner", row["sources"])
            self.assertNotIn("bounds", row)
        self.assertEqual(self.index["2026Q3", j.PV, "production"]["status"], "overlap")


if __name__ == "__main__":
    report, workbook = map(Path, sys.argv[1:3])
    quarters = "--quarters" in sys.argv[3:]
    if quarters:
        sys.argv.remove("--quarters")
    unittest.main(argv=[sys.argv[0], *sys.argv[3:]])
