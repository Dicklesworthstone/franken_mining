//! Public CLI contracts exercised across the crate boundary; production internals stay unit tested.

#[cfg(test)]
mod public_adapters {
    use std::path::Path;

    use fmine_cli::packet::{ChallengePacket, packets_from_report};
    use fmine_public::aisc::{self, IdentityState, OperandValue};
    use fmine_public::run_synthetic_assurance;
    use fmine_public::sources::SourceKind;

    #[test]
    fn ordering_does_not_change_packet_ids_or_bytes() {
        let mut report = run_synthetic_assurance(&[]).expect("synthetic assurance");
        let original = packets_from_report(&report).expect("packets");
        report.instances.reverse();
        report.sources.reverse();
        for instance in &mut report.instances {
            instance.operands.reverse();
            if let IdentityState::IssuerDiscrepancy(c) = &mut instance.state {
                c.line_cells.reverse();
            }
        }
        let reordered = packets_from_report(&report).expect("reordered packets");
        assert_eq!(
            original
                .iter()
                .map(ChallengePacket::to_json)
                .collect::<Vec<_>>(),
            reordered
                .iter()
                .map(ChallengePacket::to_json)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            original
                .iter()
                .map(ChallengePacket::to_markdown)
                .collect::<Vec<_>>(),
            reordered
                .iter()
                .map(ChallengePacket::to_markdown)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn missing_source_and_mismatched_ledger_operand_refuse() {
        let mut report = run_synthetic_assurance(&[]).expect("synthetic assurance");
        report
            .sources
            .retain(|s| s.kind != SourceKind::AiscReconciliation);
        assert_eq!(
            packets_from_report(&report)
                .expect_err("source missing")
                .code,
            "FMINE-REF-506"
        );
        let mut report = run_synthetic_assurance(&[]).expect("synthetic assurance");
        let instance = report
            .instances
            .iter_mut()
            .find(|i| i.subject == "Site B" && i.family == aisc::IdentityFamily::TccFooting)
            .expect("instance");
        instance.operands[0].value = OperandValue::Int(999);
        assert_eq!(
            packets_from_report(&report)
                .expect_err("source differs")
                .code,
            "FMINE-REF-208"
        );
    }

    #[test]
    fn typed_execute_rejects_reserved_synthetic_issuer() {
        use fmine_cli::mirror::{Command as MirrorCommand, execute, parse};
        let args: Vec<String> = [
            "mirror",
            "--asset",
            "example-jv",
            "--period",
            "2025",
            "--as-of",
            "2026-02-01",
            "--left-issuer",
            "alpha",
            "--left-document",
            "Left.pdf",
            "--right-issuer",
            "beta",
            "--right-document",
            "Right.pdf",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let MirrorCommand::Public(mut selection) = parse(&args).expect("valid explicit selection")
        else {
            panic!("explicit reporters must select the public path");
        };
        selection.reporters[0].issuer = "synthetic".into();
        let report = execute(
            &MirrorCommand::Public(selection),
            Path::new("unused-workspace"),
        );
        assert_eq!(
            report.refusal.as_ref().expect("typed refusal").code,
            "FMINE-REF-107"
        );
        assert_ne!(report.exit_code, 0);
        assert!(!report.payload_json.contains("\"status\":\"consistent\""));
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use self::workspace_root as root;
    use fmine_cli::{CliCommand, Envelope, execute_command, invoke, parse_args};
    use fmine_evidence::{Refusal, RefusalCode};
    use fmine_public::run_public_assurance;
    use fmine_public::sources::{load_issuer_profile, registry_path};

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf()
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    /// The four INV-002 flags, all false, written by hand from BD-329.S3 (not taken from `FLAGS_JSON`).
    const FLAGS: &str = "{\"reserve_disclosure_claim\":false,\"execution_authorized\":false,\
                         \"geotechnical_signoff\":false,\"regulatory_compliance_claim\":false}";

    fn scratch(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("fmine-cli-{tag}-{}", std::process::id()))
    }

    /// A workspace holding a copy of the barrick registry and no corpus.
    fn no_corpus_workspace(tag: &str) -> PathBuf {
        let ws = scratch(tag);
        let reg = registry_path(&ws, "barrick");
        std::fs::create_dir_all(reg.parent().expect("dir")).expect("registry dir");
        std::fs::copy(registry_path(&workspace_root(), "barrick"), &reg).expect("copy registry");
        ws
    }

    /// A synthetic issuer workspace: `assure public --issuer synthetic` runs there on invented numbers.
    fn synthetic_workspace(tag: &str) -> PathBuf {
        let ws = scratch(tag);
        fmine_public::synthetic::write_issuer_workspace(&ws).expect("synthetic workspace");
        ws
    }

    fn historical_expected(root: &Path) -> fmine_public::sources::ExpectedRoot {
        let profile = fmine_public::load_issuer_profile(root, "barrick")
            .and_then(|p| p.through("2026Q2"))
            .expect("historical registry");
        let mut lines: Vec<_> = profile
            .sources
            .iter()
            .map(|s| format!("{}\t{}\n", s.file_name, s.sha256_hex))
            .collect();
        lines.sort();
        let epoch = fmine_core::hash::sha256(lines.concat().as_bytes()).to_hex();
        fmine_public::sources::load_expected_roots(&fmine_public::sources::expected_roots_path(
            root, "barrick",
        ))
        .expect("expected roots")
        .into_iter()
        .rev()
        .find(|e| e.registry_epoch == epoch)
        .expect("expected historical source epoch")
    }

    #[test]
    #[ignore = "requires verified Barrick workbooks, PDFs and local two-reader recovery inputs"]
    fn test_real_recovery_is_embedded_in_assurance_with_separate_digest() {
        let root = workspace_root();
        let recovery = fmine_public::recovery::run_public(&root, "barrick", Some("2026Q2"))
            .expect("registered recovery evidence");
        assert_eq!(recovery.quarters.len(), 14);
        assert!(recovery.quarters.iter().all(|q| q.outcome.is_ok()));
        // FACT (fmine-public/CONTRACT.md). The dedicated retrospective model selects
        // workbook releases while retaining the current authenticated training documents.
        let (gap, _) = invoke(
            &args(&[
                "recovery",
                "gap",
                "--issuer",
                "barrick",
                "--through",
                "2026Q2",
            ]),
            &root,
        );
        assert_eq!((gap.status, gap.exit_code), ("ok", 0), "{:?}", gap.refusal);
        assert_eq!(gap.payload_json, recovery.to_json());
        assert!(gap.to_json().contains(FLAGS));

        // The sealed workbook epoch excludes PDF-derived model results.
        let (env, _) = invoke(
            &args(&[
                "assure",
                "public",
                "--issuer",
                "barrick",
                "--through",
                "2026Q2",
            ]),
            &root,
        );
        assert_eq!((env.status, env.exit_code), ("ok", 0), "{:?}", env.refusal);
        assert!(env.payload_json.contains("\"recovery\":null,"));
        let expected = historical_expected(&root);
        assert_eq!(
            env.certificate.as_deref(),
            Some(expected.state_root.as_str())
        );
        assert_eq!(env.anchor_id.as_deref(), Some(expected.anchor_id.as_str()));
        assert_ne!(recovery.digest().to_hex(), expected.state_root);
        assert!(env.to_json().contains(FLAGS));
        drop(env);

        let full = fmine_public::recovery::run_public(&root, "barrick", None)
            .expect("unbounded registered recovery evidence");
        assert!(full.quarters.len() > recovery.quarters.len());
        assert!(full.quarters.iter().all(|q| q.outcome.is_ok()));
        let (assurance, _) = invoke(&args(&["assure", "public", "--issuer", "barrick"]), &root);
        assert_eq!(
            (assurance.status, assurance.exit_code),
            ("ok", 0),
            "{:?}",
            assurance.refusal
        );
        assert!(
            assurance
                .payload_json
                .contains(&format!("\"recovery\":{}", full.to_json()))
        );
        let certificate = assurance
            .certificate
            .as_ref()
            .expect("workbook certificate");
        assert_ne!(&full.digest().to_hex(), certificate);
        assert!(assurance.to_json().contains(FLAGS));
    }

    const STATE_I: &str = "\"state\":\"i\"";
    const ISSUER_ASSERTION: &str = "\"evidence\":\"Assertion\",\"source\":\"issuer\"";

    /// The objects of every `"key":[{..},..]` array, with braces balanced outside strings.
    fn json_objects<'a>(json: &'a str, key: &str) -> Vec<&'a str> {
        let mut found = Vec::new();
        for (at, _) in json.match_indices(&format!("\"{key}\":[{{")) {
            let start = at + key.len() + 4;
            let (mut from, mut depth, mut in_str, mut escaped) = (start, 0_u32, false, false);
            for (i, c) in json[start..].char_indices() {
                match c {
                    _ if escaped => escaped = false,
                    '\\' if in_str => escaped = true,
                    '"' => in_str = !in_str,
                    '{' if !in_str => {
                        if depth == 0 {
                            from = start + i;
                        }
                        depth += 1;
                    }
                    '}' if !in_str => {
                        depth -= 1;
                        if depth == 0 {
                            found.push(&json[from..=start + i]);
                        }
                    }
                    ']' if !in_str && depth == 0 => break,
                    _ => {}
                }
            }
        }
        found
    }

    /// bd-306n.3: an issuer's figure is reported as an assertion, whether it reproduced or not. Reproducing shows
    /// its figures agree with each other; it does not show they are true.
    #[test]
    fn test_assure_synthetic_reports_assertion_issuer() {
        let root = workspace_root();
        let (cmd, _, ws) =
            parse_args(&args(&["assure", "public", "--synthetic"]), &root).expect("parse");
        let env = execute_command(&cmd, &ws);
        assert_eq!((env.exit_code, env.status), (0, "ok"));
        let json = env.to_json();
        let instances = json_objects(&json, "instances");
        // The walk must reach the 40 state-(i) instances, or the loop below passes on nothing.
        let reproduced = instances.iter().filter(|i| i.contains(STATE_I)).count();
        assert_eq!(reproduced, 40, "{json}");
        // 2 + 1 + 2 in the visible scope, and the one the hidden sheet `Q4 2029` holds.
        let exceptions = json_objects(&json, "exceptions");
        assert_eq!(exceptions.len(), 6, "{json}");
        for instance in instances.iter().chain(&exceptions) {
            assert!(instance.contains(ISSUER_ASSERTION), "{instance}");
        }
        println!(
            "{{\"test\":\"assure_synthetic_assertion_issuer\",\"instances\":{},\"exceptions\":{},\
             \"non_assertion\":0}}",
            instances.len(),
            exceptions.len()
        );
    }

    /// bd-306n.3 over the real workbooks: one line per workbook, then a summary. Run at the 2026Q2 bound, so a
    /// later quarter's registry row changes neither the file set nor E822's count.
    #[test]
    #[ignore = "needs the registered Barrick workbooks (through 2026Q2) under corpus_of_input_docs/downloaded/mine_stats/"]
    fn test_assure_public_reports_every_barrick_instance_as_issuer_assertion() {
        let root = workspace_root();
        let (cmd, _, ws) = parse_args(
            &args(&[
                "assure",
                "public",
                "--issuer",
                "barrick",
                "--through",
                "2026Q2",
            ]),
            &root,
        )
        .expect("parse");
        let env = execute_command(&cmd, &ws);
        assert_eq!(env.exit_code, 0, "{}", env.to_json());
        let json = env.to_json();
        let mut by_file: std::collections::BTreeMap<&str, (u32, u32)> =
            std::collections::BTreeMap::new();
        for instance in json_objects(&json, "instances") {
            let at = instance.strip_prefix("{\"at\":\"").expect("at");
            let file = at.split(':').next().expect("file");
            let row = by_file.entry(file).or_default();
            row.0 += 1;
            row.1 += u32::from(instance.contains(ISSUER_ASSERTION));
        }
        let (mut total, mut other) = (0, 0);
        for (file, (instances, assertion_issuer)) in &by_file {
            let other_class = instances - assertion_issuer;
            println!(
                "{{\"file\":\"{file}\",\"instances\":{instances},\"assertion_issuer\":{assertion_issuer},\
                 \"other_class\":{other_class}}}"
            );
            total += instances;
            other += other_class;
        }
        println!(
            "{{\"files\":{},\"instances\":{total},\"non_assertion\":{other}}}",
            by_file.len()
        );
        // Instances come from the registered AISC workbooks; Mine Stats files carry none.
        let want: std::collections::BTreeSet<String> = load_issuer_profile(&root, "barrick")
            .and_then(|profile| profile.through("2026Q2"))
            .expect("registry")
            .sources
            .into_iter()
            .filter(|s| s.kind == fmine_public::sources::SourceKind::AiscReconciliation)
            .map(|s| s.file_name)
            .collect();
        let got: std::collections::BTreeSet<String> =
            by_file.keys().map(|f| (*f).to_string()).collect();
        assert_eq!(got, want);
        // E822's count at the 2026Q2 bound.
        assert_eq!(total, 2595);
        assert_eq!(other, 0);
    }

    /// A synthetic issuer workspace that `doctor` can also load: every top-level catalogue registry copied in.
    fn doctor_workspace(tag: &str) -> PathBuf {
        let ws = synthetic_workspace(tag);
        let registries = workspace_root().join("registries");
        for entry in std::fs::read_dir(&registries).expect("registries dir") {
            let path = entry.expect("entry").path();
            if path.extension().is_some_and(|e| e == "toml") {
                let name = path.file_name().expect("file name");
                std::fs::copy(&path, ws.join("registries").join(name))
                    .expect("copy catalogue registry");
            }
        }
        ws
    }

    #[test]
    fn test_partner_html_pins_do_not_grant_workbook_assurance() {
        let ws = doctor_workspace("partner-digest");
        let dir = ws.join("filings");
        std::fs::create_dir_all(&dir).expect("filing directory");
        let mut registry = String::from(
            "schema = \"fmine.sources.v1\"\nissuer = \"partner\"\ncorpus_dir = \"unused\"\n\
             retrieved_utc = \"2026-05-01T00:00:00Z\"\nurl_prefix = \"https://example.invalid/\"\n\
             [[subject]]\nname = \"Example\"\n",
        );
        for (file, text) in [("ok.htm", "123"), ("bad.htm", "456"), ("absent.htm", "789")] {
            let sha = fmine_core::hash::sha256(text.as_bytes()).to_hex();
            registry.push_str(&format!(
                "[[html]]\nfile = \"{file}\"\ndir = \"filings\"\nrelease = \"2026Q1\"\n\
                 url = \"https://example.invalid/{file}\"\nurl_basis = \"fetched and verified 2026-05-01\"\n\
                 published_at = \"2026-04-30\"\npublished_at_basis = \"FACT: synthetic fixture\"\n\
                 bytes = 3\nsha256 = \"{sha}\"\n"
            ));
        }
        std::fs::write(registry_path(&ws, "partner"), registry).expect("registry");
        std::fs::write(dir.join("ok.htm"), "123").expect("matching bytes");
        std::fs::write(dir.join("bad.htm"), "457").expect("altered bytes");
        let report = execute_command(&CliCommand::Doctor, &ws).to_json();
        for expected in [
            r#""issuer":"partner","registry_ok":true,"sources_registered":3,"sources_present":2,"sources_verified":1"#,
            r#""file":"ok.htm","present":true,"bytes_ok":true,"digest_ok":true"#,
            r#""file":"bad.htm","present":true,"bytes_ok":true,"digest_ok":false"#,
            r#""file":"absent.htm","present":false,"bytes_ok":false,"digest_ok":false"#,
            "issuer:partner:absent.htm: registered HTML filing was not found",
        ] {
            assert!(report.contains(expected), "{expected}: {report}");
        }
        let triage = execute_command(&CliCommand::Triage, &ws).to_json();
        assert!(triage.contains(r#""issuer":"partner","what":"no registered workbooks""#));
        let assurance = execute_command(
            &CliCommand::AssurePublic {
                issuer: "partner".into(),
                through: None,
            },
            &ws,
        );
        assert_eq!(
            assurance.refusal.expect("no workbooks").code,
            "FMINE-REF-201"
        );
    }

    /// BD-339.S2: doctor checks each registered file's size and sha256. Every synthetic file verifies; after one
    /// byte of one file is flipped, that file alone is present with `digest_ok: false`.
    #[test]
    fn test_doctor_reports_digest_per_file() {
        let ws = doctor_workspace("doctor-digest");
        let profile = load_issuer_profile(&ws, "synthetic").expect("synthetic registry");
        let n = profile.sources.len();
        let env = execute_command(&CliCommand::Doctor, &ws);
        let json = env.to_json();
        assert!(
            json.contains(&format!(
                "{{\"issuer\":\"synthetic\",\"registry_ok\":true,\"sources_registered\":{n},\"sources_present\":{n},\"sources_verified\":{n},"
            )),
            "{json}"
        );
        let first = &profile.sources[0];
        let path = ws.join(&profile.corpus_dir).join(&first.file_name);
        let mut bytes = std::fs::read(&path).expect("synthetic file");
        bytes[0] ^= 1;
        std::fs::write(&path, &bytes).expect("flip one byte");
        let json = execute_command(&CliCommand::Doctor, &ws).to_json();
        assert!(
            json.contains(&format!(
                "\"sources_present\":{n},\"sources_verified\":{},",
                n - 1
            )),
            "{json}"
        );
        assert!(
            json.contains(&format!(
                "{{\"file\":\"{}\",\"present\":true,\"bytes_ok\":true,\"digest_ok\":false}}",
                first.file_name
            )),
            "{json}"
        );
        let missing = &profile.sources[1];
        std::fs::rename(
            ws.join(&profile.corpus_dir).join(&missing.file_name),
            ws.join(&profile.corpus_dir).join("moved_aside"),
        )
        .expect("move a scratch file aside");
        let json = execute_command(&CliCommand::Doctor, &ws).to_json();
        assert!(
            json.contains(&format!(
                "\"sources_present\":{},\"sources_verified\":{},",
                n - 1,
                n - 2
            )),
            "{json}"
        );
        assert!(
            json.contains(&format!(
                "{{\"file\":\"{}\",\"present\":false,\"bytes_ok\":false,\"digest_ok\":false}}",
                missing.file_name
            )),
            "{json}"
        );
    }

    #[test]
    fn test_doctor_length_mismatch_agrees_with_triage_and_assurance() {
        let ws = doctor_workspace("doctor-length");
        let profile = load_issuer_profile(&ws, "synthetic").expect("synthetic registry");
        let first = &profile.sources[0];
        let n = profile.sources.len();
        let registry = registry_path(&ws, "synthetic");
        let text = std::fs::read_to_string(&registry).expect("read scratch registry");
        let pin = format!(
            "\nbytes = {}\nsha256 = \"{}\"",
            first.bytes, first.sha256_hex
        );
        let wrong_pin = format!(
            "\nbytes = {}\nsha256 = \"{}\"",
            first.bytes + 1,
            first.sha256_hex
        );
        assert_eq!(text.matches(&pin).count(), 1);
        std::fs::write(&registry, text.replacen(&pin, &wrong_pin, 1))
            .expect("change only the length");

        let expected = format!(
            "\"issuer\":\"synthetic\",\"registry_ok\":true,\"sources_registered\":{n},\"sources_present\":{n},\"sources_verified\":{}",
            n - 1
        );
        let (triage, _) = invoke(&[], &ws);
        assert_eq!((triage.exit_code, triage.status), (0, "ok"));
        assert!(
            triage.payload_json.contains(&format!("{{{expected}}}")),
            "{}",
            triage.to_json()
        );

        let (assurance, _) = invoke(&args(&["assure", "public", "--issuer", "synthetic"]), &ws);
        assert_eq!((assurance.exit_code, assurance.status), (8, "refused"));
        assert_eq!(
            assurance.refusal.as_ref().map(|r| r.code),
            Some(RefusalCode::DigestMismatch505.as_str())
        );

        let (doctor, _) = invoke(&args(&["doctor"]), &ws);
        assert_eq!((doctor.exit_code, doctor.status), (0, "ok"));
        assert!(
            doctor.payload_json.contains(&format!("{{{expected},")),
            "{}",
            doctor.to_json()
        );
        assert!(
            doctor.payload_json.contains(&format!(
                "{{\"file\":\"{}\",\"present\":true,\"bytes_ok\":false,\"digest_ok\":true}}",
                first.file_name
            )),
            "{}",
            doctor.to_json()
        );
    }

    #[test]
    fn test_registered_workbook_path_can_be_present_but_unreadable() {
        let ws = doctor_workspace("doctor-nonregular");
        let profile = load_issuer_profile(&ws, "synthetic").expect("synthetic registry");
        let first = &profile.sources[0];
        let n = profile.sources.len();
        let path = ws.join(&profile.corpus_dir).join(&first.file_name);
        let original = path.with_extension("saved");
        std::fs::rename(&path, &original).expect("set aside the scratch workbook");
        std::fs::create_dir(&path).expect("place a directory at its registered path");

        let (doctor, _) = invoke(&args(&["doctor"]), &ws);
        let (triage, _) = invoke(&[], &ws);
        let issuer_args = args(&["assure", "public", "--issuer", "synthetic"]);
        let (assurance, _) = invoke(&issuer_args, &ws);
        let refusal = assurance.refusal.expect("assurance refuses the directory");
        assert_eq!(
            refusal.code,
            RefusalCode::InputMissingOrUnreadable506.as_str()
        );
        let expected_counts = format!(
            "\"sources_registered\":{n},\"sources_present\":{n},\"sources_verified\":{}",
            n - 1,
        );
        let diagnosed = doctor.payload_json.contains(&format!("{expected_counts},"));
        let triaged = triage
            .payload_json
            .contains(&format!("{expected_counts}}}"));
        let refused = refusal
            .what
            .contains(&format!("unreadable: {}", first.file_name));
        assert!(
            diagnosed && triaged && refused,
            "doctor: {}\ntriage: {}\nassurance: {}",
            doctor.payload_json,
            triage.payload_json,
            refusal.what,
        );
        assert!(doctor.payload_json.contains(&format!(
            "{{\"file\":\"{}\",\"present\":true,\"bytes_ok\":false,\"digest_ok\":false}}",
            first.file_name
        )));
        assert!(
            refusal
                .what
                .contains("registered workbook must be a regular file")
        );

        #[cfg(unix)]
        {
            std::fs::rename(&path, path.with_extension("directory"))
                .expect("set aside the directory");
            std::os::unix::fs::symlink(&original, &path).expect("link to the regular workbook");
            let (assurance, _) = invoke(&issuer_args, &ws);
            assert_eq!((assurance.exit_code, assurance.status), (0, "ok"));
            let (doctor, _) = invoke(&args(&["doctor"]), &ws);
            assert!(doctor.payload_json.contains(&format!(
                "\"sources_registered\":{n},\"sources_present\":{n},\"sources_verified\":{n},"
            )));
        }
    }

    /// BD-339.S2: a digest mismatch is a diagnosis, not a refusal.
    #[test]
    fn test_doctor_never_refuses_on_digest_mismatch() {
        let ws = doctor_workspace("doctor-norefuse");
        let profile = load_issuer_profile(&ws, "synthetic").expect("synthetic registry");
        let path = ws
            .join(&profile.corpus_dir)
            .join(&profile.sources[0].file_name);
        std::fs::write(&path, b"not the registered bytes").expect("overwrite scratch file");
        let env = execute_command(&CliCommand::Doctor, &ws);
        assert_eq!((env.exit_code, env.status), (0, "ok"), "{}", env.to_json());
        assert!(
            env.to_json()
                .contains("\"present\":true,\"bytes_ok\":false,\"digest_ok\":false"),
            "{}",
            env.to_json()
        );
    }

    const FLAG_NAMES: [&str; 4] = [
        "reserve_disclosure_claim",
        "execution_authorized",
        "geotechnical_signoff",
        "regulatory_compliance_claim",
    ];

    fn envelope_for(a: &[&str]) -> Envelope {
        invoke(&args(a), &workspace_root()).0
    }

    /// Gate run on the real registered workbooks (public lane; the files are not in git). Run with
    /// `cargo test -p xtask --test cli_public_contract -- --ignored` where
    /// `corpus_of_input_docs/downloaded/mine_stats/` is present; the real-files CI job runs it in stage
    /// test_public_integration.
    #[test]
    #[ignore = "needs the registered Barrick workbooks (through 2026Q2) under corpus_of_input_docs/downloaded/mine_stats/"]
    fn test_cli_assure_public_barrick_real_files() {
        let root = workspace_root();
        let (cmd, _, ws) = parse_args(
            &args(&[
                "assure",
                "public",
                "--issuer",
                "barrick",
                "--through",
                "2026Q2",
            ]),
            &root,
        )
        .expect("parse");
        let env = execute_command(&cmd, &ws);
        assert_eq!((env.exit_code, env.status), (0, "ok"), "{}", env.to_json());
        let json = env.to_json();
        assert!(json.contains("\"lane\":\"public\",\"gate_eligible\":true"));
        assert!(json.contains("\"through\":\"2026Q2\""));
        // Regression pin of this implementation's output, not an independent value: the root and anchor of the
        // latest row of repro/barrick/expected.toml for this source epoch (BD-339.S1).
        let last = historical_expected(&root);
        assert!(
            json.contains(&format!("\"state_root\":\"{}\"", last.state_root)),
            "root differs from the expected row of {}",
            last.commit
        );
        assert_eq!(
            env.anchor_id.as_deref(),
            Some(last.anchor_id.as_str()),
            "anchor differs from the expected row of {}",
            last.commit
        );
        use fmine_io::omf::json::{self as payload_json, Json};
        let payload = payload_json::parse(env.payload_json.as_bytes()).expect("assurance payload");
        let ledger = payload.get("identity_ledger").expect("identity ledger");
        assert_eq!(ledger.get("aisc_tables").and_then(Json::u64), Some(34));
        assert_eq!(
            ledger
                .get("instances")
                .and_then(|value| value.get("v"))
                .and_then(Json::u64),
            Some(2595)
        );
        // BD-331.S2 (census E828): the hidden scope is reported, labelled and never counted. BD-331.S4 (region
        // census, E840): its three regional rates move v → i twice and v → iv once.
        let hidden = payload.get("hidden_scope").expect("hidden scope");
        assert_eq!(
            hidden.get("scope").and_then(Json::as_str),
            Some("sheet not displayed to readers")
        );
        assert_eq!(hidden.get("counted").and_then(Json::as_bool), Some(false));
        let states = hidden.get("by_state").expect("hidden states");
        for (scope, field, count) in [
            (hidden, "aisc_tables", 6),
            (hidden, "instances", 435),
            (states, "i", 406),
            (states, "ii", 0),
            (states, "iii", 1),
            (states, "iv", 18),
            (states, "v", 0),
            (states, "np", 10),
        ] {
            assert_eq!(
                scope
                    .get(field)
                    .and_then(|v| v.get("v"))
                    .and_then(Json::u64),
                Some(count)
            );
        }
        // BD-331.S3 (census E826): 263 stated-share fits move v → i and 65 misses v → iv. bd-jg43.3 (census
        // E838): E823's 12 Loulo-Gounkoto instances move v → i on displayed values. BD-331.S4 (region census,
        // E840): of the 51 regional rates, 41 move v → i and 10 v → iv.
        let totals = ledger.get("totals").expect("totals by state");
        for (state, count) in [
            ("i", 2436),
            ("ii", 3),
            ("iii", 4),
            ("iv", 92),
            ("v", 0),
            ("np", 60),
        ] {
            assert_eq!(
                totals
                    .get(state)
                    .and_then(|value| value.get("v"))
                    .and_then(Json::u64),
                Some(count)
            );
        }
        // The public-lane envelope: the root as certificate, the no-claim line, and its two next actions.
        assert_eq!(env.certificate.as_deref(), Some(last.state_root.as_str()));
        assert_eq!(env.no_claim, Some(fmine_public::NO_CLAIM));
        let commands: Vec<&str> = env
            .next_actions
            .iter()
            .map(|a| a.command.as_str())
            .collect();
        assert_eq!(
            commands,
            ["fmine assure public --synthetic", "fmine robot-docs"]
        );
    }

    /// bd-plx1's e2e at the envelope: a synthetic workspace with one registered document and a two-reader
    /// transcription registry runs and prints the `transcriptions` section; one reader's altered token refuses
    /// (exit 8) naming the locator; a removed document refuses (exit 8) naming the file. Rows are invented.
    #[test]
    fn test_assure_public_transcriptions_refuse_by_locator_and_document() {
        let ws = synthetic_workspace("transcribe");
        let doc: &[u8] = b"%PDF-1.7 synthetic document, never parsed";
        std::fs::write(ws.join("corpus").join("Doc.pdf"), doc).expect("document");
        let sha = fmine_core::hash::sha256(doc).to_hex();
        let reg = registry_path(&ws, "synthetic");
        let mut toml = std::fs::read_to_string(&reg).expect("registry");
        toml.push_str(&format!(
            "\n[[document]]\nfile = \"Doc.pdf\"\nkind = \"mda\"\nurl = \"https://example.invalid/Doc.pdf\"\n\
             url_basis = \"W1 table\"\npublished_at = \"2030-02-01\"\npublished_at_basis = \"FACT: synthetic\"\n\
             pages = 3\nbytes = {}\nsha256 = \"{sha}\"\n",
            doc.len()
        ));
        std::fs::write(&reg, toml).expect("registry");
        let rows = |second: &str| {
            let entry = |reader: &str, token: &str| {
                format!(
                    "\n[[entry]]\ndoc = \"Doc.pdf\"\ndoc_sha256 = \"{sha}\"\npage = 2\ntable = \"Table\"\nrow = \"Row\"\n\
                     col = \"Col\"\ntoken = \"{token}\"\nquantity = \"q\"\nunit = \"Moz\"\nbasis = \"attributable\"\n\
                     period = \"2030\"\nreader = \"{reader}\"\n"
                )
            };
            format!(
                "schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n{}{}",
                entry("reader_a", "(1.5)"),
                entry("reader_b", second)
            )
        };
        let path = fmine_public::sources::transcriptions_path(&ws, "synthetic");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        let cmd = CliCommand::AssurePublic {
            issuer: "synthetic".to_string(),
            through: None,
        };
        std::fs::write(&path, rows("(1.5)")).expect("rows");
        let env = execute_command(&cmd, &ws);
        assert_eq!((env.exit_code, env.status), (0, "ok"), "{}", env.to_json());
        assert!(
            env.to_json()
                .contains("\"entries\":2,\"accepted\":1,\"accepted_digest\":"),
            "{}",
            env.to_json()
        );
        // The readers disagree, so the value is not observable from the evidence (202, exit 3).
        std::fs::write(&path, rows("(1.6)")).expect("rows");
        let env = execute_command(&cmd, &ws);
        assert_eq!((env.exit_code, env.status), (3, "refused"));
        let json = env.to_json();
        assert!(json.contains("\"code\":\"FMINE-REF-202\""), "{json}");
        assert!(
            json.contains("at Doc.pdf:p2:Table:Row/Col (reader_a, reader_b: token)"),
            "{json}"
        );
        assert!(
            !json.contains("1.6") && json.contains("\"payload\":null"),
            "{json}"
        );
        std::fs::write(&path, rows("(1.5)")).expect("rows");
        // A registered document that is altered is a digest mismatch (505, exit 8); one that is gone is
        // foundation I/O (506, exit 5).
        std::fs::write(ws.join("corpus").join("Doc.pdf"), b"%PDF-1.4 altered")
            .expect("alter document");
        let env = execute_command(&cmd, &ws);
        assert_eq!((env.exit_code, env.status), (8, "refused"));
        let json = env.to_json();
        assert!(json.contains("\"code\":\"FMINE-REF-505\""), "{json}");
        std::fs::remove_file(ws.join("corpus").join("Doc.pdf")).expect("remove document");
        let env = execute_command(&cmd, &ws);
        assert_eq!((env.exit_code, env.status), (5, "refused"));
        let json = env.to_json();
        assert!(json.contains("\"code\":\"FMINE-REF-506\""), "{json}");
        assert!(json.contains("missing: Doc.pdf"), "{json}");
        let _ = std::fs::remove_dir_all(&ws);
    }

    /// One envelope for each case of the PO-ADIT-1 golden, named.
    fn every_verb(ok_ws: &Path, no_corpus_ws: &Path) -> Vec<(&'static str, Envelope)> {
        let ok = ok_ws.display().to_string();
        let none = no_corpus_ws.display().to_string();
        vec![
            (
                "assure public ok",
                envelope_for(&[
                    "assure",
                    "public",
                    "--issuer",
                    "synthetic",
                    "--workspace",
                    &ok,
                ]),
            ),
            (
                "assure public refused",
                envelope_for(&[
                    "assure",
                    "public",
                    "--issuer",
                    "barrick",
                    "--workspace",
                    &none,
                ]),
            ),
            (
                "assure public --synthetic",
                envelope_for(&["assure", "public", "--synthetic"]),
            ),
            ("doctor", envelope_for(&["doctor"])),
            ("robot-docs", envelope_for(&["robot-docs"])),
            ("claim show", envelope_for(&["claim", "show", "clm_0001"])),
            ("claim why", envelope_for(&["claim", "why", "clm_0001"])),
            ("claim trace", envelope_for(&["claim", "trace", "clm_0001"])),
            ("usage error (parse_args)", envelope_for(&["frobnicate"])),
            (
                "usage error (execute_command)",
                execute_command(
                    &CliCommand::AssurePublic {
                        issuer: "unregistered".to_string(),
                        through: None,
                    },
                    &workspace_root(),
                ),
            ),
        ]
    }

    /// `env` as JSON with the values that move with the ledger masked (an ok payload, the anchor id and the
    /// certificate) and the refusal's `what` text, which is refusal content rather than envelope frame (one names
    /// a scratch path; invalid claim IDs are checked in test_cli_claim_show_refuses_invalid_id). The
    /// refusal code, exit code and fix stay, so BD-328's code migration (bd-h0q1.3) shows up here.
    fn frame(env: &Envelope) -> String {
        let mut e = env.clone();
        if e.status == "ok" {
            e.payload_json = "\"<payload>\"".to_string();
        }
        e.anchor_id = e.anchor_id.map(|_| "<anchor>".to_string());
        e.certificate = e.certificate.map(|_| "<certificate>".to_string());
        if let Some(r) = e.refusal.as_mut() {
            r.what = "<what>".to_string();
        }
        e.to_json()
    }

    /// PO-ADIT-1: every verb's envelope, frame by frame. The expected frames are written by hand from the
    /// BD-329.S3 spec, not captured from this code's output.
    #[test]
    fn test_po_adit_1_golden_every_verb() {
        let ok_ws = synthetic_workspace("golden-ok");
        let none_ws = no_corpus_workspace("golden-none");
        let head = |verb: &str, status: &str, exit: u8, anchor: &str| {
            format!(
                "{{\"schema_version\":\"fmine.env.v1\",\"verb\":\"{verb}\",\"status\":\"{status}\",\
                 \"exit_code\":{exit},\"anchor_id\":{anchor},\"flags\":{FLAGS},"
            )
        };
        let action =
            |command: &str, why: &str| format!("{{\"command\":\"{command}\",\"why\":\"{why}\"}}");
        let synthetic_run = action(
            "fmine assure public --synthetic",
            "known-answer run on synthetic workbooks that exercises every ledger state",
        );
        let robot_docs = action("fmine robot-docs", "verbs, envelope fields and exit codes");
        let doctor = action(
            "fmine doctor",
            "which registered files are present, and whether every registry loads",
        );
        let fetch_kit = action(
            "repro/barrick/fetch.sh",
            "from the repository checkout, fetch missing Barrick workbooks and verify the full registered corpus after resolving doctor findings for existing entries. Set FMINE_WORKSPACE if assurance uses another workspace",
        );
        let no_claim = "\"no_claim\":\"Reproduces and checks the issuer's published AISC reconciliation tables \
                        as printed. It makes no reserve, resource, geotechnical, regulatory or investment claim \
                        and implies no issuer affiliation.\",";
        // The issuer name `synthetic` is the synthetic lane, so both ok runs here point to the barrick run;
        // the public-lane actions are checked on the real corpus (test_cli_assure_public_barrick_real_files).
        let barrick_run = action(
            "fmine assure public --issuer barrick",
            "the gate-eligible run over the workbooks in registries/sources/barrick.toml",
        );
        let fix_506 =
            "Put each named file at its registered path, or correct the registry entry named.";
        let fix_201 = "Query a domain that has claims, or produce the claim first (a public figure is emitted \
                       by its report).";
        let expected = [
            format!(
                "{}\"certificate\":\"<certificate>\",\"warnings\":[],\"next_actions\":[{barrick_run},\
                 {robot_docs}],{no_claim}\"payload\":\"<payload>\",\"refusal\":null}}",
                head("assure public", "ok", 0, "\"<anchor>\"")
            ),
            format!(
                "{}\"certificate\":null,\"warnings\":[],\"next_actions\":[{doctor},{fetch_kit}],\"payload\":null,\
                 \"refusal\":{{\"code\":\"FMINE-REF-506\",\"exit_code\":5,\"what\":\"<what>\",\"fix\":\"{fix_506}\"}}}}",
                head("assure public", "refused", 5, "null")
            ),
            format!(
                "{}\"certificate\":\"<certificate>\",\"warnings\":[],\"next_actions\":[{barrick_run},\
                 {robot_docs}],{no_claim}\"payload\":\"<payload>\",\"refusal\":null}}",
                head("assure public", "ok", 0, "\"<anchor>\"")
            ),
            format!(
                "{}\"certificate\":null,\"warnings\":[],\"next_actions\":[{synthetic_run}],\
                 \"payload\":\"<payload>\",\"refusal\":null}}",
                head("doctor", "ok", 0, "null")
            ),
            format!(
                "{}\"certificate\":null,\"warnings\":[],\"next_actions\":[{doctor}],\
                 \"payload\":\"<payload>\",\"refusal\":null}}",
                head("robot-docs", "ok", 0, "null")
            ),
            format!(
                "{}\"certificate\":null,\"warnings\":[],\"next_actions\":[{doctor}],\"payload\":null,\
                 \"refusal\":{{\"code\":\"FMINE-REF-201\",\"exit_code\":3,\"what\":\"<what>\",\
                 \"fix\":\"{fix_201}\"}}}}",
                head("claim show", "refused", 3, "null")
            ),
            format!(
                "{}\"certificate\":null,\"warnings\":[],\"next_actions\":[{doctor}],\"payload\":null,\
                 \"refusal\":{{\"code\":\"FMINE-REF-201\",\"exit_code\":3,\"what\":\"<what>\",\
                 \"fix\":\"{fix_201}\"}}}}",
                head("claim why", "refused", 3, "null")
            ),
            format!(
                "{}\"certificate\":null,\"warnings\":[],\"next_actions\":[{doctor}],\"payload\":null,\
                 \"refusal\":{{\"code\":\"FMINE-REF-201\",\"exit_code\":3,\"what\":\"<what>\",\
                 \"fix\":\"{fix_201}\"}}}}",
                head("claim trace", "refused", 3, "null")
            ),
            format!(
                "{}\"certificate\":null,\"warnings\":[],\"next_actions\":[{robot_docs}],\
                 \"payload\":{{\"error\":\"unknown verb 'frobnicate'\"}},\"refusal\":null}}",
                head("unknown", "usage_error", 2, "null")
            ),
            format!(
                "{}\"certificate\":null,\"warnings\":[],\"next_actions\":[{robot_docs}],\
                 \"payload\":{{\"error\":\"unknown issuer 'unregistered' (registered: anglogold_ashanti, barrick, newmont)\"}},\"refusal\":null}}",
                head("assure public", "usage_error", 2, "null")
            ),
        ];
        let cases = every_verb(&ok_ws, &none_ws);
        assert_eq!(cases.len(), expected.len());
        for ((case, env), want) in cases.iter().zip(&expected) {
            assert_eq!(&frame(env), want, "{case}");
            // The unmasked envelope: the four flags, all false, exactly once, and no flag named anywhere else.
            let json = env.to_json();
            assert_eq!(json.matches(FLAGS).count(), 1, "{case}: {json}");
            for name in FLAG_NAMES {
                assert_eq!(json.matches(name).count(), 1, "{case}: {name}");
            }
        }
        let _ = std::fs::remove_dir_all(&ok_ws);
        let _ = std::fs::remove_dir_all(&none_ws);
    }

    /// Whether `command` parses as an `fmine` invocation, or names a repository path that exists.
    fn resolves(command: &str, root: &Path) -> bool {
        match command.strip_prefix("fmine ") {
            Some(rest) => {
                let argv: Vec<String> = rest.split_whitespace().map(str::to_string).collect();
                parse_args(&argv, root).is_ok()
            }
            None => root.join(command).exists(),
        }
    }

    #[test]
    fn test_next_actions_resolvable() {
        let root = workspace_root();
        assert!(!resolves("fmine frobnicate", &root));
        assert!(!resolves("fmine doctor --deep", &root));
        assert!(!resolves(
            "fmine assure public --issuer unregistered",
            &root
        ));
        assert!(resolves("fmine assure public --issuer newmont", &root));
        assert!(!resolves("repro/no-such-issuer/fetch.sh", &root));
        let ok_ws = synthetic_workspace("actions-ok");
        let none_ws = no_corpus_workspace("actions-none");
        let mut checked = 0;
        for (case, env) in every_verb(&ok_ws, &none_ws) {
            assert!(!env.next_actions.is_empty(), "{case}");
            for a in &env.next_actions {
                assert!(resolves(&a.command, &root), "{case}: {}", a.command);
                checked += 1;
            }
        }
        assert_eq!(checked, 13);
        let _ = std::fs::remove_dir_all(&ok_ws);
        let _ = std::fs::remove_dir_all(&none_ws);
    }

    #[test]
    fn test_refused_506_points_to_doctor() {
        let ws = no_corpus_workspace("refused-506");
        let env = envelope_for(&[
            "assure",
            "public",
            "--issuer",
            "barrick",
            "--workspace",
            &ws.display().to_string(),
        ]);
        assert_eq!(
            env.refusal.as_ref().map(|r| (r.code, r.exit_code)),
            Some(("FMINE-REF-506", 5))
        );
        let commands: Vec<&str> = env
            .next_actions
            .iter()
            .map(|a| a.command.as_str())
            .collect();
        assert_eq!(commands, ["fmine doctor", "repro/barrick/fetch.sh"]);
        assert_eq!((env.certificate.as_deref(), env.no_claim), (None, None));
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn historical_refusal_action_selects_the_requested_workbooks() {
        let ws = no_corpus_workspace("refused-historical-fetch");
        let bound = "2024Q1";
        let (env, _) = invoke(
            &args(&[
                "assure",
                "public",
                "--issuer",
                "barrick",
                "--through",
                bound,
            ]),
            &ws,
        );
        assert_eq!(
            env.refusal.as_ref().map(|r| (r.code, r.exit_code)),
            Some(("FMINE-REF-506", 5)),
            "{}",
            env.to_json()
        );
        let [doctor, fetch] = env.next_actions.as_slice() else {
            panic!(
                "expected doctor and the historical fetch command: {}",
                env.to_json()
            );
        };
        assert_eq!(doctor.command, "fmine doctor");
        assert_eq!(fetch.command, "repro/barrick/fetch.sh --through 2024Q1");
        assert!(fetch.why.contains("through 2024Q1"));

        let mut command = fetch.command.split_ascii_whitespace();
        let script = root().join(command.next().expect("fetch script path"));
        let listing = std::process::Command::new("bash")
            .arg(script)
            .args(command)
            .arg("--list")
            .env("FMINE_WORKSPACE", &ws)
            .output()
            .expect("run the recovery command in list mode");
        assert!(
            listing.status.success(),
            "{}",
            String::from_utf8_lossy(&listing.stderr)
        );
        let profile = load_issuer_profile(&ws, "barrick").expect("Barrick registry");
        let total = profile.sources.len();
        let historical = profile.through(bound).expect("historical profile");
        assert!(!historical.sources.is_empty() && historical.sources.len() < total);
        let expected: String = historical
            .sources
            .iter()
            .map(|row| {
                format!(
                    "{}\t{}\t{}\t{}\n",
                    row.file_name, row.url, row.bytes, row.sha256_hex
                )
            })
            .collect();
        assert_eq!(
            String::from_utf8(listing.stdout).expect("UTF-8 listing"),
            expected
        );

        let (empty, _) = invoke(
            &args(&[
                "assure",
                "public",
                "--issuer",
                "barrick",
                "--through",
                "2023Q4",
            ]),
            &ws,
        );
        assert_eq!(
            empty.refusal.as_ref().map(|r| r.code),
            Some("FMINE-REF-201")
        );
        assert_eq!(empty.next_actions.len(), 1);
        assert_eq!(empty.next_actions[0].command, "fmine doctor");

        let invalid = execute_command(
            &CliCommand::AssurePublic {
                issuer: "barrick".into(),
                through: Some("2024Q5".into()),
            },
            &ws,
        );
        assert_eq!((invalid.status, invalid.exit_code), ("usage_error", 2));
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn fetch_hint_requires_an_absent_workbook_in_the_selected_vintage() {
        let ws = no_corpus_workspace("refused-kit-scope");
        let profile = load_issuer_profile(&ws, "barrick").expect("Barrick registry");
        let historical = profile
            .clone()
            .through("2024Q1")
            .expect("historical profile");
        assert!(!historical.sources.is_empty());
        assert!(historical.sources.len() < profile.sources.len());
        for source in &historical.sources {
            std::fs::create_dir_all(ws.join(&profile.corpus_dir).join(&source.file_name))
                .expect("block the registered path with a directory");
        }
        let env = execute_command(
            &CliCommand::AssurePublic {
                issuer: "barrick".into(),
                through: Some("2024Q1".into()),
            },
            &ws,
        );
        let refusal = env.refusal.expect("a directory is not a workbook");
        assert_eq!(
            refusal.code,
            RefusalCode::InputMissingOrUnreadable506.as_str()
        );
        assert!(refusal.what.contains("unreadable:"));
        let commands: Vec<_> = env
            .next_actions
            .iter()
            .map(|a| a.command.as_str())
            .collect();
        assert_eq!(commands, ["fmine doctor"]);

        let current = execute_command(
            &CliCommand::AssurePublic {
                issuer: "barrick".into(),
                through: None,
            },
            &ws,
        );
        assert!(
            current
                .next_actions
                .iter()
                .any(|action| action.command == "repro/barrick/fetch.sh"),
            "the full scope includes workbooks absent from the cache"
        );
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn test_certificate_is_state_root_for_reports() {
        let report = fmine_public::run_synthetic_assurance(&[]).expect("synthetic run");
        let env = envelope_for(&["assure", "public", "--synthetic"]);
        assert_eq!(
            env.certificate,
            Some(report.ledger_anchor.state_root.to_hex())
        );
        assert_eq!(
            env.anchor_id,
            Some(report.ledger_anchor.anchor_id().to_string())
        );
        assert_eq!(env.no_claim, Some(fmine_public::NO_CLAIM));

        let ws = synthetic_workspace("certificate");
        let profile = load_issuer_profile(&ws, "synthetic").expect("generated registry");
        let report = run_public_assurance(&profile, &ws).expect("public-lane run");
        let env = envelope_for(&[
            "assure",
            "public",
            "--issuer",
            "synthetic",
            "--workspace",
            &ws.display().to_string(),
        ]);
        assert_eq!(
            env.certificate,
            Some(report.ledger_anchor.state_root.to_hex())
        );
        assert_ne!(
            env.certificate, env.anchor_id,
            "the certificate is the root, not the anchor id"
        );

        for env in [
            envelope_for(&["doctor"]),
            envelope_for(&["robot-docs"]),
            envelope_for(&["claim", "show", "clm_0001"]),
            envelope_for(&["frobnicate"]),
        ] {
            assert_eq!(
                (env.certificate.as_deref(), env.no_claim),
                (None, None),
                "{}",
                env.verb
            );
            assert!(
                env.to_json().contains(",\"certificate\":null,"),
                "{}",
                env.verb
            );
        }
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn test_assure_payload_has_no_envelope_fields() {
        let ws = synthetic_workspace("payload");
        for env in [
            envelope_for(&["assure", "public", "--synthetic"]),
            envelope_for(&[
                "assure",
                "public",
                "--issuer",
                "synthetic",
                "--workspace",
                &ws.display().to_string(),
            ]),
        ] {
            assert_eq!(env.status, "ok", "{}", env.to_json());
            for field in ["\"flags\"", "\"no_claim\"", "\"next_actions\""] {
                assert!(!env.payload_json.contains(field), "{field} in the payload");
                assert_eq!(
                    env.to_json().matches(field).count(),
                    1,
                    "{field} once in the envelope"
                );
            }
        }
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn selections_are_explicit_and_invalid_combinations_are_usage_errors() {
        let query = args(&[
            "track-record",
            "--issuer",
            "barrick",
            "--site",
            "north-mara",
            "--through",
            "2026Q2",
            "--price-subject",
            "barrick",
        ]);
        let (command, _, _) = parse_args(&query, &root()).expect("public selectors");
        assert_eq!(
            command,
            CliCommand::TrackRecord {
                issuer: Some("barrick".into()),
                site: Some("north-mara".into()),
                through: Some("2026Q2".into()),
                price_subject: Some("barrick".into()),
            }
        );
        for query in [
            vec!["track-record"],
            vec!["track-record", "extra", "--synthetic"],
            vec!["track-record", "--issuer", "unknown-issuer"],
            vec!["track-record", "--issuer", "../barrick"],
            vec!["track-record", "--issuer", "barrick", "--synthetic"],
            vec!["track-record", "--synthetic", "--site", "north-mara"],
            vec!["track-record", "--synthetic", "--through", "2026Q2"],
            vec!["track-record", "--synthetic", "--price-subject", "barrick"],
            vec!["track-record", "--issuer", "barrick", "--price-subject"],
            vec![
                "track-record",
                "--issuer",
                "barrick",
                "--price-subject",
                " ",
            ],
            vec!["track-record", "--issuer", "barrick", "--site", " "],
            vec!["track-record", "--issuer", "barrick", "--through", "2026Q5"],
            vec!["track-record", "--synthetic", "--as-of", "2026-02-30"],
            vec!["track-record", "--synthetic", "--selector", "latest-as-of"],
            vec!["track-record", "--synthetic", "--rank"],
        ] {
            let (envelope, _) = invoke(&args(&query), &root());
            assert_eq!(
                (envelope.verb.as_str(), envelope.status, envelope.exit_code),
                ("track-record", "usage_error", 2),
                "{query:?}"
            );
        }
    }

    #[test]
    fn command_is_registered_and_documented() {
        let registry =
            std::fs::read_to_string(root().join("registries/verbs.toml")).expect("verb registry");
        assert!(registry.contains("path = \"track-record\""));
        let docs = execute_command(&CliCommand::RobotDocs, &root());
        assert!(
            docs.payload_json
                .contains("track-record --issuer <issuer> [--site <subject>] [--through YYYYQn]")
        );
        assert!(docs.payload_json.contains("track-record --synthetic"));
        assert!(docs.payload_json.contains("retrospective_descriptive"));
        assert!(docs.payload_json.contains("[--price-subject <subject>]"));
        assert!(docs.payload_json.contains("current-period compatibility"));
        assert_eq!(
            invoke(&args(&["doctor", "--price-subject", "barrick"]), &root())
                .0
                .exit_code,
            2
        );
    }

    #[test]
    fn explicit_capacity_selection_is_scoped_and_documented() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .expect("workspace");
        let args = |words: &[&str]| {
            words
                .iter()
                .map(|word| (*word).to_string())
                .collect::<Vec<_>>()
        };
        let base = [
            "guidance",
            "completion",
            "--issuer",
            "barrick",
            "--site",
            "north-mara",
            "--through",
            "2026Q2",
            "--as-of",
            "2026-10-31",
        ];
        let mut selected = args(&base);
        selected.extend(args(&["--capacity-document", "Mine-technical-report.pdf"]));
        let (command, _, _) = fmine_cli::parse_args(&selected, root).expect("capacity selection");
        assert!(
            matches!(command, fmine_cli::CliCommand::GuidanceCompletion {
            capacity_document: Some(ref document), ..
        } if document == "Mine-technical-report.pdf")
        );
        let (command, _, _) = fmine_cli::parse_args(&args(&base), root).expect("ordinary guidance");
        assert!(matches!(
            command,
            fmine_cli::CliCommand::GuidanceCompletion {
                capacity_document: None,
                ..
            }
        ));
        for invalid in [
            args(&["doctor", "--capacity-document", "Report.pdf"]),
            args(&[
                "track-record",
                "--synthetic",
                "--capacity-document",
                "Report.pdf",
            ]),
            args(&[
                "guidance",
                "completion",
                "--synthetic",
                "--capacity-document",
                "Report.pdf",
            ]),
            {
                let mut invalid = args(&base);
                invalid.push("--capacity-document".into());
                invalid
            },
            {
                let mut invalid = args(&base);
                invalid.extend(args(&["--capacity-document", " "]));
                invalid
            },
        ] {
            let (envelope, _) = fmine_cli::invoke(&invalid, root);
            assert_eq!(envelope.exit_code, 2, "{invalid:?}");
            assert_eq!(envelope.status, "usage_error");
        }
        let docs = fmine_cli::execute_command(&fmine_cli::CliCommand::RobotDocs, root);
        assert!(
            docs.payload_json
                .contains("--capacity-document <registered file>")
        );
    }

    #[test]
    fn lint_requires_an_explicit_snapshot_and_rejects_unimplemented_options() {
        for words in [
            vec!["lint"],
            vec!["lint", "draft.md"],
            vec!["lint", "draft.md", "--issuer", "barrick", "--synthetic"],
            vec!["lint", "draft.md", "--synthetic", "--through", "2026Q2"],
            vec!["lint", "draft.md", "--synthetic", "--as-of", "2026-10-31"],
            vec!["lint", "draft.md", "--synthetic", "--site", "north-mara"],
            vec!["lint", "draft.md", "--synthetic", "extra"],
        ] {
            let (env, _) = fmine_cli::invoke(&args(&words), &root());
            assert_eq!((env.verb.as_str(), env.exit_code), ("lint", 2), "{words:?}");
        }
        let (cmd, _, _) = fmine_cli::parse_args(
            &args(&[
                "lint",
                "draft.md",
                "--issuer",
                "barrick",
                "--through",
                "2026Q2",
            ]),
            &root(),
        )
        .expect("explicit snapshot");
        assert!(matches!(
            cmd,
            fmine_cli::CliCommand::Lint {
                issuer: Some(_),
                through: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn test_flags_constant_in_every_constructor() {
        for env in [
            Envelope::ok("doctor", "{}".to_string(), Vec::new()),
            Envelope::report(
                "assure public",
                "anc_0".to_string(),
                "00".to_string(),
                "{}".to_string(),
                Vec::new(),
            ),
            Envelope::usage_error("unknown", "bad"),
            Envelope::refused(
                "claim show",
                Refusal::new(RefusalCode::NoClaimInDomain201, "absent"),
                Vec::new(),
            ),
        ] {
            let json = env.to_json();
            assert_eq!(json.matches(FLAGS).count(), 1, "{json}");
            assert_eq!(json.matches("\"flags\":").count(), 1, "{json}");
        }
    }

    /// Lines of `text` that write one of the four flags true, or name a setter for one.
    fn true_flag_writes(text: &str) -> Vec<String> {
        text.lines()
            .filter(|line| {
                FLAG_NAMES.iter().any(|f| {
                    [
                        format!("{f}\\\":true"),
                        format!("{f}\":true"),
                        format!("{f}\": true"),
                        format!("{f}: true"),
                        format!("{f} = true"),
                        format!("set_{f}"),
                    ]
                    .iter()
                    .any(|p| line.contains(p.as_str()))
                })
            })
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn test_no_source_writes_a_true_flag() {
        // The scan finds planted writes (built at run time, so this file never holds one) before it is
        // trusted with the tree.
        for f in FLAG_NAMES {
            for planted in [
                format!("let s = \"{{\\\"{f}\\\":true}}\";"),
                format!("let j = r#\"{{\"{f}\": true}}\"#;"),
                format!("report.set_{f}(true);"),
                format!("Flags {{ {f}: true }}"),
                format!("self.{f} = true;"),
            ] {
                assert_eq!(true_flag_writes(&planted).len(), 1, "{planted}");
            }
        }
        let mut files = Vec::new();
        let mut dirs = vec![workspace_root().join("crates")];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).expect("read dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs")
                    && path.components().any(|c| c.as_os_str() == "src")
                {
                    files.push(path);
                }
            }
        }
        assert!(files.len() > 16, "scanned only {} files", files.len());
        let hits: Vec<String> = files
            .iter()
            .flat_map(|p| {
                let text = std::fs::read_to_string(p).expect("read source");
                true_flag_writes(&text)
                    .into_iter()
                    .map(move |line| format!("{}: {line}", p.display()))
            })
            .collect();
        assert!(hits.is_empty(), "{hits:#?}");
    }

    mod issued_parser_contracts {
        use fmine_cli::issued::parse;
        use std::path::Path;

        fn args(text: &str) -> Vec<String> {
            text.split_whitespace().map(str::to_string).collect()
        }

        #[test]
        fn issuance_parser_requires_one_lane_authority_and_explicit_bounded_time() {
            let good = format!(
                "assure issue --synthetic --output report --journal journal --key key --expected-head {} --role sponsor --purpose review --now 2026-11-01T00:00:00Z --uncertainty-ns 0",
                "1".repeat(64)
            );
            assert!(parse(&args(&good), Path::new(".")).is_ok());
            for bad in [
                good.replace("--synthetic", "--synthetic --issuer barrick"),
                good.replace("--synthetic", "--synthetic --through 2026Q2"),
                good.replace("--role sponsor", "--role recipient@example.invalid"),
                good.replace("--uncertainty-ns 0", "--uncertainty-ns +1"),
                good.replace("--now 2026-11-01T00:00:00Z", ""),
                format!("{good} --output again"),
                format!("{good} extra"),
            ] {
                assert!(parse(&args(&bad), Path::new(".")).is_err(), "{bad}");
            }
        }

        #[test]
        fn export_has_no_historical_or_untrusted_reuse_mode() {
            let good = format!(
                "reliance export report --output copy --journal journal --head {} --now 2026-11-01T00:00:00Z --uncertainty-ns 0",
                "1".repeat(64)
            );
            assert!(parse(&args(&good), Path::new(".")).is_ok());
            for bad in [
                format!("{good} --as-of 2026-10-31T00:00:00Z"),
                format!("{good} --synthetic"),
                good.replace("--head", "--expected-head"),
            ] {
                assert!(parse(&args(&bad), Path::new(".")).is_err());
            }
        }
    }

    /// BD-071 (`fmine assure public --issuer` end to end): validates live CLI JSON envelopes from
    /// both the `ok` issuer path (`--issuer synthetic`) and `refused` issuer paths (tampered length
    /// + missing registered Barrick files) against the live `fmine robot schema all` JSON Schemas.
    #[test]
    fn test_assure_public_issuer_output_validates_against_robot_schema() {
        use fmine_io::omf::json::{Json, parse as parse_json};

        fn json_i64(val: &Json) -> Option<i64> {
            match val {
                Json::Number(s) => s.parse::<i64>().ok(),
                _ => None,
            }
        }

        fn matches_type(val: &Json, ty: &str) -> bool {
            match ty {
                "null" => matches!(val, Json::Null),
                "boolean" => matches!(val, Json::Bool(_)),
                "integer" => json_i64(val).is_some(),
                "number" => matches!(val, Json::Number(_)),
                "string" => matches!(val, Json::String(_)),
                "array" => matches!(val, Json::Array(_)),
                "object" => matches!(val, Json::Object(_)),
                _ => false,
            }
        }

        fn validate_schema(schema: &Json, instance: &Json, path: &str) -> Result<(), String> {
            let Json::Object(_) = schema else {
                return Err(format!("{path}: schema is not an object"));
            };
            if let Some(c) = schema.get("const")
                && instance != c
            {
                return Err(format!("{path}: expected const {c:?}, got {instance:?}"));
            }
            if let Some(Json::Array(en)) = schema.get("enum")
                && !en.iter().any(|v| v == instance)
            {
                return Err(format!("{path}: value {instance:?} not in enum"));
            }
            if let Some(ty) = schema.get("type") {
                let ok = match ty {
                    Json::String(t) => matches_type(instance, t),
                    Json::Array(ts) => ts
                        .iter()
                        .filter_map(Json::as_str)
                        .any(|t| matches_type(instance, t)),
                    _ => false,
                };
                if !ok {
                    return Err(format!(
                        "{path}: type mismatch for {ty:?}, got {instance:?}"
                    ));
                }
            }
            if let Some(min) = schema.get("minimum").and_then(json_i64)
                && let Some(n) = json_i64(instance)
                && n < min
            {
                return Err(format!("{path}: {n} < minimum {min}"));
            }
            if let Some(max) = schema.get("maximum").and_then(json_i64)
                && let Some(n) = json_i64(instance)
                && n > max
            {
                return Err(format!("{path}: {n} > maximum {max}"));
            }
            if let Some(min_len) = schema.get("minLength").and_then(json_i64)
                && let Some(st) = instance.as_str()
                && (st.len() as i64) < min_len
            {
                return Err(format!("{path}: string shorter than minLength {min_len}"));
            }
            if let Some(pattern) = schema.get("pattern").and_then(Json::as_str)
                && let Some(st) = instance.as_str()
            {
                let ok = match pattern {
                    "^clm_[0-9a-f]{16,}$" => st.strip_prefix("clm_").is_some_and(|hex| {
                        hex.len() >= 16
                            && hex
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    }),
                    "^[0-9a-f]{64}$" => {
                        st.len() == 64
                            && st
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    }
                    _ => true,
                };
                if !ok {
                    return Err(format!("{path}: string {st:?} failed pattern {pattern:?}"));
                }
            }
            if let Some(Json::Array(one_of)) = schema.get("oneOf") {
                let matches = one_of
                    .iter()
                    .filter(|sub| validate_schema(sub, instance, path).is_ok())
                    .count();
                if matches != 1 {
                    return Err(format!(
                        "{path}: expected exactly 1 oneOf match, got {matches}"
                    ));
                }
            }
            if let Json::Array(arr) = instance {
                if let Some(min_items) = schema.get("minItems").and_then(json_i64)
                    && (arr.len() as i64) < min_items
                {
                    return Err(format!(
                        "{path}: array length {} < minItems {min_items}",
                        arr.len()
                    ));
                }
                if let Some(item_schema) = schema.get("items") {
                    for (idx, item) in arr.iter().enumerate() {
                        validate_schema(item_schema, item, &format!("{path}[{idx}]"))?;
                    }
                }
            }
            if let Json::Object(members) = instance {
                if let Some(Json::Array(req)) = schema.get("required") {
                    for key in req.iter().filter_map(Json::as_str) {
                        if !members.iter().any(|(k, _)| k == key) {
                            return Err(format!("{path}: missing required key {key:?}"));
                        }
                    }
                }
                let props = schema.get("properties");
                let disallow_extra =
                    matches!(schema.get("additionalProperties"), Some(Json::Bool(false)));
                for (k, v) in members {
                    if let Some(prop_schema) = props.and_then(|p| p.get(k)) {
                        validate_schema(prop_schema, v, &format!("{path}.{k}"))?;
                    } else if disallow_extra {
                        return Err(format!("{path}: unexpected additional property {k:?}"));
                    }
                }
            }
            Ok(())
        }

        let root = workspace_root();
        let (schema_env, _) = invoke(&args(&["robot", "schema", "all"]), &root);
        assert_eq!(schema_env.exit_code, 0);
        let schema_doc = parse_json(schema_env.to_json().as_bytes()).expect("parse robot schema");
        let docs = schema_doc
            .get("payload")
            .and_then(|p| p.get("documents"))
            .expect("schema documents");
        let envelope_schema = docs.get("envelope").expect("envelope schema");
        let refusal_schema = docs.get("refusal").expect("refusal schema");

        // 1. Positive `assure public --issuer synthetic` run validates against live envelope schema
        //    and replays byte-identically.
        let ws = synthetic_workspace("bd071-schema-ok");
        let issuer_args = args(&["assure", "public", "--issuer", "synthetic"]);
        let (ok1, _) = invoke(&issuer_args, &ws);
        let (ok2, _) = invoke(&issuer_args, &ws);
        assert_eq!((ok1.exit_code, ok1.status), (0, "ok"), "{}", ok1.to_json());
        assert_eq!(ok1.to_json(), ok2.to_json(), "byte-identical issuer rerun");
        let ok_json = parse_json(ok1.to_json().as_bytes()).expect("parse ok envelope");
        validate_schema(envelope_schema, &ok_json, "assure_public_issuer_ok")
            .expect("ok issuer output validates against robot envelope schema");

        // Negative control: flipping any INV-002 flag to true must fail schema validation.
        let mut tampered_text = ok1.to_json();
        assert!(tampered_text.contains("\"reserve_disclosure_claim\":false"));
        tampered_text = tampered_text.replacen(
            "\"reserve_disclosure_claim\":false",
            "\"reserve_disclosure_claim\":true",
            1,
        );
        let tampered_json = parse_json(tampered_text.as_bytes()).expect("parse tampered envelope");
        assert!(
            validate_schema(envelope_schema, &tampered_json, "inv002_tampered").is_err(),
            "schema validator must reject INV-002 violation"
        );

        // 2. Refused `assure public --issuer synthetic` (tampered workbook bytes) validates against
        //    both live envelope and refusal schemas.
        let profile = load_issuer_profile(&ws, "synthetic").expect("synthetic registry");
        let first = &profile.sources[0];
        let reg_path = registry_path(&ws, "synthetic");
        let reg_text = std::fs::read_to_string(&reg_path).expect("read synthetic registry");
        let old_pin = format!("bytes = {}", first.bytes);
        let new_pin = format!("bytes = {}", first.bytes + 1);
        std::fs::write(&reg_path, reg_text.replacen(&old_pin, &new_pin, 1))
            .expect("tamper byte pin");
        let (refused_tamper, _) = invoke(&issuer_args, &ws);
        assert_eq!(refused_tamper.status, "refused");
        let tamper_json =
            parse_json(refused_tamper.to_json().as_bytes()).expect("parse tampered refusal");
        validate_schema(envelope_schema, &tamper_json, "assure_public_issuer_tamper")
            .expect("refused issuer envelope validates");
        validate_schema(
            refusal_schema,
            tamper_json.get("refusal").expect("refusal object"),
            "assure_public_issuer_tamper.refusal",
        )
        .expect("refusal object validates");

        // 3. Refused `assure public --issuer barrick` (missing registered files) validates against
        //    both live envelope and refusal schemas.
        let missing_ws = no_corpus_workspace("bd071-schema-barrick-missing");
        let (refused_barrick, _) = invoke(
            &args(&["assure", "public", "--issuer", "barrick"]),
            &missing_ws,
        );
        assert_eq!(refused_barrick.status, "refused");
        let barrick_json =
            parse_json(refused_barrick.to_json().as_bytes()).expect("parse barrick refusal");
        validate_schema(
            envelope_schema,
            &barrick_json,
            "assure_public_barrick_missing",
        )
        .expect("missing-file barrick envelope validates");
        validate_schema(
            refusal_schema,
            barrick_json.get("refusal").expect("refusal object"),
            "assure_public_barrick_missing.refusal",
        )
        .expect("missing-file barrick refusal validates");
    }
}
