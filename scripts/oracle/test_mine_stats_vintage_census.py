import io
import json
import unittest
from contextlib import redirect_stdout

from mine_stats_extract3 import detail_metal
from mine_stats_vintage_census import check_claims, locator, receipt_pairs


class MineStatsDetailTest(unittest.TestCase):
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
        for cell, stored, independent, shown, refusal in (
            ("B6", "203", ("shown", "203"), "203", None),
            ("B7", "131", ("shown", "131"), "131", None),
            ("B8", "0.915", ("shown", "91.50%"), "91.50%", None),
            ("B9", "1.25", ("refused", "REFUSED:general_non_integer"), None, "general_non_integer"),
            ("B10", "0", ("token", "—"), "—", None),
        ):
            row = {"file": "Q3_2026", "sheet": "QTD", "cell": cell,
                   "site": "Example Mine", "period": "2026Q3", "value": float(stored)}
            at = locator(row)
            self.rows.append(row)
            self.displayed[at] = independent
            self.claims.append({
                "at": at, "claim_id": cell, "sha256": self.digest, "subject": row["site"],
                "period": row["period"], "vintage": "2026Q3", "ownership_basis": "fixture basis",
                "scope": {"kind": "site"}, "unit": "fixture unit", "line": "fixture metric",
                "value": {"kind": "number", "stored": stored, "displayed": shown,
                          "display_refusal": refusal, "under_status": None},
            })

    def check(self, statuses=()):
        payload = {"public_claims": {"cells": self.claims}, "instances": []}
        profile = {"share": [], "subject_status": statuses, "subject": [
            {"name": "Example Mine"}, {"name": "Rest of World", "kind": "region"}]}
        return check_claims(self.rows, payload, profile, self.sources, self.displayed)

    def test_site_quarter_scope_changes_cannot_hide_behind_matching_displays(self):
        self.rows[0]["site"] = self.claims[0]["subject"] = "Rest of World"
        with self.assertRaisesRegex(ValueError, "scope.*QTD!B6"):
            self.check()
        self.claims[0]["scope"] = {"kind": "region", "map_version": "fixture"}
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
        self.rows[-1]["site"] = self.claims[-1]["subject"] = "Sold Mine"
        self.rows[-1]["view"] = "minestats"
        self.claims[-1]["value"] = {"kind": "nil", "reason": "disposed", "token": "0"}
        log = io.StringIO()
        with redirect_stdout(log):
            self.check([{"subject": "Example Mine", "status": "withheld",
                         "first": "2025Q1", "last": "2025Q3"},
                        {"subject": "Sold Mine", "status": "disposed", "closed": "2025-12-01"}])
        self.assertIn('mine_stats_site_quarters={"display_refused": 1, "numeric": 3}', log.getvalue())

    def test_each_vintage_reference_must_name_its_own_claim(self):
        sources = {"first.xlsx": ("a" * 64, "2025Q3"), "later.xlsx": ("b" * 64, "2026Q3")}
        refs = [{"at": file + ":QTD!B6", "claim_id": name, "sha256": digest, "release": release}
                for name, (file, (digest, release)) in zip(("original", "comparison"), sources.items())]
        claims = {ref["at"]: ref.copy() for ref in refs}
        ledger = {"entries": [{
            "first": refs[:1], "current": refs[1:], "state": "i", "exclusion": None,
            "comparison": {"state": "unchanged", "reason": None, "token_glyph_changed": False},
        }]}
        self.assertEqual(len(receipt_pairs(ledger, sources, claims)), 1)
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
        mismatches = [json.loads(line) for line in log.getvalue().splitlines() if line.startswith("{")]
        self.assertEqual([item["at"] for item in mismatches], [locator(row) for row in self.rows])
        self.assertTrue(all(item["sha256"] == self.digest for item in mismatches))
        self.assertEqual(mismatches[0]["expected"]["displayed"], "203")
        self.assertEqual(mismatches[0]["actual"]["displayed"], "131")

    def test_displayed_value_cannot_compensate_for_an_incorrect_stored_value(self):
        self.claims[0]["value"]["stored"] = "131"
        with self.assertRaisesRegex(ValueError, r"incorrect Claim value for .*QTD!B6"):
            self.check()
