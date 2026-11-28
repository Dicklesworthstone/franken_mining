"""Capture wellpathpy's minimum-curvature positions for fmine-drill's desurvey parity test (bd-238, PO-CORE-1).

Usage: python3 -I scripts/oracle/wellpathpy_desurvey/assemble.py <empty work dir> \
           > fixtures/fmine-drill/wellpathpy_desurvey.txt

1. Fetches the wellpathpy 0.5.2 wheel from PyPI, checks its sha256 and unpacks it into the work directory.
   wellpathpy is LGPL-3.0; nothing of it is kept in this repository, only its answers. It needs numpy.
2. Generates seeded holes. Station depths are whole millimetres from 0; azimuths and dips are decimal strings
   that both the oracle and the Rust test parse.
3. For each hole, wellpathpy's `deviation(md, inc, azi).minimum_curvature()` gives the station positions and its
   `resample(depths)` the positions between stations, on the circular arc. Inclination is 90 degrees plus
   fmine-drill's dip (dip is from horizontal, negative downward), and up is minus wellpathpy's vertical depth.
4. Prints, per hole, the stations, then the offset from the collar (east, north, up) at every station and at
   seeded depths between stations, 1 mm inside each end of every leg among them.

wellpathpy's resample cannot interpolate a leg whose two stations point the same way (its arc centre comes from a
normalised zero vector), so every leg here turns. The script exits if an output is not finite, or if resampling
at a station does not give the station's own position.

inputs_digest (stderr) is the sha256 of the lines `sha256:<hex> <name>` for the wheel and for the oracle's input,
the stations and query depths as written to <work>/desurvey.in.
"""

import hashlib
import math
import os
import random
import sys
import urllib.request
import zipfile

WHEEL = "wellpathpy-0.5.2-py2.py3-none-any.whl"
WHEEL_URL = ("https://files.pythonhosted.org/packages/f3/cf/284e8d5231846cf981f5d53cdb921e252a23f409f42d423589ceef0ed0f0/"
             + WHEEL)
WHEEL_SHA256 = "c73e6d33bdf6e5c47f3c8ff93697222c9681025040a7d6e0d4d2cd54804e43f7"
AGENT = "OpenAI File Downloader, XaiImageApiFetch/1.0"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def fetch(work):
    req = urllib.request.Request(WHEEL_URL, headers={"User-Agent": AGENT})
    with urllib.request.urlopen(req, timeout=60) as resp:
        data = resp.read()
    got = sha256(data)
    if got != WHEEL_SHA256:
        sys.exit(f"{WHEEL}: sha256 {got}, expected {WHEEL_SHA256}")
    path = os.path.join(work, WHEEL)
    with open(path, "wb") as f:
        f.write(data)
    # Only the package itself, member by member, each resolved inside the destination.
    dest = os.path.realpath(os.path.join(work, "wheel"))
    with zipfile.ZipFile(path) as z:
        for info in z.infolist():
            if info.is_dir() or not info.filename.startswith("wellpathpy/"):
                continue
            target = os.path.realpath(os.path.join(dest, info.filename))
            if os.path.commonpath([target, dest]) != dest:
                sys.exit(f"{WHEEL}: member {info.filename!r} resolves outside {dest}")
            os.makedirs(os.path.dirname(target), exist_ok=True)
            with z.open(info) as src, open(target, "wb") as out:
                out.write(src.read())
    return f"sha256:{got} {WHEEL}"


def unit(v):
    n = math.sqrt(sum(c * c for c in v))
    return [c / n for c in v]


def direction(azimuth, dip):
    """East, north, up of an azimuth and dip in degrees."""
    a, d = math.radians(azimuth), math.radians(dip)
    return [math.cos(d) * math.sin(a), math.cos(d) * math.cos(a), math.sin(d)]


def bearing(azimuth):
    """An azimuth in [0, 360), rounded to six decimals, as the fixture's string."""
    a = f"{azimuth % 360.0:.6f}"
    return "0.000000" if a == "360.000000" else a


def angles(t):
    """Azimuth in [0, 360) and dip of a direction, degrees, rounded to six decimals, as the fixture's strings."""
    azimuth = math.degrees(math.atan2(t[0], t[1]))
    dip = math.degrees(math.asin(max(-1.0, min(1.0, t[2]))))
    return bearing(azimuth), f"{dip:.6f}"


def turned(rng, azimuth, dip, dogleg_deg):
    """The direction `dogleg_deg` away from (azimuth, dip), at a seeded toolface."""
    t = direction(azimuth, dip)
    helper = [0.0, 0.0, 1.0] if abs(t[2]) < 0.9 else [1.0, 0.0, 0.0]
    u = unit([t[1] * helper[2] - t[2] * helper[1], t[2] * helper[0] - t[0] * helper[2],
              t[0] * helper[1] - t[1] * helper[0]])
    w = [t[1] * u[2] - t[2] * u[1], t[2] * u[0] - t[0] * u[2], t[0] * u[1] - t[1] * u[0]]
    face = rng.uniform(0.0, 2.0 * math.pi)
    d = math.radians(dogleg_deg)
    return [math.cos(d) * t[i] + math.sin(d) * (math.cos(face) * u[i] + math.sin(face) * w[i]) for i in range(3)]


def random_walk(rng, azimuth, dip, spacing_m, length_m, dogleg_per_30m, dip_range=(-89.99, 89.99)):
    """Stations from depth 0, each leg turned by its rate times its length, with dips kept in `dip_range`."""
    stations = [(0, *angles(direction(azimuth, dip)))]
    depth = 0
    while depth < length_m * 1000:
        leg = round(rng.uniform(*spacing_m) * 1000)
        _, a, d = stations[-1]
        for _ in range(100):
            rate = rng.uniform(*dogleg_per_30m)
            a2, d2 = angles(turned(rng, float(a), float(d), min(45.0, rate * leg / 30000.0)))
            if dip_range[0] < float(d2) < dip_range[1] and (a2, d2) != (a, d):
                break
        else:
            sys.exit("no toolface keeps the dip in range")
        depth += leg
        stations.append((depth, a2, d2))
    return stations


def listed(seq):
    """Stations from explicit (azimuth, dip) pairs at a fixed spacing."""
    return [(k * seq[0], bearing(a), f"{d:.6f}") for k, (a, d) in enumerate(seq[1])]


def cases():
    rng = random.Random(0xD35C)
    out = [
        ("gentle-30m", random_walk(rng, 120.0, -60.0, (30.0, 30.0), 600.0, (0.5, 3.0))),
        ("tight-irregular", random_walk(rng, 45.0, -70.0, (3.0, 60.0), 1000.0, (5.0, 20.0))),
        ("wrap-north", listed((25_000, [(355.0 + 1.5 * k, -45.0 - 0.3 * k) for k in range(16)]))),
        ("near-vertical", listed((20_000, [(rng.uniform(0.0, 360.0), -89.7 + rng.uniform(-0.25, 0.25))
                                           for _ in range(21)]))),
        ("up-hole", random_walk(rng, 210.0, 15.0, (15.0, 15.0), 300.0, (1.0, 4.0), dip_range=(0.5, 89.0))),
        ("flat-turn", listed((25_000, [(90.0 + 6.0 * k, 2.0 * math.sin(k / 3.0)) for k in range(16)]))),
        ("deep-2km", random_walk(rng, 300.0, -75.0, (50.0, 50.0), 2000.0, (0.2, 2.0))),
    ]
    queries = []
    for _, stations in out:
        depths = []
        for (d1, _, _), (d2, _, _) in zip(stations, stations[1:]):
            depths += [d1, d1 + 1, d2 - 1] + [rng.randrange(d1 + 2, d2 - 1) for _ in range(3)]
        depths.append(stations[-1][0])
        queries.append(sorted(set(depths)))
    return out, queries


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    work = os.path.abspath(sys.argv[1])
    if os.listdir(work):
        sys.exit(f"{work} is not empty")
    digests = [fetch(work)]
    sys.path.insert(0, os.path.join(work, "wheel"))
    import numpy as np
    import wellpathpy as wp

    holes, queries = cases()
    lines = []
    for (name, stations), depths in zip(holes, queries):
        lines.append(f"case {name}")
        lines += [f"station {d} {a} {p}" for d, a, p in stations]
        lines += [f"at {d}" for d in depths]
    oracle_in = ("\n".join(lines) + "\n").encode()
    with open(os.path.join(work, "desurvey.in"), "wb") as f:
        f.write(oracle_in)
    digests.append(f"sha256:{sha256(oracle_in)} desurvey.in")

    print("# fmine-drill desurvey parity fixture (bd-238, PO-CORE-1): wellpathpy 0.5.2 minimum-curvature positions, "
          "see the capture record.")
    for (name, stations), depths in zip(holes, queries):
        md = np.array([d / 1000.0 for d, _, _ in stations])
        azi = np.array([float(a) for _, a, _ in stations])
        inc = np.array([90.0 + float(p) for _, _, p in stations])
        pos = wp.deviation(md=md, inc=inc, azi=azi).minimum_curvature()
        at = pos.resample(depths=np.array([d / 1000.0 for d in depths]))
        enu = np.column_stack([at.easting, at.northing, -at.depth])
        if not np.isfinite(enu).all():
            sys.exit(f"{name}: wellpathpy gave a value that is not finite")
        index = {d: i for i, d in enumerate(depths)}
        for k, (d, _, _) in enumerate(stations):
            own = (pos.easting[k], pos.northing[k], -pos.depth[k])
            if max(abs(enu[index[d]][j] - own[j]) for j in range(3)) > 1e-9:
                sys.exit(f"{name}: resampling at station {d} mm moves it")
        print(f"case {name}")
        for d, a, p in stations:
            print(f"station {d} {a} {p}")
        for d, (e, n, u) in zip(depths, enu):
            print(f"at {d} {float(e)!r} {float(n)!r} {float(u)!r}")
        print("end")
    listing = "\n".join(digests) + "\n"
    print(f"inputs_digest sha256:{sha256(listing.encode())}", file=sys.stderr)
    for d in digests:
        print(d, file=sys.stderr)
    print(f"numpy {np.__version__}", file=sys.stderr)


if __name__ == "__main__":
    main()
