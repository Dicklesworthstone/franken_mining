#[cfg(test)]
mod tests {
    use super::*;

    fn args(tail: &[&str]) -> Vec<String> {
        ["metrics", "waterfall"]
            .into_iter()
            .chain(tail.iter().copied())
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn selected_quarters_route_with_common_options_and_literal_subject() {
        let input = args(&[
            "--to",
            "2031Q1",
            "--issuer",
            "barrick",
            "--from",
            "2030Q4",
            "--site",
            "North Mara",
            "--format",
            "markdown",
        ]);
        let (command, format, _) = crate::parse_args(&input, Path::new(".")).unwrap();
        let crate::CliCommand::MetricsWaterfall(selected) = command else {
            panic!("wrong CLI route");
        };
        assert_eq!(format, crate::OutputFormat::Markdown);
        assert_eq!(selected.from.code(), "2030Q4");
        assert_eq!(selected.to.code(), "2031Q1");
        assert_eq!(selected.site.as_deref(), Some("North Mara"));
        assert_eq!(selected.metric, WaterfallMetric::Aisc);
    }

    #[test]
    fn cost_metric_selection_is_explicit_and_defaults_to_aisc() {
        let base = args(&["--issuer", "barrick", "--from", "2030Q4", "--to", "2031Q1"]);
        let default = parse(&base).unwrap();
        for (name, metric) in [
            ("aisc", WaterfallMetric::Aisc),
            ("tcc", WaterfallMetric::TotalCashCost),
        ] {
            let mut input = base.clone();
            input.extend(["--metric".into(), name.into()]);
            let parsed = parse(&input).unwrap();
            assert_eq!(parsed.metric, metric);
            if metric == WaterfallMetric::Aisc {
                assert_eq!(parsed, default);
            }
            let (routed, _, _) = crate::parse_args(&input, Path::new(".")).unwrap();
            assert_eq!(routed, crate::CliCommand::MetricsWaterfall(parsed));
        }
        for tail in [
            vec!["--metric"],
            vec!["--metric", "c1"],
            vec!["--metric", "TCC"],
            vec!["--metric", "tcc", "--metric", "aisc"],
        ] {
            let mut input = base.clone();
            input.extend(tail.into_iter().map(str::to_string));
            let (envelope, _) = crate::invoke(&input, Path::new("."));
            assert_eq!(envelope.exit_code, 2, "{}", envelope.to_json());
        }
    }

    #[test]
    fn cumulative_periods_route_without_changing_their_physical_support() {
        for suffix in ["H1", "9M", "FY"] {
            let from = format!("2030{suffix}");
            let to = format!("2031{suffix}");
            let input = args(&["--issuer", "barrick", "--from", &from, "--to", &to]);
            let (command, _, _) = crate::parse_args(&input, Path::new(".")).unwrap();
            let crate::CliCommand::MetricsWaterfall(selected) = command else {
                panic!("wrong CLI route");
            };
            assert_eq!(selected.from.code(), from);
            assert_eq!(selected.to.code(), to);
        }
        for (from, to) in [
            ("2030FY", "2031H1"),
            ("2030H1", "2030H1"),
            ("2030H1", "20319M"),
            ("2031FY", "2030FY"),
        ] {
            assert!(parse(&args(&["--issuer", "barrick", "--from", from, "--to", to])).is_err());
        }
    }

    #[test]
    fn constructed_invalid_periods_refuse_before_source_loading() {
        for quarter in [0, 5, u8::MAX] {
            let command = Command {
                issuer: "barrick".into(),
                from: Period {
                    year: 2030,
                    kind: PeriodKind::Quarter(quarter),
                },
                to: parse_period_code("2031FY").unwrap(),
                site: None,
                metric: WaterfallMetric::Aisc,
            };
            let refusal = execute(&command, Path::new(".")).refusal.unwrap();
            assert_eq!(refusal.code, "FMINE-REF-105");
        }
    }

    #[test]
    fn incomplete_reversed_unequal_and_duplicate_selections_are_usage_errors() {
        for tail in [
            vec!["--issuer", "barrick", "--from", "2030Q1"],
            vec!["--issuer", "barrick", "--from", "2031Q1", "--to", "2030Q4"],
            vec!["--issuer", "barrick", "--from", "2030Q1", "--to", "2030Q1"],
            vec!["--issuer", "barrick", "--from", "2030H1", "--to", "2031Q1"],
            vec!["--issuer", "barrick", "--from", "0000Q1", "--to", "2031Q1"],
            vec![
                "--issuer", "barrick", "--from", "2030Q1", "--to", "2031Q1", "--to", "2032Q1",
            ],
            vec![
                "--issuer",
                "../barrick",
                "--from",
                "2030Q1",
                "--to",
                "2031Q1",
            ],
            vec![
                "--issuer", "barrick", "--from", "2030Q1", "--to", "2031Q1", "--site",
            ],
        ] {
            assert!(parse(&args(&tail)).is_err(), "accepted {tail:?}");
        }
    }
}
