//! DESIGN (BD-329.S1). Recount the reported identity populations before validating descriptive
//! statistics. Only the two versioned assurance sections may derive statistics from report counts.

use super::{Audit, child_path};
use crate::STATE_CODES;
use crate::aisc::IdentityFamily;
use crate::citation::split_workbook_locator;
use crate::consistency::{ConsistencyFamily, FamilyCounts, sequence_pointer, within_vintage_json};
use crate::mine_ledger::Family as MineFamily;
use fmine_io::omf::json::{self, Json};
use fmine_units::ExactQty;
use std::collections::BTreeMap;

fn state(row: &Json) -> Option<&'static str> {
    let value = row.get("state")?.as_str()?;
    STATE_CODES.into_iter().find(|code| *code == value)
}

impl<'a> Audit<'a> {
    fn section(&self, section: &str) -> Option<&'a Json> {
        section.split('.').try_fold(self.root, Json::get)
    }

    pub(super) fn is_checked_consistency_statistics(&self, path: &str) -> bool {
        let path = path
            .strip_prefix("$.payload.")
            .or_else(|| path.strip_prefix("$."));
        let Some(section) = path.and_then(|path| path.strip_suffix(".within_vintage")) else {
            return false;
        };
        let schema = match section {
            IdentityFamily::SECTION => IdentityFamily::CITED_SCHEMA,
            MineFamily::SECTION => MineFamily::CITED_SCHEMA,
            _ => return false,
        };
        self.section(section)
            .and_then(|report| report.get("schema"))
            .and_then(Json::as_str)
            == Some(schema)
    }

    pub(super) fn check_consistency(&mut self, root_path: &str) {
        self.check_consistency_projection::<IdentityFamily>(root_path);
        self.check_consistency_projection::<MineFamily>(root_path);
    }

    fn check_consistency_projection<F: ConsistencyFamily>(&mut self, root_path: &str) {
        let root = self.root;
        let Some(report) = self.section(F::SECTION) else {
            return;
        };
        if report.get("schema").and_then(Json::as_str) != Some(F::CITED_SCHEMA) {
            return;
        }
        let path = format!("{root_path}.{}", F::SECTION);
        let family = |row: &Json| {
            let name = row.get("family")?.as_str()?;
            F::ALL
                .iter()
                .copied()
                .find(|family| family.as_str() == name)
        };
        let mut all_files = FamilyCounts::new();
        let mut remaining = BTreeMap::new();
        let Some(records) = self.section(F::ALL_ROWS).and_then(Json::as_array) else {
            self.flag(
                &format!("{root_path}.{}", F::ALL_ROWS),
                "missing_consistency_records",
                "",
            );
            return;
        };
        for (i, row) in records.iter().enumerate() {
            let at = row.get("at").and_then(Json::as_str).unwrap_or_default();
            let row_path = format!("{root_path}.{}[{i}]", F::ALL_ROWS);
            let _ = self.source(at, &format!("{row_path}.at"));
            let (Some(family), Some(state)) = (family(row), state(row)) else {
                self.flag(&row_path, "invalid_consistency_record", at);
                return;
            };
            *all_files.entry((family, state)).or_default() += 1;
            *remaining.entry((family, at, state)).or_insert(0_usize) += 1;
        }
        let Some(histories) = report.get("transitions").and_then(Json::as_array) else {
            self.flag(
                &format!("{path}.transitions"),
                "missing_consistency_histories",
                "",
            );
            return;
        };
        let mut first_registered = FamilyCounts::new();
        let releases: BTreeMap<_, _> = root
            .get("sources")
            .and_then(Json::as_array)
            .unwrap_or_default()
            .iter()
            .filter_map(|row| Some((row.get("file")?.as_str()?, row.get("quarter")?.as_str()?)))
            .collect();
        for (i, history) in histories.iter().enumerate() {
            let row_path = format!("{path}.transitions[{i}]");
            let Some(family) = family(history) else {
                self.flag(
                    &format!("{row_path}.family"),
                    "invalid_consistency_family",
                    "",
                );
                return;
            };
            let Some(sequence) = history
                .get("sequence")
                .and_then(Json::as_array)
                .filter(|sequence| !sequence.is_empty())
            else {
                self.flag(
                    &format!("{row_path}.sequence"),
                    "missing_consistency_sequence",
                    "",
                );
                return;
            };
            let mut previous = "";
            for (j, row) in sequence.iter().enumerate() {
                let at = row.get("at").and_then(Json::as_str).unwrap_or_default();
                let release = row
                    .get("release")
                    .and_then(Json::as_str)
                    .unwrap_or_default();
                let member_path = format!("{row_path}.sequence[{j}]");
                let source = self.source(at, &format!("{member_path}.at"));
                if source.is_none() || row.get("sha256").and_then(Json::as_str) != source {
                    self.flag(
                        &format!("{member_path}.sha256"),
                        "consistency_source_mismatch",
                        at,
                    );
                }
                let declared =
                    split_workbook_locator(at).and_then(|(file, _, _)| releases.get(file).copied());
                if declared != Some(release) || previous > release {
                    self.flag(
                        &format!("{member_path}.release"),
                        "invalid_consistency_release",
                        at,
                    );
                }
                previous = release;
                match state(row).and_then(|code| remaining.get_mut(&(family, at, code))) {
                    Some(count) if *count > 0 => *count -= 1,
                    _ => self.flag(&member_path, "invalid_consistency_appearance", at),
                }
            }
            let Some(ambiguous) = history.get("ambiguous_vintages").and_then(Json::as_array) else {
                self.flag(
                    &format!("{row_path}.ambiguous_vintages"),
                    "missing_consistency_ambiguities",
                    "",
                );
                return;
            };
            let first = &sequence[0];
            let release = first
                .get("release")
                .and_then(Json::as_str)
                .unwrap_or_default();
            if ambiguous
                .iter()
                .any(|v| v.as_str().is_none_or(str::is_empty))
            {
                self.flag(
                    &format!("{row_path}.ambiguous_vintages"),
                    "invalid_consistency_ambiguities",
                    "",
                );
            }
            let expected = if ambiguous
                .iter()
                .all(|v| v.as_str().is_some_and(|v| v > release))
            {
                if let Some(code) = state(first) {
                    *first_registered.entry((family, code)).or_default() += 1;
                }
                first
            } else {
                &Json::Null
            };
            self.compare_consistency(
                expected,
                history.get("first_registered"),
                &format!("{row_path}.first_registered"),
            );
            self.check_steps(history, sequence.len(), &row_path);
        }
        let expected = within_vintage_json(&first_registered, &all_files, true);
        let statistics_path = format!("{path}.within_vintage");
        match json::parse(expected.as_bytes()) {
            Ok(expected) => {
                self.compare_consistency(&expected, report.get("within_vintage"), &statistics_path)
            }
            Err(_) => self.flag(&statistics_path, "invalid_consistency_calculation", ""),
        }
    }

    fn check_steps(&mut self, history: &Json, size: usize, path: &str) {
        let Some(steps) = history
            .get("steps")
            .and_then(Json::as_array)
            .filter(|steps| steps.len() == (size - 1).max(1))
        else {
            self.flag(&format!("{path}.steps"), "invalid_consistency_steps", "");
            return;
        };
        for (i, step) in steps.iter().enumerate() {
            for (key, index) in [("from", i), ("to", (i + 1).min(size - 1))] {
                let expected = sequence_pointer(index);
                if step.get(key).and_then(Json::as_str) != Some(expected.as_str()) {
                    self.flag(
                        &format!("{path}.steps[{i}].{key}"),
                        "invalid_consistency_reference",
                        &expected,
                    );
                }
            }
        }
    }

    fn compare_consistency(&mut self, expected: &Json, given: Option<&Json>, path: &str) {
        match (expected, given) {
            (Json::Object(want), Some(given @ Json::Object(got))) => {
                for (key, value) in want {
                    self.compare_consistency(value, given.get(key), &child_path(path, key));
                }
                for (key, _) in got {
                    if expected.get(key).is_none() {
                        self.flag(
                            &child_path(path, key),
                            "consistency_projection_mismatch",
                            "",
                        );
                    }
                }
            }
            (Json::Array(want), Some(Json::Array(got))) if want.len() == got.len() => {
                for (i, (want, got)) in want.iter().zip(got).enumerate() {
                    self.compare_consistency(want, Some(got), &format!("{path}[{i}]"));
                }
            }
            (_, given) if given == Some(expected) => {}
            (Json::Number(want), Some(Json::Number(got)))
                if [".rate.v", ".cp95[0].v", ".cp95[1].v"]
                    .iter()
                    .any(|end| path.ends_with(end))
                    && ExactQty::from_decimal_str(want)
                        .ok()
                        .zip(ExactQty::from_decimal_str(got).ok())
                        .is_some_and(|(want, got)| want == got) => {}
            _ => self.flag(path, "consistency_projection_mismatch", ""),
        }
    }
}
