#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-T verification of `bd-rxeb` (`BD-348`): wall-crossing non-interference check,
//! disclosure-calendar registry, seeded property suite, stale-projection mutation proof, and
//! end-to-end export checks over the `BD-135` multi-site venture world.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use fmine_authz::macaroon::PrincipalKind;
use fmine_authz::wall::{
    AccessDecision, AccessLog, BoundaryOutput, CompiledClearance, DisclosureCalendar,
    DisclosureState, NonInterferenceObject, NonInterferenceRequest, NonInterferenceVerdict,
    VerbDeterminism, check_wall_non_interference, parse_rfc3339_utc_ns, purge_for_recipient,
};
use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::RefusalCode;
use fmine_gen::company_walls::{
    CompanyPrincipalRole, CompanyRecordKind, CompanyRecordPayload, MultiSiteCompanyConfig,
    T_POST_RELEASE_NS, T_PRE_RELEASE_NS, T_RELEASE_NS, generate_multi_site_company_world,
};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

/// Property test (`bd-rxeb`): across 250 deterministically seeded random stores and recipients:
/// 1. Adding an object visible to `recipient` NEVER causes a false refusal on a recipient-clean
///    query (the check is not over-strict).
/// 2. Adding an invisible object either leaves the digest unchanged (`Crosses`) or triggers
///    `Refused` with a verified non-empty, 1-minimal influencing set recorded ONLY in `wall_log`
///    (and never in the outbound refusal or structured log JSON).
#[test]
fn test_bd348_property_random_stores_visible_addition_and_minimal_influencers() {
    let reg = LabelRegistry::new(["V-ALPHA", "V-BETA"], ["W-EXPL", "W-MA"]).expect("labels");
    let v_alpha = reg.venture("V-ALPHA").expect("v_alpha");
    let v_beta = reg.venture("V-BETA").expect("v_beta");
    let w_expl = reg.wall("W-EXPL").expect("w_expl");
    let w_ma = reg.wall("W-MA").expect("w_ma");

    let clearances = [
        CompiledClearance {
            principal_kind: PrincipalKind::Agent,
            principal_id: "pub-agent".to_string(),
            clearance: Confidentiality::public(),
            can_release_mnpi: false,
            can_cross_venture: false,
        },
        CompiledClearance {
            principal_kind: PrincipalKind::Agent,
            principal_id: "internal-agent".to_string(),
            clearance: Confidentiality::internal(),
            can_release_mnpi: false,
            can_cross_venture: false,
        },
        CompiledClearance {
            principal_kind: PrincipalKind::Agent,
            principal_id: "v-alpha-agent".to_string(),
            clearance: Confidentiality::venture(v_alpha.clone()),
            can_release_mnpi: false,
            can_cross_venture: false,
        },
        CompiledClearance {
            principal_kind: PrincipalKind::Human,
            principal_id: "w-expl-insider".to_string(),
            clearance: Confidentiality::mnpi(w_expl.clone()),
            can_release_mnpi: false,
            can_cross_venture: false,
        },
    ];

    let all_labels = [
        Confidentiality::public(),
        Confidentiality::internal(),
        Confidentiality::venture(v_alpha),
        Confidentiality::venture(v_beta),
        Confidentiality::mnpi(w_expl),
        Confidentiality::mnpi(w_ma),
    ];

    let mut rng = PhiloxStream::new(RngKey {
        seed_root: 0x00BD_0348,
        partition: 1,
        domain: 348,
        var_group: 0,
        realization: 0,
        brick: 0,
    });

    let t_pub = 10_000i64;
    let now_ns = 20_000i64;
    let mut crossed_cases = 0usize;
    let mut refused_cases = 0usize;

    for trial in 0..250usize {
        let recipient = &clearances[(rng.next_u64() as usize) % clearances.len()];
        let n_base = 4 + ((rng.next_u64() as usize) % 10);
        let mut store: Vec<NonInterferenceObject<(u8, i64)>> = Vec::with_capacity(n_base + 2);

        for i in 0..n_base {
            let lbl = all_labels[(rng.next_u64() as usize) % all_labels.len()].clone();
            let avail = if (rng.next_u64() & 1) == 0 {
                t_pub - 500
            } else {
                t_pub + 500
            };
            let is_filing = lbl.is_public() && rng.next_u64().is_multiple_of(3);
            let bucket = (rng.next_u64() % 4) as u8;
            let score = ((rng.next_u64() % 1_000) as i64) - 500;
            store.push(NonInterferenceObject {
                object_id: format!("obj_{trial:03}_{i:02}"),
                label: lbl,
                disclosure: None,
                available_at_ns: avail,
                is_public_filing: is_filing,
                payload: (bucket, score),
            });
        }

        // Start from a recipient-visible store, then verify adding another visible object NEVER
        // causes a refusal on a deterministic aggregation.
        let mut visible_only: Vec<NonInterferenceObject<(u8, i64)>> =
            purge_for_recipient(&store, recipient, now_ns, Some(t_pub))
                .into_iter()
                .cloned()
                .collect();
        visible_only.push(NonInterferenceObject {
            object_id: format!("vis_added_{trial:03}"),
            label: Confidentiality::public(),
            disclosure: None,
            available_at_ns: t_pub - 10,
            is_public_filing: true,
            payload: (0, 777),
        });

        let req = NonInterferenceRequest {
            verb: "prop bucket-max",
            determinism: VerbDeterminism::Deterministic,
            recipient_id: &recipient.principal_id,
            clearance: recipient,
            now_ns,
            t_pub_ns: Some(t_pub),
        };
        let eval_fn = |view: &[&NonInterferenceObject<(u8, i64)>]| -> BoundaryOutput {
            let mut max_by_bucket: [i64; 4] = [i64::MIN; 4];
            for o in view {
                let b = o.payload.0 as usize;
                max_by_bucket[b] = max_by_bucket[b].max(o.payload.1);
            }
            BoundaryOutput::from_bytes(format!("{max_by_bucket:?}").into_bytes())
        };

        let mut log_vis = AccessLog::new();
        assert!(
            matches!(
                check_wall_non_interference(&visible_only, &req, &mut log_vis, eval_fn),
                NonInterferenceVerdict::Crosses { .. }
            ),
            "adding a visible object must never trigger a false refusal (trial {trial})"
        );
        assert!(log_vis.verify_chain());

        // Now run on the full mixed store (with hidden objects present).
        let mut log_full = AccessLog::new();
        match check_wall_non_interference(&store, &req, &mut log_full, eval_fn) {
            NonInterferenceVerdict::Crosses { audit, .. } => {
                crossed_cases += 1;
                assert_eq!(audit.digest_full, audit.digest_purged);
                assert_eq!(audit.n_influencers, 0);
            }
            NonInterferenceVerdict::Refused { refusal, audit } => {
                refused_cases += 1;
                assert_ne!(audit.digest_full, audit.digest_purged);
                assert!(audit.n_influencers >= 1);
                let log_json = audit.to_log_json();

                // Extract recorded influencer IDs from internal `wall_log` and verify:
                // (a) none leaked into outbound `refusal.what` or `log_json`,
                // (b) every influencer is truly invisible to `recipient`,
                // (c) the witness set is inclusion-minimal (1-minimal).
                let inf_ids: Vec<String> = log_full
                    .events()
                    .iter()
                    .filter_map(|e| {
                        e.target_id
                            .strip_prefix("ni-influencer:prop bucket-max:")
                            .map(ToString::to_string)
                    })
                    .collect();
                assert_eq!(inf_ids.len(), audit.n_influencers);

                let purged_refs = purge_for_recipient(&store, recipient, now_ns, Some(t_pub));
                let purged_digest = eval_fn(&purged_refs).digest();

                let mut witness_objs: Vec<&NonInterferenceObject<(u8, i64)>> = Vec::new();
                for id in &inf_ids {
                    assert!(
                        !refusal.what.contains(id),
                        "outbound refusal leaked influencer id {id}"
                    );
                    assert!(
                        !log_json.contains(id),
                        "structured log leaked influencer id {id}"
                    );
                    let obj = store
                        .iter()
                        .find(|o| o.object_id == *id)
                        .expect("influencer in store");
                    assert!(
                        !obj.visible_to(recipient, now_ns, Some(t_pub)),
                        "recorded influencer {id} was actually visible!"
                    );
                    witness_objs.push(obj);
                }

                // Verify witness diverges from purged, and removing any single element restores equality.
                let mut combined = purged_refs.clone();
                combined.extend(witness_objs.iter().copied());
                combined.sort_by(|a, b| a.object_id.cmp(&b.object_id));
                assert_ne!(eval_fn(&combined).digest(), purged_digest);

                for drop_i in 0..witness_objs.len() {
                    let mut smaller = purged_refs.clone();
                    for (j, obj) in witness_objs.iter().enumerate() {
                        if j != drop_i {
                            smaller.push(*obj);
                        }
                    }
                    smaller.sort_by(|a, b| a.object_id.cmp(&b.object_id));
                    assert_eq!(
                        eval_fn(&smaller).digest(),
                        purged_digest,
                        "influencer set must be inclusion-minimal (dropping {drop_i} still diverged)"
                    );
                }
            }
        }
        assert!(log_full.verify_chain());
    }

    assert!(crossed_cases > 0 && refused_cases > 0);
}

/// Mutation proof (`bd-rxeb`): a verb that reads a stale cached projection built from the full
/// store hides MNPI interference (`digest_full == digest_stale`), whereas rebuilding the projection
/// independently from the purged store view catches the leak. Removing the rebuild step flips this
/// test red.
#[test]
fn test_bd348_mutation_stale_full_projection_cache_vs_rebuilt_purged_projection() {
    let reg = LabelRegistry::new(["NGM"], ["W-MUT-01"]).expect("labels");
    let wall = reg.wall("W-MUT-01").expect("wall");
    let pub_clearance = CompiledClearance {
        principal_kind: PrincipalKind::Agent,
        principal_id: "public-reader".to_string(),
        clearance: Confidentiality::public(),
        can_release_mnpi: false,
        can_cross_venture: false,
    };

    let t_pub = 1_000i64;
    let now_ns = 2_000i64;
    let store = vec![
        NonInterferenceObject {
            object_id: "pub_site_a".to_string(),
            label: Confidentiality::public(),
            disclosure: None,
            available_at_ns: 500,
            is_public_filing: true,
            payload: ("Site A", 100i64),
        },
        NonInterferenceObject {
            object_id: "pub_site_b".to_string(),
            label: Confidentiality::public(),
            disclosure: None,
            available_at_ns: 500,
            is_public_filing: true,
            payload: ("Site B", 80i64),
        },
        NonInterferenceObject {
            object_id: "mnpi_site_b_incident".to_string(),
            label: Confidentiality::mnpi(wall.clone()),
            disclosure: Some(DisclosureState::Embargoed {
                wall,
                since_ns: 1_200,
            }),
            available_at_ns: 1_500,
            is_public_filing: false,
            payload: ("Site B", 250i64),
        },
    ];

    // Projection builder: maps each site to its max severity score.
    fn build_projection(
        view: &[&NonInterferenceObject<(&'static str, i64)>],
    ) -> BTreeMap<&'static str, i64> {
        let mut idx = BTreeMap::new();
        for o in view {
            let entry = idx.entry(o.payload.0).or_insert(0i64);
            *entry = (*entry).max(o.payload.1);
        }
        idx
    }

    fn render_top_site(proj: &BTreeMap<&'static str, i64>) -> BoundaryOutput {
        let top = proj
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map_or("none", |(s, _)| *s);
        BoundaryOutput::from_bytes(format!("top={top}").into_bytes())
    }

    let req = NonInterferenceRequest {
        verb: "triage site-priority",
        determinism: VerbDeterminism::Deterministic,
        recipient_id: "external-packet",
        clearance: &pub_clearance,
        now_ns,
        t_pub_ns: Some(t_pub),
    };

    // 1. Mutant (buggy verb reusing a stale full-store cached projection without rebuilding):
    //    demonstrates WHY BD-348 forbids reusing derived projections across the purge boundary.
    let all_refs: Vec<&NonInterferenceObject<(&str, i64)>> = store.iter().collect();
    let stale_full_cache = build_projection(&all_refs);
    let mut mutant_log = AccessLog::new();
    let mutant_verdict = check_wall_non_interference(&store, &req, &mut mutant_log, |_view| {
        render_top_site(&stale_full_cache)
    });
    // The stale-cache mutant erroneously returns `Site B` (leaking MNPI) on BOTH passes!
    let leaked_output = match mutant_verdict {
        NonInterferenceVerdict::Crosses { output, .. } => output,
        NonInterferenceVerdict::Refused { .. } => {
            panic!("mutant was expected to demonstrate the stale-cache bypass")
        }
    };
    assert_eq!(leaked_output.payload_bytes(), b"top=Site B");

    // 2. Correct BD-348 implementation: rebuild projection fresh from `view` on every pass.
    //    Catches the MNPI leak (`top=Site B` vs `top=Site A`) and refuses with FMINE-REF-301!
    let mut clean_log = AccessLog::new();
    let clean_verdict = check_wall_non_interference(&store, &req, &mut clean_log, |view| {
        let rebuilt = build_projection(view);
        render_top_site(&rebuilt)
    });
    match clean_verdict {
        NonInterferenceVerdict::Refused { refusal, audit } => {
            assert_eq!(refusal.code, RefusalCode::MnpiWall301.as_str());
            assert_eq!(audit.n_influencers, 1);
            assert!(
                clean_log
                    .events_for_wall("W-MUT-01")
                    .iter()
                    .any(|e| e.target_id.contains("mnpi_site_b_incident"))
            );
        }
        NonInterferenceVerdict::Crosses { .. } => {
            panic!("freshly rebuilt purged projection MUST catch the stale-cache MNPI leak");
        }
    }
    assert!(clean_log.verify_chain());
}

/// End-to-end test over the `BD-135` multi-site venture world (`fmine-gen::company_walls`) and
/// the committed `registries/disclosure_calendar.toml`.
#[test]
fn test_bd348_e2e_bd135_multisite_venture_world_and_disclosure_calendar() {
    let root = workspace_root();
    let cal =
        DisclosureCalendar::load_from_workspace(&root).expect("load disclosure_calendar.toml");
    let q3_cut = parse_rfc3339_utc_ns("2026-11-09T06:00:00-05:00").expect("q3");
    assert_eq!(cal.last_public_filing_ns("barrick", q3_cut), Some(q3_cut));

    let world = generate_multi_site_company_world(0x00BD_0348, &MultiSiteCompanyConfig::standard())
        .expect("generate BD-135 multi-site world");

    // Convert every BD-135 `WallRecord<CompanyRecordPayload>` into a `NonInterferenceObject`.
    let store: Vec<NonInterferenceObject<CompanyRecordPayload>> = world
        .catalog
        .iter_records()
        .map(|rec| {
            let is_filing = rec.payload.kind == CompanyRecordKind::PublishedFilingRow;
            let available_at_ns = match rec.disclosure {
                Some(DisclosureState::Released { released_at_ns, .. }) => released_at_ns,
                _ if is_filing => T_PRE_RELEASE_NS,
                _ => T_RELEASE_NS + 500,
            };
            NonInterferenceObject {
                object_id: rec.object_id.clone(),
                label: rec.label.clone(),
                disclosure: rec.disclosure.clone(),
                available_at_ns,
                is_public_filing: is_filing,
                payload: rec.payload.clone(),
            }
        })
        .collect();
    assert!(!store.is_empty());

    let find_principal = |role: CompanyPrincipalRole| -> &CompiledClearance {
        &world
            .principals
            .iter()
            .find(|p| p.role == role)
            .expect("principal role")
            .clearance
    };

    let pub_agent = find_principal(CompanyPrincipalRole::PublicAgent);
    let jv_north = find_principal(CompanyPrincipalRole::JvPartnerNorth);
    let jv_andes = find_principal(CompanyPrincipalRole::JvPartnerAndes);

    let mut wall_log = AccessLog::new();

    // 1. Public-only deterministic filing summary crosses cleanly for PublicAgent.
    let pub_req = NonInterferenceRequest {
        verb: "export public-filing-rollup",
        determinism: VerbDeterminism::Deterministic,
        recipient_id: "public-website-feed",
        clearance: pub_agent,
        now_ns: T_POST_RELEASE_NS,
        t_pub_ns: Some(T_RELEASE_NS),
    };
    let pub_verdict = check_wall_non_interference(&store, &pub_req, &mut wall_log, |view| {
        let mut by_site: BTreeMap<&str, (usize, i64)> = BTreeMap::new();
        for o in view {
            if o.is_public_filing && o.label.is_public() {
                let entry = by_site.entry(o.payload.site_id.as_str()).or_insert((0, 0));
                entry.0 += 1;
                entry.1 += o.payload.synthetic_metric_bps;
            }
        }
        BoundaryOutput::from_bytes(format!("{by_site:?}").into_bytes())
    });
    match pub_verdict {
        NonInterferenceVerdict::Crosses { audit, .. } => {
            assert_eq!(audit.verdict, "crosses");
            assert_eq!(audit.digest_full, audit.digest_purged);
            assert_eq!(audit.n_influencers, 0);
            let line = audit.to_log_json();
            assert!(line.contains("\"verb\":\"export public-filing-rollup\""));
            assert!(line.contains("\"verdict\":\"crosses\""));
        }
        NonInterferenceVerdict::Refused { refusal, .. } => {
            panic!("public filing rollup must cross: {refusal:?}");
        }
    }

    // 2. Cross-venture JV briefing for `JvPartnerNorth` that accidentally aggregates across
    //    VentureMinePlan rows of ALL ventures (including Andes) MUST refuse with FMINE-REF-302,
    //    and influencer IDs MUST go ONLY to `wall_log` (never outbound message or log line).
    let jv_req = NonInterferenceRequest {
        verb: "export jv-partner-briefing",
        determinism: VerbDeterminism::Deterministic,
        recipient_id: "jv-partner-north",
        clearance: jv_north,
        now_ns: T_POST_RELEASE_NS,
        t_pub_ns: Some(T_RELEASE_NS),
    };
    let jv_verdict = check_wall_non_interference(&store, &jv_req, &mut wall_log, |view| {
        let total_bps: i64 = view
            .iter()
            .filter(|o| o.payload.kind == CompanyRecordKind::VentureMinePlan)
            .map(|o| o.payload.synthetic_metric_bps)
            .sum();
        BoundaryOutput::from_bytes(format!("jv_plan_total_bps={total_bps}").into_bytes())
    });
    match jv_verdict {
        NonInterferenceVerdict::Refused { refusal, audit } => {
            assert_eq!(refusal.code, RefusalCode::VentureWall302.as_str());
            assert_eq!(refusal.exit_code, 7);
            assert!(audit.n_influencers >= 1);
            let line = audit.to_log_json();
            assert!(line.contains("\"verdict\":\"refused_interference\""));
            let inf_events: Vec<_> = wall_log
                .events()
                .iter()
                .filter(|e| {
                    e.target_id
                        .starts_with("ni-influencer:export jv-partner-briefing:")
                })
                .collect();
            assert_eq!(inf_events.len(), audit.n_influencers);
            for ev in inf_events {
                assert_eq!(
                    ev.decision,
                    AccessDecision::Refused(RefusalCode::VentureWall302)
                );
                let raw_id = ev
                    .target_id
                    .strip_prefix("ni-influencer:export jv-partner-briefing:")
                    .expect("prefix");
                assert!(!refusal.what.contains(raw_id));
                assert!(!line.contains(raw_id));
            }
        }
        NonInterferenceVerdict::Crosses { .. } => {
            panic!("cross-venture leak into JvPartnerNorth briefing MUST be refused");
        }
    }

    // 3. JV-perimeter-clean query for `JvPartnerAndes` (summing only Andes venture records, which
    //    match `JvPartnerAndes`'s clearance) CROSSES cleanly!
    let andes_ventures: BTreeSet<String> = jv_andes
        .clearance
        .ventures()
        .map(|v| v.as_str().to_string())
        .collect();
    assert_eq!(andes_ventures.len(), 1);
    let andes_req = NonInterferenceRequest {
        verb: "export andes-jv-only",
        determinism: VerbDeterminism::Deterministic,
        recipient_id: "jv-partner-andes",
        clearance: jv_andes,
        now_ns: T_POST_RELEASE_NS,
        t_pub_ns: Some(T_RELEASE_NS),
    };
    let andes_verdict = check_wall_non_interference(&store, &andes_req, &mut wall_log, |view| {
        let count = view
            .iter()
            .filter(|o| {
                o.payload.kind == CompanyRecordKind::VentureMinePlan
                    && o.label.leq(&jv_andes.clearance)
            })
            .count();
        BoundaryOutput::from_bytes(format!("andes_plans={count}").into_bytes())
    });
    assert!(
        matches!(andes_verdict, NonInterferenceVerdict::Crosses { .. }),
        "Andes-scoped query must cross cleanly for JvPartnerAndes"
    );

    // 4. PublicAgent query touching embargoed MNPI drill assays MUST refuse with FMINE-REF-301.
    let mnpi_req = NonInterferenceRequest {
        verb: "export drill-summary",
        determinism: VerbDeterminism::Deterministic,
        recipient_id: "public-ir",
        clearance: pub_agent,
        now_ns: T_PRE_RELEASE_NS,
        t_pub_ns: Some(T_PRE_RELEASE_NS),
    };
    let mnpi_verdict = check_wall_non_interference(&store, &mnpi_req, &mut wall_log, |view| {
        let drill_count = view
            .iter()
            .filter(|o| o.payload.kind == CompanyRecordKind::EmbargoedDrillAssay)
            .count();
        BoundaryOutput::from_bytes(format!("embargoed_drills={drill_count}").into_bytes())
    });
    match mnpi_verdict {
        NonInterferenceVerdict::Refused { refusal, audit } => {
            assert_eq!(refusal.code, RefusalCode::MnpiWall301.as_str());
            assert_eq!(refusal.exit_code, 7);
            assert!(audit.n_influencers >= 1);
        }
        NonInterferenceVerdict::Crosses { .. } => {
            panic!("embargoed drill assay count leak MUST refuse with FMINE-REF-301");
        }
    }

    assert!(wall_log.verify_chain());
}

/// Live Layer-T end-to-end verification of `BD-348` (`bd-rxeb`) boundary wiring across BOTH
/// `FminedNode` (`fmine-service`, real `L0Ledger` + persisted `LineageStore` + caveated macaroons +
/// committed `registries/disclosure_calendar.toml`) and `McpServer` (`fmine-mcp`).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_bd348_e2e_fmined_node_and_mcp_server_wall_crossing_boundaries() {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::PathBuf;

    use fmine_authz::macaroon::{Caveat, FmKeyRing, KeyId, SecretKey, encode_macaroon};
    use fmine_authz::wall::AccessDecision;
    use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
    use fmine_core::hash::{Digest32, sha256};
    use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2};
    use fmine_mcp::{
        McpServer, McpServerConfig, ToolExecutor, ToolInvocationOutput, load_workspace_mcp_catalog,
    };
    use fmine_projection::historical_read::HistoricalTraceQuery;
    use fmine_projection::lineage::{
        LineageNodeKind, LineageNodeSpec, LineageStatus, encode_node, node_key,
    };
    use fmine_runtime::region::Role;
    use fmine_service::config::NodeConfig;
    use fmine_service::node::FminedNode;

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct UnusedExecutor;
    impl ToolExecutor for UnusedExecutor {
        fn invoke(
            &self,
            _verb_path: &str,
            _args: &[String],
            _workspace_root: &std::path::Path,
        ) -> Result<ToolInvocationOutput, fmine_evidence::Refusal> {
            panic!("check_wall_crossing must not invoke CLI subprocess")
        }
    }

    fn commit_one(node: &mut FminedNode, cell: &str, spec: &LineageNodeSpec) -> Digest32 {
        let lease = node.active_leases()[cell].clone();
        let seq = node.ledger().committed_count(cell).expect("cnt");
        let prev_hash = node.ledger().head_hash(cell).expect("head");
        let batch = DeltaBatch {
            format_version: FMT_LEDGER_V2,
            cell_id: cell.to_string(),
            epoch: lease.epoch,
            seq,
            prev_hash,
            anchor: LedgerAnchor {
                format_version: FMT_ANCHOR_V1,
                cell_id: cell.to_string(),
                ledger_epoch: lease.epoch,
                commit_sequence: seq,
                adapter_registry_epoch: 1,
                schema_epoch: 1,
                policy_epoch: 1,
                privacy_epoch: 1,
                residency_epoch: 1,
                state_root: sha256(format!("{cell}:{seq}").as_bytes()),
            },
            deltas: vec![DeltaOp::new(
                node_key(&spec.node_id),
                DeltaKind::Put,
                encode_node(spec),
            )],
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        let receipt = node
            .commit_batch(&lease, batch, 10_000 + seq)
            .expect("commit lineage node");
        node.catch_up_lineage_cell(cell).expect("catch up cell");
        receipt.batch_digest
    }

    let root = workspace_root();
    let cal =
        DisclosureCalendar::load_from_workspace(&root).expect("load disclosure_calendar.toml");

    // Barrick Q2 2026 filing: 2026-08-10T00:00:00Z (registries/disclosure_calendar.toml).
    // Barrick Q3 2026 filing: 2026-11-09T06:00:00-05:00 (11:00:00Z).
    let t_q2 = parse_rfc3339_utc_ns("2026-08-10T00:00:00Z").expect("t_q2");
    let t_mid_oct = parse_rfc3339_utc_ns("2026-10-15T12:00:00Z").expect("t_mid_oct");
    let t_q3 = parse_rfc3339_utc_ns("2026-11-09T11:00:00Z").expect("t_q3");

    let dir = std::env::temp_dir().join(format!(
        "fmine_bd348_e2e_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    fs::create_dir_all(&dir).expect("mkdir");
    let _guard = TempDirGuard(dir.clone());

    let labels = LabelRegistry::new(["NGM", "KIBALI"], ["W-Q3-OPS"]).expect("labels");
    let ngm = labels.venture("NGM").expect("ngm");
    let kibali = labels.venture("KIBALI").expect("kibali");
    let wall_q3 = labels.wall("W-Q3-OPS").expect("w-q3-ops");

    let keyring = FmKeyRing::with_derived_retired(
        KeyId::new("bd348-k1").expect("kid"),
        SecretKey::from_bytes([0x39; 32], "active").expect("sk"),
        b"bd348-retired-seed",
    )
    .expect("keyring");

    let ngm_mac = keyring
        .mint(
            "tok-ngm-bd348",
            "site-01",
            vec![
                Caveat::Principal {
                    kind: PrincipalKind::Agent,
                    id: "jv-ngm-agent".to_string(),
                },
                Caveat::Scope("pilot_read".to_string()),
                Caveat::Venture("NGM".to_string()),
                Caveat::IssuedAtNs(t_q2 - 60_000_000_000),
                Caveat::ExpiresAtNs(t_q3 + 3_600_000_000_000),
            ],
        )
        .expect("mint ngm mac");
    let ngm_tok_bytes = encode_macaroon(&ngm_mac).expect("encode ngm mac");

    let mut cfg = NodeConfig::new("bd348-node-01", Role::Site, &dir).expect("node cfg");
    cfg.cells = vec![
        "CELL-PUB-Q2".to_string(),
        "CELL-PUB-POSTCUT".to_string(),
        "CELL-NGM".to_string(),
        "CELL-KIBALI".to_string(),
        "CELL-MNPI-Q3".to_string(),
    ];
    let mut node = FminedNode::boot(cfg, 1_000).expect("boot node");
    node.set_authz_keyring(keyring.clone(), labels.clone());
    node.set_disclosure_calendar(cal.clone(), "barrick")
        .expect("set disclosure calendar");
    node.admit_lineage_cell("CELL-PUB-Q2", Confidentiality::public());
    node.admit_lineage_cell("CELL-PUB-POSTCUT", Confidentiality::public());
    node.admit_lineage_cell("CELL-NGM", Confidentiality::venture(ngm));
    node.admit_lineage_cell("CELL-KIBALI", Confidentiality::venture(kibali));
    node.admit_lineage_cell("CELL-MNPI-Q3", Confidentiality::mnpi(wall_q3));
    node.attach_lineage_projection_at(dir.join("lineage.db"))
        .expect("attach lineage.db");

    let pub_q2_head = commit_one(
        &mut node,
        "CELL-PUB-Q2",
        &LineageNodeSpec {
            node_id: "clm_q2_aisc_site_a".to_string(),
            kind: LineageNodeKind::Claim,
            available_at_ns: t_q2,
            status: LineageStatus::Active,
            parents: Vec::new(),
        },
    );
    let _ = commit_one(
        &mut node,
        "CELL-PUB-POSTCUT",
        &LineageNodeSpec {
            node_id: "clm_oct_draft_metric".to_string(),
            kind: LineageNodeKind::Claim,
            available_at_ns: t_mid_oct - 1_000,
            status: LineageStatus::Active,
            parents: Vec::new(),
        },
    );
    let _ = commit_one(
        &mut node,
        "CELL-NGM",
        &LineageNodeSpec {
            node_id: "clm_ngm_plan_q3".to_string(),
            kind: LineageNodeKind::Forecast,
            available_at_ns: t_mid_oct - 500,
            status: LineageStatus::Active,
            parents: Vec::new(),
        },
    );
    let _ = commit_one(
        &mut node,
        "CELL-KIBALI",
        &LineageNodeSpec {
            node_id: "clm_kibali_plan_q3".to_string(),
            kind: LineageNodeKind::Forecast,
            available_at_ns: t_mid_oct - 500,
            status: LineageStatus::Active,
            parents: Vec::new(),
        },
    );
    let mnpi_head = commit_one(
        &mut node,
        "CELL-MNPI-Q3",
        &LineageNodeSpec {
            node_id: "clm_mnpi_q3_throughput_drop".to_string(),
            kind: LineageNodeKind::Observation,
            available_at_ns: t_mid_oct - 100,
            status: LineageStatus::Active,
            parents: Vec::new(),
        },
    );

    let mut public_filing_cells = BTreeSet::new();
    public_filing_cells.insert("CELL-PUB-Q2".to_string());

    // 1. Public recipient at mid-October (`t_pub == Q2 2026`):
    //    1a. Query depending only on CELL-PUB-Q2 CROSSES cleanly.
    let v_pub_ok = node
        .evaluate_wall_crossing_lineage(
            "claim summary-q2",
            VerbDeterminism::Deterministic,
            "external-ir",
            None,
            t_mid_oct,
            &public_filing_cells,
            |view| {
                let n = view
                    .iter()
                    .filter(|o| o.payload.cell_id == "CELL-PUB-Q2")
                    .count();
                BoundaryOutput::from_bytes(format!("pub_q2_claims={n}").into_bytes())
            },
        )
        .expect("v_pub_ok");
    match v_pub_ok {
        NonInterferenceVerdict::Crosses { output, audit } => {
            assert_eq!(output.payload_bytes(), b"pub_q2_claims=1");
            assert_eq!(audit.t_pub_ns, Some(t_q2));
            assert_eq!(audit.verdict, "crosses");
        }
        NonInterferenceVerdict::Refused { refusal, .. } => {
            panic!("pure Q2 public query must cross: {refusal:?}")
        }
    }

    //    1b. Query counting observations (picks up CELL-MNPI-Q3) REFUSES with FMINE-REF-301,
    //        hiding the MNPI node ID outbound while logging `CELL-MNPI-Q3::clm_mnpi_q3_throughput_drop`
    //        inside `node.access_log_snapshot()`.
    let v_mnpi_leak = node
        .evaluate_wall_crossing_lineage(
            "ops active-observations",
            VerbDeterminism::Deterministic,
            "external-ir",
            None,
            t_mid_oct,
            &public_filing_cells,
            |view| {
                let n = view
                    .iter()
                    .filter(|o| o.payload.spec.kind == LineageNodeKind::Observation)
                    .count();
                BoundaryOutput::from_bytes(format!("observations={n}").into_bytes())
            },
        )
        .expect("v_mnpi_leak");
    match v_mnpi_leak {
        NonInterferenceVerdict::Refused { refusal, audit } => {
            assert_eq!(refusal.code, RefusalCode::MnpiWall301.as_str());
            assert!(!refusal.what.contains("clm_mnpi_q3_throughput_drop"));
            assert!(!audit.to_log_json().contains("clm_mnpi_q3_throughput_drop"));
            assert_eq!(audit.n_influencers, 1);
        }
        NonInterferenceVerdict::Crosses { .. } => panic!("MNPI observation count leak must refuse"),
    }

    //    1c. Post-t_pub unfiled public node (`CELL-PUB-POSTCUT`) is purged at `t_mid_oct` (refuses),
    //        then becomes visible at `t_q3` (`2026-11-09T11:00:00Z`) when Barrick Q3 filing advances
    //        `t_pub` -> CROSSES!
    let v_postcut_before = node
        .evaluate_wall_crossing_lineage(
            "claim count-public",
            VerbDeterminism::Deterministic,
            "external-ir",
            None,
            t_mid_oct,
            &public_filing_cells,
            |view| {
                let n = view
                    .iter()
                    .filter(|o| o.payload.spec.kind == LineageNodeKind::Claim)
                    .count();
                BoundaryOutput::from_bytes(format!("claims={n}").into_bytes())
            },
        )
        .expect("v_postcut_before");
    assert!(matches!(
        v_postcut_before,
        NonInterferenceVerdict::Refused { ref refusal, ref audit }
            if refusal.code == RefusalCode::MnpiWall301.as_str() && audit.n_influencers == 1
    ));

    let v_postcut_at_q3 = node
        .evaluate_wall_crossing_lineage(
            "claim count-public",
            VerbDeterminism::Deterministic,
            "external-ir",
            None,
            t_q3,
            &public_filing_cells,
            |view| {
                let n = view
                    .iter()
                    .filter(|o| o.payload.spec.kind == LineageNodeKind::Claim)
                    .count();
                BoundaryOutput::from_bytes(format!("claims={n}").into_bytes())
            },
        )
        .expect("v_postcut_at_q3");
    match v_postcut_at_q3 {
        NonInterferenceVerdict::Crosses { output, audit } => {
            assert_eq!(output.payload_bytes(), b"claims=2");
            assert_eq!(audit.t_pub_ns, Some(t_q3));
        }
        NonInterferenceVerdict::Refused { refusal, .. } => {
            panic!("after Q3 filing advances t_pub, post-Q2 public claim must cross: {refusal:?}")
        }
    }

    // 2. Caveated Venture(NGM) agent:
    //    2a. Query touching CELL-KIBALI forecasts REFUSES with FMINE-REF-302 (venture wall)!
    let v_jv_leak = node
        .evaluate_wall_crossing_lineage(
            "forecast count-all-ventures",
            VerbDeterminism::Deterministic,
            "jv-partner-ngm",
            Some(&ngm_tok_bytes),
            t_mid_oct,
            &public_filing_cells,
            |view| {
                let n = view
                    .iter()
                    .filter(|o| o.payload.spec.kind == LineageNodeKind::Forecast)
                    .count();
                BoundaryOutput::from_bytes(format!("forecasts={n}").into_bytes())
            },
        )
        .expect("v_jv_leak");
    match v_jv_leak {
        NonInterferenceVerdict::Refused { refusal, audit } => {
            assert_eq!(refusal.code, RefusalCode::VentureWall302.as_str());
            assert_eq!(audit.n_influencers, 1);
            assert!(!refusal.what.contains("clm_kibali_plan_q3"));
        }
        NonInterferenceVerdict::Crosses { .. } => panic!("cross-venture forecast leak must refuse"),
    }

    //    2b. Query scoped to CELL-NGM forecasts CROSSES cleanly for Venture(NGM) agent!
    let v_ngm_ok = node
        .evaluate_wall_crossing_lineage(
            "forecast count-ngm",
            VerbDeterminism::Deterministic,
            "jv-partner-ngm",
            Some(&ngm_tok_bytes),
            t_mid_oct,
            &public_filing_cells,
            |view| {
                let n = view
                    .iter()
                    .filter(|o| {
                        o.payload.cell_id == "CELL-NGM"
                            && o.payload.spec.kind == LineageNodeKind::Forecast
                    })
                    .count();
                BoundaryOutput::from_bytes(format!("ngm_forecasts={n}").into_bytes())
            },
        )
        .expect("v_ngm_ok");
    assert!(matches!(
        v_ngm_ok,
        NonInterferenceVerdict::Crosses { ref output, .. } if output.payload_bytes() == b"ngm_forecasts=1"
    ));

    // 3. Direct `query_historical_lineage` also appends hash-chained AccessEvents to `FminedNode`.
    let q_pub = HistoricalTraceQuery {
        cell_id: "CELL-PUB-Q2".to_string(),
        root_id: "clm_q2_aisc_site_a".to_string(),
        as_of_seq: 0,
        anchor_applied: 1,
        anchor_head: pub_q2_head,
    };
    assert!(node.query_historical_lineage(&q_pub, None, None).is_ok());
    let q_mnpi = HistoricalTraceQuery {
        cell_id: "CELL-MNPI-Q3".to_string(),
        root_id: "clm_mnpi_q3_throughput_drop".to_string(),
        as_of_seq: 0,
        anchor_applied: 1,
        anchor_head: mnpi_head,
    };
    let mnpi_err = node
        .query_historical_lineage(&q_mnpi, Some(&ngm_tok_bytes), Some(t_mid_oct))
        .expect_err("NGM agent must be refused MNPI historical trace");
    assert_eq!(mnpi_err.code, RefusalCode::MnpiWall301.as_str());

    assert!(node.verify_access_log_chain().expect("node chain valid"));
    let node_log = node.access_log_snapshot().expect("node access log");
    assert!(
        node_log.events_for_wall("W-Q3-OPS").iter().any(|e| e
            .target_id
            .contains("CELL-MNPI-Q3::clm_mnpi_q3_throughput_drop")),
        "FminedNode internal AccessLog must record the exact MNPI influencer node ID"
    );
    assert!(
        node_log
            .events_for_venture("KIBALI")
            .iter()
            .any(|e| e.target_id.contains("CELL-KIBALI::clm_kibali_plan_q3")),
        "FminedNode internal AccessLog must record the exact cross-venture influencer node ID"
    );
    assert!(
        node_log
            .events()
            .iter()
            .any(|e| e.decision == AccessDecision::Allowed)
    );

    // 3b. Stale-projection freshness barrier: committing a new batch to CELL-MNPI-Q3 without
    //     running `catch_up_lineage_cell` MUST refuse `evaluate_wall_crossing_lineage` fail-closed
    //     with FMINE-REF-502 (never leaking "CELL-MNPI-Q3" in the refusal message!).
    {
        let lease = node.active_leases()["CELL-MNPI-Q3"].clone();
        let seq = node.ledger().committed_count("CELL-MNPI-Q3").expect("cnt");
        let prev_hash = node.ledger().head_hash("CELL-MNPI-Q3").expect("head");
        let fresh_spec = LineageNodeSpec {
            node_id: "clm_mnpi_q3_uncaught_up".to_string(),
            kind: LineageNodeKind::Observation,
            available_at_ns: t_mid_oct - 50,
            status: LineageStatus::Active,
            parents: Vec::new(),
        };
        let batch = DeltaBatch {
            format_version: FMT_LEDGER_V2,
            cell_id: "CELL-MNPI-Q3".to_string(),
            epoch: lease.epoch,
            seq,
            prev_hash,
            anchor: LedgerAnchor {
                format_version: FMT_ANCHOR_V1,
                cell_id: "CELL-MNPI-Q3".to_string(),
                ledger_epoch: lease.epoch,
                commit_sequence: seq,
                adapter_registry_epoch: 1,
                schema_epoch: 1,
                policy_epoch: 1,
                privacy_epoch: 1,
                residency_epoch: 1,
                state_root: sha256(format!("CELL-MNPI-Q3:{seq}").as_bytes()),
            },
            deltas: vec![DeltaOp::new(
                node_key(&fresh_spec.node_id),
                DeltaKind::Put,
                encode_node(&fresh_spec),
            )],
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        node.commit_batch(&lease, batch, 20_000)
            .expect("commit uncaught-up MNPI batch");
    }
    let stale_err = node
        .evaluate_wall_crossing_lineage(
            "claim summary-q2",
            VerbDeterminism::Deterministic,
            "external-ir",
            None,
            t_mid_oct,
            &public_filing_cells,
            |_| panic!("stale projection must refuse before eval"),
        )
        .expect_err("uncaught-up MNPI commit must refuse with FMINE-REF-502");
    assert_eq!(stale_err.code, RefusalCode::StaleAnchor502.as_str());
    assert!(!stale_err.what.contains("CELL-MNPI-Q3"));
    node.catch_up_lineage_cell("CELL-MNPI-Q3")
        .expect("catch up new MNPI batch");
    assert!(matches!(
        node.evaluate_wall_crossing_lineage(
            "claim summary-q2",
            VerbDeterminism::Deterministic,
            "external-ir",
            None,
            t_mid_oct,
            &public_filing_cells,
            |view| {
                let n = view
                    .iter()
                    .filter(|o| o.payload.cell_id == "CELL-PUB-Q2")
                    .count();
                BoundaryOutput::from_bytes(format!("pub_q2_claims={n}").into_bytes())
            },
        )
        .expect("after catch-up"),
        NonInterferenceVerdict::Crosses { .. }
    ));

    // 4. Mirror the exact same disclosure calendar & store check through `McpServer::check_wall_crossing`.
    let catalog = load_workspace_mcp_catalog(&root).expect("load MCP catalog");
    let mcp_cfg = McpServerConfig::public_read_only(root).with_disclosure_calendar(cal, "barrick");
    let mcp = McpServer::new(catalog, mcp_cfg, UnusedExecutor).expect("mcp server");
    let mcp_objects = vec![
        NonInterferenceObject {
            object_id: "CELL-PUB-Q2::clm_q2_aisc_site_a".to_string(),
            label: Confidentiality::public(),
            disclosure: None,
            available_at_ns: t_q2,
            is_public_filing: true,
            payload: 1_450i64,
        },
        NonInterferenceObject {
            object_id: "CELL-PUB-POSTCUT::clm_oct_draft_metric".to_string(),
            label: Confidentiality::public(),
            disclosure: None,
            available_at_ns: t_mid_oct - 1_000,
            is_public_filing: false,
            payload: 1_510i64,
        },
    ];
    let mcp_before = mcp
        .check_wall_crossing(
            "fmine_claim_show",
            VerbDeterminism::Deterministic,
            "external-ir",
            t_mid_oct,
            &mcp_objects,
            |view| BoundaryOutput::from_bytes(format!("n={}", view.len()).into_bytes()),
        )
        .expect("mcp_before");
    assert!(matches!(
        mcp_before,
        NonInterferenceVerdict::Refused { ref refusal, .. }
            if refusal.code == RefusalCode::MnpiWall301.as_str()
    ));
    let mcp_at_q3 = mcp
        .check_wall_crossing(
            "fmine_claim_show",
            VerbDeterminism::Deterministic,
            "external-ir",
            t_q3,
            &mcp_objects,
            |view| BoundaryOutput::from_bytes(format!("n={}", view.len()).into_bytes()),
        )
        .expect("mcp_at_q3");
    assert!(matches!(
        mcp_at_q3,
        NonInterferenceVerdict::Crosses { ref output, .. } if output.payload_bytes() == b"n=2"
    ));
    assert!(mcp.verify_access_log_chain().expect("mcp chain valid"));
    assert_eq!(mcp.call_audit_records().expect("mcp audit").len(), 2);
}
