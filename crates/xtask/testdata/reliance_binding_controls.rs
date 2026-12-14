use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_io::xlsx::{MinimalCell, MinimalSheet, Workbook, build_minimal_xlsx};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn workspace() -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "fmine-issuance-binding-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fmine_public::synthetic::write_issuer_workspace(&root).expect("synthetic workspace");
    root
}

#[test]
fn synthetic_and_registered_bindings_keep_the_existing_envelope_and_sorted_claims() {
    let root = workspace();
    for issuer in [None, Some("synthetic")] {
        let p = prepare(&root, issuer, None).expect("prepared");
        let mut report = match issuer {
            None => fmine_public::run_synthetic_assurance(&[]).expect("synthetic"),
            Some(i) => {
                let profile = fmine_public::load_issuer_profile(&root, i).expect("profile");
                fmine_public::run_public_assurance(&profile, &root).expect("registered")
            }
        };
        assert_eq!(
            p.envelope,
            crate::report_envelope(&mut report, None, None, None)
        );
        assert_eq!(p.anchor, report.ledger_anchor);
        assert_eq!(p.lane, Lane::Synthetic);
        assert!(p.taint.is_public());
        assert!(!p.claim_ids.is_empty());
        assert!(p.claim_ids.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(
            p.input_manifest_root,
            prepare(&root, issuer, None)
                .expect("rerun")
                .input_manifest_root
        );
    }
}

#[test]
fn manifest_binds_registry_bytes_cutoff_presence_and_actual_source_content() {
    let root = workspace();
    let first = prepare(&root, Some("synthetic"), None).expect("first");
    let registry = root.join("registries/sources/synthetic.toml");
    let mut bytes = std::fs::read(&registry).expect("registry");
    bytes.extend_from_slice(b"\n# A different byte snapshot with the same interpretation.\n");
    std::fs::write(&registry, &bytes).expect("comment");
    let second = prepare(&root, Some("synthetic"), None).expect("second");
    assert_eq!(first.envelope, second.envelope);
    assert_ne!(first.input_manifest_root, second.input_manifest_root);
    std::fs::write(
        root.join(cutoff::CUTOFFS_REGISTRY),
        "schema = \"fmine.published_cutoffs.v1\"\nissuer = \"synthetic\"\n",
    )
    .expect("cutoffs");
    let third = prepare(&root, Some("synthetic"), None).expect("cutoff section");
    assert_ne!(second.input_manifest_root, third.input_manifest_root);
    assert_eq!(second.anchor, third.anchor);
    assert!(third.envelope.payload_json.contains("published_cutoffs"));
    for (format, name) in [
        (crate::OutputFormat::Json, "json"),
        (crate::OutputFormat::Markdown, "markdown"),
    ] {
        let args = [
            "assure",
            "public",
            "--issuer",
            "synthetic",
            "--format",
            name,
        ]
        .map(str::to_string);
        let (preview, exit) = crate::run(&args, &root);
        assert_eq!(exit, 0);
        assert_eq!(third.envelope.render(format), preview);
    }
    assert!(
        third
            .envelope
            .render(crate::OutputFormat::Markdown)
            .contains("## Published cut-offs: reference-input arithmetic")
    );
    std::fs::write(root.join("corpus/Synthetic_AISC.xlsx"), b"altered").expect("source mutation");
    assert_eq!(
        prepare(&root, Some("synthetic"), None)
            .expect_err("altered source")
            .code,
        "FMINE-REF-505"
    );
    let mut inputs = Inputs::new();
    bind(&mut inputs, "same-file".into(), None).expect("absent input");
    assert!(bind(&mut inputs, "same-file".into(), Some(sha256(b"later"))).is_err());
}

#[test]
fn issuance_captures_cutoff_definition_bytes_and_the_emitted_claims() {
    use std::fmt::Write as _;

    use fmine_io::omf::json::{Json, parse};

    let root = workspace();
    let document = b"invented technical report";
    let digest = sha256(document).to_hex();
    std::fs::write(root.join("corpus/Mine.pdf"), document).unwrap();
    let registry = root.join("registries/sources/synthetic.toml");
    let mut profile = std::fs::read_to_string(&registry).unwrap();
    write!(
        profile,
        "\n[[document]]\nfile = \"Mine.pdf\"\nkind = \"technical_report\"\n\
         url = \"https://example.invalid/Mine.pdf\"\nurl_basis = \"W1 table\"\n\
         published_at = \"2030-01-01\"\npublished_at_basis = \"FACT: invented fixture date\"\n\
         pages = 1\nbytes = {}\nsha256 = \"{digest}\"\n",
        document.len()
    )
    .unwrap();
    std::fs::write(registry, profile).unwrap();
    let mut definitions = String::from(
        "schema = \"fmine.table-identities.v1\"\nissuer = \"synthetic\"\n\
         [[cutoff]]\nid = \"mine\"\ndoc = \"Mine.pdf\"\nsubject = \"Mine\"\n\
         period = \"2030FY\"\nbasis = \"dry\"\nprice_basis = \"price\"\n\
         unit = \"g_per_t\"\nrecovery = \"constant_percent\"\n",
    );
    let mut readings =
        String::from("schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n");
    for (role, token, unit, basis) in [
        ("published", "2.00", "g_per_t", "dry"),
        ("gold_price", "3110.34768", "usd_per_oz", "price"),
        ("cost", "100.0", "usd_per_t", "dry"),
        ("recovery", "50.0", "percent", "dry"),
    ] {
        write!(
            definitions,
            "\n[[cutoff_input]]\ncutoff = \"mine\"\nrole = \"{role}\"\nquantity = \"{role}\"\n"
        )
        .unwrap();
        for reader in ["reader-a", "reader-b"] {
            write!(
                readings,
                "\n[[entry]]\ndoc = \"Mine.pdf\"\ndoc_sha256 = \"{digest}\"\npage = 1\n\
                 table = \"Inputs\"\nrow = \"{role}\"\ncol = \"Gold\"\ntoken = \"{token}\"\n\
                 quantity = \"{role}\"\nunit = \"{unit}\"\nbasis = \"{basis}\"\n\
                 period = \"2030FY\"\nreader = \"{reader}\"\n"
            )
            .unwrap();
        }
    }
    let transcriptions = root.join("registries/transcriptions");
    std::fs::create_dir_all(&transcriptions).unwrap();
    std::fs::write(transcriptions.join("synthetic.toml"), readings).unwrap();
    let before = prepare(&root, Some("synthetic"), None).unwrap();
    let bounded_before = prepare(&root, Some("synthetic"), Some("2030Q2")).unwrap();
    let path = root.join("registries/cutoff_definitions/synthetic.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &definitions).unwrap();
    let prepared = prepare(&root, Some("synthetic"), None).unwrap();
    let payload = parse(prepared.envelope.payload_json.as_bytes()).unwrap();
    let appendix = payload.get("source_cutoffs").unwrap();
    let row = &appendix.get("rows").and_then(Json::as_array).unwrap()[0];
    let claims = row.get("claims").unwrap();
    let inputs = claims.get("inputs").and_then(Json::as_array).unwrap();
    let derived = claims.get("derived").unwrap();
    for claim in inputs.iter().chain(std::iter::once(derived)) {
        let id: ClaimId = claim
            .get("claim_id")
            .and_then(Json::as_str)
            .unwrap()
            .parse()
            .unwrap();
        assert!(prepared.claim_ids.binary_search(&id).is_ok());
    }
    assert_eq!(inputs.len(), 4);
    assert_eq!(prepared.claim_ids.len(), before.claim_ids.len() + 5);
    assert_eq!(prepared.anchor, before.anchor);
    assert_ne!(prepared.input_manifest_root, before.input_manifest_root);
    let bounded = prepare(&root, Some("synthetic"), Some("2030Q2")).unwrap();
    assert_eq!(
        bounded.input_manifest_root,
        bounded_before.input_manifest_root
    );
    assert_eq!(bounded.envelope, bounded_before.envelope);

    definitions.push_str("\n# Same interpretation, different recipe bytes.\n");
    std::fs::write(path, definitions).unwrap();
    let edited = prepare(&root, Some("synthetic"), None).unwrap();
    assert_ne!(edited.input_manifest_root, prepared.input_manifest_root);
    assert_eq!(edited.envelope, prepared.envelope);
    assert_eq!(edited.claim_ids, prepared.claim_ids);
}

const RESERVE_CIRCULAR: &str = "Barrick_InformationCircular_2026.pdf";

fn reserve_assurance_workspace() -> (std::path::PathBuf, String) {
    use std::fmt::Write as _;

    let root = workspace();
    let path = root.join("registries/sources/barrick.toml");
    let mut profile = std::fs::read_to_string(root.join("registries/sources/synthetic.toml"))
        .unwrap()
        .replacen("issuer = \"synthetic\"", "issuer = \"barrick\"", 1);
    let mda = "Barrick_Q4_2025_MD-A.pdf";
    let circular = RESERVE_CIRCULAR;
    let document =
        |file: &str| format!("Invented file for the reserve assurance regression: {file}");
    for (file, kind) in [(mda, "mda"), (circular, "information_circular")] {
        let bytes = document(file);
        std::fs::write(root.join("corpus").join(file), &bytes).unwrap();
        write!(
            profile,
            "\n[[document]]\nfile = \"{file}\"\nkind = \"{kind}\"\n\
             url = \"https://example.invalid/{file}\"\nurl_basis = \"W1 table\"\n\
             published_at = \"2026-04-09\"\npublished_at_basis = \"FACT: invented fixture date\"\n\
             pages = 116\nbytes = {}\nsha256 = \"{}\"\n",
            bytes.len(),
            sha256(bytes.as_bytes()).to_hex()
        )
        .unwrap();
    }
    std::fs::write(path, profile).unwrap();
    std::fs::create_dir(root.join("registries/reserve_replacement")).unwrap();
    std::fs::write(
        root.join(crate::reserve::BARRICK_BINDINGS),
        include_str!("../../../registries/reserve_replacement/barrick.toml"),
    )
    .unwrap();
    std::fs::write(
        root.join(crate::reserve::METRICS_PATH),
        include_str!("../../../registries/metrics.toml"),
    )
    .unwrap();
    let mut readings = String::from("schema = \"fmine.transcriptions.v1\"\nissuer = \"barrick\"\n");
    for (metal, basis, file, page, headline_page, label, token, net, total) in [
        (
            "gold",
            "attributable_gold_ex_ad",
            mda,
            71,
            47,
            "three-year rolling average, close to (%)",
            "192",
            "4.0",
            "12.0",
        ),
        (
            "geo",
            "attributable_geo_ex_ad",
            circular,
            92,
            48,
            "past three years, attributable GEO (%)",
            "450",
            "9.0",
            "27.0",
        ),
    ] {
        let mut append = |file: &str,
                          page: u32,
                          table: &str,
                          row: &str,
                          col: &str,
                          suffix: &str,
                          period: &str,
                          token: &str,
                          unit: &str| {
            let digest = sha256(document(file).as_bytes()).to_hex();
            for reader in ["fixture_a", "fixture_b"] {
                write!(
                    readings,
                    "\n[[entry]]\ndoc = \"{file}\"\ndoc_sha256 = \"{digest}\"\npage = {page}\n\
                     table = \"{table}\"\nrow = \"{row}\"\ncol = \"{col}\"\n\
                     quantity = \"rr_{metal}_{suffix}\"\nperiod = \"{period}\"\ntoken = \"{token}\"\n\
                     unit = \"{unit}\"\nbasis = \"{basis}\"\nreader = \"{reader}\"\n"
                ).unwrap();
            }
        };
        for (period, key, net, depletion) in [
            ("2023", "2023", net, "(2.0)"),
            ("2024", "2024", net, "(2.0)"),
            ("2025", "2025", net, "(2.0)"),
            ("2023-2025", "total", total, "(6.0)"),
        ] {
            for (role, amount) in [("net", net), ("depletion", depletion)] {
                append(
                    file,
                    page,
                    "Invented Annual Table",
                    period,
                    role,
                    &format!("{role}_{key}"),
                    period,
                    amount,
                    "Moz",
                );
            }
        }
        append(
            circular,
            headline_page,
            "Non-Financial Performance Measures",
            "Reserve Replacement (net of depletion)",
            label,
            "headline",
            "2023-2025",
            token,
            "percent",
        );
    }
    std::fs::create_dir(root.join("registries/transcriptions")).unwrap();
    (root, readings)
}

#[test]
fn reserve_quotes_and_exact_recalculations_share_the_assurance_and_issuance_identity() {
    use fmine_io::omf::json::{Json, parse};

    let (root, readings) = reserve_assurance_workspace();
    let path = root.join("registries/transcriptions/barrick.toml");
    let baseline = prepare(&root, Some("barrick"), None).unwrap();
    let bounded = prepare(&root, Some("barrick"), Some("2030Q2")).unwrap();
    assert!(
        !baseline
            .envelope
            .payload_json
            .contains("reserve_replacement")
    );
    std::fs::write(&path, readings).unwrap();
    let prepared = prepare(&root, Some("barrick"), None).unwrap();
    assert_ne!(prepared.anchor, baseline.anchor);
    assert_eq!(prepared.claim_ids.len(), baseline.claim_ids.len() + 20);
    let payload = parse(prepared.envelope.payload_json.as_bytes()).unwrap();
    let reserve = payload.get("reserve_replacement").unwrap();
    let figures = payload
        .get("company_figures")
        .and_then(Json::as_array)
        .unwrap();
    assert_eq!(figures.len(), 2);
    for (id, label, amount, kind, state) in [
        (
            "rr_gold_headline",
            "gold",
            192,
            "approximate",
            "approximate_unassessed",
        ),
        (
            "rr_geo_headline",
            "gold_equivalent_at_reserve_prices",
            450,
            "rounded",
            "rounded_interval_compatible",
        ),
    ] {
        let quote = figures
            .iter()
            .find(|q| q.get("id").and_then(Json::as_str) == Some(id))
            .unwrap();
        assert_eq!(
            quote.get("qualification").and_then(Json::as_str),
            Some(kind)
        );
        assert_eq!(
            quote.get("value").unwrap().get("v").and_then(Json::u64),
            Some(amount)
        );
        assert_eq!(
            quote
                .get("label")
                .unwrap()
                .get("metal_coverage")
                .and_then(Json::as_str),
            Some(label)
        );
        let groups = reserve.get("claims").and_then(Json::as_array).unwrap();
        let claim_id = quote.get("recomputation_claim_id");
        let group = groups
            .iter()
            .find(|c| c.get("derived").unwrap().get("claim_id") == claim_id)
            .unwrap();
        let inputs = group.get("inputs").and_then(Json::as_array).unwrap();
        let derived = group.get("derived").unwrap();
        let headline = derived.get("value").unwrap().get("headline").unwrap();
        assert_eq!(headline.get("state").and_then(Json::as_str), Some(state));
        assert_eq!(inputs.len(), 9);
        for claim in inputs.iter().chain(std::iter::once(derived)) {
            let cid = claim
                .get("claim_id")
                .and_then(Json::as_str)
                .unwrap()
                .parse()
                .unwrap();
            assert!(prepared.claim_ids.binary_search(&cid).is_ok());
        }
    }

    let run = |args: &[&str]| {
        let args = args
            .iter()
            .copied()
            .chain(["--issuer", "barrick", "--json"])
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let (output, status) = crate::run(&args, &root);
        assert_eq!(status, 0, "{output}");
        output
    };
    let preview = run(&["assure", "public"]);
    assert_eq!(preview, prepared.envelope.render(crate::OutputFormat::Json));
    let standalone = run(&[
        "reserve",
        "replacement",
        "--bindings",
        crate::reserve::BARRICK_BINDINGS,
    ]);
    assert_eq!(
        parse(standalone.as_bytes()).unwrap().get("payload"),
        Some(reserve)
    );
    std::fs::write(root.join("saved.json"), preview).unwrap();
    assert!(run(&["assure", "replay", "saved.json"]).contains("\"matches\":true"));
    for (verb, action) in [("assure", "challenges"), ("report", "public")] {
        let related = run(&[verb, action]);
        let related = parse(related.as_bytes()).unwrap();
        assert_eq!(
            related.get("certificate").and_then(Json::as_str),
            prepared.envelope.certificate.as_deref()
        );
        if verb == "report" {
            let reviewed = related.get("payload").unwrap();
            assert_eq!(
                reviewed.get("company_figures"),
                payload.get("company_figures")
            );
            let markdown = reviewed.get("markdown").and_then(Json::as_str).unwrap();
            assert!(markdown.contains(
                "close to 192% of depletion (2023–2025 attributable gold reserve replacement"
            ));
            assert!(markdown.contains(
                "450% of depletion (2023–2025 attributable gold equivalent at reserve prices"
            ));
            for quote in figures {
                let filed = quote.get("filed_page").unwrap();
                for field in ["at", "page_or_section", "sha256"] {
                    assert!(markdown.contains(filed.get(field).and_then(Json::as_str).unwrap()));
                }
            }
        }
    }
    assert!(
        prepared
            .envelope
            .render(crate::OutputFormat::Markdown)
            .contains("approximate_unassessed")
    );
    for path in [
        crate::reserve::BARRICK_BINDINGS,
        crate::reserve::METRICS_PATH,
    ] {
        let path = root.join(path);
        let original = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{original}\n# Same parsed rules.\n")).unwrap();
        let revised = prepare(&root, Some("barrick"), None).unwrap();
        assert_ne!(revised.input_manifest_root, prepared.input_manifest_root);
        assert_ne!(revised.anchor, prepared.anchor);
        assert_eq!(revised.claim_ids, prepared.claim_ids);
        std::fs::write(path, original).unwrap();
    }
    let historical = prepare(&root, Some("barrick"), Some("2030Q2")).unwrap();
    assert_eq!(historical.input_manifest_root, bounded.input_manifest_root);
    assert_eq!(historical.envelope, bounded.envelope);
}

#[test]
fn reserve_claim_reader_resolves_headlines_and_exact_ancestry_under_the_assurance_certificate() {
    use fmine_io::omf::json::{Json, parse};

    let (root, readings) = reserve_assurance_workspace();
    let path = root.join("registries/transcriptions/barrick.toml");
    std::fs::write(&path, &readings).unwrap();
    let prepared = prepare(&root, Some("barrick"), None).unwrap();
    let payload = parse(prepared.envelope.payload_json.as_bytes()).unwrap();
    let replacement = payload.get("reserve_replacement").unwrap();
    let groups = replacement.get("claims").and_then(Json::as_array).unwrap();
    let command = |view: &str, id: &str, selector: &[&str]| {
        let args = ["claim", view, id, "--json"]
            .into_iter()
            .chain(selector.iter().copied())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let (output, code) = crate::run(&args, &root);
        (parse(output.as_bytes()).unwrap(), code)
    };
    let inspect = |view, id, selector: &[&str]| {
        let (env, code) = command(view, id, selector);
        assert_eq!(code, 0, "{env:?}");
        assert_eq!(
            env.get("certificate").and_then(Json::as_str),
            prepared.envelope.certificate.as_deref()
        );
        let read = env.get("payload").unwrap();
        assert_eq!(
            read.get("reserve_replacement_digest"),
            replacement.get("digest")
        );
        assert_eq!(
            read.get("claim")
                .unwrap()
                .get("claim_id")
                .and_then(Json::as_str),
            Some(id)
        );
        read.clone()
    };
    let issuer = ["--issuer", "barrick"];
    let mut last_headline = None;
    for group in groups {
        let derived = group.get("derived").unwrap();
        let inputs = group.get("inputs").and_then(Json::as_array).unwrap();
        for input in inputs {
            let id = input.get("claim_id").and_then(Json::as_str).unwrap();
            let read = inspect("show", id, &issuer);
            let claim = read.get("claim").unwrap();
            assert_eq!(claim.get("value"), input.get("reading"));
            assert_eq!(claim.get("canonical_body_hex"), input.get("canonical_body"));
            if input.get("role").and_then(Json::as_str) == Some("headline") {
                let trace_read = inspect("trace", id, &[]);
                let trace = trace_read.get("trace").unwrap();
                assert_eq!(trace.get("complete_for_claim"), Some(&Json::Bool(true)));
                assert_eq!(
                    trace.get("nodes").and_then(Json::as_array).unwrap(),
                    std::slice::from_ref(claim)
                );
                let anchors = claim.get("anchors").and_then(Json::as_array).unwrap();
                let source_anchors = input.get("anchors").and_then(Json::as_array).unwrap();
                assert_eq!(anchors.len(), 1);
                assert_eq!(anchors[0].get("locator"), source_anchors[0].get("locator"));
                assert_eq!(
                    anchors[0].get("sha256"),
                    source_anchors[0].get("artifact_sha256")
                );
                last_headline = Some(id);
            }
        }
        let id = derived.get("claim_id").and_then(Json::as_str).unwrap();
        let trace_read = inspect("trace", id, &issuer);
        let claim = trace_read.get("claim").unwrap();
        assert_eq!(claim.get("value"), derived.get("value"));
        assert_eq!(claim.get("parents"), derived.get("parents"));
        let trace = trace_read.get("trace").unwrap();
        assert_eq!(trace.get("complete_for_claim"), Some(&Json::Bool(true)));
        let nodes = trace.get("nodes").and_then(Json::as_array).unwrap();
        assert_eq!(nodes.len(), inputs.len() + 1);
        for input in inputs {
            assert!(
                nodes
                    .iter()
                    .any(|node| node.get("claim_id") == input.get("claim_id"))
            );
        }
        let why = inspect("why", id, &issuer);
        assert_eq!(
            why.get("why")
                .unwrap()
                .get("canonical_id_guard")
                .unwrap()
                .get("status")
                .and_then(Json::as_str),
            Some("passed")
        );
    }
    let id = last_headline.unwrap();
    for selector in [
        &["--issuer", "barrick", "--through", "2030Q2"][..],
        &["--synthetic"][..],
    ] {
        let (env, code) = command("trace", id, selector);
        assert_eq!(code, 3);
        assert_eq!(
            env.get("refusal")
                .unwrap()
                .get("code")
                .and_then(Json::as_str),
            Some("FMINE-REF-201")
        );
    }
    let competing = readings
        .rsplit_once("[[entry]]")
        .unwrap()
        .1
        .replace(
            "Reserve Replacement (net of depletion)",
            "Competing headline row",
        )
        .replace("reader = \"fixture_b\"", "reader = \"fixture_c\"");
    std::fs::write(&path, format!("{readings}\n[[entry]]{competing}")).unwrap();
    let (env, code) = command("trace", id, &issuer);
    assert_eq!(code, 3);
    assert_eq!(
        env.get("refusal")
            .unwrap()
            .get("code")
            .and_then(Json::as_str),
        Some("FMINE-REF-202")
    );
    std::fs::write(&path, &readings).unwrap();
    let file = root.join("corpus").join(RESERVE_CIRCULAR);
    let retained = root.join("retained-circular.pdf");
    std::fs::rename(&file, &retained).unwrap();
    let (env, code) = command("trace", id, &issuer);
    assert_eq!(code, 5);
    assert_eq!(
        env.get("refusal")
            .unwrap()
            .get("code")
            .and_then(Json::as_str),
        Some("FMINE-REF-506")
    );
    std::fs::rename(retained, &file).unwrap();
    std::fs::write(file, b"%PDF-1.7 changed fixture bytes").unwrap();
    let (env, code) = command("trace", id, &issuer);
    assert_eq!(code, 8);
    assert_eq!(
        env.get("refusal")
            .unwrap()
            .get("code")
            .and_then(Json::as_str),
        Some("FMINE-REF-505")
    );
}

#[test]
fn reserve_assurance_refuses_mislabeled_headlines_competing_readers_and_changed_bytes() {
    let (root, readings) = reserve_assurance_workspace();
    let path = root.join("registries/transcriptions/barrick.toml");
    let args = ["assure", "public", "--issuer", "barrick", "--json"].map(str::to_owned);
    let run = || crate::run(&args, &root);
    std::fs::write(
        &path,
        readings.replace(
            "past three years, attributable GEO (%)",
            "past year, gold (%)",
        ),
    )
    .unwrap();
    let (refused, status) = run();
    assert_eq!(status, 3, "{refused}");
    assert!(refused.contains("mismatched Circular") && !refused.contains("company_figures"));

    let latest = readings.rsplit_once("[[entry]]").unwrap().1;
    let competing = latest
        .replace(
            "Reserve Replacement (net of depletion)",
            "Competing headline row",
        )
        .replace("reader = \"fixture_b\"", "reader = \"fixture_c\"");
    std::fs::write(&path, format!("{readings}\n[[entry]]{competing}")).unwrap();
    let (pending, status) = run();
    assert_eq!(status, 3, "{pending}");
    assert!(pending.contains("competing pending readings") && !pending.contains("company_figures"));

    std::fs::write(&path, readings).unwrap();
    std::fs::write(
        root.join("corpus/Barrick_InformationCircular_2026.pdf"),
        b"changed fixture",
    )
    .unwrap();
    let (changed, status) = run();
    assert_eq!(status, 8, "{changed}");
    assert!(
        changed.contains("FMINE-REF-505")
            && changed.contains("Barrick_InformationCircular_2026.pdf")
    );
}

#[test]
fn refused_report_rendering_cannot_be_prepared_for_issuance() {
    let mut report = fmine_public::run_synthetic_assurance(&[]).expect("synthetic report");
    let instance = report
        .instances
        .iter_mut()
        .find(|i| {
            i.subject == "Site B" && i.family == fmine_public::aisc::IdentityFamily::TccFooting
        })
        .expect("discrepant source identity");
    instance.operands[0].value = fmine_public::aisc::OperandValue::Int(999);
    assert_eq!(
        finish(report, Inputs::new(), None, None, None)
            .expect_err("source packet integrity refusal must block issuance")
            .code,
        "FMINE-REF-208"
    );
}

#[test]
fn optional_recovery_claims_and_references_are_complete_without_label_downgrades() {
    let mut report = fmine_public::run_synthetic_assurance(&[]).expect("base");
    let base = claims(&report, None, None).expect("base claims").0;
    report.recovery = Some(fmine_public::recovery::run_synthetic().expect("recovery"));
    let bound = claims(&report, None, None).expect("all claims").0;
    let json = report.to_json();
    let printed: BTreeSet<ClaimId> = json
        .match_indices("clm_")
        .map(|(at, _)| json[at..at + 36].parse().expect("printed Claim id"))
        .collect();
    assert_eq!(bound.iter().copied().collect::<BTreeSet<_>>(), printed);
    assert!(bound.len() > base.len());
    let r = report.recovery.as_mut().expect("recovery");
    let public_fit = r.fit.clone();
    r.fit.taint(&Confidentiality::internal());
    assert_eq!(
        claims(&report, None, None)
            .expect_err("private output")
            .code,
        "FMINE-REF-301"
    );
    let r = report.recovery.as_mut().expect("recovery");
    r.fit = public_fit;
    r.fit.stale = true;
    assert_eq!(
        claims(&report, None, None).expect_err("stale output").code,
        "FMINE-REF-202"
    );
    let r = report.recovery.as_mut().expect("recovery");
    r.fit.stale = false;
    r.fit.metric_key.push_str(".mutated");
    assert_eq!(
        claims(&report, None, None)
            .expect_err("mutated output")
            .code,
        "FMINE-REF-507"
    );
}

#[test]
fn issuance_and_preview_share_filed_operating_ownership() {
    use std::fmt::Write as _;

    use fmine_io::omf::json::{Json, parse};
    use fmine_io::xlsx::{MinimalCell, MinimalSheet, build_minimal_xlsx};
    use fmine_public::synthetic::{synthetic_share_label_cells, synthetic_workbooks};

    let root = workspace();
    let (_, _, _, aisc) = synthetic_workbooks(&[(
        "A1".into(),
        MinimalCell::Text(
            "Reconciliation of gold cost of sales to total cash costs and all-in sustaining costs"
                .into(),
        ),
    )])
    .into_iter()
    .find(|(_, kind, _, _)| *kind == fmine_public::sources::SourceKind::AiscReconciliation)
    .expect("synthetic AISC workbook");
    let mut cells = synthetic_share_label_cells("Site H");
    cells.extend([
        (
            "B4".into(),
            MinimalCell::Text("Gold sold (000s ozs attributable share)".into()),
        ),
        ("B5".into(), MinimalCell::Number(150.0)),
    ]);
    let stats = build_minimal_xlsx(&[MinimalSheet {
        name: "QTD".into(),
        hidden: false,
        cells,
    }]);
    let document = b"%PDF-1.7 invented ownership document";
    let digest = sha256(document).to_hex();
    std::fs::write(root.join("corpus/Ownership.pdf"), document).unwrap();
    let mut sources = String::from(
        "schema = \"fmine.sources.v1\"\nissuer = \"synthetic\"\ncorpus_dir = \"corpus\"\n\
         retrieved_utc = \"synthetic\"\nurl_prefix = \"https://example.invalid/\"\n\
         \n[[subject]]\nname = \"Site H\"\n",
    );
    for (kind, name, bytes) in [
        ("aisc_reconciliation", "comparison_aisc.xlsx", aisc),
        ("mine_stats", "comparison_stats.xlsx", stats),
    ] {
        std::fs::write(root.join("corpus").join(name), &bytes).unwrap();
        write!(
            sources,
            "\n[[source]]\nfile = \"{name}\"\nkind = \"{kind}\"\nquarter = \"2030Q1\"\n\
             path = \"{name}\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\n",
            bytes.len(),
            sha256(&bytes).to_hex(),
        )
        .unwrap();
        if kind == "aisc_reconciliation" {
            write!(
                sources,
                "filing_pdf_url = \"https://example.invalid/Ownership.pdf\"\n\
                 filing_pdf_sha256 = \"{digest}\"\nfiling_page = 1\n",
            )
            .unwrap();
        }
    }
    write!(
        sources,
        "\n[[document]]\nfile = \"Ownership.pdf\"\nkind = \"mda\"\n\
         url = \"https://example.invalid/Ownership.pdf\"\nurl_basis = \"W1 table\"\n\
         published_at = \"2030-05-01\"\npublished_at_basis = \"FACT: invented fixture date\"\n\
         pages = 1\nbytes = {}\nsha256 = \"{digest}\"\n",
        document.len(),
    )
    .unwrap();
    std::fs::write(root.join("registries/sources/synthetic.toml"), sources).unwrap();

    let registry = root.join("registries/transcriptions/synthetic.toml");
    std::fs::create_dir_all(registry.parent().unwrap()).unwrap();
    let mut readings =
        String::from("schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n");
    let mut operands = None;
    for (reader, state) in [("reader-a", "unavailable"), ("reader-b", "equal")] {
        write!(
            readings,
            "\n[[entry]]\ndoc = \"Ownership.pdf\"\ndoc_sha256 = \"{digest}\"\npage = 1\n\
             table = \"Operating Performance\"\nrow = \"Site H\"\ncol = \"Ownership\"\n\
             token = \"100%\"\nquantity = \"workbook_ownership_site_h_2030q1\"\nunit = \"percent\"\n\
             basis = \"operating_site_ownership\"\nperiod = \"2030Q1\"\nreader = \"{reader}\"\n",
        )
        .unwrap();
        std::fs::write(&registry, &readings).unwrap();
        let prepared = prepare(&root, Some("synthetic"), None).unwrap();
        let payload = parse(prepared.envelope.payload_json.as_bytes()).unwrap();
        let row = payload
            .get("workbook_comparisons")
            .and_then(|comparison| comparison.get("rows"))
            .and_then(Json::as_array)
            .unwrap()
            .iter()
            .find(|row| row.get("metric").and_then(Json::as_str) == Some("au_sold_attr_koz"))
            .expect("Site H's sold-ounce comparison");
        assert_eq!(row.get("state").and_then(Json::as_str), Some(state));
        let operands_now =
            ["reconciliation", "mine_stats"].map(|key| row.get(key).unwrap().clone());
        for side in &operands_now {
            let [claim] = side.as_array().unwrap() else {
                panic!("exactly one source Claim per workbook");
            };
            assert_eq!(
                claim
                    .get("ownership_basis")
                    .and_then(|basis| basis.get("kind"))
                    .and_then(Json::as_str),
                Some("unprinted")
            );
        }
        if let Some(before) = operands.replace(operands_now.clone()) {
            assert_eq!(before, operands_now);
            assert_eq!(
                row.get("confirmed_share").and_then(Json::as_str),
                Some("1/1")
            );
            let citations = row.get("basis_citations").and_then(Json::as_array).unwrap();
            assert_eq!(
                citations[2].get("sha256").and_then(Json::as_str),
                Some(digest.as_str())
            );
        }
        for (format, name) in [
            (crate::OutputFormat::Json, "json"),
            (crate::OutputFormat::Markdown, "markdown"),
        ] {
            let args = [
                "assure",
                "public",
                "--issuer",
                "synthetic",
                "--format",
                name,
            ]
            .map(str::to_string);
            let (preview, exit) = crate::run(&args, &root);
            assert_eq!(exit, 0);
            assert!(
                prepared.envelope.render(format) == preview,
                "preview differs for {reader} in {name}"
            );
        }
    }

    std::fs::write(
        root.join("corpus/Ownership.pdf"),
        b"changed no longer checked",
    )
    .unwrap();
    let error = prepare(&root, Some("synthetic"), None).expect_err("changed document");
    assert_eq!(error.code, "FMINE-REF-505");
    assert!(error.what.contains("Ownership.pdf"));
}

fn pdf_workspace(rows: &[(&str, &str, &str)]) -> (std::path::PathBuf, String) {
    let root = workspace();
    let path = root.join("registries/sources/synthetic.toml");
    let mut sources = std::fs::read_to_string(&path).expect("registry");
    let mut entries = "schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n".to_string();
    for name in ["one.pdf", "two.pdf"] {
        let bytes = format!("Invented document {name}");
        let digest = sha256(bytes.as_bytes()).to_hex();
        std::fs::write(root.join("corpus").join(name), &bytes).expect("document");
        sources.push_str(&format!("\n[[document]]\nfile = \"{name}\"\nkind = \"mda\"\nurl = \"https://example.invalid/{name}\"\nurl_basis = \"W1 table\"\npublished_at = \"2030-01-01\"\npublished_at_basis = \"FACT: invented fixture date\"\npages = 1\nbytes = {}\nsha256 = \"{digest}\"\n", bytes.len()));
        for &(_, quantity, token) in rows.iter().filter(|row| row.0 == name) {
            for reader in ["reader-a", "reader-b"] {
                entries.push_str(&format!("\n[[entry]]\ndoc = \"{name}\"\ndoc_sha256 = \"{digest}\"\npage = 1\ntable = \"Invented\"\nrow = \"{quantity}\"\ncol = \"amount\"\ntoken = \"{token}\"\nquantity = \"{quantity}\"\nunit = \"usd_m\"\nbasis = \"100%\"\nperiod = \"2030FY\"\nreader = \"{reader}\"\n"));
            }
        }
    }
    std::fs::write(&path, sources).expect("document registry");
    std::fs::create_dir_all(root.join("registries/transcriptions")).expect("transcription dir");
    (root, entries)
}

#[test]
fn issued_pdf_identities_match_preview_and_bind_every_declared_document() {
    let (root, entries) = pdf_workspace(&[
        ("one.pdf", "synthetic_total", "10"),
        ("one.pdf", "first", "4"),
        ("one.pdf", "second", "6"),
    ]);
    let definitions = root.join("registries/pdf_tables/synthetic.toml");
    std::fs::create_dir_all(definitions.parent().unwrap()).unwrap();
    let readings = root.join("registries/transcriptions/synthetic.toml");
    let recipe = r#"schema = "fmine.table-identities.v1"
issuer = "synthetic"
[[identity]]
id = "total"
doc = "one.pdf"
family = "total"
kind = "sum"
total = "synthetic_total"
total_period = "2030FY"
unit = "usd_m"
basis = "100%"
construction = "rounded_once"
convention = "closed"
[[term]]
identity = "total"
quantity = "first"
period = "2030FY"
sign = 1
role = "member"
[[term]]
identity = "total"
quantity = "second"
period = "2030FY"
sign = 1
role = "member"
"#;
    let issue = || prepare(&root, Some("synthetic"), None);
    let bounded = || prepare(&root, Some("synthetic"), Some("2030Q1")).unwrap();
    let historical = bounded();
    std::fs::write(&definitions, recipe).unwrap();
    assert_eq!(issue().unwrap_err().code, "FMINE-REF-506");

    std::fs::write(&readings, entries).unwrap();
    let profile = fmine_public::load_issuer_profile(&root, "synthetic").unwrap();
    let mut preview = fmine_public::run_public_assurance(&profile, &root).unwrap();
    assert_eq!(
        preview.pdf_tables.as_ref().unwrap().ledger().counts(),
        [1, 0, 0, 0, 0]
    );
    let issued = issue().unwrap();
    assert_eq!(issued.anchor, preview.ledger_anchor);
    assert_eq!(
        issued.envelope,
        crate::report_envelope(&mut preview, None, None, None)
    );
    assert!(fmine_public::citation::uncited(&issued.envelope.to_json()).is_empty());
    let changed = recipe.replace("one.pdf", "two.pdf");
    std::fs::write(&definitions, &changed).unwrap();
    let revised = issue().unwrap();
    assert_ne!(revised.anchor, issued.anchor);
    assert_ne!(revised.input_manifest_root, issued.input_manifest_root);
    let snapshot = snapshot(&root, Some("synthetic"), None).unwrap();
    assert_eq!(
        snapshot
            .report
            .pdf_tables
            .as_ref()
            .unwrap()
            .ledger()
            .counts(),
        [0, 0, 0, 0, 1]
    );
    assert_eq!(
        snapshot.inputs["registries/pdf_tables/synthetic.toml"],
        Some(sha256(changed.as_bytes()))
    );
    assert_eq!(
        snapshot.inputs["corpus/two.pdf"],
        Some(sha256(b"Invented document two.pdf"))
    );
    std::fs::write(root.join("corpus/two.pdf"), b"altered").unwrap();
    assert_eq!(issue().unwrap_err().code, "FMINE-REF-505");
    std::fs::write(&definitions, "invalid").unwrap();
    assert_eq!(issue().unwrap_err().code, "FMINE-REF-202");
    let rerun = bounded();
    assert_eq!(rerun.input_manifest_root, historical.input_manifest_root);
    assert_eq!(rerun.envelope, historical.envelope);
}

#[test]
fn pdf_transcriptions_use_captured_registry_bytes_and_the_same_tie_engine() {
    let (root, entries) = pdf_workspace(&[
        ("one.pdf", "synthetic_total", "10"),
        ("two.pdf", "synthetic_total", "10"),
    ]);
    let path = root.join("registries/transcriptions/synthetic.toml");
    std::fs::write(&path, &entries).expect("transcriptions");
    let first = prepare(&root, Some("synthetic"), None).expect("transcribed");
    let profile = fmine_public::load_issuer_profile(&root, "synthetic").expect("profile");
    let mut report = fmine_public::run_public_assurance(&profile, &root).expect("same pipeline");
    assert!(
        report
            .transcriptions
            .as_ref()
            .expect("transcription report")
            .tie
            .is_some()
    );
    assert_eq!(
        first.envelope,
        crate::report_envelope(&mut report, None, None, None)
    );
    let bounded = prepare(&root, Some("synthetic"), Some("2030Q1")).expect("bounded");
    std::fs::write(&path, entries.replace("token = \"10\"", "token = \"11\""))
        .expect("changed transcriptions");
    let second = prepare(&root, Some("synthetic"), None).expect("changed");
    assert_eq!(first.anchor, second.anchor);
    assert_ne!(first.input_manifest_root, second.input_manifest_root);
    assert_ne!(first.envelope, second.envelope);
    assert_eq!(
        bounded.input_manifest_root,
        prepare(&root, Some("synthetic"), Some("2030Q1"))
            .expect("still bounded")
            .input_manifest_root
    );
    std::fs::write(root.join("corpus/one.pdf"), b"altered").expect("altered PDF");
    assert_eq!(
        prepare(&root, Some("synthetic"), None)
            .expect_err("altered PDF")
            .code,
        "FMINE-REF-505"
    );
}

fn company_workspace() -> std::path::PathBuf {
    let root = workspace();
    let registry = root.join("registries/sources/synthetic.toml");
    let mut sources = std::fs::read_to_string(&registry).expect("registry");
    sources.push_str("\n[[subject]]\nname = \"Total Gold\"\n");
    let pdf = b"%PDF-1.7 invented multi-year company figures";
    let digest = sha256(pdf).to_hex();
    std::fs::write(root.join("corpus/Company.pdf"), pdf).expect("company PDF");
    sources.push_str(&format!(
        "\n[[document]]\nfile = \"Company.pdf\"\nkind = \"mda\"\nurl = \"https://example.invalid/Company.pdf\"\nurl_basis = \"W1 table\"\npublished_at = \"2032-02-01\"\npublished_at_basis = \"FACT: invented fixture date\"\npages = 4\nbytes = {}\nsha256 = \"{digest}\"\n", pdf.len()
    ));
    let mut readings = "schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n".to_string();
    for year in [2030, 2031] {
        let mut cells: Vec<_> = [
            ("A1", "Summary of Operations"),
            ("A3", "For the twelve months ended December 31,"),
            ("B4", "Gold produced (000s ozs attributable share)"),
            ("C4", "Gold sold (000s ozs attributable share)"),
            ("D4", "All-In sustaining costs ($/oz)1"),
            ("A5", "Total Gold7"),
        ]
        .map(|(at, label)| (at.to_string(), MinimalCell::Text(label.to_string())))
        .into();
        for (at, value) in [("B3", year), ("B5", 4100), ("C5", 4200), ("D5", 2117)] {
            cells.push((at.to_string(), MinimalCell::Number(f64::from(value))));
        }
        let bytes = build_minimal_xlsx(&[MinimalSheet {
            name: "YTD".into(),
            hidden: false,
            cells,
        }]);
        let file = format!("Company{year}.xlsx");
        std::fs::write(root.join("corpus").join(&file), &bytes).expect("annual workbook");
        sources.push_str(&format!(
            "\n[[source]]\nfile = \"{file}\"\nkind = \"mine_stats\"\nquarter = \"{year}Q4\"\npath = \"{file}\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\n", bytes.len(), sha256(&bytes).to_hex()
        ));
        for (quantity, token, unit, basis, denominator, currency) in [
            (
                "company_gold_aisc_usd_per_oz",
                "2117",
                "USD_per_oz",
                "reported_non_gaap",
                "attributable_ounces_sold",
                "USD",
            ),
            (
                "company_gold_sold_koz",
                "4200",
                "koz",
                "reported",
                "none",
                "none",
            ),
        ] {
            for reader in ["reader-a", "reader-b"] {
                readings.push_str(&format!(
                    "\n[[entry]]\ndoc = \"Company.pdf\"\ndoc_sha256 = \"{digest}\"\npage = 4\ntable = \"Company annual figures\"\nrow = \"{quantity}\"\ncol = \"{year}\"\ntoken = \"{token}\"\nquantity = \"{quantity}\"\nunit = \"{unit}\"\nbasis = \"window={year}-01-01/{year}-12-31;basis={basis};metal_coverage=gold;denominator={denominator};ownership_basis=attributable;currency={currency}\"\nperiod = \"{year}FY\"\nreader = \"{reader}\"\n"
                ));
            }
        }
    }
    std::fs::write(registry, sources).expect("company source registry");
    std::fs::create_dir_all(root.join("registries/transcriptions")).expect("reading directory");
    std::fs::write(
        root.join("registries/transcriptions/synthetic.toml"),
        readings,
    )
    .expect("independent company readings");
    root
}

#[test]
fn issued_company_figures_keep_all_periods_source_claims_and_preview_bytes() {
    let root = company_workspace();
    let profile = fmine_public::load_issuer_profile(&root, "synthetic").expect("profile");
    let mut report = fmine_public::run_public_assurance(&profile, &root).expect("preview report");
    let prepared = prepare(&root, Some("synthetic"), None).expect("all-period company issuance");
    assert_eq!(
        prepared.envelope,
        crate::report_envelope(&mut report, None, None, None)
    );
    let receipt = report.company_figures.as_ref().expect("company figures");
    assert_eq!(receipt.figures().len(), 4);
    for figure in receipt.figures() {
        let check = figure
            .workbook_check
            .as_ref()
            .expect("original company source");
        assert_eq!(
            check.state,
            fmine_public::figures::CompanyWorkbookState::Equal
        );
        assert_eq!(check.claim.key.valid_period.code(), figure.label.period);
        assert!(prepared.claim_ids.contains(&check.claim.claim.claim_id));
        if let Some(sold) = &check.denominator_claim {
            assert!(prepared.claim_ids.contains(&sold.claim.claim_id));
        }
    }
    for (format, name) in [
        (crate::OutputFormat::Json, "json"),
        (crate::OutputFormat::Markdown, "markdown"),
    ] {
        let args = [
            "assure",
            "public",
            "--issuer",
            "synthetic",
            "--format",
            name,
        ]
        .map(str::to_string);
        let (preview, exit) = crate::run(&args, &root);
        assert_eq!(exit, 0);
        assert_eq!(prepared.envelope.render(format), preview);
    }
    let bounded = prepare(&root, Some("synthetic"), Some("2030Q1")).expect("bounded issuance");
    let bounded_profile = profile.through("2030Q1").expect("bounded profile");
    let mut bounded_report =
        fmine_public::run_public_assurance(&bounded_profile, &root).expect("bounded report");
    assert!(bounded_report.company_figures.is_none());
    assert_eq!(
        bounded.envelope,
        crate::report_envelope(&mut bounded_report, None, None, None)
    );
    let registry = root.join("registries/transcriptions/synthetic.toml");
    let readings = std::fs::read_to_string(&registry).expect("reading bytes");
    std::fs::write(
        &registry,
        readings.replace("token = \"2117\"", "token = \"2118\""),
    )
    .expect("changed filed figures");
    let changed = prepare(&root, Some("synthetic"), None).expect("changed comparison");
    assert_eq!(prepared.anchor, changed.anchor);
    assert_ne!(prepared.envelope, changed.envelope);
    assert_ne!(prepared.input_manifest_root, changed.input_manifest_root);
    std::fs::write(root.join("corpus/Company.pdf"), b"altered source").expect("mutate PDF");
    assert_eq!(
        prepare(&root, Some("synthetic"), None)
            .expect_err("PDF changed")
            .code,
        "FMINE-REF-505"
    );
    assert_eq!(
        bounded.input_manifest_root,
        prepare(&root, Some("synthetic"), Some("2030Q1"))
            .expect("unselected PDF is not used")
            .input_manifest_root
    );
}

#[test]
fn issued_company_figures_refuse_incompatible_denominator_labels() {
    let root = company_workspace();
    let path = root.join("registries/transcriptions/synthetic.toml");
    let readings = std::fs::read_to_string(&path).expect("readings");
    std::fs::write(
        &path,
        readings.replace(
            "denominator=attributable_ounces_sold",
            "denominator=attributable_ounces_produced",
        ),
    )
    .expect("source semantic mismatch");
    let profile = fmine_public::load_issuer_profile(&root, "synthetic").expect("profile");
    let preview =
        fmine_public::run_public_assurance(&profile, &root).expect_err("bad filed denominator");
    let issued = prepare(&root, Some("synthetic"), None).expect_err("same refusal before issuance");
    assert_eq!(issued.code, preview.code);
    assert_eq!(issued.what, preview.what);
    assert_eq!(issued.code, "FMINE-REF-208");
}

#[test]
fn consolidation_comparison_and_input_claims_enter_the_issued_recall_inventory() {
    let mut cells: Vec<_> = [
        (
            "A1",
            "Reconciliation of gold cost of sales to total cash costs and all-in sustaining costs",
        ),
        ("A3", "($ millions, except per ounce information)"),
        ("B2", "Declared subtotal"),
        ("C2", "Site A"),
        ("D2", "Site B"),
        ("A5", "Cost of sales applicable to gold production"),
        ("A6", "Depreciation"),
        ("A7", "Non-controlling interests"),
        ("A8", "Total cash costs"),
        ("A9", "General & administrative costs"),
        ("A10", "Minesite sustaining capital expenditures"),
        ("A11", "All-in sustaining costs"),
        ("A13", "Ounces sold - attributable basis (000s ounces)"),
        ("A14", "Cost of sales per ounce"),
        ("A15", "Total cash costs per ounce"),
        ("A16", "All-in sustaining costs per ounce"),
    ]
    .map(|(at, value)| (at.to_string(), MinimalCell::Text(value.to_string())))
    .into();
    for (column, values) in [
        (
            "B",
            [1000, -200, -100, 700, 30, 120, 850, 100, 10000, 7000, 8500],
        ),
        ("C", [400, -80, -40, 280, 0, 50, 330, 40, 10000, 7000, 8250]),
        (
            "D",
            [600, -120, -60, 420, 0, 70, 490, 60, 10000, 7000, 8167],
        ),
    ] {
        for (row, value) in [5, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16]
            .into_iter()
            .zip(values)
        {
            cells.push((
                format!("{column}{row}"),
                MinimalCell::Number(f64::from(value)),
            ));
        }
    }
    let bytes = build_minimal_xlsx(&[MinimalSheet {
        name: "Q1 2030".into(),
        hidden: false,
        cells,
    }]);
    let workbook = Workbook::from_bytes("Consolidation.xlsx", &bytes).expect("source workbook");
    let source = fmine_public::LoadedSource {
        file_name: "Consolidation.xlsx".into(),
        kind: fmine_public::sources::SourceKind::AiscReconciliation,
        quarter: "2030Q1".into(),
        url: "synthetic:consolidation".into(),
        url_basis: "invented fixture".into(),
        bytes: bytes.len() as u64,
        census: workbook.cell_census(),
        workbook,
    };
    let mut profile = fmine_public::synthetic::synthetic_profile();
    profile.subjects = ["Declared subtotal", "Site A", "Site B"]
        .map(str::to_string)
        .into();
    profile.regions.clear();
    profile.reconstructions.clear();
    profile.missing_facts.clear();
    profile.shares.clear();
    profile.subtotal_members = ["Site A", "Site B"]
        .map(|member| fmine_registry::sources::SubtotalMemberRow {
            subtotal: "Declared subtotal".into(),
            member: member.into(),
            period_from: "2030Q1".into(),
            period_to: None,
            evidence: "invented explicit membership".into(),
        })
        .into();
    let report = fmine_public::assess(&profile, Lane::Synthetic, vec![source]);
    let comparisons = crate::assure_report::consolidation_claims(&report);
    assert_eq!(comparisons.len(), 1);
    let comparison = &comparisons[0];
    assert!(!comparison.parents.is_empty());
    let source_ids: BTreeSet<_> = report
        .public_claims
        .cells
        .values()
        .map(|c| c.claim.claim_id)
        .collect();
    assert!(!source_ids.contains(&comparison.claim_id));
    assert!(comparison.parents.iter().all(|id| !source_ids.contains(id)));
    let mut preview = report.clone();
    let envelope = crate::report_envelope(&mut preview, None, None, None);
    assert!(
        envelope
            .payload_json
            .contains(&comparison.claim_id.to_string())
    );
    let prepared = finish(report, Inputs::new(), None, None, None).expect("issued comparison");
    assert_eq!(prepared.envelope, envelope);
    for id in source_ids
        .into_iter()
        .chain(std::iter::once(comparison.claim_id))
        .chain(comparison.parents.iter().copied())
    {
        assert!(
            prepared.claim_ids.contains(&id),
            "missing issued Claim {id}"
        );
    }
}

#[test]
fn issuance_applies_and_binds_optional_sources_enrichment_sidecar() {
    let root = workspace();
    let before = prepare(&root, Some("synthetic"), None).expect("baseline without sidecar");
    let sidecar = root.join("registries/sources/synthetic.enrich.toml");
    std::fs::write(
        &sidecar,
        "schema = \"fmine.sources.enrich.v1\"\nissuer = \"synthetic\"\next_note = \"v1\"\n",
    )
    .expect("write sidecar v1");
    let with_sidecar = prepare(&root, Some("synthetic"), None).expect("issuance with sidecar v1");
    assert_ne!(with_sidecar.input_manifest_root, before.input_manifest_root);
    let args = [
        "assure",
        "public",
        "--issuer",
        "synthetic",
        "--format",
        "json",
    ]
    .map(str::to_string);
    let (preview, exit) = crate::run(&args, &root);
    assert_eq!(exit, 0);
    assert_eq!(
        with_sidecar.envelope.render(crate::OutputFormat::Json),
        preview
    );

    std::fs::write(
        &sidecar,
        "schema = \"fmine.sources.enrich.v1\"\nissuer = \"synthetic\"\next_note = \"v2\"\n",
    )
    .expect("write sidecar v2");
    let edited = prepare(&root, Some("synthetic"), None).expect("issuance with sidecar v2");
    assert_ne!(edited.input_manifest_root, with_sidecar.input_manifest_root);

    std::fs::write(
        &sidecar,
        "schema = \"fmine.sources.enrich.v1\"\nissuer = \"synthetic\"\nunknown_field = \"nope\"\n",
    )
    .expect("write invalid sidecar");
    assert_eq!(
        prepare(&root, Some("synthetic"), None)
            .expect_err("invalid sidecar refused")
            .code,
        "FMINE-REF-506"
    );
}
