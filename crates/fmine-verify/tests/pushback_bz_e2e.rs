//! `NB-22.3` (`bd-vlhi.3`) Layer-`T` End-to-End Verification Suite:
//! - Executes real `fmine plan schedule --solver bz --certificate-currency USD --certificate-horizon strategic`
//!   through `fmine_cli::run` across committed PCPSP & signed-blend fixtures.
//! - Validates the emitted `FMT-ENV-1` JSON envelope via `fmine_mcp::validate_fmt_env_1_json`,
//!   all four `INV-002` authority flags `false`, `bz_decomposition` convergence trace, and
//!   `fmine-mcp` workspace catalog parity (`verbs.toml` / `robot-docs`).
//! - Extracts the sealed `FMT-PCERT-1` bytes and invokes the real standalone `fmine-verify plancert`
//!   binary (asserting exit code `0` with `--inputs-dir <workspace>`).
//! - Flips 1 byte inside the sealed `FMT-PCERT-1` artifact and re-invokes `fmine-verify plancert`,
//!   asserting exit code **`8`** (`FMINE-REF-505` tamper refusal).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use fmine_mcp::{JsonValue, parse_json, validate_fmt_env_1_json, verify_workspace_mcp_parity};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("fmine-pushback-bz-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn json_as_f64(v: &JsonValue) -> Option<f64> {
    match v {
        JsonValue::Int(i) => Some(*i as f64),
        JsonValue::Number(s) => s.parse::<f64>().ok(),
        _ => None,
    }
}

fn hex_decode(hex: &str) -> Vec<u8> {
    assert_eq!(hex.len() % 2, 0, "hex must have even length");
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("valid hex"))
        .collect()
}

fn run_fmine_verify(args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_fmine-verify"))
        .args(args)
        .output()
        .expect("spawn fmine-verify");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    (code, stdout)
}

#[test]
fn nb22_3_live_cli_bz_to_fmine_verify_plancert_and_tamper_exit_8() {
    let root = workspace_root();
    let tmp = TempDir::new("e2e");

    // 1. Verify workspace MCP / verbs.toml parity and robot-docs surface for `--solver bz`.
    let parity = verify_workspace_mcp_parity(&root).expect("verify workspace mcp parity");
    assert!(
        parity.violations.is_empty(),
        "MCP/verbs parity violations: {:?}",
        parity.violations
    );
    let (docs_out, docs_code) = fmine_cli::run(
        &[
            "--json".to_string(),
            "--workspace".to_string(),
            root.display().to_string(),
            "robot-docs".to_string(),
        ],
        &root,
    );
    assert_eq!(docs_code, 0, "robot-docs failed: {docs_out}");
    assert!(
        docs_out.contains("bz_decomposition"),
        "robot-docs missing bz_decomposition documentation"
    );

    // 2. Run real `fmine plan schedule --solver bz` -> extract `FMT-PCERT-1` -> verify with
    //    real `fmine-verify plancert` binary -> flip 1 byte -> assert exit 8!
    for (idx, (name, pcpsp, prec)) in [
        (
            "fractional",
            "tests/planning/fractional.pcpsp",
            "tests/planning/fractional.prec",
        ),
        (
            "lp_guided",
            "tests/planning/lp_guided.pcpsp",
            "tests/planning/lp_guided.prec",
        ),
        (
            "complementary_blend",
            "tests/planning/complementary_blend.pcpsp",
            "tests/planning/complementary_blend.prec",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let argv = vec![
            "--json".to_string(),
            "--workspace".to_string(),
            root.display().to_string(),
            "plan".to_string(),
            "schedule".to_string(),
            "--pcpsp".to_string(),
            pcpsp.to_string(),
            "--prec".to_string(),
            prec.to_string(),
            "--solver".to_string(),
            "bz".to_string(),
            "--bz-iterations".to_string(),
            "64".to_string(),
            "--lp-iterations".to_string(),
            "100000".to_string(),
            "--certificate-currency".to_string(),
            "USD".to_string(),
            "--certificate-horizon".to_string(),
            "strategic".to_string(),
        ];

        let t0 = Instant::now();
        let (stdout, code) = fmine_cli::run(&argv, &root);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1e3;
        assert_eq!(
            code, 0,
            "fmine plan schedule --solver bz failed on {name}: {stdout}"
        );

        let envelope = parse_json(stdout.trim()).expect("parse FMT-ENV-1 envelope");
        validate_fmt_env_1_json(&envelope).expect("valid FMT-ENV-1 with INV-002 all-false");

        let payload = envelope.get("payload").expect("envelope.payload");
        let bz = payload
            .get("bz_decomposition")
            .expect("payload.bz_decomposition");
        assert_eq!(bz.get("solver").and_then(JsonValue::as_str), Some("bz"));
        assert_eq!(bz.get("verdict").and_then(JsonValue::as_str), Some("PASS"));
        assert_eq!(bz.get("converged").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(
            bz.get("reserve_disclosure_claim")
                .and_then(JsonValue::as_bool),
            Some(false)
        );
        assert_eq!(
            bz.get("execution_authorized").and_then(JsonValue::as_bool),
            Some(false)
        );
        assert_eq!(
            bz.get("geotechnical_signoff").and_then(JsonValue::as_bool),
            Some(false)
        );
        assert_eq!(
            bz.get("regulatory_compliance_claim")
                .and_then(JsonValue::as_bool),
            Some(false)
        );

        let iters = bz
            .get("iterations")
            .and_then(JsonValue::as_i64)
            .expect("bz.iterations");
        let primal_obj = bz
            .get("primal_objective")
            .and_then(json_as_f64)
            .expect("bz.primal_objective");
        let safe_dual = bz
            .get("safe_dual_upper_hi")
            .and_then(json_as_f64)
            .expect("bz.safe_dual_upper_hi");
        let rel_gap = bz
            .get("relative_gap")
            .and_then(json_as_f64)
            .expect("bz.relative_gap");
        assert!(rel_gap <= 1e-6, "{name}: BZ rel_gap {rel_gap} > 1e-6");

        let cert_obj = payload.get("plan_certificate").expect("plan_certificate");
        let bytes_hex = cert_obj
            .get("bytes_hex")
            .and_then(JsonValue::as_str)
            .expect("plan_certificate.bytes_hex");
        let raw_cert = hex_decode(bytes_hex);
        let cert_path = tmp.path().join(format!("{idx}_{name}.pcert"));
        fs::write(&cert_path, &raw_cert).expect("write pcert");

        // Offline verify via real `fmine-verify plancert` binary -> exit 0!
        let (v_code, v_out) = run_fmine_verify(&[
            "plancert",
            cert_path.to_str().expect("utf8 path"),
            "--inputs-dir",
            root.to_str().expect("utf8 root"),
        ]);
        assert_eq!(
            v_code, 0,
            "fmine-verify plancert failed on valid {name} cert: {v_out}"
        );
        assert!(
            v_out.contains("\"status\":\"verified\""),
            "unexpected verify stdout: {v_out}"
        );
        assert!(v_out.contains("\"reserve_disclosure_claim\":false"));
        assert!(v_out.contains("\"execution_authorized\":false"));
        assert!(v_out.contains("\"geotechnical_signoff\":false"));
        assert!(v_out.contains("\"regulatory_compliance_claim\":false"));

        // Planted tamper negative control: flip 1 byte in certificate -> exit 8 (`FMINE-REF-505`)!
        let mut tampered = raw_cert.clone();
        let mid = tampered.len() / 2;
        tampered[mid] ^= 0x01;
        let tamper_path = tmp.path().join(format!("{idx}_{name}_tampered.pcert"));
        fs::write(&tamper_path, &tampered).expect("write tampered pcert");
        let (t_code, t_out) = run_fmine_verify(&[
            "plancert",
            tamper_path.to_str().expect("utf8 tamper path"),
            "--inputs-dir",
            root.to_str().expect("utf8 root"),
        ]);
        assert_eq!(
            t_code, 8,
            "1-byte tampered certificate must exit 8 (FMINE-REF-505), got {t_code}: {t_out}"
        );

        println!(
            "{{\"instance\":\"{name}\",\"solver\":\"bz\",\"iters\":{iters},\"primal_obj\":{primal_obj:.6e},\"safe_dual_bound\":{safe_dual:.6e},\"rel_gap\":{rel_gap:.6e},\"elapsed_ms\":{elapsed_ms:.3},\"status\":\"verified_and_tamper_checked\",\"verdict\":\"PASS\"}}"
        );
    }
}
