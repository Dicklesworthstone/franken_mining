#!/usr/bin/env python3
"""Emit BD-074 structured NDJSON events from a real `fmine assure public` run.

Stdlib-only (run with `python3 -I`). Appends four structured event populations
conforming to `fmine.e2e.log.v1` into `<run_dir>/events.ndjson`:
  - `m0_file`: per registered source file (digest, bytes, tables located, cell counts, refusals)
  - `m0_identity`: per AISC and Mine Stats identity instance (family, locator, operands, state,
    certificate digest for (iii), missing fact for (iv), refusal code for (v))
  - `m0_vintage_comparison`: per Part 3 cross-vintage comparison (series key, first/later values,
    rounding_only flag, state)
  - `m0_run`: run-level summary (lane, gate_eligible, counts per state, uncited_count == 0,
    state_root, anchor, certificate, wall_clock_ms, git_sha)
"""

from __future__ import annotations

import argparse
import datetime
import hashlib
import json
import sys
import tomllib
from pathlib import Path
from typing import Any

LOG_SCHEMA = "fmine.e2e.log.v1"
REQUIRED_INV002_FLAGS = {
    "reserve_disclosure_claim": False,
    "execution_authorized": False,
    "geotechnical_signoff": False,
    "regulatory_compliance_claim": False,
}


def utc_now() -> str:
    return (
        datetime.datetime.now(datetime.timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z")
    )


def load_json_no_dup(path: Path, digest: str) -> dict[str, Any]:
    def hook(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
        obj: dict[str, Any] = {}
        for k, v in pairs:
            if k in obj:
                raise ValueError(f"{path}: duplicate JSON key {k!r}")
            obj[k] = v
        return obj

    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"{path}: bytes differ from measured step stdout")
    parsed = json.loads(data.decode("utf-8"), object_pairs_hook=hook)
    if not isinstance(parsed, dict):
        raise ValueError(f"{path}: root JSON value must be an object")
    return parsed


def canonical_sha256(obj: Any) -> str:
    encoded = json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode(
        "utf-8"
    )
    return hashlib.sha256(encoded).hexdigest()


def cited_int(value: Any) -> int:
    if isinstance(value, dict) and isinstance(value.get("v"), int):
        return value["v"]
    if isinstance(value, int) and not isinstance(value, bool):
        return value
    return 0


def format_claim_value(claim: dict[str, Any] | None) -> Any:
    if not isinstance(claim, dict):
        return None
    val = claim.get("value")
    if not isinstance(val, dict):
        return val
    kind = val.get("kind")
    if kind == "number":
        return {
            "kind": "number",
            "displayed": val.get("displayed"),
            "stored": val.get("stored"),
        }
    return {
        "kind": kind,
        "token": val.get("token"),
        "reason": val.get("reason"),
    }


def check_barrick(payload, verification, through, counts):
    # DESIGN. Select the pin from the requested inputs, never from the candidate root.
    root = Path(__file__).resolve().parents[2]
    registry = tomllib.loads((root / "registries/sources/barrick.toml").read_text(encoding="utf-8"))
    selected = [s for s in registry["source"] if not through or s["quarter"] <= through]
    if payload["issuer"] != registry["issuer"] or payload["through"] != (through or None):
        raise AssertionError("assurance issuer or --through differs from the requested release")
    sources = payload["sources"]
    for pin, actual in zip(selected, sources, strict=True):
        if any(pin[k] != actual[k] for k in ("file", "kind", "quarter", "sha256")) or pin["bytes"] != cited_int(actual["bytes"]):
            raise AssertionError(f"registered source differs at {pin['file']}")
    files = sorted((s["file"], s["sha256"]) for s in selected)
    if (not isinstance(verification, dict) or verification.get("issuer") != registry["issuer"]
            or sorted((s["file"], s["sha256"]) for s in verification["workbooks"]) != files):
        raise AssertionError("citation verification did not cover the exact registered workbook population")

    # FACT. repro/barrick/expected.toml defines the two byte streams and append order.
    epoch = hashlib.sha256("".join(f"{name}\t{digest}\n" for name, digest in files).encode()).hexdigest()
    pins = tomllib.loads((root / "repro/barrick/expected.toml").read_text(encoding="utf-8"))
    expected = next((p for p in reversed(pins["expected"]) if p["registry_epoch"] == epoch), None)
    if expected is None:
        raise AssertionError(f"no Barrick result pinned for registry epoch {epoch}")
    census = "".join(f"{s['file']}\t{s['numeric_digest']}\n" for s in sources)
    observed = {
        "census_digest_of_digests": hashlib.sha256(census.encode()).hexdigest(),
        **{f"totals_{state}": count for state, count in counts.items()},
    }
    # FACT. The unbounded CLI can bind additional evidence (fmine-cli/src/assure_report/figures.rs,
    # M0FQ). Replay that envelope separately. An explicit cutoff always requires the workbook pin.
    if through or not any(payload.get(k) for k in ("pdf_tables", "reserve_replacement", "company_figures")):
        observed.update(state_root=payload["state_root"], anchor_id=payload["anchor_id"])
    for field, value in observed.items():
        if value != expected[field]:
            raise AssertionError(f"Barrick {epoch} {field}: expected {expected[field]}, got {value}")


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="Emit BD-074 M0 structured NDJSON events")
    ap.add_argument("--run-dir", required=True)
    ap.add_argument("--suite", required=True)
    ap.add_argument("--git-sha", required=True)
    ap.add_argument("--assure-json", required=True)
    ap.add_argument("--citation-json", required=True)
    ap.add_argument("--wall-clock-ms", type=float, required=True)
    ap.add_argument("--expected-lane", choices=("real", "synthetic"), required=True)
    ap.add_argument("--expected-issuer", default="")
    ap.add_argument("--expected-through", default="")
    ap.add_argument("--workbook-check", type=json.loads, default=None)
    ns = ap.parse_args(argv)

    run_dir = Path(ns.run_dir)
    log_path = run_dir / "events.ndjson"
    steps = [json.loads(line) for line in log_path.read_text(encoding="utf-8").splitlines()]
    first, second, citations = steps
    if [s["step"] for s in steps] != ["assure_public_run_1", "assure_public_run_2_rerun", "check_citations"]:
        raise ValueError("expected both assurance runs and the citation check")
    if not all(s["ok"] and s["binary_sha256"] == first["binary_sha256"] for s in steps):
        raise ValueError("M0 steps require a single successful binary")
    if first["digest"] != second["digest"]:
        raise ValueError("assurance run digests differ")
    assure_env = load_json_no_dup(Path(ns.assure_json), first["digest"])
    citation_env = load_json_no_dup(Path(ns.citation_json), citations["digest"])

    # Validate top-level envelopes & INV-002 no-claim flags.
    for label, env in (("assure", assure_env), ("citation", citation_env)):
        flags = env.get("flags")
        if flags != REQUIRED_INV002_FLAGS or any(value is not False for value in flags.values()):
            raise AssertionError(f"{label} envelope INV-002 flags mismatch: {env.get('flags')!r}")
        if env.get("status") != "ok" or type(env.get("exit_code")) is not int or env["exit_code"] != 0:
            raise AssertionError(
                f"{label} envelope not ok: status={env.get('status')!r} exit={env.get('exit_code')!r}"
            )
        no_claim = env.get("no_claim")
        if not isinstance(no_claim, str) or not no_claim.strip():
            raise AssertionError(f"{label} envelope missing non-empty no_claim line")

    payload = assure_env.get("payload")
    if not isinstance(payload, dict):
        raise AssertionError("assure envelope missing object payload")
    cit_payload = citation_env.get("payload")
    if not isinstance(cit_payload, dict):
        raise AssertionError("citation envelope missing object payload")
    if cit_payload.get("input", {}).get("sha256") != first["digest"]:
        raise ValueError("citation check covered different assurance bytes")

    findings = cit_payload.get("findings")
    if not isinstance(findings, list):
        raise AssertionError("citation payload missing findings list")
    uncited_count = len(findings)
    if uncited_count != 0 or cit_payload.get("valid") is not True:
        raise AssertionError(
            f"BD-329/BD-074 violation: uncited_count={uncited_count}, valid={cit_payload.get('valid')!r}"
        )

    payload_lane = str(payload.get("lane") or "")
    normalized_lane = ns.expected_lane
    if payload_lane != ("public" if normalized_lane == "real" else "synthetic"):
        raise AssertionError(f"lane mismatch: payload={payload_lane!r}, expected={normalized_lane!r}")

    state_root = payload.get("state_root")
    anchor = payload.get("anchor_id")
    certificate = assure_env.get("certificate")
    if not isinstance(state_root, str) or len(state_root) != 64 or any(c not in "0123456789abcdef" for c in state_root):
        raise AssertionError(f"invalid state_root: {state_root!r}")
    if not isinstance(anchor, str) or not anchor.startswith("anc_"):
        raise AssertionError(f"invalid anchor: {anchor!r}")
    if not isinstance(certificate, str) or len(certificate) != 64:
        raise AssertionError(f"invalid certificate digest: {certificate!r}")

    if certificate != state_root or anchor != assure_env.get("anchor_id"):
        raise AssertionError("assurance payload disagrees with envelope certificate or anchor")
    gate_eligible = payload.get("gate_eligible")
    if gate_eligible is not (normalized_lane == "real"):
        raise AssertionError(f"invalid gate_eligible for {normalized_lane}: {gate_eligible!r}")

    ts = utc_now()
    base = {
        "schema": LOG_SCHEMA,
        "suite": ns.suite,
        "git_sha": ns.git_sha,
        "ts_utc": ts,
    }

    sources = payload.get("sources") or []
    mine_stats_files = {
        row["file"]: row
        for row in (payload.get("mine_stats") or [])
        if isinstance(row, dict) and isinstance(row.get("file"), str)
    }
    ms_quarter_to_file = {
        str(src.get("quarter")): str(src.get("file"))
        for src in sources
        if isinstance(src, dict)
        and src.get("kind") == "mine_stats"
        and src.get("quarter")
        and src.get("file")
    }

    # Index AISC sheets located per file from identity instances.
    aisc_sheets_by_file: dict[str, set[str]] = {}
    for inst in payload.get("instances") or []:
        at = inst.get("at") if isinstance(inst, dict) else None
        if isinstance(at, str) and ":" in at and "!" in at:
            fname, rest = at.split(":", 1)
            sheet = rest.split("!", 1)[0]
            aisc_sheets_by_file.setdefault(fname, set()).add(sheet)

    # Index refusals per file (mine_stats + mine_stats_claims + identity_ledger.table_refusals).
    refusals_by_file: dict[str, list[dict[str, Any]]] = {}
    for fname, ms_row in mine_stats_files.items():
        for ref in ms_row.get("refusals") or []:
            refusals_by_file.setdefault(fname, []).append({"source": "mine_stats", "detail": ref})

    ms_claims = payload.get("mine_stats_claims") or {}
    for ref in ms_claims.get("refusals") or []:
        loc = str(ref.get("locator") or "") if isinstance(ref, dict) else str(ref)
        target_file = None
        if loc in {s.get("file") for s in sources if isinstance(s, dict)}:
            target_file = loc
        elif ":" in loc:
            prefix = loc.split(":", 1)[0]
            target_file = ms_quarter_to_file.get(prefix, prefix)
        if target_file:
            refusals_by_file.setdefault(target_file, []).append(
                {"source": "mine_stats_claims", "detail": ref}
            )

    id_ledger = payload.get("identity_ledger") or {}
    for tref in id_ledger.get("table_refusals") or []:
        if isinstance(tref, dict) and isinstance(tref.get("file"), str):
            refusals_by_file.setdefault(tref["file"], []).append(
                {"source": "identity_ledger", "detail": tref}
            )

    out_lines: list[str] = []

    def emit(record: dict[str, Any]) -> None:
        out_lines.append(json.dumps({**base, **record}, separators=(",", ":"), ensure_ascii=False))

    # 1. Per registered file (`m0_file`).
    files_logged = 0
    for src in sources:
        if not isinstance(src, dict):
            continue
        fname = str(src.get("file") or "")
        kind = str(src.get("kind") or "")
        if kind == "mine_stats":
            ms_row = mine_stats_files.get(fname)
            tables_located = int(ms_row.get("blocks", 0)) if isinstance(ms_row, dict) else 0
        else:
            tables_located = len(aisc_sheets_by_file.get(fname, set()))
        emit(
            {
                "event": "m0_file",
                "file": fname,
                "kind": kind,
                "quarter": src.get("quarter"),
                "sha256": src.get("sha256"),
                "bytes": cited_int(src.get("bytes")),
                "tables_located": tables_located,
                "cells_read": {
                    "numeric": cited_int(src.get("numeric_cells")),
                    "placeholder": cited_int(src.get("placeholder_cells")),
                    "formula_error": cited_int(src.get("formula_error_cells")),
                    "text": cited_int(src.get("text_cells")),
                },
                "refusals": refusals_by_file.get(fname, []),
                "digest": src.get("numeric_digest"),
            }
        )
        files_logged += 1

    # 2. Per identity instance (`m0_identity`) — AISC + Mine Stats.
    exc_by_key: dict[tuple[str, str], dict[str, Any]] = {}
    for exc in id_ledger.get("exceptions") or []:
        if not isinstance(exc, dict):
            continue
        loc = f"{exc.get('file')}:{exc.get('sheet')}!{exc.get('cell')}"
        exc_by_key[(str(exc.get("family") or ""), loc)] = exc

    refused_by_key: dict[tuple[str, str], dict[str, Any]] = {}
    for ref in id_ledger.get("refused") or []:
        if not isinstance(ref, dict):
            continue
        loc = (
            ref.get("at")
            or f"{ref.get('file')}:{ref.get('sheet')}!{ref.get('cell')}"
        )
        refused_by_key[(str(ref.get("family") or ""), str(loc))] = ref

    identities_logged = 0
    aisc_counts: dict[str, int] = {"i": 0, "ii": 0, "iii": 0, "iv": 0, "v": 0, "np": 0}
    for inst in payload.get("instances") or []:
        if not isinstance(inst, dict):
            continue
        family = str(inst.get("family") or "")
        at = str(inst.get("at") or "")
        state = str(inst.get("state") or "")
        aisc_counts[state] = aisc_counts.get(state, 0) + 1
        exc = exc_by_key.get((family, at))
        ref_row = refused_by_key.get((family, at))

        cited = inst.get("cited") if isinstance(inst.get("cited"), dict) else {}
        operands = [
            {
                "role": op.get("role"),
                "at": op.get("at"),
                "sha256": op.get("sha256"),
                "claim_id": op.get("claim_id"),
                "v": op.get("v"),
            }
            for op in (cited.get("operands") or [])
            if isinstance(op, dict)
        ]

        cert_digest = None
        if state == "iii" and isinstance(exc, dict) and exc.get("certificate") is not None:
            cert_digest = canonical_sha256(exc["certificate"])
        missing_fact = (
            exc.get("missing_fact")
            if state == "iv" and isinstance(exc, dict)
            else None
        )
        refusal_code = None
        if state == "v":
            if isinstance(ref_row, dict):
                refusal_code = ref_row.get("code") or ref_row.get("reason_code") or ref_row.get("reason")
            elif isinstance(exc, dict):
                refusal_code = exc.get("code") or exc.get("reason_code")

        emit(
            {
                "event": "m0_identity",
                "ledger": "aisc",
                "family": family,
                "table_locator": at,
                "operands": operands,
                "state": state,
                "certificate_digest": cert_digest,
                "missing_fact": missing_fact,
                "refusal_code": refusal_code,
            }
        )
        identities_logged += 1

    def expand_ms_anchor(anchor_str: str) -> str:
        if ":" in anchor_str:
            q, rest = anchor_str.split(":", 1)
            mapped = ms_quarter_to_file.get(q)
            if mapped:
                return f"{mapped}:{rest}"
        return anchor_str

    ms_ledger = payload.get("mine_stats_ledger") or {}
    ms_disc_by_key: dict[tuple[str, str], dict[str, Any]] = {}
    for d in ms_ledger.get("discrepancies") or []:
        if isinstance(d, dict):
            ms_disc_by_key[(str(d.get("family") or ""), expand_ms_anchor(str(d.get("anchor") or "")))] = d

    ms_unres_by_key: dict[tuple[str, str], dict[str, Any]] = {}
    for u in ms_ledger.get("unresolved") or []:
        if isinstance(u, dict):
            ms_unres_by_key[(str(u.get("family") or ""), expand_ms_anchor(str(u.get("anchor") or "")))] = u

    ms_counts: dict[str, int] = {"i": 0, "ii": 0, "iii": 0, "iv": 0, "v": 0, "np": 0}
    for rec in ms_ledger.get("records") or []:
        if not isinstance(rec, dict):
            continue
        family = str(rec.get("family") or "")
        at = str(rec.get("at") or "")
        state = str(rec.get("state") or "")
        ms_counts[state] = ms_counts.get(state, 0) + 1

        disc = ms_disc_by_key.get((family, at))
        unres = ms_unres_by_key.get((family, at))

        operands_ms: list[dict[str, Any]] = []
        if isinstance(disc, dict):
            operands_ms = [{"at": expand_ms_anchor(str(c))} for c in (disc.get("cells") or [])]
        elif isinstance(unres, dict):
            operands_ms = [{"at": expand_ms_anchor(str(c))} for c in (unres.get("cells") or [])]
        else:
            operands_ms = [{"at": at}]

        cert_digest = None
        if state == "iii" and isinstance(disc, dict):
            cert_payload = disc.get("certificate") or {
                "anchor": disc.get("anchor"),
                "component": disc.get("component"),
                "cells": disc.get("cells"),
            }
            cert_digest = canonical_sha256(cert_payload)
        missing_fact = unres.get("needs") if state == "iv" and isinstance(unres, dict) else None
        refusal_code = (
            rec.get("reason_code") or rec.get("reason") or "mine_stats_input_refused"
            if state == "v"
            else None
        )

        emit(
            {
                "event": "m0_identity",
                "ledger": "mine_stats",
                "family": family,
                "table_locator": at,
                "operands": operands_ms,
                "state": state,
                "certificate_digest": cert_digest,
                "missing_fact": missing_fact,
                "refusal_code": refusal_code,
            }
        )
        identities_logged += 1

    # 3. Per vintage comparison (`m0_vintage_comparison`) — Part 3 (AISC + Mine Stats).
    public_claims = payload.get("public_claims") or {}
    claims_by_id = {
        c["claim_id"]: c
        for c in (public_claims.get("cells") or [])
        if isinstance(c, dict) and isinstance(c.get("claim_id"), str)
    }

    vintage_logged = 0
    cv_root = payload.get("cross_vintage_ledger") or {}
    cv_counts: dict[str, dict[str, int]] = {}
    for scope in ("aisc", "mine_stats"):
        ledger = cv_root.get(scope) or {}
        scope_counts: dict[str, int] = {"i": 0, "ii": 0, "iii": 0, "iv": 0, "v": 0, "excluded": 0}
        for entry in ledger.get("entries") or []:
            if not isinstance(entry, dict):
                continue
            subject = str(entry.get("subject") or "")
            period = str(entry.get("period") or "")
            metric = str(entry.get("metric") or "")
            series_key = f"{scope}:{subject}|{period}|{metric}"

            first_refs = entry.get("first") or []
            cur_refs = entry.get("current") or []
            first_ref = first_refs[0] if first_refs and isinstance(first_refs[0], dict) else {}
            cur_ref = cur_refs[0] if cur_refs and isinstance(cur_refs[0], dict) else {}
            first_claim = claims_by_id.get(str(first_ref.get("claim_id") or ""))
            cur_claim = claims_by_id.get(str(cur_ref.get("claim_id") or ""))
            if scope == "aisc" and cur_claim:
                # The two non-controlling interest lines refer to different costs.
                series_key += f"|occurrence={cur_claim['occurrence']}"

            cmp_obj = entry.get("comparison") if isinstance(entry.get("comparison"), dict) else {}
            state_val = entry.get("state")
            if state_val is None:
                scope_counts["excluded"] += 1
                effective_state = f"excluded:{entry.get('exclusion') or cmp_obj.get('state') or 'non_numeric'}"
            else:
                effective_state = str(state_val)
                scope_counts[effective_state] = scope_counts.get(effective_state, 0) + 1

            emit(
                {
                    "event": "m0_vintage_comparison",
                    "scope": scope,
                    "series_key": series_key,
                    "first_publication_value": format_claim_value(first_claim),
                    "first_locator": first_ref.get("at"),
                    "later_value": format_claim_value(cur_claim),
                    "later_locator": cur_ref.get("at"),
                    "rounding_only": cmp_obj.get("rounding_only"),
                    "state": effective_state,
                    "comparison_state": cmp_obj.get("state"),
                }
            )
            vintage_logged += 1
        cv_counts[scope] = scope_counts

    # 4. Per run (`m0_run`).
    wb_ver = cit_payload.get("workbook_verification")
    if normalized_lane == "real":
        if ns.expected_issuer != "barrick":
            raise AssertionError("the M0 real lane requires the Barrick registry")
        check_barrick(payload, wb_ver, ns.expected_through, aisc_counts)
        check = ns.workbook_check
        if (not isinstance(check, dict) or check.get("checked") != "registered_workbook_comparison"
                or check["through"] != payload["through"] or check["report_sha256"] != first["digest"]
                or check["workbooks"] != files_logged
                or check["aisc_targets"] != sum(aisc_counts.values())
                or check["aisc_comparisons"] != sum(cv_counts["aisc"].values())
                or check["aisc_non_numeric_comparisons"] != cv_counts["aisc"]["excluded"]
                or check["aisc_claims"] + check["mine_stats_claims"] != len(claims_by_id)
                or check["mine_stats_identities"] != sum(ms_counts.values())
                or check["mine_stats_comparisons"] != sum(cv_counts["mine_stats"].values())
                or check["numeric_cells"] != cited_int(payload["extraction"]["numeric_cells"])):
            raise AssertionError("independent workbook read does not match the logged population")
    elif ns.workbook_check is not None:
        raise AssertionError("a synthetic run cannot carry a registered workbook comparison")
    run_record = {
        "event": "m0_run",
        "binary_sha256": first["binary_sha256"],
        "assurance_sha256": first["digest"],
        "lane": normalized_lane,
        "payload_lane": payload_lane,
        "issuer": payload.get("issuer"),
        "through": payload.get("through"),
        "gate_eligible": gate_eligible,
        "counts_per_state": {
            "aisc": aisc_counts,
            "mine_stats": ms_counts,
            "cross_vintage": cv_counts,
        },
        "uncited_count": uncited_count,
        "workbook_verification": wb_ver,
        "workbook_check": ns.workbook_check,
        "state_root": state_root,
        "anchor": anchor,
        "certificate": certificate,
        "wall_clock_ms": round(ns.wall_clock_ms, 3),
        "git_sha": ns.git_sha,
        "files_logged": files_logged,
        "identities_logged": identities_logged,
        "vintage_comparisons_logged": vintage_logged,
    }
    emit(run_record)

    log_path.parent.mkdir(parents=True, exist_ok=True)
    with log_path.open("a", encoding="utf-8") as fh:
        fh.write("\n".join(out_lines) + "\n")

    print(json.dumps({**base, **run_record}, separators=(",", ":"), ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
