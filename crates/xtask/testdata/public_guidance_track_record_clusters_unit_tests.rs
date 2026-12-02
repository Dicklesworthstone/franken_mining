#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_bound_projection_keeps_original_missing_and_later_appearance_separate() {
        let source = super::super::synthetic().unwrap();
        let bytes = source.to_json();
        let projection = assess(source.clone(), Axis::Year).unwrap();
        assert_eq!(projection.source().to_json(), bytes);
        assert_eq!(projection.groups.len(), 2);
        assert!(
            projection
                .groups
                .iter()
                .all(|g| g.assessment.n_members == 2 && g.assessment.n_unresolved == 1)
        );
        assert_ne!(
            projection.groups[0].assessment.years[0].observed_mean_z,
            projection.groups[1].assessment.years[0].observed_mean_z
        );
        assert!(
            projection
                .groups
                .iter()
                .all(|g| g.assessment.bias.unavailable == Some("unresolved_members"))
        );
        let json = projection.to_json();
        assert!(json.contains(&source.digest.to_hex()));
        assert!(json.contains("\"two_way_cluster_robust\":false"));
        assert!(json.contains(&source.rows[0].guidance.doc_sha256));
        assert!(
            projection
                .to_markdown()
                .contains("Complete source comparison")
        );
        assert_eq!(
            projection.to_json(),
            assess(source.clone(), Axis::Year).unwrap().to_json()
        );
        assert_ne!(
            projection.digest(),
            assess(source.clone(), Axis::Site).unwrap().digest()
        );
        let mut tampered = source;
        tampered.rows[0].guidance.token = "200 - 300".into();
        assert_eq!(
            assess(tampered, Axis::Year).unwrap_err().code,
            "FMINE-REF-507"
        );
    }

    #[test]
    fn cached_printed_outcome_cannot_override_the_source_bound_score() {
        let mut source = super::super::synthetic().unwrap();
        let outcome = &mut source.rows[0].first_published;
        let value = Rat::from_integer(115);
        outcome.printed = Some(guidance_scores::PrintedOutcome {
            value,
            interval: Interval {
                lo: value,
                hi: value,
                lo_strict: false,
                hi_strict: false,
            },
        });
        assert_eq!(
            assess(source, Axis::Year).unwrap_err().code,
            "FMINE-REF-507"
        );

        // The legacy renderer indexes the cited source of a score. Refuse malformed public
        // report structures before recomputing their body, so tampering never reaches that index.
        let mut source = super::super::synthetic().unwrap();
        assert!(source.rows[0].first_published.score.is_some());
        source.rows[0].first_published.sources.clear();
        assert_eq!(
            assess(source, Axis::Year).unwrap_err().code,
            "FMINE-REF-507"
        );
    }

    #[test]
    fn crossed_projection_binds_its_policy_and_keeps_original_source_bytes() {
        let source = super::super::synthetic().unwrap();
        let bytes = source.to_json();
        let report = assess(source.clone(), Axis::Crossed).unwrap();
        assert_eq!(report.source().to_json(), bytes);
        assert_eq!(report.groups().len(), 2);
        assert!(
            report
                .groups()
                .iter()
                .all(|g| g.assessment.n_members == 2 && g.assessment.n_unresolved == 1)
        );
        let json = report.to_json();
        assert!(json.contains(CROSSED_SCHEMA));
        assert!(json.contains("\"equal_cell_point\":"));
        assert!(json.contains("\"sampling_axes\":[\"year\",\"site\"]"));
        assert!(json.contains("\"inference_unavailable\":\"unresolved_members\""));
        assert!(json.contains(&source.rows[0].guidance.doc_sha256));
        assert_eq!(report.no_claim(), CROSSED_NO_CLAIM);
        assert!(report.to_markdown().contains("Equal-cell mean"));
        assert!(report.to_markdown().contains("unrepresented"));
        assert_ne!(
            report.digest(),
            assess(source.clone(), Axis::Year).unwrap().digest()
        );
        assert_eq!(json, assess(source, Axis::Crossed).unwrap().to_json());
    }

    #[test]
    fn observed_projection_binds_its_policy_without_dropping_unresolved_sources() {
        let source = super::super::synthetic().unwrap();
        let report = assess(source.clone(), Axis::CrossedObserved).unwrap();
        assert_eq!(report.source().to_json(), source.to_json());
        assert_eq!(report.groups().len(), 2);
        for group in report.groups() {
            assert_eq!(group.assessment.n_members, 2);
            assert_eq!(group.assessment.n_unresolved, 1);
            assert_eq!(group.sources.len(), 2);
            for p in [&group.assessment.hit, &group.assessment.bias] {
                assert_eq!(p.unavailable, Some("unresolved_members"));
                assert_eq!(p.zero_weight_replicates, None);
                assert_eq!(p.interval_90, None);
            }
        }
        assert_eq!(report.groups()[0].selector, "first_published");
        assert_eq!(report.groups()[1].selector, "latest_registered");
        assert!(
            report.groups()[0]
                .sources
                .iter()
                .zip(&report.groups()[1].sources)
                .any(|(first, latest)| first.outcomes != latest.outcomes)
        );
        let json = report.to_json();
        assert!(json.contains(CROSSED_OBSERVED_SCHEMA));
        assert!(json.contains("\"selected_axis\":\"crossed-observed\""));
        assert!(json.contains("\"panel_requirement\":\"declared_cells_only\""));
        assert!(json.contains("\"replicate_normalization\":\"declared_cell_weight_sum\""));
        assert!(
            json.contains(
                "\"bootstrap_replicates_attempted\":null,\"zero_weight_replicates\":null"
            )
        );
        assert!(json.contains(&source.rows[0].guidance.doc_sha256));
        assert_eq!(report.no_claim(), CROSSED_OBSERVED_NO_CLAIM);
        assert!(report.to_markdown().contains("hit rate — not attempted"));
        assert!(report.to_markdown().contains("Complete source comparison"));
        let mut frame = Encoder::new_frame(*b"GTCL", 3);
        frame.put_str(&report.body());
        assert_eq!(report.digest(), blake3_hash(&frame.finish()));
        for axis in [Axis::Year, Axis::Site, Axis::Crossed] {
            let prior = assess(source.clone(), axis).unwrap();
            assert_ne!(report.digest(), prior.digest());
            assert!(!prior.to_json().contains("zero_weight_replicates"));
            assert!(!prior.to_markdown().contains("Zero-total-weight resamples"));
        }
        assert_eq!(
            json,
            assess(source.clone(), Axis::CrossedObserved)
                .unwrap()
                .to_json()
        );
        let mut tampered = source;
        tampered.rows[0].guidance.token = "200 - 300".into();
        assert_eq!(
            assess(tampered, Axis::CrossedObserved).unwrap_err().code,
            "FMINE-REF-507"
        );
    }
}
