# CONTRACT.md — `fmine-gen`

## 1. Purpose
Testpit T-layer synthetic-truth world generator and sealed scoring harness (`BD-127`, plan §33.3, `GOAL-025`, `GATE-GEN-01`):
- `seal`: compile-time and runtime sealed ground-truth envelope (`SealedTruth<T>`, `SealKey`, `SealError`) whose inner truth field and key constructor are inaccessible outside the scoring harness;
- `worlds`: deterministic `Philox4x32-10` synthetic mine world generators (`OpenPitAuConfig`, `OpenPitAuObservations`, `OpenPitAuTruth`, `WorldCondition` covering `CorrectlySpecified`, `Misspecified`, and `IdentifiabilityProbe` regimes);
- `harness`: `ScoringHarness` that mints the sole `SealKey`, hands engines ONLY observations, and opens the seal exclusively during post-hoc scoring to measure bias recovery, RMSE, and nominal interval coverage.

- **Crate:** `fmine-gen`
- **Layer:** T
- **Subsystem:** Testpit
- **LOC budget:** 20,000 planned / 23,000 ceiling
- **Allowed Module Families:** `["seal", "worlds", "harness", "geology", "cu_au_world", "biases", "drillholes", "dispatch", "district", "mill_balance", "fa_book", "metamorphic", "plant_twin", "pilot_power", "pilot_card", "origin_coverage", "review", "det_families", "sbc", "junior", "jv_mirror", "company_walls", "b6_brenner"]`

## 2. Inputs
- Deterministic `seed_root: u64`, `WorldCondition` (`CorrectlySpecified`, `Misspecified`, `IdentifiabilityProbe`), and world configuration (`OpenPitAuConfig`).
- Engine predictions (`OpenPitAuPrediction`) submitted to `ScoringHarness::score_open_pit_au`.
- **DESIGN (BD-356.S4).** `load_north_mara_public_inputs` uses the registered public workbook loader to bind each
  release's own three-month North Mara values to cell locators and file hashes. The workbook's fractional recovery
  becomes percentage points. The QTD column labelled 100% supplies production. Ore tonnes retain the cited 84% basis
  (E109) and are scaled to 100% for the twin. AISC retains its cited USD/oz basis as context. Missing and ambiguous
  quarters refuse. The twin builder requires all four operating series for every target.
- Dependencies: `fmine-core`, `fmine-units`, `fmine-evidence`, `fmine-claim` (`T → S0`, zero external crates). Excluded from all production closures by `xtask check-oracle` (`GATE-ORACLE-01`).

## 3. Outputs
- Separated `(OpenPitAuObservations, SealedTruth<OpenPitAuTruth>)` pairs and `ScoreCard` receipts (`coverage_80`, `bias_errors`, `truth_commitment`, `all_intervals_finite`).
- Outputs are explicitly synthetic and never enter production authority ledgers (`INV-006`).

## 4. Invariants
- **GATE-GEN-01 (sealed truth isolation):** `SealedTruth<T>` exposes no public field or unkeyed getter for its inner truth (`compile_fail,E0616` doctest), and `SealKey` cannot be constructed outside `fmine-gen` (`compile_fail,E0451` doctest). Opening a seal with another harness's `SealKey` refuses with `SealError::InvalidKey`.
- **GATE-ORACLE-01:** `fmine-gen` is listed in `xtask::oracle::ORACLE_CRATES`; any production crate linking `fmine-gen` fails `xtask check-all`.
- **Reproducibility:** identical `(seed_root, config, condition)` produces bit-identical observations and `truth_commitment` SHA-256 digests across runs (`test_sealed_truth_isolation_and_deterministic_replay`).
- **Known-answer recovery:** on `OpenPitAuWorld`, a bias-aware estimator recovers injected resource-model, dilution, and moisture biases with calibrated interval coverage (`test_scoring_harness_recovers_seeded_biases_and_coverage`).

## 5. Refusals
- `SealError::InvalidKey` → `FMINE-REF-301` (unauthorized seal opening attempt).
- `GenError::InvalidConfig` → `FMINE-REF-109` (non-positive periods/blocks, invalid bias bounds, or non-finite parameters).
- `GenError::NonIdentifiableProbe` → `FMINE-REF-104` (confounded bias pairs in `IdentifiabilityProbe` mode must refuse separation rather than emit a fabricated split).

## 6. Determinism class
`BitwisePortable` (plan §29.2): all random draws come exclusively from `fmine_core::rand::PhiloxStream` keyed by 6-tuple `RngKey` and `fmine_core::det::{exp, norm_ppf, sqrt}`, never wall clocks, OS randomness, or std transcendentals.

## 7. Evidence class of outputs
Synthetic only (`EvidenceClass::ModelledUncalibrated` / synthetic test harness); never measured or operational evidence (`INV-006`).

## 8. Validity domain
- Synthetic worlds are for known-answer, coverage, misspecification, and identifiability testing; synthetic recovery never proves a real deposit behaves like the generator (`AGENTS.md` Four Claims).

## 9. Oracles
- Ground truth sealed inside `SealedTruth<T>` and verified by `ScoringHarness` known-answer, coverage, and wrong-key refusal tests in `seal.rs`, `worlds.rs`, and `harness.rs`.

## 10. Known gaps
- Additional synthetic worlds (underground stoping, heap leach, synthetic district point process `BD-135`, multi-site company) build on this framework in subsequent WP-07 beads.

## 11. Public API
- `GenError`
- `seal::{SealError, SealKey, SealedTruth}`
- `worlds::{WorldCondition, MisspecKind, BiasVector, OpenPitAuConfig, PeriodObservation, OpenPitAuObservations, PeriodTruth, OpenPitAuTruth}`
- `harness::{ScoringHarness, IntervalPrediction, OpenPitAuPrediction, ScoreCard}`
- `geology::{AuDomain, DomainSpec, OpenPitAuGeologySpec, GeologyBlock, DomainStats, GradeTonnagePoint, OpenPitAuGeologyTruth}` (`BD-128`)
- `cu_au_world::{CuAuDomain, CuAuDomainSpec, ConcentrateCustodyTerms, CuAuFlotationSpec, CuAuBlockTruth, CuAuDomainStats, CuAuFlotationTruth}` (`BD-129`)
- `biases::{BiasFamily, BiasRegistryEntry, BiasRegistry, SeededBiasProfile, TrueOreLot, BiasedLotObservation, parse_bias_registry, apply_seeded_biases}` (`BD-130`)
- `drillholes::{DrillholeCampaignConfig, DrillholeCollar, CampaignManifestSummary, generate_collar, generate_interval_chunk, stream_campaign_summary}` (`BD-131`, `10^5` holes / `10^7` intervals)
- `dispatch::{DispatchDestination, DispatchConfig, TruckLoadRecord, DestinationRollup, DispatchCampaign, generate_dispatch_campaign}` (`BD-132`)
- `mill_balance::{MillBalanceConfig, MillPeriodObservation, MillBalanceObservations, MillPeriodTruth, MillBalanceTruth, two_product_balance}` (`BD-133`)
- `fa_book::{MiningAccount, EntrySide, PostingLine, JournalEntry, LocalAccountingBook, generate_synthetic_mining_book}` (`BD-134`)
- `metamorphic::{LotSpec, assert_split_merge_lot_invariance, canonical_set_digest, assert_permutation_digest_invariance, assert_exact_statutory_unit_roundtrips}` (`BD-143`)
- `plant_twin::{SYNTHETIC_PUBLIC_LABEL, TwinAxes, AxisRanges, SegmentBoundary, CandidateFileCostRow, PilotTwinRegistrySpec, CitedPoint, CitedSeries, QuarterAgg, DailyMicroPoint, PlantTwin, TwinFamily, parse_pilot_twins_registry}` (`BD-356.S1`, `registries/pilot_twins.toml`)
- `pilot_power::{AttributionCause, LinearBiasObs, TwoBiasPosterior, TwinCausePower, PowerEnvelope, FileLabel, LabelledCandidateFile, solve_two_bias_posterior, reject_personal_data_files, subset_identifiability_rank, estimate_twin_cause_power, estimate_power_envelope, render_power_table, greedy_select_for_twin, label_candidate_files}` (`BD-356.S2`)
- `pilot_card::{EARLY_KILL_ALTERNATE_SITES, FrozenArtifactKind, FrozenArtifact, ArtifactLedger, FindingDefinition, AnalysisPlan, FileRow, EarlyKillOutcome, PilotProtocolCard, compute_inputs_digest, compute_card_digest, evaluate_early_kill, build_pilot_protocol_card, north_mara::{NORTH_MARA_SITE, NORTH_MARA_EARLY_KILL_ALTERNATE, NORTH_MARA_OWNERSHIP_PCT, NORTH_MARA_MECHANISM, TANZANIA_RESIDENCY_STATEMENT, GradeLedAxes, GradeLedAxisRanges, GradeLedCause, GradeLedRegistrySpec, NorthMaraQuarterTarget, NorthMaraQuarterAgg, NorthMaraDailyMicroPoint, NorthMaraTwin, NorthMaraTwinFamily, ImpliedShareProbe, AttributableShareConflict, GradeLedPowerEnvelope, GradeLedFileRow, NorthMaraPilotCard, parse_north_mara_registry, check_attributable_share_conflicts, estimate_grade_led_power_envelope, label_grade_led_candidate_files, evaluate_grade_led_early_kill, build_north_mara_pilot_card}}` (`BD-356.S3`, `BD-356.S4`)
- `origin_coverage::{OriginCoverageReport, dense_cholesky_batch_gls, run_origin_coverage_experiment}` (`BD-352`, sealed-truth 500-replicate coverage proof & `fmine_numerics::cholesky_solve` cross-check)
- `review::{MAX_EXACT_CLOPPER_PEARSON_N, REVIEW_PACKET_MANIFEST, SeedClass, ReviewKey, PacketKind, PacketManifest, SaltedItem, RealRecordCopy, PacketItem, RealRecordInput, SeedRequest, ReviewPacket, clopper_pearson, commit, verify, generate_os_nonce, parse_seed_class, build_packet, build_packet_with_log, write_packet_dir}` (`BD-357.S1`, `BD-357.S2`)
- `det_families::{FamilyDigest, evaluate_all_bitwise_portable_families}` (`BD-141`, 18 `BitwisePortable` families pinned in `fixtures/det/bitwise_portable_families.txt`)
- `sbc::{MAX_SBC_REPLICATES, MAX_SBC_POSTERIOR_DRAWS, MAX_SBC_BINS, SbcConfig, SbcReplicate, SbcCoverageRow, SbcDiagnosis, SbcReport, NormalNormalControl, GammaPoissonControl, BetaBinomialControl, chi_square_sf, clopper_pearson_interval, evaluate_sbc_replicates, run_sbc, sample_gamma, sample_beta, sample_poisson, sample_binomial}` (`BD-144`, Talts et al. 2018 SBC rank-histogram & empirical-coverage harness)
- `junior::{SYNTHETIC_JUNIOR_LABEL, JuniorSeedClass, JuniorCampaignConfig, JuniorReleasePacket, JuniorWorldTruth, JuniorAuditOutput, ClassDetectionStats, HoleGapHypothesisScore, JuniorCampaignScorecard, JuniorScoringHarness}` (`BD-350.S5`, sealed-truth synthetic junior drill-release campaign generator & 90% Clopper–Pearson detector scorer)
- `jv_mirror::{SYNTHETIC_JV_MIRROR_LABEL, JvMisreport, JvWorldConfig, JvWorldTruth, JvPeriodObservations, JvCheckerInput, JvPowerPoint, JvCleanSummary, JvRecoverySummary, guaranteed_detection_size, generate_jv_world, check_period_production, check_period_cost_bridge, recover_implied_share_ratio, bound_contains, run_clean_jv_campaign, run_misreport_power_study}` (`BD-346.S6`, sealed-truth synthetic JV partner mirror generator, 10,000-pair clean zero-conflict campaign, misreport power curve with MC SE, INFERENCE guaranteed-detection size, and share/layer recovery)
- `company_walls::{SYNTHETIC_COMPANY_LABEL, CompanySiteSpec, CompanyRecordKind, CompanyRecordPayload, CompanyPrincipalRole, CompiledPrincipalFixture, MultiSiteCompanyConfig, MultiSiteCompanyWorld, WallQueryProbeKind, CrossWallQueryPair, generate_multi_site_company_world, generate_cross_wall_query_pairs}` (`BD-135`, synthetic multi-site mining group with JV venture walls, MNPI walls, monotone-taint derived composites, and deterministic cross-wall query-pair generator for `GATE-WALL-01`)
- `district::{GATE_LODE_P1_MIN_REPLICATES, GATE_LODE_P1_MAX_COVERAGE_ERR, GATE_LODE_P1_MIN_CHI2_P, SyntheticDistrictConfig, SyntheticDistrictObservations, SyntheticDistrictTruth, DistrictGateReport, run_synthetic_district_sbc, run_misspecified_unthinned_district_control}` (`BD-234`, `GATE-LODE-P1`, `PO-LODE-7` sealed-truth synthetic district SBC & undiscovered count/metal coverage gate)
- `b6_brenner::{AhsTokenHaulConfig, AhsAnalyticBound, AhsDesComparison, RtdPulseComparisonReport, TsfBbarRaiseInput, TsfBbarTarpState, TsfBbarRaiseReport, ClosureInventoryKind, ClosureInventoryNode, ClosureActivityLine, ClosureCompletenessReceipt, CcvAuditInput, SuppressionAlarm, CcvEvidenceState, CcvInvestigationCase, CcvAuditReport, BrennerVerdict, B6VerdictRow, B6_VERDICT_REGISTER, evaluate_ahs_analytic, run_t6_1_ahs_des, run_t6_2_rtd_vs_shift_pairing, enforce_g_cruc_6_tonnage_mcf, evaluate_gb42_tsf_bbar_raise, enforce_g_free_11_closure_completeness, evaluate_gb43_g_must_6_ccv_audit}` (`BD-246`, B6 Brenner discriminating experiments `T6-1`, `T6-2`, guards `G-CRUC-6`, `G-FREE-11`, `G-MUST-6`, and `GB-40`..`GB-43`)

## 12. Proof obligations
- `BD-246` (B6 discriminating experiments `T6-1` AHS token DES vs smooth haulage, `T6-2` live `fmine-plant::rtd` 8-tank CSTR deconvolution vs shift pairing, guards `G-CRUC-6`, `G-FREE-11`, `G-MUST-6`, `GB-40`..`GB-43`, and 17-row B6 verdict register): `tests/bd_246_b6_brenner.rs`.
- `BD-234` / `GATE-LODE-P1` / `PO-LODE-7` (synthetic-district sealed-truth SBC rank uniformity $\chi^2 p > 0.01$, undiscovered-count & contained-metal 80% coverage within $\pm 3$ points over $\ge 200$ replicates, and planted unthinned misspecification demotion to `Uncalibrated`): `district::tests::test_bd234_gate_lode_p1_synthetic_district_sbc_and_coverage`, `district::tests::test_bd234_misspecified_unthinned_engine_fails_gate_and_demotes_claim`, `district::tests::test_bd234_synthetic_district_sbc_deterministic_and_refuses_small_n`.
- `GATE-GEN-01` (sealed truth inaccessible outside scoring harness): `seal.rs` `compile_fail` doctests + `harness::tests::test_sealed_truth_isolation_and_deterministic_replay` + `junior::tests::test_engine_input_has_no_seed_labels`.
- `BD-350.S5` (synthetic junior selective-reporting detection, clean zero-flag control, grammar round-trip, and `HoleSequenceGap` hypothesis scoring): `junior::tests::test_clean_synthetic_releases_raise_zero_flags`, `junior::tests::test_each_seed_class_detected_with_rate`, `junior::tests::test_hole_gap_hypothesis_scored_against_full_release`, `junior::tests::test_rendered_release_round_trips_through_grammar`, `junior::tests::test_generator_deterministic_under_rng_key`, `junior::tests::test_engine_input_has_no_seed_labels`.
- Known-answer & coverage recovery: `harness::tests::test_scoring_harness_recovers_seeded_biases_and_coverage`.
- `BD-144` (SBC rank histograms & coverage harness): `sbc::tests::test_chi_square_sf_matches_scipy_known_answers`, `sbc::tests::test_clopper_pearson_matches_exact_review_module_and_large_n`, `sbc::tests::test_sbc_normal_normal_known_calibrated_control_passes`, `sbc::tests::test_sbc_gamma_poisson_known_calibrated_control_passes`, `sbc::tests::test_sbc_beta_binomial_known_calibrated_control_passes`, `sbc::tests::test_sbc_detects_planted_miscalibrated_controls`, `sbc::tests::test_sbc_refuses_invalid_configs_and_non_finite_replicates`, `sbc::tests::test_sbc_is_bitwise_deterministic_across_runs`.
- `BD-357.S1` (transcendental-free exact Clopper–Pearson coverage & BLAKE3 `ReviewKey` commitment): `review::tests::test_clopper_pearson_known_answers`, `review::tests::test_clopper_pearson_exact_coverage_ge_95`, `review::tests::test_clopper_pearson_simulated_coverage_10k`, `review::tests::test_review_key_commit_verify_roundtrip`, `review::tests::test_review_key_tamper_fails`.
- `BD-357.S2` (salted review packet type isolation, basis-switch refusal, nonce-keyed shuffle, indistinguishable public NDJSON log, and forbidden-path guard): `review::SaltedItem` `compile_fail` doctests (`salted_item_is_not_a_claim`, `salted_item_is_not_a_workbook_cell`, `salted_item_is_not_an_envelope`, `salted_item_fields_are_private`), `review::tests::test_builder_rejects_basis_switch_request`, `review::tests::test_shuffle_is_nonce_keyed_and_complete`, `review::tests::test_build_log_is_indistinguishable`, `review::tests::test_write_packet_refuses_beads_and_corpus_paths`.
- `BD-356.S3` (AnalysisPlan pre-registration ledger, pure `card_digest`, early-kill alternate recommendation, envelope enforcement, and `INV-002` render flags): `pilot_card::tests::test_card_digest_pure_function_of_inputs_seeds_code_rev`, `pilot_card::tests::test_card_digest_changes_with_seed`, `pilot_card::tests::test_analysis_plan_registration_refuses_after_freeze`, `pilot_card::tests::test_analysis_plan_mutation_refused`, `pilot_card::tests::test_analysis_plan_digest_stable_under_field_order`, `pilot_card::tests::test_early_kill_recommends_alternate_site_when_no_subset_reaches_bar`, `pilot_card::tests::test_card_without_envelope_rejected`, `pilot_card::tests::test_card_render_flags_false_and_labels`.
- `BD-356.S4` (North Mara grade-led 100%-basis twin family, exact 84% attributable derivation, E819 attributable-share conflict reporting without forcing, Tanzania Mining Act s.35(6) residency guard, grade-led file labels/envelopes, and pure `card_digest`): `pilot_card::north_mara::tests::test_north_mara_attributable_derived_never_fitted`, `pilot_card::north_mara::tests::test_grade_led_file_labels_and_envelope`, `pilot_card::north_mara::tests::test_north_mara_card_residency_statement_present`, `pilot_card::north_mara::tests::test_north_mara_card_digest_pure`, `pilot_card::north_mara::tests::test_attributable_share_conflict_reported_not_forced`.
- `BD-352` (evidence-origin sealed-truth 500-replicate empirical coverage & dense `cholesky_solve` parity): `origin_coverage::tests::test_bd352_sealed_truth_coverage_500_replicates_and_cholesky_parity`.
- `BD-346.S6` (synthetic JV mirror generator, 10,000-pair zero-conflict control, injected misreport power curve & INFERENCE guaranteed-detection size, implied share & S5 cost-layer recovery, determinism, metamorphic swap/100%-restatement, and sealed-truth isolation): `jv_mirror::tests::test_clean_jv_pairs_zero_conflicts_10k`, `jv_mirror::tests::test_injected_misreport_power_curve`, `jv_mirror::tests::test_power_one_at_and_above_guaranteed_size`, `jv_mirror::tests::test_recovered_share_interval_contains_truth`, `jv_mirror::tests::test_recovered_layer_interval_contains_truth`, `jv_mirror::tests::test_generator_deterministic_world_digest`, `jv_mirror::tests::test_swap_reporters_metamorphic_on_generated`, `jv_mirror::tests::test_restate_at_100pct_metamorphic_on_generated`, `jv_mirror::tests::test_generator_truth_not_visible_to_checker`.
