#![allow(clippy::expect_used, clippy::unwrap_used)]
//! End-to-end CLI tests for Hallmark `fmine reserves rollforward` and `fmine reserves render`
//! (`BD-222`, `BD-293`, `PO-HALL-1`, `PO-HALL-2`, `G-HALL-1`..`G-HALL-5`, `INV-002`).

use std::fs;
use std::path::PathBuf;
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
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn hex64(byte_ch: char) -> String {
    std::iter::repeat_n(byte_ch, 64).collect()
}

fn rollforward_worksheet(reverse_order: bool, closing_oz: &str, include_cp: bool) -> String {
    let h1 = hex64('1');
    let h2 = hex64('2');
    let h3 = hex64('3');
    let h4 = hex64('4');
    let h5 = hex64('5');
    let h6 = hex64('6');
    let h7 = hex64('7');
    let h8 = hex64('8');

    let cp_block = if include_cp {
        format!(
            r#"
[[cp_act]]
act_id = "CPA-2025"
person_ref = "QP-SME-4012"
rpo_membership = "SME Registered Member #4012"
relevant_experience_doc = "DOC-EXP-2026"
support_pack_ref = "SPK-2026-MAIN"
signature_digest = "{h7}"
date = "2026-02-27"

[[cp_decision]]
act_id = "CPA-2025"
domain = "OXIDE-PIT"
class = "proved"
rationale = "Dense 25m infill drilling"
support_pack_ref = "SPK-2026-OX"
"#
        )
    } else {
        String::new()
    };

    // Exact 2-factor Shapley lattice (v(0)=1000, v(1)=1100, v(2)=1060, v(3)=1200):
    //   factor 0 (price_deck_and_cost): phi_0 = 0.5*(100) + 0.5*(140) = 120
    //   factor 1 (model_update):        phi_1 = 0.5*(60)  + 0.5*(100) = 80
    //   sum = 200. Plus depletion = -100 => total net change = +100 (1000 -> 1100).
    let factors_and_lattice = if reverse_order {
        r#"
[[factor]]
driver_id = "SHAP-MODEL"
kind = "model_update"
note = "Updated block model"

[[factor]]
driver_id = "SHAP-PRICE"
kind = "price_deck_and_cost"
note = "Higher gold price deck"

[[lattice]]
mask = 0
metal_qty = "1000"

[[lattice]]
mask = 1
metal_qty = "1060"

[[lattice]]
mask = 2
metal_qty = "1100"

[[lattice]]
mask = 3
metal_qty = "1200"
"#
    } else {
        r#"
[[factor]]
driver_id = "SHAP-PRICE"
kind = "price_deck_and_cost"
note = "Higher gold price deck"

[[factor]]
driver_id = "SHAP-MODEL"
kind = "model_update"
note = "Updated block model"

[[lattice]]
mask = 0
metal_qty = "1000"

[[lattice]]
mask = 1
metal_qty = "1100"

[[lattice]]
mask = 2
metal_qty = "1060"

[[lattice]]
mask = 3
metal_qty = "1200"
"#
    };

    format!(
        r#"schema = "fmine.reserves-rollforward.v1"
deposit_id = "demo_pit"
kind = "reserve"
metal = "Au"
unit = "toz"
opening_id = "STMT-2024"
opening_date = "2024-12-31"
opening_price_deck = "DECK-2024"
opening_evidence_cut = "{h1}"
opening_spec_hash = "{h2}"
opening_projection_receipt = "{h3}"
closing_id = "STMT-2025"
closing_date = "2025-12-31"
closing_price_deck = "DECK-2025"
closing_evidence_cut = "{h4}"
closing_spec_hash = "{h5}"
closing_projection_receipt = "{h6}"
{cp_block}
[[opening_row]]
row_id = "ROW-OP"
domain = "OXIDE-PIT"
class = "proved"
source = "in_situ_open_pit"
route = "heap_leach"
point_of_reference = "rom_at_crusher"
tonnes = "100000"
metal_qty = "1000"

[[closing_row]]
row_id = "ROW-CL"
domain = "OXIDE-PIT"
class = "proved"
source = "in_situ_open_pit"
route = "heap_leach"
point_of_reference = "rom_at_crusher"
tonnes = "110000"
metal_qty = "{closing_oz}"

[[driver]]
driver_id = "DRV-DEPL"
kind = "depletion"
metal_delta = "-100"
note = "2025 mined depletion"
evidence_digest = "{h8}"
{factors_and_lattice}
"#
    )
}

#[test]
fn test_reserves_rollforward_shapley_and_replacement_exact_and_order_independent() {
    let tmp = TempDir::new("rollforward_ok");
    let ws_a = tmp.0.join("rf_a.toml");
    let ws_b = tmp.0.join("rf_b.toml");
    fs::write(&ws_a, rollforward_worksheet(false, "1100", true)).unwrap();
    fs::write(&ws_b, rollforward_worksheet(true, "1100", true)).unwrap();

    let (out_a, code_a) = fmine_cli::run(
        &[
            "--json".into(),
            "reserves".into(),
            "rollforward".into(),
            "--worksheet".into(),
            ws_a.to_string_lossy().into_owned(),
        ],
        &tmp.0,
    );
    assert_eq!(code_a, 0, "{out_a}");
    assert!(!out_a.trim().contains('\n'), "must be single-line NDJSON");
    let parsed_a = parse_json(out_a.as_bytes()).expect("valid JSON");
    assert_eq!(
        parsed_a.get("verb").and_then(Json::as_str),
        Some("reserves rollforward")
    );
    assert_eq!(
        parsed_a
            .get("flags")
            .and_then(|f| f.get("reserve_disclosure_claim"))
            .and_then(Json::as_bool),
        Some(false)
    );
    let data_a = parsed_a.get("payload").expect("payload");
    assert_eq!(data_a.get("closure_gap").and_then(Json::as_str), Some("0"));
    assert_eq!(data_a.get("net_change").and_then(Json::as_str), Some("100"));
    assert_eq!(
        data_a.get("replacement_net").and_then(Json::as_str),
        Some("2")
    );
    assert_eq!(
        data_a.get("replacement_gross").and_then(Json::as_str),
        Some("2")
    );
    let by_kind = data_a.get("by_kind").expect("by_kind");
    assert_eq!(
        by_kind.get("price_deck_and_cost").and_then(Json::as_str),
        Some("120")
    );
    assert_eq!(
        by_kind.get("model_update").and_then(Json::as_str),
        Some("80")
    );
    assert_eq!(
        by_kind.get("depletion").and_then(Json::as_str),
        Some("-100")
    );

    // Permuted factor order must produce identical canonical RSRF digest & JSON (PO-HALL-2).
    let (out_b, code_b) = fmine_cli::run(
        &[
            "--json".into(),
            "reserves".into(),
            "rollforward".into(),
            "--worksheet".into(),
            ws_b.to_string_lossy().into_owned(),
        ],
        &tmp.0,
    );
    assert_eq!(code_b, 0, "{out_b}");
    assert_eq!(out_a, out_b, "permuted factor order must be byte-identical");

    // Markdown output carries exact table + INV-002 no-claim banner.
    let (md, code_md) = fmine_cli::run(
        &[
            "--format".into(),
            "markdown".into(),
            "reserves".into(),
            "rollforward".into(),
            "--worksheet".into(),
            ws_a.to_string_lossy().into_owned(),
        ],
        &tmp.0,
    );
    assert_eq!(code_md, 0, "{md}");
    assert!(md.contains("# Hallmark Reserve Roll-Forward (demo_pit)"));
    assert!(md.contains("SHAP-PRICE"));
    assert!(md.contains("INV-002"));
}

#[test]
fn test_reserves_rollforward_refuses_closure_gap_and_missing_cp_act() {
    let tmp = TempDir::new("rollforward_neg");

    // 1. Non-zero closure gap (1101 instead of 1100) must refuse FMINE-REF-101 (never plug).
    let gap_path = tmp.0.join("gap.toml");
    fs::write(&gap_path, rollforward_worksheet(false, "1101", true)).unwrap();
    let (gap_out, gap_code) = fmine_cli::run(
        &[
            "--json".into(),
            "reserves".into(),
            "rollforward".into(),
            "--worksheet".into(),
            gap_path.to_string_lossy().into_owned(),
        ],
        &tmp.0,
    );
    assert_eq!(gap_code, 3, "{gap_out}");
    let parsed_gap = parse_json(gap_out.as_bytes()).expect("valid JSON");
    assert_eq!(
        parsed_gap
            .get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(Json::as_str),
        Some(RefusalCode::Conservation101.as_str())
    );

    // 2. Missing human CompetentPersonAct must refuse FMINE-REF-304 (G-HALL-3).
    let nocp_path = tmp.0.join("nocp.toml");
    fs::write(&nocp_path, rollforward_worksheet(false, "1100", false)).unwrap();
    let (nocp_out, nocp_code) = fmine_cli::run(
        &[
            "--json".into(),
            "reserves".into(),
            "rollforward".into(),
            "--worksheet".into(),
            nocp_path.to_string_lossy().into_owned(),
        ],
        &tmp.0,
    );
    assert_eq!(nocp_code, 7, "{nocp_out}");
    let parsed_nocp = parse_json(nocp_out.as_bytes()).expect("valid JSON");
    assert_eq!(
        parsed_nocp
            .get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(Json::as_str),
        Some(RefusalCode::MissingHumanToken304.as_str())
    );
}

fn render_worksheet(
    code: &str,
    lane: &str,
    confidentiality: &str,
    internal_sens: &str,
    include_cutoff: bool,
) -> String {
    let h1 = hex64('a');
    let h2 = hex64('b');
    let h3 = hex64('c');
    let h4 = hex64('d');
    let cutoff_block = if include_cutoff {
        r#"
[[cutoff]]
domain = "PV-OPEN-PIT"
metal = "AuEq"
value = "1.17"
unit = "g/t"
basis_note = "NSR cut-off at $1,500/oz Au, $21/oz Ag"
"#
    } else {
        ""
    };
    format!(
        r#"schema = "fmine.reserves-render.v1"
statement_id = "PV-RES-2025"
deposit_id = "pueblo_viejo"
effective_date = "2025-12-31"
kind = "reserve"
price_deck_ref = "PV-AU1500-AG21"
evidence_cut = "{h1}"
spec_hash = "{h2}"
projection_receipt = "{h3}"
code = "{code}"
lane = "{lane}"
ownership_basis = "project_100"
ownership_share = "60/100"
confidentiality = "{confidentiality}"
contains_internal_sensitivity = "{internal_sens}"
rounding_preset = "pueblo_viejo_2026"

[[cp_act]]
act_id = "CPA-PV-2025"
person_ref = "QP-PV-RES"
rpo_membership = "P.Eng."
relevant_experience_doc = "DOC-PV-2026"
support_pack_ref = "SPK-PV-2025"
signature_digest = "{h4}"
date = "2026-02-27"

[[cp_decision]]
act_id = "CPA-PV-2025"
domain = "PV-OPEN-PIT"
class = "proved"
rationale = "QP assigned Proved"
support_pack_ref = "SPK-PV-PIT"

[[cp_decision]]
act_id = "CPA-PV-2025"
domain = "PV-OPEN-PIT"
class = "probable"
rationale = "QP assigned Probable"
support_pack_ref = "SPK-PV-PIT"

[[metal_column]]
metal = "Au"
unit = "toz"

[[metal_column]]
metal = "Ag"
unit = "toz"
{cutoff_block}
[[row]]
row_id = "PV-PROVED"
domain = "PV-OPEN-PIT"
class = "proved"
source = "in_situ_open_pit"
route = "flotation_pox"
point_of_reference = "rom_at_crusher"
tonnes = "51400000"
metal = "Au"
unit = "toz"
metal_qty = "3740000"

[[co_metal]]
row_id = "PV-PROVED"
metal = "Ag"
unit = "toz"
metal_qty = "22400000"

[[row]]
row_id = "PV-PROBABLE"
domain = "PV-OPEN-PIT"
class = "probable"
source = "in_situ_open_pit"
route = "flotation_pox"
point_of_reference = "rom_at_crusher"
tonnes = "154600000"
metal = "Au"
unit = "toz"
metal_qty = "10260000"

[[co_metal]]
row_id = "PV-PROBABLE"
metal = "Ag"
unit = "toz"
metal_qty = "61600000"
"#
    )
}

#[test]
fn test_reserves_render_two_sig_fig_draft_banner_and_g_hall_guards() {
    let tmp = TempDir::new("render_all");

    // 1. Draft standard (jorc_2026_draft) emits DRAFT_STANDARD_BANNER (G-HALL-2) + 2-sig-fig PO-HALL-1 totals.
    let draft_path = tmp.0.join("draft.toml");
    fs::write(
        &draft_path,
        render_worksheet("jorc_2026_draft", "public", "public", "false", true),
    )
    .unwrap();
    let (out, code) = fmine_cli::run(
        &[
            "--json".into(),
            "reserves".into(),
            "render".into(),
            "--worksheet".into(),
            draft_path.to_string_lossy().into_owned(),
        ],
        &tmp.0,
    );
    assert_eq!(code, 0, "{out}");
    let parsed = parse_json(out.as_bytes()).expect("valid JSON");
    assert_eq!(
        parsed.get("verb").and_then(Json::as_str),
        Some("reserves render")
    );
    let data = parsed.get("payload").expect("payload");
    assert_eq!(
        data.get("reserve_disclosure_claim").and_then(Json::as_bool),
        Some(false)
    );
    assert_eq!(
        data.get("draft_banner").and_then(Json::as_str),
        Some(DRAFT_STANDARD_BANNER)
    );
    // Unrounded tonnes sum: 51.4 + 154.6 = 206.0 Mt -> 2 sig figs = "210".
    // Unrounded Au sum: 3.74 + 10.26 = 14.00 Moz -> 2 sig figs = "14".
    let total = data.get("primary_total").expect("primary_total");
    assert_eq!(
        total.get("rounded_tonnes").and_then(Json::as_str),
        Some("210")
    );
    let total_metals = total
        .get("metals")
        .and_then(Json::as_array)
        .expect("metals");
    assert_eq!(
        total_metals[0].get("rounded_amount").and_then(Json::as_str),
        Some("14")
    );
    assert_eq!(
        total_metals[1].get("rounded_amount").and_then(Json::as_str),
        Some("84")
    );

    let (md, md_code) = fmine_cli::run(
        &[
            "--format".into(),
            "markdown".into(),
            "reserves".into(),
            "render".into(),
            "--worksheet".into(),
            draft_path.to_string_lossy().into_owned(),
        ],
        &tmp.0,
    );
    assert_eq!(md_code, 0, "{md}");
    assert!(md.contains(DRAFT_STANDARD_BANNER));
    assert!(md.contains("Total P&P"));

    // 2. G-HALL-5: MNPI statement on public lane refuses FMINE-REF-301 (exit 7).
    let mnpi_path = tmp.0.join("mnpi.toml");
    fs::write(
        &mnpi_path,
        render_worksheet("ni_43_101", "public", "mnpi:W-RES", "false", true),
    )
    .unwrap();
    let (mnpi_out, mnpi_code) = fmine_cli::run(
        &[
            "--json".into(),
            "reserves".into(),
            "render".into(),
            "--worksheet".into(),
            mnpi_path.to_string_lossy().into_owned(),
        ],
        &tmp.0,
    );
    assert_eq!(mnpi_code, 7, "{mnpi_out}");
    let p_mnpi = parse_json(mnpi_out.as_bytes()).expect("valid JSON");
    assert_eq!(
        p_mnpi
            .get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(Json::as_str),
        Some(RefusalCode::MnpiWall301.as_str())
    );

    // 3. G-HALL-5: internal sensitivity on public lane refuses FMINE-REF-301 (exit 7).
    let sens_path = tmp.0.join("sens.toml");
    fs::write(
        &sens_path,
        render_worksheet("ni_43_101", "public", "public", "true", true),
    )
    .unwrap();
    let (sens_out, sens_code) = fmine_cli::run(
        &[
            "--json".into(),
            "reserves".into(),
            "render".into(),
            "--worksheet".into(),
            sens_path.to_string_lossy().into_owned(),
        ],
        &tmp.0,
    );
    assert_eq!(sens_code, 7, "{sens_out}");
    let p_sens = parse_json(sens_out.as_bytes()).expect("valid JSON");
    assert_eq!(
        p_sens
            .get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(Json::as_str),
        Some(RefusalCode::MnpiWall301.as_str())
    );

    // 4. G-HALL-4: SEC S-K 1300 without cut-off refuses FMINE-REF-109 (exit 3).
    let sk_path = tmp.0.join("sk1300.toml");
    fs::write(
        &sk_path,
        render_worksheet("sk_1300", "public", "public", "false", false),
    )
    .unwrap();
    let (sk_out, sk_code) = fmine_cli::run(
        &[
            "--json".into(),
            "reserves".into(),
            "render".into(),
            "--worksheet".into(),
            sk_path.to_string_lossy().into_owned(),
        ],
        &tmp.0,
    );
    assert_eq!(sk_code, 3, "{sk_out}");
    let p_sk = parse_json(sk_out.as_bytes()).expect("valid JSON");
    assert_eq!(
        p_sk.get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(Json::as_str),
        Some(RefusalCode::OutsidePhysicalDomain109.as_str())
    );

    // 5. Conflicting rounding_preset + custom override refuses FMINE-REF-109 rather than silently ignoring.
    let conflict_path = tmp.0.join("conflict.toml");
    let conflict_body = render_worksheet("ni_43_101", "public", "public", "false", true).replacen(
        "rounding_preset = \"pueblo_viejo_2026\"",
        "rounding_preset = \"pueblo_viejo_2026\"\ntonnes_sig_figs = 4",
        1,
    );
    fs::write(&conflict_path, conflict_body).unwrap();
    let (conf_out, conf_code) = fmine_cli::run(
        &[
            "--json".into(),
            "reserves".into(),
            "render".into(),
            "--worksheet".into(),
            conflict_path.to_string_lossy().into_owned(),
        ],
        &tmp.0,
    );
    assert_eq!(conf_code, 3, "{conf_out}");
    let p_conf = parse_json(conf_out.as_bytes()).expect("valid JSON");
    assert_eq!(
        p_conf
            .get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(Json::as_str),
        Some(RefusalCode::OutsidePhysicalDomain109.as_str())
    );
}
