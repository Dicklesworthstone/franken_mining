//! Determinism: Exact
//!
//! Recovery-led GATE-DATA-03 metallurgical-balance and sampler-record quarantine importer
//! (`BD-336` / `bd-chwo`, plan §34.4, §37.3, §32.1).
//!
//! Every file in the five recovery-led families (`met_balance_month_v1`, `met_sampler_record_v1`,
//! `met_assay_record_v1`, `met_shipment_v1`, `met_feed_tag_v1`) lands read-only in `FMT-CAS-1`
//! (`CasStore`, root-last) via [`crate::quarantine::import_csv_through_quarantine`].
//!
//! Invariants enforced at the import boundary:
//! - Zero `UNREGISTERED` columns are admitted for parity: dropping a dialect row or introducing an
//!   undeclared column refuses with `FMINE-REF-107`.
//! - No personal column crosses the import boundary (`BD-292`, Zambia DPA 2021 s.70 `E514`):
//!   columns marked `pii_class = "personal_redact"` (or undeclared operator/analyst columns) are
//!   refused at import under [`PersonalColumnPolicy::Refuse`] (default), and never appear in any
//!   emitted record under [`PersonalColumnPolicy::Strip`].
//! - Raw tokens and printed decimal precision are retained verbatim without guessing or rounding.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use fmine_core::hash::Digest32;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_object::store::CasStore;
use fmine_registry::RegistryCatalog;

use crate::dialects::{IoDialectRegistry, PiiClass, ResolvedColumn, ResolvedUnit};
use crate::quarantine::{ImportReport, SourceStore, import_csv_through_quarantine};

/// The five recovery-led GATE-DATA-03 CSV file families (`BD-336` / `bd-chwo`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RecoveryLedFamily {
    MetBalanceMonth,
    SamplerRecord,
    AssayRecord,
    Shipment,
    FeedTag,
}

impl RecoveryLedFamily {
    /// Registered dialect ID in `registries/io_dialects.toml`.
    #[must_use]
    pub const fn dialect_id(self) -> &'static str {
        match self {
            Self::MetBalanceMonth => "met_balance_month_v1",
            Self::SamplerRecord => "met_sampler_record_v1",
            Self::AssayRecord => "met_assay_record_v1",
            Self::Shipment => "met_shipment_v1",
            Self::FeedTag => "met_feed_tag_v1",
        }
    }

    /// Stable snake_case family label for structured NDJSON logs.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::MetBalanceMonth => "met_balance_month",
            Self::SamplerRecord => "sampler_record",
            Self::AssayRecord => "assay_record",
            Self::Shipment => "shipment",
            Self::FeedTag => "feed_tag",
        }
    }
}

/// How personal columns (`pii_class = "personal_redact"`) are handled at the import boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalColumnPolicy {
    /// Refuse the file immediately (`FMINE-REF-303`) whenever any personal column is present in
    /// the CSV header (default fail-closed site-boundary guard; Zambia DPA s.70 `E514`).
    Refuse,
    /// Exclude personal columns completely after quarantine redaction so zero personal bytes
    /// enter the parsed record tables.
    Strip,
}

/// One admitted row after quarantine, retaining exact raw cell tokens keyed by header name and
/// the resolved registered unit per column (personal columns are always omitted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedImportRow {
    pub row_index: usize,
    pub raw_cells: BTreeMap<String, String>,
}

/// Quarantine-verified recovery-led file import payload carrying CAS provenance, column units,
/// admitted raw-token rows, and structured per-file log serialization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryLedImportFile {
    pub family: RecoveryLedFamily,
    pub dialect_id: String,
    pub source_cas_root: Digest32,
    pub source_sha256: String,
    pub source_bytes: u64,
    /// Registered unit symbol per non-personal column (`"none"`, `"t"`, `"kt"`, `"wt_pct"`, etc.).
    pub column_units: BTreeMap<String, String>,
    pub admitted_rows: Vec<VerifiedImportRow>,
    pub rejected_count: usize,
    pub personal_columns_excluded: Vec<String>,
    pub report: ImportReport,
}

impl RecoveryLedImportFile {
    /// Renders one deterministic structured NDJSON log line (`BD-336` e2e log contract).
    #[must_use]
    pub fn to_log_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"event\":\"met_import_file\",\"family\":\"");
        out.push_str(self.family.label());
        out.push_str("\",\"dialect\":\"");
        push_json_escaped(&mut out, &self.dialect_id);
        out.push_str("\",\"digest\":\"");
        out.push_str(&self.source_sha256);
        out.push_str("\",\"cas_root\":\"");
        out.push_str(&self.source_cas_root.to_hex());
        let _ = write!(
            out,
            "\",\"rows\":{},\"rejections\":{},\"personal_excluded\":{}}}",
            self.admitted_rows.len(),
            self.rejected_count,
            self.personal_columns_excluded.len()
        );
        out
    }
}

/// Counts decimal digits after the decimal point in a raw numeric token (`"91.9"` -> `1`,
/// `"91.67"` -> `2`, `"92"` -> `0`). Refuses malformed tokens (`FMINE-REF-208`).
pub fn printed_decimal_precision(raw_token: &str) -> Result<u32, Refusal> {
    let trimmed = raw_token.trim().trim_end_matches('%').trim();
    if trimmed.is_empty() {
        return Err(Refusal::new(
            RefusalCode::SourceCellUnusable208,
            "empty numeric token has no printed precision",
        ));
    }
    let unsigned = trimmed
        .strip_prefix('+')
        .or_else(|| trimmed.strip_prefix('-'))
        .unwrap_or(trimmed);
    let mut parts = unsigned.split('.');
    let int_part = parts.next().unwrap_or("");
    let frac_part = parts.next();
    if parts.next().is_some() {
        return Err(Refusal::new(
            RefusalCode::SourceCellUnusable208,
            format!("multiple decimal points in token '{raw_token}'"),
        ));
    }
    if int_part.is_empty() && frac_part.is_none() {
        return Err(Refusal::new(
            RefusalCode::SourceCellUnusable208,
            format!("token '{raw_token}' contains no digits"),
        ));
    }
    if int_part.contains(',') {
        let mut groups = int_part.split(',');
        let first = groups.next().unwrap_or("");
        if first.is_empty()
            || first.len() > 3
            || !first.bytes().all(|b| b.is_ascii_digit())
            || !groups.all(|g| g.len() == 3 && g.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(Refusal::new(
                RefusalCode::SourceCellUnusable208,
                format!("malformed thousands grouping in token '{raw_token}'"),
            ));
        }
    } else if !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Refusal::new(
            RefusalCode::SourceCellUnusable208,
            format!("non-decimal numeric token '{raw_token}'"),
        ));
    }
    if let Some(frac) = frac_part {
        if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Refusal::new(
                RefusalCode::SourceCellUnusable208,
                format!("malformed fractional part in token '{raw_token}'"),
            ));
        }
        Ok(frac.len() as u32)
    } else {
        Ok(0)
    }
}

/// Imports one recovery-led CSV file through `FMT-CAS-1` quarantine and `io_dialects.toml`.
///
/// Enforces:
/// 1. Every column in the header is declared in the family's dialect with registered unit/CRS
///    (`FMINE-REF-107` on any `UNREGISTERED` column).
/// 2. Personal columns are refused (`FMINE-REF-303`) under [`PersonalColumnPolicy::Refuse`] or
///    completely excluded from emitted rows under [`PersonalColumnPolicy::Strip`].
/// 3. Any header name that appears personal (`operator`, `analyst`, `superintendent`, `geologist`,
///    `employee`, `name`) is never admitted as data even if omitted from the dialect.
#[allow(clippy::too_many_arguments)]
pub fn import_recovery_led_csv(
    store: &impl SourceStore,
    dialects: &IoDialectRegistry,
    family: RecoveryLedFamily,
    raw_bytes: &[u8],
    registered_units: &BTreeSet<String>,
    registered_crs: &BTreeSet<String>,
    personal_policy: PersonalColumnPolicy,
    privacy_officer_key: Option<&[u8; 32]>,
) -> Result<RecoveryLedImportFile, Refusal> {
    let dialect_id = family.dialect_id();
    let report = import_csv_through_quarantine(
        store,
        dialects,
        dialect_id,
        raw_bytes,
        registered_units,
        registered_crs,
        privacy_officer_key,
    )
    .map_err(|e| e.to_refusal())?;

    // Check personal columns FIRST so an operator-name column is explicitly refused as personal
    // data (`FMINE-REF-303`) regardless of whether it was also unregistered.
    let mut personal_cols: Vec<String> = Vec::new();
    for col in &report.resolved_columns {
        let looks_personal = col.pii_class == PiiClass::PersonalRedact
            || (col.undeclared_in_dialect && looks_like_personal_header(&col.column_name));
        if looks_personal {
            personal_cols.push(col.column_name.clone());
        }
    }
    if !personal_cols.is_empty() && personal_policy == PersonalColumnPolicy::Refuse {
        return Err(Refusal::new(
            RefusalCode::Residency303,
            format!(
                "personal column(s) [{}] refused at import boundary for dialect '{dialect_id}' (Zambia DPA s.70 E514; strip personal columns before import)",
                personal_cols.join(", ")
            ),
        ));
    }

    // Enforce zero UNREGISTERED columns used in parity (`FMINE-REF-107`).
    if !report.unregistered_columns.is_empty() {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!(
                "dialect '{dialect_id}' refused UNREGISTERED column(s): [{}]",
                report.unregistered_columns.join(", ")
            ),
        ));
    }

    let mut column_units: BTreeMap<String, String> = BTreeMap::new();
    let mut keep_indices: Vec<(usize, String)> = Vec::new();
    for (idx, col) in report.resolved_columns.iter().enumerate() {
        if col.pii_class == PiiClass::PersonalRedact {
            continue;
        }
        let unit_str = resolved_unit_symbol(col)?;
        if column_units
            .insert(col.column_name.clone(), unit_str)
            .is_some()
        {
            return Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                format!(
                    "duplicate header column '{}' in dialect '{dialect_id}'",
                    col.column_name
                ),
            ));
        }
        keep_indices.push((idx, col.column_name.clone()));
    }

    let mut admitted_rows = Vec::with_capacity(report.admitted_rows.len());
    for row in &report.admitted_rows {
        let mut raw_cells = BTreeMap::new();
        for (idx, name) in &keep_indices {
            let val = row.cells.get(*idx).cloned().unwrap_or_default();
            raw_cells.insert(name.clone(), val);
        }
        admitted_rows.push(VerifiedImportRow {
            row_index: row.row_index,
            raw_cells,
        });
    }

    Ok(RecoveryLedImportFile {
        family,
        dialect_id: dialect_id.to_string(),
        source_cas_root: report.source_cas_root,
        source_sha256: report.source_sha256.clone(),
        source_bytes: report.source_bytes,
        column_units,
        admitted_rows,
        rejected_count: report.rejected_rows.len(),
        personal_columns_excluded: personal_cols,
        report,
    })
}

/// Convenience entrypoint opening a real `CasStore` at `cas_dir` and loading the committed
/// `registries/io_dialects.toml`, `units.toml`, and `crs.toml` from `workspace_root`.
pub fn import_recovery_led_csv_from_workspace(
    cas_dir: &Path,
    workspace_root: &Path,
    family: RecoveryLedFamily,
    raw_bytes: &[u8],
    personal_policy: PersonalColumnPolicy,
) -> Result<RecoveryLedImportFile, Refusal> {
    let store = CasStore::open(cas_dir).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("failed to open CAS store at {}: {e}", cas_dir.display()),
        )
    })?;
    let dialects = IoDialectRegistry::load_from_root(workspace_root).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("failed to load registries/io_dialects.toml: {e}"),
        )
    })?;
    let catalog = RegistryCatalog::load_from_root(workspace_root).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("failed to load workspace registry catalog: {e}"),
        )
    })?;
    let reg_units: BTreeSet<String> = catalog.unit_symbols.iter().cloned().collect();
    let reg_crs: BTreeSet<String> = catalog.crs_codes.iter().cloned().collect();
    import_recovery_led_csv(
        &store,
        &dialects,
        family,
        raw_bytes,
        &reg_units,
        &reg_crs,
        personal_policy,
        None,
    )
}

fn resolved_unit_symbol(col: &ResolvedColumn) -> Result<String, Refusal> {
    match &col.unit {
        ResolvedUnit::None => Ok("none".to_string()),
        ResolvedUnit::Registered(sym) => Ok(sym.clone()),
        ResolvedUnit::Unregistered { declared } => Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!(
                "column '{}' unit '{}' is UNREGISTERED",
                col.column_name, declared
            ),
        )),
    }
}

fn looks_like_personal_header(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("operator")
        || lower.contains("analyst")
        || lower.contains("superintendent")
        || lower.contains("geologist")
        || lower.contains("employee")
        || lower.contains("full_name")
        || lower.contains("phone")
        || lower.contains("email")
}

fn push_json_escaped(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf()
    }

    fn temp_cas(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("fmine-io-met-balance-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn all_five_recovery_led_dialects_import_cleanly_and_refuse_unregistered_and_personal_columns()
    {
        let root = workspace_root();
        let cas = temp_cas("five-families");

        // 1. Clean met_balance_month_v1 CSV imports with zero UNREGISTERED columns.
        let met_csv = concat!(
            "PERIOD,STREAM,DRY_TONNES,SPECIES,GRADE_PCT,METHOD,STATED_RECOVERY_PCT,STATED_METHOD,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS\n",
            "2026-01,Feed,2000000,CuT,0.60,Measured,91.9,Unstated,1000,2000,2000,3000\n",
        );
        let imported = import_recovery_led_csv_from_workspace(
            &cas,
            &root,
            RecoveryLedFamily::MetBalanceMonth,
            met_csv.as_bytes(),
            PersonalColumnPolicy::Refuse,
        )
        .expect("clean met balance imports");
        assert_eq!(imported.admitted_rows.len(), 1);
        assert_eq!(imported.column_units["DRY_TONNES"], "t");
        assert_eq!(imported.column_units["GRADE_PCT"], "wt_pct");
        assert_eq!(imported.column_units["STATED_RECOVERY_PCT"], "percent");
        assert!(
            imported
                .to_log_json()
                .contains("\"event\":\"met_import_file\"")
        );
        assert!(
            imported
                .to_log_json()
                .contains("\"rows\":1,\"rejections\":0")
        );

        // 2. Operator-name personal column refused under default Refuse policy (`FMINE-REF-303`).
        let with_operator = concat!(
            "SAMPLER_ID,STREAM,LOT_ID,INCREMENTS,CUT_INTERVAL_S,PHYSICAL_START_NS,PHYSICAL_END_NS,COLLECTION_NS,AVAILABILITY_NS,OPERATOR_NAME\n",
            "SMP-01,Feed,LOT-1,48,1800,1000,2000,2000,3000,Jane Doe\n",
        );
        let err = import_recovery_led_csv_from_workspace(
            &cas,
            &root,
            RecoveryLedFamily::SamplerRecord,
            with_operator.as_bytes(),
            PersonalColumnPolicy::Refuse,
        )
        .expect_err("operator column must be refused");
        assert_eq!(err.code, RefusalCode::Residency303.as_str());

        // 3. Under Strip policy, personal column is dropped so zero PII bytes cross into records.
        let stripped = import_recovery_led_csv_from_workspace(
            &cas,
            &root,
            RecoveryLedFamily::SamplerRecord,
            with_operator.as_bytes(),
            PersonalColumnPolicy::Strip,
        )
        .expect("strip policy admits non-personal columns");
        assert_eq!(stripped.personal_columns_excluded, vec!["OPERATOR_NAME"]);
        assert!(!stripped.column_units.contains_key("OPERATOR_NAME"));
        assert!(
            !stripped.admitted_rows[0]
                .raw_cells
                .contains_key("OPERATOR_NAME")
        );

        // 4. Dropped/unregistered column refuses with `FMINE-REF-107`.
        let unregistered_csv = concat!(
            "PERIOD,STREAM,DRY_TONNES,UNDECLARED_COL\n",
            "2026-01,Feed,2000000,99\n",
        );
        let err_unreg = import_recovery_led_csv_from_workspace(
            &cas,
            &root,
            RecoveryLedFamily::MetBalanceMonth,
            unregistered_csv.as_bytes(),
            PersonalColumnPolicy::Refuse,
        )
        .expect_err("unregistered column must refuse");
        assert_eq!(
            err_unreg.code,
            RefusalCode::UndeclaredUnitBasisOrTz107.as_str()
        );

        // 5. Printed decimal precision helper (including malformed grouping/trailing dot).
        assert_eq!(printed_decimal_precision("91.9").unwrap(), 1);
        assert_eq!(printed_decimal_precision("91.67").unwrap(), 2);
        assert_eq!(printed_decimal_precision("92").unwrap(), 0);
        assert_eq!(printed_decimal_precision("2,000,000.05").unwrap(), 2);
        for bad in ["N/A", "91.", "91.6,7", "1,23", ",91.9", "91,,67", "."] {
            assert_eq!(
                printed_decimal_precision(bad).unwrap_err().code,
                RefusalCode::SourceCellUnusable208.as_str(),
                "token '{bad}' must refuse"
            );
        }

        let _ = std::fs::remove_dir_all(&cas);
    }
}
