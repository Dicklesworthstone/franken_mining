//! Synthetic native-binary controls for `BD-161`. No site or historical issuance claim.

#![cfg(test)]

include!("../../xtask/testdata/recon_hindcast_contract.rs");

#[test]
fn eight_quarter_hindcast_pairs_coverage_and_keeps_missing_audits_visible() {
    // DESIGN. Synthetic quarters use ordinal clocks. Each cut adds one new
    // sampler reading. Audit outcomes are separate from the sampler history.
    let mut model = MODEL.split_once("[[observation]]").unwrap().0.to_owned();
    let mut audits = OUTCOMES.split_once("[[outcome]]").unwrap().0.to_owned();
    for n in 1..=8 {
        let id = format!("{}Q{}", 2024 + (n - 1) / 4, 1 + (n - 1) % 4);
        let cut = 10 * n;
        let seq = n + 1;
        let (start, end) = (cut + 1, cut + 2);
        model.push_str(&format!(
            r#"
[[observation]]
id = "reading-{n}"
period_index = {n}
physical_start_ns = {}
physical_end_ns = {}
collection_ns = {}
available_ns = {cut}
recorded_ns = {cut}
record_seq = {seq}
terms = "sampler:1"
value = "2"
sd = "1"

[[origin]]
id = "{id}"
cut_ns = {cut}
anchor_seq = {seq}
target_id = "audit-{n}"
physical_start_ns = {start}
physical_end_ns = {end}
target_available_ns = 1
target_recorded_ns = 1
target_record_seq = 1
terms = "sampler:1"
observation_sd = "1"
"#,
            cut - 3,
            cut - 2,
            cut - 1
        ));
        if n != 6 {
            audits.push_str(&format!(
                r#"
[[outcome]]
origin_id = "{id}"
target_id = "audit-{n}"
physical_start_ns = {start}
physical_end_ns = {end}
available_ns = {}
value = "{}"
"#,
                end + 1,
                if n == 4 { 0 } else { 2 }
            ));
        }
    }
    let fixture = Fixture::new(&model);
    let frozen = payload(&fixture.freeze());
    let pin = string(&frozen, "frozen_set_digest");
    let (empty, status) = fixture.run(&["--format", "markdown"]);
    assert_eq!(status, 0, "{empty}");
    assert!(empty.contains("Scored 0 of 8") && empty.contains("mean CRPS are unavailable"));
    assert!(!empty.contains("| Learned |") && !empty.contains("1/0"));

    std::fs::write(fixture.dir.join("audits.toml"), audits).unwrap();
    let args = ["--outcomes", "audits.toml", "--against-digest", pin];
    let (json, status) = fixture.run(&args);
    assert_eq!(status, 0, "{json}");
    let report = payload(&json);
    let summary = report.get("summary").unwrap();
    // With n unit-variance readings the learned mean is 2n/(1+n). Its
    // 80% interval covers 2 at every cut and excludes 0 at n=4.
    // The prior interval +/-1.812 covers only the fourth outcome.
    assert_eq!(summary.get("learned_covered").and_then(Json::u64), Some(6));
    assert_eq!(summary.get("prior_covered").and_then(Json::u64), Some(1));
    let (md, status) = fixture.run(&[&args[..], &["--format", "markdown"]].concat());
    assert_eq!(status, 0, "{md}");
    assert!(md.contains("Scored 7 of 8") && md.contains("1 unresolved"));
    assert!(md.contains("Nominal interval probability 0.8") && md.contains("Small samples"));
    assert!(md.contains("| Learned | 6 of 7 |") && md.contains("| Prior | 1 of 7 |"));
    let rows: Vec<_> = md.lines().filter(|s| s.starts_with("| 202")).collect();
    assert_eq!(rows.len(), 8);
    for (i, line) in rows.iter().enumerate() {
        let fields: Vec<_> = line.split('|').map(str::trim).collect();
        assert_eq!(fields[2], (i + 1).to_string());
        close(
            fields[3].parse().unwrap(),
            2.0 * (i + 1) as f64 / (i + 2) as f64,
        );
        match fields[1] {
            "2025Q2" => {
                assert_eq!(&fields[6..9], ["unresolved", "—", "—"]);
                assert!(fields[4].ends_with(']') && fields[5].ends_with(']'));
            }
            "2024Q4" => assert!(fields[4].ends_with(" miss") && fields[5].ends_with(" hit")),
            _ => assert!(fields[4].ends_with(" hit") && fields[5].ends_with(" miss")),
        }
    }
}
