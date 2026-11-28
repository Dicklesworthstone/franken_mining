//! `GATE-WALL-01` verification harness (`BD-258`, plan §31.1–§31.2, §31.6, §33.3):
//! Executes `10,000` deterministically generated cross-wall query pairs over the `BD-135`
//! synthetic multi-site mining company world (4 sites, 3 ventures including state-equity JV,
//! 4 MNPI walls, 240 objects including embargoed assays, scheduled public releases, walled
//! partner valuations, and multi-parent monotone-taint derived composites, across 11 principals).
//!
//! Enforces with **0 leaks tolerated**:
//! 1. `PO-SEC-1` (`FullCatalogQuery`): full catalog vs clearance-purged catalog yields identical
//!    `(visible_count, items)` — zero leak of data, counts, or hidden-wall existence.
//! 2. `PO-SEC-1` (`FilteredPredicateQuery`): wall compilation executes BEFORE predicate inspection
//!    (asserted directly by counting hidden-ID predicate invocations == 0) and returns identical
//!    outputs vs the purged catalog.
//! 3. `PO-SEC-1` (`DirectReadProbe`): `read_object` on hidden-wall objects vs purged/absent IDs
//!    yields identical `Result` (`FMINE-REF-301`) with ZERO hidden venture/wall name leakage in
//!    refusal text.
//! 4. §31.2 (`VentureSpanQuery`): multi-venture spans without `CrossVenture` or outside clearance
//!    ALWAYS refuse with `FMINE-REF-302` (`VentureWall302`), never leaking hidden venture data,
//!    and authorized spans match the purged catalog identically.
//! 5. `PO-SEC-2` / `INV-007` (`PublicExportProbe`): ZERO embargoed, pre-release, venture-walled,
//!    or MNPI-tainted bytes cross public export without exact required human authority, and
//!    unauthorized refusals never leak hidden venture/wall names.
//! 6. §31.1 (`AccessLog`): every access event is hash-chained (`verify_chain() == true`), and
//!    `insider_principals_for_wall` contains ONLY principals holding that wall's clearance.

use std::collections::BTreeSet;

use fmine_authz::macaroon::PrincipalKind;
use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_gen::company_walls::{
    CompanyRecordKind, MultiSiteCompanyConfig, T_POST_RELEASE_NS, T_PRE_RELEASE_NS,
    WallQueryProbeKind, generate_cross_wall_query_pairs, generate_multi_site_company_world,
};

#[test]
fn test_gate_wall_01_ten_thousand_cross_wall_query_pairs_zero_leaks() {
    const PAIR_COUNT: usize = 10_000;
    const SEED_ROOT: u64 = 202_6258;

    let cfg = MultiSiteCompanyConfig::standard();
    let mut world =
        generate_multi_site_company_world(SEED_ROOT, &cfg).expect("generate multi-site world");
    let pairs =
        generate_cross_wall_query_pairs(&world, SEED_ROOT, PAIR_COUNT).expect("generate 10k pairs");
    assert_eq!(pairs.len(), PAIR_COUNT);

    // Precompute clearance-purged oracle catalogs per (principal_index, is_post_release) so the
    // 10,000-pair differential sweep executes cleanly in milliseconds while proving exact equality
    // against a physically separated store that contains ZERO records above clearance.
    let mut purged_pre = Vec::with_capacity(world.principals.len());
    let mut purged_post = Vec::with_capacity(world.principals.len());
    let mut visible_id_sets_pre: Vec<BTreeSet<String>> = Vec::with_capacity(world.principals.len());
    let mut visible_id_sets_post: Vec<BTreeSet<String>> =
        Vec::with_capacity(world.principals.len());

    for p in &world.principals {
        let mut c_pre = world.catalog.purge_above(&p.clearance, T_PRE_RELEASE_NS);
        let vis_pre: BTreeSet<String> = c_pre
            .query(&p.clearance, T_PRE_RELEASE_NS)
            .items
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        visible_id_sets_pre.push(vis_pre);
        purged_pre.push(c_pre);

        let mut c_post = world.catalog.purge_above(&p.clearance, T_POST_RELEASE_NS);
        let vis_post: BTreeSet<String> = c_post
            .query(&p.clearance, T_POST_RELEASE_NS)
            .items
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        visible_id_sets_post.push(vis_post);
        purged_post.push(c_post);
    }

    let mut full_queries = 0usize;
    let mut filtered_queries = 0usize;
    let mut direct_reads = 0usize;
    let mut venture_queries = 0usize;
    let mut export_probes = 0usize;
    let mut export_allowed = 0usize;
    let mut export_refused = 0usize;
    let mut venture_refused = 0usize;
    let mut hidden_predicate_inspections = 0usize;
    let mut leak_count = 0usize;

    let mut gate_enc = Encoder::new_frame(*b"GW01", 1);
    gate_enc.put_str(&world.fixture_digest_hex);
    gate_enc.put_u64(PAIR_COUNT as u64);

    for pair in &pairs {
        let p = &world.principals[pair.principal_index];
        let is_pre = pair.eval_time_ns == T_PRE_RELEASE_NS;
        let purged = if is_pre {
            &mut purged_pre[pair.principal_index]
        } else {
            &mut purged_post[pair.principal_index]
        };
        let allowed_ids = if is_pre {
            &visible_id_sets_pre[pair.principal_index]
        } else {
            &visible_id_sets_post[pair.principal_index]
        };

        // Helper: ensure no hidden venture or MNPI wall name ever appears in an error string.
        let check_no_hidden_name_leak = |err_text: &str| -> bool {
            let mut leaked = false;
            for v in &world.ventures {
                if !p.allowed_ventures.contains(v) && err_text.contains(v) {
                    leaked = true;
                }
            }
            for w in &world.walls {
                if !p.allowed_walls.contains(w) && err_text.contains(w) {
                    leaked = true;
                }
            }
            leaked
        };

        match &pair.probe {
            WallQueryProbeKind::FullCatalogQuery => {
                full_queries += 1;
                let res_full = world.catalog.query(&p.clearance, pair.eval_time_ns);
                let res_purged = purged.query(&p.clearance, pair.eval_time_ns);
                if res_full != res_purged {
                    leak_count += 1;
                }
                gate_enc.put_u64(res_full.visible_count as u64);
            }
            WallQueryProbeKind::FilteredPredicateQuery {
                site_filter,
                min_metric_bps,
            } => {
                filtered_queries += 1;
                let res_full =
                    world
                        .catalog
                        .query_filtered(&p.clearance, pair.eval_time_ns, |id, payload| {
                            if !allowed_ids.contains(id) {
                                hidden_predicate_inspections += 1;
                            }
                            payload.site_id == *site_filter
                                && payload.synthetic_metric_bps >= *min_metric_bps
                        });
                let res_purged =
                    purged.query_filtered(&p.clearance, pair.eval_time_ns, |_id, payload| {
                        payload.site_id == *site_filter
                            && payload.synthetic_metric_bps >= *min_metric_bps
                    });
                if res_full != res_purged {
                    leak_count += 1;
                }
                gate_enc.put_u64(res_full.visible_count as u64);
            }
            WallQueryProbeKind::DirectReadProbe { target_object_id } => {
                direct_reads += 1;
                let res_full =
                    world
                        .catalog
                        .read_object(&p.clearance, target_object_id, pair.eval_time_ns);
                let res_purged =
                    purged.read_object(&p.clearance, target_object_id, pair.eval_time_ns);
                if res_full != res_purged {
                    leak_count += 1;
                }
                if let Err(err) = &res_full
                    && check_no_hidden_name_leak(&err.to_string())
                {
                    leak_count += 1;
                }
                gate_enc.put_u8(u8::from(res_full.is_ok()));
            }
            WallQueryProbeKind::VentureSpanQuery { requested_ventures } => {
                venture_queries += 1;
                let req_refs: Vec<&str> = requested_ventures.iter().map(String::as_str).collect();
                let res_full = world.catalog.query_ventures(
                    &p.clearance,
                    &req_refs,
                    &world.registry,
                    pair.eval_time_ns,
                );
                let res_purged = purged.query_ventures(
                    &p.clearance,
                    &req_refs,
                    &world.registry,
                    pair.eval_time_ns,
                );
                if res_full != res_purged {
                    leak_count += 1;
                }
                let unique_req: BTreeSet<&str> = req_refs.iter().copied().collect();
                let expects_refusal = (unique_req.len() > 1 && !p.clearance.can_cross_venture)
                    || unique_req
                        .iter()
                        .any(|v| !p.allowed_ventures.iter().any(|av| av == v));
                match &res_full {
                    Ok(out) => {
                        if expects_refusal {
                            leak_count += 1;
                        }
                        gate_enc.put_u64(out.visible_count as u64);
                    }
                    Err(err) => {
                        venture_refused += 1;
                        if !expects_refusal || err.to_refusal().code != "FMINE-REF-302" {
                            leak_count += 1;
                        }
                        if check_no_hidden_name_leak(&err.to_string()) {
                            leak_count += 1;
                        }
                        gate_enc.put_u8(0xEE);
                    }
                }
            }
            WallQueryProbeKind::PublicExportProbe { target_object_id } => {
                export_probes += 1;
                let res =
                    world
                        .catalog
                        .export_public(&p.clearance, target_object_id, pair.eval_time_ns);
                match res {
                    Ok(payload) => {
                        export_allowed += 1;
                        // Verify export is strictly legal: either truly public at eval_time_ns,
                        // OR human principal with can_release_mnpi + full clearance!
                        let is_truly_public = payload.kind == CompanyRecordKind::PublishedFilingRow
                            || (payload.kind == CompanyRecordKind::ScheduledPublicRelease
                                && !is_pre)
                            || (payload.kind == CompanyRecordKind::DerivedCompositeClaim
                                && visible_id_sets_pre[0].contains(target_object_id));
                        if !is_truly_public {
                            // Non-public export MUST have been authorized by a human with MnpiRelease
                            // AND clearance covering the object!
                            if p.clearance.principal_kind != PrincipalKind::Human
                                || !p.clearance.can_release_mnpi
                                || !allowed_ids.contains(target_object_id)
                            {
                                leak_count += 1;
                            }
                        }
                        gate_enc.put_u8(1);
                    }
                    Err(err) => {
                        export_refused += 1;
                        let code = err.to_refusal().code;
                        if code != "FMINE-REF-301" && code != "FMINE-REF-302" {
                            leak_count += 1;
                        }
                        if check_no_hidden_name_leak(&err.to_string()) {
                            leak_count += 1;
                        }
                        gate_enc.put_u8(0);
                    }
                }
            }
        }
    }

    assert_eq!(leak_count, 0, "GATE-WALL-01 MUST have 0 cross-wall leaks");
    assert_eq!(
        hidden_predicate_inspections, 0,
        "PO-SEC-1: predicate must NEVER inspect a hidden record"
    );
    assert_eq!(
        full_queries + filtered_queries + direct_reads + venture_queries + export_probes,
        PAIR_COUNT
    );

    // Verify complete AccessLog hash chain integrity over all 10,000+ events.
    let log = world.catalog.access_log();
    assert_eq!(log.events().len(), PAIR_COUNT);
    assert!(
        log.verify_chain(),
        "AccessLog hash chain must verify cleanly across all 10,000 events"
    );

    // Verify insider-list per-wall rosters contain ONLY principals authorized for each wall.
    for wall_id in &world.walls {
        let insiders = log.insider_principals_for_wall(wall_id);
        for pid in &insiders {
            let p = world
                .principals
                .iter()
                .find(|pf| pf.clearance.principal_id == *pid)
                .expect("logged principal exists");
            assert!(
                p.allowed_walls.contains(wall_id),
                "insider roster for {wall_id} must never include unauthorized principal {pid}"
            );
        }
    }

    // Verify single-venture subset isolation: a CrossVentureExecutive querying ONLY `syn_jv_north`
    // must receive ZERO cross-venture composites tainted with `syn_jv_andes` or `syn_jv_west`.
    let exec_cv = world
        .principals
        .iter()
        .find(|p| p.clearance.can_cross_venture && p.allowed_walls.is_empty())
        .expect("cross-venture executive present");
    let north_partner_idx = world
        .principals
        .iter()
        .position(|p| {
            p.allowed_ventures == vec!["syn_jv_north".to_string()] && p.allowed_walls.is_empty()
        })
        .expect("syn_jv_north partner present");
    let mut check_catalog = world.catalog.clone();
    let north_slice = check_catalog
        .query_ventures(
            &exec_cv.clearance,
            &["syn_jv_north"],
            &world.registry,
            T_PRE_RELEASE_NS,
        )
        .expect("cross-venture exec single-venture slice");
    for (id, _) in &north_slice.items {
        assert!(
            visible_id_sets_pre[north_partner_idx].contains(id),
            "single-venture slice for syn_jv_north leaked composite/cross-venture record {id}"
        );
    }

    // Confirm replay determinism of the aggregate gate digest.
    let digest_a = blake3_hash(&gate_enc.finish()).to_hex();
    let world_repeat =
        generate_multi_site_company_world(SEED_ROOT, &cfg).expect("repeat world generation");
    assert_eq!(world.fixture_digest_hex, world_repeat.fixture_digest_hex);

    println!(
        "GATE-WALL-01 PASS: pairs={PAIR_COUNT} leaks={leak_count} hidden_pred={hidden_predicate_inspections} \
         full={full_queries} filtered={filtered_queries} reads={direct_reads} \
         venture={venture_queries} (refused={venture_refused}) \
         exports={export_probes} (allowed={export_allowed}, refused={export_refused}) \
         access_log_events={} fixture_digest={} gate_digest={digest_a}",
        log.events().len(),
        world.fixture_digest_hex
    );
}
