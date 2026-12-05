"""Minimal stdlib workbook loader for the independent identity censuses."""
import zipfile
from xml.etree import ElementTree as ET

from fidelity import rich_text
from formats import P, R, part


def sheets(book):
    return ET.fromstring(book.read("xl/workbook.xml")).findall("{*}sheets/{*}sheet")


def visible(path):
    with zipfile.ZipFile(path) as book:
        return [sheet.attrib["name"] for sheet in sheets(book) if sheet.get("state") not in ("hidden", "veryHidden")]


def load(path):
    """Return cell text and sheet names after one XML decode, including hidden worksheets."""
    out = {}
    with zipfile.ZipFile(path) as book:
        shared = []
        if "xl/sharedStrings.xml" in book.namelist():
            strings = ET.fromstring(book.read("xl/sharedStrings.xml"))
            shared = [rich_text(item) for item in strings.iterfind("{*}si")]
        rels = ET.fromstring(book.read("xl/_rels/workbook.xml.rels"))
        targets = {rel.attrib["Id"]: rel.attrib["Target"] for rel in rels.iterfind(P + "Relationship")}
        for sheet in sheets(book):
            key = part("xl", targets[sheet.attrib[R + "id"]])
            worksheet = ET.fromstring(book.read(key))
            cells = {}
            for cell in worksheet.iterfind("{*}sheetData/{*}row/{*}c"):
                ref = cell.get("r")
                if not ref:
                    continue
                kind = cell.get("t")
                raw = rich_text(cell.find("{*}is")) if kind == "inlineStr" else cell.findtext("{*}v")
                if raw is not None:
                    cells[ref] = shared[int(raw)] if kind == "s" else raw
            out[sheet.attrib["name"]] = cells
    return out
