"""BD-340 source scenarios against the real fmine executable, using only Python's standard library.

The PDF bytes and reader records are invented. They establish loader/solver behavior,
never the content of a real filing or independent human review. These are the original
check_tables.rs cases; Rust separately retains library-versus-binary rendering parity.
"""

import argparse
from fractions import Fraction
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import unittest


DOCUMENT = b"%PDF-1.7 synthetic reserve table, not a real PDF or parsed source"
FILE = "Invented.pdf"
DEFINITIONS = "table-identities.toml"
BASE = ["check", "tables", "--issuer", "table_test", "--definitions", DEFINITIONS]
BINARY = None


def digest(data):
    return hashlib.sha256(data).hexdigest()


def compact(value):
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False)


def write_definitions(root, net_change_sign):
    text = 'schema = "fmine.table-identities.v1"\nissuer = "table_test"\n'
    for identity, family, kind, total, period in (
        ("reserve_rollforward", "reserve_balance", "roll_forward", "closing", "2025FY"),
        ("multi_year", "reserve_additions", "sum", "total", "2023-2025"),
    ):
        text += (
            f'\n[[identity]]\nid = "{identity}"\ndoc = "{FILE}"\nfamily = "{family}"\n'
            f'kind = "{kind}"\ntotal = "{total}"\ntotal_period = "{period}"\n'
            'unit = "koz"\nbasis = "100%"\nconstruction = "rounded_once"\nconvention = "closed"\n'
        )
    for identity, quantity, period, sign, role in (
        ("reserve_rollforward", "opening", "2024FY", 1, "opening"),
        ("reserve_rollforward", "depletion", "2025FY", 1, "move"),
        ("reserve_rollforward", "net_change", "2025FY", net_change_sign, "move"),
        ("multi_year", "year_2023", "2023FY", 1, "member"),
        ("multi_year", "year_2024", "2024FY", 1, "member"),
        ("multi_year", "year_2025", "2025FY", 1, "member"),
    ):
        text += (
            f'\n[[term]]\nidentity = "{identity}"\nquantity = "{quantity}"\n'
            f'period = "{period}"\nsign = {sign}\nrole = "{role}"\n'
        )
    (root / DEFINITIONS).write_text(text, encoding="utf-8")


def write_readings(root, mode="agreed"):
    text = 'schema = "fmine.transcriptions.v1"\nissuer = "table_test"\n'
    for reader in ("reader_a", "reader_b"):
        for quantity, token, period in (
            ("opening", "100", "2024FY"),
            ("depletion", "(20)", "2025FY"),
            ("net_change", "(5)", "2025FY"),
            ("closing", "85", "2025FY"),
            ("year_2023", "5", "2023FY"),
            ("year_2024", "7", "2024FY"),
            ("year_2025", "8", "2025FY"),
            ("total", "20", "2023-2025"),
        ):
            if quantity == "opening":
                if mode == "missing_opening" or (mode == "pending_opening" and reader == "reader_b"):
                    continue
                if mode == "conflicting_opening" and reader == "reader_b":
                    token = "101"
            if quantity == "closing" and mode == "closing75":
                token = "75"
            text += (
                f'\n[[entry]]\ndoc = "{FILE}"\ndoc_sha256 = "{digest(DOCUMENT)}"\npage = 1\n'
                f'table = "Invented reserves"\nrow = "{quantity}"\ncol = "{period}"\n'
                f'token = "{token}"\nquantity = "{quantity}"\nunit = "koz"\n'
                f'basis = "100%"\nperiod = "{period}"\nreader = "{reader}"\n'
            )
    (root / "registries/transcriptions/table_test.toml").write_text(text, encoding="utf-8")


def workspace(tag):
    # Retain fixtures, as the original Rust tests did; do not delete source artifacts on completion.
    root = Path(tempfile.mkdtemp(prefix=f"fmine-check-tables-{tag}-"))
    for directory in ("documents", "registries/sources", "registries/transcriptions"):
        (root / directory).mkdir(parents=True)
    (root / "documents" / FILE).write_bytes(DOCUMENT)
    # The deliberately absent workbook still exercises PDF-only isolation and the workbook refusal.
    source = (
        'schema = "fmine.sources.v1"\nissuer = "table_test"\ncorpus_dir = "corpus"\n'
        'retrieved_utc = "synthetic fixture"\nurl_prefix = "https://example.invalid/"\n'
        '\n[[source]]\nfile = "Unused.xlsx"\nkind = "mine_stats"\nquarter = "2025Q4"\n'
        f'path = "Unused.xlsx"\nurl_basis = "W1 table"\nbytes = 1\nsha256 = "{digest(b"x")}"\n'
        '\n[[subject]]\nname = "Invented Mine"\n'
        f'\n[[document]]\nfile = "{FILE}"\ndir = "documents"\nkind = "aif"\n'
        f'url = "https://example.invalid/{FILE}"\nurl_basis = "W1 table"\n'
        'published_at = "2026-02-01"\npublished_at_basis = "FACT: synthetic fixture date"\n'
        f'pages = 1\nbytes = {len(DOCUMENT)}\nsha256 = "{digest(DOCUMENT)}"\n'
    )
    (root / "registries/sources/table_test.toml").write_text(source, encoding="utf-8")
    write_readings(root)
    write_definitions(root, -1)
    return root


def reserve_workspace(tag, mode="normal", reverse=False):
    """Invented filings/deck with independently declared reserve and price readings."""
    root = workspace(f"reserves-{tag}")
    documents = [
        ("older", "Earlier.pdf", "mda", "2025-02-01", "10.0", "1500"),
        ("latest", "Later.pdf", "aif", "2026-02-01", "12.0", "1500"),
        ("deck", "Presentation.pdf", "investor_deck", "2026-03-01", "13.0", "1600"),
    ]
    if mode == "deck_only":
        documents = documents[2:]
    elif mode == "same_date":
        documents[0] = (*documents[0][:3], "2026-02-01", *documents[0][4:])
    elif mode == "changed_deck":
        documents[1] = (*documents[1][:-1], "1700")
    elif mode == "secondary":
        documents = [("secondary", "Secondary.pdf", "partner_filing", "2026-03-01", "13.0", "1600")]
    elif mode == "unknown_deck":
        documents = documents[:2]
    if reverse:
        documents.reverse()
    source = (root / "registries/sources/table_test.toml").read_text(encoding="utf-8")
    definitions = 'schema = "fmine.table-identities.v1"\nissuer = "table_test"\n'
    readings = 'schema = "fmine.transcriptions.v1"\nissuer = "table_test"\n'
    for row_id, file, kind, date, value, price in documents:
        contents = f"%PDF-1.7 invented reserve assertion in {file}; no real issuer data".encode()
        (root / "documents" / file).write_bytes(contents)
        source += (
            f'\n[[document]]\nfile = "{file}"\ndir = "documents"\nkind = "{kind}"\n'
            f'url = "https://example.invalid/{file}"\nurl_basis = "W1 table"\n'
            f'published_at = "{date}"\npublished_at_basis = "FACT: invented test date"\n'
            f'pages = 1\nbytes = {len(contents)}\nsha256 = "{digest(contents)}"\n'
        )
        definitions += (
            f'\n[[reserve_row]]\nid = "{row_id}"\ndoc = "{file}"\n'
            'quantity = "reserve_change"\nsubject = "Invented Mine"\nitem = "net_change"\n'
            'reserve_year = 2024\nperiod = "2024FY"\nmetal = "gold"\nunit = "moz"\n'
            'ownership = "full"\nsupport = "contained"\nconvention = "closed"\n'
        )
        if mode == "unknown_deck":
            definitions += 'deck = "unstated"\n'
        else:
            definitions += (
                'deck = "quoted"\ndeck_period = "2024FY"\ndeck_basis = "reserve_prices"\n'
                'gold_price_quantity = "reserve_gold_price"\n'
            )
        for reader in ("reader_b", "reader_a") if reverse else ("reader_a", "reader_b"):
            for quantity, token, unit, basis in (
                ("reserve_change", value, "moz", "gold;full;contained"),
                ("reserve_gold_price", price, "usd_per_oz", "reserve_prices"),
            ):
                if row_id == "latest":
                    if mode == "pending_latest" and quantity == "reserve_change" and reader == "reader_b":
                        continue
                    if mode == "pending_price" and quantity == "reserve_gold_price" and reader == "reader_b":
                        continue
                    if mode == "wrong_price_unit" and quantity == "reserve_gold_price":
                        unit = "usd_per_lb"
                    if mode == "wrong_reserve_basis" and quantity == "reserve_change":
                        basis = "gold;attributable:1/2;contained"
                    if mode == "conflicting_price" and quantity == "reserve_gold_price" and reader == "reader_b":
                        token = "1501"
                readings += (
                    f'\n[[entry]]\ndoc = "{file}"\ndoc_sha256 = "{digest(contents)}"\npage = 1\n'
                    f'table = "Invented reserves"\nrow = "{quantity}"\ncol = "2024"\n'
                    f'token = "{token}"\nquantity = "{quantity}"\nunit = "{unit}"\n'
                    f'basis = "{basis}"\nperiod = "2024FY"\nreader = "{reader}"\n'
                )
        if row_id == "latest" and mode in ("competing_value", "competing_price"):
            quantity, token, unit, basis = (
                ("reserve_change", value, "moz", "gold;full;contained")
                if mode == "competing_value"
                else ("reserve_gold_price", price, "usd_per_oz", "reserve_prices")
            )
            readings += (
                f'\n[[entry]]\ndoc = "{file}"\ndoc_sha256 = "{digest(contents)}"\npage = 1\n'
                f'table = "Invented reserves"\nrow = "Alternative {quantity}"\ncol = "2024"\n'
                f'token = "{token}"\nquantity = "{quantity}"\nunit = "{unit}"\n'
                f'basis = "{basis}"\nperiod = "2024FY"\nreader = "reader_c"\n'
            )
    (root / "registries/sources/table_test.toml").write_text(source, encoding="utf-8")
    (root / "registries/transcriptions/table_test.toml").write_text(readings, encoding="utf-8")
    (root / DEFINITIONS).write_text(definitions, encoding="utf-8")
    return root


def geo_workspace(tag, mode="matching", reverse=False):
    """Known-answer amounts and independently cited price hypotheses, all invented."""
    root = workspace(f"geo-{tag}")
    source = (root / "registries/sources/table_test.toml").read_text(encoding="utf-8")
    hashes = {}
    for file in ("Geo_Statement.pdf", "Candidate_Deck.pdf"):
        contents = f"%PDF-1.7 invented GEO source {file}; no actual issuer data".encode()
        (root / "documents" / file).write_bytes(contents)
        hashes[file] = digest(contents)
        source += (
            f'\n[[document]]\nfile = "{file}"\ndir = "documents"\nkind = "mda"\n'
            f'url = "https://example.invalid/{file}"\nurl_basis = "W1 table"\n'
            'published_at = "2026-02-01"\npublished_at_basis = "FACT: invented test date"\n'
            f'pages = 1\nbytes = {len(contents)}\nsha256 = "{hashes[file]}"\n'
        )
    specs = [
        ("gold", "gold", "moz", "10.0", "Geo_Statement.pdf"),
        ("copper", "copper", "mlb", "1000", "Geo_Statement.pdf"),
        ("geo", "geo", "moz", "13.0" if mode == "mismatched" else "12.0", "Geo_Statement.pdf"),
        ("candidate", "geo", "moz", "12.0", "Candidate_Deck.pdf"),
    ]
    if reverse:
        specs.reverse()
    definitions = 'schema = "fmine.table-identities.v1"\nissuer = "table_test"\n'
    entries = []
    for row_id, metal, unit, token, file in specs:
        definitions += (
            f'\n[[reserve_row]]\nid = "{row_id}"\ndoc = "{file}"\n'
            f'quantity = "{row_id}_amount"\nsubject = "Invented Mine"\nitem = "net_change"\n'
            f'reserve_year = 2024\nperiod = "2024FY"\nmetal = "{metal}"\nunit = "{unit}"\n'
            'ownership = "full"\nsupport = "contained"\nconvention = "closed"\n'
        )
        if metal == "geo":
            definitions += (
                'deck = "quoted"\ndeck_period = "2024FY"\ndeck_basis = "reserve_prices"\n'
                f'gold_price_quantity = "{row_id}_gold_price"\ncopper_price_quantity = "{row_id}_copper_price"\n'
            )
            gold_price, copper_price = ("1500", "3.00") if row_id == "geo" else ("1500", "4.50")
            if row_id == "candidate" and mode == "same_ratio":
                gold_price, copper_price = "1800", "3.60"
            if row_id == "candidate" and mode == "duplicate_deck":
                gold_price, copper_price = "1500", "3.00"
            entries.extend([
                (file, f"{row_id}_gold_price", gold_price, "usd_per_oz", "reserve_prices"),
                (file, f"{row_id}_copper_price", copper_price, "usd_per_lb", "reserve_prices"),
            ])
        else:
            definitions += 'deck = "unstated"\n'
        if mode == "wrong_unit" and row_id == "copper":
            unit = "kt"
        entries.append((file, f"{row_id}_amount", token, unit, f"{metal};full;contained"))
    definitions += (
        '\n[[geo_check]]\nid = "conversion"\ngold_row = "gold"\ncopper_row = "copper"\ngeo_row = "geo"\n'
        '\n[[geo_candidate]]\ncheck = "conversion"\nrow = "candidate"\n'
    )
    if reverse:
        entries.reverse()
    readings = 'schema = "fmine.transcriptions.v1"\nissuer = "table_test"\n'
    for file, quantity, token, unit, basis in entries:
        if (mode, quantity) in (
            ("missing_amount", "copper_amount"),
            ("missing_candidate_price", "candidate_copper_price"),
            ("missing_candidate_amount", "candidate_amount"),
        ):
            continue
        readers = ("reader_b", "reader_a") if reverse else ("reader_a", "reader_b")
        for reader in readers:
            if mode == "pending_price" and quantity == "geo_gold_price" and reader == "reader_b":
                continue
            readings += (
                f'\n[[entry]]\ndoc = "{file}"\ndoc_sha256 = "{hashes[file]}"\npage = 1\n'
                f'table = "Invented GEO conversion"\nrow = "{quantity}"\ncol = "2024"\n'
                f'token = "{token}"\nquantity = "{quantity}"\nunit = "{unit}"\n'
                f'basis = "{basis}"\nperiod = "2024FY"\nreader = "{reader}"\n'
            )
    (root / "registries/sources/table_test.toml").write_text(source, encoding="utf-8")
    (root / "registries/transcriptions/table_test.toml").write_text(readings, encoding="utf-8")
    (root / DEFINITIONS).write_text(definitions, encoding="utf-8")
    return root


def cutoff_workspace(tag, mode="constant", reverse=False):
    """Exact invented cut-off assumptions read through the same pinned-source loader."""
    root = workspace(f"cutoff-{tag}")
    file = "Technical_Report.pdf"
    contents = b"%PDF-1.7 invented cutoff assumptions; not an authentic technical report"
    (root / "documents" / file).write_bytes(contents)
    source = (root / "registries/sources/table_test.toml").read_text(encoding="utf-8")
    kind = "investor_deck" if mode == "wrong_source" else "technical_report"
    source += (
        f'\n[[document]]\nfile = "{file}"\ndir = "documents"\nkind = "{kind}"\n'
        f'url = "https://example.invalid/{file}"\nurl_basis = "W1 table"\n'
        'published_at = "2026-02-01"\npublished_at_basis = "FACT: invented test date"\n'
        f'pages = 1\nbytes = {len(contents)}\nsha256 = "{digest(contents)}"\n'
    )
    unit = "oz_per_short_ton" if mode == "short_ton" else "g_per_t"
    model = "tcm_over_gold" if mode == "grade_dependent" else "constant_percent"
    published = {
        "grade_dependent": "1.50", "short_ton": "0.0583", "deductions": "2.50",
        "within_rounding": "2.01", "conflict": "3.00",
    }.get(mode, "2.00")
    entries = [
        ("published", "cutoff_published", published, unit, "gold;dry;model"),
        ("gold_price", "cutoff_gold_price", "3110.34768", "usd_per_oz", "evaluation_price"),
        ("cost", "cutoff_cost", "100" if mode == "within_rounding" else "100.0", "usd_per_t", "gold;dry;model"),
    ]
    if mode == "grade_dependent":
        entries.extend([
            ("recovery_intercept", "cutoff_intercept", "100.0", "percent", "gold;dry;model"),
            ("recovery_slope", "cutoff_slope", "50.0", "g_per_t", "gold;dry;model"),
            ("tcm", "cutoff_tcm", "1.00", "percent", "gold;dry;model"),
        ])
    else:
        entries.append(("recovery", "cutoff_recovery", "50.0", "percent", "gold;dry;model"))
    if mode == "short_ton":
        entries.append(("published_metric", "cutoff_metric", "2.00", "g_per_t", "gold;dry;model"))
    if mode == "deductions":
        entries[2] = ("cost", "cutoff_cost", "60.0", "usd_per_t", "gold;dry;model")
        entries.extend([
            ("cost", "cutoff_sustaining", "40.0", "usd_per_t", "gold;dry;model"),
            ("revenue_deduction", "cutoff_tax", "10.0", "percent", "gold;dry;model"),
            ("ounce_deduction", "cutoff_refining", "311.034768", "usd_per_oz", "gold;dry;model"),
        ])
    if reverse:
        entries.reverse()
    definitions = (
        'schema = "fmine.table-identities.v1"\nissuer = "table_test"\n'
        f'\n[[cutoff]]\nid = "cutoff_example"\ndoc = "{file}"\nsubject = "Invented Mine"\n'
        'period = "effective_2026_01_01"\nbasis = "gold;dry;model"\nprice_basis = "evaluation_price"\n'
        f'unit = "{unit}"\nrecovery = "{model}"\n'
    )
    readings = 'schema = "fmine.transcriptions.v1"\nissuer = "table_test"\n'
    for role, quantity, token, reading_unit, basis in entries:
        definitions += f'\n[[cutoff_input]]\ncutoff = "cutoff_example"\nrole = "{role}"\nquantity = "{quantity}"\n'
        if mode == "missing_cost" and role == "cost":
            continue
        if mode == "wrong_unit" and role == "cost":
            reading_unit = "usd_per_short_ton"
        if mode == "wrong_price_basis" and role == "gold_price":
            basis = "different_price_assumption"
        if mode == "negative_cost" and role == "cost":
            token = "(100.0)"
        if mode == "invalid_recovery" and role == "recovery":
            token = "150.0"
        if mode == "range_input" and role == "cost":
            token = "99.0 - 101.0"
        for reader in ("reader_b", "reader_a") if reverse else ("reader_a", "reader_b"):
            if mode == "pending_price" and role == "gold_price" and reader == "reader_b":
                continue
            actual_token = "100.1" if mode == "disagreed_cost" and role == "cost" and reader == "reader_b" else token
            readings += (
                f'\n[[entry]]\ndoc = "{file}"\ndoc_sha256 = "{digest(contents)}"\npage = 1\n'
                f'table = "Invented cutoff assumptions"\nrow = "{quantity}"\ncol = "Model"\n'
                f'token = "{actual_token}"\nquantity = "{quantity}"\nunit = "{reading_unit}"\n'
                f'basis = "{basis}"\nperiod = "effective_2026_01_01"\nreader = "{reader}"\n'
            )
    (root / "registries/sources/table_test.toml").write_text(source, encoding="utf-8")
    (root / "registries/transcriptions/table_test.toml").write_text(readings, encoding="utf-8")
    (root / DEFINITIONS).write_text(definitions, encoding="utf-8")
    return root


def cost_rate_workspace(copper=False, mode="normal"):
    root = workspace(f"cost-rate-{copper}-{mode}")
    kind, unit, sold_unit, rate = (
        ("copper_cost_per_sold_lb", "usd_per_lb", "Mlb", "2.000") if copper
        else ("gold_cost_per_sold_oz", "usd_per_oz", "koz", "2000.0")
    )
    basis = "attributable;denominator=sold"
    definitions = (
        'schema = "fmine.table-identities.v1"\nissuer = "table_test"\n'
        f'[[identity]]\nid = "cost_rate"\ndoc = "{FILE}"\nfamily = "reported_cost_rate"\n'
        f'kind = "{kind}"\ntotal = "rate"\ntotal_period = "2025FY"\nunit = "{unit}"\n'
        f'basis = "{basis}"\nconstruction = "rounded_once"\nconvention = "closed"\n'
    )
    for quantity, role in (("cost", "numerator"), ("sold", "denominator")):
        definitions += (
            f'[[term]]\nidentity = "cost_rate"\nquantity = "{quantity}"\n'
            f'period = "2025FY"\nsign = 1\nrole = "{role}"\n'
        )
    readings = 'schema = "fmine.transcriptions.v1"\nissuer = "table_test"\n'
    for reader in ("reader_a", "reader_b"):
        for quantity, token, source_unit in (
            ("cost", "110.000" if mode == "changed_cost" else "100.000", "usd_m"),
            ("sold", "40.000" if mode == "changed_sold" else "50.000", sold_unit),
            ("rate", rate, unit),
        ):
            if mode == "pending_cost" and quantity == "cost" and reader == "reader_b":
                continue
            if mode == "disagreed_cost" and quantity == "cost" and reader == "reader_b":
                token = "101.000"
            readings += (
                f'[[entry]]\ndoc = "{FILE}"\ndoc_sha256 = "{digest(DOCUMENT)}"\npage = 1\n'
                f'table = "Invented cost reconciliation"\nrow = "{quantity}"\ncol = "2025FY"\n'
                f'token = "{token}"\nquantity = "{quantity}"\nunit = "{source_unit}"\n'
                f'basis = "{basis}"\nperiod = "2025FY"\nreader = "{reader}"\n'
            )
    (root / DEFINITIONS).write_text(definitions, encoding="utf-8")
    (root / "registries/transcriptions/table_test.toml").write_text(readings, encoding="utf-8")
    return root


def contained_metal_workspace(metal, *, mode="normal", product=True, subtotal=False):
    root = workspace(f"contained-{metal}-{mode}")
    metal_unit, grade_unit, grade = (
        ("koz", "g_per_t", "3.11") if metal == "gold" else ("kt", "percent", "1.2040")
    )
    amount = "100.0" if metal == "gold" else "12.0"
    if mode == "wrong_amount":
        amount = "125.0" if metal == "gold" else "18.0"
    mass = "0.0" if mode == "zero_tonnage" else "1000.00"
    if mode == "negative_grade":
        grade = "(1.0)"
    if mode == "excess_grade":
        grade = "1000000.1" if metal == "gold" else "101.0"
    basis = f"invented_mine;full;resource;metal={metal}"
    period = "effective_2025_12_31"
    definitions = ['schema = "fmine.table-identities.v1"\nissuer = "table_test"\n']

    def identity(identifier, kind, total, unit, terms):
        definitions.append(
            f'[[identity]]\nid = "{identifier}"\ndoc = "{FILE}"\nfamily = "{identifier}"\n'
            f'kind = "{kind}"\ntotal = "{total}"\ntotal_period = "{period}"\nunit = "{unit}"\n'
            f'basis = "{basis}"\nconstruction = "rounded_once"\nconvention = "closed"\n'
        )
        for quantity, role in terms:
            definitions.append(
                f'[[term]]\nidentity = "{identifier}"\nquantity = "{quantity}"\n'
                f'period = "{period}"\nsign = 1\nrole = "{role}"\n'
            )

    if product:
        identity("contained", f"{metal}_contained_from_grade", "metal", metal_unit,
                 [("tonnage", "tonnage"), ("grade", "grade")])
    if subtotal:
        identity("resource_subtotal", "sum", "subtotal", metal_unit,
                 [("metal", "member"), ("other", "member")])
    if mode == "shared_grade":
        identity("grade_reused", "sum", "grade_total", grade_unit, [("grade", "member")])
    if mode == "shared_tonnage":
        identity("tonnage_sum", "sum", "tonnage_total", "dry_kt",
                 [("tonnage", "member"), ("other_tonnage", "member")])
    rows = [
        ("metal", amount, metal_unit),
        ("grade", grade, grade_unit),
        ("tonnage", mass, "wet_kt" if mode == "wet_tonnage" else "dry_kt"),
    ]
    if subtotal:
        rows.extend([("other", "10.000", metal_unit), ("subtotal", "21.960", metal_unit)])
    if mode == "shared_tonnage":
        rows.extend([("other_tonnage", "100.00", "dry_kt"), ("tonnage_total", "1100.00", "dry_kt")])
    readings = ['schema = "fmine.transcriptions.v1"\nissuer = "table_test"\n']
    for quantity, token, unit in rows:
        for reader in ("reader_a", "reader_b"):
            reading_basis = f"{basis};different_scope" if mode == "wrong_basis" and quantity == "grade" else basis
            readings.append(
                f'[[entry]]\ndoc = "{FILE}"\ndoc_sha256 = "{digest(DOCUMENT)}"\npage = 1\n'
                f'table = "Invented resource table"\nrow = "{quantity}"\ncol = "Reported"\n'
                f'token = "{token}"\nquantity = "{quantity}"\nunit = "{unit}"\n'
                f'basis = "{reading_basis}"\nperiod = "{period}"\nreader = "{reader}"\n'
            )
    (root / DEFINITIONS).write_text("\n".join(definitions), encoding="utf-8")
    (root / "registries/transcriptions/table_test.toml").write_text("\n".join(readings), encoding="utf-8")
    return root


def cost_bridge_workspace(copper=True, mode="normal"):
    """Two independent invented filings; no numerator reconstructed from a reported rate."""
    root = workspace(f"cost-bridge-{copper}-{mode}")
    source = (root / "registries/sources/table_test.toml").read_text(encoding="utf-8")
    definitions = 'schema = "fmine.table-identities.v1"\nissuer = "table_test"\n'
    readings = 'schema = "fmine.transcriptions.v1"\nissuer = "table_test"\n'
    kind, unit, sold_unit, metric = (
        ("copper_cost_per_sold_lb", "usd_per_lb", "Mlb", "c1.copper") if copper
        else ("gold_cost_per_sold_oz", "usd_per_oz", "koz", "aisc.gold")
    )
    for identity, period, published, cost, sold, rate in (
        ("before", "2024FY", "2025-02-01", "100.000", "50.000", "2.000" if copper else "2000.0"),
        ("after", "2025FY", "2026-02-01", "120.000", "40.000", "3.000" if copper else "3000.0"),
    ):
        file = f"Cost_{identity}.pdf"
        contents = f"%PDF-1.7 invented independent cost and sales assertion: {identity}".encode()
        (root / "documents" / file).write_bytes(contents)
        # Exercise the same required provenance enum as workspace(); all metadata is invented.
        source += (
            f'\n[[document]]\nfile = "{file}"\ndir = "documents"\nkind = "mda"\n'
            f'url = "https://example.invalid/{file}"\nurl_basis = "W1 table"\n'
            f'published_at = "{published}"\npublished_at_basis = "FACT: invented fixture date"\n'
            f'pages = 1\nbytes = {len(contents)}\nsha256 = "{digest(contents)}"\n'
        )
        ownership = "attributable:3/4" if identity == "after" and mode == "changed_share" else "attributable:1/2"
        basis = f"subject=synthetic_mine;ownership={ownership};definition={metric}@synthetic-v1;denominator=sold"
        if mode == "unknown_basis":
            basis = "attributable;denominator=sold"
        if identity == "after":
            if mode == "zero_sold":
                sold = "0.000"
            elif mode == "conflicting_rate":
                rate = "4.000" if copper else "4000.0"
        definitions += (
            f'\n[[identity]]\nid = "{identity}"\ndoc = "{file}"\nfamily = "synthetic_mine_cost"\n'
            f'kind = "{kind}"\ntotal = "rate"\ntotal_period = "{period}"\nunit = "{unit}"\n'
            f'basis = "{basis}"\nconstruction = "rounded_once"\nconvention = "closed"\n'
        )
        for quantity, role in (("cost", "numerator"), ("sold", "denominator")):
            definitions += (
                f'[[term]]\nidentity = "{identity}"\nquantity = "{quantity}"\n'
                f'period = "{period}"\nsign = 1\nrole = "{role}"\n'
            )
        for reader in ("reader_a", "reader_b"):
            for quantity, token, source_unit in (("cost", cost, "usd_m"), ("sold", sold, sold_unit), ("rate", rate, unit)):
                if mode == "pending_cost" and identity == "after" and quantity == "cost" and reader == "reader_b":
                    continue
                readings += (
                    f'[[entry]]\ndoc = "{file}"\ndoc_sha256 = "{digest(contents)}"\npage = 1\n'
                    f'table = "Invented cost reconciliation"\nrow = "{quantity}"\ncol = "{period}"\n'
                    f'token = "{token}"\nquantity = "{quantity}"\nunit = "{source_unit}"\n'
                    f'basis = "{basis}"\nperiod = "{period}"\nreader = "{reader}"\n'
                )
    (root / "registries/sources/table_test.toml").write_text(source, encoding="utf-8")
    (root / "registries/transcriptions/table_test.toml").write_text(readings, encoding="utf-8")
    (root / DEFINITIONS).write_text(definitions, encoding="utf-8")
    return root


def binary(root, arguments, output_format=None):
    args = [str(BINARY), *arguments, "--workspace", str(root)]
    if output_format is not None:
        args.extend(["--format", output_format])
    return subprocess.run(args, capture_output=True, text=True, check=False)


def invoke(root, extra=(), arguments=None):
    output = binary(root, [*BASE, *extra] if arguments is None else arguments)
    try:
        envelope = json.loads(output.stdout)
    except json.JSONDecodeError as error:
        raise AssertionError(f"expected JSON: {output.stdout}\n{output.stderr}") from error
    assert output.returncode == envelope["exit_code"], output.stdout
    return envelope, output.stdout


def successful(root):
    envelope, raw = invoke(root)
    assert envelope["exit_code"] == 0, raw
    assert envelope["refusal"] is None, raw
    return envelope, raw


def report_digest(payload):
    value = payload["checks"]["digest"]
    assert len(value) == 64 and all(c in "0123456789abcdefABCDEF" for c in value)
    return value


def assert_refusal(root, code, exit_code):
    envelope, raw = invoke(root)
    assert envelope["exit_code"] == exit_code, raw
    assert envelope["refusal"]["code"] == code, raw
    assert FILE in raw, raw
    assert envelope["payload"] is None, raw


class TableScenarios(unittest.TestCase):
    def test_filed_balance_continuity_uses_both_fully_constrained_stocks(self):
        root = reserve_workspace("continuity")
        declarations = root / DEFINITIONS
        registry = root / "registries/transcriptions/table_test.toml"
        header = 'schema = "fmine.table-identities.v1"\nissuer = "table_test"\n'
        entries = registry.read_text()
        balances = []
        for year, doc, tokens in ((2024, "Earlier.pdf", ("90.00", "9.70", "100")),
                                  (2025, "Later.pdf", ("100", "5.00", "105.30"))):
            sha = digest((root / "documents" / doc).read_bytes())
            balance = (
                f'\n[[identity]]\nid = "stock_{year}"\ndoc = "{doc}"\nfamily = "gold"\n'
                f'kind = "roll_forward"\ntotal = "pp"\ntotal_period = "{year}"\n'
                'unit = "Moz"\nbasis = "attributable_gold"\nconstruction = "rounded_once"\nconvention = "closed"\n'
            )
            for token, (quantity, period, role) in zip(tokens, (
                ("pp", year - 1, "opening"), ("change", year, "move"), ("pp", year, None)
            ), strict=True):
                if role:
                    balance += (
                        f'\n[[term]]\nidentity = "stock_{year}"\nquantity = "{quantity}"\nperiod = "{period}"\n'
                        f'sign = 1\nrole = "{role}"\n'
                    )
                for reader in ("a", "b"):
                    entries += (
                        f'\n[[entry]]\ndoc = "{doc}"\ndoc_sha256 = "{sha}"\npage = 1\ntable = "Gold"\n'
                        f'row = "{quantity}"\ncol = "{period}"\ntoken = "{token}"\nquantity = "{quantity}"\n'
                        f'unit = "Moz"\nbasis = "attributable_gold"\nperiod = "{period}"\nreader = "{reader}"\n'
                    )
            balances.append(balance)
        first, second = balances
        registry.write_text(entries)
        declarations.write_text(header + first + second)
        separate = successful(root)[0]["payload"]["checks"]
        self.assertEqual([c["verdict"] for c in separate["components"]], ["feasible", "feasible"])
        # Both print 100, yet the old close must lie in [99.69,99.71] and the new opening in [100.29,100.31].
        linked = second.replace('kind = "roll_forward"', 'kind = "roll_forward"\nopening_from = "stock_2024"')
        declarations.write_text(header + first + linked)
        conflict, = successful(root)[0]["payload"]["checks"]["components"]
        self.assertEqual((conflict["verdict"], conflict["checked"]), ("infeasible", True))
        self.assertTrue(conflict["certificate_digest"])
        self.assertIn("stock_2025:opening", conflict["identities"])

        registry.write_text(entries.replace('token = "105.30"', 'token = "104.70"'))
        checked = successful(root)[0]["payload"]["checks"]
        joint, = checked["components"]
        self.assertEqual((joint["verdict"], joint["checked"]), ("feasible", True))
        self.assertEqual(len(joint["witness"]), 6)
        balances = [w["value"] for w in joint["witness"] if w["locator"].endswith(":pp/2024")]
        self.assertEqual(len(balances), 2)
        self.assertEqual(balances[0], balances[1])
        self.assertEqual(checked["definitions"][1]["opening_from"], "stock_2024")
        self.assertIn(r"Opening equals the close of stock\_2024", binary(root, BASE, "markdown").stdout)
        declarations.write_text(header + first + second)
        self.assertNotEqual(checked["digest"], successful(root)[0]["payload"]["checks"]["digest"])
        declarations.write_text(header + linked + first)
        self.assertEqual(checked, successful(root)[0]["payload"]["checks"])
        for old, new in (("Earlier.pdf", "Presentation.pdf"), ("Earlier.pdf", "Later.pdf"),
                         ('unit = "Moz"', 'unit = "koz"'), ("attributable_gold", "other"),
                         ("closed", "half_up"), ("rounded_once", "component_sum"),
                         ('total_period = "2024"', 'total_period = "2023"'), ('total = "pp"', 'total = "other"'),
                         ("stock_2024", "unknown")):
            with self.subTest(new=new):
                declarations.write_text(header + first.replace(old, new) + linked)
                self.assertEqual(invoke(root)[0]["refusal"]["code"], "FMINE-REF-202")
        for old, new in (('total_period = "2025"', 'total_period = "2026"'),
                         ('\nperiod = "2025"', '\nperiod = "2023"'),
                         ('\nperiod = "2023"', '\nperiod = "2022"')):
            with self.subTest(new=new):
                declarations.write_text(header + (first + linked).replace(old, new))
                self.assertEqual(invoke(root)[0]["refusal"]["code"], "FMINE-REF-202")
        declarations.write_text(header + first + linked)
        sources = root / "registries/sources/table_test.toml"
        original = sources.read_text()
        for old, new in (('kind = "mda"', 'kind = "investor_deck"'), ("2025-02-01", "2026-02-02"),
                         ("2026-02-01", "2025-12-30")):
            with self.subTest(new=new):
                sources.write_text(original.replace(old, new))
                self.assertEqual(invoke(root)[0]["refusal"]["code"], "FMINE-REF-202")
        sources.write_text(original)
        registry.write_text(entries.rsplit("[[entry]]", 1)[0])
        partial = successful(root)[0]["payload"]["checks"]
        self.assertCountEqual([r["identity"] for r in partial["refused"]], ["stock_2025", "stock_2025:opening"])
        self.assertEqual([c["identities"] for c in partial["components"]], [["stock_2024"]])
        start = entries.rindex("[[entry]]", 0, entries.index('token = "9.70"'))
        registry.write_text(entries[:start] + entries[entries.index("[[entry]]", start + 1):])
        partial = successful(root)[0]["payload"]["checks"]
        self.assertCountEqual([r["identity"] for r in partial["refused"]], ["stock_2024", "stock_2025:opening"])
        self.assertEqual([c["identities"] for c in partial["components"]], [["stock_2025"]])

    def test_comparative_columns_share_keys_with_exact_period_binding(self):
        root = workspace("comparative")
        definitions = 'schema = "fmine.table-identities.v1"\nissuer = "table_test"\n'
        header = 'schema = "fmine.transcriptions.v1"\nissuer = "table_test"\n'
        rows = []
        for year, values in ((2024, (100, 60, 40)), (2025, (85, 80, 5))):
            period = f"{year}FY"
            identity = f"balance_{year}"
            definitions += (
                f'\n[[identity]]\nid = "{identity}"\ndoc = "{FILE}"\nfamily = "balances"\n'
                f'kind = "sum"\ntotal = "total"\ntotal_period = "{period}"\n'
                'unit = "koz"\nbasis = "100%"\nconstruction = "rounded_once"\nconvention = "closed"\n'
            )
            for quantity in ("left", "right"):
                definitions += (
                    f'\n[[term]]\nidentity = "{identity}"\nquantity = "{quantity}"\n'
                    f'period = "{period}"\nsign = 1\nrole = "member"\n'
                )
            for quantity, value in zip(("total", "left", "right"), values, strict=True):
                for reader in ("reader_a", "reader_b"):
                    row = (
                        f'\n[[entry]]\ndoc = "{FILE}"\ndoc_sha256 = "{digest(DOCUMENT)}"\npage = 1\n'
                        f'table = "Balances"\nrow = "{quantity}"\ncol = "{period}"\n'
                        f'token = "{value}"\nquantity = "{quantity}"\nunit = "koz"\nbasis = "100%"\n'
                        f'period = "{period}"\nreader = "{reader}"\n'
                    )
                    rows.append((period, quantity, reader, row))
        (root / DEFINITIONS).write_text(definitions, encoding="utf-8")
        transcript = root / "registries/transcriptions/table_test.toml"

        def write_rows(transform=None):
            entries = [row[-1] if transform is None else transform(*row) for row in rows]
            transcript.write_text(
                header + "".join(entries), encoding="utf-8"
            )

        write_rows()
        result, _ = successful(root)
        checks = result["payload"]["checks"]
        self.assertEqual(checks["refused"], [])
        self.assertEqual(len(checks["components"]), 2)
        by_identity = {tuple(component["identities"]): component for component in checks["components"]}
        sources = {cell["source"]["locator"]: cell["source"] for cell in checks["cells"]}
        for year, tokens in ((2024, ("100", "60", "40")), (2025, ("85", "80", "5"))):
            component = by_identity[(f"balance_{year}",)]
            self.assertEqual(component["verdict"], "feasible")
            self.assertTrue(component["checked"])
            self.assertEqual(len(component["cells"]), 3)
            selected = [sources[locator] for locator in component["cells"]]
            self.assertEqual({cell["period"] for cell in selected}, {f"{year}FY"})
            self.assertEqual(
                {cell["quantity"]: cell["token"] for cell in selected},
                dict(zip(("total", "left", "right"), tokens, strict=True)),
            )

        # With the current total absent, a comparative reading using the same key cannot substitute.
        write_rows(lambda period, key, _, row: "" if (period, key) == ("2025FY", "total") else row)
        missing, _ = successful(root)
        report = missing["payload"]["checks"]
        self.assertEqual(len(report["components"]), 1)
        self.assertEqual([r["identity"] for r in report["refused"]], ["balance_2025"])

        def disagree(period, key, reader, row):
            if (period, key, reader) == ("2025FY", "total", "reader_b"):
                return row.replace('period = "2025FY"', 'period = "2026FY"')
            return row

        write_rows(disagree)
        assert_refusal(root, "FMINE-REF-202", 3)
        write_rows()
        (root / "documents" / FILE).write_bytes(b"!" + DOCUMENT[1:])
        assert_refusal(root, "FMINE-REF-505", 8)

    def test_registered_pdf_rollforward_and_explicit_multiyear_membership_are_solved(self):
        root = workspace("positive")
        envelope, _ = successful(root)
        text = compact(envelope["payload"])
        self.assertIn('"schema":"fmine.pdf-table-check.v1"', text)
        self.assertEqual(text.count('"verdict":"feasible"'), 2, text)
        self.assertEqual(text.count('"verdict":"feasible","checked":true'), 2)
        self.assertEqual(envelope["payload"]["checks"]["refused"], [])
        for expected in (
            "reserve_rollforward", "multi_year", "roll_forward", "2023-2025",
            "2023FY", "2024FY", "2025FY", "reader_a", "reader_b",
            "Invented.pdf:p1:Invented reserves:closing/2025FY", "(20)", "(5)",
        ):
            self.assertIn(expected, text)
        self.assertIn(digest(DOCUMENT), text)
        self.assertIn(f'"definitions_sha256":"{digest((root / DEFINITIONS).read_bytes())}"', text)
        self.assertIn('"gate_eligible":false', text)
        workbook, raw = invoke(root, arguments=["check", "tables", "--issuer", "table_test"])
        self.assertEqual(workbook["exit_code"], 5, raw)
        self.assertIn("Unused.xlsx", raw)

    def test_fy2024_gold_uses_each_signed_movement_in_its_year_and_total(self):
        root = workspace("gold-history")
        recipe = Path(__file__).resolve().parents[3] / "repro/barrick/fy2024_gold_roll_forward.toml"
        (root / DEFINITIONS).write_bytes(recipe.read_bytes())
        filename = "Barrick_Q4_2024_MD-A.pdf"
        (root / "documents" / filename).write_bytes(DOCUMENT)
        sources = root / "registries/sources"
        source = (sources / "table_test.toml").read_text().replace(FILE, filename)
        source = source.replace('issuer = "table_test"', 'issuer = "barrick"')
        source = source.replace('kind = "aif"', 'kind = "mda"').replace("pages = 1", "pages = 77")
        (sources / "barrick.toml").write_text(source, encoding="utf-8")
        rows = [
            ("rr_gold_pp_2019", 2019, 100),
            ("rr_gold_ad_2020", 2020, -1),
            ("rr_gold_ad_2021", 2021, -2),
            ("rr_gold_ad_total_2019_2024", "2019-2024", -3),
            ("fy24_gold_depletion_total", "2019-2024", -30),
            ("fy24_gold_net_total", "2019-2024", 49),
        ]
        for year, close, depletion, net in (
            (2020, 98, -4, 3), (2021, 101, -5, 10), (2022, 105, -6, 10),
            (2023, 110, -7, 12), (2024, 116, -8, 14),
        ):
            rows.extend(((f"rr_gold_pp_{year}", year, close),
                         (f"fy24_gold_depletion_{year}", year, depletion),
                         (f"fy24_gold_net_{year}", year, net)))
        readings = ['schema = "fmine.transcriptions.v1"\nissuer = "barrick"\n']
        for key, period, value in rows:
            token = f"({-value}.00)" if value < 0 else f"{value}.00"
            for reader in ("reader_a", "reader_b"):
                readings.append(
                    f'\n[[entry]]\ndoc = "{filename}"\ndoc_sha256 = "{digest(DOCUMENT)}"\npage = 77\n'
                    f'table = "Invented balances"\nrow = "{key}"\ncol = "{period}"\n'
                    f'token = "{token}"\nquantity = "{key}"\nunit = "Moz"\nbasis = "attributable_gold"\n'
                    f'period = "{period}"\nreader = "{reader}"\n'
                )
        registry = root / "registries/transcriptions/barrick.toml"
        args = ["check", "tables", "--issuer", "barrick", "--definitions", DEFINITIONS]
        registry.write_text("".join(readings), encoding="utf-8")
        report, raw = invoke(root, arguments=args)
        self.assertEqual(report["exit_code"], 0, raw)
        checks = report["payload"]["checks"]
        component, = checks["components"]
        self.assertEqual((component["verdict"], component["checked"]), ("feasible", True))
        self.assertEqual((len(checks["cells"]), len(component["identities"]), checks["refused"]), (21, 8, []))
        # Remove only the second reading of the last movement. Both dependent checks must refuse.
        registry.write_text("".join(readings[:-1]), encoding="utf-8")
        pending, raw = invoke(root, arguments=args)
        self.assertEqual(pending["exit_code"], 0, raw)
        checks = pending["payload"]["checks"]
        self.assertCountEqual([r["identity"] for r in checks["refused"]], ["gold_balance_2024", "gold_net_total"])
        self.assertEqual(sum(len(c["identities"]) for c in checks["components"] if c["checked"]), 6)

    def test_e698_declarations_keep_a_single_reader_adjustment_local_to_its_filing(self):
        root = workspace("e698-operands")
        definitions = Path(__file__).resolve().parents[3] / "repro/barrick/e698_roll_forwards.toml"
        declaration = definitions.read_bytes()
        (root / DEFINITIONS).write_bytes(declaration)
        source_registry = root / "registries/sources"
        source = (source_registry / "table_test.toml").read_text().replace(
            'issuer = "table_test"', 'issuer = "barrick"', 1
        )
        transcripts = ['schema = "fmine.transcriptions.v1"\nissuer = "barrick"\n']
        second_adjustment = None
        prices = {}
        for filename, kind, page, adjustment in (
            ("Fourmile_Feb2026.pdf", "investor_deck", 14, "(10)"),
            ("Barrick_Q4_2025_MD-A.pdf", "mda", 71, "10"),
        ):
            contents = f"%PDF-1.7 invented test bytes for {filename}".encode()
            (root / "documents" / filename).write_bytes(contents)
            sha = digest(contents)
            prices[kind] = "".join(
                f'\n[[entry]]\ndoc = "{filename}"\ndoc_sha256 = "{sha}"\npage = {page}\n'
                'table = "Invented reserve bridge"\nrow = "gold price"\ncol = "2025"\n'
                'token = "$1,600"\nquantity = "rr_gold_price_2025"\nunit = "usd_per_oz"\n'
                f'basis = "reserve_prices"\nperiod = "2025"\nreader = "{reader}"\n'
                for reader in ("reader_a", "reader_b")
            )
            source += (
                f'\n[[document]]\nfile = "{filename}"\ndir = "documents"\nkind = "{kind}"\n'
                f'url = "https://example.invalid/{filename}"\nurl_basis = "W1 table"\n'
                'published_at = "2026-02-01"\npublished_at_basis = "FACT: synthetic fixture date"\n'
                f'pages = {page}\nbytes = {len(contents)}\nsha256 = "{sha}"\n'
            )
            adjustment_key = "ad_reduction_2025" if kind == "mda" else "ad_2025"
            rows = (
                ("pp_2024", "100", "2024", "attributable_gold", page),
                ("pp_2025", "80", "2025", "attributable_gold", page),
                ("depletion_2025", "(18)", "2025", "attributable_gold_ex_ad", page),
                ("net_2025", "8", "2025", "attributable_gold_ex_ad", page),
                (adjustment_key, adjustment, "2025", "attributable_gold", 19 if kind == "mda" else page),
            )
            for key, token, period, basis, locator_page in rows:
                for reader in ("reader_a", "reader_b"):
                    entry = (
                        f'\n[[entry]]\ndoc = "{filename}"\ndoc_sha256 = "{sha}"\npage = {locator_page}\n'
                        f'table = "Invented reserve bridge"\nrow = "{key}"\ncol = "{period}"\n'
                        f'token = "{token}"\nquantity = "rr_gold_{key}"\nunit = "Moz"\n'
                        f'basis = "{basis}"\nperiod = "{period}"\nreader = "{reader}"\n'
                    )
                    if kind == "mda" and key == adjustment_key and reader == "reader_b":
                        second_adjustment = entry
                    else:
                        transcripts.append(entry)
        (source_registry / "barrick.toml").write_text(source, encoding="utf-8")
        transcription = root / "registries/transcriptions/barrick.toml"
        transcription.write_text("".join(transcripts), encoding="utf-8")
        arguments = ["check", "tables", "--issuer", "barrick", "--definitions", DEFINITIONS]

        pending, raw = invoke(root, arguments=arguments)
        self.assertEqual((pending["exit_code"], pending["refusal"]), (0, None), raw)
        payload = pending["payload"]
        self.assertEqual(payload["definitions_sha256"], digest(declaration))
        self.assertTrue(payload["source_bytes_verified"])
        checks = payload["checks"]
        fourmile, = checks["components"]
        self.assertEqual(fourmile["identities"], ["e698_fourmile_gold_balance"])
        self.assertEqual((fourmile["verdict"], fourmile["checked"]), ("feasible", True))
        refusal, = checks["refused"]
        self.assertEqual(refusal["identity"], "e698_fy2025_mda_gold_balance")
        self.assertIn("no agreed reading for quantity rr_gold_ad_reduction_2025", refusal["reason"])
        self.assertEqual(payload["pdf_tables"], [
            {"scope": "identity", "identities": fourmile["identities"], "state": "i",
             "label": "consistent", "reason": None},
            {"scope": "identity", "identities": [refusal["identity"]], "state": "v",
             "label": "refused", "reason": refusal["reason"]},
        ])
        reading, = payload["pending_readings"]
        self.assertIn("Barrick_Q4_2025_MD-A.pdf:p19:", reading["locator"])
        self.assertEqual(reading["reader"], "reader_a")

        self.assertIsNotNone(second_adjustment)
        with transcription.open("a", encoding="utf-8") as stream:
            stream.write(second_adjustment)
        agreed, raw = invoke(root, arguments=arguments)
        self.assertEqual((agreed["exit_code"], agreed["refusal"]), (0, None), raw)
        payload = agreed["payload"]
        checks = payload["checks"]
        self.assertEqual(payload["pending_readings"], [])
        self.assertEqual(checks["refused"], [])
        self.assertEqual([(row["identities"], row["state"]) for row in payload["pdf_tables"]],
                         [(["e698_fourmile_gold_balance"], "i"), (["e698_fy2025_mda_gold_balance"], "i")])
        readings = [cell["source"] for cell in checks["cells"]]
        adjustments = {
            (reading["doc"], reading["quantity"], reading["token"])
            for reading in readings
            if reading["quantity"].startswith("rr_gold_ad_")
        }
        self.assertEqual(
            adjustments,
            {
                ("Barrick_Q4_2025_MD-A.pdf", "rr_gold_ad_reduction_2025", "10"),
                ("Fourmile_Feb2026.pdf", "rr_gold_ad_2025", "(10)"),
            },
        )
        self.assertIn(fourmile, checks["components"])
        self.assertEqual(
            [(c["identities"], c["verdict"], c["checked"]) for c in checks["components"]],
            [
                (["e698_fourmile_gold_balance"], "feasible", True),
                (["e698_fy2025_mda_gold_balance"], "feasible", True),
            ],
        )

        # A missing filed price prevents selection even when the deck and both balances are usable.
        with transcription.open("a", encoding="utf-8") as stream:
            stream.write(prices["investor_deck"])
        partial, raw = invoke(root, arguments=arguments)
        self.assertEqual(partial["payload"]["checks"], checks, raw)
        register = partial["payload"]["issuer_reserves"]
        self.assertEqual(len(register["rows"]), 2)
        self.assertEqual(len(register["refused"]), 2)
        self.assertTrue(all("rr_gold_price_2025" in r["reason"] for r in register["refused"]))
        self.assertEqual([(s["status"], s["current_id"]) for s in register["selections"]],
                         [("latest_unavailable", None)] * 2)
        with transcription.open("a", encoding="utf-8") as stream:
            stream.write(prices["mda"])
        complete, raw = invoke(root, arguments=arguments)
        register = complete["payload"]["issuer_reserves"]
        self.assertEqual(len(register["rows"]), 4, raw)
        self.assertEqual([s["current_id"] for s in register["selections"]],
                         ["e698_filed_depletion", "e698_filed_net"])
        self.assertEqual([c["status"] for c in register["comparisons"]], ["unchanged"] * 2)

        # No conversion from stocks, project totals or a different period/unit into an ex-A&D movement.
        original = declaration.decode()
        identities, sep, rows = original.partition("[[reserve_row]]")
        for old, new in [('item = "depletion"', 'item = "closing"'),
                         ('ownership = "issuer_attributable"', 'ownership = "full"'),
                         ('period = "2025"', 'period = "2025FY"'),
                         ('unit = "Moz"', 'unit = "moz"'),
                         ('metal = "gold"', 'metal = "copper"')]:
            with self.subTest(invalid=new):
                (root / DEFINITIONS).write_text(identities + sep + rows.replace(old, new, 1))
                rejected, raw = invoke(root, arguments=arguments)
                self.assertEqual(rejected["exit_code"], 3, raw)
                self.assertIn("reserve row e698_filed_depletion", rejected["refusal"]["what"])

    def test_rollforward_and_cumulative_sum_bind_repeated_keys_by_period(self):
        root = workspace("period-operands")
        definitions_path = root / DEFINITIONS
        transcript = root / "registries/transcriptions/table_test.toml"

        def shared_keys(text):
            for alias in ("opening", "closing"):
                for field in ("quantity", "total", "row"):
                    text = text.replace(f'{field} = "{alias}"', f'{field} = "reserves"')
            for year in (2023, 2024, 2025):
                text = text.replace(f'"year_{year}"', '"annual_change"')
            return text

        definitions = shared_keys(definitions_path.read_text())
        definitions_path.write_text(definitions)
        transcript.write_text(shared_keys(transcript.read_text()))
        envelope, _ = successful(root)
        report = envelope["payload"]["checks"]
        self.assertEqual(report["refused"], [])
        self.assertEqual(len(report["components"]), 2)
        for component in report["components"]:
            self.assertEqual((component["verdict"], component["checked"]), ("feasible", True))
        self.assertEqual(
            {(source["quantity"], source["period"]): source["token"]
             for source in (cell["source"] for cell in report["cells"])
             if source["quantity"] in {"reserves", "annual_change"}},
            {("reserves", "2024FY"): "100", ("reserves", "2025FY"): "85",
             ("annual_change", "2023FY"): "5", ("annual_change", "2024FY"): "7",
             ("annual_change", "2025FY"): "8"},
        )
        head, *terms = definitions.split("\n[[term]]\n")
        definitions_path.write_text("\n[[term]]\n".join([head, *reversed(terms)]))
        reordered, _ = successful(root)
        self.assertEqual(reordered["payload"]["checks"], report)

        definitions_path.write_text(definitions.replace(
            'quantity = "reserves"\nperiod = "2024FY"',
            'quantity = "reserves"\nperiod = "2025FY"',
        ))
        duplicate, raw = invoke(root)
        self.assertEqual((duplicate["exit_code"], duplicate["refusal"]["code"]), (3, "FMINE-REF-202"), raw)
        self.assertIn("unique quantity/period", duplicate["refusal"]["what"])

    def test_quoted_rate_single_use_is_scoped_to_its_period(self):
        root = cost_rate_workspace()
        definitions_path = root / DEFINITIONS
        transcript = root / "registries/transcriptions/table_test.toml"
        definitions_header, definition = definitions_path.read_text().split("[[identity]]", 1)
        earlier = definition.replace('"cost_rate"', '"earlier_cost_rate"').replace("2025FY", "2024FY")
        definitions_path.write_text(definitions_header + "[[identity]]" + definition + "[[identity]]" + earlier)
        header, readings = transcript.read_text().split("[[entry]]", 1)
        transcript.write_text(header + "[[entry]]" + readings + "[[entry]]" + readings.replace("2025FY", "2024FY"))
        envelope, _ = successful(root)
        report = envelope["payload"]["checks"]
        self.assertEqual(report["refused"], [])
        self.assertEqual(
            [(c["identities"], c["verdict"], c["checked"]) for c in report["components"]],
            [(["cost_rate"], "feasible", True), (["earlier_cost_rate"], "feasible", True)],
        )
        definitions_path.write_text(
            definitions_header + "[[identity]]" + definition + "[[identity]]"
            + earlier.replace("2024FY", "2025FY")
        )
        duplicate, raw = invoke(root)
        self.assertEqual((duplicate["exit_code"], duplicate["refusal"]["code"]), (3, "FMINE-REF-202"), raw)
        self.assertIn("shared-rate bilinear checks are unsupported", duplicate["refusal"]["what"])

    def test_target_pack_keeps_checked_table_conflicts_and_source_refusals(self):
        root = workspace("target-resource")
        pack = root / "pack"
        pack.mkdir()
        args = ["screen", "target", "--docs", "pack"]
        positive, _ = successful(root)
        (pack / "a-feasible.toml").write_bytes((root / DEFINITIONS).read_bytes())
        write_definitions(root, 1)
        conflict, _ = successful(root)
        self.assertTrue(any(row["verdict"] == "infeasible" and row["checked"]
                            and row["certificate_digest"] for row in conflict["payload"]["checks"]["components"]))
        (pack / "b-conflict.toml").write_bytes((root / DEFINITIONS).read_bytes())
        synthetic = Path(__file__).parents[3] / "tests/exploration/developer_npv.toml"
        (pack / "c-valuation.toml").write_bytes(synthetic.read_bytes())
        combined, raw = invoke(root, arguments=args)
        self.assertEqual((combined["exit_code"], combined["payload"]["screened"], combined["payload"]["refused"]), (0, 3, 0), raw)
        rows = combined["payload"]["documents"]
        self.assertEqual([row["file"] for row in rows], ["a-feasible.toml", "b-conflict.toml", "c-valuation.toml"])
        for row, original in zip(rows[:2], (positive, conflict), strict=True):
            self.assertEqual(row["result"], original)
            self.assertEqual(row["source"]["sha256"], original["payload"]["definitions_sha256"])
        self.assertEqual(rows[2]["result"]["verb"], "check developer-npv")
        self.assertEqual(invoke(root, arguments=args)[1], raw)

        (root / "documents" / FILE).write_bytes(b"!" + DOCUMENT[1:])
        refused, raw = invoke(root, arguments=args)
        self.assertEqual((refused["exit_code"], refused["payload"]["screened"], refused["payload"]["refused"]), (8, 1, 2), raw)
        rows = refused["payload"]["documents"]
        for row in rows[:2]:
            self.assertEqual(row["result"]["refusal"]["code"], "FMINE-REF-505")
            self.assertIn(FILE, row["result"]["refusal"]["what"])
            self.assertIsNone(row["result"]["payload"])
        self.assertEqual(rows[2]["result"]["status"], "ok")
        markdown = binary(root, args, "markdown")
        self.assertEqual(markdown.returncode, 8)
        self.assertIn("1 of 3 worksheets screened. 2 refused.", markdown.stdout)
        self.assertIn("Developer NPV replay", markdown.stdout)
        registry = root / "registries/sources/table_test.toml"
        registry.write_text(registry.read_text().replace('dir = "documents"', 'dir = "absent"'), encoding="utf-8")
        absent, _ = invoke(root, arguments=args)
        self.assertEqual((absent["exit_code"], absent["refusal"]["code"]), (5, "FMINE-REF-506"))
        self.assertIn(FILE, absent["refusal"]["what"])
        self.assertEqual((absent["payload"]["screened"], absent["payload"]["refused"]), (1, 2))

    def test_target_pack_table_cut_excludes_a_later_revision(self):
        root = workspace("target-table-cut")
        pack = root / "pack"
        pack.mkdir()
        registry = root / "registries/sources/table_test.toml"
        transcriptions = root / "registries/transcriptions/table_test.toml"
        later = "Revised.pdf"
        revised_bytes = DOCUMENT + b" revised synthetic reserve reading"
        (root / "documents" / later).write_bytes(revised_bytes)
        header, document = registry.read_text().split("\n[[document]]", 1)
        revised = (document.replace(FILE, later).replace("2026-02-01", "2026-03-01")
                   .replace(f"bytes = {len(DOCUMENT)}", f"bytes = {len(revised_bytes)}")
                   .replace(digest(DOCUMENT), digest(revised_bytes)))
        registry.write_text(header + "\n[[document]]" + document + "\n[[document]]" + revised, encoding="utf-8")
        readings = transcriptions.read_text()
        _, cells = readings.split("\n[[entry]]", 1)
        revised_cells = (cells.replace(FILE, later).replace(digest(DOCUMENT), digest(revised_bytes))
                         .replace('token = "85"', 'token = "75"'))
        transcriptions.write_text(readings + "\n[[entry]]" + revised_cells, encoding="utf-8")
        definitions = (root / DEFINITIONS).read_text()
        (pack / "a-original.toml").write_text(definitions, encoding="utf-8")
        (pack / "b-revised.toml").write_text(definitions.replace(FILE, later), encoding="utf-8")
        synthetic = Path(__file__).parents[3] / "tests/exploration/developer_npv.toml"
        (pack / "c-valuation.toml").write_bytes(synthetic.read_bytes())
        args = ["screen", "target", "--docs", "pack"]

        retrospective, _ = invoke(root, arguments=args)
        self.assertEqual((retrospective["exit_code"], retrospective["payload"]["screened"]), (0, 3))
        self.assertNotIn("table_as_of", retrospective["payload"])
        revised_report = retrospective["payload"]["documents"][1]["result"]["payload"]
        self.assertTrue(any(row["verdict"] == "infeasible" and row["checked"]
                            for row in revised_report["checks"]["components"]))

        early_args = ["screen", "target", "--table-as-of", "2026-02-01", "--docs", "pack"]
        early, raw = invoke(root, arguments=early_args)
        self.assertEqual((early["exit_code"], early["payload"]["screened"], early["payload"]["refused"]), (3, 2, 1), raw)
        self.assertEqual(early["payload"]["table_as_of"], "2026-02-01")
        old, excluded, valuation = [row["result"] for row in early["payload"]["documents"]]
        direct, _ = invoke(root, ["--as-of", "2026-02-01"])
        self.assertEqual(old, direct)
        self.assertEqual(excluded["refusal"]["code"], "FMINE-REF-202")
        self.assertIn("Revised.pdf (published 2026-03-01)", excluded["refusal"]["what"])
        self.assertIsNone(excluded["payload"])
        self.assertEqual(valuation, retrospective["payload"]["documents"][2]["result"])
        markdown = binary(root, early_args, "markdown")
        self.assertEqual(markdown.returncode, 3)
        self.assertIn("Table publication cut `2026-02-01` applies to registered table documents only.", markdown.stdout)

        boundary, _ = invoke(root, arguments=[*args, "--table-as-of", "2026-03-01"])
        self.assertEqual((boundary["exit_code"], boundary["payload"]["screened"]), (0, 3))
        self.assertEqual(boundary["payload"]["documents"][1]["result"]["payload"]["as_of"], "2026-03-01")
        for options in (["--table-as-of", "2026-02-29"], ["--table-as-of", "2026-02-01T00:00:00Z"],
                        ["--table-as-of"], ["--table-as-of", "2026-02-01", "--table-as-of", "2026-03-01"],
                        ["--docs", "pack"]):
            with self.subTest(options=options):
                invalid, _ = invoke(root, arguments=[*args, *options])
                self.assertEqual((invalid["exit_code"], invalid["status"]), (2, "usage_error"))

    def test_declared_sign_changes_finding_and_digest_without_changing_source_bytes(self):
        root = workspace("signed")
        positive, _ = successful(root)
        # Changing the sign of raw (5) changes 100 - 20 + 5 = 85 into 100 - 20 - 5 = 75.
        write_definitions(root, 1)
        conflict, _ = successful(root)
        text = compact(conflict["payload"])
        self.assertEqual(text.count('"verdict":"infeasible"'), 1, text)
        self.assertEqual(text.count('"verdict":"feasible"'), 1)
        self.assertIn("certificate_digest", text)
        self.assertIn('"verdict":"infeasible","checked":true', text)
        self.assertIn('"certificate_digest":"', text)
        self.assertIn('"blame":{"status":"blamed"', text)
        self.assertEqual({tuple(r["identities"]): r["state"] for r in conflict["payload"]["pdf_tables"]},
                         {("reserve_rollforward",): "iii", ("multi_year",): "i"})
        rendered = binary(root, BASE, "markdown")
        self.assertEqual(rendered.returncode, 0, rendered.stderr)
        self.assertIn("(iii) issuer discrepancy", rendered.stdout)
        self.assertIn("(i) consistent", rendered.stdout)
        self.assertNotEqual(positive["payload"], conflict["payload"])
        self.assertNotEqual(report_digest(positive["payload"]), report_digest(conflict["payload"]))
        self.assertNotEqual(positive["payload"]["digest"], conflict["payload"]["digest"])
        self.assertEqual((root / "documents" / FILE).read_bytes(), DOCUMENT)
        for field in ('"corrected":', '"best":', '"fix":'):
            self.assertNotIn(field, text)
        write_readings(root, "closing75")
        changed, _ = successful(root)
        self.assertEqual(compact(changed["payload"]).count('"verdict":"feasible"'), 2)
        self.assertNotEqual(conflict["payload"], changed["payload"])
        self.assertNotEqual(report_digest(conflict["payload"]), report_digest(changed["payload"]))
        self.assertNotEqual(conflict["payload"]["digest"], changed["payload"]["digest"])

    def test_sign_trial_closing_only_one_equation_retains_the_joint_conflict(self):
        root = workspace("opposing-gaps")
        write_definitions(root, 1)
        # Invented balance 100 - 20 - 5 versus 85. The same -5 already closes 5 + 7 - 5 = 7.
        path = root / DEFINITIONS
        path.write_text(path.read_text().replace('quantity = "year_2025"', 'quantity = "net_change"'))
        path = root / "registries/transcriptions/table_test.toml"
        path.write_text(path.read_text().replace('token = "20"\nquantity = "total"',
                                                'token = "7"\nquantity = "total"'))
        envelope, _ = successful(root)
        payload = envelope["payload"]
        component, = payload["checks"]["components"]
        self.assertEqual((component["verdict"], payload["pdf_tables"][0]["state"]), ("infeasible", "iii"))
        self.assertNotIn("movement_sign_flip_witnesses", component)
        trial, = component["movement_sign_conflicts"]
        self.assertTrue(trial["checked"] and trial["certificate"])
        source, = [c["source"] for c in payload["checks"]["cells"] if c["source"]["locator"] == trial["locator"]]
        self.assertEqual((source["token"], trial["hypothetical_printed"]), ("(5)", {"num": "5", "den": "1"}))
        def q(n):
            return {"num": str(n), "den": "1"}

        self.assertEqual(trial["gaps"], [
            {"identity": "multi_year", "printed_gap": q(0), "hypothetical_gap": q(10)},
            {"identity": "reserve_rollforward", "printed_gap": q(-10), "hypothetical_gap": q(0)},
        ])
        rendered = binary(root, BASE, "markdown")
        self.assertEqual(rendered.returncode, 0, rendered.stderr)
        self.assertIn("still fails the joint check", rendered.stdout)
        self.assertIn("printed gap -10 · hypothetical gap 0", rendered.stdout)
        self.assertIn("printed gap 0 · hypothetical gap 10", rendered.stdout)
        self.assertNotIn("admits a checked witness", rendered.stdout)

    def test_missing_and_single_reader_operands_remain_refused_identity_members(self):
        root = workspace("missing")
        for mode in ("missing_opening", "pending_opening"):
            with self.subTest(mode=mode):
                write_readings(root, mode)
                envelope, _ = successful(root)
                text = compact(envelope["payload"])
                self.assertIn('"identity":"reserve_rollforward"', text)
                self.assertIn("opening", text)
                self.assertEqual(
                    [row["identity"] for row in envelope["payload"]["checks"]["refused"]],
                    ["reserve_rollforward"],
                )
                self.assertEqual(text.count('"verdict":"feasible"'), 1, text)
                self.assertIn("multi_year", text)
                output = binary(root, BASE, "markdown")
                self.assertEqual(output.returncode, 0, output.stderr)
                for expected in (
                    "Evidence retained for unresolved identities",
                    "Invented.pdf:p1:Invented reserves:closing/2025FY", digest(DOCUMENT),
                ):
                    self.assertIn(expected, output.stdout)

    def test_altered_and_missing_pdf_bytes_refuse_before_any_certified_result(self):
        root = workspace("bytes")
        path = root / "documents" / FILE
        altered = bytearray(DOCUMENT)
        altered[0] ^= 1
        path.write_bytes(altered)
        assert_refusal(root, "FMINE-REF-505", 8)
        path.write_bytes(DOCUMENT)
        held = root / "documents/Invented.held"
        path.rename(held)
        assert_refusal(root, "FMINE-REF-506", 5)
        held.rename(path)
        successful(root)

    def test_declared_pdf_bytes_are_required_even_before_any_readings_exist(self):
        root = workspace("unread-document")
        (root / "registries/transcriptions/table_test.toml").write_text(
            'schema = "fmine.transcriptions.v1"\nissuer = "table_test"\n', encoding="utf-8"
        )
        path = root / "documents" / FILE
        held = root / "documents/Unread.held"
        path.rename(held)
        assert_refusal(root, "FMINE-REF-506", 5)
        held.rename(path)
        envelope, _ = successful(root)
        text = compact(envelope["payload"])
        self.assertIn('"components":[]', text)
        for identity in ("reserve_rollforward", "multi_year"):
            self.assertIn(f'"identity":"{identity}"', text)
        self.assertNotIn('"checked":true', text)

    def test_conflicting_reader_never_becomes_a_solver_operand(self):
        root = workspace("readers")
        write_readings(root, "conflicting_opening")
        assert_refusal(root, "FMINE-REF-202", 3)
        write_readings(root)
        successful(root)

    def test_exact_binary_json_markdown_and_reruns_keep_citations_and_authority_boundaries(self):
        root = workspace("binary")
        envelope, expected = successful(root)
        self.assertEqual(expected, successful(root)[1])
        for name in (
            "reserve_disclosure_claim", "execution_authorized", "geotechnical_signoff",
            "regulatory_compliance_claim",
        ):
            self.assertIs(envelope["flags"][name], False)
        json_output = binary(root, BASE, "json")
        self.assertEqual(json_output.returncode, 0)
        self.assertEqual(json_output.stdout, expected)
        markdown = binary(root, BASE, "markdown")
        self.assertEqual(markdown.returncode, 0)
        self.assertEqual(markdown.stdout, binary(root, BASE, "markdown").stdout)
        for expected_text in (
            FILE, digest(DOCUMENT), "2023-2025", "Signed members (period, role)",
            "-1 × net\\_change (2025FY, move)", "rounded\\_once / closed",
        ):
            self.assertIn(expected_text, markdown.stdout)

    def test_definitions_selectors_and_unknown_flags_are_usage_errors(self):
        root = workspace("grammar")
        for extra in (
            ["--through", "2025Q4"], ["--synthetic"], ["--fix"],
            ["--as-of", "2026-02-01T00:00:00Z"], ["--definitions", DEFINITIONS],
        ):
            with self.subTest(extra=extra):
                envelope, raw = invoke(root, extra)
                self.assertEqual(envelope["exit_code"], 2, raw)
                self.assertIsNone(envelope["refusal"])
        for args in (
            ["check", "tables", "--definitions", DEFINITIONS],
            ["check", "tables", "--issuer", "not_registered"],
        ):
            envelope, raw = invoke(root, arguments=args)
            self.assertEqual(envelope["exit_code"], 2, raw)

    def test_publication_cut_checks_every_declared_document_and_preserves_arithmetic(self):
        root = workspace("evidence-cut")
        retrospective, _ = successful(root)
        admitted, raw = invoke(root, ["--as-of", "2026-02-01"])
        self.assertEqual(admitted["exit_code"], 0, raw)
        self.assertEqual(admitted["payload"]["as_of"], "2026-02-01")
        self.assertTrue(admitted["payload"]["source_bytes_verified"])
        self.assertEqual(admitted["payload"]["checks"], retrospective["payload"]["checks"])
        self.assertNotEqual(admitted["payload"]["digest"], retrospective["payload"]["digest"])
        self.assertEqual([row["file"] for row in admitted["payload"]["checked_documents"]], [FILE])
        unavailable, raw = invoke(root, ["--as-of", "2026-01-31"])
        self.assertEqual((unavailable["exit_code"], unavailable["refusal"]["code"]),
                         (3, "FMINE-REF-202"), raw)
        self.assertIn(FILE, unavailable["refusal"]["what"])
        self.assertIsNone(unavailable["payload"])


class CostRateScenarios(unittest.TestCase):
    def test_cost_bridge_native_scales_close_exactly_and_keep_source_evidence(self):
        def rational(value):
            return Fraction(int(value["num"]), int(value["den"]))

        for copper in (True, False):
            with self.subTest(copper=copper):
                root = cost_bridge_workspace(copper)
                args = ["--cost-bridge", "before,after", "--as-of", "2026-02-01"]
                envelope, raw = invoke(root, args)
                self.assertEqual(envelope["exit_code"], 0, raw)
                report = envelope["payload"]["cost_bridge"]
                self.assertEqual(report["schema"], "fmine.pdf-cost-bridge.v1")
                scale = 1 if copper else 1000
                bars = {bar["id"]: bar for bar in report["bars"]}
                # Independent average of the two possible cost/sales update orders.
                cost_effect = scale * (Fraction(120 - 100, 50) + Fraction(120 - 100, 40)) / 2
                volume_effect = scale * (100 + 120) * (Fraction(1, 40) - Fraction(1, 50)) / 2
                self.assertEqual(rational(bars["cost"]["point"]), cost_effect)
                self.assertEqual(rational(bars["sales_volume"]["point"]), volume_effect)
                self.assertEqual(cost_effect + volume_effect, rational(report["recomputed_change"]["point"]))
                self.assertEqual(rational(report["printed_rate_gap_change"]["point"]), 0)
                for bar in bars.values():
                    self.assertLessEqual(rational(bar["interval"]["lo"]), rational(bar["point"]))
                    self.assertGreaterEqual(rational(bar["interval"]["hi"]), rational(bar["point"]))
                    self.assertFalse(bar["sign_not_determined"])
                    self.assertTrue(bar["in"])
                self.assertEqual(report["denominator_unit"], "Mlb" if copper else "koz")
                self.assertEqual(raw, invoke(root, args)[1])
                self.assertIn("Cost_before.pdf", raw)
                self.assertIn("Cost_after.pdf", raw)
                for name in ("before", "after"):
                    self.assertIn(digest((root / "documents" / f"Cost_{name}.pdf").read_bytes()), raw)
                ordinary, _ = successful(root)
                self.assertNotIn("cost_bridge", ordinary["payload"])
                self.assertEqual(ordinary["payload"]["checks"], envelope["payload"]["checks"])
                markdown = binary(root, [*BASE, *args], "markdown")
                self.assertEqual(markdown.returncode, 0, markdown.stderr)
                self.assertIn("Cost_before.pdf", markdown.stdout)
                self.assertIn("Cost_after.pdf", markdown.stdout)
                self.assertIn("sales", markdown.stdout.lower())

    def test_cost_bridge_refuses_incompatible_or_incomplete_evidence(self):
        for mode, code in (("changed_share", "FMINE-REF-105"), ("unknown_basis", "FMINE-REF-105"),
                           ("zero_sold", "FMINE-REF-208"), ("conflicting_rate", "FMINE-REF-104"),
                           ("pending_cost", "FMINE-REF-208")):
            with self.subTest(mode=mode):
                envelope, raw = invoke(cost_bridge_workspace(mode=mode), ["--cost-bridge", "before,after"])
                self.assertNotEqual(envelope["exit_code"], 0, raw)
                self.assertIsNotNone(envelope["refusal"], raw)
                self.assertEqual(envelope["refusal"]["code"], code, raw)
                self.assertIsNone(envelope["payload"], raw)

    def test_cost_bridge_keeps_publication_cuts_and_source_hashes_mandatory(self):
        root = cost_bridge_workspace()
        envelope, raw = invoke(root, ["--cost-bridge", "before,after", "--as-of", "2026-01-31"])
        self.assertEqual(envelope["refusal"]["code"], "FMINE-REF-202", raw)
        path = root / "documents/Cost_after.pdf"
        original = path.read_bytes()
        path.write_bytes(bytes([original[0] ^ 1]) + original[1:])
        envelope, raw = invoke(root, ["--cost-bridge", "before,after"])
        self.assertEqual(envelope["refusal"]["code"], "FMINE-REF-505", raw)

    def test_cost_bridge_selector_is_explicit_and_never_ignored(self):
        root = cost_bridge_workspace()
        for selector in ("before", "before,", ",after", "before,after,extra", "before,before"):
            envelope, raw = invoke(root, ["--cost-bridge", selector])
            self.assertEqual(envelope["exit_code"], 2, raw)
        envelope, raw = invoke(root, ["--cost-bridge", "before,after", "--cost-bridge", "before,after"])
        self.assertEqual(envelope["exit_code"], 2, raw)
        for arguments in (["check", "tables", "--synthetic", "--cost-bridge", "before,after"],
                          ["doctor", "--cost-bridge", "before,after"]):
            envelope, raw = invoke(root, arguments=arguments)
            self.assertEqual(envelope["exit_code"], 2, raw)
        envelope, raw = invoke(root, ["--cost-bridge", "after,before"])
        self.assertNotEqual(envelope["exit_code"], 0, raw)

    def test_native_gold_and_copper_cost_rates_keep_exact_witnesses_and_source_units(self):
        for copper in (False, True):
            with self.subTest(copper=copper):
                root = cost_rate_workspace(copper)
                envelope, raw = successful(root)
                checks = envelope["payload"]["checks"]
                self.assertEqual(checks["refused"], [])
                self.assertEqual(len(checks["components"]), 1)
                component = checks["components"][0]
                self.assertEqual((component["verdict"], component["checked"]), ("feasible", True))
                factor, sold_unit, rate_unit = (1, "Mlb", "usd_per_lb") if copper else (1000, "koz", "usd_per_oz")
                self.assertEqual(checks["definitions"][0]["cost_rate"], {
                    "numerator_unit": "usd_m", "denominator_unit": sold_unit,
                    "unit": rate_unit, "factor": factor, "formula": "factor*cost/sold",
                })
                witness = {row["locator"]: Fraction(int(row["value"]["num"]), int(row["value"]["den"]))
                           for row in component["witness"]}
                value = lambda role: witness[f"{FILE}:p1:Invented cost reconciliation:{role}/2025FY"]
                self.assertEqual(value("rate"), factor * value("cost") / value("sold"))
                self.assertEqual(raw, successful(root)[1])
                self.assertIsNone(envelope["certificate"])
                self.assertTrue(all(value is False for value in envelope["flags"].values()))
                markdown = binary(root, BASE, "markdown")
                self.assertEqual(markdown.returncode, 0, markdown.stderr)
                for expected in (FILE, digest(DOCUMENT), "reader\\_a", "reader\\_b", sold_unit,
                                 "cost", "sold", "2025FY", rate_unit.replace("_", "\\_")):
                    self.assertIn(expected, markdown.stdout)

    def test_changed_cost_or_sales_moves_the_checked_finding_and_digest(self):
        for copper in (False, True):
            original, _ = successful(cost_rate_workspace(copper))
            for mode in ("changed_cost", "changed_sold"):
                with self.subTest(copper=copper, mode=mode):
                    changed, _ = successful(cost_rate_workspace(copper, mode))
                    component = changed["payload"]["checks"]["components"][0]
                    self.assertEqual((component["verdict"], component["checked"]), ("infeasible", True))
                    self.assertIsNotNone(component["certificate_digest"])
                    self.assertNotEqual(report_digest(original["payload"]), report_digest(changed["payload"]))

    def test_cost_rate_loader_still_requires_original_bytes_two_readers_and_publication_cut(self):
        root = cost_rate_workspace()
        path = root / "documents" / FILE
        path.write_bytes(bytes([DOCUMENT[0] ^ 1]) + DOCUMENT[1:])
        assert_refusal(root, "FMINE-REF-505", 8)
        assert_refusal(cost_rate_workspace(mode="disagreed_cost"), "FMINE-REF-202", 3)
        pending, _ = successful(cost_rate_workspace(mode="pending_cost"))
        self.assertEqual(pending["payload"]["checks"]["components"], [])
        self.assertEqual([row["identity"] for row in pending["payload"]["checks"]["refused"]], ["cost_rate"])
        self.assertTrue(pending["payload"]["pending_readings"])
        root = cost_rate_workspace(True)
        excluded, raw = invoke(root, ["--as-of", "2026-01-31"])
        self.assertEqual((excluded["exit_code"], excluded["refusal"]["code"]), (3, "FMINE-REF-202"), raw)
        admitted, raw = invoke(root, ["--as-of", "2026-02-01"])
        self.assertEqual(admitted["exit_code"], 0, raw)
        self.assertTrue(admitted["payload"]["source_bytes_verified"])


class ContainedMetalScenarios(unittest.TestCase):
    def test_gold_and_copper_have_exact_checked_witnesses_and_detect_bad_amounts(self):
        for metal, factor in (("gold", Fraction("31.1034768")), ("copper", Fraction(100))):
            with self.subTest(metal=metal):
                root = contained_metal_workspace(metal)
                envelope, raw = successful(root)
                checks = envelope["payload"]["checks"]
                self.assertEqual(checks["refused"], [])
                component, = checks["components"]
                self.assertEqual((component["verdict"], component["checked"]), ("feasible", True))
                declaration = checks["definitions"][0]["contained_metal"]
                self.assertEqual(declaration["tonnage_unit"], "dry_kt")
                self.assertEqual(declaration["grade_unit"], "g_per_t" if metal == "gold" else "percent")
                self.assertEqual(declaration["metal_unit"], "koz" if metal == "gold" else "kt")
                value = declaration["grade_factor"]
                self.assertEqual(Fraction(int(value["num"]), int(value["den"])), factor)
                witness = {
                    row["locator"].rsplit(":", 1)[1].split("/")[0]:
                    Fraction(int(row["value"]["num"]), int(row["value"]["den"]))
                    for row in component["witness"]
                }
                self.assertGreater(witness["tonnage"], 0)
                self.assertEqual(witness["grade"] * witness["tonnage"], factor * witness["metal"])
                self.assertEqual(raw, successful(root)[1])
                self.assertTrue(all(value is False for value in envelope["flags"].values()))
                changed, _ = successful(contained_metal_workspace(metal, mode="wrong_amount"))
                conflict, = changed["payload"]["checks"]["components"]
                self.assertEqual((conflict["verdict"], conflict["checked"]), ("infeasible", True))
                self.assertIsNotNone(conflict["certificate_digest"])

    def test_joint_subtotal_certifies_a_conflict_that_separate_checks_allow(self):
        for product, subtotal, expected in ((True, False, "feasible"), (False, True, "feasible"),
                                            (True, True, "infeasible")):
            root = contained_metal_workspace("copper", product=product, subtotal=subtotal)
            envelope, _ = successful(root)
            component, = envelope["payload"]["checks"]["components"]
            self.assertEqual((component["verdict"], component["checked"]), (expected, True))
        self.assertEqual(component["identities"], ["contained", "resource_subtotal"])
        self.assertEqual(envelope["payload"]["pdf_tables"], [
            {"scope": "joint", "identities": ["contained", "resource_subtotal"],
             "state": "iii", "label": "issuer_discrepancy", "reason": None},
        ])
        pack_dir = root / "pack"
        pack_dir.mkdir()
        (pack_dir / "resources.toml").write_bytes((root / DEFINITIONS).read_bytes())
        pack = binary(root, ["screen", "target", "--docs", "pack"], "json")
        self.assertEqual(pack.returncode, 0, pack.stderr)
        documents = json.loads(pack.stdout)["payload"]["documents"]
        self.assertEqual(documents[0]["result"]["payload"]["checks"], envelope["payload"]["checks"])
        feasible, _ = successful(contained_metal_workspace("copper", mode="shared_tonnage"))
        joint, = feasible["payload"]["checks"]["components"]
        self.assertEqual((joint["verdict"], joint["checked"]), ("feasible", True))
        self.assertEqual(joint["identities"], ["contained", "tonnage_sum"])

    def test_resource_checks_refuse_wrong_units_basis_physical_domain_and_shared_grade(self):
        for metal, mode, message in (
            ("copper", "wet_tonnage", "unit or basis"),
            ("copper", "wrong_basis", "unit or basis"),
            ("copper", "zero_tonnage", "tonnage"),
            ("copper", "negative_grade", "nonnegative"),
            ("copper", "excess_grade", "100 percent"),
            ("gold", "excess_grade", "1000000 g/t"),
        ):
            with self.subTest(metal=metal, mode=mode):
                envelope, _ = successful(contained_metal_workspace(metal, mode=mode))
                checks = envelope["payload"]["checks"]
                self.assertEqual(checks["components"], [])
                refusal, = checks["refused"]
                self.assertIn(message, refusal["reason"])
        root = contained_metal_workspace("copper", mode="shared_grade")
        envelope, raw = invoke(root)
        self.assertEqual(envelope["refusal"]["code"], "FMINE-REF-202", raw)
        self.assertIn("grade cannot be reused", raw)
        original = contained_metal_workspace("gold")
        (original / "documents" / FILE).write_bytes(DOCUMENT + b" changed")
        assert_refusal(original, "FMINE-REF-505", 8)


class CutoffScenarios(unittest.TestCase):
    def cutoff_report(self, root):
        envelope, raw = successful(root)
        section = envelope["payload"]["checks"]["cutoffs"]
        self.assertEqual(section["schema"], "fmine.source-cutoffs.v1")
        self.assertFalse(section["gate_eligible"])
        self.assertEqual(len(section["rows"]), 1, raw)
        self.assertEqual(len(section["digest"]), 64)
        self.assertEqual(section["rows"][0]["id"], "cutoff_example")
        return envelope, section

    def test_constant_recovery_cutoff_is_computed_from_cited_exact_inputs(self):
        root = cutoff_workspace("constant")
        envelope, section = self.cutoff_report(root)
        row = section["rows"][0]
        self.assertEqual(row["status"], "reproduced")
        result = row["result"]
        self.assertEqual(Fraction(result["exact"]["computed"]), 2)
        self.assertEqual(Fraction(result["exact"]["low"]), Fraction(1999, 1001))
        self.assertEqual(Fraction(result["exact"]["high"]), Fraction(2001, 999))
        self.assertEqual(result["computed"], "2.000000")
        self.assertIsNone(row["refusal"])
        self.assertEqual(len(row["evidence"]), 4)
        text = compact(section)
        for quantity in ("cutoff_published", "cutoff_gold_price", "cutoff_cost", "cutoff_recovery"):
            self.assertIn(quantity, text)
        self.assertIn(digest((root / "documents/Technical_Report.pdf").read_bytes()), text)
        self.assertIn("reader_a", text)
        self.assertIn("reader_b", text)
        self.assertTrue(all(value is False for value in envelope["flags"].values()))
        self.assertIsNone(envelope["certificate"])
        markdown = binary(root, BASE, "markdown")
        self.assertEqual(markdown.returncode, 0, markdown.stderr)
        for expected in ("cutoff_example", "Technical_Report.pdf", "cutoff_cost", "reproduced"):
            self.assertIn(expected, markdown.stdout)

    def test_target_pack_keeps_cited_grade_dependent_cutoff(self):
        root = cutoff_workspace("target-cutoff", "grade_dependent")
        direct, _ = self.cutoff_report(root)
        pack = root / "pack"
        pack.mkdir()
        (pack / "cutoff.toml").write_bytes((root / DEFINITIONS).read_bytes())
        report, raw = invoke(root, arguments=["screen", "target", "--docs", "pack"])
        self.assertEqual((report["exit_code"], report["payload"]["screened"]), (0, 1), raw)
        result = report["payload"]["documents"][0]["result"]
        self.assertEqual(result, direct)
        cutoff = result["payload"]["checks"]["cutoffs"]["rows"][0]
        self.assertEqual(cutoff["status"], "reproduced")
        self.assertEqual(Fraction(cutoff["result"]["exact"]["computed"]), Fraction(3, 2))
        self.assertTrue(cutoff["evidence"])

    def test_grade_dependent_recovery_and_named_cost_deductions_use_existing_mathematics(self):
        for mode, expected in (("grade_dependent", Fraction(3, 2)), ("deductions", Fraction(5, 2))):
            with self.subTest(mode=mode):
                _, section = self.cutoff_report(cutoff_workspace(mode, mode))
                row = section["rows"][0]
                self.assertEqual(row["status"], "reproduced")
                self.assertEqual(Fraction(row["result"]["exact"]["computed"]), expected)
                if mode == "grade_dependent":
                    self.assertIsNotNone(row["result"]["solver_iterations"])
                else:
                    self.assertEqual(len(row["evidence"]), 7)

    def test_short_ton_output_is_explicit_and_keeps_the_published_metric_equivalent(self):
        _, section = self.cutoff_report(cutoff_workspace("short-ton", "short_ton"))
        result = section["rows"][0]["result"]
        self.assertEqual(Fraction(result["exact"]["computed"]), Fraction(7, 120))
        self.assertEqual(result["unit"], "oz/st")
        self.assertTrue(result["metric_from_rounded"])

    def test_rounding_compatible_and_conflicting_published_grades_remain_distinct(self):
        for mode, expected in (("within_rounding", "within_input_rounding"), ("conflict", "conflict")):
            with self.subTest(mode=mode):
                _, section = self.cutoff_report(cutoff_workspace(mode, mode))
                row = section["rows"][0]
                self.assertEqual(row["status"], expected)
                self.assertEqual(Fraction(row["result"]["exact"]["computed"]), 2)
                self.assertIsNone(row["refusal"])

    def test_incomplete_or_incompatible_source_inputs_are_retained_as_refusals(self):
        for mode in ("missing_cost", "pending_price", "wrong_unit", "wrong_price_basis", "wrong_source",
                     "negative_cost", "invalid_recovery", "range_input"):
            with self.subTest(mode=mode):
                envelope, section = self.cutoff_report(cutoff_workspace(mode, mode))
                row = section["rows"][0]
                self.assertEqual(row["status"], "refused")
                self.assertIsNone(row["result"])
                self.assertTrue(row["refusal"])
                self.assertTrue(row["evidence"])
                self.assertIn("Technical_Report.pdf", compact(row["documents"]))
                if mode == "pending_price":
                    self.assertTrue(envelope["payload"]["pending_readings"])

    def test_real_loader_refuses_changed_documents_and_disagreeing_cost_readers(self):
        root = cutoff_workspace("bytes")
        path = root / "documents/Technical_Report.pdf"
        contents = path.read_bytes()
        path.write_bytes(bytes([contents[0] ^ 1]) + contents[1:])
        envelope, raw = invoke(root)
        self.assertEqual((envelope["exit_code"], envelope["refusal"]["code"]), (8, "FMINE-REF-505"), raw)
        self.assertIsNone(envelope["payload"])
        envelope, raw = invoke(cutoff_workspace("disagreed", "disagreed_cost"))
        self.assertEqual((envelope["exit_code"], envelope["refusal"]["code"]), (3, "FMINE-REF-202"), raw)
        self.assertIsNone(envelope["payload"])

    def test_declaration_and_reader_order_keep_the_source_bound_cutoff_digest(self):
        root = cutoff_workspace("order-a")
        _, original = self.cutoff_report(root)
        self.assertEqual(original, self.cutoff_report(root)[1])
        self.assertEqual(original, self.cutoff_report(cutoff_workspace("order-b", reverse=True))[1])


class GeoScenarios(unittest.TestCase):
    def geo_report(self, root):
        envelope, raw = successful(root)
        reserves = envelope["payload"]["issuer_reserves"]
        self.assertEqual(len(reserves["geo_checks"]), 1, raw)
        check = reserves["geo_checks"][0]
        self.assertEqual(check["id"], "conversion")
        self.assertEqual(len(check["digest"]), 64)
        self.assertFalse(reserves["gate_eligible"])
        return envelope, check

    def test_printed_deck_conversion_retains_exact_bounds_and_every_source(self):
        root = geo_workspace("matching")
        envelope, check = self.geo_report(root)
        self.assertEqual(check["status"], "checked")
        declared = check["declared"]
        self.assertEqual(declared["fit"], "proper")
        rational = lambda value: Fraction(int(value["num"]), int(value["den"]))
        self.assertEqual(rational(declared["converted"]["lo"]), Fraction(11949, 1000))
        self.assertEqual(rational(declared["converted"]["hi"]), Fraction(12051, 1000))
        self.assertEqual(rational(declared["reported"]["lo"]), Fraction(239, 20))
        self.assertEqual(rational(declared["reported"]["hi"]), Fraction(241, 20))
        self.assertEqual(check["discovery"]["finding"], "found")
        self.assertEqual(check["discovery"]["deck_keys"], [declared["deck_key"]])
        self.assertEqual(len(check["discovery"]["fits"]), 8)
        self.assertEqual({row["row"] for row in check["amounts"]}, {"gold", "copper", "geo"})
        self.assertEqual({row["row"] for row in check["decks"]}, {"geo", "candidate"})
        text = compact(check)
        for quantity in ("gold_amount", "copper_amount", "geo_amount", "geo_gold_price", "geo_copper_price"):
            self.assertIn(quantity, text)
        for file in ("Geo_Statement.pdf", "Candidate_Deck.pdf"):
            self.assertIn(digest((root / "documents" / file).read_bytes()), text)
        self.assertTrue(all(value is False for value in envelope["flags"].values()))
        self.assertIsNone(envelope["certificate"])
        markdown = binary(root, BASE, "markdown")
        self.assertEqual(markdown.returncode, 0, markdown.stderr)
        self.assertIn("conversion", markdown.stdout)
        self.assertIn("Geo_Statement.pdf", markdown.stdout)
        self.assertIn("Candidate_Deck.pdf", markdown.stdout)
        self.assertEqual(check, self.geo_report(root)[1])

    def test_alternative_fit_does_not_rewrite_the_reported_price_deck(self):
        _, matching = self.geo_report(geo_workspace("matching-control"))
        envelope, check = self.geo_report(geo_workspace("mismatched", "mismatched"))
        self.assertEqual(check["status"], "checked")
        self.assertEqual(check["declared"]["fit"], "empty")
        self.assertEqual(check["discovery"]["finding"], "found")
        primary = next(row for row in check["decks"] if row["primary"])
        candidate = next(row for row in check["decks"] if not row["primary"])
        self.assertEqual(check["declared"]["deck_key"], primary["key"])
        self.assertEqual(check["discovery"]["deck_keys"], [candidate["key"]])
        self.assertNotEqual(primary["key"], candidate["key"])
        self.assertNotEqual(matching["digest"], check["digest"])
        geo = next(row for row in envelope["payload"]["issuer_reserves"]["rows"] if row["id"] == "geo")
        self.assertEqual(geo["deck"]["key"], primary["key"])
        self.assertEqual(geo["source"]["reading"]["token"], "13.0")

    def test_equal_ratios_remain_ambiguous_and_duplicate_decks_keep_their_providers(self):
        _, ambiguous = self.geo_report(geo_workspace("same-ratio", "same_ratio"))
        self.assertEqual(ambiguous["declared"]["fit"], "proper")
        self.assertEqual(ambiguous["discovery"]["finding"], "ambiguous")
        self.assertEqual(len(ambiguous["discovery"]["deck_keys"]), 2)
        _, duplicate = self.geo_report(geo_workspace("duplicate", "duplicate_deck"))
        self.assertEqual(duplicate["discovery"]["finding"], "found")
        self.assertEqual(len(duplicate["decks"]), 2)
        self.assertEqual(len({row["key"] for row in duplicate["decks"]}), 1)
        self.assertEqual(len(duplicate["discovery"]["fits"]), 4)

    def test_missing_inputs_or_named_candidate_prices_never_create_a_unique_explanation(self):
        for mode in ("missing_amount", "missing_candidate_price", "pending_price", "wrong_unit"):
            with self.subTest(mode=mode):
                _, check = self.geo_report(geo_workspace(mode, mode))
                self.assertEqual(check["status"], "unavailable")
                self.assertIsNone(check["discovery"])
                self.assertTrue(check["refusal"])
                self.assertEqual(len(check["decks"]), 2)
                if mode == "missing_candidate_price":
                    self.assertEqual(check["declared"]["fit"], "proper")
                    candidate = next(row for row in check["decks"] if not row["primary"])
                    self.assertTrue(candidate["refusal"])

    def test_candidate_prices_are_usable_without_its_unrelated_reserve_amount(self):
        envelope, check = self.geo_report(geo_workspace("candidate-amount", "missing_candidate_amount"))
        self.assertEqual(check["status"], "checked")
        self.assertEqual(check["discovery"]["finding"], "found")
        self.assertTrue(any(row["id"] == "candidate" for row in envelope["payload"]["issuer_reserves"]["refused"]))

    def test_source_bytes_are_authenticated_and_input_order_is_irrelevant(self):
        root = geo_workspace("byte-check")
        _, original = self.geo_report(root)
        _, reordered = self.geo_report(geo_workspace("reordered", reverse=True))
        self.assertEqual(original, reordered)
        path = root / "documents/Candidate_Deck.pdf"
        contents = path.read_bytes()
        path.write_bytes(bytes([contents[0] ^ 1]) + contents[1:])
        envelope, raw = invoke(root)
        self.assertEqual((envelope["exit_code"], envelope["refusal"]["code"]), (8, "FMINE-REF-505"), raw)
        self.assertIsNone(envelope["payload"])


class ReserveScenarios(unittest.TestCase):
    def reserve_report(self, root):
        envelope, raw = successful(root)
        report = envelope["payload"]["issuer_reserves"]
        self.assertEqual(report["schema"], "fmine.issuer-reserves.v1")
        self.assertFalse(report["gate_eligible"])
        self.assertEqual(len(report["selections"]), 1, raw)
        self.assertEqual(len(report["digest"]), 64)
        return envelope, report

    def test_document_wide_rounding_requires_one_convention_pair_for_both_quantities(self):
        def rational(value):
            return Fraction(int(value["num"]), int(value["den"]))

        root = reserve_workspace("rounding")
        defs = root / DEFINITIONS
        original = defs.read_text()
        readings = root / "registries/transcriptions/table_test.toml"
        original_rows = readings.read_text()
        rows = original_rows.replace('token = "10.0"', 'token = "1.7"').replace(
            'token = "12.0"', 'token = "1.8"')
        for row_id, file, value, second in (
            ("older", "Earlier.pdf", "10.0", "3.6"), ("latest", "Later.pdf", "12.0", "3.7")
        ):
            declaration = next(block for block in original.split("[[reserve_row]]")
                               if f'id = "{row_id}"' in block)
            with defs.open("a") as handle:
                handle.write("[[reserve_row]]" + declaration.replace(f'id = "{row_id}"', f'id = "{row_id}_dep"')
                             .replace("reserve_change", "reserve_depletion").replace("net_change", "depletion"))
            for block in original_rows.split("[[entry]]")[1:]:
                if f'doc = "{file}"' in block and 'quantity = "reserve_change"' in block:
                    rows += "[[entry]]" + block.replace("reserve_change", "reserve_depletion").replace(
                        f'token = "{value}"', f'token = "{second}"')
        readings.write_text(rows)
        envelope, _ = successful(root)
        discoveries = envelope["payload"]["issuer_reserves"]["rounding_discovery"]
        self.assertEqual(len(discoveries), 1)  # The presentation has a different quoted deck.
        result = discoveries[0]
        self.assertEqual((result["left_document"], result["right_document"]), ("Earlier.pdf", "Later.pdf"))
        self.assertEqual(result["closed_fit"], "points")
        self.assertEqual(result["conflicting_left_rows"], [])
        self.assertEqual({r["left_row"]: rational(r["overlap"]["lo"]) for r in result["closed_ranges"]},
                         {"older": Fraction(7, 4), "older_dep": Fraction(73, 20)})
        for r in result["closed_ranges"]:
            self.assertEqual(r["overlap"]["hi"], r["overlap"]["lo"])
        fits = {(a["left"], a["right"]): a["fit"] for a in result["strict_assignments"]}
        self.assertEqual(len(fits), 16)
        self.assertTrue(all(a != b or fit == "empty" for (a, b), fit in fits.items()))
        self.assertEqual(fits["half_down", "half_up"], "points")
        self.assertEqual({pair for pair, fit in fits.items() if fit == "proper"},
                         {("truncate", mode) for mode in ("half_up", "half_down", "half_even")})
        self.assertIn("Document-pair rounding hypotheses", binary(root, BASE, "markdown").stdout)
        # Opposite proper-fit requirements in the two rows rule out a common positive-width fit.
        readings.write_text(rows.replace('token = "3.6"', 'token = "3.8"'))
        changed, _ = successful(root)
        updated = changed["payload"]["issuer_reserves"]["rounding_discovery"][0]
        self.assertFalse(any(a["fit"] == "proper" for a in updated["strict_assignments"]))

    def test_latest_filing_is_current_while_older_filings_and_decks_remain_cited(self):
        root = reserve_workspace("current")
        envelope, report = self.reserve_report(root)
        rows = {row["id"]: row for row in report["rows"]}
        self.assertEqual(set(rows), {"older", "latest", "deck"})
        current = report["selections"][0]
        self.assertEqual(current["status"], "current")
        self.assertEqual(current["current_id"], "latest")
        self.assertEqual(current["latest_filed_date"], "2026-02-01")
        self.assertEqual(rows["older"]["source"]["reading"]["token"], "10.0")
        self.assertEqual(rows["latest"]["source"]["reading"]["token"], "12.0")
        self.assertEqual(rows["deck"]["source_role"], "investor_deck")
        self.assertEqual(rows["latest"]["source_role"], "filed_report")
        self.assertEqual(rows["latest"]["economic_key"]["reserve_year"], 2024)
        self.assertEqual(rows["latest"]["deck"]["status"], "quoted")
        self.assertIn('"token":"1500"', compact(rows["latest"]["deck"]))
        self.assertEqual(rows["older"]["deck"]["key"], rows["latest"]["deck"]["key"])
        self.assertTrue(any(pair["status"] == "changed" for pair in report["comparisons"]))
        self.assertEqual(report["refused"], [])
        self.assertEqual(report, self.reserve_report(root)[1])
        self.assertIsNone(envelope["anchor_id"])
        self.assertIsNone(envelope["certificate"])
        self.assertTrue(all(value is False for value in envelope["flags"].values()))
        markdown = binary(root, BASE, "markdown")
        self.assertEqual(markdown.returncode, 0, markdown.stderr)
        table = markdown.stdout.split("| Row / document |", 1)[1].split("\n\n", 1)[0]
        assertion_rows = table.splitlines()[2:]
        self.assertEqual(len(assertion_rows), 3)
        for file in ("Earlier.pdf", "Later.pdf", "Presentation.pdf"):
            self.assertIn(file, markdown.stdout)
            self.assertIn(digest((root / "documents" / file).read_bytes()), markdown.stdout)
            row, = [line for line in assertion_rows if f" / {file} |" in line]
            self.assertIn(f"{file}:p1:", row)
            self.assertIn(digest((root / "documents" / file).read_bytes()), row)
        self.assertIn("reserve_gold_price", compact(report))

    def test_one_filing_can_restate_several_years_under_the_same_source_label(self):
        root = reserve_workspace("comparative-years")
        definitions = root / DEFINITIONS
        # Repeat the reserve label in the prior-year column and cite its shared price deck.
        declaration = definitions.read_text().split('[[reserve_row]]')[2]
        comparative = declaration.replace('id = "latest"', 'id = "comparative"').replace(
            'reserve_year = 2024\nperiod = "2024FY"', 'reserve_year = 2023\nperiod = "2023FY"')
        with definitions.open("a") as handle:
            handle.write("[[reserve_row]]" + comparative)
        path = root / "registries/transcriptions/table_test.toml"
        blocks = path.read_text().split("[[entry]]")[1:]
        entries = [block.replace('"2024FY"', '"2023FY"').replace('col = "2024"', 'col = "2023"')
                   .replace('token = "12.0"', 'token = "9.1"') for block in blocks
                   if 'doc = "Later.pdf"' in block and 'quantity = "reserve_change"' in block]
        self.assertEqual(len(entries), 2)
        with path.open("a") as handle:
            handle.write("".join("[[entry]]" + entry for entry in entries))
        envelope, _ = successful(root)
        report = envelope["payload"]["issuer_reserves"]
        rows = {r["id"]: r["source"]["reading"] for r in report["rows"]}
        self.assertEqual((rows["latest"]["token"], rows["comparative"]["token"]), ("12.0", "9.1"))
        self.assertEqual({s["economic_key"]["reserve_year"]: s["current_id"]
                          for s in report["selections"]}, {2023: "comparative", 2024: "latest"})
        # Losing the second reader in 2023 must not substitute the agreed 2024 amount.
        path.write_text(path.read_text().removesuffix("[[entry]]" + entries[-1]))
        envelope, _ = successful(root)
        report = envelope["payload"]["issuer_reserves"]
        self.assertEqual([r["id"] for r in report["refused"]], ["comparative"])
        evidence = report["refused"][0]["evidence"]
        self.assertEqual([a["quantity"] for a in evidence], ["reserve_gold_price"])
        self.assertIn("latest", [r["id"] for r in report["rows"]])

    def test_same_date_filings_remain_ambiguous_instead_of_selecting_by_import_order(self):
        root = reserve_workspace("ambiguous", "same_date")
        _, report = self.reserve_report(root)
        selection = report["selections"][0]
        self.assertEqual(selection["status"], "ambiguous_latest")
        self.assertIsNone(selection["current_id"])
        self.assertEqual(set(selection["candidates"]), {"older", "latest"})
        self.assertEqual(len(report["rows"]), 3)

    def test_unusable_latest_value_or_deck_cannot_fall_back_to_an_older_filing(self):
        for mode in ("pending_latest", "pending_price", "wrong_price_unit", "wrong_reserve_basis"):
            with self.subTest(mode=mode):
                root = reserve_workspace(mode, mode)
                envelope, report = self.reserve_report(root)
                selection = report["selections"][0]
                self.assertEqual(selection["status"], "latest_unavailable")
                self.assertIsNone(selection["current_id"])
                self.assertIn("latest", selection["unavailable"])
                self.assertTrue(any(row["id"] == "older" for row in report["rows"]))
                self.assertTrue(any(row["id"] == "latest" for row in report["refused"]))
                if mode.startswith("pending"):
                    self.assertTrue(envelope["payload"]["pending_readings"])

    def test_a_deck_alone_never_supplies_current_filed_reserves(self):
        root = reserve_workspace("deck", "deck_only")
        _, report = self.reserve_report(root)
        self.assertEqual(report["selections"][0]["status"], "no_filed_row")
        self.assertIsNone(report["selections"][0]["current_id"])
        self.assertEqual([row["id"] for row in report["rows"]], ["deck"])

    def test_partner_source_cannot_be_relabelled_as_the_issuers_filed_reserve(self):
        _, report = self.reserve_report(reserve_workspace("secondary", "secondary"))
        self.assertEqual(report["rows"], [])
        self.assertEqual(report["selections"][0]["status"], "no_filed_row")
        self.assertIsNone(report["selections"][0]["current_id"])
        self.assertEqual(report["refused"][0]["id"], "secondary")
        self.assertIn("partner_filing", report["refused"][0]["reason"])

    def test_new_filing_retains_its_changed_price_deck_without_coalescing_assumptions(self):
        normal = self.reserve_report(reserve_workspace("normal-deck"))[1]
        root = reserve_workspace("changed-deck", "changed_deck")
        _, changed = self.reserve_report(root)
        self.assertEqual(changed["selections"][0]["current_id"], "latest")
        rows = {row["id"]: row for row in changed["rows"]}
        self.assertNotEqual(rows["older"]["deck"]["key"], rows["latest"]["deck"]["key"])
        pair = next(pair for pair in changed["comparisons"] if {pair["left"], pair["right"]} == {"older", "latest"})
        self.assertEqual(pair["status"], "deck_differs")
        self.assertNotEqual(normal["digest"], changed["digest"])
        self.assertIn('"token":"1700"', compact(rows["latest"]["deck"]))

    def test_unstated_decks_remain_unknown_even_when_both_rows_omit_prices(self):
        _, report = self.reserve_report(reserve_workspace("unknown-deck", "unknown_deck"))
        self.assertEqual(report["selections"][0]["current_id"], "latest")
        self.assertEqual([pair["status"] for pair in report["comparisons"]], ["deck_unstated"])
        self.assertTrue(all(row["deck"]["key"] is None for row in report["rows"]))

    def test_reserve_documents_and_price_readers_are_checked_through_the_real_loader(self):
        root = reserve_workspace("bytes")
        path = root / "documents/Later.pdf"
        original = path.read_bytes()
        path.write_bytes(bytes([original[0] ^ 1]) + original[1:])
        envelope, raw = invoke(root)
        self.assertEqual((envelope["exit_code"], envelope["refusal"]["code"]), (8, "FMINE-REF-505"), raw)
        self.assertIsNone(envelope["payload"])
        path.write_bytes(original)
        held = path.with_suffix(".held")
        path.rename(held)
        envelope, raw = invoke(root)
        self.assertEqual((envelope["exit_code"], envelope["refusal"]["code"]), (5, "FMINE-REF-506"), raw)
        held.rename(path)
        self.reserve_report(root)
        conflict = reserve_workspace("conflicting-price", "conflicting_price")
        envelope, raw = invoke(conflict)
        self.assertEqual((envelope["exit_code"], envelope["refusal"]["code"]), (3, "FMINE-REF-202"), raw)
        self.assertIn("Later.pdf", raw)
        self.assertIsNone(envelope["payload"])

    def test_declaration_reader_and_document_order_do_not_change_reserve_results(self):
        first, report = self.reserve_report(reserve_workspace("order-a"))
        second, reordered = self.reserve_report(reserve_workspace("order-b", reverse=True))
        self.assertEqual(report, reordered)
        # The outer report additionally binds the exact declaration-file bytes, whose order did change.
        self.assertNotEqual(first["payload"]["definitions_sha256"], second["payload"]["definitions_sha256"])

    def test_pending_competing_value_or_price_location_cannot_be_silently_accepted(self):
        for mode, quantity in (("competing_value", "reserve_change"), ("competing_price", "reserve_gold_price")):
            with self.subTest(mode=mode):
                envelope, raw = invoke(reserve_workspace(mode, mode))
                self.assertEqual((envelope["exit_code"], envelope["refusal"]["code"]), (3, "FMINE-REF-202"), raw)
                self.assertIsNone(envelope["payload"])
                self.assertIn(f"quantity {quantity}", raw)
                self.assertIn(f"accepted at Later.pdf:p1:Invented reserves:{quantity}/2024", raw)
                self.assertIn(f"pending at Later.pdf:p1:Invented reserves:Alternative {quantity}/2024", raw)
                self.assertIn("reader_c", raw)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Table oracle requires enabled assertions; do not run with -O")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--fixture-only", action="store_true")
    options = parser.parse_args()
    BINARY = options.binary.resolve()
    if options.fixture_only:
        print(workspace("library-parity"))
    else:
        unittest.main(argv=[__file__], verbosity=2)
