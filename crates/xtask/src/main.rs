//! CLI entrypoint for `cargo run -p xtask -- <subcommand>` (`GATE-LAYERS-00`, BD-003..BD-015).

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("check-all");
    let root = workspace_root();

    match cmd {
        "loc" | "check-budget" => match xtask::check_loc_budget(&root) {
            Ok(report) => {
                println!(
                    "LOC Budget Table ({} crates): actual={} / planned={} / ceiling={}",
                    report.rows.len(),
                    report.total_actual,
                    report.total_planned,
                    report.total_ceiling
                );
                for r in &report.rows {
                    if r.actual_loc > 0 {
                        println!(
                            "  {:20} {:5} {:6} / {:6} (ceil {:6}){}",
                            r.name,
                            r.layer,
                            r.actual_loc,
                            r.planned_loc,
                            r.ceiling_loc,
                            if r.over_ceiling {
                                " OVER CEILING: see check-amend"
                            } else {
                                ""
                            }
                        );
                    }
                }
                ExitCode::SUCCESS
            }
            Err(errs) => {
                for e in errs {
                    eprintln!("ERROR [loc]: {e}");
                }
                ExitCode::from(2)
            }
        },
        "check-amend" => {
            let (base, require_git) = match (args.get(1).map(String::as_str), args.get(2)) {
                (None, _) => ("HEAD", false),
                (Some("--base"), Some(base)) => (base.as_str(), true),
                _ => {
                    eprintln!("usage: xtask check-amend [--base <rev>]");
                    return ExitCode::from(2);
                }
            };
            run_one(
                "check-amend",
                xtask::loc::check_amend(&root, base, require_git).map(|r| {
                    println!("{}", r.log_line());
                    for w in &r.warnings {
                        println!("WARN [check-amend]: {w}");
                    }
                }),
            )
        }
        "check-layers" => run_one("check-layers", xtask::check_layers(&root)),
        "check-deps" => run_one("check-deps", xtask::check_deps(&root)),
        "check-oracle" => run_one(
            "check-oracle",
            xtask::check_oracle(&root).map(|r| println!("{}", r.log_line())),
        ),
        "check-caps" => run_one("check-caps", xtask::check_caps(&root)),
        "check-lifts" => match args.get(1).map(String::as_str) {
            None => run_one("check-lifts", xtask::lifts::check_lifts(&root)),
            Some("--upstream") => {
                let Some(upstream) = args.get(2).map(PathBuf::from) else {
                    eprintln!("usage: xtask check-lifts [--upstream <frankensim checkout>]");
                    return ExitCode::from(2);
                };
                run_one(
                    "check-lifts --upstream",
                    xtask::lifts::check_upstream(&root, &upstream).map(|log| {
                        for line in log {
                            println!("{line}");
                        }
                    }),
                )
            }
            Some(other) => {
                eprintln!("unknown check-lifts flag {other}");
                ExitCode::from(2)
            }
        },
        "check-lift-drift" => {
            let usage =
                "usage: xtask check-lift-drift --upstream <frankensim checkout> [--head <rev>]";
            let (Some("--upstream"), Some(upstream)) =
                (args.get(1).map(String::as_str), args.get(2))
            else {
                eprintln!("{usage}");
                return ExitCode::from(2);
            };
            let head = match (args.get(3).map(String::as_str), args.get(4)) {
                (None, _) => "HEAD",
                (Some("--head"), Some(rev)) => rev.as_str(),
                _ => {
                    eprintln!("{usage}");
                    return ExitCode::from(2);
                }
            };
            run_one(
                "check-lift-drift",
                xtask::lifts::check_drift(&root, &PathBuf::from(upstream), head).map(|log| {
                    for line in log {
                        println!("{line}");
                    }
                }),
            )
        }
        "capture-fixture" => {
            match xtask::oracle::parse_capture_args(args.get(1..).unwrap_or(&[])) {
                Ok(capture) => run_one(
                    "capture-fixture",
                    xtask::oracle::capture(
                        &root,
                        &capture,
                        &xtask::oracle::host_platform(),
                        &xtask::oracle::utc_date_today(),
                    )
                    .map(|line| println!("{line}")),
                ),
                Err(usage) => {
                    eprintln!("{usage}");
                    ExitCode::from(2)
                }
            }
        }
        "check-stack-lock" => run_one(
            "check-stack-lock",
            xtask::check_stack_lock(&root).map(|r| println!("{}", r.log_line())),
        ),
        "check-scope" => run_one("check-scope", xtask::check_scope(&root)),
        "contracts" => match args.get(1..).unwrap_or(&[]) {
            [] => run_one(
                "contracts",
                xtask::contracts::check_contracts(&root).and_then(|r| {
                    for line in &r.lines {
                        println!("{line}");
                    }
                    for w in &r.warnings {
                        println!("WARN [contracts]: {w}");
                    }
                    if r.errors.is_empty() {
                        Ok(())
                    } else {
                        Err(r.errors)
                    }
                }),
            ),
            [flag] if flag == "--write-budget" => run_one(
                "contracts --write-budget",
                xtask::contracts::write_budget(&root).map(|lines| {
                    for line in &lines {
                        println!("{line}");
                    }
                }),
            ),
            _ => {
                eprintln!("usage: xtask contracts [--write-budget]");
                ExitCode::from(2)
            }
        },
        "check-beads" => run_one(
            "check-beads",
            xtask::beads::check_beads(&root).map(|r| {
                println!("{}", r.log_line());
                for w in &r.warnings {
                    println!("WARN [check-beads]: {w}");
                }
            }),
        ),
        "check-claims" => run_one("check-claims", xtask::check_claims(&root)),
        "check-det" => run_one(
            "check-det",
            xtask::check_det(&root).map(|r| println!("{}", r.log_line())),
        ),
        "check-kernels" => run_one(
            "check-kernels",
            xtask::kernels::check_kernels(&root).map(|r| println!("{}", r.log_line())),
        ),
        "check-refclass" => run_one(
            "check-refclass",
            xtask::refclass::check_refclass(&root).map(|r| println!("{}", r.log_line())),
        ),
        "check-refusals" => run_one(
            "check-refusals",
            xtask::refusals::check_refusals(&root).map(|r| {
                println!("{}", r.log_line());
                for w in &r.warnings {
                    println!("WARN [check-refusals]: {w}");
                }
            }),
        ),
        "gen-refusals" => run_one(
            "gen-refusals",
            xtask::refusals::gen_refusals(&root).map(|wrote| {
                let what = if wrote { "wrote" } else { "unchanged:" };
                println!("{what} {}", xtask::refusals::CATALOG_PATH);
            }),
        ),
        "check-verbs" => run_one(
            "check-verbs",
            xtask::verbs::check_verbs(&root).map(|r| println!("{}", r.log_line())),
        ),
        "gen-verbs" => run_one(
            "gen-verbs",
            xtask::verbs::gen_verbs(&root).map(|wrote| {
                let what = if wrote { "wrote" } else { "unchanged:" };
                println!("{what} {}", xtask::verbs::CATALOG_PATH);
            }),
        ),
        "registry-check" => run_one(
            "registry-check",
            xtask::check_sources_registry(&root).and_then(|lines| {
                let cal = xtask::check_disclosure_calendar(&root)?;
                for line in lines {
                    println!("{line}");
                }
                println!("{cal}");
                Ok(())
            }),
        ),
        "forecast-rules-hash"
        | "forecast-record-hash"
        | "forecast-record-verify"
        | "forecast-record-score" => {
            let Some(path) = args.get(1).map(PathBuf::from) else {
                eprintln!("{cmd} needs a path");
                return ExitCode::from(2);
            };
            let res = match cmd {
                "forecast-rules-hash" => xtask::forecast::rules_hash(&path).map(|d| vec![d]),
                "forecast-record-hash" => {
                    xtask::forecast::record_hash(&root, &path).map(|d| vec![d])
                }
                "forecast-record-score" => xtask::forecast::record_score(&root, &path),
                _ => xtask::forecast::record_verify(&root, &path),
            };
            run_one(
                cmd,
                res.map(|lines| {
                    for line in lines {
                        println!("{line}");
                    }
                }),
            )
        }
        "forecast-rules-order" => run_one(
            cmd,
            xtask::forecast::rules_order(&root).map(|line| println!("{line}")),
        ),
        "forecast-baseline" => run_one(
            cmd,
            (match args.as_slice() {
                [_] => xtask::forecast::baseline_lines(&root),
                [_, flag, cut] if flag == "--as-of" => {
                    xtask::forecast::baseline_lines_as_of(&root, cut)
                }
                _ => Err(vec!["usage: forecast-baseline [--as-of YYYY-MM-DD]".into()]),
            })
            .map(|lines| {
                for line in lines {
                    println!("{line}");
                }
            }),
        ),
        // The bill goes to stdout alone, so it can be redirected to a file.
        "sbom" => {
            let binary = match (args.get(1).map(String::as_str), args.get(2)) {
                (None, _) => None,
                (Some("--binary"), Some(path)) if args.len() == 3 => Some(PathBuf::from(path)),
                _ => {
                    eprintln!("usage: xtask sbom [--binary <path>]");
                    return ExitCode::from(2);
                }
            };
            match xtask::sbom::sbom(&root, binary.as_deref()) {
                Ok(json) => {
                    print!("{json}");
                    ExitCode::SUCCESS
                }
                Err(errs) => {
                    for e in errs {
                        eprintln!("sbom FAIL: {e}");
                    }
                    ExitCode::from(2)
                }
            }
        }
        "check-int-as-001a" => match xtask::int_as::check_int_as_001a(&root) {
            Ok((report, lock)) => {
                if args.get(1).map(String::as_str) == Some("--json") {
                    for row in &report.rows {
                        println!("{}", row.log_line());
                    }
                }
                println!("{}", report.status_line(&lock));
                ExitCode::SUCCESS
            }
            Err(errs) => {
                for e in errs {
                    eprintln!("ERROR [check-int-as-001a]: {e}");
                }
                ExitCode::from(2)
            }
        },
        "check-overlay-patch" => match xtask::overlay::parse_check_overlay_args(&args[1..]) {
            Ok(parsed) => match xtask::overlay::check_overlay_patch_files(&root, &parsed) {
                Ok(xtask::overlay::OverlayCheckOutcome::Approved(handoff)) => {
                    if parsed.json {
                        println!("{}", handoff.audit_json());
                    } else {
                        println!(
                            "check-overlay-patch: PASS approval={} patch_digest={} core_revision={}",
                            handoff.approval_id(),
                            handoff.patch_digest(),
                            handoff.core_revision()
                        );
                    }
                    ExitCode::SUCCESS
                }
                Ok(xtask::overlay::OverlayCheckOutcome::Rejected(report)) => {
                    if parsed.json {
                        println!("{}", report.to_json_line());
                    } else {
                        eprintln!(
                            "check-overlay-patch: REFUSED {} finding(s) for overlay={} patch_digest={}",
                            report.findings.len(),
                            report.overlay_id,
                            report.patch_digest
                        );
                        for f in &report.findings {
                            eprintln!(
                                "  {}:{} [{}] {}: {}",
                                f.file,
                                f.line,
                                f.refusal.code,
                                f.kind.tag(),
                                f.refusal.what
                            );
                        }
                    }
                    ExitCode::from(2)
                }
                Err(err) => {
                    if parsed.json {
                        println!("{}", err.to_json_line());
                    } else {
                        eprintln!("ERROR [check-overlay-patch]: {err}");
                    }
                    ExitCode::from(2)
                }
            },
            Err(msg) => {
                eprintln!("{msg}");
                ExitCode::from(2)
            }
        },
        "pilot-design" => match xtask::pilot::parse_pilot_design_args(&args[1..]) {
            Ok(parsed) => match xtask::pilot::run_pilot_design(&root, &parsed) {
                Ok(out) => {
                    println!("{}", out.rendered);
                    ExitCode::SUCCESS
                }
                Err(refusal) => {
                    if parsed.format == xtask::pilot::PilotFormat::Json {
                        println!("{}", xtask::pilot::refusal_to_json_line(&refusal));
                    } else {
                        eprintln!(
                            "ERROR [pilot-design]: [{}] {} (fix: {})",
                            refusal.code, refusal.what, refusal.fix
                        );
                    }
                    ExitCode::from(2)
                }
            },
            Err(msg) => {
                eprintln!("{msg}");
                ExitCode::from(2)
            }
        },
        "salted-review" => match xtask::review::parse_salted_review_args(&args[1..]) {
            Ok(parsed) => {
                let json = matches!(
                    parsed,
                    xtask::review::SaltedReviewCommand::Estimate { json: true, .. }
                        | xtask::review::SaltedReviewCommand::BuildPacket { json: true, .. }
                        | xtask::review::SaltedReviewCommand::VerifyKey { json: true, .. }
                );
                match xtask::review::run_salted_review(&root, &parsed) {
                    Ok(out) => {
                        println!("{out}");
                        ExitCode::SUCCESS
                    }
                    Err(refusal) => {
                        if json {
                            println!("{}", xtask::pilot::refusal_to_json_line(&refusal));
                        } else {
                            eprintln!(
                                "ERROR [salted-review]: [{}] {} (fix: {})",
                                refusal.code, refusal.what, refusal.fix
                            );
                        }
                        ExitCode::from(2)
                    }
                }
            }
            Err(msg) => {
                eprintln!("{msg}");
                ExitCode::from(2)
            }
        },
        "junior-campaign" => match xtask::junior::parse_junior_campaign_args(&args[1..]) {
            Ok(parsed) => match xtask::junior::run_junior_campaign(&root, &parsed) {
                Ok(out) => {
                    println!("{}", out.rendered);
                    ExitCode::SUCCESS
                }
                Err(refusal) => {
                    if parsed.json {
                        println!("{}", xtask::pilot::refusal_to_json_line(&refusal));
                    } else {
                        eprintln!(
                            "ERROR [junior-campaign]: [{}] {} (fix: {})",
                            refusal.code, refusal.what, refusal.fix
                        );
                    }
                    ExitCode::from(2)
                }
            },
            Err(msg) => {
                eprintln!("{msg}");
                ExitCode::from(2)
            }
        },
        "reserves-check" => match xtask::reserves::parse_reserves_check_args(&args[1..]) {
            Ok(parsed) => match xtask::reserves::run_reserves_check(&root, &parsed) {
                Ok(out) => {
                    println!("{out}");
                    ExitCode::SUCCESS
                }
                Err(refusal) => {
                    if parsed.json() {
                        println!("{}", xtask::pilot::refusal_to_json_line(&refusal));
                    } else {
                        eprintln!(
                            "ERROR [reserves-check]: [{}] {} (fix: {})",
                            refusal.code, refusal.what, refusal.fix
                        );
                    }
                    ExitCode::from(2)
                }
            },
            Err(msg) => {
                eprintln!("{msg}");
                ExitCode::from(2)
            }
        },
        "render-report" => match xtask::report::parse_render_report_args(&args[1..]) {
            Ok(parsed) => match xtask::report::run_render_report(&root, &parsed) {
                Ok(out) => {
                    println!("{out}");
                    ExitCode::SUCCESS
                }
                Err(refusal) => {
                    if parsed.json() {
                        println!("{}", xtask::pilot::refusal_to_json_line(&refusal));
                    } else {
                        eprintln!(
                            "ERROR [render-report]: [{}] {} (fix: {})",
                            refusal.code, refusal.what, refusal.fix
                        );
                    }
                    ExitCode::from(2)
                }
            },
            Err(msg) => {
                eprintln!("{msg}");
                ExitCode::from(2)
            }
        },
        "check-docs-drift" => match xtask::contracts::check_docs_drift(&root) {
            Ok(report) => {
                println!("{}", report.log_line());
                ExitCode::SUCCESS
            }
            Err(errs) => {
                for e in errs {
                    eprintln!("ERROR [check-docs-drift]: {e}");
                }
                ExitCode::from(2)
            }
        },
        "check-int-honesty" => match xtask::int_as::check_int_honesty(&root) {
            Ok(report) => {
                println!("{}", report.log_line());
                ExitCode::SUCCESS
            }
            Err(errs) => {
                for e in errs {
                    eprintln!("ERROR [check-int-honesty]: {e}");
                }
                ExitCode::from(2)
            }
        },
        "check-loc-includes" => match xtask::loc::check_loc_includes_ratchet(&root) {
            Ok(report) => {
                println!("{}", report.log_line());
                for hint in &report.burn_down_hints {
                    println!("HINT [check-loc-includes]: {hint}");
                }
                ExitCode::SUCCESS
            }
            Err(errs) => {
                for e in errs {
                    eprintln!("ERROR [check-loc-includes]: {e}");
                }
                ExitCode::from(2)
            }
        },
        "check-all" => match xtask::check_all(&root) {
            Ok(report) => {
                println!(
                    "GATE-LAYERS-00 PASS: {} crates registered, {} actual Rust LOC (planned {}, ceiling {})",
                    report.rows.len(),
                    report.total_actual,
                    report.total_planned,
                    report.total_ceiling
                );
                // check_all ran these checks and they passed; read again for their counts.
                if let Ok(det) = xtask::check_det(&root) {
                    println!("{}", det.log_line());
                }
                if let Ok(kernels) = xtask::kernels::check_kernels(&root) {
                    println!("{}", kernels.log_line());
                }
                if let Ok(rc) = xtask::refclass::check_refclass(&root) {
                    println!("{}", rc.log_line());
                }
                if let Ok(lock) = xtask::check_stack_lock(&root) {
                    println!("{}", lock.log_line());
                }
                if let Ok(report) = xtask::oracle::check(&root) {
                    println!("{}", report.log_line());
                }
                if let Ok(line) = xtask::check_calendars(&root) {
                    println!("{line}");
                }
                if let Ok(line) = xtask::check_books(&root) {
                    println!("{line}");
                }
                if let Ok(line) = xtask::check_disclosure_calendar(&root) {
                    println!("{line}");
                }
                if let Ok(line) = xtask::check_posting_automaton(&root) {
                    println!("{line}");
                }
                if let Ok(report) = xtask::refusals::check_refusals(&root) {
                    println!("{}", report.log_line());
                    for w in &report.warnings {
                        println!("WARN [check-refusals]: {w}");
                    }
                }
                if let Ok(report) = xtask::verbs::check_verbs(&root) {
                    println!("{}", report.log_line());
                }
                if let Ok((report, lock)) = xtask::int_as::check_int_as_001a(&root) {
                    println!("{}", report.status_line(&lock));
                }
                if let Ok(report) = xtask::int_as::check_int_honesty(&root) {
                    println!("{}", report.log_line());
                }
                if let Ok(report) = xtask::beads::check_beads(&root) {
                    println!("{}", report.log_line());
                    for w in &report.warnings {
                        println!("WARN [check-beads]: {w}");
                    }
                }
                if let Ok(report) = xtask::contracts::check_contracts(&root)
                    && let Some(summary) = report.lines.last()
                {
                    println!("{summary}");
                }
                if let Ok(report) = xtask::contracts::check_docs_drift(&root) {
                    println!("{}", report.log_line());
                }
                match xtask::loc::check_amend(&root, "HEAD", false) {
                    Ok(report) => {
                        println!("{}", report.log_line());
                        for w in &report.warnings {
                            println!("WARN [check-amend] (telemetry, non-blocking): {w}");
                        }
                    }
                    Err(errs) => {
                        for e in &errs {
                            println!("WARN [check-amend] (telemetry, non-blocking): {e}");
                        }
                    }
                }
                if let Ok(ratchet) = xtask::loc::check_loc_includes_ratchet(&root) {
                    println!("{}", ratchet.log_line());
                    for hint in &ratchet.burn_down_hints {
                        println!("HINT [check-loc-includes]: {hint}");
                    }
                }
                ExitCode::SUCCESS
            }
            Err(errs) => {
                for e in errs {
                    eprintln!("GATE-LAYERS-00 FAIL: {e}");
                }
                ExitCode::from(2)
            }
        },
        other => {
            eprintln!("Unknown xtask command: {other}");
            ExitCode::from(2)
        }
    }
}

fn run_one(name: &str, res: Result<(), Vec<String>>) -> ExitCode {
    match res {
        Ok(()) => {
            println!("{name}: PASS");
            ExitCode::SUCCESS
        }
        Err(errs) => {
            for e in errs {
                eprintln!("{name} FAIL: {e}");
            }
            ExitCode::from(2)
        }
    }
}
