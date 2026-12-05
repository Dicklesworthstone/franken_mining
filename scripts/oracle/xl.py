"""Stdlib OOXML package lookup for the independent workbook readers."""
import posixpath
import zipfile
from xml.etree import ElementTree as ET

RELATIONSHIP_IDS = (
    "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id",
    "{http://purl.oclc.org/ooxml/officeDocument/relationships}id",
)


class WorkbookPartsError(ValueError):
    """A declared part cannot be resolved within the workbook."""


def sheets(book):
    return ET.fromstring(book.read("xl/workbook.xml")).findall("{*}sheets/{*}sheet")


def workbook_relationships(book):
    relationships = {}
    root = ET.fromstring(book.read("xl/_rels/workbook.xml.rels"))
    for relationship in root.iterfind("{*}Relationship"):
        name = relationship.get("Id")
        if not name or name in relationships:
            raise WorkbookPartsError(f"{book.filename}: missing or duplicate workbook relationship ID {name!r}")
        relationships[name] = relationship
    return relationships


def workbook_part(book, names, relationship):
    target = relationship.get("Target")
    if not target or relationship.get("TargetMode", "Internal") != "Internal":
        raise WorkbookPartsError(f"{book.filename}: invalid internal workbook target {target!r}")
    key = posixpath.normpath(target.lstrip("/") if target.startswith("/") else posixpath.join("xl", target))
    if key in (".", "..") or key.startswith("../"):
        raise WorkbookPartsError(f"{book.filename}: workbook target {target!r} escapes the package")
    # Legacy inputs sometimes spell a relative target with the workbook directory already prepended.
    if target.startswith("xl/") and (legacy := posixpath.normpath(target)) in names:
        if key in names and key != legacy:
            raise WorkbookPartsError(f"{book.filename}: ambiguous workbook target {target!r}")
        key = legacy
    if key not in names:
        raise WorkbookPartsError(f"{book.filename}: missing workbook part {key!r}")
    return key


def worksheet_parts(book, names, relationships):
    for sheet in sheets(book):
        ids = [sheet.attrib[key] for key in RELATIONSHIP_IDS if key in sheet.attrib]
        if len(ids) != 1 or ids[0] not in relationships:
            raise WorkbookPartsError(f"{book.filename}: unresolved relationship for worksheet {sheet.get('name')!r}")
        yield sheet, workbook_part(book, names, relationships[ids[0]])


def metadata_part(book, names, relationships, kind, default):
    links = [link for link in relationships if link.get("Type", "").endswith("/" + kind)]
    if len(links) > 1:
        raise WorkbookPartsError(f"{book.filename}: multiple workbook {kind} parts")
    if links:
        return workbook_part(book, names, links[0])
    return default if default in names else None


def rich_text(element):
    if element is None:
        return ""
    fragments = []
    for child in element:
        tag = child.tag.rpartition("}")[2]
        if tag == "t":
            fragments.append(child.text or "")
        elif tag == "r":
            fragments.append(child.findtext("{*}t", ""))
    return "".join(fragments)


def shared_strings(book, names, relationships):
    part = metadata_part(book, names, relationships.values(), "sharedStrings", "xl/sharedStrings.xml")
    if part is None:
        return []
    strings = ET.fromstring(book.read(part))
    return [rich_text(item) for item in strings.iterfind("{*}si")]


def visible(path):
    with zipfile.ZipFile(path) as book:
        return [sheet.attrib["name"] for sheet in sheets(book) if sheet.get("state") not in ("hidden", "veryHidden")]


def load(path):
    """Return cell text and sheet names after one XML decode, including hidden worksheets."""
    out = {}
    with zipfile.ZipFile(path) as book:
        names = set(book.namelist())
        relationships = workbook_relationships(book)
        shared = shared_strings(book, names, relationships)
        for sheet, key in worksheet_parts(book, names, relationships):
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
