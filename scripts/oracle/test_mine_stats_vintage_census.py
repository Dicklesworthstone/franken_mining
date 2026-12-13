import io
import json
import unittest
from contextlib import redirect_stdout

from mine_stats_extract3 import detail_metal
from mine_stats_vintage_census import (
    aisc_targets,
    assurance_payload,
    check_claims,
    check_sources,
    check_targets,
    independent_cells,
    locator,
    receipt_pairs,
    row_metadata,
    site_quarters,
)


def reported_differences(log):
    return [json.loads(line) for line in log.getvalue().splitlines() if line.startswith("{")]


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
        item = dict(source, bytes={"v": 123})
        payload = {"sources": [item], "through": "2026Q3"}
        self.assertEqual(check_sources(payload, profile, "2026Q3"), {})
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
