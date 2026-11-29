"""Write LAS files with laspy and record laspy's own reading of them, for fmine-io's LAS reader (bd-196, GATE-PORT-01).

Usage: python3 -I scripts/oracle/laspy_las/assemble.py <empty dir> > fixtures/fmine-io/laspy_las.txt

1. Fetches the laspy 2.7.0 wheel from PyPI, checks its sha256 and unpacks only its package into the empty directory.
   laspy is BSD-2-Clause; nothing of it is kept in this repository. numpy comes from the running Python.
2. Writes LAS 1.4 files in every point data record format, 0 to 10, from seeded values at UTM scale, plus one with
   extra bytes per point, one with an extended VLR of 70,144 bytes (more than a VLR's u16 length can hold), and LAS 1.2 and 1.3 files, which fmine-io's LAS 1.4 reader
   refuses. Creation date, system identifier and generating software are fixed so that the bytes repeat.
3. Reads each file back with laspy.read. For each one, stdout gets `las <name> <n>` and the n bytes in hex, 64 to a
   line, then laspy's reading, one fact per line, up to `end`:
   - `expect ok` or `expect refuse <reason>`, which is this repository's policy for the file, not laspy's;
   - `header` fields, `scale`, `offset`, `min`, `max`, and `vlr` / `evlr` lines (user id, record id, description,
     payload sha256);
   - the synthetic, key-point, withheld, overlap, scan-direction and edge-of-flight-line bits and the scanner
     channel are set at random but not reported; they share bytes with the returns and the classification;
   - one `p` line per point: x, y, z as laspy scales them (X * scale + offset), intensity, return number, number of
     returns, classification, the raw scan angle (degrees for formats 0-5, units of 0.006 degrees for 6-10), user
     data, point source id, then GPS time, red green blue and NIR where the format has them, `-` where it does not.
   Floats are written with `repr`, which reads back to the same binary64.

stderr gets inputs_digest, the sha256 of the line `sha256:<hex> <wheel>`, and outputs_digest, the sha256 of stdout.
"""

import datetime
import hashlib
import io
import os
import sys
import urllib.request
import zipfile

AGENT = "OpenAI File Downloader, XaiImageApiFetch/1.0"
WHEEL = ("laspy-2.7.0-py3-none-any.whl",
         "https://files.pythonhosted.org/packages/ed/fb/ae27ebca327117e35cc717a3a87afdcbbf10d5aac52e405d16ebe777357e/",
         "15f5344c62a1023461996bdf5d1ba5fdd813e96694a524fee712931134f3792f", "laspy/")
WKT_32641 = ('PROJCS["WGS 84 / UTM zone 41N",GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563,'
             'AUTHORITY["EPSG","7030"]],AUTHORITY["EPSG","6326"]],PRIMEM["Greenwich",0,AUTHORITY["EPSG","8901"]],'
             'UNIT["degree",0.0174532925199433,AUTHORITY["EPSG","9122"]],AUTHORITY["EPSG","4326"]],'
             'PROJECTION["Transverse_Mercator"],PARAMETER["latitude_of_origin",0],PARAMETER["central_meridian",63],'
             'PARAMETER["scale_factor",0.9996],PARAMETER["false_easting",500000],PARAMETER["false_northing",0],'
             'UNIT["metre",1,AUTHORITY["EPSG","9001"]],AXIS["Easting",EAST],AXIS["Northing",NORTH],'
             'AUTHORITY["EPSG","32641"]]')


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def fetch(work):
    """The wheel, checked against its pinned sha256; only its package is unpacked, member by member."""
    name, path, want, prefix = WHEEL
    dest = os.path.realpath(os.path.join(work, "site"))
    req = urllib.request.Request(path + name, headers={"User-Agent": AGENT})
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
    return dest, [f"sha256:{got} {name}"]


def f(v):
    return repr(float(v))


def files(laspy, np):
    """(name, expectation, LAS bytes) for each file of the corpus."""
    rng = np.random.default_rng(0x1A5)
    out = []

    def build(version, fmt, n, scale, offset, wkt=False, extra=False, evlr=False):
        hdr = laspy.LasHeader(point_format=fmt, version=version)
        hdr.scales = np.array(scale)
        hdr.offsets = np.array(offset)
        hdr.creation_date = datetime.date(2026, 11, 28)
        hdr.system_identifier = "fmine bd-196 oracle"
        hdr.generating_software = f"laspy {laspy.__version__}"
        hdr.file_source_id = int(rng.integers(0, 65536))
        if wkt:
            hdr.vlrs.append(laspy.vlrs.known.WktCoordinateSystemVlr(WKT_32641))
            hdr.global_encoding.wkt = True
        las = laspy.LasData(hdr)
        if extra:
            las.add_extra_dim(laspy.ExtraBytesParams(name="grade_gpt", type=np.float32))
        x = offset[0] + rng.uniform(-2_000.0, 2_000.0, n)
        y = offset[1] + rng.uniform(-2_000.0, 2_000.0, n)
        z = rng.uniform(850.0, 1_450.0, n)
        las.x, las.y, las.z = x, y, z
        las.intensity = rng.integers(0, 65536, n, dtype=np.uint16)
        top = 7 if fmt < 6 else 15
        returns = rng.integers(1, top + 1, n)
        las.number_of_returns = returns
        las.return_number = np.array([rng.integers(1, r + 1) for r in returns])
        las.classification = rng.choice([1, 2, 3, 6, 7, 9, 17, 31 if fmt < 6 else 64], n).astype(np.uint8)
        if fmt < 6:
            las.scan_angle_rank = rng.integers(-90, 91, n, dtype=np.int8)
        else:
            las.scan_angle = rng.integers(-30_000, 30_001, n, dtype=np.int16)
        las.user_data = rng.integers(0, 256, n, dtype=np.uint8)
        las.point_source_id = rng.integers(0, 65536, n, dtype=np.uint16)
        dims = set(las.point_format.dimension_names)
        # The flag bits that share bytes with the returns and the classification, set at random so that a reader
        # that does not mask them reads wrong values.
        for flag in ("synthetic", "key_point", "withheld", "overlap", "scan_direction_flag", "edge_of_flight_line"):
            if flag in dims:
                las[flag] = rng.integers(0, 2, n).astype(bool)
        if "scanner_channel" in dims:
            las.scanner_channel = rng.integers(0, 4, n, dtype=np.uint8)
        if "gps_time" in dims:
            las.gps_time = 1.4e9 + rng.uniform(0.0, 86_400.0, n)
        if "red" in dims:
            las.red, las.green, las.blue = (rng.integers(0, 65536, n, dtype=np.uint16) for _ in range(3))
        if "nir" in dims:
            las.nir = rng.integers(0, 65536, n, dtype=np.uint16)
        if extra:
            las.grade_gpt = rng.uniform(0.0, 12.0, n).astype(np.float32)
        if evlr:
            las.evlrs = laspy.vlrs.vlrlist.VLRList()
            las.evlrs.append(laspy.VLR(user_id="fmine", record_id=4196, description="extended record",
                                       record_data=bytes(range(256)) * 274))
        stream = io.BytesIO()
        las.write(stream)
        return stream.getvalue()

    utm_n = [500_000.0, 7_000_000.0, 0.0]
    utm_s = [400_000.0, 9_100_000.0, 1_000.0]
    for fmt in range(11):
        offset = utm_n if fmt % 2 == 0 else utm_s
        scale = [0.001, 0.001, 0.001] if fmt < 6 else [0.0001, 0.0001, 0.001]
        out.append((f"las14_format{fmt}", "ok", build("1.4", fmt, 24, scale, offset, wkt=fmt >= 6)))
    out.append(("las14_format6_extra_bytes", "ok",
                build("1.4", 6, 16, [0.01, 0.01, 0.01], utm_n, wkt=True, extra=True)))
    out.append(("las14_format7_evlr", "ok", build("1.4", 7, 16, [0.001, 0.001, 0.001], utm_s, wkt=True, evlr=True)))
    out.append(("las12_format3", "refuse version", build("1.2", 3, 8, [0.01, 0.01, 0.01], utm_n)))
    out.append(("las13_format1", "refuse version", build("1.3", 1, 8, [0.01, 0.01, 0.01], utm_s)))
    return out


def answers(laspy, name, expect, data):
    """laspy's reading of one LAS file, one fact per line."""
    las = laspy.read(io.BytesIO(data))
    h = las.header
    lines = [f"file {name}", f"expect {expect}"]
    fmt = h.point_format.id
    lines.append(f"header {h.version.major} {h.version.minor} {fmt} {h.point_format.size} {h.point_count} "
                 f"{h.file_source_id} {int(h.global_encoding.value)} {len(h.vlrs)} {len(las.evlrs or [])} "
                 f"{h.creation_date.timetuple().tm_yday} {h.creation_date.year}")
    lines.append(f"names {h.system_identifier.replace(' ', '_')} {h.generating_software.replace(' ', '_')}")
    for key, v in (("scale", h.scales), ("offset", h.offsets), ("min", h.mins), ("max", h.maxs)):
        lines.append(f"{key} " + " ".join(f(c) for c in v))
    for kind, vlrs in (("vlr", h.vlrs), ("evlr", las.evlrs or [])):
        for v in vlrs:
            payload = v.record_data_bytes() if hasattr(v, "record_data_bytes") else v.record_data
            lines.append(f"{kind} {v.user_id.replace(' ', '_')} {v.record_id} {sha256(bytes(payload))} "
                         f"{v.description.replace(' ', '_') or '-'}")
    dims = set(las.point_format.dimension_names)
    scan = las.scan_angle_rank if fmt < 6 else las.scan_angle
    for i in range(len(las.points)):
        row = [f(las.x[i]), f(las.y[i]), f(las.z[i]), int(las.intensity[i]), int(las.return_number[i]),
               int(las.number_of_returns[i]), int(las.classification[i]), int(scan[i]), int(las.user_data[i]),
               int(las.point_source_id[i]),
               f(las.gps_time[i]) if "gps_time" in dims else "-",
               " ".join(str(int(c[i])) for c in (las.red, las.green, las.blue)) if "red" in dims else "- - -",
               int(las.nir[i]) if "nir" in dims else "-"]
        lines.append("p " + " ".join(str(c) for c in row))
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
    import laspy
    import numpy as np

    if laspy.__version__ != "2.7.0":
        sys.exit(f"laspy {laspy.__version__} imported, expected the pinned 2.7.0")
    report = ["# laspy 2.7.0 wrote each LAS file below and read it back (bd-196, GATE-PORT-01); see the capture record."]
    for name, expect, data in files(laspy, np):
        hexed = data.hex()
        report.append(f"las {name}.las {len(data)}")
        report += [hexed[k:k + 128] for k in range(0, len(hexed), 128)]
        report += answers(laspy, f"{name}.las", expect, data)
    text = ("\n".join(report) + "\n").encode("ascii")
    sys.stdout.buffer.write(text)
    print(f"inputs_digest sha256:{sha256(('\n'.join(inputs) + '\n').encode())}", file=sys.stderr)
    print(f"outputs_digest sha256:{sha256(text)}", file=sys.stderr)
    print(inputs[0], file=sys.stderr)
    print(f"laspy {laspy.__version__}; numpy {np.__version__}; Python {sys.version.split()[0]}", file=sys.stderr)


if __name__ == "__main__":
    main()
