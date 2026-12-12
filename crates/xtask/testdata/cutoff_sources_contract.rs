use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_core::hash::sha256;
use fmine_core::id::{ObjectId, PrefixKind};
use fmine_public::sources::{registry_path, transcriptions_path};

const DOCUMENT: &[u8] =
    b"%PDF-1.7 invented cut-off assumptions; not a parsed or real technical report";
const UNRELATED: &[u8] =
    b"%PDF-1.7 unrelated invented technical report, intentionally absent on disk";
const BASIS: &str = "full;dry;resource;gold";
const PRICE_BASIS: &str = "resource_price_usd_per_gold_oz";
const PERIOD: &str = "effective_2024_12_31";
static NEXT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
enum Model {
    Constant,
    Tcm,
    ShortTon,
}

impl Model {
    fn id(self) -> &'static str {
        match self {
            Self::Constant => "constant_cutoff",
            Self::Tcm => "tcm_cutoff",
            Self::ShortTon => "short_ton_cutoff",
        }
    }

    fn values(self) -> Vec<(&'static str, &'static str, &'static str)> {
        let mut rows = vec![
            ("gold_price", "3,110.34768", "usd_per_oz"),
            ("cost", "100.0", "usd_per_t"),
        ];
        match self {
            Self::Constant => rows.extend([
                ("published", "2.00", "g_per_t"),
                ("recovery", "50.0", "percent"),
            ]),
            Self::Tcm => rows.extend([
                ("published", "1.50", "g_per_t"),
                ("recovery_intercept", "80.0", "percent"),
                ("recovery_slope", "2.00", "g_per_t"),
                ("tcm", "10.0", "percent"),
            ]),
            Self::ShortTon => rows.extend([
                ("published", "0.058", "oz_per_short_ton"),
                ("published_metric", "2.0", "g_per_t"),
                ("recovery", "50.0", "percent"),
            ]),
        }
        rows
    }
}

#[derive(Clone)]
struct Entry {
    quantity: String,
    row: String,
    token: String,
    unit: String,
    basis: String,
    period: String,
    reader: &'static str,
}

struct Fixture {
    root: PathBuf,
    definitions: String,
    entries: Vec<Entry>,
}

impl Fixture {
    fn new(tag: &str, models: &[Model]) -> Self {
        let root = std::env::temp_dir().join(format!(
            "fmine-cutoff-contract-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        for dir in [
            "documents",
            "registries/sources",
            "registries/transcriptions",
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("documents/Mine.pdf"), DOCUMENT).unwrap();
        let mut registry = String::from(
            "schema = \"fmine.sources.v1\"\nissuer = \"synthetic\"\ncorpus_dir = \"documents\"\n\
             retrieved_utc = \"synthetic\"\nurl_prefix = \"https://example.invalid/\"\n",
        );
        for (file, bytes) in [("Mine.pdf", DOCUMENT), ("Unrelated.pdf", UNRELATED)] {
            write!(registry,
                "\n[[document]]\nfile = \"{file}\"\nkind = \"technical_report\"\n\
                 url = \"https://example.invalid/{file}\"\nurl_basis = \"W1 table\"\n\
                 published_at = \"2025-03-01\"\npublished_at_basis = \"FACT: invented fixture publication date\"\n\
                 pages = 10\nbytes = {}\nsha256 = \"{}\"\n",
                bytes.len(), sha256(bytes).to_hex()).unwrap();
        }
        registry.push_str("\n[[subject]]\nname = \"Invented Mine\"\n");
        std::fs::write(registry_path(&root, "synthetic"), registry).unwrap();
        let mut definitions =
            String::from("schema = \"fmine.table-identities.v1\"\nissuer = \"synthetic\"\n");
        let mut entries = Vec::new();
        for model in models {
            let id = model.id();
            let unit = if matches!(model, Model::ShortTon) {
                "oz_per_short_ton"
            } else {
                "g_per_t"
            };
            let recovery = if matches!(model, Model::Tcm) {
                "tcm_over_gold"
            } else {
                "constant_percent"
            };
            write!(
                definitions,
                "\n[[cutoff]]\nid = \"{id}\"\ndoc = \"Mine.pdf\"\nsubject = \"Invented Mine\"\n\
                 period = \"{PERIOD}\"\nbasis = \"{BASIS}\"\nprice_basis = \"{PRICE_BASIS}\"\n\
                 unit = \"{unit}\"\nrecovery = \"{recovery}\"\n"
            )
            .unwrap();
            for (role, token, unit) in model.values() {
                let quantity = format!("{id}_{role}");
                write!(definitions,
                    "\n[[cutoff_input]]\ncutoff = \"{id}\"\nrole = \"{role}\"\nquantity = \"{quantity}\"\n").unwrap();
                for reader in ["synthetic_reader_a", "synthetic_reader_b"] {
                    entries.push(Entry {
                        row: quantity.clone(),
                        quantity: quantity.clone(),
                        token: token.into(),
                        unit: unit.into(),
                        basis: if role == "gold_price" {
                            PRICE_BASIS
                        } else {
                            BASIS
                        }
                        .into(),
                        period: PERIOD.into(),
                        reader,
                    });
                }
            }
        }
        let fixture = Self {
            root,
            definitions,
            entries,
        };
        fixture.write();
        fixture
    }

    fn write(&self) {
        std::fs::write(self.root.join("cutoffs.toml"), &self.definitions).unwrap();
        let mut readings =
            String::from("schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n");
        for entry in &self.entries {
            write!(
                readings,
                "\n[[entry]]\ndoc = \"Mine.pdf\"\ndoc_sha256 = \"{}\"\npage = 2\n\
                 table = \"Invented cut-off assumptions\"\nrow = \"{}\"\ncol = \"Declared\"\n\
                 token = \"{}\"\nquantity = \"{}\"\nunit = \"{}\"\nbasis = \"{}\"\n\
                 period = \"{}\"\nreader = \"{}\"\n",
                sha256(DOCUMENT).to_hex(),
                entry.row,
                entry.token,
                entry.quantity,
                entry.unit,
                entry.basis,
                entry.period,
                entry.reader
            )
            .unwrap();
        }
        std::fs::write(transcriptions_path(&self.root, "synthetic"), readings).unwrap();
    }

    fn change(&mut self, quantity: &str, edit: impl Fn(&mut Entry)) {
        let mut count = 0;
        for entry in &mut self.entries {
            if entry.quantity == quantity {
                edit(entry);
                count += 1;
            }
        }
        assert_eq!(
            count, 2,
            "mutation must cover both independent synthetic readings"
        );
        self.write();
    }

    fn invoke(&self, extra: &[&str]) -> (i32, String) {
        let mut args = vec!["check", "tables", "--definitions", "cutoffs.toml"];
        args.extend_from_slice(extra);
        Self::run(&self.root, &args)
    }

    fn run(root: &std::path::Path, args: &[&str]) -> (i32, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_fmine"))
            .args(args)
            .args(["--issuer", "synthetic", "--workspace"])
            .arg(root)
            .output()
            .expect("execute actual fmine binary");
        assert!(
            output.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        (
            output.status.code().expect("exit code"),
            String::from_utf8(output.stdout).unwrap(),
        )
    }

    fn successful(&self, extra: &[&str]) -> String {
        let (exit, output) = self.invoke(extra);
        assert_eq!(exit, 0, "{output}");
        output
    }
}

// Locate a complete nested JSON object without depending on a production serializer's whitespace.
fn object<'a>(json: &'a str, prefix: &str) -> &'a str {
    let start = json
        .find(prefix)
        .unwrap_or_else(|| panic!("missing {prefix:?}: {json}"));
    assert!(json[start..].starts_with('{'));
    let (mut depth, mut quoted, mut escaped) = (0_u32, false, false);
    for (offset, byte) in json[start..].bytes().enumerate() {
        if escaped {
            escaped = false;
        } else if quoted && byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            quoted = !quoted;
        } else if !quoted {
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return &json[start..=start + offset];
                    }
                }
                _ => {}
            }
        }
    }
    panic!("unterminated object: {prefix}");
}

fn cutoff_report(json: &str) -> &str {
    object(json, "{\"schema\":\"fmine.source-cutoffs.v1\"")
}

fn cutoff_row<'a>(json: &'a str, id: &str) -> &'a str {
    object(
        cutoff_report(json),
        &format!("{{\"id\":\"{id}\",\"declaration\":"),
    )
}

fn assert_row_refused(json: &str, id: &str, why: &str) {
    let row = cutoff_row(json, id);
    assert!(
        row.contains("\"status\":\"refused\",\"result\":null"),
        "{row}"
    );
    assert!(row.contains(why), "{row}");
    assert!(
        row.contains("\"claims\":null"),
        "refused rows must not emit Claims: {row}"
    );
}

fn string_field<'a>(json: &'a str, key: &str) -> &'a str {
    json.split_once(&format!("\"{key}\":\""))
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap()
}

fn claim_objects(row: &str) -> (Vec<&str>, &str) {
    let claims = row.split_once("\"claims\":").unwrap().1;
    let mut rest = claims.strip_prefix("{\"inputs\":[").unwrap();
    let mut inputs = Vec::new();
    while rest.starts_with('{') {
        let input = object(rest, "{");
        inputs.push(input);
        rest = rest[input.len()..].trim_start_matches(',');
    }
    (
        inputs,
        object(rest.split_once("\"derived\":").unwrap().1, "{"),
    )
}

fn assert_canonical_id(claim: &str) {
    let hex = string_field(claim, "canonical_body");
    assert_eq!(hex.len() % 2, 0);
    let bytes: Vec<_> = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect();
    assert_eq!(
        string_field(claim, "claim_id"),
        ObjectId::from_canonical_bytes(PrefixKind::Claim, &bytes).to_string(),
    );
    assert!(claim.contains("\"evidence\":\"issuer_assertion\""));
    assert!(claim.contains("\"confidentiality\":\"public\""));
    assert!(claim.contains("\"representation\":\"deterministic\""));
}

#[test]
fn cutoff_cli_reproduces_constant_tcm_and_exact_short_ton_conversion() {
    let fixture = Fixture::new(
        "three-models",
        &[Model::Constant, Model::Tcm, Model::ShortTon],
    );
    let output = fixture.successful(&["--json"]);
    let constant = cutoff_row(&output, "constant_cutoff");
    assert!(constant.contains("\"status\":\"reproduced\""), "{constant}");
    // Hand result: c=100*31.1034768/3110.34768=1; g=c/0.5=2.
    // Bounds: (100+-0.05)/100 divided by (50-+0.05)/100.
    assert!(constant.contains("\"exact\":{\"published\":\"2/1\",\"computed\":\"2/1\",\"low\":\"1999/1001\",\"high\":\"667/333\"}"), "{constant}");
    let tcm = cutoff_row(&output, "tcm_cutoff");
    // R%=80-2*10/g; (1 + 2*10/100)/(80/100)=3/2.
    assert!(tcm.contains("\"computed\":\"3/2\""), "{tcm}");
    assert!(tcm.contains("\"status\":\"reproduced\""));
    assert!(!tcm.contains("\"solver_iterations\":null"));
    let us = cutoff_row(&output, "short_ton_cutoff");
    assert!(us.contains("\"unit\":\"oz/st\""));
    assert!(us.contains("\"computed\":\"7/120\""), "{us}");
    assert!(us.contains("\"metric_from_rounded\":true"));
    assert!(output.contains("\"source_bytes_verified\":true"));
    assert!(output.contains("\"as_of\":null"));
    assert!(output.contains("\"anchor_id\":null"));
    assert!(output.contains("\"certificate\":null"));
    for flag in [
        "reserve_disclosure_claim",
        "execution_authorized",
        "geotechnical_signoff",
        "regulatory_compliance_claim",
    ] {
        assert!(output.contains(&format!("\"{flag}\":false")));
    }
    assert!(constant.contains(&sha256(DOCUMENT).to_hex()));
    assert!(constant.contains("\"token\":\"3,110.34768\""));
    assert!(constant.contains("\"readers\":[\"synthetic_reader_a\",\"synthetic_reader_b\"]"));
    assert!(
        constant.contains("\"published_at_basis\":\"FACT: invented fixture publication date\"")
    );
}

#[test]
fn cutoff_cli_library_binary_json_and_markdown_agree() {
    let fixture = Fixture::new("rendering", &[Model::Constant]);
    let args = [
        "check",
        "tables",
        "--issuer",
        "synthetic",
        "--definitions",
        "cutoffs.toml",
    ]
    .map(str::to_owned);
    let (envelope, _) = fmine_cli::invoke(&args, &fixture.root);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    assert_eq!(
        fixture.successful(&["--json"]),
        format!("{}\n", envelope.to_json())
    );
    let markdown = fixture.successful(&["--format", "markdown"]);
    assert_eq!(
        markdown,
        format!("{}\n", envelope.rendered_markdown.unwrap())
    );
    assert!(markdown.contains("Source-bound published cut-offs"));
    assert!(markdown.contains("computed 2/1"));
    assert!(markdown.contains("constant_cutoff_cost"));
    assert!(markdown.contains(&sha256(DOCUMENT).to_hex()));
}

#[test]
fn public_assurance_carries_checked_cutoff_rows_and_keeps_bounded_replay() {
    use fmine_io::omf::json::{Json, parse};

    let mut f = Fixture::new("public-assurance", &[Model::Constant]);
    let registry = registry_path(&f.root, "synthetic");
    let documents = std::fs::read_to_string(&registry).unwrap();
    let documents = documents[documents.find("[[document]]").unwrap()..].replace(
        "[[document]]\n",
        "[[document]]\ndir = \"documents\"\n",
    );
    fmine_public::synthetic::write_issuer_workspace(&f.root).unwrap();
    let mut profile = std::fs::read_to_string(&registry).unwrap();
    profile.push_str(&documents);
    std::fs::write(&registry, profile).unwrap();
    let run = |args: &[&str]| Fixture::run(&f.root, args);
    let public = ["assure", "public", "--json"];
    let historical = ["assure", "public", "--through", "2030Q2", "--json"];
    let (code, original) = run(&public);
    assert_eq!(code, 0, "{original}");
    assert!(!original.contains("\"source_cutoffs\""));
    let bounded = run(&historical);
    assert_eq!(bounded.0, 0, "{}", bounded.1);

    let path = f.root.join("registries/cutoff_definitions/synthetic.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &f.definitions).unwrap();
    let (code, output) = run(&public);
    assert_eq!(code, 0, "{output}");
    let report = parse(output.as_bytes()).unwrap();
    let original = parse(original.as_bytes()).unwrap();
    assert_eq!(report.get("certificate"), original.get("certificate"));
    let appendix = report.get("payload").unwrap().get("source_cutoffs").unwrap();
    let inspection = parse(f.successful(&["--json"]).as_bytes()).unwrap();
    let inspected = inspection.get("payload").unwrap().get("checks").unwrap().get("cutoffs").unwrap();
    assert_eq!(appendix, inspected);
    let row = &appendix.get("rows").and_then(Json::as_array).unwrap()[0];
    assert_eq!(row.get("status").and_then(Json::as_str), Some("reproduced"));
    assert_eq!(
        row.get("result").unwrap().get("computed").and_then(Json::as_str),
        Some("2.000000")
    );
    assert_eq!(run(&public), (0, output.clone()));
    assert_eq!(run(&historical), bounded);
    let (code, markdown) = run(&["assure", "public", "--format", "markdown"]);
    assert_eq!(code, 0, "{markdown}");
    assert!(markdown.contains("## Source-bound published cut-offs"));
    assert!(markdown.contains("Mine.pdf"));
    std::fs::write(f.root.join("saved.json"), &output).unwrap();
    let (code, replay) = run(&["assure", "replay", "saved.json", "--json"]);
    assert_eq!(code, 0, "{replay}");
    assert!(replay.contains("\"matches\":true"));

    let audit = ["check", "citations", "saved.json", "--json"];
    let (code, checked) = run(&audit);
    assert_eq!(code, 0, "{checked}");
    let changed = output.replacen(r#""computed":"2.000000""#, r#""computed":"9.000000""#, 1);
    assert_ne!(output, changed);
    std::fs::write(f.root.join("changed.json"), &changed).unwrap();
    let (code, rejected) = run(&["check", "citations", "changed.json", "--json"]);
    assert_ne!(code, 0, "{rejected}");
    assert!(rejected.contains("FMINE-REF-508") && rejected.contains("source_cutoffs_mismatch"));
    let stream = format!("{}\n{}\n", output.trim(), changed.trim());
    std::fs::write(f.root.join("mixed.ndjson"), stream).unwrap();
    let (code, mixed) = run(&["check", "citations", "mixed.ndjson", "--ndjson", "--json"]);
    assert_ne!(code, 0, "{mixed}");
    assert!(mixed.contains("line[2]:$.payload.source_cutoffs"), "{mixed}");
    assert!(!mixed.contains("line[1]:$.payload.source_cutoffs"));
    std::fs::rename(&path, f.root.join("retained.toml")).unwrap();
    let (code, absent) = run(&audit);
    assert_ne!(code, 0, "{absent}");
    assert!(absent.contains("source_cutoffs_mismatch"));
    std::fs::write(&path, "unknown").unwrap();
    let (code, malformed) = run(&public);
    assert_eq!(code, 3, "{malformed}");
    assert!(malformed.contains("cutoff_definitions/synthetic.toml"));
    assert_eq!(run(&historical), bounded);
    std::fs::write(&path, &f.definitions).unwrap();

    let mut competing = f.entries[0].clone();
    competing.reader = "synthetic_reader_pending";
    competing.row = "A different location for the same quantity".into();
    f.entries.push(competing);
    f.write();
    let (code, pending) = run(&public);
    assert_eq!(code, 0, "{pending}");
    let pending = parse(pending.as_bytes()).unwrap();
    let rows = pending.get("payload").unwrap().get("source_cutoffs").unwrap()
        .get("rows").and_then(Json::as_array).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("status").and_then(Json::as_str), Some("refused"));
    assert_eq!(rows[0].get("claims"), Some(&Json::Null));
    let (code, stale) = run(&audit);
    assert_ne!(code, 0, "{stale}");
    assert!(stale.contains("source_cutoffs_mismatch"));

    let pdf = f.root.join("documents/Mine.pdf");
    std::fs::write(&pdf, b"altered document bytes").unwrap();
    let (code, changed) = run(&public);
    assert_eq!(code, 8, "{changed}");
    assert!(changed.contains("FMINE-REF-505") && changed.contains("Mine.pdf"));
    std::fs::rename(&pdf, f.root.join("documents/retained-altered.pdf")).unwrap();
    let (code, missing) = run(&public);
    assert_eq!(code, 5, "{missing}");
    assert!(missing.contains("FMINE-REF-506") && missing.contains("Mine.pdf"));
    assert_eq!(run(&historical), bounded);
}

#[test]
fn cutoff_cli_requires_selected_document_bytes_but_scopes_unrelated_documents() {
    let fixture = Fixture::new("bytes", &[Model::Constant]);
    assert!(!fixture.root.join("documents/Unrelated.pdf").exists());
    fixture.successful(&[]);
    std::fs::write(
        fixture.root.join("documents/Mine.pdf"),
        b"altered invented source",
    )
    .unwrap();
    let (exit, output) = fixture.invoke(&[]);
    assert_eq!(exit, 8, "{output}");
    assert!(output.contains("FMINE-REF-505"));
    assert!(output.contains("Mine.pdf"));
    let path = registry_path(&fixture.root, "synthetic");
    let registry = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        path,
        registry.replace(
            "corpus_dir = \"documents\"",
            "corpus_dir = \"missing_documents\"",
        ),
    )
    .unwrap();
    let (exit, output) = fixture.invoke(&[]);
    assert_eq!(exit, 5, "{output}");
    assert!(output.contains("FMINE-REF-506"));
    assert!(output.contains("Mine.pdf"));
}

#[test]
fn cutoff_cli_as_of_retains_population_and_refuses_unavailable_sources() {
    let fixture = Fixture::new("as-of", &[Model::Constant, Model::Tcm]);
    let (exit, output) = fixture.invoke(&["--as-of", "2025-02-28"]);
    assert_eq!(exit, 3, "{output}");
    assert!(output.contains("FMINE-REF-202"));
    assert!(output.contains("Mine.pdf"));
    let admitted = fixture.successful(&["--as-of", "2025-03-01"]);
    assert!(admitted.contains("\"as_of\":\"2025-03-01\""));
    assert!(cutoff_row(&admitted, "constant_cutoff").contains("\"status\":\"reproduced\""));
    assert!(cutoff_row(&admitted, "tcm_cutoff").contains("\"status\":\"reproduced\""));
    let (exit, _) = fixture.invoke(&["--as-of", "2025-02-30"]);
    assert_ne!(exit, 0);
}

#[test]
fn cutoff_cli_as_of_requires_a_date_and_pdf_definitions() {
    let fixture = Fixture::new("invalid-cut", &[Model::Constant]);
    let (exit, output) = fixture.invoke(&["--as-of", "2025-03-01T00:00:00Z"]);
    assert_eq!(exit, 2, "{output}");
    assert!(
        output.contains("check tables --as-of requires --definitions and YYYY-MM-DD"),
        "{output}"
    );
    let (exit, output) = Fixture::run(&fixture.root, &["check", "tables", "--as-of", "2025-03-01", "--json"]);
    assert_eq!(exit, 2, "{output}");
    assert!(output.contains("--definitions"), "{output}");
    let (exit, output) = fixture.invoke(&["--through", "2024Q4", "--as-of", "2025-03-01"]);
    assert_eq!(exit, 2, "{output}");
    assert!(
        output
            .contains("--definitions selects PDF identities; --through selects workbook releases"),
        "{output}"
    );
}

#[test]
fn cutoff_cli_keeps_single_reader_and_missing_inputs_as_refused_rows() {
    let mut fixture = Fixture::new("pending", &[Model::Constant, Model::Tcm]);
    fixture
        .entries
        .retain(|e| !(e.quantity == "constant_cutoff_cost" && e.reader == "synthetic_reader_b"));
    fixture.write();
    let pending = fixture.successful(&[]);
    assert_row_refused(
        &pending,
        "constant_cutoff",
        "no agreed reading for quantity constant_cutoff_cost",
    );
    assert!(pending.contains("\"pending_readings\":[{\"locator\":\"Mine.pdf:p2:Invented cut-off assumptions:constant_cutoff_cost/Declared\""));
    assert!(cutoff_row(&pending, "tcm_cutoff").contains("\"status\":\"reproduced\""));
    fixture
        .entries
        .retain(|e| e.quantity != "constant_cutoff_cost");
    fixture.write();
    let missing = fixture.successful(&[]);
    assert_row_refused(
        &missing,
        "constant_cutoff",
        "no agreed reading for quantity constant_cutoff_cost",
    );
    assert!(missing.contains("\"pending_readings\":[]"));
    assert_ne!(pending, missing);
}

#[test]
fn cutoff_cli_cannot_scope_away_a_conflicting_readers_quantity() {
    for (tag, change_quantity) in [("disagree-value", false), ("disagree-key", true)] {
        let mut fixture = Fixture::new(tag, &[Model::Constant]);
        let entry = fixture
            .entries
            .iter_mut()
            .find(|e| e.quantity == "constant_cutoff_cost" && e.reader == "synthetic_reader_b")
            .unwrap();
        if change_quantity {
            entry.quantity = "unselected_cost".into();
        } else {
            entry.token = "101.0".into();
        }
        fixture.write();
        let (exit, output) = fixture.invoke(&[]);
        assert_eq!(exit, 3, "{output}");
        assert!(output.contains("FMINE-REF-202"));
        assert!(output.contains("readers disagree"));
        assert!(output.contains("constant_cutoff_cost"));
    }
}

#[test]
fn cutoff_cli_refuses_unit_basis_period_and_range_substitutions() {
    let unit_or_basis = "unit or basis differs from the explicit declaration";
    for (mutation, expected) in [
        ("unit", unit_or_basis),
        ("basis", unit_or_basis),
        (
            "period",
            "no agreed reading for quantity constant_cutoff_cost in effective_2024_12_31",
        ),
        ("range", "printed point"),
    ] {
        let mut fixture = Fixture::new(mutation, &[Model::Constant]);
        fixture.change("constant_cutoff_cost", |e| match mutation {
            "unit" => e.unit = "usd_per_short_ton".into(),
            "basis" => e.basis = "attributable;wet;reserve;gold".into(),
            "period" => e.period = "effective_2023_12_31".into(),
            "range" => e.token = "99.0 - 101.0".into(),
            _ => unreachable!(),
        });
        let output = fixture.successful(&[]);
        assert_row_refused(&output, "constant_cutoff", expected);
    }
}

#[test]
fn cutoff_cli_rejects_duplicate_missing_and_literal_definition_inputs() {
    for mutation in ["duplicate", "missing", "literal"] {
        let mut fixture = Fixture::new(mutation, &[Model::Constant]);
        fixture.definitions = match mutation {
            "duplicate" => fixture.definitions.replace(
                "quantity = \"constant_cutoff_cost\"",
                "quantity = \"constant_cutoff_gold_price\"",
            ),
            "missing" => fixture
                .definitions
                .replace("role = \"recovery\"", "role = \"recovery_intercept\""),
            "literal" => fixture.definitions.replace(
                "unit = \"g_per_t\"",
                "unit = \"g_per_t\"\npublished = \"2.00\"",
            ),
            _ => unreachable!(),
        };
        fixture.write();
        let (exit, output) = fixture.invoke(&[]);
        assert_eq!(exit, 3, "{output}");
        assert!(output.contains("FMINE-REF-202"));
    }
}

#[test]
fn cutoff_cli_retains_conflicting_published_value_and_moves_digest_on_source_change() {
    let mut fixture = Fixture::new("conflict", &[Model::Constant]);
    let before = fixture.successful(&[]);
    fixture.change("constant_cutoff_cost", |e| e.token = "200.0".into());
    let changed = fixture.successful(&[]);
    let row = cutoff_row(&changed, "constant_cutoff");
    assert!(row.contains("\"status\":\"conflict\""), "{row}");
    assert!(row.contains("\"published\":\"2/1\",\"computed\":\"4/1\""));
    assert!(row.contains("\"token\":\"2.00\""));
    assert!(row.contains("\"token\":\"200.0\""));
    assert_ne!(cutoff_report(&before), cutoff_report(&changed));
}

#[test]
fn cutoff_cli_order_is_canonical_and_declared_scope_does_not_read_unused_values() {
    let mut fixture = Fixture::new("order", &[Model::Constant]);
    let before = fixture.successful(&[]);
    fixture.entries.reverse();
    fixture.write();
    assert_eq!(before, fixture.successful(&[]));
    let mut blocks = fixture.definitions.split("[[cutoff_input]]");
    let prefix = blocks.next().unwrap().to_string();
    let mut inputs: Vec<_> = blocks.map(str::to_owned).collect();
    inputs.reverse();
    fixture.definitions = prefix
        + &inputs
            .iter()
            .map(|b| format!("[[cutoff_input]]{b}"))
            .collect::<String>();
    fixture.write();
    let reordered = fixture.successful(&[]);
    assert_eq!(cutoff_report(&before), cutoff_report(&reordered));
    assert_ne!(
        before, reordered,
        "literal definitions digest retains file changes"
    );
    let mut unrelated = fixture.entries[0].clone();
    unrelated.quantity = "unselected_assumption".into();
    unrelated.row = "unselected_assumption".into();
    unrelated.token = "777.0".into();
    fixture.entries.push(unrelated);
    fixture.write();
    assert_eq!(
        reordered,
        fixture.successful(&[]),
        "one unrelated reader cannot contaminate declared quantities"
    );
}

#[test]
fn cutoff_cli_claim_ids_reconstruct_and_derived_parents_preserve_every_source() {
    let fixture = Fixture::new("claim-ancestry", &[Model::Constant]);
    let output = fixture.successful(&[]);
    let (inputs, derived) = claim_objects(cutoff_row(&output, "constant_cutoff"));
    assert_eq!(inputs.len(), 4);
    let mut parent_ids = Vec::new();
    let mut source_anchors = Vec::new();
    for input in inputs {
        assert_canonical_id(input);
        assert!(input.contains("\"parents\":[]"));
        parent_ids.push(format!("\"{}\"", string_field(input, "claim_id")));
        let anchor = object(input.split_once("\"anchors\":[").unwrap().1, "{");
        assert_eq!(string_field(anchor, "artifact_path"), "documents/Mine.pdf");
        assert_eq!(
            string_field(anchor, "artifact_sha256"),
            sha256(DOCUMENT).to_hex()
        );
        assert_eq!(
            string_field(anchor, "locator"),
            format!(
                "Mine.pdf:p2:Invented cut-off assumptions:{}/Declared",
                string_field(input, "quantity")
            ),
        );
        source_anchors.push(anchor);
    }
    assert_canonical_id(derived);
    parent_ids.sort();
    assert!(parent_ids.windows(2).all(|pair| pair[0] != pair[1]));
    source_anchors.sort();
    source_anchors.dedup();
    assert_eq!(source_anchors.len(), 4);
    assert!(derived.contains(&format!("\"parents\":[{}]", parent_ids.join(","))));
    assert!(derived.contains(&format!("\"anchors\":[{}]", source_anchors.join(","))));
    assert!(derived.contains("\"metric_key\":\"cutoff.reproduction\""));
    assert!(derived.contains("\"computed\":\"2/1\""));
}

#[test]
fn cutoff_cli_precision_changes_source_and_derived_identity_without_changing_point() {
    let mut fixture = Fixture::new("precision-identity", &[Model::Constant]);
    let before = fixture.successful(&[]);
    fixture.change("constant_cutoff_cost", |e| e.token = "100.00".into());
    let after = fixture.successful(&[]);
    let (old_inputs, old_derived) = claim_objects(cutoff_row(&before, "constant_cutoff"));
    let (new_inputs, new_derived) = claim_objects(cutoff_row(&after, "constant_cutoff"));
    let old_cost = old_inputs
        .into_iter()
        .find(|c| string_field(c, "role") == "cost")
        .unwrap();
    let new_cost = new_inputs
        .into_iter()
        .find(|c| string_field(c, "role") == "cost")
        .unwrap();
    assert_eq!(string_field(old_cost, "printed"), "100/1");
    assert_eq!(string_field(new_cost, "printed"), "100/1");
    assert_eq!(string_field(old_cost, "half_step"), "1/20");
    assert_eq!(string_field(new_cost, "half_step"), "1/200");
    assert_ne!(
        string_field(old_cost, "claim_id"),
        string_field(new_cost, "claim_id")
    );
    assert_ne!(
        string_field(old_derived, "claim_id"),
        string_field(new_derived, "claim_id")
    );
    assert!(old_derived.contains("\"computed\":\"2/1\""));
    assert!(new_derived.contains("\"computed\":\"2/1\""));
    assert_canonical_id(new_cost);
    assert_canonical_id(new_derived);
    assert_ne!(cutoff_report(&before), cutoff_report(&after));
}

#[test]
fn cutoff_cli_combines_separate_cost_revenue_and_per_ounce_source_claims() {
    let mut fixture = Fixture::new("cost-deductions", &[Model::Constant]);
    for (role, quantity, token, unit) in [
        ("cost", "additional_cost", "50.0", "usd_per_t"),
        ("revenue_deduction", "royalty_percent", "10.0", "percent"),
        ("ounce_deduction", "ounce_fee", "31.1034768", "usd_per_oz"),
    ] {
        write!(fixture.definitions,
            "\n[[cutoff_input]]\ncutoff = \"constant_cutoff\"\nrole = \"{role}\"\nquantity = \"{quantity}\"\n").unwrap();
        for reader in ["synthetic_reader_a", "synthetic_reader_b"] {
            fixture.entries.push(Entry {
                quantity: quantity.into(),
                row: quantity.into(),
                token: token.into(),
                unit: unit.into(),
                basis: BASIS.into(),
                period: PERIOD.into(),
                reader,
            });
        }
    }
    fixture.change("constant_cutoff_published", |e| e.token = "3.37".into());
    let output = fixture.successful(&[]);
    let row = cutoff_row(&output, "constant_cutoff");
    // Net price is (0.90 - 0.01)*3110.34768; total cost 150 and recovery 0.5 give 300/89.
    assert!(row.contains("\"status\":\"reproduced\""), "{row}");
    assert!(row.contains("\"computed\":\"300/89\""), "{row}");
    let (inputs, derived) = claim_objects(row);
    assert_eq!(inputs.len(), 7);
    for quantity in ["additional_cost", "royalty_percent", "ounce_fee"] {
        assert!(
            inputs
                .iter()
                .any(|c| string_field(c, "quantity") == quantity)
        );
    }
    assert_canonical_id(derived);
}

#[test]
fn cutoff_cli_converts_explicit_short_ton_costs_and_preserves_the_raw_claims() {
    let mut fixture = Fixture::new("mixed-cost-units", &[Model::Constant]);
    fixture.definitions.push_str(
        "\n[[cutoff_input]]\ncutoff = \"constant_cutoff\"\nrole = \"cost_per_short_ton\"\nquantity = \"short_ton_cost\"\n",
    );
    for reader in ["synthetic_reader_a", "synthetic_reader_b"] {
        fixture.entries.push(Entry {
            quantity: "short_ton_cost".into(),
            row: "Printed US$/st cost".into(),
            token: "45.359237".into(),
            unit: "usd_per_short_ton".into(),
            basis: BASIS.into(),
            period: PERIOD.into(),
            reader,
        });
    }
    fixture.change("constant_cutoff_published", |e| e.token = "3.00".into());
    let output = fixture.successful(&[]);
    let row = cutoff_row(&output, "constant_cutoff");
    // Independently recomputed with Fraction: divide both short-ton cost bounds
    // by 0.90718474, then add the metric cost bounds and divide by recovery.
    assert!(
        row.contains(
            r#""computed":"3/1","low":"136032351263/45404596237","high":"136123070737/45313877763""#
        ),
        "{row}"
    );
    let (inputs, derived) = claim_objects(row);
    assert_eq!(inputs.len(), 5);
    let cost = inputs
        .iter()
        .find(|c| string_field(c, "quantity") == "short_ton_cost")
        .unwrap();
    assert!(cost.contains(r#""role":"cost_per_short_ton""#), "{cost}");
    assert!(
        cost.contains(r#""printed":"45359237/1000000","half_step":"1/2000000""#),
        "{cost}"
    );
    // FACT: Locator::fmt escapes slashes inside a PDF row label (bd-plx1.1).
    let locator = "Mine.pdf:p2:Invented cut-off assumptions:Printed US$%2Fst cost/Declared";
    assert_eq!(string_field(cost, "locator"), locator);
    assert!(derived.contains(string_field(cost, "claim_id")));
    assert_canonical_id(cost);
    assert_canonical_id(derived);

    fixture.change("short_ton_cost", |e| e.unit = "usd_per_t".into());
    let output = fixture.successful(&[]);
    let row = cutoff_row(&output, "constant_cutoff");
    assert!(row.contains(r#""status":"refused""#), "{row}");
    assert!(row.contains(r#""claims":null"#), "{row}");
    assert!(
        row.contains(&format!("{locator}: unit or basis differs")),
        "{row}"
    );

    // A declaration can consist entirely of short-ton costs.
    fixture.definitions = fixture.definitions
        .replace("[[cutoff_input]]\ncutoff = \"constant_cutoff\"\nrole = \"cost\"\nquantity = \"constant_cutoff_cost\"\n", "");
    fixture.change("short_ton_cost", |e| e.unit = "usd_per_short_ton".into());
    fixture.change("constant_cutoff_published", |e| e.token = "1.00".into());
    let output = fixture.successful(&[]);
    let row = cutoff_row(&output, "constant_cutoff");
    assert!(
        row.contains(r#""published":"1/1","computed":"1/1""#),
        "{row}"
    );
}

#[test]
fn cutoff_cli_replays_a_signed_recovery_coefficient_with_its_printed_sign() {
    fn result(row: &str) -> &str {
        object(row.split_once("\"result\":").unwrap().1, "{")
    }
    let mut fixture = Fixture::new("signed-recovery-coefficient", &[Model::Tcm]);
    let magnitude = fixture.successful(&[]);
    let magnitude_row = cutoff_row(&magnitude, "tcm_cutoff");
    fixture.definitions = fixture.definitions.replace(
        "role = \"recovery_slope\"",
        "role = \"recovery_coefficient\"",
    );
    fixture.change("tcm_cutoff_recovery_slope", |e| e.token = "-2.00".into());
    let output = fixture.successful(&[]);
    let row = cutoff_row(&output, "tcm_cutoff");
    assert_eq!(result(row), result(magnitude_row), "{row}");
    let (inputs, derived) = claim_objects(row);
    let coefficient = inputs
        .iter()
        .find(|source| string_field(source, "role") == "recovery_coefficient")
        .unwrap();
    assert!(coefficient.contains(r#""printed":"-2/1","half_step":"1/200""#));
    assert!(row.contains(r#""token":"-2.00""#));
    assert!(derived.contains(string_field(coefficient, "claim_id")));
    assert_canonical_id(coefficient);
    assert_canonical_id(derived);

    fixture.change("tcm_cutoff_recovery_slope", |e| e.token = "2.00".into());
    let output = fixture.successful(&[]);
    let row = cutoff_row(&output, "tcm_cutoff");
    assert!(row.contains(r#""status":"refused""#), "{row}");
    assert!(row.contains(r#""claims":null"#), "{row}");

    fixture.definitions.push_str(
        "\n[[cutoff_input]]\ncutoff = \"tcm_cutoff\"\nrole = \"recovery_slope\"\nquantity = \"second_slope\"\n",
    );
    fixture.write();
    let (exit, rejected) = fixture.invoke(&[]);
    assert_ne!(exit, 0, "{rejected}");
    assert!(
        rejected.contains("recovery roles must exactly match"),
        "{rejected}"
    );
}
