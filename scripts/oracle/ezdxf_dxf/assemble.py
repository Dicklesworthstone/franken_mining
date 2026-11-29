"""Write a DXF corpus with ezdxf and record ezdxf's own reading of it, for fmine-io's DXF reader (bd-195, GATE-PORT-01).

Usage: python3 -I scripts/oracle/ezdxf_dxf/assemble.py <empty dir> > fixtures/fmine-io/ezdxf_dxf.txt

1. Fetches the ezdxf 1.4.5 wheel and its three pure-Python dependencies from PyPI, checks each sha256 and unpacks
   only each wheel's package into the empty directory. ezdxf, pyparsing and fontTools are MIT, typing_extensions
   PSF-2.0. Nothing of them is kept in this repository. numpy comes from the running Python.
2. Builds nine drawings with ezdxf's writer, from seeded coordinates, with `write_fixed_meta_data_for_testing` so that
   the bytes repeat.
3. Reads each drawing back with ezdxf's reader. For each one, stdout gets `dxf <name> <n>` and the n lines ezdxf
   wrote, then ezdxf's reading, one fact per line, up to `end`:
   - `file <name> <$ACADVER> units <$INSUNITS or none>`, and `expect ok` or `expect refuse <reason>`, which is this
     repository's policy for the file, not ezdxf's;
   - every model-space entity in WCS: `point`, `line`, `face` (3DFACE's four corners), `lwpolyline`
     (`vertices_in_wcs`), `polyline 2d|3d` (`points_in_wcs`), and `polyface` followed by one `pff` line per face
     (`MeshBuilder.from_polyface`);
   - the facts the reader refuses on: `bulge` (a non-zero bulge), `extrusion` (a 2D polyline's extrusion when it is
     not +Z), `fit` (a curve- or spline-fit POLYLINE);
   - what the reader skips: `polymesh`, `other <type>`, and `paperspace <type>` for the active paper-space layout;
   - `volume <layer> <v> <exact>` for each layer whose faces close: v is `MeshDiagnose.volume`, which sums binary64
     tetrahedra about the origin and so loses digits at UTM-sized coordinates; exact is the exact rational volume of
     the same faces (fractions.Fraction, each face fanned from its first corner), rounded once to binary64.
   Floats are written with `repr`, which reads back to the same binary64.

stderr gets inputs_digest, the sha256 of the lines `sha256:<hex> <wheel>`, and outputs_digest, the sha256 of stdout.
"""

import fractions
import hashlib
import io
import math
import os
import random
import sys
import urllib.request
import zipfile

AGENT = "OpenAI File Downloader, XaiImageApiFetch/1.0"
FILES = "https://files.pythonhosted.org/packages/"
WHEELS = [
    ("ezdxf-1.4.5-py3-none-any.whl", "fb/d7/9f420747a1edf562cabff228f8d1f7a16530ad021ea6f84c775ca15dec9b/",
     "70a79ec7d40990f60453e3c87ffe9f668907ee061cf6f4c0a3794d032ec2b40e", "ezdxf/"),
    ("pyparsing-3.3.3-py3-none-any.whl", "38/bb/d215ee7c73b61497b28a5503f9f53523f294fcc936762b7caf90e0c1c2b5/",
     "ece8c00a69cf01b45d0b1dedabb469c90d8caf996d4fda40f147627a122849a4", "pyparsing/"),
    ("typing_extensions-4.16.0-py3-none-any.whl", "49/d3/b8441a820a491ddfc024b0b0cf0393375b75ea13866d9c66727e54c2fc80/",
     "481caa481374e813c1b176ada14e97f1f67a4539ce9cfeb3f350d78d6370c2e8", "typing_extensions.py"),
    ("fonttools-4.68.0-py3-none-any.whl", "35/74/4ea331ecc65ba05a58b1e4e8ccd604c8a15565f876dfbf93fc2a2ea2e22b/",
     "d76f8fdcb6936f5e1045a0c9dd721a4bf11112e60d1e243bfa1d39f06a8b3104", "fontTools/"),
]


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def fetch(work):
    """Each wheel, checked against its pinned sha256; only its package is unpacked, member by member."""
    dest = os.path.realpath(os.path.join(work, "site"))
    lines = []
    for name, path, want, prefix in WHEELS:
        req = urllib.request.Request(FILES + path + name, headers={"User-Agent": AGENT})
        with urllib.request.urlopen(req, timeout=120) as resp:
            data = resp.read()
        got = sha256(data)
        if got != want:
            sys.exit(f"{name}: sha256 {got}, expected {want}")
        wheel = os.path.join(work, name)
        with open(wheel, "wb") as fh:
            fh.write(data)
        with zipfile.ZipFile(wheel) as z:
            for info in z.infolist():
                if info.is_dir() or not info.filename.startswith(prefix):
                    continue
                target = os.path.realpath(os.path.join(dest, info.filename))
                if os.path.commonpath([target, dest]) != dest:
                    sys.exit(f"{name}: member {info.filename!r} resolves outside {dest}")
                os.makedirs(os.path.dirname(target), exist_ok=True)
                with z.open(info) as src, open(target, "wb") as out:
                    out.write(src.read())
        lines.append(f"sha256:{got} {name}")
    return dest, lines


def f(v):
    return repr(float(v))


def xyz(p):
    return f"{f(p[0])} {f(p[1])} {f(p[2])}"


def utm(rng, z_lo=900.0, z_hi=1500.0, digits=4):
    """A seeded point at UTM scale, rounded to `digits` decimals as survey data is."""
    return (round(rng.uniform(400_000.0, 600_000.0), digits), round(rng.uniform(6_900_000.0, 7_100_000.0), digits),
            round(rng.uniform(z_lo, z_hi), digits))


def contour(rng, cx, cy, n, r):
    """A seeded star-shaped closed contour of `n` vertices around (cx, cy)."""
    return [(round(cx + r * (0.7 + 0.3 * rng.random()) * math.cos(2 * math.pi * k / n), 3),
             round(cy + r * (0.7 + 0.3 * rng.random()) * math.sin(2 * math.pi * k / n), 3)) for k in range(n)]


def exact_volume(mb):
    """The exact volume enclosed by a MeshBuilder's faces, each fanned from its first corner, as the nearest binary64."""
    six = fractions.Fraction(0)
    for face in mb.faces:
        p = [tuple(fractions.Fraction(c) for c in mb.vertices[i]) for i in face]
        a = p[0]
        for b, c in zip(p[1:-1], p[2:]):
            six += (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]))
    return float(six / 6)


def drawings(ezdxf, forms):
    """(name, expectation, drawing) for each file of the corpus."""
    rng = random.Random(0xD8F5)
    out = []

    # Every supported entity at UTM scale, with survey-rounded and full-precision coordinates, and the entities the
    # reader skips: a polygon mesh, a circle, text, an INSERT of a block holding a 3DFACE, and a paper-space line.
    doc = ezdxf.new("R2000")
    doc.units = 6
    msp = doc.modelspace()
    for _ in range(5):
        msp.add_point(utm(rng), dxfattribs={"layer": "COLLARS"})
    msp.add_point((rng.uniform(4e5, 6e5), rng.uniform(6.9e6, 7.1e6), rng.uniform(900, 1500)),
                  dxfattribs={"layer": "COLLARS"})
    for _ in range(4):
        msp.add_line(utm(rng), utm(rng), dxfattribs={"layer": "FAULTS"})
    for _ in range(3):
        msp.add_3dface([utm(rng), utm(rng), utm(rng)], dxfattribs={"layer": "DTM"})
    for _ in range(2):
        msp.add_3dface([utm(rng), utm(rng), utm(rng), utm(rng)], dxfattribs={"layer": "DTM"})
    a, b, c = utm(rng), utm(rng), utm(rng)
    msp.add_3dface([a, b, c, a], dxfattribs={"layer": "DTM"})
    cx, cy, _ = utm(rng)
    msp.add_lwpolyline(contour(rng, cx, cy, 12, 250.0), close=True, format="xy",
                       dxfattribs={"layer": "CONT_1200", "elevation": 1200.0})
    msp.add_lwpolyline(contour(rng, cx, cy, 7, 90.0), format="xy", dxfattribs={"layer": "CONT_0"})
    msp.add_lwpolyline([(x, y, 0.0) for x, y in contour(rng, cx, cy, 5, 60.0)], format="xyb",
                       dxfattribs={"layer": "CONT_ZERO_BULGE", "elevation": 1210.25})
    # Mirrored: extrusion -Z, so WCS is (-x, y, -z) of the OCS values.
    msp.add_lwpolyline(contour(rng, -cx, cy, 9, 120.0), close=True, format="xy",
                       dxfattribs={"layer": "CONT_MIRROR", "elevation": -1215.0, "extrusion": (0.0, 0.0, -1.0)})
    p2 = msp.add_polyline2d(contour(rng, cx, cy, 10, 300.0),
                            dxfattribs={"layer": "CONT_P2", "elevation": (0, 0, 1250.5)})
    p2.close(True)
    # No elevation, heights on the vertices: ezdxf keeps each vertex's z.
    msp.add_polyline2d([(x, y, 1180.0 + k) for k, (x, y) in enumerate(contour(rng, cx, cy, 6, 200.0))],
                       dxfattribs={"layer": "CONT_VZ"})
    msp.add_polyline3d([utm(rng) for _ in range(6)], dxfattribs={"layer": "RAMP"})
    mesh = msp.add_polymesh(size=(3, 4), dxfattribs={"layer": "GRID"})
    for m in range(3):
        for n in range(4):
            mesh.set_mesh_vertex((m, n), (cx + 10.0 * m, cy + 10.0 * n, 1100.0 + m * n))
    msp.add_circle(utm(rng), radius=5.0, dxfattribs={"layer": "HOLES"})
    msp.add_text("pit 3", dxfattribs={"layer": "LABELS", "insert": utm(rng)})
    symbol = doc.blocks.new(name="COLLAR_SYMBOL")
    symbol.add_3dface([(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0)])
    msp.add_blockref("COLLAR_SYMBOL", utm(rng), dxfattribs={"layer": "SYMBOLS"})
    doc.paperspace().add_line((0.0, 0.0), (420.0, 297.0), dxfattribs={"layer": "SHEET"})
    out.append(("r2000_entities", "ok", doc))

    # Two closed solids: a stockpile frustum as a polyface mesh, a bench block as 3DFACEs.
    doc = ezdxf.new("R2000")
    doc.units = 6
    msp = doc.modelspace()
    cx, cy, cz = utm(rng, digits=2)
    pile = forms.cylinder(count=12, radius=40.0, top_radius=15.0, top_center=(0, 0, 18.0), caps=True)
    pile.translate(cx, cy, cz)
    pile.render_polyface(msp, dxfattribs={"layer": "STOCKPILE"})
    block = forms.cube(center=False)
    block.scale(25.0, 40.0, 10.0)
    block.translate(cx + 200.0, cy - 75.0, cz)
    block.render_3dfaces(msp, dxfattribs={"layer": "BENCH"})
    out.append(("r2000_solids", "ok", doc))

    # R12 has no $INSUNITS: the geometry reads, and `require_metres` refuses it.
    doc = ezdxf.new("R12")
    msp = doc.modelspace()
    cx, cy, _ = utm(rng)
    p2 = msp.add_polyline2d(contour(rng, cx, cy, 8, 150.0),
                            dxfattribs={"layer": "CONT_R12", "elevation": (0, 0, 1300.75)})
    p2.close(True)
    msp.add_polyline2d(contour(rng, -cx, cy, 7, 110.0),
                       dxfattribs={"layer": "CONT_R12_MIRROR", "elevation": (0, 0, -1305.5),
                                   "extrusion": (0.0, 0.0, -1.0)})
    msp.add_polyline3d([utm(rng) for _ in range(4)], dxfattribs={"layer": "TRACE"})
    face = msp.add_polyface(dxfattribs={"layer": "PAD"})
    face.append_faces([[utm(rng), utm(rng), utm(rng)], [utm(rng), utm(rng), utm(rng), utm(rng)]])
    face.optimize()
    out.append(("r12_polylines", "ok", doc))

    # Feet: the geometry reads, and `require_metres` refuses it.
    doc = ezdxf.new("R2000")
    doc.units = 2
    doc.modelspace().add_line(utm(rng), utm(rng), dxfattribs={"layer": "FT"})
    out.append(("r2000_feet", "ok", doc))

    # An arc segment on an LWPOLYLINE and on a 2D POLYLINE: never chord-approximated.
    doc = ezdxf.new("R2000")
    doc.units = 6
    cx, cy, _ = utm(rng)
    doc.modelspace().add_lwpolyline([(cx, cy, 0.0), (cx + 30.0, cy, 0.4142), (cx + 30.0, cy + 30.0, 0.0)],
                                    format="xyb", dxfattribs={"layer": "ARC_LW"})
    out.append(("r2000_lwpolyline_bulge", "refuse bulge", doc))
    doc = ezdxf.new("R12")
    doc.modelspace().add_polyline2d([(cx, cy, 0.0), (cx + 30.0, cy, -0.25), (cx + 30.0, cy + 30.0, 0.0)],
                                    format="xyb", dxfattribs={"layer": "ARC_P2"})
    out.append(("r12_polyline_bulge", "refuse bulge", doc))

    # A tilted plane (extrusion neither +Z nor -Z) on an LWPOLYLINE and on a 2D POLYLINE.
    doc = ezdxf.new("R2000")
    doc.units = 6
    doc.modelspace().add_lwpolyline([(1.0, 2.0), (31.0, 2.0), (31.0, 17.0)], format="xy",
                                    dxfattribs={"layer": "TILT_LW", "elevation": 5.0, "extrusion": (0.6, 0.0, 0.8)})
    out.append(("r2000_lwpolyline_tilted", "refuse extrusion", doc))
    doc = ezdxf.new("R12")
    doc.modelspace().add_polyline2d([(1.0, 2.0), (31.0, 2.0)],
                                    dxfattribs={"layer": "TILT_P2", "elevation": (0, 0, 5.0), "extrusion": (0.0, 0.8, 0.6)})
    out.append(("r12_polyline_tilted", "refuse extrusion", doc))

    # A spline-fit 2D POLYLINE: frame control points (vertex flag 16) and fit vertices (flag 8) in one vertex list.
    doc = ezdxf.new("R12")
    cx, cy, _ = utm(rng)
    fit = doc.modelspace().add_polyline2d([(cx, cy), (cx + 40.0, cy + 25.0), (cx + 80.0, cy)],
                                          dxfattribs={"layer": "SPLINE_P2", "elevation": (0, 0, 1190.0)})
    for v in fit.vertices:
        v.dxf.flags = 16
    fit.append_vertices([(cx + 20.0 * k, cy + 12.0 * math.sin(k * math.pi / 4)) for k in range(5)],
                        dxfattribs={"flags": 8})
    fit.dxf.flags = fit.dxf.flags | 4
    out.append(("r12_polyline_spline_fit", "refuse fit", doc))
    return out


def answers(ezdxf, MeshBuilder, name, expect, text):
    """ezdxf's reading of one saved drawing, one fact per line."""
    doc = ezdxf.read(io.StringIO(text))
    units = doc.header.get("$INSUNITS") if doc.dxfversion != "AC1009" else None
    lines = [f"file {name} {doc.dxfversion} units {'none' if units is None else int(units)}", f"expect {expect}"]
    closed = {}
    for e in doc.modelspace():
        t, layer = e.dxftype(), e.dxf.layer
        if " " in layer:
            sys.exit(f"{name}: layer {layer!r} has a space")
        if t == "POINT":
            lines.append(f"point {layer} {xyz(e.dxf.location)}")
        elif t == "LINE":
            lines.append(f"line {layer} {xyz(e.dxf.start)} {xyz(e.dxf.end)}")
        elif t == "3DFACE":
            lines.append(f"face {layer} " + " ".join(xyz(v) for v in e.wcs_vertices(close=False)))
            closed.setdefault(layer, MeshBuilder()).add_face(list(e.wcs_vertices(close=False)))
        elif t == "LWPOLYLINE":
            ext = e.dxf.extrusion
            if any(b != 0.0 for *_, b in e.get_points("xyb")):
                lines.append(f"bulge {layer}")
            if tuple(ext) != (0.0, 0.0, 1.0):
                lines.append(f"extrusion {layer} {xyz(ext)}")
            pts = list(e.vertices_in_wcs())
            lines.append(f"lwpolyline {layer} {int(e.closed)} {len(pts)} " + " ".join(xyz(p) for p in pts))
        elif t == "POLYLINE" and e.is_poly_face_mesh:
            mb = MeshBuilder.from_polyface(e)
            lines.append(f"polyface {layer} {len(mb.faces)}")
            for face in mb.faces:
                lines.append(f"pff {layer} " + " ".join(xyz(mb.vertices[i]) for i in face))
            closed[layer] = mb
        elif t == "POLYLINE" and e.is_polygon_mesh:
            lines.append(f"polymesh {layer} {e.dxf.m_count} {e.dxf.n_count}")
        elif t == "POLYLINE":
            mode = "2d" if e.is_2d_polyline else "3d"
            if e.dxf.flags & 6:
                lines.append(f"fit {layer} {e.dxf.flags}")
            if any(v.dxf.get("bulge", 0.0) != 0.0 for v in e.vertices):
                lines.append(f"bulge {layer}")
            if e.is_2d_polyline and tuple(e.dxf.extrusion) != (0.0, 0.0, 1.0):
                lines.append(f"extrusion {layer} {xyz(e.dxf.extrusion)}")
            pts = list(e.points_in_wcs())
            lines.append(f"polyline {mode} {layer} {int(e.is_closed)} {len(pts)} " + " ".join(xyz(p) for p in pts))
        else:
            lines.append(f"other {t} {layer}")
    for e in doc.paperspace():
        lines.append(f"paperspace {e.dxftype()} {e.dxf.layer}")
    for layer, mb in sorted(closed.items()):
        # Shared corners merged, so that edges are shared and a closed surface is recognised.
        diag = mb.optimize_vertices().diagnose()
        if diag.is_closed_surface:
            lines.append(f"volume {layer} {f(diag.volume())} {f(exact_volume(mb))}")
    lines.append("end")
    return lines


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    work = os.path.abspath(sys.argv[1])
    if os.listdir(work):
        sys.exit(f"{work} is not empty")
    site, inputs = fetch(work)
    sys.path.insert(0, site)
    import ezdxf
    import numpy
    from ezdxf.render import MeshBuilder, forms

    if ezdxf.__version__ != "1.4.5":
        sys.exit(f"ezdxf {ezdxf.__version__} imported, expected the pinned 1.4.5")
    ezdxf.options.write_fixed_meta_data_for_testing = True
    report = ["# ezdxf 1.4.5 wrote each DXF file below and read it back (bd-195, GATE-PORT-01); see the capture record."]
    for name, expect, doc in drawings(ezdxf, forms):
        stream = io.StringIO()
        doc.write(stream)
        text = stream.getvalue()
        if not text.endswith("\n") or "\r" in text:
            sys.exit(f"{name}: ezdxf's text does not end in a newline, or holds a carriage return")
        report.append(f"dxf {name}.dxf {text.count(chr(10))}")
        report.append(text[:-1])
        report += answers(ezdxf, MeshBuilder, f"{name}.dxf", expect, text)
    data = ("\n".join(report) + "\n").encode("ascii")
    sys.stdout.buffer.write(data)
    print(f"inputs_digest sha256:{sha256(('\n'.join(inputs) + '\n').encode())}", file=sys.stderr)
    print(f"outputs_digest sha256:{sha256(data)}", file=sys.stderr)
    for line in inputs:
        print(line, file=sys.stderr)
    print(f"ezdxf {ezdxf.__version__}; numpy {numpy.__version__}; Python {sys.version.split()[0]}", file=sys.stderr)


if __name__ == "__main__":
    main()
