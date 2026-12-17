#![allow(clippy::expect_used, clippy::unwrap_used)]

include!("../../xtask/testdata/cli_reserves.rs");

#[test]
fn reserve_price_replay_retains_the_source_and_only_holds_the_affected_domain() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = "tests/decisions/reserve_price_change.toml";
    let source = fmine_core::hash::sha256(&fs::read(root.join(path)).unwrap()).to_string();
    let invoke = |verb: &str, options: &[&str]| {
        let mut args = vec!["reserves", verb, "--worksheet", path, "--json"];
        args.extend_from_slice(options);
        let args = args.into_iter().map(String::from).collect::<Vec<_>>();
        fmine_cli::run(&args, &root)
    };
    let replay = |day: &str| {
        let (text, exit) = invoke("render", &["--price-as-of", day]);
        assert_eq!(exit, 0, "{text}");
        let json = parse_json(text.as_bytes()).unwrap();
        let payload = check_envelope_common(&json, "reserves render");
        let origin = payload.get("source").unwrap();
        assert_eq!(jstr(origin, "sha256"), Some(source.as_str()));
        let review = payload.get("price_review").unwrap();
        assert_eq!(jstr(review, "as_of"), Some(day));
        (text, payload.clone())
    };
    let (before, old) = replay("2026-03-09");
    let (after, new) = replay("2026-03-10");
    assert_eq!(invoke("render", &[]), (after.clone(), 0));
    assert_eq!(before, replay("2026-03-09").0);
    assert!(!before.contains(r#""price":"1550""#));
    assert!(after.contains(r#""price":"1550""#));
    assert_eq!(before.matches(r#""current_id":""#).count(), 8);
    assert_eq!(after.matches("FMINE-REF-502").count(), 4);
    assert_eq!(
        jstr(&old, "rdtb_digest").unwrap(),
        jstr(&new, "rdtb_digest").unwrap()
    );
    let a = old.get("price_review").unwrap();
    let b = new.get("price_review").unwrap();
    assert_eq!(
        jstr(a, "statement_sha256").unwrap(),
        jstr(b, "statement_sha256").unwrap()
    );
    let copper = |review: &Json| {
        let domains = review.get("domains").unwrap().as_array().unwrap();
        domains
            .iter()
            .find(|domain| jstr(domain, "domain") == Some("copper"))
            .unwrap()
            .clone()
    };
    assert_eq!(copper(a), copper(b));
    for day in ["2026-02-04", "2026-03-11"] {
        let (out, code) = invoke("render", &["--price-as-of", day]);
        assert_eq!(code, 3, "{out}");
        assert!(out.contains("FMINE-REF-110") && !out.contains("rdtb_digest"));
    }
    let flag = "--price-as-of";
    assert_eq!(invoke("rollforward", &[flag, "2026-03-09"]).1, 2);
    assert_eq!(invoke("render", &[flag, "2026-02-29"]).1, 2);
    assert_eq!(
        invoke("render", &[flag, "2026-03-09", flag, "2026-03-10"]).1,
        2
    );
}
