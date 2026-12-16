# MOR_CASE — FrankenMining first-pass design (neutral case file)

RUN_ID: fm-2026-10-28-a. This is the case file for the Brenner/MOR hypothesis passes. It holds facts and open questions, not the lead agent's thesis.

## Decision contract

- **Primary question:** For FrankenMining, which architecture, epistemic model, sequencing and integration choices maximize decision value for a Tier-One integrated gold/copper miner? The system covers exploration → resource → plan → operate → process → tailings → account → allocate capital, and it must be built on the asupersync/frankensuite and frankensim.
- **Decision owner:** the project owner (the user). Barrick top management is the downstream audience. QPs/CPs own reserve classification. Controllers own GAAP judgment.
- **Horizon:** the design is for a 5–10 year program. The first credible demonstrator is needed within about 12 months.
- **Loss function, most costly errors first:**
  1. a false-certainty number reaching a reserve disclosure, a capital decision or a dam;
  2. an architecture that cannot scale to 10⁸–10⁹ blocks or 10⁵ drillholes;
  3. a wedge that management cannot see value in;
  4. duplicating suite substrate or forking upstream;
  5. missed upside from Bayesian regional reasoning.
- **Constraints:**
  - Rust; asupersync `Cx` everywhere; forbid unsafe.
  - Closed dependency universe; foreign tools are lab oracles only.
  - Consume, never fork, sibling repos.
  - Software never signs reserves or geotechnical sign-offs.

## Evidence (stable IDs; sources are planning/research/R1–R7)

### frankensim (R1)

- **E001** frankensim is unconverged. `cargo check` fails on 15 targets; it uses nightly-2026-07-06 and `generic_const_exprs` in fs-qty. Only `thermal.conduction-solve` is at L3.
- **E002** frankensim has no domain-extension protocol. FrankenTextiles consumes it by lifting files with `//! Provenance:` headers and golden-hash tests. A git dependency is likely broken by `../../../asupersync` path deps.
- **E003** Liftable crates that do not depend on asupersync: fs-qty, fs-math, fs-evidence, fs-ivl, fs-matdb, fs-thermochem, fs-tribo, fs-rand, fs-voi, fs-robust, fs-regime, fs-tropical, fs-eproc, fs-sparse, fs-package, fs-vvreg, fs-contract, fs-govern, fs-casebook, fs-mbd.
- **E004** All geometry is `Cx`-coupled: `fs_geom::Chart::eval(&self, Point3, &Cx)`.
- **E005** Geometry and representation crates:
  - fs-rep-sdf `VdbGrid<T>` (the 10⁹ target is unbenchmarked); fs-rep-voxel (MaterialField, PointCloud);
  - fs-rep-mesh (winding_exact, dual_contour, mesh_to_sdf); fs-rep-frep (CSG);
  - fs-mesh (delaunay, conservative_cell_remap); fs-geocon (volume_certified, min_thickness);
  - fs-asbuilt (registration from correspondences only; no ICP).
- **E006** Uncertainty and design crates:
  - fs-uq `KlExpansion` (dense, unconditional); fs-assimilate (EnSRF; dense Belief capped at 256);
  - fs-voi; fs-oed-e2e `run_campaign` (closest analogue to drillhole placement);
  - fs-bo (Matern GP); fs-robust (cvar); fs-dfo (CMA-ES, NSGA-III, dro);
  - fs-eproc (e-processes); fs-tropical (critical path).
- **E007** Physics crates:
  - fs-airflow (ventilation networks); fs-conduction (operator twin of confined Darcy seepage);
  - fs-lbm (no Bingham/Herschel-Bulkley); fs-solid (J2 only, no Mohr-Coulomb/Hoek-Brown); fs-tribo `ArchardLaw`;
  - fs-convection `CorrelationCard` pattern; fs-vvreg benchmark registry.
- **E008** fs-evidence: `Evidence<T>`, unforgeable `Certified<T>`, `ValidityDomain`, `ModelCard`, `Color::{Verified,Validated,Estimated}` with no laundering. Typed refusals: `NoClaimInDomain`, `Violation{code,what,fix}`.
- **E009** The matdb pipeline seals corpora; the pack schema is frozen at v7. The 183 bundles and 1,012 claims contain no rock, ore, slurry, tailings, liner or Bond Wi data. A sealed private corpus is possible.
- **E010** Gaps in frankensim: geostatistics; Mohr-Coulomb/Hoek-Brown/LEM/SSR; pit and stope optimization; drillholes; Richards/Biot; DEM; ICP; CRS/EPSG; DXF/OMF/LAS/E57/GeoTIFF; mining units and money; integer scheduling.

### Runtime and substrate (R2)

- **E011** The suite pins asupersync 0.5.0; main is 0.6.0. `[patch.crates-io]` is needed to avoid two `Cx` types.
- **E012** asupersync primitives:
  - `Cx`, `Scope`, `CapSet`, `Outcome{Ok,Err,Cancelled,Panicked}`, request→drain→finalize;
  - Budget, Obligations, `LabRuntime`, Spork supervisors, ATP;
  - franken-evidence `EvidenceLedger`, franken-decision `DecisionContract`/`LossMatrix`/`FallbackPolicy`.
- **E013** frankengraphdb is unreleased (~12k tests).
  - Live: time travel `FOR SYSTEM_TIME AS OF SEQ`, `execute_certified`, `CALL fnx.*`.
  - Not live: valid time, branches, MVs. There is no spatial index, and one was rejected for 1.0.
- **E014** frankensqlite v0.4.12 is mature, with R-tree, geopoly and FTS5.
- **E015** The suite has 35 idioms. They include: closed dependency universe; foreign tools as lab oracles only; canonical ledger plus derived projections; recorded vs valid time; robot-first single artifact; doctor plan/apply; evidence labels FACT/DESIGN/HYPOTHESIS/TARGET/OPEN; claim classes; stable ID prefixes; registries as data; certified replayable results; DecisionCards; kill gates; subset-never-substitute; consume-never-fork.
- **E016** Storage by shape of authority:
  - fgdb for temporal evidence graphs;
  - an owned delta ledger with an adapter ladder for high-rate telemetry;
  - content-addressed object graphs for block models, point clouds and shells;
  - fsqlite R-tree or an owned index for spatial data.

### Numerics (R3)

- **E017** frankenscipy fsci-opt linprog/milp handles dense, small-to-medium problems only.
  - fsci-sparse max-flow wraps at int32. fsci-spatial has KDTree and Delaunay. fsci-stats has 95+ distributions, CensoredData, KDE and Sobol/LHS.
  - franken_networkx uses string nodes and is not for million-block pits.
- **E018** No suite repo contains: kriging, variograms, MCMC/HMC, pseudoflow, GeoTIFF, EPSG, LAS, ICP, SfM, RF/GBT, NPV/IRR.
  - frankenjax has autodiff but no samplers.
  - Born-digital PDF extraction is missing; franken_ocr handles scanned documents only.

### Accounting (R4)

- **E019** franken_accounting (FA) is the book of record and mechanical layer only. Judgment stays outside it.
  - Single writer per book; 118→439 ms per post in a debug build; CloseRun not started; perf unproven; feature freeze.
  - No metal or mass units. FA-INV-12 (external subledger summary) is dormant.
- **E020** Integration posture:
  - typed intents via the `fa` robot CLI and `fad`, or fa-mcp;
  - thin Canon rules for account determination only;
  - summary entries carrying the detail Workpaper digest;
  - `ImportReceipt Connector{franken_mining/<module>}`;
  - FrankenMining-generated evidence is self-sourced, so it needs third-party docs or a human `Reviewed` attestation.
- **E021** FrankenMining must build a 17-part mining domain pack:
  - metal accounting subledger; production costing; IFRIC 20 stripping; UoP DD&A; E&E; ARO; impairment;
  - concentrate provisional pricing; streams and royalties; hedging; mining taxes; JV; capital projects;
  - AISC/AIC/C1; reserves register; chart/Canon/statements; close orchestrator and controls.

### Textiles patterns (R5)

- **E022** Four claims are never conflated. For mining these are Parity / Known-answers / Reconciliation / Performance.
  - Oracles are pinned and never regenerated from the candidate. One authority per number. Refusals, not clamps.
  - Textiles is 2.7× over its LOC ceiling, so a budget protocol is needed from day one. Its delivery log ballooned the plan (§25 grew to 82%).
- **E023** Flags software never sets true: `reserve_disclosure_claim`, `execution_authorized`, `geotechnical_signoff`, `regulatory_compliance_claim`.
  - Authorization refusals: unknown reactive ground → no ANFO; unknown PAG → no NAF dumping; unknown moisture vs TML → no shipping.
  - Drill results are material non-public information (MNPI).

### Industry (R6)

- **E024** Barrick Mining Corp:
  - The President and CEO has been permanent since February 2026; the North American Barrick IPO is targeted
    for end-2026.
  - Avathon is the strategic tech partner ("Computational Knowledge Graph" plus agents).
  - Komatsu FrontRunner AHS runs at NGM; Barrick uses SAP S/4HANA and Pitram.
- **E025** Reserve replacement and AISC are published on more than one basis across disclosures (append below), so
  each figure needs its basis key (BD-332).
- **E026** Industry economics:
  - Cost per discovery is $218M (2011–20); discovery to production takes ~16–18 years.
  - Schedule compliance can be as low as 30% (EY). GISTM has 77 requirements.
  - Bertisen & Davis capex overrun +14%; Bond et al. 21%.
- **E027** OEMs are consolidating mining software (Cat-RPM, Weir-Micromine, Sandvik-Deswik, Komatsu-Modular, Hitachi-Wenco, IMDEX-Datarock, Maptek). OMF v2 has an MIT Rust library, `omf-rust`.

### Technical methods (R7)

- **E028** Prospectivity state of the art:
  - LGCP/SPDE intensity on mineral-system covariates; marks (tonnage, grade); discovery thinning by effort and detectability; negative evidence enters only via thinning; four absence classes;
  - Bayesian search theory; USGS three-part/MapMark4 as a degenerate parity mode; terrane partial pooling (pooled and local differ in 14/16 assessments);
  - validation by blocked/LOCO/temporal hindcast, PR-AUC, conformal and AOA.
- **E029** Geostatistics and reconciliation:
  - Kriging conditional bias; local-uncertainty-correction (LUC) slope ≈0.1; SGS/TB/MPS/SPDE simulation.
  - Reconciliation is joint state estimation over the material-flow graph. F-factors serve as hierarchical bias priors.
- **E030** Planning methods:
  - pseudoflow (MineFlow parity oracle), MineLib regression set, Lane cut-off, Bienstock-Zuckerberg (BZ);
  - COSMO stochastic, value of the stochastic solution.
- **E031** Reporting codes:
  - JORC 2012 is in force. Provisional JORC 2026 adds mandatory reconciliation and Risk = effect of uncertainty.
  - NI 43-101 replacement proposed (June 2025); S-K 1300.
  - CP/QP classification must not be automated.
- **E032** Epistemics:
  - KK (revocable); KU-a/KU-p/KU-s with calibration flags; UU (budget, detect, hedge, convert); unknown knowns.
  - Evidence classes: measured/derived/modelled-calibrated/modelled-uncalibrated/elicited/transferred/assumed/attested.
  - Forecast & calibration ledger; surprise monitor; synthetic-truth mine.

### FrankenSurveillance pattern (read directly)

- **E033** Three planes (authority, cognition, effect) plus a packet plane.
  - Knowledge states: known/estimated/unknown/conflicted/stale/not_observable/redacted/indeterminate.
  - Negative evidence requires observability preconditions.
  - SituationCapsule/WorldEnvelope; InvestigationCase with VOI; plan/commit; hydration H0–H4.

## Pivotal questions (assigned to passes)

- **PQ-1** Canonical subsurface representation, and how frankensim geometry participates.
- **PQ-2** Regional Bayesian prospectivity method, and how negative evidence and analog transfer enter.
- **PQ-3** Planning and optimization under geological, price and execution uncertainty, plus solver build vs boundary.
- **PQ-4** Storage authority, runtime region tree, and the frankensim, FA and fgdb consumption postures.
- **PQ-5** Native representation of KK/KU/UU, with probabilities that stay honest and calibratable.
- **PQ-6** Wedge and sequencing: what proves value to a Tier-One miner's top management first, and why this fails.
- **PQ-7** Executive capital allocation (new plays, junior equity, expansions) as one comparable decision object.

## Unknowns (recorded, not resolved here)

- Real Barrick data access, formats and confidentiality regime.
- Whether frankensim converges on the program's timeline.
- FA performance at real book scale.
- Whether a pure-Rust LP/MILP of adequate scale is attainable in the program's timeline.

## Additions after the audit rounds and the corpus pass (2026-10-28)

- **E034** Newmont served Barrick a notice of default on 3 Feb 2026 concerning the NGM joint venture and the
  wholly owned Fourmile; it was settled on 10 Aug 2026 (B5 W4; FACT V-S, press sources). NGM operating data is
  JV-sensitive.
  - Corpus corroboration: Barrick "anticipates Fourmile will be incorporated into the Nevada Gold Mines joint
    venture, at fair market value, if certain criteria are met" (E139). Fourmile valuations are therefore
    transfer-price inputs and belong in a walled lane (plan §11.7, §37.3).
- **E035** The proofs the industry believes are single-asset operational uplifts, not assurance: Freeport "TROI" at
  Bagdad, about +10% throughput and about +1 point copper recovery with no new capital (B5 W8; consultant-reported).
  Twins stall on people (Lihir, B5 W9).
- **E031 update.** JORC 2012 remains in force (Oct 2026); the provisional JORC Code 2026 is still being finalized
  (R7 §4.2), so the plan says "exposure draft" or "provisional", never "in force". The NI 43-101 replacement
  proposal adds QP data-verification disclosure per technical-report item (B5 W7).
  - Corpus: Pueblo Viejo's 2026 report already publishes F1A/F1B/MCF tables, a rated risk table, a GISTM class and
    an IAS 37 closure split, while the 2012/2018 RPA reports (Porgera, Veladero, Zaldívar) publish none of them
    (C4 P11). Disclosure depth is a per-report attribute, not a per-code one.
- **E029 correction (append-only; the original row stands as written).** LUC is *Localised Uniform Conditioning*
  (Abzalov 2006; E352), not "local-uncertainty-correction". The slope ≈ 0.1 figure traces to Assibey-Bonsu &
  Muller (2014) through R7 and is FACT[U] until its page is pinned. The corpus supplies the mechanism (b ≈ ρ for
  any variance-restoring estimator; E355) and the originator's validity conditions (E353).

### Corpus evidence blocks (`planning/corpus/`)

Each block was produced by one read-only agent against `corpus_of_input_docs/` (quick-mode PDF conversion; every
value marked FACT was re-read from the PDF text layer or the xlsx cell, not from the markdown mirror). Page cites are
PDF page numbers; xlsx cites are `<file-period>:<Sheet>!<Cell>`.

| Block | Report | Source documents | Ids used | Strongest plan impacts (plan section) |
|---|---|---|---|---|
| E101–E149 | `C1_barrick_public_stats.md` | Barrick Q1 and Q2 2026 Mine Stats (xlsx); Fourmile, Lumwana and Tanzania investor decks | 49 | M0 coverage is 2025Q1–2026Q2 with no per-site GEO (§37.3); xlsx locators and the GATE-BULL-01 scoring rule (§21.6); aggregation layers L_corp/L_JV; GB-26 metal-balance and sold/produced factors; 190% vs 504% bridge (OPEN-BULL-4); Lumwana recovery-led variance (M2) |
| E151–E199 | `C2_nevada_technical_reports.md` | NI 43-101 reports: Carlin (2025), Cortez (2022), Turquoise Ridge (2024) | 49 | No public slope or kriging efficiency (GB-11 data gate); NGM MCF out and the "GC adjustment" plug (§20.4); preg-rob as a spike-test % (§17.3); Goldstrike CIL since Q1 2023; 71 lab-vs-plant pairs; cut-off fixed point; pseudoflow in production; closure bond vs estimate (§18.6) |
| E201–E249 | `C3_africa_technical_reports.md` | NI 43-101 reports: Kibali (Feb 2026), Loulo-Gounkoto (2023) | 49 | Site-specific F-factor registry (§20.4); irreproducible published cells; FoS-only acceptance criteria (GB-39); Kibali compensating errors 2016–2025; Loulo-Gounkoto 2025 host-state action (RISK-26); fiscal regime rows; hoist factor ≈ 0.81 |
| E251–E299 | `C4_americas_png_reports.md` | Pueblo Viejo (2026), Veladero, Zaldívar and Porgera technical reports | 49 | Heap book on a recoverable basis (GB-20, §25.2); stockpile degradation state (§20.8); per-row point of reference (§24.3); heap/VLF and riverine facilities, gate and valve state (§18.3); tenure (G-HALL-6); bitemporal ownership |
| E301–E349 | `C5_reko_diq_esia.md` | Reko Diq Early Works ESIA | 49 | Requirement sets beyond GISTM and the commitments register (§18.2, G-FREE-7…10, OB-COMMIT); chemical basis (§25.2); certificate-vs-report reconciliation; groundwater data gate; state-equity ownership; community-data redaction (§31.2) |
| E351–E399 | `C6_textbook_techniques.md` | Abzalov, *Applied Mining Geology*; Waltham, *Foundations of Engineering Geology*; Lacy; a mining-geology lecture note (reference-only) | 49 | LUC b ≈ ρ and the slope-plus-correlation flip (GB-11); CRM SD basis (§12.4); CV_AVR%, Gy calibration, twins, core recovery (§12); Highwall card rules and TARP triggers (§14) |

Rights and privacy: textbook pages are cited, never shipped as fixtures; personal data in source appendices (phone
numbers, named individuals) is not reproduced anywhere in the case file or plan.

### Corrections appended after the corpus pass

- **E148 correction (append-only; 2026-10-28, appendix cross-check).** "2025Q1–2026Q2" in E148 and in the C1 index
  row above is shorthand for the workbooks' six period blocks, not a contiguous run of six quarters. The Q1 and Q2
  2026 workbooks each carry only their own period and the prior-year comparative (period headers re-read from the
  xlsx: years 2025 and 2026 only; "three months ended March 31", "three months ended June 30", "six months ended
  June 30"). Per-site quarters available: 2025Q1, 2025Q2, 2026Q1, 2026Q2, plus H1 2025 and H1 2026. **2025Q3 and
  2025Q4 are not in the corpus** and join 2024 and Q3 2026 in the M0 data gate (plan §21.6, §37.3).

### Research evidence blocks (`planning/research/W1–W5`, 2026-10-28/29)

Each block was produced by one agent working from public primary sources (SEC EDGAR, Barrick's IR host, official
gazettes and statute texts). The agents did not edit the plan or this file; the rows live in each report and are
indexed here. Like the corpus rows, they are proposed evidence until the independent claim audit (plan H-4) runs.

| Block | Report | Sources | Strongest plan impacts (plan section) |
|---|---|---|---|
| E401–E449 | `W2_host_state_events.md` | Barrick 40-F/6-K filings 2019–2026; Zijin HKEX notices; Mali JO (Loi n°2023-040); First Quantum releases and AIF; DRC JO (Law 18/001); B2Gold AIF | Mali 2023 Code applied retroactively, royalty ~18%; Porgera 2017 application, 24.5%/23.5%; Cobre Panamá timeline; DRC Art. 80 renewal +5% (§23.4, §21, RISK-26) |
| E451–E499 | `W1_barrick_mine_stats.md` | Ten Barrick Mine Stats workbooks Q1 2024–Q2 2026, MD&As, AISC workbooks; Q3 2026 release notice | M0 coverage Q1 2024–Q2 2026; Q3 2026 releases 9 Nov 2026; 17 discrepancy candidates; corporate AISC layer +$23.57 to +$88.66/oz (§21.6, §37.3, Appendix I) |
| E501–E549 | `W3_data_residency.md` | Statutes and regulations of PK, ZM, TZ, CD, ML, PG, DO, AR, CL, SA, US, CA | 72 residency rows; Zambia DPA s.70 localisation; Reko Diq under BMR 2002 r.56/r.71 (§26.14, §31.2) |
| E551–E599 | `W4_m2_site_and_data_access.md` | Barrick filings and site decks; Lumwana TR; Avathon release | Lumwana stays M2 primary on a grade-adjusted recovery gap; P(site data by month 7) = 0.3 (§34.4, §37.3) |
| E601–E649 | `W5_figure_verification.md` | Barrick 2026 Circular and releases; Newmont 10-K, proxy and releases; MinEx, McKinsey, FactSet, ICMM, vendor pages | 72 figures checked: Tanami 2 history and the 190%/504% bases corrected; pay GEO at fixed reserve prices (Part I, §21, §23) |

### Direct checks (2026-10-29)

- **E651** crates.io returns HTTP 404 for `fmine`, `fmined`, `fmine-core`, `fmine-cli`, `franken_mining`,
  `franken-mining` and `frankenmining`, and the crates.io search API returns 0 crates for "fmine" (FACT; API
  queried 2026-10-29 with a generic User-Agent). OPEN-B4-09 closes with `fmine`.
- **E652** GitHub repository search for "fmine" returns only unrelated `fminer` and `FMinecraft` projects in its
  top results; no `fmine` binary or crate was found (FACT[secondary]: search ranking, not an exhaustive census).
- **E653** crates.io lists asupersync `max_version` = `newest_version` = 0.5.0, published 2026-09-12; the previous
  releases are 0.4.11 (2026-09-10) and 0.4.10 (2026-09-01). No 0.6.x is published (FACT).
- **E654** The local asupersync repository's main branch declares `version = "0.6.0"` (HEAD 83175f51a, 2026-10-28);
  its newest tag is v0.5.0 (FACT; read-only `git log` and `git tag`).
- **E655** Sibling manifests under `/Users/jemanuel/projects` that take asupersync from crates.io pin `=0.5.0` or a
  caret `0.5.0` (which excludes 0.6); franken_networkx allows `>=0.3.4, <0.6`. The frankengraphdb,
  franken_accounting, frankensqlite and frankensearch lockfiles resolve 0.5.0. frankensympy (`fsym-runtime`,
  `fsym-durable`, `fsym-python`; lockfile 0.6.0) and frankensim (lockfile 0.5.0) depend on it by path.
  `fsym-core` has no asupersync dependency (FACT; read-only grep of `Cargo.toml` and `Cargo.lock`).

### Corrections appended after the research pass

- **E024 (append-only).** The North American Barrick IPO is officially targeted for end-2026 (Q2 2026 release);
  on 29 Sep 2026 the CEO said it may slip into January 2027 (FACT[U]; W5 E615, E616). The President and CEO has
  been permanent since 4 Feb 2026 (W5 E614).
- **E025 (append-only).** Reserve replacement is published on two bases in the same Circular (gold ~190%, GEO 504%,
  both 2023–25 and ex-A&D), and gold AISC on two bases ($1,423 and $1,637). The reserve-replacement bases are
  disclosed; the bridge between the two AISC figures is not (W5 E603–E608).
- **E026 (append-only).** Discovery to production averages 15.7 years (127 mines, 2002–23 starts) to 17.9 years
  (2020–23 starts) per S&P (FACT[U]); MinEx/CSIRO gives about 13 years. Bond et al. 2007: 21% of 412 interpreters
  found the correct setting (W5 E636, E639).
- **E027 (append-only).** OEMs own most mine-planning and fleet software (Cat–RPMGlobal 2026, Weir–Micromine 2025,
  Sandvik–Deswik 2022, Komatsu–Modular, Hitachi–Wenco); non-OEM firms are consolidating too (IMDEX–Datarock 2026,
  Maptek–PETRA 2026) (W5 E646, E647).
- **E035 (append-only).** Freeport's TROI figures are consultant-reported and seen only second-hand (FACT[U]); Lihir's
  twin claims only unquantified benefits (W5 E643, E644).
- **E148 (second append, 2026-10-29).** The data gate in the E148 correction above is closed except for Q3 2026:
  W1 retrieved every quarterly workbook from Q1 2024 to Q2 2026 (E451, E452). Q3 2026 releases on 9 Nov 2026 (E454).
- **E248 (append-only).** All three Loulo-Gounkoto dates hold (W2). The provisional administrator took day-to-day
  control on 23 Jun 2025; the Q3 2025 workbook's "September 16" is a footnote error (E476); the "no Q1–Q3 2025 data"
  footnote is wrong for Q1 2025, whose first publication carries production (E477, E478).
- **R6 §0 item 5 (noted here; R6 is not edited).** The Mali settlement payment is $253M (FCFA ~143bn, 28 Nov 2025)
  in Barrick's own filing, not the ~$430M press figure (W2 E408; W5). The Avathon release is dated 23 Sep 2026, not
  25 Sep. R6 §6.2's Tanami line needs the E631/E632 correction.
- **OPEN-R7-4 (owner decision, 2026-10-30).** The register records public, sourced facts that the design uses.
  Earlier wording was changed going forward; history is not rewritten.

### Independent corpus claim audit (AUDIT_4), second-wave review (AUDIT_5), and Brenner pass B6 (2026-10-29)

- **Independent corpus claim audit (`planning/mor/audits/AUDIT_4_corpus_claim_verification.md`, closing H-4 for E101–E399 and the 18 workbooks).** Two independent second-reader subagents and a deterministic openpyxl workbook verifier audited all 294 corpus evidence rows (`E101–E399` across `C1–C6`) against the primary PDF text layers (`pdftotext -layout`) and `.xlsx` cells, plus all 44,328 populated cells across the 18 Barrick Mine Stats (10) and AISC (8) workbooks (`2024Q1–2026Q2`):
  - **273 / 294 rows (92.9%)** verified `EXACT` against the cited PDF page or `.xlsx` cell.
  - **18 / 294 rows (6.1%)** verified `CONFIRMED_WITH_NUANCE` (e.g., Carlin Table 13-8 vs Table 13-10 numbering, Carlin Table 13-12 exponential vs Cortez rational-cubic roaster curves, Pueblo Viejo Table 15-8 `$14.78/t` evaluation vs `$14.76/t` printed example, and two hidden external-link sheets `Sheet1` / `All Data_Output` in `Q1/Q2 2026 AISC.xlsx` holding `154` `#REF!` cells that must be ignored alongside the visible `YTD` `#REF!` region).
  - **3 / 294 rows (1.0%)** had minor PDF page-offset typos (`E124` p.5 → p.6; `E134` p.15 → p.9; `E239` p.301 → p.302), all corrected in place in `C1` and `C3`.
  - **0 / 294 rows (0.0%)** had substantive factual or numerical errors.
- **Second-wave review (`planning/mor/audits/AUDIT_5_second_wave_review.md`, advancing H-1 to Round 2).** Audited the post-`BD-309–BD-320` and post-`W1–W5` plan against the primary corpus, sibling crate conventions, and the 320-bead DAG. All 8 findings (Carlin/Cortez table and roaster curve attribution in `§15.6`, Pueblo Viejo `Qty<MassFraction, DryBasis>` scaling in `§15.6`, `G-CORE-1`/`G-CORE-2` and `G-STRATA-11` guard registry symmetry in `§12.6`/`§13.11`, `FMINE-REF-108` and `FMINE-REF-504` refusal-code parity in `§8.4`/`§25.6`/`§31.3`, `PO-LODE-15` naming consistency, `BD-161`/`BD-312` → `BD-309` DAG edges bringing the 320-bead graph to 533 edges with 0 cycles, and `fmine-time` `QuadTemporalStamp` description in `§28.3`) were folded into the plan.
- **Brenner pass B6 (`planning/brenner/B6_operations_plant_tailings_workforce.md`, closing H-2 / §36.4).** Executed a full 17-hypothesis Brenner tournament (`H-B6-1`–`H-B6-17`) over operational dispatch (`Headframe`, §16), plant metallurgy (`Crucible`, §17), tailings/environmental governance (`Freeboard`, §18), and workforce/fatigue/bootleg safety (`Muster`, §19), adding `G-CRUC-6`, `G-FREE-11`, `G-MUST-6`, and Gold-Box cards `GB-40`–`GB-43` to the plan and Appendix B/D.

### Second-reader checks of the concurrent revision (2026-10-29)

Two primary-source agents re-read every new FACT claim of the concurrent revision (BD-309–BD-320, B6, and the
AUDIT_4/AUDIT_5 fold-in) against the corpus PDFs and workbooks and the Barrick releases. The new mathematics was
checked numerically. The plan's Appendix H.5b lists the corrections. New evidence rows:

- **E656** Fourmile intercepts: FM24-200D 738.8–740.1 m, 1.3 m @ 16.25 g/t, labelled "Wenban 5/8 contact – Double
  Refractory Roaster feed"; FM24-209D 1.6 m @ 30.6 g/t within 16.3 m @ 47.07 g/t, labelled "Silicified Structural
  controlled – Single Refractory Roaster or Autoclave feed"; FM25-260DW1 3.4 m @ 37.16 g/t (Fourmile deck p.6, p.8;
  FACT).
- **E657** Fourmile timeline: 16 rigs in Q4 2025, 20 surface rigs in 2026, Bullion Hill decline development in 2026,
  underground drilling from the Goldrush MPD in 2027 (Fourmile deck p.4; FACT).
- **E658** IPO perimeter: a NewCo anchored by the NGM and Pueblo Viejo JV interests plus the wholly owned Fourmile,
  with a small minority IPO (Barrick release, 1 Dec 2025,
  https://www.barrick.com/English/news/news-details/2025/barrick-announces-evaluation-of-an-IPO-of-its-north-american-gold-assets/default.aspx).
  Barrick and Newmont agreed on 9 Aug 2026 to vend Fourmile (Barrick) and Mike/Fiberline (Newmont) into NGM (Barrick
  release; Q2 2026 MD&A; FACT).
- **E659** Goldstrike autoclave feed windows: alkaline CO3 > 8% (Table 13-9); acid SS < 2.8% and CO3 < 8% (Table
  13-10). Recovery (Tables 13-13, 13-14): the same piecewise cubic in grade (opt) for both modes, acid about +8.09
  points (Carlin TR PDF p.143, p.146; FACT).
- **E660** Goldstrike roaster recovery R% = 92.03 − 37.36·exp(−12.94·g), g in opt (West Leeville, All Others); 87.53 −
  … for Turf and Four Corners; Pete Bajo uses a log form; no validity range printed (Fig 13-11 spans about 3–13 g/t)
  (Carlin TR Table 13-12, PDF p.144; FACT).
- **E661** Four Corners roaster: R = (g − T)/g with T = 1.821×10⁻⁵·As + 0.127·g − 4.890×10⁻⁴ (g in opt, As in ppm)
  (Carlin TR Table 13-16, PDF p.147; FACT).
- **E662** Carlin mining fleet: 40 Komatsu 930E, 15 CAT 793, 3 CAT 789, 2 CAT 785, 4 CAT 777; the TR does not mention
  autonomy (Carlin TR §16, PDF p.254–255; FACT).
- **E663** Goldrush ore goes to the Goldstrike and Gold Quarry roasters (PDF p.169); Cortez refractory ore is trucked
  about 115 km at about 2.3 Mt/a in 36 t loads (PDF p.35); Cortez Pipeline CIL has 8 tanks with 36–48 h retention (PDF
  p.266). Turquoise Ridge ore goes to Sage (Turquoise Ridge TR PDF p.146) (Cortez TR; Turquoise Ridge TR; FACT).
- **E664** Pueblo Viejo flotation + POX variable cost (Table 15-4): plant −1911.2S⁴ + 857.27S³ − 128.24S² + 11.236S +
  6.8302 US$/t, S as a fraction; power (794.9833S + 22.3323) kWh/t × US$0.07912/kWh. Table 15-8 gives 14.76 US$/t
  at S = 0.0904. Only flotation + POX costs are published (PV TR PDF p.217; FACT).
- **E665** Pueblo Viejo mining cost: ore 3.20, waste 3.68, incremental ore −0.48 US$/t (Table 15-2). TSF sustaining
  capital: ore 5.96, waste 2.25, difference +3.71 US$/t (Table 15-5). The stated reason is temporary WRSF rehandle or
  TSF co-disposal (PV TR §15; FACT).
- **E666** Pueblo Viejo 2025 MCF reconciliation: plant cone opening 281.7 kt @ 2.41 g/t, closing 352.1 kt @ 2.44 g/t
  (PV TR Table 15-10, PDF p.222; FACT).
- **E667** Pueblo Viejo tailings: El Llagal until 2030; Naranjo from mid-2030 to 2048. PAG waste goes into a dump
  inside the Naranjo impoundment from 2028 to 2045 and is submerged at the end of mining under at least 10 m of
  tailings; temporary WRSF before then (PV TR §18; FACT).
- **E668** Lumwana: 52 Mtpa run rate during 2028, peak design 54 (p.18, p.23); shovel electrification (p.21); "for
  every MW generated more than a third is lost as unusable reactive power" (Zutari 2024, p.30); 330 kV lines
  complement STATCOMs at neighbouring mines (p.30); 100% BESS backup, 50% emergency generation, 45% imported within
  the SAPP, emergency capacity to 31.5 MW by Q4 2025 (p.29) (Lumwana site-visit deck; FACT).
- **E669** Kibali power: Nzoro II about 22 MW, Ambarau 10.6 MW, Azambi 10.2 MW (42.8 MW peak); 32 MW high-speed
  diesel; a 7 MW BESS (2020) cut the spinning reserve from nine generators to four; 16 MW solar and 15 MW BESS (2025);
  about 85% renewable energy (Kibali TR PDF p.28, p.294; FACT).
- **E670** Loulo-Gounkoto (80% basis): Q2 2026 914 kt processed at 3.25 g/t with 92% recovery; production 88 koz in
  Q2, 64 koz in Q1 and 152 koz in H1; royalties (US$/oz) Q1 684, Q2 585, H1 629; TCC Q2 1,897, H1 1,906; AISC Q2
  2,240, H1 2,104 (`Barrick_Q2_2026_Mine_Stats.xlsx` and `Barrick_Q1_2026_Mine_Stats.xlsx`, sheet `Minestats3`; FACT).
- **E671** Qualified persons in the Q2 2026 release endnote (roles only per `DECISION-bd-uua9-qp-roles-only.md`):
  Chief Technical Officer; VP Geology, MAIG; EVP Exploration; VP Geology, SME RM (Q2 2026 workbook, sheet
  `Endnote`, cell A2; FACT).
- **E672** Pueblo Viejo ownership: 60% Barrick, 40% Newmont (PV TR PDF p.15; FACT).

**Corrections to the 2026-10-29 AUDIT_4/AUDIT_5 block above (append-only).**
- AUDIT_4's three page-locator fixes are **E146** (FM p.15 → p.14), **E211** (K p222 → p221) and **E212** (K p222 →
  p220), as AUDIT_4 §2.1 states and as the corpus files now read. The block above lists E124, E134 and E239 by
  mistake.
- The nuance "Carlin Table 13-12 exponential vs Cortez rational-cubic roaster curves" is wrong. Neither the
  0.8926·[1 − exp(−22.2995·(Au − 0.032))] law nor the rational cubic 1.1536 − 0.0046/g − … appears in any corpus
  document. Table 13-12 is E660 above; E154 is roaster MCF and E181 is Turquoise Ridge intercepts.
- The Pueblo Viejo Table 15-8 check works at S = 0.0904 (14.76 US$/t), not S = 0.0368.

### Round 7: M0 code and execution evidence (2026-10-29)

The round-7 modes-of-reasoning run (`planning/mor/r7/`) added these rows. Full text, commands and logs are in
`planning/mor/r7/MOR_CASE.md` and `planning/mor/r7/.mor/run-20261029T183653Z/repro/`; ids E700–E814 (claim-level
evidence added during normalisation) are defined there only.

- **E673** Git: local commit `68e7091` (2026-10-29 13:42 -0400) adds 15 crates, `xtask`, registries, ADR-RNG-01, CI
  and `.beads/` (320 issues); its message says WP-00..WP-03 and WP-06 are implemented. Not pushed: `origin/main`
  and `origin/master` stay at `30ee8f5` (FACT).
- **E674** `cargo test --workspace` at `68e7091`: 59 unit tests pass over 16 binaries; doc-tests 0 (FACT, execution).
- **E675** `xtask check-all` prints "GATE-LAYERS-00 PASS: 60 crates registered, 8859 actual Rust LOC" (FACT,
  execution).
- **E676** `fmine assure public --issuer barrick` exits 0 and prints one envelope (1,108 bytes, byte-identical on
  rerun) with gold FY2025 AISC 1,638.10 vs "reported" 1,638, a North Mara LMDI labelled 2024 Q1→Q2 (1,297 →
  2,582) and reserve replacement 190%/504% (FACT, execution).
- **E677** None of the 18 workbook names compiled into `BARRICK_18_WORKBOOKS` exists in the corpus; the local
  Barrick workbooks are named `Barrick_Q{1–4}_{2024–2026}_{Mine_Stats|AISC}.xlsx` (FACT).
- **E678** `BarrickCorpus::load_from_workspace` substitutes an in-code workbook
  (`build_canonical_barrick_xlsx_bytes`) whenever a file read fails (FACT, code).
- **E679** `run_barrick_m0_assurance` builds the North Mara LMDI and reserve replacement from literals
  (`ReserveReplacementBridge::compute(3.91, 7.429, 12.277)`) (FACT, code).
- **E680** `.beads/issues.jsonl` at `68e7091` holds 320 issues, 87 closed, all with one shared close reason (FACT).
- **E681** Root `Cargo.toml` declares `license = "MIT"` beside the rider LICENSE; clippy lints do not deny
  `unwrap_used`, `expect_used` or `panic` (FACT).
- **E682** Plan file at `68e7091`: 8,902 lines, sha256 `e8429e48d43ca739b72d4e49d03c92981d2991ae2bc338146d3262d9e5451390`
  (FACT).
- **E683** CI (`.github/workflows/ci.yml`) runs `xtask check-all`, `cargo check` and `cargo test` on ubuntu-latest
  and macos-14; no fmt, clippy or cargo-deny step; it has never run, because the commit is unpushed (FACT).
- **E684** Registries at `68e7091`: calendars, crs, lifts, loc_budget, refusals, units, verbs, workspace_topology
  (FACT).
- **E685** The GATE-BULL-01 text audited in round 7 ("≥ 95% of site-quarter values reproduced to published
  rounding"), since replaced by the three-part gate (plan §21.6; FACT).
- **E690** Build host: 18.3 GB free on 2026-10-29, `sbh` status critical (FACT, execution).

### Round 7: B7 refutation and dueling-wizards checks of public files (2026-10-29)

Ids E691–E696 come from round 7's reserved block (E673–E699). Each was re-read from the bytes by the lead agent
unless marked otherwise. B7 pack ids refer to `planning/brenner/B7_assurance_chain.md`.

- **E691** `Barrick_Q4_2025_AISC.xlsx` `'Q4 2025'!J5:J21` (Veladero): cost of sales 67, total cash costs 39, AISC 84
  ($M), ounces sold 47 koz, but per-ounce rates 1,526 / 886 / 1,915, which imply 43.9–44.0 koz. Sheet `2025`
  column J: rates 1,286 / 785 / 1,450 imply 223.4–224.2 koz against 226 printed. `'Q3 2025'!J18` is 44 koz
  (FACT, execution). The cause is not public; "Q3's denominator reused" is a HYPOTHESIS (B7 EV2-P3-2).
- **E692** `Barrick_Q4_2024_MD-A.pdf` p.77, note 15: the 2024f row prints attributable net change GEO 6.7, the
  same value as 2023e, while the "2019 - 2024 Total" row prints 111 (4.2 + 8.5 + 13 + 6.7 + 79 = 111.4).
  `Barrick_Q4_2025_MD-A.pdf` p.71 prints 79 for 2024 (FACT). The first-filed vintage is wrong; see E147 for the
  deck question on 79.
- **E693** Row positions move between AISC workbooks: AISC, ounces sold and AISC per ounce sit in rows 17/18/21
  in `Barrick_Q4_2025_AISC.xlsx` `'Q4 2025'` and rows 18/19/23 in `Barrick_Q1_2025_AISC.xlsx` `'Q1 2025'`, where
  a "Non-recurring items" row is inserted at row 8 (FACT). B7 found the shift on 25 of 40 AISC sheets
  (EV-P3-2; INFERENCE, not re-counted).
- **E694** `Barrick_Q1_2025_AISC.xlsx` `'Q1 2025'!S18,S19,S23` (Africa & Middle East): 312 $M / 202 koz =
  1,544.6 $/oz against 1,602 printed (FACT). Whether the filed Q1 2025 MD&A explains the gap is disputed inside
  B7 (EV2-P2-3 vs EV2-P3-2: Loulo-Gounkoto sold no gold that quarter but carried about $10M of sustaining
  capital); open.
- **E695** Per-ounce identity AISC $M × 1,000 / koz sold = printed $/oz, on `Barrick_Q4_2025_AISC.xlsx` and
  `Barrick_Q1_2025_AISC.xlsx`, seven visible sheets: 104 eligible identities; 14 within ±$1 of the printed rate,
  87 inside the enclosure of a subtotal rounded once, 17 outside it (B7 EV2-P2-3; FACT, execution by a B7 pane,
  not re-run). Treating the subtotal as a sum of separately rounded component lines explains most of the rest
  (EV2-P3-2: 68 of 75 misses on its own sample; INFERENCE). No filing states which construction the issuer uses.
- **E696** A swapped-value mutation (two sites' values exchanged in memory, citations kept, both rows labelled
  "issuer discrepancy") leaves 0 unclassified and 0 uncited rows while extraction fidelity against an independent
  read falls from 2/2 to 0/2 (B7 EV2-P1-2, EV2-P2-3; FACT, execution in scratch). Classification completeness
  cannot stand in for extraction fidelity.
- **E697** The "General & administrative costs" row is zero in every column of all 40 visible AISC sheets in the
  eight `Barrick_Q*_AISC.xlsx` workbooks (FACT, execution). Site and region per-ounce AISC therefore carry no G&A,
  and corporate G&A sits wholly in the Total layer (L_corp; §21.6).
- **E698** 2025 gold reserve roll-forward in two filings of February 2026: `Fourmile_Feb2026.pdf` p.14 prints
  acquisitions and divestments (2.2), depletion (3.6), net change 1.7; `Barrick_Q4_2025_MD-A.pdf` p.71 prints
  depletion (3.7), net change 1.8. Both close 89 → 85 Moz to rounding (FACT). The pair fits one unrounded split near
  3.65 / 1.75 rounded by two conventions (INFERENCE); a known answer for rounding-convention discovery.
- **E699** LMDI on the public tables (B7 EV-P0-4, EV2-P3-3, EV2-P3-4, EV-P2-5; executions by B7 panes, not
  re-run; INFERENCE): 26 of 127 gold site-quarter year-on-year pairs have an `n/a` or non-positive factor
  (Veladero and Zaldívar publish no recovery); 72 of 606 factor effects change sign within rounding; by-product
  credits are zero or positive in 124 of 519 AISC columns; a +10% error in North Mara's 2026 grade
  (`Minestats3!H18`, 1.80 → 1.98 g/t) moves $177.39/oz from grade into B with closure unchanged.

**B7 decisive pilot (lead-agent checks of the B7 quickie pack, 2026-10-29).** Ids E815–E818 are new; E700–E814
belong to the round-7 run above.

- **E815** Footing census over all visible sheets of the eight `Barrick_Q*_AISC.xlsx` workbooks: 1,207 of 1,212
  printed TCC and AISC totals equal the sum of the displayed component lines above them (FACT, execution, label-
  anchored rows). The five exceptions are three cells, two of them in two vintages: Kibali Q2 2024 TCC 70 against
  72 (by-product credit printed +1 where −1 foots; `Barrick_Q3_2024_AISC.xlsx` `'Q2 2024'!O7`, and again in the
  Q2 2025 workbook); Porgera Q2 2024 AISC 13 against 12 (`'Q2 2024'!L18`, both vintages); North America Q4 2023
  TCC 541 against 540 (`Barrick_Q4_2024_AISC.xlsx` `'Q4 2023'`, column J). A total rounded once from unrounded
  inputs would foot exactly only about 56% of the time (B7 EVQ-P0-1 synthetic null; INFERENCE), so the tables
  follow the component-sum construction (INFERENCE).
- **E816** Africa & Middle East Q1 2025 (E694) closes from public cells: `Barrick_Q1_2025_MD-A.pdf` p.18 prints
  Loulo-Gounkoto cost of sales $5M and depreciation $5M; `Barrick_Q1_2025_Mine_Stats.xlsx` `Minestats3!B32:B34`
  print sustaining capital 10, projects 3, total 14, and `Barrick_Q2_2025_Mine_Stats.xlsx` `Minestats3!B32`, `B74`
  print 3 and 13 (FACT). The region's per-ounce numerators exceed its members by +10.8 $M AISC in Q1, +2.9 in Q2
  and +14.0 in H1, each within the member-weighted rounding bound of Loulo-Gounkoto's sustaining capital (B7
  EVQ-P0-1; INFERENCE, not re-run). No page states that the per-ounce rows include a site whose $M rows and
  ounces are shown as nil, so the item is explained by reconstruction, with the rule unstated.
- **E817** Cost-of-sales per ounce has a one-cell numerator, so it fails or passes on any rounding construction:
  `Barrick_Q4_2025_AISC.xlsx` `'Q4 2025'` Kibali (column M) 123 $M at 1,557 $/oz implies 79.0 koz against 78
  printed, and Hemlo (column H) 44 $M at 1,738 $/oz implies 25.3 koz against 27 (FACT; both outside their
  half-unit intervals). B7 classes 35 of 46 out-of-interval per-ounce quantities as explained and 11 as having no
  public closure (Veladero ×6, Hemlo ×2, Latin America & Asia Pacific 2023 ×3; EVQ-P0-1; INFERENCE, not re-run).
- **E818** Loulo-Gounkoto: `Barrick_Q2_2025_MD-A.pdf` p.56 note j and `Barrick_Q3_2025_MD-A.pdf` p.55 both date
  the loss of control June 16, 2025, against September 16 in the Q3 2025 workbook footnotes (W1-DR-03); and
  `Barrick_Q1_2026_MD-A.pdf` p.42 states that "no operating data or per ounce data was provided for Q1 2025 to Q3
  2025" (FACT). The filed date resolves W1-DR-03, and the later filing supports NOT_PUBLISHED for those quarters
  while the Q1 2025 workbook's production cells stay a register item.
- **E819** `Barrick_Q2_2026_AISC.xlsx` `'Q2 2026'` North Mara (column M): cost of sales 117, TCC 78, AISC 93,
  ounces sold 37 koz attributable, and per-ounce rates COS 2,736, TCC 2,164, AISC 2,577 (FACT). The TCC and AISC
  rates imply 36.0 and 36.1 koz against 37 printed (FACT, arithmetic) but stay inside their component-sum intervals,
  so only the one-cell cost-of-sales test decides: with the 84% attributable share applied to cost of sales, it
  implies 35.8–36.1 koz, outside 37 ± 0.5 (INFERENCE, the share is assumed; B7 by_cc D2 and EV2-P1-4 agree). B7's
  pilot had classed this column explained and withdrew that, so its count becomes 34 of 46 explained and 12 without
  public closure (not re-run). The signature matches Veladero (E691): all three rates point to one ounce figure
  about 1 koz below the printed one.

**M0 machine run (lead agent, 2026-10-29).** Ids E820–E823 are new. An independent Python reader and census were
written first and their outputs pinned; the Rust implementation (`fmine-io`, `fmine-public`) was then written
against them and run on the 18 registered workbooks (BD-321, BD-322).

- **E820** Extraction fidelity (FACT, execution). The Rust reader and the independent reader agree exactly on every
  registered workbook: visible and hidden sheet counts, numeric, placeholder, formula-error and text cell counts,
  and the SHA-256 digest of every numeric cell (`"{sheet}\t{cell}\t{value}\n"`, visible sheets in workbook order,
  cells by row then column). Totals: 101 visible sheets, 6 hidden, 30,388 numeric cells, 3,952 placeholders, 1,092
  formula errors (all in `Barrick_Q2_2026_Mine_Stats.xlsx`), 6,537 text cells. Test:
  `barrick_real_files_match_the_independent_reader` (ignored by default; the files are not in git).
- **E821** Six of the 40 sheets with a cost-of-sales row are hidden (FACT): `Barrick_Q4_2024_AISC.xlsx` `'Q4 2023'`,
  `Barrick_Q4_2025_AISC.xlsx` `'Q4 2024'`, and `'YTD Q3 2025'` and `'YTD Q3 2024'` in both 2026 AISC workbooks. The
  ledger reads the 34 visible tables only. This corrects E815, whose "all visible sheets" counted hidden ones: its
  North America Q4 2023 TCC exception (541 against 540) sits on a hidden sheet and is outside the M0 ledger.
- **E822** Identity ledger under the declared component-sum construction (FACT, execution; Rust equals the
  independent census in every count). 34 tables, 519 subject columns, 2,595 instances.
  - **Footing:** 1,004 consistent (i), 4 issuer discrepancies (iii), 6 refused (v), 24 not published.
  - **Per ounce:** 1,116 (i), 3 explained (ii), 17 undecidable (iv), 385 (v), 36 not published.
  - **Alternative construction** (subtotal rounded once; reported, not scored): it accepts 1,008 footing instances
    and 994 of the 1,116 consistent rates.
  - **The four (iii) instances are two cells, each in two vintages** (`Barrick_Q3_2024_AISC.xlsx` and
    `Barrick_Q2_2025_AISC.xlsx`, sheet `'Q2 2024'`):
    - Kibali TCC prints 70 (O11) against a component sum of 72. The run's sign-flip witness is O7, by-product
      credits printed +1: −1 closes the footing exactly. That the sign is the error is INFERENCE.
    - Porgera AISC prints 13 (L18) against 12, with no single-line witness.
  - **The three (ii) instances are E816's.** Each is re-verified on the run by the label checks on `Minestats3`:
    row label, Loulo-Gounkoto header, period and year.
  - **The 17 (iv) instances are all cost of sales per ounce:** Veladero ×12, Hemlo ×3, Kibali ×2.
  - **The (v) instances:**
    - 379 cost-of-sales rates in columns with a non-zero non-controlling-interest line ("attributable share
      needed");
    - 12 Loulo-Gounkoto instances (E823).
  - **Not published:** 12 all-zero columns.
  - State root `9283f89649b8e51b63e271532d8227b801ee0e6dce522d7a1b5e60c9ad389bb2`, anchor
    `anc_3ebc2f9029781b51cc242d95fc0df692` (2026-10-29). The earlier root `0aa62d52…` (543df53) printed the
    upper bound of undecidable rate ranges rounded down; the range text now rounds outward. Counts are unchanged.
- **E823** Loulo-Gounkoto, column K of `Barrick_Q1_2026_AISC.xlsx` `'Q1 2026'` and of `Barrick_Q2_2026_AISC.xlsx`
  `'Q2 2026'` and `'Q1 2026'`, stores unrounded values (FACT). In Q1 2026:
  - "Other" is −37.899643 (K8);
  - TCC is 132.100357 (K10);
  - AISC is 133.100357 (K17).

  At stored precision both footings close exactly: 241 − 38 − 37.899643 − 33 = 132.100357 (FACT, arithmetic). The
  ledger refuses these 12 instances because the declared construction needs the displayed values, and those
  depend on the cell number format, which the reader does not yet read. (Since E838 the ledger reads them,
  and all 12 are (i).)

**frankensim materials corpus, re-counted (lead agent, 2026-10-29).** Id E824 is new and corrects E009.

- **E824** The frankensim matdb seed corpus at commit `20463525d`, the commit §13.9 was verified against (FACT,
  execution: `git ls-tree` and `git show` of `data/matdb/seed-v1/*/properties.tsv` at that commit).
  - **Size.** 302 bundles holding 2,631 value claims (scalar, curve and surface rows).
  - **Uncertainty.** Of the uncertainty rows, 2,466 are `unstated` (94%), 163 absolute and 2 bounded. Unstated
    uncertainty becomes an explicit no-claim, never a verified value (`crates/fs-matdb/src/query.rs:1473-1480`).
  - **Schema.** Pack schemas run v1–v8 (`crates/fs-matdb/src/pack.rs:20-34`). v8, two-coordinate surfaces, landed
    on 2026-10-21 (`b323fed42`), so E009's "frozen at v7" is out of date.
  - **Coverage.** There are still no rock, ore, mineral, soil, slurry or tailings bundles.
  - **Working tree.** On the same day, frankensim's working tree held 264 bundles: a live session had 38 bundle
    deletions uncommitted, among them `gold-pure-nbs-c447`. Corpus counts are therefore quoted at a commit, never
    from a working tree.

**Mine Stats reader against W1's reader (lead agent, 2026-10-29).** Id E825 is new.

- **E825** `fmine_public::mine_stats` (bd-gwf1.1), the label-anchored Rust reader, reads the ten registered Mine Stats
  workbooks (2024Q1–2026Q2) exactly as W1's openpyxl reader did before the Rust code existed (FACT, execution:
  ignored test `barrick_mine_stats_match_the_w1_reader`; reference `scripts/oracle/mine_stats_extract3.py`, output
  `long_all3.json` sha256 `8992ae50…81dd`, lines from `scripts/oracle/mine_stats_lines.py`).
  - **Equality.** Same canonical-line digest on every file: sheet, cell, view, period, printed and clean site, label,
    section, kind, and the raw token (numbers as IEEE-754 bits). Q2 2026 and Q4 2024 were also compared byte for
    byte. There were no refusals and no hidden sheets.
  - **Counts.** 22,732 cells in 102 blocks: 18,775 numbers (7 of them numeric zeros), 1,173 `—` or `'— '`,
    2,778 `n/a`, 6 blank.

    | File | Cells | Numbers | Zeros | Dash | n/a | Blank |
    |---|---|---|---|---|---|---|
    | Q1 2024 | 1,380 | 1,082 | 0 | 108 | 190 | 0 |
    | Q2 2024 | 2,760 | 2,204 | 0 | 183 | 373 | 0 |
    | Q3 2024 | 2,760 | 2,210 | 0 | 177 | 373 | 0 |
    | Q4 2024 | 2,760 | 2,213 | 0 | 173 | 372 | 2 |
    | Q1 2025 | 1,292 | 1,095 | 0 | 52 | 145 | 0 |
    | Q2 2025 | 2,584 | 2,213 | 0 | 82 | 288 | 1 |
    | Q3 2025 | 2,584 | 2,220 | 0 | 82 | 281 | 1 |
    | Q4 2025 | 2,616 | 2,266 | 0 | 44 | 306 | 0 |
    | Q1 2026 | 1,308 | 1,066 | 3 | 90 | 152 | 0 |
    | Q2 2026 | 2,688 | 2,206 | 4 | 182 | 298 | 2 |
  - **Plan §21.6 / C1.** Q1 and Q2 2026 hold 3,996 cells. The seven numeric-zero placeholders (C1 DR-07) are numbers
    with stored text `0` at `Minestats1!N27`, `N28` and `Minestats3!F19` (both files) and `Minestats3!F64` (Q2 2026).
  - **W1 §4 M0 census.** It reproduces: 820 cells = 744 numeric, 33 `'— '`, 11 `'—'`, 28 `n/a`, 4 numeric zero.
    W1 gave the counts but not the selection. The selection that reproduces them was found in Python on W1's own
    read first: QTD cost of sales, total cash costs or C1, and AISC; three-month processed grade and site recovery;
    current year; aggregates excluded, the Nevada Gold Mines total among them.
  - **Change found on the way.** The xlsx reader used to trim placeholders, so `'— '` read as `'—'` and W1's census
    could not be reproduced. It now keeps the token as stored. The real-lane state root did not move.
  - **Not covered.** The metric-label registry (labels, units, region maps v0–v2, W1-DR-01 and W1-DR-02 as data) and
    the refusal of unregistered labels are not built. The read is not yet in the state root or the identity ledger.
- **E826** The stated share rule (BD-331.S3, bd-prmn.3) over the 379 cost-of-sales-per-ounce rates that E822 refused
  as "attributable share needed" (FACT, execution). Independent census: `python3 -I scripts/oracle/share_census.py .`,
  written 2026-10-30 by a separate agent that did not read `crates/` or `rate_census.py`; it ran before the Rust.
  - **Rule.** Each AISC sheet's footnote, found by text (A35 "h" in 2024Q3–2025Q1, A35 "g" in 2025Q2, A36 "h" in
    2025Q3, A32 "g" from 2025Q4), states the rate on an attributable basis using Barrick's ownership share. The rate
    is checked as 1000·s·N/Q on exact interval corners, at the registered share s: NGM and its four sites 61.5%
    (E457), Long Canyon 61.5% through 2023 (E827), Pueblo Viejo 60% (E672), Loulo-Gounkoto 80% (E670), North Mara
    and Bulyanhulu 84% (E135), Tongon 89.7% (E487). The same-release Mine Stats `QTD` label must print the same
    share; all 328 labels do.
  - **Result.** 328 site instances: 263 fit (i); 65 miss (iv). The 51 region instances stay (v): "regional
    numerator needs member weighting". None keeps "attributable share needed". The 65 misses are 39 distinct data
    points, because periods repeat across vintages: Carlin 15, NGM 14, North Mara 3, Pueblo Viejo 3, Cortez 2,
    Bulyanhulu 1, Turquoise Ridge 1.
  - **History.** The first run (commit 04684ff, root `be22f271…`) registered no Long Canyon share, so those 3
    instances were (v) "no registered share" and the result was 260 fit. Long Canyon was then registered on E827,
    by the same lead decision in both readers, and the census was re-run by its own author.
  - **Fit and miss by subject.** Carlin 9/25, NGM 11/23, Cortez 31/3, Turquoise Ridge 32/2, Phoenix 34/0, Long
    Canyon 3/0, Pueblo Viejo 29/5, North Mara 30/4, Bulyanhulu 31/3, Loulo-Gounkoto 23/0, Tongon 30/0. Long Canyon's
    operands are small, (6, 2, 1832) for example, so its fits allow shares as wide as [0.4227, 0.8330]: weak
    support. Every 61.5% miss interval ends
    below 0.615 (highest upper bound 0.6146, rounded up); every Pueblo Viejo miss interval ends below 0.600 (highest
    0.5998). INFERENCE: one-sided misses suggest a consistent basis difference, not rounding. North Mara Q2 2026,
    (n, q, r) = (117, 37, 2736), allows only s in [0.849751…, 0.880847…], which excludes 0.84.
  - **Rust equals the census** on all 379 instances: state, subject, footnote cell and label cell. On the 65 miss
    intervals, Rust rounds outward to four places and the census rounds to nearest, so each Rust bound lies within
    0.0001 of the census bound and contains it. Ignored test `barrick_share_rule_matches_census` pins the counts.
  - **Judgement call.** The 2026 footnotes say "Gold COS/oz is calculated as cost of sales…", not "Gold cost of
    sales per ounce…". Both readers accept this wording because the rate row there is labelled "COS/oz". It decides
    73 instances: 63 fit and 10 miss.
  - **State root** `0c6d01e3f3a8020e4cc6591559c04d10a171e4da0805c0b47f7784357cf03613` (2026-10-30), replacing
    `9283f896…` (E822). Totals: i 2383, ii 3, iii 4, iv 82, v 63, np 60.
- **E827** Long Canyon was in Nevada Gold Mines at Barrick's 61.5% until care and maintenance at the end of 2023
  (FACT). `QTD!A33` of `Barrick_Q1_2024_Mine_Stats.xlsx`, `Barrick_Q3_2024_Mine_Stats.xlsx` and
  `Barrick_Q4_2024_Mine_Stats.xlsx` reads: "These results represent our 61.5% interest in Carlin, Cortez, Turquoise
  Ridge, Phoenix and Long Canyon until it transitioned to care and maintenance at the end of 2023". The label at
  `QTD!A9`, "Long Canyon (61.5%)2", cites footnote 2 (A32, metrics ceased from Q1 2024; E489). Read 2026-10-30 by
  two readers. Only the 2023 comparative sheets of the Q3 2024 and Q4 2024 AISC files print Long Canyon rates.
- **E828** Hidden scope and state-type completion (BD-331.S2, bd-prmn.2; FACT, execution, 2026-10-30).
  - **Hidden scope.** The six hidden sheets of E821 hold 6 AISC tables and 435 instances. Footing: 169 (i), 1 (iii),
    4 not published. Per ounce: 235 (i), 17 (iv), 3 (v), 6 not published. Census:
    `python3 -I scripts/oracle/hidden_census.py .`. It is a wrapper with no ledger logic, written before the Rust
    ran on the corpus, by the agent that wrote the Rust. It runs census2.py and share_census.py unchanged, with their
    AISC sheet choice pointed at the hidden sheets. Rust equals it on all 435 instances (file, sheet, column,
    subject, family, state), compared outside the test. Ignored test `barrick_hidden_scope_matches_census` pins
    the counts.
  - **The (iii)** is North America Q4 2023 TCC, `Barrick_Q4_2024_AISC.xlsx` `'Q4 2023'` column J: 541 printed
    against a component sum of 540 (E815, E821). Visible 1,038 plus hidden 174 footing totals give E815's 1,212.
  - **Bead expectation not met.** The bead expected 204 scoreable hidden footings, 203 consistent (INFERENCE,
    E815 minus E822). The census finds 170 scoreable, 169 consistent, plus 4 not published. Only the census's
    numbers are pinned.
  - **Never counted.** Hidden instances appear in the report under `hidden_scope`, labelled "sheet not displayed
    to readers". They are bound into the state root in their own section (frame `M0AS` v3), and are outside the
    totals and `GATE-BULL-01`.
  - **Missing fact on every (iv).** Visible, 82: Veladero 12 "the ounce series behind the per-ounce rows" (E691);
    Kibali 2 and Hemlo 3 "the attributable ounces sold used for the rate" (E817); 65 stated-share misses "the
    attributable cost of sales or ounces the issuer used". Hidden, 17: 13 stated-share misses, Veladero 3, and
    one Long Canyon rate with the family default "the numerator or denominator the issuer used for this rate".
    No closing document is known for any of them.
  - **Basis on every (ii).** E816's three are `explained_reconstructed`; no Barrick (ii) is stated.
  - **State root** `fb8b38c2e3c6bf0c3f59e82ac88e00106b4048efb3c0463b06b8c0cf8a9c2601`, replacing `0c6d01e3…`
    (E826): frame v3, the hidden section, and the missing fact appended to each (iv) detail. No visible state
    changed; totals i 2383, ii 3, iii 4, iv 82, v 63, np 60.
- **E829** Expected-roots file (BD-339.S1, bd-s4oy.1; FACT, execution, 2026-10-30). `repro/barrick/expected.toml`
  holds one append-only row for each change that moved the real-lane root. Each row was observed by building
  that commit from `git archive` in its own target directory and running `fmine assure public --issuer barrick`
  on the 18 registered files.
  - **E822's row resolved.** Commit 748da79 is the last commit before defab9d; no crate changed after 543df53.
    It prints root `0aa62d52…`, anchor `anc_a2d1090f25ec08128f0134f8559dcdb8` and totals 2120/3/4/17/391/60, as
    E822 recorded. defab9d prints `9283f896…` with anchor `anc_3ebc2f9029781b51cc242d95fc0df692`. A first
    defab9d run printed `0aa62d52…` because it reused 748da79's target directory and did not rebuild. That run
    is discarded.
  - **Two values a reader can recompute without this code.** registry_epoch is sha256 over the sorted
    `"{file}\t{sha256}\n"` lines of the 18 registry rows: `1b81a8aa…`. census_digest_of_digests is sha256 over
    `"{file}\t{numeric_digest}\n"` in registry order, with the digests from `scripts/oracle/fidelity.py`:
    `003ba318…`. Both were computed in Python before the Rust computed them; the Rust equals both.
  - **Planted flip.** With the last digit of the last row's root changed from 1 to 0, three tests failed:
    `barrick_real_files_match_the_independent_reader`, which named the field and both values;
    `test_cli_assure_public_barrick_real_files`; and the default-CI `test_expected_roots_file_is_well_formed`,
    because the anchor derived from the flipped root no longer matched. With the digit restored, all three pass.
- **E830** Clean-clone reproduction (BD-339.S2, bd-s4oy.2; FACT, execution, 2026-10-30, owner machine).
  - **Fetch.** `git clone` of commit 9c33dbb into a scratch directory, with no corpus, then
    `repro/barrick/fetch.sh`. It downloaded 18 files from the issuer's CDN, one GET each, 2 s apart, none
    redirected. Every file matched its registered size and sha256. The issuer still serves the bytes
    registered on 2026-10-29. Summary line: `{"stage":"fetch_summary","files":18,"ok":18,"failed":[]}`.
  - **Tests.** In the clone, `cargo test -p fmine-public -p fmine-cli -- --ignored` passed 6 of 6, including
    the root and anchor of `repro/barrick/expected.toml`'s last row (E829). A reader with a clean checkout and
    the issuer's own files obtains the same state root.
  - **Planted flip** in the clone's copy of `Barrick_Q3_2025_AISC.xlsx` (byte 100; the owner corpus was not
    touched). fetch.sh exited 1 with "present file does not match the registry: register a new vintage (do not
    edit the digest)" and left the file as it was. `fmine doctor` stayed exit 0, status ok, with 17 of 18
    verified and that file `present: true, bytes_ok: true, digest_ok: false`.
  - **Owner corpus.** `fmine doctor` reports 18 of 18 verified. fetch.sh verifies the 18 present files and
    downloads nothing.
  - **No `sources.tsv`.** The bead planned one for the case where the TOML registry had not landed. It had
    landed, so the registry is the one copy. `test_fetch_list_equals_registry` checks that fetch.sh's awk
    reading equals the Rust loader's. Planted once, two ways, and both failed it: a parser keeping `_` in byte
    counts, and a listing without the URL prefix.
- **E831** The eight AISC workbook URLs serve the registered bytes (BD-339.S3, bd-s4oy.3; FACT, execution,
  2026-10-30). E830's clean-clone fetch requested each URL once, under the prefix
  `https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/`. The effective URL equalled the
  requested one, and the size and sha256 equalled the registered row:
  - `2024/q3/Barrick_Q3_2024_AISC.xlsx`, 40,977 bytes,
    `d063ea7c1cd667a6db9c9de1b3aa4cb0ff2dba4a8cb24f6ce889e56af2fd0ef7`;
  - `2024/q4/Barrick_Q4_2024_AISC.xlsx`, 42,141 bytes,
    `f842696915b7a44d00194e01a3bdf4a76d1e52d0e31c2610a91be70afb4b1b4d`;
  - `2025/01/AISC_Q1_2025.xlsx`, 32,587 bytes, `06951434c3a3e325553dbe25018544c7329bc1a8b6e01ab0d3fcdeba2bb4388e`;
  - `2025/q2/AISC_Q2_2025.xlsx`, 41,599 bytes, `1cbd6b739a276d64e4752ebbc67c369720ccb8eec16845a4858dccd04fd6d178`;
  - `2025/q3/AISC_Q3_2025.xlsx`, 41,020 bytes, `62901aaab21d64057422a950e29e0ad2ecebad525e0c2b8b9185e4843d9ecfd3`;
  - `2025/q4/AISC_Q4_2025.xlsx`, 40,336 bytes, `2ce7b8e46b36d745228487e683b221101c4db3019ba67acedea96967486d6755`;
  - `2026/q1/AISC_Q1_2026.xlsx`, 43,718 bytes, `dbe567e90730b4ef87330b1eaa539c7289a92781e452b949c24f7b705464ef28`;
  - `2026/q2/AISC_Q2_2026.xlsx`, 49,738 bytes, `66515a4ae4305de130b72fa1a3a78bf6aa51ac5a10350fc43732bb621c6d0e99`.

  Their `url_basis` changes from "W1 naming rule" (INFERENCE) to "fetched and verified 2026-10-30". The Q1 2025
  path `2025/01/` breaks the naming rule, yet it is the URL the registry already held, and it served the
  registered bytes. No URL needed correcting. The fetch ran on the owner machine, not in CI.
- **E832** The kit README's commands, followed on a fresh clone of 7658f55 (BD-339.S4, bd-s4oy.4; FACT,
  execution, 2026-10-30). The run was by the applying agent, not by the owner. The clone came from the local
  repository because GitHub did not yet hold the commit.
  - **Fetch.** `repro/barrick/fetch.sh`: `{"stage":"fetch_summary","files":18,"ok":18,"failed":[]}`, a second
    clean download of all 18 files that matched the registry.
  - **Tests.** `cargo test -p fmine-public -p fmine-cli -- --ignored`: 6 of 6 passed.
  - **Root.** `cargo run -q -p fmine-cli -- assure public --issuer barrick --through 2026Q2` printed certificate
    `fb8b38c2…` and anchor `anc_8874c61ae1fd136b9b64ed92deb763c9`, equal to `expected.toml`'s last row.
- **E833** Cell number formats on the 18 registered workbooks (NEW-cell.S1, bd-jg43.1; FACT, execution,
  2026-10-30).
  - **Oracle.** `scripts/oracle/formats.py` (zipfile and ElementTree, committed at 345e2ba before any Rust) found
    10 formats, 30,388 numeric cells (E820's total) and 6,256 non-integers. That equals the bead's table, which
    was written before either reader.
  - **Rust.** `Workbook::format_census` (7f68f82) equals the oracle on 18 of 18 files and on the summary, with
    lines compared whole (`test_format_census_matches_independent_reader`, run locally).
  - **Parity.** E820 parity holds: every census count and numeric digest is unchanged on the 18 files, and the
    synthetic census pinned at 345e2ba is unchanged.
  - **Planted negative.** Format codes left entity-encoded failed all 18 files; the change was reverted.
  - **Same origin.** The agent that wrote the Rust also wrote the oracle, though first. It counts once.
- **E834** Displayed values on the 18 registered workbooks (NEW-cell.S2, bd-jg43.2; FACT, execution,
  2026-10-30).
  - **Oracle.** `formats.py --displayed` was committed at 58d5c98, before the Rust. It shows 27,367 numbers and 2,873
    zero tokens, and refuses 148 cells (the General non-integers). These sum to E820's 30,388.
  - **Rust.** `Workbook::displayed_census` (5bfe46c) equals the oracle's digest and counts on 18 of 18 files.
  - **Loulo-Gounkoto.** In Q1 2026, K8 shows −38, K10 132 and K17 133. In Q2 2026's own sheet, K8 shows −8,
    K10 164 and K17 194. On displayed values the E823 footing closes in integers: 241 − 38 − 38 − 33 = 132.
  - **Planted negative.** Percentages left unscaled failed 10 of 18 files; the change was reverted.
  - **Hypotheses.** Section choice by stored sign, 15 significant digits first, and half away from zero are
    shared hypotheses of both readers. `scripts/oracle/as_shown_check.sh` (LibreOffice "as shown") decides
    them. It has not run: LibreOffice is on neither the owner machine nor an rch worker, and the `as-shown`
    CI job runs after a push. Until then, E834 equates two readers of one stated rule, not the rule with a
    renderer.
- **E835** Quarterly vintage registration, rehearsed on Q2 2026 (NEW-vintage.S2, bd-s9j3.2; FACT, execution,
  2026-10-30, owner machine, commit a211446).
  - **Oracle.** `fidelity.py` reproduces E820 on the 18 files: 101 visible and 6 hidden sheets; 30,388 numeric,
    3,952 placeholder, 1,092 error and 6,537 text cells. Run by the script's oracle step, `census2.py`
    reproduces E822: 2,595 instances, with i 2120, ii 3, iii 4, iv 17, v 391 and np 60.
  - **Dry run.** `scripts/register_vintage.sh --dry-run` was run on the two live Q2 2026 URLs. Its rows equal
    the registered rows field by field, except the Mine Stats `url_basis` ("fetched and verified 2026-10-30"
    against "W1 table").
  - **Run.** `--run 2026Q1` on that directory, with a scratch blind record of a local release binary
    (sha256 `c479c16e…`):
    - the seal was intact, and the oracle's time (06:11:41Z) preceded both fmine runs (06:12:04Z);
    - both Q2 2026 files' census equal the oracle's;
    - `root_all` is `fb8b38c2…`, and the `--through 2026Q1` root is `b6d5fa80…`;
    - Q2 2026 adds 320 instances (2,595 − 2,275), equal to the oracle's per-file count for
      `Barrick_Q2_2026_AISC.xlsx`.
  - **Not yet.** The real blind record (bd-s9j3.1) needs a push, which is the owner's decision. `--run` reads it
    from `repro/barrick/blind_record.json` (`binary_sha256`).
- **E836** Appendix K.4's cheapest common test (bd-prmn.8; FACT, execution, 2026-10-30, owner machine; oracle
  4acf3ce, Rust 3a73653).
  - **What ran.** The one-cell cost-of-sales-per-ounce check, 1000·s·N/Q against the printed rate on exact
    corners. It ran on every registered-subject column of the 34 visible AISC tables through 2026Q2. The basis
    is the registered, label-confirmed share where an NCI line is non-zero, and 100% otherwise.
    `scripts/oracle/one_cell_cos.py` was written and committed first. On all 519 columns,
    `fmine_public::aisc::one_cell_checks` equals it field by field (ignored test
    `barrick_one_cell_matches_independent_reader`). Both were written by the same agent, so this is one reader
    of one stated rule.
  - **Counts.** 374 pass, 82 fail and 63 refused (51 regions needing member weighting, 12 all-zero columns).
    The 82 failures are exactly the 82 cost-of-sales-per-ounce (iv).
  - **K.4 items.** 17 failing columns are K.4 items: Veladero 12 (all dated 2024 or 2025; it passes in 15 of 27
    columns, including every 2023 and 2026 column); Hemlo 3; North Mara 2 (Q2 2026 and YTD Q2 2026, failing at
    both 21/25 and 100%). The three 2023 Latin America & Asia Pacific region columns are refused for member
    weighting, and fail at 100%.
  - **Verdict: basis rule, not site-specific.** 65 failing columns are outside the K.4 items:
    - 63 are share-scaled NCI columns that fail at both their share and 100%: Carlin 25, Nevada Gold Mines 23,
      Pueblo Viejo 5, Cortez 3, Bulyanhulu 3, Turquoise Ridge 2, North Mara 2. With North Mara's two K.4
      columns, they are E826's 65 stated-share misses.
    - Kibali has 2 at 100%.
  - **A shared period.** The Q4 2025 and 2025 (FY) sheets fail for six subjects together: Carlin, Cortez,
    Nevada Gold Mines, Hemlo, Veladero and Kibali (17 of 42 columns on those sheets). Every Hemlo and Kibali
    failure sits there, so their (iv) is a period-wide cost or ounce basis, not a site fact. Their registered
    missing fact now says so (it was E817's "the attributable ounces sold used for the rate"), and Veladero's
    cites E836. States and totals are unchanged. The root moved from `fb8b38c2…` to `ca290d03…`
    (`repro/barrick/expected.toml`, row appended, observed from the binary of 3a73653).
  - **Next research hour.** The Q4 2025 release's basis change, read across the six subjects. Then the Nevada
    (61.5%) share rule, which fails for Carlin in 25 of 34 columns and for NGM in 23 of 34.
- **E837** The Q4 2025 one-cell failures have no single cause, and no issuer statement closes them (bd-10om;
  FACT, documents and arithmetic, 2026-10-30, owner machine; null result).
  - **What was read.**
    - `Barrick_Q4_2025_MD-A.pdf`, year-end 2025:
      - the per-segment reconciliation, three months to 12/31/25, p. 61, with footnotes g ("cost of sales …
        divided by ounces sold (both on an attributable basis using Barrick's ownership share)") and h ("may not
        calculate … due to rounding");
      - the consolidated reconciliation and its footnotes a–i;
      - "Other Mines – Gold", p. 37, footnote d: Hemlo was sold on 2025-11-26, with results up to closing;
      - Veladero's Q4 narrative.
    - `Barrick_Q4_2025_Mine_Stats.xlsx`: sales and cost of sales per ounce, `Minestats1!N36`/`N38` (Hemlo 27,
      1,738) and `Minestats2!B28`/`B30` (Veladero 47, 1,526).
    - Every one of these documents prints the AISC workbook's operands. `Barrick_Q1_2026_AISC.xlsx` reprints the
      Q4 2025 and 2025 sheets unchanged.
    - No note names an ounce or cost basis for the per-ounce rates other than footnote g. The one Q4 2025
      adjustment the notes do name is Loulo-Gounkoto's $283 million fair-value inventory removal, which concerns
      none of the six subjects.
  - **The failures split three ways.** The arithmetic is exact, with each printed figure x read as x ± ½.
    - **Hemlo and Veladero: the rates use fewer ounces than the "ounces sold" line.**
      - Veladero Q4 2025. Cost of sales 67, total cash costs 39 and AISC 84 against 1,526, 886 and 1,915 $/oz
        imply ounces in [43.564, 44.248], [43.429, 44.608] and [43.592, 44.137]. The common range
        [43.592, 44.137] misses the printed 47.
      - Hemlo Q4 2025. 44, 43 and 51 against 1,738, 1,707 and 1,976 imply [25.022, 25.612], [24.890, 25.491]
        and [25.550, 26.069]. That is just short of a common count, and far from the printed 27.
      - The rates themselves are not in doubt. The narrative's "COS/oz and TCC/oz in Q4 2025 were both 13% higher"
        than Q3 matches the printed rates (1,352 to 1,526, 787 to 886); the operands give 67/47 ≈ 1,426.
      - A Q4-only exclusion fits both the quarter and the year, under the ledger's posing (E836):
        - Veladero: Q4 gap [2.25, 3.94] koz, FY gap [1.07, 3.03], overlap [2.25, 3.03];
        - Hemlo: Q4 [0.89, 2.48], FY [1.06, 2.67], overlap [1.06, 2.48].
      - Ounces produced (Hemlo 26, Veladero 48; FY 123 and 230) close only Hemlo's Q4 cost of sales, so
        production is not the rule.
    - **Carlin, Cortez and Nevada Gold Mines: the Nevada share rule, not a Q4 item.** At 1000·s·N/Q, the six
      columns need s in:
      - Q4 2025: Carlin [0.61020, 0.61439], Cortez [0.60661, 0.61319], NGM [0.60981, 0.61192];
      - FY 2025: Carlin [0.61182, 0.61340], Cortez [0.61222, 0.61444], NGM [0.61273, 0.61362].
      None contains the registered 0.615. These columns are part of E826's and E836's Nevada misses, not of the
      period.
    - **Kibali Q4 2025 (printed twice): the opposite direction, at 100%.** 123 and 78 against 1,557 need a
      factor in [0.97675, 0.99807]: the printed ounces are 0.15–1.84 koz below what the rate implies.
  - **Verdict.** No single rule closes the 17 columns, and none is stated. The registered missing facts
    stand, and no state, registry row or root changes. E836's "a shared period" is a coincidence of three
    effects; only Hemlo's and Veladero's is specific to Q4 2025.
  - **What would decide it.** A Hemlo and Veladero ounce quantity, of about 1–2.5 koz and 2.25–3 koz, excluded
    from the per-ounce denominator in Q4 2025 only. Look for it in the Q4 2025 financial statements' inventory
    or revenue notes (for example, ounces delivered under a sale agreement or provisionally priced), or ask
    investor relations. Hemlo's sale on 2025-11-26 is one candidate for Hemlo. Nothing in the documents read
    suggests one for Veladero.
- **E838** The identity ledger on displayed values (NEW-cell.S3, bd-jg43.3, BD-331.S5; FACT, execution,
  2026-10-30, owner machine).
  - **Change.** The declared construction sums the numbers as printed, so each numeric operand now enters as its
    displayed value (E834's interpreter), never as the stored double. A whole displayed number enters as itself,
    and a zero section's dash as 0. An operand with no whole displayed number refuses its instance, naming the
    cell and the format code: a General non-integer, decimals or a percentage shown, or a refused format.
  - **Real files.** Exactly E823's 12 Loulo-Gounkoto instances move, all from (v) to (i).
    - They are column K of `Barrick_Q1_2026_AISC.xlsx` `'Q1 2026'` and of `Barrick_Q2_2026_AISC.xlsx`
      `'Q2 2026'` and `'Q1 2026'`, in the TCC and AISC footings and rates.
    - No other instance record changes, operands included. The hidden scope, the sources and the Mine Stats
      sections are equal.
    - Totals are i 2,395, ii 3, iii 4, iv 82, v 51 and np 60. The only (v) left are the 51 regional rates.
    - The alternative construction accepts 1,014 footings and 1,263 rates (1,008 and 1,257 before).
  - **Census.** `census2.py --displayed` reads each cell through `formats.py --displayed`, which was committed
    before the Rust interpreter.
    - Footing: i 1,010, iii 4, np 24.
    - Per ounce: i 1,122, ii 3, iv 17, v 379, np 36. The 379 are the stated-share census's input (E826).
    - Alternative construction: 1,014 and 1,000.
    - `test_e823_twelve_instances_leave_v` runs the census and finds all 2,216 instances it decides equal to
      the Rust states.
  - **Same origin.** The `--displayed` mode was written from the bead's stated rule, but after the Rust change
    had run on the corpus, by the agent that wrote both. It counts once with the Rust. The text it reads is
    E834's, whose hypotheses still await the LibreOffice cross-check.
  - **Planted negative.** Reading a zero token as 1 instead of 0 failed the census comparison and the
    zero-token unit test. The change was reverted.
  - **Root.** The `M0AS` frame v5 also binds each file's displayed digest and counts. The run's root is
    `e95d0b238954c56b21c5977b55de0b988517a500600bbe76d4a878d7d47393a6`; its `repro/barrick/expected.toml` row
    names the code commit.
  - **Synthetic.** Column G, 100.4 stored under `#,##0`, is scored on 100: its five (v) become (i). The new
    column N, "Site G", re-seeds the refusals. A General non-integer at N6 refuses the TCC footing, and
    date-format ounces at N13 refuse the three rates; each names the cell and the format code. The lane now has
    55 instances: i 40, ii 2, iii 1, iv 2, v 5, np 5.
- **E839** Latin America & Asia Pacific 2023 cost of sales per ounce against its members (bd-4wvl.6, BD-340.S6;
  FACT, execution, 2026-10-30, owner machine).
  - **Cells.** Two files: `Barrick_Q3_2024_AISC.xlsx` (sha256 `d063ea7c…`), sheets `'Q3 2023'` and
    `'YTD Sept 30 2023'`; and `Barrick_Q4_2024_AISC.xlsx` (`f8426969…`), sheet `'YTD Dec 31 2023'`. Rows: 19
    (attributable ounces sold) and 20 (cost of sales per ounce, footnotes h and i). Columns: K (Pueblo Viejo), L
    (Veladero) and M (the region), headers in row 4.
    - The three rates are E817's "Latin America & Asia Pacific 2023 ×3". The ledger's 2023 LAAP instances refused
      as `regional_numerator_needs_weighting` are exactly M20 on these sheets.
  - **Two readers before commit.**
    - Reader 1: `formats.py`.
    - Reader 2: a second agent's own zipfile/XML reader, given only the locators.
    - All 18 displayed values, both sha256 and the labels agree. The ignored test reads them a third time through
      `fmine-io`: 18 of 18.
  - **Result.**
    - The members' ounces foot exactly on all three sheets.
    - Each region rate is refuted by the McCormick relaxation of `rate·Σwᵢ = Σ rateᵢ·wᵢ`. Each Farkas
      certificate is checked over the envelope rows.
    - The lower end of the printed region rate lies about 13 to 17 $/oz above the highest weighted mean the
      members' rounding intervals allow. Example: Q3 2023 at 1,467.5 against at most about 1,454.6 (INFERENCE,
      hand arithmetic).
  - **Not claimed.**
    - Refuted means the printed cells contradict "the region is these two members, weighted by attributable
      ounces sold". It does not say which cell is wrong, and gives no corrected value: a relaxation carries no
      blame.
    - The region may carry a cost or a site the table does not show, as E816 found for Africa & Middle East
      (hypothesis, not tested).
    - Mapping the result to a ledger state is BD-331.S4's job.
  - **Tests.** `test:fmine-public::laap::test_laap_2023_fixture`, plus the ignored
    `test_laap_2023_fixture_cells_match_registered_bytes`.
  - **Planted negative.** Q3 2023 M20 set to 1,454 gives `NotRefuted`, and the bytes test names the cell. The
    value was reverted.
- **E840** Regional cost of sales per ounce decided against registered members (BD-331.S4, bd-prmn.4, the
  region map of bd-gwf1.1; FACT, execution, 2026-10-30, owner machine).
  - **Data.** The region map is registry data: 13 `[[region_member]]` rows in `registries/sources/barrick.toml`,
    keyed by the AISC file's release quarter (W1 §13 rule 2), with "South America & Asia Pacific" registered
    from 2025Q4 (Q4 2025 Mine Stats `QTD!A33`). The parser refuses an unknown region or member, a region as a
    member, a bad quarter, `last` before `first`, and one member over overlapping releases.
  - **Rule.** A region's cost-of-sales rate on a sheet with the attributable-basis footnote and a non-zero NCI
    line is weighed against its printed members by attributable ounces sold. The rule is region_census.py's
    rules 2 to 7 (57a5aa5), with one difference: the McCormick relaxation of `rate·Σwᵢ = Σ rateᵢ·wᵢ` replaces
    its exact vertex check. A checked certificate gives (iv) `region_outside_members`. No refutation gives (i)
    with `relaxation_only`: no conflict is shown, and no value is proved.
  - **Independent reader.** `scripts/oracle/region_census.py` was committed before any of this Rust. A subagent
    wrote it from a rule statement, without reading the crate. The rule statement and the Rust share one origin
    (this agent), so agreement checks the implementation, not the choice of rule.
  - **Result.**
    - The ignored test `barrick_regions_match_region_census` runs the census CLI. All 51 visible and 3 hidden
      instances equal it on verdict, reason, cell and the used, absent and excluded members.
    - Visible: 41 (i) and 10 (iv). Hidden: 2 (i) and 1 (iv). On this corpus the relaxation refutes exactly the
      set the exact check refutes.
    - The visible cost-of-sales-per-ounce counts move from 374 (i), 82 (iv), 51 (v) to 415 (i), 92 (iv), 0
      (v). No visible instance of any family is (v) any more.
    - E839's three LAAP 2023 rates are among the ten.
  - **Pattern (INFERENCE, from the census's `--values` run on the owner machine; values not printed).**
    - Nine of the eleven refuted regions have a member that is not weighed. In five, Loulo-Gounkoto (four Africa
      & Middle East cells, 2025) or Porgera (LAAP, Q1 2024) prints zero-section tokens. In four, Porgera is
      absent (LAAP 2023, one of them hidden). All nine print above every weighted mean the members allow.
    - Every region with a member not weighed is refuted, 9 of 9. Of the 45 with every member weighed, 2 are
      refuted: LAAP Q2 2024, the same period in the Q3 2024 and Q2 2025 files, both below.
  - **Not claimed.**
    - A refutation blames no cell and gives no corrected value.
    - Hypothesis, not tested: the region's cost of sales carries costs of a member that sold nothing or is not
      printed. The two Q2 2024 LAAP refutations are unexplained.
    - The 41 (i) are also consistent under the rounded-once alternative. That is the kernel's result; no
      independent reader computes it.
  - **Tests.** Synthetic, default suite:
    - `test_region_weighed_against_members`: not refuted at 2099 to 2101, refuted at 2098 and 2102, where the
      exact bound is [2099⅙, 2100⅚].
    - `test_region_excludes_and_names_absent` and `test_region_refusals`: each refusal names its cell.
    - Updated real-file tests: share census, hidden scope, one-cell, every (iv), and the totals.
  - **Planted negatives, each reverted.**
    - Weighing a member whose ounces print zero failed two synthetic tests. The real-file comparison passed: on
      this corpus every excluded member prints tokens, not zeros.
    - Not naming absent members failed a synthetic test and the real-file comparison.
  - **Root.** The state root moves to `f1f58188…`, observed from the release binary of 360cc39 (exit 0, empty
    stderr); `repro/barrick/expected.toml` has the row. The registry epoch hashes the file rows only, so it does
    not move (360cc39's commit message says it does; that was wrong).
  - **Verification.** Self-verified on this machine only; nothing has run in CI.
- **E841** Mine Stats ownership and quarter sums decided by the exact kernel (BD-331.S4, bd-prmn.4; FACT,
  execution, 2026-10-30, owner machine).
  - **Data.** W1-DR-01 is registry data: one `[[printed_share_correction]]` row in
    `registries/sources/barrick.toml` reads Porgera's printed "(47.5%)" as 49/200 and keeps the printed share
    beside. It is not a `[[share]]` row: it replaces only what the Mine Stats label prints. The parser refuses a
    region or unregistered subject, a share above one, a non-decimal `printed`, a repeated subject and printed
    share, and a missing `evidence`.
  - **Rule.** `fmine-public::mine_ledger`, on the `QTD`/`YTD` summary sheets of the 10 registered releases.
    - Ownership: attributable = s × 100% per site row and column group, s as printed or corrected. Regions and
      metal totals pose none. A row with no printed share is refused, never read as 100%.
    - Quarter sums: H1 = Q1 + Q2, 9M = H1 + Q3, FY = 9M + Q4 on the 100%, attributable and sold columns.
    - Exclusions by name first (E818's withheld Loulo-Gounkoto quarters; a region whose registered members
      differ between the operands' releases), then a missing row or release, blank, placeholders, unreadable.
    - Each displayed value stands for its closed box. Every decided instance is posed jointly; each infeasible
      component reports every minimum correction set and the range each of its cells can take.
  - **Independent reader.** `scripts/oracle/mine_stats_census.py` (e66f7dc) was written first by a subagent
    from a rule statement, without reading the crate: stdlib only, exact Gauss–Jordan and Fourier–Motzkin over
    fractions, where the Rust uses the exact simplex kernel. The rule statement and the Rust share one origin
    (this agent), so agreement checks the implementation, not the choice of rule.
  - **Result.**
    - The ignored test `barrick_mine_ledger_matches_census` runs the census. All 1,534 instance lines, the 27
      infeasible component lines, the summaries and every implied range are equal.
    - Ownership 592: 470 (i), 29 (iii), 73 (v: 65 unprinted shares, Lumwana and Hemlo; 8 withheld), 20 np.
      Quarter sums 942: 883 (i), 9 (iii), 26 (v: 12 withheld, 12 cross-map regions, 2 placeholders), 24 np.
    - 299 components, 27 infeasible: 19 fixed by one cell (7 with one candidate, 12 with two or three), 7 by
      two, 1 by three. Two are infeasible only jointly (NGM 2024: `2024Q1:QTD!B10`, `2025Q1:QTD!I9`).
    - The C1 known answers hold: DR-01, DR-02 and DR-04 (E113, E114, E115) are each a pair of (iii) on one
      component whose one minimum set is the shared 100% cell, and DR-01's B5 can take 281.
  - **Not claimed.**
    - A minimum correction set names the fewest cells whose printed values, disregarded, make the component
      feasible. It does not say those cells are wrong, and the ranges are not corrected values.
    - Three Porgera ownership rows stay (iii) with the correction; not examined.
    - The ledger's counts stay apart from the AISC totals; no AISC state moves.
  - **Tests.** Ten synthetic tests, default suite: the DR-01 shape; a component infeasible only jointly, with
    its three minimum sets and ranges derived by hand before the run ([201/4, 201/4] twice, [202, 203]); an
    unprinted share; the correction kept beside; withheld and region-map exclusions; placeholders, blanks and a
    repeated row; one stored text decided by its displayed format; row and file order; three mutations.
  - **Planted negatives, each reverted.**
    - Without the Porgera row the real-file comparison fails (ownership (iii) 32 against the census's 29; the
      census's own planted negative B gives the same 32).
    - With the cross-map exclusion disabled the real-file comparison and the synthetic region test fail.
  - **Root.** Frame v6 binds the ledger in its own section. The root moves to `a6ba9013…`, observed from the
    release binary of 35955e4 (exit 0, empty stderr), with AISC totals unchanged; `repro/barrick/expected.toml`
    has the row. The synthetic port root moves too; at v5 without the section the old root returns.
  - **Correction.** 35955e4's JSON named each component's anchors `"instances"`, ahead of the payload's own
    `instances` array, and the real-file citation test, which splits at the first such key, failed. The key is
    now `"anchors"`; the root does not move.
  - **Verification.** Self-verified on this machine only; nothing has run in CI.
- **E842** Mine Stats summary against site sheet (the plan's family 7) decided by the exact kernel (BD-331.S4,
  bd-prmn.4; FACT, execution, 2026-10-30, owner machine).
  - **Data.** W1-DR-02 is registry data: two `[[mine_stats_label_alias]]` rows in
    `registries/sources/barrick.toml` read the 2024 copper rows "Production (millions of pounds)" and "Sales
    (millions of pounds)" as the thousands-of-tonnes rows in releases 2024Q1 to 2024Q4; no value is converted.
    The parser refuses an unregistered label, a label read as itself, a bad or reversed quarter, two rows of one
    label over overlapping releases, and a missing `evidence`.
  - **Rule.** `fmine-public::mine_ledger`. Each summary value of attributable production and sales, cost of
    sales, TCC or C1 and AISC equals the same site's value on a `Minestats*` sheet of the metal (A1 title),
    same release, period and year.
    - Subjects with no column on such a sheet (regions, `Total Gold`) pose none.
    - Refused, in order: a site on two sheets of one metal; a withheld subject (E818); a missing row; a label
      printed twice in a block (the reader now lists the first row of such a label); a blank.
    - Two tokens (`—`, `— `, `n/a` only) are not published; `n/a` against a number is refused; any other
      token or an unreadable number is refused.
    - The nil token against a number reads as number = 0 and is decided alone, with a `nil_token` certificate.
    - Two numbers are one equal identity over their closed boxes, posed jointly with ownership and quarter
      sums. The exhaustive correction search now runs up to 32 cells, within the kernel's 10,000-run cap: site
      prints make components of 21 cells, one over the kernel's default.
  - **Independent reader.** The census's family 7 (a736c26) was written first by a subagent from a rule
    statement, without reading the crate. The rule statement and the Rust share one origin (this agent).
  - **Result.**
    - The ignored test `barrick_mine_ledger_matches_census` runs the census. All 4,664 instance lines (each with
      its certificate), the 27 infeasible component lines, the three family summaries and every implied range
      are equal.
    - Site sheet 3,130: 2,982 (i), 1 (iii), 42 (v: 40 withheld, 2 blank), 105 np. Ownership and quarter sums
      are unchanged. 2,091 components, 27 infeasible, 2 only jointly; their ids now name site-sheet cells
      (E113's component is `2026Q1:Minestats1!B31`).
    - E113, E114 and E115 still hold with the same one minimum set each. E116 is one (iii) at
      `2026Q2:YTD!E11` against the nil token at `2026Q2:Minestats1!N103`, decided alone.
  - **Not claimed.**
    - The rule poses the summary and the site sheet as two independent prints. A site print equal to its
      summary value pins that cell, so a correction set that dropped only the summary cell now also needs the
      site print. Whether the two prints are independent evidence is not examined.
    - A label printed twice and a site on two sheets do not occur in this corpus; synthetic tests only.
    - The ledger's counts stay apart from the AISC totals; no AISC state moves.
  - **Tests.** Seven synthetic tests, default suite:
    - pairing by label as matched;
    - the nil token as zero, two tokens, and `n/a`;
    - another nil spelling refused;
    - the refusal order;
    - the alias by release, and beside its registered row;
    - a label printed twice;
    - a site print making an ownership component infeasible only jointly, with its two minimum sets and
      ranges derived by hand before the run.
  - **Planted negatives, each reverted.**
    - With the alias rows moved to 2023 the real-file comparison fails at a 2024 copper row.
    - Without the repeated-label check its synthetic test fails.
    - Reading every nil spelling as the nil token first passed every test. The test of another spelling was
      added after that, and fails under the plant.
  - **Root.** Frame v7 binds the family and each instance's certificate. The root moves to `9ebec2e7…`,
    observed from the release binary of 8b990a0 (exit 0, empty stderr), with AISC totals unchanged;
    `repro/barrick/expected.toml` has the row. The synthetic port root moves too; at v6 the old root returns.
  - **Verification.** Self-verified on this machine only; nothing has run in CI.
- **E843** Mine Stats sites to region and region to total (the plan's families 3 and 4) decided in exact
  arithmetic (BD-331.S4, bd-prmn.4; FACT, execution, 2026-10-30, owner machine).
  - **Rule.** `fmine-public::mine_ledger`, on each summary sheet, gold flow field and column group:
    - A region row = Σ its registered members in the release's map (`[[region_member]]`). A member's row is
      found by its subject or by its registered Mine Stats label, so "Nevada Gold Mines LLC" for the subject
      "Nevada Gold Mines". A member printed under both names is refused at the row printed first.
    - `Total Gold` = Σ the regions of the release's map, not every region row printed. `Total Copper` = Σ the
      copper block's site rows, in row order.
    - Refused, in order: a withheld member for the period (E818); a region with no member in the map
      (`region_not_in_map`); a missing row; a member under both names; a blank. All placeholders are not
      published; any placeholder but the nil token is refused. The nil token is exactly 0, with a `nil_token`
      certificate.
    - Each sum is decided alone by |Σ parts − total| ≤ Σ half-steps over every operand: the kernel's answer
      for one sum with every box rounded once. Sums are never posed jointly, because a sum links every site of
      a block and would merge the other families' components past the exhaustive correction search.
  - **Independent reader.** The census's families 3–4 (c697b13) were written first by a subagent from a rule
    statement, without reading the crate. The rule statement and the Rust share one origin (this agent).
  - **Result.**
    - The ignored test `barrick_mine_ledger_matches_census` runs the census. All 5,174 instance lines are equal,
      with a sum's member cells compared as a set: the census lists a map's members in its rule's order, the
      ledger in registry row order, and they differ only for North America from 2025Q4.
    - Sites to region 306: 282 (i), 41 of them by the nil token; 24 (v), Loulo-Gounkoto withheld (E818).
      Region to total 204: 204 (i). These counts are pinned in the test. The other families, the 2,091
      components and the 27 infeasible are unchanged.
  - **Not claimed.**
    - No sum is (iii) in this corpus, so the real files show only the consistent and refused paths.
    - The Nevada Gold Mines LLC sub-sum (Carlin, Cortez, Turquoise Ridge, Phoenix, and Long Canyon in 2024) is
      not posed; it needs a registry table. Making the LLC a region would drop its ownership instances.
    - A member under both names, a region outside the map and a missing member do not occur here; synthetic
      tests only.
    - Whether a region row and its members are independent prints is not examined.
    - The ledger's counts stay apart from the AISC totals; no AISC state moves.
  - **Tests.** Seven synthetic tests, default suite:
    - the slack bound on both sides, for gold (148–152 against 150) and for copper (54–60 against 57, the
      bound included);
    - a region discrepancy that neither reaches the total nor forms a component;
    - the nil token, all nil, `n/a` and a blank;
    - the label, its absence, and both names in either order;
    - a region outside the map, a missing member, and a map region with no row;
    - a withheld member by period;
    - the closed form against the kernel on 400 pseudo-random sums of mixed steps.
  - **Planted negatives, each reverted.** Each fails at least one test: a strict bound (three tests); no row
    order for a member under both names; the nil token read as a placeholder; `Total Gold` over every
    registered region.
  - **Root.** The sum families add instances to frame v7 with no format change. The root moves to
    `493a8ab1…`, observed from the release binary of d263206 (exit 0, empty stderr), with AISC totals
    unchanged; `repro/barrick/expected.toml` has the row, and the ignored expected-root test passes on it.
  - **Verification.** Self-verified on this machine only; nothing has run in CI.
- **E844** Mine Stats sold-weighted regional rate (the plan's family 5) decided in exact arithmetic (BD-331.S4,
  bd-prmn.4; FACT, execution, 2026-10-30, owner machine).
  - **Rule.** `fmine-public::mine_ledger`, on each summary sheet, column group and gold rate field (cost of
    sales, TCC and AISC per ounce):
    - A region's rate R = its members' rates weighted by attributable ounces sold, R·Σwᵢ = Σ rᵢ·wᵢ, members
      found as in E843 and taken in row order.
    - Refused, in order: a withheld member (E818), a region not in the map, a missing row, a member under both
      names, a blank. All placeholders are not published.
    - A member whose sold cell is the nil token sold nothing and leaves the identity, with a `nil_token`
      certificate. Any other placeholder left in it refuses, so a rate is never read as 0; so do no member left
      (`weights_all_nil`) and a weight printed at or below 0 (`weight_not_positive`).
    - Decided alone: the extremes of the members' weighted means sit at vertices of the weight box (at most 16
      members), and a feasible answer carries a witness checked exactly. Never posed jointly.
    - A conflict is (iv) `cost_totals_unpublished`, not (iii): the issuer may weight by quantities it does not
      print. These are the Mine Stats ledger's first (iv).
  - **Independent reader.** The census's family 5 (ac07fee) was written first by a subagent from a rule
    statement, without reading the crate: a separable exact test, cross-checked against vertex enumeration, with
    an exact witness for every (i). The rule statement and the Rust share one origin (this agent). Unlike
    families 3 and 4, this agent read the census code before writing the Rust. The Rust uses its own derivation
    (vertices and a path witness), but a synthetic test reuses the census's separable test as its oracle, so
    the two readers are less independent than for earlier families.
  - **Result.**
    - The ignored test `barrick_mine_ledger_matches_census` runs the census. All 5,480 instance lines are equal,
      with a rate's member cells compared as a set; the family's counts are pinned. The other families, the
      2,091 components and the 27 infeasible are unchanged.
    - Sold-weighted rate 306: 252 (i), 30 (iv), 24 (v: Loulo-Gounkoto withheld, E818), none not published.
    - Nil sold cells (the census reader, kinds only): Porgera in Latin America & Asia Pacific on 9 sheet and
      column-group pairs, 27 instances, 24 (iv) and 3 (i); Tongon (9 instances) and Hemlo (9), all (i).
      Loulo-Gounkoto's nil cells all fall in withheld periods.
    - 28 of the 30 (iv) are Latin America & Asia Pacific: the 24 with Porgera's sold nil (2023 periods 18, Q1
      2024 6), and Q2 2024 cost of sales and AISC, printed in the 2024Q2 file (`QTD!E16`, `QTD!G16`) and again
      in the 2025Q2 file (`QTD!L15`, `QTD!N15`). The other two are Q4 2025: North America cost of sales
      (`2025Q4:QTD!E12`) and South America & Asia Pacific TCC (`2025Q4:QTD!F15`).
    - The census's E817 check holds: 21 Latin America & Asia Pacific instances with a 2023 period, 18 (iv) and
      3 (i), the three (i) all TCC. Every 2023 cost-of-sales rate of the region is (iv), as E839 found on the
      AISC files; its Q2 2024 cost of sales is (iv), as E840 found with every member weighed.
  - **Not claimed.**
    - A (iv) names what is missing, the region's and members' costs in dollars; it blames no cell.
    - Hypothesis, not tested: the region's costs include a member that sold nothing (Porgera in 2023 and Q1
      2024). The four Q2 2024 and two Q4 2025 conflicts are unexplained.
    - The weights are attributable ounces sold, the rule's choice; other weightings are not tried.
    - A zero or negative weight and all members nil do not occur here; synthetic tests only. Overflow and more
      than 16 members (refused as a kernel refusal) have no test.
    - The AISC tables' regional check (E840) still uses the McCormick relaxation, which can only refute. Moving
      it to this exact decision is possible and not done.
    - The ledger's counts stay apart from the AISC totals; no AISC state moves.
  - **Tests.** Four synthetic tests, default suite:
    - a region rate between its weighted-mean bounds and (iv) on either side, with cells in row order when the
      registry lists the members in reverse, and AISC (iv) never posed jointly;
    - a nil-sold member dropped, all nil, a rate placeholder refused, a zero and a negative weight (the
      negative case added after e5f2035; refusing only zero fails it);
    - refusals by name, missing row and both names;
    - the exact decision against a separable test on 600 pseudo-random cases (both outcomes at least 50 times),
      and the kernel's McCormick relaxation, which refutes at least 50 of them and never a feasible one.
  - **Planted negatives, each reverted.** Each fails at least one test: one vertex only; a conflict as (iii);
    no row order; a broken witness (R = e); a nil-sold member kept.
  - **Root.** The frame binds the need code after the `iv` state code, where other states put a zero byte;
    frame v7 is kept, since the state code says which branch follows. The root moves to `2a38e094…`, observed
    from the release binary of e5f2035 (exit 0, empty stderr), with AISC totals unchanged;
    `repro/barrick/expected.toml` has the row, and the ignored expected-root test passes on it (and fails with
    one digit of the root changed).
  - **Verification.** Self-verified on this machine only; nothing has run in CI.
- **E845** AISC regional cost of sales per ounce proved by the exact weighted mean, not only not refuted
  (BD-331.S4, bd-prmn.4, follows E840 and E844; FACT, execution, 2026-10-30, owner machine).
  - **Rule.** `aisc::regional_state` as in E840, then, where the McCormick relaxation does not refute, the
    exact decision of E844 (`mine_ledger::weighted_mean_holds`). Each printed whole number stands for its
    closed box ±½, and the members' ounces are free of the region's box, as under the component sum. Weights
    and rates in their boxes that reach the region's rate, with the witness checked exactly, give (i)
    `ConsistentBasis::MembersExact`. None gives (iv) `region_outside_members`, with the certificate
    `EXACT_REGION_REFUTATION` in place of a McCormick digest. No answer (overflow, more than 16 members) leaves
    (i) `relaxation_only`. Every refutation the relaxation finds still carries its checked certificate.
  - **Result.**
    - The 41 visible and 2 hidden regional (i) are proved exactly; none is `relaxation_only` (the payload's
      count goes from 41 to 0). No state code moves: totals and the 10 visible and 1 hidden (iv) are unchanged.
    - The ignored test `barrick_regions_match_region_census` still equals `scripts/oracle/region_census.py`
      (57a5aa5) on every instance. That census's check was always the exact vertex check, so the ledger and its
      independent reader now decide the same question; the test pins 41 and 2 exact and 0 relaxation-only.
  - **Exploration, not a test.** A one-off search over 4,160 configurations (two or three members, rates 100
    to 3,000, ounces 1 to 40) compared the two at the first refuted rate on each side of the exact bound. The
    relaxation refuted every one the exact decision refutes. The (iv) safety net therefore has no synthetic
    case and no planted negative; it does not occur in the corpus either.
  - **Not claimed.**
    - The rounded-once alternative (`alternate_construction_consistent`) is still the kernel's relaxation:
      reported, never scored, and not proved.
    - (iv) still blames no cell and gives no corrected value.
  - **Tests.** Synthetic, default suite: three region tests now require the exact basis (Region North at 2100,
    a member left out or absent, and the operand sweep); 2099 and 2101 are checked as (i) by code only. The new
    `test_region_exact_bounds_are_closed` sets Site
    H at 1000 and Site I at 2000 on one ounce each, where the bound [1249½, 1750½] is reached only at box
    corners: 1249 and 1751 are (i) exactly, and 1248 and 1752 are refuted by a McCormick certificate.
  - **Planted negative, reverted.** Open bounds in the exact decision fail the new test and E844's oracle test.
  - **Root.** The basis has its own tag in the frame (v7 kept: a new tag after the existing ones). The root
    moves to `f15f034e…`, observed from the release binary of 1172606 (exit 0, empty stderr), with AISC totals
    unchanged; `repro/barrick/expected.toml` has the row, and the ignored expected-root and port-root tests pass
    on it.
  - **Verification.** Self-verified on this machine only; nothing has run in CI.
- **E846** Mine Stats quarter sums on the `Minestats*` site sheets (the plan's family 2 there) decided in exact
  arithmetic (BD-331.S4, bd-prmn.4, follows E841; FACT, execution, 2026-10-30, owner machine).
  - **Rule.** `fmine-public::mine_ledger`, family `site_quarter_sum`:
    - H1 = Q1 + Q2, 9M = H1 + Q3 and FY = 9M + Q4 on each additive row (`SITE_QUARTER_ROWS`, 32: tonnes mined
      and processed with their sub-rows, ounces or pounds, revenue, capital expenditures). Rates, grades,
      recovery, strip ratio and unit costs are not additive and pose none.
    - Anchored on each cumulative block's cell of a Q2, Q3 or Q4 release. The operands are the previous release's
      block of the same site, row and column group (its Q1 block for H1, else its cumulative block) and the
      anchor release's quarter block. A site is found by name on whichever sheet of its metal it prints in each
      release.
    - Refused, in order: a withheld status covering any of the three periods (E818), a missing previous
      release, a site on two sheets of its metal in an operand's release, a missing row, a row printed twice in
      a block, a blank. All placeholders are not published; `n/a` beside a number refuses.
    - The nil token is exactly 0, with a `nil_token` certificate. Decided alone by the exact sum bound, as in
      E843; never posed jointly.
  - **Independent reader.** The census's `site_quarter_sum` (9854b6c, judgement calls J39–J47 in its notes) was
    written first by a subagent from a rule statement, without reading the crate. The rule statement and the
    Rust share one origin (this agent). This agent did not read the new census code before writing the Rust,
    only the subagent's report and output. The subagent first wrote the withheld exclusion in a form that differed
    from the existing convention; this agent's rule wording caused it. It was changed to the existing form
    (`excluded_e818`, no certificate) before commit. Rerun by this agent: exit 0, empty stderr; the diff to the
    previous output adds lines only.
  - **Result.**
    - The ignored test `barrick_mine_ledger_matches_census` runs the census. All 9,000 instance lines are equal,
      and the family's counts are pinned. The other families, the 2,091 components and the 27 infeasible are
      unchanged.
    - Site-sheet quarter sums 3,520: 2,742 (i), 8 (iii), 87 (v), 683 np. 61 are decided by the nil token: 59
      (i), 2 (iii).
    - The 8 (iii) (locators, subjects and periods only):

      | Anchor | Subject | Field | Period |
      |---|---|---|---|
      | `2024Q3:Minestats2!B61` | Pueblo Viejo | tonnes processed | 2024 9M |
      | `2024Q3:Minestats2!B62` | Pueblo Viejo | tonnes processed, autoclave | 2024 9M |
      | `2024Q4:Minestats1!O109` | Hemlo | capital expenditures, total | 2023 FY (nil token) |
      | `2024Q4:Minestats3!G45` | Tongon | tonnes mined | 2023 FY |
      | `2025Q3:Minestats2!C61` | Pueblo Viejo | tonnes processed | 2024 9M |
      | `2025Q3:Minestats2!C62` | Pueblo Viejo | tonnes processed, autoclave | 2024 9M |
      | `2025Q4:Minestats4!B44` | Total Copper | tonnes processed | 2025 FY |
      | `2026Q2:Minestats1!G113` | Turquoise Ridge | capital expenditures, projects | 2025 H1 (nil token) |

    - The 87 (v):
      - 41 Loulo-Gounkoto, withheld (E818). These are the 2025 H1, 9M and FY rows of the 2025Q2 to 2025Q4
        releases and the 2025 H1 comparatives of the 2026Q2 release.
      - 43 missing rows. 35 are revenue H1 in the 2026Q2 release, refused because the 2026Q1 release prints no
        revenue row. No earlier cumulative block prints one either, so revenue is never decided. The 2024Q1 and
        2025Q1 quarter blocks were not checked. The other 8 are Pueblo Viejo FY 2025 and FY 2024 in 2025Q4 (Oxide
        Mill and Roasters sub-rows of tonnes processed and production). Pueblo Viejo prints on Minestats2
        through 2025Q3 and on Minestats1 from 2025Q4, and the 2025Q3 sheet has no such sub-rows. Its other 28
        FY instances in 2025Q4 pair a 2025Q3 Minestats2 cell with 2025Q4 Minestats1 cells (22 (i), 6 np), so
        the sheet move is matched on real data.
      - 3 placeholders: Phoenix roasters production 2023 H1 (2024Q2), Turquoise Ridge roasters tonnes processed
        2025 FY (2025Q4), Phoenix autoclave production 2026 H1 (2026Q2).
  - **Not claimed.**
    - A (iii) blames no cell and gives no correction set: the site sums are not posed jointly.
    - Untested hypothesis: Pueblo Viejo's 2024 9M tonnes processed fails in both files that print it (2024Q3
      current year, 2025Q3 prior year), which suggests a restated quarter.
    - Q1 releases pose none (no cumulative block). Rows outside `SITE_QUARTER_ROWS` are not posed, and neither
      are the non-additive rows: a weighted check of grades or unit costs across quarters is not built.
    - The site sums are not tied to the summary sheets' quarter sums. Family 7 links the shared values.
  - **Tests.** Three synthetic tests, default suite, expected states derived by hand before the run:
    - H1 and 9M across three releases on the additive rows only (`Underground` posed under tonnes mined, not
      under a unit cost; no strip ratio). Cells are [previous, quarter, total]. A (iii) is past the slack, and
      35 against 36 is inside it. A row is missing from the Q3 release.
    - The nil token as exactly 0, both held and past the slack. All nil (np). `n/a` and a blank at their cells.
      A site withheld for January–March is refused for H1 by its Q1 operand, and its prior year is still
      decided. A site that moved sheets is matched.
    - A missing previous release, a site on two sheets of its metal, a row the previous release does not print.

    The first run failed because the test fixture gave the status's bounds as quarters; they are months. The
    test was fixed, not the code.
  - **Planted negatives, each reverted.** Each fails a synthetic test and the census test: the 9M previous
    operand taken from the Q2 quarter block; nil read as a placeholder; the withheld status checked against
    the cumulative period alone. The subagent's own two plants in the census (the previous operand from the
    quarter block, nil as a placeholder) moved its counts and were reverted.
  - **Root.** No format change (frame v7). The root moves to `d37903cf…`, observed from the release binary of
    9b4c453 (exit 0, empty stderr), with AISC totals unchanged. `repro/barrick/expected.toml` has the row, and
    the ignored expected-root and port-root tests pass on it.
  - **Verification.** Self-verified on this machine only. The second reader is an AI subagent, not a person,
    and nothing has run in CI.
- **E847** Mine Stats reader: a per-cell mismatch log against W1's read, and two mutants that fail the Q2 2026
  known answer (bd-gwf1.1, follows E825; FACT, execution, 2026-10-30, owner machine).
  - **Mismatch log.** In the ignored test `barrick_mine_stats_match_the_w1_reader`, `FMINE_MINE_STATS_ORACLE`
    points at W1's per-file lines (`mine_stats_lines.py` run on `long_all3.json`, sha256 prefix `8992ae508559`,
    into a scratch directory; the lines hold values and stay out of the repository). The test then logs one
    JSON line per cell where the reads differ, before the digests are compared. Each line carries both reads'
    view, period, site, label, section and kind and names the differing fields. The token is never printed, so
    no issuer value reaches a log (RISK-31).
    - On the ten files: 0 mismatches.
    - Planted in a copy of the oracle's lines: one site renamed (`Q2_2026:Minestats1!B10`) and one number's bits
      changed (`Q2_2026:Minestats1!B101`). The test logs exactly those two cells, `differs` `["site"]` and
      `["token"]`, prints no token, and fails.
  - **Mutation.** Both mutants are built in the test from the reads, never from the oracle, and both miss the
    Q2 2026 digest:
    - No footnote stripping: the 436 Q2 2026 values whose row label carries a footnote keep it.
    - Rows fixed to Q2 2025: Q2 2026 is read at the coordinates Q2 2025 used, a year later. Of 2,567 cells read,
      1,683 are not in the real read; 17 coordinates do not type as a value.
    - Planted negatives, each reverted. Built from Q2 2026's own coordinates with no year shift (the correct
      reader), the fixed-row mutant reproduces all 2,688 cells with 0 refused, and the test fails. A footnote
      mutant that changes nothing fails it too.
  - **Region-map version tag: not added (decision).** A value's map version is a function of its release,
    which every locator carries. The ledger asks the registered map by release (`members_of(region, release)`)
    in families 3, 4 and 5. Tests: `fmine-registry` `test_region_members_parse_and_refuse`;
    `mine_ledger` `test_region_whose_members_change_between_releases_is_excluded` and
    `test_region_outside_the_map_and_missing_operand_rows_are_refused`. A per-value tag would repeat the
    release.
  - **Header typo.** A synthetic test reads a block headed "For the Twelve months ended Decemer 31," (W1's
    `Q4_2025:Minestats1!A64`) as FY with no refusal. Planted negative, reverted: a parser that also requires a
    correctly spelled month fails it and the drift test ("Juen").
  - **Not claimed.** The mismatch log has run with a planted oracle only, never on a real disagreement. The
    mutants are simulations built from the reads, not a second reader implementation.
  - **Verification.** Self-verified on this machine only; nothing has run in CI. The real-file test needs the
    registered workbooks, so BD-339's CI job cannot run it until the files can be fetched there.
- **E848** The AISC footings' rounding construction is discovered as `ComponentSum` (bd-4wvl.4, BD-340.S4 part
  1; FACT, execution, 2026-10-31, owner machine). It updates E815's counts with E838's.
  - **Kernel.** `fmine_numerics::exact_feas::discover`. p₀(k) = P(|Σeᵢ| < ½) is exact from the Irwin–Hall
    polynomial (p₀(2) = 3/4, p₀(3) = 2/3, p₀(4) = 115/192) and matches 10⁵ seeded Philox draws within 4σ for
    k = 1 to 20. A construction may reject footings, as issuer errors, at a rate up to ε = 1/10. It is ruled out
    when P(Binomial(n, ε) ≥ its rejections) < α = 10⁻⁶. `RoundedOnce` is also ruled out when either tail of the
    exact count under it (Poisson-binomial) is below α. Exactly one left is discovered; both or neither is
    `Ambiguous` with FMINE-REF-104.
  - **Rule revised before any real-file run.** The first rule named `RoundedOnce` whenever it accepted a footing
    `ComponentSum` rejected and the exact rate did not reject it. The synthetic ledger's hidden scope, one
    three-line total off by 1, was then "discovered" as `RoundedOnce`. One such total is as much one issuer error
    as one rounding. ε and the symmetric rule replaced it, and a kernel test pins that case as `Ambiguous`.
  - **Binding.** For TCC and AISC footings in (i) and (iii), k is the numeric `Line` operands (a placeholder is
    an exact 0) and the residual is Σ lines − total. The real-file test checks that those lines sum to the
    ledger's component sum on every decided footing. A footing printed again with the same subject and numbers
    (a comparative column in a later release) counts once, since the tails assume independent draws.
  - **Real files** (`test_construction_discovery_real_aisc_tables`, release, 2.8 s):

    | Scope, family | Instances exact | Distinct exact | Σp₀ / n | ln upper tail |
    |---|---|---|---|---|
    | visible TCC | 505 / 507 | 370 / 371 | 0.5246 | −233.8 |
    | visible AISC | 505 / 507 | 306 / 307 | 0.4794 | −219.9 |
    | hidden TCC | 84 / 85 | 57 / 58 | 0.5204 | −33.9 |
    | hidden AISC | 85 / 85 | 58 / 58 | 0.4794 | −42.6 |

    - All four are `ComponentSum`. Visible, 1,010 of 1,014 is E838's census (footing i 1,010, iii 4); E815's
      1,004 of 1,008 predates E838's 6 Loulo-Gounkoto footings leaving (v). Hidden, 169 of 170 is E828's hidden
      census. E815's 1,212 counted 174 hidden footing totals, not 170 scoreable (E828).
    - The five (iii) are E815's three cells. Kibali `'Q2 2024'!O11` (sign-flip witness O7) and Porgera L18 are
      each in `Barrick_Q3_2024_AISC.xlsx` and `Barrick_Q2_2025_AISC.xlsx`. North America `'Q4 2023'!J11` in
      `Barrick_Q4_2024_AISC.xlsx` is in the hidden scope only.
    - E815's expected rate of about 0.56 was over a different set. Over the distinct footings Σp₀/n is 0.48 to
      0.52.
  - **Payload.** A `construction_discovery` section after `hidden_scope`: counts and log tails, no cell value.
    It is not in the state root, so no expected root moves.
  - **Planted negatives, each reverted:** the decision's two tails swapped; p₀'s lower term at k − 2; the
    dedupe skipped (the reprint test fails).
  - **Not claimed.** ε = 1/10 and α are declared choices, not estimated. Footings are taken as independent once
    deduplicated; footings of one table share cells (TCC is a line of the AISC footing), which the tails ignore.
    The counts the test pins were cross-checked against censuses the same agent lineage wrote earlier (E828,
    E838), so they are not independent evidence. FMINE-REF-104 is also used by `fmine-evidence` (density
    missing) and `fmine-time` (calendar window), not in the catalogue's sense (bd-h0q1). The tie, share, deck
    and unit discoveries (S4 parts 2 to 5) are not started.
  - **Verification.** Self-verified on this machine only; nothing has run in CI.
- **E849** Tie convention, share and unit discovery (bd-4wvl.4, BD-340.S4 parts 2, 3 and 5; FACT, execution,
  2026-10-31, owner machine). The deck (part 4, E147) is not started: its GEO formula and inputs are still OPEN.
  - **Tie, on E698's fixture** (the bead's transcription: deck depletion 3.6 and net change 1.7, Q4 2025 MD&A
    3.7 and 1.8, step 0.1). `discover_tie_conventions` assigns one strict convention per document, never per
    cell, and tries all 16 pairs.
    - No single strict convention fits both documents.
    - Deck truncate with MD&A half-up leaves depletion in [3.65, 3.70) and net change in [1.75, 1.80).
    - Deck half-down with MD&A half-up, and `Closed` in both, fit only at the tie points 3.65 and 1.75.
    - **New:** the proper fits are deck truncate with the MD&A at half-up, half-down or half-even. The deck's
      convention is found (truncate); the MD&A's is not (FMINE-REF-104). The bead's "(Truncate, HalfUp)" is
      one of the three; telling them apart needs another MD&A print at a tie.
    - Two quantities that each fit under their own per-cell choice, but under no one convention per document,
      find no proper fit (`test_convention_is_per_document_not_per_cell`).
  - **Share.** `share_interval` gives s = c·Π numerators / Π denominators over each factor's rounding box. E819
    (North Mara Q2 2026: 117, 37, 2,736, c = 1/1000) is exactly [399,383/470,000, 410,475/466,000] = [0.8498,
    0.8808] to four places, and excludes 0.84. It equals BD-331.S3's closed form `aisc::feasible_share` on all
    15,800 grid points with 2n − k ≥ 1.
  - **Unit, on the real files** (`test_e463_copper_unit_real_files`). The site-sheet pairs whose `Minestats4`
    row is labelled "(millions of pounds)" are 112, all in the 2024 files. kt fits all 112 and Mlb none
    (1 Mlb = 45,359,237/10⁸ kt), so kt is identified from the numbers alone. W1-DR-02's alias only names the
    row.
  - **Payload.** A `unit_discovery` section after `construction_discovery`, with counts only and not in the
    root. The tie and share results are kernel functions with fixtures; no real-file binding yet (S5 binds
    the registered transcriptions).
  - **Planted negatives, each reverted:** point fits read as proper (the E698 and per-document tests fail); a
    denominator's ends left unswapped (the E819 test and the cross-check fail); the label filter dropped (272
    pairs, every copper pair through 2026Q2, against the pinned 112).
  - **Not claimed.** The tie fixture's four numbers are the bead's transcription, not re-read from the deck or
    the MD&A here. The share cross-check compares two derivations by the same agent lineage. The 112 is not
    checked against an independent census. `test_discovery_never_changes_verdict` is not written: discovery is
    a read-only report, and the expected-root test shows the root unmoved.
  - **Verification.** Self-verified on this machine only; nothing has run in CI.
- **E850** Registered PDF documents and two-reader transcriptions (bd-plx1), and the tie discovery on them
  (bd-4wvl.4 part 2; FACT, execution, 2026-10-31, owner machine, unless marked).
  - **Documents.** `barrick.toml` registers three `[[document]]` rows: the Q4 2024 and Q4 2025 MD&As and the
    Fourmile deck, with bytes, sha256, page count, URL and `published_at`. On 2026-10-31 each URL served the
    registered bytes. The MD&As are Ex. 99.2 of SEC 6-Ks 0001193125-25-025337 (accepted 2025-02-12) and
    0001193125-26-039501 (accepted 2026-02-05), whose MD&A text states the same "prepared as of" date as p.1 of
    the registered bytes.
  - **Deck vintage.** The registered deck's PDF ModDate is 2026-04-16 (CreationDate 2026-02-25), so its
    `published_at` is 2026-04-16 (INFERENCE). When this revision, or the first one, was posted is not
    established: the issuer's event page refuses our fetcher. E698's "two filings of February 2026" holds for
    the deck's text only so far as the April revision kept it (OPEN).
  - **Readers.** Two blind readers transcribed 65 cells on a fixed locator spec that held no tokens: reader A
    from page images only, reader B from `pdftotext -layout`, checked on images. Neither saw the evidence notes
    or the other's file. All 65 agree on token, quantity, unit, basis and period.
    - Both reported that the deck's copper and GEO tables print the 2025 row as "2025" with a superscript 6,
      where its gold table prints "2025g". The locator was corrected to "2025⁶" in both files, the one edit to
      either.
    - Both flagged, unprompted, that the Q4 2024 MD&A's 2024f GEO net change repeats its 2023e value (E692).
  - **Run.** `fmine assure public --issuer barrick` on a scratch workspace with the registry: 130 entries, 65
    accepted, none pending. The accepted-rows digest is
    `606d890bff6700321d74b986f23dc4086e301da0c481c9db479739beb8236869`.
    - **Tie** over the three documents, after one conflict was taken out: `geo_net_change_2024`, named at its
      three locators, is E692's misprint found mechanically.
    - **Fits.** The 23 remaining shared quantities fit properly under 12 of 64 assignments, and under `Closed`
      at points only.
    - **Conventions.** The deck's is identified as truncation. The Q4 2025 MD&A's is any of half-up, half-down
      or half-even, and the Q4 2024 MD&A's any of the four (both FMINE-REF-104).
    - **Root.** The state root is `d37903cf…`, equal to the expected root of 9b4c453: transcriptions are
      report-only.
  - **Signs.** E849's fixture used magnitudes; read signed, as the tables print them, the deck's convention is
    still truncation.
  - **Planted negatives, each reverted:**
    - the token left out of the agreement check fails the disagreement tests (registry, run and xtask);
    - a length-or-digest check weakened to length-and-digest accepts one altered byte, and the run test fails;
    - conflicts never reported fail the kernel and run conflict tests.
  - **Not claimed.**
    - **Values stay out of git.** The transcription registry and its values stay in the scratch workspace
      (OPEN-R7-1); the repository holds the mechanism, synthetic tests and the document rows only.
    - **Same lineage.** Both readers are Claude subagents of one session: their agreement raises confidence,
      not authority.
    - **Inference.** "The deck truncates" is the kernel's inference from 65 cells under a one-convention-per-
      document model; no filing states it.
    - **Convention set.** The convention set lacks half-away-from-zero, which differs from half-up on negative
      prints.
    - **Verification.** Self-verified on this machine; nothing has run in CI.
- **E851** The refusal registry is the single source (bd-h0q1, BD-328.S2 and S3; FACT, execution, 2026-10-30).
  - **Before.** Only 4 of the 25 §8.4 codes (102, 103, 108, 504) meant the same thing in the plan, the registry and
    the catalogue (R7-C080). A formula-error cell refused as 401, which §8.4 defines as unknown reactive ground.
  - **Now.** `registries/refusals.toml` (schema 2) holds 32 rows: the 25 §8.4 codes, `active`, and 7 `proposed`
    (109, 206, 207, 208, 505, 506, 507).
    - `xtask gen-refusals` compiles it to a closed `RefusalCode`, and `Refusal::new` takes only that enum. The
      `FMINE-REF-000` fallback and the string constructor are gone; two `compile_fail` doctests pin that.
    - `xtask check-refusals`, in `check-all`, fails on a catalogue that differs from the registry, a plan code out
      of step with the registry, an exit code off the §30.1 family rule or its two exceptions (504→7, 506→5), a
      `FMINE-REF` token that is not a registry code (72 files, 279 tokens), or a fix text that says clamp.
  - **Exit codes that changed.**
    - A missing file: 502 exit 8 → 506 exit 5. An altered file: 502 exit 8 → 505 exit 8.
    - `claim show`: 502 exit 8 → 201 exit 3. Reader disagreement: 502 exit 8 → 202 exit 3.
    - A formula-error or text cell: 401 exit 6 → 208 exit 3.
  - **Found on the way.**
    - **NaN got through.** `decompose_aisc_lmdi` tested `x <= 0.0`, which is false for NaN, so a NaN or infinite
      state reached the arithmetic. It now requires finite and positive, and refuses 109.
    - **Contracts described refusals the code never raised.** The units contract named five codes, the time
      contract 104, the numerics contract 301 for cycles. Each now states what the code does, and the check
      holds them there. The check caught one such stale token (110, `fmine-claim/CONTRACT.md`) on its first run.
    - **LOC.** The migration took `fmine-public` to 21,034 against its ceiling of 21,000, and the gate failed.
      The ceiling was not raised. Duplication came out instead (two helpers for 506 and 505, one `opt` encoder
      in place of two closures, two test helpers), giving 20,981, 19 lines of room.
  - **Run.**
    - Default suite: 427 passed, 0 failed, 23 ignored. The 23 ignored, run on the corpus: all pass, including the
      18-workbook file proof.
    - `tests/e2e_envelope.sh`, which now also checks the refusal code: 9 runs, 0 failures.
    - The state root on the corpus is `d37903cf…`, equal to the newest row of `repro/barrick/expected.toml`.
      Refusal codes are not in the root, and the `opt` refactor moved nothing.
  - **Planted negatives, each reverted by hand:**
    - a formula-error cell back to 401 fails `public_claim_from_a_synthetic_cell`: ("FMINE-REF-401", 7) against
      ("FMINE-REF-208", 3);
    - the LMDI guard back to `!(x <= 0.0)` fails `test_synthetic_two_period_exact_lmdi` on the NaN case;
    - 506's exit changed to 8 in the registry fails `check-refusals` twice: the catalogue differs, and the listed
      exception matches no row;
    - a hand-edited `fix` in the generated catalogue fails `check-refusals`.
  - **Not claimed.**
    - **Owner decision.** The 7 proposed codes, the exceptions and eight call-site choices are not approved
      (`docs/adr/ADR-REFUSALS-01.md`, status Proposed). Call sites use them ahead of that decision, which S3 did
      not intend; the ADR's fallback undoes each declined row. bd-h0q1.1 stays open.
    - **Strings remain.** `fmine-crs`, `fmine-units` and `fmine-time` sit below `fmine-evidence`, so their codes
      are strings the check validates, not enum values.
    - **Scope of the check.** It reads §8.4 only, not §25.6 or §31.3.
    - **Bootstrap.** `xtask` depends transitively on `fmine-evidence`, so a registry change that removes a variant
      in use needs the generated file edited before `gen-refusals` can build.
    - **Verification.** Self-verified on this machine; nothing has run in CI.
- **E852** Lift provenance corrected (bd-5vex; FACT, execution, 2026-10-31).
  - **Measured** against frankensim at `20463525d`, as distinct trimmed lines over 25 characters:
    - `det.rs`: 82 of 198 shared with `fs-math/src/det.rs`. `hash.rs`: 84 of 176 with `fs-blake3/src/lib.rs`.
    - `rand.rs`: 20 of 92 with `fs-rand/src/philox.rs`, and 2 with `fs-rand/src/lib.rs`, the file its row named.
    - `lattice`, `eproc`, `voi`, `risk` and `tropical`: 0–2 lines with the declared source, and at most 2 with any
      Rust file of the same upstream crate. They are original code that carried lift headers.
  - **Changed.**
    - `registries/lifts.toml` (schema 2) has 3 `[[lift]]` rows and 5 `[[analogue]]` rows. The five files say they
      are original and claim nothing from upstream, and GATE-FSIM-DRIFT keeps their upstream link.
    - The `rand` row now cites `philox.rs` with that file's sha256, `2cb5bbfe…`. Its `Left out:` named a declaration
      in `lib.rs`; it now names `philox4x32_10_batch`, the one item of `philox.rs` not taken.
    - Every lift says `LicenseRef-MIT-OpenAI-Anthropic-Rider`. The headers said MIT, omitting the rider, or
      MIT/Apache-2.0, a grant upstream does not give.
    - `check-lifts` was a prefix test that skipped a missing target. It now applies six rules (`xtask/src/lifts.rs`).
  - **Run.** Default suite 438 passed, 0 failed, 23 ignored. `check-lifts --upstream` on the checkout: all three
    digests match, at 41%, 47% and 21% shared.
  - **Planted negatives, each reverted by hand:**
    - a renamed `test_golden_hash_10k_inputs` fails rule (c);
    - `licence MIT` in `hash.rs` fails rule (b);
    - a provenance line back in `voi.rs` fails rule (f) twice.
  - **Not claimed.**
    - **CI cannot prove a source.** The old `rand` row, replayed with a matching header and digest, passes every CI
      rule. Only the local `--upstream` run flags it, at 2%. A wrong source that is self-consistent needs that run.
    - **Thin margin.** `rand.rs` sits at 21% against the local 20% flag, so growth in that file could trip it.
    - **Deviation from the bead.** Its known answer, `det.rs` at or above 0.5, no longer holds: the file grew from
      152 to 198 lines. The test pins the unchanged shared count of 82 instead.
    - **Licence.** This states the licence accurately. Whether the rider is acceptable stays RISK-17 (BD-326).
    - **Verification.** Self-verified on this machine; nothing has run in CI.
- **E853** The World Gold Council's AISC and AIC definitions, read at source (BD-060; FACT, retrieved 2026-10-31).
  - **2013 note, read in full.** PDF at `china.gold.org/sites/default/files/documents/wgc_guidance_on_non-gaap_metrics.pdf`,
    sha256 `df81f9d46b778a63ea96a18afa3108999b5eea323fde020a584155cda72b84f7`. Table lines (a) to (z) and notes 1–5
    are the source of `registries/metrics.toml`'s 2013 rows. "Costs should be reported on the same basis as sales."
  - **2018 FAQ, read as a summary of the guidance page** (`gold.org/goldhub/research/guidance-note-non-gaap-metrics-…`):
    FAQ 7 ("at least a 10% increase", no "incremental net cash inflows within 12 months of the project commencing"),
    FAQ 10 (extensions sustaining unless at least 12 months and an ore phase over five years), FAQ 13, FAQ 19 (lease
    principal and the financing component).
  - **Not read.** The 2018 PDF itself: `gold.org/download/file/13492/2018-updated-guidance-note.pdf` answered 403. So
    `wgc-2018` is the 2013 table plus the FAQ's changes, and a line that exists only in the 2018 table is refused until
    someone registers it. The AIC side of 2018 leases is one such gap.
  - **Corrects R6 §4.1 in one respect.** FAQ 13 treats by-product and co-product credits alike as reducing AISC and
    AIC. A separate co-product metric depends on an allocation the issuer states, so the registry takes that share as
    an input and invents no method.
- **E854** The blind binary for the Q3 2026 release, recorded before it, and its run with no network (bd-s9j3.1,
  bd-073; FACT, execution, 2026-10-31).
  - **Binary.** GitHub Actions run 41222758273 ("Blind binary", macos-15, aarch64-apple-darwin) built commit
    `6a46b96` (committed 17:04:48Z; the run was created by its push at 17:04:53Z and finished at 17:54:42Z). The
    run's Digest step printed `58818c06c39df09de19eeba93d2a4b4b9c0fb72e24bb88afbc5fd5bf1b36bd82`. The artifact
    (id 13051824556, kept until 2027-01-29) was downloaded on the owner machine, and its `fmine` has that SHA-256.
    `repro/barrick/blind_record.json` names the commit, run, artifact and digest.
  - **Root.** In `git archive 6a46b96`, with the registered workbooks linked in, the binary ran
    `assure public --issuer barrick --through 2026Q2` and the same run on all rows. Both give root
    `d37903cf8a0c3cd4428bb2a606457479825d2bf7841d64f887dbede4e66ef15c` and anchor
    `anc_13872409843300420677ef6e1293bff5`, with exit 0 and empty stderr. That equals `expected.toml`'s 9b4c453 row
    (E846).
  - **No network.** The same runs inside `sandbox-exec -p '(version 1)(allow default)(deny network*)'` give the same
    root and anchor. Control: `curl https://github.com` inside that profile fails to resolve (exit 6); outside it
    returns 200.
  - **Not claimed.**
    - **Importer age.** This binary predates d1d3b18 (published cut-offs), 0399c1c (reader bounds) and 50e9b46
      (BD-332 claims). A release-day run with it reads Q3 2026 with 6a46b96's importer. A later binary counts only
      if its own record is pushed before 2026-11-09T11:00Z.
    - **Linux.** The real-files job's `offline` stage (a fresh network namespace) has not run in CI yet.
    - **Verification.** Self-verified on this machine; no independent verifier has re-run it.
- **E855** The exact-feasibility kernel's power study and kill report (bd-4wvl.7, BD-340.S7; FACT, execution,
  2026-10-31).
  - **Run.** `test_power_study_full_and_kill_report` (`crates/xtask/tests/public_exact_feas_blame.rs`, ignored; the
    real-files job runs that file's ignored tests): seed 3407, 10³ injections per kind over `GenSpec::all()` (every
    block, both constructions, the four rounding rules, tie tables). Each table is decided under its bracket
    (`Closed`, or `Truncate` for a truncated one) with its own construction. 74.7 s, debug build, aarch64-macos.
  - **Kill report** (plan K.5 row 3), every entry computed in the test and `fired` by `KillReport::fired()`:
    - joint-only detections: sign flip 0, transposition 9, neighbour 0, wrong share 0, stale vintage 0, units 45,
      COD-02 1;
    - one-cell blame: E113 true, E114 true, E144 null;
    - discoveries: E147 null, E698 true, E815 true;
    - implied-interval consumers: BD-331, BD-349;
    - **`fired: false`.**
  - **Where the joint solver adds detections.** Every joint-only detection is an error under twice its slack:
    units 22 of 119 in [0, ½), 14 of 118 in [½, 1), 9 of 161 in [1, 2); transposition 3 of 28, 3 of 11, 3 of 16.
    From twice the slack up, the single-identity baseline finds what the joint solver finds. Units in [0, ½): joint
    52 of 119 (95% Clopper–Pearson 0.346–0.531), baseline 31 of 119.
  - **Blame**, over the joint detections: the injected cell is in a correction set 745 to 996 times per kind, and
    is the only correction 234 to 496 times. Blame makes no claim on a table with a weighted mean (S6); those are
    most of the 101 to 141 indeterminate blames per kind.
  - **Soundness.** `prop_clean_generated_tables_have_no_certified_conflict` (`exact_feas::generator`): 10⁴ clean
    tables, each solved under its rule and its bracket: 17,022 feasible, 2,978 not refuted (the weighted means),
    0 indeterminate, 0 infeasible. The study also solved its 12,188 clean tables before injecting: none infeasible.
  - **Metamorphic.** 4,000 one-level sums printed `RoundedOnce` (half-up, half-down, half-even) and solved as
    `ComponentSum`: 1,258 conflicts against Σ(1 − p₀(k)) = 1,308.69, σ = 29.42, z = −1.72 (bound ±4).
  - **Found on the way.** `Closed` (v ± h) does not contain a truncation interval [v, v + 2h). Under `Closed`, clean
    truncated tables were certified infeasible. A truncated table's tie-agnostic reading is `Truncate`
    (`Generated::bracket`). This was fixed before any power number was seen, and the generator has not changed
    since. S4's tie discovery states that every strict interval lies inside the closed one, which does not hold
    for `Truncate` when the steps differ; that is checked separately.
  - **Not claimed.**
    - **Pending.** E144 waits on S5 (roll-forward) and E147 on S4 part 4 (deck); both are `null`. `fired` stays false
      whatever they show, since four other entries are not empty. The bead's "every field is filled" is not met.
    - **Baseline.** It is this kernel run one identity at a time, not BD-331's own code. Alone, an identity keeps the
      box of a total that another identity foots under `ComponentSum`, so the baseline flags clean tables: 18 to 22
      of 1,000 per kind, and 161 of the 7,188 drawn for wrong share. Its detections include such alarms, which can
      only lower the joint-only counts.
    - **Synthetic.** The rates are of generated tables (DESIGN's blocks, value ranges and bins), not issuer tables.
      Bins with small n have wide intervals, and several bins are empty for most kinds.
    - **Consumers.** Read from source: BD-331's `mine_ledger.rs` and BD-349's `packet.rs` read a correction set's
      `.implied` outside their test modules. The two candidates are a hand-written list.
    - **Verification.** Self-verified on this machine; nothing has run in CI; no independent verifier.
- **E856** Price-deck discovery (bd-4wvl.4, BD-340.S4 part 4; FACT, execution, 2026-10-31, owner machine, unless
  marked).
  - **Kernel.** `discover_deck` tests geo = gold + copper · (copper price / gold price), gold and GEO in Moz and
    copper in Mlb, for each of E143's four decks under each strict convention. One convention covers the whole
    row and never changes per cell. A deck is found when every proper fit is on it. A found deck is a finding and
    is never presented as the row's registered deck.
  - **E147.** The fixture is the Fourmile deck's 2024 row (p.14), P&P and net change, as
    `C1_barrick_public_stats.md` transcribes it. Its six cells equal bd-plx1's two-reader cells (checked locally).
    - **Found:** $1,500/$3.25, under half-up, half-down and half-even.
    - **Rejected:** the row's stated $1,400/$3.00, under all four conventions.
    - **P&P alone** fits both the 2024 and the 2025 deck. The net change is what tells them apart.
  - **New: truncation fits no deck.** S4 part 2 identifies truncation as this deck's convention from its MD&A
    ties (E850). Under truncation, 17.0 + 28,542 · 3.25/1,500 lies in [78.84, 78.94), short of [79, 80). Under one
    convention per document, E850's truncation and E147's 2025 deck cannot both hold. Either the deck does not
    truncate, so E698's split has another cause (a revision, say), or its 2024 GEO net change was not converted
    from the row's printed inputs (OPEN).
  - **Ambiguity.** The 2023 row (P&P 77, 12,391, 105; net change 5.0, 728, 6.7) fits $1,200/$2.75 and $1,300/$3.00
    under every strict convention, so it is ambiguous (FMINE-REF-104). The copper term is too small to separate
    them.
    - **2020–2022** (INFERENCE, a scratch check only, from my `pdftotext -layout` read of p.14, not in tests):
      each row fits both early decks under every convention.
    - DR-15's "every other year fits its stated basis" therefore holds as consistency, not identification.
  - **2025 as printed.** With copper net change +131, the row fits no deck. Read as −131, it fits all four. This
    is E144's sign, found here as no fit; S5 binds it.
  - **Basis** (my read, same lineage):
    - p.14 labels its price columns "Reported Reserve Price … for GEO conversion" and its GEO net change "(using
      reported reserve prices)".
    - p.13's "Conversion factors for gold equivalency" ($2,148/oz and $9,369/t for 2024) give 73.5 for the 2024
      row, so they are not the basis.
    - p.14's price column matches E143. It was read by C1 and by me, not by two blind readers.
  - **Kill report.** E147 is now computed, as `true`. The re-run took 72.7 s, gave E855's counts unchanged and
    `fired: false`, and left only E144 pending.
  - **Planted negatives**, each run on a scratch copy of HEAD and never in the tree; each fails at least one test
    (baseline 16 of 16):
    - a tie-point meet read as proper;
    - an exact-input point read as a tie;
    - the price ratio inverted;
    - one convention tried;
    - an empty relation set read as a fit.
  - **Not claimed.**
    - **Fixture.** The fixture values are C1's single-reader table. They agree with bd-plx1's readers, who are of
      the same lineage.
    - **No real-file binding.** The transcription registry stays out of git (OPEN-R7-1).
    - **Conventions.** The set lacks half-away-from-zero.
    - **Verdicts.** `test_discovery_never_changes_verdict` (xtask `public_transcriptions`) runs a synthetic
      registry whose tie discovery finds a convention and a conflict. With the registry and without it, the whole
      payload except the `transcriptions` section is byte-identical, and so is the state root. A planted field
      that depends on the registry, outside that section, fails it, and only it. The construction and unit
      discoveries have no off switch: they read a finished report through `&self`, after the root is fixed.
    - **Verification.** Self-verified on this machine; nothing has run in CI.
- **E857** The roll-forward family and E144 (bd-4wvl.5, BD-340.S5, kernel part only; FACT, execution, 2026-10-31,
  owner machine).
  - **Kernel.** `Identity::roll_forward` builds `close = open + Σ ±moves` as the `Sum` with `close` as its total.
    Solve, blame and implied intervals apply unchanged. The bead names an `IdentityKind::RollForward`; this
    constructor gives the same row with no new kind to match.
  - **E144 data.** The Fourmile deck's copper table (p.14, attributable Mlb): 2019–2025 and both total rows,
    under `RoundedOnce` and `Closed`.
    - The 2023–2025 cells are bd-plx1's two-reader cells.
    - The 2019–2022 cells and the totals are C1's and my `pdftotext` read.
  - **E144 result.** The 2025 roll-forward is certified infeasible either way.
    - **Annual roll-forwards only.** Three minimum single-cell corrections: the 2025 depletion, the net change and
      the close. None is singled out.
    - **With the total rows** as sums over their member rows (the bead's rule), an exhaustive search (cap raised
      to 32 cells) gives one minimum set: the 2025 close. The net change cannot move alone. The printed total
      30,252 is 31 + 178 + 642 + 728 + 28,542 + 131, the printed rows with +131.
  - **The bead's E144 does not hold.** It reads "{net-change cell}, size 1, minimum", closing both the balance and
    the total row, and that fails under the bead's own membership rule.
    - The reading that −131 implies is size 2: the net change and the total, which would print 29,990.
    - The GEO table favours it over the close. The 2025 GEO net change of 1.4 needs copper's net change to be
      negative: 1.7 + 131 · 3.25/1,500 = 1.98, while −131 gives 1.42 (E856).
    - The kernel has no weighted-sum identity to carry that GEO relation.
    - **Owner decision:** keep the total rows and take the 2025 close as the kernel's minimum, or amend the
      expected answer to the size-2 reading.
  - **Kill report.** E144 is now computed, as size-1 blame on this system: `true`, but the one cell it names is the
    2025 close, not the bead's net change. Every entry is filled, `fired: false` and nothing is pending. The
    re-run took 77.9 s and gave E855's other counts. This is bd-4wvl.7's complete report (plan K.5 row 3):
    - joint-only detections: sign flip 0, transposition 9, neighbour 0, wrong share 0, stale vintage 0, units 45,
      COD-02 1;
    - size-1 blame: E113, E114 and E144 `true`;
    - discoveries: E147, E698 and E815 `true`;
    - implied-interval consumers: BD-331, BD-349;
    - **`fired: false`**, seed 3407.
  - **Not done** (bd-4wvl.5 stays open):
    - **Binding.** Registered transcriptions are not yet bound as `Scope::Pdf` cells with registered identities
      in `fmine-public`. That crate sits at 20,977 of its 21,000-line ceiling; the binding needs an owner
      BUDGET-AMEND.
    - **E692** needs the Q4 2024 MD&A p.77's 2019–2022 and total rows. No two readers have transcribed them.
    - **E147** is not bound to registered rows. **E698** on the registered rows is E850's result and equals S4's
      fixture.
    - **Refusal code.** A missing PDF refuses with FMINE-REF-506 since E851, not the bead's 502.
  - **Planted negatives**, each on a scratch copy, each failing: the open line negated; every move's sign read as
    +1.
  - **Not claimed.** The 2019–2022 and total cells have one reader plus mine. Self-verified on this machine;
    nothing has run in CI.
- **E858** omf-rust's dependency closure and Parquet profile (bd-190, OPEN-B4-06; FACT, retrieved 2026-11-01, unless
  marked).
  - **Source.** `github.com/gmggroup/omf-rust` at `64d305790b3415618a01f00a94cd914acd0b80ba` (main, 2025-05-15),
    licence MIT, package `omf` 0.2.0-beta.1. It is not on crates.io: the crates.io API answers "crate `omf` does not
    exist". `Cargo.toml` sha256 `82b1638ce0047b2faeea6a3973325ea13c2abf3e8e1f29a1350ea8e00024e814`.
  - **Dependencies.** `chrono`, `flate2`, `schemars` (with its `chrono` feature), `serde`, `serde_json`, `thiserror`
    and `zip` 3 are unconditional. `parquet` 54.2 (default features off, `flate2` on), `bytes` and `image` are
    optional, and the default features turn all three on.
  - **Arrays need `parquet`.** `src/lib.rs` compiles the `data` and `pqarray` modules only under
    `feature = "parquet"` (sha256 `bebcc79f423b169bf50b98fac94a79474b3cf6377ad47118d380f4885788b56d`), so no array
    can be read without it.
  - **Against L-5** (`deny.toml` at HEAD 651921b). `parquet` is on the deny list. `chrono` is allowed only beneath the
    listed suite wrappers, and `xtask check-deps` bans it as a direct dependency; `src/date_time.rs` imports it
    directly (sha256 `249803c616e9750fd4b7ad86c867cdadc3ea432419eb0b7f9898a87f487c82a4`). A git dependency outside
    the suite's GitHub organisation is refused as well (`[sources] unknown-git = "deny"`). The first KILL-6
    condition therefore holds.
  - **What omf-rust writes.** `src/pqarray/write.rs` (sha256
    `b20391abc96ee314ea991aebbb97b392e0c07543f47d05f7cf28263fa2768bee`) sets `WriterVersion::PARQUET_2_0`, GZIP,
    `Encoding::PLAIN`, dictionary off, statistics off and row groups of 1,048,576 rows. The GZIP level is the
    writer's `Compression`, 6 by default and 0–9 at the caller's choice (`src/file/writer.rs`, sha256
    `2ec125236ad14c7a4a0c28c31829f1d74bb6ef445ecfc9acd7d42052e5107985`). The same file writes the JSON index,
    `index.json.gz`, as a gzip stream.
  - **Schemas.** `src/file/parquet/schemas.rs` (sha256
    `35415eaaf138820149dbc7a7b597e0891aba8a7e953f41796f5e8c6f3cd9ca7c`) accepts the physical types INT32, INT64,
    FLOAT, DOUBLE, BOOLEAN and BYTE_ARRAY, with the logical types integer(8, unsigned), integer(32, unsigned), date,
    timestamp(micros, UTC) and string. No field is repeated. The only groups are optional `vector` and `color`
    groups of required leaves, so definition levels are at most 1 and there are no repetition levels.
  - **Zip members are stored.** `src/file/zip_container.rs` (sha256
    `350c4feb10b071cc41c856f91dacffda173f8d0abc093894781c763d12ee1c30`) writes `CompressionMethod::Stored` and refuses
    any compressed member.
  - **This repository** (HEAD 651921b). `crates/fmine-io/src/zip_inflate.rs` already reads a zip central directory
    and inflates RFC 1951 DEFLATE, in 559 lines with its tests. No workspace crate depends on `serde`.
  - **Second condition, estimated (INFERENCE, not measured).** A reader for this profile needs:
    - a Thrift compact decoder for the footer and page headers;
    - v1 and v2 data pages;
    - the RLE/bit-packed hybrid for definition levels;
    - PLAIN values of the six physical types;
    - GZIP framing over the existing inflate (shared with the index);
    - the logical-type and OMF schema checks;
    - typed refusals for everything else (other encodings or codecs, repeated fields).

    The estimate is 2,000–3,000 lines of code, about twice that with tests, against KILL-6's 8,000. KILL-6 therefore
    has not fired. BD-194 re-checks it against its measured count.
  - **Not checked.** Files from writers other than omf-rust (none was examined), and omf-rust's full transitive
    closure (`cargo tree` was not run).

- **E859** Q3 2026 Barrick source admission (bd-s9j3.3; FACT, retrieved 2026-11-10, unless marked).
  - **Issuer discovery.** The Quarterly Reports page,
    `https://www.barrick.com/English/investors/quarterly-reports/default.aspx`, loads its financial-report feed.
    `https://www.barrick.com/feed/FinancialReport.svc/GetFinancialReportList?LanguageId=1&reportTypes=First%20Quarter%7CSecond%20Quarter%7CThird%20Quarter%7CFourth%20Quarter&reportSubTypeList=Third%20Quarter&pageSize=-1&pageNumber=0&includeTags=true&year=2026&excludeSelection=1`
    returned the Third Quarter 2026 record with ReportDate `11/09/2026 00:00:00` and the two exact workbook URLs
    now registered. The fetched feed's sha256 was
    `97e44646aa0929ff8f9bbe346d2a7b23fe548d2130a9a1e045253ddaabd1fab0`. These URLs were read from that response,
    not admitted from a naming-rule guess. The association of the exact workbook bytes with the release date is
    **INFERENCE**; the registry records retrieval separately and does not backdate knowledge of those bytes.
  - **Fetch and source identity.** `scripts/register_vintage.sh` fetched both URLs without a redirect into the
    ignored `corpus_of_input_docs/incoming/20261110_q3_release/`, using User-Agent
    `OpenAI File Downloader, XaiImageApiFetch/1.0`. The subsequent `repro/barrick/fetch.sh` verified all 20 rows.

    | Registered file | Exact fetch UTC | Bytes | SHA-256 |
    |---|---|---:|---|
    | Barrick_Q3_2026_Mine_Stats.xlsx | 2026-11-10T04:42:40.788224Z | 117,080 | `0de125d64fb11c7f29b345336c10c16194597ec2b0d7056061f1eeb0e88caaac` |
    | Barrick_Q3_2026_AISC.xlsx | 2026-11-10T04:42:46.905161Z | 36,406 | `bf3a2a6cb54938cd101191b8bc4edb514200969259b1498201672226cedec604` |

    Each new row's `retrieved_utc` rounds its exact fetch time upward to a whole second. The original 18 rows'
    retrieval default, bytes, order and hashes are unchanged. Their registry epoch remains
    `1b81a8aa03632cfd1e46ed3fa7172082df8a3648625d4ac53052b12c4e79e90d`; the 20-source epoch is
    `68dc630e352dff2ed5d9f2dd73d49952344b334630fd92ec86253293a401af15`. No issuer workbook is committed.
  - **Reader first.** The unchanged `fidelity.py` and `census2.py --displayed` ran before any candidate execution
    on Q3. `oracle.jsonl` was sealed at `2026-11-10T04:42:49.367233Z`, sha256
    `694dad152d5a185d5f53b9b532bfbb3052e8c4f9ff78afbe572a8998af3378e2`. The two census rows are
    `(visible, hidden, numeric, placeholder, error, text)`:

    | Source | Census | Numeric digest |
    |---|---|---|
    | Q3 Mine Stats | (6, 0, 2246, 459, 0, 406) | `90721f64c49162a25255564ff707bd6cdf343795be70651b46ca3f27d142f011` |
    | Q3 AISC | (5, 0, 1088, 0, 0, 254) | `0c265d1a70c0ee91caea34d10745b07efd0a4fb67dee06a943664b3cf357814d` |

    The raw displayed AISC reader counts 320 new instances. Before candidate execution, the unchanged
    `mine_stats_census.py`, `share_census.py` and `region_census.py` also ran on the 20 verified files; their
    outputs were sealed at `2026-11-10T04:45:41.769385Z` with respective sha256 values
    `242e3d4ca23ef4f7f4064eb7999705a48af4f22318bd4543ee39c837f145b2e2`,
    `48abd99ca313ddd7dfdd2978dc9981777c0e4022e6f63883f1b184b31a622ed3`, and
    `9148941aca84ff2e6fa48ed110a44e9cb3f1eb740e35346f3cc63769ef0fca79`. The existing independent AISC aggregator
    yields Q3 totals `(i, ii, iii, iv, v, np) = (299, 0, 0, 9, 2, 10)`; its aggregate record was sealed at
    `2026-11-10T04:46:41.323599Z`, sha256 `6fb7df520b31b32f343ba461a17642c0cda4e00a209e05a3287e57d6cf643557`.
    The two (v) outcomes are Kibali cost-of-sales-per-ounce at `Q3 2026!L19` and `YTD Q3 2026!L19`: the frozen
    share registry has no Kibali entry. Q3 adds 1,126 Mine Stats instances, including five (iii) and three (iv).
  - **Known-file execution.** The debug binary's sha256 was
    `3d9a5f41db2e5937ba2c871d13f8c4f8a694349ecf7e10a09b3d7c105bdd20e4`, built from the working tree based on
    `46833070c1c1ca796b3212d597c1488046428182`, including per-source retrieval support. It is not attributed to
    a later main revision. The original oracle seal was checked intact before execution. The through-2026Q2
    run started at `2026-11-10T04:48:02.769517Z`; the 20-source run started at `2026-11-10T04:49:22.918265Z`.
    Both exited 0 with empty stderr. The former retains the exact root
    `0effa0b43ff122299e95b8d12cdfa57319b26a1f2a7a71fce4ea7367d0e2f264` and anchor
    `anc_81413afd2e7cfa34b7969c5fb4e35f85`. The latter gives root
    `59557e70da000c968869cff416283d0ef6fe2a06b7540d9882b46abf38cda3e0` and anchor
    `anc_cde02b00b4575d4245777d60a658f704`, with 39 AISC tables and 2,915 instances:
    `(i, ii, iii, iv, v, np) = (2735, 3, 4, 101, 2, 70)`. There are no unregistered headers or table refusals.
    Both new file censuses equal the sealed reader results. The census digest of digests is
    `4695f88014f536d87c7d4971efad385abe2fe5252ae4eac512a7f40d019e8dc3`. These roots are regression pins, not
    independent evidence of correctness; the new integration test compares the census and per-family counts
    against the sealed readers. Historical tests select the latest pin for their own registry epoch.
  - **Scope.** This is a source admission and a known-file regression. The pre-release binary in E854 targets
    `aarch64-apple-darwin`; it was not executed on this Linux host. Its hash and blind record remain unchanged.
    The new retrieval metadata also needs the updated registry parser; no compatibility transformation or
    bypass of the recorded binary check was applied.
    No human independent census, clean-clone CI result or full blind-layout gate is asserted here.

- **E860** Cost-of-sales ownership is determined by the operating reconciliation (FACT and source-grounded
  correction, 2026-11-10; subsequent to the preserved E859 baseline).
  - **Source evidence.** In the Q3 AISC bytes registered in E859, Kibali's `Q3 2026` and `YTD Q3 2026` columns
    each have zero operating non-controlling interests at `L9`, between cost of sales and total cash costs.
    The nonzero `L16` adjustment is in the later sustaining-cost reconciliation. Both sheets' `A32` states the
    cost-of-sales rate on an attributable numerator and denominator. The same-release Mine Stats `QTD!A16`
    and `YTD!A16` print a 45% Kibali ownership share; that does not justify applying ownership a second time to
    an amount already attributable. Independent exact arithmetic over the printed half-unit intervals for
    `L5`, `L18` and `L19` admits the direct `1000*N/Q` rate on both sheets and excludes the `9/20`-scaled rate.
  - **Population before the change.** A separate displayed-value scan of all registered AISC workbooks,
    including hidden sheets, found exactly two columns with nonzero sustaining NCI and no nonzero operating
    NCI: those two Q3 Kibali columns. None of the historical 18-source snapshot's visible or hidden columns
    satisfies that condition. The E859 reader outputs and baseline roots remain unchanged records.
  - **Correction.** The cost-of-sales ledger, one-cell diagnostic and conditional footnote/member citations
    now use only NCI rows in the cost-of-sales-to-TCC block to decide whether ownership conversion is needed.
    Both operating and sustaining NCI cells remain cited. No share is added, no source label is changed, and
    no frozen Python reader is edited. A factor of `(1,1)` means use the numerator as printed; it is not a
    claim that Barrick owns 100% of the mine.
  - **Known-answer regression.**
    `xtask::public_report_contract::tests::test_cos_ownership_ignores_sustaining_only_nci` passed. Synthetic
    direct-basis cases cover a subject without a registered share and one whose confirmed share would be
    incorrectly applied twice. The operating-NCI control still requires its confirmed share and refuses when
    that share is missing; ledger, diagnostic and cited operands are checked together.
  - **Corrected real-file execution.** The product source was committed as
    `f9f6a33dd37b3c2bc439d5c75498c3e2bf061dd3`; the binary sha256 is
    `38ba1b3a6adeac4db6112b6b6e59a5f3a8b94ddd893f851c9d1afb2b5e6cdad5`. The 20-source registry was still
    pending admission at execution. The corrected Q3 run started at `2026-11-10T05:03:34.859727Z`, and the
    through-Q2 run at `2026-11-10T05:04:40.680617Z`; both exited 0 with empty stderr. The Q3 root is
    `a969738fca74d44e0907045d6603a82035784ada6fe50909ba579a698ddf025a`, anchor
    `anc_8f8541a968d889f9e055041cdcb75d5c`. Its 2,915 AISC instances are
    `(i, ii, iii, iv, v, np) = (2737, 3, 4, 101, 0, 70)`.
    Comparing all AISC instances by locator and family against E859 found exactly two state changes:
    `Barrick_Q3_2026_AISC.xlsx:Q3 2026!L19` and `Barrick_Q3_2026_AISC.xlsx:YTD Q3 2026!L19`, both (v) to (i).
    The full source census records and full Mine Stats ledger match E859's baseline. No unregistered header
    or table refusal appears. The original 18-source root remains exactly
    `0effa0b43ff122299e95b8d12cdfa57319b26a1f2a7a71fce4ea7367d0e2f264` with its original anchor and counts.
    The frozen Python AISC aggregator still reports E859's two refusals; agreement is not asserted for those
    two outcomes. Their correction rests on the separately stated source evidence and exact arithmetic above.

- **E861** First-registered AISC identity census through 2026Q2 (FACT, 2026-11-24, bd-504e.1).
  - The source registry is `registries/sources/barrick.toml` at revision
    `08b06594558d635e09efe5183b38a3d6b6ab7431`, SHA-256
    `050ea2536293e2a18425ae3286648d949fe4bc2123e75c45252b3896e73c5381`. All 18 workbook sizes and
    SHA-256 digests matched this registry before replay.
  - The unchanged independent aggregator `repro/barrick/first_vintage_aisc_census.py` from
    `50e9b467adf55cf4005adf06d5f3545f026ed4d6` reads displayed workbook values via the Python census, share
    and region readers. It found 34 visible AISC tables and 2,595 appearances across all releases.
    The all-release counts in state order `(i, ii, iii, iv, v, np)` are `(2436, 3, 4, 92, 0, 60)`.
    Grouping by subject, valid period and identity family gives 1,565 first-registered identities and no
    tied earliest releases. Region-map scope gives the same counts.

    | Family | i | ii | iii | iv | v | np | Total |
    | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
    | TCC footing | 306 | 0 | 1 | 0 | 0 | 6 | 313 |
    | AISC footing | 306 | 0 | 1 | 0 | 0 | 6 | 313 |
    | Cost of sales per ounce | 250 | 0 | 0 | 57 | 0 | 6 | 313 |
    | TCC per ounce | 307 | 0 | 0 | 0 | 0 | 6 | 313 |
    | AISC per ounce | 305 | 2 | 0 | 0 | 0 | 6 | 313 |
    | Total | 1474 | 2 | 2 | 57 | 0 | 30 | 1565 |

  - Kibali TCC at `Q2 2024!O11` and Porgera AISC at `Q2 2024!L18` each remain in state (iii) across their
    adjacent releases in `Barrick_Q3_2024_AISC.xlsx` and `Barrick_Q2_2025_AISC.xlsx`. The Rust test
    `xtask::public_consistency::tests::test_part3_real_aisc_dedup_and_persisted` also checks persistence,
    source digests and order independence. First-registered refers to this source registry's release
    window. The counts do not set a reliability threshold or attest to a complete publication history.

- **E862** AISC comparative-value census through 2026Q2 (FACT, 2026-11-24, bd-504e.2).
  - Replayed `python3 -I scripts/oracle/vintage_census.py <verified historical workbook directory>` on the
    eight AISC workbooks in E861. The unchanged OOXML reader last changed at
    `3a8ae10f561feff00e7fe7bae910df681cfcca2a`. It reads stored source cells from visible sheets and keys
    them by period, subject, line and occurrence. It found 5,819 keys, 2,980 with multiple vintages,
    3,722 later appearances and zero changed keys. The replay output SHA-256 was
    `ba0f58b6d4a28b22e94f22ccb2e682d8f24d236eb58f1258d2eb8383feb3d3f7`.
  - The Rust test `xtask::public_mine_stats_vintages::tests::real_aisc_vintages_match_independent_census`
    matches this denominator with 9,541 classified appearances and all 3,722 later appearances unchanged.
    For example, Pueblo Viejo's H1 2025 all-in sustaining cost appears at
    `Barrick_Q2_2025_AISC.xlsx:YTD Q2 2025!J18` and `Barrick_Q2_2026_AISC.xlsx:YTD Q2 2025!I17`.
    Moving a column preserves the series. The Rust comparison uses the displayed value. This census
    checks the registered-subject population and excludes supplemental company assertions.
  - Synthetic controls exercise disclosed and silent changes, token changes, conflicts, region boundaries
    and missing note coverage. Removing a verified note makes a comparable change silent. Region membership
    is bound by the source registry independently of disclosure coverage. Removing the note leaves different
    memberships incomparable, as tested by
    `xtask::public_mine_stats_vintages::tests::disclosure_preserves_region_exclusions_glyphs_and_reversions`.

- **E863** Mine Stats comparison against the independent T16 census (FACT and INFERENCE, 2026-11-24,
  bd-504e.3).
  - **Independent baseline.** W1 §5.1 T16 records 6,391 matching and nine changed comparatives from the
    ten Mine Stats workbooks in E861. W1 §3 excludes 30 changes of regional membership. W1 §6 names E474
    and W1-DR-09's eight changes, and records Porgera's printed share correction as W1-DR-01.
  - **Product replay.** `fmine assure public --issuer barrick --through 2026Q2 --json` emitted
    `.payload.issuer_consistency.mine_stats_vintages` under anchor
    `anc_81413afd2e7cfa34b7969c5fb4e35f85`, root
    `0effa0b43ff122299e95b8d12cdfa57319b26a1f2a7a71fce4ea7367d0e2f264`. The verified registry report
    classified 22,732 appearances, including 6,430 later comparisons. Counting cited later
    `items` by `against_first.state` and `reason` gives the following reconciliation with T16.

    | Later comparison | Count |
    | --- | ---: |
    | Unchanged | 6,310 |
    | Changed without an applicable registered note, six tokens and three values | 9 |
    | Conflict, registered ownership basis correction | 20 |
    | Not comparable, display refused | 61 |
    | Not comparable, region membership changed | 30 |
    | Total | 6,430 |

  - **Difference in classification.** The 81 additional display and ownership findings account for the
    gap from W1's 6,391 matches. The report emits each pair's locator, SHA-256 and reason. Examples are
    Porgera `Barrick_Q2_2024_Mine_Stats.xlsx:QTD!C15` against `Barrick_Q2_2025_Mine_Stats.xlsx:QTD!J14`,
    and the display refusal at `Barrick_Q1_2024_Mine_Stats.xlsx:Minestats1!B8` against
    `Barrick_Q1_2025_Mine_Stats.xlsx:Minestats1!C8`.
  - **Regression.** `xtask::public_mine_stats_vintages::tests::real_mine_stats_vintages_keep_e474_and_basis_conflicts`
    checks the six T16 vintage denominators, all nine changed source locations, 30 cited E461 regional
    exclusions and W1-DR-01. The disclosure negative control records the rule described in E862.

- **E864** Quarter-admission rehearsal and failure controls (FACT, 2026-11-25 UTC, bd-s9j3.2).
  - A live dry run fetched the two registered Q2 2026 URLs. The emitted source rows matched the 2026Q2 registry
    in E861 field for field apart from retrieval time and URL basis. Both retained the registered publication
    evidence. `xtask::tests::test_candidate_row_parses_under_toml_subset` passed on a separate candidate
    appended to a copy of the registry.
  - The unchanged Python reader over the 18 verified historical workbooks reproduced E820's 101 visible and
    six hidden sheets, 30,388 numeric cells, 3,952 placeholders, 1,092 formula errors and 6,537 text cells.
    The independent stored-value census reproduced E822's `(2120, 3, 4, 17, 391, 60)` in state order
    `(i, ii, iii, iv, v, np)`. The displayed-value seal records `(2132, 3, 4, 17, 379, 60)` after E838's
    change to read the presentation of the 12 E823 cells.
  - The local known-file Q3 rehearsal used the 20 verified registered workbooks and the native debug binary
    from the Rust sources at `ebee6a6`, SHA-256
    `54c5ad4d76a5d843eac82fb51432e9d1e7c435b81a9903289f1cd2b2dbd5e212`. The independent oracle seal
    `33f7b4daaa8cac370261c91337dd4b79552b444e558c4ee05f42e756e5ffd65e` at
    `2026-11-25T03:13:32.909284Z` preceded the bounded and all-source invocations. Both exited 0.
    The two Q3 files matched the sealed workbook hashes and extraction censuses, including numeric-cell
    digests over 2,246 Mine Stats cells and 1,088 AISC cells. The bounded root
    `0effa0b43ff122299e95b8d12cdfa57319b26a1f2a7a71fce4ea7367d0e2f264` and full root
    `a969738fca74d44e0907045d6603a82035784ada6fe50909ba579a698ddf025a` matched the recorded E860 roots.
  - The offline controls in `scripts/test_register_vintage.sh` exposed successful exits with a mismatched
    census, a different workbook hash, a wrong historical bound or a failing child process before the fix.
    The corrected runner returns nonzero in all four cases and preserves the receipts of an earlier run.
    The local Q3 replay exercises the known-file tooling. The E854 binary's separate Q3 schema refusal and
    the prospective Q4 blind measurement remain distinct from this replay.

- **E865** Publication evidence for the FY2026 forecast inputs (FACT and INFERENCE, 2026-11-25 UTC, bd-0545.3.1).
  - The issuer's [Quarterly Reports index](https://www.barrick.com/English/investors/quarterly-reports/default.aspx)
    supplies the `GetFinancialReportList` feed used in E859. Each of the 11 required Mine Stats workbook URLs
    appears exactly once under a dated report. The 2024, 2025 and 2026 feed-response SHA-256 digests are
    `e11e75dc2381063565eddfa9dbe9e9d0254812ef6d6266c820b998abe80a94f8`,
    `289b014c1ecd8ebe172a596caad37f4cce89ea0f18a387b72cce42c1a3cf0e7a` and
    `97e44646aa0929ff8f9bbe346d2a7b23fe548d2130a9a1e045253ddaabd1fab0`.
  - The directory and original release selectors were unchanged. All 11 local workbook sizes and SHA-256
    digests matched the existing registry. Nine rows now record the publication day inferred from the dated
    listing and cite the feed's report and document IDs. The two existing dates agree with the feed.
    The original retrieval bounds still govern availability of these exact registered bytes.
  - The documented `pooled-quarterly-ratio-empirical-v1` draft at the `2026-11-10T23:59:59Z` cut returns all
    22 live site and target forecasts and 11 dated inputs. Its CSV, exact forecasts, pools, source Claims
    and availability bounds equal the earlier undated-input run. The candidate receipt includes the new
    source metadata and changes to `f65c7ca92ecc0f64b4397f2296e3d1dc0e1876ae5604004df12765218fbb359a`.
    The CSV SHA-256 is `d7f0ae92f7932e4d99ec76a08c05a01f0feb9cef83d7179083077feb06b01453`.
    Both E860 assurance roots and anchors match, and both existing rules RFC 3161 proofs verify.
  - The unsigned manifest represents the shared retrieval window by its recorded upper endpoint,
    `2026-10-29T03:36:24Z`, as the manifest requires a whole-second UTC value. The candidate retains the
    full recorded window. The record has no author or contact declaration and the hash command refuses
    issuance at that boundary. The rules proofs predate the candidate and apply to the rules alone.

- **E866** Historical AISC cross-vintage ledger census (FACT, 2026-11-25 UTC, bd-prmn.7).
  - The unchanged `scripts/oracle/vintage_census.py` yields the E862 subject columns and earliest-to-later
    source pairs from the verified 18-workbook epoch. Read the displayed cells using
    `scripts/oracle/formats.py`. A format's dash for a stored zero preserves the numeric zero unless
    the registered site-period status makes it Nil. The 3,722 E862 pairs produce 3,616 numeric
    agreements and 106 nonnumeric exclusions. Every exclusion is an E818 Loulo-Gounkoto zero
    in 2025 (36 Q1, 36 Q2, 17 H1 and 17 Q3).
  - In the same independently located subject columns, reading the separately printed
    all-in sustaining cost per ounce on a co-product basis adds 359 appearances across 249 series.
    The 110 later pairs produce 108 numeric agreements and two nonnumeric exclusions. Both
    populations agree item for item by first and later locator with the E864 assurance receipt at
    root `0effa0b43ff122299e95b8d12cdfa57319b26a1f2a7a71fce4ea7367d0e2f264`.
  - Every AISC and Mine Stats ledger source reference in that receipt names a Claim and matches
    the workbook's registered SHA-256. E474 at `Q1_2024:QTD!G23` and `Q1_2025:QTD!N22` is
    reconstructed (ii). All 20 Porgera basis conflicts are (iii). The 30 E461 region exclusions
    and six token changes carry no numeric state. These are named Mine Stats checks. Independent
    reconstruction of all Mine Stats source pairs remains open.

- **E867** Independent cross-vintage ledger census through 2026Q3 (FACT, 2026-11-25 UTC, bd-prmn.7).
  - Ran the original W1 openpyxl extractor (`scripts/oracle/mine_stats_extract3.py`, openpyxl 3.1.5)
    on the 10 registered Mine Stats workbooks through Q2 and again on all 11 through Q3. The reads
    returned 22,732 and 25,348 rows. `scripts/oracle/mine_stats_vintage_census.py` independently
    groups the source rows, applies the evidenced W1 copper label correction and compares earliest
    and later locators. It checks registered workbook bytes, both receipt citations, exact displayed
    decimals, token classes, dispositions and totals. The receipt does not supply the expected pairs.
  - At E864's Q2 root, all 6,430 pairs matched: 5,417 (i), three reconstructed (ii), 20 (iii), and
    990 exclusions (899 nonnumeric, 61 display refusals and 30 E461 region-map cases). Six of the
    nonnumeric pairs changed token class. At E864's Q3 root, all 7,670 matched: 6,450 (i), four
    reconstructed (ii), 20 (iii), and 1,196 exclusions (1,083 nonnumeric, 71 display refusals and
    42 E461 region-map cases). Seven nonnumeric pairs changed token class. Neither run had a
    missing or extra pair, stated explanation, glyph-only change or mismatched disposition.
  - The added numeric revision is North Mara's 2025Q3 underground mining cost per tonne:
    `Barrick_Q3_2025_Mine_Stats.xlsx:Minestats3!H11` reads 52.23 and
    `Barrick_Q3_2026_Mine_Stats.xlsx:Minestats2!I11` reads 55.23. The added token change is
    Loulo-Gounkoto's 2025Q3 strip ratio, blank at `Barrick_Q3_2025_Mine_Stats.xlsx:Minestats3!B8`,
    dash at `Barrick_Q3_2026_Mine_Stats.xlsx:Minestats2!C8`. The coexisting assertions do not
    establish which reading is correct.
  - Extended the E866 AISC method to all nine registered AISC workbooks. The unchanged OOXML
    reader identified 4,388 pairs. The separately located co-product row added the same 110 pairs
    as in E866. All 4,498 pairs matched the Q3 receipt by both source locators, including 4,357
    numeric agreements and 141 nonnumeric exclusions. E866's Kibali and Pueblo Viejo states persist.
  - The through-Q2 within-vintage AISC ledger matches the prior E822-lineage receipt per family:
    2,595 instances; (i) 2,436, (ii) 3, (iii) 4, (iv) 92, (v) 0 and 60 not published.
    Changing a source digest, removing one pair, changing one state or inflating the comparison total
    caused the census to fail in all four controls. These are known-file parity checks. The broader
    M0 acceptance and prospective Q4 blind-layout run remain open.

- **E868** Registered workbook Claim conformance (FACT, 2026-11-25 UTC, bd-a28f).
  - Checked the public assurance Claim index against every E867 independently extracted Mine Stats
    locator. Through Q2, all 22,732 Claims and 26,120 AISC operand references matched. Through Q3,
    all 25,348 Claims and 29,142 AISC operand references matched. Both receipts have unique
    Claim IDs and locators. The Mine Stats comparison covers subject (including the registered E457
    alias), release, valid period, registered source hash, required comparison keys and typed values.
    Numeric values match the independent stored-value read. Text placeholders retain their tokens;
    the seven Hemlo and Tongon recovery zeros retain their zero token and `disposed` reason.
  - The Q3 Mine Stats totals are 20,925 numbers, 3,007 not applicable, 1,410 Nil and six missing.
    The separately checked AISC operand references match the Claim ID, locator and registered hash.
    A Q2 receipt that changed Tongon's disposed zero to a number failed, as did a receipt with
    an unbound AISC operand. E867's publisher assertions and evidence boundaries apply.

- **E869** Same-release sold-ounce and cost-of-sales basis (FACT, 2026-11-25 UTC, bd-504e).
  - An independent openpyxl scan of the nine original-quarter AISC sheets found the attributable
    sold-ounce headings and the explicit attributable-numerator cost-of-sales footnotes. The W1
    Mine Stats extraction independently found both rows, the attributable sold header and the
    printed site shares for Kibali, Porgera and Veladero. The format reader matched all 54 displayed
    pairs. Porgera's two 2024Q3 comparisons retain the W1-DR-01 share conflict and stay unavailable.
  - The native assurance replay moved 46 of 736 comparisons from unavailable to equal through Q2
    and 52 of 804 through Q3. All newly admitted pairs matched the independent locators and
    displayed values. The Q3 split is 440 equal, 12 not published and 352 unavailable.
    Kibali's 2026Q3 AISC workbook `Q3 2026!L18` and Mine Stats `QTD!D16` both show 93 koz sold.
    Their cost rates at `L19` and `E16` both show $1,555/oz, with the AISC basis statement at
    `Q3 2026!A32`. All 26 newly resolved cost-rate pairs retain this kind of footnote citation.
  - All other comparison rows, both source Claims in every changed row, the cross-vintage ledger,
    and the E864 assurance roots and anchors agreed with the prior receipts. The workbook
    comparison projects the existing typed Claims and has its own digest. Synthetic controls
    with missing CoS language and a 100%-basis sold header refused their respective comparisons.
    The census covers the 54 named gold workbook pairs and leaves the complete T18 census open.

- **E870** Typed citation validation for same-release workbook comparisons (FACT, 2026-11-25 UTC, bd-sjrh.2).
  - The pre-change assurance validator accepted a copied Mine Stats Claim whose locator had been
    changed, a changed displayed difference, and edited basis text in a workbook-comparison row.
    `assurance_refuses_corrupted_workbook_claims_differences_and_basis_citations` reproduced the gap before the
    fix. The corrected validator refuses with `FMINE-REF-208` and names the offending field paths.
    The regression also checks that a changed confirmed share refuses.
  - Both assertion arrays must match canonical source Claims for the displayed subject, metric and
    original quarter. The confirmed share must match the Mine Stats Claim. The basis text must
    match its cited cell in one of the row's source workbooks with the correct release and hash.
    The existing exact comparison rule recomputes the finding and its difference from the inputs.
  - The Q2 and Q3 registered native runs each returned exit zero. Their complete JSON payloads
    match the E869 runs, covering all 736 and 804 same-release comparison rows, respectively.
    The Q3 Markdown is byte-identical, with SHA-256
    `c69c25c96498d603b1ebd7ba796535f58305cecf5629733d90f01720418ca2ac`.
    This covers the typed comparison before assurance rendering. The all-verb numeric validator
    and verification of the complete T18 census remain open.

- **E871** Historical live-dependency replay through 2026Q2 (FACT, 2026-11-25 UTC, bd-r7lp).
  - Ran the existing 18-workbook file controls. All 54 cases refused, naming only the affected
    workbook. Absence returned `FMINE-REF-506`. Empty and foreign workbooks returned `FMINE-REF-505`.
    All 56 anchor mutations in the eight release-quarter AISC sheets caused a table refusal.
  - In the existing one-leaf-per-instance frame, the optimized real run selected 2,595 leaves.
    It passed 2,492 and failed zero. The remaining 103 selections were skipped because another
    nonzero NCI line remained decisive. The deliberate Kibali O11 literal was caught and its
    honest control passed.
  - The synthetic run passed 12 tests, with 335 leaf perturbation passes, zero failures, and
    26 explicit skips over 55 current instances. The separate byte-level control matched the
    parsed-cell results. The existing release-mode label run supplies the 56-control result.
  - The four real-corpus tests affected by the bounded-reader fix (`740fc70`) also passed.
    The CI gate verdict and decisive perturbations for the skipped real instances remain open.

- **E872** Decisive live-dependency sample through 2026Q2 (FACT, 2026-11-25 UTC, bd-r7lp).
  - The exact release-mode `public_report_contract` test
    `tests::live_dependency::barrick_live_leaves_one_per_instance` passed on the registered workbooks.
    It attempted one perturbation in each of 2,595 instances, with 2,595 passes, zero failures and
    zero skips. The changed input affected the expected value or state and moved the root each time.
  - The sampler kept every planned modulo choice. The 103 skipped NCI choices in E871 were replaced by
    label perturbations for the same instances, selected before observing the mutation results.
    There were 2,555 perturbations in eight AISC workbooks and 40 in eight Mine Stats workbooks.
    Counts by release (AISC / Mine Stats) were 2024Q3 420 / 5, 2024Q4 335 / 5, 2025Q1 250 / 5,
    2025Q2 419 / 6, 2025Q3 345 / 5, 2025Q4 276 / 4, 2026Q1 196 / 4 and 2026Q2 314 / 6.
    The separate 54 file and 56 anchor controls retain their E871 denominators.
  - The synthetic regressions `test_leaf_sample_falls_back_to_first_planned_mutation` and
    `test_leaf_sample_preserves_failed_original_selection` passed. They retain a skip when no operand
    has a plan and catch the seeded literal without retrying another operand. This is sampled proof for
    visible Q2-bounded instances. The all-leaf obligations and hosted verdict remain open.

- **E873** Paired public assurance roots through 2026Q2 and 2026Q3 (FACT, 2026-11-25 UTC, bd-s4oy.3).
  - Native arm64 macOS `fmine assure public --issuer barrick --through <quarter> --json` runs exited zero.
    Q2 returned `0effa0b43ff122299e95b8d12cdfa57319b26a1f2a7a71fce4ea7367d0e2f264` and Q3
    returned `a969738fca74d44e0907045d6603a82035784ada6fe50909ba579a698ddf025a`.
    Both anchor IDs and certificates equal the pins for their respective epochs in `repro/barrick/expected.toml`.
  - The reproduction job writes `root` and `root_q3`. Its paired comparison predicate accepts both
    matching roots and rejected each local negative control (wrong Q2, wrong Q3 and missing Q3).
    Bash syntax, ShellCheck and Actionlint passed. The Linux namespace step remains on Linux, and
    macOS runs the registered-workbook stages. The hosted Ubuntu/macOS comparison is still due.

- **E874** Runtime citation checks for rendered ledger exceptions (FACT, 2026-11-25 UTC, bd-sjrh.2).
  - The previous typed validator accepted a changed hidden-sheet total and a divergent visible
    footing certificate. `hidden_exception_operands_must_match_the_loaded_sheet` and
    `rendered_footing_certificate_must_match_its_calculation_and_operands` reproduced both cases.
  - The existing validator now resolves operands of rendered hidden exceptions and checks their
    cached arithmetic. In both scopes the printed total, component sum, residual, cell references
    and first sign-flip witness must agree with the checked calculation and its operands. Each
    planted mutation now refuses with `FMINE-REF-208` at the relevant exception path.
  - All 13 citation tests passed. Native CLI JSON was byte-identical to the E873 receipts for both
    source epochs. Each run included 19 hidden exceptions and five footing discrepancy certificates
    (four visible, one hidden). The pinned anchors and state roots matched. The universal CLI
    citation coverage gate remains open.

- **E875** World Gold Council, November 2018 *Guidance Note on Non-GAAP Metrics* (FACT, retrieved
  2026-11-26 UTC, BD-061/138). PDF SHA-256 `75954a4140f67ba2bb97cd58fefa2469f4e8c2b350af08cb97cf6dc6861d7d4e`.
  The direct PDF resolves the retrieval gap in E853.
  [World Gold Council PDF](https://www.gold.org/sites/default/files/downloads/2018-11/2018-updated-guidance-note.pdf)
  - Page 1 line (k) groups secondary-metal credits. Line (s) is the sustaining lease cost in AISC.
    Lines (u)–(x) and (cc) extend AISC to AIC with non-current-operation costs and non-sustaining
    leases. FAQ 19 includes the cash principal and financing components of qualifying leases.
  - Note 3 and FAQs 6–10 describe initial development, existing-operation projects and extensions.
    The project case studies on pp.10–11 give Mine D's prior and expanded 100 and 150 koz production,
    Mine H's 18-month development and seven-year ore phase, and Mine I's initial 5 Mtpa plant and
    later 8 Mtpa capacity. Where a case omits cash timing or a precise comparison input, the cost
    worksheet tests identify their additional premises explicitly. The test dollar amounts are invented.

- **E876** Orvana, Taguas Heap Leach Project assessment, effective 2021-12-29 and filed 2022-02-11
  (FACT, verified 2026-11-26 UTC, BD-350.S4). PDF SHA-256
  `74ef05e198a0b08ac6aecf8369546d69808b72d06fc5560a2ce829f88822ae7d`.
  [Issuer-hosted PDF](https://s2.q4cdn.com/372236871/files/doc_downloads/2022/04/Preliminary-Economic-Assessment-NI-43-101-Technical-Report-on-the-Taguas-Heap-Leach-Project-San-Juan-Argentina-%E2%80%93-December-29-2021.pdf)
  [Issuer filing notice](https://www.orvana.com/English/news/news-details/2022/ORVANA-REPORTS-Q1-FY2022-RESULTS-AND-ANNOUNCES-FILING-OF-PEA-NI-43-101-REPORT-FOR-TAGUAS/default.aspx)
  - PDF p.244, Table 22-2 (printed p.22-4) reports pre-tax NPV of US$104M at 8%. PDF p.245,
    Table 22-3 (printed p.22-5) supplies 13 yearly values. Use the final pre-tax row after
    royalties and salvage. Printed US$ thousands convert to US$ millions exactly.
  - INFERENCE. Fraction arithmetic gives US$112.0193078M at exponents 0–12 and US$103.7215813M
    at exponents 1–13. The latter end-year candidate intersects the reported NPV rounding
    interval [103.5, 104.5] under the printed annual step of US$0.001M. The three unshifted
    timing conventions and the two shifted mid-year candidates do not match. This is an
    inference from the cited arithmetic. The publisher's model and spreadsheet are separate evidence.

- **E877** Barrick public-lane same-quarter YoY AISC waterfall census over the registered 20-workbook
  corpus (`2024Q1`–`2026Q3`) via `repro/barrick/waterfall_census.py` and `xtask::public_waterfall`
  (FACT, verified 2026-12-09 UTC, BD-333.S3).
  - Independent Python census (`repro/barrick/waterfall_census.py`, verifying all 20 registered
    workbook SHA-256 digests in `registries/sources/barrick.toml`) and Rust `fmine-public::waterfall`
    (`test:xtask::public_waterfall::barrick_waterfall_counts_and_north_mara_match_independent_census`,
    31/31 PASS) agree on every pair classification, exact rate/gap value, fallback effect, LMDI bar,
    rounding enclosure, and sign flag (`0` unclassified pairs).
  - **20-workbook (`2024Q1`–`2026Q3`) counts:** `98` gold-site YoY pairs (`49` LMDI, `5` signed
    Veladero `additive_fallback` for `"R not published"`, `44` refused; `64` pairs with both
    first-published AISC tables); `83/294` LMDI bars `sign_not_determined`. Excluded by scope: `21`
    copper pairs (`7` Jabal Sayid, `7` Lumwana, `7` Zaldívar) and `7` copper aggregate pairs (`Total
    Copper`), plus regional/company exclusions in full assurance inventory. (Through 18-workbook
    `2026Q2`: `84` gold-site pairs = `40` LMDI, `4` Veladero fallback, `40` refused; `70/240`
    indeterminate signs.)
  - **North Mara `2025Q2 → 2026Q2` known answer:** printed AISC delta `2,577 − 1,292 = 1,285`
    splits exactly into LMDI bar sum `45640/37` (`1,233.5135…`) + printed-rate gap `1905/37`
    (`51.4865…`). In-memory `+10%` grade control (`1.80 → 1.98 g/t`, `Minestats3!H18`) shifts the
    grade bar by `−174.21850713853705…` USD/oz and the balance bar `B` by `+174.21850713853705…`
    USD/oz (`closure_error = 0`, `non_identifying = true`).
  - **Comparison to E699 (`26/127` non-factorable, `72/606` sign indeterminate):** E699's historical
    row manifest is unavailable; differences reflect current first-published-only vintage discipline
    (`2024Q1`/`2024Q2` lack original AISC workbooks), copper/aggregate exclusions, strict
    same-release selected-operand consistency and ownership guards, and conservative `k/2` interval
    bounds. No figures were tuned to match E699.

- **E878** Original-release gold-site AISC changes after the E860 cost-of-sales correction
  (FACT, 2026-12-16 UTC, BD-333.S3, bd-kr93.4). `tests/e2e/m0_public.sh --issuer barrick --through 2026Q3`
  checked the 20 files and SHA-256 values in `registries/sources/barrick.toml`. Two runs gave identical bytes.
  - Explicit Q3 cutoff: anchor `anc_d22409f6582f4c2124d8936a135cd8ac`,
    state root `fa0d47067f89a851c28947f2d5b123f14eabce1bc7acbf9371520368d2114c43`.
    The expanding run without a cutoff gave anchor `anc_1282186d05d053b54a81058ef97160d7`,
    state root `c3189fbfe470affbb08db68234fcbd13bc81777d58f7a2afaf48fa4f10d8df4f`.
    Both used executable SHA-256 `98931a0a6ef80b73e068da7fcef3c7610fa7fee46c2aebce2a9f3951d8e93ed6`.
  - `repro/barrick/check_assurance.py` independently checked all 98 gold pairs against the original
    workbooks. There were 50 LMDI, 5 additive (Veladero, unavailable recovery), 43 refused and 0
    unclassified. Rounding included zero for 85/300 LMDI effects and 27/40 additive effects. The gold
    denominator excludes 21 copper, 16 regional and 14 company pairs. All seven Zaldívar pairs in the
    receipt refused with `FMINE-REF-105`. E877's scope differences from E699 still apply.
  - INFERENCE. Exactly one classification differs from E877. Kibali `2025Q3 → 2026Q3` now admits LMDI.
    E860 distinguishes operating L9 from sustaining L16 in `Barrick_Q3_2026_AISC.xlsx:Q3 2026`. Using
    `Barrick_Q3_2025_AISC.xlsx:Q3 2025!M18,M19,M23` and `Barrick_Q3_2026_AISC.xlsx:Q3 2026!L17,L18,L21`
    gives recomputed rates 9000/7 and 133000/93 USD/oz. The printed-rate gap changes by −256/651 USD/oz.
    The tonnes and balance ranges include zero. The historical standalone E877 census is unchanged.
