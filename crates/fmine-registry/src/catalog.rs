//! Canonical workspace Rust LOC and budget telemetry scanner (`NB-19.1`, `bd-c36z.1`).
//!
//! Single S0 source of truth shared by `xtask check-all` / `xtask check-amend` and `fmine doctor`
//! so crate LOC counts never diverge between governance checks and live CLI diagnostics.
//!
//! Determinism: Exact

use std::fs;
use std::path::{Path, PathBuf};

/// One crate row parsed from `registries/loc_budget.toml` with measured Rust LOC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrateLocRow {
    pub name: String,
    pub layer: String,
    pub subsystem: String,
    pub planned_loc: usize,
    pub ceiling_loc: usize,
    /// Actual measured non-blank Rust lines across the entire crate directory (`src/`, `tests/`, `benches/`, etc.).
    pub actual_loc: usize,
    /// True if `crates/<name>` exists on disk.
    pub crate_dir_exists: bool,
    /// True if `planned_loc > 0` and `actual_loc >= 80%` of `planned_loc`.
    pub warn_80_pct: bool,
    /// True if `actual_loc > planned_loc`.
    pub over_planned: bool,
    /// True if `actual_loc > ceiling_loc`.
    pub over_ceiling: bool,
}

/// Aggregate workspace LOC scan derived from `registries/loc_budget.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceLocScan {
    pub header_planned: Option<usize>,
    pub header_ceiling: Option<usize>,
    pub rows: Vec<CrateLocRow>,
    pub total_planned: usize,
    pub total_ceiling: usize,
    pub total_actual: usize,
}

/// Deterministically count non-blank `.rs` lines across `dir` (sorted traversal, skipping `target/`).
#[must_use]
pub fn count_rust_loc(dir: &Path) -> usize {
    collect_rs_files(dir)
        .into_iter()
        .map(|p| {
            fs::read_to_string(p)
                .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
                .unwrap_or(0)
        })
        .sum()
}

fn collect_rs_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if !dir.exists() {
        return out;
    }
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(entries) = fs::read_dir(d) {
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for p in paths {
                if p.is_dir() {
                    if p.file_name().and_then(|n| n.to_str()) == Some("target") {
                        continue;
                    }
                    stack.push(p);
                } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// Parse `<workspace_root>/registries/loc_budget.toml` and count Rust LOC for every registered crate.
pub fn scan_workspace_loc_budgets(workspace_root: &Path) -> Result<WorkspaceLocScan, String> {
    let budget_path = workspace_root.join("registries/loc_budget.toml");
    let content = fs::read_to_string(&budget_path)
        .map_err(|e| format!("failed to read {}: {e}", budget_path.display()))?;

    let mut rows = Vec::new();
    let mut header_planned: Option<usize> = None;
    let mut header_ceiling: Option<usize> = None;
    let mut cur_name = String::new();
    let mut cur_layer = String::new();
    let mut cur_subsystem = String::new();
    let mut cur_planned = 0usize;
    let mut cur_ceiling = 0usize;
    let mut in_crate = false;

    let flush = |name: &str,
                 layer: &str,
                 subsystem: &str,
                 planned: usize,
                 ceiling: usize,
                 rows: &mut Vec<CrateLocRow>| {
        if name.is_empty() {
            return;
        }
        let crate_dir = workspace_root.join("crates").join(name);
        let crate_dir_exists = crate_dir.is_dir();
        let actual_loc = if crate_dir_exists {
            count_rust_loc(&crate_dir)
        } else {
            0
        };
        let warn_80_pct =
            planned > 0 && actual_loc.saturating_mul(100) >= planned.saturating_mul(80);
        let over_planned = actual_loc > planned;
        let over_ceiling = actual_loc > ceiling;
        rows.push(CrateLocRow {
            name: name.to_string(),
            layer: layer.to_string(),
            subsystem: subsystem.to_string(),
            planned_loc: planned,
            ceiling_loc: ceiling,
            actual_loc,
            crate_dir_exists,
            warn_80_pct,
            over_planned,
            over_ceiling,
        });
    };

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line == "[[crate]]" {
            if in_crate {
                flush(
                    &cur_name,
                    &cur_layer,
                    &cur_subsystem,
                    cur_planned,
                    cur_ceiling,
                    &mut rows,
                );
            }
            cur_name.clear();
            cur_layer.clear();
            cur_subsystem.clear();
            cur_planned = 0;
            cur_ceiling = 0;
            in_crate = true;
        } else if !in_crate {
            if let Some(val) = strip_kv_usize(line, "program_planned_loc") {
                header_planned = Some(val);
            } else if let Some(val) = strip_kv_usize(line, "program_ceiling_loc") {
                header_ceiling = Some(val);
            }
        } else if let Some(val) = strip_kv_str(line, "name") {
            cur_name = val;
        } else if let Some(val) = strip_kv_str(line, "layer") {
            cur_layer = val;
        } else if let Some(val) = strip_kv_str(line, "subsystem") {
            cur_subsystem = val;
        } else if let Some(val) = strip_kv_usize(line, "planned_loc") {
            cur_planned = val;
        } else if let Some(val) = strip_kv_usize(line, "ceiling_loc") {
            cur_ceiling = val;
        }
    }

    if in_crate {
        flush(
            &cur_name,
            &cur_layer,
            &cur_subsystem,
            cur_planned,
            cur_ceiling,
            &mut rows,
        );
    }

    let total_planned = rows.iter().map(|r| r.planned_loc).sum();
    let total_ceiling = rows.iter().map(|r| r.ceiling_loc).sum();
    let total_actual = rows.iter().map(|r| r.actual_loc).sum();

    Ok(WorkspaceLocScan {
        header_planned,
        header_ceiling,
        rows,
        total_planned,
        total_ceiling,
        total_actual,
    })
}

fn strip_kv_str(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?.trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn strip_kv_usize(line: &str, key: &str) -> Option<usize> {
    let rest = line.strip_prefix(key)?.trim_start();
    let rest = rest.strip_prefix('=')?.trim();
    let num_part = rest.split('#').next().unwrap_or(rest).trim();
    num_part.replace('_', "").parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempGuard(PathBuf);
    impl Drop for TempGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp_ws(tag: &str) -> TempGuard {
        let p = std::env::temp_dir().join(format!(
            "fmine-registry-catalog-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join("registries")).expect("mkdir registries");
        TempGuard(p)
    }

    #[test]
    fn count_rust_loc_counts_src_and_tests_and_skips_blanks_and_target() {
        let g = temp_ws("counts");
        let k = g.0.join("crates/alpha");
        fs::create_dir_all(k.join("src")).expect("src");
        fs::create_dir_all(k.join("tests")).expect("tests");
        fs::create_dir_all(k.join("target")).expect("target");
        fs::write(
            k.join("src/lib.rs"),
            "pub fn a() {}\n\n   \npub fn b() {}\n",
        )
        .expect("lib");
        fs::write(k.join("tests/t.rs"), "#[test]\nfn t() {}\n").expect("test");
        fs::write(k.join("target/gen.rs"), "pub fn ignored() {}\n").expect("target");
        fs::write(k.join("README.md"), "not rust\n").expect("md");
        assert_eq!(count_rust_loc(&k), 4);
    }

    #[test]
    fn scan_workspace_loc_budgets_matches_src_plus_tests_and_flags_overruns() {
        let g = temp_ws("scan");
        let k = g.0.join("crates/alpha");
        fs::create_dir_all(k.join("src")).expect("src");
        fs::create_dir_all(k.join("tests")).expect("tests");
        fs::write(
            k.join("src/lib.rs"),
            (0..6)
                .map(|i| format!("pub const A{i}: u64 = {i};\n"))
                .collect::<String>(),
        )
        .expect("lib");
        fs::write(
            k.join("tests/t.rs"),
            (0..7)
                .map(|i| format!("const T{i}: u64 = {i};\n"))
                .collect::<String>(),
        )
        .expect("tests");
        fs::write(
            g.0.join("registries/loc_budget.toml"),
            "program_planned_loc = 10\nprogram_ceiling_loc = 12\n\n\
             [[crate]]\nname = \"alpha\"\nlayer = \"S0\"\nsubsystem = \"Bedrock\"\nplanned_loc = 10\nceiling_loc = 12\n",
        )
        .expect("budget");

        let scan = scan_workspace_loc_budgets(&g.0).expect("scan");
        assert_eq!(scan.header_planned, Some(10));
        assert_eq!(scan.header_ceiling, Some(12));
        assert_eq!(scan.rows.len(), 1);
        assert_eq!(scan.rows[0].actual_loc, 13);
        assert!(scan.rows[0].crate_dir_exists);
        assert!(scan.rows[0].warn_80_pct);
        assert!(scan.rows[0].over_planned);
        assert!(scan.rows[0].over_ceiling);
        assert_eq!(scan.total_actual, 13);
    }

    #[test]
    fn scan_workspace_loc_budgets_errors_when_missing() {
        let g = temp_ws("missing");
        let err = scan_workspace_loc_budgets(&g.0).expect_err("missing budget");
        assert!(err.contains("loc_budget.toml"), "{err}");
    }
}
