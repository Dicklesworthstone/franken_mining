#[cfg(test)]
mod tests {
    use super::*;

    fn files(states: &[[bool; 3]]) -> SourceChecks {
        Ok(states
            .iter()
            .enumerate()
            .map(|(i, s)| (format!("f{i}.xlsx"), *s))
            .collect())
    }

    #[test]
    fn test_triage_names_each_issuer_run_that_would_refuse() {
        assert_eq!(refusal_ahead(&files(&[[true; 3], [true; 3]])), None);
        assert_eq!(
            refusal_ahead(&files(&[])).as_deref(),
            Some("no registered workbooks")
        );
        assert_eq!(
            refusal_ahead(&files(&[[true; 3], [false; 3], [true, true, false]])).as_deref(),
            Some(
                "1 of 3 registered sources missing, 1 unreadable or failing their length or digest check"
            )
        );
        // DESIGN: a digest that matches at the wrong length still fails; the registry pins both.
        assert_eq!(
            refusal_ahead(&files(&[[true, false, true]])).as_deref(),
            Some(
                "0 of 1 registered sources missing, 1 unreadable or failing their length or digest check"
            )
        );
        assert_eq!(
            refusal_ahead(&Err("line 3: unknown key".into())).as_deref(),
            Some("its source registry does not load: line 3: unknown key")
        );
    }

    #[test]
    fn test_triage_of_the_repository_lists_every_issuer_and_each_refusal_ahead() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let env = execute(&root);
        assert_eq!((env.status, env.exit_code), ("ok", 0), "{}", env.to_json());
        assert_eq!(env.verb, "triage");
        assert!(
            env.payload_json
                .starts_with("{\"schema\":\"fmine.triage.v1\",\"attention\":[")
        );
        // The corpus is not in git, so whether Barrick's sources verify depends on the checkout; the payload
        // must agree with the checks either way.
        let issuers = issuer_source_checks(&root, false);
        assert!(
            issuers.iter().any(|(name, _)| name == "barrick"),
            "{issuers:?}"
        );
        for (name, checks) in &issuers {
            let row = format!("\"area\":\"issuer_sources\",\"issuer\":\"{name}\"");
            assert_eq!(
                env.payload_json.contains(&row),
                refusal_ahead(checks).is_some(),
                "{name}: {}",
                env.payload_json
            );
        }
        for (item, _) in NOT_COVERED {
            assert!(
                env.payload_json.contains(&format!("\"{item}\":\"")),
                "{item}"
            );
        }
        let docs = crate::execute_command(&crate::CliCommand::RobotDocs, &root).payload_json;
        assert!(
            docs.contains(&format!(",\"triage\":{ROBOT_DOCS_JSON}")),
            "{docs}"
        );
        let md = env.rendered_markdown.as_deref().unwrap_or_default();
        assert!(md.starts_with("# fmine triage\n\n- "), "{md}");
        assert!(md.ends_with("\nDetail: `fmine doctor`."), "{md}");
    }

    #[test]
    fn test_triage_refuses_a_root_whose_registries_do_not_load() {
        let missing =
            std::env::temp_dir().join(format!("fmine-triage-missing-{}", std::process::id()));
        let env = execute(&missing);
        assert_eq!((env.status, env.exit_code), ("refused", 5));
        assert_eq!(
            env.refusal.map(|r| r.code),
            Some(RefusalCode::InputMissingOrUnreadable506.as_str())
        );
    }
}
