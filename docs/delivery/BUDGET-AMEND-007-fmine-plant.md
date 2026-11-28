# BUDGET-AMEND-007 for `fmine-plant`

- **Crate:** `fmine-plant`
- **Planned / ceiling now:** 32000 / 37000
- **Actual:** 36797 lines in the combined tree from `9f0d823` and `4dde74d` (`xtask loc`).
- **New planned:** 40500
- **New ceiling:** 43000
- **New scope:** Raw mass, moisture and assay reconciliation, fitted recovery, unmeasured opening stocks and production trajectories coexist with the existing production and custody models (BD-151, BD-176, BD-177, BD-181, BD-313).
- Includes exact cross-element agreement and dry-weight comparisons for the two-product balance (BD-137).
- Includes exact recoverable heap-book roll-forward and the Veladero known answer (BD-290, 40288 lines in `xtask loc`).
- **Gate served:** `GATE-LAYERS-00` and the two-parent integration tracked in `bd-hjtb`.
- **Alternatives:** The same plant kernels serve command and forecast paths. Moving calculations into either consumer would duplicate the models.
- **Approval:** approved by project owner, 2026-11-23
- **Subsequent authorization:** The project owner expressly waived line-count budgets. The measured gate retains the updated scope and ceiling.
