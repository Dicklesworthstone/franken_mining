//! DESIGN: independent resampling comparisons and source-bound capital-stability CLI parity.
//! Determinism: Exact (seeded integer counts and independent Fraction arithmetic).

#![cfg(test)]
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use fmine_core::hash::{blake3_hash, sha256};
use fmine_core::rand::philox4x32_10;
use fmine_io::omf::json::parse;

fn binary() -> PathBuf {
    if let Some(path) = std::env::var_os("FMINE_TEST_BINARY") {
        return PathBuf::from(path);
    }
    let executable = std::env::current_exe().expect("current T executable");
    let profile = executable
        .ancestors()
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name == "deps" || name == "build")
        })
        .and_then(Path::parent)
        .expect("Cargo profile directory; set FMINE_TEST_BINARY for another layout");
    profile.join(format!("fmine{}", std::env::consts::EXE_SUFFIX))
}

fn oracle() -> Command {
    let mut command = Command::new("python3");
    command
        .args(["-B", "-I"])
        .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/capital_stability_oracle.py"))
        .arg(binary());
    command
}

#[test]
fn bootstrap_selections_and_all_risk_limits_match_independent_fractions() {
    let output = oracle().output().expect("execute capital-stability oracle");
    println!("{}", String::from_utf8_lossy(&output.stdout));
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

// DESIGN (bd-ivt7). Independently rebuild both two-state laws from raw
// Philox blocks, without the production stream, probability tree or sampler.
// The digests pin all 200 Bad counts computed with b3sum and Python integer
// Philox4x32-10 over the little-endian BOOT tuples (seed 229, five draws).
fn bad_counts(denominator: u128, digest: &str) -> Vec<u8> {
    let mut counts = Vec::new();
    for replicate in 0_u32..200 {
        let mut tuple = [0_u8; 32];
        tuple[0] = 229;
        tuple[8..12].copy_from_slice(b"BOOT");
        tuple[12] = 1;
        tuple[20..24].copy_from_slice(&replicate.to_le_bytes());
        let hash = blake3_hash(&tuple);
        let word = |i: usize| u32::from_le_bytes(hash.0[i..i + 4].try_into().expect("four bytes"));
        let block = |i| {
            let [a, b, _, _] = philox4x32_10([i, 0, word(8), word(12)], [word(0), word(4)]);
            u128::from(a) | (u128::from(b) << 32)
        };
        let mut bad = 0;
        for i in 0..5 {
            let x = block(2 * i) | (block(2 * i + 1) << 64);
            // With denominators 2 and 3 the only possible rejected value is zero.
            assert_ne!(x, 0);
            bad += u8::from(x.is_multiple_of(denominator));
        }
        counts.push(bad);
    }
    assert_eq!(sha256(&counts).to_hex(), digest);
    counts
}

fn render_parity(root: &Path, model: &str, counts: &[u8]) -> fmine_cli::Envelope {
    let args = ["decide", "program", model].map(str::to_owned);
    let (envelope, format) = fmine_cli::invoke(&args, root);
    assert_eq!(format, fmine_cli::OutputFormat::Json);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    let json = envelope.to_json();
    assert_eq!(json, fmine_cli::invoke(&args, root).0.to_json());
    let payload = parse(envelope.payload_json.as_bytes()).expect("capital JSON");
    let report = payload.get("program").expect("program");
    let result = report
        .get("summary")
        .and_then(|s| s.get("selection_frequency"))
        .expect("selection");
    let rows = result
        .get("replicates")
        .and_then(|v| v.as_array())
        .expect("replicates");
    assert_eq!(rows.len(), counts.len());
    for (i, (row, bad)) in rows.iter().zip(counts).enumerate() {
        let pair = row
            .get("state_counts")
            .and_then(|v| v.as_array())
            .expect("state counts");
        let n = u64::from(*bad);
        assert_eq!(
            pair.iter().map(|v| v.u64()).collect::<Vec<_>>(),
            [Some(n), Some(5 - n)],
            "replicate {i}"
        );
    }
    println!(
        "{model} seed=229 replicates=200 draws=5 count_differences=0 model={} problem={}",
        report
            .get("digest")
            .and_then(|v| v.as_str())
            .expect("digest"),
        result
            .get("problem_tag")
            .and_then(|v| v.as_str())
            .expect("problem tag")
    );
    let markdown = envelope
        .rendered_markdown
        .as_deref()
        .expect("capital-stability Markdown");
    for (format, expected) in [("json", json.as_str()), ("markdown", markdown)] {
        let output = Command::new(binary())
            .args(&args)
            .args(["--format", format, "--workspace"])
            .arg(root)
            .output()
            .expect("execute actual capital-stability command");
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).expect("UTF-8 report"),
            format!("{expected}\n")
        );
    }
    for field in [
        "\"selection_frequency_status\":\"conditional_weighted_bootstrap\"",
        "\"method\":\"weighted_multinomial\"",
        "\"seed\":\"229\"",
        "\"replicates\":200",
        "\"draws_per_replicate\":5",
        "\"state_counts\":",
        "\"risk_feasible_replicates\":",
        "\"co_winner_replicates\":",
        "\"nominal_runner_up\":",
        "\"definite_flip_frequency\":",
        "\"possible_flip_frequency\":",
        "\"candidate_frequencies\":",
        "\"frequency_lower\":",
        "\"frequency_upper\":",
    ] {
        assert!(envelope.payload_json.contains(field), "missing {field}");
    }
    assert!(markdown.contains("Selection stability"));
    assert!(markdown.contains("Synthetic conditional scenario-law resampling"));
    envelope
}

#[test]
fn adaptive_stability_preserves_library_binary_and_retained_static_reports() {
    let fixture = oracle()
        .arg("--fixture-only")
        .output()
        .expect("create independent adaptive stability fixture");
    assert!(
        fixture.status.success(),
        "{}",
        String::from_utf8_lossy(&fixture.stderr)
    );
    let root = PathBuf::from(
        String::from_utf8(fixture.stdout)
            .expect("UTF-8 fixture path")
            .trim(),
    );
    let counts = bad_counts(
        2,
        "1396b12b35989f398215ab0a72e6c420febea08ad68f986211df1974257374de",
    );
    let envelope = render_parity(&root, "capital-program.toml", &counts);
    for field in [
        "\"schema\":\"fmine.capital-recourse.v1\"",
        "\"static_comparison\":{\"schema\":\"fmine.capital-program.v1\"",
        "\"call_id\":\"study_obligation\"",
        "\"parent_share_after\":\"13/21\"",
        "\"parent_share_after\":\"7/11\"",
        "\"net_adaptive_value_per_share\":\"9/20\"",
    ] {
        assert!(envelope.payload_json.contains(field), "missing {field}");
    }
    assert_eq!(
        envelope
            .rendered_markdown
            .as_deref()
            .expect("adaptive Markdown")
            .matches("\n## Policy `")
            .count(),
        6
    );
}

#[test]
fn checked_in_fragile_choice_example_preserves_its_original_source_bytes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates directory")
        .parent()
        .expect("workspace directory");
    let model = "tests/capital/selection_stability.toml";
    let before = std::fs::read(root.join(model)).expect("checked-in stability example");
    let counts = bad_counts(
        3,
        "551a081c2951baa88c7de7f05e2788b4e3db3e93c14207c28383ebad5cf46dba",
    );
    let envelope = render_parity(root, model, &counts);
    for field in [
        "\"nominal_winners\":[\"bundle_01\"]",
        "\"nominal_runner_up\":[\"bundle_02\"]",
        "\"fragile\":true",
        "\"tail_loss\":\"5/1\"",
        "\"kind\":\"budget_exceeded\"",
    ] {
        assert!(envelope.payload_json.contains(field), "missing {field}");
    }
    assert!(envelope.payload_json.contains(&format!(
        "\"sha256\":\"{}\",\"bytes\":{}}}",
        sha256(&before).to_hex(),
        before.len()
    )));
    assert_eq!(
        std::fs::read(root.join(model)).expect("unchanged stability example"),
        before
    );
}
