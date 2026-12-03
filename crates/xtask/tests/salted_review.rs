//! End-to-end tests for `xtask salted-review` (`BD-357`, `bd-kftl.1`, `bd-kftl.2`).
//!
//! Verifies exact Clopper–Pearson known answers, sealed `ReviewKey` BLAKE3 commitments,
//! reviewer-safe packet generation, `RISK-32` basis-switch exclusion, and key-isolation guards.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_evidence::RefusalCode;
use xtask::review::{parse_salted_review_args, run_salted_review};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fmine-xtask-review-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn extract_json_str<'a>(line: &'a str, key: &str) -> &'a str {
    let needle = format!("\"{key}\":\"");
    let start = line.find(&needle).expect("key present") + needle.len();
    let end = line[start..].find('"').expect("closing quote") + start;
    &line[start..end]
}

#[test]
fn salted_review_estimate_known_answers_and_refusals() {
    let tmp = TempDir::new("est");

    // BD-357.S1 known answers at alpha = 0.05 (4-decimal accuracy, exact 0.0 / 1.0 edges).
    let cases = [
        ("0", "5", "0.0000", "0.5218"),
        ("2", "5", "0.0527", "0.8534"),
        ("3", "5", "0.1466", "0.9473"),
        ("5", "5", "0.4782", "1.0000"),
        ("0", "10", "0.0000", "0.3085"),
        ("8", "10", "0.4439", "0.9748"),
        ("10", "10", "0.6915", "1.0000"),
    ];
    for (x, n, exp_lo, exp_hi) in cases {
        let cmd = parse_salted_review_args(&argv(&["estimate", "--caught", x, "--total", n]))
            .expect("parse estimate");
        let out = run_salted_review(&tmp.0, &cmd).expect("estimate succeeds");
        assert!(
            out.contains(&format!("[{exp_lo}, {exp_hi}]")),
            "{x}/{n}: expected [{exp_lo}, {exp_hi}], got {out}"
        );
    }

    let json_cmd = parse_salted_review_args(&argv(&[
        "estimate", "--caught", "3", "--total", "5", "--alpha", "0.05", "--json",
    ]))
    .expect("parse json estimate");
    let json_out = run_salted_review(&tmp.0, &json_cmd).expect("json estimate");
    assert!(json_out.contains("\"command\":\"salted-review estimate\""));
    assert!(json_out.contains("\"lower\":0.1466"), "got: {json_out}");
    assert!(json_out.contains("\"upper\":0.9472"), "got: {json_out}");

    // Invalid inputs refuse (never clamp) with FMINE-REF-109.
    for bad in [
        vec!["estimate", "--caught", "0", "--total", "0"],
        vec!["estimate", "--caught", "6", "--total", "5"],
        vec!["estimate", "--caught", "1", "--total", "5", "--alpha", "0"],
        vec!["estimate", "--caught", "1", "--total", "5", "--alpha", "1"],
    ] {
        let cmd = parse_salted_review_args(&argv(&bad)).expect("args parse");
        let err = run_salted_review(&tmp.0, &cmd).expect_err("must refuse");
        assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
    }
}

#[test]
fn salted_review_build_packet_verify_key_and_security_guards_e2e() {
    let tmp = TempDir::new("packet");
    let real_file = tmp.0.join("real_01.txt");
    fs::write(
        &real_file,
        "bd-9001 closed with commit:abcdef1 and test:fmine-core::hash::tests::sha256_empty",
    )
    .unwrap();

    let spec_path = tmp.0.join("round1_spec.toml");
    let spec_toml = r#"schema = "fmine.review-packet-spec.v1"
round_id = "round-2026-12-beads"

[[real]]
path = "real_01.txt"

[[real]]
body = "bd-9002 closed with commit:1234567 and record:docs/delivery/GATE-LAYERS-00.md"

[[seed]]
class = "S1"
body = "bd-9901 closed citing test:fmine-core::tests::unrelated_helper"

[[seed]]
class = "S3"
body = "bd-9902 cites Barrick_Q2_2026_Mine_Stats.xlsx:QTD!Z99 (non-existent cell)"
"#;
    fs::write(&spec_path, spec_toml).unwrap();

    let out_dir = tmp.0.join("reviewer_packet");
    let key_out = tmp.0.join("sealed_keys/round1.key.toml");
    let nonce_hex = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";

    // 1. Build packet & isolated sealed key.
    let build_cmd = parse_salted_review_args(&argv(&[
        "build-packet",
        "--spec",
        spec_path.to_str().unwrap(),
        "--out-dir",
        out_dir.to_str().unwrap(),
        "--key-out",
        key_out.to_str().unwrap(),
        "--nonce-hex",
        nonce_hex,
        "--json",
    ]))
    .expect("parse build-packet");
    let ndjson = run_salted_review(&tmp.0, &build_cmd).expect("build packet");
    let lines: Vec<&str> = ndjson.lines().collect();
    assert_eq!(lines.len(), 5, "4 item lines + 1 summary line: {ndjson}");
    for item_line in &lines[..4] {
        assert!(item_line.contains("\"item_id\":\"item-"));
        assert!(!item_line.contains("class"));
        assert!(!item_line.contains("salted"));
        assert!(!item_line.contains("S1"));
        assert!(!item_line.contains("S3"));
    }
    let summary = lines[4];
    assert!(summary.contains("\"items\":4"));
    let commitment = extract_json_str(summary, "commitment");
    assert_eq!(commitment.len(), 64);

    // Reviewer packet contains manifest (`packet = "salted"` per RISK-32) + 4 items and zero key/class leakage.
    let manifest_text = fs::read_to_string(out_dir.join("review-packet.toml")).unwrap();
    assert!(manifest_text.contains("packet = \"salted\""));
    assert!(manifest_text.contains("round-2026-12-beads"));
    assert!(!manifest_text.contains("S1"));
    assert!(!manifest_text.contains("S3"));
    assert!(!manifest_text.contains(nonce_hex));
    for idx in 1..=4 {
        assert!(out_dir.join(format!("items/item-{idx:04}.txt")).is_file());
    }

    // 2. Verify sealed key passes against commitment and is written mode 0600 on Unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(&key_out).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o600,
            "sealed review key must be owner-read/write only (0600)"
        );
    }
    let verify_cmd = parse_salted_review_args(&argv(&[
        "verify-key",
        "--key",
        key_out.to_str().unwrap(),
        "--commitment",
        commitment,
        "--json",
    ]))
    .expect("parse verify-key");
    let verify_out = run_salted_review(&tmp.0, &verify_cmd).expect("key verifies");
    assert!(verify_out.contains("\"verified\":true"));
    assert!(verify_out.contains("\"salted_items\":2"));

    // 3. Tampering with one seed class in key fails verification with FMINE-REF-505.
    let key_text = fs::read_to_string(&key_out).unwrap();
    let tampered_path = tmp.0.join("sealed_keys/tampered.key.toml");
    fs::write(&tampered_path, key_text.replace("\"S1\"", "\"S2\"")).unwrap();
    let bad_verify = parse_salted_review_args(&argv(&[
        "verify-key",
        "--key",
        tampered_path.to_str().unwrap(),
        "--commitment",
        commitment,
    ]))
    .expect("parse bad verify");
    let tamper_err = run_salted_review(&tmp.0, &bad_verify).expect_err("tampered key must fail");
    assert_eq!(tamper_err.code, RefusalCode::DigestMismatch505.as_str());

    // 4. Re-running build-packet against existing key_out or populated out_dir refuses overwrite (FMINE-REF-507).
    let overwrite_err =
        run_salted_review(&tmp.0, &build_cmd).expect_err("must not overwrite existing key");
    assert_eq!(
        overwrite_err.code,
        RefusalCode::FrozenRecordMutation507.as_str()
    );
    let reuse_dir_cmd = parse_salted_review_args(&argv(&[
        "build-packet",
        "--spec",
        spec_path.to_str().unwrap(),
        "--out-dir",
        out_dir.to_str().unwrap(),
        "--key-out",
        tmp.0
            .join("sealed_keys/round1_fresh.key.toml")
            .to_str()
            .unwrap(),
        "--nonce-hex",
        nonce_hex,
    ]))
    .expect("parse reuse dir args");
    let reuse_dir_err = run_salted_review(&tmp.0, &reuse_dir_cmd)
        .expect_err("must not overwrite populated packet dir");
    assert_eq!(
        reuse_dir_err.code,
        RefusalCode::FrozenRecordMutation507.as_str()
    );

    // 5. Key path inside reviewer packet dir refuses (FMINE-REF-301 key isolation).
    let leaky_key_cmd = parse_salted_review_args(&argv(&[
        "build-packet",
        "--spec",
        spec_path.to_str().unwrap(),
        "--out-dir",
        tmp.0.join("pkt2").to_str().unwrap(),
        "--key-out",
        tmp.0.join("pkt2/leaked_key.toml").to_str().unwrap(),
    ]))
    .expect("parse leaky key args");
    let iso_err =
        run_salted_review(&tmp.0, &leaky_key_cmd).expect_err("key inside packet dir must refuse");
    assert_eq!(iso_err.code, RefusalCode::MnpiWall301.as_str());

    // 6. RISK-32: basis-switch seed class is permanently excluded (FMINE-REF-301).
    let basis_spec = tmp.0.join("basis_switch.toml");
    fs::write(
        &basis_spec,
        r#"schema = "fmine.review-packet-spec.v1"
round_id = "round-forbidden"

[[seed]]
class = "basis-switch"
body = "forbidden issuer-attributed false number"
"#,
    )
    .unwrap();
    let basis_cmd = parse_salted_review_args(&argv(&[
        "build-packet",
        "--spec",
        basis_spec.to_str().unwrap(),
        "--out-dir",
        tmp.0.join("pkt_forbidden").to_str().unwrap(),
        "--key-out",
        tmp.0
            .join("sealed_keys/forbidden.key.toml")
            .to_str()
            .unwrap(),
        "--nonce-hex",
        nonce_hex,
    ]))
    .expect("parse basis-switch args");
    let basis_err =
        run_salted_review(&tmp.0, &basis_cmd).expect_err("basis-switch must be refused");
    assert_eq!(basis_err.code, RefusalCode::MnpiWall301.as_str());
    assert!(basis_err.what.contains("RISK-32"));

    // 7. Tampering with the commitment_hex header inside key.toml itself refuses (FMINE-REF-505),
    // even when --commitment passes the original valid commitment.
    let fake_commit = "0".repeat(64);
    let bad_hdr_path = tmp.0.join("sealed_keys/bad_header.key.toml");
    fs::write(&bad_hdr_path, key_text.replace(commitment, &fake_commit)).unwrap();
    let bad_hdr_cmd = parse_salted_review_args(&argv(&[
        "verify-key",
        "--key",
        bad_hdr_path.to_str().unwrap(),
        "--commitment",
        commitment,
    ]))
    .expect("parse bad header verify");
    let bad_hdr_err =
        run_salted_review(&tmp.0, &bad_hdr_cmd).expect_err("forged commitment_hex must refuse");
    assert_eq!(bad_hdr_err.code, RefusalCode::DigestMismatch505.as_str());

    // 8. Protected workspace paths (.beads/ and corpus_of_input_docs/) refuse --key-out (FMINE-REF-301).
    for protected in [
        ".beads/leaked.key.toml",
        "corpus_of_input_docs/leaked.key.toml",
    ] {
        let prot_cmd = parse_salted_review_args(&argv(&[
            "build-packet",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out-dir",
            tmp.0.join("pkt_prot").to_str().unwrap(),
            "--key-out",
            tmp.0.join(protected).to_str().unwrap(),
            "--nonce-hex",
            nonce_hex,
        ]))
        .expect("parse protected key-out args");
        let prot_err = run_salted_review(&tmp.0, &prot_cmd)
            .expect_err("key-out inside protected dir must refuse");
        assert_eq!(
            prot_err.code,
            RefusalCode::MnpiWall301.as_str(),
            "protected={protected}"
        );
    }

    // 9. Broken symlink at --key-out is detected via symlink_metadata and refused (FMINE-REF-507).
    #[cfg(unix)]
    {
        let dangling_key = tmp.0.join("sealed_keys/dangling.key.toml");
        std::os::unix::fs::symlink(tmp.0.join("does_not_exist.toml"), &dangling_key).unwrap();
        let dangling_cmd = parse_salted_review_args(&argv(&[
            "build-packet",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out-dir",
            tmp.0.join("pkt_dangling").to_str().unwrap(),
            "--key-out",
            dangling_key.to_str().unwrap(),
            "--nonce-hex",
            nonce_hex,
        ]))
        .expect("parse dangling key args");
        let dangling_err = run_salted_review(&tmp.0, &dangling_cmd)
            .expect_err("dangling symlink at key-out must refuse overwrite");
        assert_eq!(
            dangling_err.code,
            RefusalCode::FrozenRecordMutation507.as_str()
        );
    }
}
