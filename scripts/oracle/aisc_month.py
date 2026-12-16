"""Capture one synthetic, unposted USD month from a separately built FA CLI.

Place this script beside the pinned FA 41363acb binary in an isolated directory.
Pass a new output path or "-" for stdout. No FrankenMining producer is invoked.
The input amounts are from synthetic_close_and_aisc.rs, January 2027.
"""

import hashlib
import hmac
import json
from pathlib import Path
import platform
import subprocess
import sys
import tempfile


FA_SHA256 = "11b291fc1f57ac029ce44e405402377f396b08b9badf541a828852725e84ebf2"


def pinned_cli(path):
    # FACT (aisc_jan_2027.json.capture.toml). The first capture was checked
    # against this build after execution. Require it up front on a rerun.
    executable = Path(path).resolve(strict=True)
    with executable.open("rb") as binary:
        digest = hashlib.file_digest(binary, "sha256").hexdigest()
    if not hmac.compare_digest(digest, FA_SHA256):
        raise ValueError("expected the pinned FA executable from the capture record")
    return executable


def capture(destination):
    executable = pinned_cli(Path(__file__).with_name("fa"))
    root = Path(tempfile.mkdtemp(prefix="fmine-synthetic-aisc-"))
    book = root / "book"

    def run(*args):
        reply = subprocess.run(
            [executable, *args, "--book", book, "--json"],
            cwd=root, stdout=subprocess.PIPE, check=False, timeout=120,
        )
        try:
            events = [json.loads(line) for line in reply.stdout.splitlines() if line.strip()]
        except ValueError as exc:
            raise RuntimeError(f"malformed JSON from FA {args[0]}") from exc
        if reply.returncode or not events or any(e["event"] == "error" for e in events):
            raise RuntimeError(f"FA {args[0]} exited {reply.returncode}: {events}")
        if args[0] == "post" and len(events) != 1:
            raise ValueError("expected a single plan event")
        return events[0]

    # Debit expenses, credit by-product revenue and the payable. No balancing plug.
    legs = [
        ("6100", "Expense", "8500000.00"),
        ("6200", "Expense", "1200000.00"),
        ("6300", "Expense", "650000.00"),
        ("6400", "Expense", "450000.00"),
        ("6500", "Expense", "2100000.00"),
        ("6600", "Expense", "950000.00"),
        ("6700", "Expense", "250000.00"),
        ("4900", "Revenue", "850000.00"),
        ("7100", "Expense", "1500000.00"),
        ("7200", "Expense", "400000.00"),
        ("2100", "Liability", "15150000.00"),
    ]
    chart = {"accounts": [
        dict(code=code, name=f"Synthetic {code}", type=kind, leaf=True, unit="USD")
        for code, kind, _ in legs
    ]}
    run("book", "create", "--name", "Synthetic Gold", "--base-unit", "USD", "--time-zone", "UTC")
    (root / "chart.json").write_text(json.dumps(chart))
    run("chart", "import", "chart.json")
    run("period", "create", "--fiscal-year", "2027")
    run("period", "open", "FY2027-P01")
    (root / "summary.txt").write_text("Synthetic January 2027 cost review only")
    doc = run("document", "add", "summary.txt", "--kind", "Invoice",
              "--mime", "text/plain", "--as", "synthetic_upload")["data"]["oid"]
    run("document", "attest", "review", doc, "--as", "synthetic_review")
    intent = {
        "class": "Original", "effective_date": "2027-01-31",
        "idempotency_key": "fmine1:AU01:extsub:GOLD1:cost:2027-01:g0",
        "evidence": ["D:" + doc],
        "legs": [
            dict(account=code, side="debit" if kind == "Expense" else "credit",
                 amount=amount + " USD")
            for code, kind, amount in legs
        ],
    }
    raw = json.dumps(intent, sort_keys=True, separators=(",", ":")).encode()
    (root / "intent.json").write_bytes(raw)
    plan = run("post", "--intent", "intent.json", "--dry-run")
    if plan["event"] != "plan" or plan["data"]["period"] != "FY2027-P01":
        raise ValueError("unexpected FA dry run")
    # Retain the plan and its native coordinate, excluding action hints and local paths.
    kept = {k: plan[k] for k in ("v", "event", "book", "coordinate")}
    kept["data"] = {k: plan["data"][k] for k in (
        "intent_kind", "class", "effective_date", "period", "idempotency_key",
        "snapshot_seq", "plan_digest", "certificate_digest", "legs", "bytes",
    )}
    out = (json.dumps(kept, sort_keys=True, separators=(",", ":")) + "\n").encode()
    if str(destination) == "-":
        print("FA_MONTH_CAPTURE=" + out.decode("ascii").rstrip("\n"))
    else:
        destination.parent.mkdir(parents=True, exist_ok=True)
        with destination.open("xb") as file:
            file.write(out)
    print("inputs", hashlib.sha256(raw).hexdigest(), "outputs", hashlib.sha256(out).hexdigest())
    print("binary", FA_SHA256)
    print(platform.system(), platform.machine(), platform.python_version())


if __name__ == "__main__":
    capture(Path(sys.argv[1]))
