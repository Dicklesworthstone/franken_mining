#![allow(clippy::expect_used, clippy::unwrap_used)]
//! End-to-end CLI tests for Hallmark `fmine reserves rollforward` and `fmine reserves render`
//! (`BD-222`, `BD-293`, `PO-HALL-1`, `PO-HALL-2`, `G-HALL-1`..`G-HALL-5`, `INV-002`).

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_evidence::RefusalCode;
use fmine_io::omf::json::{Json, parse as parse_json};
use fmine_reserves::render::DRAFT_STANDARD_BANNER;

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fmine-reserves-cli-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        Self(dir)
    }

    fn write(&self, name: &str, body: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, body).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn hex64(ch: char) -> String {
    std::iter::repeat_n(ch, 64).collect()
}

fn run_reserves(sub: &str, markdown: bool, path: &Path, cwd: &Path) -> (String, u8) {
    let mut args: Vec<String> = if markdown {
        vec!["--format".into(), "markdown".into()]
    } else {
        vec!["--json".into()]
    };
    args.extend([
        "reserves".into(),
        sub.into(),
        "--worksheet".into(),
        path.to_string_lossy().into_owned(),
    ]);
    fmine_cli::run(&args, cwd)
}

fn jstr<'a>(v: &'a Json, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Json::as_str)
}

fn expect_refusal(sub: &str, path: &Path, cwd: &Path, exit: u8, code: RefusalCode) {
    let (out, got) = run_reserves(sub, false, path, cwd);
    assert_eq!(got, exit, "{out}");
    let parsed = parse_json(out.as_bytes()).expect("valid JSON");
    assert_eq!(
        parsed.get("refusal").and_then(|r| jstr(r, "code")),
        Some(code.as_str())
    );
}

fn rollforward_worksheet(reverse_order: bool, closing_oz: &str, include_cp: bool) -> String {
    let [h1, h2, h3, h4, h5, h6, h7, h8] = ['1', '2', '3', '4', '5', '6', '7', '8'].map(hex64);
    let mut out = format!(
        "schema = \"fmine.reserves-rollforward.v1\"\ndeposit_id = \"demo_pit\"\nkind = \"reserve\"\n\
         metal = \"Au\"\nunit = \"toz\"\nopening_id = \"STMT-2024\"\nopening_date = \"2024-12-31\"\n\
         opening_price_deck = \"DECK-2024\"\nopening_evidence_cut = \"{h1}\"\nopening_spec_hash = \"{h2}\"\n\
         opening_projection_receipt = \"{h3}\"\nclosing_id = \"STMT-2025\"\nclosing_date = \"2025-12-31\"\n\
         closing_price_deck = \"DECK-2025\"\nclosing_evidence_cut = \"{h4}\"\nclosing_spec_hash = \"{h5}\"\n\
         closing_projection_receipt = \"{h6}\"\n"
    );
    if include_cp {
        let _ = write!(
            out,
            "\n[[cp_act]]\nact_id = \"CPA-2025\"\nperson_ref = \"QP-SME-4012\"\n\
             rpo_membership = \"SME Registered Member #4012\"\nrelevant_experience_doc = \"DOC-EXP-2026\"\n\
             support_pack_ref = \"SPK-2026-MAIN\"\nsignature_digest = \"{h7}\"\ndate = \"2026-02-27\"\n\
             \n[[cp_decision]]\nact_id = \"CPA-2025\"\ndomain = \"OXIDE-PIT\"\nclass = \"proved\"\n\
             rationale = \"Dense 25m infill drilling\"\nsupport_pack_ref = \"SPK-2026-OX\"\n"
        );
    }
    let _ = write!(
        out,
        "\n[[opening_row]]\nrow_id = \"ROW-OP\"\ndomain = \"OXIDE-PIT\"\nclass = \"proved\"\n\
         source = \"in_situ_open_pit\"\nroute = \"heap_leach\"\npoint_of_reference = \"rom_at_crusher\"\n\
         tonnes = \"100000\"\nmetal_qty = \"1000\"\n\
         \n[[closing_row]]\nrow_id = \"ROW-CL\"\ndomain = \"OXIDE-PIT\"\nclass = \"proved\"\n\
         source = \"in_situ_open_pit\"\nroute = \"heap_leach\"\npoint_of_reference = \"rom_at_crusher\"\n\
         tonnes = \"110000\"\nmetal_qty = \"{closing_oz}\"\n\
         \n[[driver]]\ndriver_id = \"DRV-DEPL\"\nkind = \"depletion\"\nmetal_delta = \"-100\"\n\
         note = \"2025 mined depletion\"\nevidence_digest = \"{h8}\"\n"
    );
    // Exact 2-factor Shapley lattice: phi(price)=120, phi(model)=80, plus depletion -100 => net +100.
    let (factors, lattice) = if reverse_order {
        (
            [
                ("SHAP-MODEL", "model_update", "Updated block model"),
                (
                    "SHAP-PRICE",
                    "price_deck_and_cost",
                    "Higher gold price deck",
                ),
            ],
            [(0, "1000"), (1, "1060"), (2, "1100"), (3, "1200")],
        )
    } else {
        (
            [
                (
                    "SHAP-PRICE",
                    "price_deck_and_cost",
                    "Higher gold price deck",
                ),
                ("SHAP-MODEL", "model_update", "Updated block model"),
            ],
            [(0, "1000"), (1, "1100"), (2, "1060"), (3, "1200")],
        )
    };
    for (id, kind, note) in factors {
        let _ = write!(
            out,
            "\n[[factor]]\ndriver_id = \"{id}\"\nkind = \"{kind}\"\nnote = \"{note}\"\n"
        );
    }
    for (mask, qty) in lattice {
        let _ = write!(out, "\n[[lattice]]\nmask = {mask}\nmetal_qty = \"{qty}\"\n");
    }
    out
}

fn render_worksheet(
    code: &str,
    lane: &str,
    confidentiality: &str,
    internal_sens: &str,
    include_cutoff: bool,
) -> String {
    let [h1, h2, h3, h4] = ['a', 'b', 'c', 'd'].map(hex64);
    let cutoff = if include_cutoff {
        "\n[[cutoff]]\ndomain = \"PV-OPEN-PIT\"\nmetal = \"AuEq\"\nvalue = \"1.17\"\n\
         unit = \"g/t\"\nbasis_note = \"NSR cut-off at $1,500/oz Au, $21/oz Ag\"\n"
    } else {
        ""
    };
    format!(
        "schema = \"fmine.reserves-render.v1\"\nstatement_id = \"PV-RES-2025\"\n\
         deposit_id = \"pueblo_viejo\"\neffective_date = \"2025-12-31\"\nkind = \"reserve\"\n\
         price_deck_ref = \"PV-AU1500-AG21\"\nevidence_cut = \"{h1}\"\nspec_hash = \"{h2}\"\n\
         projection_receipt = \"{h3}\"\ncode = \"{code}\"\nlane = \"{lane}\"\n\
         ownership_basis = \"project_100\"\nownership_share = \"60/100\"\n\
         confidentiality = \"{confidentiality}\"\ncontains_internal_sensitivity = \"{internal_sens}\"\n\
         rounding_preset = \"pueblo_viejo_2026\"\n\
         \n[[cp_act]]\nact_id = \"CPA-PV-2025\"\nperson_ref = \"QP-PV-RES\"\n\
         rpo_membership = \"P.Eng.\"\nrelevant_experience_doc = \"DOC-PV-2026\"\n\
         support_pack_ref = \"SPK-PV-2025\"\nsignature_digest = \"{h4}\"\ndate = \"2026-02-27\"\n\
         \n[[cp_decision]]\nact_id = \"CPA-PV-2025\"\ndomain = \"PV-OPEN-PIT\"\nclass = \"proved\"\n\
         rationale = \"QP assigned Proved\"\nsupport_pack_ref = \"SPK-PV-PIT\"\n\
         \n[[cp_decision]]\nact_id = \"CPA-PV-2025\"\ndomain = \"PV-OPEN-PIT\"\nclass = \"probable\"\n\
         rationale = \"QP assigned Probable\"\nsupport_pack_ref = \"SPK-PV-PIT\"\n\
         \n[[metal_column]]\nmetal = \"Au\"\nunit = \"toz\"\n\
         \n[[metal_column]]\nmetal = \"Ag\"\nunit = \"toz\"\n{cutoff}\
         \n[[row]]\nrow_id = \"PV-PROVED\"\ndomain = \"PV-OPEN-PIT\"\nclass = \"proved\"\n\
         source = \"in_situ_open_pit\"\nroute = \"flotation_pox\"\npoint_of_reference = \"rom_at_crusher\"\n\
         tonnes = \"51400000\"\nmetal = \"Au\"\nunit = \"toz\"\nmetal_qty = \"3740000\"\n\
         \n[[co_metal]]\nrow_id = \"PV-PROVED\"\nmetal = \"Ag\"\nunit = \"toz\"\nmetal_qty = \"22400000\"\n\
         \n[[row]]\nrow_id = \"PV-PROBABLE\"\ndomain = \"PV-OPEN-PIT\"\nclass = \"probable\"\n\
         source = \"in_situ_open_pit\"\nroute = \"flotation_pox\"\npoint_of_reference = \"rom_at_crusher\"\n\
         tonnes = \"154600000\"\nmetal = \"Au\"\nunit = \"toz\"\nmetal_qty = \"10260000\"\n\
         \n[[co_metal]]\nrow_id = \"PV-PROBABLE\"\nmetal = \"Ag\"\nunit = \"toz\"\nmetal_qty = \"61600000\"\n"
    )
}

#[test]
fn test_reserves_rollforward_shapley_and_replacement_exact_and_order_independent() {
    let tmp = TempDir::new("rollforward_ok");
    let ws_a = tmp.write("rf_a.toml", &rollforward_worksheet(false, "1100", true));
    let ws_b = tmp.write("rf_b.toml", &rollforward_worksheet(true, "1100", true));

    let (out_a, code_a) = run_reserves("rollforward", false, &ws_a, &tmp.0);
    assert_eq!(code_a, 0, "{out_a}");
    assert!(!out_a.trim().contains('\n'), "must be single-line NDJSON");
    let parsed_a = parse_json(out_a.as_bytes()).expect("valid JSON");
    assert_eq!(jstr(&parsed_a, "verb"), Some("reserves rollforward"));
    assert_eq!(
        parsed_a
            .get("flags")
            .and_then(|f| f.get("reserve_disclosure_claim"))
            .and_then(Json::as_bool),
        Some(false)
    );
    let data = parsed_a.get("payload").expect("payload");
    assert_eq!(jstr(data, "closure_gap"), Some("0"));
    assert_eq!(jstr(data, "net_change"), Some("100"));
    assert_eq!(jstr(data, "replacement_net"), Some("2"));
    assert_eq!(jstr(data, "replacement_gross"), Some("2"));
    let by_kind = data.get("by_kind").expect("by_kind");
    assert_eq!(jstr(by_kind, "price_deck_and_cost"), Some("120"));
    assert_eq!(jstr(by_kind, "model_update"), Some("80"));
    assert_eq!(jstr(by_kind, "depletion"), Some("-100"));

    // Permuted factor order must produce identical canonical RSRF digest & JSON (PO-HALL-2).
    let (out_b, code_b) = run_reserves("rollforward", false, &ws_b, &tmp.0);
    assert_eq!(code_b, 0, "{out_b}");
    assert_eq!(out_a, out_b, "permuted factor order must be byte-identical");

    let (md, code_md) = run_reserves("rollforward", true, &ws_a, &tmp.0);
    assert_eq!(code_md, 0, "{md}");
    assert!(md.contains("# Hallmark Reserve Roll-Forward (demo_pit)"));
    assert!(md.contains("SHAP-PRICE") && md.contains("INV-002"));
}

#[test]
fn test_reserves_rollforward_refuses_closure_gap_and_missing_cp_act() {
    let tmp = TempDir::new("rollforward_neg");
    let gap = tmp.write("gap.toml", &rollforward_worksheet(false, "1101", true));
    expect_refusal("rollforward", &gap, &tmp.0, 3, RefusalCode::Conservation101);

    let nocp = tmp.write("nocp.toml", &rollforward_worksheet(false, "1100", false));
    expect_refusal(
        "rollforward",
        &nocp,
        &tmp.0,
        7,
        RefusalCode::MissingHumanToken304,
    );
}

#[test]
fn test_reserves_render_two_sig_fig_draft_banner_and_g_hall_guards() {
    let tmp = TempDir::new("render_all");
    let draft = tmp.write(
        "draft.toml",
        &render_worksheet("jorc_2026_draft", "public", "public", "false", true),
    );
    let (out, code) = run_reserves("render", false, &draft, &tmp.0);
    assert_eq!(code, 0, "{out}");
    let parsed = parse_json(out.as_bytes()).expect("valid JSON");
    assert_eq!(jstr(&parsed, "verb"), Some("reserves render"));
    let data = parsed.get("payload").expect("payload");
    assert_eq!(
        data.get("reserve_disclosure_claim").and_then(Json::as_bool),
        Some(false)
    );
    assert_eq!(jstr(data, "draft_banner"), Some(DRAFT_STANDARD_BANNER));
    // Unrounded sums: 51.4 + 154.6 = 206.0 Mt -> "210"; Au 14.00 -> "14"; Ag 84.0 -> "84" (PO-HALL-1).
    let total = data.get("primary_total").expect("primary_total");
    assert_eq!(jstr(total, "rounded_tonnes"), Some("210"));
    let metals = total
        .get("metals")
        .and_then(Json::as_array)
        .expect("metals");
    assert_eq!(jstr(&metals[0], "rounded_amount"), Some("14"));
    assert_eq!(jstr(&metals[1], "rounded_amount"), Some("84"));

    let (md, md_code) = run_reserves("render", true, &draft, &tmp.0);
    assert_eq!(md_code, 0, "{md}");
    assert!(md.contains(DRAFT_STANDARD_BANNER) && md.contains("Total P&P"));

    // G-HALL-5: MNPI & internal sensitivity walls on public lane -> FMINE-REF-301 (exit 7).
    let mnpi = tmp.write(
        "mnpi.toml",
        &render_worksheet("ni_43_101", "public", "mnpi:W-RES", "false", true),
    );
    expect_refusal("render", &mnpi, &tmp.0, 7, RefusalCode::MnpiWall301);

    let sens = tmp.write(
        "sens.toml",
        &render_worksheet("ni_43_101", "public", "public", "true", true),
    );
    expect_refusal("render", &sens, &tmp.0, 7, RefusalCode::MnpiWall301);

    // G-HALL-4: SEC S-K 1300 without cut-off -> FMINE-REF-109 (exit 3).
    let sk = tmp.write(
        "sk1300.toml",
        &render_worksheet("sk_1300", "public", "public", "false", false),
    );
    expect_refusal(
        "render",
        &sk,
        &tmp.0,
        3,
        RefusalCode::OutsidePhysicalDomain109,
    );

    // Conflicting rounding_preset + custom override -> FMINE-REF-109 (exit 3).
    let conflict = tmp.write(
        "conflict.toml",
        &render_worksheet("ni_43_101", "public", "public", "false", true).replacen(
            "rounding_preset = \"pueblo_viejo_2026\"",
            "rounding_preset = \"pueblo_viejo_2026\"\ntonnes_sig_figs = 4",
            1,
        ),
    );
    expect_refusal(
        "render",
        &conflict,
        &tmp.0,
        3,
        RefusalCode::OutsidePhysicalDomain109,
    );
}
