"""Restore the original Barrick 2026Q4 intake outside the checkout, offline.

DESIGN (bd-flsk). The importer and reader protocol were frozen at different
commits. Never mix either with today's registry, selectors or reader modules.
"""

import argparse
import hashlib
import io
import json
import subprocess
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
IMPORTER = "6d933570d13790e2360558b574914ce3f6284cf0"
READERS = "3977d7f72cad80d4902e36a73123113374f6c122"
RECORD = "repro/barrick/blind_2026Q4.json"
REGISTRY = "registries/sources/barrick.toml"
EXPECTED = "repro/barrick/expected.toml"
PROTOCOL = ("oracle/census.py", "oracle/census2.py", "oracle/fidelity.py", "oracle/formats.py",
            "oracle/xl.py", "register_vintage.py", "register_vintage.sh")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def frozen(path):
    return subprocess.check_output(
        ["git", "--no-replace-objects", "--no-lazy-fetch", "cat-file", "blob", f"{READERS}:{path}"],
        cwd=ROOT, timeout=30,
    )


def checked(path, size, sha):
    with path.open("rb") as source:
        data = source.read(size + 1)
    if len(data) != size or digest(data) != sha:
        raise ValueError(f"size or SHA-256 mismatch for {path}")
    return data


def inputs():
    files = {path: frozen(path) for path in (RECORD, REGISTRY, EXPECTED)}
    if digest(files[RECORD]) != "84b21fd08c60a6c1da08cc5881499572d2fec396881c97e179808db110bcc741":
        raise ValueError("wrong Q4 trial record")
    trial = json.loads(files[RECORD])
    base = files[REGISTRY]
    if len(base) != trial["base_registry_bytes"] or digest(base) != trial["base_registry_sha256"]:
        raise ValueError("wrong Q3 registry")
    for name in PROTOCOL:
        files["scripts/" + name] = frozen("scripts/" + name)
    lines = "".join(f"{name}\t{digest(files['scripts/' + name])}\n" for name in PROTOCOL)
    if digest(lines.encode()) != trial["protocol_sha256"]:
        raise ValueError("wrong Q4 reader protocol")
    registry = tomllib.loads(base.decode())
    for row in registry["source"]:
        name = Path(registry["corpus_dir"]) / row["file"]
        files[name] = checked(ROOT / name, row["bytes"], row["sha256"])
    return trial, files


def restore(archive, destination):
    if destination.is_symlink() or destination.resolve().is_relative_to(ROOT):
        raise ValueError("choose a new directory outside the checkout")
    if destination.exists():
        raise FileExistsError(f"destination exists: {destination}")
    trial, files = inputs()
    # FACT. Artifact 15325856520 contains one arm64 Mach-O. Verify the
    # exact ZIP bytes before parsing, then write only the named member.
    data = checked(archive, 11_666_228, trial["archive_sha256"])
    with zipfile.ZipFile(io.BytesIO(data)) as bundle:
        binary = bundle.read("fmine")
    if digest(binary) != trial["binary_sha256"] or IMPORTER.encode() not in binary:
        raise ValueError("wrong Q4 importer or build revision")
    destination.mkdir(mode=0o700)
    for name, content in files.items():
        path = destination / name
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as out:
            out.write(content)
    (destination / "scripts/register_vintage.sh").chmod(0o500)
    executable = destination / "fmine"
    with executable.open("xb") as out:
        out.write(binary)
    executable.chmod(0o500)
    return executable


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, help="original GitHub artifact 15325856520 ZIP")
    parser.add_argument("destination", type=Path, help="new directory in an existing external parent")
    args = parser.parse_args()
    try:
        print(restore(args.archive, args.destination))
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"restore_q4: {error}\n")
