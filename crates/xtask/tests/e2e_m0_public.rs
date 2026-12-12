//! BD-074 [WP-03]: end-to-end verification of `tests/e2e/m0_public.sh` against the compiled real
//! `fmine` binary (zero mocks).
//!
//! Runs the synthetic public-lane suite through `tests/e2e/harness.py` (BD-142), asserting:
//! - byte-identical double-run output (`GATE-BULL-01` rerun clause);
//! - independent `fmine check citations` pass with `uncited_count == 0` (`BD-329` / `FMINE-REF-508`);
//! - structured NDJSON events (`m0_file`, `m0_identity`, `m0_vintage_comparison`, `m0_run`);
//! - isolated negative controls: missing registered file (`exit 5` / `FMINE-REF-506`) and altered
//!   registered file (`exit 8` / `FMINE-REF-505`).

#![cfg(test)]
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn fmine_binary() -> PathBuf {
    for var in ["FMINE_BIN", "FMINE_TEST_BINARY"] {
        if let Some(path) = std::env::var_os(var) {
            return PathBuf::from(path);
        }
    }
    let executable = std::env::current_exe().expect("current T executable");
    let profile = executable
        .ancestors()
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name == "deps" || name == "build")
        })
        .and_then(Path::parent)
        .expect("Cargo profile directory; set FMINE_BIN or FMINE_TEST_BINARY");
    profile.join(format!("fmine{}", std::env::consts::EXE_SUFFIX))
}

#[test]
fn test_bd074_m0_public_e2e_synthetic_double_run_citations_and_refusals() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf();
    let fmine_bin = fmine_binary();
    assert!(
        fmine_bin.is_file(),
        "compiled fmine binary missing at {} (build fmine-cli or set FMINE_BIN)",
        fmine_bin.display()
    );

    let output = Command::new("bash")
        .arg(root.join("tests/e2e/m0_public.sh"))
        .arg("--synthetic")
        .current_dir(&root)
        .env("FMINE_BIN", &fmine_bin)
        .output()
        .expect("execute tests/e2e/m0_public.sh --synthetic");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "BD-074 m0_public.sh --synthetic failed (exit {:?}):\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}",
        output.status.code()
    );
    assert!(
        stdout.contains("\"event\":\"m0_public_e2e\",\"ok\":true,\"lane\":\"synthetic\""),
        "unexpected m0_public.sh summary output:\n{stdout}"
    );
    assert!(
        stdout.contains("\"gate_eligible\":false,\"steps\":5,\"files_logged\":2"),
        "expected synthetic gate_eligible/steps/files_logged in:\n{stdout}"
    );
    assert!(
        stdout.contains("\"uncited_count\":0"),
        "expected uncited_count == 0 in:\n{stdout}"
    );
    let sha = fmine_core::hash::sha256(&std::fs::read(&fmine_bin).expect("fmine bytes")).to_hex();
    assert!(stdout.contains(&format!(r#""binary_sha256":"{sha}""#)));

    let wrong = Command::new("bash")
        .arg(root.join("tests/e2e/m0_public.sh"))
        .args(["--synthetic", "--binary-sha256", &"0".repeat(64)])
        .current_dir(&root)
        .env("FMINE_BIN", &fmine_bin)
        .output()
        .expect("exercise rejected binary digest");
    assert_eq!(wrong.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("binary sha256 mismatch"));
    assert!(wrong.stdout.is_empty());
}
