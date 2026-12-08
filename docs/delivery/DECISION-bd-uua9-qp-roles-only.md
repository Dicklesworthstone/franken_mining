# DECISION (`bd-uua9`): Roles-Only Qualified Person Entries in Tracked Evidence Notes

- **Date:** 2026-12-07
- **Bead:** `bd-uua9` (`NEW [WP-00]`)
- **Decision:** **Option 1 — Roles only (DESIGN).** Replace the four individual names cited from the Barrick Q1/Q2 2026 Mine Stats `Endnote!A2` cell with their officer titles and professional credentials (`Chief Technical Officer`; `VP Geology, MAIG`; `EVP Exploration`; `VP Geology, SME RM`) while preserving the exact cell locators (`Endnote!A2`).
- **Rationale:** Matches `AGENTS.md` ("Data, Confidentiality And Privacy": personal data never enters the repository; importers redact on ingest, even from public documents) at zero analytical cost — no computation uses an individual's name, only role and NI 43-101 qualification status.
- **Scope:** Working tree and future commits only; public git history is not rewritten. Any future `Endnote` importer must redact individual names on ingest and emit roles/credentials plus cell locators only.
- **Files updated:** `planning/mor/MOR_CASE.md` (`E671`), `planning/corpus/C1_barrick_public_stats.md` (`§3.2 QPs (A2)`). `E149` already carries zero names.
- **Authorization:** Executed under 2026-12-07 owner directive delegating recommended choices across open reality-check gaps and ready beads (Option 1 was the bead's pre-stated recommendation).
