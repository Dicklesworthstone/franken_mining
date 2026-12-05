"""Independent census v2 of the AISC identity ledger: the reference read for fmine-public's identity module.

Rules (DESIGN, stated before the Rust run):
- visible sheets only; a sheet is an AISC table when column A holds the cost-of-sales label
- quarterly intake checks that each workbook's visible release sheet exists and has the cost-of-sales anchor
- scan populated worksheet coordinates in row order and read the selected header in column order
- header row: the row above the cost-of-sales row with the most registered subjects; 'Footnote' ignored;
  a header is a registered subject, optionally followed by one lowercase footnote letter
- used cells of a column: block-1 lines (COS row up to TCC row), TCC, block-2 lines, AISC, ounces, three rates
- a column whose used cells are all numeric zero or placeholder is NOT_PUBLISHED (all its instances)
- footing (component-sum, exact): TCC = sum(block 1); AISC = TCC + sum(block 2)
  total not numeric -> not published; any used cell blank/text/error -> refused; any non-integer -> refused;
  equal -> consistent (i); unequal -> issuer discrepancy (iii)
- per ounce: printed rate r vs 1000 N / Q on intervals N +- k/2 (k: COS 1, TCC numeric lines of block 1,
  AISC numeric lines of both blocks), Q +- 1/2, r +- 1/2; exact rational comparison
  rate not numeric -> not published; rate 0 and Q 0 -> not published; one of them 0 -> refused;
  non-integer -> refused; COS with a non-zero non-controlling-interest line -> refused;
  inside -> consistent (i); outside -> undecidable (iv), or explained (ii) when a registered reconstruction closes
- alternate construction (subtotal rounded once) is reported, not scored

--displayed (bd-jg43.3; added 2026-10-30 AFTER the Rust change had run on the corpus, by the agent that wrote it,
so it is a same-author check, not independent evidence). The construction sums the numbers as printed, so a
numeric cell enters as formats.py --displayed's text for it (formats.py was written before the Rust interpreter):
- a shown text with no "." and no "%" (d = 0) is that whole number;
- a zero section's token (the dash) is the number 0;
- any other numeric cell is still printed (it counts as published), but it has no whole displayed number, and the
  step that refused a non-integer refuses it instead, naming the first such operand's reason: "general format
  with non-integer stored value" (REFUSED:general_non_integer), "decimals displayed" (d > 0 or a percentage),
  or "unsupported number format" (every other REFUSED code).
Operands are taken in the order lines then total (footing) and rate, ounces, numerator, lines (per ounce).
"""
import glob, os, sys
from fractions import Fraction as F
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from xl import load, visible
from census import SUBJECTS, colname
import formats

PLACE = {"-", "–", "—", "N/A", "n/a", "NA", "na"}


def norm(s):
    return " ".join(str(s).split())


def subject(h):
    h = norm(h)
    for n in SUBJECTS:
        if h == n or (h.startswith(n) and len(h) == len(n) + 1 and h[-1].islower()):
            return n
    return None


def val(c, ref, shown=None):
    """("num", value) with a float, or with a refusal reason (str) when `shown` gives no whole displayed number."""
    v = c.get(ref)
    if v is None:
        return ("blank", None)
    s = norm(v).strip()
    if s in PLACE:
        return ("place", None)
    try:
        x = float(s)
    except ValueError:
        return ("text", s)
    if shown is None:
        return ("num", x)
    if ref not in shown:
        return ("text", s)
    kind, text = shown[ref]
    if kind == "token":
        return ("num", 0.0)
    if kind == "refused":
        return ("num", "general format with non-integer stored value" if text == "REFUSED:general_non_integer"
                else "unsupported number format")
    if "." in text or text.endswith("%"):
        return ("num", "decimals displayed")
    return ("num", float(int(text)))


def undisplayable(vs, rows):
    return next(vs[r][1] for r in rows if vs[r][0] == "num" and isinstance(vs[r][1], str))


# registered reconstructions (E816): (aisc file, sheet, subject, identity) -> (mine stats file, sheet, cell)
RECON = {
    ("Barrick_Q1_2025_AISC.xlsx", "Q1 2025", "Africa & Middle East", "AISC"):
        ("Barrick_Q1_2025_Mine_Stats.xlsx", "Minestats3", "B32"),
    ("Barrick_Q2_2025_AISC.xlsx", "Q1 2025", "Africa & Middle East", "AISC"):
        ("Barrick_Q1_2025_Mine_Stats.xlsx", "Minestats3", "B32"),
    ("Barrick_Q2_2025_AISC.xlsx", "YTD Q2 2025", "Africa & Middle East", "AISC"):
        ("Barrick_Q2_2025_Mine_Stats.xlsx", "Minestats3", "B74"),
}


class TableLayoutError(ValueError):
    """A recognizable AISC sheet lacks a scorable table layout."""


def required_row(labels, role, *aliases, prefix=False):
    names = (role.lower(), *aliases)
    for row, label in labels.items():
        matches = label.startswith(names) if prefix else label in names
        if matches:
            return row
    raise TableLayoutError(f"no '{role}' row")


def record_table_refusal(refusals, file, sheet, reason):
    if refusals is None:
        raise TableLayoutError(f"{file}:{sheet}: {reason}") from None
    refusals.append(dict(file=file, sheet=sheet, reason=reason))


def run(root, displayed=False, *, identity_cells=None, table_refusals=None, release_sheets=None):
    d = os.path.join(root, "corpus_of_input_docs/downloaded/mine_stats")
    res = []  # (file, sheet, col, subject, family, state, detail)
    sheets = 0
    if release_sheets is None:
        files = sorted(glob.glob(os.path.join(d, "*AISC.xlsx")))
    else:
        files = [os.path.join(d, name) for name in sorted(release_sheets)]
    for f in files:
        fn = os.path.basename(f)
        allc = load(f)
        texts = {}
        if displayed:
            formats.read_displayed(f, False, texts)
        own_sheet = release_sheets[fn] if release_sheets is not None else None
        visible_sheets = visible(f)
        if own_sheet is not None and own_sheet not in visible_sheets:
            record_table_refusal(table_refusals, fn, own_sheet, "the release's own quarter sheet is missing")
        for sh in visible_sheets:
            c = allc[sh]
            shown = {ref: t for (s, ref), t in texts.items() if s == sh} if displayed else None
            rows = {}
            for ref, text in c.items():
                coord = formats.row_col(ref)
                if coord is not None:
                    row, col = coord
                    rows.setdefault(row, {})[col] = text
            ordered_rows = sorted(rows.items())
            lab = {r: text.lower() for r, cells in ordered_rows if (text := norm(cells.get(1, "")))}
            rc = next((r for r, label in lab.items() if label == "cost of sales applicable to gold production"), None)
            if rc is None:
                if sh == own_sheet:
                    record_table_refusal(table_refusals, fn, sh, "no cost-of-sales row on the release's own quarter sheet")
                continue
            try:
                rt = required_row(lab, "Total cash costs")
                ra = required_row(lab, "All-in sustaining costs")
                ro = required_row(lab, "Ounces sold", prefix=True)
                rates = {"COS": required_row(lab, "Cost of sales per ounce", "cos/oz"),
                         "TCC": required_row(lab, "Total cash costs per ounce", "tcc/oz"),
                         "AISC": required_row(lab, "All-in sustaining costs per ounce", "aisc/oz")}
                if not rc < rt < ra:
                    raise TableLayoutError("cost of sales, total cash costs and AISC rows are out of order")
                best, hr = 0, None
                for r, cells in ordered_rows:
                    if r >= rc:
                        break
                    n = sum(1 for col, text in cells.items() if col >= 2 and subject(text))
                    if n > best:
                        best, hr = n, r
                if hr is None:
                    raise TableLayoutError("no 'header with a registered subject' row")
            except TableLayoutError as error:
                record_table_refusal(table_refusals, fn, sh, str(error))
                continue
            sheets += 1
            b1 = [r for r in sorted(lab) if rc <= r < rt]
            b2 = [r for r in sorted(lab) if rt < r < ra]
            nci = [r for r in b1 + b2 if lab[r] == "non-controlling interests"]
            for i, h in sorted(rows[hr].items()):
                if i < 2 or norm(h).lower() == "footnote":
                    continue
                col = colname(i)
                subj = subject(h)
                w = (fn, sh, col, subj or norm(h))
                if subj is None:
                    res.append(w + ("column", "v", "unregistered header"))
                    continue
                if identity_cells is not None:
                    identity_cells.extend(((fn, sh, f"{col}{rt}", "TCC"), (fn, sh, f"{col}{ra}", "AISC")))
                    identity_cells.extend((fn, sh, f"{col}{row}", family + "/oz") for family, row in rates.items())
                used = b1 + [rt] + b2 + [ra, ro] + list(rates.values())
                vs = {r: val(c, f"{col}{r}", shown) for r in used}
                if all(v[0] == "place" or (v[0] == "num" and v[1] == 0) for v in vs.values()):
                    for fam in ("TCC", "AISC", "COS/oz", "TCC/oz", "AISC/oz"):
                        res.append(w + (fam, "np", "all-zero column"))
                    continue
                isint = lambda r: vs[r][0] == "num" and isinstance(vs[r][1], float) and vs[r][1] == int(vs[r][1])
                # Stored values: a non-integer; displayed values: the first operand with no whole number.
                why = lambda rows: undisplayable(vs, rows) if displayed else "unrounded stored value"
                lineval = lambda r: 0 if vs[r][0] == "place" else int(vs[r][1])
                # footing
                for fam, tot, lines in (("TCC", rt, b1), ("AISC", ra, [rt] + b2)):
                    if vs[tot][0] != "num":
                        res.append(w + (fam, "np", "total not published")); continue
                    bad = [r for r in lines if vs[r][0] in ("blank", "text")]
                    if bad:
                        res.append(w + (fam, "v", "line not numeric")); continue
                    if not all(isint(r) or vs[r][0] == "place" for r in lines + [tot]):
                        res.append(w + (fam, "v", why(lines + [tot]))); continue
                    s = sum(lineval(r) for r in lines)
                    p = int(vs[tot][1])
                    alt = abs(p - s) * 2 <= 1 + (len([r for r in lines if vs[r][0] == "num"]) if fam == "TCC"
                                                 else len([r for r in b1 + b2 if vs[r][0] == "num"]))
                    res.append(w + (fam, "i" if s == p else "iii", (p, s, alt)))
                # per ounce
                q = vs[ro]
                for m, rr in rates.items():
                    fam = m + "/oz"
                    rv = vs[rr]
                    if rv[0] != "num":
                        res.append(w + (fam, "np", "rate not published")); continue
                    if q[0] != "num":
                        res.append(w + (fam, "v", "ounces not numeric")); continue
                    if rv[1] == 0 and q[1] == 0:
                        res.append(w + (fam, "np", "zero rate and ounces")); continue
                    if rv[1] == 0 or q[1] == 0:
                        res.append(w + (fam, "v", "one of rate and ounces is zero")); continue
                    if m == "COS":
                        nrows, numr = [rc], rc
                    elif m == "TCC":
                        nrows, numr = b1, rt
                    else:
                        nrows, numr = b1 + b2, ra
                    cells = [rr, ro, numr] + nrows
                    if any(vs[r][0] in ("blank", "text") for r in cells):
                        res.append(w + (fam, "v", "numerator line not numeric")); continue
                    if not all(isint(r) or vs[r][0] == "place" for r in cells):
                        res.append(w + (fam, "v", why(cells))); continue
                    if m == "COS" and any(vs[r][0] == "num" and vs[r][1] != 0 for r in nci):
                        res.append(w + (fam, "v", "attributable share needed")); continue
                    k = sum(1 for r in nrows if vs[r][0] == "num")
                    n, qq, r_ = int(vs[numr][1]), int(q[1]), int(rv[1])
                    corners = [F(1000) * (F(n) + a * F(k, 2)) / (F(qq) + b * F(1, 2)) for a in (-1, 1) for b in (-1, 1)]
                    lo, hi = min(corners), max(corners)
                    ok = not (hi < r_ - F(1, 2) or lo > r_ + F(1, 2))
                    c1 = [F(1000) * (F(n) + a * F(1, 2)) / (F(qq) + b * F(1, 2)) for a in (-1, 1) for b in (-1, 1)]
                    alt = not (max(c1) < r_ - F(1, 2) or min(c1) > r_ + F(1, 2))
                    if ok:
                        res.append(w + (fam, "i", ("alt", alt)))
                        continue
                    key = (fn, sh, subj, m)
                    if key in RECON:
                        mf, ms, mc = RECON[key]
                        comp = val(load(os.path.join(d, mf))[ms], mc)
                        if comp[0] == "num":
                            cv = F(int(comp[1]))
                            need_lo = F(r_ * 2 - 1, 2) * F(qq * 2 - 1, 2) / 1000
                            need_hi = F(r_ * 2 + 1, 2) * F(qq * 2 + 1, 2) / 1000
                            have_lo = n - F(k, 2) + cv - F(1, 2)
                            have_hi = n + F(k, 2) + cv + F(1, 2)
                            if not (have_hi < need_lo or have_lo > need_hi):
                                res.append(w + (fam, "ii", f"{mf}:{ms}!{mc}={comp[1]}")); continue
                    res.append(w + (fam, "iv", (n, qq, r_, float(lo), float(hi))))
    return sheets, res


if __name__ == "__main__":
    args = sys.argv[1:]
    sheets, res = run(args[-1], displayed="--displayed" in args)
    from collections import Counter
    print("AISC tables (visible):", sheets, "instances:", len(res))
    print(Counter((x[4] if "/" not in x[4] else "per-oz", x[5]) for x in res))
    print(Counter((x[4], x[5]) for x in res))
    alt_f = sum(1 for x in res if x[4] in ("TCC", "AISC") and x[5] in ("i", "iii") and x[6][2])
    alt_p = sum(1 for x in res if "/" in x[4] and x[5] == "i" and x[6][1])
    print("alt construction: footing consistent", alt_f, "per-oz consistent (of declared-consistent)", alt_p)
    for x in res:
        if x[5] in ("ii", "iii", "iv", "v"):
            print(" ", x[5].ljust(3), x[0][8:15], repr(x[1]).ljust(14), x[2], x[3].ljust(22), x[4].ljust(7), x[6])
