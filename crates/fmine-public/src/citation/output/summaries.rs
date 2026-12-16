//! DESIGN (BD-329.S2, `bd-sjrh.2`): exact recomputation and structural cross-checks for assurance
//! summary tables, report-only discovery summaries, document locators, and locator-bearing refusal
//! prose. Every verified numeric field fails closed with `count_mismatch` or `uncited_number` on
//! tampering; unknown sibling keys still fall through to `Audit::walk`.

use std::collections::{BTreeMap, BTreeSet};

use fmine_io::omf::json::Json;
use fmine_io::xlsx::parse_a1_ref;

use super::{
    Audit, canonical_u64_num, child_path, contains_unexplained_digit, is_canonical_index,
    non_empty_str, valid_digest,
};
use crate::citation::split_workbook_locator;
use crate::key::consistency::VintageState;
use crate::mine_ledger::Family as MineFamily;

const MINE_STAT_KINDS: [&str; 6] = [
    "missing",
    "nil_disposed",
    "nil_unknown",
    "nil_withheld",
    "not_applicable",
    "number",
];

const MINE_LEDGER_STATES: [&str; 5] = ["i", "iii", "iv", "v", "np"];

const MINE_LEDGER_REASON_CODES: [&str; 14] = [
    "share_unprinted",
    "withheld",
    "cross_map_region",
    "region_not_in_map",
    "cross_map_subtotal",
    "subtotal_not_in_map",
    "operand_row_missing",
    "release_missing",
    "blank_operand",
    "placeholder_operand",
    "operand_unreadable",
    "weights_all_nil",
    "weight_not_positive",
    "kernel_indeterminate",
];

const VINTAGE_STATES: [&str; 8] = [
    VintageState::FirstRegistered.as_str(),
    VintageState::SingleVintage.as_str(),
    VintageState::Unchanged.as_str(),
    VintageState::ChangedWithoutRegisteredExplanation.as_str(),
    VintageState::RestatedDisclosed.as_str(),
    VintageState::RestatedSilent.as_str(),
    VintageState::Conflict.as_str(),
    VintageState::NotComparable.as_str(),
];

type KeyTuple = (String, String, String, String, String, String, String, u64);

pub(super) fn rel_path(path: &str) -> &str {
    path.strip_prefix("$.payload.")
        .or_else(|| path.strip_prefix("$."))
        .unwrap_or_default()
}

pub(super) fn is_mine_stats_ledger_family(path: &str) -> bool {
    rel_path(path)
        .strip_prefix("mine_stats_ledger.families[")
        .and_then(|s| s.strip_suffix(']'))
        .is_some_and(is_canonical_index)
}

fn is_quarter_code(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 6
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'Q'
        && matches!(b[5], b'1'..=b'4')
}

fn valid_a1(cell: &str) -> bool {
    cell.bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && parse_a1_ref(cell).is_some()
}

pub(super) fn parse_decimal_exact(raw: &str) -> Option<(i128, u32)> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (neg_paren, inner) = match s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        Some(inner) => (true, inner.trim()),
        None => (false, s),
    };
    let inner = inner.strip_prefix('$').unwrap_or(inner).trim();
    let inner = inner.strip_suffix('%').unwrap_or(inner).trim();
    let (neg_sign, unsigned) = if let Some(rest) = inner.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = inner.strip_prefix('+') {
        (false, rest)
    } else {
        (false, inner)
    };
    let negative = neg_paren ^ neg_sign;
    let cleaned: String = unsigned.chars().filter(|&c| c != ',').collect();
    let (int_part, frac_part) = match cleaned.split_once('.') {
        Some((i, f)) => (i, f),
        None => (cleaned.as_str(), ""),
    };
    if int_part.is_empty() && frac_part.is_empty() {
        return None;
    }
    if !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let scale = u32::try_from(frac_part.len()).ok()?;
    let mut digits = String::with_capacity(int_part.len() + frac_part.len());
    digits.push_str(int_part);
    digits.push_str(frac_part);
    let mag: i128 = digits.parse().ok()?;
    let signed = if negative { mag.checked_neg()? } else { mag };
    Some((signed, scale))
}

pub(super) fn decimals_equal(m1: i128, s1: u32, m2: i128, s2: u32) -> bool {
    if s1 == s2 {
        return m1 == m2;
    }
    let (lo_m, hi_m, diff) = if s1 < s2 {
        (m1, m2, s2 - s1)
    } else {
        (m2, m1, s1 - s2)
    };
    10_i128
        .checked_pow(diff)
        .and_then(|factor| lo_m.checked_mul(factor))
        .is_some_and(|scaled| scaled == hi_m)
}

fn basis_series_str(obj: &Json) -> Option<String> {
    match obj.get("kind")?.as_str()? {
        "unprinted" => Some("unprinted".to_owned()),
        "consolidated100" | "consolidated_100" | "100%" => Some("consolidated100".to_owned()),
        "attributable" => Some(format!("attributable:{}", obj.get("share")?.as_str()?)),
        other => Some(other.to_owned()),
    }
}

fn scope_str(obj: &Json, strip_region_map: bool) -> Option<String> {
    let kind = obj.get("kind")?.as_str()?;
    match kind {
        "region" if !strip_region_map => {
            let map = obj
                .get("map_version")
                .and_then(Json::as_str)
                .unwrap_or_default();
            Some(format!("region:{map}"))
        }
        "region" => Some("region:".to_owned()),
        "subtotal" => {
            let extra = obj
                .get("rule")
                .or_else(|| obj.get("name"))
                .and_then(Json::as_str)
                .unwrap_or_default();
            Some(format!("subtotal:{extra}"))
        }
        other => Some(other.to_owned()),
    }
}

fn cell_key(cell: &Json, candidate: bool) -> Option<KeyTuple> {
    let issuer = cell.get("issuer")?.as_str()?.to_owned();
    let subject = cell.get("subject")?.as_str()?.to_owned();
    let period = cell.get("period")?.as_str()?.to_owned();
    let basis = if candidate {
        "unprinted".to_owned()
    } else {
        basis_series_str(cell.get("ownership_basis")?)?
    };
    let scope = scope_str(cell.get("scope")?, candidate)?;
    let unit = cell.get("unit")?.as_str()?.to_owned();
    let raw_line = cell.get("line")?.as_str()?;
    let line = if candidate && unit == "usd_per_oz" {
        match raw_line.strip_prefix("site:costs per ounce ($/oz):") {
            Some(rest) => format!("site:costs per ounce:{rest}"),
            None => raw_line.to_owned(),
        }
    } else {
        raw_line.to_owned()
    };
    let occ = canonical_u64_num(cell.get("occurrence")?)?;
    Some((issuer, subject, period, basis, scope, unit, line, occ))
}

#[derive(Clone, Default)]
pub(super) struct FileClaimStats {
    claims: u64,
    by_kind: BTreeMap<String, u64>,
    after_disposal: u64,
    raw_numbers: u64,
    numeric_zeros: u64,
    raw_nils: u64,
}

#[derive(Clone, Default)]
pub(super) struct VintageBucket {
    appearances: u64,
    comparisons: u64,
    by_state: BTreeMap<String, u64>,
}

#[derive(Clone)]
pub(super) struct RecomputedVintages {
    series: u64,
    candidate_groups: u64,
    multi_vintage: u64,
    totals: VintageBucket,
    by_vintage: BTreeMap<String, VintageBucket>,
}

/// Extract `<sheet>!<cell> prints <pct>%, registered <num>/<den>` if present in a waterfall
/// share-mismatch refusal reason. Shared with `workbooks.rs` for live cell-text verification.
pub(crate) fn parse_share_mismatch_reason(text: &str) -> Option<(&str, &str, &str, u64, u64)> {
    const PREFIX: &str =
        "Basis mismatch: wet vs dry mass, metal stage, chemical species or currency: ";
    let rest = text.strip_prefix(PREFIX)?;
    let (loc, tail) = rest.split_once(" prints ")?;
    let (sheet, cell) = loc.split_once('!')?;
    if sheet.is_empty() || !valid_a1(cell) {
        return None;
    }
    let (pct, frac) = tail.split_once("%, registered ")?;
    let (num_s, den_s) = frac.split_once('/')?;
    if !is_canonical_index(num_s) || !is_canonical_index(den_s) {
        return None;
    }
    let num: u64 = num_s.parse().ok()?;
    let den: u64 = den_s.parse().ok()?;
    if den == 0 || num > den {
        return None;
    }
    let (pct_m, pct_s) = parse_decimal_exact(pct)?;
    if pct_m < 0 || pct_s > 12 {
        return None;
    }
    // Check 0 <= pct <= 100 and pct/100 != num/den via exact integer arithmetic.
    let scale10 = 10_i128.checked_pow(pct_s)?;
    let hundred = 100_i128.checked_mul(scale10)?;
    if pct_m > hundred {
        return None;
    }
    let lhs = pct_m.checked_mul(i128::from(den))?;
    let rhs = i128::from(num).checked_mul(hundred)?;
    if lhs == rhs {
        return None;
    }
    Some((sheet, cell, pct, num, den))
}

impl<'a> Audit<'a> {
    fn source_kinds_and_quarters(
        &self,
    ) -> (BTreeMap<&'a str, &'a str>, BTreeMap<&'a str, &'a str>) {
        let mut kinds = BTreeMap::new();
        let mut quarters = BTreeMap::new();
        for row in self
            .root
            .get("sources")
            .and_then(Json::as_array)
            .unwrap_or(&[])
        {
            if let Some(file) = row.get("file").and_then(Json::as_str) {
                if let Some(kind) = row.get("kind").and_then(Json::as_str) {
                    kinds.insert(file, kind);
                }
                if let Some(quarter) = row.get("quarter").and_then(Json::as_str) {
                    quarters.insert(file, quarter);
                }
            }
        }
        (kinds, quarters)
    }

    fn mine_stats_file_set(&self) -> BTreeSet<&'a str> {
        let (kinds, _) = self.source_kinds_and_quarters();
        let mut files: BTreeSet<&'a str> = kinds
            .into_iter()
            .filter_map(|(file, kind)| (kind == "mine_stats").then_some(file))
            .collect();
        if files.is_empty() {
            for row in self
                .root
                .get("mine_stats")
                .and_then(Json::as_array)
                .unwrap_or(&[])
            {
                if let Some(file) = row.get("file").and_then(Json::as_str)
                    && self.sources.contains_key(file)
                {
                    files.insert(file);
                }
            }
        }
        files
    }

    fn mine_stats_claim_stats(&mut self) -> Option<BTreeMap<&'a str, FileClaimStats>> {
        if let Some(cached) = &self.ms_stats {
            return cached.clone();
        }
        let computed = self.compute_mine_stats_claim_stats();
        self.ms_stats = Some(computed.clone());
        computed
    }

    fn compute_mine_stats_claim_stats(&self) -> Option<BTreeMap<&'a str, FileClaimStats>> {
        let cells = self.root.get("public_claims")?.get("cells")?.as_array()?;
        let ms_files = self.mine_stats_file_set();
        let mut stats: BTreeMap<&'a str, FileClaimStats> = BTreeMap::new();
        for &f in &ms_files {
            stats.entry(f).or_default();
        }
        for cell in cells {
            let at = cell.get("at")?.as_str()?;
            let (file, _, _) = split_workbook_locator(at)?;
            if !ms_files.contains(file) {
                continue;
            }
            let val = cell.get("value")?;
            let raw_kind = val.get("kind")?.as_str()?;
            let entry = stats.entry(file).or_default();
            let by_kind_key = match raw_kind {
                "number" => {
                    entry.raw_numbers += 1;
                    if val
                        .get("stored")
                        .and_then(Json::as_str)
                        .and_then(parse_decimal_exact)
                        .is_some_and(|(m, _)| m == 0)
                    {
                        entry.numeric_zeros += 1;
                    }
                    if val.get("under_status").and_then(Json::as_str) == Some("after_disposal") {
                        entry.after_disposal += 1;
                    }
                    "number"
                }
                "nil" => {
                    let is_zero = val
                        .get("token")
                        .and_then(Json::as_str)
                        .and_then(parse_decimal_exact)
                        .is_some_and(|(m, _)| m == 0);
                    if is_zero {
                        entry.raw_numbers += 1;
                        entry.numeric_zeros += 1;
                    } else {
                        entry.raw_nils += 1;
                    }
                    match val.get("reason")?.as_str()? {
                        "unknown" => "nil_unknown",
                        "withheld" => "nil_withheld",
                        "disposed" => "nil_disposed",
                        _ => return None,
                    }
                }
                "not_applicable" => "not_applicable",
                "missing" => "missing",
                _ => return None,
            };
            entry.claims += 1;
            *entry.by_kind.entry(by_kind_key.to_owned()).or_default() += 1;
        }
        Some(stats)
    }

    pub(super) fn check_summary_field(
        &mut self,
        parent: &Json,
        parent_path: &str,
        key: &str,
        field: &Json,
        next: &str,
    ) -> bool {
        let rel_parent = rel_path(parent_path);
        match (rel_parent, key) {
            ("identity_ledger", "aisc_tables") => self.check_aisc_tables_count(parent, field, next),
            ("mine_stats_ledger", "families") => {
                self.check_mine_stats_ledger_families(parent, field, next)
            }
            ("mine_stats_ledger", "infeasible_components" | "joint_only" | "components") => {
                self.check_mine_stats_ledger_scalar(parent, key, field, next)
            }
            ("mine_stats_claims", "claims" | "by_kind" | "by_file") => {
                self.check_mine_stats_claims_field(parent, key, field, next)
            }
            (
                "issuer_consistency.disclosures",
                "registered_notes" | "verified_notes" | "registered_scopes",
            ) => self.check_disclosures_count(parent, key, field, next),
            (
                "issuer_consistency.aisc_vintages" | "issuer_consistency.mine_stats_vintages",
                "series" | "candidate_groups" | "multi_vintage" | "totals" | "by_vintage",
            ) => self.check_vintage_summary_field(rel_parent, parent, key, field, next),
            ("construction_discovery", "alpha" | "families") => {
                self.check_construction_discovery_field(key, field, next)
            }
            ("unit_discovery", "pairs" | "fits") => {
                self.check_unit_discovery_field(parent, key, field, next)
            }
            ("transcriptions", "entries" | "accepted") => {
                self.check_transcriptions_count(parent, key, field, next)
            }
            ("transcriptions.tie.discovery", "assignments" | "fits") => {
                self.check_transcriptions_discovery(parent, key, field, next)
            }
            _ => {
                if let Some(idx) = rel_parent
                    .strip_prefix("mine_stats[")
                    .and_then(|s| s.strip_suffix(']'))
                    && is_canonical_index(idx)
                {
                    return self.check_mine_stats_row_field(parent, key, field, next);
                }
                if let Some(idx) = rel_parent
                    .strip_prefix("published_cutoffs.rows[")
                    .and_then(|s| s.strip_suffix(']'))
                    && is_canonical_index(idx)
                    && matches!(key, "page" | "solver_iterations")
                {
                    return self.check_published_cutoff_row_meta(parent, field);
                }
                self.check_reserve_replacement_field(rel_parent, parent, key, field, next)
            }
        }
    }

    fn check_aisc_tables_count(&mut self, ledger: &Json, field: &Json, path: &str) -> bool {
        let (Some(got), Some(instances)) = (
            canonical_u64_num(field),
            self.root.get("instances").and_then(Json::as_array),
        ) else {
            return false;
        };
        let mut tables = BTreeSet::new();
        for row in instances {
            let Some(at) = row.get("at").and_then(Json::as_str) else {
                return false;
            };
            let Some((file, sheet, _)) = split_workbook_locator(at) else {
                return false;
            };
            if !self.sources.contains_key(file) {
                return false;
            }
            tables.insert((file, sheet));
        }
        if let Some(refusals) = ledger.get("table_refusals").and_then(Json::as_array) {
            for row in refusals {
                if let (Some(file), Some(sheet)) = (
                    row.get("file").and_then(Json::as_str),
                    row.get("sheet").and_then(Json::as_str),
                ) && self.sources.contains_key(file)
                    && !sheet.is_empty()
                {
                    tables.insert((file, sheet));
                }
            }
        }
        if got != tables.len() as u64 {
            self.flag(path, "count_mismatch", "");
        }
        true
    }

    fn check_mine_stats_ledger_families(
        &mut self,
        ledger: &Json,
        field: &Json,
        path: &str,
    ) -> bool {
        let (Some(records), Some(families)) = (
            ledger.get("records").and_then(Json::as_array),
            field.as_array(),
        ) else {
            return false;
        };
        let mut counts: BTreeMap<(&str, &str), u64> = BTreeMap::new();
        let mut record_families = BTreeSet::new();
        for row in records {
            let Some(at) = row.get("at").and_then(Json::as_str) else {
                return false;
            };
            let Some((file, _, cell)) = split_workbook_locator(at) else {
                return false;
            };
            if !self.sources.contains_key(file) || !valid_a1(cell) {
                return false;
            }
            let Some(fam) = row.get("family").and_then(Json::as_str) else {
                return false;
            };
            let Some(st) = row.get("state").and_then(Json::as_str) else {
                return false;
            };
            if !MineFamily::ALL.iter().any(|f| f.as_str() == fam)
                || !MINE_LEDGER_STATES.contains(&st)
            {
                return false;
            }
            record_families.insert(fam);
            *counts.entry((fam, st)).or_default() += 1;
        }
        let mut seen_families = BTreeSet::new();
        for (i, fam_obj) in families.iter().enumerate() {
            let fpath = format!("{path}[{i}]");
            let Json::Object(fields) = fam_obj else {
                return false;
            };
            if fields.len() != 8 {
                return false;
            }
            let Some(fam) = fam_obj.get("family").and_then(Json::as_str) else {
                return false;
            };
            if !MineFamily::ALL.iter().any(|f| f.as_str() == fam) || !seen_families.insert(fam) {
                return false;
            }
            let Some(got_n) = fam_obj.get("n").and_then(canonical_u64_num) else {
                return false;
            };
            let mut sum_states = 0_u64;
            let mut expected_v = 0_u64;
            for st in MINE_LEDGER_STATES {
                let Some(got) = fam_obj.get(st).and_then(canonical_u64_num) else {
                    return false;
                };
                let want = counts.get(&(fam, st)).copied().unwrap_or(0);
                if got != want {
                    self.flag(&format!("{fpath}.{st}"), "count_mismatch", fam);
                }
                sum_states += want;
                if st == "v" {
                    expected_v = want;
                }
            }
            if got_n != sum_states {
                self.flag(&format!("{fpath}.n"), "count_mismatch", fam);
            }
            let Some(Json::Object(reasons)) = fam_obj.get("v_by_reason") else {
                return false;
            };
            let mut reason_sum = 0_u64;
            for (rcode, rval) in reasons {
                if !MINE_LEDGER_REASON_CODES.contains(&rcode.as_str()) {
                    return false;
                }
                let Some(n) = canonical_u64_num(rval).filter(|&n| n > 0) else {
                    return false;
                };
                reason_sum = match reason_sum.checked_add(n) {
                    Some(s) => s,
                    None => return false,
                };
            }
            if reason_sum != expected_v {
                self.flag(&format!("{fpath}.v_by_reason"), "count_mismatch", fam);
            }
        }
        if !record_families.is_subset(&seen_families) {
            self.flag(path, "count_mismatch", "");
        }
        true
    }

    fn check_mine_stats_ledger_scalar(
        &mut self,
        ledger: &Json,
        key: &str,
        field: &Json,
        path: &str,
    ) -> bool {
        let (Some(got), Some(infeasible), Some(records)) = (
            canonical_u64_num(field),
            ledger.get("infeasible").and_then(Json::as_array),
            ledger.get("records").and_then(Json::as_array),
        ) else {
            return false;
        };
        match key {
            "infeasible_components" => {
                if got != infeasible.len() as u64 {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            "joint_only" => {
                let want = infeasible
                    .iter()
                    .filter(|row| row.get("joint_only").and_then(Json::as_bool) == Some(true))
                    .count() as u64;
                if got != want {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            "components" => {
                let min_c = infeasible.len() as u64;
                let max_c = records.len() as u64;
                if got < min_c || got > max_c {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            _ => false,
        }
    }

    fn check_mine_stats_claims_field(
        &mut self,
        msc: &Json,
        key: &str,
        field: &Json,
        path: &str,
    ) -> bool {
        if msc.get("rules_version").and_then(Json::as_str) != Some("mine-stats-claims/1")
            || !msc
                .get("digest")
                .and_then(Json::as_str)
                .is_some_and(valid_digest)
        {
            return false;
        }
        let Some(stats) = self.mine_stats_claim_stats() else {
            return false;
        };
        let Some(refusals) = msc.get("refusals").and_then(Json::as_array) else {
            return false;
        };
        let (_, quarters) = self.source_kinds_and_quarters();
        let mut quarter_to_file: BTreeMap<&str, &str> = BTreeMap::new();
        for (&f, &q) in &quarters {
            if stats.contains_key(f) {
                quarter_to_file.insert(q, f);
            }
        }
        match key {
            "claims" => {
                let Some(got) = canonical_u64_num(field) else {
                    return false;
                };
                let want: u64 = stats.values().map(|s| s.claims).sum();
                if got != want {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            "by_kind" => {
                let Json::Object(map) = field else {
                    return false;
                };
                let mut want_map: BTreeMap<&str, u64> = BTreeMap::new();
                for s in stats.values() {
                    for (k, &v) in &s.by_kind {
                        if v > 0 {
                            *want_map.entry(k.as_str()).or_default() += v;
                        }
                    }
                }
                let mut got_keys = BTreeSet::new();
                for (k, v) in map {
                    if !MINE_STAT_KINDS.contains(&k.as_str()) {
                        return false;
                    }
                    let Some(n) = canonical_u64_num(v) else {
                        return false;
                    };
                    got_keys.insert(k.as_str());
                    let want = want_map.get(k.as_str()).copied().unwrap_or(0);
                    if n != want {
                        self.flag(&child_path(path, k), "count_mismatch", "");
                    }
                }
                for (k, want) in want_map {
                    if want > 0 && !got_keys.contains(k) {
                        self.flag(&child_path(path, k), "count_mismatch", "");
                    }
                }
                true
            }
            "by_file" => {
                let Json::Object(map) = field else {
                    return false;
                };
                let mut ref_by_file: BTreeMap<&str, u64> = BTreeMap::new();
                let mut ms_read_refusals = 0_u64;
                if let Some(ms_rows) = self.root.get("mine_stats").and_then(Json::as_array) {
                    for row in ms_rows {
                        if let (Some(f), Some(refs)) = (
                            row.get("file").and_then(Json::as_str),
                            row.get("refusals").and_then(Json::as_array),
                        ) && stats.contains_key(f)
                        {
                            let n = refs.len() as u64;
                            *ref_by_file.entry(f).or_default() += n;
                            ms_read_refusals += n;
                        }
                    }
                }
                let mut direct_ref_by_file: BTreeMap<&str, u64> = BTreeMap::new();
                for r in refusals {
                    let loc = r.get("locator").and_then(Json::as_str).unwrap_or_default();
                    let target = if stats.contains_key(loc) {
                        Some(loc)
                    } else if let Some((head, _)) = loc.split_once(':') {
                        if stats.contains_key(head) {
                            Some(head)
                        } else if ms_read_refusals == 0 {
                            quarter_to_file.get(head).copied()
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(f) = target
                        && (ms_read_refusals == 0 || loc.contains(':'))
                    {
                        *direct_ref_by_file.entry(f).or_default() += 1;
                    }
                }
                for (f, n) in direct_ref_by_file {
                    *ref_by_file.entry(f).or_default() += n;
                }
                if map.len() != stats.len() {
                    return false;
                }
                let mut total_got_ref = 0_u64;
                for (file, fobj) in map {
                    let Some(expected_sha) = self.sources.get(file.as_str()).copied() else {
                        return false;
                    };
                    let Some(want) = stats.get(file.as_str()) else {
                        return false;
                    };
                    let Json::Object(ffields) = fobj else {
                        return false;
                    };
                    if ffields.len() != 5 {
                        return false;
                    }
                    let fpath = child_path(path, file);
                    if !fobj
                        .get("sha256")
                        .and_then(Json::as_str)
                        .is_some_and(|s| s.eq_ignore_ascii_case(expected_sha))
                    {
                        self.flag(&format!("{fpath}.sha256"), "source_digest_mismatch", file);
                    }
                    let Some(got_claims) = fobj.get("claims").and_then(canonical_u64_num) else {
                        return false;
                    };
                    if got_claims != want.claims {
                        self.flag(&format!("{fpath}.claims"), "count_mismatch", file);
                    }
                    let Some(got_ad) = fobj.get("after_disposal").and_then(canonical_u64_num)
                    else {
                        return false;
                    };
                    if got_ad != want.after_disposal {
                        self.flag(&format!("{fpath}.after_disposal"), "count_mismatch", file);
                    }
                    let Some(got_ref) = fobj.get("refusals").and_then(canonical_u64_num) else {
                        return false;
                    };
                    total_got_ref = total_got_ref.saturating_add(got_ref);
                    let want_ref = ref_by_file.get(file.as_str()).copied().unwrap_or(0);
                    if got_ref != want_ref {
                        self.flag(&format!("{fpath}.refusals"), "count_mismatch", file);
                    }
                    let Some(Json::Object(bk)) = fobj.get("by_kind") else {
                        return false;
                    };
                    let mut got_keys = BTreeSet::new();
                    for (k, v) in bk {
                        if !MINE_STAT_KINDS.contains(&k.as_str()) {
                            return false;
                        }
                        let Some(n) = canonical_u64_num(v) else {
                            return false;
                        };
                        got_keys.insert(k.as_str());
                        let wk = want.by_kind.get(k).copied().unwrap_or(0);
                        if n != wk {
                            self.flag(&format!("{fpath}.by_kind.{k}"), "count_mismatch", file);
                        }
                    }
                    for (k, &wk) in &want.by_kind {
                        if wk > 0 && !got_keys.contains(k.as_str()) {
                            self.flag(&format!("{fpath}.by_kind.{k}"), "count_mismatch", file);
                        }
                    }
                }
                if total_got_ref != refusals.len() as u64 {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            _ => false,
        }
    }

    fn check_mine_stats_row_field(
        &mut self,
        row: &Json,
        key: &str,
        field: &Json,
        path: &str,
    ) -> bool {
        if !matches!(
            key,
            "blocks" | "cells" | "number" | "numeric_zero" | "nil" | "na" | "missing"
        ) {
            return false;
        }
        let Some(file) = row.get("file").and_then(Json::as_str) else {
            return false;
        };
        if !self.sources.contains_key(file)
            || !row
                .get("quarter")
                .and_then(Json::as_str)
                .is_some_and(is_quarter_code)
            || !row
                .get("digest")
                .and_then(Json::as_str)
                .is_some_and(valid_digest)
        {
            return false;
        }
        let Some(got) = canonical_u64_num(field) else {
            return false;
        };
        let Some(stats) = self.mine_stats_claim_stats() else {
            return false;
        };
        let Some(want) = stats.get(file) else {
            return false;
        };
        let want_na = want.by_kind.get("not_applicable").copied().unwrap_or(0);
        let want_missing = want.by_kind.get("missing").copied().unwrap_or(0);
        match key {
            "cells" => {
                if got != want.claims {
                    self.flag(path, "count_mismatch", file);
                }
                true
            }
            "number" => {
                if got != want.raw_numbers {
                    self.flag(path, "count_mismatch", file);
                }
                true
            }
            "numeric_zero" => {
                if got != want.numeric_zeros {
                    self.flag(path, "count_mismatch", file);
                }
                true
            }
            "nil" => {
                if got != want.raw_nils {
                    self.flag(path, "count_mismatch", file);
                }
                true
            }
            "na" => {
                if got != want_na {
                    self.flag(path, "count_mismatch", file);
                }
                true
            }
            "missing" => {
                if got != want_missing {
                    self.flag(path, "count_mismatch", file);
                }
                true
            }
            "blocks" => {
                let has_refusals = row
                    .get("refusals")
                    .and_then(Json::as_array)
                    .is_some_and(|r| !r.is_empty());
                let max_blocks = want.claims.max(if has_refusals { 64 } else { 0 });
                if (want.claims > 0 && got == 0) || got > max_blocks {
                    self.flag(path, "count_mismatch", file);
                }
                true
            }
            _ => false,
        }
    }

    fn check_disclosures_count(
        &mut self,
        disc: &Json,
        key: &str,
        field: &Json,
        path: &str,
    ) -> bool {
        if disc.get("schema").and_then(Json::as_str) != Some("fmine.disclosures.v1")
            || !disc
                .get("digest")
                .and_then(Json::as_str)
                .is_some_and(valid_digest)
        {
            return false;
        }
        let (Some(got), Some(scopes), Some(refusals)) = (
            canonical_u64_num(field),
            disc.get("verified_scopes").and_then(Json::as_array),
            disc.get("refusals").and_then(Json::as_array),
        ) else {
            return false;
        };
        let mut note_ids = BTreeSet::new();
        for scope in scopes {
            let Some(nid) = scope.get("note_id").and_then(Json::as_str) else {
                return false;
            };
            if nid.is_empty() {
                return false;
            }
            note_ids.insert(nid);
        }
        let verified_notes = note_ids.len() as u64;
        let verified_scopes = scopes.len() as u64;
        let verified =
            disc.get("status").and_then(Json::as_str) == Some("verified") && refusals.is_empty();
        match key {
            "verified_notes" => {
                if got != verified_notes {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            "registered_notes" => {
                if (verified && got != verified_notes) || (!verified && got < verified_notes) {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            "registered_scopes" => {
                if (verified && got != verified_scopes) || (!verified && got < verified_scopes) {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            _ => false,
        }
    }

    fn cached_vintages(&mut self, scope: &'static str, vg: &Json) -> Option<RecomputedVintages> {
        if let Some(cached) = self.vintage_cache.get(scope) {
            return cached.clone();
        }
        let computed = self.recompute_vintages(scope, vg);
        self.vintage_cache.insert(scope, computed.clone());
        computed
    }

    fn recompute_vintages(&self, scope: &str, vg: &Json) -> Option<RecomputedVintages> {
        let cells = self.root.get("public_claims")?.get("cells")?.as_array()?;
        let items = vg.get("items")?.as_array()?;
        let ms_files = self.mine_stats_file_set();
        let want_ms = scope == "mine_stats";

        let mut series = BTreeSet::new();
        let mut groups: BTreeMap<KeyTuple, BTreeSet<String>> = BTreeMap::new();
        for cell in cells {
            let at = cell.get("at")?.as_str()?;
            let (file, _, _) = split_workbook_locator(at)?;
            if !self.sources.contains_key(file) || ms_files.contains(file) != want_ms {
                continue;
            }
            let vintage = cell.get("vintage")?.as_str()?;
            if !is_quarter_code(vintage) {
                return None;
            }
            series.insert(cell_key(cell, false)?);
            groups
                .entry(cell_key(cell, true)?)
                .or_default()
                .insert(vintage.to_owned());
        }

        let mut item_states: BTreeMap<(KeyTuple, String), String> = BTreeMap::new();
        for item in items {
            let current = item.get("current")?.as_array()?;
            let first_cur = current.first()?;
            let ckey = cell_key(first_cur, true)?;
            let vintage = first_cur.get("vintage")?.as_str()?.to_owned();
            let state = item.get("against_first")?.get("state")?.as_str()?;
            if !VINTAGE_STATES.contains(&state) {
                return None;
            }
            if !groups
                .get(&ckey)
                .is_some_and(|releases| releases.contains(&vintage))
            {
                return None;
            }
            if item_states
                .insert((ckey, vintage), state.to_owned())
                .is_some()
            {
                return None;
            }
        }

        let mut multi_vintage = 0_u64;
        let mut totals = VintageBucket::default();
        let mut by_vintage: BTreeMap<String, VintageBucket> = BTreeMap::new();
        for (ckey, releases) in groups {
            let n_rel = releases.len();
            if n_rel > 1 {
                multi_vintage += 1;
            }
            for (idx, release) in releases.into_iter().enumerate() {
                let is_cmp = idx != 0;
                let state = match item_states.get(&(ckey.clone(), release.clone())) {
                    Some(st) => st.clone(),
                    None if idx == 0 && n_rel == 1 => {
                        VintageState::SingleVintage.as_str().to_owned()
                    }
                    None if idx == 0 => VintageState::FirstRegistered.as_str().to_owned(),
                    None => VintageState::Unchanged.as_str().to_owned(),
                };
                totals.appearances += 1;
                totals.comparisons += u64::from(is_cmp);
                *totals.by_state.entry(state.clone()).or_default() += 1;
                let vb = by_vintage.entry(release).or_default();
                vb.appearances += 1;
                vb.comparisons += u64::from(is_cmp);
                *vb.by_state.entry(state).or_default() += 1;
            }
        }
        Some(RecomputedVintages {
            series: series.len() as u64,
            candidate_groups: totals.appearances.saturating_sub(totals.comparisons),
            multi_vintage,
            totals,
            by_vintage,
        })
    }

    fn compare_vintage_bucket(&mut self, obj: &Json, want: &VintageBucket, path: &str) -> bool {
        let Json::Object(fields) = obj else {
            return false;
        };
        if fields.len() != 3 {
            return false;
        }
        let Some(got_app) = obj.get("appearances").and_then(canonical_u64_num) else {
            return false;
        };
        let Some(got_cmp) = obj.get("comparisons").and_then(canonical_u64_num) else {
            return false;
        };
        let Some(Json::Object(states)) = obj.get("by_state") else {
            return false;
        };
        if got_app != want.appearances {
            self.flag(&format!("{path}.appearances"), "count_mismatch", "");
        }
        if got_cmp != want.comparisons {
            self.flag(&format!("{path}.comparisons"), "count_mismatch", "");
        }
        let mut seen = BTreeSet::new();
        for (st, val) in states {
            if !VINTAGE_STATES.contains(&st.as_str()) {
                return false;
            }
            let Some(n) = canonical_u64_num(val) else {
                return false;
            };
            seen.insert(st.as_str());
            let w = want.by_state.get(st).copied().unwrap_or(0);
            if n != w {
                self.flag(&format!("{path}.by_state.{st}"), "count_mismatch", "");
            }
        }
        for (st, &w) in &want.by_state {
            if w > 0 && !seen.contains(st.as_str()) {
                self.flag(&format!("{path}.by_state.{st}"), "count_mismatch", "");
            }
        }
        true
    }

    fn check_vintage_summary_field(
        &mut self,
        rel_parent: &str,
        vg: &Json,
        key: &str,
        field: &Json,
        path: &str,
    ) -> bool {
        let expected_scope = if rel_parent.ends_with("mine_stats_vintages") {
            "mine_stats"
        } else {
            "aisc"
        };
        if vg.get("scope").and_then(Json::as_str) != Some(expected_scope)
            || !vg
                .get("input_claims_digest")
                .and_then(Json::as_str)
                .is_some_and(valid_digest)
        {
            return false;
        }
        let Some(recomputed) = self.cached_vintages(expected_scope, vg) else {
            return false;
        };
        let RecomputedVintages {
            series,
            candidate_groups: groups,
            multi_vintage: multi,
            totals,
            by_vintage,
        } = recomputed;
        match key {
            "series" => {
                let Some(got) = canonical_u64_num(field) else {
                    return false;
                };
                if got != series {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            "candidate_groups" => {
                let Some(got) = canonical_u64_num(field) else {
                    return false;
                };
                if got != groups {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            "multi_vintage" => {
                let Some(got) = canonical_u64_num(field) else {
                    return false;
                };
                if got != multi {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            "totals" => self.compare_vintage_bucket(field, &totals, path),
            "by_vintage" => {
                let Json::Object(map) = field else {
                    return false;
                };
                if map.len() != by_vintage.len() {
                    return false;
                }
                for (q, bobj) in map {
                    let Some(want) = by_vintage.get(q) else {
                        return false;
                    };
                    if !self.compare_vintage_bucket(bobj, want, &child_path(path, q)) {
                        return false;
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn check_construction_discovery_field(&mut self, key: &str, field: &Json, path: &str) -> bool {
        if key == "alpha" {
            let Json::Number(raw) = field else {
                return false;
            };
            let Ok(v) = raw.parse::<f64>() else {
                return false;
            };
            if v != fmine_numerics::exact_feas::discover::ALPHA {
                self.flag(path, "count_mismatch", "");
            }
            return true;
        }
        let Some(families) = field.as_array() else {
            return false;
        };
        let mut counts: BTreeMap<(&str, &str, &str), u64> = BTreeMap::new();
        for (scope, rows_opt) in [
            (
                "visible",
                self.root.get("instances").and_then(Json::as_array),
            ),
            (
                "hidden",
                self.root
                    .get("hidden_scope")
                    .and_then(|h| h.get("records"))
                    .and_then(Json::as_array),
            ),
        ] {
            let Some(rows) = rows_opt else {
                return false;
            };
            for row in rows {
                let Some(fam) = row.get("family").and_then(Json::as_str) else {
                    return false;
                };
                let Some(st) = row.get("state").and_then(Json::as_str) else {
                    return false;
                };
                *counts.entry((scope, fam, st)).or_default() += 1;
            }
        }
        for (i, obj) in families.iter().enumerate() {
            let fpath = format!("{path}[{i}]");
            let Json::Object(fields) = obj else {
                return false;
            };
            if fields.len() != 16 {
                return false;
            }
            let (Some(fam), Some(scope)) = (
                obj.get("family").and_then(Json::as_str),
                obj.get("scope").and_then(Json::as_str),
            ) else {
                return false;
            };
            if !matches!(fam, "tcc_footing" | "aisc_footing")
                || !matches!(scope, "visible" | "hidden")
            {
                return false;
            }
            let want_i = counts.get(&(scope, fam, "i")).copied().unwrap_or(0);
            let want_iii = counts.get(&(scope, fam, "iii")).copied().unwrap_or(0);
            let want_totals = want_i + want_iii;
            let (
                Some(totals),
                Some(foot_exact),
                Some(distinct),
                Some(dfe),
                Some(ro_acc),
                Some(ind),
            ) = (
                obj.get("totals").and_then(canonical_u64_num),
                obj.get("foot_exact").and_then(canonical_u64_num),
                obj.get("distinct").and_then(canonical_u64_num),
                obj.get("distinct_foot_exact").and_then(canonical_u64_num),
                obj.get("rounded_once_accepts").and_then(canonical_u64_num),
                obj.get("indeterminate").and_then(canonical_u64_num),
            )
            else {
                return false;
            };
            if totals != want_totals {
                self.flag(&format!("{fpath}.totals"), "count_mismatch", fam);
            }
            if foot_exact != want_i {
                self.flag(&format!("{fpath}.foot_exact"), "count_mismatch", fam);
            }
            if distinct > want_totals {
                self.flag(&format!("{fpath}.distinct"), "count_mismatch", fam);
            }
            if dfe > distinct || dfe > want_i {
                self.flag(
                    &format!("{fpath}.distinct_foot_exact"),
                    "count_mismatch",
                    fam,
                );
            }
            if ro_acc > distinct {
                self.flag(
                    &format!("{fpath}.rounded_once_accepts"),
                    "count_mismatch",
                    fam,
                );
            }
            if ind > distinct {
                self.flag(&format!("{fpath}.indeterminate"), "count_mismatch", fam);
            }
            let Some(Json::Number(exp_s)) = obj.get("expected_rounded_once") else {
                return false;
            };
            let Ok(exp) = exp_s.parse::<f64>() else {
                return false;
            };
            if !exp.is_finite() || exp < 0.0 || exp > distinct as f64 + 1e-3 {
                self.flag(
                    &format!("{fpath}.expected_rounded_once"),
                    "count_mismatch",
                    fam,
                );
            }
            match (distinct, obj.get("expected_rate")) {
                (0, Some(Json::Null)) => {}
                (n, Some(Json::Number(rs))) if n > 0 => {
                    let Ok(rate) = rs.parse::<f64>() else {
                        return false;
                    };
                    let implied = exp / n as f64;
                    if !rate.is_finite()
                        || !(0.0..=1.0).contains(&rate)
                        || (rate - implied).abs() > 0.002
                    {
                        self.flag(&format!("{fpath}.expected_rate"), "count_mismatch", fam);
                    }
                }
                _ => return false,
            }
            for ln_key in [
                "ln_upper_tail",
                "ln_lower_tail",
                "ln_component_sum_error_tail",
                "ln_rounded_once_error_tail",
            ] {
                match obj.get(ln_key) {
                    Some(Json::Null) => {}
                    Some(Json::Number(s)) => {
                        let Ok(v) = s.parse::<f64>() else {
                            return false;
                        };
                        if !v.is_finite() || v > 1e-9 {
                            self.flag(&format!("{fpath}.{ln_key}"), "count_mismatch", fam);
                        }
                    }
                    _ => return false,
                }
            }
            if !non_empty_str(obj, "discovered") {
                return false;
            }
        }
        true
    }

    fn check_unit_discovery_field(
        &mut self,
        ud: &Json,
        key: &str,
        field: &Json,
        path: &str,
    ) -> bool {
        if !non_empty_str(ud, "report_only") {
            return false;
        }
        let (Some(pairs), Some(Json::Object(fits_fields)), Some(finding_str)) = (
            ud.get("pairs").and_then(canonical_u64_num),
            ud.get("fits"),
            ud.get("finding").and_then(Json::as_str),
        ) else {
            return false;
        };
        if fits_fields.len() != 2 {
            return false;
        }
        let (Some(kt), Some(mlb)) = (
            ud.get("fits")
                .and_then(|f| f.get("kt"))
                .and_then(canonical_u64_num),
            ud.get("fits")
                .and_then(|f| f.get("Mlb"))
                .and_then(canonical_u64_num),
        ) else {
            return false;
        };
        let expected_finding = if pairs == 0 {
            "no_fit"
        } else if kt == pairs && mlb == pairs {
            "ambiguous"
        } else if kt == pairs {
            "kt"
        } else if mlb == pairs {
            "Mlb"
        } else {
            "no_fit"
        };
        match key {
            "pairs" => {
                if canonical_u64_num(field) != Some(pairs) || kt > pairs || mlb > pairs {
                    self.flag(path, "count_mismatch", "");
                } else if finding_str != expected_finding {
                    self.flag(path, "count_mismatch", expected_finding);
                }
                true
            }
            "fits" => {
                if kt > pairs {
                    self.flag(&format!("{path}.kt"), "count_mismatch", "");
                }
                if mlb > pairs {
                    self.flag(&format!("{path}.Mlb"), "count_mismatch", "");
                }
                true
            }
            _ => false,
        }
    }

    fn check_published_cutoff_row_meta(&self, row: &Json, field: &Json) -> bool {
        canonical_u64_num(field).is_some_and(|n| n > 0)
            && ["id", "document", "table", "evidence", "unit", "state"]
                .into_iter()
                .all(|k| non_empty_str(row, k))
    }

    fn check_transcriptions_count(
        &mut self,
        tr: &Json,
        key: &str,
        field: &Json,
        path: &str,
    ) -> bool {
        if !non_empty_str(tr, "report_only")
            || !non_empty_str(tr, "registry")
            || !tr
                .get("accepted_digest")
                .and_then(Json::as_str)
                .is_some_and(valid_digest)
        {
            return false;
        }
        let (Some(entries), Some(accepted), Some(single)) = (
            tr.get("entries").and_then(canonical_u64_num),
            tr.get("accepted").and_then(canonical_u64_num),
            tr.get("single_reader").and_then(Json::as_array),
        ) else {
            return false;
        };
        let min_entries = accepted
            .saturating_mul(2)
            .saturating_add(single.len() as u64);
        match key {
            "entries" => {
                if canonical_u64_num(field) != Some(entries) || entries < min_entries {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            "accepted" => {
                if canonical_u64_num(field) != Some(accepted) || entries < min_entries {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            _ => false,
        }
    }

    fn check_transcriptions_discovery(
        &mut self,
        disc: &Json,
        key: &str,
        field: &Json,
        path: &str,
    ) -> bool {
        let Some(docs) = disc.get("documents").and_then(Json::as_array) else {
            return false;
        };
        let Some(expected_assignments) = u32::try_from(docs.len())
            .ok()
            .and_then(|n| 4_u64.checked_pow(n))
        else {
            return false;
        };
        match key {
            "assignments" => {
                let Some(got) = canonical_u64_num(field) else {
                    return false;
                };
                if got != expected_assignments {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            "fits" => {
                let Json::Object(fields) = field else {
                    return false;
                };
                if fields.len() != 3 {
                    return false;
                }
                let (Some(proper), Some(points), Some(empty)) = (
                    field.get("proper").and_then(canonical_u64_num),
                    field.get("points").and_then(canonical_u64_num),
                    field.get("empty").and_then(canonical_u64_num),
                ) else {
                    return false;
                };
                let sum = proper.saturating_add(points).saturating_add(empty);
                if sum != expected_assignments {
                    self.flag(path, "count_mismatch", "");
                }
                true
            }
            _ => false,
        }
    }

    fn check_reserve_reading_field(
        &mut self,
        reading: &Json,
        sub_tail: &str,
        parent: &Json,
        key: &str,
        field: &Json,
        path: &str,
    ) -> bool {
        if sub_tail == ".document" && matches!(key, "bytes" | "pages") {
            return canonical_u64_num(field).is_some_and(|n| n > 0)
                && non_empty_str(parent, "file")
                && parent
                    .get("sha256")
                    .and_then(Json::as_str)
                    .is_some_and(valid_digest);
        }
        if sub_tail == ".source" && key == "page" {
            let Some(page) = canonical_u64_num(field).filter(|&p| p > 0) else {
                return false;
            };
            let (Some(doc_name), Some(sha), Some(locator), Some(doc_entry)) = (
                parent.get("doc").and_then(Json::as_str),
                parent.get("sha256").and_then(Json::as_str),
                parent.get("locator").and_then(Json::as_str),
                reading.get("document"),
            ) else {
                return false;
            };
            if doc_entry.get("file").and_then(Json::as_str) != Some(doc_name) {
                return false;
            }
            let max_pages = doc_entry
                .get("pages")
                .and_then(canonical_u64_num)
                .unwrap_or(0);
            let doc_sha = doc_entry
                .get("sha256")
                .and_then(Json::as_str)
                .unwrap_or_default();
            if !sha.eq_ignore_ascii_case(doc_sha) {
                self.flag(
                    &format!("{}.sha256", path.trim_end_matches(".page")),
                    "source_digest_mismatch",
                    doc_name,
                );
            }
            let prefix = format!("{doc_name}:p{page}:");
            if page > max_pages || !locator.starts_with(&prefix) {
                self.flag(path, "invalid_source_locator", locator);
            }
            return true;
        }
        if let Some(slot) = sub_tail.strip_prefix(".source.admitted_value.")
            && key == "scale"
            && matches!(slot, "value" | "lo" | "hi" | "upper" | "lower")
            && let Some(src_obj) = reading.get("source")
        {
            return self.check_admitted_decimal_scale(src_obj, slot, parent, field, path);
        }
        false
    }

    fn check_reserve_replacement_field(
        &mut self,
        rel_parent: &str,
        parent: &Json,
        key: &str,
        field: &Json,
        path: &str,
    ) -> bool {
        if let Some(claims_rest) = rel_parent.strip_prefix("reserve_replacement.claims[")
            && let Some((c_idx_s, c_tail)) = claims_rest.split_once(']')
            && is_canonical_index(c_idx_s)
        {
            let Ok(c_idx) = c_idx_s.parse::<usize>() else {
                return false;
            };
            let Some(claim_obj) = self
                .root
                .get("reserve_replacement")
                .and_then(|r| r.get("claims"))
                .and_then(Json::as_array)
                .and_then(|arr| arr.get(c_idx))
            else {
                return false;
            };
            if c_tail == ".derived.value" && matches!(key, "start_year" | "end_year") {
                let (Some(start), Some(end)) = (
                    parent.get("start_year").and_then(canonical_u64_num),
                    parent.get("end_year").and_then(canonical_u64_num),
                ) else {
                    return false;
                };
                return start <= end
                    && (1900..=2100).contains(&start)
                    && (1900..=2100).contains(&end);
            }
            if let Some(sub) = c_tail.strip_prefix(".derived.value.headline.reading")
                && let Some(reading) = claim_obj
                    .get("derived")
                    .and_then(|d| d.get("value"))
                    .and_then(|v| v.get("headline"))
                    .and_then(|h| h.get("reading"))
            {
                return self.check_reserve_reading_field(reading, sub, parent, key, field, path);
            }
            if let Some(after_in) = c_tail.strip_prefix(".inputs[")
                && let Some((in_idx_s, in_tail)) = after_in.split_once(']')
                && is_canonical_index(in_idx_s)
                && let Some(sub) = in_tail.strip_prefix(".reading")
                && let Ok(in_idx) = in_idx_s.parse::<usize>()
                && let Some(reading) = claim_obj
                    .get("inputs")
                    .and_then(Json::as_array)
                    .and_then(|arr| arr.get(in_idx))
                    .and_then(|inp| inp.get("reading"))
            {
                return self.check_reserve_reading_field(reading, sub, parent, key, field, path);
            }
            return false;
        }
        let Some(rest) = rel_parent.strip_prefix("reserve_replacement.checks.") else {
            return false;
        };
        if let Some(idx) = rest
            .strip_prefix("geo_decks[")
            .and_then(|s| s.strip_suffix(']'))
            && is_canonical_index(idx)
            && key == "year"
        {
            return canonical_u64_num(field).is_some_and(|y| (1900..=2100).contains(&y))
                && non_empty_str(parent, "definition")
                && non_empty_str(parent, "gold_usd_per_oz")
                && non_empty_str(parent, "copper_usd_per_lb");
        }
        if let Some(idx) = rest
            .strip_prefix("rules[")
            .and_then(|s| s.strip_suffix(']'))
            && is_canonical_index(idx)
            && key == "window_years"
        {
            let Some(win) = canonical_u64_num(field).filter(|&w| w > 0 && w <= 50) else {
                return false;
            };
            let Some(def) = parent.get("definition").and_then(Json::as_str) else {
                return false;
            };
            if let Some(series_list) = self
                .root
                .get("reserve_replacement")
                .and_then(|r| r.get("checks"))
                .and_then(|c| c.get("series"))
                .and_then(Json::as_array)
            {
                for s in series_list {
                    if let Some(sel) = s.get("selection")
                        && sel.get("definition").and_then(Json::as_str) == Some(def)
                        && let Some(yrs) = sel.get("years").and_then(Json::as_array)
                        && yrs.len() as u64 != win
                    {
                        self.flag(path, "count_mismatch", def);
                    }
                }
            }
            return true;
        }
        let Some(after_series) = rest.strip_prefix("series[") else {
            return false;
        };
        let Some((s_idx_s, tail)) = after_series.split_once(']') else {
            return false;
        };
        if !is_canonical_index(s_idx_s) {
            return false;
        }
        let Ok(s_idx) = s_idx_s.parse::<usize>() else {
            return false;
        };
        let series_obj = self
            .root
            .get("reserve_replacement")
            .and_then(|r| r.get("checks"))
            .and_then(|c| c.get("series"))
            .and_then(Json::as_array)
            .and_then(|arr| arr.get(s_idx));
        let Some(series_obj) = series_obj else {
            return false;
        };
        if let Some(d_idx) = tail
            .strip_prefix(".documents[")
            .and_then(|s| s.strip_suffix(']'))
            && is_canonical_index(d_idx)
            && matches!(key, "bytes" | "pages")
        {
            return canonical_u64_num(field).is_some_and(|n| n > 0)
                && non_empty_str(parent, "file")
                && parent
                    .get("sha256")
                    .and_then(Json::as_str)
                    .is_some_and(valid_digest);
        }
        if tail == ".selection" && matches!(key, "start_year" | "end_year") {
            let (Some(start), Some(end), Some(yrs)) = (
                parent.get("start_year").and_then(canonical_u64_num),
                parent.get("end_year").and_then(canonical_u64_num),
                parent.get("years").and_then(Json::as_array),
            ) else {
                return false;
            };
            if start > end || !(1900..=2100).contains(&start) || !(1900..=2100).contains(&end) {
                return false;
            }
            if end - start + 1 != yrs.len() as u64 {
                self.flag(path, "count_mismatch", "");
            }
            return true;
        }
        if let Some(y_idx_s) = tail
            .strip_prefix(".selection.years[")
            .and_then(|s| s.strip_suffix(']'))
            && is_canonical_index(y_idx_s)
            && key == "year"
        {
            let Ok(y_idx) = y_idx_s.parse::<u64>() else {
                return false;
            };
            let Some(got) = canonical_u64_num(field) else {
                return false;
            };
            let Some(start) = series_obj
                .get("selection")
                .and_then(|s| s.get("start_year"))
                .and_then(canonical_u64_num)
            else {
                return false;
            };
            if got != start.saturating_add(y_idx) {
                self.flag(path, "count_mismatch", "");
            }
            return true;
        }
        if let Some(e_idx) = tail
            .strip_prefix(".evidence[")
            .and_then(|s| s.strip_suffix(']'))
            && is_canonical_index(e_idx)
            && key == "page"
        {
            let Some(page) = canonical_u64_num(field).filter(|&p| p > 0) else {
                return false;
            };
            let (Some(doc_name), Some(sha), Some(locator)) = (
                parent.get("doc").and_then(Json::as_str),
                parent.get("sha256").and_then(Json::as_str),
                parent.get("locator").and_then(Json::as_str),
            ) else {
                return false;
            };
            let doc_entry = series_obj
                .get("documents")
                .and_then(Json::as_array)
                .and_then(|docs| {
                    docs.iter()
                        .find(|d| d.get("file").and_then(Json::as_str) == Some(doc_name))
                });
            let Some(doc_entry) = doc_entry else {
                return false;
            };
            let max_pages = doc_entry
                .get("pages")
                .and_then(canonical_u64_num)
                .unwrap_or(0);
            let doc_sha = doc_entry
                .get("sha256")
                .and_then(Json::as_str)
                .unwrap_or_default();
            if !sha.eq_ignore_ascii_case(doc_sha) {
                self.flag(
                    &format!("{}.sha256", path.trim_end_matches(".page")),
                    "source_digest_mismatch",
                    doc_name,
                );
            }
            let prefix = format!("{doc_name}:p{page}:");
            if page > max_pages || !locator.starts_with(&prefix) {
                self.flag(path, "invalid_source_locator", locator);
            }
            return true;
        }
        if let Some(e_idx_s) = tail
            .strip_prefix(".evidence[")
            .and_then(|s| s.strip_suffix("].admitted_value.value"))
            && is_canonical_index(e_idx_s)
            && key == "scale"
        {
            let Ok(e_idx) = e_idx_s.parse::<usize>() else {
                return false;
            };
            let Some(scale_u64) = canonical_u64_num(field).filter(|&s| s <= 18) else {
                return false;
            };
            let Ok(scale) = u32::try_from(scale_u64) else {
                return false;
            };
            let Some(mantissa_s) = parent.get("mantissa").and_then(Json::as_str) else {
                return false;
            };
            let Ok(mantissa) = mantissa_s.parse::<i128>() else {
                return false;
            };
            let Some(ev_obj) = series_obj
                .get("evidence")
                .and_then(Json::as_array)
                .and_then(|arr| arr.get(e_idx))
            else {
                return false;
            };
            let Some(token) = ev_obj.get("token").and_then(Json::as_str) else {
                return false;
            };
            match parse_decimal_exact(token) {
                Some((tm, ts)) if decimals_equal(tm, ts, mantissa, scale) => {}
                _ => self.flag(path, "invalid_cited_value", token),
            }
            return true;
        }
        if tail == ".rule" && key == "window_years" {
            let Some(win) = canonical_u64_num(field).filter(|&w| w > 0 && w <= 50) else {
                return false;
            };
            if let Some(yrs) = series_obj
                .get("selection")
                .and_then(|s| s.get("years"))
                .and_then(Json::as_array)
                && yrs.len() as u64 != win
            {
                self.flag(path, "count_mismatch", "");
            }
            return true;
        }
        if let Some(after_y) = tail.strip_prefix(".years[")
            && let Some((y_idx_s, y_tail)) = after_y.split_once(']')
            && is_canonical_index(y_idx_s)
            && let Ok(y_idx) = y_idx_s.parse::<usize>()
            && let Some(year_obj) = series_obj
                .get("years")
                .and_then(Json::as_array)
                .and_then(|arr| arr.get(y_idx))
        {
            if y_tail.is_empty() && key == "year" {
                let Some(got) = canonical_u64_num(field) else {
                    return false;
                };
                let Some(start) = series_obj
                    .get("selection")
                    .and_then(|s| s.get("start_year"))
                    .and_then(canonical_u64_num)
                else {
                    return false;
                };
                if got != start.saturating_add(y_idx as u64) {
                    self.flag(path, "count_mismatch", "");
                }
                return true;
            }
            if y_tail == ".geo_deck" && key == "year" {
                return canonical_u64_num(field).is_some_and(|y| (1900..=2100).contains(&y))
                    && non_empty_str(parent, "definition")
                    && non_empty_str(parent, "gold_usd_per_oz")
                    && non_empty_str(parent, "copper_usd_per_lb");
            }
            for rk in ["net_change", "depletion"] {
                let prefix = format!(".{rk}");
                if let Some(sub) = y_tail.strip_prefix(&prefix)
                    && let Some(reading) = year_obj.get(rk)
                {
                    return self
                        .check_reserve_reading_field(reading, sub, parent, key, field, path);
                }
            }
            return false;
        }
        for rk in ["net_change", "depletion"] {
            let prefix = format!(".aggregate.{rk}");
            if let Some(sub) = tail.strip_prefix(&prefix)
                && let Some(reading) = series_obj.get("aggregate").and_then(|a| a.get(rk))
            {
                return self.check_reserve_reading_field(reading, sub, parent, key, field, path);
            }
        }
        if let Some(sub) = tail.strip_prefix(".headline.reading")
            && let Some(reading) = series_obj.get("headline").and_then(|h| h.get("reading"))
        {
            return self.check_reserve_reading_field(reading, sub, parent, key, field, path);
        }
        false
    }

    /// Return `true` when `reason` contains only verified structured locator/quarter/cell tokens
    /// rather than free-form unexplained prose digits.
    pub(super) fn is_verified_prose_reason(
        &self,
        parent: &Json,
        parent_path: &str,
        text: &str,
    ) -> bool {
        let rel = rel_path(parent_path);
        if let Some(idx) = rel
            .strip_prefix("waterfall.pairs[")
            .and_then(|s| s.strip_suffix(']'))
            && is_canonical_index(idx)
        {
            return self.is_verified_waterfall_reason(parent, text);
        }
        if let Some(idx) = rel
            .strip_prefix("reserve_replacement.checks.series[")
            .and_then(|s| s.strip_suffix(']'))
            && is_canonical_index(idx)
        {
            return is_verified_rr_series_reason(parent, text);
        }
        if let Some(idx) = rel
            .strip_prefix("identity_ledger.refused[")
            .and_then(|s| s.strip_suffix(']'))
            && is_canonical_index(idx)
        {
            return is_verified_ledger_refused_reason(parent, text);
        }
        false
    }

    fn is_verified_waterfall_reason(&self, pair: &Json, text: &str) -> bool {
        let kind = pair.get("kind").and_then(Json::as_str).unwrap_or_default();
        if !matches!(kind, "refused" | "additive_fallback") {
            return false;
        }
        if kind == "refused" && parse_share_mismatch_reason(text).is_some() {
            return pair
                .get("refusal")
                .and_then(|r| r.get("code"))
                .and_then(Json::as_str)
                == Some("FMINE-REF-105");
        }
        let (_, quarters) = self.source_kinds_and_quarters();
        let known_quarters: BTreeSet<&str> = quarters.values().copied().collect();
        let from_q = pair.get("from").and_then(Json::as_str);
        let to_q = pair.get("to").and_then(Json::as_str);

        // AISC operand refusals embed a full locator, including spaces in names like "Q2 2030".
        // Require the same Claim in the pair and in the cited failing identity before tokenizing.
        if kind == "refused" && text.contains("operand_state_") && !text.contains(" anchored ") {
            return verified_aisc_operand(self.root, pair, text).is_some();
        }

        // Strip strictly validated `period 0` / `period 1` recovery labels before tokenizing.
        let cleaned = text
            .replace(
                "period 0 recovery not published:",
                "period recovery not published:",
            )
            .replace(
                "period 1 recovery not published:",
                "period recovery not published:",
            );
        for raw_tok in cleaned.split_whitespace() {
            let tok = raw_tok
                .trim_matches(|c: char| matches!(c, '(' | ')' | ';' | ',' | '`' | '.' | '\''));
            if !tok.chars().any(char::is_numeric) {
                continue;
            }
            if !contains_unexplained_digit(tok) {
                continue;
            }
            if is_quarter_code(tok)
                && (Some(tok) == from_q || Some(tok) == to_q || known_quarters.contains(tok))
            {
                continue;
            }
            if let Some((head, _sheet, cell)) = split_workbook_locator(tok)
                && valid_a1(cell)
                && (self.sources.contains_key(head) || known_quarters.contains(head))
            {
                continue;
            }
            return false;
        }
        true
    }
}

fn verified_aisc_operand<'a>(root: &'a Json, pair: &Json, text: &str) -> Option<&'a Json> {
    let code = fmine_evidence::RefusalCode::NonIdentifiableAttribution104;
    let refusal = pair.get("refusal")?;
    let (state, detail) = text
        .strip_prefix(code.spec().summary)?
        .strip_prefix(": operand_state_")?
        .split_once(": ")?;
    let (at, family) = detail.rsplit_once(" in ")?;
    if refusal.get("code")?.as_str()? != code.as_str()
        || refusal.get("what")?.as_str()? != text
        || !matches!(state, "iii" | "v")
        || !crate::aisc::IdentityFamily::ALL
            .iter()
            .any(|f| f.as_str() == family)
    {
        return None;
    }
    let subject = pair.get("subject")?.as_str()?;
    let periods = [pair.get("from")?, pair.get("to")?];
    let input = pair.get("inputs")?.as_array()?.iter().find(|input| {
        input.get("at").and_then(Json::as_str) == Some(at)
            && input.get("subject").and_then(Json::as_str) == Some(subject)
            && input.get("period").is_some_and(|p| periods.contains(&p))
    })?;
    let id = input.get("claim_id")?.as_str()?;
    let sha = input.get("sha256")?.as_str()?;
    root.get("instances")?.as_array()?.iter().find(|row| {
        row.get("state").and_then(Json::as_str) == Some(state)
            && row.get("family").and_then(Json::as_str) == Some(family)
            && row
                .get("cited")
                .and_then(|c| c.get("operands"))
                .and_then(Json::as_array)
                .is_some_and(|ops| {
                    ops.iter().any(|op| {
                        op.get("at").and_then(Json::as_str) == Some(at)
                            && op.get("claim_id").and_then(Json::as_str) == Some(id)
                            && op.get("sha256").and_then(Json::as_str) == Some(sha)
                    })
                })
    })
}

fn is_verified_rr_series_reason(series: &Json, text: &str) -> bool {
    let Some(rest) = text.strip_prefix("no agreed reading for ") else {
        return false;
    };
    let Some((doc, quantity)) = rest.split_once('/') else {
        return false;
    };
    if doc.is_empty() || quantity.is_empty() || quantity.chars().any(char::is_whitespace) {
        return false;
    }
    let known_doc = series
        .get("documents")
        .and_then(Json::as_array)
        .is_some_and(|docs| {
            docs.iter()
                .any(|d| d.get("file").and_then(Json::as_str) == Some(doc))
        });
    if !known_doc {
        return false;
    }
    let Some(sel) = series.get("selection") else {
        return false;
    };
    let in_years = sel
        .get("years")
        .and_then(Json::as_array)
        .is_some_and(|yrs| {
            yrs.iter().any(|y| {
                y.get("net_change").and_then(Json::as_str) == Some(quantity)
                    || y.get("depletion").and_then(Json::as_str) == Some(quantity)
            })
        });
    let in_agg = sel.get("aggregate").is_some_and(|a| {
        a.get("net_change").and_then(Json::as_str) == Some(quantity)
            || a.get("depletion").and_then(Json::as_str) == Some(quantity)
    });
    let in_head = sel
        .get("headline")
        .is_some_and(|h| h.get("quantity").and_then(Json::as_str) == Some(quantity));
    in_years || in_agg || in_head
}

fn is_verified_ledger_refused_reason(group: &Json, text: &str) -> bool {
    let code = group
        .get("reason_code")
        .and_then(Json::as_str)
        .unwrap_or_default();
    let expected_prefix = match code {
        "general_format_non_integer" => "general format with non-integer stored value: ",
        "unsupported_number_format" => "unsupported number format: ",
        _ => return false,
    };
    let Some(rest) = text.strip_prefix(expected_prefix) else {
        return false;
    };
    let Some((cell, fmt_tail)) = rest.split_once(" (") else {
        return false;
    };
    let Some(fmt_code) = fmt_tail.strip_suffix(')') else {
        return false;
    };
    valid_a1(cell) && !fmt_code.is_empty() && !contains_unexplained_digit(fmt_code)
}
