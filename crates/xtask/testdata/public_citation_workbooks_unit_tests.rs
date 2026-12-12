#[cfg(test)]
mod tests {
    use super::*;
    use fmine_io::omf::json;
    use fmine_io::xlsx::{
        MinimalCell, MinimalSheet, MinimalStyles, Workbook, build_minimal_xlsx_styled,
    };

    pub(super) fn arithmetic_source() -> crate::LoadedSource {
        let number = |cell: &str, raw: &str, xf| {
            (
                cell.into(),
                MinimalCell::Styled {
                    raw: raw.into(),
                    xf,
                },
            )
        };
        let bytes = build_minimal_xlsx_styled(
            &[MinimalSheet {
                name: "Figures".into(),
                hidden: false,
                cells: vec![
                    number("A1", "79", 0),
                    number("A2", "68", 0),
                    number("A3", "-3", 0),
                    ("A4".into(), MinimalCell::Text("-".into())),
                    number("A5", "100.4", 1),
                    number("A6", "0", 2),
                    number("A7", "0.5", 0),
                    ("A8".into(), MinimalCell::Text("label".into())),
                    ("A9".into(), MinimalCell::Error("#REF!".into())),
                    number("A10", "9007199254740992", 0),
                    number("A11", "0.27", 3),
                    number("A12", "0", 0),
                    number("A13", "-79", 0),
                ],
            }],
            Some(&MinimalStyles {
                num_fmts: vec![(164, r#"0;(0);"-""#.into())],
                xfs: vec![0, 1, 164, 9],
            }),
        );
        crate::load_synthetic(vec![(
            "arithmetic.xlsx",
            crate::sources::SourceKind::AiscReconciliation,
            "2030Q1",
            bytes,
        )])
        .unwrap()
        .remove(0)
    }

    fn equation(rule: &str, submitted: &str, inputs: &[&str], name: Option<&str>) -> Json {
        let inputs = inputs
            .iter()
            .map(|at| crate::js(&format!("arithmetic.xlsx:Figures!{at}")))
            .collect::<Vec<_>>()
            .join(",");
        let name = name.map_or(String::new(), |name| {
            format!(r#", "name":{}"#, crate::js(name))
        });
        json::parse(
            format!(
                r#"{{"v":{submitted},"rule":"{rule}","rules_version":"m0-ledger/1","in":[{inputs}]{name}}}"#
            )
            .as_bytes(),
        )
        .unwrap()
    }

    pub(super) fn audit_equation(books: &Sources<'_>, object: &Json) -> WorkbookCitationAudit {
        let mut audit = WorkbookCitationAudit::default();
        let catalog = RegisteredCatalog {
            workbooks: books.keys().copied().collect(),
            ..Default::default()
        };
        audit.walk(object, "$.calculation", books, &catalog, false);
        audit
    }

    #[test]
    fn saved_calculations_replay_displayed_arithmetic_instead_of_only_resolving_inputs() {
        let source = arithmetic_source();
        let books = Sources::from([(source.file_name.as_str(), &source)]);
        for (rule, correct, forged, inputs, name) in [
            (COMPONENT_SUM, "97", "98", &['5', '3', '4', '6'][..], None),
            (RESIDUAL, "-18", "-17", &['1', '5', '3', '4', '6'][..], None),
            (COUNT, "3", "4", &['5', '3', '4', '6'][..], None),
            (
                RATE_INTERVAL,
                "1145.985",
                "1145.986",
                &['2', '1'][..],
                Some("range_lo"),
            ),
            (
                RATE_INTERVAL,
                "1177.778",
                "1177.777",
                &['2', '1'][..],
                Some("range_hi"),
            ),
        ] {
            let inputs = inputs.iter().map(|n| format!("A{n}")).collect::<Vec<_>>();
            let inputs = inputs.iter().map(String::as_str).collect::<Vec<_>>();
            let good = audit_equation(&books, &equation(rule, correct, &inputs, name));
            assert!(good.findings.is_empty(), "{rule}: {:?}", good.findings);
            assert_eq!(good.matching_derivations, 1);
            let bad = audit_equation(&books, &equation(rule, forged, &inputs, name));
            assert_eq!(bad.matching_derivations, 0);
            assert_eq!(
                bad.findings,
                vec![finding("$.calculation.v", "derived_value_mismatch", "")],
                "a forged {rule} cannot pass merely because its input cells exist"
            );
        }
    }

    #[test]
    fn rate_endpoints_retain_signed_bounds_and_count_only_numeric_lines() {
        let source = arithmetic_source();
        let books = Sources::from([(source.file_name.as_str(), &source)]);
        // Independent bounds: 78,000/68.5 and 80,000/67.5. The literal dash has zero width;
        // the two numeric lines (including a numeric zero displayed as a dash) each add half a unit.
        for (inputs, lo, hi) in [
            (&["A2", "A1", "A3", "A4", "A6"][..], "1138.686", "1185.186"),
            (&["A2", "A13"][..], "-1177.778", "-1145.985"),
        ] {
            for (value, name) in [(lo, "range_lo"), (hi, "range_hi")] {
                let result =
                    audit_equation(&books, &equation(RATE_INTERVAL, value, inputs, Some(name)));
                assert!(result.findings.is_empty(), "{:?}", result.findings);
                assert_eq!(result.matching_derivations, 1);
            }
        }
    }

    #[test]
    fn malformed_equations_and_inadmissible_source_cells_never_become_zero() {
        let source = arithmetic_source();
        let books = Sources::from([(source.file_name.as_str(), &source)]);
        let cases = [
            (
                RESIDUAL,
                "0",
                &["A1"][..],
                None,
                "in",
                "invalid_derivation_arity",
            ),
            (
                RATE_INTERVAL,
                "0",
                &["A2"][..],
                Some("range_lo"),
                "in",
                "invalid_derivation_arity",
            ),
            (
                COMPONENT_SUM,
                "200",
                &["A5", "A5"][..],
                None,
                "in[1]",
                "duplicate_derivation_input",
            ),
            (
                RESIDUAL,
                "-79",
                &["A4", "A1"][..],
                None,
                "in[0]",
                "numeric_derivation_input_required",
            ),
            (
                RATE_INTERVAL,
                "1145.985",
                &["A1", "A2"][..],
                Some("range_lo"),
                "v",
                "derived_value_mismatch",
            ),
            (
                RATE_INTERVAL,
                "1145.985",
                &["A2", "A1"][..],
                None,
                "name",
                "unknown_rate_endpoint",
            ),
            (
                RATE_INTERVAL,
                "0",
                &["A12", "A1"][..],
                Some("range_lo"),
                "v",
                "derivation_domain_unsupported",
            ),
            (
                COMPONENT_SUM,
                "0",
                &["A7"][..],
                None,
                "in[0]",
                "derivation_display_unsupported",
            ),
            (
                COMPONENT_SUM,
                "0",
                &["A8"][..],
                None,
                "in[0]",
                "non_numeric_derivation_input",
            ),
            (
                COUNT,
                "0",
                &["A9"][..],
                None,
                "in[0]",
                "non_numeric_derivation_input",
            ),
            (
                COMPONENT_SUM,
                "0",
                &["A10"][..],
                None,
                "in[0]",
                "derivation_display_unsupported",
            ),
            (
                COUNT,
                "1",
                &["A11"][..],
                None,
                "in[0]",
                "derivation_display_unsupported",
            ),
            (
                COMPONENT_SUM,
                "0",
                &["A99"][..],
                None,
                "in[0]",
                "missing_source_cell",
            ),
            (
                COMPONENT_SUM,
                "1e300",
                &["A1"][..],
                None,
                "v",
                "numeric_range_unsupported",
            ),
        ];
        for (rule, value, inputs, name, field, kind) in cases {
            let result = audit_equation(&books, &equation(rule, value, inputs, name));
            assert_eq!(result.matching_derivations, 0);
            assert_eq!(result.findings.len(), 1, "{rule}: {:?}", result.findings);
            assert_eq!(result.findings[0].path, format!("$.calculation.{field}"));
            assert_eq!(result.findings[0].kind, kind);
        }
        let mut object = equation(COMPONENT_SUM, "100.4", &["A5"], None);
        if let Json::Object(fields) = &mut object {
            fields.push(("value_basis".into(), Json::String("stored".into())));
        }
        assert_eq!(
            audit_equation(&books, &object).findings,
            vec![finding(
                "$.calculation.value_basis",
                "derivation_basis_unsupported",
                ""
            )]
        );
        let mut duplicate = equation(COUNT, "2", &["A1", "A1"], None);
        if let Json::Object(fields) = &mut duplicate {
            let (_, Json::Array(inputs)) = fields.iter_mut().find(|(key, _)| key == "in").unwrap()
            else {
                panic!("input array");
            };
            inputs[1] = Json::String("arithmetic.xlsx:figures!A1".into());
        }
        assert_eq!(
            audit_equation(&books, &duplicate).findings[0].kind,
            "duplicate_derivation_input",
            "a sheet-name alias does not create another numeric line"
        );
    }

    #[test]
    fn every_existing_synthetic_ledger_derivation_replays_from_its_original_inputs() {
        let report = crate::run_synthetic_assurance(&[]).unwrap();
        let books = report
            .sources
            .iter()
            .map(|source| (source.file_name.as_str(), source))
            .collect();
        let mut checked = 0;
        let mut rules = BTreeSet::new();
        for instance in &report.instances {
            for (name, cited) in super::super::derived(instance) {
                let mut object = json::parse(cited.to_json().as_bytes()).unwrap();
                rules.insert(
                    object
                        .get("rule")
                        .and_then(Json::as_str)
                        .unwrap()
                        .to_string(),
                );
                if let Json::Object(fields) = &mut object {
                    fields.push(("name".into(), Json::String(name.into())));
                }
                let result = audit_equation(&books, &object);
                assert!(
                    result.findings.is_empty(),
                    "{} {name}: {:?}",
                    instance.subject,
                    result.findings
                );
                assert_eq!(result.matching_derivations, 1);
                checked += 1;
            }
        }
        assert!(
            checked > 0,
            "exercise the complete generated derivation population"
        );
        assert_eq!(
            rules,
            BTreeSet::from([
                COMPONENT_SUM.to_string(),
                RESIDUAL.to_string(),
                COUNT.to_string(),
                RATE_INTERVAL.to_string(),
            ])
        );
    }

    #[test]
    fn displayed_percentage_and_zero_token_preserve_the_printed_basis() {
        let bytes = build_minimal_xlsx_styled(
            &[MinimalSheet {
                name: "Figures".into(),
                hidden: false,
                cells: vec![
                    (
                        "A1".into(),
                        MinimalCell::Styled {
                            raw: "0.27".into(),
                            xf: 1,
                        },
                    ),
                    (
                        "A2".into(),
                        MinimalCell::Styled {
                            raw: "0".into(),
                            xf: 2,
                        },
                    ),
                ],
            }],
            Some(&MinimalStyles {
                num_fmts: vec![(164, r#"0;(0);"-""#.into())],
                xfs: vec![0, 9, 164],
            }),
        );
        let workbook = Workbook::from_bytes("figure.xlsx", &bytes).unwrap();
        let sheet = workbook.sheet("Figures").unwrap();
        let percent = sheet.cell(1, 1).unwrap();
        let dash = sheet.cell(2, 1).unwrap();
        let stored = Json::String("stored".into());
        assert_eq!(compare_cell(percent, None, false, "27"), Ok(()));
        assert_eq!(compare_cell(percent, Some(&stored), false, "0.27"), Ok(()));
        assert_eq!(
            compare_cell(dash, None, false, "0"),
            Err(("at", "source_displays_token"))
        );
        assert_eq!(compare_cell(dash, Some(&stored), false, "0"), Ok(()));
    }

    #[test]
    fn saved_aisc_operands_replay_the_numeric_zero_behind_a_dash() {
        let source = arithmetic_source();
        let books = Sources::from([(source.file_name.as_str(), &source)]);
        let digest = Digest32(source.workbook.sha256).to_hex();
        let instance = "$.payload.instances[0].cited.operands[0]";
        let exception = "$.identity_ledger.exceptions[2].cited.operands[1]";
        for (path, cell, value, basis, expected) in [
            (instance, "A6", "0", "", None),
            (exception, "A6", "0", "", None),
            (
                instance,
                "A6",
                "1",
                "",
                Some(("v", "source_value_mismatch")),
            ),
            (
                instance,
                "A4",
                "0",
                "",
                Some(("at", "non_numeric_source_cell")),
            ),
            (
                instance,
                "A6",
                "0",
                r#","value_basis":"displayed""#,
                Some(("at", "source_displays_token")),
            ),
            (
                "$.figure",
                "A6",
                "0",
                "",
                Some(("at", "source_displays_token")),
            ),
        ] {
            let at = format!("arithmetic.xlsx:Figures!{cell}");
            let citation = json::parse(
                format!(r#"{{"v":{value},"at":"{at}","sha256":"{digest}"{basis}}}"#).as_bytes(),
            )
            .unwrap();
            let mut audit = WorkbookCitationAudit::default();
            let catalog = RegisteredCatalog {
                workbooks: books.keys().copied().collect(),
                ..Default::default()
            };
            audit.walk(&citation, path, &books, &catalog, false);
            assert_eq!(audit.matching_cell_values, usize::from(expected.is_none()));
            let findings: Vec<_> = expected
                .map(|(field, kind)| finding(&child_path(path, field), kind, &at))
                .into_iter()
                .collect();
            assert_eq!(audit.findings, findings, "{path} {cell}");
        }
    }
}
