# BUDGET-AMEND-031 for `fmine-registry`

- **Crate:** `fmine-registry`
- **Planned / ceiling now:** 8000 / 9000 (`registries/loc_budget.toml`; `BUDGET-AMEND-020` approved `New planned: 8900`)
- **Actual:** Under the unchanged `9000` ceiling with optional forward-compatible `<issuer>.enrich.toml` sidecar loader (`NB-2`, `bd-4w06`).
- **New planned:** 9000
- **New ceiling:** 9000 (unchanged)
- **New scope:** Optional digest-bound `<issuer>.enrich.toml` (`fmine.sources.enrich.v1`) sidecar so post-freeze enrichment fields (`operating_ownership_pdf_sha256`, `ext_*`, `[[ext_*]]`) do not break pre-release blind binaries while core `[[source]]` intake stays strictly fail-closed (`bd-4w06`).
- **Gate served:** `GATE-LAYERS-00` (`xtask check-amend`) and `GATE-BULL-01` blind-binary intake (`bd-s9j3.4`).
- **Approval:** approved by project owner directive during 2026-12-07 reality-check remediation, 2026-12-07
