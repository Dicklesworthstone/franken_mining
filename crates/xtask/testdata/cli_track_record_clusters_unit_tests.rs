#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_axis_is_required_and_synthetic_projection_keeps_all_missing_members() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let args = |words: &[&str]| words.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for words in [
            vec!["track-record", "clusters", "--synthetic"],
            vec!["track-record", "clusters", "--synthetic", "--axis", "both"],
            vec![
                "track-record",
                "clusters",
                "--synthetic",
                "--axis",
                "year",
                "--axis",
                "site",
            ],
            vec![
                "track-record",
                "clusters",
                "--synthetic",
                "--axis",
                "year",
                "--as-of",
                "2032-02-01",
            ],
            vec![
                "track-record",
                "clusters",
                "--synthetic",
                "--axis",
                "year",
                "--through",
                "2031Q4",
            ],
        ] {
            assert_eq!(
                crate::invoke(&args(&words), &root).0.exit_code,
                2,
                "{words:?}"
            );
        }
        let words = args(&[
            "--json",
            "track-record",
            "--axis",
            "year",
            "clusters",
            "--synthetic",
        ]);
        let (envelope, _) = crate::invoke(&words, &root);
        assert_eq!(envelope.exit_code, 0, "{}", envelope.payload_json);
        assert!(
            envelope
                .payload_json
                .contains("\"schema\":\"fmine.guidance.track-record.clusters.v1\"")
        );
        assert!(
            envelope
                .payload_json
                .contains("\"n_members\":2,\"n_unresolved\":1")
        );
        assert!(
            envelope
                .payload_json
                .contains("\"inference_unavailable\":\"unresolved_members\"")
        );
        assert!(envelope.payload_json.contains("\"source_report\":"));
        assert!(
            envelope
                .rendered_markdown
                .as_ref()
                .unwrap()
                .contains("Equal-cluster mean")
        );
        assert_eq!(envelope, crate::invoke(&words, &root).0);
    }

    #[test]
    fn crossed_mode_keeps_its_schema_limits_and_no_claim_through_the_cli() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let words = [
            "track-record",
            "clusters",
            "--synthetic",
            "--axis",
            "crossed",
            "--json",
        ]
        .map(String::from);
        let (envelope, _) = crate::invoke(&words, &root);
        assert_eq!(envelope.exit_code, 0, "{}", envelope.payload_json);
        assert!(envelope.payload_json.contains(clusters::CROSSED_SCHEMA));
        assert!(
            envelope
                .payload_json
                .contains("guidance.crossed-pigeonhole-bootstrap/1")
        );
        assert!(
            envelope
                .payload_json
                .contains("\"n_members\":2,\"n_unresolved\":1")
        );
        assert!(
            envelope
                .payload_json
                .contains("\"two_way_cluster_robust\":false")
        );
        assert_eq!(envelope.no_claim, Some(clusters::CROSSED_NO_CLAIM));
        assert!(
            envelope
                .rendered_markdown
                .as_ref()
                .unwrap()
                .contains("Equal-cell mean")
        );
        assert_eq!(envelope, crate::invoke(&words, &root).0);
    }

    #[test]
    fn observed_mode_is_explicit_and_renders_unattempted_resampling_diagnostics() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let words = [
            "track-record",
            "clusters",
            "--synthetic",
            "--axis",
            "crossed-observed",
            "--json",
        ]
        .map(String::from);
        let (envelope, _) = crate::invoke(&words, &root);
        assert_eq!(envelope.exit_code, 0, "{}", envelope.payload_json);
        assert!(
            envelope
                .payload_json
                .contains(clusters::CROSSED_OBSERVED_SCHEMA)
        );
        for expected in [
            "\"selected_axis\":\"crossed-observed\"",
            "guidance.crossed-observed-pigeonhole-bootstrap/1",
            "\"n_members\":2,\"n_unresolved\":1",
            "\"bootstrap_replicates_attempted\":null,\"zero_weight_replicates\":null",
            "\"two_way_cluster_robust\":false",
            "\"source_report\":",
        ] {
            assert!(envelope.payload_json.contains(expected), "{expected}");
        }
        assert_eq!(envelope.no_claim, Some(clusters::CROSSED_OBSERVED_NO_CLAIM));
        assert!(
            envelope
                .rendered_markdown
                .as_ref()
                .unwrap()
                .contains("Zero-total-weight resamples: hit rate — not attempted")
        );
        assert_eq!(envelope, crate::invoke(&words, &root).0);
    }
}
