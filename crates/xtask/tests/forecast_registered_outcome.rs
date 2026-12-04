//! Source-bound forecast admissions through registered XLSX bytes and the durable CLI journal.
//! Every issuer, workbook, publication and clock below is invented test evidence, not a real filing.

#![cfg(test)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_calib::record::{parse_hex32, parse_utc};
use fmine_claim::forecast_journal::Entry;
use fmine_cli::forecast_journal::{Command, execute_with_clock};
use fmine_cli::{CliCommand, Envelope, parse_args};
use fmine_core::hash::{Digest32, sha256};
use fmine_core::id::{ObjectId, PrefixKind};
use fmine_io::forecast::Journal as DurableJournal;
use fmine_io::xlsx::{MinimalCell, MinimalSheet, MinimalStyles, build_minimal_xlsx_styled};
use fmine_public::key::{KeyedCell, PublicValue, StatusKind};
use fmine_public::sources::{load_issuer_profile, registry_path};
use fmine_registry::toml_subset::{TomlValue, parse_subset};
use fmine_runtime::{ClockError, WallClock};

const ISSUER: &str = "example";
const JOURNAL: &str = "forecast.journal";
const COHORT: &str = "registered-site";
const AVAILABLE: &str = "2031-02-16T00:00:00Z";
const CUT: &str = "2031-02-17T00:00:00Z";
static NEXT: AtomicU64 = AtomicU64::new(0);

#[path = "../testdata/forecast_saved_comparison.rs"]
mod comparison;
#[path = "../testdata/forecast_cumulative_outcomes.rs"]
mod cumulative;
#[path = "../testdata/forecast_physical_outcomes.rs"]
mod physical;

struct FixedClock(i64);

impl WallClock for FixedClock {
    fn now_ns(&self) -> Result<i64, ClockError> {
        Ok(self.0)
    }
}

struct NeverClock;

impl WallClock for NeverClock {
    fn now_ns(&self) -> Result<i64, ClockError> {
        panic!("reading a persisted assessment must not sample a clock")
    }
}

fn ns(value: &str) -> i64 {
    parse_utc(value)
        .unwrap()
        .checked_mul(1_000_000_000)
        .unwrap()
}

fn string_field<'a>(json: &'a str, name: &str) -> &'a str {
    json.split_once(&format!("\"{name}\":\""))
        .unwrap_or_else(|| panic!("missing {name}: {json}"))
        .1
        .split('"')
        .next()
        .unwrap()
}

fn digest_field(json: &str, name: &str) -> Digest32 {
    Digest32(parse_hex32(string_field(json, name)).unwrap())
}

fn assessment(json: &str) -> &str {
    json.split_once("\"assessment\":")
        .unwrap()
        .1
        .split_once(",\"checkpoints\":")
        .unwrap()
        .0
}

fn sheet(name: &str, months: &str, production: &str, cost: &str, end: &str) -> MinimalSheet {
    let text = |value: &str| MinimalCell::Text(value.into());
    let number = |value: &str| MinimalCell::Styled {
        raw: value.into(),
        xf: 0,
    };
    MinimalSheet {
        name: name.into(),
        hidden: false,
        cells: vec![
            (
                "A3".into(),
                text(&format!("For the {months} months ended {end},")),
            ),
            ("B3".into(), number("2030")),
            ("A5".into(), text("Site A (60%)")),
            ("B4".into(), text("Gold produced (000s oz 100%)")),
            ("B5".into(), number(production)),
            ("C4".into(), text("Gold produced (000s oz attributable)")),
            ("C5".into(), number("240.4")),
            ("D4".into(), text(cost)),
            ("D5".into(), number("1000.4")),
            ("E4".into(), text("Copper produced (kt 100%)")),
            (
                "E5".into(),
                number(if months == "twelve" { "40.4" } else { "10.4" }),
            ),
            ("F4".into(), text("Copper produced (kt attributable)")),
            (
                "F5".into(),
                number(if months == "twelve" { "24.4" } else { "6.4" }),
            ),
        ],
    }
}

fn workbook(root: &Path, release: &str, published: Option<&str>) -> Digest32 {
    workbook_with_labels(
        root,
        release,
        published,
        "All-in sustaining costs ($/oz)",
        "December 31",
    )
}

fn workbook_with_labels(
    root: &Path,
    release: &str,
    published: Option<&str>,
    cost: &str,
    end: &str,
) -> Digest32 {
    let bytes = build_minimal_xlsx_styled(
        &[
            sheet("YTD", "twelve", "400.4", cost, end),
            sheet("QTD", "three", "100.4", cost, end),
        ],
        Some(&MinimalStyles {
            num_fmts: vec![],
            xfs: vec![1],
        }),
    );
    let digest = sha256(&bytes);
    let file = format!("{release}.xlsx");
    fs::write(root.join("corpus").join(&file), &bytes).unwrap();
    let date = published.map_or_else(String::new, |date| {
        format!(
            "published_at = \"{date}\"\npublished_at_basis = \"FACT: invented publication fixture\"\n"
        )
    });
    fs::write(
        registry_path(root, ISSUER),
        format!(
            "schema = \"fmine.sources.v1\"\nissuer = \"{ISSUER}\"\ncorpus_dir = \"corpus\"\nretrieved_utc = \"2031-03-01T00:00:00Z\"\nurl_prefix = \"https://example.invalid/\"\n\n[[subject]]\nname = \"Site A\"\n\n[[source]]\nfile = \"{file}\"\nkind = \"mine_stats\"\nquarter = \"{release}\"\npath = \"{file}\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\n{date}",
            bytes.len(), digest.to_hex()
        ),
    )
    .unwrap();
    digest
}

struct Fixture {
    root: PathBuf,
    head: Digest32,
    source_digest: Digest32,
}

impl Fixture {
    fn new(metric: &str, ownership: &str, period: &str, lo: i64, hi: i64) -> Self {
        Self::with_vintages(metric, ownership, period, lo, hi, None)
    }

    fn with_vintages(
        metric: &str,
        ownership: &str,
        period: &str,
        lo: i64,
        hi: i64,
        vintages: Option<&str>,
    ) -> Self {
        Self::with_payload(
            metric,
            ownership,
            period,
            &format!("kind = \"interval\"\nlo = \"{lo}\"\nhi = \"{hi}\"\nnominal = \"0.8\""),
            vintages,
        )
    }

    fn with_payload(
        metric: &str,
        ownership: &str,
        period: &str,
        payload: &str,
        vintages: Option<&str>,
    ) -> Self {
        Self::with_payload_and_clock_skew(metric, ownership, period, payload, vintages, 0)
    }

    fn with_payload_and_clock_skew(
        metric: &str,
        ownership: &str,
        period: &str,
        payload: &str,
        vintages: Option<&str>,
        clock_skew_ns: u64,
    ) -> Self {
        let root = std::env::temp_dir().join(format!(
            "fmine-registered-outcome-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        for directory in ["corpus", "registries/sources"] {
            fs::create_dir_all(root.join(directory)).unwrap();
        }
        let source_digest = workbook_with_labels(
            &root,
            "2030Q4",
            Some("2031-02-15"),
            match metric {
                "tcc_usd_per_oz" => "Total cash costs ($/oz)",
                "c1_usd_per_lb" => "C1 cash costs ($/lb)",
                "aisc_usd_per_lb" => "All-in sustaining costs ($/lb)",
                _ => "All-in sustaining costs ($/oz)",
            },
            "December 31",
        );
        let mut fixture = Self {
            root,
            head: Digest32::default(),
            source_digest,
        };
        fixture.ok(
            Command::Init {
                journal: JOURNAL.into(),
                cell_id: "invented-source-test".into(),
                clock_skew_ns,
            },
            ns("2030-01-01T00:00:00Z"),
        );
        let deadline = match &period[4..] {
            "H1" => "2030-06-30T23:59:59Z",
            "9M" => "2030-09-30T23:59:59Z",
            _ => "2030-12-31T23:59:59Z",
        };
        let forecast = fixture.request(
            "register.toml",
            &format!(
                "[[forecast]]\nid = \"one\"\nmodel_key = \"invented-fixed-target\"\noutcome_due = \"{deadline}\"\n{payload}\n"
            ),
        );
        fixture.ok(
            Command::Register {
                journal: JOURNAL.into(),
                head: fixture.head,
                request: forecast,
            },
            ns("2030-01-02T00:00:00Z"),
        );
        let vintages = vintages.map_or_else(String::new, |value| {
            format!("public_vintages = \"{value}\"\n")
        });
        let freeze = fixture.request(
            "freeze.toml",
            &format!(
                "[[cohort]]\nname = \"{COHORT}\"\nmembers = \"one\"\nresolution_rule = \"registered-public-cell\"\neligible_sources = \"{ISSUER}\"\npublic_issuer = \"{ISSUER}\"\npublic_metric = \"{metric}\"\npublic_period = \"{period}\"\npublic_ownership = \"{ownership}\"\npublic_members = \"one=Site A\"\n{vintages}"
            ),
        );
        fixture.ok(
            Command::Freeze {
                journal: JOURNAL.into(),
                head: fixture.head,
                request: freeze,
            },
            ns("2030-01-03T00:00:00Z"),
        );
        fixture
    }

    fn annual(ownership: &str) -> Self {
        Self::new("production_koz", ownership, "2030FY", 350, 450)
    }

    fn request(&self, name: &str, text: &str) -> PathBuf {
        let path = self.root.join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn bytes(&self) -> Vec<u8> {
        fs::read(self.root.join(JOURNAL)).unwrap()
    }

    fn ok(&mut self, command: Command, at: i64) -> Envelope {
        let envelope = execute_with_clock(&command, &self.root, &FixedClock(at));
        assert_eq!(envelope.exit_code, 0, "{envelope:?}");
        self.head = digest_field(&envelope.payload_json, "head");
        envelope
    }

    fn resolve(&self) -> Command {
        Command::Resolve {
            journal: JOURNAL.into(),
            head: self.head,
            cohort: COHORT.into(),
            forecast: "one".into(),
        }
    }

    fn refuse(&self, command: &Command, at: i64, code: &str) {
        let before = self.bytes();
        let envelope = execute_with_clock(command, &self.root, &FixedClock(at));
        assert_ne!(envelope.exit_code, 0, "{envelope:?}");
        let refusal = envelope.refusal.unwrap();
        assert_eq!(refusal.code, code, "{refusal:?}");
        assert_eq!(self.bytes(), before, "refusal must not append any bytes");
        let journal = DurableJournal::open_read(&self.root.join(JOURNAL), Some(self.head));
        assert!(journal.is_ok(), "original head must still verify");
    }

    fn source_claim(&self, locator: &str) -> KeyedCell {
        let profile = load_issuer_profile(&self.root, ISSUER).unwrap();
        fmine_public::key::mine_stats::load_claims(&profile, &self.root)
            .unwrap()
            .claims
            .into_iter()
            .find(|cell| cell.locator == locator)
            .unwrap()
    }

    fn replace_workbook(&mut self, sheets: &[MinimalSheet]) {
        self.replace_styled_workbook(
            sheets,
            &MinimalStyles {
                num_fmts: vec![],
                xfs: vec![1],
            },
        );
    }

    fn replace_styled_workbook(&mut self, sheets: &[MinimalSheet], styles: &MinimalStyles) {
        let path = self.root.join("corpus/2030Q4.xlsx");
        let old_size = fs::metadata(&path).unwrap().len();
        let bytes = build_minimal_xlsx_styled(sheets, Some(styles));
        let digest = sha256(&bytes);
        fs::write(path, &bytes).unwrap();
        let registry = registry_path(&self.root, ISSUER);
        let text = fs::read_to_string(&registry)
            .unwrap()
            .replace(
                &format!("bytes = {old_size}\n"),
                &format!("bytes = {}\n", bytes.len()),
            )
            .replace(&self.source_digest.to_hex(), &digest.to_hex());
        fs::write(registry, text).unwrap();
        self.source_digest = digest;
    }
}

fn register_subject_status(fixture: &Fixture, kind: &str, dates: &str) -> Digest32 {
    let path = registry_path(&fixture.root, ISSUER);
    let mut registry = fs::read_to_string(&path).unwrap();
    registry.push_str(&format!(
        "\n[[subject_status]]\nsubject = \"Site A\"\nstatus = \"{kind}\"\n{dates}\nevidence = \"FACT: invented status evidence\"\n"
    ));
    fs::write(path, &registry).unwrap();
    sha256(registry.as_bytes())
}

fn status_fixture(token: Option<&str>, kind: &str, dates: &str) -> Fixture {
    let mut fixture = Fixture::with_vintages(
        "production_koz",
        "100%",
        "2030FY",
        350,
        450,
        Some("registered_comparatives"),
    );
    let mut annual = sheet(
        "YTD",
        "twelve",
        "400.4",
        "All-in sustaining costs ($/oz)",
        "December 31",
    );
    if let Some(token) = token {
        annual
            .cells
            .iter_mut()
            .find(|(cell, _)| cell == "B5")
            .unwrap()
            .1 = if matches!(token, "—" | "n/a") {
            MinimalCell::Text(token.into())
        } else {
            MinimalCell::Styled {
                raw: token.into(),
                xf: 0,
            }
        };
    } else {
        annual.cells.retain(|(cell, _)| cell != "B5");
    }
    fixture.replace_workbook(&[annual]);
    register_subject_status(&fixture, kind, dates);
    fixture
}

fn registered_missing_receipt(fixture: &Fixture) -> String {
    let journal =
        DurableJournal::open_read(&fixture.root.join(JOURNAL), Some(fixture.head)).unwrap();
    journal
        .records()
        .iter()
        .find_map(|record| match &record.entry {
            Entry::Operation(text) if text.contains("[[registered_missing]]") => Some(text.clone()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn original_registered_cells_resolve_exact_printed_values_and_reopen_their_assessments() {
    for (metric, ownership, period, locator, printed, lo, hi) in [
        (
            "production_koz",
            "100%",
            "2030FY",
            "2030Q4.xlsx:YTD!B5",
            400,
            350,
            450,
        ),
        (
            "production_koz",
            "attributable:3/5",
            "2030FY",
            "2030Q4.xlsx:YTD!C5",
            240,
            200,
            300,
        ),
        (
            "production_koz",
            "100%",
            "2030Q4",
            "2030Q4.xlsx:QTD!B5",
            100,
            90,
            110,
        ),
        (
            "production_kt",
            "100%",
            "2030FY",
            "2030Q4.xlsx:YTD!E5",
            40,
            30,
            50,
        ),
        (
            "production_kt",
            "attributable:3/5",
            "2030FY",
            "2030Q4.xlsx:YTD!F5",
            24,
            20,
            30,
        ),
        (
            "production_kt",
            "100%",
            "2030Q4",
            "2030Q4.xlsx:QTD!E5",
            10,
            9,
            11,
        ),
        (
            "aisc_usd_per_oz",
            "attributable:3/5",
            "2030FY",
            "2030Q4.xlsx:YTD!D5",
            1000,
            900,
            1100,
        ),
        (
            "tcc_usd_per_oz",
            "attributable:3/5",
            "2030FY",
            "2030Q4.xlsx:YTD!D5",
            1000,
            900,
            1100,
        ),
        (
            "tcc_usd_per_oz",
            "attributable:3/5",
            "2030Q4",
            "2030Q4.xlsx:QTD!D5",
            1000,
            900,
            1100,
        ),
        (
            "c1_usd_per_lb",
            "attributable:3/5",
            "2030FY",
            "2030Q4.xlsx:YTD!D5",
            1000,
            900,
            1100,
        ),
        (
            "c1_usd_per_lb",
            "attributable:3/5",
            "2030Q4",
            "2030Q4.xlsx:QTD!D5",
            1000,
            900,
            1100,
        ),
        (
            "aisc_usd_per_lb",
            "attributable:3/5",
            "2030FY",
            "2030Q4.xlsx:YTD!D5",
            1000,
            900,
            1100,
        ),
        (
            "aisc_usd_per_lb",
            "attributable:3/5",
            "2030Q4",
            "2030Q4.xlsx:QTD!D5",
            1000,
            900,
            1100,
        ),
    ] {
        let mut fixture = Fixture::new(metric, ownership, period, lo, hi);
        let source = fixture.source_claim(locator);
        assert!(
            source
                .to_json()
                .contains(&format!("\"stored\":\"{printed}.4\""))
        );
        let envelope = fixture.ok(fixture.resolve(), ns(AVAILABLE));
        let json = envelope.to_json();
        for expected in [
            "\"n_outcomes\":1".to_string(),
            "\"operation_version_counts\":{\"legacy_v1\":0,\"v2\":1,\"v3\":2}".to_string(),
            format!("\"source_claim_id\":\"{}\"", source.claim.claim_id),
            format!("\"exact_value\":{{\"numerator\":\"{printed}\",\"denominator\":\"1\"}}"),
            "\"published_at\":\"2031-02-15\"".to_string(),
            "\"source_bytes_reverified_on_replay\":false".to_string(),
            "\"external_time_proof\":\"not_verified\"".to_string(),
        ] {
            assert!(json.contains(&expected), "missing {expected}: {json}");
        }
        assert!(
            envelope
                .rendered_markdown
                .as_deref()
                .unwrap()
                .contains(&format!("| one | {printed}/1 |"))
        );
        let persisted =
            DurableJournal::open_read(&fixture.root.join(JOURNAL), Some(fixture.head)).unwrap();
        let operation = persisted
            .records()
            .iter()
            .find_map(|record| {
                if let Entry::Operation(text) = &record.entry {
                    let doc = parse_subset(text).unwrap();
                    doc.rows
                        .into_iter()
                        .find(|row| row.table == "registered_outcome")
                } else {
                    None
                }
            })
            .unwrap();
        for (field, expected) in [
            ("value", printed.to_string()),
            ("claim_id", source.claim.claim_id.to_string()),
            ("sha256", fixture.source_digest.to_hex()),
            ("locator", locator.to_string()),
            ("available_at", AVAILABLE.to_string()),
        ] {
            assert_eq!(
                operation.get(field).map(|field| &field.value),
                Some(&TomlValue::Str(expected))
            );
        }
        drop(persisted);
        let assessed = fixture.ok(
            Command::Assess {
                journal: JOURNAL.into(),
                head: fixture.head,
                cohort: COHORT.into(),
                as_of: CUT.into(),
                selector: "first-published".into(),
                expected_digest: None,
            },
            ns(CUT),
        );
        assert!(
            assessed
                .payload_json
                .contains("\"operation_version_counts\":{\"legacy_v1\":0,\"v2\":2,\"v3\":2}")
        );
        let expected = assessment(&assessed.payload_json);
        assert!(expected.contains("\"n_members\":1,\"n_resolved\":1,\"n_unresolved\":0"));
        assert!(expected.contains(&format!("\"status\":\"resolved\",\"value\":{printed},")));
        assert!(expected.contains(&format!("\"observed_mean\":{},", hi - lo)));
        assert!(expected.contains(locator));
        assert!(expected.contains(&source.claim.claim_id.to_string()));
        if metric == "production_kt" {
            assert_eq!(source.key.unit, "kt");
            assert_eq!(
                source.claim.additivity,
                fmine_claim::AdditivityClass::ExtensiveAdditive
            );
            assert!(source.key.line.label.starts_with("summary:cu_prod_"));
            assert!(!expected.contains("summary:au_prod_"));
        }
        if matches!(metric, "c1_usd_per_lb" | "aisc_usd_per_lb") {
            assert_eq!(source.key.unit, "usd_per_lb");
            assert_eq!(source.key.line.label, format!("summary:{metric}"));
            assert_eq!(
                source.claim.additivity,
                fmine_claim::AdditivityClass::IntensiveWeighted
            );
            assert_eq!(
                source.key.ownership_basis,
                fmine_public::key::OwnershipBasis::Attributable {
                    num: 3,
                    den: 5,
                    source: fmine_public::key::ShareSource::Printed,
                }
            );
            assert_eq!(source.printed_basis, source.key.ownership_basis);
        }
        let saved = digest_field(expected, "digest");
        let before = fixture.bytes();
        fs::rename(
            fixture.root.join("corpus/2030Q4.xlsx"),
            fixture.root.join("corpus/2030Q4.xlsx.saved"),
        )
        .unwrap();
        let reopened = execute_with_clock(
            &Command::Report {
                journal: JOURNAL.into(),
                head: Some(fixture.head),
                assessment: saved,
                provenance: None,
                timestamp: None,
            },
            &fixture.root,
            &NeverClock,
        );
        assert_eq!(reopened.exit_code, 0, "{reopened:?}");
        assert_eq!(assessment(&reopened.payload_json), expected);
        assert_eq!(fixture.bytes(), before);
        assert!(
            reopened
                .to_json()
                .contains("\"source_bytes_reverified_on_replay\":false")
        );
    }
}

#[test]
#[cfg(unix)]
fn registered_workbook_filename_with_colon_replays_its_source_receipt_offline() {
    let mut fixture = Fixture::annual("100%");
    let file = "2030Q4:published.xlsx";
    let workbook = fixture.root.join("corpus").join(file);
    fs::rename(fixture.root.join("corpus/2030Q4.xlsx"), &workbook).unwrap();
    let registry = registry_path(&fixture.root, ISSUER);
    let source_registry = fs::read_to_string(&registry).unwrap();
    fs::write(&registry, source_registry.replace("2030Q4.xlsx", file)).unwrap();

    let locator = format!("{file}:YTD!B5");
    let source = fixture.source_claim(&locator);
    fixture.ok(fixture.resolve(), ns(AVAILABLE));
    let assessed = fixture.ok(
        Command::Assess {
            journal: JOURNAL.into(),
            head: fixture.head,
            cohort: COHORT.into(),
            as_of: CUT.into(),
            selector: "first-published".into(),
            expected_digest: None,
        },
        ns(CUT),
    );
    let expected = assessment(&assessed.payload_json);
    assert!(expected.contains("\"status\":\"resolved\",\"value\":400,"));
    assert!(expected.contains(&locator));
    assert!(expected.contains(&source.claim.claim_id.to_string()));

    let before = fixture.bytes();
    fs::rename(&workbook, workbook.with_extension("xlsx.saved")).unwrap();
    let reopened = execute_with_clock(
        &Command::Report {
            journal: JOURNAL.into(),
            head: Some(fixture.head),
            assessment: digest_field(expected, "digest"),
            provenance: None,
            timestamp: None,
        },
        &fixture.root,
        &NeverClock,
    );
    assert_eq!(reopened.exit_code, 0, "{reopened:?}");
    assert_eq!(assessment(&reopened.payload_json), expected);
    assert_eq!(fixture.bytes(), before);
}

#[test]
fn empirical_distributions_keep_their_samples_through_authenticated_resolution_and_replay() {
    for (metric, samples, printed, crps) in [
        ("production_koz", "350,350,450,650", 400, 37.5),
        ("production_kt", "25,25,45,85", 40, 7.5),
    ] {
        let mut fixture = Fixture::with_payload(
            metric,
            "100%",
            "2030FY",
            &format!("kind = \"empirical\"\nsamples = \"{samples}\""),
            None,
        );
        fixture.ok(fixture.resolve(), ns(AVAILABLE));
        let assessed = fixture.ok(
            Command::Assess {
                journal: JOURNAL.into(),
                head: fixture.head,
                cohort: COHORT.into(),
                as_of: CUT.into(),
                selector: "first-published".into(),
                expected_digest: None,
            },
            ns(CUT),
        );
        let expected = assessment(&assessed.payload_json);
        for text in [
            "\"kind\":\"empirical\"".to_string(),
            format!("\"samples\":[{samples}]"),
            "\"weight_kind\":\"uniform\"".to_string(),
            "\"quantile_rule\":\"inverse_ecdf\"".to_string(),
            format!("\"status\":\"resolved\",\"value\":{printed},"),
            format!("\"crps\":{{\"n_scored\":1,\"observed_mean\":{crps},"),
            "\"mean_standardized_bias\":null".to_string(),
            fixture.source_digest.to_hex(),
        ] {
            assert!(expected.contains(&text), "missing {text}: {expected}");
        }
        let saved = digest_field(expected, "digest");
        let before = fixture.bytes();
        fs::rename(
            fixture.root.join("corpus/2030Q4.xlsx"),
            fixture.root.join("corpus/2030Q4.xlsx.saved"),
        )
        .unwrap();
        let reopened = execute_with_clock(
            &Command::Report {
                journal: JOURNAL.into(),
                head: Some(fixture.head),
                assessment: saved,
                provenance: None,
                timestamp: None,
            },
            &fixture.root,
            &NeverClock,
        );
        assert_eq!(reopened.exit_code, 0, "{reopened:?}");
        assert_eq!(assessment(&reopened.payload_json), expected);
        assert_eq!(fixture.bytes(), before);
    }
}

#[test]
fn wrong_basis_changed_bytes_and_missing_original_never_append_an_outcome() {
    for metric in ["production_koz", "production_kt"] {
        let wrong_basis = Fixture::new(metric, "attributable:1/2", "2030FY", 0, 500);
        wrong_basis.refuse(&wrong_basis.resolve(), ns(AVAILABLE), "FMINE-REF-105");

        let altered = Fixture::new(metric, "100%", "2030FY", 0, 500);
        let path = altered.root.join("corpus/2030Q4.xlsx");
        let mut bytes = fs::read(&path).unwrap();
        bytes.push(0);
        fs::write(path, bytes).unwrap();
        altered.refuse(&altered.resolve(), ns(AVAILABLE), "FMINE-REF-505");

        let missing = Fixture::new(metric, "100%", "2030FY", 0, 500);
        fs::rename(
            missing.root.join("corpus/2030Q4.xlsx"),
            missing.root.join("corpus/2030Q4.xlsx.saved"),
        )
        .unwrap();
        missing.refuse(&missing.resolve(), ns(AVAILABLE), "FMINE-REF-506");

        let comparative = Fixture::new(metric, "100%", "2030FY", 0, 500);
        workbook(&comparative.root, "2031Q1", Some("2031-05-01"));
        comparative.refuse(
            &comparative.resolve(),
            ns("2031-05-02T00:00:00Z"),
            "FMINE-REF-201",
        );
    }
}

#[test]
fn a_source_verified_missing_original_cannot_be_replaced_by_a_numeric_reissue() {
    for vintages in [None, Some("registered_comparatives")] {
        let mut fixture =
            Fixture::with_vintages("production_koz", "100%", "2030FY", 350, 450, vintages);
        let mut annual = sheet(
            "YTD",
            "twelve",
            "400.4",
            "All-in sustaining costs ($/oz)",
            "December 31",
        );
        annual
            .cells
            .iter_mut()
            .find(|(cell, _)| cell == "B5")
            .unwrap()
            .1 = MinimalCell::Text("—".into());
        fixture.replace_workbook(&[annual]);
        let original_digest = fixture.source_digest;
        fixture.ok(fixture.resolve(), ns(AVAILABLE));
        let missing = assess_revision(&mut fixture, CUT, "first-published");
        let saved = digest_field(assessment(&missing.payload_json), "digest");
        assert!(
            missing
                .payload_json
                .contains("\"n_resolved\":0,\"n_unresolved\":1")
        );

        // A newly registered hash cannot revise the assertion already retained for this release.
        let replacement = workbook(&fixture.root, "2030Q4", Some("2031-02-15"));
        assert_ne!(replacement, original_digest);
        fixture.refuse(
            &fixture.resolve(),
            ns("2031-02-18T00:00:00Z"),
            "FMINE-REF-507",
        );
        let reopened = reopen_revision(&fixture, saved);
        assert_eq!(
            assessment(&reopened.payload_json),
            assessment(&missing.payload_json)
        );
        let expected_citation = format!(
            "\"source_locator\":\"2030Q4.xlsx:YTD!B5\",\"source_sha256\":\"{}\"",
            original_digest.to_hex()
        );
        assert!(
            assessment(&reopened.payload_json).contains(&expected_citation),
            "{expected_citation}"
        );
        let latest = assess_revision(&mut fixture, "2031-02-19T00:00:00Z", "latest-as-of");
        assert!(
            latest
                .payload_json
                .contains("\"n_resolved\":0,\"n_unresolved\":1")
        );

        // A pending forecast with no admitted source assertion can still resolve normally.
        let mut pending =
            Fixture::with_vintages("production_koz", "100%", "2030FY", 350, 450, vintages);
        let before_release =
            assess_revision(&mut pending, "2030-12-30T00:00:00Z", "first-published");
        assert!(
            before_release
                .payload_json
                .contains("\"n_resolved\":0,\"n_unresolved\":1")
        );
        pending.ok(pending.resolve(), ns(AVAILABLE));
        let journal =
            DurableJournal::open_read(&pending.root.join(JOURNAL), Some(pending.head)).unwrap();
        let numeric_receipt = journal
            .records()
            .iter()
            .find_map(|record| match &record.entry {
                Entry::Operation(text) if text.contains("[[registered_outcome]]") => {
                    Some(text.clone())
                }
                _ => None,
            })
            .unwrap();
        drop(journal);

        // Recomputing a valid journal frame cannot bypass the same semantic rule during replay.
        let mut writer =
            DurableJournal::open_write(&fixture.root.join(JOURNAL), fixture.head).unwrap();
        writer
            .append(
                &numeric_receipt,
                &FixedClock(ns("2031-02-20T00:00:00Z")),
                |_, _| Ok(()),
            )
            .unwrap();
        fixture.head = writer.head();
        drop(writer);
        let before = fixture.bytes();
        let replay = execute_with_clock(
            &Command::Inspect {
                journal: JOURNAL.into(),
                head: Some(fixture.head),
            },
            &fixture.root,
            &NeverClock,
        );
        assert_eq!(replay.refusal.unwrap().code, "FMINE-REF-507");
        assert_eq!(fixture.bytes(), before);
    }
}

#[test]
fn original_registered_dash_becomes_durable_not_published_without_denominator_leak() {
    let mut fixture = Fixture::with_vintages(
        "production_koz",
        "100%",
        "2030FY",
        350,
        450,
        Some("registered_comparatives"),
    );
    let mut annual = sheet(
        "YTD",
        "twelve",
        "400.4",
        "All-in sustaining costs ($/oz)",
        "December 31",
    );
    annual
        .cells
        .iter_mut()
        .find(|(cell, _)| cell == "B5")
        .unwrap()
        .1 = MinimalCell::Text("—".into());
    let quarterly = sheet(
        "QTD",
        "three",
        "100.4",
        "All-in sustaining costs ($/oz)",
        "December 31",
    );
    fixture.replace_workbook(&[annual, quarterly]);
    let source = fixture.source_claim("2030Q4.xlsx:YTD!B5");
    let claim_id = source.claim.claim_id.to_string();
    let source_digest = fixture.source_digest.to_hex();

    let admitted = fixture.ok(fixture.resolve(), ns(AVAILABLE));
    assert!(admitted.payload_json.contains("\"n_outcomes\":1"));
    assert!(
        admitted
            .payload_json
            .contains("\"exact_value\":null,\"displayed\":null")
    );
    let missing_row = r"| one | missing: not\_published (nil\_unknown; token —) |";
    assert!(
        admitted
            .rendered_markdown
            .as_deref()
            .unwrap()
            .contains(missing_row)
    );
    let persisted =
        DurableJournal::open_read(&fixture.root.join(JOURNAL), Some(fixture.head)).unwrap();
    let operation = persisted
        .records()
        .iter()
        .find_map(|record| {
            if let Entry::Operation(text) = &record.entry {
                parse_subset(text)
                    .unwrap()
                    .rows
                    .into_iter()
                    .find(|row| row.table == "registered_missing")
            } else {
                None
            }
        })
        .unwrap();
    for (field, expected) in [
        ("reason", "not_published"),
        ("value_kind", "nil_unknown"),
        ("token", "—"),
        ("claim_id", claim_id.as_str()),
        ("sha256", source_digest.as_str()),
        ("available_at", AVAILABLE),
    ] {
        assert_eq!(
            operation.get(field).map(|field| &field.value),
            Some(&TomlValue::Str(expected.to_string()))
        );
    }
    drop(persisted);

    fixture.refuse(
        &fixture.resolve(),
        ns("2031-02-18T00:00:00Z"),
        "FMINE-REF-507",
    );
    let assessed = fixture.ok(
        Command::Assess {
            journal: JOURNAL.into(),
            head: fixture.head,
            cohort: COHORT.into(),
            as_of: CUT.into(),
            selector: "first-published".into(),
            expected_digest: None,
        },
        ns(CUT),
    );
    let expected = assessment(&assessed.payload_json).to_string();
    for fragment in [
        "\"n_members\":1,\"n_resolved\":0,\"n_unresolved\":1",
        "\"unresolved_by_reason\":{\"not_published\":1}",
        "\"kind\":\"missing\"",
        "\"status\":\"unresolved\",\"reason\":\"not_published\"",
        "\"source_value_kind\":\"nil_unknown\"",
        "\"source_token\":\"—\"",
        "\"missing_reason\":\"not_published\"",
        claim_id.as_str(),
    ] {
        assert!(
            expected.contains(fragment),
            "missing {fragment}: {expected}"
        );
    }
    let saved = digest_field(&expected, "digest");
    let before = fixture.bytes();
    fs::rename(
        fixture.root.join("corpus/2030Q4.xlsx"),
        fixture.root.join("corpus/2030Q4.xlsx.saved"),
    )
    .unwrap();
    let reopened = execute_with_clock(
        &Command::Report {
            journal: JOURNAL.into(),
            head: Some(fixture.head),
            assessment: saved,
            provenance: None,
            timestamp: None,
        },
        &fixture.root,
        &NeverClock,
    );
    assert_eq!(reopened.exit_code, 0, "{reopened:?}");
    assert_eq!(assessment(&reopened.payload_json), expected);
    assert!(
        reopened
            .rendered_markdown
            .as_deref()
            .unwrap()
            .contains(missing_row)
    );
    assert_eq!(fixture.bytes(), before);

    let _ = workbook(&fixture.root, "2031Q1", Some("2031-05-15"));
    fixture.refuse(
        &restate(&fixture, "2031Q1"),
        ns("2031-05-16T00:00:00Z"),
        "FMINE-REF-107",
    );
}

#[test]
fn registered_status_outcomes_keep_source_assertions_denominators_and_offline_reports() {
    let withheld = "first = \"2030Q1\"\nlast = \"2030Q4\"";
    let disposed = "closed = \"2029-12-31\"";
    for (kind, dates, token, value_kind, reason) in [
        ("withheld", withheld, "0", "nil_withheld", "not_published"),
        ("withheld", withheld, "400.4", "number", "not_published"),
        ("withheld", withheld, "—", "nil_unknown", "not_published"),
        ("disposed", disposed, "0", "nil_disposed", "divested"),
        ("disposed", disposed, "400.4", "number", "divested"),
        ("disposed", disposed, "—", "nil_unknown", "divested"),
        (
            "disposed",
            "closed = \"2030-11-15\"",
            "400.4",
            "number",
            "definition_changed",
        ),
        (
            "withheld",
            "first = \"2030Q2\"\nlast = \"2030Q3\"",
            "400.4",
            "number",
            "definition_changed",
        ),
    ] {
        let mut fixture = status_fixture(Some(token), kind, dates);
        let registry_digest = sha256(&fs::read(registry_path(&fixture.root, ISSUER)).unwrap());
        let source = fixture.source_claim("2030Q4.xlsx:YTD!B5");
        let claim_id = source.claim.claim_id.to_string();
        let registry_hex = registry_digest.to_hex();
        let source_hex = fixture.source_digest.to_hex();
        let source_body: String = source
            .claim
            .canonical_body()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        fixture.ok(fixture.resolve(), ns(CUT));
        let receipt = registered_missing_receipt(&fixture);
        assert!(receipt.starts_with("schema = \"fmine.forecast-operation.v10\"\n"));
        for (field, value) in [
            ("reason", reason),
            ("value_kind", value_kind),
            ("token", token),
            ("claim_id", claim_id.as_str()),
            ("claim_body", source_body.as_str()),
            ("status_registry_sha256", registry_hex.as_str()),
            ("sha256", source_hex.as_str()),
            ("available_at", AVAILABLE),
        ] {
            assert!(
                receipt.contains(&format!("{field} = \"{value}\"\n")),
                "{receipt}"
            );
        }
        if value_kind == "number" {
            assert!(receipt.contains("displayed = \"400\"\n"));
            let expected_status = match (reason, kind) {
                ("definition_changed", _) => None,
                (_, "disposed") => Some(StatusKind::Disposed),
                _ => Some(StatusKind::Withheld),
            };
            assert!(matches!(
                &source.claim.value,
                PublicValue::Number { under_status, .. } if *under_status == expected_status
            ));
        }
        let mut saved = Vec::new();
        for selector in ["first-published", "latest-as-of"] {
            let report = assess_revision(&mut fixture, CUT, selector);
            let result = assessment(&report.payload_json);
            for fragment in [
                "\"n_members\":1,\"n_resolved\":0,\"n_unresolved\":1".to_string(),
                format!("\"unresolved_by_reason\":{{\"{reason}\":1}}"),
                "\"coverage\":{\"inside\":0,\"observed_fraction\":null,\"whole_cohort\":[0,1]}".into(),
                "\"interval_score\":{\"n_scored\":0,\"observed_mean\":null,\"whole_cohort\":{\"lower\":100,\"upper\":null,\"upper_unbounded\":true}}".into(),
                "\"kind\":\"missing\"".into(),
                format!("\"status\":\"unresolved\",\"reason\":\"{reason}\""),
                "\"exact_value\":null,\"displayed\":null".into(),
                format!("\"source_value_kind\":\"{value_kind}\""),
                format!("\"source_token\":\"{token}\""),
                format!("\"registry_sha256\":\"{registry_digest}\""),
                format!("\"source_sha256\":\"{}\"", fixture.source_digest),
                "\"source_locator\":\"2030Q4.xlsx:YTD!B5\"".into(),
                "\"availability_basis\":\"recorded_admission_clock_upper_bound\"".into(),
                source.claim.claim_id.to_string(),
            ] {
                assert!(result.contains(&fragment), "{kind}/{token}: missing {fragment}: {result}");
            }
            if value_kind == "number" {
                assert!(result.contains("\"source_displayed\":\"400\""));
            }
            let markdown = report.rendered_markdown.as_deref().unwrap();
            assert!(markdown.contains("FACT: invented status evidence"));
            assert!(markdown.contains(&registry_digest.to_hex()));
            saved.push((
                digest_field(result, "digest"),
                full_report(&report.payload_json).to_string(),
            ));
        }
        fixture.refuse(&fixture.resolve(), ns(CUT) + 1_000_000_000, "FMINE-REF-507");
        fixture.refuse(
            &restate(&fixture, "2031Q1"),
            ns(CUT) + 1_000_000_000,
            "FMINE-REF-107",
        );
        // Reopening proves that the saved interpretation uses its admitted source and registry
        // evidence, without silently substituting whatever files happen to be present now.
        fs::rename(
            fixture.root.join("corpus"),
            fixture.root.join("corpus.saved"),
        )
        .unwrap();
        fs::rename(
            fixture.root.join("registries"),
            fixture.root.join("registries.saved"),
        )
        .unwrap();
        for (digest, expected) in saved {
            let reopened = reopen_revision(&fixture, digest);
            assert_eq!(full_report(&reopened.payload_json), expected);
        }
    }
}

#[test]
fn status_availability_uses_the_admission_upper_bound_and_preserves_earlier_reports() {
    let skew = 1_000_000_000;
    let mut fixture = Fixture::with_payload_and_clock_skew(
        "production_koz",
        "100%",
        "2030FY",
        "kind = \"interval\"\nlo = \"350\"\nhi = \"450\"\nnominal = \"0.8\"",
        Some("registered_comparatives"),
        u64::try_from(skew).unwrap(),
    );
    register_subject_status(
        &fixture,
        "withheld",
        "first = \"2030Q1\"\nlast = \"2030Q4\"",
    );
    let assess = |fixture: &Fixture, as_of: &str| Command::Assess {
        journal: JOURNAL.into(),
        head: fixture.head,
        cohort: COHORT.into(),
        as_of: as_of.into(),
        selector: "first-published".into(),
        expected_digest: None,
    };
    let early = fixture.ok(assess(&fixture, AVAILABLE), ns(AVAILABLE) + skew);
    let early_saved = digest_field(assessment(&early.payload_json), "digest");
    let admitted = fixture.ok(fixture.resolve(), ns(CUT));
    assert!(
        admitted
            .payload_json
            .contains(&format!("\"available_at_ns\":{}", ns(CUT) + skew))
    );
    assert!(
        admitted
            .payload_json
            .contains("\"published_at\":\"2031-02-15\"")
    );

    // Even a cut at the observed admission instant is too early: the frozen clock uncertainty
    // makes the upper bound one second later. Effective status dates and publication cannot backdate it.
    let before_upper = fixture.ok(assess(&fixture, CUT), ns(CUT) + 2 * skew);
    for report in [&early, &before_upper] {
        let result = assessment(&report.payload_json);
        assert!(result.contains("\"unresolved_by_reason\":{\"overdue\":1}"));
        assert!(result.contains("\"selected_event\":null"));
        assert!(result.contains("\"source_admission\":null"));
        assert!(!result.contains("status_interpretation"));
    }
    let available = "2031-02-17T00:00:01Z";
    let after_upper = fixture.ok(assess(&fixture, available), ns(CUT) + 4 * skew);
    let result = assessment(&after_upper.payload_json);
    assert!(result.contains("\"unresolved_by_reason\":{\"not_published\":1}"));
    assert!(result.contains(&format!(
        "\"available_at\":\"{available}\",\"recorded_at\":\"{available}\""
    )));
    assert!(result.contains("\"n_members\":1,\"n_resolved\":0,\"n_unresolved\":1"));
    let reopened = reopen_revision(&fixture, early_saved);
    assert_eq!(
        full_report(&reopened.payload_json),
        full_report(&early.payload_json)
    );
}

#[test]
fn irrelevant_statuses_leave_numeric_outcomes_and_legacy_receipts_unchanged() {
    for (kind, dates) in [
        ("care_and_maintenance", "first = \"2030Q1\""),
        ("withheld", "first = \"2031Q1\""),
        ("withheld", "first = \"2029Q1\"\nlast = \"2029Q4\""),
        ("disposed", "closed = \"2031-01-01\""),
    ] {
        for (token, printed) in [("0", 0), ("400.4", 400)] {
            let mut fixture = status_fixture(Some(token), kind, dates);
            let admitted = fixture.ok(fixture.resolve(), ns(AVAILABLE));
            assert!(!admitted.payload_json.contains("status_interpretation"));
            let journal =
                DurableJournal::open_read(&fixture.root.join(JOURNAL), Some(fixture.head)).unwrap();
            let Entry::Operation(receipt) = &journal.records().last().unwrap().entry else {
                panic!("source admission must be an operation");
            };
            assert!(receipt.starts_with("schema = \"fmine.forecast-operation.v3\"\n"));
            assert!(receipt.contains("[[registered_outcome]]"));
            assert!(!receipt.contains("status_"));
            drop(journal);
            let report = assess_revision(&mut fixture, CUT, "first-published");
            let result = assessment(&report.payload_json);
            assert!(result.contains("\"n_members\":1,\"n_resolved\":1,\"n_unresolved\":0"));
            assert!(result.contains(&format!("\"status\":\"resolved\",\"value\":{printed},")));
        }
    }
}

#[test]
fn a_registered_status_cannot_supply_an_absent_or_inapplicable_original_cell() {
    for token in [None, Some("n/a")] {
        let fixture = status_fixture(token, "withheld", "first = \"2030Q1\"\nlast = \"2030Q4\"");
        let before = fixture.bytes();
        let result = execute_with_clock(
            &fixture.resolve(),
            &fixture.root,
            &FixedClock(ns(AVAILABLE)),
        );
        assert_ne!(result.exit_code, 0, "{token:?}: {result:?}");
        assert_eq!(fixture.bytes(), before);
        assert!(DurableJournal::open_read(&fixture.root.join(JOURNAL), Some(fixture.head)).is_ok());
    }
}

#[test]
fn replay_rechecks_complete_status_evidence_even_in_valid_recomputed_frames() {
    let dates = "first = \"2030Q1\"\nlast = \"2030Q4\"";
    // A dash deliberately keeps the same source Claim with and without status. Omitting the
    // status kind must still refuse instead of downgrading availability to legacy publication time.
    let mut original = status_fixture(Some("—"), "withheld", dates);
    original.ok(original.resolve(), ns(CUT));
    let receipt = registered_missing_receipt(&original);
    let mut variants = vec![("intact".to_string(), receipt.clone())];
    for field in [
        "subject",
        "kind",
        "first",
        "last",
        "evidence",
        "registry_sha256",
    ] {
        let prefix = format!("status_{field} = ");
        assert_eq!(
            receipt
                .lines()
                .filter(|line| line.starts_with(&prefix))
                .count(),
            1
        );
        let without = receipt
            .lines()
            .filter(|line| !line.starts_with(&prefix))
            .collect::<Vec<_>>()
            .join("\n");
        variants.push((format!("missing_{field}"), format!("{without}\n")));
    }
    for version in ["v3", "v4"] {
        variants.push((
            version.into(),
            receipt.replacen(
                "fmine.forecast-operation.v10",
                &format!("fmine.forecast-operation.{version}"),
                1,
            ),
        ));
    }
    variants.push((
        "legacy".into(),
        receipt
            .strip_prefix("schema = \"fmine.forecast-operation.v10\"\n")
            .unwrap()
            .into(),
    ));
    variants.push((
        "no_status".into(),
        format!(
            "{}\n",
            receipt
                .lines()
                .filter(|line| !line.starts_with("status_"))
                .collect::<Vec<_>>()
                .join("\n")
        ),
    ));
    for table in ["registered_outcome", "assessment"] {
        variants.push((
            table.into(),
            receipt.replacen("[[registered_missing]]", &format!("[[{table}]]"), 1),
        ));
    }
    let registry_digest =
        sha256(&fs::read(registry_path(&original.root, ISSUER)).unwrap()).to_hex();
    for (variant, field, from, to) in [
        ("reason", "reason", "not_published", "divested"),
        ("subject", "status_subject", "Site A", "Site B"),
        ("kind", "status_kind", "withheld", "disposed"),
        ("outside_period", "status_first", "2030-01", "2031-01"),
        ("reversed_months", "status_last", "2030-12", "2029-12"),
        (
            "empty_evidence",
            "status_evidence",
            "FACT: invented status evidence",
            "",
        ),
        (
            "registry_digest",
            "status_registry_sha256",
            registry_digest.as_str(),
            "0000000000000000000000000000000000000000000000000000000000000000",
        ),
        ("token", "token", "—", "400.4"),
    ] {
        let from = format!("{field} = \"{from}\"\n");
        assert_eq!(receipt.matches(&from).count(), 1);
        variants.push((
            variant.into(),
            receipt.replace(&from, &format!("{field} = \"{to}\"\n")),
        ));
    }
    for (variant, operation) in variants {
        let mut recipient = status_fixture(Some("—"), "withheld", dates);
        let mut writer =
            DurableJournal::open_write(&recipient.root.join(JOURNAL), recipient.head).unwrap();
        writer
            .append(&operation, &FixedClock(ns(CUT)), |_, _| Ok(()))
            .unwrap();
        recipient.head = writer.head();
        drop(writer);
        assert!(
            DurableJournal::open_read(&recipient.root.join(JOURNAL), Some(recipient.head)).is_ok()
        );
        let before = recipient.bytes();
        let result = execute_with_clock(
            &Command::Inspect {
                journal: JOURNAL.into(),
                head: Some(recipient.head),
            },
            &recipient.root,
            &NeverClock,
        );
        if variant == "intact" {
            assert_eq!(result.exit_code, 0, "{result:?}");
            assert!(result.payload_json.contains("\"n_outcomes\":1"));
        } else {
            assert_ne!(result.exit_code, 0, "{variant}: {result:?}");
            assert!(result.refusal.is_some(), "{variant}: {result:?}");
        }
        assert_eq!(recipient.bytes(), before, "{variant} changed replay bytes");
    }
}

#[test]
fn copper_resolution_refuses_gold_substitution_wrong_units_and_competing_assertions() {
    for (case, refusal) in [
        ("gold-only", Some("FMINE-REF-201")),
        ("pounds", Some("FMINE-REF-208")),
        ("duplicate", Some("FMINE-REF-104")),
        ("negative", Some("FMINE-REF-208")),
        ("zero", None),
    ] {
        let mut fixture = Fixture::new("production_kt", "100%", "2030FY", 30, 50);
        let mut annual = sheet(
            "YTD",
            "twelve",
            "400.4",
            "All-in sustaining costs ($/oz)",
            "December 31",
        );
        match case {
            "gold-only" => annual
                .cells
                .retain(|(cell, _)| !cell.starts_with(['E', 'F'])),
            "pounds" => {
                annual
                    .cells
                    .iter_mut()
                    .find(|(cell, _)| cell == "E4")
                    .unwrap()
                    .1 = MinimalCell::Text("Copper produced (millions of pounds 100%)".into())
            }
            "duplicate" => annual.cells.extend([
                ("A6".into(), MinimalCell::Text("Site A (150%)".into())),
                (
                    "E6".into(),
                    MinimalCell::Styled {
                        raw: "999.4".into(),
                        xf: 0,
                    },
                ),
            ]),
            _ => {
                annual
                    .cells
                    .iter_mut()
                    .find(|(cell, _)| cell == "E5")
                    .unwrap()
                    .1 = MinimalCell::Styled {
                    raw: if case == "negative" { "-1.4" } else { "0.4" }.into(),
                    xf: 0,
                }
            }
        }
        fixture.replace_workbook(&[
            annual,
            sheet(
                "QTD",
                "three",
                "100.4",
                "All-in sustaining costs ($/oz)",
                "December 31",
            ),
        ]);
        if let Some(code) = refusal {
            fixture.refuse(&fixture.resolve(), ns(AVAILABLE), code);
        } else {
            let admitted = fixture.ok(fixture.resolve(), ns(AVAILABLE));
            assert!(
                admitted
                    .payload_json
                    .contains("\"exact_value\":{\"numerator\":\"0\",\"denominator\":\"1\"}")
            );
            let saved =
                DurableJournal::open_read(&fixture.root.join(JOURNAL), Some(fixture.head)).unwrap();
            assert!(saved.records().iter().any(|record| matches!(
                &record.entry,
                Entry::Operation(text) if text.contains("stored = \"0.4\"")
                    && text.contains("locator = \"2030Q4.xlsx:YTD!E5\"")
            )));
        }
    }
}

#[test]
fn registered_headers_cannot_reinterpret_the_frozen_cost_or_calendar_period() {
    let cost = Fixture::new("aisc_usd_per_oz", "attributable:3/5", "2030FY", 900, 1100);
    workbook_with_labels(
        &cost.root,
        "2030Q4",
        Some("2031-02-15"),
        "All-in sustaining costs ($/oz) per produced ounce",
        "December 31",
    );
    cost.refuse(&cost.resolve(), ns(AVAILABLE), "FMINE-REF-208");

    for period in ["2030FY", "2030Q4"] {
        let shifted = Fixture::new("production_koz", "100%", period, 0, 500);
        workbook_with_labels(
            &shifted.root,
            "2030Q4",
            Some("2031-02-15"),
            "All-in sustaining costs ($/oz)",
            "June 30",
        );
        shifted.refuse(&shifted.resolve(), ns(AVAILABLE), "FMINE-REF-102");
    }
}

#[test]
fn cash_cost_headers_keep_sold_unit_definitions_and_refuse_substitution_before_append() {
    for (metric, label, sold, wrong_unit, other_definition) in [
        (
            "tcc_usd_per_oz",
            "Total cash costs ($/oz)",
            "ounce",
            "Total cash costs ($/lb)",
            "All-in sustaining costs ($/oz)",
        ),
        (
            "c1_usd_per_lb",
            "C1 cash costs ($/lb)",
            "pound",
            "C1 cash costs ($/oz)",
            "All-in sustaining costs ($/lb)",
        ),
        (
            "aisc_usd_per_lb",
            "All-in sustaining costs ($/lb)",
            "pound",
            "All-in sustaining costs ($/oz)",
            "C1 cash costs ($/lb)",
        ),
    ] {
        for (header, expected) in [
            (format!("{label} per {sold} sold"), None),
            (
                format!("{label} per {sold} produced"),
                Some("FMINE-REF-208"),
            ),
            (
                format!("{label} per {sold} sold or produced"),
                Some("FMINE-REF-208"),
            ),
            (
                format!("{label} per {sold} sold on a co-product basis"),
                Some("FMINE-REF-208"),
            ),
            (format!("{label} adjusted"), Some("FMINE-REF-105")),
            (wrong_unit.into(), Some("FMINE-REF-201")),
            (other_definition.into(), Some("FMINE-REF-201")),
        ] {
            let mut fixture = Fixture::new(metric, "attributable:3/5", "2030FY", 900, 1100);
            fixture.source_digest = workbook_with_labels(
                &fixture.root,
                "2030Q4",
                Some("2031-02-15"),
                &header,
                "December 31",
            );
            if let Some(code) = expected {
                fixture.refuse(&fixture.resolve(), ns(AVAILABLE), code);
            } else {
                let admitted = fixture.ok(fixture.resolve(), ns(AVAILABLE));
                assert!(admitted.payload_json.contains("\"numerator\":\"1000\""));
            }
        }
        let wrong_ownership = Fixture::new(metric, "100%", "2030FY", 900, 1100);
        wrong_ownership.refuse(&wrong_ownership.resolve(), ns(AVAILABLE), "FMINE-REF-105");
    }
}

#[test]
fn copper_aisc_never_infers_full_ownership_from_an_unprinted_site_label() {
    let mut fixture = Fixture::new("aisc_usd_per_lb", "100%", "2030FY", 900, 1100);
    let mut annual = sheet(
        "YTD",
        "twelve",
        "400.4",
        "All-in sustaining costs ($/lb)",
        "December 31",
    );
    annual
        .cells
        .iter_mut()
        .find(|(cell, _)| cell == "A5")
        .unwrap()
        .1 = MinimalCell::Text("Site A".into());
    fixture.replace_workbook(&[annual]);
    let claim = fixture.source_claim("2030Q4.xlsx:YTD!D5");
    assert_eq!(
        claim.key.ownership_basis,
        fmine_public::key::OwnershipBasis::Unprinted
    );
    assert_eq!(
        claim.printed_basis,
        fmine_public::key::OwnershipBasis::Unprinted
    );
    fixture.refuse(&fixture.resolve(), ns(AVAILABLE), "FMINE-REF-105");
}

#[test]
fn publication_day_and_missing_publication_evidence_cannot_be_backdated() {
    let mut fixture = Fixture::annual("100%");
    fixture.refuse(&fixture.resolve(), ns(AVAILABLE) - 1, "FMINE-REF-206");
    fixture.ok(fixture.resolve(), ns(AVAILABLE));

    let undated = Fixture::annual("100%");
    workbook(&undated.root, "2030Q4", None);
    undated.refuse(&undated.resolve(), ns(AVAILABLE), "FMINE-REF-202");

    let premature = Fixture::annual("100%");
    workbook(&premature.root, "2030Q4", Some("2030-12-30"));
    premature.refuse(&premature.resolve(), ns(AVAILABLE), "FMINE-REF-108");
}

#[test]
fn caller_values_and_copied_receipts_cannot_bypass_the_frozen_source_policy() {
    let mut fixture = Fixture::annual("100%");
    let request = fixture.request("supplied.toml", &format!(
        "[[outcome]]\nforecast = \"one\"\nkind = \"published\"\navailable_at = \"{AVAILABLE}\"\nvalue = \"999\"\nsource = \"{ISSUER}\"\nvintage = \"2030Q4\"\nlocator = \"2030Q4.xlsx:YTD!B5\"\nsha256 = \"{}\"\n",
        fixture.source_digest.to_hex()
    ));
    fixture.refuse(
        &Command::Outcome {
            journal: JOURNAL.into(),
            head: fixture.head,
            request,
        },
        ns(AVAILABLE),
        "FMINE-REF-107",
    );
    fixture.ok(fixture.resolve(), ns(AVAILABLE));
    let persisted =
        DurableJournal::open_read(&fixture.root.join(JOURNAL), Some(fixture.head)).unwrap();
    let receipt = persisted
        .records()
        .iter()
        .find_map(|record| match &record.entry {
            Entry::Operation(text) if text.contains("[[registered_outcome]]") => Some(text.clone()),
            _ => None,
        })
        .unwrap();
    drop(persisted);
    let client = receipt
        .lines()
        .filter(|line| !line.starts_with("schema ="))
        .collect::<Vec<_>>()
        .join("\n");
    let request = fixture.request("copied-receipt.toml", &client);
    fixture.refuse(
        &Command::Outcome {
            journal: JOURNAL.into(),
            head: fixture.head,
            request,
        },
        ns(CUT),
        "FMINE-REF-107",
    );
}

#[test]
fn replay_rejects_a_changed_value_even_in_an_intact_journal_frame() {
    for (metric, printed) in [("production_koz", 400), ("production_kt", 40)] {
        let mut original = Fixture::new(metric, "100%", "2030FY", 0, 500);
        original.ok(original.resolve(), ns(AVAILABLE));
        let journal =
            DurableJournal::open_read(&original.root.join(JOURNAL), Some(original.head)).unwrap();
        let receipt = journal
            .records()
            .iter()
            .find_map(|record| match &record.entry {
                Entry::Operation(text) if text.contains("[[registered_outcome]]") => {
                    Some(text.clone())
                }
                _ => None,
            })
            .unwrap();
        drop(journal);
        assert!(receipt.starts_with("schema = \"fmine.forecast-operation.v3\""));
        let mut changed = receipt.clone();
        let mut negative = receipt.clone();
        for field in ["value", "numerator"] {
            let from = format!("{field} = \"{printed}\"");
            assert_eq!(changed.matches(&from).count(), 1);
            changed = changed.replace(&from, &format!("{field} = \"{}\"", printed + 1));
            negative = negative.replace(&from, &format!("{field} = \"-1\""));
        }
        for field in ["claim_id =", "claim_body ="] {
            assert_eq!(
                receipt.lines().find(|line| line.starts_with(field)),
                changed.lines().find(|line| line.starts_with(field))
            );
        }

        for (operation, expected_code) in [
            (&receipt, None),
            (&changed, Some("FMINE-REF-507")),
            (&negative, Some("FMINE-REF-107")),
        ] {
            // Each recipient has the same frozen target and no outcome, so a duplicate publication
            // cannot hide failure of the retained source-evidence check. The opaque I/O adapter writes
            // a valid frame/hash chain; semantic acceptance is tested independently by CLI replay.
            let mut recipient = Fixture::new(metric, "100%", "2030FY", 0, 500);
            let mut writer =
                DurableJournal::open_write(&recipient.root.join(JOURNAL), recipient.head).unwrap();
            writer
                .append(operation, &FixedClock(ns(AVAILABLE)), |_, _| Ok(()))
                .unwrap();
            recipient.head = writer.head();
            drop(writer);
            let before = recipient.bytes();
            let result = execute_with_clock(
                &Command::Inspect {
                    journal: JOURNAL.into(),
                    head: Some(recipient.head),
                },
                &recipient.root,
                &NeverClock,
            );
            if let Some(code) = expected_code {
                let refusal = result
                    .refusal
                    .expect("unchanged source Claim cannot attest to an altered outcome");
                assert_eq!(refusal.code, code);
                assert!(
                    refusal.what.contains(if code == "FMINE-REF-107" {
                        "production cannot be negative"
                    } else {
                        "source Claim does not bind"
                    }),
                    "{refusal:?}"
                );
            } else {
                assert_eq!(result.exit_code, 0, "{result:?}");
                assert!(result.payload_json.contains("\"n_outcomes\":1"));
            }
            assert_eq!(recipient.bytes(), before, "replay is read-only");
        }
    }
}

#[test]
fn resolve_cli_uses_only_the_frozen_cohort_member_and_explicit_head() {
    let fixture = Fixture::annual("100%");
    let words = [
        "forecast",
        "journal",
        "resolve",
        "--journal",
        JOURNAL,
        "--head",
        &fixture.head.to_hex(),
        "--cohort",
        COHORT,
        "--forecast",
        "one",
        "--trust-host-clock",
    ];
    let args: Vec<_> = words.iter().map(|word| (*word).to_string()).collect();
    let (command, _, root) = parse_args(&args, &fixture.root).unwrap();
    assert_eq!(root, fixture.root);
    assert_eq!(command, CliCommand::ForecastJournal(fixture.resolve()));
    for extra in [
        ["--value", "999"],
        ["--issuer", "other"],
        ["--request", "supplied.toml"],
        ["--public-period", "2031FY"],
    ] {
        let mut changed = args.clone();
        changed.extend(extra.into_iter().map(str::to_string));
        assert!(parse_args(&changed, &fixture.root).is_err());
    }
    let no_trust: Vec<_> = args
        .iter()
        .filter(|word| *word != "--trust-host-clock")
        .cloned()
        .collect();
    assert!(parse_args(&no_trust, &fixture.root).is_err());
}

#[test]
fn unusable_competing_target_cannot_disappear_during_claim_projection() {
    for competitor in ["Site A", "Unrelated Site"] {
        let mut fixture = Fixture::annual("100%");
        let path = fixture.root.join("corpus/2030Q4.xlsx");
        let original = fs::read(&path).unwrap();
        let mut annual = sheet(
            "YTD",
            "twelve",
            "400.4",
            "All-in sustaining costs ($/oz)",
            "December 31",
        );
        // The raw reader names this subject correctly. Its impossible printed ownership makes the
        // later canonical-Claim projection refuse this row; that refusal must not remove a rival
        // assertion for the same frozen target and leave the surviving numeric cell as unique.
        annual.cells.extend([
            (
                "A6".into(),
                MinimalCell::Text(format!("{competitor} (150%)")),
            ),
            (
                "B6".into(),
                MinimalCell::Styled {
                    raw: "999.4".into(),
                    xf: 0,
                },
            ),
        ]);
        let bytes = build_minimal_xlsx_styled(
            &[
                annual,
                sheet(
                    "QTD",
                    "three",
                    "100.4",
                    "All-in sustaining costs ($/oz)",
                    "December 31",
                ),
            ],
            Some(&MinimalStyles {
                num_fmts: vec![],
                xfs: vec![1],
            }),
        );
        fs::write(&path, &bytes).unwrap();
        let registry = registry_path(&fixture.root, ISSUER);
        let text = fs::read_to_string(&registry)
            .unwrap()
            .replace(
                &format!("bytes = {}\n", original.len()),
                &format!("bytes = {}\n", bytes.len()),
            )
            .replace(&fixture.source_digest.to_hex(), &sha256(&bytes).to_hex());
        fs::write(registry, text).unwrap();
        let profile = load_issuer_profile(&fixture.root, ISSUER).unwrap();
        let inventory =
            fmine_public::key::mine_stats::load_claims(&profile, &fixture.root).unwrap();
        assert!(
            inventory
                .refusals
                .iter()
                .any(|row| row.locator == "2030Q4.xlsx:YTD!B6"),
            "the unusable source row must be visible as a projection refusal"
        );
        assert_eq!(
            inventory
                .claims
                .iter()
                .filter(|cell| {
                    cell.key.subject == "Site A"
                        && cell.key.valid_period.code() == "2030FY"
                        && cell.key.line.label == "summary:au_prod_100_koz"
                })
                .count(),
            1,
            "only the successful target remains in the projection"
        );
        if competitor == "Site A" {
            fixture.refuse(&fixture.resolve(), ns(AVAILABLE), "FMINE-REF-104");
        } else {
            // A refusal for a different subject is not evidence that this frozen target is ambiguous.
            let admitted = fixture.ok(fixture.resolve(), ns(AVAILABLE));
            assert!(admitted.payload_json.contains("\"n_outcomes\":1"));
            assert!(admitted.payload_json.contains("\"numerator\":\"400\""));
        }
    }
}

#[test]
fn unreadable_summary_competitors_refuse_before_append_but_detail_errors_stay_separate() {
    for bad_sheet in ["YTD", "QTD", "Minestats1"] {
        let mut fixture = Fixture::annual("100%");
        let path = fixture.root.join("corpus/2030Q4.xlsx");
        let original = fs::read(&path).unwrap();
        let mut sheets = vec![
            sheet(
                "YTD",
                "twelve",
                "400.4",
                "All-in sustaining costs ($/oz)",
                "December 31",
            ),
            sheet(
                "QTD",
                "three",
                "100.4",
                "All-in sustaining costs ($/oz)",
                "December 31",
            ),
        ];
        if bad_sheet == "Minestats1" {
            sheets.push(MinimalSheet {
                name: bad_sheet.into(),
                hidden: false,
                cells: vec![(
                    "A1".into(),
                    MinimalCell::Text("For the invented months ended December 31,".into()),
                )],
            });
        } else {
            let summary = sheets.iter_mut().find(|s| s.name == bad_sheet).unwrap();
            summary.cells.extend([
                ("A6".into(), MinimalCell::Text("Site A (60%)".into())),
                ("B6".into(), MinimalCell::Text("unreadable outcome".into())),
            ]);
        }
        let bytes = build_minimal_xlsx_styled(
            &sheets,
            Some(&MinimalStyles {
                num_fmts: vec![],
                xfs: vec![1],
            }),
        );
        fs::write(&path, &bytes).unwrap();
        let registry = registry_path(&fixture.root, ISSUER);
        let text = fs::read_to_string(&registry)
            .unwrap()
            .replace(
                &format!("bytes = {}\n", original.len()),
                &format!("bytes = {}\n", bytes.len()),
            )
            .replace(&fixture.source_digest.to_hex(), &sha256(&bytes).to_hex());
        fs::write(registry, text).unwrap();
        let profile = load_issuer_profile(&fixture.root, ISSUER).unwrap();
        let sources = fmine_public::load_registered_sources(&profile, &fixture.root).unwrap();
        let read = fmine_public::mine_stats::read_mine_stats(&sources[0].workbook, "2030Q4", None)
            .unwrap();
        assert!(
            read.refusals
                .iter()
                .any(|error| error.locator.contains(&format!(":{bad_sheet}!"))),
            "the planted cell/header must actually be refused by the reader"
        );
        assert!(
            read.values
                .iter()
                .any(|row| row.sheet == "YTD" && row.cell == "B5" && row.site == "Site A"),
            "the valid original remains present after the competing error is dropped"
        );
        if bad_sheet == "Minestats1" {
            let admitted = fixture.ok(fixture.resolve(), ns(AVAILABLE));
            assert!(admitted.payload_json.contains("\"n_outcomes\":1"));
        } else {
            fixture.refuse(&fixture.resolve(), ns(AVAILABLE), "FMINE-REF-208");
        }
    }
}

fn registered_cost(
    fixture: &Fixture,
    release: &str,
    published: &str,
    value: &str,
    ownership: &str,
    label: &str,
) {
    registered_cost_with_format(fixture, release, published, value, ownership, label, 1);
}

fn registered_cost_with_format(
    fixture: &Fixture,
    release: &str,
    published: &str,
    value: &str,
    ownership: &str,
    label: &str,
    format_id: u32,
) {
    let mut annual = sheet("YTD", "twelve", "400.4", label, "December 31");
    for (address, cell) in &mut annual.cells {
        if address == "D5" {
            *cell = MinimalCell::Styled {
                raw: value.into(),
                xf: 0,
            };
        } else if address == "A5" {
            *cell = MinimalCell::Text(format!("Site A ({ownership}%)"));
        }
    }
    let bytes = build_minimal_xlsx_styled(
        &[annual],
        Some(&MinimalStyles {
            num_fmts: vec![],
            xfs: vec![format_id],
        }),
    );
    register_source_bytes(fixture, release, published, &bytes);
}

fn register_source_bytes(fixture: &Fixture, release: &str, published: &str, bytes: &[u8]) {
    let file = format!("{release}.xlsx");
    fs::write(fixture.root.join("corpus").join(&file), bytes).unwrap();
    // These fixture registries contain one header/subject section followed only by source rows.
    let path = registry_path(&fixture.root, ISSUER);
    let old = fs::read_to_string(&path).unwrap();
    let mut sections = old.split("\n[[source]]\n");
    let mut registry = sections.next().unwrap().to_string();
    for row in sections {
        if !row.starts_with(&format!("file = \"{file}\"\n")) {
            registry.push_str("\n[[source]]\n");
            registry.push_str(row);
        }
    }
    registry.push_str(&format!(
        "\n[[source]]\nfile = \"{file}\"\nkind = \"mine_stats\"\nquarter = \"{release}\"\npath = \"{file}\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\npublished_at = \"{published}\"\npublished_at_basis = \"FACT: invented comparative release fixture\"\n",
        bytes.len(),
        sha256(bytes),
    ));
    fs::write(path, registry).unwrap();
}

fn revision_fixture(vintages: Option<&str>) -> Fixture {
    let fixture = Fixture::with_vintages(
        "aisc_usd_per_oz",
        "attributable:3/5",
        "2030FY",
        1476,
        1490,
        vintages,
    );
    registered_cost(
        &fixture,
        "2030Q4",
        "2031-02-15",
        "1479.4",
        "60",
        "All-in sustaining costs ($/oz)",
    );
    fixture
}

fn restate(fixture: &Fixture, release: &str) -> Command {
    Command::Restate {
        journal: JOURNAL.into(),
        head: fixture.head,
        cohort: COHORT.into(),
        forecast: "one".into(),
        release: release.into(),
    }
}

fn assess_revision(fixture: &mut Fixture, cut: &str, selector: &str) -> Envelope {
    fixture.ok(
        Command::Assess {
            journal: JOURNAL.into(),
            head: fixture.head,
            cohort: COHORT.into(),
            as_of: cut.into(),
            selector: selector.into(),
            expected_digest: None,
        },
        ns(cut),
    )
}

fn full_report(payload: &str) -> &str {
    payload
        .split_once("\"report\":")
        .unwrap()
        .1
        .strip_suffix('}')
        .unwrap()
}

fn reopen_revision(fixture: &Fixture, digest: Digest32) -> Envelope {
    let before = fixture.bytes();
    let report = execute_with_clock(
        &Command::Report {
            journal: JOURNAL.into(),
            head: Some(fixture.head),
            assessment: digest,
            provenance: None,
            timestamp: None,
        },
        &fixture.root,
        &NeverClock,
    );
    assert_eq!(report.exit_code, 0, "{report:?}");
    assert_eq!(fixture.bytes(), before);
    report
}

#[test]
fn cash_cost_revisions_preserve_decimal_signed_values_first_scores_and_offline_replay() {
    for (metric, label, format_id, raw, values, fractions, bounds, scores) in [
        (
            "tcc_usd_per_oz",
            "Total cash costs ($/oz) per ounce sold",
            1,
            ["800.4", "780.4"],
            ["800", "780"],
            [("800", "1"), ("780", "1")],
            (790, 810),
            ["20", "120"],
        ),
        (
            "c1_usd_per_lb",
            "C1 cash costs ($/lb) per pound sold",
            2,
            ["2.254", "-0.254"],
            ["2.25", "-0.25"],
            [("9", "4"), ("-1", "4")],
            (2, 3),
            ["1", "23.5"],
        ),
        (
            "aisc_usd_per_lb",
            "All-in sustaining costs ($/lb) per pound sold",
            2,
            ["3.754", "-0.754"],
            ["3.75", "-0.75"],
            [("15", "4"), ("-3", "4")],
            (3, 4),
            // Width 1; the second 80% interval score adds 10 × (3 − (−0.75)).
            ["1", "38.5"],
        ),
    ] {
        let mut fixture = Fixture::with_vintages(
            metric,
            "attributable:3/5",
            "2030FY",
            bounds.0,
            bounds.1,
            Some("registered_comparatives"),
        );
        let mut retained = Vec::new();
        for (index, release, published, available, cut) in [
            (0, "2030Q4", "2031-02-15", AVAILABLE, CUT),
            (
                1,
                "2031Q1",
                "2031-05-15",
                "2031-05-16T00:00:00Z",
                "2031-05-17T00:00:00Z",
            ),
        ] {
            registered_cost_with_format(
                &fixture, release, published, raw[index], "60", label, format_id,
            );
            let source = fixture.source_claim(&format!("{release}.xlsx:YTD!D5"));
            let command = if index == 0 {
                fixture.resolve()
            } else {
                restate(&fixture, release)
            };
            let admitted = fixture.ok(command, ns(available));
            let (num, den) = fractions[index];
            for expected in [
                format!("\"source_claim_id\":\"{}\"", source.claim.claim_id),
                format!("\"exact_value\":{{\"numerator\":\"{num}\",\"denominator\":\"{den}\"}}"),
                format!("\"displayed\":\"{}\"", values[index]),
            ] {
                assert!(
                    admitted.payload_json.contains(&expected),
                    "{expected}: {admitted:?}"
                );
            }
            let journal =
                DurableJournal::open_read(&fixture.root.join(JOURNAL), Some(fixture.head)).unwrap();
            let Entry::Operation(receipt) = &journal.records().last().unwrap().entry else {
                panic!("registered source admission must retain its operation");
            };
            assert!(receipt.contains(&format!("stored = \"{}\"", raw[index])));
            drop(journal);
            let result = assess_revision(&mut fixture, cut, "latest-as-of");
            let body = assessment(&result.payload_json);
            assert!(
                body.contains(&format!("\"value\":{},", values[index])),
                "{body}"
            );
            assert!(
                body.contains(&format!(
                    "\"interval_score\":{{\"n_scored\":1,\"observed_mean\":{},",
                    scores[index]
                )),
                "{body}"
            );
            retained.push((
                digest_field(body, "digest"),
                full_report(&result.payload_json).to_string(),
            ));
        }
        let first = assess_revision(&mut fixture, "2031-05-18T00:00:00Z", "first-published");
        let body = assessment(&first.payload_json);
        assert!(
            body.contains(&format!("\"value\":{},", values[0])),
            "{body}"
        );
        assert!(
            body.contains(&format!(
                "\"interval_score\":{{\"n_scored\":1,\"observed_mean\":{},",
                scores[0]
            )),
            "{body}"
        );
        fs::rename(
            fixture.root.join("corpus"),
            fixture.root.join("offline-corpus"),
        )
        .unwrap();
        fs::rename(
            fixture.root.join("registries"),
            fixture.root.join("offline-registries"),
        )
        .unwrap();
        for (digest, report) in retained {
            assert_eq!(
                full_report(&reopen_revision(&fixture, digest).payload_json),
                report
            );
        }
    }
}

#[test]
fn registered_comparatives_preserve_first_scores_and_immutable_saved_reports() {
    let mut fixture = revision_fixture(Some("registered_comparatives"));
    fixture.ok(fixture.resolve(), ns(AVAILABLE));
    let original = assess_revision(&mut fixture, CUT, "first-published");
    let original_body = assessment(&original.payload_json);
    assert!(original_body.contains("\"interval_score\":{\"n_scored\":1,\"observed_mean\":14,"));
    assert!(original_body.contains("\"coverage\":{\"inside\":1,"));
    assert!(original_body.contains("\"value\":1479,"));
    let original_digest = digest_field(original_body, "digest");
    let original_report = full_report(&original.payload_json).to_string();

    registered_cost(
        &fixture,
        "2031Q1",
        "2031-05-15",
        "1474.4",
        "60",
        "All-in sustaining costs ($/oz)",
    );
    let admitted = fixture.ok(restate(&fixture, "2031Q1"), ns("2031-05-16T00:00:00Z"));
    assert!(admitted.payload_json.contains("\"n_outcomes\":2"));
    let revised = assess_revision(&mut fixture, "2031-05-17T00:00:00Z", "latest-as-of");
    let revised_body = assessment(&revised.payload_json);
    for expected in [
        "\"n_members\":1,\"n_resolved\":1,\"n_unresolved\":0",
        "\"interval_score\":{\"n_scored\":1,\"observed_mean\":34,",
        "\"coverage\":{\"inside\":0,",
        "\"value\":1474,",
        "\"kind\":\"restated\"",
        "\"supersedes\":1",
        "\"vintage\":\"2031Q1\"",
        "\"calibration_flag\":\"descriptive\"",
    ] {
        assert!(
            revised_body.contains(expected),
            "missing {expected}: {revised_body}"
        );
    }
    let revised_digest = digest_field(revised_body, "digest");
    assert_ne!(original_digest, revised_digest);
    let revised_report = full_report(&revised.payload_json).to_string();
    let still_first = assess_revision(&mut fixture, "2031-05-18T00:00:00Z", "first-published");
    assert!(assessment(&still_first.payload_json).contains("\"value\":1479,"));
    assert!(
        assessment(&still_first.payload_json)
            .contains("\"interval_score\":{\"n_scored\":1,\"observed_mean\":14,")
    );

    // Signed issuer cost is retained literally; admitting a new vintage does not clamp it to zero.
    registered_cost(
        &fixture,
        "2031Q2",
        "2031-08-15",
        "-12.4",
        "60",
        "All-in sustaining costs ($/oz)",
    );
    fixture.ok(restate(&fixture, "2031Q2"), ns("2031-08-16T00:00:00Z"));
    let signed = assess_revision(&mut fixture, "2031-08-17T00:00:00Z", "latest-as-of");
    let signed_body = assessment(&signed.payload_json);
    assert!(signed_body.contains("\"value\":-12,"));
    assert!(signed_body.contains("\"supersedes\":2"));
    assert!(signed_body.contains("\"n_members\":1,\"n_resolved\":1,\"n_unresolved\":0"));
    assert!(signed_body.contains("\"interval_score\":{\"n_scored\":1,\"observed_mean\":14894,"));

    // Admission snapshots remain replayable after subsequent corrections and current file changes.
    fs::write(
        fixture.root.join("corpus/2030Q4.xlsx"),
        b"changed after admission",
    )
    .unwrap();
    fs::write(
        fixture.root.join("corpus/2031Q1.xlsx"),
        b"changed after correction",
    )
    .unwrap();
    fs::write(registry_path(&fixture.root, ISSUER), b"changed registry").unwrap();
    for (digest, expected) in [
        (original_digest, original_report),
        (revised_digest, revised_report),
    ] {
        let reopened = reopen_revision(&fixture, digest);
        assert_eq!(full_report(&reopened.payload_json), expected);
        assert!(
            reopened
                .payload_json
                .contains("\"source_bytes_reverified_on_replay\":false")
        );
    }
}

#[test]
fn registered_restatements_refuse_unfrozen_policy_bad_sources_and_invalid_chronology_atomically() {
    for defect in [
        "original_only",
        "no_original",
        "same_release",
        "earlier_release",
        "missing_source",
        "altered_source",
        "changed_ownership",
        "changed_cost_basis",
        "future_publication",
        "incomplete_release",
        "repeated_release",
    ] {
        let mode = (defect != "original_only").then_some("registered_comparatives");
        let mut fixture = revision_fixture(mode);
        if defect != "no_original" {
            fixture.ok(fixture.resolve(), ns(AVAILABLE));
        }
        let release = if defect == "incomplete_release" {
            "2031Q2"
        } else {
            "2031Q1"
        };
        registered_cost(
            &fixture,
            release,
            if defect == "future_publication" {
                "2031-05-20"
            } else {
                "2031-05-15"
            },
            "1474.4",
            if defect == "changed_ownership" {
                "50"
            } else {
                "60"
            },
            if defect == "changed_cost_basis" {
                "All-in sustaining costs ($/oz) per produced ounce"
            } else {
                "All-in sustaining costs ($/oz)"
            },
        );
        let path = fixture.root.join("corpus").join(format!("{release}.xlsx"));
        if defect == "missing_source" {
            fs::rename(&path, path.with_extension("xlsx.saved")).unwrap();
        } else if defect == "altered_source" {
            let mut bytes = fs::read(&path).unwrap();
            bytes.push(0);
            fs::write(&path, bytes).unwrap();
        } else if defect == "repeated_release" {
            fixture.ok(restate(&fixture, release), ns("2031-05-16T00:00:00Z"));
        }
        let selected = match defect {
            "same_release" => "2030Q4",
            "earlier_release" => "2030Q3",
            _ => release,
        };
        let before = fixture.bytes();
        let result = execute_with_clock(
            &restate(&fixture, selected),
            &fixture.root,
            &FixedClock(ns("2031-05-17T00:00:00Z")),
        );
        assert_ne!(result.exit_code, 0, "{defect} was accepted: {result:?}");
        assert_eq!(fixture.bytes(), before, "{defect} appended bytes");
        assert!(DurableJournal::open_read(&fixture.root.join(JOURNAL), Some(fixture.head)).is_ok());
    }
}

#[test]
fn a_second_cohort_cannot_upgrade_an_original_only_shared_outcome_stream() {
    let fixture = revision_fixture(None);
    let request = fixture.request(
        "upgrade-policy.toml",
        &format!(
            "[[cohort]]\nname = \"upgraded\"\nmembers = \"one\"\nresolution_rule = \"registered-public-cell\"\neligible_sources = \"{ISSUER}\"\npublic_issuer = \"{ISSUER}\"\npublic_metric = \"aisc_usd_per_oz\"\npublic_period = \"2030FY\"\npublic_ownership = \"attributable:3/5\"\npublic_members = \"one=Site A\"\npublic_vintages = \"registered_comparatives\"\n"
        ),
    );
    fixture.refuse(
        &Command::Freeze {
            journal: JOURNAL.into(),
            head: fixture.head,
            request,
        },
        ns("2030-01-04T00:00:00Z"),
        "FMINE-REF-507",
    );
}

#[test]
fn restate_cli_accepts_only_a_registered_release_and_never_a_caller_value_or_predecessor() {
    let fixture = revision_fixture(Some("registered_comparatives"));
    let words = [
        "forecast",
        "journal",
        "restate",
        "--journal",
        JOURNAL,
        "--head",
        &fixture.head.to_hex(),
        "--cohort",
        COHORT,
        "--forecast",
        "one",
        "--release",
        "2031Q1",
        "--trust-host-clock",
    ];
    let args: Vec<_> = words.iter().map(|word| (*word).to_string()).collect();
    let (command, _, root) = parse_args(&args, &fixture.root).unwrap();
    assert_eq!(root, fixture.root);
    assert_eq!(
        command,
        CliCommand::ForecastJournal(restate(&fixture, "2031Q1"))
    );
    for extra in [
        ["--value", "999"],
        ["--supersedes", "1"],
        ["--request", "caller.toml"],
        ["--available-at", "2031-05-16T00:00:00Z"],
    ] {
        let mut changed = args.clone();
        changed.extend(extra.into_iter().map(str::to_string));
        assert!(parse_args(&changed, &fixture.root).is_err());
    }
    for invalid in ["2031FY", "2031Q0", "unknown"] {
        let mut changed = args.clone();
        let index = changed.iter().position(|s| s == "--release").unwrap() + 1;
        changed[index] = invalid.into();
        assert!(parse_args(&changed, &fixture.root).is_err());
    }
    let no_trust: Vec<_> = args
        .iter()
        .filter(|s| *s != "--trust-host-clock")
        .cloned()
        .collect();
    assert!(parse_args(&no_trust, &fixture.root).is_err());
}

#[test]
fn replay_requires_v4_for_explicit_vintage_freezes_and_rejects_unrelated_v4_rows() {
    let fixture = revision_fixture(Some("registered_comparatives"));
    let original =
        DurableJournal::open_read(&fixture.root.join(JOURNAL), Some(fixture.head)).unwrap();
    let header = original.header();

    for variant in ["intact", "legacy", "v2", "v3", "unrelated_v4"] {
        let path = fixture.root.join(format!("version-{variant}.journal"));
        let mut writer = DurableJournal::create(
            &path,
            &header.cell_id,
            header.clock_skew_ns,
            &FixedClock(original.records()[0].observed_ns),
        )
        .unwrap();
        for record in original.records() {
            let Entry::Operation(request) = &record.entry else {
                continue;
            };
            let freeze = request.contains("[[cohort]]");
            if freeze {
                assert!(request.starts_with("schema = \"fmine.forecast-operation.v4\"\n"));
                assert!(request.contains("public_vintages = \"registered_comparatives\""));
            }
            let operation = match variant {
                "legacy" if freeze => request
                    .strip_prefix("schema = \"fmine.forecast-operation.v4\"\n")
                    .unwrap()
                    .to_string(),
                "v2" | "v3" if freeze => request.replacen(
                    "fmine.forecast-operation.v4",
                    &format!("fmine.forecast-operation.{variant}"),
                    1,
                ),
                "unrelated_v4" if request.contains("[[forecast]]") => request.replacen(
                    "fmine.forecast-operation.v2",
                    "fmine.forecast-operation.v4",
                    1,
                ),
                _ => request.clone(),
            };
            writer
                .append(&operation, &FixedClock(record.observed_ns), |_, _| Ok(()))
                .unwrap();
        }
        let head = writer.head();
        drop(writer);
        assert!(DurableJournal::open_read(&path, Some(head)).is_ok());
        let before = fs::read(&path).unwrap();
        let result = execute_with_clock(
            &Command::Inspect {
                journal: path.clone(),
                head: Some(head),
            },
            &fixture.root,
            &NeverClock,
        );
        if variant == "intact" {
            assert_eq!(head, fixture.head);
            assert_eq!(result.exit_code, 0, "{result:?}");
            assert!(
                result
                    .payload_json
                    .contains("\"operation_version_counts\":{\"legacy_v1\":0,\"v2\":1,\"v4\":1}")
            );
        } else {
            assert_ne!(result.exit_code, 0, "{variant}: {result:?}");
            assert_eq!(result.refusal.unwrap().code, "FMINE-REF-107", "{variant}");
        }
        assert_eq!(
            fs::read(&path).unwrap(),
            before,
            "{variant} changed replay bytes"
        );
    }
}

#[test]
fn replay_rechecks_restatement_values_claim_bodies_and_operation_versions() {
    let mut original = revision_fixture(Some("registered_comparatives"));
    original.ok(original.resolve(), ns(AVAILABLE));
    registered_cost(
        &original,
        "2031Q1",
        "2031-05-15",
        "1474.4",
        "60",
        "All-in sustaining costs ($/oz)",
    );
    let recorded = ns("2031-05-16T00:00:00Z");
    original.ok(restate(&original, "2031Q1"), recorded);
    let journal =
        DurableJournal::open_read(&original.root.join(JOURNAL), Some(original.head)).unwrap();
    let receipt = journal
        .records()
        .iter()
        .find_map(|record| match &record.entry {
            Entry::Operation(text) if text.contains("[[registered_restatement]]") => {
                Some(text.clone())
            }
            _ => None,
        })
        .unwrap();
    drop(journal);
    assert!(receipt.starts_with("schema = \"fmine.forecast-operation.v4\"\n"));

    let mut changed_value = receipt.clone();
    for field in ["value", "numerator"] {
        let from = format!("{field} = \"1474\"");
        assert_eq!(changed_value.matches(&from).count(), 1);
        changed_value = changed_value.replace(&from, &format!("{field} = \"1475\""));
    }

    let hex = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let mut claim = original.source_claim("2031Q1.xlsx:YTD!D5").claim;
    let original_id = claim.claim_id;
    let original_body = hex(&claim.canonical_body());
    assert!(receipt.contains(&format!("claim_id = \"{original_id}\"")));
    assert!(receipt.contains(&format!("claim_body = \"{original_body}\"")));
    claim.metric_key.push_str(":tampered");
    let body = claim.canonical_body();
    claim.claim_id = ObjectId::from_canonical_bytes(PrefixKind::Claim, &body);
    claim.check_id().unwrap();
    assert_ne!(claim.claim_id, original_id);
    let changed_claim = receipt
        .replace(
            &format!("claim_id = \"{original_id}\""),
            &format!("claim_id = \"{}\"", claim.claim_id),
        )
        .replace(
            &format!("claim_body = \"{original_body}\""),
            &format!("claim_body = \"{}\"", hex(&body)),
        );
    let downgraded = receipt.replacen(
        "fmine.forecast-operation.v4",
        "fmine.forecast-operation.v3",
        1,
    );

    assert!(receipt.contains("supersedes = 1\n"));
    let missing_predecessor = receipt.replace("supersedes = 1\n", "");
    let original_vintage = receipt.replace("vintage = \"2031Q1\"", "vintage = \"2030Q4\"");
    assert_ne!(original_vintage, receipt);

    for (variant, operation, expected_refusal) in [
        ("intact", receipt, None),
        ("value", changed_value, Some("FMINE-REF-507")),
        ("claim", changed_claim, Some("FMINE-REF-507")),
        ("v3", downgraded, Some("FMINE-REF-107")),
        (
            "missing_predecessor",
            missing_predecessor,
            Some("FMINE-REF-107"),
        ),
        ("original_vintage", original_vintage, Some("FMINE-REF-507")),
    ] {
        let mut recipient = revision_fixture(Some("registered_comparatives"));
        recipient.ok(recipient.resolve(), ns(AVAILABLE));
        let mut writer =
            DurableJournal::open_write(&recipient.root.join(JOURNAL), recipient.head).unwrap();
        writer
            .append(&operation, &FixedClock(recorded), |_, _| Ok(()))
            .unwrap();
        recipient.head = writer.head();
        drop(writer);
        assert!(
            DurableJournal::open_read(&recipient.root.join(JOURNAL), Some(recipient.head)).is_ok()
        );
        let before = recipient.bytes();
        let result = execute_with_clock(
            &Command::Inspect {
                journal: JOURNAL.into(),
                head: Some(recipient.head),
            },
            &recipient.root,
            &NeverClock,
        );
        if let Some(code) = expected_refusal {
            assert_ne!(result.exit_code, 0, "{variant}: {result:?}");
            let refusal = result.refusal.expect("changed receipt must refuse");
            assert_eq!(refusal.code, code, "{variant}: {refusal:?}");
            if matches!(variant, "value" | "claim") {
                assert!(
                    refusal.what.contains("source Claim does not bind"),
                    "{variant}: {refusal:?}"
                );
            }
        } else {
            assert_eq!(result.exit_code, 0, "{result:?}");
            assert!(result.payload_json.contains("\"n_outcomes\":2"));
        }
        assert_eq!(recipient.bytes(), before, "{variant} changed replay bytes");
    }
}

fn add_later_workbook(
    root: &Path,
    release: &str,
    published: Option<&str>,
    annual: MinimalSheet,
) -> Digest32 {
    let bytes = build_minimal_xlsx_styled(
        &[annual],
        Some(&MinimalStyles {
            num_fmts: vec![],
            xfs: vec![1],
        }),
    );
    let digest = sha256(&bytes);
    let file = format!("{release}.xlsx");
    fs::write(root.join("corpus").join(&file), &bytes).unwrap();
    let date = published.map_or_else(String::new, |date| {
        format!(
            "published_at = \"{date}\"\npublished_at_basis = \"FACT: invented later publication\"\n"
        )
    });
    let path = registry_path(root, ISSUER);
    let mut registry = fs::read_to_string(&path).unwrap();
    registry.push_str(&format!(
        "\n[[source]]\nfile = \"{file}\"\nkind = \"mine_stats\"\nquarter = \"{release}\"\npath = \"{file}\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{digest}\"\n{date}",
        bytes.len()
    ));
    fs::write(path, registry).unwrap();
    digest
}

fn later_sheet(production: &str) -> MinimalSheet {
    sheet(
        "YTD",
        "twelve",
        production,
        "All-in sustaining costs ($/oz)",
        "December 31",
    )
}

#[test]
fn later_releases_cannot_regress_publication_or_reuse_a_vintage_after_assessment() {
    let mut fixture = revision_fixture(Some("registered_comparatives"));
    fixture.ok(fixture.resolve(), ns(AVAILABLE));
    registered_cost(
        &fixture,
        "2031Q2",
        "2032-08-15",
        "1474.4",
        "60",
        "All-in sustaining costs ($/oz)",
    );
    fixture.ok(restate(&fixture, "2031Q2"), ns("2032-08-16T00:00:00Z"));
    assess_revision(&mut fixture, "2032-08-17T00:00:00Z", "latest-as-of");
    for release in ["2031Q2", "2031Q1"] {
        fixture.refuse(
            &restate(&fixture, release),
            ns("2032-08-18T00:00:00Z"),
            "FMINE-REF-107",
        );
    }
    // A later reporting quarter cannot override an earlier registered publication date.
    registered_cost(
        &fixture,
        "2031Q3",
        "2031-11-15",
        "1473.4",
        "60",
        "All-in sustaining costs ($/oz)",
    );
    fixture.refuse(
        &restate(&fixture, "2031Q3"),
        ns("2032-08-18T00:00:00Z"),
        "FMINE-REF-206",
    );
}

#[test]
fn later_sources_preserve_calendar_ambiguity_and_byte_guards_without_fallback() {
    for (mutation, code) in [
        ("calendar", "FMINE-REF-102"),
        ("subject", "FMINE-REF-201"),
        ("year", "FMINE-REF-201"),
        ("ambiguous", "FMINE-REF-104"),
        // A printed dash is a Nil/Unknown Claim, rejected before numeric extraction.
        ("placeholder", "FMINE-REF-202"),
        ("bytes", "FMINE-REF-505"),
    ] {
        let mut fixture = revision_fixture(Some("registered_comparatives"));
        fixture.ok(fixture.resolve(), ns(AVAILABLE));
        let mut annual = later_sheet("500.4");
        let replacement = match mutation {
            "calendar" => Some((
                "A3",
                MinimalCell::Text("For the twelve months ended June 30,".into()),
            )),
            "subject" => Some(("A5", MinimalCell::Text("Other (60%)".into()))),
            "year" => Some(("B3", MinimalCell::Number(2029.0))),
            "placeholder" => Some(("D5", MinimalCell::Text("—".into()))),
            _ => None,
        };
        if let Some((locator, value)) = replacement {
            annual
                .cells
                .iter_mut()
                .find(|(cell, _)| cell == locator)
                .unwrap()
                .1 = value;
        }
        if mutation == "ambiguous" {
            annual.cells.extend([
                ("A6".into(), MinimalCell::Text("Site A (150%)".into())),
                ("D6".into(), MinimalCell::Number(999.0)),
            ]);
        }
        add_later_workbook(&fixture.root, "2031Q4", Some("2032-02-15"), annual);
        // The alternative has a valid AISC target and distinct bytes. A malformed selected
        // release cannot fall back to it, and duplicate registry hashes cannot mask the refusal.
        add_later_workbook(
            &fixture.root,
            "2032Q4",
            Some("2033-02-15"),
            later_sheet("501.4"),
        );
        if mutation == "bytes" {
            let path = fixture.root.join("corpus/2031Q4.xlsx");
            let mut bytes = fs::read(&path).unwrap();
            bytes.push(0);
            fs::write(path, bytes).unwrap();
        }
        fixture.refuse(
            &restate(&fixture, "2031Q4"),
            ns("2033-02-16T00:00:00Z"),
            code,
        );
    }
    let mut fixture = revision_fixture(Some("registered_comparatives"));
    fixture.ok(fixture.resolve(), ns(AVAILABLE));
    add_later_workbook(&fixture.root, "2031Q4", None, later_sheet("500.4"));
    fixture.refuse(
        &restate(&fixture, "2031Q4"),
        ns("2032-02-16T00:00:00Z"),
        "FMINE-REF-202",
    );
}

/// Invented independent reported scopes; the total intentionally need not equal its two components.
fn capital_sheet(metal: &str, months: &str, site: &str, amounts: [&str; 3]) -> MinimalSheet {
    let text = |value: &str| MinimalCell::Text(value.into());
    let mut cells = vec![
        ("A1".into(), text(&format!("Mine Statistics ({metal})"))),
        ("B2".into(), text(site)),
        (
            "A3".into(),
            text(&format!("For the {months} months ended December 31,")),
        ),
        ("B3".into(), MinimalCell::Number(2030.0)),
        ("A4".into(), text("Capital expenditures ($ millions)")),
        ("A5".into(), text("Minesite sustaining")),
        ("A6".into(), text("Projects")),
        ("A7".into(), text("Total capital expenditures ($ millions)")),
    ];
    for (index, amount) in amounts.into_iter().enumerate() {
        cells.push((
            format!("B{}", index + 5),
            MinimalCell::Styled {
                raw: amount.into(),
                xf: 0,
            },
        ));
    }
    MinimalSheet {
        name: "Minestats1".into(),
        hidden: false,
        cells,
    }
}

fn capital_styles() -> MinimalStyles {
    MinimalStyles {
        num_fmts: vec![],
        xfs: vec![2],
    }
}

fn change_capital(sheet: &mut MinimalSheet, locator: &str, value: MinimalCell) {
    sheet
        .cells
        .iter_mut()
        .find(|(at, _)| at == locator)
        .unwrap()
        .1 = value;
}

#[test]
fn capital_outcomes_preserve_signed_decimals_scopes_and_offline_revision_scores() {
    use fmine_claim::AdditivityClass;
    for (metric, cell, raw, value, num, den, score, revised, revised_score) in [
        (
            "capex_sustaining_usd_m",
            "B5",
            "-12.504",
            "-12.5",
            "-25",
            "2",
            "40",
            "-21.25",
            "52.5",
        ),
        (
            "capex_projects_usd_m",
            "B6",
            "27.254",
            "27.25",
            "109",
            "4",
            "112.5",
            "-3.75",
            "40",
        ),
        (
            "capex_usd_m",
            "B7",
            "0.004",
            "0",
            "0",
            "1",
            "40",
            "2.5",
            "40",
        ),
    ] {
        for (metal, period, months) in [("Gold", "2030FY", "twelve"), ("Copper", "2030Q4", "three")]
        {
            let mut fixture = Fixture::with_vintages(
                metric,
                "attributable:3/5",
                period,
                -20,
                20,
                Some("registered_comparatives"),
            );
            fixture.replace_styled_workbook(
                &[capital_sheet(
                    metal,
                    months,
                    "Site A (60%)",
                    ["-12.504", "27.254", "0.004"],
                )],
                &capital_styles(),
            );
            let locator = format!("2030Q4.xlsx:Minestats1!{cell}");
            let source = fixture.source_claim(&locator);
            assert_eq!(source.key.unit, "usd_m");
            assert_eq!(source.claim.additivity, AdditivityClass::ExtensiveAdditive);
            assert_eq!(
                source.key.line.label,
                fmine_public::guidance::track_record::capex_definition(metric)
                    .unwrap()
                    .1
            );
            let admitted = fixture.ok(fixture.resolve(), ns(AVAILABLE));
            for expected in [
                format!("\"source_claim_id\":\"{}\"", source.claim.claim_id),
                format!("\"exact_value\":{{\"numerator\":\"{num}\",\"denominator\":\"{den}\"}}"),
            ] {
                assert!(admitted.payload_json.contains(&expected), "{admitted:?}");
            }
            let journal =
                DurableJournal::open_read(&fixture.root.join(JOURNAL), Some(fixture.head)).unwrap();
            let Entry::Operation(receipt) = &journal.records().last().unwrap().entry else {
                panic!("source admission must retain its exact receipt");
            };
            assert!(receipt.contains(&format!("stored = \"{raw}\"")));
            drop(journal);
            let original = assess_revision(&mut fixture, CUT, "first-published");
            let original_body = assessment(&original.payload_json);
            assert!(
                original_body.contains(&format!("\"value\":{value},")),
                "{original_body}"
            );
            assert!(
                original_body.contains(&format!(
                    "\"interval_score\":{{\"n_scored\":1,\"observed_mean\":{score},"
                )),
                "{original_body}"
            );
            assert!(original_body.contains(&fixture.source_digest.to_hex()));
            assert!(original_body.contains(&locator));
            let saved = digest_field(original_body, "digest");
            let saved_report = full_report(&original.payload_json).to_string();

            let bytes = build_minimal_xlsx_styled(
                &[capital_sheet(
                    metal,
                    months,
                    "Site A (60%)",
                    ["-21.254", "-3.754", "2.504"],
                )],
                Some(&capital_styles()),
            );
            register_source_bytes(&fixture, "2031Q4", "2032-02-15", &bytes);
            fixture.ok(restate(&fixture, "2031Q4"), ns("2032-02-16T00:00:00Z"));
            let latest = assess_revision(&mut fixture, "2032-02-17T00:00:00Z", "latest-as-of");
            let latest_body = assessment(&latest.payload_json);
            assert!(
                latest_body.contains(&format!("\"value\":{revised},")),
                "{latest_body}"
            );
            assert!(
                latest_body.contains(&format!(
                    "\"interval_score\":{{\"n_scored\":1,\"observed_mean\":{revised_score},"
                )),
                "{latest_body}"
            );
            assert!(latest_body.contains("\"kind\":\"restated\""));
            assert!(latest_body.contains("\"supersedes\":1"));
            assert!(latest_body.contains(&format!("2031Q4.xlsx:Minestats1!{cell}")));
            let revised_digest = digest_field(latest_body, "digest");
            let revised_report = full_report(&latest.payload_json).to_string();
            let first = assess_revision(&mut fixture, "2032-02-18T00:00:00Z", "first-published");
            assert!(assessment(&first.payload_json).contains(&format!("\"value\":{value},")));

            fs::rename(
                fixture.root.join("corpus"),
                fixture.root.join("offline-corpus"),
            )
            .unwrap();
            fs::rename(
                fixture.root.join("registries"),
                fixture.root.join("offline-registries"),
            )
            .unwrap();
            for (digest, report) in [(saved, saved_report), (revised_digest, revised_report)] {
                assert_eq!(
                    full_report(&reopen_revision(&fixture, digest).payload_json),
                    report
                );
            }
        }
    }
}

#[test]
fn capital_admission_refuses_scope_currency_ownership_ambiguity_and_altered_sources() {
    for (defect, code) in [
        ("missing_total", "FMINE-REF-201"),
        ("currency", "FMINE-REF-201"),
        ("unprinted", "FMINE-REF-105"),
        ("wrong_share", "FMINE-REF-105"),
        ("full_not_grossed_up", "FMINE-REF-105"),
        ("duplicate_sheet", "FMINE-REF-104"),
        ("duplicate_row", "FMINE-REF-208"),
        ("calendar", "FMINE-REF-102"),
        ("changed_bytes", "FMINE-REF-505"),
        ("redefined_label", "FMINE-REF-105"),
    ] {
        let ownership = match defect {
            "wrong_share" => "attributable:1/2",
            "full_not_grossed_up" => "100%",
            _ => "attributable:3/5",
        };
        let mut fixture = Fixture::new("capex_usd_m", ownership, "2030FY", -20, 20);
        let mut sheet = capital_sheet("Gold", "twelve", "Site A (60%)", ["5", "6", "11"]);
        let text = |value: &str| MinimalCell::Text(value.into());
        match defect {
            "missing_total" => sheet.cells.retain(|(at, _)| at != "A7" && at != "B7"),
            "currency" => change_capital(
                &mut sheet,
                "A7",
                text("Total capital expenditures (CAD millions)"),
            ),
            "unprinted" => change_capital(&mut sheet, "B2", text("Site A")),
            "duplicate_row" => sheet.cells.extend([
                ("A8".into(), text("Total capital expenditures ($ millions)")),
                ("B8".into(), MinimalCell::Number(12.0)),
            ]),
            "calendar" => change_capital(
                &mut sheet,
                "A3",
                text("For the twelve months ended June 30,"),
            ),
            "redefined_label" => change_capital(
                &mut sheet,
                "A7",
                text("Adjusted total capital expenditures ($ millions)"),
            ),
            _ => {}
        }
        let mut sheets = vec![sheet];
        if defect == "duplicate_sheet" {
            let mut duplicate = sheets[0].clone();
            duplicate.name = "Minestats2".into();
            sheets.push(duplicate);
        }
        fixture.replace_styled_workbook(&sheets, &capital_styles());
        if defect == "changed_bytes" {
            let path = fixture.root.join("corpus/2030Q4.xlsx");
            let mut bytes = fs::read(&path).unwrap();
            bytes.push(0);
            fs::write(path, bytes).unwrap();
        } else if defect == "redefined_label" {
            let path = registry_path(&fixture.root, ISSUER);
            let mut registry = fs::read_to_string(&path).unwrap();
            // Register every printed data row and both alias labels before testing the raw-label guard.
            registry.push_str(
                "\n[[mine_stats_label]]\nlabel = \"Adjusted total capital expenditures ($ millions)\"\n\
                 [[mine_stats_label]]\nlabel = \"Total capital expenditures ($ millions)\"\n\
                 [[mine_stats_label]]\nsection = \"Capital expenditures ($ millions)\"\nlabel = \"Minesite sustaining\"\n\
                 [[mine_stats_label]]\nsection = \"Capital expenditures ($ millions)\"\nlabel = \"Projects\"\n",
            );
            registry.push_str("\n[[mine_stats_label_alias]]\nlabel = \"Adjusted total capital expenditures ($ millions)\"\nreads_as = \"Total capital expenditures ($ millions)\"\nfirst = \"2030Q4\"\nlast = \"2030Q4\"\nevidence = \"DESIGN: invented definition substitution\"\n");
            fs::write(path, registry).unwrap();
        }
        fixture.refuse(&fixture.resolve(), ns(AVAILABLE), code);
    }
}

#[test]
fn capital_missing_originals_and_frozen_revision_permissions_keep_the_denominator() {
    let mut missing = Fixture::new("capex_usd_m", "attributable:3/5", "2030FY", -20, 20);
    let mut sheet = capital_sheet("Gold", "twelve", "Site A (60%)", ["5", "6", "11"]);
    change_capital(&mut sheet, "B7", MinimalCell::Text("—".into()));
    missing.replace_styled_workbook(&[sheet], &capital_styles());
    let admitted = missing.ok(missing.resolve(), ns(AVAILABLE));
    assert!(
        admitted
            .payload_json
            .contains("\"missing_reason\":\"not_published\"")
    );
    let report = assess_revision(&mut missing, CUT, "first-published");
    assert!(
        assessment(&report.payload_json)
            .contains("\"n_members\":1,\"n_resolved\":0,\"n_unresolved\":1")
    );
    for defect in ["missing_original", "original_only"] {
        let mut fixture = Fixture::new("capex_usd_m", "attributable:3/5", "2030FY", -20, 20);
        let original = capital_sheet("Gold", "twelve", "Site A (60%)", ["5", "6", "11"]);
        fixture.replace_styled_workbook(&[original], &capital_styles());
        if defect == "original_only" {
            fixture.ok(fixture.resolve(), ns(AVAILABLE));
        }
        let bytes = build_minimal_xlsx_styled(
            &[capital_sheet(
                "Gold",
                "twelve",
                "Site A (60%)",
                ["5", "6", "12"],
            )],
            Some(&capital_styles()),
        );
        register_source_bytes(&fixture, "2031Q4", "2032-02-15", &bytes);
        if defect == "missing_original" {
            fs::rename(
                fixture.root.join("corpus/2030Q4.xlsx"),
                fixture.root.join("corpus/2030Q4.xlsx.saved"),
            )
            .unwrap();
            fixture.refuse(
                &fixture.resolve(),
                ns("2032-02-16T00:00:00Z"),
                "FMINE-REF-506",
            );
        } else {
            let before = fixture.bytes();
            let refused = execute_with_clock(
                &restate(&fixture, "2031Q4"),
                &fixture.root,
                &FixedClock(ns("2032-02-16T00:00:00Z")),
            );
            assert_ne!(refused.exit_code, 0, "{refused:?}");
            assert_eq!(fixture.bytes(), before);
            assert!(
                DurableJournal::open_read(&fixture.root.join(JOURNAL), Some(fixture.head)).is_ok()
            );
        }
    }
}
