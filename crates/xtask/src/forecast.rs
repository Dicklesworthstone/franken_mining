//! The public forecast record's IO (BD-334.S1). `fmine_calib::record` is pure, so reading the files, writing the
//! digests and reading a time proof's dates happen here:
//! - `forecast-rules-hash <rules.toml>` writes `rules.sha256` beside the rules (their `FMRUL1` digest);
//! - `forecast-record-hash <dir>` validates `manifest.toml` against the source registries and the `rules.toml`
//!   beside it, then writes `record.sha256` (the `FMREC1` digest of `manifest.toml` and `forecasts.csv`);
//! - `forecast-record-verify <dir>` recomputes both digests, checks `record.tsr` (or a sole `record.freetsa.tsr`)
//!   against the pinned checked-in public authority roots through the shared `fmine_io::forecast::timestamp` verifier,
//!   requires an earlier authenticated rules proof, and validates the manifest against that interval;
//!   `tsa_chain.pem`, when supplied, contributes only untrusted intermediate certificates;
//! - `forecast-rules-order` checks in git history that the FY2026 rules were committed before any forecast
//!   (BD-334.S2).
//!
//! Time comes from a verified proof. A digest is written only while no proof stands beside it. The rules must
//! parse and carry no `OPEN` marker before they are hashed, and the record is judged against the rules' dates.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use std::collections::{BTreeMap, BTreeSet};

mod scoring;
pub use scoring::record_score;

use fmine_calib::record::{
    self, BaselineKind, ProofTimes, Quarter, Rat, RecordDates, RecordManifest, RecordRules,
    SiteStatus, format_utc, parse_hex32, parse_utc,
};
use fmine_core::hash::Digest32;
pub use fmine_io::forecast::timestamp::proof_times_from_text;
use fmine_io::forecast::timestamp::{
    receipt_entry_exists, record_intermediates_path, record_receipt_name,
    verify_rfc3161_with_intermediates,
};
use fmine_io::xlsx::{Workbook, parse_a1_ref};
use fmine_public::mine_stats::{
    LabelVocabulary, MineStatsCell, MineStatsValue, View, read_mine_stats,
};

pub mod guidance;

/// The FY2026 rules, relative to the workspace root.
pub const FY2026_RULES: &str = "forecasts/fy2026/rules.toml";
/// The FY2026 forecasts, relative to the workspace root; no commit may touch them before the rules exist.
pub const FY2026_FORECASTS: &str = "forecasts/fy2026/forecasts.csv";

type Res<T> = Result<T, Vec<String>>;

fn fail<T>(msg: String) -> Res<T> {
    Err(vec![msg])
}

fn read(path: &Path) -> Res<Vec<u8>> {
    fs::read(path).map_err(|e| vec![format!("cannot read {}: {e}", path.display())])
}

const STAMP_EXTENSIONS: [&str; 3] = ["tsr", "freetsa.tsr", "ots"];

/// DESIGN. A retained proof freezes its digest slot. An exact replay leaves the original bytes in place.
fn write_digest(path: &Path, hex: &str) -> Res<()> {
    let old = match fs::read_to_string(path) {
        Ok(old) if old.trim_end() == hex => return Ok(()),
        Ok(old) => Some(old),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return fail(format!("cannot read {}: {e}", path.display())),
    };
    for extension in STAMP_EXTENSIONS {
        let stamp = path.with_extension(extension);
        if receipt_entry_exists(&stamp).map_err(|e| vec![e.to_string()])? {
            return fail(match &old {
                Some(old) => format!(
                    "{} already holds {}, not {hex}, and {} stamps it: a stamped file changed; restore it or \
                     start a new version",
                    path.display(),
                    old.trim_end(),
                    stamp.display()
                ),
                None => format!(
                    "{} is missing and {} stamps it: restore the original digest",
                    path.display(),
                    stamp.display()
                ),
            });
        }
    }
    fs::write(path, format!("{hex}\n"))
        .map_err(|e| vec![format!("cannot write {}: {e}", path.display())])
}

/// The rules, refused if any line, comments included, still carries an `OPEN` marker or they do not parse.
fn parse_rules_bytes(bytes: &[u8], name: &str) -> Res<RecordRules> {
    let text = std::str::from_utf8(bytes).map_err(|_| vec![format!("{name} is not UTF-8")])?;
    if let Some((n, _)) = text
        .lines()
        .enumerate()
        .find(|(_, l)| record::has_open_marker(l))
    {
        return fail(format!(
            "{name}: line {}: an OPEN point must be decided before the rules are stamped",
            n + 1
        ));
    }
    record::parse_rules(text).map_err(|e| vec![format!("{name}: {e}")])
}

struct Loaded {
    manifest: RecordManifest,
    dates: RecordDates,
    digest: String,
    rules_digest: String,
    rules: RecordRules,
    forecasts: Vec<record::ForecastRow>,
}

/// Reads and checks everything that needs no proof: the manifest parses, it binds the rules file beside it and
/// names the rules' record, and it has no finding against the source registries.
fn load(root: &Path, dir: &Path) -> Res<Loaded> {
    let manifest_bytes = read(&dir.join("manifest.toml"))?;
    let csv = read(&dir.join("forecasts.csv"))?;
    let rules_bytes = read(&dir.join("rules.toml"))?;
    let text = String::from_utf8(manifest_bytes.clone())
        .map_err(|_| vec!["manifest.toml is not UTF-8".to_string()])?;
    let manifest =
        record::parse_manifest(&text).map_err(|e| vec![format!("manifest.toml: {e}")])?;
    let rules_digest = record::rules_digest(&rules_bytes);
    if rules_digest.0 != manifest.rules_sha256 {
        return fail(format!(
            "manifest.toml rules_sha256 differs from the FMRUL1 digest of rules.toml ({})",
            rules_digest.to_hex()
        ));
    }
    let rules = parse_rules_bytes(&rules_bytes, "rules.toml")?;
    if rules.record_id != manifest.record_id {
        return fail(format!(
            "manifest.toml record_id {:?} is not the rules' record {:?}",
            manifest.record_id, rules.record_id
        ));
    }
    let forecasts = record::parse_forecasts(&csv, &rules).map_err(|e| vec![e.to_string()])?;
    let profile = fmine_public::sources::load_issuer_profile(root, &rules.issuer)
        .map_err(|error| vec![error.to_string()])?;
    fmine_public::forecast::manifest::bind(&profile, &rules, &manifest)
        .map_err(|error| vec![format!("manifest.toml: {error}")])?;
    Ok(Loaded {
        digest: record::record_digest(&manifest_bytes, &csv).to_hex(),
        rules_digest: rules_digest.to_hex(),
        dates: rules.dates,
        manifest,
        rules,
        forecasts,
    })
}

/// An exact value as `n` or `n/d`.
fn exact_text(x: Rat) -> String {
    if x.den() == 1 {
        x.num().to_string()
    } else {
        format!("{}/{}", x.num(), x.den())
    }
}

/// The value a persistence series takes for `site` in quarter `q`: the summary field's three-month value as first
/// published, i.e. from the quarter's own release (its current-year block, period `q`). `None` when it is not a
/// positive printed number: a placeholder, a blank, a zero or no row. Two candidate cells refuse. Messages carry
/// locators, never values (RISK-31). Numeric operands use the source cell's exact displayed precision,
/// including a format's zero placeholder; hidden stored digits never enter the historical pool or point.
fn series_value(
    workbook: &Workbook,
    values: &[MineStatsValue],
    q: Quarter,
    site: &str,
    field: &str,
) -> Result<Option<Rat>, String> {
    let period = q.to_string();
    let mut hits = values.iter().filter(|v| {
        v.view == View::Summary
            && v.months == 3
            && v.period == period
            && v.site == site
            && v.label == field
    });
    let first = hits.next();
    if let (Some(a), Some(b)) = (first, hits.next()) {
        return Err(format!(
            "{period} {site} {field}: two cells, {} and {}",
            a.locator, b.locator
        ));
    }
    match first {
        Some(MineStatsValue {
            value: MineStatsCell::Number { .. },
            locator,
            sheet,
            cell,
            ..
        }) => {
            let source = workbook
                .sheet(sheet)
                .and_then(|s| parse_a1_ref(cell).and_then(|(row, col)| s.cell(row, col)))
                .ok_or_else(|| format!("{locator}: the original numeric source cell is absent"))?;
            let display = source
                .displayed()
                .ok_or_else(|| format!("{locator}: the source cell is not numeric"))?
                .map_err(|e| format!("{locator}: displayed value refused: {}", e.code))?;
            let text = display.text();
            if matches!(text.trim(), "" | "-" | "–" | "—" | "n/a" | "N/A") {
                return Ok(None);
            }
            let x = Rat::from_decimal_str(&text)
                .map_err(|_| format!("{locator}: the displayed number is not an exact decimal"))?;
            Ok((x.signum() > 0).then_some(x))
        }
        _ => Ok(None),
    }
}

/// One live site's persistence interval: `point × [q_lo, q_hi]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SiteInterval {
    pub point: Rat,
    pub lower: Rat,
    pub upper: Rat,
}

/// A run-rate persistence baseline of the FY2026 rules, computed from the registered Mine Stats workbooks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistenceBaseline {
    pub target: String,
    pub pool_from: Quarter,
    pub pool_through: Quarter,
    pub point: Quarter,
    /// Ratios in the pool, and consecutive pairs left out of it (either value not a positive printed number).
    pub ratios: usize,
    pub left_out: usize,
    /// The ratios at α/2 and 1 − α/2.
    pub q_lo: Rat,
    pub q_hi: Rat,
    /// Per live site, its interval, or `None` where the point is not a positive printed number. `None` as a whole
    /// until the point quarter's workbook is registered.
    pub intervals: Option<Vec<(String, Option<SiteInterval>)>>,
}

/// Every `run_rate_persistence` baseline of `forecasts/fy2026/rules.toml`, from the issuer's registered workbooks
/// read label-anchored under the registered vocabulary. Refuses a workbook with any refused cell, a pool quarter
/// that is not registered and an ambiguous cell; the pool, the point quarter, α and the estimator come from the
/// rules alone.
pub fn persistence_baselines(root: &Path) -> Res<Vec<PersistenceBaseline>> {
    let rules = parse_rules_bytes(&read(&root.join(FY2026_RULES))?, FY2026_RULES)?;
    let profile =
        fmine_public::load_issuer_profile(root, &rules.issuer).map_err(|e| vec![e.to_string()])?;
    let vocabulary: LabelVocabulary = profile.mine_stats_labels.iter().cloned().collect();
    let sources =
        fmine_public::load_registered_sources(&profile, root).map_err(|e| vec![e.to_string()])?;
    let mut reads: BTreeMap<Quarter, (&Workbook, Vec<MineStatsValue>)> = BTreeMap::new();
    for src in sources
        .iter()
        .filter(|s| s.kind == fmine_public::sources::SourceKind::MineStats)
    {
        let q = Quarter::parse(&src.quarter)
            .ok_or_else(|| vec![format!("{}: quarter {:?}", src.file_name, src.quarter)])?;
        let read = read_mine_stats(&src.workbook, &src.quarter, Some(&vocabulary))
            .map_err(|e| vec![format!("{}: {e}", src.file_name)])?;
        if !read.refusals.is_empty() {
            return fail(format!(
                "{}: {} refused cells; a baseline is computed only from a clean read",
                src.file_name,
                read.refusals.len()
            ));
        }
        reads.insert(q, (&src.workbook, read.values));
    }
    let live: Vec<&str> = rules
        .sites
        .iter()
        .filter(|s| s.status == SiteStatus::Live)
        .map(|s| s.name.as_str())
        .collect();
    let mut out = Vec::new();
    for b in &rules.baselines {
        let BaselineKind::Persistence {
            pool_from,
            pool_through,
            point,
        } = b.kind
        else {
            continue;
        };
        let Some(target) = rules.targets.iter().find(|t| t.id == b.target) else {
            return fail(format!("baseline target {:?} is not declared", b.target));
        };
        if record::TargetMetric::from_target(target).is_none() {
            return fail(format!(
                "unsupported frozen persistence target {} / {}",
                target.id, target.field
            ));
        }
        let mut series = Vec::with_capacity(live.len());
        for site in &live {
            let mut s = Vec::new();
            for q in pool_from.through(pool_through) {
                let (workbook, values) = reads.get(&q).ok_or_else(|| {
                    vec![format!(
                        "{q} is in the pool, but no Mine Stats workbook is registered for it"
                    )]
                })?;
                s.push(
                    series_value(workbook, values, q, site, &target.field).map_err(|e| vec![e])?,
                );
            }
            series.push(s);
        }
        let (ratios, left_out) =
            record::pooled_ratios(&series).map_err(|e| vec![format!("{}: {e}", b.target)])?;
        let (q_lo, q_hi) = record::ratio_quantiles(&ratios, rules.alpha, rules.estimator)
            .map_err(|e| vec![format!("{}: {e}", b.target)])?;
        let intervals = match reads.get(&point) {
            None => None,
            Some((workbook, values)) => {
                let mut rows = Vec::with_capacity(live.len());
                for site in &live {
                    let iv = match series_value(workbook, values, point, site, &target.field)
                        .map_err(|e| vec![e])?
                    {
                        None => None,
                        Some(point) => {
                            let (lower, upper) = record::persistence_interval(
                                &ratios,
                                point,
                                rules.alpha,
                                rules.estimator,
                            )
                            .map_err(|e| vec![format!("{site} {}: {e}", b.target)])?;
                            Some(SiteInterval {
                                point,
                                lower,
                                upper,
                            })
                        }
                    };
                    rows.push(((*site).to_string(), iv));
                }
                Some(rows)
            }
        };
        out.push(PersistenceBaseline {
            target: b.target.clone(),
            pool_from,
            pool_through,
            point,
            ratios: ratios.len(),
            left_out,
            q_lo,
            q_hi,
            intervals,
        });
    }
    Ok(out)
}

/// `forecast-baseline`: one JSON line per persistence baseline (the pool's size, the pairs left out and the two
/// ratio quantiles), then, once the point quarter is registered, one `site,target,point,lower,upper` line per live
/// site, exact (`n/d`). The site lines hold issuer-derived values: the command needs the corpus, so it never runs
/// in CI (RISK-31).
pub fn baseline_lines(root: &Path) -> Res<Vec<String>> {
    let mut lines = Vec::new();
    for b in persistence_baselines(root)? {
        lines.push(format!(
            "{{\"baseline\":\"run_rate_persistence\",\"target\":\"{}\",\"pool\":\"{}..{}\",\"ratios\":{},\
             \"left_out\":{},\"q_lo\":\"{}\",\"q_hi\":\"{}\",\"point_quarter\":\"{}\",\"point_registered\":{}}}",
            b.target,
            b.pool_from,
            b.pool_through,
            b.ratios,
            b.left_out,
            exact_text(b.q_lo),
            exact_text(b.q_hi),
            b.point,
            b.intervals.is_some()
        ));
        for (site, iv) in b.intervals.iter().flatten() {
            lines.push(match iv {
                Some(iv) => format!(
                    "{site},{},{},{},{}",
                    b.target,
                    exact_text(iv.point),
                    exact_text(iv.lower),
                    exact_text(iv.upper)
                ),
                None => format!("{site},{},NOT_PUBLISHED", b.target),
            });
        }
    }
    Ok(lines)
}

/// Both frozen baseline rules at an explicit evidence cut. The legacy no-argument command remains the
/// persistence-only projection. Workbooks carry a verified retrieval bound, not invented publication dates.
pub fn baseline_lines_as_of(root: &Path, as_of: &str) -> Res<Vec<String>> {
    let guidance = guidance::run(root, as_of)?;
    let mut lines = guidance.json_lines();
    lines.extend(baseline_lines(root)?);
    Ok(lines)
}

/// `forecast-rules-hash <rules.toml>`: the rules' `FMRUL1` digest, written to `rules.sha256` beside them. Rules
/// that do not parse or still carry an `OPEN` marker are refused.
pub fn rules_hash(rules: &Path) -> Res<String> {
    let bytes = read(rules)?;
    parse_rules_bytes(&bytes, &rules.display().to_string())?;
    let hex = record::rules_digest(&bytes).to_hex();
    write_digest(&rules.with_file_name("rules.sha256"), &hex)?;
    Ok(hex)
}

fn git(root: &Path, args: &[&str]) -> Res<std::process::Output> {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| vec![format!("cannot run git: {e}")])
}

fn git_text(root: &Path, args: &[&str]) -> Res<String> {
    let out = git(root, args)?;
    if !out.status.success() {
        return fail(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn git_path_history(root: &Path, head: &str, path: &str, options: &[&str]) -> Res<String> {
    // DESIGN. Follow every parent even when a merge preserves one parent's bytes on this path.
    let mut args = vec![
        "log",
        "--full-history",
        "--topo-order",
        "-m",
        "--no-renames",
        "--format=%H",
    ];
    args.extend_from_slice(options);
    args.extend([head, "--", path]);
    git_text(root, &args)
}

fn rules_blob(root: &Path, commit: &str) -> Res<Option<String>> {
    let entry = git_text(root, &["ls-tree", commit, "--", FY2026_RULES])?;
    // DESIGN. Git stores symlink targets as blobs too. Check the file mode before comparing IDs.
    let Some((metadata, FY2026_RULES)) = entry.split_once('\t') else {
        return Ok(None);
    };
    let mut fields = metadata.split_whitespace();
    Ok(match (fields.next(), fields.next(), fields.next()) {
        (Some("100644" | "100755"), Some("blob"), Some(id)) => Some(id.to_string()),
        _ => None,
    })
}

/// `forecast-rules-order`: the FY2026 rules in the committed tree were already present when each
/// forecast change was committed (BD-334.S2). Shallow history cannot prove that order.
pub fn rules_order(root: &Path) -> Res<String> {
    let shallow = git(root, &["rev-parse", "--is-shallow-repository"])?;
    if !shallow.status.success() {
        return fail(format!("{} is not a git repository", root.display()));
    }
    if String::from_utf8_lossy(&shallow.stdout).trim() != "false" {
        return fail(
            "shallow clone: the history that orders the rules and the forecasts is missing (fetch-depth: 0)"
                .to_string(),
        );
    }
    let head = git_text(root, &["rev-parse", "--verify", "HEAD"])?;
    let added = git_path_history(root, &head, FY2026_RULES, &["--diff-filter=A"])?;
    let mut additions = added.lines().rev();
    let Some(rules_commit) = additions.next() else {
        return fail(format!("no commit adds {FY2026_RULES}"));
    };
    for addition in additions {
        if !git(
            root,
            &["merge-base", "--is-ancestor", rules_commit, addition],
        )?
        .status
        .success()
        {
            return fail(format!(
                "cannot establish one origin for {FY2026_RULES}: {rules_commit} is not an ancestor of {addition}"
            ));
        }
    }
    let frozen = rules_blob(root, &head)?
        .ok_or_else(|| vec![format!("{FY2026_RULES} must be a regular file at {head}")])?;
    git_text(root, &["cat-file", "-e", &frozen])?;
    let touched = git_path_history(root, &head, FY2026_FORECASTS, &[])?;
    let touched: BTreeSet<_> = touched.lines().collect();
    let mut errors = Vec::new();
    for &c in &touched {
        let after = git(root, &["merge-base", "--is-ancestor", rules_commit, c])?;
        if c == rules_commit || !after.status.success() {
            errors.push(format!(
                "commit {c} touches {FY2026_FORECASTS} but does not follow the rules commit {rules_commit}"
            ));
            continue;
        }
        if rules_blob(root, c)?.as_ref() != Some(&frozen) {
            errors.push(format!(
                "commit {c} touches {FY2026_FORECASTS} without the frozen {FY2026_RULES} from {head}"
            ));
            continue;
        }
        let parents = git_text(root, &["rev-list", "--parents", "-n", "1", c])?;
        let mut predates_forecast = false;
        for parent in parents.split_whitespace().skip(1) {
            if rules_blob(root, parent)?.as_ref() == Some(&frozen) {
                predates_forecast = true;
                break;
            }
        }
        if !predates_forecast {
            errors.push(format!(
                "commit {c} touches {FY2026_FORECASTS} before a parent contains the frozen {FY2026_RULES}"
            ));
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(format!(
        "{FY2026_RULES} added in {}; {} later commit(s) touch {FY2026_FORECASTS}",
        rules_commit.get(..7).unwrap_or(rules_commit),
        touched.len()
    ))
}

/// `forecast-record-hash <dir>`: the record's `FMREC1` digest, written to `record.sha256`.
pub fn record_hash(root: &Path, dir: &Path) -> Res<String> {
    let loaded = load(root, dir)?;
    write_digest(&dir.join("record.sha256"), &loaded.digest)?;
    Ok(loaded.digest)
}

/// Public timestamp authorities accepted by the record protocol. The SHA-256 pins the complete checked-in
/// PEM bytes, not a caller's replacement certificate or a file named tsa_chain.pem.
const TSA_ROOTS: [(&str, &str); 2] = [
    (
        "forecasts/tsa/digicert-trusted-root-g4.pem",
        "ce7d6b44f5d510391be98c8d76b18709400a30cd87659bfebe1c6f97ff5181ee",
    ),
    (
        "forecasts/tsa/freetsa-root.pem",
        "2151b61137ffa86bf664691ba67e7da0b19f98c758e3d228d5d8ebf27e044438",
    ),
];

fn trusted_timestamp(
    root: &Path,
    dir: &Path,
    file: &str,
    digest: &str,
) -> Res<(ProofTimes, String)> {
    let digest = parse_hex32(digest)
        .ok_or_else(|| vec!["computed record digest is not SHA-256".to_string()])?;
    let intermediates = record_intermediates_path(dir).map_err(|e| vec![e.to_string()])?;
    let mut failures = Vec::new();
    for (relative, expected) in TSA_ROOTS {
        let ca = root.join(relative);
        let bytes = match read(&ca) {
            Ok(bytes) => bytes,
            Err(errors) => {
                failures.extend(errors);
                continue;
            }
        };
        if fmine_core::hash::sha256(&bytes).to_hex() != expected {
            failures.push(format!(
                "{relative}: trusted-root bytes differ from the compiled pin"
            ));
            continue;
        }
        match verify_rfc3161_with_intermediates(
            &dir.join(file),
            &ca,
            Digest32(digest),
            intermediates.as_deref(),
        ) {
            Ok(verified) if verified.trust_roots_sha256.to_hex() == expected => {
                return Ok((verified.times, relative.into()));
            }
            Ok(_) => {
                return fail("timestamp trust root changed after checking its compiled pin".into());
            }
            Err(error) => failures.push(error.to_string()),
        }
    }
    failures.insert(
        0,
        format!("{file}: no trusted RFC 3161 proof; a record-supplied root is not an authority"),
    );
    Err(failures)
}

/// The entire authenticated interval must precede completion of the scored physical quarter.
fn proof_before_outcome_end(rules: &RecordRules, proof: ProofTimes) -> Res<()> {
    let end = rules
        .outcome_quarter()
        .map_err(|e| vec![e.to_string()])?
        .end_utc()
        .ok_or_else(|| vec!["unsupported outcome calendar quarter".into()])?;
    if proof.upper_utc >= end {
        return fail("record proof must precede the end of the scored quarter; an old outcome cannot be registered retrospectively".into());
    }
    Ok(())
}

/// Verifies the exact already-loaded manifest, forecasts and rules. Both verify and score use this path;
/// scoring never rereads mutable record payloads after establishing their frozen digest.
fn verify_loaded(root: &Path, dir: &Path, loaded: &Loaded) -> Res<(Vec<String>, ProofTimes)> {
    if loaded.rules.is_post_quarter_nowcast() {
        return fail("post-quarter nowcasts require fmine forecast record score with original-release publication checks".into());
    }
    let stored = fs::read_to_string(dir.join("record.sha256"))
        .map_err(|e| vec![format!("cannot read record.sha256: {e}")])?;
    if stored.trim_end() != loaded.digest {
        return fail(format!(
            "record.sha256 holds {}, but manifest.toml and forecasts.csv hash to {}",
            stored.trim_end(),
            loaded.digest
        ));
    }
    let stored_rules = fs::read_to_string(dir.join("rules.sha256"))
        .map_err(|e| vec![format!("cannot read rules.sha256: {e}")])?;
    if stored_rules.trim_end() != loaded.rules_digest {
        return fail("rules.sha256 differs from the rules bound by the frozen manifest".into());
    }
    let record_file = record_receipt_name(dir).map_err(|e| vec![e.to_string()])?;
    let (proof, authority) = trusted_timestamp(root, dir, record_file, &loaded.digest)?;
    proof_before_outcome_end(&loaded.rules, proof)?;
    let found = record::validate(&loaded.manifest, &[], Some(proof), loaded.dates);
    if !found.is_empty() {
        return Err(found
            .iter()
            .map(|f| format!("manifest.toml: {f}"))
            .collect());
    }
    let mut prior_rules = Vec::new();
    let mut rule_failures = Vec::new();
    for file in ["rules.tsr", "rules.freetsa.tsr"] {
        if dir.join(file).exists() {
            match trusted_timestamp(root, dir, file, &loaded.rules_digest) {
                Ok((times, authority)) => {
                    prior_rules.push((times.upper_utc, file, times, authority))
                }
                Err(errors) => rule_failures.extend(errors),
            }
        }
    }
    prior_rules.sort_by_key(|p| p.0);
    let Some((_, rules_file, rules_proof, rules_authority)) = prior_rules.first() else {
        rule_failures.insert(0, "no trusted timestamp for the frozen rules".into());
        return Err(rule_failures);
    };
    if rules_proof.upper_utc >= proof.lower_utc {
        return fail("the rules proof must strictly precede the record proof, including both accuracy bounds".into());
    }
    let mut lines = vec![
        format!("record digest {}", loaded.digest),
        format!("rules digest {}", loaded.rules_digest),
        format!("{record_file} verifies against pinned {authority}"),
        format!("{rules_file} verifies against pinned {rules_authority} before {record_file}"),
        format!(
            "proof interval [{}, {}], label {}",
            format_utc(proof.lower_utc),
            format_utc(proof.upper_utc),
            loaded.manifest.label.as_str()
        ),
    ];
    if dir.join("record.ots").exists() {
        lines.push("record.ots present but not checked here: run ots verify record.ots".into());
    }
    Ok((lines, proof))
}

/// forecast-record-verify: frozen digests, independently signed timestamps under pinned public
/// authorities, strict rules-before-record ordering, and the manifest's information cut and deadline.
pub fn record_verify(root: &Path, dir: &Path) -> Res<Vec<String>> {
    let loaded = load(root, dir)?;
    verify_loaded(root, dir, &loaded).map(|(lines, _)| lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarterly_proof_requires_its_entire_accuracy_interval_before_quarter_completion() {
        let mut rules =
            record::parse_rules(include_str!("../../../forecasts/fy2026/rules.toml")).unwrap();
        for target in &mut rules.targets {
            target.outcome = record::Outcome::QuarterQtd;
        }
        for baseline in &mut rules.baselines {
            if let BaselineKind::Persistence { point, .. } = &mut baseline.kind {
                *point = Quarter { year: 2030, q: 4 };
            }
        }
        let end = parse_utc("2031-04-01T00:00:00Z").unwrap();
        assert!(
            proof_before_outcome_end(
                &rules,
                ProofTimes {
                    lower_utc: end - 2,
                    upper_utc: end - 1,
                }
            )
            .is_ok()
        );
        for upper_utc in [end, end + 1] {
            assert!(
                proof_before_outcome_end(
                    &rules,
                    ProofTimes {
                        lower_utc: end - 2,
                        upper_utc,
                    }
                )
                .is_err()
            );
        }
    }
    #[test]
    fn annual_proof_must_precede_year_end_even_with_a_later_declared_deadline() {
        let mut rules =
            record::parse_rules(include_str!("../../../forecasts/fy2026/rules.toml")).unwrap();
        let end = parse_utc("2027-01-01T00:00:00Z").unwrap();
        rules.dates.proof_by = end + 86_400;
        let proof = |upper_utc| ProofTimes {
            lower_utc: end - 2,
            upper_utc,
        };
        assert!(proof_before_outcome_end(&rules, proof(end - 1)).is_ok());
        for upper in [end, end + 1] {
            let refused = proof_before_outcome_end(&rules, proof(upper)).unwrap_err();
            assert!(
                refused
                    .iter()
                    .any(|reason| reason.contains("end of the scored quarter"))
            );
        }
    }
    use fmine_io::xlsx::{MinimalCell, MinimalSheet, MinimalStyles, build_minimal_xlsx_styled};

    const REPLY: &str = "Status info:\nStatus: Granted.\n\nTST info:\nVersion: 1\nSerial number: 0x02\n\
                         Time stamp: Oct 30 14:04:42 2026 GMT\n\
                         Accuracy: 0x01 seconds, unspecified millis, unspecified micros\nOrdering: no\n";

    fn times(text: &str) -> (String, String) {
        let p = proof_times_from_text(text).expect("times");
        (format_utc(p.lower_utc), format_utc(p.upper_utc))
    }

    // The reply text is the shape `openssl ts -reply -text` (OpenSSL 4.0.3) printed for a local test TSA.
    #[test]
    fn test_proof_times_from_openssl_text() {
        assert_eq!(
            times(REPLY),
            (
                "2026-10-30T14:04:41Z".to_string(),
                "2026-10-30T14:04:43Z".to_string()
            )
        );
        let padded = REPLY
            .replace("Oct 30 14:04:42", "Nov  9 10:59:59.250")
            .replace(
                "0x01 seconds, unspecified millis",
                "unspecified seconds, 0x01F4 millis",
            );
        assert_eq!(
            times(&padded),
            (
                "2026-11-09T10:59:58Z".to_string(),
                "2026-11-09T11:00:01Z".to_string()
            )
        );
        let unspecified = REPLY.replace(
            "0x01 seconds, unspecified millis, unspecified micros",
            "unspecified",
        );
        assert_eq!(
            times(&unspecified),
            (
                "2026-10-30T14:04:42Z".to_string(),
                "2026-10-30T14:04:42Z".to_string()
            )
        );
        for bad in [
            REPLY.replace("GMT", "UTC"),
            REPLY.replace("Oct", "Okt"),
            REPLY.replace("Accuracy:", "Precision:"),
            REPLY.replace("0x01 seconds", "0x7fffffffffffffff seconds"),
            REPLY
                .replace("2026 GMT", "1960 GMT")
                .replace("0x01 seconds", "0x7fffffffffffffff seconds"),
            REPLY.replace(
                "0x01 seconds, unspecified millis",
                "0xffffffffffffffff seconds, 0xffffffffffffffff millis",
            ),
        ] {
            assert!(proof_times_from_text(&bad).is_err(), "{bad}");
        }
    }

    fn workspace_root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn cell(
        view: View,
        months: u8,
        period: &str,
        site: &str,
        label: &str,
        value: MineStatsCell,
    ) -> MineStatsValue {
        MineStatsValue {
            locator: format!("{period}:{site}:{label}"),
            sheet: "QTD".to_string(),
            cell: "B5".to_string(),
            view,
            months,
            period: period.to_string(),
            period_label: String::new(),
            site_raw: site.to_string(),
            site: site.to_string(),
            printed_share: None,
            label: label.to_string(),
            label_as_printed: label.to_string(),
            footnote: None,
            section: None,
            value,
        }
    }

    fn number(text: &str) -> MineStatsCell {
        MineStatsCell::Number {
            raw_text: text.to_string(),
            value: text.parse().expect("f64"),
        }
    }

    fn displayed_workbook(cells: Vec<(String, MinimalCell)>) -> Workbook {
        let bytes = build_minimal_xlsx_styled(
            &[MinimalSheet {
                name: "QTD".into(),
                hidden: false,
                cells,
            }],
            Some(&MinimalStyles {
                num_fmts: vec![(164, "0.0".into()), (165, "0;[Red](0);\"-\"".into())],
                xfs: vec![0, 1, 2, 164, 165],
            }),
        );
        Workbook::from_bytes("synthetic-forecast-baseline.xlsx", &bytes).expect("workbook")
    }

    fn printed_series_value(quarter: &str, raw: &str, xf: u32) -> Result<Option<Rat>, String> {
        let q = Quarter::parse(quarter).expect("quarter");
        let field = "au_prod_100_koz";
        let workbook = displayed_workbook(vec![(
            "B5".into(),
            MinimalCell::Styled {
                raw: raw.into(),
                xf,
            },
        )]);
        series_value(
            &workbook,
            &[cell(
                View::Summary,
                3,
                quarter,
                "Synthetic Site",
                field,
                number(raw),
            )],
            q,
            "Synthetic Site",
            field,
        )
    }

    /// The series value is the quarter's own three-month summary cell: not a comparative year, a longer period,
    /// a Minestats row or another field. Placeholders, zero and no row are `None`; two candidates refuse.
    #[test]
    fn test_series_value_takes_the_first_published_quarter() {
        let f = "au_prod_100_koz";
        let q = Quarter::parse("2026Q2").expect("quarter");
        let mut values = vec![
            cell(View::Summary, 3, "2025Q2", "Carlin", f, number("300")),
            cell(View::Summary, 6, "2026H1", "Carlin", f, number("700")),
            cell(View::Minestats, 3, "2026Q2", "Carlin", f, number("1")),
            cell(
                View::Summary,
                3,
                "2026Q2",
                "Carlin",
                "au_prod_attr_koz",
                number("250"),
            ),
            cell(View::Summary, 3, "2026Q2", "Carlin", f, number("4.105E2")),
            cell(
                View::Summary,
                3,
                "2026Q2",
                "Hemlo",
                f,
                MineStatsCell::Nil {
                    token: "—".into()
                },
            ),
            cell(View::Summary, 3, "2026Q2", "Tongon", f, number("0")),
            cell(View::Summary, 3, "2026Q2", "Kibali", f, number("1")),
            cell(View::Summary, 3, "2026Q2", "Kibali", f, number("2")),
        ];
        values[6].cell = "B6".into();
        let workbook = displayed_workbook(vec![
            (
                "B5".into(),
                MinimalCell::Styled {
                    raw: "4.105E2".into(),
                    xf: 2,
                },
            ),
            ("B6".into(), MinimalCell::Number(0.0)),
        ]);
        let at = |site| series_value(&workbook, &values, q, site, f);
        assert_eq!(at("Carlin"), Ok(Some(Rat::new(821, 2).expect("rat"))));
        assert_eq!(at("Hemlo"), Ok(None));
        assert_eq!(at("Tongon"), Ok(None));
        assert_eq!(at("Porgera"), Ok(None));
        assert!(at("Kibali").expect_err("two cells").contains("two cells"));
        assert_eq!(exact_text(Rat::new(821, 2).expect("rat")), "821/2");
        assert_eq!(exact_text(Rat::from_integer(7)), "7");
    }

    #[test]
    fn test_series_value_uses_displayed_precision_for_pool_and_point() {
        // Independently calculated published decimals: 12.3 -> 24.7, then a point of 10.0.
        // Hidden Excel digits 12.345, 24.699 and 10.04 must not affect these operands.
        let before = printed_series_value("2030Q1", "12.345", 3).unwrap();
        let after = printed_series_value("2030Q2", "24.699", 3).unwrap();
        let point = printed_series_value("2030Q3", "10.04", 3).unwrap().unwrap();
        assert_eq!(before, Some(Rat::new(123, 10).unwrap()));
        assert_eq!(after, Some(Rat::new(247, 10).unwrap()));
        assert_eq!(point, Rat::from_integer(10));
        let (ratios, excluded) = record::pooled_ratios(&[vec![before, after]]).unwrap();
        assert_eq!(excluded, 0);
        assert_eq!(ratios, [Rat::new(247, 123).unwrap()]);
        assert_eq!(
            record::persistence_interval(
                &ratios,
                point,
                Rat::new(1, 5).unwrap(),
                record::Estimator::InverseEcdf,
            )
            .unwrap(),
            (Rat::new(2470, 123).unwrap(), Rat::new(2470, 123).unwrap()),
        );
    }

    #[test]
    fn test_series_value_preserves_displayed_zero_placeholders_and_refusals() {
        assert_eq!(printed_series_value("2030Q1", "0", 4), Ok(None));
        assert_eq!(printed_series_value("2030Q1", "0.04", 3), Ok(None));
        for (raw, style, code) in [
            ("1.25", 0, "general_non_integer"),
            ("1", 99, "bad_style_index"),
        ] {
            let error = printed_series_value("2030Q1", raw, style).unwrap_err();
            assert!(error.contains(code), "{error}");
        }
    }

    /// The FY2026 persistence baselines on the registered workbooks (local corpus): both targets pool the 11
    /// live sites' 9 consecutive pairs (2024Q1-2026Q2), and once the 2026Q3 workbook is registered each site
    /// receives an ordered persistence interval (or `None` when the point quarter is not printed). Prints counts
    /// only (RISK-31).
    #[test]
    #[ignore = "needs the registered Mine Stats workbooks under corpus_of_input_docs/"]
    fn test_fy2026_persistence_baselines_on_registered_files() {
        let baselines = persistence_baselines(&workspace_root()).expect("baselines");
        assert_eq!(
            baselines
                .iter()
                .map(|b| b.target.as_str())
                .collect::<Vec<_>>(),
            ["production", "unit_cost"]
        );
        let one = Rat::from_integer(1);
        for b in &baselines {
            eprintln!(
                "{}: {} ratios, {} pairs left out",
                b.target, b.ratios, b.left_out
            );
            assert_eq!(b.ratios + b.left_out, 11 * 9, "{}", b.target);
            assert!(
                b.ratios >= 50,
                "{}: most pairs are printed numbers",
                b.target
            );
            assert_eq!(b.q_lo.checked_cmp(one), Ok(std::cmp::Ordering::Less));
            assert_eq!(b.q_hi.checked_cmp(one), Ok(std::cmp::Ordering::Greater));
            let intervals = b
                .intervals
                .as_ref()
                .expect("2026Q3 Mine Stats workbook is registered");
            assert_eq!(intervals.len(), 11, "{}", b.target);
            let populated = intervals.iter().filter(|(_, iv)| iv.is_some()).count();
            assert!(populated >= 8, "{}: only {populated} intervals", b.target);
            for (site, iv) in intervals {
                if let Some(iv) = iv {
                    assert_eq!(
                        iv.lower.checked_cmp(iv.point),
                        Ok(std::cmp::Ordering::Less),
                        "{} / {site}",
                        b.target
                    );
                    assert_eq!(
                        iv.point.checked_cmp(iv.upper),
                        Ok(std::cmp::Ordering::Less),
                        "{} / {site}",
                        b.target
                    );
                }
            }
        }
    }

    fn committed_rules() -> (Vec<u8>, RecordRules) {
        let bytes = fs::read(workspace_root().join(FY2026_RULES)).expect("committed rules");
        let rules = parse_rules_bytes(&bytes, "rules.toml").expect("the committed rules parse");
        (bytes, rules)
    }

    #[test]
    fn test_committed_rules_parse_and_digest() {
        let (bytes, rules) = committed_rules();
        assert_eq!(rules.record_id, "FM-FY2026-v1");
        assert_eq!(rules.issuer, "barrick");
        assert_eq!(rules.dates, record::FY2026_DATES);
        assert_eq!((rules.alpha.num(), rules.alpha.den()), (1, 5));
        assert_eq!(rules.estimator, record::Estimator::InverseEcdf);
        let ids: Vec<&str> = rules.targets.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["production", "unit_cost"]);
        for t in &ids {
            let mut baselines: Vec<&str> = rules
                .baselines
                .iter()
                .filter(|b| b.target == *t)
                .map(|b| b.id.as_str())
                .collect();
            baselines.sort_unstable();
            assert_eq!(
                baselines,
                ["issuer_guidance", "run_rate_persistence"],
                "{t}"
            );
        }
        let stored = fs::read_to_string(workspace_root().join("forecasts/fy2026/rules.sha256"))
            .expect("rules.sha256");
        assert_eq!(stored.trim_end(), record::rules_digest(&bytes).to_hex());
    }

    #[test]
    fn test_rules_have_no_open_markers() {
        let (bytes, _) = committed_rules();
        let text = String::from_utf8(bytes).expect("UTF-8");
        for (n, line) in text.lines().enumerate() {
            assert!(!record::has_open_marker(line), "line {}", n + 1);
        }
        // Planted: a marker left in a comment is refused too, before any digest is written.
        let planted = format!("# OPEN: the estimator\n{text}");
        assert!(parse_rules_bytes(planted.as_bytes(), "rules.toml").is_err());
    }

    #[test]
    fn test_rules_site_universe_is_named_list() {
        let (_, rules) = committed_rules();
        let names: Vec<&str> = rules.sites.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Carlin",
                "Cortez",
                "Turquoise Ridge",
                "Phoenix",
                "Pueblo Viejo",
                "Hemlo",
                "Veladero",
                "Porgera",
                "Loulo-Gounkoto",
                "Kibali",
                "Tongon",
                "North Mara",
                "Bulyanhulu"
            ]
        );
        let not_published: Vec<&str> = rules
            .sites
            .iter()
            .filter(|s| s.status == record::SiteStatus::NotPublished)
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(not_published, ["Hemlo", "Tongon"]);
        assert!(
            rules
                .sites
                .iter()
                .all(|s| s.locator.starts_with("Q2_2026:QTD!A"))
        );
    }

    // Ignored by default: it needs the repository's history, which a source copy (an rch worker, a package)
    // lacks. CI runs it with --ignored on a full-history checkout.
    #[test]
    #[ignore = "needs the git history; CI runs it with --ignored"]
    fn test_rules_commit_precedes_forecasts() {
        let res = rules_order(&workspace_root());
        assert!(res.is_ok(), "{res:?}");
    }

    /// DESIGN. Clean up temporary test directories on drop. Reserve Git initialization for history
    /// tests, since a stranded `.git` in worker scratch space can block later RCH syncs.
    struct Scratch(std::path::PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl std::ops::Deref for Scratch {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    fn scratch(name: &str) -> Scratch {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "fmine-forecast-{}-{nanos}-{name}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("scratch dir");
        Scratch(path)
    }

    fn fixture_git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("git runs");
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    /// A repository under the system temp dir with one commit per entry, each writing the named files.
    fn repo(name: &str, commits: &[&[&str]]) -> Scratch {
        let dir = scratch(name);
        fs::create_dir_all(dir.join("forecasts/fy2026")).expect("repo dir");
        fixture_git(&dir, &["init", "-q"]);
        for (k, files) in commits.iter().enumerate() {
            for f in *files {
                fs::write(dir.join(f), format!("{k}\n")).expect("write");
            }
            fixture_git(&dir, &["add", "."]);
            fixture_git(&dir, &["commit", "-q", "-m", &format!("commit {k}")]);
        }
        dir
    }

    #[test]
    fn test_digest_frozen_only_once_stamped() {
        let dir = scratch("digest");
        let path = dir.join("rules.sha256");
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        assert!(write_digest(&path, &a).is_ok());
        // Not yet stamped: a revised file is re-hashed.
        assert!(write_digest(&path, &b).is_ok());
        assert_eq!(fs::read_to_string(&path).expect("digest"), format!("{b}\n"));
        for stem in ["rules", "record"] {
            for extension in ["tsr", "freetsa.tsr", "ots"] {
                let scope = dir.join(format!("{stem}-{extension}"));
                fs::create_dir(&scope).unwrap();
                let digest = scope.join(format!("{stem}.sha256"));
                let proof = scope.join(format!("{stem}.{extension}"));
                write_digest(&digest, &a).unwrap();
                let original = format!("{a}\n\n");
                fs::write(&digest, &original).unwrap();
                fs::write(&proof, "proof marker").unwrap();
                write_digest(&digest, &a).unwrap();
                let err = write_digest(&digest, &b).expect_err("stamped");
                assert!(err[0].contains("stamps it"), "{err:?}");
                assert!(err[0].contains(proof.to_str().unwrap()), "{err:?}");
                assert_eq!(fs::read_to_string(&digest).unwrap(), original);
                assert_eq!(fs::read_to_string(&proof).unwrap(), "proof marker");

                let lost = scope.join("lost");
                fs::create_dir(&lost).unwrap();
                let absent = lost.join(digest.file_name().unwrap());
                fs::copy(&proof, lost.join(proof.file_name().unwrap())).unwrap();
                let err = write_digest(&absent, &b).expect_err("must restore stamped digest");
                assert!(err[0].contains("restore the original digest"), "{err:?}");
                assert!(!absent.try_exists().unwrap());
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn dangling_proof_freezes_digest_and_keeps_primary_priority() {
        let dir = scratch("dangling-receipt");
        std::os::unix::fs::symlink(dir.join("missing"), dir.join("record.tsr")).unwrap();
        fs::write(dir.join("record.freetsa.tsr"), "alternate").unwrap();
        assert_eq!(record_receipt_name(&dir).unwrap(), "record.tsr");
        let digest = dir.join("record.sha256");
        let err = write_digest(&digest, &"a".repeat(64)).unwrap_err();
        assert!(err[0].contains("restore the original digest"), "{err:?}");
        assert!(err[0].contains("record.tsr"), "{err:?}");
        assert!(!digest.try_exists().unwrap());
    }

    #[test]
    fn test_rules_order_refuses_forecasts_not_after_rules() {
        let ordered = repo("ordered", &[&[FY2026_RULES], &[FY2026_FORECASTS]]);
        assert!(rules_order(&ordered).is_ok());
        for (name, commits) in [
            (
                "forecasts_first",
                &[&[FY2026_FORECASTS][..], &[FY2026_RULES][..]][..],
            ),
            ("same_commit", &[&[FY2026_RULES, FY2026_FORECASTS][..]][..]),
        ] {
            let err = rules_order(&repo(name, commits)).expect_err(name);
            assert!(
                err[0].contains("does not follow the rules commit"),
                "{name}: {err:?}"
            );
        }
        let no_rules = repo("no_rules", &[&[FY2026_FORECASTS]]);
        let err = rules_order(&no_rules).expect_err("no rules commit");
        assert!(err[0].contains("no commit adds"), "{err:?}");
        // A depth-1 clone of the ordered history: its one commit would seem to add both files at once.
        let shallow = scratch("shallow");
        let out = Command::new("git")
            .args(["clone", "-q", "--depth", "1"])
            .arg(format!("file://{}", ordered.display()))
            .arg(&*shallow)
            .output()
            .expect("git clone runs");
        assert!(out.status.success(), "{out:?}");
        let err = rules_order(&shallow).expect_err("shallow clone");
        assert!(err[0].contains("shallow clone"), "{err:?}");
    }

    #[test]
    fn test_rules_order_reads_all_merged_forecast_history() {
        for (parent, allowed) in [("HEAD~2", false), ("HEAD^", true)] {
            let alternate = if allowed {
                repo(
                    "alternate_ordered",
                    &[&["marker"], &[FY2026_RULES, FY2026_FORECASTS]],
                )
            } else {
                repo("alternate_early", &[&[FY2026_FORECASTS]])
            };
            let dir = repo(
                "merged",
                &[&["marker"], &[FY2026_RULES], &[FY2026_FORECASTS]],
            );
            fixture_git(
                &dir,
                &["fetch", "--no-tags", alternate.to_str().unwrap(), "HEAD"],
            );
            let side = fixture_git(
                &dir,
                &[
                    "commit-tree",
                    "FETCH_HEAD^{tree}",
                    "-p",
                    parent,
                    "-m",
                    "side forecast",
                ],
            );
            fixture_git(
                &dir,
                &["merge", "--no-ff", "--no-commit", "-s", "ours", &side],
            );
            if allowed {
                // The merge changes the path relative to both parents. Count the merge once.
                fs::write(dir.join(FY2026_FORECASTS), "merge revision\n").unwrap();
                fixture_git(&dir, &["add", FY2026_FORECASTS]);
            }
            fixture_git(&dir, &["commit", "-qm", "merge forecast history"]);
            if allowed {
                assert!(rules_order(&dir).unwrap().contains("3 later commit(s)"));
            } else {
                let err = rules_order(&dir).expect_err("early forecast retained by merge");
                assert!(
                    err[0].contains(&side) && err[0].contains("does not follow"),
                    "{err:?}"
                );
            }
        }
    }

    #[test]
    fn test_rules_order_refuses_independent_rules_origins() {
        let dir = repo("independent_rules", &[&["marker"], &[FY2026_RULES]]);
        let side = fixture_git(
            &dir,
            &[
                "commit-tree",
                "HEAD^{tree}",
                "-p",
                "HEAD^",
                "-m",
                "independent rules",
            ],
        );
        fixture_git(&dir, &["merge", "--no-ff", "-m", "merge rules", &side]);
        let err = rules_order(&dir).expect_err("two independent rules origins");
        assert!(err[0].contains("cannot establish one origin"), "{err:?}");
    }

    #[test]
    fn test_rules_order_requires_exact_frozen_rules_before_forecast() {
        let ordered = repo(
            "revised_rules_first",
            &[&[FY2026_RULES], &[FY2026_RULES], &[FY2026_FORECASTS]],
        );
        assert!(rules_order(&ordered).is_ok());
        let late = repo(
            "revised_rules_after",
            &[&[FY2026_RULES], &[FY2026_FORECASTS], &[FY2026_RULES]],
        );
        let err = rules_order(&late).expect_err("forecast used a different rules version");
        assert!(err[0].contains("without the frozen"), "{err:?}");
        let simultaneous = repo(
            "revised_rules_together",
            &[&[FY2026_RULES], &[FY2026_RULES, FY2026_FORECASTS]],
        );
        let err = rules_order(&simultaneous).expect_err("final rules committed alongside forecast");
        assert!(err[0].contains("before a parent contains"), "{err:?}");
    }

    #[test]
    fn test_rules_order_refuses_directory_in_rules_slot() {
        let dir = repo("rules_directory", &[&["marker"]]);
        let rules = dir.join(FY2026_RULES);
        fs::create_dir(&rules).unwrap();
        fs::write(rules.join("item"), "not a rules file\n").unwrap();
        fixture_git(&dir, &["add", FY2026_RULES]);
        fixture_git(&dir, &["commit", "-qm", "directory in rules slot"]);
        fs::write(dir.join(FY2026_FORECASTS), "site,target\n").unwrap();
        fixture_git(&dir, &["add", FY2026_FORECASTS]);
        fixture_git(&dir, &["commit", "-qm", "forecast after directory"]);
        let err = rules_order(&dir).expect_err("a Git tree cannot supply rules bytes");
        assert!(err[0].contains("must be a regular file"), "{err:?}");
    }

    #[cfg(unix)]
    #[test]
    fn test_rules_order_refuses_symlink_in_rules_slot() {
        let dir = repo("rules_symlink", &[&["forecasts/fy2026/template.toml"]]);
        std::os::unix::fs::symlink("template.toml", dir.join(FY2026_RULES)).unwrap();
        fixture_git(&dir, &["add", FY2026_RULES]);
        fixture_git(&dir, &["commit", "-qm", "symlink in rules slot"]);
        let err = rules_order(&dir).expect_err("a symlink blob is not a rules file");
        assert!(err[0].contains("must be a regular file"), "{err:?}");
    }

    /// Synthetic manifest, real registered metadata: PDFs must obey the same digest binding as workbooks.
    #[test]
    fn registered_document_hashes_are_bound_by_manifest_validation() {
        let root = workspace_root();
        let registry = fmine_registry::sources::load_sources_registry(
            &root.join("registries/sources/barrick.toml"),
        )
        .expect("registered metadata");
        let document = registry
            .documents
            .iter()
            .find(|document| document.file == "Barrick_Q4_2025_MD-A.pdf")
            .expect("registered PDF");
        let profile = fmine_public::sources::load_issuer_profile(&root, "barrick").unwrap();
        let rules =
            record::parse_rules(include_str!("../../../forecasts/fy2026/rules.toml")).unwrap();
        let digest = parse_hex32(&document.sha256).unwrap();
        let mut manifest = RecordManifest {
            record_id: "synthetic-registry-binding".into(),
            author_role: "public-lane-author".into(),
            information_cutoff_utc: parse_utc("2026-11-01T00:00:00Z").expect("cut"),
            label: record::Label::Forecast,
            contact: record::Contact::PreContact,
            attestation: record::ATTESTATION.into(),
            rules_sha256: [1; 32],
            inputs: vec![record::InputDoc {
                doc_id: document.file.clone(),
                url: document.url.clone(),
                publication_day: record::parse_date(&document.published_at)
                    .expect("publication date"),
                retrieved_utc: parse_utc("2026-10-31T12:00:00Z").expect("declared retrieval"),
                bytes: document.bytes,
                sha256: digest,
                line: 1,
            }],
        };
        assert!(fmine_public::forecast::manifest::bind(&profile, &rules, &manifest).is_ok());
        manifest.inputs[0].sha256[0] ^= 1;
        let refused =
            fmine_public::forecast::manifest::bind(&profile, &rules, &manifest).unwrap_err();
        assert!(refused.what.contains(&document.file));
    }

    #[test]
    fn committed_rules_verify_under_pinned_public_authorities_at_their_signed_time() {
        let root = workspace_root();
        let dir = root.join("forecasts/fy2026");
        let bytes = fs::read(dir.join("rules.toml")).unwrap();
        let digest = record::rules_digest(&bytes).to_hex();
        for (path, expected) in TSA_ROOTS {
            let bytes = fs::read(root.join(path)).unwrap();
            assert_eq!(fmine_core::hash::sha256(&bytes).to_hex(), expected);
        }
        let (proof, authority) = trusted_timestamp(&root, &dir, "rules.tsr", &digest).unwrap();
        assert!(authority.ends_with("digicert-trusted-root-g4.pem"));
        assert!(proof.upper_utc < record::FY2026_DATES.nowcast_from);
        assert!(trusted_timestamp(&root, &dir, "rules.tsr", &"00".repeat(32)).is_err());
    }

    #[test]
    fn record_receipt_uses_pinned_freetsa_fallback_and_preserves_primary_priority() {
        let root = workspace_root();
        let source = root.join("forecasts/fy2026");
        let digest = record::rules_digest(&fs::read(source.join("rules.toml")).unwrap()).to_hex();
        let dir = scratch("record-receipt-selection");
        assert_eq!(record_receipt_name(&dir).unwrap(), "record.tsr");

        // FACT. This is a genuine proof of the committed rules digest, copied under the record
        // filename to isolate receipt selection and signature verification from issuance.
        fs::copy(
            source.join("rules.freetsa.tsr"),
            dir.join("record.freetsa.tsr"),
        )
        .unwrap();
        let file = record_receipt_name(&dir).unwrap();
        assert_eq!(file, "record.freetsa.tsr");
        let (time, authority) = trusted_timestamp(&root, &dir, file, &digest).unwrap();
        assert_eq!(authority, "forecasts/tsa/freetsa-root.pem");
        assert!(time.upper_utc < record::FY2026_DATES.nowcast_from);
        assert!(trusted_timestamp(&root, &dir, file, &"00".repeat(32)).is_err());

        fs::copy(source.join("rules.tsr"), dir.join("record.tsr")).unwrap();
        let file = record_receipt_name(&dir).unwrap();
        assert_eq!(file, "record.tsr");
        let (_, authority) = trusted_timestamp(&root, &dir, file, &digest).unwrap();
        assert_eq!(authority, "forecasts/tsa/digicert-trusted-root-g4.pem");
    }
}
