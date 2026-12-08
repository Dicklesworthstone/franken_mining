//! DESIGN (BD-336 / bd-chwo): recovery-led GATE-DATA-03 CSV quarantine + exact monthly parity CLI.
//! Determinism: Exact (pure rational arithmetic, canonical BTreeMap ordering, root-last FMT-CAS-1).

mod restatement;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::met_balance::{
    PersonalColumnPolicy, RecoveryLedFamily, RecoveryLedImportFile, VerifiedImportRow,
    import_recovery_led_csv_from_workspace, printed_decimal_precision,
};
use fmine_io::quarantine::MAX_QUARANTINE_BYTES;
use fmine_plant::import::{
    AssayRecord, FeedTag, GradeReading, GradeUnit, MET_IMPORT_PARITY_NO_CLAIM, MetBalanceMonth,
    MonthParityVerdict, ParityState, PrintedRecovery, RecoveryMethodLabel, RowMethod,
    SamplerRecord, Shipment, ShipmentAssays, Species, StreamRole, StreamRow, TonneUnit,
    TwoProductResult, dry_tonnes_from_wet_and_moisture, evaluate_parity_table, validate_feed_tag,
    validate_shipment,
};
use fmine_time::{QuadTemporalStamp, RecordTime, TimeEvidence, ValidTime};
use fmine_units::ExactQty;

use super::{actions, quoted};
use crate::{Envelope, journal_arguments, worksheet_input};

pub const VERB: &str = "plant met-import";
pub const USAGE: &str = "plant met-import --cas <dir> --balance <csv> [--sampler <csv>] [--assay <csv>] [--shipment <csv> [--provisional-shipment <csv>]] [--feed-tag <csv>] [--strip-personal]";
pub const ROBOT_DOCS_JSON: &str = fmine_plant::import::ROBOT_DOCS_JSON;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub cas: PathBuf,
    pub balance: PathBuf,
    pub sampler: Option<PathBuf>,
    pub assay: Option<PathBuf>,
    pub shipment: Option<PathBuf>,
    pub provisional_shipment: Option<PathBuf>,
    pub feed_tag: Option<PathBuf>,
    pub strip_personal: bool,
}

fn take_opt(opts: &mut BTreeMap<String, String>, key: &str) -> Result<Option<PathBuf>, String> {
    match opts.remove(key) {
        None => Ok(None),
        Some(v) if !v.trim().is_empty() => Ok(Some(PathBuf::from(v))),
        Some(_) => Err(USAGE.into()),
    }
}

pub(super) fn parse(args: &[String]) -> Result<Args, String> {
    let (mut opts, words) = journal_arguments(args, &["--strip-personal"])?;
    if words != ["plant", "met-import"] {
        return Err(USAGE.into());
    }
    let cas = take_opt(&mut opts, "--cas")?.ok_or(USAGE)?;
    let balance = take_opt(&mut opts, "--balance")?.ok_or(USAGE)?;
    let sampler = take_opt(&mut opts, "--sampler")?;
    let assay = take_opt(&mut opts, "--assay")?;
    let shipment = take_opt(&mut opts, "--shipment")?;
    let provisional_shipment = take_opt(&mut opts, "--provisional-shipment")?;
    if provisional_shipment.is_some() && shipment.is_none() {
        return Err(USAGE.into());
    }
    let feed_tag = take_opt(&mut opts, "--feed-tag")?;
    let strip_personal = opts.remove("--strip-personal").is_some();
    if !opts.is_empty() {
        return Err(USAGE.into());
    }
    Ok(Args {
        cas,
        balance,
        sampler,
        assay,
        shipment,
        provisional_shipment,
        feed_tag,
        strip_personal,
    })
}

fn cell<'a>(row: &'a VerifiedImportRow, col: &str) -> Result<&'a str, Refusal> {
    opt_cell(row, col).ok_or_else(|| {
        Refusal::new(
            RefusalCode::NotObservable202,
            format!("row {} missing required column '{col}'", row.row_index),
        )
    })
}

fn opt_cell<'a>(row: &'a VerifiedImportRow, col: &str) -> Option<&'a str> {
    row.raw_cells
        .get(col)
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn unit_of<'a>(imp: &'a RecoveryLedImportFile, col: &str) -> Result<&'a str, Refusal> {
    imp.column_units
        .get(col)
        .map(String::as_str)
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                format!(
                    "column '{col}' missing registered unit in dialect '{}'",
                    imp.dialect_id
                ),
            )
        })
}

fn expect_unit(imp: &RecoveryLedImportFile, col: &str, want: &str) -> Result<(), Refusal> {
    let got = unit_of(imp, col)?;
    if got != want {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!("column '{col}' has unit '{got}', expected '{want}'"),
        ));
    }
    Ok(())
}

fn dec(raw: &str, col: &str, allow_pct: bool) -> Result<ExactQty, Refusal> {
    let trimmed = raw.trim();
    let stripped = if allow_pct {
        trimmed.trim_end_matches('%').trim()
    } else if trimmed.ends_with('%') {
        return Err(Refusal::new(
            RefusalCode::SourceCellUnusable208,
            format!("unexpected '%' in non-percent column '{col}': '{raw}'"),
        ));
    } else {
        trimmed
    };
    let _ = printed_decimal_precision(stripped)?;
    ExactQty::from_decimal_str(&stripped.replace(',', "")).map_err(|e| {
        Refusal::new(
            RefusalCode::SourceCellUnusable208,
            format!("invalid decimal in '{col}' ('{raw}'): {e}"),
        )
    })
}

fn pct_frac(imp: &RecoveryLedImportFile, raw: &str, col: &str) -> Result<ExactQty, Refusal> {
    GradeUnit::parse(unit_of(imp, col)?)?.to_mass_fraction(dec(raw, col, true)?)
}

fn parse_i64(row: &VerifiedImportRow, col: &str) -> Result<i64, Refusal> {
    let raw = cell(row, col)?;
    raw.parse::<i64>().map_err(|e| {
        Refusal::new(
            RefusalCode::SourceCellUnusable208,
            format!(
                "row {} invalid integer in '{col}' ('{raw}'): {e}",
                row.row_index
            ),
        )
    })
}

fn parse_pos_u64(row: &VerifiedImportRow, col: &str) -> Result<u64, Refusal> {
    let raw = cell(row, col)?;
    let n = raw.parse::<u64>().map_err(|e| {
        Refusal::new(
            RefusalCode::SourceCellUnusable208,
            format!(
                "row {} invalid unsigned integer in '{col}' ('{raw}'): {e}",
                row.row_index
            ),
        )
    })?;
    if n == 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("row {} '{col}' must be positive", row.row_index),
        ));
    }
    Ok(n)
}

fn stamp(row: &VerifiedImportRow, seq: u64) -> Result<QuadTemporalStamp, Refusal> {
    let vt = ValidTime::new(
        parse_i64(row, "PHYSICAL_START_NS")?,
        parse_i64(row, "PHYSICAL_END_NS")?,
    )
    .map_err(|e| Refusal::new(RefusalCode::TemporalConeViolation110, e.to_string()))?;
    let coll = parse_i64(row, "COLLECTION_NS")?;
    let avail = parse_i64(row, "AVAILABILITY_NS")?;
    let rt = RecordTime::new(
        "CELL-SITE(met_import)",
        seq,
        avail,
        TimeEvidence::HostSynced,
    );
    QuadTemporalStamp::new(vt, coll, avail, rt)
        .map_err(|e| Refusal::new(RefusalCode::TemporalConeViolation110, e.to_string()))
}

fn import_one(
    cas: &Path,
    root: &Path,
    path: &Path,
    family: RecoveryLedFamily,
    policy: PersonalColumnPolicy,
) -> Result<RecoveryLedImportFile, Refusal> {
    let (bytes, _) = worksheet_input::read_bytes(
        &root.join(path),
        family.label(),
        MAX_QUARANTINE_BYTES as u64,
    )?;
    let imp = import_recovery_led_csv_from_workspace(cas, root, family, &bytes, policy)?;
    if let Some(rej) = imp.report.rejected_rows.first() {
        return Err(Refusal::new(
            RefusalCode::SourceCellUnusable208,
            format!(
                "{} quarantined {} row(s); first at row {} col '{}' ({}): {}",
                family.label(),
                imp.rejected_count,
                rej.row_index,
                rej.column,
                rej.code,
                rej.explanation
            ),
        ));
    }
    if imp.admitted_rows.is_empty() {
        return Err(Refusal::new(
            RefusalCode::NotObservable202,
            format!("{} contains zero admitted data rows", family.label()),
        ));
    }
    Ok(imp)
}

fn build_months(imp: &RecoveryLedImportFile) -> Result<Vec<MetBalanceMonth>, Refusal> {
    let mut grouped: BTreeMap<(String, Species), (PrintedRecovery, Vec<StreamRow>)> =
        BTreeMap::new();
    for (idx, row) in imp.admitted_rows.iter().enumerate() {
        let period = cell(row, "PERIOD")?.to_string();
        let species = Species::parse(cell(row, "SPECIES")?)?;
        let stream = StreamRole::parse(cell(row, "STREAM")?)?;
        let method = RowMethod::parse(cell(row, "METHOD")?)?;
        let wet_tonnes = opt_cell(row, "WET_TONNES")
            .map(|r| {
                TonneUnit::parse(unit_of(imp, "WET_TONNES")?)?.to_tonnes(dec(
                    r,
                    "WET_TONNES",
                    false,
                )?)
            })
            .transpose()?;
        let moisture_fraction = opt_cell(row, "MOISTURE_PCT")
            .map(|r| pct_frac(imp, r, "MOISTURE_PCT"))
            .transpose()?;
        let dry_t = opt_cell(row, "DRY_TONNES")
            .map(|r| {
                Ok::<_, Refusal>((
                    TonneUnit::parse(unit_of(imp, "DRY_TONNES")?)?.to_tonnes(dec(
                        r,
                        "DRY_TONNES",
                        false,
                    )?)?,
                    r,
                ))
            })
            .transpose()?;
        let dry_kt = opt_cell(row, "DRY_KT")
            .map(|r| {
                Ok::<_, Refusal>((
                    TonneUnit::parse(unit_of(imp, "DRY_KT")?)?
                        .to_tonnes(dec(r, "DRY_KT", false)?)?,
                    r,
                ))
            })
            .transpose()?;
        let (dry_tonnes, raw_dry_token) = match (dry_t, dry_kt) {
            (Some((a, tok)), Some((b, _))) => {
                if a != b {
                    return Err(Refusal::new(
                        RefusalCode::Conservation101,
                        format!("row {} DRY_TONNES disagrees with DRY_KT", row.row_index),
                    ));
                }
                (a, tok.to_string())
            }
            (Some((a, tok)), None) | (None, Some((a, tok))) => (a, tok.to_string()),
            (None, None) => match (wet_tonnes, moisture_fraction) {
                (Some(w), Some(m)) => (
                    dry_tonnes_from_wet_and_moisture(w, m)?,
                    cell(row, "WET_TONNES")?.to_string(),
                ),
                _ => {
                    return Err(Refusal::new(
                        RefusalCode::NotObservable202,
                        format!(
                            "row {} requires DRY_TONNES, DRY_KT, or WET_TONNES + MOISTURE_PCT",
                            row.row_index
                        ),
                    ));
                }
            },
        };
        let mut grades = Vec::new();
        for (col, allow_pct) in [("GRADE_PCT", true), ("GRADE_GPT", false)] {
            if let Some(raw) = opt_cell(row, col) {
                grades.push(GradeReading {
                    species: species.clone(),
                    value: dec(raw, col, allow_pct)?,
                    unit: GradeUnit::parse(unit_of(imp, col)?)?,
                    raw_token: raw.to_string(),
                });
            }
        }
        if grades.is_empty() {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                format!("row {} requires GRADE_PCT or GRADE_GPT", row.row_index),
            ));
        }
        expect_unit(imp, "STATED_RECOVERY_PCT", "percent")?;
        let stated_raw = cell(row, "STATED_RECOVERY_PCT")?.to_string();
        let stated = PrintedRecovery {
            printed_precision: printed_decimal_precision(&stated_raw)?,
            value_pct: dec(&stated_raw, "STATED_RECOVERY_PCT", true)?,
            raw_token: stated_raw,
            method_label: RecoveryMethodLabel::parse(opt_cell(row, "STATED_METHOD").unwrap_or(""))?,
        };
        let stated_contained_t = opt_cell(row, "CONTAINED_T")
            .map(|r| {
                TonneUnit::parse(unit_of(imp, "CONTAINED_T")?)?.to_tonnes(dec(
                    r,
                    "CONTAINED_T",
                    false,
                )?)
            })
            .transpose()?;
        let entry = grouped
            .entry((period, species))
            .or_insert_with(|| (stated.clone(), Vec::new()));
        if entry.0 != stated {
            return Err(Refusal::new(
                RefusalCode::FrozenRecordMutation507,
                format!(
                    "row {} conflicting STATED_RECOVERY_PCT/STATED_METHOD within period",
                    row.row_index
                ),
            ));
        }
        entry.1.push(StreamRow {
            stream,
            dry_tonnes,
            wet_tonnes,
            moisture_fraction,
            grades,
            stated_contained_t,
            method,
            raw_dry_token,
            stamp: stamp(row, idx as u64 + 1)?,
        });
    }
    Ok(grouped
        .into_iter()
        .map(
            |((period, species), (stated_recovery, streams))| MetBalanceMonth {
                period,
                species,
                streams,
                stated_recovery,
                source_sha256: imp.source_sha256.clone(),
                source_cas_root: imp.source_cas_root,
            },
        )
        .collect())
}

fn parse_samplers(imp: &RecoveryLedImportFile) -> Result<Vec<SamplerRecord>, Refusal> {
    imp.admitted_rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            Ok(SamplerRecord {
                sampler_id: cell(r, "SAMPLER_ID")?.to_string(),
                stream: StreamRole::parse(cell(r, "STREAM")?)?,
                lot: cell(r, "LOT_ID")?.to_string(),
                increments: parse_pos_u64(r, "INCREMENTS")?,
                cut_interval_s: parse_pos_u64(r, "CUT_INTERVAL_S")?,
                stamp: stamp(r, i as u64 + 1)?,
            })
        })
        .collect()
}

fn parse_assays(imp: &RecoveryLedImportFile) -> Result<Vec<AssayRecord>, Refusal> {
    imp.admitted_rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let (col, raw, allow_pct) = match (opt_cell(r, "ASSAY_PCT"), opt_cell(r, "ASSAY_GPT")) {
                (Some(_), Some(_)) => {
                    return Err(Refusal::new(
                        RefusalCode::FrozenRecordMutation507,
                        format!("row {} supplies both ASSAY_PCT and ASSAY_GPT", r.row_index),
                    ));
                }
                (Some(v), None) => ("ASSAY_PCT", v, true),
                (None, Some(v)) => ("ASSAY_GPT", v, false),
                (None, None) => {
                    return Err(Refusal::new(
                        RefusalCode::NotObservable202,
                        format!("row {} requires ASSAY_PCT or ASSAY_GPT", r.row_index),
                    ));
                }
            };
            Ok(AssayRecord {
                sample_id: cell(r, "SAMPLE_ID")?.to_string(),
                lab: cell(r, "LAB")?.to_string(),
                method: cell(r, "METHOD")?.to_string(),
                batch: cell(r, "BATCH")?.to_string(),
                certificate: cell(r, "CERTIFICATE")?.to_string(),
                crm_results: opt_cell(r, "CRM_RESULTS").unwrap_or("").to_string(),
                species: Species::parse(cell(r, "SPECIES")?)?,
                value_mass_fraction: GradeUnit::parse(unit_of(imp, col)?)?
                    .to_mass_fraction(dec(raw, col, allow_pct)?)?,
                detection_limit_fraction: pct_frac(
                    imp,
                    cell(r, "DETECTION_LIMIT_PCT")?,
                    "DETECTION_LIMIT_PCT",
                )?,
                raw_token: raw.to_string(),
                stamp: stamp(r, i as u64 + 1)?,
            })
        })
        .collect()
}

fn parse_shipment(
    imp: &RecoveryLedImportFile,
    r: &VerifiedImportRow,
    seq: u64,
) -> Result<Shipment, Refusal> {
    let s = Shipment {
        lot: cell(r, "LOT_ID")?.to_string(),
        wet_tonnes: TonneUnit::parse(unit_of(imp, "WET_TONNES")?)?.to_tonnes(dec(
            cell(r, "WET_TONNES")?,
            "WET_TONNES",
            false,
        )?)?,
        moisture_fraction: pct_frac(imp, cell(r, "MOISTURE_PCT")?, "MOISTURE_PCT")?,
        dry_tonnes: TonneUnit::parse(unit_of(imp, "DRY_TONNES")?)?.to_tonnes(dec(
            cell(r, "DRY_TONNES")?,
            "DRY_TONNES",
            false,
        )?)?,
        assays: ShipmentAssays {
            seller_fraction: pct_frac(imp, cell(r, "SELLER_CU_PCT")?, "SELLER_CU_PCT")?,
            buyer_fraction: pct_frac(imp, cell(r, "BUYER_CU_PCT")?, "BUYER_CU_PCT")?,
            umpire_fraction: opt_cell(r, "UMPIRE_CU_PCT")
                .map(|v| pct_frac(imp, v, "UMPIRE_CU_PCT"))
                .transpose()?,
        },
        settlement_fraction: pct_frac(imp, cell(r, "SETTLEMENT_CU_PCT")?, "SETTLEMENT_CU_PCT")?,
        stamp: stamp(r, seq)?,
    };
    validate_shipment(&s)?;
    Ok(s)
}

#[derive(Default)]
struct ShipmentReport {
    rows_json: Vec<String>,
    markdown: String,
}

fn reconcile_shipments(imp: &RecoveryLedImportFile) -> Result<ShipmentReport, Refusal> {
    let mut report = ShipmentReport::default();
    report.markdown.push_str("\n## Shipment assay settlement\n");
    let cas = imp.source_cas_root.to_hex();
    for (i, row) in imp.admitted_rows.iter().enumerate() {
        let s = parse_shipment(imp, row, i as u64 + 1)?;
        let arithmetic = |e: fmine_units::UnitsError| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("shipment '{}' row {}: {e}", s.lot, row.row_index),
            )
        };
        let contained = |fraction| s.dry_tonnes.checked_mul(fraction).map_err(arithmetic);
        let settled_t = contained(s.settlement_fraction)?;
        let _ = writeln!(
            report.markdown,
            "\nLot {} (source row index {}, CAS `{cas}`)\n\nDry tonnes {}. Settlement Cu fraction {}. Settled contained Cu {} t.\n\n| Assay | Cu mass fraction | Contained Cu (t) | Settlement minus assay (t Cu) |\n|---|---:|---:|---:|",
            worksheet_input::markdown_cell(&s.lot),
            row.row_index,
            fmt_exact(s.dry_tonnes),
            fmt_exact(s.settlement_fraction),
            fmt_exact(settled_t)
        );
        let mut comparisons = Vec::new();
        for (basis, fraction) in [
            ("seller", Some(s.assays.seller_fraction)),
            ("buyer", Some(s.assays.buyer_fraction)),
            ("umpire", s.assays.umpire_fraction),
        ] {
            let Some(fraction) = fraction else { continue };
            let assay_t = contained(fraction)?;
            let difference_t = settled_t.checked_sub(assay_t).map_err(arithmetic)?;
            let fraction = fmt_exact(fraction);
            let assay_t = fmt_exact(assay_t);
            let difference_t = fmt_exact(difference_t);
            comparisons.push(format!(r#"{{"basis":"{basis}","cu_fraction":"{fraction}","contained_cu_t":"{assay_t}","settlement_minus_assay_cu_t":"{difference_t}"}}"#));
            let _ = writeln!(
                report.markdown,
                "| {basis} | {fraction} | {assay_t} | {difference_t} |"
            );
        }
        let physical = s.stamp.physical_valid_time();
        report.rows_json.push(format!(
            r#"{{"lot_id":{},"source_row_index":{},"source_sha256":"{}","source_cas_root":"{cas}","physical_start_ns":{},"physical_end_ns":{},"collection_ns":{},"availability_ns":{},"wet_t":"{}","moisture_fraction":"{}","dry_t":"{}","settlement_cu_fraction":"{}","settled_cu_t":"{}","assays":[{}]}}"#,
            quoted(&s.lot), row.row_index, imp.source_sha256, physical.start_ns, physical.end_ns,
            s.stamp.collection_time(), s.stamp.availability_time(), fmt_exact(s.wet_tonnes),
            fmt_exact(s.moisture_fraction), fmt_exact(s.dry_tonnes), fmt_exact(s.settlement_fraction),
            fmt_exact(settled_t), comparisons.join(","),
        ));
    }
    Ok(report)
}

fn parse_feed_tags(imp: &RecoveryLedImportFile) -> Result<Vec<FeedTag>, Refusal> {
    expect_unit(imp, "FRESH_FRACTION", "mass_fraction")?;
    expect_unit(imp, "TRANSITIONAL_FRACTION", "mass_fraction")?;
    imp.admitted_rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let t = FeedTag {
                period_or_lot: cell(r, "PERIOD_OR_LOT")?.to_string(),
                fresh_fraction: dec(cell(r, "FRESH_FRACTION")?, "FRESH_FRACTION", false)?,
                transitional_fraction: dec(
                    cell(r, "TRANSITIONAL_FRACTION")?,
                    "TRANSITIONAL_FRACTION",
                    false,
                )?,
                stamp: stamp(r, i as u64 + 1)?,
            };
            validate_feed_tag(&t)?;
            Ok(t)
        })
        .collect()
}

fn fmt_exact(q: ExactQty) -> String {
    if q.den() == 1 {
        q.num().to_string()
    } else {
        format!("{}/{}", q.num(), q.den())
    }
}

fn opt_json_str(val: Option<&str>) -> String {
    val.map_or_else(|| "null".into(), quoted)
}

fn verdict_detail_json(v: &MonthParityVerdict) -> String {
    let (formula, cert, doc, matched): (&str, Option<&str>, Option<&str>, Vec<&str>) = match &v
        .state
    {
        ParityState::StateIReproduced { formula }
        | ParityState::StateIiReconstructed { formula } => (formula.as_str(), None, None, vec![]),
        ParityState::StateIiiDiscrepancy {
            certificate,
            closing_document,
        } => ("none", Some(certificate), Some(closing_document), vec![]),
        ParityState::StateIvUnresolved {
            matched_formulas,
            closing_document,
        } => (
            "ambiguous",
            None,
            Some(closing_document),
            matched_formulas.iter().map(|f| f.as_str()).collect(),
        ),
    };
    let two_product = match &v.two_product {
        TwoProductResult::Solved {
            recovery_pct,
            mass_pull,
        } => format!(
            r#"{{"status":"solved","recovery_pct":{},"mass_pull":{}}}"#,
            quoted(&fmt_exact(*recovery_pct)),
            quoted(&fmt_exact(*mass_pull)),
        ),
        TwoProductResult::Infeasible { reason } => {
            format!(r#"{{"status":"infeasible","reason":{}}}"#, quoted(reason))
        }
    };
    let matched_json = matched
        .into_iter()
        .map(quoted)
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"period\":{},\"species\":{},\"stated_raw\":{},\"state\":{},\"formula\":{},\"certificate\":{},\"closing_document\":{},\"matched_formulas\":[{matched_json}],\"two_product\":{two_product},\"source_sha256\":{},\"source_cas_root\":{}}}",
        quoted(&v.period),
        quoted(v.species.as_str()),
        quoted(&v.stated_recovery.raw_token),
        quoted(v.state.code()),
        quoted(formula),
        opt_json_str(cert),
        opt_json_str(doc),
        quoted(&v.source_sha256),
        quoted(&v.source_cas_root.to_hex()),
    )
}

fn render_markdown(
    digest: &str,
    files: &[RecoveryLedImportFile],
    verdicts: &[MonthParityVerdict],
    counts: [usize; 5],
    shipments: &ShipmentReport,
) -> String {
    let mut md = format!(
        "# Plant metallurgical balance import and parity\n\nTable digest: `{digest}`\n\nRecords validated: {} month(s), {} sampler(s), {} assay(s), {} shipment(s), {} feed tag(s).\n\n",
        counts[0], counts[1], counts[2], counts[3], counts[4]
    );
    for f in files {
        let _ = writeln!(
            md,
            "- `{}` (`{}`): {} row(s), {} personal excluded, CAS `{}`",
            f.family.label(),
            f.dialect_id,
            f.admitted_rows.len(),
            f.personal_columns_excluded.len(),
            f.source_cas_root.to_hex()
        );
    }
    md.push_str("\n| Period | Species | Stated | State | Mass % | Two-product % | Unaccounted (t) | Detail |\n|---|---|---|---|---:|---:|---:|---|\n");
    for v in verdicts {
        let detail = match &v.state {
            ParityState::StateIReproduced { formula }
            | ParityState::StateIiReconstructed { formula } => formula.as_str().to_string(),
            ParityState::StateIiiDiscrepancy { certificate, .. } => certificate.clone(),
            ParityState::StateIvUnresolved {
                closing_document, ..
            } => closing_document.clone(),
        };
        let two_product = match &v.two_product {
            TwoProductResult::Solved { recovery_pct, .. } => fmt_exact(*recovery_pct),
            TwoProductResult::Infeasible { reason } => worksheet_input::markdown_cell(reason),
        };
        let _ = writeln!(
            md,
            "| {} | {} | {} | {} | {} | {} | {} | {} |",
            worksheet_input::markdown_cell(&v.period),
            worksheet_input::markdown_cell(v.species.as_str()),
            worksheet_input::markdown_cell(&v.stated_recovery.raw_token),
            v.state.code(),
            fmt_exact(v.mass_measured_recovery_pct),
            two_product,
            fmt_exact(v.mcf.unaccounted_t),
            worksheet_input::markdown_cell(&detail)
        );
    }
    md.push_str(&shipments.markdown);
    let _ = writeln!(md, "\n{MET_IMPORT_PARITY_NO_CLAIM}");
    md
}

pub(super) fn execute(args: &Args, root: &Path) -> Envelope {
    let run = || -> Result<Envelope, Refusal> {
        let cas = root.join(&args.cas);
        let policy = if args.strip_personal {
            PersonalColumnPolicy::Strip
        } else {
            PersonalColumnPolicy::Refuse
        };
        let mut files = Vec::new();
        let bal = import_one(
            &cas,
            root,
            &args.balance,
            RecoveryLedFamily::MetBalanceMonth,
            policy,
        )?;
        let months = build_months(&bal)?;
        let table = evaluate_parity_table(&months)?;
        files.push(bal);
        let mut counts = [table.verdicts.len(), 0, 0, 0, 0];
        if let Some(p) = &args.sampler {
            let f = import_one(&cas, root, p, RecoveryLedFamily::SamplerRecord, policy)?;
            counts[1] = parse_samplers(&f)?.len();
            files.push(f);
        }
        if let Some(p) = &args.assay {
            let f = import_one(&cas, root, p, RecoveryLedFamily::AssayRecord, policy)?;
            counts[2] = parse_assays(&f)?.len();
            files.push(f);
        }
        let mut shipments = ShipmentReport::default();
        let mut restatement_json = String::from("null");
        if let Some(p) = &args.shipment {
            let f = import_one(&cas, root, p, RecoveryLedFamily::Shipment, policy)?;
            shipments = reconcile_shipments(&f)?;
            counts[3] = shipments.rows_json.len();
            if let Some(prior_path) = &args.provisional_shipment {
                let prior =
                    import_one(&cas, root, prior_path, RecoveryLedFamily::Shipment, policy)?;
                let (json, md) = restatement::report(&prior, &f)?;
                restatement_json = json;
                shipments.markdown.push_str(&md);
            }
            files.push(f);
        }
        if let Some(p) = &args.feed_tag {
            let f = import_one(&cas, root, p, RecoveryLedFamily::FeedTag, policy)?;
            counts[4] = parse_feed_tags(&f)?.len();
            files.push(f);
        }
        let digest_hex = table.table_digest.to_hex();
        let files_json = files
            .iter()
            .map(RecoveryLedImportFile::to_log_json)
            .collect::<Vec<_>>()
            .join(",");
        let months_json = table
            .verdicts
            .iter()
            .map(MonthParityVerdict::to_log_json)
            .collect::<Vec<_>>()
            .join(",");
        let details_json = table
            .verdicts
            .iter()
            .map(verdict_detail_json)
            .collect::<Vec<_>>()
            .join(",");
        let payload = format!(
            "{{\"schema\":\"fmine.plant-met-import.v1\",\"table_digest\":{},\"files\":[{files_json}],\"record_counts\":{{\"months\":{},\"samplers\":{},\"assays\":{},\"shipments\":{},\"feed_tags\":{}}},\"months\":[{months_json}],\"verdict_details\":[{details_json}],\"shipment_settlements\":[{}],\"shipment_restatement\":{restatement_json},\"no_claim\":{}}}",
            quoted(&digest_hex),
            counts[0],
            counts[1],
            counts[2],
            counts[3],
            counts[4],
            shipments.rows_json.join(","),
            quoted(MET_IMPORT_PARITY_NO_CLAIM)
        );
        let mut envelope = Envelope::ok(VERB, payload, vec![]);
        envelope.rendered_markdown = Some(render_markdown(
            &digest_hex,
            &files,
            &table.verdicts,
            counts,
            &shipments,
        ));
        Ok(envelope)
    };
    let mut envelope = run().unwrap_or_else(|refusal| Envelope::refused(VERB, refusal, actions()));
    envelope.no_claim = Some(MET_IMPORT_PARITY_NO_CLAIM);
    envelope
}
