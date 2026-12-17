//! Synthetic retained FA evidence. The cost evaluator, fold, certificate and executable are real.
//! Determinism: Exact

use super::{TempDir, run_bin};
#[path = "../../examples/aisc_review.rs"]
mod demo;
use demo::review_with;
use fmine_claim::Confidentiality;
use fmine_core::{Digest32, cert::Certificate, sha256};
use fmine_fa_bridge::{
    FoldGranularity, SourceMovement,
    cost_activity::audit::{AiscPacket, AiscReview},
};
use fmine_metrics::guidance::Ownership;
use fmine_units::ExactQty;

fn packet(book_id: &str, change: impl FnOnce(&mut [SourceMovement])) -> AiscPacket {
    review_with(book_id, change, |review| {
        review.export("test-revision").unwrap()
    })
}

fn attributed(book: &str, site: &str, native: u8, ounces: i128, n: i128, d: i128) -> AiscPacket {
    let share = ExactQty::new(n, d).unwrap();
    demo::scoped_review(
        book,
        site,
        native,
        ounces,
        Ownership::Attributable { share },
        |_| {},
        |r| r.export("test-revision").unwrap(),
    )
}

fn written(packet: &AiscPacket, case: &str) -> TempDir {
    let tmp = TempDir::new(case);
    for (name, bytes) in &packet.files {
        std::fs::write(tmp.path().join(name), bytes).unwrap();
    }
    std::fs::write(
        tmp.path().join("certificate.fmne"),
        packet.certificate.to_bytes().unwrap(),
    )
    .unwrap();
    tmp
}

fn run(packet: &AiscPacket, pin: Digest32, case: &str, exit: i32) -> String {
    let tmp = written(packet, case);
    let (actual, json) = run_bin(&["aisc", tmp.path().to_str().unwrap(), &pin.to_hex()]);
    assert_eq!(actual, exit, "{json}");
    json
}

fn compare(
    reference: &std::path::Path,
    pin: Digest32,
    other: &std::path::Path,
    exit: i32,
) -> String {
    let (actual, json) = run_bin(&[
        "aisc",
        reference.to_str().unwrap(),
        &pin.to_hex(),
        "--compare",
        other.to_str().unwrap(),
    ]);
    assert_eq!(actual, exit, "{json}");
    assert_eq!(json.lines().count(), 1);
    for field in [
        &format!(r#""receipt":"{pin}""#),
        &format!(r#""exit_code":{exit}"#),
        r#""command":"fmine-verify aisc --compare""#,
        r#""stage":"comparison""#,
        r#""execution_authorized":false"#,
        r#""live_metal_posting":false"#,
    ] {
        assert!(json.contains(field), "{field} absent in {json}");
    }
    println!("\n{json}");
    json
}

#[test]
fn unchanged_cost_cannot_mask_an_ownership_substitution() {
    let original = attributed("WEST", "West", 3, 100, 1, 2);
    let changed = attributed("WEST", "West", 3, 100, 3, 5);
    let pin = original.certificate.certificate_digest;
    let other = changed.certificate.certificate_digest;
    assert_ne!(pin, other);
    assert_ne!(
        original.certificate.output_digest,
        changed.certificate.output_digest
    );
    for file in [
        "activity.json",
        "sold.oz",
        "post-0000.fmne",
        "post-0001.fmne",
    ] {
        assert_eq!(original.files[file], changed.files[file]);
    }
    assert_ne!(original.files["map.fmne"], changed.files["map.fmne"]);
    let before = run(&original, pin, "west-original", 0);
    let after = run(&changed, other, "west-corrected", 0);
    for output in [&before, &after] {
        assert!(output.contains(r#""ownership":"attributable""#));
        assert!(output.contains(r#""usd_per_oz_sold":"150001/10000""#));
    }
    assert!(before.contains(r#""ownership_share":"1/2""#));
    assert!(after.contains(r#""ownership_share":"3/5""#));
    assert!(run(&changed, pin, "west-substitution", 8).contains("FMINE-REF-505"));
    let a = written(&original, "west-a");
    let b = written(&changed, "west-b");
    let rejected = compare(a.path(), pin, b.path(), 8);
    assert!(rejected.contains(r#""first_differing_path":"map.fmne""#));
    assert!(rejected.contains("ownership differs"));
    assert_eq!(before, run(&original, pin, "west-again", 0));

    // Even with a fresh outer pin and a correct CRC, the original approved
    // map must still bind exactly the same reduced share.
    for (n, d, reason) in [
        (0i128, 1i128, "invalid ownership share"),
        (2, 1, "invalid ownership share"),
        (2, 4, "not reduced"),
        (3, 5, "Rule differs"),
    ] {
        let mut edited = attributed("WEST", "West", 3, 100, 1, 2);
        let bytes = edited.files.get_mut("profile.fmne").unwrap();
        bytes[10..26].copy_from_slice(&n.to_le_bytes());
        bytes[26..42].copy_from_slice(&d.to_le_bytes());
        let end = bytes.len() - 4;
        let crc = fmine_core::crc32c(&bytes[..end]);
        bytes[end..].copy_from_slice(&crc.to_le_bytes());
        reject_rehashed(&mut edited, "west-rehashed", reason);
    }
}

fn worksheet_json(input: &str, definition: &str) -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (out, status) = fmine_cli::run(
        &[
            "metrics".into(),
            "cost".into(),
            "--input".into(),
            input.into(),
            "--definition".into(),
            definition.into(),
            "--json".into(),
        ],
        &root,
    );
    assert_eq!(status, 0, "{out}");
    out
}

fn worksheet(input: &str, definition: &str) -> String {
    let out = worksheet_json(input, definition);
    let value = out
        .split_once(r#""cost_expectation":""#)
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    if definition == "aisc@wgc-2018" {
        assert!(out.contains(&format!(r#""aisc_expectation":"{value}""#)));
    } else {
        assert!(!out.contains("aisc_expectation"));
    }
    value.into()
}

#[test]
fn declared_month_challenges_independently_pinned_activity() {
    let value = &worksheet("tests/costs/attributed_march.toml", "aisc@wgc-2018");
    assert!(value.ends_with(":150001:100"), "{value}");
    let check = |p: &AiscPacket, expected: &str, code, detail: &str| {
        let dir = written(p, "worksheet-check");
        let (rc, json) = run_bin(&[
            "aisc",
            dir.path().to_str().unwrap(),
            &p.certificate.certificate_digest.to_hex(),
            "--expect-cost",
            expected,
        ]);
        assert_eq!(rc, code, "{json}");
        assert!(json.contains(detail), "{json}");
        assert_eq!(json.contains("matched_expectation"), code == 0);
        println!("{json}");
    };
    let west = attributed("WEST", "West", 3, 100, 1, 2);
    check(&west, value, 0, r#""stage":"worksheet""#);
    check(
        &attributed("WEST", "West", 3, 100, 3, 5),
        value,
        3,
        "worksheet Rule differs",
    );
    check(
        &west,
        &value.replace(":150001:100", ":300002:200"),
        3,
        "numerator differs",
    );
    check(
        &west,
        &value.replace(":100", ":101"),
        3,
        "sold ounces differ",
    );
    check(&west, &format!("{value}:extra"), 2, "USAGE_ERROR");
}

const C1: &str = "c1.copper@barrick-q2-2026";
const CU_AISC: &str = "aisc.copper@barrick-q2-2026";
const TCC: &str = "tcc.gold@barrick-q2-2026";
const AU_AISC: &str = "aisc.gold@barrick-q2-2026";

#[test]
fn carlin_gold_reconciliation_recovers_both_printed_numerators() {
    // FACT. AISC_Q2_2026.xlsx 'Q2 2026'!C10,C17,C18,C20,C21 and A33.
    // The 11 input rows exclude the printed subtotals and rates.
    for (definition, usd, rate, printed) in [
        (TCC, "243000000", "243000/173", "1405"),
        (AU_AISC, "341000000", "341000/173", "1971"),
    ] {
        let out = worksheet_json("tests/costs/carlin_q2_2026.toml", definition);
        assert!(out.contains(&format!(
            r#""numerator_usd":"{usd}","ounces_sold":"173000""#
        )));
        assert!(out.contains(&format!(r#""usd_per_oz":"{rate}""#)));
        assert!(!out.contains(&format!(r#""usd_per_oz":"{printed}""#)));
        assert!(!out.contains("cost_expectation"));
        println!(
            "Carlin 2026Q2 {definition} USD {usd} on 173000 oz, implied {rate}, printed {printed}"
        );
    }
}

fn march_cost(definition: &str, east: bool) -> AiscPacket {
    let (book, qty, share) = if matches!(definition, TCC | AU_AISC) {
        if east {
            (("EAST", "East", 8), 200, ExactQty::new(9, 20))
        } else {
            (("WEST", "West", 7), 100, ExactQty::new(1, 2))
        }
    } else if east {
        (("EAST", "East", 6), 800, ExactQty::new(9, 20))
    } else if definition == "aic@wgc-2018" {
        (("WEST", "West", 3), 100, ExactQty::new(1, 2))
    } else {
        (("WEST", "West", 5), 400, ExactQty::new(1, 2))
    };
    demo::march(
        book,
        qty,
        Ownership::Attributable {
            share: share.unwrap(),
        },
        definition,
        |_| {},
        |r| {
            assert!(r.export("test-revision").is_err());
            r.export_cost("test-revision", definition).unwrap()
        },
    )
}

fn check_cost(p: &AiscPacket, definition: &str, value: &str, code: i32) -> String {
    let dir = written(p, "monthly-cost");
    let (rc, json) = run_bin(&[
        "cost",
        definition,
        dir.path().to_str().unwrap(),
        &p.certificate.certificate_digest.to_hex(),
        "--expect-cost",
        value,
    ]);
    assert_eq!(rc, code, "{json}");
    assert_eq!(json.contains("matched_expectation"), code == 0);
    println!("{json}");
    json
}

#[test]
fn equal_gold_rates_do_not_make_aic_and_aisc_interchangeable() {
    let aic = march_cost("aic@wgc-2018", false);
    let pin = aic.certificate.certificate_digest;
    let input = "tests/costs/attributed_march.toml";
    let expected = worksheet(input, "aic@wgc-2018");
    let other = worksheet(input, "aisc@wgc-2018");
    assert!(expected.ends_with(":150001:100") && other.ends_with(":150001:100"));
    assert!(check_cost(&aic, "aic@wgc-2018", &expected, 0).contains(r#""sold_oz":"100""#));
    assert!(check_cost(&aic, "aic@wgc-2018", &other, 3).contains("worksheet Rule differs"));
    assert!(run(&aic, pin, "wrong-definition", 3).contains("different cost definition"));
}

#[test]
fn copper_replays_one_activity_under_both_rules_and_checks_sold_pounds() {
    let input = "tests/costs/attributed_copper_march.toml";
    let mut c1 = march_cost(C1, false);
    let aisc = march_cost(CU_AISC, false);
    for name in [
        "activity.json",
        "post-0000.fmne",
        "post-0001.fmne",
        "sold.lb",
    ] {
        assert_eq!(c1.files[name], aisc.files[name]);
    }
    let first = worksheet(input, C1);
    let second = worksheet(input, CU_AISC);
    assert!(first.ends_with(":125001:400") && second.ends_with(":130001:400"));
    let base = check_cost(&c1, C1, &first, 0);
    let total = check_cost(&aisc, CU_AISC, &second, 0);
    for json in [&base, &total] {
        assert!(json.contains(r#""sold_lb":"400""#) && !json.contains("sold_oz"));
        assert!(json.contains(r#""included_cents":"-10000""#));
        assert!(json.contains(r#""execution_authorized":false"#));
    }
    assert!(base.contains(r#""usd_per_lb_sold":"125001/40000""#));
    assert!(base.contains(r#""item":"sustaining_leases","treatment":"excluded""#));
    assert!(total.contains(r#""usd_per_lb_sold":"130001/40000""#));
    assert!(total.contains(r#""item":"sustaining_leases","treatment":"cost""#));
    assert!(check_cost(&c1, C1, &second, 3).contains("worksheet Rule differs"));
    assert!(check_cost(&c1, CU_AISC, &second, 3).contains("different cost definition"));
    let wrong = first.replace(":400", ":401");
    assert!(check_cost(&c1, C1, &wrong, 3).contains("sold pounds differ"));
    c1.files.insert("sold.lb".into(), b"401".to_vec());
    assert!(check_cost(&c1, C1, &first, 8).contains("sold.lb"));
}

fn bridge(from: &str, left: &AiscPacket, to: &str, right: &AiscPacket, expected: i32) -> String {
    let a = written(left, "bridge-from");
    let b = written(right, "bridge-to");
    let (exit, json) = run_bin(&[
        "cost",
        from,
        a.path().to_str().unwrap(),
        &left.certificate.certificate_digest.to_hex(),
        "--bridge",
        to,
        b.path().to_str().unwrap(),
        &right.certificate.certificate_digest.to_hex(),
    ]);
    assert_eq!(exit, expected, "{json}");
    assert_eq!(json.contains("delta_usd_cents"), expected == 0);
    assert!(json.contains(r#""execution_authorized":false"#));
    println!("{json}");
    json
}

#[test]
fn issuer_gold_bridge_preserves_the_scope_and_explains_only_sustaining_costs() {
    let west = "tests/costs/attributed_gold_march.toml";
    let first = worksheet(west, TCC);
    let second = worksheet(west, AU_AISC);
    assert!(first.ends_with(":125001:100") && second.ends_with(":130001:100"));
    let cash = march_cost(TCC, false);
    let all = march_cost(AU_AISC, false);
    let base = check_cost(&cash, TCC, &first, 0);
    assert!(base.contains(r#""usd_per_oz_sold":"125001/10000""#));
    assert!(base.contains(r#""included_cents":"-10000""#));
    assert!(!base.contains("sold_lb"));
    let total = check_cost(&all, AU_AISC, &second, 0);
    assert!(total.contains(r#""usd_per_oz_sold":"130001/10000""#));
    assert!(check_cost(&cash, TCC, &second, 3).contains("worksheet Rule differs"));
    for def in [TCC, "aisc@wgc-2018", CU_AISC] {
        assert!(check_cost(&all, def, &second, 3).contains("different cost definition"));
    }
    let delta = bridge(TCC, &cash, AU_AISC, &all, 0);
    assert!(delta.contains(r#""changes":[{"account":"6300","item":"sustaining_leases","from":"excluded","to":"cost","delta_usd_cents":"5000"}]"#));
    assert!(delta.contains(r#""delta_usd_per_oz_sold":"1/2""#));
    assert!(bridge(AU_AISC, &all, TCC, &cash, 0).contains(r#""delta_usd_per_oz_sold":"-1/2""#));
    for ownership in [
        Ownership::Full,
        Ownership::Attributable {
            share: ExactQty::new(3, 5).unwrap(),
        },
    ] {
        demo::march(
            ("WEST", "West", 7),
            100,
            ownership,
            TCC,
            |_| {},
            |review| {
                let packet = review.export_cost("test-revision", TCC);
                if ownership == Ownership::Full {
                    assert!(packet.is_err_and(|error| error.what.contains("attributable")));
                } else {
                    let changed = packet.unwrap();
                    assert!(
                        check_cost(&changed, TCC, &first, 3).contains("worksheet Rule differs")
                    );
                    bridge(TCC, &changed, AU_AISC, &all, 3);
                }
            },
        );
    }
    assert_eq!(base, check_cost(&cash, TCC, &first, 0));
}

#[test]
fn bridge_explains_only_treatment_changes_on_unchanged_evidence() {
    let c1 = march_cost(C1, false);
    let mut sustaining = march_cost(CU_AISC, false);
    let result = bridge(C1, &c1, CU_AISC, &sustaining, 0);
    assert!(result.contains(r#""changes":[{"account":"6300","item":"sustaining_leases","from":"excluded","to":"cost","delta_usd_cents":"5000"}]"#));
    assert!(result.contains(r#""delta_usd_per_lb_sold":"1/8""#));
    let reverse = bridge(CU_AISC, &sustaining, C1, &c1, 0);
    assert!(reverse.contains(r#""delta_usd_per_lb_sold":"-1/8""#));
    sustaining.files.insert("sold.lb".into(), b"401".to_vec());
    assert!(bridge(C1, &c1, CU_AISC, &sustaining, 8).contains("sold.lb"));

    let gold = "aisc@wgc-2018";
    let all = "aic@wgc-2018";
    let original = attributed("WEST", "West", 3, 100, 1, 2);
    let aic = march_cost(all, false);
    let zero = bridge(gold, &original, all, &aic, 0);
    assert!(zero.contains(r#""changes":[],"delta_usd_cents":"0","delta_usd_per_oz_sold":"0/1""#));
    assert!(bridge(gold, &original, C1, &c1, 3).contains("same sold unit"));
    let changed = attributed("WEST", "West", 3, 100, 3, 5);
    assert!(bridge(gold, &changed, all, &aic, 3).contains("ownership"));
    let reposted = demo::scoped_review(
        "WEST",
        "West",
        3,
        100,
        Ownership::Attributable {
            share: ExactQty::new(1, 2).unwrap(),
        },
        |movements| movements[64].movement_id = "z00".into(),
        |r| r.export("test-revision").unwrap(),
    );
    assert!(bridge(gold, &reposted, all, &aic, 3).contains("postings"));
}

#[test]
fn gold_bridge_distinguishes_non_sustaining_leases_from_a_remapped_account() {
    use fmine_fa_bridge::cost_activity::{AccountCostMap, AccountCostTreatment};
    let packet = |definition: &str, item: &str| {
        demo::march(
            ("WEST", "West", 3),
            100,
            Ownership::Full,
            definition,
            |m| m[1].lines[0].account = "6200".into(),
            |r| {
                let debit = |item| AccountCostTreatment::Map {
                    item,
                    positive_side: fmine_fa_bridge::PostingSide::Debit,
                };
                let map = AccountCostMap::new(
                    r.expected.native_book,
                    r.expected.period,
                    [
                        ("6100", debit("on_site_mining_costs")),
                        ("6200", debit(item)),
                        ("2100", AccountCostTreatment::Exclude),
                    ],
                )
                .unwrap();
                let approved = sha256(&map.binding_bytes(&r.claims[0].value));
                let reply = String::from_utf8(r.reply.to_vec()).unwrap().replace(
                    r#""1500.01 USD","credits":"0.00 USD","net":"1500.01 USD""#,
                    r#""1490.01 USD","credits":"0.00 USD","net":"1490.01 USD"},{"code":"6200","type":"Expense","debits":"10.00 USD","credits":"0.00 USD","net":"10.00 USD""#,
                );
                AiscReview {
                    map: &map,
                    approved_map_sha256: approved,
                    reply: reply.as_bytes(),
                    reply_sha256: sha256(reply.as_bytes()),
                    ..r
                }
                .export_cost("test-revision", definition)
                .unwrap()
            },
        )
    };
    let from = "aisc@wgc-2018";
    let to = "aic@wgc-2018";
    let item = "non_sustaining_leases";
    let left = packet(from, item);
    let result = bridge(from, &left, to, &packet(to, item), 0);
    assert!(result.contains(r#""delta_usd_per_oz_sold":"1/10""#));
    assert!(result.contains(r#""item":"non_sustaining_leases""#));
    let changed = packet(to, "lease_payments");
    assert!(bridge(from, &left, to, &changed, 3).contains("account order, item or positive side"));
}

fn close(
    definition: &str,
    statement: &str,
    expected_hash: Digest32,
    left: &AiscPacket,
    right: &AiscPacket,
    exit: i32,
) -> String {
    let a = written(left, &format!("close-left-{definition}"));
    let b = written(right, &format!("close-right-{definition}"));
    let sheet = a.path().join("controller.tsv");
    std::fs::write(&sheet, statement).unwrap();
    let (rc, json) = run_bin(&[
        "cost",
        definition,
        "--close",
        sheet.to_str().unwrap(),
        &expected_hash.to_hex(),
        a.path().to_str().unwrap(),
        &left.certificate.certificate_digest.to_hex(),
        b.path().to_str().unwrap(),
        &right.certificate.certificate_digest.to_hex(),
    ]);
    assert_eq!(rc, exit, "{json}");
    assert!(json.contains(r#""stage":"close""#));
    assert!(json.contains(r#""execution_authorized":false"#));
    assert_eq!(json.contains("usd_per_"), exit == 0, "{json}");
    println!("{json}");
    json
}

#[test]
fn group_close_checks_both_totals_and_preserves_the_prior_statement() {
    let def = "aisc@wgc-2018";
    let west = attributed("WEST", "West", 3, 100, 1, 2);
    let east = attributed("EAST", "East", 4, 200, 9, 20);
    let w = worksheet("tests/costs/attributed_march.toml", def);
    let e = worksheet("tests/costs/attributed_east_march.toml", def);
    let members =
        format!("fmine.cost-close.v1\t{def}\toz\nsite\tWest\tWEST\t{w}\nsite\tEast\tEAST\t{e}\n");
    let statement = format!(
        "{members}corporate\tHQ-1\tcorporate_general_and_administrative\t14998\neliminate\tIC-1\tWest\tEast\t6100\t25000\t10\nreported\tGL-1\t290000\t290\n"
    );
    let pin = sha256(statement.as_bytes());
    let result = close(def, &statement, pin, &west, &east, 0);
    assert!(result.contains(r#""site_usd_cents":"300002","site_oz":"300""#));
    assert!(result.contains(r#""residual_usd_cents":"0","residual_oz":"0""#));
    assert!(result.contains(r#""sold_oz":"290","usd_per_oz_sold":"10/1""#));
    assert!(result.contains(&pin.to_hex()));

    let changed = statement.replace("290000\t290", "580000\t580");
    assert!(close(def, &changed, pin, &west, &east, 8).contains("statement digest"));
    let refused = |s: &str| close(def, s, sha256(s.as_bytes()), &west, &east, 3);
    let doubled = refused(&changed);
    assert!(doubled.contains(r#""residual_usd_cents":"290000","residual_oz":"290""#));
    for packet in [&west, &east] {
        assert!(doubled.contains(&packet.certificate.certificate_digest.to_hex()));
    }
    assert!(
        refused(&statement.replace("290000", "289999")).contains(r#""residual_usd_cents":"-1""#)
    );
    assert!(
        refused(&statement.replace("290000\t290", "290000\t291")).contains(r#""residual_oz":"1""#)
    );
    let changed_share = attributed("WEST", "West", 3, 100, 3, 5);
    assert!(
        close(def, &statement, pin, &changed_share, &east, 3).contains("worksheet Rule differs")
    );
    // Same worksheet and same totals, but West has already counted G&A.
    let allocated = demo::scoped_review(
        "WEST",
        "West",
        3,
        100,
        Ownership::Attributable {
            share: ExactQty::new(1, 2).unwrap(),
        },
        |_| {},
        |r| {
            use fmine_fa_bridge::cost_activity::{AccountCostMap, AccountCostTreatment};
            let ga = AccountCostTreatment::Map {
                item: "corporate_general_and_administrative",
                positive_side: fmine_fa_bridge::PostingSide::Debit,
            };
            let map = AccountCostMap::new(
                r.expected.native_book,
                r.expected.period,
                [("6100", ga), ("2100", AccountCostTreatment::Exclude)],
            )
            .unwrap();
            AiscReview {
                map: &map,
                approved_map_sha256: sha256(&map.binding_bytes(&r.claims[0].value)),
                ..r
            }
            .export("test-revision")
            .unwrap()
        },
    );
    assert!(close(def, &statement, pin, &allocated, &east, 3).contains("already includes"));
    for (old, new, detail) in [
        ("IC-1", "HQ-1", "repeated close source"),
        ("West\tEast", "West\tWest", "distinct counterparties"),
        ("\t6100\t", "\t2100\t", "included debit"),
        ("\t14998\n", "\t014998\n", "canonical integer"),
        (
            "corporate_general_and_administrative",
            "other",
            "eligible definition",
        ),
        ("site\tEast", "site\tNorth", "unknown site"),
        ("EAST", "WEST", "local book"),
        ("\toz\n", "\tlb\n", "sold unit"),
        ("corporate", "other", "unknown close row"),
    ] {
        let altered = statement.replacen(old, new, 1);
        assert!(refused(&altered).contains(detail), "{detail}");
    }
    assert!(
        refused(&statement.replace(&format!("site\tEast\tEAST\t{e}\n"), ""))
            .contains("lacks a controller")
    );
    for extra in [
        "site\tEast\tEAST\tignored",
        "reported\tGL-2\t290000\t290",
        "eliminate\tIC-2\tWest\tEast\t6100\t125002\t1",
        "eliminate\tIC-2\tWest\tEast\t6100\t1\t91",
        "corporate\tHQ-2\tcorporate_general_and_administrative\t170141183460469231731687303715884105727",
    ] {
        let failure = refused(&format!("{statement}{extra}\n"));
        assert!(!failure.contains("computed_usd_cents"), "{failure}");
    }
    assert_eq!(result, close(def, &statement, pin, &east, &west, 0));
}

#[test]
fn issuer_gold_group_keeps_ga_out_of_tcc_and_checks_sales_separately() {
    for (def, cents, rate) in [(TCC, 240000, 8), (AU_AISC, 270000, 9)] {
        let west = march_cost(def, false);
        let east = march_cost(def, true);
        let w = worksheet("tests/costs/attributed_gold_march.toml", def);
        let e = worksheet("tests/costs/attributed_east_gold_march.toml", def);
        let hq = "corporate\tHQ\tcorporate_general_and_administrative\t20000\n";
        let adjustment = if def == TCC { "" } else { hq };
        let rows = format!(
            "fmine.cost-close.v1\t{def}\toz\nsite\tWest\tWEST\t{w}\nsite\tEast\tEAST\t{e}\n{adjustment}eliminate\tIC\tEast\tWest\t6100\t10002\t0\n"
        );
        let statement = format!("{rows}reported\tGL\t{cents}\t300\n");
        let pin = sha256(statement.as_bytes());
        let result = close(def, &statement, pin, &west, &east, 0);
        assert!(result.contains(&format!(r#""usd_per_oz_sold":"{rate}/1""#)));
        assert!(result.contains(r#""residual_usd_cents":"0","residual_oz":"0""#));
        let doubled = format!("{rows}reported\tGL\t{}\t600\n", 2 * cents);
        close(def, &doubled, pin, &west, &east, 8);
        let refused = |s: &str| close(def, s, sha256(s.as_bytes()), &west, &east, 3);
        let wrong = refused(&doubled);
        assert!(wrong.contains(&format!(
            r#""residual_usd_cents":"{cents}","residual_oz":"300""#
        )));
        if def == TCC {
            assert!(refused(&format!("{statement}{hq}")).contains("eligible definition"));
        }
        assert_eq!(result, close(def, &statement, pin, &east, &west, 0));
    }
}

#[test]
fn copper_close_excludes_service_cost_without_inventing_sold_pounds() {
    let west = march_cost(C1, false);
    let east = march_cost(C1, true);
    let w = worksheet("tests/costs/attributed_copper_march.toml", C1);
    let e = worksheet("tests/costs/attributed_east_copper_march.toml", C1);
    let statement = format!(
        "fmine.cost-close.v1\t{C1}\tlb\nsite\tWest\tWEST\t{w}\nsite\tEast\tEAST\t{e}\neliminate\tIC-2\tEast\tWest\t6100\t10002\t0\nreported\tGL-2\t240000\t1200\n"
    );
    let run = |s: &str, exit| close(C1, s, sha256(s.as_bytes()), &west, &east, exit);
    let result = run(&statement, 0);
    assert!(result.contains(r#""sold_lb":"1200","usd_per_lb_sold":"2/1""#));
    assert!(!result.contains("sold_oz"));
    let with_ga =
        format!("{statement}corporate\tHQ-2\tcorporate_general_and_administrative\t100\n");
    assert!(run(&with_ga, 3).contains("eligible definition"));
    for account in ["6200", "6300"] {
        let unsupported = statement.replace("\t6100\t", &format!("\t{account}\t"));
        assert!(run(&unsupported, 3).contains("included debit"));
    }
}

#[test]
fn copper_subtotal_weights_pounds_and_refuses_mixed_definitions() {
    let subtotal = |left: &AiscPacket, right: &AiscPacket, expected| {
        let a = written(left, "copper-left");
        let b = written(right, "copper-right");
        let (exit, json) = run_bin(&[
            "cost",
            C1,
            "--subtotal",
            a.path().to_str().unwrap(),
            &left.certificate.certificate_digest.to_hex(),
            b.path().to_str().unwrap(),
            &right.certificate.certificate_digest.to_hex(),
        ]);
        assert_eq!(exit, expected, "{json}");
        println!("{json}");
        json
    };
    let west = march_cost(C1, false);
    let east = march_cost(C1, true);
    let total = subtotal(&west, &east, 0);
    assert_eq!(total, subtotal(&east, &west, 0));
    assert!(total.contains(
        r#""numerator_usd_cents":"250002","sold_lb":"1200","usd_per_lb_sold":"41667/20000""#
    ));
    assert!(subtotal(&west, &march_cost(CU_AISC, true), 3).contains("different cost definition"));
}

#[test]
fn subtotal_weights_sold_ounces_and_refuses_overlaps_drafts_and_mixed_bases() {
    let west = attributed("WEST", "West", 3, 100, 1, 2);
    let east = attributed("EAST", "East", 4, 200, 9, 20);
    let subtotal = |left: &AiscPacket, right: &AiscPacket, expected| {
        let a = written(left, "subtotal-left");
        let b = written(right, "subtotal-right");
        let (exit, json) = run_bin(&[
            "aisc",
            "--subtotal",
            a.path().to_str().unwrap(),
            &left.certificate.certificate_digest.to_hex(),
            b.path().to_str().unwrap(),
            &right.certificate.certificate_digest.to_hex(),
        ]);
        assert_eq!(exit, expected, "{json}");
        assert!(json.contains(r#""execution_authorized":false"#));
        if exit != 0 {
            assert!(!json.contains("usd_per_oz_sold"), "{json}");
        }
        println!("{json}");
        json
    };
    let total = subtotal(&west, &east, 0);
    assert_eq!(total, subtotal(&east, &west, 0));
    // 300,002 cents / (300 oz * 100 cents per dollar). Neither the site
    // rates nor the ownership fractions are the weights.
    for expected in [
        r#""site_count":2"#,
        r#""ownership_share":"1/2""#,
        r#""ownership_share":"9/20""#,
        r#""numerator_usd_cents":"300002","sold_oz":"300","usd_per_oz_sold":"150001/15000""#,
    ] {
        assert!(total.contains(expected), "{total}");
    }
    let full = packet("BOOK", |_| {});
    let draft = demo::january::review(|r| r.export_calendar_draft("test-revision").unwrap());
    assert!(subtotal(&west, &full, 3).contains("ownership class"));
    assert!(subtotal(&west, &draft, 3).contains("unposted draft"));
    for alias in [
        attributed("WEST", "East", 4, 200, 9, 20),
        attributed("EAST", "West", 4, 200, 9, 20),
        attributed("EAST", "East", 3, 200, 9, 20),
    ] {
        assert!(subtotal(&west, &alias, 3).contains("repeated site"));
    }
    let mut bad = east;
    bad.files.insert("sold.oz".into(), b"300".to_vec());
    assert!(subtotal(&west, &bad, 8).contains("FMINE-REF-505"));
}

#[test]
fn pinned_january_draft_replays_twice_and_matches_the_synthetic_close() {
    let tmp = TempDir::new("aisc-january");
    let a = tmp.path().join("reference");
    let b = tmp.path().join("regenerated");
    let export = |path: &std::path::Path| {
        demo::january::review(|draft| {
            draft
                .export_calendar_draft_to("test-revision", path)
                .unwrap()
        })
    };
    let pin = export(&a);
    assert_eq!(pin, export(&b));
    let replay = |dir: &std::path::Path| {
        let (exit, json) = run_bin(&["aisc", dir.to_str().unwrap(), &pin.to_hex()]);
        assert_eq!(exit, 0, "{json}");
        println!("\n{json}");
        json
    };
    let replayed = replay(&a);
    assert_eq!(replayed, replay(&b));
    let compared = compare(&a, pin, &b, 0);
    assert_eq!(compared, compare(&a, pin, &b, 0));
    for json in [replayed, compared] {
        for field in [
            r#""first_differing_path":null"#,
            r#""issuer":"synthetic""#,
            r#""evidence":"unposted_usd_dry_run""#,
            r#""live_metal_posting":false"#,
            r#""month":"2027-01""#,
            r#""parts":1"#,
            r#""sold_oz":"10000""#,
            r#""numerator_usd_cents":"1325000000""#,
            r#""included_cents":"-85000000""#,
            r#""usd_per_oz_sold":"1325/1""#,
        ] {
            assert!(json.contains(field), "{field} absent in {json}");
        }
        assert_eq!(json.matches(r#""mmr_root""#).count(), 11);
        assert_eq!(json.matches(r#""draft_leg""#).count(), 11);
        assert!(!json.contains("activity_row"));
        assert_eq!(json.matches(r#""treatment":"excluded""#).count(), 2);
    }
}

#[test]
fn regenerated_batches_cannot_replace_the_trusted_month() {
    let base = packet("BOOK", |_| {});
    let pin = base.certificate.certificate_digest;
    let reference = written(&base, "aisc-reference");
    let check = |candidate: AiscPacket, case: &str, path: &str, detail: &str, exit| {
        let other = written(&candidate, case);
        let json = compare(reference.path(), pin, other.path(), exit);
        assert!(json.contains(r#""reference_issuer":"synthetic""#));
        assert!(json.contains(if exit == 5 {
            "FMINE-REF-506"
        } else {
            "FMINE-REF-505"
        }));
        assert!(
            json.contains(&format!(r#""first_differing_path":"{path}""#)),
            "{json}"
        );
        assert!(json.contains(detail), "{json}");
        let file = path.split('/').next().unwrap();
        let digest = |dir: &TempDir| sha256(&std::fs::read(dir.path().join(file)).unwrap());
        assert!(json.contains(&format!(r#""expected_sha256":"{}""#, digest(&reference))));
        if exit == 5 {
            assert!(json.contains(r#""observed_sha256":null"#));
        } else {
            assert!(json.contains(&format!(r#""observed_sha256":"{}""#, digest(&other))));
        }
    };
    let part = "post-0001.fmne";
    let swapped = packet("BOOK", |m| m[64].movement_id = "z00".into());
    // The replacement independently reconciles to the same cents and ounces.
    let ok = run(
        &swapped,
        swapped.certificate.certificate_digest,
        "aisc-other",
        0,
    );
    assert!(ok.contains(r#""usd_per_oz_sold":"150001/10000""#));
    check(swapped, "aisc-swapped", part, "posting detail differs", 8);
    let mut repeat = packet("BOOK", |_| {});
    repeat
        .files
        .insert(part.into(), base.files["post-0000.fmne"].clone());
    check(repeat, "aisc-duplicate", part, "repeated posting batch", 8);
    let mut omit = packet("BOOK", |_| {});
    omit.files.remove(part);
    check(omit, "aisc-missing", part, "FMINE-REF-506", 5);
    let mut denominator = packet("BOOK", |_| {});
    denominator.files.insert("sold.oz".into(), b"101".to_vec());
    check(
        denominator,
        "aisc-denominator",
        "sold.oz",
        "sold ounce denominator differs",
        8,
    );
    for (old, new, path) in [
        ("USD accrual", "USD payable", "profile.fmne/basis"),
        ("aisc@wgc-2018", "aisc@wgc-2013", "profile.fmne/definition"),
    ] {
        let mut edited = packet("BOOK", |_| {});
        let profile = edited.files.get_mut("profile.fmne").unwrap();
        let offset = profile
            .windows(old.len())
            .position(|b| b == old.as_bytes())
            .unwrap();
        profile[offset..offset + old.len()].copy_from_slice(new.as_bytes());
        let end = profile.len() - 4;
        let crc = fmine_core::crc32c(&profile[..end]);
        profile[end..].copy_from_slice(&crc.to_le_bytes());
        check(edited, old, path, "cost profile differs", 8);
    }
    let revised = review_with("BOOK", |_| {}, |r| r.export("other-revision").unwrap());
    check(
        revised,
        "aisc-other-rev",
        "certificate.fmne/code_revision",
        "regenerated certificate differs",
        8,
    );
    let mut changed = packet("BOOK", |_| {});
    let c = &base.certificate;
    changed.certificate = Certificate::build(
        &c.subject_kind,
        &c.code_revision,
        c.determinism_class,
        0,
        c.inputs.clone(),
        sha256(b"wrong rate"),
        None,
    )
    .unwrap();
    check(
        changed,
        "aisc-other-output",
        "certificate.fmne/output_digest",
        "regenerated certificate differs",
        8,
    );
}

#[test]
fn offline_aisc_replays_split_movements_and_sold_claim() {
    let mut p = packet("BOOK", |_| {});
    let pin = p.certificate.certificate_digest;
    assert_eq!(p.files.len(), 6);
    let json = run(&p, pin, "aisc-split", 0);
    assert!(json.contains(r#""issuer":"synthetic","code_revision":"test-revision""#));
    assert!(json.contains(&format!(r#""certificate_digest":"{pin}""#)));
    assert!(json.contains(&sha256(&p.files["activity.json"]).to_hex()));
    assert!(json.contains(&sha256(&p.files["map.fmne"]).to_hex()));
    assert!(json.contains(r#""usd_per_oz_sold":"150001/10000""#));
    assert!(json.contains(r#""sold_oz":"100""#));
    assert!(json.contains(r#""included_cents":"150001""#));
    assert_eq!(json.matches(r#""mmr_root""#).count(), 130);
    assert_eq!(
        json,
        run(&packet("BOOK", |m| m.reverse()), pin, "aisc-reverse", 0)
    );
    assert!(run(&p, Digest32([9; 32]), "aisc-pin", 8).contains("FMINE-REF-505"));
    p.files.remove("post-0001.fmne");
    assert!(run(&p, pin, "aisc-omit", 5).contains("FMINE-REF-506"));
}

#[test]
fn exported_directory_is_exclusive_and_respects_scope() {
    let tmp = TempDir::new("aisc-write");
    let dir = tmp.path().join("review");
    review_with(
        "BOOK",
        |_| {},
        |review| {
            let labels = fmine_claim::LabelRegistry::new([], ["W-MNPI"]).unwrap();
            let restricted = Confidentiality::mnpi(labels.wall("W-MNPI").unwrap());
            let blocked = AiscReview {
                classification: &restricted,
                ..review
            };
            assert_eq!(
                blocked.export_to("r", &dir).unwrap_err().code,
                "FMINE-REF-301"
            );
            assert!(!dir.exists());
            let mut other = review.slot.clone();
            other.period = "2026-04".into();
            assert!(
                AiscReview {
                    slot: &other,
                    ..review
                }
                .export("r")
                .is_err()
            );
            let pin = review.export_to("r", &dir).unwrap();
            assert!(review.export_to("r", &dir).is_err());
            let (exit, json) = run_bin(&["aisc", dir.to_str().unwrap(), &pin.to_hex()]);
            assert_eq!(exit, 0, "{json}");
            assert!(json.contains(r#""arithmetic":"verified""#));
            let mut aggregate = review.slot.clone();
            aggregate.granularity = FoldGranularity::AggregateByBucket;
            let packet = AiscReview {
                slot: &aggregate,
                ..review
            }
            .export("r")
            .unwrap();
            let single = run(
                &packet,
                packet.certificate.certificate_digest,
                "aisc-tree",
                0,
            );
            assert!(single.contains(r#""parts":1,"numerator_usd_cents":"150001""#));
        },
    );
    review_with(
        "BOOK",
        |m| {
            for line in &mut m[0].lines {
                line.amount_minor += 1;
            }
        },
        |review| assert!(review.export("r").is_err()),
    );
}

#[test]
fn rehashed_mixed_books_and_repeated_movements_still_fail_replay() {
    let mut p = packet("BOOK", |_| {});
    let original = p.certificate.certificate_digest;
    for (case, other, reason) in [
        ("aisc-mixed", packet("ELSE", |_| {}), "book differs"),
        (
            "aisc-repeat",
            packet("BOOK", |m| m[64].movement_id = "a00".into()),
            "repeated movement",
        ),
        (
            "aisc-substitute",
            packet("BOOK", |m| m[64].movement_id = "z00".into()),
            "digest differs",
        ),
    ] {
        let name = "post-0001.fmne";
        p.files.insert(name.into(), other.files[name].clone());
        assert!(run(&p, original, case, 8).contains("FMINE-REF-505"));
        reject_rehashed(&mut p, case, reason);
    }
}

// Exercise the inner arithmetic and proofs even when the outer checksums agree.
fn reject_rehashed(p: &mut AiscPacket, case: &str, reason: &str) {
    let c = &p.certificate;
    let mut inputs = c.inputs.clone();
    for i in &mut inputs {
        i.sha256 = sha256(&p.files[&i.locator]);
    }
    p.certificate = Certificate::build(
        &c.subject_kind,
        &c.code_revision,
        c.determinism_class,
        0,
        inputs,
        c.output_digest,
        None,
    )
    .unwrap();
    let json = run(p, p.certificate.certificate_digest, case, 8);
    assert!(
        json.contains(reason) && json.contains("input_hashes_verified"),
        "{json}"
    );
}

#[test]
fn independent_reader_checks_all_wire_caps_and_leaf_inclusion() {
    use fmine_core::{Decoder, crc32c};
    let mut p = packet("BOOK", |_| {});
    let name = "post-0000.fmne";
    let original = p.files[name].clone();
    let mut d = Decoder::open_frame(&original, *b"POST", 1, 1).unwrap();
    for _ in 0..5 {
        d.get_str(256).unwrap();
    }
    assert_eq!(d.get_u32().unwrap(), 1);
    d.get_str(3).unwrap();
    d.get_u8().unwrap();
    let rows = original.len() - 4 - d.remaining();
    // Two dimensionless legs, each with a four-byte account, side, USD and cents.
    let legs = original.len() - 4 - 32 - 8 - 2 * (8 + 1 + 7 + 4 + 16) - 4;
    assert_eq!(&original[legs..legs + 4], &2_u32.to_le_bytes());
    let proof = original.windows(3).position(|w| w == b"m00").unwrap();
    for (offset, change, case, reason) in [
        (rows, 129, "aisc-129", "detail count outside"),
        (rows, 128, "aisc-wire", "exceeds 8 KiB"),
        (legs, 33, "aisc-33", "summary count outside"),
        (proof, b'q', "aisc-leaf", "leaf inclusion"),
    ] {
        let mut altered = original.clone();
        altered[offset] = change;
        let end = altered.len() - 4;
        let crc = crc32c(&altered[..end]);
        altered[end..].copy_from_slice(&crc.to_le_bytes());
        p.files.insert(name.into(), altered);
        reject_rehashed(&mut p, case, reason);
    }
    p.files.insert(name.into(), original);
    let profile = p.files.get_mut("profile.fmne").unwrap();
    let basis = profile
        .windows(11)
        .position(|w| w == b"USD accrual")
        .unwrap();
    profile[basis] = b'X';
    let end = profile.len() - 4;
    let crc = crc32c(&profile[..end]);
    profile[end..].copy_from_slice(&crc.to_le_bytes());
    reject_rehashed(&mut p, "aisc-basis", "Rule differs");
}
