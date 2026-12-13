import io
import json
import unittest
from contextlib import redirect_stdout

from mine_stats_extract3 import detail_metal
from mine_stats_vintage_census import (
    check_claims, check_sources, independent_cells, locator, receipt_pairs, site_quarters,
)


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
        self.stored = {}
        for cell, stored, independent, shown, refusal in (
            ("B6", "203", ("shown", "203"), "203", None),
            ("B7", "131", ("shown", "131"), "131", None),
            ("B8", "0.915", ("shown", "91.50%"), "91.50%", None),
            ("B9", "1.25", ("refused", "REFUSED:general_non_integer"), None, "general_non_integer"),
            ("B10", "0", ("token", "—"), "—", None),
        ):
            row = {"file": "Q3_2026", "fy": 2026, "fq": 3, "sheet": "QTD", "cell": cell,
                   "site": "Example Mine", "period": "2026Q3", "value": float(stored)}
            at = locator(row)
            self.rows.append(row)
            self.displayed[at] = independent
            self.stored[at] = stored
            self.claims.append({
                "at": at, "issuer": "barrick", "claim_id": cell, "sha256": self.digest, "subject": row["site"],
                "period": row["period"], "vintage": "2026Q3", "ownership_basis": "fixture basis",
                "scope": {"kind": "site"}, "unit": "fixture unit", "line": "fixture metric",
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
        payload = {"public_claims": {"cells": self.claims}, "instances": []}
        return check_claims(self.rows, payload, cells, self.stored, self.displayed, set())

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
        item = dict(source, bytes={"v": 123})
        payload = {"sources": [item], "through": "2026Q3"}
        self.assertEqual(check_sources(payload, profile, "2026Q3"), set())
        with self.assertRaisesRegex(ValueError, "cutoff"):
            check_sources(payload, profile, "2026Q2")
        for invalid in ([], [item, item], [dict(item, kind="aisc_reconciliation")],
                        [dict(item, sha256="b" * 64)], [dict(item, bytes={"v": 124})]):
            with self.assertRaisesRegex(ValueError, "receipt sources"):
                check_sources(dict(payload, sources=invalid), profile, "2026Q3")

    def test_extra_release_missing_refusal_and_stored_changes_all_reported(self):
        extra = "Barrick_Q4_2026_Mine_Stats.xlsx:QTD!B6"
        self.claims.append(dict(self.claims[0], at=extra, claim_id="extra", vintage="2026Q4"))
        self.claims[0]["value"]["stored"] = "203.000000000000001"
        self.claims[1]["value"]["stored"] = True
        self.claims.pop(3)
        log = io.StringIO()
        with redirect_stdout(log), self.assertRaisesRegex(ValueError, "4 Claim differences"):
            self.check()
        items = [json.loads(line) for line in log.getvalue().splitlines() if line.startswith("{")]
        diffs = {item["at"]: item for item in items}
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
        diffs = [json.loads(line) for line in log.getvalue().splitlines() if line.startswith("{")]
        self.assertEqual([d["at"] for d in diffs], [locator(row) for row in self.rows[:3]])
        self.assertEqual(diffs[2]["expected"]["displayed"], "91.50%")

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
        key = {"subject": "Example Mine", "period": "2025Q3"}
        claims = {ref["at"]: dict(ref, **key, line="production") for ref in refs}
        ledger = {"entries": [{
            **key, "metric": "production",
            "first": refs[:1], "current": refs[1:], "state": "i", "exclusion": None,
            "comparison": {"state": "unchanged", "reason": None, "token_glyph_changed": False},
        }]}
        self.assertEqual(len(receipt_pairs(ledger, sources, claims)), 1)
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
        mismatches = [json.loads(line) for line in log.getvalue().splitlines() if line.startswith("{")]
        self.assertEqual([item["at"] for item in mismatches], [locator(row) for row in self.rows])
        self.assertTrue(all(item["sha256"] == self.digest for item in mismatches))
        self.assertEqual(mismatches[0]["expected"]["displayed"], "203")
        self.assertEqual(mismatches[0]["actual"]["displayed"], "131")

    def test_displayed_value_cannot_compensate_for_an_incorrect_stored_value(self):
        self.claims[0]["value"]["stored"] = "131"
        with self.assertRaisesRegex(ValueError, r"incorrect Claim value for .*QTD!B6"):
            self.check()
