//! `fmine-fa-conformance` CLI entrypoint (`BD-213`, plan §21.3.7).

mod fa_client;
mod json;
mod suites;

use std::path::PathBuf;
use std::process::ExitCode;

use fa_client::{FaBinaries, FaRunner, git_short_head};
use json::json_escape;
use suites::{AccResult, SuiteConfig, Verdict};

const STACK_LOCK_FA_PIN: &str = "41363acb";

struct CliOpts {
    fa_bin_dir: PathBuf,
    fa_repo: Option<PathBuf>,
    json_out: bool,
    strict_all_pass: bool,
    cfg: SuiteConfig,
}

fn parse_args() -> Result<Option<CliOpts>, String> {
    let mut args = std::env::args().skip(1);
    let mut fa_bin_dir = std::env::var("FA_BIN_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("../franken_accounting/target/debug"));
    let mut fa_repo: Option<PathBuf> = None;
    let mut json_out = false;
    let mut strict_all_pass = false;
    let mut cfg = SuiteConfig::default();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(None);
            }
            "--fa-bin-dir" => {
                let v = args
                    .next()
                    .ok_or_else(|| "--fa-bin-dir requires a path".to_string())?;
                fa_bin_dir = PathBuf::from(v);
            }
            "--fa-repo" => {
                let v = args
                    .next()
                    .ok_or_else(|| "--fa-repo requires a path".to_string())?;
                fa_repo = Some(PathBuf::from(v));
            }
            "--json" => json_out = true,
            "--strict-all-pass" => strict_all_pass = true,
            "--release-verified" => cfg.release_verified = true,
            "--crash-seeds" => {
                let v = args
                    .next()
                    .ok_or_else(|| "--crash-seeds requires an integer".to_string())?;
                cfg.crash_seeds = v
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --crash-seeds '{v}'"))?;
            }
            "--scale-entries" => {
                let v = args
                    .next()
                    .ok_or_else(|| "--scale-entries requires an integer".to_string())?;
                cfg.scale_entries = v
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --scale-entries '{v}'"))?;
            }
            "--scale-summaries" => {
                let v = args
                    .next()
                    .ok_or_else(|| "--scale-summaries requires an integer".to_string())?;
                cfg.scale_summaries = v
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --scale-summaries '{v}'"))?;
            }
            "--scale-probe" => {
                let v = args
                    .next()
                    .ok_or_else(|| "--scale-probe requires an integer".to_string())?;
                cfg.scale_probe = v
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --scale-probe '{v}'"))?;
            }
            other => return Err(format!("unknown flag '{other}' (try --help)")),
        }
    }

    Ok(Some(CliOpts {
        fa_bin_dir,
        fa_repo,
        json_out,
        strict_all_pass,
        cfg,
    }))
}

fn print_help() {
    println!(
        "fmine-fa-conformance — Live INT-FA-001 (FA-ACC-01..14) subprocess conformance runner (BD-213)\n\
         \n\
         USAGE:\n\
           fmine-fa-conformance [--fa-bin-dir <dir>] [--fa-repo <dir>] [--json]\n\
                                [--crash-seeds <K>] [--scale-probe <N>]\n\
                                [--scale-entries <N> --scale-summaries <M> --release-verified]\n\
                                [--strict-all-pass]"
    );
}

fn render_json(fa_bin_dir: &str, tested_rev: Option<&str>, results: &[AccResult]) -> String {
    let mut rows = Vec::with_capacity(results.len());
    for r in results {
        let metrics_json = r
            .metrics
            .iter()
            .map(|(k, v)| format!("{}:{}", json_escape(k), json_escape(v)))
            .collect::<Vec<_>>()
            .join(",");
        rows.push(format!(
            "{{\"id\":{},\"title\":{},\"verdict\":{},\"evidence\":{},\"metrics\":{{{}}}}}",
            json_escape(r.id),
            json_escape(r.title),
            json_escape(r.verdict.as_str()),
            json_escape(&r.evidence),
            metrics_json
        ));
    }
    let rev_json = tested_rev.map_or_else(|| "null".to_string(), json_escape);
    format!(
        "{{\"schema\":\"fmine.int_fa_001.v1\",\"stack_lock_pin\":{},\"tested_fa_rev\":{},\"fa_bin_dir\":{},\"results\":[{}]}}",
        json_escape(STACK_LOCK_FA_PIN),
        rev_json,
        json_escape(fa_bin_dir),
        rows.join(",")
    )
}

fn render_human(fa_bin_dir: &str, tested_rev: Option<&str>, results: &[AccResult]) {
    println!("INT-FA-001 Live Conformance Report (BD-213, plan §21.3.7)");
    println!("  fa_bin_dir     : {fa_bin_dir}");
    println!("  stack_lock pin : git:{STACK_LOCK_FA_PIN}");
    println!(
        "  tested FA rev  : {}",
        tested_rev.unwrap_or("unknown (pass --fa-repo)")
    );
    println!();
    for r in results {
        println!("[{:21}] {} — {}", r.verdict.as_str(), r.id, r.title);
        println!("    {}", r.evidence);
    }
    let pass = results
        .iter()
        .filter(|r| r.verdict == Verdict::Pass)
        .count();
    let partial = results
        .iter()
        .filter(|r| r.verdict == Verdict::Partial)
        .count();
    let upstream = results
        .iter()
        .filter(|r| r.verdict == Verdict::PendingUpstream)
        .count();
    let scale = results
        .iter()
        .filter(|r| r.verdict == Verdict::PendingReleaseScale)
        .count();
    let fail = results
        .iter()
        .filter(|r| r.verdict == Verdict::Fail)
        .count();
    println!();
    println!(
        "Summary: {pass} PASS, {partial} PARTIAL, {upstream} PENDING_UPSTREAM, {scale} PENDING_RELEASE_SCALE, {fail} FAIL (total {})",
        results.len()
    );
}

fn main() -> ExitCode {
    let opts = match parse_args() {
        Ok(Some(o)) => o,
        Ok(None) => return ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };

    let bins = match FaBinaries::from_dir(&opts.fa_bin_dir) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let tested_rev = opts.fa_repo.as_deref().and_then(git_short_head);
    let mut runner = FaRunner::new(bins);
    let results = suites::run_all(&mut runner, &opts.cfg);

    let bin_str = opts.fa_bin_dir.to_string_lossy().to_string();
    if opts.json_out {
        println!("{}", render_json(&bin_str, tested_rev.as_deref(), &results));
    } else {
        render_human(&bin_str, tested_rev.as_deref(), &results);
    }

    let any_fail = results.iter().any(|r| r.verdict == Verdict::Fail);
    let any_non_pass = results.iter().any(|r| r.verdict != Verdict::Pass);
    if any_fail || (opts.strict_all_pass && any_non_pass) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
