"""Write the starting corpus of every fuzz target (see scripts/fuzz.sh).

Usage: python3 -I fuzz/seeds.py <repo-root> <out-dir>

Each target gets a directory of seed files in its own input format (fuzz_targets/*.rs): a selector byte, where the
target has one, then the bytes. All content is invented or copied from committed registries and rules; no issuer
value, workbook or transcription is read. The one exception is opt-in: with FMINE_OMF_DIR set to an omf-rust
checkout, the omf target also gets the published sample files under 64 KiB (MIT, invented geometry).
"""

import gzip
import hashlib
import io
import json
import os
import random
import re
import struct
import sys
import zipfile
from pathlib import Path


def crc32c(data: bytes) -> int:
    crc = 0xFFFFFFFF
    for b in data:
        crc ^= b
        for _ in range(8):
            crc = (crc >> 1) ^ (0x82F63B78 & -(crc & 1))
    return crc ^ 0xFFFFFFFF


def frame(tag: bytes, version: int, body: bytes) -> bytes:
    head = b"FMNE" + tag + struct.pack("<H", version) + body
    return head + struct.pack("<I", crc32c(head))


def put_str(s: str) -> bytes:
    return put_blob(s.encode())


def put_blob(b: bytes) -> bytes:
    return struct.pack("<I", len(b)) + b


def ledger_body(version: int, seq: int, deltas, witnesses, refs) -> bytes:
    """An FMT-LEDGER-1 batch body (crates/fmine-ledger/src/batch.rs) for cell-a at epoch 3, with a framed anchor that
    names the same cell, epoch and sequence. Items come in the decoder's canonical order: deltas by key, witnesses by
    kind then subject, refs by cell then sequence. Each payload digest is the payload's SHA-256."""
    anchor = frame(b"ANCR", 1, put_str("cell-a") + struct.pack("<QQIIIII", 3, seq, 1, 2, 3, 4, 5) + bytes(range(32)))
    prev = bytes(32) if seq == 0 else bytes(range(1, 33))
    body = put_str("cell-a") + struct.pack("<QQ", 3, seq) + prev + put_blob(anchor)
    body += struct.pack("<I", len(deltas))
    for key, kind, payload in deltas:
        body += put_str(key) + bytes([kind]) + hashlib.sha256(payload).digest() + put_blob(payload)
    body += struct.pack("<I", len(witnesses))
    for kind, subject in witnesses:
        body += bytes([kind]) + put_str(subject) + bytes(range(32))
    if version >= 1:
        body += struct.pack("<I", len(refs))
        for cell, ref_seq in refs:
            body += put_str(cell) + struct.pack("<Q", ref_seq) + bytes(range(32, 64))
    return body


MAIN = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PKG = "http://schemas.openxmlformats.org/package/2006/relationships"


def cas_root(digests: list) -> bytes:
    """The FMT-CAS-1 fanout-16 root (crates/fmine-object/src/merkle.rs)."""
    if not digests:
        return hashlib.sha256(b"FMNE-CAS16-EMPTY").digest()
    level = [hashlib.sha256(b"\x10" + d).digest() for d in digests]
    while len(level) > 1:
        level = [hashlib.sha256(b"\x11" + bytes([len(g)]) + b"".join(g)).digest()
                 for g in (level[i:i + 16] for i in range(0, len(level), 16))]
    return level[0]


def cas_body(media: str, chunk_size: int, lens: list) -> bytes:
    """An FMT-CAS-1 manifest body whose chunks run back to back; a digest stands in for each chunk's bytes."""
    digests = [hashlib.sha256(f"chunk-{i}".encode()).digest() for i in range(len(lens))]
    out = put_str(media) + struct.pack("<QI", sum(lens), chunk_size) + cas_root(digests)
    out += struct.pack("<I", len(lens))
    offset = 0
    for n, d in zip(lens, digests):
        out += struct.pack("<QI", offset, n) + d
        offset += n
    return out


def workbook(compression: int) -> bytes:
    """A small invented workbook: a visible and a hidden sheet, styles with custom formats, shared strings with a
    rich-text run and entities, inline strings, styled numbers and errors, and an entry the reader ignores."""
    parts = {
        "[Content_Types].xml": '<?xml version="1.0" encoding="UTF-8"?><Types/>',
        "xl/workbook.xml": (
            f'<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="{MAIN}" xmlns:r="{REL}"><sheets>'
            '<sheet name="Summary" sheetId="1" r:id="rId1"/>'
            '<sheet name="Workings" sheetId="2" state="hidden" r:id="rId2"/></sheets></workbook>'
        ),
        "xl/_rels/workbook.xml.rels": (
            f'<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="{PKG}">'
            '<Relationship Id="rId1" Target="worksheets/sheet1.xml"/>'
            '<Relationship Id="rId2" Target="worksheets/sheet2.xml"/>'
            f'<Relationship Id="rId3" Type="{REL}/styles" Target="styles.xml"/></Relationships>'
        ),
        "xl/styles.xml": (
            f'<?xml version="1.0" encoding="UTF-8"?><styleSheet xmlns="{MAIN}"><numFmts count="3">'
            '<numFmt numFmtId="164" formatCode="#,##0.0_);(#,##0.0);&quot;-&quot;_)"/>'
            '<numFmt numFmtId="165" formatCode="0.00%"/><numFmt numFmtId="166" formatCode="0.0E+00"/></numFmts>'
            '<cellXfs count="5"><xf numFmtId="0"/><xf numFmtId="164"/><xf numFmtId="165"/><xf numFmtId="166"/>'
            '<xf numFmtId="4"/></cellXfs></styleSheet>'
        ),
        "xl/sharedStrings.xml": (
            f'<?xml version="1.0" encoding="UTF-8"?><sst xmlns="{MAIN}" count="3" uniqueCount="3">'
            "<si><t>Site A</t></si><si><r><t>Gold </t></r><r><t>produced (koz)</t></r></si>"
            '<si><t xml:space="preserve">AISC &amp;lt;$/oz&gt;</t></si></sst>'
        ),
    }
    rows = ['<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c></row>']
    for i in range(2, 24):
        err = f'<c r="E{i}" t="e"><v>#REF!</v></c>' if i % 7 == 0 else ""
        rows.append(
            f'<row r="{i}"><c r="A{i}" t="inlineStr"><is><t>Row {i}</t></is></c><c r="B{i}" s="1"><v>{i * 12.5}</v></c>'
            f'<c r="C{i}" s="2"><v>0.{i:02d}</v></c><c r="D{i}" s="3"><v>{i}E+3</v></c>{err}</row>'
        )
    parts["xl/worksheets/sheet1.xml"] = (
        f'<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="{MAIN}"><sheetData>{"".join(rows)}</sheetData>'
        "</worksheet>"
    )
    parts["xl/worksheets/sheet2.xml"] = (
        f'<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="{MAIN}"><sheetData>'
        '<row r="1"><c r="A1" s="4"><v>-37.899642999999998</v></c><c r="AA102"><v>-0.125</v></c></row>'
        "</sheetData></worksheet>"
    )
    rng = random.Random(20261101)
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        for name, text in parts.items():
            info = zipfile.ZipInfo(name, date_time=(2026, 11, 1, 0, 0, 0))
            z.writestr(info, text.encode(), compress_type=compression)
        info = zipfile.ZipInfo("xl/media/c.bin", date_time=(2026, 11, 1, 0, 0, 0))
        z.writestr(info, bytes(rng.randrange(256) for _ in range(200)), compress_type=compression)
    return buf.getvalue()


# OMF: Parquet in the subset fmine_io::omf reads (v1 or v2 data pages, PLAIN values, RLE or bit-packed levels, no
# codec, so that a mutated page reaches the decoders and not a gzip CRC-32), ported from omf::parquet::testkit.

BOOL, I32, I64, F32, F64, BYTES = 0, 1, 2, 4, 5, 6


def varint(v: int) -> bytes:
    out = bytearray()
    while True:
        b, v = v & 0x7F, v >> 7
        if v == 0:
            out.append(b)
            return bytes(out)
        out.append(b | 0x80)


def zigzag(v: int) -> bytes:
    return varint(2 * v if v >= 0 else -2 * v - 1)


# A Thrift compact value: ("bool", b), ("i8", v), ("i32", v), ("i64", v), ("bin", bytes), ("list", kind, items) or
# ("struct", [(field id, value)]).
KIND = {"i8": 3, "i32": 5, "i64": 6, "bin": 8, "list": 9, "struct": 12}


def kind(v) -> int:
    return (1 if v[1] else 2) if v[0] == "bool" else KIND[v[0]]


def ser(v) -> bytes:
    t = v[0]
    if t == "bool":
        return bytes([1 if v[1] else 0])
    if t == "i8":
        return bytes([v[1] & 0xFF])
    if t in ("i32", "i64"):
        return zigzag(v[1])
    if t == "bin":
        return varint(len(v[1])) + v[1]
    if t == "list":
        items = v[2]
        head = bytes([(len(items) << 4) | v[1]]) if len(items) < 15 else bytes([0xF0 | v[1]]) + varint(len(items))
        return head + b"".join(ser(i) for i in items)
    out, last = bytearray(), 0
    for fid, x in v[1]:
        delta = fid - last
        out += bytes([(delta << 4) | kind(x)]) if 1 <= delta <= 15 else bytes([kind(x)]) + zigzag(fid)
        if x[0] != "bool":
            out += ser(x)
        last = fid
    return bytes(out + b"\x00")


def st(*fields):
    return ("struct", list(fields))


def i32(v):
    return ("i32", v)


def i64(v):
    return ("i64", v)


def col(name, physical, values, logical=None, present=None):
    """A column; `present` makes it nullable (its values are the present rows only)."""
    return {"name": name, "physical": physical, "values": values, "logical": logical,
            "optional": present is not None, "present": present, "group": None}


def grouped(c, group, present):
    """`c`, required, inside an optional group, with `present` rows."""
    return {**c, "optional": False, "present": present, "group": group}


def logical_fields(logical):
    union = lambda fid, inner: [(10, st((fid, st(*inner))))]  # noqa: E731
    if logical is None:
        return []
    if logical == "string":
        return union(1, [])
    if logical == "date":
        return union(6, [])
    if logical == "micros":
        return union(8, [(1, ("bool", True)), (2, st((2, st())))])
    _, bits, signed = logical
    return union(10, [(1, ("i8", bits)), (2, ("bool", signed))])


def levels(present, bitpacked) -> bytes:
    if bitpacked:
        out = bytearray(varint(((len(present) + 7) // 8) << 1 | 1))
        for g in range(0, len(present), 8):
            out.append(sum(1 << i for i, x in enumerate(present[g:g + 8]) if x))
        return bytes(out)
    out, i = bytearray(), 0
    while i < len(present):
        j = next((j for j in range(i, len(present)) if present[j] != present[i]), len(present))
        out += varint((j - i) << 1) + bytes([1 if present[i] else 0])
        i = j
    return bytes(out)


def plain(physical, values) -> bytes:
    if physical == BOOL:
        return bytes(sum(1 << i for i, x in enumerate(values[g:g + 8]) if x) for g in range(0, len(values), 8))
    if physical == BYTES:
        return b"".join(struct.pack("<I", len(v)) + v for v in values)
    fmt = {I32: "<i", I64: "<q", F32: "<f", F64: "<d"}[physical]
    return b"".join(struct.pack(fmt, v) for v in values)


def parquet(cols, rows, form) -> bytes:
    """A Parquet file of `rows` rows holding `cols`, in `form` = (v2, rows per page, rows per group, bit-packed)."""
    v2, per_page, per_group, bitpacked = form
    out = bytearray(b"PAR1")
    groups, next_value, g0 = [], [0] * len(cols), 0
    while True:
        g1 = min(rows, g0 + per_group)
        chunks = []
        for ci, c in enumerate(cols):
            start, p0 = len(out), g0
            while True:
                p1 = min(g1, p0 + per_page)
                pres = c["present"][p0:p1] if c["present"] is not None else [True] * (p1 - p0)
                k = sum(pres)
                vals = plain(c["physical"], c["values"][next_value[ci]:next_value[ci] + k])
                next_value[ci] += k
                lv = levels(pres, bitpacked) if c["present"] is not None else b""
                n = p1 - p0
                if v2:
                    body = lv + vals
                    header = st((1, i32(3)), (2, i32(len(body))), (3, i32(len(body))),
                                (8, st((1, i32(n)), (2, i32(n - k)), (3, i32(n)), (4, i32(0)), (5, i32(len(lv))),
                                       (6, i32(0)), (7, ("bool", False)))))
                else:
                    body = (struct.pack("<I", len(lv)) + lv if c["present"] is not None else b"") + vals
                    header = st((1, i32(0)), (2, i32(len(body))), (3, i32(len(body))),
                                (5, st((1, i32(n)), (2, i32(0)), (3, i32(3)), (4, i32(3)))))
                out += ser(header) + body
                p0 = p1
                if p0 >= g1:
                    break
            path = ([("bin", c["group"].encode())] if c["group"] else []) + [("bin", c["name"].encode())]
            size = len(out) - start
            chunks.append(st((2, i64(start)), (3, st((1, i32(c["physical"])), (2, ("list", 5, [i32(0), i32(3)])),
                                                     (3, ("list", 8, path)), (4, i32(0)), (5, i64(g1 - g0)),
                                                     (6, i64(size)), (7, i64(size)), (9, i64(start))))))
        groups.append(st((1, ("list", 12, chunks)), (2, i64(0)), (3, i64(g1 - g0))))
        if g1 >= rows:
            break
        g0 = g1
    top, i = [], 0
    while i < len(cols):
        c = cols[i]
        leaf = lambda c: st((1, i32(c["physical"])), (3, i32(1 if c["optional"] else 0)),  # noqa: E731
                            (4, ("bin", c["name"].encode())), *logical_fields(c["logical"]))
        if c["group"]:
            members = [m for m in cols[i:] if m["group"] == c["group"]]
            top.append(st((3, i32(1)), (4, ("bin", c["group"].encode())), (5, i32(len(members)))))
            top += [leaf(m) for m in members]
            i += len(members)
        else:
            top.append(leaf(c))
            i += 1
    roots = sum(1 for j, c in enumerate(cols) if not c["group"] or j == 0 or cols[j - 1]["group"] != c["group"])
    schema = [st((4, ("bin", b"schema")), (5, i32(roots)))] + top
    meta = ser(st((1, i32(2)), (2, ("list", 12, schema)), (3, i64(rows)), (4, ("list", 12, groups)),
                  (6, ("bin", b"fmine fuzz seeds"))))
    return bytes(out + meta + struct.pack("<I", len(meta)) + b"PAR1")


def omf_input(index: bytes, members) -> bytes:
    """The omf target's input: the index text and the members, each length-prefixed."""
    out = struct.pack("<I", len(index)) + index
    for name, data in members:
        out += bytes([len(name)]) + name.encode() + struct.pack("<I", len(data)) + data
    return out


def omf_every_kind(form) -> bytes:
    """Every geometry and attribute type, as omf::tests::every_kind builds them, with Parquet in `form`."""
    members = []

    def arr(cols, rows):
        name = f"{len(members) + 1}.parquet"
        members.append((name, parquet(cols, rows, form)))
        return {"filename": name, "item_count": rows}

    def image(data, ext):
        name = f"{len(members) + 1}.{ext}"
        members.append((name, data))
        return {"filename": name, "item_count": 0}

    def xyz(points, physical=F64):
        return arr([col(a, physical, [p[i] for p in points]) for i, a in enumerate("xyz")], len(points))

    def u32(name, v):
        return col(name, I32, v, ("int", 32, False))

    def u8(name, v):
        return col(name, I32, v, ("int", 8, False))

    def ramp(rows):
        return arr([u8(ch, [r[i] for r in rows]) for i, ch in enumerate("rgba")], len(rows))

    def attribute(name, location, data):
        return {"name": name, "units": "u", "location": location, "data": data}

    def element(name, geometry, attributes):
        return {"name": name, "geometry": geometry, "attributes": attributes}

    tri, micros_2000 = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], 946_684_800_000_000
    points = {"name": "points", "color": [1, 2, 3, 255], "metadata": {"m": "x"},
              "geometry": {"type": "PointSet", "origin": [1, 2, 3], "vertices": xyz(tri)},
              "attributes": [attribute("grade", "Vertices", {
                  "type": "Number", "values": arr([col("number", F64, [1.5, 2.5], None, [True, False, True])], 3),
                  "colormap": {"type": "Continuous", "range": {"min": 0, "max": 10},
                               "gradient": ramp([[0, 0, 0, 255], [255, 255, 255, 255]])}})]}
    lines = element("lines", {"type": "LineSet",
                              "vertices": xyz([[0.0, 0.0, 0.0], [0.1, 1.0, 1.0], [2.0, 2.0, -2.5]], F32),
                              "segments": arr([u32("a", [0, 1]), u32("b", [1, 2])], 2)},
                    [attribute("label", "Primitives", {
                        "type": "Text", "values": arr([col("text", BYTES, [b"a"], "string", [True, False])], 2)})])
    present = [True, False, True]
    paint = arr([grouped(u8(ch, v), "color", present) for ch, v in zip("rgba", ([1, 5], [2, 6], [3, 7], [4, 8]))], 3)
    png = image(b"\x89PNG\r\n\x1a\nnot really an image", "png")
    uv = arr([col("u", F64, [0.0, 1.0, 0.0]), col("v", F64, [0.0, 0.0, 1.0])], 3)
    jpg = image(bytes([0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3]), "jpg")
    surface = element("tri", {"type": "Surface", "vertices": xyz(tri),
                              "triangles": arr([u32("a", [0]), u32("b", [1]), u32("c", [2])], 1)}, [
        attribute("paint", "Vertices", {"type": "Color", "values": paint}),
        attribute("tex", "Vertices", {"type": "MappedTexture", "image": png, "texcoords": uv}),
        attribute("proj", "Projected", {"type": "ProjectedTexture", "image": jpg,
                                        "orient": {"origin": [0, 0, 0], "u": [1, 0, 0], "v": [0, 1, 0]},
                                        "width": 2, "height": 3})])
    grid = element("grid", {"type": "GridSurface", "orient": {"origin": [0, 0, 0], "u": [0, 1, 0], "v": [-1, 0, 0]},
                            "grid": {"type": "Regular", "size": [1, 2], "count": [2, 1]},
                            "heights": arr([col("scalar", F64, [0.0, 1.0, 2.0, 3.0, 4.0, 5.0])], 6)},
                   [attribute("wet", "Primitives", {
                       "type": "Boolean", "values": arr([col("bool", BOOL, [True], None, [True, False])], 2)})])
    parents, corners = [[0, 0, 0], [1, 0, 0], [1, 0, 0]], [[0, 0, 0, 2, 2, 2], [0, 0, 0, 1, 1, 1], [1, 1, 1, 2, 2, 2]]
    sub = arr([u32(f"parent_{a}", [p[i] for p in parents]) for i, a in enumerate("uvw")]
              + [u32(f"corner_{m}_{a}", [c[3 * j + i] for c in corners])
                 for j, m in enumerate(("min", "max")) for i, a in enumerate("uvw")], 3)
    blocks = element("blocks", {
        "type": "BlockModel",
        "orient": {"origin": [10, 20, 30], "u": [0.6, 0.8, 0], "v": [-0.8, 0.6, 0], "w": [0, 0, 1]},
        "grid": {"type": "Regular", "size": [10, 10, 5], "count": [2, 1, 1]},
        "subblocks": {"type": "Regular", "count": [2, 2, 2], "subblocks": sub, "mode": "Octree"}}, [
        {"name": "rock", "units": "u", "location": "Subblocks", "data": {
            "type": "Category",
            "values": arr([col("index", I32, [0, 1], ("int", 32, False), [True, True, False])], 3),
            "names": arr([col("name", BYTES, [b"ore", b"waste"], "string")], 2),
            "gradient": ramp([[255, 0, 0, 255], [0, 0, 255, 255]]),
            "attributes": [attribute("density", "Categories", {
                "type": "Number", "values": arr([col("number", I64, [3], None, [True, False])], 2)})]}},
        attribute("mined", "Primitives", {
            "type": "Number", "values": arr([col("number", I64, [micros_2000], "micros", [True, False])], 2),
            "colormap": {"type": "Discrete",
                         "boundaries": arr([col("value", I64, [0, micros_2000], "micros"),
                                            col("inclusive", BOOL, [False, True])], 2),
                         "gradient": ramp([[1, 1, 1, 1], [2, 2, 2, 2], [3, 3, 3, 3]])}})])
    free = arr([u32("parent_u", [1]), u32("parent_v", [0]), u32("parent_w", [2])]
               + [col(f"corner_{m}_{a}", F32, [v]) for m, vs in (("min", (0.0, 0.0, 0.0)), ("max", (0.5, 1.0, 0.25)))
                  for a, v in zip("uvw", vs)], 1)
    tensor = element("tensor", {
        "type": "BlockModel", "orient": {"origin": [0, 0, 0]},
        "grid": {"type": "Tensor", "u": arr([col("scalar", F64, [1.0, 2.0])], 2),
                 "v": arr([col("scalar", F64, [3.0])], 1), "w": arr([col("scalar", F32, [4.0, 5.0, 6.5])], 3)},
        "subblocks": {"type": "Freeform", "subblocks": free}}, [
        attribute("when", "Subblocks", {
            "type": "Number", "values": arr([col("number", I32, [10_957], "date", [True])], 1)}),
        attribute("dir", "Subblocks", {"type": "Vector", "values": arr(
            [grouped(col("x", F64, [1.0]), "vector", [True]), grouped(col("y", F64, [2.0]), "vector", [True])], 1)})])
    children = [element("child", {"type": "PointSet", "vertices": xyz([p])}, []) for p in ([5.0] * 3, [6.0] * 3)]
    composite = element("group", {"type": "Composite", "elements": children}, [
        attribute("arrow", "Elements", {"type": "Vector", "values": arr(
            [grouped(col(a, F64, [v]), "vector", [True, False]) for a, v in zip("xyz", (0.0, 0.0, 1.0))], 2)})])
    project = {"name": "pit", "description": "d", "coordinate_reference_system": "EPSG:32633", "units": "m",
               "origin": [100, 200, 0], "author": "a", "application": "t", "date": "2000-01-01T00:00:00Z",
               "metadata": {"k": 1}, "unknown_key": True,
               "elements": [points, lines, surface, grid, blocks, tensor, composite]}
    return omf_input(json.dumps(project).encode(), members)


def omf_samples(directory: str) -> list[bytes]:
    """The omf-rust sample files under `directory` of at most 64 KiB, in the omf target's input format."""
    out = []
    for path in sorted(Path(directory).rglob("*.omf")):
        if path.stat().st_size > 64 << 10:
            continue
        try:
            with zipfile.ZipFile(path) as z:
                index = gzip.decompress(z.read("index.json.gz"))
                members = [(n, z.read(n)) for n in z.namelist() if n != "index.json.gz" and len(n) < 256]
        except (OSError, KeyError, zipfile.BadZipFile):
            continue
        out.append(omf_input(index, members))
    return out


def main() -> None:
    root, out = Path(sys.argv[1]), Path(sys.argv[2])
    seeds: dict[str, list[bytes]] = {t: [] for t in
                                     ("codec", "anchor", "journal", "xlsx", "numfmt", "registry", "record", "html",
                                      "cli", "cli_run", "pit", "cpit", "pcpsp", "omf", "ledger",
                                      "segment", "cas", "dxf", "las", "csv", "quarantine", "acquire",
                                      "strings", "numtok", "lint", "zip_inflate", "intercept",
                                      "met_balance", "lab_certificate", "redact", "minelib_report",
                                      "evidence_rows", "col_array", "macaroon", "sync_wire",
                                      "core_certs", "fmt_post_1", "telemetry_wire", "claim_repr",
                                      "reserves_wire", "recon_cert", "postidx_wire", "drlr_wire", "mps")}

    # omf: every geometry and attribute type in v1 and v2 pages, then with pages and row groups split small and
    # bit-packed levels; then the omf-rust samples, when FMINE_OMF_DIR names a checkout.
    big = 1 << 62
    for form in ((False, big, big, False), (True, big, big, False), (False, 2, 3, True), (True, 1, 2, True)):
        seeds["omf"].append(omf_every_kind(form))
    if os.environ.get("FMINE_OMF_DIR"):
        seeds["omf"] += omf_samples(os.environ["FMINE_OMF_DIR"])

    # codec: mode, script length, script (one read per byte), payload. A script byte's kind is its value mod 11 and
    # its bound its high nibble: every kind once, then bytes, strings and sequences under small, mid and no bounds.
    rng = random.Random(17)
    payload = bytes(rng.randrange(256) for _ in range(160))
    for mode in (0, 1, 2, 5):
        script = bytes(range(11)) + bytes([0x13, 0x2A, 0x36, 0x4A, 0x15, 0xFA, 0xFB, 0xFC])
        seeds["codec"].append(bytes([mode, len(script)]) + script + payload)

    # anchor: selector 2 wraps the body in a version-0 frame, selector 5 in a version-1 frame.
    common = put_str("cell-a") + struct.pack("<QQIIII", 3, 41, 1, 2, 3, 4)
    seeds["anchor"].append(b"\x02" + common + bytes(range(32)))
    seeds["anchor"].append(b"\x05" + common + struct.pack("<I", 5) + bytes(range(32)))
    seeds["anchor"].append(b"\x00" + frame(b"ANCR", 1, common + struct.pack("<I", 5) + bytes(range(32))))

    # ledger: batches that decode, so mutations start past the anchor's own CRC. Selector 2 wraps a body in a
    # version-0 frame and 5 in a version-1 frame, which adds cross-cell refs; 8 selects version 2 key-state reads.
    # 0 is a whole frame and 1 a whole frame whose CRC the target repairs. Every delta and witness kind appears.
    deltas = [("k/a", 1, b"alpha"), ("k/b", 2, b""), ("k/c", 3, b"obligation"), ("k/d", 4, b"resolved"),
              ("k/e", 5, b"lease")]
    witnesses = [(1, "w-mass"), (2, "w-glue"), (3, "w-sig"), (4, "w-token"), (5, "w-tele")]
    refs = [("cell-b", 7), ("cell-b", 8), ("cell-c", 0)]
    v0 = ledger_body(0, 41, deltas, witnesses, [])
    v1 = ledger_body(1, 41, deltas, witnesses, refs)
    v2 = ledger_body(2, 41, deltas, witnesses + [(6, "k/a"), (6, "k/" + "x" * 510)], refs)
    seeds["ledger"] += [b"\x02" + ledger_body(0, 0, [], [], []), b"\x02" + v0, b"\x05" + v1,
                        b"\x05" + ledger_body(1, 0, deltas[:1], witnesses[:1], refs[:1]),
                        b"\x00" + frame(b"LDGR", 1, v1), b"\x01" + frame(b"LDGR", 0, v0)[:-4] + bytes(4),
                        b"\x08" + v2, b"\x00" + frame(b"LDGR", 2, v2),
                        b"\x05" + v2, b"\x0b" + v2]  # KeyState in v1 and unsupported v3 must refuse.

    # segment: the target writes the clean segment itself, so a seed is a mode, a selector, a 16-bit cut and
    # edits: [kind, offset lo, offset hi, n], then a fill byte (kind 0) or n bytes to write (1) or insert (2). In a
    # crash an even kind zeros n bytes and an odd one sets them to 0xFF (fuzz_targets/segment.rs). A crash cutting
    # batch 2 short with its first 255 bytes lost; one cutting the seal; a planted length and frame magic inside
    # batch 1; the first three bytes of the last batch's length prefix overwritten; and a cut open segment with
    # the rest of the input appended.
    seeds["segment"] += [b"\x00\x02\x40\x02" + bytes([0, 0, 0, 0xFF]),
                         b"\x00\x06\x10\x00",
                         b"\x01\x01\x00\x00" + bytes([1, 8, 0, 8]) + struct.pack("<I", 40) + b"FMNE",
                         b"\x01\x05\xff\xff" + bytes([0, 0, 0, 3, 0xA5]),
                         b"\x02\x03\x00\x02" + bytes([1, 0x20, 0, 4]) + b"LDGR" + b"FMNE" + bytes(16)]

    # cas: manifests that decode, with none, one, three, 17 (two tree levels) and 33 chunks, the last one short.
    # Selector 2 wraps a body as version 0, 5 as version 1 and 8 as the unsupported version 2; 0 is a whole frame
    # and 1 a whole frame whose CRC the target repairs.
    bodies = [cas_body("application/octet-stream", 1, []), cas_body("text/plain", 4096, [4096]),
              cas_body("application/x-fmine", 1024, [1024, 1024, 7]), cas_body("a", 64, [64] * 16 + [1]),
              cas_body("application/octet-stream", 4 << 20, [4 << 20] * 32 + [5])]
    seeds["cas"] += [b"\x02" + bodies[0], b"\x05" + bodies[1], b"\x02" + bodies[2], b"\x05" + bodies[3],
                     b"\x05" + bodies[4], b"\x00" + frame(b"CASM", 1, bodies[2]),
                     b"\x01" + frame(b"CASM", 0, bodies[3])[:-4] + bytes(4), b"\x08" + bodies[1]]

    # journal: a forecast genesis record as a wrapped body (selector 8), a hex line (1), a one-line journal (2), and a
    # reliance body that starts with a zero previous head (11).
    genesis = struct.pack("<Q", 0) + bytes(32) + struct.pack("<q", 1_790_000_000_000_000_000) + b"\x00"
    genesis += put_str("cell-a") + struct.pack("<Q", 1_000_000_000)
    line = frame(b"FJR1", 1, genesis).hex().encode() + b"\n"
    seeds["journal"] += [b"\x08" + genesis, b"\x01" + line, b"\x02" + line, b"\x0b" + bytes(32) + b"\x00"]

    # xlsx: the same invented workbook deflated and stored.
    seeds["xlsx"] += [workbook(zipfile.ZIP_DEFLATED), workbook(zipfile.ZIP_STORED)]

    # numfmt: selector, format code, newline, stored cell text.
    codes = ["General", "0", "0.00", "#,##0", "#,##0.0_);(#,##0.0);\"-\"_)", "0.00%", "0.0E+00", "[Red]0.0",
             "#,##0;[Red]-#,##0", "\"$\"#,##0.00", "0.0\" koz\"", "@", "#,##0,", "0.000;-0.000;0"]
    raws = ["1234.5", "-37.899642999999998", "0", "1.5E+3", "12345678901", "0.0425", "-0.125"]
    for i, code in enumerate(codes):
        seeds["numfmt"].append(bytes([i]) + f"{code}\n{raws[i % len(raws)]}".encode())

    # registry: selector 0 the subset parser (every committed registry), 1 sources, 2 table identities, 4 calendars,
    # 5 metrics.
    reg = root / "registries"
    for p in sorted(reg.glob("*.toml")):
        seeds["registry"].append(b"\x00" + p.read_bytes())
    sources = (reg / "sources" / "barrick.toml").read_bytes()
    seeds["registry"].append(b"\x01" + sources)
    m = re.search(rb'\[\[document\]\][^\[]*?\nfile = "([^"]+)"', sources)
    doc = m.group(1).decode() if m else "Report.pdf"
    identities = (
        'schema = "fmine.table-identities.v1"\nissuer = "barrick"\n[[identity]]\nid = "reserves"\n'
        f'doc = "{doc}"\nfamily = "reserves"\nkind = "roll_forward"\ntotal = "closing"\ntotal_period = "2030FY"\n'
        'unit = "moz"\nbasis = "attributable;contained"\nconstruction = "rounded_once"\nconvention = "closed"\n'
        '[[term]]\nidentity = "reserves"\nquantity = "opening"\nperiod = "2029FY"\nsign = 1\nrole = "opening"\n'
        '[[term]]\nidentity = "reserves"\nquantity = "depletion"\nperiod = "2030FY"\nsign = 1\nrole = "move"\n'
    )
    seeds["registry"].append(b"\x02" + identities.encode())
    seeds["registry"].append(b"\x04" + (reg / "calendars.toml").read_bytes())
    seeds["registry"].append(b"\x04" + (reg / "zones.toml").read_bytes())
    seeds["registry"].append(b"\x05" + (reg / "metrics.toml").read_bytes())

    # record: the committed rules (0), an invented manifest (1) and forecasts.csv (2).
    rules = (root / "forecasts" / "fy2026" / "rules.toml").read_bytes()
    seeds["record"].append(b"\x00" + rules)
    manifest = (
        'record_id = "FM-SYNTHETIC-v1"\nauthor_role = "public-lane-author"\n'
        'information_cutoff_utc = "2026-10-01T00:00:00Z"\nlabel = "forecast"\ncontact = "pre-contact"\n'
        'attestation = "No non-public issuer information was used to make these forecasts."\n'
        f'rules_sha256 = "{"cd" * 32}"\n\n[[input]]\ndoc_id = "Synthetic_Workbook.xlsx"\n'
        'url = "https://example.invalid/synthetic.xlsx"\npublication_date = "2026-08-10"\n'
        f'retrieved_utc = "2026-09-01T12:00:00Z"\nbytes = 1_524\nsha256 = "{"ab" * 32}"\n'
    )
    seeds["record"].append(b"\x01" + manifest.encode())
    live = re.findall(rb'name = "([^"]+)"\nstatus = "live"', rules)
    csv = "site,target,point,p10,p90,uncalibrated\n" + "".join(
        f"{s},production,100,90,110,true\n{s},unit_cost,1500,1350.5,1700,true\n" for s in (n.decode() for n in live))
    seeds["record"].append(b"\x02" + csv.encode())

    # html: two invented tables.
    seeds["html"].append(
        b"<html><body><table><tr><th>Site</th><th>Gold (koz)</th></tr><tr><td>A</td><td>1,234</td></tr>"
        b"<tr><td colspan=\"2\">Total &amp; more</td></tr></table><p>x</p><table><tr><td>1</td></tr></table>"
        b"</body></html>")
    seeds["html"].append(b"<table><thead><tr><th>a<th>b</thead><tbody><tr><td>1<td>2</tbody></table>")

    # cli: selector 0 and NUL-separated arguments, one seed per registered verb, plain and with common options;
    # selector 1 and NUL-separated envelope fields.
    verbs = re.findall(rb'^path = "([^"]+)"', (reg / "verbs.toml").read_bytes(), re.MULTILINE)
    options = [b"--issuer", b"barrick", b"--through", b"2026Q2", b"--format", b"markdown", b"--workspace", b"w"]
    for v in verbs:
        words = v.split(b" ")
        seeds["cli"].append(b"\x00" + b"\x00".join(words))
        seeds["cli"].append(b"\x00" + b"\x00".join(words + options))
    seeds["cli"].append(b"\x00" + b"\x00".join([b"assure", b"public", b"--issuer", b"barrick", b"--output", b"o"]))
    seeds["cli"].append(b"\x01" + b"\x00".join(
        [b"assure public", b"what \"quoted\"", b"fmine robot-docs", b"why\tnow", b"w1", b"anc_x", b"00ff"]))

    # pit: a selector (decimal places mod 10 in the low nibble; bit 4 asks for rounding), then the .upit text, NUL,
    # the .prec text, NUL, and a candidate pit. One invented five-block pair: 2 places, rounding to 2 places, 6
    # places, and 1 place, which refuses 6.25 unless rounding is asked for.
    upit = "NAME: tiny\nTYPE: UPIT\nNBLOCKS: 5\nOBJECTIVE_FUNCTION:\n0 -1.50\n1 -2.00\n2 -1.00\n3 6.25\n4 -0.10\nEOF\n"
    prec = "0 0\n1 0\n2 0\n3 3 0 1 2\n4 1 3\n"
    for selector, pick in ((2, "0 1 2 3"), (0x12, "% candidate\n3 4"), (6, ""), (1, "0 1 2 3 4")):
        seeds["pit"].append(bytes([selector]) + f"{upit}\0{prec}\0{pick}".encode())

    # cpit: a selector (value places mod 10 in the low nibble; bit 4 asks for rounding; use places in the top three
    # bits), then the .cpit text, NUL, the .prec text, NUL, and rank bytes (255 leaves a block out). One invented
    # three-block pair with one resource over two periods.
    cpit = ("NAME: tiny\nTYPE: CPIT\nNBLOCKS: 3\nNPERIODS: 2\nNRESOURCE_SIDE_CONSTRAINTS: 1\nDISCOUNT_RATE: 0.08\n"
            "RESOURCE_CONSTRAINT_LIMITS:\n0 0 L 2\n0 1 L 2\nOBJECTIVE_FUNCTION:\n0 -1.5\n1 -2\n2 9.25\n"
            "RESOURCE_CONSTRAINT_COEFFICIENTS:\n0 0 1\n1 0 1\n2 0 1.5\nEOF\n")
    cprec = "0 0\n1 0\n2 2 0 1\n"
    for selector, ranks in ((0x22, b""), (0x22, bytes([0, 1, 255])), (0x31, bytes([2, 1, 0])), (0x00, b"")):
        seeds["cpit"].append(bytes([selector]) + f"{cpit}\0{cprec}\0".encode() + ranks)

    # pcpsp: the selector as for cpit, then the .pcpsp text, NUL, the .prec text, NUL, and choice bytes (low nibble:
    # destination; high nibble: rank, 15 leaves the block out). The unit tests' three-block pair: two destinations
    # (dump, mill), a mining resource both use and a mill resource only the mill uses.
    pcpsp = ("NAME: tiny\nTYPE: PCPSP\nNBLOCKS: 3\nNPERIODS: 2\nNDESTINATIONS: 2\nNRESOURCE_SIDE_CONSTRAINTS: 2\n"
             "NGENERAL_SIDE_CONSTRAINTS: 0\nDISCOUNT_RATE: 0.1\nRESOURCE_CONSTRAINT_LIMITS:\n0 0 L 2\n0 1 L 2\n1 0 L 1\n"
             "1 1 L 1\nOBJECTIVE_FUNCTION:\n% dump, mill\n0 -1 -3\n1 -1 -3\n2 -2 9.5\nRESOURCE_CONSTRAINT_COEFFICIENTS:\n"
             "0 0 0 1\n0 1 0 1\n0 1 1 1\n1 0 0 1\n1 1 0 1\n1 1 1 1\n2 0 0 1\n2 1 0 1\n2 1 1 1\nEOF\n")
    for selector, choices in ((0x01, b""), (0x01, bytes([0x00, 0x00, 0x01])), (0x21, bytes([0x10, 0x20, 0x01])),
                              (0x11, bytes([0xF0, 0x01, 0x11])), (0x00, b"")):
        seeds["pcpsp"].append(bytes([selector]) + f"{pcpsp}\0{cprec}\0".encode() + choices)
    # The unit tests' blend (bd-ixfw): a mill for two blocks and a blending row with limit 0, where block 1's negative
    # use makes room for one of blocks 0 and 2. Uses at one place (selector 0x20); every block to the mill, ranked
    # either way round.
    blend = ("NAME: blend\nTYPE: PCPSP\nNBLOCKS: 3\nNPERIODS: 1\nNDESTINATIONS: 2\nNRESOURCE_SIDE_CONSTRAINTS: 2\n"
             "NGENERAL_SIDE_CONSTRAINTS: 0\nDISCOUNT_RATE: 0\nRESOURCE_CONSTRAINT_LIMITS:\n0 0 L 2\n1 0 L 0\n"
             "OBJECTIVE_FUNCTION:\n0 -1 4\n1 -1 1\n2 -1 3\nRESOURCE_CONSTRAINT_COEFFICIENTS:\n0 1 0 1\n0 1 1 1\n1 1 0 1\n"
             "1 1 1 -1.25\n2 1 0 1\n2 1 1 0.5\nEOF\n")
    bprec = "0 0\n1 0\n2 0\n"
    for choices in (bytes([0x01, 0x21, 0x11]), bytes([0x21, 0x01, 0x11])):
        seeds["pcpsp"].append(bytes([0x20]) + f"{blend}\0{bprec}\0".encode() + choices)

    # cli_run: a two-byte little-endian index per vocabulary entry, in the order fuzz_targets/cli_run.rs builds it
    # (verb paths, then its FLAGS, PAIRS and VALUES). Each verb alone, with a selector, with options, and as a full
    # mutation command. A tuple names a pair.
    source = (root / "fuzz" / "fuzz_targets" / "cli_run.rs").read_text()
    def block(name: str) -> str:
        found = re.search(r"const " + name + r": &\[[^\n]*\] = &\[(.*?)\n\];", source, re.DOTALL)
        return found.group(1) if found else ""
    lit = r'"((?:[^"\\]|\\.)*)"'
    flags, values = re.findall(lit, block("FLAGS")), re.findall(lit, block("VALUES"))
    pairs = re.findall(r"\(\s*" + lit + r",\s*" + lit + r",?\s*\)", block("PAIRS"))
    vocab = [v.decode() for v in verbs] + flags + pairs + values
    assert len(vocab) <= 65_536 and len(flags) > 50 and len(pairs) > 40 and len(values) > 40
    def run(*words) -> bytes:
        return b"".join(struct.pack("<H", vocab.index(w)) for w in words)
    for v in verbs:
        p = v.decode()
        seeds["cli_run"] += [run(p), run(p, "--synthetic"), run(p, ("--format", "markdown")),
                             run(p, ("--issuer", "barrick"), ("--through", "2025Q2"), "--as-of", "2026-01-15",
                                 "--workspace", "--json")]
    # Commands each parser accepts, so the fuzzer starts at the verbs behind them. The reliance verbs come in both
    # forms: host clock (--trust-host-clock) and explicit trust inputs (--key, --now, --uncertainty-ns).
    zero = "0" * 64
    jr, hd, tr = ("--journal", "journal"), ("--head", zero), "--trust-host-clock"
    now, unc = ("--now", "2026-11-01T00:00:00Z"), ("--uncertainty-ns", "0")
    auth = (jr, ("--expected-head", zero), ("--key", "key"), now, unc)
    seeds["cli_run"] += [
        run("recon run", ("--input", "worksheet.toml")),
        run("recon hindcast", ("--input", "worksheet.toml")),
        run("recon hindcast", ("--input", "worksheet.toml"), ("--outcomes", "outcomes.toml"),
            ("--against-digest", zero)),
        run("forecast journal init", jr, ("--cell", "demo"), ("--max-clock-skew-ms", "1"), tr),
        *(run(v, jr, tr, hd, ("--request", "request.toml"))
          for v in ("forecast journal register", "forecast journal freeze", "forecast journal outcome")),
        run("forecast journal assess", jr, tr, hd, ("--cohort", "demo"), ("--as-of", "2026-10-31T00:00:00Z"),
            ("--selector", "latest-as-of"), ("--expected-digest", zero)),
        run("forecast journal inspect", jr, hd),
        run("forecast journal report", jr, hd, ("--assessment", zero), ("--provenance", "provenance.toml")),
        run("reliance init", jr, ("--release-key", "release.key"), ("--max-age-seconds", "300"),
            ("--max-clock-skew-ms", "1")),
        run("reliance init", jr, ("--key", "key"), now, unc, ("--max-age-ns", "10000000000"),
            ("--max-skew-ns", "0")),
        run("reliance issue", jr, hd, tr, "--synthetic", ("--release-key", "release.key"),
            ("--output", "report.md"), ("--purpose", "review"), ("--recipient-role", "sponsor"),
            ("--code-revision", "0123456789abcdef0123456789abcdef01234567"), ("--artifact-format", "json")),
        run("reliance reuse", jr, hd, tr, ("--artifact", "report.json"), ("--output", "report.md")),
        run("reliance reissue", jr, hd, tr, ("--release-key", "release.key"), ("--artifact", "report.json"),
            ("--output", "report.md"), ("--source-issuance", zero), ("--recipient-role", "sponsor"),
            ("--purpose", "review")),
        run("reliance withdraw", jr, hd, tr, "--all-claims", ("--reason", "seeded-code-defect"),
            ("--release-key", "release.key"), ("--digest", zero), ("--defect", "code-defect")),
        run("reliance withdraw", zero, *auth, ("--reason", "seeded-code-defect"), ("--defect", "code-defect"),
            ("--claim", "clm_00112233445566778899aabbccddeeff")),
        run("reliance supersede", jr, hd, tr, ("--release-key", "release.key"), ("--digest", zero),
            ("--replacement", zero)),
        run("reliance supersede", zero, *auth, ("--replacement", zero)),
        run("reliance refresh", jr, hd, tr, ("--release-key", "release.key")),
        run("reliance refresh", *auth),
        run("reliance recall", jr, ("--code-revision", "0123456789abcdef0123456789abcdef01234567")),
        run("reliance check", zero, jr, hd, now, unc, ("--as-of", "2026-10-31T00:00:00Z")),
        run("reliance check", jr, ("--digest", zero)),
        run("recall", jr, ("--revision", "0123456789abcdef0123456789abcdef01234567")),
        run("recall", jr, ("--claim", "clm_00112233445566778899aabbccddeeff")),
        run("assure issue", "--synthetic", ("--output", "report.md"), *auth, ("--role", "sponsor"),
            ("--purpose", "review")),
        run("reliance export", "report", ("--output", "report.md"), jr, hd, now, unc),
        run("forecast record score", ("--record", "record"), ("--as-of", "2026-10-31T00:00:00Z"),
            ("--tsa-roots", "trusted.pem")),
        run("lint", "draft.md", "--synthetic"),
    ]

    # dxf: every file of the ezdxf corpus (fixtures/fmine-io/ezdxf_dxf.txt) as ezdxf wrote it, then two small
    # ENTITIES-only files: every supported entity, and a closed polyface tetrahedron with a quad face.
    # las: every file of the laspy corpus (fixtures/fmine-io/laspy_las.txt), its hex decoded.
    dxf_lines = (root / "fixtures" / "fmine-io" / "ezdxf_dxf.txt").read_text().split("\n")
    for i, line in enumerate(dxf_lines):
        if line.startswith("dxf "):
            n = int(line.split()[2])
            seeds["dxf"].append(("\n".join(dxf_lines[i + 1:i + 1 + n]) + "\n").encode())
    entities = ("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n6\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n"
                "0\nPOINT\n8\nP\n10\n1.5\n20\n2\n30\n3\n0\nLINE\n8\nL\n10\n0\n20\n0\n30\n0\n11\n1\n21\n1\n31\n1\n"
                "0\n3DFACE\n8\nF\n10\n0\n20\n0\n30\n0\n11\n1\n21\n0\n31\n0\n12\n1\n22\n1\n32\n0\n13\n0\n23\n1\n33\n0\n"
                "0\nLWPOLYLINE\n8\nW\n90\n2\n70\n1\n38\n5\n10\n0\n20\n0\n10\n4\n20\n0\n210\n0\n220\n0\n230\n-1\n"
                "0\nPOLYLINE\n8\nC\n66\n1\n30\n7\n70\n0\n0\nVERTEX\n10\n0\n20\n0\n30\n0\n0\nVERTEX\n10\n2\n20\n1\n30\n0\n"
                "0\nSEQEND\n0\nENDSEC\n0\nEOF\n")
    tetra = ("0\nSECTION\n2\nENTITIES\n0\nPOLYLINE\n8\nT\n66\n1\n70\n64\n71\n4\n72\n4\n"
             + "".join(f"0\nVERTEX\n10\n{x}\n20\n{y}\n30\n{z}\n70\n192\n"
                       for x, y, z in ((0, 0, 0), (6, 0, 0), (0, 6, 0), (0, 0, 6)))
             + "".join(f"0\nVERTEX\n70\n128\n71\n{a}\n72\n{b}\n73\n{c}\n" + (f"74\n{d}\n" if d else "")
                       for a, b, c, d in ((1, 3, 2, 0), (1, 2, 4, 0), (2, 3, 4, -2), (1, 4, 3, 0)))
             + "0\nSEQEND\n0\nENDSEC\n0\nEOF\n")
    seeds["dxf"] += [entities.encode(), tetra.encode()]
    las_lines = (root / "fixtures" / "fmine-io" / "laspy_las.txt").read_text().split("\n")
    for i, line in enumerate(las_lines):
        if line.startswith("las "):
            n, hexed, j = int(line.split()[2]), "", i + 1
            while len(hexed) < 2 * n:
                hexed, j = hexed + las_lines[j], j + 1
            seeds["las"].append(bytes.fromhex(hexed))

    # csv: the synthetic drill tables (tests/drill), then quoting edge cases: escaped quotes, an embedded comma
    # and line breaks, CRLF and bare CR endings, blank rows, text after a closing quote and an unterminated quote.
    for p in sorted((root / "tests" / "drill").glob("*.csv")):
        seeds["csv"].append(p.read_bytes())
    seeds["csv"] += [b'hole_id,from_m,to_m,au_gpt\r\nDH-1,0,1.5,0.42\r\n"DH-2","1.5","3","0,51"\r\n',
                     b'a,"b ""quoted"" c","multi\nline\r\nfield"\n\n,,\nx,,y\rlast',
                     b'"a"b,"",""""\n"unterminated,1\n']

    # quarantine: for every registered dialect (fuzz_targets/quarantine.rs picks them in id order), its declared
    # columns with an admitted row, placeholders, a formula error, a negative quantity, a short row and an undeclared
    # numeric column, without and with a privacy-officer key; then the drill tables under their own dialects and
    # the invented workbook as the collar sheet. PII columns hold an invented name and an example.invalid address.
    dialects: dict[str, list[tuple[str, str, str]]] = {}
    block: dict[str, str] = {}
    for line in (root / "registries" / "io_dialects.toml").read_text().splitlines() + ["[[end]]"]:
        if line.startswith("[["):
            if "dialect" in block and "column" in block:
                dialects.setdefault(block["dialect"], []).append(
                    (block["column"], block.get("unit", "none"), block.get("pii_class", "none")))
            elif "id" in block:
                dialects.setdefault(block["id"], [])
            block = {}
        elif " = " in line:
            k, v = line.split(" = ", 1)
            block[k.strip()] = v.strip().strip('"')
    ids = sorted(dialects)

    def cell(column: str, unit: str, pii: str, n: int) -> str:
        if pii != "none":
            return f"Synthetic Person {n} <person{n}@example.invalid>"
        return f"{12.5 * n}" if unit != "none" else f"SYN-{n:02d}"

    for i, d in enumerate(ids):
        cols = dialects[d]
        head = ",".join(c for c, _, _ in cols)
        rows = [",".join(cell(c, u, p, n) for c, u, p in cols) for n in (1, 2)]
        rows.append(",".join("NSS" if u != "none" else cell(c, u, p, 3) for c, u, p in cols))
        rows.append(",".join("#REF!" if u != "none" else cell(c, u, p, 4) for c, u, p in cols))
        rows.append(",".join("-3" if u != "none" else cell(c, u, p, 5) for c, u, p in cols))
        rows.append(",".join(cell(c, u, p, 6) for c, u, p in cols[:-1]))
        text = "\n".join([head] + rows) + "\n"
        undeclared = "\n".join([head + ",UNDECLARED"] + [r + ",5" for r in rows[:2]]) + "\n"
        for body in (text, undeclared):
            seeds["quarantine"] += [bytes([i << 2]) + body.encode(), bytes([i << 2 | 2]) + body.encode()]
    drill = {name: (root / "tests" / "drill" / f"{name}.csv").read_bytes() for name in ("collars", "surveys", "assays")}
    for name, dialect in (("collars", "acquire_collar_v1"), ("surveys", "acquire_survey_v1"),
                          ("assays", "acquire_assay_v1")):
        seeds["quarantine"].append(bytes([ids.index(dialect) << 2]) + drill[name])
    seeds["quarantine"].append(bytes([ids.index("acquire_collar_v1") << 2 | 1]) + workbook(zipfile.ZIP_DEFLATED))

    # acquire: the drill tables as one bundle, with a key and with each site CRS choice; then a bundle that breaks
    # each cross-table rule once: a duplicate collar, a non-positive MAXDEPTH, a survey past MAXDEPTH and one with an
    # azimuth of 360, a repeated station, an assay past MAXDEPTH, overlapping assays and an orphan assay.
    def bundle(selector: int, *tables: bytes) -> bytes:
        return bytes([selector]) + b"".join(struct.pack("<I", len(t)) + t for t in tables)
    for selector in (0, 8, 16, 32):
        seeds["acquire"].append(bundle(selector, drill["collars"], drill["surveys"], drill["assays"]))
    seeds["acquire"].append(bundle(
        0,
        b"HOLEID,PROJECTCODE,EAST,NORTH,RL,MAXDEPTH\nSYN-01,SYN,500000,4500000,1500,200\n"
        b"SYN-01,SYN,500001,4500001,1500,200\nSYN-02,SYN,500100,4500100,1490,0\nSYN-03,SYN,500200,4500200,1480,80.5\n",
        b"HOLEID,DEPTH,AZIMUTH,DIP,SURVEYTYPE\nSYN-01,0,0,-60,GYRO\nSYN-01,250,10,-60,GYRO\n"
        b"SYN-01,50,360,-60,GYRO\nSYN-03,40,90,-90,GYRO\nSYN-03,40,91,-89,GYRO\n",
        b"HOLEID,SAMPLEID,FROM,TO,AU_GPT,CU_PCT\nSYN-01,A,0,10,1.2,0.1\nSYN-01,B,5,15,0.8,<0.01\n"
        b"SYN-01,C,190,210,0.5,0.2\nSYN-03,D,0,80.5,BDL,NSS\nSYN-09,E,0,1,1,1\n"))

    # strings: the Surpac file of strings.rs's test (two segments, one bad point, the END marker) and the Datamine
    # export of the same test.
    seeds["strings"] += [
        b"\x00lumwana_pit_crest, 20-Nov-26, synthetic pit bench crest, \n0, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000\n"
        b"1, 8642100.50, 376450.25, 1320.00, CREST_1320\n1, 8642125.00, 376480.75, 1320.00, CREST_1320\n"
        b"0, 0.000, 0.000, 0.000\n2, 8642105.00, 376455.00, 1308.00, TOE_1308\n2, NOT_A_NUM, 376460.00, 1308.00, BAD_PT\n"
        b"2, 8642130.00, 376485.00, 1308.00, TOE_1308\n0, 0.000, 0.000, 0.000, END\n",
        b"\x01XP,YP,ZP\n551200.5,4521000.2,1650.0\n551225.0,4521015.8,1650.0\n",
    ]

    # numtok: the tokenizer's own grammar (amounts, signs, scale words, units, ranges, hedges, periods, bases) in
    # invented draft sentences, with and without byte-built citation spans; the i128 edges; malformed grouping.
    drafts = [
        "Grade is .25 g/t. Recovery is .50%. Change is -.50%. AISC is $.50/oz.",
        "US$1\u202f637.00/oz, 1\u00a0200–1\u2009500.0 tonnes, (1\u202f000 CAD), 1\u200963/oz, 1\u00a0234,567.",
        "Barrick's FY2025 AISC was US$1,637/oz on an attributable basis, about 1.6 thousand, up 12% from Q2 2026.",
        "C1 cash costs are US$1.25/lb; production was 200–230 koz in the first half of 2026 (100% basis).",
        "Total capex of $9M 2030 budget, sustaining (708) and project −708, close to 1.6 thousand gold ounces.",
        "Grade 2.50 g/t, 2.50 grams per tonne, 3.40 to 3.75 Moz, US$1.6–1.8 thousand/oz, equity share, by-product.",
        "nine months of 2026, 9M2026, 2026Q2, 2023–25, 2025FY, approximately 1.6 thousand, consolidated, ATTRIBUTABLE",
        "170141183460469231731687303715884105727 -170141183460469231731687303715884105728 1,,000 "
        "0.000000000000000000000000000000000000001 (-708) ($708) -US$708 .50 1.60 2.50 million 9m USD",
    ]
    seeds["numtok"] += [bytes([s]) + d.encode() for d in drafts for s in (0, 3, 6)]

    # lint: sentences that the synthetic lane verifies (cited by the synthetic claims' ids, and by discovery), a wrong
    # claim, two links in one statement, `fmine:#n` citations, and the numtok drafts. Selector bit 0 is discovery.
    a = "Site A Q1 2030 ownership basis unprinted"
    aisc, cost = "fmine:clm_afd8b7eff0ccefec3fbd9260f8994c6f", "fmine:clm_4390c0e9057991c3ff58e041b122d613"
    cited = [
        f"{a} AISC per ounce sold is [$1,250/oz]({aisc}).\n{a} cost of sales per ounce sold is [$1,250/oz]({cost}).",
        f"{a} AISC per ounce sold is [$1,260/oz]({cost}). Site A Q1 2030 AISC was [$1,250/oz]({aisc}) and "
        f"[$1,250/oz]({cost}).",
        f"{a} AISC per\nounce sold is\r\n[$1,250/oz](fmine:#7); Site H Q1 2030 AISC was [1,667](fmine:#42) [x](fmine:#",
    ]
    plain = [f"{a} AISC per ounce sold is $1,250/oz. {a} cost of sales per ounce sold is $1,250/oz.",
             "Site Bb's AISC was $2,000/oz in Q1 2030; Region North AISC per ounce sold was $2,830/oz in Q1 2030."]
    seeds["lint"] += [bytes([s]) + d.encode() for d in cited for s in (0, 6)]
    seeds["lint"] += [bytes([s]) + d.encode() for d in plain + drafts for s in (1, 7)]

    # zip_inflate: stored and deflated valid ZIP workbooks plus synthetic (name, body) pairs separated by 0xFF.
    seeds["zip_inflate"] += [
        b"\x00" + workbook(zipfile.ZIP_STORED),
        b"\x00" + workbook(zipfile.ZIP_DEFLATED),
        b"\x01a.txt\xffhello\xffdir/b.bin\xff\x00\x01\x02\x03",
        b"\x01empty.dat\xff",
    ]

    # intercept: grammar phrases (including / within / single / default hole) and cited-mode NUL-separated rows.
    seeds["intercept"] += [
        b"\x00Hole FM24-209D: 1.6 m @ 30.6 g/t within 16.3 m @ 47.07 g/t",
        b"\x00DDH-001: 18.5 m @ 6.40 g/t Au from 120.5 m to 139.0 m including 2.5 m @ 24.00 g/t Au",
        b"\x00RC-14: 32.8 ft @ 0.45 oz/st AuEq",
        b"\x0012.0 m @ 1.85% Cu\x00SYN-01",
        b"\x01SYN-01\x00120.5\x00139.0\x0018.5\x006.40\x00Au",
        b"\x07SYN-02\x00\x00\x0032.8\x000.45\x00AuEq",
    ]

    # met_balance: one synthetic CSV per recovery-led dialect family (Refuse and Strip policies) plus malformed tokens.
    met_families = ("met_balance_month_v1", "met_sampler_record_v1", "met_assay_record_v1",
                    "met_shipment_v1", "met_feed_tag_v1")
    for fam_idx, fam_id in enumerate(met_families):
        cols = dialects.get(fam_id, [])
        if cols:
            head = ",".join(c for c, _, _ in cols)
            r1 = ",".join(cell(c, u, p, 1) for c, u, p in cols)
            r2 = ",".join(cell(c, u, p, 2) for c, u, p in cols)
            csv_body = f"{head}\n{r1}\n{r2}\n".encode()
            seeds["met_balance"] += [
                bytes([fam_idx]) + csv_body,
                bytes([fam_idx | 0x08 | 0x10]) + csv_body,
            ]
    seeds["met_balance"].append(b"\x0091.9,91.67,1,234.50,-0.005%,bad..num,")

    # lab_certificate: valid PDF/CSV payloads under None, matching, and mismatched stated SHA-256 selectors.
    for sel in (0, 1, 2):
        seeds["lab_certificate"].append(
            bytes([sel]) + b"CERT-SYN-001\x00SYN-LAB\x00application/pdf\x00%PDF-1.4\n% synthetic lab cert\n"
        )
    seeds["lab_certificate"].append(b"\x00CERT-EMPTY\x00SYN-LAB\x00text/csv\x00")

    # redact: inline emails, phones, GPS pairs, repeated uppercase clauses, UTM northings, and NUL-split rows.
    seeds["redact"] += [
        b"\x01Synthetic Person\x004500000\x002026-0001\x00CONTACT: Alice <alice@example.invalid>; tel: 555-123-4567; -12.3456,25.6789; SIGNED BY: Bob",
        b"\x00\x004500000\x001045821\x00" + b"tel:555-0100; " * 32,
        b"\x01Name\x0012345.6\x00DH-01\x00Clean operational summary with zero PII tokens.",
    ]

    # minelib_report: valid UPIT+PREC+candidate triples, rounding enabled, block listing, and tampered digest.
    for sel, pick in ((2, ""), (0x52, "0 1 2 3"), (0x32, ""), (0x82, ""), (0x0f, "")):
        seeds["minelib_report"].append(bytes([sel]) + f"{upit}\0{prec}\0{pick}".encode())

    # evidence_rows: canonical EVDR and DECR bodies (mode bit 0 selects DECR over EVDR; mode/2 selects shape mode).
    ev_body = (put_str("evid/syn/1") + put_str("syn:subject") + bytes([1, 0, 0, 3])
               + put_str("synthetic://source") + bytes(range(32)) + put_str("Table1!A1")
               + struct.pack("<q", 1_796_860_000_000_000_000) + b"\x00" + put_str("Synthetic evidence summary."))
    ev_frame = frame(b"EVDR", 1, ev_body)
    dec_body = (put_str("dec/syn/1") + put_str("BD-058") + put_str("syn:subject")
                + put_str("Adopt verified source") + put_str("Grounded in synthetic evidence.")
                + struct.pack("<I", 1) + hashlib.sha256(ev_frame).digest()
                + bytes([2]) + put_str("role:verifier") + struct.pack("<q", 1_796_860_000_000_000_000)
                + b"\x00" + b"\x00")
    dec_frame = frame(b"DECR", 1, dec_body)
    seeds["evidence_rows"] += [
        bytes([4]) + ev_body,
        bytes([0]) + ev_frame,
        bytes([5]) + dec_body,
        bytes([1]) + dec_frame,
    ]

    # col_array: canonical FMT-COL-1 (COL1 v1) chunks — empty chunk + 2-hole 3-row chunk with bbox & validity bitmap.
    def uvarint(v: int) -> bytes:
        out = bytearray()
        while True:
            b = v & 0x7F
            v >>= 7
            if v:
                b |= 0x80
            out.append(b)
            if not v:
                break
        return bytes(out)

    def svarint(v: int) -> bytes:
        zz = ((v << 1) ^ (v >> 63)) & 0xFFFFFFFFFFFFFFFF
        return uvarint(zz)

    empty_col_body = (
        struct.pack("<IIIII", 0, 0, 0, 0, 0)
        + b"\x00"
        + struct.pack("<ii", 0, 0)
        + struct.pack("<6d", 0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
    )
    delta_2hole = (
        svarint(0) + uvarint(1500)
        + svarint(500) + uvarint(1500)
        + svarint(1000) + uvarint(3000)
    )
    col_2hole_body = (
        struct.pack("<II", 3, 2)
        + put_str("DDH-001") + put_str("DDH-002")
        + struct.pack("<IIIII", 2, 0, 2, 1, 3)
        + struct.pack("<I", len(delta_2hole)) + delta_2hole
        + struct.pack("<HHH", 7, 7 | (0b101 << 12), 4095 | (0b010 << 12))
        + struct.pack("<IQ", 1, 0b101)
        + struct.pack("<3d", 1.25, 2.65, 0.04)
        + struct.pack("<3d", 0.0, 2.70, 0.01)
        + struct.pack("<3d", 12.5, 2.80, 0.25)
        + b"\x01"
        + struct.pack("<ii", 0, 4000)
        + struct.pack("<6d", 100.0, 200.0, -52.0, 150.0, 250.0, -10.0)
    )
    seeds["col_array"] += [
        bytes([2]) + empty_col_body,
        bytes([0]) + frame(b"COL1", 1, empty_col_body),
        bytes([2]) + col_2hole_body,
        bytes([0]) + frame(b"COL1", 1, col_2hole_body),
    ]

    # postidx_wire: minimal FMT-POSTIDX-1 (PIDX v1) run + hostile OOM probe.
    pidx_empty_body = (
        struct.pack("<Q", 1) + put_str("public") + struct.pack("<IQ", 0, 0) + struct.pack("<I", 0)
        + bytes(32)
    )
    pidx_oom_body = struct.pack("<Q", 1) + put_str("public") + struct.pack("<IQ", 10_000_000, 0)
    seeds["postidx_wire"] += [
        bytes([2]) + pidx_empty_body,
        bytes([0]) + frame(b"PIDX", 1, pidx_empty_body),
        bytes([2]) + pidx_oom_body,
    ]

    # macaroon: FMT-MAC-1 v1 token with 1 first-party Scope caveat + non-zero sig, plus third-party tag probe.
    mac_body = (
        put_str("k-fuzz") + put_str("tok-001") + put_str("site:syn")
        + struct.pack("<I", 1) + bytes([1, 2]) + put_str("read:public")
        + bytes([0xAB] * 32)
    )
    mac_third = (
        put_str("k-fuzz") + put_str("tok-002") + put_str("site:syn")
        + struct.pack("<I", 1) + bytes([2])
        + bytes([0xCD] * 32)
    )
    seeds["macaroon"] += [
        bytes([2]) + mac_body,
        bytes([0]) + frame(b"MAC1", 1, mac_body),
        bytes([2]) + mac_third,
    ]

    # sync_wire: SYNM (kind 0), VVER (kind 1), SCER (kind 2), OBSR (kind 3); shape_mode=2 -> mode = (2<<2)|kind.
    chunk_d = hashlib.sha256(b"syn-chunk-0").digest()
    synm_empty = hashlib.sha256(b"FMINE:CAS:EMPTY").digest() + struct.pack("<QII", 0, 4096, 0)
    vver_body = (
        struct.pack("<I", 1) + put_str("cell/syn/01")
        + struct.pack("<QQ", 1, 5) + chunk_d + struct.pack("<q", 1_796_860_000_000_000_000)
    )
    scer_body = (
        put_str("cell/syn/01") + struct.pack("<QQQ", 1, 1, 5)
        + chunk_d + chunk_d + struct.pack("<I", 0)
    )
    seeds["sync_wire"] += [
        bytes([(2 << 2) | 0]) + synm_empty,
        bytes([(0 << 2) | 0]) + frame(b"SYNM", 1, synm_empty),
        bytes([(2 << 2) | 1]) + vver_body,
        bytes([(0 << 2) | 1]) + frame(b"VVER", 1, vver_body),
        bytes([(2 << 2) | 2]) + scer_body,
        bytes([(2 << 2) | 3]) + put_str("tx-1") + put_str("lease-1") + bytes([0]),
    ]

    # core_certs: CERT (kind 0), PCERT (kind 1), FOUT (kind 2); shape_mode=2 -> mode = 2*3 + kind.
    fout_body = (
        put_str("BK-SYN") + put_str("SYN1") + put_str("LE-SYN")
        + put_str("2027-P01") + put_str("fmine1:BK-SYN:post:2027-P01:g0")
        + put_str("2027-01-31") + put_str('{"ok":true}')
        + bytes([0x11] * 16) + bytes([0x22] * 32)
    )
    seeds["core_certs"] += [
        bytes([2 * 3 + 0]) + put_str("syn") + put_str("rev") + bytes([0]) + struct.pack("<QI", 1, 0),
        bytes([2 * 3 + 1]) + put_str("plan-1") + bytes([0]) + put_str("rev"),
        bytes([2 * 3 + 2]) + fout_body,
        bytes([0 * 3 + 2]) + frame(b"FOUT", 1, fout_body),
    ]

    # fmt_post_1: FMT-POST-1 header + unit_decimals probe (mode=2 frames payload with valid CRC32C).
    post_probe = (
        put_str("fmine1:BK:post:SYN1:2027-P01:g0") + put_str("bullion")
        + put_str("b0") + put_str("2027-01-31") + put_str("split0")
        + struct.pack("<I", 1) + put_str("USD") + bytes([2])
        + struct.pack("<I", 1)
    )
    seeds["fmt_post_1"] += [
        bytes([2]) + post_probe,
        bytes([0]) + frame(b"POST", 1, post_probe),
    ]

    # telemetry_wire: mode 0 raw TELS, mode 1 framed TELS, mode 2 structured multi-signal builder input.
    tels_probe = (
        put_str("syn_site") + struct.pack("<Q", 0) + bytes([4])
        + struct.pack("<QQQI", 1000, 2000, 1, 1)
        + struct.pack("<I", 7) + bytes([0]) + struct.pack("<I", 1)
        + struct.pack("<QqH", 1000, 42, 0)
        + bytes([0xAA] * 32)
    )
    tels_synth = bytes([0]) + struct.pack("<H", 100) + struct.pack("<q", 12345) + bytes([254]) + struct.pack("<H", 0)
    tels_synth += bytes([1]) + struct.pack("<H", 50) + struct.pack("<q", 500) + bytes([0]) + struct.pack("<H", 0x8000)
    seeds["telemetry_wire"] += [
        bytes([1]) + tels_probe,
        bytes([0]) + frame(b"TELS", 1, tels_probe),
        bytes([2]) + tels_synth,
    ]

    # claim_repr: selector bit 0 chooses DIST (0) vs REPR (1); bit 1 frames body with valid FMNE CRC32C.
    dist_normal = bytes([2]) + struct.pack("<dd", 3.5, 0.4)
    dist_dir = bytes([8]) + struct.pack("<I", 2) + struct.pack("<dd", 1.5, 2.5)
    repr_dist = bytes([2]) + dist_normal
    repr_interval = bytes([3]) + struct.pack("<dd", 1.0, 2.0) + bytes([0])
    seeds["claim_repr"] += [
        bytes([2]) + dist_normal,
        bytes([0]) + frame(b"DIST", 1, dist_normal),
        bytes([2]) + dist_dir,
        bytes([3]) + repr_dist,
        bytes([3]) + repr_interval,
    ]

    # reserves_wire: selector & 3 chooses CPAC (0), ESTM (1), QPDP (2), RSLG (3); bit 2 frames with valid CRC32C.
    qpdp_probe = (
        put_str("DISP-1") + put_str("DEP-SYN") + put_str("v1") + bytes([0x11] * 32)
        + bytes([2]) + put_str("syn-harness") + bytes([1]) + struct.pack("<I", 0)
        + struct.pack("<HBB", 2026, 12, 10) + bytes([0x22] * 32) + put_str("ok") + bytes([0])
    )
    seeds["reserves_wire"] += [
        bytes([4 | 0]) + put_str("ACT-1") + put_str("DEP-SYN"),
        bytes([4 | 1]) + put_str("EST-1") + put_str("DEP-SYN"),
        bytes([4 | 2]) + qpdp_probe,
        bytes([0 | 2]) + frame(b"QPDP", 1, qpdp_probe),
        bytes([4 | 3]) + bytes([1]) + struct.pack("<I", 4) + b"FMNE" + bytes([0]),
    ]

    # recon_cert: mode 0 raw RCRT, mode 1 wraps inner RCRB body with matching SHA-256 + BLAKE3 inside RCRT.
    rcrb_probe = (
        put_str("SYN-SITE") + put_str("2026Q2") + put_str("rev-1")
        + struct.pack("<Q", 42) + struct.pack("<I", 0)
    )
    seeds["recon_cert"] += [
        bytes([1]) + rcrb_probe,
        bytes([0]) + frame(b"RCRT", 1, rcrb_probe),
    ]

    # drlr_wire: DRLR v1 Corebox records (selector bit 0 = 1 wraps body with valid FMNE CRC32C).
    quad_stamp = struct.pack("<qqqqq", 1000, 2000, 3000, 4000, 5000)
    pos_design = (
        put_str("EPSG:32611")
        + struct.pack("<ddd", 540_000.0, 4_540_000.0, 1_500.0)
        + bytes([1])
        + struct.pack("<dd", 0.2, 0.3)
    )
    drlr_collar = (
        bytes([1]) + put_str("DDH-SYN-01") + bytes([1]) + put_str("SYN-PROG")
        + bytes([1]) + pos_design + bytes([0]) + bytes([0])
    )
    drlr_invalid_collar = (
        bytes([1]) + put_str("DDH-BAD-01") + bytes([1]) + put_str("SYN-PROG")
        + bytes([0, 0]) + bytes([0])
    )
    drlr_structure = (
        bytes([15]) + put_str("STR-01") + put_str("DDH-SYN-01") + struct.pack("<Q", 125_000)
        + bytes([1]) + struct.pack("<d", 45.0) + bytes([1]) + struct.pack("<d", 120.0)
        + struct.pack("<dd", 55.0, 210.0) + put_str("fault") + put_str("DOM-1")
        + quad_stamp + bytes([0])
    )
    drlr_density = (
        bytes([16]) + put_str("DEN-01") + put_str("DDH-SYN-01") + struct.pack("<QQ", 100_000, 102_000)
        + bytes([1, 1]) + struct.pack("<d", 2.75) + bytes([1]) + struct.pack("<d", 3.5)
        + put_str("DOM-1") + quad_stamp + bytes([0])
    )
    drlr_geomet = (
        bytes([17]) + put_str("GEO-01") + put_str("DDH-SYN-01")
        + struct.pack("<I", 1) + put_str("INT-01") + put_str("BWI") + put_str("LAB-SYN")
        + bytes([1]) + struct.pack("<d", 14.5) + bytes([0])
        + bytes([1]) + struct.pack("<d", 42.0) + bytes([1]) + struct.pack("<d", 89.2)
        + quad_stamp + bytes([0])
    )
    drlr_geotech = (
        bytes([18]) + put_str("GTC-01") + put_str("DDH-SYN-01") + struct.pack("<QQ", 50_000, 53_000)
        + bytes([1]) + struct.pack("<d", 82.0) + bytes([1]) + struct.pack("<d", 12.5)
        + bytes([1]) + struct.pack("<d", 68.0) + put_str("DOM-1")
        + quad_stamp + bytes([0])
    )
    drlr_oom_probe = bytes([17]) + put_str("GEO-OOM") + put_str("DDH-1") + struct.pack("<I", 10_000_000)
    seeds["drlr_wire"] += [
        bytes([1]) + drlr_collar,
        bytes([0]) + frame(b"DRLR", 1, drlr_collar),
        bytes([1]) + drlr_invalid_collar,
        bytes([1]) + drlr_structure,
        bytes([0]) + frame(b"DRLR", 1, drlr_structure),
        bytes([1]) + drlr_density,
        bytes([1]) + drlr_geomet,
        bytes([1]) + drlr_geotech,
        bytes([1]) + drlr_oom_probe,
    ]

    # mps: Pushback free-format MPS LP reader/writer + external .sol solution parser.
    mps_valid = (
        b"NAME SYNTHETIC_LP\n"
        b"OBJSENSE\n    MAX\n"
        b"ROWS\n N  OBJ\n L  R1\n G  R2\n E  R3\n"
        b"COLUMNS\n"
        b"    X1  OBJ  1.5  R1  1.0\n"
        b"    X1  R2  1.0\n"
        b"    X2  OBJ  2.0  R1  1.0\n"
        b"    X2  R3  -1.0\n"
        b"RHS\n    RHS  OBJ  -0.5  R1  4.0\n    RHS  R2  1.0  R3  2.0\n"
        b"RANGES\n    RNG  R1  -1.5  R3  0.5\n"
        b"BOUNDS\n UP BND  X1  4.0\n MI BND  X2\n UP BND  X2  -0.5\n"
        b"ENDATA\n"
    )
    mps_int_marker = b"NAME INT\nROWS\n N OBJ\nCOLUMNS\n M1 'MARKER' 'INTORG'\nENDATA\n"
    mps_unicode_ws = "\u3000\u3000NAME foo\nROWS\n N OBJ\nENDATA\n".encode()
    mps_sol_cols = b"# solver primal\nC0 1.25\nC1 2.5\n"
    mps_sol_rows = b"# solver dual\nR0 -0.5\n"
    seeds["mps"] += [
        bytes([0]) + mps_valid,
        bytes([0]) + mps_int_marker,
        bytes([0]) + mps_unicode_ws,
        bytes([1]) + mps_sol_cols,
        bytes([1]) + mps_sol_rows,
        bytes([1]) + mps_valid + b"\x00" + mps_sol_cols,
    ]

    for target, items in seeds.items():
        d = out / target
        d.mkdir(parents=True, exist_ok=True)
        for i, item in enumerate(items):
            (d / f"seed-{i:02d}").write_bytes(item)
        print(f'{{"target":"{target}","seeds":{len(items)}}}')


if __name__ == "__main__":
    main()
