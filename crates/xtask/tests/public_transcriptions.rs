//! Cross-crate document verification, two-reader transcription and convention-discovery checks.

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::path::Path;

    use fmine_core::hash::sha256;
    use fmine_evidence::Refusal;
    use fmine_numerics::exact_feas::Convention;
    use fmine_numerics::exact_feas::discover::TieFinding;
    use fmine_public::sources::{load_issuer_profile, registry_path, transcriptions_path};
    use fmine_public::transcribe::{
        load_transcription_report, load_transcription_report_all_periods,
        load_transcription_report_as_of, transcription_json,
    };
    use fmine_public::{PublicAssuranceReport, run_public_assurance, synthetic};

    const DECK: &[u8] = b"%PDF-1.7 synthetic deck, never parsed";
    const MDA: &[u8] = b"%PDF-1.7 synthetic MD&A, never parsed";
    const FUTURE: &[u8] = b"%PDF-1.7 synthetic future publication, never parsed";

    /// A synthetic workspace: the synthetic sources registry with two registered documents, their bytes, and a
    /// transcription registry of `rows`.
    fn workspace(tag: &str, rows: &[String]) -> std::path::PathBuf {
        let ws =
            std::env::temp_dir().join(format!("fmine-transcribe-{tag}-{}", std::process::id()));
        let reg = synthetic::write_issuer_workspace(&ws).expect("write workspace");
        let mut toml = std::fs::read_to_string(&reg).expect("registry");
        std::fs::create_dir_all(ws.join("docs")).expect("docs dir");
        for (file, bytes, pages) in [("Deck.pdf", DECK, 15), ("Mda.pdf", MDA, 80)] {
            std::fs::write(ws.join("docs").join(file), bytes).expect("doc bytes");
            let _ = write!(
                toml,
                "\n[[document]]\nfile = \"{file}\"\ndir = \"docs\"\nkind = \"mda\"\n\
             url = \"https://example.invalid/{file}\"\nurl_basis = \"W1 table\"\npublished_at = \"2030-02-01\"\n\
             published_at_basis = \"FACT: synthetic\"\npages = {pages}\nbytes = {}\nsha256 = \"{}\"\n",
                bytes.len(),
                sha256(bytes).to_hex()
            );
        }
        std::fs::write(&reg, toml).expect("registry");
        let path = transcriptions_path(&ws, "synthetic");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(
            &path,
            format!(
                "schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n{}",
                rows.concat()
            ),
        )
        .expect("transcriptions");
        ws
    }

    fn entry(reader: &str, doc: &str, page: u64, row: &str, token: &str, quantity: &str) -> String {
        let bytes = match doc {
            "Deck.pdf" => DECK,
            "Future.pdf" => FUTURE,
            _ => MDA,
        };
        let sha = sha256(bytes).to_hex();
        format!(
            "\n[[entry]]\ndoc = \"{doc}\"\ndoc_sha256 = \"{sha}\"\npage = {page}\ntable = \"Reserves roll-forward\"\n\
         row = \"{row}\"\ncol = \"2030\"\ntoken = \"{token}\"\nquantity = \"{quantity}\"\nunit = \"Moz\"\n\
         basis = \"attributable\"\nperiod = \"2030\"\nreader = \"{reader}\"\n"
        )
    }

    /// E698's shape, signed as a roll-forward prints it: the deck and the MD&A print depletion and net change.
    fn rows() -> Vec<String> {
        let mut rows = Vec::new();
        for reader in ["reader_a", "reader_b"] {
            rows.push(entry(
                reader,
                "Deck.pdf",
                14,
                "Depletion",
                "(3.6)",
                "depletion",
            ));
            rows.push(entry(
                reader,
                "Deck.pdf",
                14,
                "Net change",
                "1.7",
                "net_change",
            ));
            rows.push(entry(
                reader,
                "Mda.pdf",
                71,
                "Depletion",
                "(3.7)",
                "depletion",
            ));
            rows.push(entry(
                reader,
                "Mda.pdf",
                71,
                "Net change",
                "1.8",
                "net_change",
            ));
        }
        rows
    }

    fn run(ws: &Path) -> Result<PublicAssuranceReport, Refusal> {
        run_public_assurance(&load_issuer_profile(ws, "synthetic").expect("registry"), ws)
    }

    // DESIGN: invented amounts and a synthetic filing body exercise the same byte, reader and
    // FY-label checks as the registered Barrick pair.
    const QUOTE_WORKBOOK: &str = "Barrick_Q4_2025_Mine_Stats.xlsx";
    const QUOTE_PDF: &str = "Barrick_Q4_2025_MD-A.pdf";
    const QUOTE_TABLE: &str = "Reconciliation of Gold Cost of Sales to Total cash costs and All-in sustaining costs, including on a per ounce basis";

    fn quotation_workspace(
        tag: &str,
        sold_header: &str,
        filed_aisc: &str,
        filed_sold_label: &str,
        sold_readers: &[&str],
    ) -> std::path::PathBuf {
        use fmine_io::xlsx::{MinimalCell, MinimalSheet, build_minimal_xlsx};

        let ws = std::env::temp_dir().join(format!(
            "fmine-company-figures-{tag}-{}",
            std::process::id()
        ));
        let source = registry_path(&ws, "barrick");
        let transcriptions = transcriptions_path(&ws, "barrick");
        for dir in [
            source.parent().unwrap(),
            transcriptions.parent().unwrap(),
            &ws.join("docs"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let text = |at: &str, value: &str| (at.into(), MinimalCell::Text(value.into()));
        let number = |at: &str, value| (at.into(), MinimalCell::Number(value));
        let workbook = build_minimal_xlsx(&[MinimalSheet {
            name: "YTD".into(),
            hidden: false,
            cells: vec![
                text("A20", "For the twelve months ended December 31,"),
                number("B20", 2025.0),
                text("B21", "Gold produced (000s ozs 100% basis)"),
                text("C21", "Gold produced (000s ozs attributable share)"),
                text("D21", sold_header),
                text("E21", "Cost of sales ($/oz)"),
                text("F21", "Total cash costs ($/oz)1"),
                text("G21", "All-In sustaining costs ($/oz)1"),
                text("A22", "Total Gold7"),
                number("B22", 800.0),
                number("C22", 400.0),
                number("D22", 410.0),
                number("E22", 920.0),
                number("F22", 960.0),
                number("G22", 1234.0),
            ],
        }]);
        let filing_sha = sha256(MDA).to_hex();
        std::fs::write(ws.join("docs").join(QUOTE_WORKBOOK), &workbook).unwrap();
        std::fs::write(ws.join("docs").join(QUOTE_PDF), MDA).unwrap();
        std::fs::write(
            source,
            format!(
                "schema = \"fmine.sources.v1\"\nissuer = \"barrick\"\ncorpus_dir = \"docs\"\n\
                 retrieved_utc = \"2026-02-06T00:00:00Z\"\nurl_prefix = \"https://example.invalid/\"\n\
                 [[subject]]\nname = \"Example mine\"\n\
                 [[source]]\nfile = \"{QUOTE_WORKBOOK}\"\nkind = \"mine_stats\"\nquarter = \"2025Q4\"\n\
                 path = \"{QUOTE_WORKBOOK}\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\n\
                 filing_pdf_url = \"https://example.invalid/{QUOTE_PDF}\"\n\
                 filing_pdf_sha256 = \"{filing_sha}\"\nfiling_page = 60\n\
                 [[document]]\nfile = \"{QUOTE_PDF}\"\ndir = \"docs\"\nkind = \"mda\"\n\
                 url = \"https://example.invalid/{QUOTE_PDF}\"\nurl_basis = \"W1 table\"\n\
                 published_at = \"2026-02-05\"\npublished_at_basis = \"FACT: invented fixture\"\n\
                 pages = 80\nbytes = {}\nsha256 = \"{filing_sha}\"\n",
                workbook.len(), sha256(&workbook).to_hex(), MDA.len()
            ),
        ).unwrap();
        let mut entries =
            String::from("schema = \"fmine.transcriptions.v1\"\nissuer = \"barrick\"\n");
        for (metric, unit, row, token, readers) in [
            (
                "aisc",
                "usd_per_oz",
                "AISC/oz",
                filed_aisc,
                &["reader_a", "reader_b"][..],
            ),
            ("sold", "koz", filed_sold_label, "410", sold_readers),
        ] {
            for reader in readers {
                writeln!(
                    entries,
                    "[[entry]]\ndoc = \"{QUOTE_PDF}\"\ndoc_sha256 = \"{filing_sha}\"\npage = 60\n\
                     table = \"{QUOTE_TABLE}\"\nrow = \"{row}\"\ncol = \"For the years ended 12/31/25\"\n\
                     quantity = \"fy2025_company_gold_{metric}\"\ntoken = \"{token}\"\nunit = \"{unit}\"\n\
                     basis = \"attributable\"\nperiod = \"2025FY\"\nreader = \"{reader}\""
                ).unwrap();
            }
        }
        std::fs::write(transcriptions, entries).unwrap();
        ws
    }

    const SOLD_HEADER: &str = "Gold sold (000s ozs attributable share)";
    const SOLD_LABEL: &str = "Ounces sold - attributable basis (koz)";
    const READERS: &[&str] = &["reader_a", "reader_b"];

    #[test]
    fn circular_quotes_recheck_the_registered_reading_in_each_saved_record() {
        use fmine_public::citation::{audit_citations_ndjson_reader, audit_workbook_citations};
        use std::io::Write;
        let ws = quotation_workspace("circular", SOLD_HEADER, "1,234", SOLD_LABEL, READERS);
        let doc = "Barrick_InformationCircular_2026.pdf";
        let sha = sha256(DECK).to_hex();
        let url = format!("https://example.invalid/{doc}");
        std::fs::write(ws.join("docs").join(doc), DECK).unwrap();
        let append = |path| std::fs::OpenOptions::new().append(true).open(path).unwrap();
        writeln!(
            append(registry_path(&ws, "barrick")),
            r#"
[[document]]
file = "{doc}"
dir = "docs"
kind = "information_circular"
url = "{url}"
url_basis = "W1 table"
published_at = "2026-04-09"
published_at_basis = "FACT: invented fixture"
pages = 50
bytes = {}
sha256 = "{sha}""#,
            DECK.len()
        )
        .unwrap();
        let registry = transcriptions_path(&ws, "barrick");
        let read = |reader: &str| {
            writeln!(
                append(registry.clone()),
                r#"
[[entry]]
doc = "{doc}"
doc_sha256 = "{sha}"
page = 47
table = "Non-Financial Performance Measures"
row = "Reserve Replacement (net of depletion)"
col = "three-year rolling average, close to (%)"
quantity = "rr_gold_headline"
token = "123"
unit = "percent"
basis = "attributable_gold_ex_ad"
period = "2023-2025"
reader = "{reader}""#
            )
            .unwrap()
        };
        read("reader_a");
        let profile = load_issuer_profile(&ws, "barrick").unwrap();
        let at = format!(
            "{doc}:p47:Non-Financial Performance Measures:Reserve Replacement (net of depletion)/three-year rolling average, close to (%25)"
        );
        let saved = format!(r#"{{"sources":[],"reserve_replacement":{{"schema":"fmine.reserve-replacement.report.v1","checks":{{"series":[{{"documents":[{{"file":"{doc}","pages":50,"bytes":{},"sha256":"{sha}"}}]}}]}}}},"company_figures":[{{
            "id":"rr_gold_headline","qualification":"approximate","as_printed":"close to 123%","evidence":"quoted",
            "value":{{"v":123,"sha256":"{sha}","at":"{at}"}},
            "label":{{"period":"2023-2025","window":"three years ended December 31, 2025","basis":"reserve replacement excluding acquisitions and divestments","metal_coverage":"gold","denominator":"depletion","ownership_basis":"attributable","currency":null,"unit":"percent"}},
            "filed_page":{{"at":"{at}","doc_id":"{doc}","sha256":"{sha}","url":"{url}","published_at":"2026-04-09","page_or_section":"p. 41 (PDF p. 47)"}}}}]}}"#, DECK.len()).replace('\n', "");
        let audit = |s: &str| audit_workbook_citations(s, profile.clone(), &ws).unwrap();
        assert!(!audit(&saved).findings.is_empty());
        read("reader_b");
        let valid = audit(&saved);
        assert!(valid.findings.is_empty(), "{:?}", valid.findings);
        assert_eq!(valid.matching_cell_values, 0);
        let other = saved.replace("company_figures", "filed_company_figures");
        assert!(audit(&other).findings.is_empty());
        // DESIGN (bd-7pjq). The catalog alone needs no reserve formula. Any extra
        // calculation requires the bindings deliberately absent from this workspace.
        for key in ["schema", "series", "documents", "pages"] {
            let altered = saved.replacen(
                &format!("\"{key}\":"),
                &format!("\"total\":123,\"{key}\":"),
                1,
            );
            assert_ne!(altered, saved);
            let err = audit_workbook_citations(&altered, profile.clone(), &ws).unwrap_err();
            assert_eq!(err.code, "FMINE-REF-506");
            assert!(err.what.contains("reserve bindings"));
        }
        for (from, to) in [
            ("123", "126"),
            ("p47:", "p48:"),
            ("approximate", "rounded"),
            ("close to ", ""),
            ("attributable", "project"),
            ("p. 41", "p. 42"),
            ("company_figures", "unrelated"),
            ("2023-2025", "2022-2024"),
        ] {
            let bad = saved.replace(from, to);
            assert!(!audit(&bad).findings.is_empty(), "{from}");
            let stream = format!("{saved}\n{bad}\n{other}\n");
            let result =
                audit_citations_ndjson_reader(stream.as_bytes(), Some((&profile, &ws))).unwrap();
            assert_eq!(result.records, 3);
            assert!(!result.findings.is_empty(), "{from}");
            assert!(
                result
                    .findings
                    .iter()
                    .all(|f| f.path.starts_with("line[2]:")),
                "{:?}",
                result.findings
            );
        }
        std::fs::write(ws.join("docs").join(doc), FUTURE).unwrap();
        assert!(audit_workbook_citations(&saved, profile, &ws).is_err());
    }

    fn quote_assurance(ws: &Path, bounded: bool) -> (String, u8) {
        let mut args = vec!["assure", "public", "--issuer", "barrick", "--json"];
        if bounded {
            args.extend(["--through", "2025Q4"]);
        }
        fmine_cli::run(&args.into_iter().map(str::to_owned).collect::<Vec<_>>(), ws)
    }

    #[test]
    fn fy2025_company_figures_require_both_sources_and_bind_the_assurance_anchor() {
        use fmine_io::omf::json::{self, Json};

        let ws = quotation_workspace("positive", SOLD_HEADER, "1,234", SOLD_LABEL, READERS);
        let (report, code) = quote_assurance(&ws, false);
        assert_eq!(code, 0, "{report}");
        let rendered = json::parse(report.as_bytes()).expect("JSON");
        let payload = rendered.get("payload").unwrap();
        let quotes = payload
            .get("company_figures")
            .and_then(Json::as_array)
            .expect("filed quotations");
        assert_eq!(quotes.len(), 2);
        for (quote, (amount, reference)) in quotes.iter().zip([(1234, "G22"), (410, "D22")]) {
            let value = quote.get("value").unwrap();
            assert_eq!(value.get("v").and_then(Json::u64), Some(amount));
            let expected = format!("{QUOTE_WORKBOOK}:YTD!{reference}");
            assert_eq!(
                value.get("at").and_then(Json::as_str),
                Some(expected.as_str())
            );
            let filed = quote.get("filed_page").unwrap();
            assert_eq!(
                filed.get("page_or_section").and_then(Json::as_str),
                Some("p. 60")
            );
            assert_eq!(filed.get("doc_id").and_then(Json::as_str), Some(QUOTE_PDF));
            assert_eq!(quote.get("evidence").and_then(Json::as_str), Some("quoted"));
        }
        let (bounded, code) = quote_assurance(&ws, true);
        assert_eq!(code, 0, "{bounded}");
        let historical = json::parse(bounded.as_bytes()).unwrap();
        assert!(!bounded.contains("company_figures"));
        assert_ne!(rendered.get("certificate"), historical.get("certificate"));
        assert_eq!(rendered.get("certificate"), payload.get("state_root"));
        assert_eq!(rendered.get("anchor_id"), payload.get("anchor_id"));
        for (verb, kind) in [("assure", "challenges"), ("report", "public")] {
            let args = [verb, kind, "--issuer", "barrick", "--json"].map(str::to_owned);
            let (related, code) = fmine_cli::run(&args, &ws);
            assert_eq!(code, 0, "{related}");
            let related = json::parse(related.as_bytes()).unwrap();
            assert_eq!(rendered.get("certificate"), related.get("certificate"));
            assert_eq!(rendered.get("anchor_id"), related.get("anchor_id"));
            if verb == "report" {
                let reviewed = related.get("payload").unwrap();
                assert_eq!(
                    reviewed.get("company_figures"),
                    payload.get("company_figures")
                );
                assert_eq!(related.get("flags"), rendered.get("flags"));
                let markdown = reviewed.get("markdown").and_then(Json::as_str).unwrap();
                let digest = sha256(markdown.as_bytes()).to_hex();
                assert_eq!(
                    reviewed
                        .get("metadata")
                        .unwrap()
                        .get("markdown_sha256")
                        .and_then(Json::as_str),
                    Some(digest.as_str())
                );
                assert!(
                    markdown.contains(
                        "1,234 USD per attributable gold ounce sold (FY2025 non-GAAP AISC)"
                    )
                );
                assert!(markdown.contains("410 koz of attributable gold sold (FY2025)"));
                for quote in quotes {
                    let filed = quote.get("filed_page").unwrap();
                    let workbook = quote.get("value").unwrap();
                    for citation in [filed, workbook] {
                        for field in ["at", "sha256"] {
                            assert!(
                                markdown
                                    .contains(citation.get(field).and_then(Json::as_str).unwrap())
                            );
                        }
                    }
                }
            }
        }
        let bounded_args = [
            "report",
            "public",
            "--issuer",
            "barrick",
            "--through",
            "2025Q4",
            "--json",
        ]
        .map(str::to_owned);
        let (bounded_report, code) = fmine_cli::run(&bounded_args, &ws);
        assert_eq!(code, 0, "{bounded_report}");
        assert!(
            !bounded_report.contains("company_figures")
                && !bounded_report.contains("Filed company figures")
        );
        assert_eq!((report, 0), quote_assurance(&ws, false));

        std::fs::write(
            ws.join("docs").join(QUOTE_PDF),
            b"same filename, other bytes",
        )
        .unwrap();
        let (altered, code) = quote_assurance(&ws, false);
        assert_eq!(code, 8, "{altered}");
        assert!(altered.contains("FMINE-REF-505") && altered.contains(QUOTE_PDF));
        std::fs::rename(
            ws.join("docs").join(QUOTE_PDF),
            ws.join("retained-altered.pdf"),
        )
        .unwrap();
        let (missing, code) = quote_assurance(&ws, false);
        assert_eq!(code, 5, "{missing}");
        assert!(missing.contains("FMINE-REF-506") && missing.contains(QUOTE_PDF));
        assert_eq!((bounded, 0), quote_assurance(&ws, true));
        assert_eq!((bounded_report, 0), fmine_cli::run(&bounded_args, &ws));
    }

    #[test]
    fn fy2025_company_figures_refuse_mismatched_values_and_labels_or_pending_reads() {
        for (tag, header, aisc, label, readers, reason) in [
            (
                "wrong_value",
                SOLD_HEADER,
                "1,235",
                SOLD_LABEL,
                READERS,
                "figures differ",
            ),
            (
                "produced_header",
                "Gold produced (000s ozs attributable share)",
                "1,234",
                SOLD_LABEL,
                READERS,
                "workbook label",
            ),
            (
                "filed_produced",
                SOLD_HEADER,
                "1,234",
                "Ounces produced - attributable basis (koz)",
                READERS,
                "mismatched filed",
            ),
            (
                "pending",
                SOLD_HEADER,
                "1,234",
                SOLD_LABEL,
                &["reader_a"][..],
                "pending or conflicting",
            ),
        ] {
            let ws = quotation_workspace(tag, header, aisc, label, readers);
            let (refused, code) = quote_assurance(&ws, false);
            assert_eq!(code, 3, "{tag}: {refused}");
            assert!(
                refused.contains("FMINE-REF-202") && refused.contains(reason),
                "{tag}: {refused}"
            );
            assert!(!refused.contains("company_figures"));
            let args = ["report", "public", "--issuer", "barrick", "--json"].map(str::to_owned);
            let (refused_report, code) = fmine_cli::run(&args, &ws);
            assert_eq!(code, 3, "{tag}: {refused_report}");
            assert!(refused_report.contains("FMINE-REF-202") && refused_report.contains(reason));
            assert!(!refused_report.contains("company_figures"));
        }
    }

    #[test]
    fn main_assurance_retains_comparative_periods_without_manufacturing_ties() {
        let current = rows();
        let comparative: Vec<_> = current
            .iter()
            .map(|row| row.replace("2030", "2029"))
            .collect();
        let ws = workspace("all-periods", &[current, comparative].concat());
        let profile = load_issuer_profile(&ws, "synthetic").expect("registry");
        assert!(
            load_transcription_report(&profile, &ws).is_err(),
            "legacy parser stays strict"
        );
        let full = load_transcription_report_all_periods(&profile, &ws)
            .unwrap()
            .unwrap();
        assert_eq!((full.entries, full.agreement.accepted.len()), (16, 8));
        assert!(full.agreement.is_consistent());
        assert_eq!(full.documents.len(), 2);
        assert!(
            full.tie.is_none(),
            "mixed periods are not interchangeable tie operands"
        );
        let main = run(&ws).unwrap();
        assert_eq!(main.transcriptions.as_ref(), Some(&full));
        let json = main.to_json();
        assert!(json.contains("2029"));
        assert!(json.contains("2030"));

        let path = transcriptions_path(&ws, "synthetic");
        let original = std::fs::read_to_string(&path).unwrap();
        let disagree = original.replacen("token = \"(3.6)\"", "token = \"(9.9)\"", 1);
        std::fs::write(&path, disagree).unwrap();
        assert_eq!(run(&ws).unwrap_err().code, "FMINE-REF-202");
        std::fs::write(&path, original).unwrap();
        std::fs::write(ws.join("docs/Deck.pdf"), b"changed source").unwrap();
        assert_eq!(run(&ws).unwrap_err().code, "FMINE-REF-505");
    }

    #[test]
    fn document_only_profile_verifies_transcriptions_and_refuses_workbook_assurance() {
        let issuer = "partner_document_fixture";
        let ws = std::env::temp_dir().join(format!("fmine-document-only-{}", std::process::id()));
        let source_path = registry_path(&ws, issuer);
        let transcription_path = transcriptions_path(&ws, issuer);
        for dir in [
            source_path.parent().expect("source parent"),
            transcription_path.parent().expect("transcription parent"),
            &ws.join("docs"),
        ] {
            std::fs::create_dir_all(dir).expect("fixture directory");
        }
        std::fs::write(ws.join("docs/Deck.pdf"), DECK).expect("invented document");
        std::fs::write(
            &source_path,
            format!(
                "schema = \"fmine.sources.v1\"\nissuer = \"{issuer}\"\ncorpus_dir = \"docs\"\n\
                 retrieved_utc = \"2030-02-01T00:00:00Z\"\nurl_prefix = \"https://example.invalid/\"\n\
                 [[subject]]\nname = \"Example JV\"\n\
                 [[document]]\nfile = \"Deck.pdf\"\nkind = \"partner_filing\"\n\
                 url = \"https://example.invalid/Deck.pdf\"\nurl_basis = \"W1 table\"\n\
                 published_at = \"2030-02-01\"\npublished_at_basis = \"FACT: invented fixture\"\n\
                 pages = 15\nbytes = {}\nsha256 = \"{}\"\n",
                DECK.len(),
                sha256(DECK).to_hex()
            ),
        )
        .expect("document-only registry");
        let readings = ["reader_a", "reader_b"]
            .map(|reader| entry(reader, "Deck.pdf", 14, "Production", "1.7", "production"));
        std::fs::write(
            &transcription_path,
            format!(
                "schema = \"fmine.transcriptions.v1\"\nissuer = \"{issuer}\"\n{}",
                readings.concat()
            ),
        )
        .expect("two reader transcriptions");
        let profile = load_issuer_profile(&ws, issuer).expect("document-only profile");
        assert!(profile.sources.is_empty());
        let report = load_transcription_report(&profile, &ws)
            .expect("verified document")
            .expect("transcription registry");
        assert_eq!(
            (report.documents.len(), report.agreement.accepted.len()),
            (1, 1)
        );
        assert_eq!(report.documents[0].sha256, sha256(DECK).to_hex());
        assert_eq!(report.documents[0].kind, "partner_filing");
        assert_eq!(report.agreement.accepted[0].readers.len(), 2);
        assert_eq!(report.agreement.accepted[0].token, "1.7");
        for e in [
            fmine_public::load_registered_sources(&profile, &ws).expect_err("no workbooks"),
            run_public_assurance(&profile, &ws).expect_err("no empty assurance success"),
            fmine_public::key::mine_stats::load_claims(&profile, &ws)
                .expect_err("no empty workbook claims"),
            profile
                .clone()
                .through("2030Q1")
                .expect_err("no workbook vintage"),
        ] {
            assert_eq!((e.code, e.exit_code), ("FMINE-REF-201", 3));
        }
        std::fs::write(ws.join("docs/Deck.pdf"), b"altered fixture").expect("alter document");
        let e = load_transcription_report(&profile, &ws).expect_err("digest remains checked");
        assert_eq!((e.code, e.exit_code), ("FMINE-REF-505", 8));
        assert!(e.what.contains("Deck.pdf"));
        std::fs::rename(ws.join("docs/Deck.pdf"), ws.join("docs/held.pdf"))
            .expect("withhold document");
        let e = load_transcription_report(&profile, &ws).expect_err("document remains required");
        assert_eq!((e.code, e.exit_code), ("FMINE-REF-506", 5));
        assert!(e.what.contains("Deck.pdf"));
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    #[ignore = "requires registered Fourmile and FY2025 MD&A PDFs and two-reader transcriptions"]
    fn registered_e698_signed_tie_reproduces_the_three_proper_pairs() {
        use Convention::{HalfDown, HalfEven, HalfUp, Truncate};
        use fmine_numerics::exact_feas::discover::Fit;
        use fmine_public::transcribe::load_transcription_quantities_for_period_as_of;

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let profile = load_issuer_profile(&root, "barrick").expect("registered Barrick sources");
        let report = load_transcription_quantities_for_period_as_of(
            &profile,
            &root,
            "2026-04-16",
            &["rr_gold_depletion_2025".into(), "rr_gold_net_2025".into()],
            None,
            "2025",
        )
        .expect("verified documents")
        .expect("registered readings");
        assert_eq!(report.agreement.accepted.len(), 4);
        assert!(report.agreement.single_reader.is_empty());
        for r in &report.agreement.accepted {
            assert!(r.readers.len() >= 2);
            let expected = match (r.locator.doc.as_str(), r.quantity.as_str()) {
                ("Fourmile_Feb2026.pdf", "rr_gold_depletion_2025") => (14, "(3.6)"),
                ("Fourmile_Feb2026.pdf", "rr_gold_net_2025") => (14, "1.7"),
                ("Barrick_Q4_2025_MD-A.pdf", "rr_gold_depletion_2025") => (71, "(3.7)"),
                ("Barrick_Q4_2025_MD-A.pdf", "rr_gold_net_2025") => (71, "1.8"),
                other => panic!("unexpected source {other:?}"),
            };
            assert_eq!((r.locator.page, r.token.as_str()), expected);
        }
        let discovery = report
            .tie
            .expect("tie")
            .expect("admitted")
            .discovery
            .expect("comparison");
        assert_eq!(discovery.assignments.len(), 16);
        assert_eq!(discovery.closed.fit, Fit::Points);
        // FACT (E850, PO-PUB-13). With signed depletion the strict boundary directions
        // oppose the positive net change. The proper pairs agree with the magnitude fixture.
        assert!(!discovery.assignments.iter().any(|a| a.fit == Fit::Points));
        let pairs: Vec<_> = discovery
            .assignments
            .iter()
            .filter(|a| a.fit == Fit::Proper)
            .map(|a| (a.conventions[1].1, a.conventions[0].1))
            .collect();
        assert_eq!(
            pairs,
            [
                (Truncate, HalfUp),
                (Truncate, HalfDown),
                (Truncate, HalfEven)
            ]
        );
    }

    #[test]
    fn test_transcribed_tie_discovers_the_deck_convention() {
        let ws = workspace("tie", &rows());
        let r = run(&ws).expect("run");
        let t = r.transcriptions.as_ref().expect("registry present");
        assert_eq!((t.entries, t.agreement.accepted.len()), (8, 4));
        assert_eq!(
            t.documents
                .iter()
                .map(|d| d.file.as_str())
                .collect::<Vec<_>>(),
            ["Deck.pdf", "Mda.pdf"]
        );
        let Some(Ok(outcome)) = &t.tie else {
            panic!("tie: {:?}", t.tie)
        };
        assert!(outcome.conflicts.is_empty());
        let d = outcome.discovery.as_ref().expect("discovery");
        assert_eq!(
            d.findings,
            [
                (
                    "Deck.pdf".to_string(),
                    TieFinding::Identified(Convention::Truncate)
                ),
                (
                    "Mda.pdf".to_string(),
                    TieFinding::Ambiguous(vec![
                        Convention::HalfUp,
                        Convention::HalfDown,
                        Convention::HalfEven
                    ])
                ),
            ]
        );
        // The section names conventions, counts and digests, never a transcribed value.
        let json = transcription_json(Some(t));
        assert!(
        json.contains(
            "\"tie\":{\"conflicts\":[],\"discovery\":{\"documents\":[\"Deck.pdf\",\"Mda.pdf\"],\
             \"quantities\":[\"depletion\",\"net_change\"],\"assignments\":16,\"fits\":{\"proper\":3,\
             \"points\":0,\"empty\":13},\"closed_fit\":\"points\",\"findings\":[{\"document\":\"Deck.pdf\",\
             \"finding\":\"identified\",\"conventions\":[\"truncate\"],\"reason_code\":null},\
             {\"document\":\"Mda.pdf\",\"finding\":\"ambiguous\",\"conventions\":[\"half_up\",\"half_down\",\
             \"half_even\"],\"reason_code\":\"FMINE-REF-104\"}]}}"
        ),
        "{json}"
    );
        for value in ["3.6", "3.7", "1.7", "1.8"] {
            assert!(!json.contains(value), "{value} in {json}");
        }
        assert!(
            r.to_json().contains(&json),
            "the payload carries the section"
        );
        // The section is outside the state root: the same run without the registry has the same root.
        std::fs::remove_file(transcriptions_path(&ws, "synthetic")).expect("remove registry");
        let bare = run(&ws).expect("run");
        assert!(bare.transcriptions.is_none());
        assert!(bare.to_json().contains("\"transcriptions\":null,"));
        assert_eq!(bare.ledger_anchor.state_root, r.ledger_anchor.state_root);
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn mixed_basis_key_is_cited_without_changing_independent_convention_findings() {
        let source = workspace("mixed-context-control", &rows());
        let expected = run(&source)
            .expect("control")
            .transcriptions
            .expect("readings");
        let mut mixed = rows();
        for reader in ["reader_a", "reader_b"] {
            mixed.push(entry(
                reader,
                "Deck.pdf",
                13,
                "Production",
                "7.25",
                "production",
            ));
            mixed.push(
                entry(reader, "Mda.pdf", 70, "Production", "29.50", "production")
                    .replace("attributable", "consolidated"),
            );
        }
        let source = workspace("mixed-context", &mixed);
        let report = run(&source).expect("mixed context");
        let t = report.transcriptions.as_ref().expect("readings");
        assert_eq!(t.agreement.accepted.len(), 6);
        assert_eq!(
            t.tie, expected.tie,
            "an unrelated context mismatch must not train the rounding model"
        );
        let json = transcription_json(Some(t));
        assert!(json.contains(concat!(
            "\"quantity_context_mismatches\":[{\"quantity\":\"production\",\"assertions\":[",
            "{\"at\":\"Deck.pdf:p13:Reserves roll-forward:Production/2030\",\"unit\":\"Moz\",",
            "\"basis\":\"attributable\",\"period\":\"2030\"},",
            "{\"at\":\"Mda.pdf:p70:Reserves roll-forward:Production/2030\",\"unit\":\"Moz\",",
            "\"basis\":\"consolidated\",\"period\":\"2030\"}]}]"
        )));
        assert!(!json.contains("7.25") && !json.contains("29.50"));
        assert!(report.to_json().contains(&json));
    }

    #[test]
    fn test_irreconcilable_quantity_is_a_conflict_and_left_out() {
        // E692's shape: the later document prints the prior year's net change as 79, the first as 6.7.
        let mut rows = rows();
        for reader in ["reader_a", "reader_b"] {
            rows.push(entry(
                reader,
                "Deck.pdf",
                13,
                "Prior net change",
                "6.7",
                "net_change_prior",
            ));
            rows.push(entry(
                reader,
                "Mda.pdf",
                70,
                "Prior net change",
                "79",
                "net_change_prior",
            ));
        }
        let ws = workspace("conflict", &rows);
        let r = run(&ws).expect("run");
        let t = r.transcriptions.as_ref().expect("registry present");
        let Some(Ok(outcome)) = &t.tie else {
            panic!("tie: {:?}", t.tie)
        };
        let at: Vec<String> = outcome.conflicts[0]
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(outcome.conflicts[0].0, "net_change_prior");
        assert_eq!(
            at,
            [
                "Deck.pdf:p13:Reserves roll-forward:Prior net change/2030",
                "Mda.pdf:p70:Reserves roll-forward:Prior net change/2030"
            ]
        );
        let d = outcome
            .discovery
            .as_ref()
            .expect("re-run without the conflict");
        assert_eq!(
            d.findings[0].1,
            TieFinding::Identified(Convention::Truncate)
        );
        let _ = std::fs::remove_dir_all(&ws);
    }

    /// bd-4wvl.4: discovery on and off give the same states. With a registry whose tie discovery finds both a
    /// convention and a conflict, the whole payload but its `transcriptions` section is byte-identical to the run
    /// without the registry, state root included: no finding reaches a verdict, a footing or another discovery.
    #[test]
    fn test_discovery_never_changes_verdict() {
        let mut rows = rows();
        for reader in ["reader_a", "reader_b"] {
            rows.push(entry(
                reader,
                "Deck.pdf",
                13,
                "Prior net change",
                "6.7",
                "net_change_prior",
            ));
            rows.push(entry(
                reader,
                "Mda.pdf",
                70,
                "Prior net change",
                "79",
                "net_change_prior",
            ));
        }
        let ws = workspace("on_off", &rows);
        let on = run(&ws).expect("run");
        let t = on.transcriptions.as_ref().expect("registry present");
        let Some(Ok(outcome)) = &t.tie else {
            panic!("tie: {:?}", t.tie)
        };
        assert_eq!(outcome.conflicts.len(), 1);
        assert!(outcome.discovery.is_some());
        std::fs::remove_file(transcriptions_path(&ws, "synthetic")).expect("remove registry");
        let off = run(&ws).expect("run");
        assert!(off.transcriptions.is_none());
        let section = transcription_json(Some(t));
        let on_json = on.to_json();
        assert_eq!(on_json.matches(&section).count(), 1);
        assert_eq!(
            on_json.replacen(&section, &transcription_json(None), 1),
            off.to_json()
        );
        assert_eq!(on.ledger_anchor.state_root, off.ledger_anchor.state_root);
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn printed_labels_with_separators_name_distinct_accepted_pdf_cells() {
        let readings = |table: &str, row: &str, col: &str| {
            ["reader_a", "reader_b"].map(|reader| {
                entry(reader, "Deck.pdf", 14, row, "42", "opening")
                    .replace(
                        "table = \"Reserves roll-forward\"",
                        &format!("table = \"{table}\""),
                    )
                    .replace("col = \"2030\"", &format!("col = \"{col}\""))
            })
        };
        let left = readings("Reserves:Gold", "Opening/Balance", "2030");
        let right = readings("Reserves", "Gold:Opening", "Balance/2030");
        let literal_escape = readings("Reserves%3AGold", "Opening/Balance", "2030");
        let ws = workspace("citation-separators", &left);
        let path = transcriptions_path(&ws, "synthetic");
        let profile = load_issuer_profile(&ws, "synthetic").expect("source registry");
        let load = |rows: &[String]| {
            std::fs::write(
                &path,
                format!(
                    "schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n{}",
                    rows.concat()
                ),
            )
            .expect("write transcriptions");
            let report = load_transcription_report(&profile, &ws)
                .expect("verified documents and reader agreement")
                .expect("transcription report");
            let [accepted] = report.agreement.accepted.as_slice() else {
                panic!("one accepted cell expected");
            };
            assert_eq!(accepted.readers, ["reader_a", "reader_b"]);
            (accepted.locator.to_string(), report.agreement.digest())
        };
        let left = load(&left);
        let right = load(&right);
        let literal_escape = load(&literal_escape);
        assert_ne!(
            left.1, right.1,
            "different physical cells must have different digests"
        );
        assert_ne!(left.1, literal_escape.1);
        assert_eq!(
            left.0,
            "Deck.pdf:p14:Reserves%3AGold:Opening%2FBalance/2030"
        );
        assert_eq!(right.0, "Deck.pdf:p14:Reserves:Gold:Opening/Balance/2030");
        assert!(literal_escape.0.contains("Reserves%253AGold"));
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn only_an_absent_optional_transcription_registry_can_be_omitted() {
        let ws = workspace("transcription-path", &rows());
        let path = transcriptions_path(&ws, "synthetic");
        let saved = path.with_extension("saved");
        let profile = load_issuer_profile(&ws, "synthetic").expect("sources");
        std::fs::write(
            ws.join("registries/metrics.toml"),
            include_str!("../../../registries/metrics.toml"),
        )
        .unwrap();
        let check = |error: Refusal| {
            assert_eq!((error.code, error.exit_code), ("FMINE-REF-506", 5));
            assert!(
                error
                    .what
                    .contains("registries/transcriptions/synthetic.toml"),
                "{}",
                error.what
            );
        };
        assert_eq!(run(&ws).unwrap().transcriptions.unwrap().entries, 8);
        std::fs::rename(&path, &saved).expect("move the fixture registry aside");
        assert!(run(&ws).unwrap().transcriptions.is_none());
        xtask::check_sources_registry(&ws).expect("an absent optional registry passes");
        std::fs::create_dir(&path).expect("directory at the registry location");
        let Err(error) = run(&ws) else {
            panic!("assurance accepted a directory as an absent registry");
        };
        check(error);
        let errors = xtask::check_sources_registry(&ws).expect_err("registry check also refuses");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("registries/transcriptions/synthetic.toml"));
        check(
            load_transcription_report_as_of(&profile, &ws, "2030-02-01")
                .expect_err("scoped reads also refuse"),
        );

        let through = profile.clone().through("2030Q2").unwrap();
        assert!(
            run_public_assurance(&through, &ws)
                .unwrap()
                .transcriptions
                .is_none()
        );

        #[cfg(unix)]
        {
            std::fs::rename(&path, path.with_extension("directory")).expect("move test directory");
            std::os::unix::fs::symlink(&saved, &path).expect("link to the working registry");
            assert_eq!(run(&ws).unwrap().transcriptions.unwrap().entries, 8);
            std::fs::rename(&saved, saved.with_extension("elsewhere")).expect("move link target");
            let Err(error) = run(&ws) else {
                panic!("assurance accepted a dangling link as an absent registry");
            };
            check(error);
        }
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn test_missing_or_altered_document_and_disagreement_refuse() {
        let ws = workspace("refuse", &rows());
        // A pending locator (one reader) is reported, not refused.
        let mut pending = rows();
        pending.push(entry(
            "reader_a",
            "Mda.pdf",
            72,
            "Acquisitions",
            "2.2",
            "acquisitions",
        ));
        let path = transcriptions_path(&ws, "synthetic");
        let header = "schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n";
        std::fs::write(&path, format!("{header}{}", pending.concat())).expect("write");
        let t = run(&ws).expect("run").transcriptions.expect("present");
        assert_eq!(t.agreement.single_reader.len(), 1);
        assert!(transcription_json(Some(&t)).contains(
            "\"single_reader\":[\"Mda.pdf:p72:Reserves roll-forward:Acquisitions/2030\"]"
        ));
        // Planted negative: reader_b's depletion in the deck differs. The run refuses, naming the locator and
        // the field, never the values.
        let mut conflict = rows();
        conflict[4] = entry(
            "reader_b",
            "Deck.pdf",
            14,
            "Depletion",
            "(3.5)",
            "depletion",
        );
        std::fs::write(&path, format!("{header}{}", conflict.concat())).expect("write");
        let e = run(&ws).expect_err("disagreement refuses");
        assert_eq!((e.code, e.exit_code), ("FMINE-REF-202", 3));
        assert!(
            e.what.contains(
                "at Deck.pdf:p14:Reserves roll-forward:Depletion/2030 (reader_a, reader_b: token)"
            ),
            "{}",
            e.what
        );
        assert!(
            !e.what.contains("3.5") && !e.what.contains("3.6"),
            "{}",
            e.what
        );
        std::fs::write(&path, format!("{header}{}", rows().concat())).expect("write");
        // One altered byte in a cited document.
        let mut altered = DECK.to_vec();
        altered[0] ^= 1;
        std::fs::write(ws.join("docs").join("Deck.pdf"), &altered).expect("alter");
        let e = run(&ws).expect_err("altered refuses");
        assert_eq!((e.code, e.exit_code), ("FMINE-REF-505", 8));
        assert!(e.what.contains("digest mismatch: Deck.pdf"), "{}", e.what);
        // A missing cited document.
        std::fs::remove_file(ws.join("docs").join("Deck.pdf")).expect("remove");
        let e = run(&ws).expect_err("missing refuses");
        assert_eq!((e.code, e.exit_code), ("FMINE-REF-506", 5));
        assert!(e.what.contains("missing: Deck.pdf"), "{}", e.what);
        // A `--through` run reads no transcriptions, so the missing document does not refuse it.
        let profile = load_issuer_profile(&ws, "synthetic")
            .expect("registry")
            .through("2030Q2")
            .expect("bound");
        assert!(
            run_public_assurance(&profile, &ws)
                .expect("run")
                .transcriptions
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn future_document_failures_do_not_change_an_earlier_guidance_cut() {
        let ws = workspace("guidance-as-of", &rows());
        // Exercise the public entry point with explicitly invented bytes under a test registry name.
        // No guidance rows exist: the later source-selection refusal must remain exactly the same.
        let issuer = "guidance_cut_test";
        let source_path = registry_path(&ws, issuer);
        let mut source = std::fs::read_to_string(registry_path(&ws, "synthetic"))
            .unwrap()
            .replace("issuer = \"synthetic\"", &format!("issuer = \"{issuer}\""))
            .replace(
                "retrieved_utc = \"synthetic\"",
                "retrieved_utc = \"2030-07-31T00:00:00Z\"",
            );
        std::fs::write(&source_path, &source).unwrap();
        let transcript_path = transcriptions_path(&ws, issuer);
        let baseline_rows = std::fs::read_to_string(transcriptions_path(&ws, "synthetic"))
            .unwrap()
            .replace("issuer = \"synthetic\"", &format!("issuer = \"{issuer}\""));
        std::fs::write(&transcript_path, &baseline_rows).unwrap();
        let profile = load_issuer_profile(&ws, issuer).unwrap();
        let baseline = load_transcription_report_as_of(&profile, &ws, "2030-07-31")
            .unwrap()
            .unwrap();
        let baseline_json = transcription_json(Some(&baseline));
        let baseline_refusal =
            fmine_public::guidance::run_public(&ws, issuer, "site-a", "2030Q2", "2030-07-31")
                .unwrap_err();
        assert_eq!(baseline_refusal.code, "FMINE-REF-201");

        write!(
            source,
            "\n[[document]]\nfile = \"Future.pdf\"\ndir = \"docs\"\nkind = \"mda\"\n\
             url = \"https://example.invalid/Future.pdf\"\nurl_basis = \"W1 table\"\n\
             published_at = \"2030-08-01\"\npublished_at_basis = \"FACT: synthetic\"\n\
             pages = 80\nbytes = {}\nsha256 = \"{}\"\n",
            FUTURE.len(),
            sha256(FUTURE).to_hex(),
        )
        .unwrap();
        std::fs::write(&source_path, &source).unwrap();
        let future_rows = format!(
            "{baseline_rows}{}{}",
            entry(
                "reader_a",
                "Future.pdf",
                72,
                "Additions",
                "1.2",
                "guidance_site_a_production_koz"
            ),
            entry(
                "reader_b",
                "Future.pdf",
                72,
                "Additions",
                "1.3",
                "guidance_site_a_production_koz"
            ),
        );
        std::fs::write(&transcript_path, future_rows).unwrap();
        let profile = load_issuer_profile(&ws, issuer).unwrap();
        let assert_earlier_unchanged = || {
            let earlier = load_transcription_report_as_of(&profile, &ws, "2030-07-31")
                .unwrap()
                .unwrap();
            assert_eq!(transcription_json(Some(&earlier)), baseline_json);
            let refusal =
                fmine_public::guidance::run_public(&ws, issuer, "site-a", "2030Q2", "2030-07-31")
                    .unwrap_err();
            assert_eq!(refusal.code, baseline_refusal.code);
            assert_eq!(refusal.what, baseline_refusal.what);
        };
        let assert_included_refuses = |expected| {
            assert_eq!(
                load_transcription_report_as_of(&profile, &ws, "2030-08-01")
                    .unwrap_err()
                    .code,
                expected,
            );
            assert_eq!(
                fmine_public::guidance::run_public(&ws, issuer, "site-a", "2030Q2", "2030-08-01",)
                    .unwrap_err()
                    .code,
                expected,
            );
            assert_eq!(
                load_transcription_report(&profile, &ws).unwrap_err().code,
                expected,
                "ordinary assurance still checks all registered transcriptions",
            );
        };

        assert_earlier_unchanged();
        assert_included_refuses("FMINE-REF-506");
        let mut altered = FUTURE.to_vec();
        altered[0] ^= 1;
        std::fs::write(ws.join("docs/Future.pdf"), altered).unwrap();
        assert_earlier_unchanged();
        assert_included_refuses("FMINE-REF-505");
        std::fs::write(ws.join("docs/Future.pdf"), FUTURE).unwrap();
        assert_earlier_unchanged();
        assert_included_refuses("FMINE-REF-202");

        let agreed = format!(
            "{baseline_rows}{}{}",
            entry(
                "reader_a",
                "Future.pdf",
                72,
                "Additions",
                "1.2",
                "guidance_site_a_production_koz"
            ),
            entry(
                "reader_b",
                "Future.pdf",
                72,
                "Additions",
                "1.2",
                "guidance_site_a_production_koz"
            ),
        );
        std::fs::write(&transcript_path, agreed).unwrap();
        assert_earlier_unchanged();
        let included = load_transcription_report_as_of(&profile, &ws, "2030-08-01")
            .unwrap()
            .unwrap();
        assert_eq!(included.entries, baseline.entries + 2);
        assert_eq!(
            included.agreement.accepted.len(),
            baseline.agreement.accepted.len() + 1,
        );
        assert!(included.documents.iter().any(|d| d.file == "Future.pdf"));
    }
}
