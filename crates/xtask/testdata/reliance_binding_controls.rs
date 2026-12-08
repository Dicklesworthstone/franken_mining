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
        let report = match issuer {
            None => fmine_public::run_synthetic_assurance(&[]).expect("synthetic"),
            Some(i) => {
                let profile = fmine_public::load_issuer_profile(&root, i).expect("profile");
                fmine_public::run_public_assurance(&profile, &root).expect("registered")
            }
        };
        assert_eq!(p.envelope, crate::report_envelope(&report, None));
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
        finish(report, Inputs::new(), None)
            .expect_err("source packet integrity refusal must block issuance")
            .code,
        "FMINE-REF-208"
    );
}

#[test]
fn optional_recovery_claims_and_references_are_complete_without_label_downgrades() {
    let mut report = fmine_public::run_synthetic_assurance(&[]).expect("base");
    let base = claims(&report).expect("base claims").0;
    report.recovery = Some(fmine_public::recovery::run_synthetic().expect("recovery"));
    let bound = claims(&report).expect("all claims").0;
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
        claims(&report).expect_err("private output").code,
        "FMINE-REF-301"
    );
    let r = report.recovery.as_mut().expect("recovery");
    r.fit = public_fit;
    r.fit.stale = true;
    assert_eq!(
        claims(&report).expect_err("stale output").code,
        "FMINE-REF-202"
    );
    let r = report.recovery.as_mut().expect("recovery");
    r.fit.stale = false;
    r.fit.metric_key.push_str(".mutated");
    assert_eq!(
        claims(&report).expect_err("mutated output").code,
        "FMINE-REF-507"
    );
}

#[test]
fn pdf_transcriptions_use_captured_registry_bytes_and_the_same_tie_engine() {
    let root = workspace();
    let path = root.join("registries/sources/synthetic.toml");
    let mut sources = std::fs::read_to_string(&path).expect("registry");
    let mut entries = "schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n".to_string();
    for name in ["one.pdf", "two.pdf"] {
        let bytes = format!("Invented document {name}");
        let digest = sha256(bytes.as_bytes()).to_hex();
        std::fs::write(root.join("corpus").join(name), &bytes).expect("document");
        sources.push_str(&format!("\n[[document]]\nfile = \"{name}\"\nkind = \"mda\"\nurl = \"https://example.invalid/{name}\"\nurl_basis = \"W1 table\"\npublished_at = \"2030-01-01\"\npublished_at_basis = \"FACT: invented fixture date\"\npages = 1\nbytes = {}\nsha256 = \"{digest}\"\n", bytes.len()));
        for reader in ["reader-a", "reader-b"] {
            entries.push_str(&format!("\n[[entry]]\ndoc = \"{name}\"\ndoc_sha256 = \"{digest}\"\npage = 1\ntable = \"Invented\"\nrow = \"total\"\ncol = \"amount\"\ntoken = \"10\"\nquantity = \"synthetic_total\"\nunit = \"usd_m\"\nbasis = \"100%\"\nperiod = \"2030FY\"\nreader = \"{reader}\"\n"));
        }
    }
    std::fs::write(&path, sources).expect("document registry");
    std::fs::create_dir_all(root.join("registries/transcriptions")).expect("transcription dir");
    let path = root.join("registries/transcriptions/synthetic.toml");
    std::fs::write(&path, &entries).expect("transcriptions");
    let first = prepare(&root, Some("synthetic"), None).expect("transcribed");
    let profile = fmine_public::load_issuer_profile(&root, "synthetic").expect("profile");
    let report = fmine_public::run_public_assurance(&profile, &root).expect("same pipeline");
    assert!(
        report
            .transcriptions
            .as_ref()
            .expect("transcription report")
            .tie
            .is_some()
    );
    assert_eq!(first.envelope, crate::report_envelope(&report, None));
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
    let report = fmine_public::run_public_assurance(&profile, &root).expect("preview report");
    let receipt = report.company_figures.as_ref().expect("company figures");
    assert_eq!(receipt.figures().len(), 4);
    let prepared = prepare(&root, Some("synthetic"), None).expect("all-period company issuance");
    assert_eq!(prepared.envelope, crate::report_envelope(&report, None));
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
    let bounded_report =
        fmine_public::run_public_assurance(&bounded_profile, &root).expect("bounded report");
    assert!(bounded_report.company_figures.is_none());
    assert_eq!(
        bounded.envelope,
        crate::report_envelope(&bounded_report, None)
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
    let envelope = crate::report_envelope(&report, None);
    assert!(
        envelope
            .payload_json
            .contains(&comparison.claim_id.to_string())
    );
    let prepared = finish(report, Inputs::new(), None).expect("issued comparison");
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
