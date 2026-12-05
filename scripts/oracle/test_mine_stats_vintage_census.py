import io
import json
import unittest
from contextlib import redirect_stdout

from mine_stats_vintage_census import check_claims, locator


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
                "scope": "site", "unit": "fixture unit", "line": "fixture metric",
                "value": {"kind": "number", "stored": stored, "displayed": shown,
                          "display_refusal": refusal, "under_status": None},
            })

    def check(self):
        payload = {"public_claims": {"cells": self.claims}, "instances": []}
        check_claims(self.rows, payload, {"share": [], "subject_status": []},
                     self.sources, self.displayed)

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
