"""Offline integration tests with artifact 15325856520 and the 20 registered public files.

Run with python3 -IB test_restore_q4.py IMPORTER.zip. Retains the test directory.
"""

import io
import json
import runpy
import subprocess
import sys
import tempfile
import unittest
from collections import Counter
from contextlib import redirect_stderr
from fractions import Fraction
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import restore_q4 as kit


class RestoreQ4(unittest.TestCase):
    archive = None

    @classmethod
    def setUpClass(cls):
        if cls.archive is None:
            raise unittest.SkipTest("run test_restore_q4.py IMPORTER.zip on arm64 macOS")
        cls.work = Path(tempfile.mkdtemp(prefix="fmine-q4-"))
        print(cls.work, flush=True)
        cls.root = cls.work / "control"
        cls.binary = kit.restore(cls.archive, cls.root)
        cls.record = cls.root / kit.RECORD
        cls.trial = json.loads(cls.record.read_bytes())
        cls.reader = runpy.run_path(str(cls.root / "scripts/register_vintage.py"))
        cls.top, cls.rows, _ = cls.reader["registry"](cls.root)
        cls.pin, cls.historical = cls.reader["historical_pin"](cls.root, "2026Q3", cls.rows)

    def test_original_importer_and_frozen_readers(self):
        reader, pin, historical = self.reader, self.pin, self.historical
        self.assertEqual(reader["protocol_digest"](), self.trial["protocol_sha256"])
        self.assertEqual((pin["state_root"], pin["anchor_id"]),
                         (self.trial["historical_root"], self.trial["historical_anchor"]))
        self.assertEqual(len(historical), 20)
        fidelity = runpy.run_path(str(self.root / "scripts/oracle/fidelity.py"))
        census = runpy.run_path(str(self.root / "scripts/oracle/census2.py"))
        independent = {name: fidelity["read"](self.root / self.top["corpus_dir"] / name) for name, _ in historical}
        _, instances = census["run"](self.root, displayed=True)
        raw = subprocess.check_output(
            [self.binary, "assure", "public", "--issuer", "barrick",
             "--workspace", self.root, "--through", "2026Q3", "--format", "json"], timeout=180,
        )
        # FACT. Historical envelope recorded in docs/delivery/README.md on December 11.
        self.assertEqual(kit.digest(raw), "65b63e48f1bf528e982c18f9e1dbdea46dc8ce2019ba819975dd80c78f14a6a8")
        report = json.loads(raw)
        self.assertEqual((report["certificate"], report["anchor_id"]), (pin["state_root"], pin["anchor_id"]))
        self.assertEqual(list(report["flags"].values()), [False] * 4)
        payload = report["payload"]
        self.assertEqual(sorted((s["file"], s["sha256"]) for s in payload["sources"]), historical)
        for source in payload["sources"]:
            self.assertEqual(independent[source["file"]], {
                "visible": source["visible_sheets"], "hidden": source["hidden_sheets"],
                "numeric": source["numeric_cells"], "placeholder": source["placeholder_cells"],
                "text": source["text_cells"], "error": source["formula_error_cells"],
                "digest": source["numeric_digest"],
            }, source["file"])
        # DESIGN. Check multiplicity before pairing states. Never pair two ambiguous keys by row order.
        keys = {name: [] for name, _ in historical}
        states = {}
        for file, sheet, column, subject, family, state, reason in instances:
            family = reader["AISC_FAMILIES"][family]
            keys[file].append([sheet, column, family])
            key = file, sheet, column, family
            self.assertNotIn(key, states)
            states[key] = subject, state, reason
        self.assertEqual(len(instances), 2915)
        sealed = [{"file": name, "aisc_identities": items} for name, items in keys.items()]
        self.assertIs(reader["identity_coverage"](payload, sealed, self.rows), True)
        differences = Counter()
        share_needed = []
        for item in payload["instances"]:
            file, location = item["at"].split(":", 1)
            sheet, cell = location.rsplit("!", 1)
            family = item["family"]
            subject, state, reason = states.pop((file, sheet, cell.rstrip("0123456789"), family))
            if (family, state, reason) == ("cos_per_oz", "v", "attributable share needed"):
                share_needed.append((subject, item))
            if state != item["state"]:
                differences[family, state, item["state"], str(reason)] += 1
        self.assertFalse(states)
        print(f"Q3 classification agreement {len(instances) - differences.total()}/{len(instances)}")
        for (family, reader_state, importer_state, reason), count in sorted(differences.items()):
            print(f"{count} {family} reader={reader_state} importer={importer_state} reason={reason}")
        self.assertEqual(differences, {("cos_per_oz", "v", state, "attributable share needed"): count
                                       for state, count in (("i", 343), ("iv", 83))})
        self.check_ownership(share_needed, payload["public_claims"]["cells"])
        self.assertEqual(reader["protocol_digest"](), self.trial["protocol_sha256"])

    def check_ownership(self, rows, claims):
        # DESIGN. Historical comparison only. Keep these three modules outside the trial workspace.
        extra = self.work / "historical"
        extra.mkdir()
        for name in ("share_census.py", "region_census.py", "hidden_census.py"):
            with (extra / name).open("xb") as out:
                out.write(kit.frozen("scripts/oracle/" + name))
        sys.path.insert(0, str(extra))
        import region_census
        import share_census

        digests = dict(self.historical)
        expected, regional = {}, set()
        for kind, site in share_census.run(self.root):
            at = f"{site['file']}:{site['sheet']}!{site['cell']}"
            self.assertNotIn(at, expected)
            expected[at] = site["subject"], site["state"], kind
            if kind == "regions_v":
                regional.add(at)
        for region in region_census.gather(self.root):
            at = f"{region['file']}:{region['sheet']}!{region['cell']}"
            regional.remove(at)
            self.assertEqual(expected[at], (region["region"], "v", "regions_v"))
            verdict = region_census.evaluate(region)[0]
            state = {"not_refuted": "i", "refuted": "iv", "refused": "v"}[verdict]
            expected[at] = region["region"], state, "region"
        self.assertFalse(regional)
        self.assertEqual(len(expected), 426)
        targets = {c["at"]: c for c in claims if c["at"] in expected}
        self.assertEqual(Counter(c["at"] for c in claims if c["at"] in expected), Counter(expected.keys()))

        def compare(actual):
            self.assertEqual(Counter(i["at"] for _, i in actual), Counter(expected.keys()))
            residuals = {}
            for subject, item in actual:
                at = item["at"]
                name, state, kind = expected[at]
                claim = targets[at]
                sha = digests[at.split(":", 1)[0]]
                self.assertEqual((subject, claim["subject"], claim["sha256"]), (name, name, sha), at)
                rates = [(o["at"], o["claim_id"], o["sha256"]) for o in item["cited"]["operands"]
                         if o["role"] == "rate"]
                self.assertEqual(rates, [(at, claim["claim_id"], sha)], at)
                if state != item["state"]:
                    residuals[at] = name, kind, state, item["state"]
            return residuals

        residuals = compare(rows)
        regions = sum(kind == "region" for _, _, kind in expected.values())
        print(f"Q3 historical site and region agreement {len(rows) - len(residuals)}/{len(rows)} "
              f"({len(rows) - regions} sites, {regions} regions)")
        for at, (subject, kind, state, actual) in sorted(residuals.items()):
            print(f"{at} {digests[at.split(':', 1)[0]]} {subject} {kind} reader={state} importer={actual}")
        file = "Barrick_Q3_2026_AISC.xlsx"
        sheets = ("Q3 2026", "YTD Q3 2026")
        self.assertEqual(residuals, {f"{file}:{sheet}!L19": ("Kibali", "no_registered_share", "v", "i")
                                     for sheet in sheets})

        # FACT (E860). The nonzero adjustment follows TCC. Check both hypotheses on source operands.
        corpus, quarters, stats = share_census.registry(self.root)
        book = share_census.load(Path(corpus) / file)
        labels = share_census.load(Path(corpus) / stats[quarters[file]])
        share = Fraction(9, 20)
        for sheet, period in zip(sheets, ("QTD", "YTD"), strict=True):
            self.assertEqual(share_census.find_label(labels[period], "Kibali"), [("A16", share)])
            cells = book[sheet]
            self.assertEqual(share_census.sheet_layout(cells), (5, 18, 19, "A32"))
            self.assertEqual([cells[r].lower() for r in ("A9", "A10", "A16")],
                             ["non-controlling interests", "total cash costs", "non-controlling interests"])
            self.assertEqual(share_census.integer(cells, "L9"), 0)
            self.assertNotEqual(share_census.integer(cells, "L16"), 0)
            operands = [share_census.integer(cells, ref) for ref in ("L5", "L18", "L19")]
            self.assertTrue(share_census.check(Fraction(1), *operands)[0])
            self.assertFalse(share_census.check(share, *operands)[0])

        subject, first = rows[0]
        shifted = {**first, "at": first["at"] + "0"}
        bad = [{**o, "sha256": "0" * 64} if o["role"] == "rate" else o for o in first["cited"]["operands"]]
        changed = {**first, "cited": {"operands": bad}}
        for case, altered in (("missing", rows[1:]), ("duplicate", rows + rows[:1]),
                              ("row", [(subject, shifted), *rows[1:]]), ("hash", [(subject, changed), *rows[1:]])):
            with self.subTest(case=case), self.assertRaises(AssertionError):
                compare(altered)
        swap = {next(i["at"] for _, i in rows if i["state"] == s and i["at"] not in residuals): other
                for s, other in (("i", "iv"), ("iv", "i"))}
        swapped = [(s, {**i, "state": swap.get(i["at"], i["state"])}) for s, i in rows]
        self.assertEqual(set(compare(swapped)), residuals.keys() | swap.keys())

    def test_two_row_contract_and_substitutions(self):
        # DESIGN. Only exercise the frozen append contract here. No invented workbook or release.
        base = (self.root / kit.REGISTRY).read_bytes()
        rows = b'\n[[source]]\nkind = "mine_stats"\nquarter = "2026Q4"\n' \
               b'[[source]]\nkind = "aisc_reconciliation"\nquarter = "2026Q4"\n'

        def bind(case, registry=base + rows, pin=self.pin, binary=self.trial["binary_sha256"],
                 protocol=self.trial["protocol_sha256"]):
            workspace = self.work / case
            path = workspace / kit.REGISTRY
            path.parent.mkdir(parents=True)
            path.write_bytes(registry)
            return self.reader["trial_binding"](self.record, workspace, "2026Q3", kit.digest(registry),
                                                {"protocol_sha256": protocol}, pin, binary)

        self.assertEqual(bind("valid")["trial_sha256"], kit.digest(self.record.read_bytes()))
        for case, change, reason in (
            ("prefix", {"registry": b" " + base[1:] + rows}, "exact rehearsed registry"),
            ("field", {"registry": base + rows + b"future_field = 1\n"}, "frozen fields"),
            ("anchor", {"pin": {**self.pin, "anchor_id": "anc_" + "0" * 32}}, "historical pin differs"),
            ("binary", {"binary": "0" * 64}, "executable differs"),
            ("reader", {"protocol": "0" * 64}, "frozen readers"),
        ):
            with self.subTest(case=case), redirect_stderr(io.StringIO()) as error:
                with self.assertRaises(SystemExit) as refusal:
                    bind(case, **change)
                self.assertEqual(refusal.exception.code, 1)
                self.assertIn(reason, error.getvalue())

    def test_changed_archive_refused_before_writes(self):
        data = bytearray(self.archive.read_bytes())
        data[0] ^= 1
        changed = self.work / "changed.zip"
        changed.write_bytes(data)
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            kit.restore(changed, self.work / "refused")
        self.assertFalse((self.work / "refused").exists())

    def test_existing_directory_and_checkout_protected(self):
        with self.assertRaises(FileExistsError):
            kit.restore(self.archive, self.root)
        with self.assertRaises(ValueError):
            kit.restore(self.archive, HERE / "forbidden")
        link = self.work / "link"
        link.symlink_to(self.work / "absent")
        with self.assertRaises(ValueError):
            kit.restore(self.archive, link)
        self.assertFalse(link.exists())


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: test_restore_q4.py IMPORTER.zip [-v]")
    RestoreQ4.archive = Path(sys.argv.pop(1))
    unittest.main()
