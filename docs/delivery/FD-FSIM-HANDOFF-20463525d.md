# Upstream Hand-Off Note: `frankensim` Asks Verified at `20463525d` (`bd-fr47`, Appendix F.2.1)

- **Date:** 2026-11-29
- **Verified upstream commit:** `20463525d9775a18c1b237d2676f364f367175ab` (read-only; never working tree)
- **Scope:** Lists **only** the `send = yes` / `as is` rows from Appendix F.2.1 of
  `COMPREHENSIVE_PLAN_FOR_THE_DESIGN_OF_FRANKENMINING.md` (`FD-FSIM-01`–`06`, `FD-FSIM-10`). Record-only items
  (`FD-FSIM-07`, `-08`, `-09`) and deliberately-not-asked domains (geostatistics, condensed/aqueous thermochemistry)
  are excluded from this hand-off.
- **FrankenMining posture:** Lift-only (`FD-FSIM-00`, `KILL-3` confirmed in `docs/delivery/INT-FSIM-001.md`);
  FrankenMining never edits `frankensim`. Priority reductions marked `(recommended)` await FrankenMining owner
  confirmation.

## Asks to Forward to `frankensim` Maintainers

| ID | Priority | Gap & Ask | Evidence at `20463525d` (`FACT`) | FM Consumer & Interim Fallback |
|---|---|---|---|---|
| **FD-FSIM-06** | **P0** | Remove the 30 out-of-repo `../../../asupersync` (and sibling) path dependencies so a clean archive resolves `cargo metadata` with a single workspace `asupersync` version; resolve the E001 failing workspace targets and provide a stable-Rust path for `fs-qty`. | `20463525d:crates/fs-cheb/Cargo.toml:21` (`asupersync = { path = "../../../asupersync" }`); `git grep -l -E 'asupersync.*path' 20463525d -- 'crates/*/Cargo.toml' \| wc -l` → `30`; `docs/delivery/INT-FSIM-001.md`. | `GATE-FSIM-RECONV` (§27.1). Fallback: permanent lift-only (`KILL-3`, `registries/lifts.toml`). |
| **FD-FSIM-05** | **P1** | Add selected inversion (Takahashi / `selinv`) in `fs-sparse` for marginal variances. | `20463525d:crates/fs-sparse/src/lib.rs:1-14`; `git grep -i -l -E 'selinv\|selected inversion\|takahashi' 20463525d -- crates/fs-sparse` → `0`. | `fmine-numerics` (§13.9). Fallback: own implementation in `fmine-numerics`. |
| **FD-FSIM-01** | **P2** *(recommended from P1)* | Add geomaterial bundles (rock, ore, mineral, soil, slurry, tailings, liner steels, Bond Wi) in the current **v8** pack schema. *(Note: the sealed private-corpus clause is already satisfied upstream by `seal_corpus` / `CorpusChanged`.)* | `20463525d:crates/fs-matdb/src/pack.rs:20-34` (v1–v8); `20463525d:crates/fs-matdb-store/src/lib.rs:494-499`; `git ls-tree -d --name-only 20463525d -- data/matdb/seed-v1/ \| wc -l` → `302` (`0` rock/ore/mineral/soil/slurry/tailings bundles). | `BD-241`, §13.10. Fallback: `fmine-materials` sealed private corpus. |
| **FD-FSIM-02** | **P2** *(recommended from P1)* | Add Mohr–Coulomb and Hoek–Brown `SmallStrainLaw` implementations in **`fs-material`**, plus a locking-free element (mixed / B-bar) and limit-load continuation in **`fs-solid`** so shear-strength reduction (SSR) FEM does not over-predict confined limit loads. | `20463525d:crates/fs-material/src/plastic.rs:130`, `plastic/source.rs:224`, `plastic/thermal/expansion.rs:37` (J2 only); `20463525d:crates/fs-solid/src/plastic3.rs:1-8,34-41` (generic P1-tet driver; confined locking & no continuation no-claim); `git grep -i -l -e mohr 20463525d -- '*.rs'` → `0`; `hoek` matches only `Eça & Hoekstra` (`crates/fs-cli/src/solve.rs:1419`). | §14.2, `KILL-HIGH-2` (WP-18, M5). Fallback: `fmine-geotech::lem` + attested external analyses. |
| **FD-FSIM-03** | **P2** *(recommended from P1)* | Add unconfined (Richards) seepage and coupled consolidation. | `20463525d:crates/fs-conduction/src/lib.rs:1-15` (steady linear conduction only); `git grep -i -n -e richards 20463525d -- '*.rs'` hits only Richardson extrapolation (`0` Richards seepage files). | §14.5, `BD-318`. Fallback: `fmine-geotech::pore`. |
| **FD-FSIM-04** | **P2** | Add Bingham and Herschel–Bulkley non-Newtonian rheology in `fs-lbm`. | `20463525d:crates/fs-lbm/CONTRACT.md:3-6`; `git grep -i -l -E 'bingham\|herschel' 20463525d -- crates/fs-lbm` → `0`. | §17, §18. Fallback: correlation cards in `fmine-materials::cards`. |
| **FD-FSIM-10** | **P3** *(doc only)* | Update `README.md:1600`, which currently states "the nonlinear solid and fluid solvers are 2-D on fixture meshes", whereas `crates/fs-solid/src/plastic3.rs` and `crates/fs-solid/src/hyper3.rs` are 3-D tetrahedral solvers. | `20463525d:README.md:1600` vs `20463525d:crates/fs-solid/src/plastic3.rs:1-8` and `20463525d:crates/fs-solid/src/hyper3.rs:1-4`. | FM reviewers (§13.9, §14.2). Fallback: cite code directly, never README. |
