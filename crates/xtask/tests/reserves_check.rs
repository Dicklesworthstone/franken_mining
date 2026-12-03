//! End-to-end tests for `xtask reserves-check` over `fmine-reserves`
//! (`BD-222`/`PO-HALL-2`, `BD-293`/`PO-HALL-1`, `BD-294`/`G-HALL-6`, advancing `bd-070`/`bd-063`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_evidence::RefusalCode;
use xtask::reserves::{parse_reserves_check_args, run_reserves_check};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fmine-xtask-reserves-{tag}-{}-{n}",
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

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn extract_json_str<'a>(line: &'a str, key: &str) -> &'a str {
    let needle = format!("\"{key}\":\"");
    let start = line.find(&needle).expect("key present") + needle.len();
    let end = line[start..].find('"').expect("closing quote") + start;
    &line[start..end]
}

#[test]
fn reserves_check_rollforward_exact_shapley_permutation_invariance_and_conservation_refusal() {
    let tmp = TempDir::new("roll");
    let ev_hex = "a".repeat(64);

    // Opening 10,000,000 toz; Depletion -500,000 toz; 2-factor Shapley lattice (+800,000 toz net):
    // v(00)=10_000_000, v(01: price)=10_300_000, v(10: cutoff)=10_400_000, v(11: both)=10_800_000
    // Exact Shapley: phi_price = 1/2*(300k + 400k) = 350,000; phi_cutoff = 1/2*(400k + 500k) = 450,000.
    // Closing = 10,000,000 - 500,000 + 350,000 + 450,000 = 10,300,000 toz.
    // Replacement net = (300k + 500k)/500k = 8/5; gross = 800k/500k = 8/5.
    let spec_a = format!(
        r#"schema = "fmine.reserves-rollforward.v1"
deposit_id = "synth-gold-pit"
metal = "Au"
unit = "toz"
kind = "reserve"
opening_statement_id = "stmt-2024-eoy"
closing_statement_id = "stmt-2025-eoy"
opening_date = "2024-12-31"
closing_date = "2025-12-31"
opening_metal = "10000000"
closing_metal = "10300000"
opening_tonnes = "100000000"
closing_tonnes = "103000000"
cp_act_ref = "cp-act-2025-01"
price_deck_ref = "deck-2025-1400"

[[driver]]
driver_id = "drv-depletion-2025"
kind = "depletion"
metal_delta = "-500000"
note = "2025 mined depletion"
evidence_sha256 = "{ev_hex}"

[[shapley_factor]]
driver_id = "drv-price-2025"
kind = "price_deck_and_cost"
note = "Price deck move $1300->$1400/oz"

[[shapley_factor]]
driver_id = "drv-cutoff-2025"
kind = "cutoff_change"
note = "Cut-off update from mill recovery revision"

[[shapley_state]]
mask = 0
metal = "10000000"

[[shapley_state]]
mask = 1
metal = "10300000"

[[shapley_state]]
mask = 2
metal = "10400000"

[[shapley_state]]
mask = 3
metal = "10800000"
"#
    );
    let path_a = tmp.0.join("roll_a.toml");
    fs::write(&path_a, &spec_a).unwrap();

    // Permuted factor order (cutoff = bit 0, price = bit 1; masks 1 and 2 swapped) MUST yield
    // identical Shapley values and identical reconciliation BLAKE3 digest (PO-HALL-2).
    let spec_b = format!(
        r#"schema = "fmine.reserves-rollforward.v1"
deposit_id = "synth-gold-pit"
metal = "Au"
unit = "toz"
kind = "reserve"
opening_statement_id = "stmt-2024-eoy"
closing_statement_id = "stmt-2025-eoy"
opening_date = "2024-12-31"
closing_date = "2025-12-31"
opening_metal = "10000000"
closing_metal = "10300000"
opening_tonnes = "100000000"
closing_tonnes = "103000000"
cp_act_ref = "cp-act-2025-01"
price_deck_ref = "deck-2025-1400"

[[driver]]
driver_id = "drv-depletion-2025"
kind = "depletion"
metal_delta = "-500000"
note = "2025 mined depletion"
evidence_sha256 = "{ev_hex}"

[[shapley_factor]]
driver_id = "drv-cutoff-2025"
kind = "cutoff_change"
note = "Cut-off update from mill recovery revision"

[[shapley_factor]]
driver_id = "drv-price-2025"
kind = "price_deck_and_cost"
note = "Price deck move $1300->$1400/oz"

[[shapley_state]]
mask = 0
metal = "10000000"

[[shapley_state]]
mask = 1
metal = "10400000"

[[shapley_state]]
mask = 2
metal = "10300000"

[[shapley_state]]
mask = 3
metal = "10800000"
"#
    );
    let path_b = tmp.0.join("roll_b.toml");
    fs::write(&path_b, &spec_b).unwrap();

    let cmd_a = parse_reserves_check_args(&argv(&[
        "rollforward",
        "--spec",
        path_a.to_str().unwrap(),
        "--json",
    ]))
    .expect("parse rollforward a");
    let cmd_b = parse_reserves_check_args(&argv(&[
        "rollforward",
        "--spec",
        path_b.to_str().unwrap(),
        "--json",
    ]))
    .expect("parse rollforward b");

    let out_a = run_reserves_check(&tmp.0, &cmd_a).expect("rollforward a passes");
    let out_b = run_reserves_check(&tmp.0, &cmd_b).expect("rollforward b passes");

    assert!(out_a.contains("\"reserve_disclosure_claim\":false"));
    assert!(out_a.contains("\"closure_gap\":\"0\""));
    assert!(out_a.contains("\"net_change\":\"300000\""));
    assert!(out_a.contains("\"replacement_net\":\"8/5\""));
    assert!(out_a.contains("\"replacement_gross\":\"8/5\""));
    assert!(out_a.contains("\"price_deck_and_cost\":\"350000\""));
    assert!(out_a.contains("\"cutoff_change\":\"450000\""));
    assert_eq!(
        extract_json_str(&out_a, "digest"),
        extract_json_str(&out_b, "digest"),
        "Shapley factor permutation must leave exact reconciliation digest identical"
    );

    // Human output also succeeds cleanly.
    let human_cmd =
        parse_reserves_check_args(&argv(&["rollforward", "--spec", path_a.to_str().unwrap()]))
            .unwrap();
    let human = run_reserves_check(&tmp.0, &human_cmd).unwrap();
    assert!(human.contains("reserves-check rollforward: PASS"));
    assert!(human.contains("reserve_disclosure_claim=false"));

    // Negative control: 1 toz closure gap refuses with FMINE-REF-101 (INV-005 / PO-HALL-2, never plugs).
    let broken_path = tmp.0.join("roll_gap.toml");
    fs::write(
        &broken_path,
        spec_a.replace(
            "closing_metal = \"10300000\"",
            "closing_metal = \"10300001\"",
        ),
    )
    .unwrap();
    let broken_cmd = parse_reserves_check_args(&argv(&[
        "rollforward",
        "--spec",
        broken_path.to_str().unwrap(),
    ]))
    .unwrap();
    let err = run_reserves_check(&tmp.0, &broken_cmd).expect_err("closure gap must refuse");
    assert_eq!(err.code, RefusalCode::Conservation101.as_str());
}

#[test]
fn reserves_check_ownership_conservation_conflict_and_g_hall_6_tenure() {
    let tmp = TempDir::new("own");
    // Multi-tranche funded + free-carried exact capex conservation (Reko Diq pattern) across two
    // bitemporal intervals, plus a Porgera-style printed-label conflict and Kibali/Naranjo G-HALL-6 flags.
    let spec = r#"schema = "fmine.reserves-ownership.v1"
deposit_id = "synth-jv-copper"
as_of = "2026-06-30"
series_from = "2024-01-01"
series_to = "2026-01-01"

[[interval]]
interval_id = "pre-split"
valid_from = "2020-01-01"
valid_to = "2025-01-01"
operator_id = "op-a"
controlling_party_id = "op-a"
separate_from_equity = "false"
governance_note = "100% single operator before JV close"
arrangement = "entity"
evidence_ref = "E273"

[[holder]]
interval_id = "pre-split"
holder_id = "op-a"
holder_kind = "listed_corp"
basis = "funded"
equity_share = "1"
economic_share = "1"
capex_funding_share = "1"

[[interval]]
interval_id = "jv-carried"
valid_from = "2025-01-01"
operator_id = "op-a"
separate_from_equity = "true"
governance_note = "Joint control with 10% free-carried provincial tranche"
arrangement = "marketing_agent"
agent_id = "op-a"
principals = "op-a,fed-soe"
evidence_ref = "E302-E303"

[[holder]]
interval_id = "jv-carried"
holder_id = "op-a"
holder_kind = "listed_corp"
basis = "funded"
equity_share = "1/2"
economic_share = "1/2"
capex_funding_share = "5/9"

[[holder]]
interval_id = "jv-carried"
holder_id = "fed-soe"
holder_kind = "federal_soe"
basis = "funded"
equity_share = "1/4"
economic_share = "1/4"
capex_funding_share = "5/18"

[[holder]]
interval_id = "jv-carried"
holder_id = "prov-govt"
holder_kind = "provincial_govt"
basis = "funded"
equity_share = "3/20"
economic_share = "3/20"
capex_funding_share = "1/6"

[[holder]]
interval_id = "jv-carried"
holder_id = "prov-govt"
holder_kind = "provincial_govt"
basis = "free_carried"
equity_share = "1/10"
economic_share = "1/10"
capex_funding_share = "0"

[[document_check]]
interval_id = "jv-carried"
holder_id = "op-a"
printed_label_share = "19/40"
implied_value_share = "1/2"

[[tenure]]
instrument_id = "lease-main-2030"
jurisdiction = "Example-Mining-Code"
expiry = "2030-03-31"
renewal_state = "granted"
depended_on_from = "2026-01-01"
depended_on_to = "2043-12-31"
evidence_ref = "E245"

[[tenure]]
instrument_id = "permit-tsf-expansion"
jurisdiction = "Example-Env-Permit"
renewal_state = "pending"
renewal_date = "2027-06-30"
depended_on_from = "2028-01-01"
depended_on_to = "2043-12-31"
condition_note = "Resettlement completion required"
evidence_ref = "E269-E270"
"#;
    let spec_path = tmp.0.join("ownership.toml");
    fs::write(&spec_path, spec).unwrap();

    let cmd = parse_reserves_check_args(&argv(&[
        "ownership",
        "--spec",
        spec_path.to_str().unwrap(),
        "--json",
    ]))
    .unwrap();
    let out = run_reserves_check(&tmp.0, &cmd).expect("ownership check passes");
    assert!(out.contains("\"reserve_disclosure_claim\":false"));
    assert!(out.contains("\"decides_classification\":false"));
    assert!(out.contains("\"intervals\":2"));
    assert!(out.contains("\"series_segments\":2"));
    assert!(out.contains("\"document_conflicts\":1"));
    assert!(out.contains("\"kind\":\"schedule_exceeds_expiry\""));
    assert!(out.contains("\"kind\":\"permit_not_granted\""));

    // Negative control 1: non-zero capex share on free_carried refuses (FMINE-REF-109).
    let bad_fc = tmp.0.join("bad_fc.toml");
    fs::write(
        &bad_fc,
        spec.replace(
            "basis = \"free_carried\"\nequity_share = \"1/10\"\neconomic_share = \"1/10\"\ncapex_funding_share = \"0\"",
            "basis = \"free_carried\"\nequity_share = \"1/10\"\neconomic_share = \"1/10\"\ncapex_funding_share = \"1/10\"",
        ),
    )
    .unwrap();
    let fc_err = run_reserves_check(
        &tmp.0,
        &parse_reserves_check_args(&argv(&["ownership", "--spec", bad_fc.to_str().unwrap()]))
            .unwrap(),
    )
    .expect_err("free_carried with non-zero capex must refuse");
    assert_eq!(fc_err.code, RefusalCode::OutsidePhysicalDomain109.as_str());

    // Negative control 2: capex funding shares not summing to 1 refuses (FMINE-REF-101).
    let bad_sum = tmp.0.join("bad_sum.toml");
    fs::write(
        &bad_sum,
        spec.replace(
            "capex_funding_share = \"1/6\"",
            "capex_funding_share = \"1/5\"",
        ),
    )
    .unwrap();
    let sum_err = run_reserves_check(
        &tmp.0,
        &parse_reserves_check_args(&argv(&["ownership", "--spec", bad_sum.to_str().unwrap()]))
            .unwrap(),
    )
    .expect_err("non-conserving capex shares must refuse");
    assert_eq!(sum_err.code, RefusalCode::Conservation101.as_str());
}

#[test]
fn reserves_check_render_pueblo_viejo_rounding_and_g_hall_2_3_4_5_guards() {
    let tmp = TempDir::new("render");
    let sig = "b".repeat(64);
    let base_spec = format!(
        r#"schema = "fmine.reserves-render.v1"
statement_id = "pv-reserves-2026"
deposit_id = "pueblo-viejo-synth"
effective_date = "2025-12-31"
kind = "reserve"
code = "jorc_2026_draft"
lane = "public"
confidentiality = "public"
ownership_basis = "attributable"
ownership_share = "3/5"
rounding = "pueblo_viejo_2026"
price_deck_ref = "deck-au-1400-ag-19"
metals = "Au:toz,Ag:toz"

[[cp_act]]
act_id = "cp-2026-01"
person_ref = "qp-role-01"
rpo_membership = "AusIMM FAusIMM(CP)"
relevant_experience_doc = "exp-doc-2026"
support_pack_ref = "pack-2026-01"
signature_sha256 = "{sig}"
date = "2026-02-10"

[[decision]]
act_id = "cp-2026-01"
domain = "pit-north"
class = "proved"
rationale = "Close-spaced infill drilling and reconciliation"
support_pack_ref = "pack-2026-01"

[[decision]]
act_id = "cp-2026-01"
domain = "pit-south"
class = "probable"
rationale = "Indicated blocks inside engineered pit shell"
support_pack_ref = "pack-2026-01"

[[cutoff]]
domain = "pit-north"
metal = "Au"
value = "0.75"
unit = "g/t"
basis_note = "NSR cut-off at $1400/oz Au"

[[row]]
row_id = "r-proved-1"
domain = "pit-north"
source = "open_pit"
route = "autoclave"
point_of_reference = "rom_at_crusher"
tonnes = "50000000"
class = "proved"
metal = "Au"
metal_amount = "3500000"
metal_unit = "toz"

[[co_metal]]
row_id = "r-proved-1"
metal = "Ag"
metal_amount = "20000000"
metal_unit = "toz"

[[row]]
row_id = "r-prob-1"
domain = "pit-south"
source = "open_pit"
route = "autoclave"
point_of_reference = "rom_at_crusher"
tonnes = "150000000"
class = "probable"
metal = "Au"
metal_amount = "10500000"
metal_unit = "toz"

[[co_metal]]
row_id = "r-prob-1"
metal = "Ag"
metal_amount = "60000000"
metal_unit = "toz"
"#
    );
    let spec_path = tmp.0.join("render.toml");
    fs::write(&spec_path, &base_spec).unwrap();

    // 1. Valid draft render: 60% of 200 Mt = 120 Mt (2 sig figs -> "120"), 60% of 14 Moz Au = 8.4 Moz.
    let cmd = parse_reserves_check_args(&argv(&[
        "render",
        "--spec",
        spec_path.to_str().unwrap(),
        "--json",
    ]))
    .unwrap();
    let out1 = run_reserves_check(&tmp.0, &cmd).expect("render passes");
    let out2 = run_reserves_check(&tmp.0, &cmd).expect("rerun passes");
    assert_eq!(out1, out2, "rendered output must be byte-identical");
    assert!(out1.contains("\"reserve_disclosure_claim\":false"));
    assert!(out1.contains("DRAFT STANDARD — NOT YET IN FORCE"));
    assert!(out1.contains("\"tonnes\":\"120\""));
    assert!(out1.contains("\"amount\":\"8.4\""));
    assert!(out1.contains("\"amount\":\"48\""));

    // 2. G-HALL-5: non-public MNPI label on public lane refuses (FMINE-REF-301).
    let mnpi_path = tmp.0.join("render_mnpi.toml");
    fs::write(
        &mnpi_path,
        base_spec.replace(
            "confidentiality = \"public\"",
            "confidentiality = \"mnpi:W-FOURMILE\"",
        ),
    )
    .unwrap();
    let mnpi_err = run_reserves_check(
        &tmp.0,
        &parse_reserves_check_args(&argv(&["render", "--spec", mnpi_path.to_str().unwrap()]))
            .unwrap(),
    )
    .expect_err("MNPI statement on public lane must refuse");
    assert_eq!(mnpi_err.code, RefusalCode::MnpiWall301.as_str());

    // 3. G-HALL-4: S-K 1300 without [[cutoff]] refuses (FMINE-REF-109).
    let sk_no_cutoff = tmp.0.join("render_sk1300_no_cutoff.toml");
    let stripped_cutoff = base_spec
        .replace("code = \"jorc_2026_draft\"", "code = \"sk_1300\"")
        .replace(
            "[[cutoff]]\ndomain = \"pit-north\"\nmetal = \"Au\"\nvalue = \"0.75\"\nunit = \"g/t\"\nbasis_note = \"NSR cut-off at $1400/oz Au\"\n",
            "",
        );
    fs::write(&sk_no_cutoff, stripped_cutoff).unwrap();
    let sk_err = run_reserves_check(
        &tmp.0,
        &parse_reserves_check_args(&argv(&["render", "--spec", sk_no_cutoff.to_str().unwrap()]))
            .unwrap(),
    )
    .expect_err("S-K 1300 without cut-off must refuse");
    assert_eq!(sk_err.code, RefusalCode::OutsidePhysicalDomain109.as_str());

    // 4. G-HALL-3: row uncovered by CP decision refuses (FMINE-REF-304).
    let uncovered_path = tmp.0.join("render_uncovered.toml");
    fs::write(
        &uncovered_path,
        base_spec.replace(
            "domain = \"pit-south\"\nclass = \"probable\"",
            "domain = \"pit-other\"\nclass = \"probable\"",
        ),
    )
    .unwrap();
    let cp_err = run_reserves_check(
        &tmp.0,
        &parse_reserves_check_args(&argv(&[
            "render",
            "--spec",
            uncovered_path.to_str().unwrap(),
        ]))
        .unwrap(),
    )
    .expect_err("uncovered domain/class must refuse");
    assert_eq!(cp_err.code, RefusalCode::MissingHumanToken304.as_str());
}
