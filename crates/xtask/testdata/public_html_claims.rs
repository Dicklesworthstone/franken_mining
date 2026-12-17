//! Invented, source-bound filings. These tests establish extraction behavior, not issuer corpus coverage.

#![cfg(test)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_core::hash::sha256;
use fmine_public::html::{HtmlClaimsReport, run};
use fmine_public::key::{NilReason, OwnershipBasis, PublicValue, ShareSource, StatusKind};
use fmine_registry::sources::parse_sources_registry;

const HTML: &str = "<html><body><table>\n\
<tr><th colspan=\"4\">Site A</th></tr>\n\
<tr><th colspan=\"4\">Attributable (60%)</th></tr>\n\
<tr><th>Metric</th><th>2025Q1</th><th>2025Q2</th><th>Unit</th></tr>\n\
<tr><th>AISC</th><td>10.00</td><td>9,007,199,254,740,993.25</td><th>US$/oz sold</th></tr>\n\
<tr><th>TCC</th><td>&mdash;</td><td>n/a</td><th>US$/oz sold</th></tr>\n\
<tr><th>Gold-equivalent production</th><td>321.00</td><td>1,234.50</td><th>koz</th></tr>\n\
<tr><th>Head grade</th><td>1.20</td><td>4.50</td><th>g/t</th></tr>\n\
<tr><th>Recovery</th><td></td><td>0</td><th>%</th></tr>\n\
<tr><th>Gold production</th><td>123.40</td><td>125.50</td><th>koz</th></tr>\n\
<tr><th>Gold sales</th><td>120.20</td><td>127.80</td><th>koz</th></tr>\n\
<tr><th>Copper production</th><td>12.340</td><td>13.560</td><th>kt</th></tr>\n\
<tr><th>Copper C1 cash costs</th><td>1.75</td><td>1.80</td><th>USD/lb sold</th></tr>\n\
<tr><th>Copper AISC</th><td>2.10</td><td>2.25</td><th>USD/lb sold</th></tr>\n\
<tr><th>Gold cost of sales</th><td>8.75</td><td>9.10</td><th>USD/oz sold</th></tr>\n\
<tr><th>Copper cost of sales</th><td>1.25</td><td>1.35</td><th>USD/lb sold</th></tr>\n\
</table></body></html>";

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "fmine-html-core-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("registries/sources")).unwrap();
        fs::create_dir_all(root.join("corpus")).unwrap();
        let fixture = Self { root };
        fixture.write_source(HTML, "");
        fs::write(fixture.root.join("mappings.toml"), mapping_rows()).unwrap();
        fixture
    }

    fn write_source(&self, source: &str, extra_registry: &str) {
        fs::write(self.root.join("corpus/filing.html"), source).unwrap();
        fs::write(
            self.root.join("registries/sources/html_example.toml"),
            registry(source, extra_registry),
        )
        .unwrap();
    }

    fn run(&self) -> HtmlClaimsReport {
        run(
            &self.root,
            "html_example",
            std::path::Path::new("mappings.toml"),
            None,
        )
        .unwrap()
    }
}

fn registry(source: &str, extra: &str) -> String {
    format!(
        "schema = \"fmine.sources.v1\"\nissuer = \"html_example\"\ncorpus_dir = \"corpus\"\n\
        retrieved_utc = \"2025-08-01T00:00:00Z\"\nurl_prefix = \"https://example.org/\"\n\
        [[subject]]\nname = \"Site A\"\n\
        [[html]]\nfile = \"filing.html\"\nrelease = \"2025Q2\"\nurl = \"https://example.org/filing.html\"\n\
        url_basis = \"fetched and verified 2025-08-01\"\npublished_at = \"2025-07-31\"\n\
        published_at_basis = \"FACT: invented fixture publication label\"\nbytes = {}\nsha256 = \"{}\"\n{extra}",
        source.len(),
        sha256(source.as_bytes()).to_hex()
    )
}

// Invented amounts and markup. The combined headings and split period arrangement follow
// the public AngloGold operating-statistics layout; this fixture is not an issuer transcription.
fn stacked_source() -> String {
    let mut html = String::new();
    for (metric, amounts) in [
        ("production", [123, 100, 345, 300]),
        ("sold", [121, 99, 340, 299]),
    ] {
        html.push_str(&format!(
            "<table>\
             <tr><td></td><td></td><td></td><td></td><td></td><td></td></tr>\
             <tr><th rowspan=\"5\"><font>G</font><font>old {metric}</font><span> (000 </span><font>ounces</font><span>)</span></th><td></td><th>Quarter</th><th>Quarter</th><th>Nine months</th><th>Nine months</th></tr>\
             <tr><td></td><th>ended</th><th>ended</th><th>ended</th><th>ended</th></tr>\
             <tr><td></td><th>Sep</th><th>Sep</th><th>Sep</th><th>Sep</th></tr>\
             <tr><td></td><th>2026</th><th>2025</th><th>2026</th><th>2025</th></tr>\
             <tr><td></td><th>Unaudited</th><th>Unaudited</th><th>Unaudited</th><th>Unaudited</th></tr>\
             <tr><td></td><td></td><td></td><td></td><td></td><td></td></tr>\
             <tr><th>Group</th><td></td><td>1000</td><td>900</td><td>3000</td><td>2900</td></tr>\
             <tr><th><font>Site A - Attributable 45%</font><sup>(1)</sup></th><td>Attributable (60%)</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>\
             <tr><th>Site B - Attributable 45%</th><td></td><td>1</td><td>1</td><td>1</td><td>1</td></tr>\
             </table>",
            amounts[0], amounts[1], amounts[2], amounts[3]
        ));
    }
    html
}

fn stacked_mappings() -> String {
    let mut text = "schema = \"fmine.html-claims.v1\"\nissuer = \"html_example\"\n".to_string();
    for (table, metric) in [(1, "production"), (2, "sold")] {
        for (column, duration, year) in [
            ("C", "Quarter", "2026"),
            ("D", "Quarter", "2025"),
            ("E", "Nine months", "2026"),
            ("F", "Nine months", "2025"),
        ] {
            text.push_str(&format!(
                "\n[[claim]]\nid = \"{metric}_{column}\"\nfile = \"filing.html\"\ntable = {table}\ncell = \"{column}9\"\n\
                 subject_cell = \"A9\"\nsubject_label = \"Site A - Attributable 45%(1)\"\n\
                 ownership_cell = \"A9\"\nownership_label = \"Site A - Attributable 45%(1)\"\n\
                 metric_cell = \"A2\"\nmetric_label = \"Gold {metric} (000 ounces)\"\n\
                 unit_cell = \"A2\"\nunit_label = \"Gold {metric} (000 ounces)\"\n\
                 period_cell = \"{column}2\"\nperiod_label = \"{duration}\"\n\
                 period_ending_cell = \"{column}3\"\nperiod_ending_label = \"ended\"\n\
                 period_month_cell = \"{column}4\"\nperiod_month_label = \"Sep\"\n\
                 period_year_cell = \"{column}5\"\nperiod_year_label = \"{year}\"\n"
            ));
        }
    }
    text
}

fn stacked_fixture(source: &str, mappings: &str) -> Fixture {
    let fixture = Fixture::new();
    fixture.write_source(source, "");
    fs::write(
        fixture.root.join("registries/sources/html_example.toml"),
        registry(source, "")
            .replace("2025Q2", "2026Q3")
            .replace("2025-07-31", "2026-11-05")
            .replace("2025-08-01", "2026-12-14"),
    )
    .unwrap();
    fs::write(fixture.root.join("mappings.toml"), mappings).unwrap();
    fixture
}

#[test]
fn combined_headings_and_stacked_periods_retain_every_original_source() {
    let source = stacked_source();
    let fixture = stacked_fixture(&source, &stacked_mappings());
    let report = fixture.run();
    assert_eq!(report.claims.len(), 8);
    assert_eq!(report.claims_digest, fixture.run().claims_digest);
    for (metric, table, values) in [
        ("production", 1, [123, 100, 345, 300]),
        ("sold", 2, [121, 99, 340, 299]),
    ] {
        for ((column, period), amount) in [
            ("C", "2026Q3"),
            ("D", "2025Q3"),
            ("E", "20269M"),
            ("F", "20259M"),
        ]
        .into_iter()
        .zip(values)
        {
            let claim = report
                .claims
                .iter()
                .find(|claim| claim.definition_id == format!("{metric}_{column}"))
                .unwrap();
            assert_eq!(claim.cell.key.subject, "Site A");
            assert_eq!(claim.cell.key.valid_period.code(), period);
            assert_eq!(claim.cell.key.reporting_vintage.release, "2026Q3");
            assert_eq!(claim.cell.key.unit, "koz");
            assert_eq!(
                claim.cell.key.line.label,
                if metric == "production" {
                    "html:gold_production_koz"
                } else {
                    "html:gold_sales_koz"
                }
            );
            assert_eq!(claim.exact_number.as_ref().unwrap().value.mantissa, amount);
            assert_eq!(
                claim.cell.key.ownership_basis,
                OwnershipBasis::Attributable {
                    num: 9,
                    den: 20,
                    source: ShareSource::Printed
                }
            );
            assert_eq!(
                claim.value_source.anchor.locator,
                format!("Table{table}!{column}9")
            );
            let (start, end) = claim.value_source.byte_range;
            assert_eq!(&source[start..end], amount.to_string());
            for (role, row) in [
                ("period", 2),
                ("period_ending", 3),
                ("period_month", 4),
                ("period_year", 5),
            ] {
                let interpretation = claim
                    .interpretations
                    .iter()
                    .find(|item| item.role == role)
                    .unwrap();
                assert_eq!(
                    interpretation.source.anchor.locator,
                    format!("Table{table}!{column}{row}")
                );
                assert!(
                    claim
                        .cell
                        .claim
                        .anchors
                        .contains(&interpretation.source.anchor)
                );
            }
            for role in ["subject", "ownership"] {
                let interpretation = claim
                    .interpretations
                    .iter()
                    .find(|item| item.role == role)
                    .unwrap();
                assert_eq!(interpretation.source.text, "Site A - Attributable 45%(1)");
                assert_eq!(
                    interpretation.source.anchor.locator,
                    format!("Table{table}!A9")
                );
            }
            assert_eq!(
                claim.value_source.anchor.artifact_sha256,
                sha256(source.as_bytes()).0
            );
            claim.cell.claim.check_id().unwrap();
        }
    }
}

#[test]
fn composite_labels_refuse_ambiguous_shares_periods_and_cross_column_or_row_mapping() {
    let source = stacked_source();
    let mappings = stacked_mappings();
    let mut controls = vec![
        (
            source.clone(),
            mappings.replacen("period_year_cell = \"C5\"", "period_year_cell = \"E5\"", 1),
        ),
        (
            source.clone(),
            mappings.replacen(
                "period_month_cell = \"C4\"",
                "period_month_cell = \"D4\"",
                1,
            ),
        ),
        (
            source.clone(),
            mappings.replacen("period_ending_label = \"ended\"\n", "", 1),
        ),
        (
            source.clone(),
            mappings.replacen("cell = \"C9\"", "cell = \"C8\"", 1),
        ),
        (
            source.clone(),
            mappings.replacen(
                "ownership_cell = \"A9\"\nownership_label = \"Site A - Attributable 45%(1)\"",
                "ownership_cell = \"B9\"\nownership_label = \"Attributable (60%)\"",
                1,
            ),
        ),
        (
            source.clone(),
            mappings.replacen(
                "ownership_cell = \"A9\"\nownership_label = \"Site A - Attributable 45%(1)\"",
                "ownership_cell = \"A10\"\nownership_label = \"Site B - Attributable 45%\"",
                1,
            ),
        ),
    ];
    for (old, new) in [
        ("Sep", "Oct"),
        ("Nine months", "Six months"),
        ("(1)", "(restated)"),
        ("45%", "45% or 50%"),
        ("ounces", "pounds"),
    ] {
        controls.push((source.replace(old, new), mappings.replace(old, new)));
    }
    for (index, (source, mappings)) in controls.into_iter().enumerate() {
        let fixture = stacked_fixture(&source, &mappings);
        let refusal = run(
            &fixture.root,
            "html_example",
            std::path::Path::new("mappings.toml"),
            None,
        )
        .unwrap_err();
        assert_eq!(
            refusal.code,
            fmine_evidence::RefusalCode::SourceCellUnusable208.as_str(),
            "control {index}: {refusal:?}"
        );
    }
}

fn mapping_rows() -> String {
    let mut text = "schema = \"fmine.html-claims.v1\"\nissuer = \"html_example\"\n".to_string();
    for (row, metric, unit) in [
        (4, "AISC", "US$/oz sold"),
        (5, "TCC", "US$/oz sold"),
        (6, "Gold-equivalent production", "koz"),
        (7, "Head grade", "g/t"),
        (8, "Recovery", "%"),
        (9, "Gold production", "koz"),
        (10, "Gold sales", "koz"),
        (11, "Copper production", "kt"),
        (12, "Copper C1 cash costs", "USD/lb sold"),
        (13, "Copper AISC", "USD/lb sold"),
        (14, "Gold cost of sales", "USD/oz sold"),
        (15, "Copper cost of sales", "USD/lb sold"),
    ] {
        for (column, period) in [("B", "2025Q1"), ("C", "2025Q2")] {
            text.push_str(&format!("\n[[claim]]\nid = \"r{row}_{column}\"\nfile = \"filing.html\"\ntable = 1\ncell = \"{column}{row}\"\n\
                subject_cell = \"B1\"\nsubject_label = \"Site A\"\nperiod_cell = \"{column}3\"\nperiod_label = \"{period}\"\n\
                metric_cell = \"A{row}\"\nmetric_label = \"{metric}\"\nunit_cell = \"D{row}\"\nunit_label = \"{unit}\"\n\
                ownership_cell = \"D2\"\nownership_label = \"Attributable (60%)\"\n"));
        }
    }
    text
}

#[test]
fn physical_and_cost_metrics_become_exact_cited_claims_with_distinct_placeholders() {
    let fixture = Fixture::new();
    let report = fixture.run();
    assert_eq!(report.claims.len(), 24);
    assert_eq!(report.claims_digest, fixture.run().claims_digest);
    let claim = |id: &str| {
        report
            .claims
            .iter()
            .find(|claim| claim.definition_id == id)
            .unwrap()
    };
    let large = claim("r4_C");
    let exact = large.exact_number.as_ref().unwrap();
    assert_eq!(
        (exact.value.mantissa, exact.value.scale),
        (900719925474099325, 2)
    );
    assert_eq!((exact.step.mantissa, exact.step.scale), (1, 2));
    assert_eq!(large.value_source.text, "9,007,199,254,740,993.25");
    let (start, end) = large.value_source.byte_range;
    assert_eq!(&HTML[start..end], "9,007,199,254,740,993.25");
    assert_eq!(large.cell.key.valid_period.code(), "2025Q2");
    assert_eq!(
        large.cell.key.ownership_basis,
        OwnershipBasis::Attributable {
            num: 3,
            den: 5,
            source: ShareSource::Printed
        }
    );
    assert_eq!(
        large.interpretations[0].source.requested_locator,
        "Table1!B1"
    );
    assert_eq!(large.interpretations[0].source.anchor.locator, "Table1!A1");
    assert_eq!(large.interpretations[4].source.anchor.locator, "Table1!A2");
    assert!(large.cell.claim.anchors.contains(&large.mapping_source));
    assert_eq!(
        large.mapping_source.artifact_sha256,
        sha256(mapping_rows().as_bytes()).0
    );
    assert!(
        large
            .cell
            .claim
            .anchors
            .iter()
            .any(|anchor| anchor.artifact_sha256 == sha256(registry(HTML, "").as_bytes()).0)
    );
    assert!(matches!(
        claim("r5_B").cell.claim.value,
        PublicValue::Nil {
            reason: NilReason::Unknown,
            ..
        }
    ));
    assert!(matches!(
        claim("r5_C").cell.claim.value,
        PublicValue::NotApplicable { .. }
    ));
    assert!(matches!(
        claim("r8_B").cell.claim.value,
        PublicValue::Missing
    ));
    assert!(matches!(
        claim("r8_C").cell.claim.value,
        PublicValue::Number { .. }
    ));
    assert_eq!(
        claim("r6_C").cell.key.line.label,
        "html:gold_equivalent_production_koz"
    );
    assert_eq!(claim("r7_B").cell.key.unit, "g_per_t");
    for (id, metric, unit, mantissa, scale) in [
        ("r9_B", "html:gold_production_koz", "koz", 12340, 2),
        ("r10_B", "html:gold_sales_koz", "koz", 12020, 2),
        ("r11_B", "html:copper_production_kt", "kt", 12340, 3),
        ("r12_B", "html:c1_usd_per_lb_sold", "usd_per_lb", 175, 2),
        ("r13_B", "html:aisc_usd_per_lb_sold", "usd_per_lb", 210, 2),
        ("r14_B", "html:cos_usd_per_oz_sold", "usd_per_oz", 875, 2),
        ("r15_B", "html:cos_usd_per_lb_sold", "usd_per_lb", 125, 2),
    ] {
        let value = claim(id);
        assert_eq!(
            (
                value.cell.key.line.label.as_str(),
                value.cell.key.unit.as_str()
            ),
            (metric, unit)
        );
        let exact = value.exact_number.as_ref().unwrap();
        assert_eq!((exact.value.mantissa, exact.value.scale), (mantissa, scale));
        assert_eq!((exact.step.mantissa, exact.step.scale), (1, scale));
        assert!(value.cell.claim.check_id().is_ok());
        assert!(
            value
                .cell
                .claim
                .anchors
                .contains(&value.value_source.anchor)
        );
        assert!(value.cell.claim.anchors.contains(&value.mapping_source));
        let (start, end) = value.value_source.byte_range;
        assert_eq!(&HTML[start..end], exact.raw);
    }
}

#[test]
fn metric_labels_cannot_swap_metals_scales_or_sold_denominators() {
    let fixture = Fixture::new();
    for (old, new) in [
        ("Gold production", "Copper production"),
        ("Gold sales", "Copper sales"),
        ("Gold production", "Production"),
        ("Gold sales", "Sales"),
        ("Copper production", "Gold production"),
        ("Copper AISC", "Gold AISC"),
        ("Copper C1 cash costs", "Gold C1 cash costs"),
        ("Gold cost of sales", "Copper cost of sales"),
        ("Copper cost of sales", "Gold cost of sales"),
        ("USD/lb sold", "USD/lb produced"),
        ("USD/lb sold", "USD/lb"),
        ("kt", "tonnes"),
        ("koz", "ounces"),
    ] {
        fixture.write_source(&HTML.replace(old, new), "");
        fs::write(
            fixture.root.join("mappings.toml"),
            mapping_rows().replace(old, new),
        )
        .unwrap();
        let refusal = run(
            &fixture.root,
            "html_example",
            std::path::Path::new("mappings.toml"),
            None,
        )
        .unwrap_err();
        assert!(
            refusal.what.contains("unsupported metric/unit labels"),
            "{old} -> {new}: {}",
            refusal.what
        );
    }
}

#[test]
fn registered_company_totals_do_not_become_site_claims() {
    let fixture = Fixture::new();
    for total in ["Total Gold", "Total Copper"] {
        let source = HTML.replace("Site A", total);
        fs::write(fixture.root.join("corpus/filing.html"), &source).unwrap();
        fs::write(
            fixture.root.join("registries/sources/html_example.toml"),
            registry(&source, "").replace("Site A", total),
        )
        .unwrap();
        fs::write(
            fixture.root.join("mappings.toml"),
            mapping_rows().replace("Site A", total),
        )
        .unwrap();
        let refusal = run(
            &fixture.root,
            "html_example",
            std::path::Path::new("mappings.toml"),
            None,
        )
        .unwrap_err();
        assert!(refusal.what.contains("company"), "{total}");
    }
}

#[test]
fn registered_status_changes_zero_to_nil_without_losing_the_printed_number() {
    let fixture = Fixture::new();
    fixture.write_source(HTML, "\n[[subject_status]]\nsubject = \"Site A\"\nstatus = \"withheld\"\nfirst = \"2025Q2\"\nevidence = \"invented source notice\"\n");
    let report = fixture.run();
    let zero = report
        .claims
        .iter()
        .find(|claim| claim.definition_id == "r8_C")
        .unwrap();
    assert!(matches!(
        zero.cell.claim.value,
        PublicValue::Nil {
            reason: NilReason::Withheld,
            ..
        }
    ));
    assert_eq!(zero.exact_number.as_ref().unwrap().value.mantissa, 0);
    assert_eq!(
        zero.cell.status_evidence.as_deref(),
        Some("invented source notice")
    );
    let positive = report
        .claims
        .iter()
        .find(|claim| claim.definition_id == "r4_C")
        .unwrap();
    assert!(matches!(
        positive.cell.claim.value,
        PublicValue::Number {
            under_status: Some(StatusKind::Withheld),
            ..
        }
    ));
}

#[test]
fn mappings_commit_interpretation_bytes_and_cannot_supply_a_replacement_amount() {
    let fixture = Fixture::new();
    let original = fixture.run();
    fs::write(
        fixture.root.join("mappings.toml"),
        format!("# a new reviewed mapping\n{}", mapping_rows()),
    )
    .unwrap();
    let changed = fixture.run();
    assert_ne!(original.definitions_sha256, changed.definitions_sha256);
    assert_ne!(
        original.claims[0].cell.claim.claim_id,
        changed.claims[0].cell.claim.claim_id
    );
    assert_eq!(
        original.claims[0].exact_number,
        changed.claims[0].exact_number
    );
    fs::write(
        fixture.root.join("mappings.toml"),
        mapping_rows().replacen("cell = \"B4\"", "cell = \"B4\"\nvalue = \"999\"", 1),
    )
    .unwrap();
    let refusal = run(
        &fixture.root,
        "html_example",
        std::path::Path::new("mappings.toml"),
        None,
    )
    .unwrap_err();
    assert!(refusal.what.contains("unknown field value"));
}

#[test]
fn labels_must_both_match_the_bytes_and_support_the_declared_semantics() {
    let fixture = Fixture::new();
    for (old, new) in [
        ("AISC", "potatoes"),
        ("US$/oz sold", "US$/oz produced"),
        ("Attributable (60%)", "60% probably"),
        ("2025Q1", "next quarter"),
    ] {
        fixture.write_source(&HTML.replace(old, new), "");
        fs::write(
            fixture.root.join("mappings.toml"),
            mapping_rows().replace(old, new),
        )
        .unwrap();
        assert!(
            run(
                &fixture.root,
                "html_example",
                std::path::Path::new("mappings.toml"),
                None
            )
            .is_err(),
            "{new}"
        );
    }
    fixture.write_source(HTML, "");
    fs::write(
        fixture.root.join("mappings.toml"),
        mapping_rows().replacen(
            "subject_label = \"Site A\"",
            "subject_label = \"Site B\"",
            1,
        ),
    )
    .unwrap();
    assert!(
        run(
            &fixture.root,
            "html_example",
            std::path::Path::new("mappings.toml"),
            None
        )
        .unwrap_err()
        .what
        .contains("subject label")
    );
}

#[test]
fn a_merged_data_origin_cannot_be_imported_as_two_independent_observations() {
    let fixture = Fixture::new();
    fixture.write_source(
        &HTML.replace(
            "<td>321.00</td><td>1,234.50</td>",
            "<td colspan=\"2\">321.00</td>",
        ),
        "",
    );
    let refusal = run(
        &fixture.root,
        "html_example",
        std::path::Path::new("mappings.toml"),
        None,
    )
    .unwrap_err();
    assert!(
        refusal
            .what
            .contains("one source-cell origin more than once")
    );
}

#[test]
fn html_registry_has_real_publication_metadata_and_no_fake_pdf_pages() {
    let valid = registry(HTML, "");
    let parsed = parse_sources_registry(&valid).unwrap();
    assert!(parsed.sources.is_empty() && parsed.documents.is_empty());
    assert_eq!(parsed.html_sources[0].dir, "corpus");
    assert_eq!(parsed.html_sources[0].release, "2025Q2");
    for changed in [
        valid.replace("release = \"2025Q2\"", "release = \"2025FY\""),
        valid.replace("2025-07-31", "2025-02-30"),
        valid.replace("FACT: invented fixture publication label", "FACT: "),
        format!("{valid}pages = 1\n"),
        format!("{valid}unknown = \"x\"\n"),
    ] {
        assert!(parse_sources_registry(&changed).is_err());
    }
    let duplicate = format!(
        "{valid}\n[[document]]\nfile = \"other.pdf\"\nkind = \"mda\"\nurl = \"https://example.org/other.pdf\"\nurl_basis = \"W1 table\"\npublished_at = \"2025-08-01\"\npublished_at_basis = \"FACT: fixture\"\npages = 1\nbytes = 1\nsha256 = \"{}\"\n",
        sha256(HTML.as_bytes()).to_hex()
    );
    assert!(
        parse_sources_registry(&duplicate)
            .unwrap_err()
            .reason
            .contains("duplicate sha256")
    );
}

const COMPANY_SOLD_HEADER: &str = "Gold sold (000s ozs attributable share)";

fn comparison_fixture(
    company: bool,
    html_cost: &str,
    workbook_cost: &str,
    sold_header: &str,
    workbook_subject: &str,
    duplicate: bool,
) -> Fixture {
    comparison_fixture_with_duplicate(
        company,
        html_cost,
        workbook_cost,
        sold_header,
        workbook_subject,
        duplicate.then_some((workbook_subject, "127.8", "99.00")),
    )
}

fn comparison_fixture_with_duplicate(
    company: bool,
    html_cost: &str,
    workbook_cost: &str,
    sold_header: &str,
    workbook_subject: &str,
    duplicate: Option<(&str, &str, &str)>,
) -> Fixture {
    use fmine_io::xlsx::{MinimalCell, MinimalSheet, MinimalStyles, build_minimal_xlsx_styled};
    let fixture = Fixture::new();
    let subject = if company { "Total Gold" } else { "Site A" };
    let ownership = if company {
        "Attributable"
    } else {
        "Attributable (60%)"
    };
    let source = HTML
        .replace("Site A", subject)
        .replace("Attributable (60%)", ownership)
        .replace("9,007,199,254,740,993.25", html_cost);
    let amount = |s: &str| {
        if s.parse::<f64>().is_err() {
            MinimalCell::Text(s.into())
        } else {
            MinimalCell::Styled {
                raw: s.into(),
                xf: 1,
            }
        }
    };
    let mut cells = vec![
        (
            "A1".into(),
            MinimalCell::Text("Summary of Operations".into()),
        ),
        (
            "A3".into(),
            MinimalCell::Text("For the three months ended June 30,".into()),
        ),
        ("B3".into(), MinimalCell::Number(2025.0)),
        (
            "B4".into(),
            MinimalCell::Text("Gold produced (000s ozs attributable share)".into()),
        ),
        ("C4".into(), MinimalCell::Text(sold_header.into())),
        (
            "D4".into(),
            MinimalCell::Text("All-In sustaining costs ($/oz)1".into()),
        ),
        ("A5".into(), MinimalCell::Text(workbook_subject.into())),
        ("B5".into(), MinimalCell::Number(130.0)),
        ("C5".into(), MinimalCell::Number(127.8)),
        ("D5".into(), amount(workbook_cost)),
    ];
    if let Some((subject, sold, cost)) = duplicate {
        cells.extend([
            ("A6".into(), MinimalCell::Text(subject.into())),
            ("B6".into(), MinimalCell::Number(130.0)),
            ("C6".into(), amount(sold)),
            ("D6".into(), amount(cost)),
        ]);
    }
    let bytes = build_minimal_xlsx_styled(
        &[MinimalSheet {
            name: "QTD".into(),
            hidden: false,
            cells,
        }],
        Some(&MinimalStyles {
            num_fmts: vec![(164, "0.00".into())],
            xfs: vec![0, 164],
        }),
    );
    fs::write(fixture.root.join("corpus/Stats.xlsx"), &bytes).unwrap();
    fs::write(fixture.root.join("corpus/filing.html"), &source).unwrap();
    let extra = format!(
        "\n[[source]]\nfile = \"Stats.xlsx\"\nkind = \"mine_stats\"\nquarter = \"2025Q2\"\npath = \"Stats.xlsx\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\n",
        bytes.len(),
        sha256(&bytes).to_hex()
    );
    fs::write(
        fixture.root.join("registries/sources/html_example.toml"),
        registry(&source, &extra).replace("Site A", subject),
    )
    .unwrap();
    let mappings = mapping_rows();
    let mappings = if company {
        let mut selected = mappings.split("[[claim]]");
        let mut result = selected.next().unwrap().to_string();
        for row in selected {
            if row.contains("id = \"r4_") || row.contains("id = \"r10_") {
                result.push_str("[[claim]]");
                result.push_str(row);
            }
        }
        result
    } else {
        mappings
    };
    fs::write(
        fixture.root.join("mappings.toml"),
        mappings
            .replace("Site A", subject)
            .replace("Attributable (60%)", ownership),
    )
    .unwrap();
    fixture
}

fn compare_fixture(
    fixture: &Fixture,
) -> (
    HtmlClaimsReport,
    fmine_public::html::HtmlWorkbookComparisons,
) {
    let html = fixture.run();
    let profile =
        fmine_public::sources::load_issuer_profile(&fixture.root, "html_example").unwrap();
    let sources = fmine_public::load_registered_sources(&profile, &fixture.root).unwrap();
    let report = fmine_public::assess(&profile, fmine_public::Lane::Public, sources);
    let comparisons = fmine_public::html::compare_workbooks(
        &profile,
        &report.sources,
        &report.mine_stats,
        &report.mine_stats_claims.claims,
        &html,
    )
    .unwrap();
    (html, comparisons)
}

fn current_aisc(
    comparisons: &fmine_public::html::HtmlWorkbookComparisons,
) -> &fmine_public::html::HtmlWorkbookComparison {
    comparisons
        .rows()
        .iter()
        .find(|row| {
            row.html.cell.key.line.label == "html:aisc_usd_per_oz_sold"
                && row.html.cell.key.valid_period.code() == "2025Q2"
        })
        .unwrap()
}

#[test]
fn company_html_keeps_attributable_perimeter_without_inventing_an_ownership_fraction() {
    use fmine_public::html::HtmlWorkbookState;
    let fixture = comparison_fixture(
        true,
        "2117.00",
        "2117",
        COMPANY_SOLD_HEADER,
        "Total Gold7",
        false,
    );
    let (html, comparisons) = compare_fixture(&fixture);
    assert_eq!(html.claims.len(), 4);
    for claim in &html.claims {
        assert_eq!(claim.cell.key.scope, fmine_public::key::Scope::Company);
        assert_eq!(claim.cell.key.ownership_basis, OwnershipBasis::Unprinted);
        let owner = claim
            .interpretations
            .iter()
            .find(|i| i.role == "ownership")
            .unwrap();
        assert_eq!(owner.source.text, "Attributable");
        assert!(owner.value.contains("no single ownership fraction"));
        assert!(claim.cell.claim.anchors.contains(&owner.source.anchor));
    }
    let row = current_aisc(&comparisons);
    assert_eq!(row.state, HtmlWorkbookState::Equal);
    assert_eq!(row.workbooks[0].locator, "Stats.xlsx:QTD!D5");
    assert_eq!(
        row.workbooks[0].key.ownership_basis,
        OwnershipBasis::Unprinted
    );
    assert_eq!(
        row.denominator_claim.as_ref().unwrap().locator,
        "Stats.xlsx:QTD!C5"
    );
    assert_eq!(row.labels.len(), 5);
    assert!(
        row.labels
            .iter()
            .any(|l| { l.role == "sold_metric" && l.text == COMPANY_SOLD_HEADER })
    );
    let json = comparisons.to_json();
    assert!(json.contains(&row.html.cell.claim.claim_id.to_string()));
    assert!(json.contains(&row.workbooks[0].claim.claim_id.to_string()));
    assert!(json.contains("fmine.html-workbook-comparisons.v1"));
    assert!(fmine_io::omf::json::parse(json.as_bytes()).is_ok());
}

#[test]
fn company_html_rejects_fractional_or_unspecified_company_perimeters_and_other_metrics() {
    for ownership in ["Attributable (60%)", "100%", "Unprinted"] {
        let fixture = comparison_fixture(
            true,
            "2117",
            "2117",
            COMPANY_SOLD_HEADER,
            "Total Gold",
            false,
        );
        let source = fs::read_to_string(fixture.root.join("corpus/filing.html"))
            .unwrap()
            .replace(">Attributable<", &format!(">{ownership}<"));
        let registry_text =
            fs::read_to_string(fixture.root.join("registries/sources/html_example.toml")).unwrap();
        let old = fs::read(fixture.root.join("corpus/filing.html")).unwrap();
        fs::write(fixture.root.join("corpus/filing.html"), &source).unwrap();
        fs::write(
            fixture.root.join("registries/sources/html_example.toml"),
            registry_text
                .replace(&sha256(&old).to_hex(), &sha256(source.as_bytes()).to_hex())
                .replace(
                    &format!("bytes = {}\n", old.len()),
                    &format!("bytes = {}\n", source.len()),
                ),
        )
        .unwrap();
        let mappings = fs::read_to_string(fixture.root.join("mappings.toml"))
            .unwrap()
            .replace(
                "ownership_label = \"Attributable\"",
                &format!("ownership_label = \"{ownership}\""),
            );
        fs::write(fixture.root.join("mappings.toml"), mappings).unwrap();
        let refusal = run(
            &fixture.root,
            "html_example",
            std::path::Path::new("mappings.toml"),
            None,
        )
        .unwrap_err();
        assert!(
            refusal.what.contains("company Total Gold"),
            "{ownership}: {refusal:?}"
        );
    }
    let fixture = comparison_fixture(
        true,
        "2117",
        "2117",
        COMPANY_SOLD_HEADER,
        "Total Gold",
        false,
    );
    fs::write(
        fixture.root.join("mappings.toml"),
        mapping_rows()
            .replace("Site A", "Total Gold")
            .replace("Attributable (60%)", "Attributable"),
    )
    .unwrap();
    assert!(
        run(
            &fixture.root,
            "html_example",
            std::path::Path::new("mappings.toml"),
            None,
        )
        .is_err()
    );
}

#[test]
fn html_comparisons_keep_every_site_claim_and_exact_values_above_float_precision() {
    use fmine_public::html::HtmlWorkbookState;
    let fixture = comparison_fixture(
        false,
        "9,007,199,254,740,993.25",
        "9007199254740993.25",
        COMPANY_SOLD_HEADER,
        "Site A (60%)",
        false,
    );
    let (html, comparisons) = compare_fixture(&fixture);
    assert_eq!(comparisons.rows().len(), html.claims.len());
    // Workbook numfmt::display follows Excel's exact 15-significant-digit displayed rule
    // (never via f64): 9007199254740993.25 displays as 9007199254740990.00 while HTML retains
    // all 18 digits (9007199254740993.25); cf. public_lint.rs:1390.
    let row = current_aisc(&comparisons);
    assert_eq!(row.state, HtmlWorkbookState::Different);
    assert!(
        comparisons
            .rows()
            .iter()
            .any(|r| r.reason == Some("unsupported_metric"))
    );
    assert!(comparisons.rows().iter().any(|r| {
        r.reason == Some("missing_workbook_counterpart")
            && r.html.cell.key.valid_period.code() == "2025Q1"
    }));
    let rendered = comparisons.to_json();
    assert!(rendered.contains("9007199254740993.25"));
    assert!(rendered.contains("9007199254740990.00"));
    for (html_shown, expected) in [
        ("9,007,199,254,740,990.00", HtmlWorkbookState::Equal),
        ("9,007,199,254,740,992.00", HtmlWorkbookState::Different),
    ] {
        let shown_fixture = comparison_fixture(
            false,
            html_shown,
            "9007199254740993.25",
            COMPANY_SOLD_HEADER,
            "Site A (60%)",
            false,
        );
        let (_, shown_cmp) = compare_fixture(&shown_fixture);
        assert_eq!(current_aisc(&shown_cmp).state, expected, "{html_shown}");
    }
}

#[test]
fn html_comparisons_distinguish_numeric_disagreement_and_unknown_source_values() {
    use fmine_public::html::HtmlWorkbookState;
    for (html, workbook, state) in [
        ("2117.00", "2117.00", HtmlWorkbookState::Equal),
        ("2117.01", "2117.00", HtmlWorkbookState::RoundingOverlap),
        ("2117.02", "2117.00", HtmlWorkbookState::Different),
        ("-25.00", "-25.00", HtmlWorkbookState::Equal),
        ("—", "—", HtmlWorkbookState::NotPublished),
        ("n/a", "n/a", HtmlWorkbookState::NotPublished),
        ("—", "2117.00", HtmlWorkbookState::Unavailable),
    ] {
        let fixture = comparison_fixture(
            true,
            html,
            workbook,
            COMPANY_SOLD_HEADER,
            "Total Gold",
            false,
        );
        let (_, comparisons) = compare_fixture(&fixture);
        assert_eq!(current_aisc(&comparisons).state, state, "{html}/{workbook}");
    }
}

#[test]
fn html_comparisons_do_not_choose_one_duplicate_workbook_or_infer_sold_ownership() {
    use fmine_public::html::HtmlWorkbookState;
    let duplicate = comparison_fixture(
        true,
        "2117",
        "2117",
        COMPANY_SOLD_HEADER,
        "Total Gold",
        true,
    );
    let (_, comparisons) = compare_fixture(&duplicate);
    let row = current_aisc(&comparisons);
    assert_eq!(row.state, HtmlWorkbookState::Unavailable);
    assert_eq!(row.reason, Some("ambiguous_workbook_counterpart"));
    assert_eq!(row.workbooks.len(), 2);
    for (company, subject, header) in [
        (true, "Total Gold", "Gold sold (000s ozs)"),
        (true, "Total Gold (100%)", COMPANY_SOLD_HEADER),
        (false, "Site A (75%)", COMPANY_SOLD_HEADER),
    ] {
        let fixture = comparison_fixture(company, "2117", "2117", header, subject, false);
        let (_, comparisons) = compare_fixture(&fixture);
        assert_eq!(
            current_aisc(&comparisons).state,
            HtmlWorkbookState::Unavailable
        );
    }
}

#[test]
fn html_comparisons_keep_relevant_reader_and_keying_refusals_before_selecting_a_survivor() {
    use fmine_public::html::HtmlWorkbookState;
    for (subject, sold, cost, relevant) in [
        ("Site A (120%)", "127.8", "99.00", true),
        ("Site A (60%)", "unreadable", "unreadable", true),
        ("Site B (120%)", "127.8", "99.00", false),
        ("Site B (60%)", "unreadable", "unreadable", false),
    ] {
        let fixture = comparison_fixture_with_duplicate(
            false,
            "2117",
            "2117",
            COMPANY_SOLD_HEADER,
            "Site A (60%)",
            Some((subject, sold, cost)),
        );
        let (_, comparisons) = compare_fixture(&fixture);
        let row = current_aisc(&comparisons);
        assert_eq!(row.workbooks.len(), 1);
        if relevant {
            assert_eq!(
                row.state,
                HtmlWorkbookState::Unavailable,
                "{subject}/{cost}"
            );
            assert_eq!(row.reason, Some("unusable_workbook_candidate"));
            for cell in ["C6", "D6"] {
                assert!(row.unavailable_workbooks.iter().any(|r| {
                    r.at == format!("Stats.xlsx:QTD!{cell}")
                        && r.sha256 == row.workbooks[0].key.reporting_vintage.file_sha256
                        && !r.reason.is_empty()
                }));
            }
            let sold = comparisons
                .rows()
                .iter()
                .find(|r| {
                    r.html.cell.key.line.label == "html:gold_sales_koz"
                        && r.html.cell.key.valid_period.code() == "2025Q2"
                })
                .unwrap();
            assert_eq!(sold.state, HtmlWorkbookState::Unavailable);
            assert_eq!(sold.reason, Some("unusable_workbook_candidate"));
            assert!(comparisons.to_json().contains("Stats.xlsx:QTD!D6"));
        } else {
            assert_eq!(row.state, HtmlWorkbookState::Equal, "{subject}/{cost}");
            assert!(row.unavailable_workbooks.is_empty());
        }
        assert!(
            comparisons
                .rows()
                .iter()
                .filter(|r| { r.html.cell.key.valid_period.code() == "2025Q1" })
                .all(|r| r.unavailable_workbooks.is_empty())
        );
    }
}

#[test]
fn html_comparison_refuses_changed_existing_claims_and_moves_digest_with_source_evidence() {
    let fixture = comparison_fixture(
        true,
        "2117",
        "2117",
        COMPANY_SOLD_HEADER,
        "Total Gold",
        false,
    );
    let html = fixture.run();
    let profile =
        fmine_public::sources::load_issuer_profile(&fixture.root, "html_example").unwrap();
    let sources = fmine_public::load_registered_sources(&profile, &fixture.root).unwrap();
    let mut report = fmine_public::assess(&profile, fmine_public::Lane::Public, sources);
    let original = fmine_public::html::compare_workbooks(
        &profile,
        &report.sources,
        &report.mine_stats,
        &report.mine_stats_claims.claims,
        &html,
    )
    .unwrap();
    for mutation in 0..4 {
        let mut changed = profile.clone();
        match mutation {
            0 => changed.sources[0].sha256_hex = "1".repeat(64),
            1 => changed.sources[0].bytes += 1,
            2 => changed.sources[0].quarter = "2025Q1".into(),
            _ => changed.sources[0].url = "https://example.org/other.xlsx".into(),
        }
        assert!(
            fmine_public::html::compare_workbooks(
                &changed,
                &report.sources,
                &report.mine_stats,
                &report.mine_stats_claims.claims,
                &html,
            )
            .is_err()
        );
    }
    report
        .mine_stats_claims
        .claims
        .iter_mut()
        .find(|c| c.locator.ends_with("!D5"))
        .unwrap()
        .label_as_printed = Some("Altered".into());
    assert!(
        fmine_public::html::compare_workbooks(
            &profile,
            &report.sources,
            &report.mine_stats,
            &report.mine_stats_claims.claims,
            &html,
        )
        .is_err()
    );
    let changed = comparison_fixture(
        true,
        "2117",
        "2117",
        COMPANY_SOLD_HEADER,
        "Total Gold8",
        false,
    );
    let (_, changed) = compare_fixture(&changed);
    assert_ne!(original.digest(), changed.digest());
}

fn copper_comparison_fixture(
    subject: &str,
    ownership: &str,
    workbook_subject: &str,
    sold_header: &str,
    sales_unit: &str,
    workbook_aisc: &str,
    duplicate: Option<(&str, &str)>,
) -> Fixture {
    use fmine_io::xlsx::{MinimalCell, MinimalSheet, MinimalStyles, build_minimal_xlsx_styled};
    let fixture = Fixture::new();
    let production = if ownership == "100%" {
        "100.00"
    } else {
        "60.00"
    };
    let source = format!(
        "<table><tr><th colspan=\"3\">{subject}</th></tr>\
         <tr><th colspan=\"3\">{ownership}</th></tr>\
         <tr><th>Metric</th><th>2025Q2</th><th>Unit</th></tr>\
         <tr><th>Copper production</th><td>{production}</td><th>kt</th></tr>\
         <tr><th>Copper sales</th><td>55.00</td><th>{sales_unit}</th></tr>\
         <tr><th>Copper C1 cash costs</th><td>-1.25</td><th>USD/lb sold</th></tr>\
         <tr><th>Copper AISC</th><td>2.50</td><th>USD/lb sold</th></tr></table>"
    );
    let amount = |value: &str| {
        if value.parse::<f64>().is_ok() {
            MinimalCell::Styled {
                raw: value.into(),
                xf: 1,
            }
        } else {
            MinimalCell::Text(value.into())
        }
    };
    let mut cells = vec![
        (
            "A3".into(),
            MinimalCell::Text("For the three months ended June 30,".into()),
        ),
        ("B3".into(), MinimalCell::Number(2025.0)),
        (
            "B4".into(),
            MinimalCell::Text("Copper produced (kt 100%)".into()),
        ),
        (
            "C4".into(),
            MinimalCell::Text("Copper produced (thousands of tonnes attributable)".into()),
        ),
        ("D4".into(), MinimalCell::Text(sold_header.into())),
        (
            "E4".into(),
            MinimalCell::Text("C1 Cash Costs (1) ($/lb) (2) per sold pound (3)".into()),
        ),
        (
            "F4".into(),
            MinimalCell::Text("All-in sustaining costs1 ($/lb)2 per pound sold3".into()),
        ),
        ("A5".into(), MinimalCell::Text(workbook_subject.into())),
        ("B5".into(), amount("100.00")),
        ("C5".into(), amount("60.00")),
        ("D5".into(), amount("55.00")),
        ("E5".into(), amount("-1.25")),
        ("F5".into(), amount(workbook_aisc)),
    ];
    if let Some((subject, value)) = duplicate {
        cells.extend([
            ("A6".into(), MinimalCell::Text(subject.into())),
            ("B6".into(), amount("100.00")),
            ("C6".into(), amount("60.00")),
            ("D6".into(), amount(value)),
            ("E6".into(), amount(value)),
            ("F6".into(), amount(value)),
        ]);
    }
    let bytes = build_minimal_xlsx_styled(
        &[MinimalSheet {
            name: "QTD".into(),
            hidden: false,
            cells,
        }],
        Some(&MinimalStyles {
            num_fmts: vec![(164, "0.00".into())],
            xfs: vec![0, 164],
        }),
    );
    fs::write(fixture.root.join("corpus/Stats.xlsx"), &bytes).unwrap();
    fs::write(fixture.root.join("corpus/filing.html"), &source).unwrap();
    let registered = format!(
        "\n[[source]]\nfile = \"Stats.xlsx\"\nkind = \"mine_stats\"\nquarter = \"2025Q2\"\npath = \"Stats.xlsx\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\n",
        bytes.len(),
        sha256(&bytes).to_hex()
    );
    fs::write(
        fixture.root.join("registries/sources/html_example.toml"),
        registry(&source, &registered).replace("Site A", subject),
    )
    .unwrap();
    let mut mapping = "schema = \"fmine.html-claims.v1\"\nissuer = \"html_example\"\n".to_string();
    for (row, metric, unit) in [
        (4, "Copper production", "kt"),
        (5, "Copper sales", sales_unit),
        (6, "Copper C1 cash costs", "USD/lb sold"),
        (7, "Copper AISC", "USD/lb sold"),
    ] {
        mapping.push_str(&format!(
            "\n[[claim]]\nid = \"copper{row}\"\nfile = \"filing.html\"\ntable = 1\ncell = \"B{row}\"\n\
             subject_cell = \"A1\"\nsubject_label = \"{subject}\"\nperiod_cell = \"B3\"\nperiod_label = \"2025Q2\"\n\
             metric_cell = \"A{row}\"\nmetric_label = \"{metric}\"\nunit_cell = \"C{row}\"\nunit_label = \"{unit}\"\n\
             ownership_cell = \"A2\"\nownership_label = \"{ownership}\"\n"
        ));
    }
    fs::write(fixture.root.join("mappings.toml"), mapping).unwrap();
    fixture
}

const COPPER_SOLD_HEADER: &str = "Copper sold (kt attributable share)4";

fn copper_row<'a>(
    comparisons: &'a fmine_public::html::HtmlWorkbookComparisons,
    metric: &str,
) -> &'a fmine_public::html::HtmlWorkbookComparison {
    comparisons
        .rows()
        .iter()
        .find(|row| row.html.cell.key.line.label == format!("html:{metric}"))
        .unwrap()
}

#[test]
fn native_copper_company_and_site_metrics_compare_with_exact_source_evidence() {
    use fmine_public::html::HtmlWorkbookState;
    for (subject, ownership, printed) in [
        ("Total Copper", "Attributable", "Copper - Total7"),
        ("Site A", "Attributable (60%)", "Site A (60%)"),
    ] {
        let fixture = copper_comparison_fixture(
            subject,
            ownership,
            printed,
            COPPER_SOLD_HEADER,
            "kt",
            "2.50",
            None,
        );
        let (html, comparisons) = compare_fixture(&fixture);
        assert_eq!(html.claims.len(), 4);
        assert_eq!(comparisons.rows().len(), 4);
        for (metric, source, field, unit) in [
            ("copper_production_kt", "C5", "cu_prod_attr_kt", "kt"),
            ("copper_sales_kt", "D5", "cu_sold_attr_kt", "kt"),
            ("c1_usd_per_lb_sold", "E5", "c1_usd_per_lb", "usd_per_lb"),
            (
                "aisc_usd_per_lb_sold",
                "F5",
                "aisc_usd_per_lb",
                "usd_per_lb",
            ),
        ] {
            let row = copper_row(&comparisons, metric);
            assert_eq!(row.state, HtmlWorkbookState::Equal, "{subject}/{metric}");
            assert_eq!(row.workbooks[0].locator, format!("Stats.xlsx:QTD!{source}"));
            assert_eq!(row.workbooks[0].key.line.label, format!("summary:{field}"));
            assert_eq!(row.html.cell.key.unit, unit);
            if subject == "Total Copper" {
                assert_eq!(row.html.cell.key.scope, fmine_public::key::Scope::Company);
                assert_eq!(row.html.cell.key.ownership_basis, OwnershipBasis::Unprinted);
                assert_eq!(
                    row.workbooks[0].key.ownership_basis,
                    OwnershipBasis::Unprinted
                );
            }
            if unit == "usd_per_lb" {
                let denominator = row.denominator_claim.as_ref().unwrap();
                assert_eq!(denominator.locator, "Stats.xlsx:QTD!D5");
                assert_eq!(denominator.key.unit, "kt");
                assert!(row.labels.iter().any(|l| l.role == "sold_metric"
                    && l.text == COPPER_SOLD_HEADER
                    && l.sha256 == denominator.key.reporting_vintage.file_sha256));
            } else {
                assert!(row.denominator_claim.is_none());
            }
        }
        let (_, repeated) = compare_fixture(&fixture);
        assert_eq!(comparisons.to_json(), repeated.to_json());
        assert!(
            comparisons
                .to_json()
                .contains("native copper production and sales")
        );
        assert!(fmine_io::omf::json::parse(comparisons.to_json().as_bytes()).is_ok());
    }
}

#[test]
fn native_copper_production_preserves_project_basis_and_company_metal() {
    use fmine_public::html::HtmlWorkbookState;
    let fixture = copper_comparison_fixture(
        "Site A",
        "100%",
        "Site A (60%)",
        COPPER_SOLD_HEADER,
        "kt",
        "2.50",
        None,
    );
    let (_, comparisons) = compare_fixture(&fixture);
    let production = copper_row(&comparisons, "copper_production_kt");
    assert_eq!(production.state, HtmlWorkbookState::Equal);
    assert_eq!(production.workbooks[0].locator, "Stats.xlsx:QTD!B5");
    assert_eq!(
        production.workbooks[0].key.line.label,
        "summary:cu_prod_100_kt"
    );
    for metric in [
        "copper_sales_kt",
        "c1_usd_per_lb_sold",
        "aisc_usd_per_lb_sold",
    ] {
        assert_eq!(
            copper_row(&comparisons, metric).state,
            HtmlWorkbookState::Unavailable
        );
        assert_eq!(
            copper_row(&comparisons, metric).reason,
            Some("ownership_mismatch")
        );
    }
    for (subject, owner) in [
        ("Total Copper", "100%"),
        ("Total Copper", "Attributable (60%)"),
        ("Total Gold", "Attributable"),
    ] {
        let fixture = copper_comparison_fixture(
            subject,
            owner,
            subject,
            COPPER_SOLD_HEADER,
            "kt",
            "2.50",
            None,
        );
        let refusal = run(
            &fixture.root,
            "html_example",
            std::path::Path::new("mappings.toml"),
            None,
        )
        .unwrap_err();
        assert!(
            refusal.what.contains("company"),
            "{subject}/{owner}: {refusal:?}"
        );
    }
}

#[test]
fn native_copper_costs_require_attributable_sold_headers_in_the_same_native_unit() {
    use fmine_public::html::HtmlWorkbookState;
    for (header, available) in [
        ("Copper sold (kt attributable)", true),
        (
            "Copper sold (thousands of tonnes attributable share)2",
            true,
        ),
        ("Copper sold (kt 100%)", false),
        ("Copper sold (kt)", false),
        ("Copper sold (thousands of pounds attributable)", false),
        ("Gold sold (000s ozs attributable share)", false),
    ] {
        let fixture = copper_comparison_fixture(
            "Total Copper",
            "Attributable",
            "Total Copper",
            header,
            "kt",
            "2.50",
            None,
        );
        let (_, comparisons) = compare_fixture(&fixture);
        for metric in [
            "copper_sales_kt",
            "c1_usd_per_lb_sold",
            "aisc_usd_per_lb_sold",
        ] {
            assert_eq!(
                copper_row(&comparisons, metric).state,
                if available {
                    HtmlWorkbookState::Equal
                } else {
                    HtmlWorkbookState::Unavailable
                },
                "{header}/{metric}"
            );
        }
        assert_eq!(
            copper_row(&comparisons, "copper_production_kt").state,
            HtmlWorkbookState::Equal
        );
    }
}

#[test]
fn native_copper_comparisons_preserve_rounding_and_never_convert_printed_mlb_sales() {
    use fmine_public::html::HtmlWorkbookState;
    for (value, state) in [
        ("2.50", HtmlWorkbookState::Equal),
        ("2.51", HtmlWorkbookState::RoundingOverlap),
        ("2.52", HtmlWorkbookState::Different),
    ] {
        let fixture = copper_comparison_fixture(
            "Total Copper",
            "Attributable",
            "Total Copper",
            COPPER_SOLD_HEADER,
            "kt",
            value,
            None,
        );
        let (_, comparisons) = compare_fixture(&fixture);
        assert_eq!(
            copper_row(&comparisons, "aisc_usd_per_lb_sold").state,
            state
        );
        assert_eq!(
            copper_row(&comparisons, "c1_usd_per_lb_sold").state,
            HtmlWorkbookState::Equal
        );
    }
    let fixture = copper_comparison_fixture(
        "Site A",
        "Attributable (60%)",
        "Site A (60%)",
        COPPER_SOLD_HEADER,
        "Mlb",
        "2.50",
        None,
    );
    let (_, comparisons) = compare_fixture(&fixture);
    let sales = copper_row(&comparisons, "copper_sales_mlb");
    assert_eq!(sales.html.cell.key.unit, "Mlb");
    assert_eq!(sales.state, HtmlWorkbookState::Unavailable);
    assert_eq!(sales.reason, Some("unsupported_metric"));
    assert!(sales.workbooks.is_empty());
    assert_eq!(
        copper_row(&comparisons, "aisc_usd_per_lb_sold").state,
        HtmlWorkbookState::Equal
    );
}

#[test]
fn native_copper_comparisons_keep_refused_competitors_and_ignore_other_subjects() {
    use fmine_public::html::HtmlWorkbookState;
    for (subject, value, relevant) in [
        ("Site A (120%)", "99.00", true),
        ("Site A (60%)", "unreadable", true),
        ("Site B (120%)", "99.00", false),
        ("Site B (60%)", "unreadable", false),
    ] {
        let fixture = copper_comparison_fixture(
            "Site A",
            "Attributable (60%)",
            "Site A (60%)",
            COPPER_SOLD_HEADER,
            "kt",
            "2.50",
            Some((subject, value)),
        );
        let (_, comparisons) = compare_fixture(&fixture);
        for metric in [
            "copper_sales_kt",
            "c1_usd_per_lb_sold",
            "aisc_usd_per_lb_sold",
        ] {
            let row = copper_row(&comparisons, metric);
            if relevant {
                assert_eq!(row.state, HtmlWorkbookState::Unavailable);
                assert_eq!(row.reason, Some("unusable_workbook_candidate"));
                assert!(
                    row.unavailable_workbooks
                        .iter()
                        .any(|r| { r.at == "Stats.xlsx:QTD!D6" && !r.reason.is_empty() })
                );
            } else {
                assert_eq!(row.state, HtmlWorkbookState::Equal);
                assert!(row.unavailable_workbooks.is_empty());
            }
        }
    }
}
