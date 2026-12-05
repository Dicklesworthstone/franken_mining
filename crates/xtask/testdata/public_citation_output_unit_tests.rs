#[cfg(test)]
mod tests {
    use super::*;
    use fmine_core::rand::{PhiloxStream, RngKey};

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn payload(fields: &str) -> String {
        format!("{{\"sources\":[{{\"file\":\"Synthetic.xlsx\",\"sha256\":\"{SHA}\"}}],{fields}}}")
    }

    fn extracted(value: &str) -> String {
        format!("{{\"v\":{value},\"at\":\"Synthetic.xlsx:Q1 2030!C8\",\"sha256\":\"{SHA}\"}}")
    }

    fn paths(text: &str) -> Vec<(String, &'static str)> {
        uncited(text)
            .into_iter()
            .map(|f| (f.path, f.kind))
            .collect()
    }

    #[test]
    fn extracted_and_derived_negative_exponent_values_keep_citations() {
        let text = payload(&format!(
            "\"printed\":{},\"computed\":{{\"v\":-2.5e-3,\"rule\":\"aisc.footing.residual\",\"rules_version\":\"m0-ledger/1\",\"in\":[\"Synthetic.xlsx:Q1 2030!C8\"]}},\"reason\":\"See E822 and R7-C038\",\"text\":\"é\\\"\\\\\\uD83D\\uDE80\"",
            extracted("350")
        ));
        assert_eq!(uncited(&text), []);
    }

    #[test]
    fn uncited_numbers_keep_exact_nested_and_escaped_paths() {
        assert_eq!(
            paths(
                r#"{"rogue":1637,"identity_ledger":{"exceptions":[{"amount":2}]},"a.b":[-2.5e-3]}"#
            ),
            vec![
                (
                    "$.identity_ledger.exceptions[0].amount".into(),
                    "uncited_number"
                ),
                ("$.rogue".into(), "uncited_number"),
                ("$[\"a.b\"][0]".into(), "uncited_number"),
            ]
        );
        assert_eq!(paths("12"), vec![("$".into(), "uncited_number")]);
    }

    #[test]
    fn missing_digest_unregistered_source_and_digest_mismatch_refuse() {
        for (citation, path, kind) in [
            (
                r#"{"v":1,"at":"Synthetic.xlsx:Q1 2030!C8"}"#.to_owned(),
                "$.x.sha256",
                "invalid_source_digest",
            ),
            (
                extracted("1").replace("Synthetic.xlsx:", "Unknown.xlsx:"),
                "$.x.at",
                "unregistered_source",
            ),
            (
                extracted("1").replace(SHA, &"a".repeat(64)),
                "$.x.sha256",
                "source_digest_mismatch",
            ),
            (
                extracted("1").replace("Q1 2030!C8", "not-a-cell"),
                "$.x.at",
                "invalid_source_locator",
            ),
        ] {
            assert_eq!(
                paths(&payload(&format!("\"x\":{citation}"))),
                vec![(path.into(), kind)]
            );
        }
    }

    #[test]
    fn missing_inputs_unknown_rule_version_and_mixed_modes_refuse() {
        let base = r#"{"v":1,"rule":"aisc.footing.residual","rules_version":"m0-ledger/1","in":["Synthetic.xlsx:Q1 2030!C8"]}"#;
        for (citation, path, kind) in [
            (
                base.replace(",\"in\":[\"Synthetic.xlsx:Q1 2030!C8\"]", ""),
                "$.x.in",
                "missing_derivation_inputs",
            ),
            (
                base.replace("aisc.footing.residual", "invented"),
                "$.x.rule",
                "unknown_rule",
            ),
            (
                base.replace("m0-ledger/1", "m0-ledger/999"),
                "$.x.rules_version",
                "unknown_rules_version",
            ),
            (
                base.replace("\"v\":1", "\"v\":1,\"at\":\"Synthetic.xlsx:Q1 2030!C8\""),
                "$.x",
                "mixed_citation_modes",
            ),
        ] {
            assert_eq!(
                paths(&payload(&format!("\"x\":{citation}"))),
                vec![(path.into(), kind)]
            );
        }
    }

    #[test]
    fn instance_selectors_check_exact_counts_including_zero() {
        let make = |value, selector| {
            format!(
                "{{\"instances\":[{{\"family\":\"tcc_footing\",\"state\":\"i\"}},{{\"family\":\"aisc_footing\",\"state\":\"iii\"}}],\"n\":{{\"v\":{value},\"rule\":\"ledger.instance_count\",\"rules_version\":\"m0-ledger/1\",\"of\":\"{selector}\"}}}}"
            )
        };
        for (value, selector) in [
            (2, "instances"),
            (1, "instances[state=i]"),
            (0, "instances[family=tcc_footing,state=iii]"),
        ] {
            assert_eq!(uncited(&make(value, selector)), []);
        }
        assert_eq!(
            paths(&make(2, "instances[state=i]")),
            vec![("$.n.v".into(), "count_mismatch")]
        );
        for selector in [
            "instances[]",
            "missing",
            "instances[state=imagined]",
            "instances[state=i,state=iii]",
            "instances[subject=mine]",
        ] {
            assert_eq!(
                paths(&make(0, selector)),
                vec![("$.n.of".into(), "invalid_count_selector")]
            );
        }
    }

    #[test]
    fn ledger_refusal_counts_are_validated_as_nested_citations() {
        let body = r#"{"instances":[{"family":"tcc_footing","state":"v"}],"identity_ledger":{"totals":{"v":{"v":1,"rule":"ledger.instance_count","rules_version":"m0-ledger/1","of":"instances[state=v]"}},"by_family":{"tcc_footing":{"basis":"declared","v":{"v":1,"rule":"ledger.instance_count","rules_version":"m0-ledger/1","of":"instances[family=tcc_footing,state=v]"}}}}}"#;
        assert_eq!(uncited(body), []);
        assert_eq!(uncited(&format!(r#"{{"schema_version":"fmine.env.v1","payload":{body}}}"#)), []);
        assert_eq!(
            paths(&body.replacen(r#""v":{"v":1"#, r#""v":{"v":0"#, 1)),
            vec![("$.identity_ledger.totals.v.v".into(), "count_mismatch")]
        );
        assert_eq!(
            paths(r#"{"identity_ledger":{"totals":{"v":1}}}"#),
            vec![("$.identity_ledger.totals.v".into(), "uncited_number")]
        );
    }

    #[test]
    fn malformed_json_duplicate_sources_and_prose_digits_are_findings() {
        for text in [r#"{"a":01}"#, r#"{"a":1,"a":2}"#, r#"{"a":"\uD800"}"#] {
            assert_eq!(paths(text), vec![("$".into(), "malformed_json")]);
        }
        let text = format!(
            "{{\"sources\":[{{\"file\":\"f\",\"sha256\":\"{SHA}\"}},{{\"file\":\"f\",\"sha256\":\"{SHA}\"}}]}}"
        );
        assert_eq!(
            paths(&text),
            vec![("$.sources[1]".into(), "duplicate_source")]
        );
        assert_eq!(
            paths(
                r#"{"reason":"value 10","why":"E8223","missing_fact":"R7-C038x","rule_text":"E822 R7-C038","no_claim":"No assertion"}"#
            ),
            vec![
                ("$.missing_fact".into(), "number_in_prose"),
                ("$.reason".into(), "number_in_prose"),
                ("$.why".into(), "number_in_prose"),
            ]
        );
    }

    #[test]
    fn envelope_audits_payload_without_misclassifying_protocol_exit_code() {
        assert_eq!(
            paths(r#"{"schema_version":"fmine.env.v1","exit_code":0,"payload":{"rogue":1}}"#),
            vec![("$.payload.rogue".into(), "uncited_number")]
        );
        assert_eq!(
            paths(r#"{"schema_version":"fmine.env.v1","payload":null}"#),
            vec![("$.payload".into(), "invalid_envelope_payload")]
        );
        assert_eq!(
            uncited(r#"{"schema_version":"fmine.env.v1","exit_code":0,"payload":{}}"#),
            []
        );
    }

    #[test]
    fn malformed_citations_and_missing_populations_never_pass() {
        for text in [
            payload(
                "\"x\":{\"v\":\"1\",\"at\":\"Synthetic.xlsx:Q1 2030!C8\",\"sha256\":\"invalid\"}",
            ),
            payload(
                "\"x\":{\"v\":1,\"rule\":\"aisc.footing.residual\",\"rules_version\":\"m0-ledger/1\",\"in\":[]}",
            ),
            payload(
                "\"x\":{\"v\":1,\"rule\":\"aisc.footing.residual\",\"rules_version\":\"m0-ledger/1\",\"in\":[\"Unknown.xlsx:Q1 2030!C8\"]}",
            ),
            payload(
                "\"x\":{\"v\":0,\"rule\":\"ledger.instance_count\",\"rules_version\":\"m0-ledger/1\",\"of\":\"instances\"}",
            ),
            payload(
                "\"instances\":[{}],\"x\":{\"v\":0,\"rule\":\"ledger.instance_count\",\"rules_version\":\"m0-ledger/1\",\"of\":\"instances[state=i]\"}",
            ),
            r#"{"sources":{},"x":{"v":1,"at":"file:sheet!A1","sha256":"invalid"}}"#.into(),
        ] {
            assert!(!uncited(&text).is_empty(), "{text}");
        }
        let text = " ".repeat(MAX_CITATION_JSON_BYTES + 1);
        assert_eq!(paths(&text), vec![("$".into(), "input_too_large")]);
    }

    #[test]
    fn seeded_mixed_trees_find_only_injected_numeric_leaves() {
        let mut rng = PhiloxStream::new(RngKey {
            seed_root: 329,
            partition: 0,
            domain: 0,
            var_group: 0,
            realization: 0,
            brick: 0,
        });
        for _ in 0..10_000 {
            let mut values = Vec::new();
            let mut expected = Vec::new();
            for index in 0..8 {
                if rng.next_u64() & 1 == 0 {
                    values.push(extracted("-2.5e-3"));
                } else {
                    values.push(r#"{"nested":[7]}"#.into());
                    expected.push((format!("$.values[{index}].nested[0]"), "uncited_number"));
                }
            }
            assert_eq!(
                paths(&payload(&format!("\"values\":[{}]", values.join(",")))),
                expected
            );
        }
    }
}
