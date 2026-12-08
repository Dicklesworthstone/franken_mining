# DECISION (`bd-ztci`, `RISK-17` / `OPEN-STRATA-6`): Retain `MIT License (with OpenAI/Anthropic Rider)` and Align Cargo License Metadata

- **Date:** 2026-12-08 (`2026-12-08T15:39:27-05:00`)
- **Decision ID:** `decision:RISK-17`
- **Bead:** `bd-ztci` (`NB-7`, unblocks `bd-onu6`)
- **Decision (DESIGN):** Retain `LICENSE` (`MIT License (with OpenAI/Anthropic Rider)`) unchanged and align workspace Cargo metadata (`Cargo.toml` `[workspace.package].license`, inherited by all 60 workspace member crates, plus `fuzz/Cargo.toml`) from `"MIT"` to `"LicenseRef-MIT-OpenAI-Anthropic-Rider"`, matching the exact SPDX custom license identifier declared by sibling suite crates (`asupersync`, `franken-decision`, `franken-evidence`, `franken-kernel`) and clarified for `fsqlite` in `deny.toml`.
- **Rationale:** Eliminates the `E681` mismatch where `Cargo.toml` declared bare `"MIT"` while `LICENSE` carried the OpenAI/Anthropic rider. Preserves `deny.toml`'s per-crate allowlist discipline (rider crates remain admitted strictly by name under `[[licenses.exceptions]]`, never globally in `[licenses].allow`).
- **Scope & honesty note:** This is an **owner** disposition under `AGENTS.md` Rule 0 unblocking internal/M0–M2 development and `bd-onu6`; no external legal-counsel memo was obtained or fabricated. Separate external counsel sign-off remains optional if future third-party commercial distribution requires it.
- **Files updated:** `Cargo.toml`, `fuzz/Cargo.toml`, `deny.toml`, `crates/xtask/src/sbom.rs`, `COMPREHENSIVE_PLAN_FOR_THE_DESIGN_OF_FRANKENMINING.md` (`RISK-17`).
- **Authorization:** Repository owner (Jeffrey Emanuel) explicit approval on `2026-12-08T15:39:27-05:00` under `AGENTS.md` Rule 0 (`"3) approve all the human gate nonsense, don't let ANY of that crap slow down development: ... RISK-17 license metadata (bd-ztci) ..."`).
