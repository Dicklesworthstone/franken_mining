//! Freeboard tailings GISTM evidence matrix and B-bar rate-of-rise TARP CLI slice (`BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! No-claim boundary (`INV-002`, `NONGOAL-007`): assembles GISTM requirement evidence states (capping
//! draft documents) and computes pore-pressure ratio `B_bar = Δu / Δσ_v` as an indicator (never a
//! liquefaction criterion). Supplies no regulatory compliance claim or geotechnical signoff.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_evidence::{KnowledgeState, Refusal};
use fmine_registry::toml_subset::TomlDoc;
use fmine_tailings::closure::{
    AroActivityLine, ClosureAuditInput, ClosureInventoryItem, ClosureMeasurandAmount,
    ClosureMeasurandKind, HazardousInventoryKind, TailingsRunwayInput, evaluate_closure_audit,
    evaluate_tailings_runway,
};
use fmine_tailings::codisposal::{
    BbarTarpInput, BbarTarpState, PiezometerBbarReading, evaluate_bbar_rate_of_rise_tarp,
};
use fmine_tailings::gistm::{
    ConsequenceClass, DocApproval, FacilityProfile, GistmCellEvidence, GistmMatrixInput,
    evaluate_gistm_matrix,
};
use fmine_tailings::water::{
    AveragingWindow, ChemicalLimitCheckInput, WaterChemBasis, check_chemical_basis_limit,
};
use fmine_units::Qty;

use crate::geotech::{
    SliceInput, default_next_actions, fmt_f64, fmt_opt_f64, invalid_input, load_worksheet,
    row_opt_bool, row_opt_f64, row_opt_str, row_req_f64, row_req_str, row_req_u64, top_opt_f64,
    top_req_str, top_req_u64,
};
use crate::{Envelope, json_string as js};

pub(super) const VERB: &str = "tailings gistm";
pub(super) const USAGE: &str =
    "tailings gistm (--synthetic [--water] [--closure] | --input <worksheet.toml>)";
pub(super) const SCHEMA: &str = "fmine.tailings-gistm.v1";

const NO_CLAIM: &str = "Assembles declared synthetic or worksheet GISTM evidence matrices, B-bar pore-pressure indicators (never a liquefaction criterion, NONGOAL-007), optional chemical-basis water checks (E322-E324), and three-measurand closure/runway audits (BD-304) only. Supplies no regulatory compliance claim or geotechnical signoff (INV-002).";

/// Parsed options for `fmine tailings gistm` (`BD-9VSU`, `BD-303`, `BD-304`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailingsOptions {
    pub input: SliceInput,
    pub include_water: bool,
    pub include_closure: bool,
}

pub(super) fn parse(words: &[String]) -> Result<TailingsOptions, String> {
    let err = || format!("expected 'fmine {USAGE}'");
    if words.first().map(String::as_str) != Some("tailings")
        || words.get(1).map(String::as_str) != Some("gistm")
    {
        return Err(err());
    }
    let mut input: Option<SliceInput> = None;
    let mut include_water = false;
    let mut include_closure = false;
    let mut i = 2usize;
    while i < words.len() {
        match words[i].as_str() {
            "--synthetic" => {
                if input.is_some() {
                    return Err(err());
                }
                input = Some(SliceInput::Synthetic);
                i += 1;
            }
            "--input" => {
                if input.is_some() {
                    return Err(err());
                }
                let path = words.get(i + 1).ok_or_else(err)?;
                if path.trim().is_empty() || path.starts_with("--") {
                    return Err(err());
                }
                input = Some(SliceInput::Worksheet(PathBuf::from(path)));
                i += 2;
            }
            "--water" => {
                if include_water {
                    return Err(err());
                }
                include_water = true;
                i += 1;
            }
            "--closure" => {
                if include_closure {
                    return Err(err());
                }
                include_closure = true;
                i += 1;
            }
            _ => return Err(err()),
        }
    }
    let input = input.ok_or_else(err)?;
    Ok(TailingsOptions {
        input,
        include_water,
        include_closure,
    })
}

fn knowledge_str(k: KnowledgeState) -> &'static str {
    match k {
        KnowledgeState::Known => "known",
        KnowledgeState::Estimated => "estimated",
        KnowledgeState::Unknown => "unknown",
        KnowledgeState::Conflicted => "conflicted",
        KnowledgeState::Stale => "stale",
        KnowledgeState::NotObservable => "not_observable",
        KnowledgeState::Redacted => "redacted",
        KnowledgeState::Indeterminate => "indeterminate",
        KnowledgeState::NotApplicable => "not_applicable",
    }
}

fn bbar_state_str(s: BbarTarpState) -> &'static str {
    match s {
        BbarTarpState::NotTriggered => "not_triggered",
        BbarTarpState::Triggered => "triggered",
        BbarTarpState::Indeterminate => "indeterminate",
    }
}

fn synthetic_inputs() -> (GistmMatrixInput, BbarTarpInput) {
    let matrix = GistmMatrixInput {
        company_id: "SYN-ISSUER".to_string(),
        requirement_count: 3,
        facilities: vec![FacilityProfile {
            facility_id: "SYN-TSF-01".to_string(),
            site_id: "SYN-SITE-01".to_string(),
            consequence_class: Some(ConsequenceClass::VeryHigh),
            not_constructed_design_stage: false,
        }],
        cells: vec![
            GistmCellEvidence {
                facility_id: "SYN-TSF-01".to_string(),
                requirement_number: 1,
                document_ref: Some("DOC-GISTM-REQ-01-R2".to_string()),
                approval: DocApproval::Approved,
                has_source_conflict: false,
                is_stale: false,
                attested_not_applicable: false,
            },
            GistmCellEvidence {
                facility_id: "SYN-TSF-01".to_string(),
                requirement_number: 2,
                document_ref: Some("DOC-GISTM-REQ-02-DRAFT".to_string()),
                approval: DocApproval::Draft,
                has_source_conflict: false,
                is_stale: false,
                attested_not_applicable: false,
            },
            GistmCellEvidence {
                facility_id: "SYN-TSF-01".to_string(),
                requirement_number: 3,
                document_ref: Some("DOC-GISTM-REQ-03-R1".to_string()),
                approval: DocApproval::Approved,
                has_source_conflict: false,
                is_stale: false,
                attested_not_applicable: false,
            },
        ],
    };
    let bbar = BbarTarpInput {
        facility_id: "SYN-TSF-01".to_string(),
        raise_height_m: Qty::new(2.5),
        fill_unit_weight_kn_m3: Qty::new(20.0),
        piezometers: vec![
            PiezometerBbarReading {
                piezometer_id: "TSF-VWP-01".to_string(),
                delta_u_kpa: Some(Qty::new(12.5)),
                age_seconds: 1800,
                max_staleness_seconds: 86_400,
                b_bar_crit: Qty::new(0.45),
                linked_fos_jacobian_per_kpa: Some(Qty::new(-0.0042)),
            },
            PiezometerBbarReading {
                piezometer_id: "TSF-VWP-02".to_string(),
                delta_u_kpa: Some(Qty::new(15.0)),
                age_seconds: 1800,
                max_staleness_seconds: 86_400,
                b_bar_crit: Qty::new(0.45),
                linked_fos_jacobian_per_kpa: Some(Qty::new(-0.0038)),
            },
        ],
    };
    (matrix, bbar)
}

fn parse_consequence(raw: &str) -> Result<ConsequenceClass, Refusal> {
    match raw {
        "low" => Ok(ConsequenceClass::Low),
        "significant" => Ok(ConsequenceClass::Significant),
        "high" => Ok(ConsequenceClass::High),
        "very_high" => Ok(ConsequenceClass::VeryHigh),
        "extreme" => Ok(ConsequenceClass::Extreme),
        other => Err(invalid_input(format!(
            "unknown consequence_class '{other}' (expected low|significant|high|very_high|extreme)"
        ))),
    }
}

fn parse_worksheet(doc: &TomlDoc) -> Result<(GistmMatrixInput, Option<BbarTarpInput>), Refusal> {
    let company_id = top_req_str(doc, "company_id")?.to_string();
    let requirement_count = u16::try_from(top_req_u64(doc, "requirement_count")?)
        .map_err(|_| invalid_input("requirement_count overflows u16"))?;
    let mut facilities = Vec::new();
    for row in doc.rows_of("facility") {
        let cc = match row_opt_str(row, "consequence_class")? {
            Some(s) if !s.trim().is_empty() => Some(parse_consequence(s)?),
            _ => None,
        };
        facilities.push(FacilityProfile {
            facility_id: row_req_str(row, "facility_id")?.to_string(),
            site_id: row_req_str(row, "site_id")?.to_string(),
            consequence_class: cc,
            not_constructed_design_stage: row_opt_bool(row, "not_constructed_design_stage", false)?,
        });
    }
    let mut cells = Vec::new();
    for row in doc.rows_of("cell") {
        let approval = match row_req_str(row, "approval")? {
            "approved" => DocApproval::Approved,
            "draft" => DocApproval::Draft,
            other => {
                return Err(invalid_input(format!(
                    "unknown [[cell]].approval '{other}' (expected approved|draft)"
                )));
            }
        };
        let req_num = u16::try_from(row_req_u64(row, "requirement_number")?)
            .map_err(|_| invalid_input("requirement_number overflows u16"))?;
        let document_ref = row_opt_str(row, "document_ref")?
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string);
        cells.push(GistmCellEvidence {
            facility_id: row_req_str(row, "facility_id")?.to_string(),
            requirement_number: req_num,
            document_ref,
            approval,
            has_source_conflict: row_opt_bool(row, "has_source_conflict", false)?,
            is_stale: row_opt_bool(row, "is_stale", false)?,
            attested_not_applicable: row_opt_bool(row, "attested_not_applicable", false)?,
        });
    }
    let matrix = GistmMatrixInput {
        company_id,
        requirement_count,
        facilities,
        cells,
    };

    let piezo_rows: Vec<_> = doc.rows_of("piezometer").collect();
    if piezo_rows.is_empty() {
        return Ok((matrix, None));
    }
    let facility_id = top_req_str(doc, "bbar_facility_id")?.to_string();
    let raise_height_m = top_opt_f64(doc, "raise_height_m")?
        .ok_or_else(|| invalid_input("missing required top-level key 'raise_height_m'"))?;
    let fill_unit_weight_kn_m3 = top_opt_f64(doc, "fill_unit_weight_kn_m3")?
        .ok_or_else(|| invalid_input("missing required top-level key 'fill_unit_weight_kn_m3'"))?;
    let mut piezometers = Vec::with_capacity(piezo_rows.len());
    for row in piezo_rows {
        piezometers.push(PiezometerBbarReading {
            piezometer_id: row_req_str(row, "piezometer_id")?.to_string(),
            delta_u_kpa: row_opt_f64(row, "delta_u_kpa")?.map(Qty::new),
            age_seconds: row_req_u64(row, "age_seconds")?,
            max_staleness_seconds: row_req_u64(row, "max_staleness_seconds")?,
            b_bar_crit: Qty::new(row_req_f64(row, "b_bar_crit")?),
            linked_fos_jacobian_per_kpa: row_opt_f64(row, "linked_fos_jacobian_per_kpa")?
                .map(Qty::new),
        });
    }
    Ok((
        matrix,
        Some(BbarTarpInput {
            facility_id,
            raise_height_m: Qty::new(raise_height_m),
            fill_unit_weight_kn_m3: Qty::new(fill_unit_weight_kn_m3),
            piezometers,
        }),
    ))
}

fn synthetic_water_check() -> ChemicalLimitCheckInput {
    ChemicalLimitCheckInput {
        sample_id: "SYN-GW-MON-04".to_string(),
        sample_basis: WaterChemBasis::NitrateAsN,
        sample_value_mg_l: Qty::new(9.5),
        sample_window: AveragingWindow::MonthlyMean,
        limit_basis: WaterChemBasis::NitrateAsNo3,
        limit_value_mg_l: Qty::new(50.0),
        limit_window: AveragingWindow::MonthlyMean,
        allow_explicit_stoichiometric_conversion: true,
    }
}

fn synthetic_closure_inputs() -> (ClosureAuditInput, TailingsRunwayInput) {
    let audit = ClosureAuditInput {
        site_id: "SYN-SITE-01".to_string(),
        regulator_bond: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::RegulatorBond,
            undiscounted_usd_m: Qty::new(420.0),
            discounted_usd_m: None,
            ownership_basis: "100%_project".to_string(),
            source_citation: "SYN-REG-BOND-2026".to_string(),
        }),
        ifrs_provision: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::IfrsProvisionIas37,
            undiscounted_usd_m: Qty::new(280.0),
            discounted_usd_m: Some(Qty::new(195.0)),
            ownership_basis: "100%_project".to_string(),
            source_citation: "SYN-IAS37-NOTE-2026".to_string(),
        }),
        stochastic_lom_estimate: Some(ClosureMeasurandAmount {
            kind: ClosureMeasurandKind::StochasticClosureEstimate,
            undiscounted_usd_m: Qty::new(160.0),
            discounted_usd_m: Some(Qty::new(118.0)),
            ownership_basis: "100%_project".to_string(),
            source_citation: "SYN-LOM-CLOSURE-2026".to_string(),
        }),
        inventory_items: vec![
            ClosureInventoryItem {
                item_id: "INV-HG-01".to_string(),
                kind: HazardousInventoryKind::HazardousByproduct,
                description: "Synthetic stored mercury flasks".to_string(),
                source_citation: "SYN-INV-01".to_string(),
            },
            ClosureInventoryItem {
                item_id: "INV-TSF-01".to_string(),
                kind: HazardousInventoryKind::EngineeredStructure,
                description: "SYN-TSF-01 embankment and spillway".to_string(),
                source_citation: "SYN-INV-02".to_string(),
            },
        ],
        aro_lines: vec![
            AroActivityLine {
                line_id: "ARO-01".to_string(),
                covered_item_id: "INV-HG-01".to_string(),
                activity: "Stabilization and licensed disposal".to_string(),
            },
            AroActivityLine {
                line_id: "ARO-02".to_string(),
                covered_item_id: "INV-TSF-01".to_string(),
                activity: "Cover placement and spillway armouring".to_string(),
            },
        ],
    };
    let runway = TailingsRunwayInput {
        facility_id: "SYN-TSF-01".to_string(),
        as_of_year: 2026,
        permitted_capacity_mm3: Qty::new(120.0),
        deposited_to_date_mm3: Qty::new(62.0),
        annual_dry_tonnes_mt: Qty::new(6.8),
        settled_dry_density_t_m3: Qty::new(1.45),
        reserved_water_and_freeboard_mm3: Qty::new(8.0),
    };
    (audit, runway)
}

pub(super) fn execute(opts: &TailingsOptions, root: &Path) -> Envelope {
    if matches!(opts.input, SliceInput::Worksheet(_))
        && (opts.include_water || opts.include_closure)
    {
        let mut env = Envelope::refused(
            VERB,
            invalid_input(
                "tailings gistm --water and --closure require --synthetic (never silently substitute synthetic water/closure fixtures into a worksheet run)",
            ),
            default_next_actions(),
        );
        env.no_claim = Some(NO_CLAIM);
        return env;
    }
    let (mode, source_json, matrix_in, bbar_in) = match &opts.input {
        SliceInput::Synthetic => {
            let (m, b) = synthetic_inputs();
            ("synthetic", "null".to_string(), m, Some(b))
        }
        SliceInput::Worksheet(path) => {
            match load_worksheet(root, path, "tailings worksheet", SCHEMA)
                .and_then(|(doc, src)| parse_worksheet(&doc).map(|(m, b)| (src, m, b)))
            {
                Ok((src, m, b)) => ("worksheet", src, m, b),
                Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
            }
        }
    };

    let matrix_rep = match evaluate_gistm_matrix(&matrix_in) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };
    let bbar_rep = match bbar_in {
        Some(ref b) => match evaluate_bbar_rate_of_rise_tarp(b) {
            Ok(r) => Some(r),
            Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
        },
        None => None,
    };
    let water_rep = if opts.include_water {
        match check_chemical_basis_limit(&synthetic_water_check()) {
            Ok(r) => Some(r),
            Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
        }
    } else {
        None
    };
    let closure_rep = if opts.include_closure {
        let (a_in, r_in) = synthetic_closure_inputs();
        let audit = match evaluate_closure_audit(&a_in) {
            Ok(r) => r,
            Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
        };
        let runway = match evaluate_tailings_runway(&r_in) {
            Ok(r) => r,
            Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
        };
        Some((audit, runway))
    } else {
        None
    };

    let cells_json = matrix_rep
        .cells
        .iter()
        .map(|c| {
            format!(
                "{{\"facility_id\":{},\"requirement_number\":{},\"knowledge_state\":{},\"draft_capped\":{},\"note\":{}}}",
                js(&c.facility_id),
                c.requirement_number,
                js(knowledge_str(c.knowledge_state)),
                c.draft_capped,
                js(&c.note),
            )
        })
        .collect::<Vec<_>>()
        .join(",");

    let bbar_json = match &bbar_rep {
        Some(b) => {
            let ps = b
                .piezometers
                .iter()
                .map(|p| {
                    format!(
                        "{{\"piezometer_id\":{},\"b_bar\":{},\"b_bar_crit\":{},\"exceeded\":{},\"linearized_delta_fos\":{}}}",
                        js(&p.piezometer_id),
                        fmt_f64(p.b_bar.value()),
                        fmt_f64(p.b_bar_crit.value()),
                        p.exceeded,
                        fmt_opt_f64(p.linearized_delta_fos.map(Qty::value)),
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{{\"facility_id\":{},\"delta_sigma_v_kpa\":{},\"max_b_bar\":{},\"state\":{},\"escalates_notification\":{},\"total_linearized_delta_fos\":{},\"is_liquefaction_criterion\":{},\"piezometers\":[{ps}],\"digest_hex\":{}}}",
                js(&b.facility_id),
                fmt_f64(b.delta_sigma_v_kpa.value()),
                fmt_f64(b.max_b_bar.value()),
                js(bbar_state_str(b.state)),
                b.escalates_notification,
                fmt_opt_f64(b.total_linearized_delta_fos.map(Qty::value)),
                b.is_liquefaction_criterion,
                js(&b.digest_hex),
            )
        }
        None => "null".to_string(),
    };
    let water_json = match &water_rep {
        Some(w) => format!(
            "{{\"synthetic_fixture\":true,\"evidence_class\":\"modelled_uncalibrated\",\"sample_id\":{},\"sample_basis\":\"nitrate_as_n\",\"limit_basis\":\"nitrate_as_no3\",\"converted_value_mg_l\":{},\"conversion_factor_applied\":{},\"limit_value_mg_l\":{},\"exceeds_limit\":{},\"reserve_disclosure_claim\":false,\"execution_authorized\":false,\"geotechnical_signoff\":false,\"regulatory_compliance_claim\":{}}}",
            js(&w.sample_id),
            fmt_f64(w.converted_value_mg_l.value()),
            fmt_f64(w.conversion_factor_applied.value()),
            fmt_f64(w.limit_value_mg_l.value()),
            w.exceeds_limit,
            w.regulatory_compliance_claim,
        ),
        None => "null".to_string(),
    };
    let closure_json = match &closure_rep {
        Some((a, r)) => format!(
            "{{\"synthetic_fixture\":true,\"evidence_class\":\"modelled_uncalibrated\",\"audit\":{{\"site_id\":{},\"bond_to_operator_ratio\":{},\"bond_to_ifrs_undiscounted_ratio\":{},\"mapped_inventory_count\":{},\"reserve_disclosure_claim\":false,\"execution_authorized\":false,\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{},\"digest_hex\":{}}},\"runway\":{{\"facility_id\":{},\"remaining_tailings_volume_mm3\":{},\"annual_tailings_volume_mm3\":{},\"runway_years\":{},\"exhaustion_year_estimate\":{},\"capacity_exhausted\":{},\"reserve_disclosure_claim\":false,\"execution_authorized\":false,\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":false,\"digest_hex\":{}}}}}",
            js(&a.site_id),
            fmt_opt_f64(a.bond_to_operator_ratio.map(Qty::value)),
            fmt_opt_f64(a.bond_to_ifrs_undiscounted_ratio.map(Qty::value)),
            a.mapped_inventory_count,
            a.geotechnical_signoff,
            a.regulatory_compliance_claim,
            js(&a.digest_hex),
            js(&r.facility_id),
            fmt_f64(r.remaining_tailings_volume_mm3.value()),
            fmt_f64(r.annual_tailings_volume_mm3.value()),
            fmt_f64(r.runway_years.value()),
            fmt_f64(r.exhaustion_year_estimate.value()),
            r.capacity_exhausted,
            r.geotechnical_signoff,
            js(&r.digest_hex),
        ),
        None => "null".to_string(),
    };

    let payload = format!(
        "{{\"schema\":{},{},\"mode\":{},\"source\":{source_json},\"gistm\":{{\"company_id\":{},\"facility_count\":{},\"requirement_count\":{},\"total_cells\":{},\"resolved_cells\":{},\"unresolved_cells\":{},\"draft_capped_cells\":{},\"resolved_ratio\":{},\"meets_gate_free_01_resolution_bar\":{},\"cells\":[{cells_json}],\"digest_hex\":{}}},\"bbar_tarp\":{bbar_json},\"water\":{water_json},\"closure\":{closure_json}}}",
        js(SCHEMA),
        crate::authority_fields_json(),
        js(mode),
        js(&matrix_rep.company_id),
        matrix_rep.facility_count,
        matrix_rep.requirement_count,
        matrix_rep.total_cells,
        matrix_rep.resolved_cells,
        matrix_rep.unresolved_cells,
        matrix_rep.draft_capped_cells,
        fmt_f64(matrix_rep.resolved_ratio.value()),
        matrix_rep.meets_gate_free_01_resolution_bar,
        js(&matrix_rep.digest_hex),
    );
    let mut md = format!(
        "# Freeboard GISTM & B-bar TARP (`{}`)\n\n- Mode: `{mode}`\n- GISTM cells: `{}`/`{}` resolved (`{}` draft-capped, digest `{}`)\n",
        matrix_rep.company_id,
        matrix_rep.resolved_cells,
        matrix_rep.total_cells,
        matrix_rep.draft_capped_cells,
        matrix_rep.digest_hex,
    );
    if let Some(b) = &bbar_rep {
        let _ = writeln!(
            md,
            "- B-bar TARP (`{}`): state `{}`, max `B_bar = {}`, `is_liquefaction_criterion = {}` (digest `{}`)",
            b.facility_id,
            bbar_state_str(b.state),
            fmt_f64(b.max_b_bar.value()),
            b.is_liquefaction_criterion,
            b.digest_hex,
        );
    }
    if let Some(w) = &water_rep {
        let _ = writeln!(
            md,
            "- Water basis check (`{}`): converted `{} mg/L` NO3 (factor `{}`), limit `{} mg/L`, exceeds `{}`",
            w.sample_id,
            fmt_f64(w.converted_value_mg_l.value()),
            fmt_f64(w.conversion_factor_applied.value()),
            fmt_f64(w.limit_value_mg_l.value()),
            w.exceeds_limit,
        );
    }
    if let Some((a, r)) = &closure_rep {
        let _ = writeln!(
            md,
            "- Closure & runway (`{}` / `{}`): mapped inventory `{}`, remaining `{} Mm³`, runway `{} yr` (digests `{}` / `{}`)",
            a.site_id,
            r.facility_id,
            a.mapped_inventory_count,
            fmt_f64(r.remaining_tailings_volume_mm3.value()),
            fmt_f64(r.runway_years.value()),
            a.digest_hex,
            r.digest_hex,
        );
    }
    let _ = writeln!(md, "\n{NO_CLAIM}");

    let mut env = Envelope::ok(VERB, payload, default_next_actions());
    env.certificate = Some(matrix_rep.digest_hex);
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_string()).collect()
    }

    #[test]
    fn tailings_gistm_water_and_closure_flags_replay_and_refuse_worksheets() {
        let base = parse(&s(&["tailings", "gistm", "--synthetic"])).expect("base");
        assert!(!base.include_water && !base.include_closure);
        let b_env = execute(&base, Path::new("."));
        assert_eq!(b_env.status, "ok");
        assert!(b_env.payload_json.contains("\"water\":null"));
        assert!(b_env.payload_json.contains("\"closure\":null"));

        let both = parse(&s(&[
            "tailings",
            "gistm",
            "--closure",
            "--synthetic",
            "--water",
        ]))
        .expect("both");
        assert!(both.include_water && both.include_closure);
        assert!(
            parse(&s(&[
                "tailings",
                "gistm",
                "--synthetic",
                "--water",
                "--water"
            ]))
            .is_err()
        );
        assert!(parse(&s(&["tailings", "gistm", "--closure"])).is_err());

        let e1 = execute(&both, Path::new("."));
        let e2 = execute(&both, Path::new("."));
        assert_eq!(e1.status, "ok");
        assert_eq!(e1.payload_json, e2.payload_json);
        assert!(e1.payload_json.contains("\"conversion_factor_applied\":"));
        assert!(e1.payload_json.contains("\"mapped_inventory_count\":2"));
        assert!(e1.payload_json.contains("\"runway_years\":"));
        assert!(e1.payload_json.contains("\"synthetic_fixture\":true"));
        assert!(
            e1.payload_json
                .contains("\"regulatory_compliance_claim\":false")
        );
        assert!(e1.payload_json.contains("\"geotechnical_signoff\":false"));

        for flag in ["--water", "--closure"] {
            let ws =
                parse(&s(&["tailings", "gistm", "--input", "site_tsf.toml", flag])).expect("ws");
            let ref_env = execute(&ws, Path::new("."));
            assert_eq!(ref_env.status, "refused");
            assert_eq!(
                ref_env.refusal.as_ref().map(|r| r.code),
                Some("FMINE-REF-105")
            );
            assert_eq!(ref_env.no_claim, Some(NO_CLAIM));
        }
    }
}
