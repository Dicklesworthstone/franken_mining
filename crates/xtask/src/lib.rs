//! FrankenMining `xtask` governance and architectural verification library (`GATE-LAYERS-00`, BD-003..BD-015).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub mod beads;
pub mod claims;
pub mod contracts;
pub mod forecast;
pub mod int_as;
pub mod junior;
pub mod kernels;
pub mod lifts;
pub mod loc;
pub mod oracle;
pub mod overlay;
pub mod pilot;
pub mod refclass;
pub mod refusals;
pub mod report;
pub mod reserves;
pub mod review;
pub mod sbom;
pub mod verbs;

/// Summary row for a single crate's LOC budget (`BD-003`, `BD-012`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrateBudgetRow {
    /// Crate name (`fmine-*`).
    pub name: String,
    /// Architectural layer (`S0`, `S1`, `K0`..`K4`, `E`, `V`, `U`, `T`, `GATED`).
    pub layer: String,
    /// §0.5 subsystem (`Bedrock` .. `Testpit`).
    pub subsystem: String,
    /// Planned LOC budget.
    pub planned_loc: usize,
    /// Hard 1.15x ceiling LOC budget.
    pub ceiling_loc: usize,
    /// Actual measured Rust LOC across `src/`, `tests/`, `benches/`.
    pub actual_loc: usize,
    /// True if `actual_loc >= 80%` of `planned_loc`.
    pub warn_80_pct: bool,
    /// True if `actual_loc > planned_loc`.
    pub over_planned: bool,
    /// True if `actual_loc > ceiling_loc`.
    pub over_ceiling: bool,
}

/// Aggregate LOC report across the workspace (`BD-003`, `BD-012`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocReport {
    /// All 59 registered crate rows.
    pub rows: Vec<CrateBudgetRow>,
    /// Total planned LOC across all registered crates.
    pub total_planned: usize,
    /// Total ceiling LOC across all registered crates.
    pub total_ceiling: usize,
    /// Total actual Rust LOC across all existing workspace crates.
    pub total_actual: usize,
}

/// Parse `registries/loc_budget.toml` and count actual Rust lines (`BD-003`, `BD-012`).
pub fn check_loc_budget(root: &Path) -> Result<LocReport, Vec<String>> {
    let budget_path = root.join("registries/loc_budget.toml");
    let content = fs::read_to_string(&budget_path)
        .map_err(|e| vec![format!("failed to read {}: {e}", budget_path.display())])?;

    let mut rows = Vec::new();
    let mut errors = Vec::new();
    let mut header_planned: Option<usize> = None;
    let mut header_ceiling: Option<usize> = None;
    let mut cur_name = String::new();
    let mut cur_layer = String::new();
    let mut cur_subsystem = String::new();
    let mut cur_planned = 0usize;
    let mut cur_ceiling = 0usize;
    let mut in_crate = false;

    // The ceiling is `loc::evaluate`'s: §28.4.4 lets a change with net LOC ≤ 0 through, so it needs the change.
    let flush = |name: &str,
                 layer: &str,
                 subsystem: &str,
                 planned: usize,
                 ceiling: usize,
                 rows: &mut Vec<CrateBudgetRow>| {
        if name.is_empty() {
            return;
        }
        let crate_dir = root.join("crates").join(name);
        let actual_loc = if crate_dir.exists() {
            count_rust_loc(&crate_dir)
        } else {
            0
        };
        let warn_80_pct = planned > 0 && actual_loc * 100 >= planned * 80;
        let over_planned = actual_loc > planned;
        let over_ceiling = actual_loc > ceiling;
        rows.push(CrateBudgetRow {
            name: name.to_string(),
            layer: layer.to_string(),
            subsystem: subsystem.to_string(),
            planned_loc: planned,
            ceiling_loc: ceiling,
            actual_loc,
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
        } else if in_crate {
            if let Some(val) = strip_kv_str(line, "name") {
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

    if rows.len() < 59 {
        errors.push(format!(
            "registries/loc_budget.toml must contain all 59 crates (§28.3), found {}",
            rows.len()
        ));
    }

    let total_planned: usize = rows.iter().map(|r| r.planned_loc).sum();
    let total_ceiling: usize = rows.iter().map(|r| r.ceiling_loc).sum();
    let total_actual: usize = rows.iter().map(|r| r.actual_loc).sum();

    // The §28.3 totals include registered amendments through BUDGET-AMEND-038.
    const EXPECTED_PLANNED_LOC: usize = 1_235_200;
    const EXPECTED_CEILING_LOC: usize = 1_398_200;

    match header_planned {
        None => errors.push(
            "registries/loc_budget.toml missing top-level program_planned_loc header".to_string(),
        ),
        Some(hp) if hp != total_planned => errors.push(format!(
            "program_planned_loc header ({hp}) in loc_budget.toml does not equal sum of [[crate]] planned_loc ({total_planned})"
        )),
        Some(_) => {}
    }
    match header_ceiling {
        None => errors.push(
            "registries/loc_budget.toml missing top-level program_ceiling_loc header".to_string(),
        ),
        Some(hc) if hc != total_ceiling => errors.push(format!(
            "program_ceiling_loc header ({hc}) in loc_budget.toml does not equal sum of [[crate]] ceiling_loc ({total_ceiling})"
        )),
        Some(_) => {}
    }

    if total_planned != EXPECTED_PLANNED_LOC {
        errors.push(format!(
            "total_planned in loc_budget.toml must equal {EXPECTED_PLANNED_LOC} (§28.3 and registered amendments), found {total_planned}"
        ));
    }
    if total_ceiling != EXPECTED_CEILING_LOC {
        errors.push(format!(
            "total_ceiling in loc_budget.toml must equal {EXPECTED_CEILING_LOC} (§28.3 and registered amendments), found {total_ceiling}"
        ));
    }

    if errors.is_empty() {
        Ok(LocReport {
            rows,
            total_planned,
            total_ceiling,
            total_actual,
        })
    } else {
        Err(errors)
    }
}

/// Validate downward-only layer dependencies (`L-1`, `BD-004`).
pub fn check_layers(root: &Path) -> Result<(), Vec<String>> {
    let report = check_loc_budget(root)?;
    let crate_layers: BTreeMap<String, String> =
        report.rows.into_iter().map(|r| (r.name, r.layer)).collect();

    let topo_path = root.join("registries/workspace_topology.toml");
    let topo_text = fs::read_to_string(&topo_path)
        .map_err(|e| vec![format!("failed to read {}: {e}", topo_path.display())])?;

    let mut ranks = BTreeMap::new();
    let mut allowed_same_layer = BTreeSet::new();
    let mut in_ranks = false;
    let mut in_edge = false;
    let mut edge_from = String::new();
    let mut edge_to = String::new();

    for raw_line in topo_text.lines() {
        let line = raw_line.trim();
        if line == "[layer_ranks]" {
            in_ranks = true;
            in_edge = false;
            continue;
        } else if line == "[[allowed_same_layer_edge]]" {
            if in_edge && !edge_from.is_empty() && !edge_to.is_empty() {
                allowed_same_layer.insert((edge_from.clone(), edge_to.clone()));
            }
            edge_from.clear();
            edge_to.clear();
            in_ranks = false;
            in_edge = true;
            continue;
        } else if line.starts_with('[') {
            in_ranks = false;
            in_edge = false;
        }

        if in_ranks {
            if let Some((k, v)) = line.split_once('=')
                && let Ok(r) = v.trim().parse::<usize>()
            {
                ranks.insert(k.trim().to_string(), r);
            }
        } else if in_edge {
            if let Some(val) = strip_kv_str(line, "from") {
                edge_from = val;
            } else if let Some(val) = strip_kv_str(line, "to") {
                edge_to = val;
            }
        }
    }
    if in_edge && !edge_from.is_empty() && !edge_to.is_empty() {
        allowed_same_layer.insert((edge_from, edge_to));
    }

    let mut errors = Vec::new();
    for member_toml in workspace_member_manifests(root)? {
        let (pkg_name, deps, _dev_deps) = parse_cargo_manifest(&member_toml)?;
        if pkg_name == "xtask" {
            continue;
        }
        let Some(from_layer) = crate_layers.get(&pkg_name) else {
            errors.push(format!(
                "crate {pkg_name} not registered in loc_budget.toml"
            ));
            continue;
        };
        let Some(&from_rank) = ranks.get(from_layer) else {
            errors.push(format!("unknown layer {from_layer} for crate {pkg_name}"));
            continue;
        };
        for dep in deps {
            if !dep.starts_with("fmine-") {
                continue;
            }
            let Some(to_layer) = crate_layers.get(&dep) else {
                errors.push(format!(
                    "dependency {dep} of {pkg_name} not registered in loc_budget.toml"
                ));
                continue;
            };
            let Some(&to_rank) = ranks.get(to_layer) else {
                errors.push(format!("unknown layer {to_layer} for dependency {dep}"));
                continue;
            };
            validate_layer_edge(
                &pkg_name,
                from_layer,
                from_rank,
                &dep,
                to_layer,
                to_rank,
                &allowed_same_layer,
            )
            .err()
            .into_iter()
            .for_each(|e| errors.push(e));
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Validate a single dependency edge `(from -> to)` against layer ranks and allowed intra-layer DAG edges (`BD-004`).
pub fn validate_layer_edge(
    from_crate: &str,
    from_layer: &str,
    from_rank: usize,
    to_crate: &str,
    to_layer: &str,
    to_rank: usize,
    allowed_same_layer: &BTreeSet<(String, String)>,
) -> Result<(), String> {
    if from_rank < to_rank {
        return Err(format!(
            "upward layer dependency forbidden (L-1): {from_crate} ({from_layer}, rank {from_rank}) -> {to_crate} ({to_layer}, rank {to_rank})"
        ));
    }
    if from_rank == to_rank
        && from_layer != "T"
        && !allowed_same_layer.contains(&(from_crate.to_string(), to_crate.to_string()))
    {
        return Err(format!(
            "undeclared same-layer dependency (L-1): {from_crate} ({from_layer}) -> {to_crate} ({to_layer}); register in workspace_topology.toml"
        ));
    }
    Ok(())
}

/// Validate that no workspace crate pulls a banned dependency from `deny.toml` (`L-5`, `BD-005`)
/// and no production crate depends on a `T`-layer oracle crate (`GATE-ORACLE-01`, `BD-013`).
pub fn check_deps(root: &Path) -> Result<(), Vec<String>> {
    let deny_path = root.join("deny.toml");
    let deny_text = fs::read_to_string(&deny_path)
        .map_err(|e| vec![format!("failed to read {}: {e}", deny_path.display())])?;

    let banned =
        banned_crates(&deny_text).map_err(|e| vec![format!("{}: {e}", deny_path.display())])?;
    // An empty list would pass every crate, so a deny.toml this reader cannot parse fails instead.
    if banned.is_empty() {
        return Err(vec![format!(
            "{}: no banned crate read (expected `{{ name = \"...\" }}` rows in a multi-line `[bans] deny`)",
            deny_path.display()
        )]);
    }

    let oracle_crates: BTreeSet<&str> = oracle::ORACLE_CRATES.into_iter().collect();

    let mut errors = Vec::new();
    for member_toml in workspace_member_manifests(root)? {
        let (pkg_name, deps, dev_deps) = parse_cargo_manifest(&member_toml)?;
        for dep in deps.iter().chain(dev_deps.iter()) {
            if banned.contains(dep) {
                errors.push(format!(
                    "banned dependency {dep} in crate {pkg_name} (violates L-5 / deny.toml)"
                ));
            }
        }
        if pkg_name != "xtask" && !oracle_crates.contains(pkg_name.as_str()) {
            for dep in &deps {
                if oracle_crates.contains(dep.as_str()) {
                    errors.push(format!(
                        "production crate {pkg_name} depends on oracle/verification crate {dep} (violates GATE-ORACLE-01)"
                    ));
                }
            }
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// `GATE-ORACLE-01` (`BD-013`): [`check_deps`]' direct check, then [`oracle::check`]'s production closure and
/// fixture capture records.
pub fn check_oracle(root: &Path) -> Result<oracle::Report, Vec<String>> {
    check_deps(root)?;
    oracle::check(root)
}

/// Check capability rules (`L-3`, `BD-006`, `BD-073`): ban `open_child_region` and `ambient_root` outside
/// `fmine-runtime`; ban `std::fs`, `std::net`, `std::process`, `SystemTime::now` in `S0`, `K`, and `E` production
/// `src/` files; and in every crate, ban the [`HOST_CAPABILITIES`] outside their owners. A file that a
/// `#[cfg(test)] mod name;` declaration brings in is test code and is not checked ([`test_module_paths`]).
pub fn check_caps(root: &Path) -> Result<(), Vec<String>> {
    let report = check_loc_budget(root)?;
    let crate_layers: BTreeMap<String, String> =
        report.rows.into_iter().map(|r| (r.name, r.layer)).collect();

    let mut errors = Vec::new();
    for member_toml in workspace_member_manifests(root)? {
        let (pkg_name, _, _) = parse_cargo_manifest(&member_toml)?;
        if pkg_name == "xtask" {
            continue;
        }
        let layer = crate_layers.get(&pkg_name).cloned().unwrap_or_default();
        let src_dir = member_toml.parent().unwrap_or(root).join("src");
        let sources: Vec<(PathBuf, String)> = collect_rs_files(&src_dir)
            .into_iter()
            .map(|p| {
                let content = fs::read_to_string(&p).unwrap_or_default();
                (p, content)
            })
            .collect();
        let test_only = test_module_paths(&sources);
        for (rs_file, content) in &sources {
            if test_only.iter().any(|t| rs_file.starts_with(t)) {
                continue;
            }
            let prod_code = strip_cfg_test(content);
            check_caps_in_source(&pkg_name, &layer, rs_file, &prod_code)
                .err()
                .into_iter()
                .for_each(|e| errors.push(e));
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Inspect a single production source string for capability violations (`L-3`, `BD-006`).
pub fn check_caps_in_source(
    pkg_name: &str,
    layer: &str,
    path: &Path,
    prod_code: &str,
) -> Result<(), String> {
    if pkg_name != "fmine-runtime" && prod_code.contains("open_child_region") {
        return Err(format!(
            "{}: `open_child_region` is banned outside `fmine-runtime` (L-3, S3(a))",
            path.display()
        ));
    }
    // The root context holds every capability; other code receives a `Cx` and narrows it (BD-077).
    if pkg_name != "fmine-runtime" && prod_code.contains("ambient_root") {
        return Err(format!(
            "{}: `Cx::ambient_root` is banned outside `fmine-runtime` (L-3, BD-077)",
            path.display()
        ));
    }
    let is_pure_layer =
        (layer == "S0" && pkg_name != "fmine-registry") || layer.starts_with('K') || layer == "E";
    if is_pure_layer {
        for forbidden in [
            "std::fs::",
            "std::net::",
            "std::process::Command",
            "SystemTime::now",
        ] {
            if prod_code.contains(forbidden) {
                return Err(format!(
                    "{}: forbidden capability `{forbidden}` in {pkg_name} ({layer}); K/E/S0 kernels must be pure (L-3)",
                    path.display()
                ));
            }
        }
    }
    for cap in &HOST_CAPABILITIES {
        let owned = cap.owners.iter().any(|(owner, file)| {
            *owner == pkg_name && file.is_none_or(|f| path.ends_with(Path::new("src").join(f)))
        });
        if owned {
            continue;
        }
        if let Some(found) = cap.uses.iter().find(|u| names_path(prod_code, u)) {
            return Err(format!(
                "{}: `{found}` in {pkg_name} is {} (BD-073, THREAT-MODEL-M0 T4)",
                path.display(),
                cap.what
            ));
        }
    }
    if pkg_name != "fmine-runtime" && pkg_name != "fmine-lab" {
        for forbidden in DETACHED_OR_AMBIENT {
            if prod_code.contains(forbidden) {
                return Err(format!(
                    "{}: `{forbidden}` in {pkg_name}: no detached worker or ambient timer outside the runtime (criterion 9)",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

/// The paths that a crate's top-level `#[cfg(test)] mod name;` declarations bring in: `name.rs` and everything
/// under `name/`, beside a `lib.rs`, `main.rs` or `mod.rs` and in `foo/` for `foo.rs`. A declaration nested in an
/// inline module is not followed (as in [`declared_modules`]), so its file is still checked as production code.
/// Nor is a name that the file also declares without `#[cfg(test)]` (`#[cfg(not(test))] mod name;` brings in the
/// same file for production), or one declared with `#[path]`, whose file is elsewhere and is checked.
fn test_module_paths(sources: &[(PathBuf, String)]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for (file, text) in sources {
        let (Some(parent), Some(stem)) = (file.parent(), file.file_stem()) else {
            continue;
        };
        let dir = match file.file_name().and_then(|n| n.to_str()) {
            Some("lib.rs" | "main.rs" | "mod.rs") => parent.to_path_buf(),
            _ => parent.join(stem),
        };
        let (mut test_only, mut compiled) = (BTreeSet::new(), BTreeSet::new());
        let (mut cfg_test, mut path_attr) = (false, false);
        for line in text.lines() {
            let t = line.trim();
            if t.is_empty() || t.starts_with("//") {
                continue;
            }
            if t.starts_with("#[") {
                cfg_test |= t == "#[cfg(test)]";
                path_attr |= t.starts_with("#[path");
                continue;
            }
            if !line.starts_with(char::is_whitespace)
                && t.ends_with(';')
                && let Some(name) = module_name(t)
            {
                if cfg_test && !path_attr {
                    test_only.insert(name);
                } else {
                    compiled.insert(name);
                }
            }
            (cfg_test, path_attr) = (false, false);
        }
        for name in test_only.difference(&compiled) {
            out.push(dir.join(format!("{name}.rs")));
            out.push(dir.join(name));
        }
    }
    out
}

/// A capability that reaches outside the process: the paths that use it, and the code that may (`BD-073`,
/// THREAT-MODEL-M0 §4 and T4). An owner is a package, or a package and one file under its `src/`.
struct HostCapability {
    what: &'static str,
    uses: &'static [&'static str],
    owners: &'static [(&'static str, Option<&'static str>)],
}

/// The host capabilities [`check_caps`] bans in every crate outside their owners.
const HOST_CAPABILITIES: [HostCapability; 5] = [
    HostCapability {
        what: "an IP socket; no product code talks to the network",
        uses: &[
            "std::net",
            "TcpStream",
            "TcpListener",
            "UdpSocket",
            "ToSocketAddrs",
        ],
        owners: &[],
    },
    HostCapability {
        what: "a Unix-domain socket; only fmine-service's local endpoint opens one",
        uses: &["unix::net", "UnixStream", "UnixListener", "UnixDatagram"],
        owners: &[("fmine-service", None)],
    },
    HostCapability {
        what: "a subprocess; only fmine-runtime's bounded runner and the RFC 3161 `openssl` check start one",
        uses: &[
            "process::Command",
            "process::Child",
            "process::Stdio",
            "Command::new",
        ],
        owners: &[
            ("fmine-runtime", None),
            ("fmine-io", Some("forecast/timestamp.rs")),
        ],
    },
    HostCapability {
        what: "an environment read; behaviour comes from arguments and registries",
        uses: &[
            "env::var",
            "env::var_os",
            "env::vars",
            "env::vars_os",
            "env::home_dir",
        ],
        owners: &[],
    },
    HostCapability {
        what: "a read of `TMPDIR`; only the `openssl` check's trust-root snapshot is written there",
        uses: &["env::temp_dir"],
        owners: &[("fmine-io", Some("forecast/timestamp.rs"))],
    },
];

/// Whether `code` names the path `needle`, with no identifier character either side (so `CliCommand::new` is not
/// `Command::new`), or names its last segment in a `use` group (`env::{var, vars}`).
fn names_path(code: &str, needle: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    if code.match_indices(needle).any(|(at, _)| {
        !code[..at].ends_with(ident) && !code[at + needle.len()..].starts_with(ident)
    }) {
        return true;
    }
    let Some((module, last)) = needle.rsplit_once("::") else {
        return false;
    };
    let group = format!("{module}::{{");
    code.match_indices(&group).any(|(at, _)| {
        !code[..at].ends_with(ident)
            && code[at + group.len()..]
                .split('}')
                .next()
                .is_some_and(|items| {
                    items
                        .split(',')
                        .any(|item| item.split_whitespace().next() == Some(last))
                })
    })
}

/// INT-AS-001's criterion 9 in our own code (BD-325): every layer, except the two crates that own these.
const DETACHED_OR_AMBIENT: [&str; 5] = [
    "thread::spawn",
    "thread::Builder",
    "thread::sleep",
    "Instant::now",
    "SystemTime::now",
];

/// Check that every workspace crate has a 10-section `CONTRACT.md` and every module `src/lib.rs` declares, at
/// any visibility and outside `#[cfg(test)]`, is listed in `Allowed Module Families` (`BD-002`, `BD-008`).
pub fn check_scope(root: &Path) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    for member_toml in workspace_member_manifests(root)? {
        let (pkg_name, _, _) = parse_cargo_manifest(&member_toml)?;
        let crate_dir = member_toml.parent().unwrap_or(root);
        let contract_path = crate_dir.join("CONTRACT.md");
        if !contract_path.exists() {
            errors.push(format!(
                "missing CONTRACT.md in crate {pkg_name} ({})",
                contract_path.display()
            ));
            continue;
        }
        let contract = fs::read_to_string(&contract_path).unwrap_or_default();
        for sec in 1..=10 {
            let heading = format!("## {sec}. ");
            if !contract.contains(&heading) {
                errors.push(format!(
                    "{}: missing required contract section `{heading}` (BD-002)",
                    contract_path.display()
                ));
            }
        }
        let allowed_mods = parse_allowed_modules(&contract);
        let lib_rs = crate_dir.join("src/lib.rs");
        if lib_rs.exists() {
            let lib_text = fs::read_to_string(&lib_rs).unwrap_or_default();
            for mod_name in declared_modules(&lib_text) {
                if !allowed_mods.contains(mod_name) {
                    errors.push(format!(
                        "undeclared module `{mod_name}` in {pkg_name}/src/lib.rs not in CONTRACT.md Allowed Module Families {:?} (BD-008)",
                        allowed_mods
                    ));
                }
            }
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// The top-level modules `lib_text` declares, at any visibility (`mod`, `pub mod`, `pub(crate) mod`, …), in a
/// file or inline. A module under `#[cfg(test)]` is skipped; any other private module is reported like a public
/// one, so visibility is no way around the charter (BD-008).
fn declared_modules(lib_text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut cfg_test = false;
    for line in lib_text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("//") {
            continue;
        }
        if t.starts_with("#[") {
            cfg_test |= t == "#[cfg(test)]";
            continue;
        }
        // Top-level items start in column 0; a `mod` nested in another module's body is not a crate module.
        if !cfg_test
            && !line.starts_with(char::is_whitespace)
            && let Some(name) = module_name(t)
        {
            out.push(name);
        }
        cfg_test = false;
    }
    out
}

/// The module name an item line declares (`pub(crate) mod foo {` gives `foo`), or `None`.
fn module_name(item: &str) -> Option<&str> {
    let rest = match item.strip_prefix("pub") {
        Some(v) if v.starts_with('(') => v.get(v.find(')')? + 1..)?.trim_start(),
        Some(v) if v.starts_with(' ') => v.trim_start(),
        Some(_) => return None,
        None => item,
    };
    let name = rest
        .strip_prefix("mod ")?
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .next()?;
    (!name.is_empty()).then_some(name)
}

/// Check `L-6` (`BD-009`, bd-u56b, bd-bsb8): no `pub fn` of a `K` or `E` crate takes a bare `f64` unless
/// `registries/l6_allow.toml` names it, and no `K` or `E` crate exceeds its recorded baseline ceiling in
/// `registries/l6_struct_debt.toml` for bare `f64` `pub fn` return types or `pub struct`/`pub enum` fields
/// (excluding `Claim<f64>`). `fmine-numerics` is exempt: its solvers work on bare numbers by design.
pub fn check_claims(root: &Path) -> Result<(), Vec<String>> {
    let report = check_loc_budget(root)?;
    let crate_layers: BTreeMap<String, String> =
        report.rows.into_iter().map(|r| (r.name, r.layer)).collect();

    let mut sites = Vec::new();
    let mut debt_observed: BTreeMap<String, claims::DebtCounts> = BTreeMap::new();
    let mut errors = Vec::new();
    for member_toml in workspace_member_manifests(root)? {
        let (pkg_name, _, _) = parse_cargo_manifest(&member_toml)?;
        let layer = crate_layers.get(&pkg_name).cloned().unwrap_or_default();
        if !(layer.starts_with('K') || layer == "E") || pkg_name == "fmine-numerics" {
            continue;
        }
        let counts = debt_observed.entry(pkg_name.clone()).or_default();
        let crate_dir = member_toml.parent().unwrap_or(root);
        for rs_file in collect_rs_files(&crate_dir.join("src")) {
            let content = match fs::read_to_string(&rs_file) {
                Ok(c) => c,
                Err(e) => {
                    errors.push(format!("{}: unreadable: {e}", rs_file.display()));
                    continue;
                }
            };
            let prod = strip_cfg_test(&content);
            let file = rs_file
                .strip_prefix(crate_dir)
                .unwrap_or(&rs_file)
                .to_string_lossy()
                .replace('\\', "/");
            for bare in claims::bare_f64_params(&prod) {
                sites.push(claims::Site {
                    krate: pkg_name.clone(),
                    file: file.clone(),
                    bare,
                });
            }
            counts.returns += claims::bare_f64_returns(&prod).len();
            counts.fields += claims::bare_f64_fields(&prod).len();
        }
    }
    let allow_text = match fs::read_to_string(root.join(claims::ALLOW_PATH)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(vec![format!("{}: {e}", claims::ALLOW_PATH)]),
    };
    match claims::parse_allow(&allow_text) {
        Ok(rows) => errors.extend(claims::evaluate(&sites, &rows)),
        Err(e) => errors.extend(e),
    }

    let debt_text = match fs::read_to_string(root.join(claims::DEBT_PATH)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(vec![format!("{}: {e}", claims::DEBT_PATH)]),
    };
    match claims::parse_debt(&debt_text) {
        Ok(rows) => errors.extend(claims::evaluate_debt(&debt_observed, &rows)),
        Err(e) => errors.extend(e),
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Check one source string with no allow-list: any bare `f64` parameter of a `pub fn` fails (`L-6`).
pub fn check_bare_quantity_signature(path: &Path, prod_code: &str) -> Result<(), String> {
    match claims::bare_f64_params(prod_code).first() {
        Some(b) => Err(format!(
            "{}:{}: `{}: f64` in K/E public fn `{}` (L-6): take a typed quantity (fmine-units) or a Claim",
            path.display(),
            b.line,
            b.param,
            b.func
        )),
        None => Ok(()),
    }
}

/// The determinism classes of plan §29.2, as a `//! Determinism: <class>` header names them.
pub const DET_CLASSES: [&str; 4] = [
    "Exact",
    "BitwisePortable",
    "DeterministicPerIsa",
    "ThreadVariant",
];

/// Std float methods that call the platform libm (§29.3), banned in `BitwisePortable` modules. `sqrt`, `mul_add`,
/// `abs`, `floor`, `ceil`, `round`, `min` and `max` are correctly rounded or exact, and allowed.
pub const BANNED_TRANSCENDENTALS: [&str; 21] = [
    "ln", "log2", "log10", "ln_1p", "exp", "exp2", "exp_m1", "sin", "cos", "tan", "asin", "acos",
    "atan", "atan2", "sinh", "cosh", "tanh", "powf", "powi", "cbrt", "hypot",
];

/// The one file allowed to implement transcendentals, by its path relative to the workspace root.
pub const DET_EXEMPT: &str = "crates/fmine-core/src/det.rs";

/// What `check-det` checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetReport {
    /// Production `.rs` files read (every crate except xtask).
    pub files: usize,
    /// Files whose header declares `BitwisePortable`.
    pub bitwise_files: usize,
}

impl DetReport {
    /// The one log line `check-det` and `check-all` print; a passing run has no missing headers or violations.
    #[must_use]
    pub fn log_line(&self) -> String {
        format!(
            "{{\"check\":\"check-det\",\"files\":{},\"headers_missing\":0,\"violations\":0,\"bitwise_files\":{}}}",
            self.files, self.bitwise_files
        )
    }
}

/// Check `PO-NUM-2` (`BD-010`, bd-hp2j.1, plan §29.2–29.3):
/// - every production file of a crate whose layer starts with `K` or is `E` carries `//! Determinism: <class>`,
///   with a class from [`DET_CLASSES`];
/// - a `BitwisePortable` file calls none of [`BANNED_TRANSCENDENTALS`] as `.name(` or `f64::name(`, outside
///   comments and `#[cfg(test)]` code. Only [`DET_EXEMPT`] is exempt.
///
/// An unreadable file is an error.
pub fn check_det(root: &Path) -> Result<DetReport, Vec<String>> {
    let layers: BTreeMap<String, String> = check_loc_budget(root)?
        .rows
        .into_iter()
        .map(|r| (r.name, r.layer))
        .collect();
    let mut errors = Vec::new();
    let mut report = DetReport {
        files: 0,
        bitwise_files: 0,
    };
    for member_toml in workspace_member_manifests(root)? {
        let (pkg_name, _, _) = parse_cargo_manifest(&member_toml)?;
        if pkg_name == "xtask" {
            continue;
        }
        let layer = layers.get(&pkg_name).map_or("", String::as_str);
        let src_dir = member_toml.parent().unwrap_or(root).join("src");
        check_det_dir(root, layer, &src_dir, &mut report, &mut errors);
    }
    if errors.is_empty() {
        Ok(report)
    } else {
        Err(errors)
    }
}

/// `check-det` over one crate's `src` directory.
fn check_det_dir(
    root: &Path,
    layer: &str,
    src_dir: &Path,
    report: &mut DetReport,
    errors: &mut Vec<String>,
) {
    for rs_file in collect_rs_files(src_dir) {
        let rel = rs_file.strip_prefix(root).unwrap_or(&rs_file);
        let content = match fs::read_to_string(&rs_file) {
            Ok(c) => c,
            Err(e) => {
                errors.push(format!("{}: unreadable ({e})", rel.display()));
                continue;
            }
        };
        report.files += 1;
        match check_det_in_source(rel, layer, &strip_cfg_test(&content)) {
            Ok(Some("BitwisePortable")) => report.bitwise_files += 1,
            Ok(_) => {}
            Err(e) => errors.push(e),
        }
    }
}

/// The class a `//! Determinism: <class>` line declares (its first word), if the code has such a line.
fn det_class(prod_code: &str) -> Option<&str> {
    prod_code.lines().find_map(|l| {
        l.trim_start()
            .strip_prefix("//! Determinism:")
            .and_then(|rest| rest.split_whitespace().next())
    })
}

/// Every banned std transcendental call in `prod_code`, as `(line number, name)`, one entry per call: the method
/// form `.name(` and the path form `f64::name(`, with `//` comments removed first. The `(` must follow the name,
/// so `.exp(` never matches `.exp2(` or `.exp_m1(`.
#[must_use]
pub fn banned_transcendental_calls(prod_code: &str) -> Vec<(usize, &'static str)> {
    let mut out = Vec::new();
    for (i, line) in prod_code.lines().enumerate() {
        let code = line.find("//").map_or(line, |at| &line[..at]);
        for name in BANNED_TRANSCENDENTALS {
            for prefix in [".", "f64::"] {
                out.extend(
                    code.matches(&format!("{prefix}{name}("))
                        .map(|_| (i + 1, name)),
                );
            }
        }
    }
    out
}

/// Checks one file's production code (`path` relative to the workspace root, `layer` its crate's layer) and
/// returns its declared class, if any (`PO-NUM-2`, `BD-010`, bd-hp2j.1).
pub fn check_det_in_source<'a>(
    path: &Path,
    layer: &str,
    prod_code: &'a str,
) -> Result<Option<&'a str>, String> {
    let class = det_class(prod_code);
    match class {
        None if layer.starts_with('K') || layer == "E" => {
            return Err(format!(
                "{}: layer {layer} file has no `//! Determinism: <class>` header (plan §29.2; one of {})",
                path.display(),
                DET_CLASSES.join(", ")
            ));
        }
        Some(c) if !DET_CLASSES.contains(&c) => {
            return Err(format!(
                "{}: unknown determinism class `{c}` (plan §29.2; one of {})",
                path.display(),
                DET_CLASSES.join(", ")
            ));
        }
        _ => {}
    }
    if class == Some("BitwisePortable") && path != Path::new(DET_EXEMPT) {
        let calls = banned_transcendental_calls(prod_code);
        if !calls.is_empty() {
            let list: Vec<String> = calls
                .iter()
                .map(|(l, n)| format!("{n} at line {l}"))
                .collect();
            return Err(format!(
                "{}: {} banned std transcendental call(s) in a BitwisePortable module ({}; PO-NUM-2, use \
                 fmine_core::det)",
                path.display(),
                calls.len(),
                list.join(", ")
            ));
        }
    }
    Ok(class)
}

/// `registry-check` (bd-s9j3.1): every `registries/sources/*.toml` parses in the TOML subset and passes the
/// source-registry rules (unique files, paths and digests; lowercase 64-hex digests; `YYYYQn` quarters;
/// registered kinds, URL bases and families; reconstructions pointing at registered rows), and its `issuer`
/// matches its file name. A missing directory is an error: the public lane cannot run without it.
///
/// On success it returns one JSON log line per registry, in file-name order:
/// `{"stage":"registry","issuer","sources","subjects","reconstructions","label_checks","mine_stats_labels",
/// "documents","check":"pass"}`. `label_checks` counts the checks the run makes: a set shared by two
/// reconstructions counts once for each.
///
/// When `registries/transcriptions/<issuer>.toml` exists (git-ignored, so never in CI; bd-plx1), it must parse
/// against the issuer's registered documents and pass the two-reader check with no disagreement; its line is
/// `{"stage":"transcriptions","issuer","entries","accepted","single_reader","check":"pass"}`. The documents'
/// bytes are checked at run time, not here.
///
/// `registries/metrics.toml` must parse and pass its link rules (BD-060), one line:
/// `{"stage":"metrics","definitions","check":"pass"}`.
pub fn check_sources_registry(root: &Path) -> Result<Vec<String>, Vec<String>> {
    let dir = root.join("registries").join("sources");
    let entries =
        fs::read_dir(&dir).map_err(|e| vec![format!("cannot read {}: {e}", dir.display())])?;
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(vec![format!(
            "no *.toml source registries in {}",
            dir.display()
        )]);
    }
    let mut lines = Vec::new();
    let mut errors = Vec::new();
    for p in &files {
        let reg = match fmine_registry::sources::load_sources_registry(p) {
            Ok(reg) => reg,
            Err(e) => {
                errors.push(format!("registry-check {}: {e}", p.display()));
                continue;
            }
        };
        let issuer = reg.issuer.replace('\\', "\\\\").replace('"', "\\\"");
        lines.push(format!(
            "{{\"stage\":\"registry\",\"issuer\":\"{issuer}\",\"sources\":{},\"subjects\":{},\"reconstructions\":{},\
             \"label_checks\":{},\"mine_stats_labels\":{},\"documents\":{},\"check\":\"pass\"}}",
            reg.sources.len(),
            reg.subjects.len(),
            reg.reconstructions.len(),
            reg.reconstructions
                .iter()
                .map(|r| r.label_checks.len())
                .sum::<usize>(),
            reg.mine_stats_labels.len(),
            reg.documents.len()
        ));
        let tp = root
            .join("registries")
            .join("transcriptions")
            .join(format!("{}.toml", reg.issuer));
        match fmine_registry::transcriptions::load_optional_transcriptions(
            &tp,
            &reg.issuer,
            &reg.documents,
            None,
        ) {
            Err(e) => errors.push(format!("registry-check {}: {e}", tp.display())),
            Ok(None) => {}
            Ok(Some(t)) => {
                let a = fmine_registry::transcriptions::agree(&t);
                if a.is_consistent() {
                    lines.push(format!(
                        "{{\"stage\":\"transcriptions\",\"issuer\":\"{issuer}\",\"entries\":{},\"accepted\":{},\
                         \"single_reader\":{},\"check\":\"pass\"}}",
                        t.entries.len(),
                        a.accepted.len(),
                        a.single_reader.len()
                    ));
                } else {
                    let at: Vec<String> = a
                        .disagreements
                        .iter()
                        .map(|d| format!("{} ({})", d.locator, d.fields.join(", ")))
                        .chain(
                            a.quantity_clashes
                                .iter()
                                .map(|(doc, q, _)| format!("{doc} quantity {q} at two locators")),
                        )
                        .collect();
                    errors.push(format!(
                        "registry-check {}: readers disagree at {}",
                        tp.display(),
                        at.join("; ")
                    ));
                }
            }
        }
    }
    match fmine_registry::metrics::MetricRegistry::load_from_root(root) {
        Ok(reg) => lines.push(format!(
            "{{\"stage\":\"metrics\",\"definitions\":{},\"check\":\"pass\"}}",
            reg.definitions.len()
        )),
        Err(e) => errors.push(format!("registry-check metrics: {e}")),
    }
    if errors.is_empty() {
        Ok(lines)
    } else {
        Err(errors)
    }
}

/// `registries/calendars.toml` and its zone snapshot `registries/zones.toml` load and join (BD-029): every site
/// names a zone the snapshot holds, every zone is named, and each zone's transitions form a valid table.
pub fn check_calendars(root: &Path) -> Result<String, Vec<String>> {
    match fmine_registry::calendars::load_site_calendars(root) {
        Ok(c) => Ok(format!(
            "{{\"check\":\"calendars\",\"sites\":{},\"tzdata\":\"{}\"}}",
            c.calendars.len(),
            c.tzdata
        )),
        Err(e) => Err(vec![format!("check-calendars: {e}")]),
    }
}

/// `franken_accounting/registries/books.toml` loads and validates (`bd-l7mc.1`, `ADR-ERP-MIRROR-01`):
/// `schema_version = 1`, `ledger_of_record` is `fa` or `erp:[a-z0-9_-]+`, unique `book_id`, and at most
/// one book per `(site, legal_entity, mode)`.
pub fn check_books(root: &Path) -> Result<String, Vec<String>> {
    match fmine_registry::books::BooksRegistry::load_from_root(root) {
        Ok(reg) => Ok(reg.log_line()),
        Err(e) => Err(vec![format!("check-books: {e}")]),
    }
}

/// Validates `registries/disclosure_calendar.toml` (`BD-348`, `bd-rxeb`): schema
/// `fmine.disclosure_calendar/1`, valid RFC 3339 timestamps with offsets, 64-hex SHA-256 source
/// citations, and unique `(issuer, event, at)` rows.
pub fn check_disclosure_calendar(root: &Path) -> Result<String, Vec<String>> {
    match fmine_authz::wall::DisclosureCalendar::load_from_workspace(root) {
        Ok(cal) => Ok(format!(
            "{{\"check\":\"disclosure_calendar\",\"rows\":{},\"digest\":\"{}\"}}",
            cal.rows().len(),
            cal.digest_hex()
        )),
        Err(e) => Err(vec![format!("check-disclosure-calendar: {e}")]),
    }
}

/// `registries/automata/posting.toml` passes all five `§26.9 A1` checks, `PO-BED-4`/`PO-BED-5`, and
/// `ADR-ERP-MIRROR-01` ERP isolation (`BD-214`).
pub fn check_posting_automaton(root: &Path) -> Result<String, Vec<String>> {
    let automaton = fmine_fa_bridge::PostingAutomaton::load_from_root(root)
        .map_err(|e| vec![format!("check-posting-automaton: {e}")])?;
    let report = fmine_fa_bridge::check_a1(&automaton)?;
    Ok(report.log_line())
}

/// Run all `GATE-LAYERS-00` checks (`BD-015`).
pub fn check_all(root: &Path) -> Result<LocReport, Vec<String>> {
    let mut all_errors = Vec::new();
    let loc_report = match check_loc_budget(root) {
        Ok(r) => Some(r),
        Err(e) => {
            all_errors.extend(e);
            None
        }
    };
    if let Err(e) = check_layers(root) {
        all_errors.extend(e);
    }
    if let Err(e) = check_deps(root) {
        all_errors.extend(e);
    }
    if let Err(e) = oracle::check(root) {
        all_errors.extend(e);
    }
    if let Err(e) = check_caps(root) {
        all_errors.extend(e);
    }
    if let Err(e) = lifts::check_lifts(root) {
        all_errors.extend(e);
    }
    if let Err(e) = check_scope(root) {
        all_errors.extend(e);
    }
    if let Err(e) = check_claims(root) {
        all_errors.extend(e);
    }
    if let Err(e) = check_det(root) {
        all_errors.extend(e);
    }
    if let Err(e) = kernels::check_kernels(root) {
        all_errors.extend(e);
    }
    if let Err(e) = refclass::check_refclass(root) {
        all_errors.extend(e);
    }
    if let Err(e) = check_sources_registry(root) {
        all_errors.extend(e);
    }
    if let Err(e) = check_calendars(root) {
        all_errors.extend(e);
    }
    if let Err(e) = check_books(root) {
        all_errors.extend(e);
    }
    if let Err(e) = check_disclosure_calendar(root) {
        all_errors.extend(e);
    }
    if let Err(e) = check_posting_automaton(root) {
        all_errors.extend(e);
    }
    if let Err(e) = refusals::check_refusals(root) {
        all_errors.extend(e);
    }
    if let Err(e) = verbs::check_verbs(root) {
        all_errors.extend(e);
    }
    if let Err(e) = int_as::check_int_as_001a(root) {
        all_errors.extend(e);
    }
    if let Err(e) = check_stack_lock(root) {
        all_errors.extend(e);
    }
    // BD-324: check-beads runs on every real checkout, every CI run, and whenever `.beads` exists.
    // On a stripped remote RCH worker mirror (where global rch transfer excludes strip both `.git/` and
    // `.beads/` and `CI` is unset), defer to the local/CI check rather than false-failing remote `cargo test`,
    // matching `loc::check_amend`'s non-repo behavior.
    let stripped_rch_mirror = option_env!("RCH_BUILD_SOURCE").is_some()
        && std::env::var_os("CI").is_none()
        && !root.join(".git").exists()
        && !root.join(".beads").exists();
    if !stripped_rch_mirror && let Err(e) = beads::check_beads(root) {
        all_errors.extend(e);
    }
    match contracts::check_contracts(root) {
        Ok(report) => all_errors.extend(report.errors),
        Err(e) => all_errors.extend(e),
    }
    if let Err(e) = check_auxiliary_licenses(root) {
        all_errors.extend(e);
    }
    // Hard per-crate LOC amendment blocking in `check_all` is retired to non-blocking telemetry
    // per `docs/delivery/DECISION-2026-12-08-loc-budget-telemetry.md` (owner standing waiver in
    // `BUDGET-AMEND-017` + 2026-12-08 Rule 0 authorization). `xtask check-all` still prints
    // `loc::check_amend` telemetry warnings, and `xtask check-amend` remains directly callable.
    let _ = loc_report.as_ref();
    if all_errors.is_empty() {
        Ok(loc_report.unwrap_or(LocReport {
            rows: Vec::new(),
            total_planned: 0,
            total_ceiling: 0,
            total_actual: 0,
        }))
    } else {
        Err(all_errors)
    }
}

/// Required SPDX license expression across the root and standalone auxiliary Cargo workspaces (`RISK-17`, `NB-16`).
pub const EXPECTED_WORKSPACE_LICENSE: &str = "LicenseRef-MIT-OpenAI-Anthropic-Rider";

/// Standalone Cargo manifests checked for `RISK-17` license-rider alignment alongside root `Cargo.toml`.
pub const LICENSE_CHECKED_MANIFESTS: &[(&str, &str)] = &[
    ("Cargo.toml", "[workspace.package]"),
    ("fuzz/Cargo.toml", "[package]"),
    ("web/wasm/Cargo.toml", "[package]"),
    ("tools/fa-conformance/Cargo.toml", "[package]"),
];

/// Verify root `Cargo.toml` and auxiliary standalone workspaces declare [`EXPECTED_WORKSPACE_LICENSE`] (`RISK-17`).
pub fn check_auxiliary_licenses(root: &Path) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    for (rel, section) in LICENSE_CHECKED_MANIFESTS {
        let path = root.join(rel);
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                errors.push(format!("{rel}: failed to read manifest: {e}"));
                continue;
            }
        };
        let mut in_section = false;
        let mut found: Option<String> = None;
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.starts_with('[') {
                in_section = line == *section;
                continue;
            }
            if in_section && let Some(val) = strip_kv_str(line, "license") {
                found = Some(val);
                break;
            }
        }
        match found {
            Some(ref val) if val == EXPECTED_WORKSPACE_LICENSE => {}
            Some(val) => errors.push(format!(
                "{rel}: {section} license must be \"{EXPECTED_WORKSPACE_LICENSE}\" (RISK-17), found \"{val}\""
            )),
            None => errors.push(format!(
                "{rel}: missing license field under {section} (expected \"{EXPECTED_WORKSPACE_LICENSE}\", RISK-17)"
            )),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// The foundation ids `check-stack-lock` compared (`BD-326.S1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackLockReport {
    /// `id = "FD-…"` rows in `franken-stack.lock`.
    pub lock_ids: usize,
    /// `| FD-… |` rows in plan Appendix F.1.
    pub f1_ids: usize,
}

impl StackLockReport {
    /// `{"check":"stack-lock","lock_ids","f1_ids","missing":[],"extra":[],"bad_suffix":[]}`: a report exists only
    /// when the three lists are empty; a failure names each id instead.
    pub fn log_line(&self) -> String {
        format!(
            "{{\"check\":\"stack-lock\",\"lock_ids\":{},\"f1_ids\":{},\"missing\":[],\"extra\":[],\"bad_suffix\":[]}}",
            self.lock_ids, self.f1_ids
        )
    }
}

/// `franken-stack.lock`'s foundation ids equal plan Appendix F.1's (`BD-326.S1`, R7-C162): see
/// [`compare_lock_to_f1`].
pub fn check_stack_lock(root: &Path) -> Result<StackLockReport, Vec<String>> {
    let read = |name: &str| {
        fs::read_to_string(root.join(name)).map_err(|e| vec![format!("failed to read {name}: {e}")])
    };
    compare_lock_to_f1(&read("franken-stack.lock")?, &read(refusals::PLAN_PATH)?)
}

/// The lock's `id = "FD-…"` rows against the `| FD-… |` rows from plan heading `### F.1 ` to the next heading
/// (F.2's `FD-FA-01`… are upstream asks, not foundations). Fails on an id F.1 lacks or a missing F.1 id, a
/// lock id not ending `-00`, a malformed or repeated id, or an empty set, so a moved heading is never a pass.
pub fn compare_lock_to_f1(lock: &str, plan: &str) -> Result<StackLockReport, Vec<String>> {
    let mut errors = Vec::new();
    let mut lock_ids = BTreeSet::new();
    for line in lock.lines() {
        let code = line.split_once('#').map_or(line, |(code, _)| code).trim();
        let Some(id) = strip_kv_str(code, "id") else {
            continue;
        };
        match fd_id_suffix(&id) {
            None => errors.push(format!("franken-stack.lock id {id} is not FD-<NAME>-<NN>")),
            Some("00") => {}
            Some(_) => errors.push(format!(
                "franken-stack.lock id {id} must end -00: F.1 ids are -00, and -01… are F.2 upstream asks"
            )),
        }
        if !lock_ids.insert(id.clone()) {
            errors.push(format!("franken-stack.lock repeats id {id}"));
        }
    }
    let mut f1_ids = BTreeSet::new();
    let mut in_f1 = false;
    for line in plan.lines() {
        let hashes = line.bytes().take_while(|b| *b == b'#').count();
        if (1..=3).contains(&hashes) && line[hashes..].starts_with(' ') {
            in_f1 = line.starts_with("### F.1 ");
            continue;
        }
        let Some(id) = line
            .strip_prefix("| FD-")
            .and_then(|rest| rest.split('|').next())
        else {
            continue;
        };
        if !in_f1 {
            continue;
        }
        let id = format!("FD-{}", id.trim());
        if fd_id_suffix(&id) != Some("00") {
            errors.push(format!("plan Appendix F.1 row {id} is not FD-<NAME>-00"));
        }
        if !f1_ids.insert(id.clone()) {
            errors.push(format!("plan Appendix F.1 repeats {id}"));
        }
    }
    if lock_ids.is_empty() {
        errors.push("franken-stack.lock has no `id = \"FD-…\"` row".to_string());
    }
    if f1_ids.is_empty() {
        errors.push(
            "plan Appendix F.1 (from `### F.1 ` to the next heading) has no `| FD-… |` row"
                .to_string(),
        );
    }
    for id in f1_ids.difference(&lock_ids) {
        errors.push(format!(
            "plan Appendix F.1 row {id} has no franken-stack.lock row"
        ));
    }
    for id in lock_ids.difference(&f1_ids) {
        errors.push(format!(
            "franken-stack.lock row {id} is not in plan Appendix F.1"
        ));
    }
    if errors.is_empty() {
        Ok(StackLockReport {
            lock_ids: lock_ids.len(),
            f1_ids: f1_ids.len(),
        })
    } else {
        Err(errors)
    }
}

/// The two-digit suffix of a well-formed `FD-<NAME>-<NN>` id (`NAME` upper-case ASCII letters).
fn fd_id_suffix(id: &str) -> Option<&str> {
    let (name, suffix) = id.strip_prefix("FD-")?.rsplit_once('-')?;
    let name_ok = !name.is_empty() && name.bytes().all(|b| b.is_ascii_uppercase());
    let suffix_ok = suffix.len() == 2 && suffix.bytes().all(|b| b.is_ascii_digit());
    (name_ok && suffix_ok).then_some(suffix)
}

pub(crate) fn strip_kv_str(line: &str, key: &str) -> Option<String> {
    let (k, v) = line.split_once('=')?;
    if k.trim() != key {
        return None;
    }
    let val = v.trim().trim_matches('"');
    Some(val.to_string())
}

pub(crate) fn strip_kv_usize(line: &str, key: &str) -> Option<usize> {
    let (k, v) = line.split_once('=')?;
    if k.trim() != key {
        return None;
    }
    v.trim().parse::<usize>().ok()
}

/// `YYYY-MM-DD`, digits only (the shape, not the calendar).
pub(crate) fn is_iso_date(value: &str) -> bool {
    let d = value.as_bytes();
    d.len() == 10
        && d.iter().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                *b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

pub(crate) fn count_rust_loc(dir: &Path) -> usize {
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
                    stack.push(p);
                } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                    out.push(p);
                }
            }
        }
    }
    out
}

fn workspace_member_manifests(root: &Path) -> Result<Vec<PathBuf>, Vec<String>> {
    let root_toml = root.join("Cargo.toml");
    let content = fs::read_to_string(&root_toml)
        .map_err(|e| vec![format!("failed to read {}: {e}", root_toml.display())])?;
    let mut members = Vec::new();
    let mut in_members = false;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.starts_with("members = [") {
            in_members = true;
            if line.ends_with(']') {
                for item in line
                    .trim_start_matches("members = [")
                    .trim_end_matches(']')
                    .split(',')
                {
                    let m = item.trim().trim_matches('"');
                    if !m.is_empty() {
                        members.push(root.join(m).join("Cargo.toml"));
                    }
                }
                in_members = false;
            }
        } else if in_members {
            if line.starts_with(']') {
                in_members = false;
            } else {
                let m = line.trim_end_matches(',').trim().trim_matches('"');
                if !m.is_empty() && !m.starts_with('#') {
                    members.push(root.join(m).join("Cargo.toml"));
                }
            }
        }
    }
    Ok(members.into_iter().filter(|p| p.exists()).collect())
}

fn parse_cargo_manifest(
    manifest_path: &Path,
) -> Result<(String, Vec<String>, Vec<String>), Vec<String>> {
    let text = fs::read_to_string(manifest_path)
        .map_err(|e| vec![format!("failed to read {}: {e}", manifest_path.display())])?;
    let mut name = String::new();
    let mut deps = Vec::new();
    let mut dev_deps = Vec::new();
    let mut section = "";
    // Inside a dependency table: whether it is dev-only and, for the dotted form `[dependencies.<key>]`, where
    // its one entry sits, so a later `package = "..."` line can name the real package.
    let mut table: Option<(bool, Option<usize>)> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim();
            table = dependency_table(section).map(|(dev, key)| {
                let list = if dev { &mut dev_deps } else { &mut deps };
                let at = key.map(|k| {
                    list.push(k);
                    list.len() - 1
                });
                (dev, at)
            });
            continue;
        }
        if section == "package" {
            if let Some(n) = strip_kv_str(line, "name") {
                name = n;
            }
            continue;
        }
        let Some((dev, at)) = table else {
            continue;
        };
        let list = if dev { &mut dev_deps } else { &mut deps };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match at {
            Some(i) => {
                if unquote(key) == "package"
                    && let Some(slot) = list.get_mut(i)
                {
                    *slot = unquote(value);
                }
            }
            None => list.push(renamed_package(value).unwrap_or_else(|| unquote(key))),
        }
    }
    Ok((name, deps, dev_deps))
}

/// The crate names of `deny.toml`'s `[bans] deny` rows, one `{ name = "...", ... }` row per line, so a row with
/// `wrappers` still bans its crate as a direct dependency. `name` rows elsewhere (`skip`, `[[licenses.exceptions]]`)
/// ban nothing, and a deny row this reader cannot read is an error, never a crate that passes (`BD-005`).
fn banned_crates(deny_text: &str) -> Result<BTreeSet<String>, String> {
    let mut banned = BTreeSet::new();
    let mut section = "";
    let mut in_deny = false;
    for (index, raw_line) in deny_text.lines().enumerate() {
        let line = raw_line
            .split_once('#')
            .map_or(raw_line, |(code, _)| code)
            .trim();
        if line.is_empty() {
            continue;
        }
        if in_deny {
            if line.starts_with(']') {
                in_deny = false;
                continue;
            }
            let name = line
                .strip_prefix('{')
                .and_then(|row| row.trim_start().strip_prefix("name"))
                .and_then(|row| row.trim_start().strip_prefix('='))
                .and_then(quoted_prefix)
                .ok_or_else(|| {
                    format!("line {}: unreadable `[bans] deny` row `{line}`", index + 1)
                })?;
            banned.insert(name);
        } else if line.starts_with('[') {
            section = line;
        } else if section == "[bans]"
            && line
                .strip_prefix("deny")
                .and_then(|rest| rest.trim_start().strip_prefix('='))
                .is_some_and(|value| value.trim() == "[")
        {
            in_deny = true;
        }
    }
    if in_deny {
        return Err("`[bans] deny` is never closed".to_string());
    }
    Ok(banned)
}

/// The non-empty TOML string, of either quote style, that opens `text`.
fn quoted_prefix(text: &str) -> Option<String> {
    let text = text.trim_start();
    let quote = text.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let body = &text[1..];
    let name = &body[..body.find(quote)?];
    (!name.is_empty()).then(|| name.to_string())
}

/// A TOML key or simple string value without its quotes, of either style.
fn unquote(text: &str) -> String {
    text.trim().trim_matches(['"', '\'']).to_string()
}

/// Whether a manifest section is a dependency table, as `(dev-only, dotted key)`. Covers `dependencies`,
/// `build-dependencies` (counted as normal) and `dev-dependencies`, each also under `target.<spec>.`, and each in
/// the dotted form `<table>.<key>` (`BD-005`: a banned crate must not pass by its declaration form).
fn dependency_table(section: &str) -> Option<(bool, Option<String>)> {
    const KINDS: [(&str, bool); 3] = [
        ("dependencies", false),
        ("build-dependencies", false),
        ("dev-dependencies", true),
    ];
    let names_kind = |rest: &str| {
        KINDS.iter().any(|(kind, _)| {
            rest.strip_prefix(kind)
                .is_some_and(|after| after.is_empty() || after.starts_with('.'))
        })
    };
    let rest = match section.strip_prefix("target.") {
        // The spec may be quoted and hold dots (`target.'cfg(unix)'.dependencies`), so the table is the first
        // `.<kind>` that ends the header or is followed by a dotted key.
        Some(spec) => spec
            .match_indices('.')
            .map(|(i, _)| &spec[i + 1..])
            .find(|rest| names_kind(rest))?,
        None => section,
    };
    KINDS.iter().find_map(|&(kind, dev)| {
        let after = rest.strip_prefix(kind)?;
        if after.is_empty() {
            return Some((dev, None));
        }
        let key = after.strip_prefix('.')?;
        Some((dev, Some(unquote(key))))
    })
}

/// The real package of an inline-table entry renamed with `package = "..."`, as in `rt = { package = "tokio" }`.
fn renamed_package(value: &str) -> Option<String> {
    let inner = value.trim().strip_prefix('{')?.trim_end_matches('}');
    inner.split(',').find_map(|kv| {
        let (key, value) = kv.split_once('=')?;
        (unquote(key) == "package").then(|| unquote(value))
    })
}

fn parse_allowed_modules(contract: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in contract.lines() {
        if line.contains("Allowed Module Families:")
            && let Some((_, rhs)) = line.split_once(':')
        {
            let cleaned = rhs.replace(['*', '`', '[', ']'], "");
            for token in cleaned.split(',') {
                let m = token.trim().trim_matches('"');
                if !m.is_empty() {
                    out.insert(m.to_string());
                }
            }
        }
    }
    out
}

fn strip_cfg_test(source: &str) -> String {
    if let Some(idx) = source.find("#[cfg(test)]") {
        source[..idx].to_string()
    } else {
        source.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_seeded_upward_layer_edge_fails() {
        let allowed = BTreeSet::new();
        let res = validate_layer_edge("fmine-core", "S0", 0, "fmine-cli", "U", 9, &allowed);
        assert!(res.is_err());
    }

    #[test]
    fn test_seeded_open_child_region_fails() {
        let res = check_caps_in_source(
            "fmine-plan",
            "K3",
            Path::new("crates/fmine-plan/src/lib.rs"),
            "pub fn bad() { cx.open_child_region(); }",
        );
        assert!(res.is_err());
    }

    /// BD-077: only the runtime may make the all-capability root context; every other layer is refused, and the
    /// runtime itself is not.
    #[test]
    fn test_seeded_ambient_root_fails_outside_the_runtime() {
        let code = "pub fn bad() { let cx = fmine_runtime::region::Cx::ambient_root(); }";
        for (pkg, layer) in [("fmine-cli", "U"), ("fmine-plan", "K3"), ("fmine-io", "V")] {
            let at = PathBuf::from(format!("crates/{pkg}/src/lib.rs"));
            let res = check_caps_in_source(pkg, layer, &at, code);
            assert!(res.is_err_and(|e| e.contains("ambient_root")), "{pkg}");
        }
        let at = Path::new("crates/fmine-runtime/src/region.rs");
        assert!(check_caps_in_source("fmine-runtime", "S1", at, code).is_ok());
    }

    /// BD-325, B(ii): every layer, not only the pure ones `L-3` already covers.
    #[test]
    fn test_seeded_detached_worker_or_timer_fails_outside_the_runtime() {
        let at = Path::new("crates/fmine-cli/src/lib.rs");
        for code in [
            "std::thread::spawn(f)",
            "thread::spawn(f)",
            "std::thread::Builder::new()",
            "std::thread::sleep(d)",
            "std::time::Instant::now()",
            "std::time::SystemTime::now()",
        ] {
            let err = check_caps_in_source("fmine-cli", "U", at, code).expect_err(code);
            assert!(err.contains("criterion 9"), "{err}");
        }
        for owner in ["fmine-runtime", "fmine-lab"] {
            assert_eq!(
                check_caps_in_source(owner, "U", at, "std::thread::spawn(f)"),
                Ok(())
            );
        }
        assert_eq!(
            check_caps_in_source("fmine-cli", "U", at, "let t = now;"),
            Ok(())
        );
    }

    /// BD-073 (THREAT-MODEL-M0 T4): an IP socket or an environment read is refused in every crate, a Unix-domain
    /// socket outside fmine-service, a subprocess outside fmine-runtime and the `openssl` timestamp check, and a
    /// `TMPDIR` read outside that check. A longer identifier, a compile-time `env!` and the process's arguments are
    /// not uses.
    #[test]
    fn test_seeded_host_capability_fails_outside_its_owner() {
        let cli = Path::new("crates/fmine-cli/src/lib.rs");
        for code in [
            "let s = std::net::TcpStream::connect(a);",
            "use std::net::{TcpStream, UdpSocket};",
            "let l = TcpListener::bind(a);",
            "use std::os::unix::net::UnixStream;",
            "let c = std::process::Command::new(\"sh\");",
            "use std::process::{Child, Stdio};",
            "let c = Command::new(\"openssl\");",
            "let v = std::env::var(\"HOME\");",
            "use std::env::{self, var_os as get};",
            "let all: Vec<_> = env::vars().collect();",
            "let dir = std::env::temp_dir();",
        ] {
            let err = check_caps_in_source("fmine-cli", "U", cli, code).expect_err(code);
            assert!(err.contains("BD-073"), "{err}");
        }
        for code in [
            "let c = CliCommand::new(args);",
            "let v = env!(\"CARGO_PKG_VERSION\");",
            "let a: Vec<String> = std::env::args().collect();",
            "use std::process::ExitCode;",
            "struct MyTcpStreamish;",
            "use std::env::{args, current_dir};",
        ] {
            assert_eq!(
                check_caps_in_source("fmine-cli", "U", cli, code),
                Ok(()),
                "{code}"
            );
        }
        let socket = Path::new("crates/fmine-service/src/socket.rs");
        let unix = "use std::os::unix::net::{UnixListener, UnixStream};";
        assert_eq!(
            check_caps_in_source("fmine-service", "V", socket, unix),
            Ok(())
        );
        let tcp = "use std::net::TcpListener;";
        assert!(check_caps_in_source("fmine-service", "V", socket, tcp).is_err());
        let runner = Path::new("crates/fmine-runtime/src/process.rs");
        let spawn = "let mut command = Command::new(\"sh\");";
        assert_eq!(
            check_caps_in_source("fmine-runtime", "S1", runner, spawn),
            Ok(())
        );
        let stamp = Path::new("crates/fmine-io/src/forecast/timestamp.rs");
        assert_eq!(check_caps_in_source("fmine-io", "V", stamp, spawn), Ok(()));
        let other = Path::new("crates/fmine-io/src/acquire.rs");
        assert!(check_caps_in_source("fmine-io", "V", other, spawn).is_err());
        let tmp = "let dir = std::env::temp_dir();";
        assert_eq!(check_caps_in_source("fmine-io", "V", stamp, tmp), Ok(()));
        assert!(check_caps_in_source("fmine-io", "V", other, tmp).is_err());
        let var = "let v = std::env::var(\"HOME\");";
        assert!(check_caps_in_source("fmine-io", "V", stamp, var).is_err());
    }

    /// A file that a top-level `#[cfg(test)] mod name;` brings in is test code, with everything under `name/`; an
    /// ordinary module, an inline test module, a declaration nested in an inline module, a name also declared for
    /// production and a `#[path]` declaration are not followed.
    #[test]
    fn test_test_module_paths_follow_cfg_test_declarations() {
        let src = Path::new("crates/c/src");
        let sources = vec![
            (
                src.join("lib.rs"),
                "pub mod drill;\n#[cfg(test)]\nmod tests;\n".to_string(),
            ),
            (
                src.join("drill.rs"),
                "pub fn f() {}\n#[cfg(test)]\n#[allow(dead_code)]\nmod tests;\nmod inner;\n"
                    .to_string(),
            ),
            (
                src.join("ok.rs"),
                "#[cfg(test)]\nmod tests {}\nmod outer {\n    #[cfg(test)]\n    mod nested;\n}\n"
                    .to_string(),
            ),
            (
                src.join("gated.rs"),
                "#[cfg(test)]\nmod imp;\n#[cfg(not(test))]\nmod imp;\n\
                 #[cfg(test)]\n#[path = \"elsewhere.rs\"]\nmod moved;\n"
                    .to_string(),
            ),
        ];
        let paths = test_module_paths(&sources);
        let test_only = |p: &str| paths.iter().any(|t| src.join(p).starts_with(t));
        for p in [
            "tests.rs",
            "tests/mod.rs",
            "tests/helpers.rs",
            "drill/tests.rs",
        ] {
            assert!(test_only(p), "{p}");
        }
        for p in [
            "lib.rs",
            "drill.rs",
            "drill/inner.rs",
            "ok/tests.rs",
            "ok/nested.rs",
            "ok/outer/nested.rs",
            "tests_extra.rs",
            "gated/imp.rs",
            "gated/moved.rs",
        ] {
            assert!(!test_only(p), "{p}");
        }
    }

    #[test]
    fn test_seeded_bare_f64_quantity_fails() {
        let res = check_bare_quantity_signature(
            Path::new("crates/fmine-plan/src/lib.rs"),
            "pub fn compute_cutoff(wet_tonnes: f64, grade_gpt: f64) -> f64 { wet_tonnes * grade_gpt }",
        );
        assert!(res.is_err());
    }

    #[test]
    fn test_seeded_std_transcendental_in_bitwise_portable_fails() {
        let res = check_det_in_source(
            Path::new("crates/fmine-calib/src/lib.rs"),
            "K0",
            "//! Determinism: BitwisePortable\npub fn f(x: f64) -> f64 { f64::exp(x) }",
        );
        assert!(res.is_err());
    }

    const CALIB: &str = "crates/fmine-calib/src/lib.rs";
    const BITWISE: &str = "//! Determinism: BitwisePortable\n";

    fn det_check(path: &str, layer: &str, body: &str) -> Result<Option<String>, String> {
        let code = format!("{BITWISE}{body}");
        check_det_in_source(Path::new(path), layer, &code).map(|c| c.map(str::to_string))
    }

    // bd-hp2j.1: the old scan matched only `f64::{sin,cos,exp,ln,atan2}(`, so `x.ln()` passed.
    #[test]
    fn test_seeded_method_call_ln_in_bitwise_portable_fails() {
        let err = det_check(CALIB, "K0", "pub fn f(x: f64) -> f64 { x.ln() }").expect_err("x.ln()");
        assert!(err.contains("ln at line 2"), "{err}");
    }

    #[test]
    fn test_seeded_ufcs_f64_exp_in_bitwise_portable_fails() {
        let err = det_check(CALIB, "K0", "pub fn f(x: f64) -> f64 { f64::exp(x) }")
            .expect_err("f64::exp");
        assert!(err.contains("exp at line 2"), "{err}");
    }

    #[test]
    fn test_powi_banned_but_sqrt_and_mul_add_allowed() {
        assert!(det_check(CALIB, "K0", "pub fn f(x: f64) -> f64 { x.powi(4) }").is_err());
        let ok = "pub fn f(x: f64) -> f64 { x.sqrt().mul_add(x.abs(), x.floor().max(x.ceil().min(x.round()))) }";
        assert_eq!(
            det_check(CALIB, "K0", ok),
            Ok(Some("BitwisePortable".to_string()))
        );
    }

    #[test]
    fn test_exp2_not_matched_as_exp_but_banned_itself() {
        let calls = banned_transcendental_calls("let y = x.exp2(); let z = x.exp_m1();");
        assert_eq!(calls, vec![(1, "exp2"), (1, "exp_m1")]);
        assert!(det_check(CALIB, "K0", "pub fn f(x: f64) -> f64 { x.exp2() }").is_err());
    }

    #[test]
    fn test_comment_mentioning_ln_is_ignored() {
        let body = "/// Uses `x.ln()` in prose only.\npub fn f(x: f64) -> f64 { x * 2.0 } // not x.exp()\n";
        assert_eq!(
            det_check(CALIB, "K0", body),
            Ok(Some("BitwisePortable".to_string()))
        );
        // Two calls on one line are two matches.
        assert_eq!(banned_transcendental_calls("a.ln() - b.ln()").len(), 2);
    }

    #[test]
    fn test_missing_header_in_k_layer_fails() {
        let code = "pub fn f(x: f64) -> f64 { x }";
        for layer in ["K0", "K3", "E"] {
            let err = check_det_in_source(Path::new(CALIB), layer, code).expect_err(layer);
            assert!(
                err.contains("no `//! Determinism: <class>` header"),
                "{err}"
            );
        }
        // Outside K and E a header is optional.
        assert_eq!(
            check_det_in_source(Path::new("crates/fmine-cli/src/lib.rs"), "U", code),
            Ok(None)
        );
    }

    #[test]
    fn test_unknown_class_fails() {
        let code = "//! Determinism: Bitwise\npub fn f() {}";
        let err = check_det_in_source(Path::new(CALIB), "K0", code).expect_err("unknown class");
        assert!(err.contains("unknown determinism class `Bitwise`"), "{err}");
    }

    /// Only fmine-core's det.rs implements transcendentals; the old rule exempted any file named det.rs.
    #[test]
    fn test_only_core_det_rs_is_exempt() {
        let body = "pub fn ln(x: f64) -> f64 { x.ln() }";
        assert!(det_check(DET_EXEMPT, "S0", body).is_ok());
        assert!(det_check("crates/fmine-calib/src/det.rs", "K0", body).is_err());
    }

    /// The old rule read an unreadable file as empty, and so passed it.
    #[test]
    fn test_unreadable_file_is_error() {
        let dir = std::env::temp_dir().join(format!("xtask_det_unreadable_{}", std::process::id()));
        let src = dir.join("crates/fmine-calib/src");
        fs::create_dir_all(&src).expect("mkdir");
        fs::write(src.join("lib.rs"), "//! Determinism: DeterministicPerIsa\n")
            .expect("write lib.rs");
        // Not UTF-8, so it cannot be read as source.
        fs::write(src.join("broken.rs"), [0xff, 0xfe, 0x00]).expect("write broken.rs");
        let mut report = DetReport {
            files: 0,
            bitwise_files: 0,
        };
        let mut errors = Vec::new();
        check_det_dir(&dir, "K0", &src, &mut report, &mut errors);
        fs::remove_dir_all(&dir).expect("cleanup");
        assert_eq!(report.files, 1);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].starts_with("crates/fmine-calib/src/broken.rs: unreadable"),
            "{errors:?}"
        );
    }

    /// The workspace passes, with every K and E file classified, and prints the bd-hp2j.1 log line.
    #[test]
    fn test_workspace_check_det_passes_and_logs() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf();
        let report = check_det(&root).expect("check-det passes on the workspace");
        println!("{}", report.log_line());
        // Every crates/<name>/src/**/*.rs except xtask's, counted by walking the directories.
        fn walk(dir: &Path) -> usize {
            fs::read_dir(dir).map_or(0, |entries| {
                entries
                    .flatten()
                    .map(|e| e.path())
                    .map(|p| {
                        if p.is_dir() {
                            walk(&p)
                        } else {
                            usize::from(p.extension().is_some_and(|x| x == "rs"))
                        }
                    })
                    .sum()
            })
        }
        let expected: usize = fs::read_dir(root.join("crates"))
            .expect("crates/")
            .flatten()
            .filter(|e| e.file_name() != "xtask")
            .map(|e| walk(&e.path().join("src")))
            .sum();
        assert_eq!(report.files, expected, "{report:?}");
        // fmine-core's eight (including cert.rs, BD-096), fmine-claim's representation.rs (BD-041), plus lmdi.rs, fmine-calib's and fmine-numerics' lib.rs (bd-hp2j.3), fmine-geom's eight
        // (bd-193, bd-191, bd-192, bd-wq34), fmine-materials' three (lib, corpus, cards; BD-241), fmine-flow's seven (lib, graph, balance, ffactors, r0_parity, verbatim_table, compensation; BD-146/148/160/278/279/280), fmine-econ's five (lib, price_deck, fiscal, regime, npv; BD-228/296/350.S4), fmine-explore's four (lib, model, absence, three_part; BD-231/235), fmine-optimize's fifteen (bd-250, bd-nzwd, bd-t75z, bd-ip99, bd-nq06, bd-kcpj,
        // bd-5lxu, bd-2rne, bd-rbxh, bd-ubzs, pcpsp/price.rs), fmine-calib's ledger/binding.rs (BD-047), fmine-io's forecast/prefix.rs
        // (BD-047), fmine-lp's pdlp/bound.rs (BD-251) and mps.rs (bd-j2ay), fmine-ledger's mmr.rs, batch.rs, cell.rs, l0.rs, as_of_replay.rs (BD-053/080/081/083/084),
        // and fmine-object's merkle.rs, cas.rs (BD-090), fmine-authz's five modules (BD-092..095),
        // fmine-io's dialects.rs, redact.rs, dxf.rs, and las.rs (BD-186, BD-195, BD-196, BD-292), fmine-sync's seven portable modules
        // (lib, manifest, transport, version_vector, sync_cert, residency_plan, gluing; BD-102..108),
        // fmine-telemetry's five portable modules (lib, segment, backpressure, rollup, endurance; BD-242/243),
        // fmine-runtime's obligations.rs (BD-089),
        // fmine-lab's six portable modules (lib, runtime, chaos, cap_audit, invariance, oracles; BD-099/100/097/101/337),
        // fmine-plant's three BitwisePortable custody/card modules (custody, cards/cu_speciation, cards/preg_rob; BD-179/180/182/288),
        // fmine-view's four BitwisePortable modules (lib, voxel_mesh, gltf, viewer; BD-256),
        // and fmine-gen's sixteen BitwisePortable modules (lib, seal, worlds, harness, geology, cu_au_world, biases, drillholes, dispatch, mill_balance, fa_book, metamorphic, plant_twin, pilot_power, review, det_families; BD-127..134, 141, 143, BD-356.S1/S2, BD-357.S1).
        // BD-162 adds the CLI's exact matched-cohort screen to the portable modules above.
        // Joint fractional scheduling and its independent controls are BitwisePortable.
        // BD-144 adds fmine-gen's portable simulation-based calibration module (sbc.rs).
        // BD-253 adds the core PlanCertificate codec and optimizer certificate builders.
        // BD-050 adds fmine-claim's portable reference-class ε-contamination module (refclass.rs).
        // BD-123/BD-124 adds fmine-report's portable plain-Markdown report renderer (lib.rs).
        // BD-356.S3 adds fmine-gen's portable PilotProtocolCard & AnalysisPlan ledger (pilot_card.rs).
        // BD-352 adds fmine-claim::origin and fmine-gen::origin_coverage (2 portable modules).
        // BD-314 adds fmine-econ::entity_graph (CapitalEntityGraph & Barrick portfolio waterfalls).
        // BD-289 adds fmine-plant::cards::calibration (Turquoise Ridge 71-pair recovery calibration card).
        // BD-346.S2 adds fmine-public::mirror (JV mirror pair registry with exact shares & dated perimeters).
        // BD-230 adds fmine-capital::hindcast (bitemporal H7a vs H7d capital-approval hindcast engine).
        // BD-350.S2 adds the fmine-explore remainder-grade kernel.
        // BD-350.S5 adds fmine-gen's portable junior drill-release campaign.
        // BD-051 adds the portable investigation ledger and its replay controls.
        // BD-139 adds fmine-derive's portable symbolic golden formula catalog and evaluators.
        // BD-252 adds the exact Lane grades and feed screen in fmine-optimize::cutoff.
        // BD-232 adds fmine-infer's 5 portable modules (lib, ad, bijector, diagnostics, nuts).
        // BD-163 adds four portable drill modules (lib, records, records/tests, store).
        // bd-uoze adds the exact two-parcel blend solver (fmine-optimize::cutoff::blend).
        // BD-164 adds the minimum-curvature desurvey (fmine-drill::desurvey).
        // BD-166 adds length- and mass-weighted compositing (fmine-drill::composite).
        // BD-172 adds the OB-LAB fold (fmine-drill::lab).
        // BD-285 adds twin pairs, G-TWIN and the RC smearing monitor (fmine-drill::twin).
        // BD-286 adds the campaign data checks and their statistics (fmine-drill::checks, fmine-drill::stats).
        // bd-zx57 adds survey-error propagation (fmine-drill::survey_error).
        // BD-119 adds three service modules: lib, config and node.
        // BD-188 adds the portable acQuire compositing adapter.
        // Corebox QA/QC adds eight modules: lib, censored, crm, duplicates, error, insertion, monitors and stats.
        // The operator CRM workflow adds fmine-drill::qaqc and the fmine-cli drill_qaqc adapter.
        // bd-149 adds fmine-recon's error and stats modules.
        // BD-121 adds the interval box bound (fmine-projection::drill::boxes).
        // BD-237 adds fmine-geostat's six modules: lib, error, samples, experimental, model and fit.
        // FACT (53c7c86e, d0ca6345): fmine-cli adds drill_quality, its blanks and duplicates
        // modules, and drill_censored. The count covers src/ and excludes integration tests.
        // FACT (4f0096d9, 43da82b9, 334277a6, 1eec7230): fmine-cli::drill_verify_index and
        // fmine-qaqc::verification_index, fmine-drill::embargo and fmine-public::lane,
        // fmine-gen::company_walls, and fmine-geostat::krige.
        // FACT (0c093450, 4b298ab8, efa90fba): fmine-reserves adds seven modules: lib, ledger,
        // register, rollforward, ownership, render and support_pack.
        // FACT (2c8bcca4, be27edee): BD-224 adds fmine-reserves::replay, and BD-315 adds
        // fmine-prospect's lib, fourmile and portfolio modules.
        // FACT (63d70cf1, abcc436f): BD-244 adds six fmine-mcp modules and BD-245 adds seven
        // fmine-tui modules, including each binary entry point.
        // FACT (a02db98a, 4c94fe7e): subsequent BitwisePortable modules brought the workspace floor
        // to 269. Verify both the monotonic floor and exact agreement with an independent walk of
        // `//! Determinism: BitwisePortable` headers so check_det cannot silently drop or double-count
        // modules while parallel additions never falsely fail the test.
        fn walk_bitwise(dir: &Path) -> usize {
            fs::read_dir(dir).map_or(0, |entries| {
                entries
                    .flatten()
                    .map(|e| e.path())
                    .map(|p| {
                        if p.is_dir() {
                            walk_bitwise(&p)
                        } else if p.extension().is_some_and(|x| x == "rs") {
                            let content = fs::read_to_string(&p).expect("read rs source");
                            let is_bitwise = content.lines().find_map(|l| {
                                l.trim_start()
                                    .strip_prefix("//! Determinism:")
                                    .and_then(|rest| rest.split_whitespace().next())
                            }) == Some("BitwisePortable");
                            usize::from(is_bitwise)
                        } else {
                            0
                        }
                    })
                    .sum()
            })
        }
        let expected_bitwise: usize = fs::read_dir(root.join("crates"))
            .expect("crates/")
            .flatten()
            .filter(|e| e.file_name() != "xtask")
            .map(|e| walk_bitwise(&e.path().join("src")))
            .sum();
        assert!(
            report.bitwise_files >= 269,
            "BitwisePortable floor regressed below 269: {report:?}"
        );
        assert_eq!(report.bitwise_files, expected_bitwise, "{report:?}");
    }

    /// A broken registry fails `check-all`, naming the file and line; the workspace's own registry passes.
    #[test]
    fn test_registry_check_on_workspace_and_on_a_broken_copy() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf();
        let lines =
            check_sources_registry(&root).expect("workspace registries pass registry-check");
        let text = fs::read_to_string(root.join("registries/sources/barrick.toml")).expect("read");
        // The bd-s9j3.1 log line, its counts taken from the TOML text rather than from the parser. A label-check
        // set counts once per reconstruction that names it.
        let count = |table: &str| text.lines().filter(|l| l.trim() == table).count();
        let applied: usize = text
            .lines()
            .filter_map(|l| l.strip_prefix("label_checks = "))
            .map(|set| {
                let row = format!("set = {set}");
                text.lines().filter(|l| l.trim() == row).count()
            })
            .sum();
        assert_eq!(
            lines[0],
            format!(
                "{{\"stage\":\"registry\",\"issuer\":\"barrick\",\"sources\":{},\"subjects\":{},\
                 \"reconstructions\":{},\"label_checks\":{},\"mine_stats_labels\":{},\"documents\":{},\
                 \"check\":\"pass\"}}",
                count("[[source]]"),
                count("[[subject]]"),
                count("[[reconstruction]]"),
                applied,
                count("[[mine_stats_label]]"),
                count("[[document]]")
            )
        );
        // A local (git-ignored) transcription registry adds its own line; CI and a fresh clone have none.
        let local = root
            .join("registries/transcriptions/barrick.toml")
            .is_file();
        let metrics = fs::read_to_string(root.join("registries/metrics.toml")).expect("metrics");
        let definitions = metrics
            .lines()
            .filter(|l| l.trim() == "[[definition]]")
            .count();
        assert_eq!(
            lines.last().expect("metrics registry log"),
            &format!("{{\"stage\":\"metrics\",\"definitions\":{definitions},\"check\":\"pass\"}}")
        );
        assert_eq!(lines.len(), 2 + usize::from(local), "{lines:?}");
        let scratch = std::env::temp_dir().join(format!("xtask-registry-{}", std::process::id()));
        let dir = scratch.join("registries").join("sources");
        fs::create_dir_all(&dir).expect("scratch dir");
        fs::write(scratch.join("registries/metrics.toml"), &metrics).expect("metrics fixture");
        let dup = text.replacen(
            "sha256 = \"1a73d6d7d4658f923757e873eec147ccc74aa8aada6a439f3c98da8540ff68d5\"",
            "sha256 = \"e2e1243ec0549f4c487c773869876e2acade401a0b6cd1141adf4b9296aec840\"",
            1,
        );
        assert_ne!(dup, text, "the edit must apply");
        fs::write(dir.join("barrick.toml"), dup).expect("write");
        let errs = check_sources_registry(&scratch).expect_err("duplicate digest");
        assert!(
            errs[0].contains("barrick.toml: line ") && errs[0].contains("duplicate sha256"),
            "{errs:?}"
        );
        fs::write(dir.join("other.toml"), &text).expect("write");
        let errs = check_sources_registry(&scratch).expect_err("issuer/file-name mismatch");
        assert!(
            errs.iter()
                .any(|e| e.contains("does not match the file name")),
            "{errs:?}"
        );
        let _ = fs::remove_dir_all(&scratch);

        // bd-plx1: a transcription registry beside the sources registry is checked against its documents and
        // the two-reader rule. Synthetic rows (labels and tokens are invented) on a registered document.
        let scratch = std::env::temp_dir().join(format!("xtask-transcribe-{}", std::process::id()));
        fs::create_dir_all(scratch.join("registries/sources")).expect("scratch dir");
        fs::create_dir_all(scratch.join("registries/transcriptions")).expect("scratch dir");
        fs::write(scratch.join("registries/sources/barrick.toml"), &text).expect("write");
        fs::write(scratch.join("registries/metrics.toml"), &metrics).expect("metrics fixture");
        let sha = "63b3af0b98436900159f6ddac7f2920a0178f0e8651f1ee262d07bbaa690d281";
        let entry = |reader: &str, token: &str| {
            format!(
                "\n[[entry]]\ndoc = \"Barrick_Q4_2025_MD-A.pdf\"\ndoc_sha256 = \"{sha}\"\npage = 1\n\
                 table = \"Synthetic table\"\nrow = \"Synthetic row\"\ncol = \"Synthetic column\"\n\
                 token = \"{token}\"\nquantity = \"synthetic\"\nunit = \"none\"\nbasis = \"none\"\n\
                 period = \"none\"\nreader = \"{reader}\"\n"
            )
        };
        let write = |rows: &[String]| {
            fs::write(
                scratch.join("registries/transcriptions/barrick.toml"),
                format!(
                    "schema = \"fmine.transcriptions.v1\"\nissuer = \"barrick\"\n{}",
                    rows.concat()
                ),
            )
            .expect("write");
        };
        write(&[entry("reader_a", "1"), entry("reader_b", "1")]);
        let lines = check_sources_registry(&scratch).expect("agreeing rows pass");
        assert_eq!(
            lines[1],
            "{\"stage\":\"transcriptions\",\"issuer\":\"barrick\",\"entries\":2,\"accepted\":1,\
             \"single_reader\":0,\"check\":\"pass\"}"
        );
        write(&[entry("reader_a", "1"), entry("reader_b", "2")]);
        let errs = check_sources_registry(&scratch).expect_err("disagreeing rows fail");
        assert!(
            errs[0].contains("readers disagree at Barrick_Q4_2025_MD-A.pdf:p1:")
                && errs[0].ends_with("(token)"),
            "{errs:?}"
        );
        write(&[entry("reader_a", "1").replace(sha, &"0".repeat(64))]);
        let errs = check_sources_registry(&scratch).expect_err("other bytes fail");
        assert!(errs[0].contains("read from other bytes"), "{errs:?}");
        let _ = fs::remove_dir_all(&scratch);
    }

    /// bd-s9j3.2: the candidate row `scripts/register_vintage.py` prints for a new vintage parses in the TOML
    /// subset and passes registry-check when appended to a copy of the workspace registry, with no other edit.
    #[test]
    fn test_candidate_row_parses_under_toml_subset() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf();
        let prefix = "https://s25.q4cdn.com/322814910/files/doc_financial/quarterly_results/";
        // Synthetic future vintage: the real Q3 2026 workbook is already registered.
        let sha = "ab".repeat(32);
        let out = std::process::Command::new("python3")
            .arg("-I")
            .arg(root.join("scripts/register_vintage.py"))
            .args(["row", "barrick", prefix])
            .arg(format!("{prefix}2099/q3/AISC_Q3_2099.xlsx"))
            .args([
                "51234",
                &sha,
                "2099-11-10T11:05:00Z",
                "https://issuer.example/2099/q3/report.pdf",
                &"cd".repeat(32),
                "27",
                "0000000000-99-123456",
            ])
            .output()
            .expect("python3 runs");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let row = String::from_utf8(out.stdout).expect("utf-8");
        for want in [
            "[[source]]\n",
            "file = \"Barrick_Q3_2099_AISC.xlsx\"\n",
            "kind = \"aisc_reconciliation\"\n",
            "quarter = \"2099Q3\"\n",
            "path = \"2099/q3/AISC_Q3_2099.xlsx\"\n",
            "url_basis = \"fetched and verified 2099-11-10\"\n",
            "bytes = 51_234\n",
            "filing_page = 27\n",
            "filing_accession = \"0000000000-99-123456\"\n",
        ] {
            assert!(row.contains(want), "{want:?} not in {row}");
        }
        fmine_registry::toml_subset::parse_subset(&row).expect("the row is in the TOML subset");

        let text = fs::read_to_string(root.join("registries/sources/barrick.toml")).expect("read");
        let scratch =
            std::env::temp_dir().join(format!("xtask-vintage-row-{}", std::process::id()));
        let dir = scratch.join("registries").join("sources");
        fs::create_dir_all(&dir).expect("scratch dir");
        fs::write(dir.join("barrick.toml"), format!("{text}\n{row}")).expect("write");
        fs::copy(
            root.join("registries/metrics.toml"),
            scratch.join("registries/metrics.toml"),
        )
        .expect("metrics fixture");
        let lines =
            check_sources_registry(&scratch).expect("registry-check passes with the row appended");
        let sources = text.lines().filter(|l| l.trim() == "[[source]]").count();
        assert!(
            lines[0].contains(&format!("\"sources\":{},", sources + 1)),
            "{lines:?}"
        );
        let _ = fs::remove_dir_all(&scratch);
    }

    /// BD-008 done-when "smuggled module fails CI": a module missing from the charter's Allowed Module Families
    /// fails `check_scope` whatever its visibility; the `#[cfg(test)]` module and a module nested in it pass.
    #[test]
    fn test_seeded_smuggled_module_fails_check_scope() {
        let scratch = std::env::temp_dir().join(format!("xtask-scope-{}", std::process::id()));
        let krate = scratch.join("crates").join("x");
        fs::create_dir_all(krate.join("src")).expect("scratch crate");
        fs::write(
            scratch.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/x\"]\n",
        )
        .expect("workspace manifest");
        fs::write(krate.join("Cargo.toml"), "[package]\nname = \"x\"\n").expect("manifest");
        let mut contract = String::from("- **Allowed Module Families:** `[\"core\"]`\n");
        for sec in 1..=10 {
            contract.push_str(&format!("## {sec}. Section\n"));
        }
        fs::write(krate.join("CONTRACT.md"), contract).expect("contract");
        let clean = "pub mod core;\n\n#[cfg(test)]\n#[allow(dead_code)]\nmod tests {\n    mod helpers {}\n}\n";
        fs::write(krate.join("src/lib.rs"), clean).expect("lib.rs");
        check_scope(&scratch).expect("charted modules and the test module pass");
        for smuggled in [
            "pub mod smuggled;",
            "mod smuggled;",
            "pub(crate) mod smuggled {}",
            "pub(super) mod smuggled;",
        ] {
            fs::write(krate.join("src/lib.rs"), format!("{clean}{smuggled}\n")).expect("lib.rs");
            let errs = check_scope(&scratch).expect_err(smuggled);
            assert!(
                errs.len() == 1 && errs[0].contains("undeclared module `smuggled` in x/src/lib.rs"),
                "{smuggled}: {errs:?}"
            );
        }
        let _ = fs::remove_dir_all(&scratch);
    }

    /// BD-005: a member declaring tokio fails `check_deps` in every manifest form, with the workspace's own
    /// deny.toml, and a name that only starts like it passes. A `wrappers` row still bans its crate, a `skip` row
    /// bans nothing, and a deny.toml with no readable rows, or one unreadable deny row, fails instead of passing
    /// every crate. Tokio reached transitively is `int_as`'s B(i) check, which `check-all` also runs.
    #[test]
    fn test_seeded_tokio_fails_check_deps_in_every_declaration_form() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf();
        assert_eq!(check_deps(&root), Ok(()));
        let forms = [
            ("plain", "[dependencies]\ntokio = \"1\"\n"),
            ("quoted", "[dependencies]\n\"tokio\" = '1'\n"),
            (
                "dotted",
                "[dependencies.tokio]\nversion = \"1\"\nfeatures = [\"rt\"]\n",
            ),
            (
                "target",
                "[target.'cfg(unix)'.dependencies]\ntokio = \"1\"\n",
            ),
            (
                "renamed",
                "[dependencies]\nrt = { version = \"1\", package = \"tokio\" }\n",
            ),
            (
                "dotted-renamed",
                "[dependencies.rt]\npackage = 'tokio'\nversion = \"1\"\n",
            ),
            ("build", "[build-dependencies]\ntokio = \"1\"\n"),
            (
                "dev",
                "[target.\"x86_64-unknown-linux-gnu\".dev-dependencies]\ntokio = \"1\"\n",
            ),
            (
                "clean",
                "[dependencies]\ntokio-lookalike = \"1\"\n\n[dependencies.rt]\nversion = \"1\"\n",
            ),
        ];
        let scratch = std::env::temp_dir().join(format!("xtask-deps-{}", std::process::id()));
        fs::create_dir_all(&scratch).expect("scratch dir");
        let members: Vec<String> = forms
            .iter()
            .map(|(name, _)| format!("\"crates/{name}\""))
            .collect();
        fs::write(
            scratch.join("Cargo.toml"),
            format!("[workspace]\nmembers = [{}]\n", members.join(", ")),
        )
        .expect("workspace manifest");
        fs::copy(root.join("deny.toml"), scratch.join("deny.toml")).expect("deny.toml");
        for (name, deps) in forms {
            let krate = scratch.join("crates").join(name);
            fs::create_dir_all(&krate).expect("scratch crate");
            fs::write(
                krate.join("Cargo.toml"),
                format!("[package]\nname = \"{name}\"\n\n{deps}"),
            )
            .expect("manifest");
        }
        let want: Vec<String> = forms[..forms.len() - 1]
            .iter()
            .map(|(name, _)| {
                format!("banned dependency tokio in crate {name} (violates L-5 / deny.toml)")
            })
            .collect();
        assert_eq!(check_deps(&scratch), Err(want));

        // The workspace's `wrappers` rows still ban time and chrono as direct dependencies, and a `skip` row bans
        // nothing (the R7-C150 skips are crates a member may name).
        fs::write(
            scratch.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/wrapped\"]\n",
        )
        .expect("workspace manifest");
        let krate = scratch.join("crates").join("wrapped");
        fs::create_dir_all(&krate).expect("scratch crate");
        fs::write(
            krate.join("Cargo.toml"),
            "[package]\nname = \"wrapped\"\n\n[dependencies]\nchrono = \"0.4\"\nsha2 = \"0.10\"\ntime = \"0.3\"\n",
        )
        .expect("manifest");
        let wrapped = |dep: &str| {
            format!("banned dependency {dep} in crate wrapped (violates L-5 / deny.toml)")
        };
        assert_eq!(
            check_deps(&scratch),
            Err(vec![wrapped("chrono"), wrapped("time")])
        );
        fs::write(
            scratch.join("deny.toml"),
            "[bans]\nskip = [\n    { name = \"sha2\" },\n]\ndeny = [\n    { name = \"time\", wrappers = [\"fp-types\"] }, # R7-C152\n]\n",
        )
        .expect("deny.toml");
        assert_eq!(check_deps(&scratch), Err(vec![wrapped("time")]));
        fs::write(
            scratch.join("deny.toml"),
            "[bans]\ndeny = [\n    { name = \"time\" },\n    \"chrono\",\n]\n",
        )
        .expect("deny.toml");
        let errs = check_deps(&scratch).expect_err("an unreadable deny row");
        assert!(
            errs.len() == 1
                && errs[0].contains("line 4: unreadable `[bans] deny` row `\"chrono\",`"),
            "{errs:?}"
        );
        fs::write(
            scratch.join("deny.toml"),
            "[bans]\ndeny = [\n    { name = \"time\" },\n",
        )
        .expect("deny.toml");
        let errs = check_deps(&scratch).expect_err("an unclosed deny list");
        assert!(
            errs.len() == 1 && errs[0].contains("`[bans] deny` is never closed"),
            "{errs:?}"
        );

        fs::write(scratch.join("deny.toml"), "[bans]\ndeny = [\"tokio\"]\n").expect("deny.toml");
        let errs = check_deps(&scratch).expect_err("an unread deny list");
        assert!(
            errs.len() == 1 && errs[0].contains("no banned crate read"),
            "{errs:?}"
        );
        let _ = fs::remove_dir_all(&scratch);
    }

    /// The 14 foundation ids `franken-stack.lock` had before FD-FMD-00 (BD-326.S1).
    const LOCK_14: [&str; 14] = [
        "FD-AS-00",
        "FD-FSIM-00",
        "FD-FA-00",
        "FD-FSCI-00",
        "FD-FP-00",
        "FD-FNP-00",
        "FD-FJ-00",
        "FD-FSYM-00",
        "FD-FSQL-00",
        "FD-FGDB-00",
        "FD-FSEARCH-00",
        "FD-FNX-00",
        "FD-FMCP-00",
        "FD-FTUI-00",
    ];

    /// A plan with Appendix F.1 holding `rows`, followed by F.2, whose upstream asks reuse `-01` ids.
    fn plan_fixture(rows: &[&str]) -> String {
        let f1: String = rows
            .iter()
            .map(|id| format!("| {id} | x | Consume | pin | gate | fallback |\n"))
            .collect();
        format!(
            "## Appendix F\n\n### F.1 Foundation ledger\n\n| FD | Foundation |\n|---|---|\n{f1}\n\
             ### F.2 Upstream asks\n\n| FD | Repo |\n|---|---|\n| FD-FA-01 | franken_accounting |\n\
             | FD-AS-01 | asupersync |\n"
        )
    }

    fn lock_fixture(ids: &[&str]) -> String {
        ids.iter()
            .map(|id| format!("[[foundation]]\nid = \"{id}\" # row\nname = \"x\"\n\n"))
            .collect()
    }

    #[test]
    fn test_lock_id_with_01_suffix_fails() {
        let plan = plan_fixture(&["FD-AS-00", "FD-FA-00"]);
        assert_eq!(
            compare_lock_to_f1(&lock_fixture(&["FD-AS-01", "FD-FA-00"]), &plan),
            Err(vec![
                "franken-stack.lock id FD-AS-01 must end -00: F.1 ids are -00, and -01… are F.2 upstream asks"
                    .to_string(),
                "plan Appendix F.1 row FD-AS-00 has no franken-stack.lock row".to_string(),
                "franken-stack.lock row FD-AS-01 is not in plan Appendix F.1".to_string(),
            ])
        );
        let errs = compare_lock_to_f1(&lock_fixture(&["FD-AS-00", "FD-AS-00", "FD-as-00"]), &plan)
            .expect_err("a repeated and a malformed id");
        assert!(
            errs.contains(&"franken-stack.lock repeats id FD-AS-00".to_string())
                && errs
                    .contains(&"franken-stack.lock id FD-as-00 is not FD-<NAME>-<NN>".to_string()),
            "{errs:?}"
        );
    }

    #[test]
    fn test_missing_fd_fmd_00_fails() {
        let mut f1 = LOCK_14.to_vec();
        f1.push("FD-FMD-00");
        assert_eq!(
            compare_lock_to_f1(&lock_fixture(&LOCK_14), &plan_fixture(&f1)),
            Err(vec![
                "plan Appendix F.1 row FD-FMD-00 has no franken-stack.lock row".to_string()
            ])
        );
    }

    #[test]
    fn test_extra_lock_row_not_in_f1_fails() {
        let mut lock = LOCK_14.to_vec();
        lock.push("FD-XYZ-00");
        assert_eq!(
            compare_lock_to_f1(&lock_fixture(&lock), &plan_fixture(&LOCK_14)),
            Err(vec![
                "franken-stack.lock row FD-XYZ-00 is not in plan Appendix F.1".to_string()
            ])
        );
    }

    #[test]
    fn test_f2_ask_rows_are_ignored() {
        assert_eq!(
            compare_lock_to_f1(
                &lock_fixture(&["FD-AS-00", "FD-FA-00"]),
                &plan_fixture(&["FD-AS-00", "FD-FA-00"])
            ),
            Ok(StackLockReport {
                lock_ids: 2,
                f1_ids: 2
            })
        );
    }

    /// An empty F.1, a moved F.1 heading and an empty lock each fail, never pass on an empty set.
    #[test]
    fn test_empty_f1_section_fails() {
        let empty_f1 =
            "plan Appendix F.1 (from `### F.1 ` to the next heading) has no `| FD-… |` row";
        let lock = lock_fixture(&["FD-AS-00"]);
        for plan in [
            plan_fixture(&[]),
            plan_fixture(&["FD-AS-00"]).replace("### F.1 ", "### F1 "),
        ] {
            let errs = compare_lock_to_f1(&lock, &plan).expect_err("no F.1 rows");
            assert!(errs.contains(&empty_f1.to_string()), "{errs:?}");
        }
        let errs = compare_lock_to_f1("schema_version = 1\n", &plan_fixture(&["FD-AS-00"]))
            .expect_err("no lock rows");
        assert!(
            errs.contains(&"franken-stack.lock has no `id = \"FD-…\"` row".to_string()),
            "{errs:?}"
        );
    }

    /// Positive control on the repository's own files, then the same lock with one id seeded back to `-01`.
    #[test]
    fn test_lock_ids_match_appendix_f1() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf();
        assert_eq!(
            check_stack_lock(&root),
            Ok(StackLockReport {
                lock_ids: 15,
                f1_ids: 15
            })
        );
        let lock = fs::read_to_string(root.join("franken-stack.lock")).expect("lock");
        let plan = fs::read_to_string(root.join(refusals::PLAN_PATH)).expect("plan");
        let seeded = lock.replace("id = \"FD-AS-00\"", "id = \"FD-AS-01\"");
        assert_ne!(seeded, lock);
        let errs = compare_lock_to_f1(&seeded, &plan).expect_err("a seeded -01 id");
        assert!(
            errs.iter().any(|e| e.contains("FD-AS-01 must end -00")),
            "{errs:?}"
        );
    }

    #[test]
    fn test_workspace_check_all_gate_layers_00_passes() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf();
        let report = check_all(&root).expect("GATE-LAYERS-00 check-all must pass with zero errors");
        assert!(report.rows.len() >= 59);
        assert_eq!(report.total_planned, 1_235_200);
        assert_eq!(report.total_ceiling, 1_398_200);
        assert!(report.total_actual > 4_000);
    }

    /// BD-327.S2: every backticked `test_[a-z0-9_]+` token in every `crates/*/CONTRACT.md`
    /// resolves to a real `fn <name>(` definition under `crates/`.
    #[test]
    fn test_contract_test_names_resolve() {
        fn collect_fn_names(dir: &Path, out: &mut BTreeSet<String>) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    collect_fn_names(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs")
                    && let Ok(text) = fs::read_to_string(&path)
                {
                    let bytes = text.as_bytes();
                    let mut i = 0;
                    while i + 3 < bytes.len() {
                        if &bytes[i..i + 3] == b"fn "
                            && (i == 0
                                || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
                        {
                            let mut j = i + 3;
                            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                                j += 1;
                            }
                            let start = j;
                            while j < bytes.len()
                                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_')
                            {
                                j += 1;
                            }
                            if j > start {
                                let mut k = j;
                                while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                                    k += 1;
                                }
                                if k < bytes.len() && (bytes[k] == b'(' || bytes[k] == b'<') {
                                    out.insert(text[start..j].to_string());
                                }
                            }
                            i = j;
                        } else {
                            i += 1;
                        }
                    }
                }
            }
        }

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf();
        let mut fns = BTreeSet::new();
        collect_fn_names(&root.join("crates"), &mut fns);
        assert!(!fns.is_empty());

        let mut missing = Vec::new();
        let mut checked = 0usize;
        for entry in fs::read_dir(root.join("crates"))
            .expect("crates/")
            .flatten()
        {
            let contract_path = entry.path().join("CONTRACT.md");
            if !contract_path.is_file() {
                continue;
            }
            let text = fs::read_to_string(&contract_path).expect("read CONTRACT.md");
            let mut in_fence = false;
            for (line_no, line) in text.lines().enumerate() {
                if line.trim_start().starts_with("```") {
                    in_fence = !in_fence;
                    continue;
                }
                if in_fence {
                    continue;
                }
                let mut rest = line;
                while let Some(open) = rest.find('`') {
                    let after_open = &rest[open + 1..];
                    let Some(close) = after_open.find('`') else {
                        break;
                    };
                    let span = &after_open[..close];
                    rest = &after_open[close + 1..];
                    // Extract standalone or path-qualified `test_[a-z0-9_]+` identifiers inside backticks.
                    let bytes = span.as_bytes();
                    let mut i = 0;
                    while i < bytes.len() {
                        if bytes[i..].starts_with(b"test_")
                            && (i == 0
                                || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
                        {
                            let mut j = i + 5;
                            while j < bytes.len()
                                && (bytes[j].is_ascii_lowercase()
                                    || bytes[j].is_ascii_digit()
                                    || bytes[j] == b'_')
                            {
                                j += 1;
                            }
                            if j > i + 5 {
                                let name = &span[i..j];
                                checked += 1;
                                if !fns.contains(name) {
                                    missing.push(format!(
                                        "{}:{}: unresolved `{name}`",
                                        contract_path.display(),
                                        line_no + 1
                                    ));
                                }
                            }
                            i = j;
                        } else {
                            i += 1;
                        }
                    }
                }
            }
        }
        assert!(
            checked > 200,
            "expected >200 contract test refs, got {checked}"
        );
        assert!(
            missing.is_empty(),
            "unresolved test_* references in CONTRACT.md:\n{}",
            missing.join("\n")
        );
    }

    #[test]
    fn test_metamorphic_laws_shared_in_xtask() {
        // Crate #3 consuming fmine-gen::metamorphic (BD-143).
        use fmine_gen::metamorphic::{
            LotSpec, assert_exact_statutory_unit_roundtrips, assert_permutation_digest_invariance,
            assert_split_merge_lot_invariance,
        };
        use fmine_units::ExactQty;

        let lots = [
            LotSpec {
                dry_tonnes: 8_000.0,
                grade_g_per_t: 3.2,
            },
            LotSpec {
                dry_tonnes: 16_000.0,
                grade_g_per_t: 0.9,
            },
        ];
        assert_split_merge_lot_invariance(&lots, 0.4, 1e-12).expect("split/merge");
        assert_permutation_digest_invariance(&[
            ("verbs", b"verbs.toml"),
            ("ffactors", b"ffactors.toml"),
            ("refusals", b"refusals.toml"),
        ])
        .expect("permutation");
        let vals = [
            ExactQty::new(1_000, 3).unwrap(),
            ExactQty::new(25, 4).unwrap(),
        ];
        assert_exact_statutory_unit_roundtrips(&vals).expect("unit roundtrips");
    }

    #[test]
    fn test_check_loc_budget_rejects_mismatched_or_missing_header() {
        let ws = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf();
        let real = fs::read_to_string(ws.join("registries/loc_budget.toml")).expect("read real");
        let tmp = std::env::temp_dir().join(format!("fmine_xtask_loc_hdr_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("registries")).expect("mkdir");

        // Mismatched header must fail.
        let tampered = real.replace(
            "program_planned_loc = 1235200",
            "program_planned_loc = 1234800",
        );
        assert_ne!(tampered, real);
        fs::write(tmp.join("registries/loc_budget.toml"), tampered).expect("write tampered");
        let errs = check_loc_budget(&tmp).expect_err("tampered header must fail");
        assert!(
            errs.iter().any(
                |e| e.contains("program_planned_loc header (1234800)") && e.contains("1235200")
            ),
            "unexpected errs: {errs:?}"
        );

        // Missing ceiling header must fail.
        let missing = real
            .lines()
            .filter(|l| !l.trim().starts_with("program_ceiling_loc"))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(tmp.join("registries/loc_budget.toml"), missing).expect("write missing");
        let errs = check_loc_budget(&tmp).expect_err("missing ceiling header must fail");
        assert!(
            errs.iter()
                .any(|e| e.contains("missing top-level program_ceiling_loc")),
            "unexpected errs: {errs:?}"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_check_auxiliary_licenses_rejects_plain_mit() {
        let tmp = std::env::temp_dir().join(format!("fmine_xtask_aux_lic_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        for (rel, section) in LICENSE_CHECKED_MANIFESTS {
            let p = tmp.join(rel);
            fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
            fs::write(
                &p,
                format!("{section}\nlicense = \"{EXPECTED_WORKSPACE_LICENSE}\"\n"),
            )
            .expect("write");
        }
        check_auxiliary_licenses(&tmp).expect("all matching rider passes");

        fs::write(
            tmp.join("web/wasm/Cargo.toml"),
            "[package]\nname = \"fmine-wasm\"\nlicense = \"MIT\"\n",
        )
        .expect("write bad license");
        let errs = check_auxiliary_licenses(&tmp).expect_err("plain MIT must fail");
        assert_eq!(errs.len(), 1, "unexpected errs: {errs:?}");
        assert!(
            errs[0].contains("web/wasm/Cargo.toml") && errs[0].contains("found \"MIT\""),
            "unexpected err: {}",
            errs[0]
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}
