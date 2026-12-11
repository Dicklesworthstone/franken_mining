//! CLI integration test for `fmine plan schedule --solver bz` (`NB-22.2`): verifies
//! Bienstock–Zuckerberg JSON convergence output, `FMT-PCERT-1` sealing + offline decode,
//! `INV-002` all-false, and invalid flag negative controls.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;

use fmine_cli::schedule::{self, ScheduleSolver};
use fmine_core::plan_cert::PlanCertificate;

fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
}

fn hex_decode(hex: &str) -> Vec<u8> {
    assert_eq!(hex.len() % 2, 0, "hex string must have even length");
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("valid hex byte"))
        .collect()
}

fn extract_json_string_field<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":\"");
    let start = json.find(&needle)? + needle.len();
    let rest = &json[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

#[test]
fn cli_plan_schedule_solver_bz_emits_convergence_trace_and_verifiable_plancert() {
    for (pcpsp, prec) in [
        (
            "tests/planning/fractional.pcpsp",
            "tests/planning/fractional.prec",
        ),
        (
            "tests/planning/lp_guided.pcpsp",
            "tests/planning/lp_guided.prec",
        ),
        (
            "tests/planning/complementary_blend.pcpsp",
            "tests/planning/complementary_blend.prec",
        ),
    ] {
        let args: Vec<String> = [
            "plan",
            "schedule",
            "--pcpsp",
            pcpsp,
            "--prec",
            prec,
            "--solver",
            "bz",
            "--bz-iterations",
            "64",
            "--lp-iterations",
            "100000",
            "--certificate-currency",
            "USD",
            "--certificate-horizon",
            "strategic",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let cmd = schedule::parse(&args).expect("parse --solver bz");
        assert_eq!(cmd.solver, ScheduleSolver::Bz);
        assert_eq!(cmd.bz_iterations, Some(64));
        assert_eq!(cmd.lp_iterations, Some(100_000));

        let env = schedule::execute(&cmd, repo_root());
        assert!(
            env.refusal.is_none(),
            "schedule --solver bz refused on {pcpsp}: {:?}",
            env.refusal
        );
        let payload = env.payload_json.as_str();
        assert!(
            payload.contains("\"bz_decomposition\":{"),
            "missing bz_decomposition in {payload}"
        );
        assert!(payload.contains("\"solver\":\"bz\""));
        assert!(payload.contains("\"verdict\":\"PASS\""));
        assert!(payload.contains("\"reserve_disclosure_claim\":false"));
        assert!(payload.contains("\"execution_authorized\":false"));
        assert!(payload.contains("\"geotechnical_signoff\":false"));
        assert!(payload.contains("\"regulatory_compliance_claim\":false"));

        // Extract and offline-verify the sealed FMT-PCERT-1 PlanCertificate frame.
        let bytes_hex =
            extract_json_string_field(payload, "bytes_hex").expect("plan_certificate.bytes_hex");
        let raw = hex_decode(bytes_hex);
        let cert = PlanCertificate::from_bytes(&raw).expect("offline decode FMT-PCERT-1");
        assert!(!cert.reserve_disclosure_claim);
        assert!(!cert.execution_authorized);
        assert!(!cert.geotechnical_signoff);
        assert!(!cert.regulatory_compliance_claim);
        assert!(cert.opt_gap_numerator.is_some_and(|g| g >= 0));
    }
}

#[test]
fn cli_plan_schedule_solver_flag_negative_controls() {
    let parse_vec = |items: &[&str]| {
        let args: Vec<String> = items.iter().map(|s| (*s).to_string()).collect();
        schedule::parse(&args)
    };

    // Unsupported solver name.
    assert!(
        parse_vec(&[
            "plan", "schedule", "--pcpsp", "a.pcpsp", "--prec", "a.prec", "--solver", "magic"
        ])
        .is_err()
    );
    // --bz-iterations without --solver bz.
    assert!(
        parse_vec(&[
            "plan",
            "schedule",
            "--pcpsp",
            "a.pcpsp",
            "--prec",
            "a.prec",
            "--bz-iterations",
            "16"
        ])
        .is_err()
    );
    // --lp-guidance combined with --solver bz.
    assert!(
        parse_vec(&[
            "plan",
            "schedule",
            "--pcpsp",
            "a.pcpsp",
            "--prec",
            "a.prec",
            "--solver",
            "bz",
            "--lp-guidance"
        ])
        .is_err()
    );
    // --lp-iterations with --solver lagrangian.
    assert!(
        parse_vec(&[
            "plan",
            "schedule",
            "--pcpsp",
            "a.pcpsp",
            "--prec",
            "a.prec",
            "--solver",
            "lagrangian",
            "--lp-iterations",
            "1000"
        ])
        .is_err()
    );
}
