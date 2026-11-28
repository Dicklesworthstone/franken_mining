"""Capture GSLIB kt3d's ordinary-kriging answers for fmine-geostat's DeclaredOk parity test (bd-238, PO-STRATA-5).

Usage: python3 -I scripts/oracle/kt3d_ok/assemble.py <empty work dir> > fixtures/fmine-geostat/kt3d_ok.txt

1. Fetches pygslib's kt3d.f90 and the GSLIB routines it calls, at a pinned commit, and checks each against its
   sha256. kt3d.f90 is GPL-2.0-or-later; nothing of pygslib is kept in this repository, only kt3d's answers.
2. Takes `Module Commons` and `subroutine kt3d` from kt3d.f90 line for line (the f2py wrapper `pykt3d` in the same
   file is left out: it does not compile under current gfortran's intent checks and is not needed).
3. Compiles them with driver.f90 under `gfortran -O0 -fdefault-real-8 -fdefault-double-8`, so every REAL in kt3d
   is an IEEE double. GSLIB itself computes covariances in single precision, which would not support a 1e-6
   comparison.
4. Generates five seeded cases, runs the oracle once per target, and prints the fixture on stdout. The fixture's
   inputs are the decimal strings both the oracle and the Rust test parse; its outputs are kt3d's doubles.
   Targets where rounding could change the neighbourhood or kt3d's nugget rule are dropped before the run, and
   the script exits unless kt3d's neighbourhood at every target equals a brute-force search, in order.

inputs_digest (stderr) is the sha256 of the lines `sha256:<hex> <name>` for the ten upstream files, driver.f90 and
the oracle's input kt3d.in.

cova3 writes the Gaussian covariance as exp(-(3h/a)^2), which is fmine-geostat's 1 - exp(-3(h/a')^2) with every
range a' = a / sqrt(3). The fixture keeps kt3d's ranges; the Rust test applies that mapping.
"""

import hashlib
import math
import os
import random
import subprocess
import sys
import urllib.request

COMMIT = "c26c3bff20c7cc16583c94fb850e17600b9a610d"
BASE = f"https://raw.githubusercontent.com/opengeostat/pygslib/{COMMIT}/for_code/kt3d/"
UPSTREAM = {
    "kt3d.f90": "5441e34f9a92eba556e7f8c573eb6feb102576291d57a9417d698c0b624eda12",
    "gslib/cova3.f90": "6fc433958ecb3d491d8b99028340fc6b1c224420bb1c9e091e592c896106e364",
    "gslib/getindx.f90": "4a30c465c67050c8cf30767b3bd9dd603df6786ff7536038aaafa20d558a9644",
    "gslib/ktsol.f90": "fb964a749f8ff9c91bccf265a0289dc844cc05aab3ee44a3b31e544f657eb46d",
    "gslib/picksupr.f90": "a9747b05e9621686cf9481452aedbd81e96cfb3ba0099960cd6d4d685df838e5",
    "gslib/setrot.f90": "1854e9016168cb1f9e5a0ee1aa5348f43f04f29ffbaf154bad0f936fcb891fef",
    "gslib/setsupr.f90": "e0852b0f42cd2f669a132c5001828775fe17696feeac54230769d608b08a6b7a",
    "gslib/sortem.f90": "f55ea1002a211a72735ad5bf37c11fab1d570013b8a3b67173066d7d0a919374",
    "gslib/sqdist.f90": "16ec3b64bed45c9b2cc041981b1f1198fb1e2c987436237a1302318f68da0b11",
    "gslib/srchsupr.f90": "8200c13a8cefb7457147381029a088fdcbf8bac243010c0ce7c7036ea885494f",
}
AGENT = "OpenAI File Downloader, XaiImageApiFetch/1.0"
SHAPES = {"spherical": 1, "exponential": 2, "gaussian": 3}
# A target is dropped when a sample sits this close to the search ellipsoid's surface, or two samples inside it
# are this close in scaled squared distance (which covers the cut at max_samples), so rounding cannot change the
# neighbourhood or its order between the oracle and the code under test.
MARGIN = 1e-6


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def fetch(work):
    lines = []
    for name, want in UPSTREAM.items():
        req = urllib.request.Request(BASE + name, headers={"User-Agent": AGENT})
        with urllib.request.urlopen(req, timeout=60) as resp:
            data = resp.read()
        got = sha256(data)
        if got != want:
            sys.exit(f"{name}: sha256 {got}, expected {want}")
        with open(os.path.join(work, os.path.basename(name)), "wb") as f:
            f.write(data)
        lines.append(f"sha256:{got} {name}")
    return lines


def core(work):
    """Module Commons and subroutine kt3d, line for line from kt3d.f90."""
    with open(os.path.join(work, "kt3d.f90"), encoding="utf-8") as f:
        text = f.read().splitlines(keepends=True)

    def span(start, end):
        first = next(i for i, l in enumerate(text) if l.strip().lower().startswith(start))
        last = next(i for i in range(first, len(text)) if text[i].strip().lower().startswith(end))
        return text[first : last + 1]

    out = span("module commons", "end module commons") + span("subroutine kt3d(", "end subroutine kt3d")
    with open(os.path.join(work, "kt3d_core.f90"), "w", encoding="utf-8") as f:
        f.writelines(out)


def setrot(azimuth, dip, rake, anis1, anis2):
    """GSLIB setrot: rows take a lag to the major axis and the two others divided by their anisotropy ratios."""
    alpha = (90.0 - azimuth) if 0.0 <= azimuth < 270.0 else (450.0 - azimuth)
    alpha, beta, theta = math.radians(alpha), math.radians(-dip), math.radians(rake)
    sa, ca, sb, cb, st, ct = (math.sin(alpha), math.cos(alpha), math.sin(beta), math.cos(beta),
                              math.sin(theta), math.cos(theta))
    return [
        [cb * ca, cb * sa, -sb],
        [(-ct * sa + st * sb * ca) / anis1, (ct * ca + st * sb * sa) / anis1, (st * cb) / anis1],
        [(st * sa + ct * sb * ca) / anis2, (-st * ca + ct * sb * sa) / anis2, (ct * cb) / anis2],
    ]


def scaled_sq(rot, radius, lag):
    return sum(sum(r[j] * lag[j] for j in range(3)) ** 2 for r in rot) / (radius * radius)


def num(x, places):
    return f"{x:.{places}f}"


class Case:
    def __init__(self, name, rng, *, nugget, structures, samples, search, block, targets):
        self.name, self.nugget, self.structures = name, nugget, structures
        self.samples, self.search, self.block = samples, search, block
        r, r1, r2, az, dip, rake, nmin, nmax = search
        self.rot = setrot(float(az), float(dip), float(rake), float(r1) / float(r), float(r2) / float(r))
        self.radius, self.nmin, self.nmax = float(r), nmin, nmax
        self.targets = []
        for t in targets(rng):
            if self.clear(t):
                self.targets.append(t)

    def offsets(self):
        """kt3d's discretisation points relative to the block centre: (k - 0.5) * size / n - size / 2."""
        size, n = [float(v) for v in self.block[:3]], self.block[3:]
        axes = [[(k - 0.5) * size[a] / n[a] - 0.5 * size[a] for k in range(1, n[a] + 1)] for a in range(3)]
        return [(x, y, z) for x in axes[0] for y in axes[1] for z in axes[2]]

    def neighbours(self, t):
        """The samples inside the search ellipsoid, nearest first, as a brute-force scan finds them."""
        q = []
        for i, s in enumerate(self.samples):
            lag = [float(s[k]) - float(t[k]) for k in range(3)]
            q.append((scaled_sq(self.rot, self.radius, lag), i))
        return sorted(e for e in q if e[0] <= 1.0)

    def clear(self, t):
        """No sample near the ellipsoid's surface, no near-tie in distance, and no sample within 1 cm of a
        discretisation point it does not sit on. kt3d leaves the nugget out of a point-to-block covariance below
        1 mm, and cova3 takes a lag below about 1e-5 m as zero; DeclaredOk does either only at an exact zero."""
        for s in self.samples:
            lag = [float(s[i]) - float(t[i]) for i in range(3)]
            if abs(scaled_sq(self.rot, self.radius, lag) - 1.0) < MARGIN:
                return False
            for o in self.offsets():
                d2 = sum((lag[i] - o[i]) ** 2 for i in range(3))
                if 0.0 < d2 < 1e-4:
                    return False
        q = [d for d, _ in self.neighbours(t)]
        return all(b - a >= MARGIN for a, b in zip(q, q[1:]))

    def oracle_input(self):
        lines = [str(len(self.samples))]
        lines += [" ".join(s) for s in self.samples]
        lines.append(f"{self.nugget} {len(self.structures)}")
        for shape, sill, a, a1, a2, az, dip, rake in self.structures:
            lines.append(f"{SHAPES[shape]} {sill} {a} {a1} {a2} {az} {dip} {rake}")
        lines.append(" ".join(str(v) for v in self.search))
        size_e, size_n, size_u, n_e, n_n, n_u = self.block
        lines.append(f"{size_e} {size_n} {size_u} {n_e} {n_n} {n_u}")
        # kt3d's super-block search clamps a point outside its grid to the edge cells, so the grid covers every
        # sample and every target.
        points = self.samples + self.targets
        lo = [min(float(p[i]) for p in points) for i in range(3)]
        hi = [max(float(p[i]) for p in points) for i in range(3)]
        sizes = [float(size_e), float(size_n), float(size_u)]
        counts = [max(1, math.ceil((hi[i] - lo[i]) / sizes[i]) + 1) for i in range(3)]
        lines.append(" ".join(str(c) for c in counts) + " " + " ".join(repr(lo[i]) for i in range(3)))
        lines.append(str(len(self.targets)))
        lines += [" ".join(t) for t in self.targets]
        return lines


def samples_in(rng, n, extent, places=3):
    out, values = [], set()
    while len(out) < n:
        v = num(math.exp(rng.gauss(0.0, 0.8)), 6)
        if v in values:
            continue
        values.add(v)
        out.append(tuple(num(rng.uniform(0.0, extent[i]), places) for i in range(3)) + (v,))
    return out


def targets_in(n, lo, hi, places=3):
    return lambda rng: [tuple(num(rng.uniform(lo[i], hi[i]), places) for i in range(3)) for _ in range(n)]


def cases():
    rng = random.Random(0x0B238)
    nested = [
        ("spherical", "0.5", "120", "60", "20", "35", "-20", "15"),
        ("exponential", "0.4", "250", "150", "40", "110", "10", "-30"),
    ]
    wide = samples_in(rng, 120, (400.0, 400.0, 100.0))
    out = [
        Case("point-isotropic", rng, nugget="0.15",
             structures=[("spherical", "0.85", "60", "60", "60", "0", "0", "0")],
             samples=samples_in(rng, 80, (200.0, 200.0, 40.0)),
             search=("500", "500", "500", "0", "0", "0", 2, 12), block=("10", "10", "5", 1, 1, 1),
             targets=targets_in(30, (0.0, 0.0, 0.0), (200.0, 200.0, 40.0))),
        Case("point-nested-rotated", rng, nugget="0.1", structures=nested, samples=wide,
             search=("150", "100", "40", "35", "-20", "15", 3, 16), block=("20", "20", "10", 1, 1, 1),
             targets=targets_in(40, (-60.0, -60.0, -20.0), (460.0, 460.0, 120.0))),
        Case("block-nested-rotated", rng, nugget="0.1", structures=nested, samples=wide,
             search=("200", "150", "60", "35", "-20", "15", 3, 16), block=("20", "20", "10", 4, 4, 2),
             targets=targets_in(30, (0.0, 0.0, 0.0), (400.0, 400.0, 100.0))),
    ]
    grid, values = [], set()
    for i in range(6):
        for j in range(6):
            v = num(math.exp(rng.gauss(0.0, 0.8)), 6)
            while v in values:
                v = num(math.exp(rng.gauss(0.0, 0.8)), 6)
            values.add(v)
            grid.append((num(50.0 * i + rng.uniform(-3, 3), 3), num(50.0 * j + rng.uniform(-3, 3), 3),
                         num(rng.uniform(0, 10), 3), v))
    # About two samples in reach of a target: some are left unestimated with none or one, the rest krige from
    # two to four.
    out.append(Case("block-sparse", rng, nugget="0.2",
                    structures=[("exponential", "0.8", "90", "90", "45", "20", "0", "0")], samples=grid,
                    search=("40", "40", "40", "0", "0", "0", 2, 4), block=("10", "10", "5", 3, 3, 3),
                    targets=targets_in(40, (-10.0, -10.0, -5.0), (260.0, 260.0, 15.0))))
    exact = samples_in(rng, 40, (150.0, 150.0, 30.0))
    at_samples = [s[:3] for s in exact[:5]]
    out.append(Case("point-at-samples", rng, nugget="0.05",
                    structures=[("spherical", "1.0", "80", "80", "80", "0", "0", "0"),
                                ("exponential", "0.5", "200", "200", "100", "60", "0", "0")],
                    samples=exact, search=("400", "400", "400", "0", "0", "0", 2, 10),
                    block=("10", "10", "5", 1, 1, 1),
                    targets=lambda r: at_samples + targets_in(5, (0.0, 0.0, 0.0), (150.0, 150.0, 30.0))(r)))
    gauss = samples_in(rng, 60, (300.0, 300.0, 50.0))
    out.append(Case("point-gaussian-nested", rng, nugget="0.05",
                    structures=[("gaussian", "0.6", "90", "60", "30", "70", "0", "0"),
                                ("spherical", "0.35", "200", "200", "200", "0", "0", "0")],
                    samples=gauss, search=("250", "250", "250", "0", "0", "0", 2, 12),
                    block=("10", "10", "5", 1, 1, 1),
                    targets=targets_in(25, (0.0, 0.0, 0.0), (300.0, 300.0, 50.0))))
    return out


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    work = os.path.abspath(sys.argv[1])
    if os.listdir(work):
        sys.exit(f"{work} is not empty")
    here = os.path.dirname(os.path.abspath(__file__))
    digests = fetch(work)
    core(work)
    with open(os.path.join(here, "driver.f90"), "rb") as f:
        driver = f.read()
    with open(os.path.join(work, "driver.f90"), "wb") as f:
        f.write(driver)
    digests.append(f"sha256:{sha256(driver)} driver.f90")
    sources = ["kt3d_core.f90"] + [os.path.basename(n) for n in UPSTREAM if n.startswith("gslib/")] + ["driver.f90"]
    subprocess.run(["gfortran", "-O0", "-fdefault-real-8", "-fdefault-double-8", "-ffree-line-length-none", "-w",
                    "-o", "kt3d_oracle", *sources], cwd=work, check=True, timeout=600)
    all_cases = cases()
    lines = [str(len(all_cases))]
    for c in all_cases:
        lines += c.oracle_input()
    oracle_in = ("\n".join(lines) + "\n").encode()
    with open(os.path.join(work, "kt3d.in"), "wb") as f:
        f.write(oracle_in)
    digests.append(f"sha256:{sha256(oracle_in)} kt3d.in")
    with open(os.path.join(work, "kt3d.in"), "rb") as stdin, open(os.path.join(work, "kt3d.stdout"), "wb") as so:
        subprocess.run(["./kt3d_oracle"], cwd=work, stdin=stdin, stdout=so, check=True, timeout=600)
    with open(os.path.join(work, "kt3d_out.txt"), encoding="utf-8") as f:
        answers = f.read().split("case ")[1:]
    if len(answers) != len(all_cases):
        sys.exit(f"{len(answers)} answered cases for {len(all_cases)}")
    print("# fmine-geostat ordinary-kriging parity fixture (bd-238): GSLIB kt3d answers, see the capture record.")
    for c, text in zip(all_cases, answers):
        print(f"case {c.name}")
        print(f"nugget {c.nugget}")
        for s in c.structures:
            print("structure " + " ".join(s))
        print("search " + " ".join(str(v) for v in c.search))
        print("block " + " ".join(str(v) for v in c.block))
        for s in c.samples:
            print("sample " + " ".join(s))
        by_value = {float(s[3]): i for i, s in enumerate(c.samples)}
        answered = []
        for row in text.splitlines()[1:]:
            f = row.split()
            if f[0] == "target":
                answered.append((f, []))
            elif f[0] == "used" and answered:
                answered[-1][1].append(f)
            else:
                sys.exit(f"unexpected oracle line {row!r}")
        if len(answered) != len(c.targets):
            sys.exit(f"{c.name}: {len(answered)} answers for {len(c.targets)} targets")
        for t, (f, used) in zip(c.targets, answered):
            na, est, var, lagr = int(f[4]), float(f[5]), float(f[6]), float(f[7])
            near = [i for _, i in c.neighbours(t)][: c.nmax]
            if na != len(near):
                sys.exit(f"{c.name} {t}: kt3d took {na} samples, a brute-force search finds {len(near)}")
            if na < c.nmin:
                if est != -999.0 or used:
                    sys.exit(f"{c.name} {t}: {na} samples but an estimate")
                print(f"target {' '.join(t)} {na} unestimated")
                continue
            if est == -999.0:
                sys.exit(f"{c.name} {t}: kt3d found the kriging matrix singular")
            print(f"target {' '.join(t)} {na} {est!r} {var!r} {lagr!r}")
            taken = []
            for u in used:
                x, y, z, v, w = (float(field) for field in u[1:6])
                i = by_value[v]
                s = c.samples[i]
                if max(abs(x - float(s[0])), abs(y - float(s[1])), abs(z - float(s[2]))) > 1e-9:
                    sys.exit(f"{c.name}: used sample {i} is not where kt3d put it")
                taken.append(i)
                print(f"used {i} {w!r}")
            if taken != near:
                sys.exit(f"{c.name} {t}: kt3d used {taken}, a brute-force search orders {near}")
        print("end")
    listing = "\n".join(digests) + "\n"
    print(f"inputs_digest sha256:{sha256(listing.encode())}", file=sys.stderr)
    for d in digests:
        print(d, file=sys.stderr)


if __name__ == "__main__":
    main()
