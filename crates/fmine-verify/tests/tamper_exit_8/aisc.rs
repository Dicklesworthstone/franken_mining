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

fn packet(book_id: &str, change: impl FnOnce(&mut [SourceMovement])) -> AiscPacket {
    review_with(book_id, change, |review| {
        review.export("test-revision").unwrap()
    })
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
