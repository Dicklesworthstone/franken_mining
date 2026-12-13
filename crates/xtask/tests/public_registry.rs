//! Live dependency on the source registry: an altered registered file is refused with both digests, never read.
//! The registry itself is read from `registries/sources/barrick.toml`, copied into a scratch workspace.

use std::fs;
use std::path::PathBuf;

use fmine_public::run_barrick_m0_assurance;
use fmine_public::sources::{load_issuer_profile, registry_path};
use fmine_public::{Lane, run_public_assurance, sources, synthetic};

#[cfg(test)]
mod source_contract {
    use super::*;
    use fmine_public::aisc::IdentityFamily;
    use fmine_public::sources::{SourceKind, is_through_bound, registered_issuers};

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
    }

    // The field-by-field golden test against the former Rust constants passed at commit 997b65e and was removed
    // with them. What still binds the registry: registry-check (xtask), the rows' digests checked on every load,
    // and the real-corpus root pinned in `barrick_real_files_match_the_independent_reader`.

    /// The registry crate's name lists must match this crate's enums, or a checked registry could fail to map.
    #[test]
    fn test_registry_name_lists_match_enums() {
        let kinds: Vec<&str> = SourceKind::ALL.iter().map(|k| k.as_str()).collect();
        assert_eq!(kinds, fmine_registry::sources::SOURCE_KINDS);
        let families: Vec<&str> = IdentityFamily::ALL.iter().map(|f| f.as_str()).collect();
        assert_eq!(families, fmine_registry::sources::IDENTITY_FAMILIES);
    }

    #[test]
    fn test_through_filters_by_quarter() {
        let p = load_issuer_profile(&workspace_root(), "barrick").expect("barrick registry");
        let all = p.sources.len();
        let h1_2025 = p.clone().through("2025Q2").expect("rows remain");
        assert_eq!(h1_2025.through.as_deref(), Some("2025Q2"));
        assert!(h1_2025.sources.len() < all);
        assert!(
            h1_2025
                .sources
                .iter()
                .all(|s| s.quarter.as_str() <= "2025Q2")
        );
        assert!(h1_2025.sources.iter().any(|s| s.quarter == "2025Q2"));
        assert!(
            h1_2025.restatement_notes.is_empty(),
            "E461 must not leak into an earlier cut"
        );
        assert!(h1_2025.restatement_scopes.is_empty());
        let q4_2025 = p.clone().through("2025Q4").expect("E461 release");
        assert!(
            q4_2025
                .restatement_notes
                .iter()
                .any(|note| note.id == "E461")
        );
        assert_eq!(
            q4_2025
                .restatement_scopes
                .iter()
                .filter(|scope| scope.note == "E461")
                .count(),
            18
        );
        // Order is preserved: the filtered rows are a prefix-respecting subsequence of the registry.
        let names: Vec<&str> = h1_2025
            .sources
            .iter()
            .map(|s| s.file_name.as_str())
            .collect();
        let kept: Vec<&str> = p
            .sources
            .iter()
            .filter(|s| s.quarter.as_str() <= "2025Q2")
            .map(|s| s.file_name.as_str())
            .collect();
        assert_eq!(names, kept);
        assert_eq!(p.clone().through("2099Q4").expect("all").sources.len(), all);
        let e = p.through("2023Q4").expect_err("nothing that early");
        assert_eq!((e.code, e.exit_code), ("FMINE-REF-201", 3));
        assert!(
            is_through_bound("2026Q2")
                && !is_through_bound("2026Q5")
                && !is_through_bound("2026-Q2")
        );
    }

    #[test]
    fn test_missing_or_malformed_registry_refuses_naming_file_and_line() {
        let dir =
            std::env::temp_dir().join(format!("fmine-public-registry-{}", std::process::id()));
        let sources = dir.join("registries").join("sources");
        std::fs::create_dir_all(&sources).expect("temp registry dir");
        let e = load_issuer_profile(&dir, "nobody").expect_err("no file");
        assert_eq!((e.code, e.exit_code), ("FMINE-REF-506", 5));
        assert!(e.what.contains("nobody.toml"), "{}", e.what);
        let text =
            std::fs::read_to_string(registry_path(&workspace_root(), "barrick")).expect("read");
        let broken = text.replacen("bytes = 43_668", "bytes = 43.668", 1);
        let line = broken
            .lines()
            .position(|l| l == "bytes = 43.668")
            .map(|i| i + 1)
            .expect("edited");
        std::fs::write(sources.join("barrick.toml"), broken).expect("write");
        let e = load_issuer_profile(&dir, "barrick").expect_err("float refused");
        assert!(
            e.what.contains(&format!("line {line}: ")) && e.what.contains("floats"),
            "{}",
            e.what
        );
        assert!(load_issuer_profile(&dir, "../etc").is_err());
        assert_eq!(
            registered_issuers(&workspace_root()),
            vec!["anglogold_ashanti", "barrick", "newmont"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A complete run through a TOML registry in default CI (the real-corpus runs are ignored tests): the two
/// synthetic workbooks plus a third, later Mine Stats file are written to a scratch corpus, registered by
/// digest in a generated TOML, and loaded with no code-side profile. The ledger equals the in-code synthetic
/// profile's, and `--through 2030Q1` drops the third file and leaves the ledger unchanged.
#[test]
fn test_synthetic_three_file_toml_profile_runs_end_to_end() {
    let state_codes = ["i", "ii", "iii", "iv", "v", "np"];
    let ws = std::env::temp_dir().join(format!("fmine-public-toml-e2e-{}", std::process::id()));
    let reg = synthetic::write_issuer_workspace(&ws).expect("write workspace");
    assert_eq!(reg, sources::registry_path(&ws, "synthetic"));
    let code_profile = synthetic::synthetic_profile();
    let profile = load_issuer_profile(&ws, "synthetic").expect("generated registry loads");
    assert_eq!(profile.sources.len(), 3);
    assert_eq!(profile.reconstructions, code_profile.reconstructions);
    assert_eq!(profile.missing_facts, code_profile.missing_facts);
    let r = run_public_assurance(&profile, &ws).expect("all three files verify by digest");
    let totals: Vec<usize> = state_codes.iter().map(|c| r.count_state(c)).collect();
    assert_eq!(
        totals,
        vec![40, 2, 1, 2, 5, 5],
        "same ledger as the in-code synthetic profile"
    );
    assert_eq!(r.hidden_scope.instances.len(), 5);
    assert_eq!(
        (&profile.regions, &profile.shares),
        (&code_profile.regions, &code_profile.shares)
    );
    assert_eq!(r.sources.len(), 3);
    assert_eq!(r.ledger_anchor.commit_sequence, 3);
    // The reserved issuer name keeps invented numbers out of the public lane; the same registry under
    // another name would be gate-eligible, so the name is what decides.
    assert_eq!((r.lane, r.gate_eligible()), (Lane::Synthetic, false));
    let mut renamed = profile.clone();
    renamed.issuer = "renamed".to_string();
    let public = run_public_assurance(&renamed, &ws).expect("same files");
    assert_eq!((public.lane, public.gate_eligible()), (Lane::Public, true));
    let bounded =
        run_public_assurance(&profile.through("2030Q1").expect("bound"), &ws).expect("run");
    assert_eq!(bounded.sources.len(), 2);
    assert_eq!(bounded.through.as_deref(), Some("2030Q1"));
    let totals: Vec<usize> = state_codes.iter().map(|c| bounded.count_state(c)).collect();
    assert_eq!(totals, vec![40, 2, 1, 2, 5, 5]);
    assert_ne!(
        bounded.ledger_anchor.state_root, r.ledger_anchor.state_root,
        "the source set is in the root"
    );
    let _ = std::fs::remove_dir_all(&ws);
}

#[test]
fn altered_registered_file_is_refused_with_both_digests() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let profile = load_issuer_profile(&repo, "barrick").expect("registry");
    let n = profile.sources.len();

    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("altered-workspace");
    let reg = registry_path(&root, "barrick");
    fs::create_dir_all(reg.parent().expect("registry dir")).expect("create registry dir");
    fs::copy(registry_path(&repo, "barrick"), &reg).expect("copy registry");
    let dir = root.join(&profile.corpus_dir);
    fs::create_dir_all(&dir).expect("create scratch corpus dir");
    let first = &profile.sources[0];
    // A real, parseable workbook whose bytes are not the registered ones.
    let bytes = fmine_io::xlsx::build_minimal_xlsx(&[]);
    fs::write(dir.join(&first.file_name), &bytes).expect("write altered file");

    let refusal = run_barrick_m0_assurance(&root).expect_err("an altered file must be refused");
    // The other registered files are missing, so the code is 506 (foundation I/O, exit 5, §30.1); the altered
    // file is still listed under "digest mismatch" with both digests. An altered file alone is 505, exit 8
    // (`live.rs`, `test_live_files_synthetic_all_refuse`).
    assert_eq!((refusal.code, refusal.exit_code), ("FMINE-REF-506", 5));
    let what = &refusal.what;
    assert!(
        what.contains(&format!("{n} of {n} registered barrick workbooks unusable")),
        "{what}"
    );
    assert!(what.contains(&format!(
        "digest mismatch: {} (registered {} bytes sha256 {}, found {} bytes sha256 ",
        first.file_name,
        first.bytes,
        first.sha256_hex,
        bytes.len()
    )));
    let missing = what.split("; digest mismatch").next().unwrap_or_default();
    for src in &profile.sources[1..] {
        assert!(
            missing.contains(&src.file_name),
            "{} not listed as missing",
            src.file_name
        );
    }
}

#[test]
fn sources_enrichment_sidecar_merges_typed_and_forward_compat_extensions() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let core_text = fs::read_to_string(registry_path(&repo, "barrick")).expect("read barrick.toml");
    let baseline = fmine_registry::sources::load_sources_registry(&registry_path(&repo, "barrick"))
        .expect("baseline barrick registry");
    assert!(baseline.enrichment.is_none(), "no sidecar in repo baseline");

    let linked = baseline
        .sources
        .iter()
        .find(|s| {
            s.filed_reconciliation
                .as_ref()
                .and_then(|f| f.operating_ownership_pdf_sha256.as_ref())
                .is_some()
        })
        .expect("barrick has operating_ownership_pdf_sha256");
    let op_pdf = linked
        .filed_reconciliation
        .as_ref()
        .and_then(|f| f.operating_ownership_pdf_sha256.clone())
        .expect("op pdf digest");

    // Simulate a frozen blind-intake barrick.toml with the enrichment field stripped into barrick.enrich.toml.
    let needle = format!("operating_ownership_pdf_sha256 = \"{op_pdf}\"\n");
    let stripped = core_text.replacen(&needle, "", 1);
    assert_ne!(stripped, core_text);

    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("enrich-sidecar-ok");
    let _cleanup = Cleanup(root.clone());
    let _ = fs::remove_dir_all(&root);
    let reg = registry_path(&root, "barrick");
    fs::create_dir_all(reg.parent().expect("registry dir")).expect("mkdir");
    fs::write(&reg, &stripped).expect("write stripped barrick.toml");
    let sidecar = fmine_registry::sources::enrichment_path(&reg);
    let sidecar_text = format!(
        "schema = \"{}\"\nissuer = \"barrick\"\next_batch = \"2026Q4-rehearsal\"\n\n\
         [[source_enrichment]]\nfile = \"{}\"\nsha256 = \"{}\"\n\
         operating_ownership_pdf_sha256 = \"{}\"\n\
         ext_note = \"forward-compatible enrichment\"\next_rev = 2\n\n\
         [[ext_future_audit]]\nkey = \"opaque\"\n",
        fmine_registry::sources::SOURCES_ENRICH_SCHEMA,
        linked.file,
        linked.sha256,
        op_pdf
    );
    fs::write(&sidecar, &sidecar_text).expect("write sidecar");

    assert_eq!(
        fmine_public::sources::registered_issuers(&root),
        vec!["barrick".to_string()],
        "sidecar file must never register as a second issuer"
    );
    let loaded = fmine_registry::sources::load_sources_registry(&reg).expect("load with sidecar");
    let merged_src = loaded
        .sources
        .iter()
        .find(|s| s.file == linked.file)
        .expect("merged source");
    assert_eq!(
        merged_src
            .filed_reconciliation
            .as_ref()
            .and_then(|f| f.operating_ownership_pdf_sha256.as_deref()),
        Some(op_pdf.as_str())
    );
    let enrich = loaded.enrichment.as_ref().expect("enrichment attached");
    assert_eq!(
        enrich.sha256,
        fmine_core::hash::sha256(sidecar_text.as_bytes()).to_hex()
    );
    assert_eq!(
        enrich.top_extensions.get("ext_batch").map(String::as_str),
        Some("2026Q4-rehearsal")
    );
    assert_eq!(
        enrich.source_extensions[&linked.file]["ext_note"],
        "forward-compatible enrichment"
    );
    assert_eq!(enrich.source_extensions[&linked.file]["ext_rev"], "2");
    assert_eq!(
        enrich.extension_tables,
        vec!["ext_future_audit".to_string()]
    );
    let mut loaded = loaded;
    let dup_err = fmine_registry::sources::apply_sources_enrichment(&mut loaded, &sidecar_text)
        .expect_err("double enrichment must refuse");
    assert!(dup_err.reason.contains("already applied"), "{dup_err}");

    // Public profile loader must also admit the enriched registry cleanly.
    let profile = load_issuer_profile(&root, "barrick").expect("profile with sidecar");
    assert_eq!(profile.sources.len(), baseline.sources.len());
}

#[test]
fn sources_enrichment_sidecar_refuses_typos_mismatched_sha_and_core_conflicts() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let core_text = fs::read_to_string(registry_path(&repo, "barrick")).expect("read barrick.toml");
    let baseline = fmine_registry::sources::parse_sources_registry(&core_text).expect("parse core");
    let first = &baseline.sources[0];

    // Core [[source]] still refuses unknown keys, even ext_-prefixed ones.
    let bad_core = core_text.replacen(
        &format!("file = \"{}\"\n", first.file),
        &format!("file = \"{}\"\next_leak = \"nope\"\n", first.file),
        1,
    );
    assert!(
        fmine_registry::sources::parse_sources_registry(&bad_core).is_err(),
        "core [[source]] must remain strictly fail-closed"
    );

    let cases: [(&str, String, &str); 5] = [
        (
            "non-ext key typo",
            format!(
                "schema = \"fmine.sources.enrich.v1\"\nissuer = \"barrick\"\n\n\
                 [[source_enrichment]]\nfile = \"{}\"\nsha256 = \"{}\"\ntypo = \"x\"\n",
                first.file, first.sha256
            ),
            "unknown key",
        ),
        (
            "non-ext table typo",
            "schema = \"fmine.sources.enrich.v1\"\nissuer = \"barrick\"\n\n\
             [[future_table]]\nk = \"v\"\n"
                .to_string(),
            "unknown enrichment table",
        ),
        (
            "mismatched sha256",
            format!(
                "schema = \"fmine.sources.enrich.v1\"\nissuer = \"barrick\"\n\n\
                 [[source_enrichment]]\nfile = \"{}\"\nsha256 = \"{}\"\n",
                first.file,
                "0".repeat(64)
            ),
            "does not match core source",
        ),
        (
            "unregistered results_release pdf",
            format!(
                "schema = \"fmine.sources.enrich.v1\"\nissuer = \"barrick\"\n\n\
                 [[source_enrichment]]\nfile = \"{}\"\nsha256 = \"{}\"\n\
                 operating_ownership_pdf_sha256 = \"{}\"\n",
                first.file,
                first.sha256,
                "f".repeat(64)
            ),
            "results_release",
        ),
        (
            "wrong issuer",
            "schema = \"fmine.sources.enrich.v1\"\nissuer = \"other\"\n".to_string(),
            "does not match",
        ),
    ];
    for (label, text, needle) in cases {
        let mut reg = baseline.clone();
        let err =
            fmine_registry::sources::apply_sources_enrichment(&mut reg, &text).expect_err(label);
        assert!(
            err.reason.contains(needle),
            "{label}: expected {needle:?} in {:?}",
            err.reason
        );
    }

    // Core conflict on operating_ownership_pdf_sha256 refuses.
    let linked = baseline
        .sources
        .iter()
        .find(|s| {
            s.filed_reconciliation
                .as_ref()
                .and_then(|f| f.operating_ownership_pdf_sha256.as_ref())
                .is_some()
        })
        .expect("linked source");
    let conflict = format!(
        "schema = \"fmine.sources.enrich.v1\"\nissuer = \"barrick\"\n\n\
         [[source_enrichment]]\nfile = \"{}\"\nsha256 = \"{}\"\n\
         operating_ownership_pdf_sha256 = \"{}\"\n",
        linked.file,
        linked.sha256,
        "b".repeat(64)
    );
    let mut reg = baseline.clone();
    let err = fmine_registry::sources::apply_sources_enrichment(&mut reg, &conflict)
        .expect_err("conflict must refuse");
    assert!(err.reason.contains("conflicts with core source"), "{err}");

    // Bare `ext_` key and `[[ext_]]` table are refused.
    for bad_ext in [
        "schema = \"fmine.sources.enrich.v1\"\nissuer = \"barrick\"\next_ = \"nope\"\n",
        "schema = \"fmine.sources.enrich.v1\"\nissuer = \"barrick\"\n\n[[ext_]]\nk = \"v\"\n",
    ] {
        let mut r = baseline.clone();
        assert!(
            fmine_registry::sources::apply_sources_enrichment(&mut r, bad_ext).is_err(),
            "bare ext_ must refuse: {bad_ext}"
        );
    }

    // Atomic rollback: row 1 valid operating_ownership_pdf_sha256 + row 2 invalid must leave `reg` unchanged.
    let op_pdf = linked
        .filed_reconciliation
        .as_ref()
        .and_then(|f| f.operating_ownership_pdf_sha256.clone())
        .expect("op pdf digest");
    let stripped = core_text.replacen(
        &format!("operating_ownership_pdf_sha256 = \"{op_pdf}\"\n"),
        "",
        1,
    );
    let mut atomic_reg =
        fmine_registry::sources::parse_sources_registry(&stripped).expect("parse stripped");
    let before = atomic_reg.clone();
    let other = baseline
        .sources
        .iter()
        .find(|s| s.file != linked.file)
        .expect("second source");
    let partial = format!(
        "schema = \"fmine.sources.enrich.v1\"\nissuer = \"barrick\"\n\n\
         [[source_enrichment]]\nfile = \"{}\"\nsha256 = \"{}\"\n\
         operating_ownership_pdf_sha256 = \"{op_pdf}\"\n\n\
         [[source_enrichment]]\nfile = \"{}\"\nsha256 = \"{}\"\n",
        linked.file,
        linked.sha256,
        other.file,
        "0".repeat(64)
    );
    let err = fmine_registry::sources::apply_sources_enrichment(&mut atomic_reg, &partial)
        .expect_err("row 2 mismatch must fail");
    assert!(err.reason.contains("does not match core source"), "{err}");
    assert_eq!(
        atomic_reg, before,
        "failed enrichment must not partially mutate earlier sources"
    );
}
