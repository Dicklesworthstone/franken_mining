//! Determinism: BitwisePortable
//! Target-disclosure resource-statement identity verification, refusing cut-off fixed-point
//! solver, and registered price-deck comparison (`BD-350.S3` / `bd-gqu3.2`, plan §15, §23.2,
//! `E143`, `E182`, `E606`).
//!
//! Every verdict is descriptive (`"reproduces"` or `"does not reproduce under the stated inputs"`),
//! never `"the issuer is wrong"`, and never classifies a mineral resource or reserve (`INV-002`).
//! Zero bare `f64` parameters cross any public function boundary (`L-6`), and recovery values
//! outside `(0, 100]%` are always refused — never clamped.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use fmine_core::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_numerics::exact_feas::{
    self, BlameOutcome, Cell, Certificate, Closure, ComponentBlame, Construction, Convention,
    Identity, IdentityKind, Outcome, Rat, Rules, Scope,
};
use fmine_numerics::{RootError, brent_root};
use fmine_units::{
    Contained, ExactQty, Grade, MassFraction, Neutral, OZ_PER_ST_TO_G_PER_T_DEN,
    OZ_PER_ST_TO_G_PER_T_NUM, Qty, TROY_OZ_TO_GRAMS_DEN, TROY_OZ_TO_GRAMS_NUM,
};

use crate::EconError;

/// Exact statutory ratio `short ton / metric tonne` = `907.18474 kg / 1000 kg`.
pub const SHORT_TON_TO_TONNE_NUM: i128 = 907_184_740;
pub const SHORT_TON_TO_TONNE_DEN: i128 = 1_000_000_000;

/// Non-claim disclosure notice attached to every resource-check output (`INV-002`).
pub const RESOURCE_NO_CLAIM: &str = "Descriptive check of stated resource-table inputs and cut-off equations from public documents; never classifies a mineral resource or reserve, never asserts an issuer is wrong, and implies no affiliation.";

/// Explicit mass unit for a resource-statement tonnage cell (no implicit conversions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MassUnit {
    Tonnes,
    Kt,
    Mt,
    ShortTons,
    Kst,
    Mst,
}

impl MassUnit {
    /// Canonical unit string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tonnes => "t",
            Self::Kt => "kt",
            Self::Mt => "Mt",
            Self::ShortTons => "st",
            Self::Kst => "kst",
            Self::Mst => "Mst",
        }
    }

    /// Exact number of metric tonnes represented by one unit of `self`.
    pub fn tonnes_per_unit(self) -> Result<ExactQty, EconError> {
        let st = ExactQty::new(SHORT_TON_TO_TONNE_NUM, SHORT_TON_TO_TONNE_DEN)?;
        let k = ExactQty::from_integer(1_000);
        let m = ExactQty::from_integer(1_000_000);
        Ok(match self {
            Self::Tonnes => ExactQty::from_integer(1),
            Self::Kt => k,
            Self::Mt => m,
            Self::ShortTons => st,
            Self::Kst => st.checked_mul(k)?,
            Self::Mst => st.checked_mul(m)?,
        })
    }
}

/// Explicit grade unit for a resource-statement grade cell (no implicit conversions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GradeUnit {
    GramsPerTonne,
    TroyOzPerShortTon,
}

impl GradeUnit {
    /// Canonical unit string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GramsPerTonne => "g/t",
            Self::TroyOzPerShortTon => "oz/st",
        }
    }

    /// Exact `g/t` equivalent of one unit of `self` (`240/7` for `oz/st`).
    pub fn gpt_per_unit(self) -> Result<ExactQty, EconError> {
        Ok(match self {
            Self::GramsPerTonne => ExactQty::from_integer(1),
            Self::TroyOzPerShortTon => {
                ExactQty::new(OZ_PER_ST_TO_G_PER_T_NUM, OZ_PER_ST_TO_G_PER_T_DEN)?
            }
        })
    }
}

/// Explicit metal-content unit for a resource-statement metal cell (no implicit conversions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MetalUnit {
    Grams,
    Kilograms,
    TroyOz,
    Koz,
    Moz,
}

impl MetalUnit {
    /// Canonical unit string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Grams => "g",
            Self::Kilograms => "kg",
            Self::TroyOz => "oz",
            Self::Koz => "koz",
            Self::Moz => "Moz",
        }
    }

    /// Exact number of grams represented by one unit of `self`.
    pub fn grams_per_unit(self) -> Result<ExactQty, EconError> {
        let toz = ExactQty::new(TROY_OZ_TO_GRAMS_NUM, TROY_OZ_TO_GRAMS_DEN)?;
        let k = ExactQty::from_integer(1_000);
        let m = ExactQty::from_integer(1_000_000);
        Ok(match self {
            Self::Grams => ExactQty::from_integer(1),
            Self::Kilograms => k,
            Self::TroyOz => toz,
            Self::Koz => toz.checked_mul(k)?,
            Self::Moz => toz.checked_mul(m)?,
        })
    }
}

/// Exact ratio factor `k` satisfying `grade = k * metal / tonnes` in the declared units.
///
/// Uses only exact statutory constants (`311_034_768 / 10_000_000` g/troy oz, `240 / 7` g/t per
/// oz/st, `907_184_740 / 1_000_000_000` t/st). Never converts units implicitly.
pub fn tonnes_grade_metal_ratio_factor(
    mass_unit: MassUnit,
    grade_unit: GradeUnit,
    metal_unit: MetalUnit,
) -> Result<ExactQty, EconError> {
    let g_per_metal = metal_unit.grams_per_unit()?;
    let t_per_mass = mass_unit.tonnes_per_unit()?;
    let gpt_per_grade = grade_unit.gpt_per_unit()?;
    let denom = t_per_mass.checked_mul(gpt_per_grade)?;
    Ok(g_per_metal.checked_div(denom)?)
}

/// One printed numeric cell in a public resource statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePrintedCell {
    pub locator: String,
    pub sha256: String,
    pub token: String,
    pub printed: ExactQty,
    /// Full rounding step (`2 * half_width`); `0` denotes an exact figure.
    pub step: ExactQty,
    pub scope: Scope,
}

impl ResourcePrintedCell {
    /// Convert to `exact_feas::Cell` after validating non-empty locator and non-negative step.
    pub fn to_feas_cell(&self) -> Result<Cell, EconError> {
        if self.locator.trim().is_empty() || self.sha256.trim().is_empty() {
            return Err(EconError::InvalidDomain {
                field: "cell_provenance",
                detail: "locator and sha256 must be non-empty".to_string(),
            });
        }
        if self.step.signum() < 0 {
            return Err(EconError::InvalidDomain {
                field: "step",
                detail: format!("rounding step must be >= 0 for {}", self.locator),
            });
        }
        Ok(Cell {
            locator: self.locator.clone(),
            sha256: self.sha256.clone(),
            token: self.token.clone(),
            printed: self.printed,
            step: self.step,
            scope: self.scope,
        })
    }
}

/// One resource category row (`tonnes`, `grade`, `contained metal`) with explicit units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceCategoryRow {
    pub category_id: String,
    pub tonnes: ResourcePrintedCell,
    pub mass_unit: MassUnit,
    pub grade: ResourcePrintedCell,
    pub grade_unit: GradeUnit,
    pub metal: ResourcePrintedCell,
    pub metal_unit: MetalUnit,
}

/// One printed category sum (e.g. `Measured + Indicated = M&I`) with explicit common unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategorySumCheck {
    pub id: String,
    pub family: String,
    /// Unit tag shared across total and every summand (mismatch refuses with `FMINE-REF-105`).
    pub unit_tag: String,
    pub total_locator: String,
    /// `(locator, declared_unit_tag)` pairs summed with sign `+1`.
    pub components: Vec<(String, String)>,
}

/// Input to [`check_resource_statement`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceStatementInput {
    pub statement_id: String,
    pub convention: Convention,
    pub sum_construction: Construction,
    pub rows: Vec<ResourceCategoryRow>,
    pub category_sums: Vec<CategorySumCheck>,
}

/// Descriptive outcome for a single connected component of resource identities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceComponentVerdict {
    /// Feasible within stated rounding intervals ("reproduces").
    Feasible { witness: BTreeMap<String, Rat> },
    /// Infeasible with independently checked Farkas/residual certificate and BD-340 S3 blame
    /// ("does not reproduce under the stated inputs").
    Infeasible {
        certificate: Certificate,
        certificate_digest: String,
        blame_conflict_sets: Vec<Vec<String>>,
    },
    /// Indeterminate (e.g. solver cap or bilinear coupling).
    Indeterminate { reason: String },
}

/// Checked component result in [`ResourceStatementReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceComponentReport {
    pub identities: Vec<String>,
    pub cells: Vec<String>,
    pub verdict: ResourceComponentVerdict,
    /// Structured JSON E2E log line (`{"event":"resource_check",...}`).
    pub log_line: String,
}

/// Complete report from [`check_resource_statement`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceStatementReport {
    pub statement_id: String,
    pub identity_count: usize,
    pub feasible_components: usize,
    pub infeasible_components: usize,
    pub indeterminate_components: usize,
    pub components: Vec<ResourceComponentReport>,
    /// Summary E2E log line (`{"event":"resource_summary",...}`).
    pub summary_log_line: String,
    /// Canonical BLAKE3 digest over sorted component outcomes.
    pub report_digest_hex: String,
    /// `INV-002` permanent non-claim fields.
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
    pub no_claim: &'static str,
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn json_str_array(items: &[String]) -> String {
    let mut out = String::from("[");
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(&json_escape(item));
        out.push('"');
    }
    out.push(']');
    out
}

/// Verify resource-statement `tonnes × grade = metal` ratios and category sums on exact rounding
/// intervals using `fmine_numerics::exact_feas` (`BD-340` S1–S3, `BD-350.S3`).
///
/// Refuses implicit unit mismatches (`FMINE-REF-105`), non-positive tonnage intervals, or missing
/// cell locators. Never classifies a resource or reserve (`INV-002`).
pub fn check_resource_statement(
    input: &ResourceStatementInput,
) -> Result<ResourceStatementReport, EconError> {
    if input.statement_id.trim().is_empty() {
        return Err(EconError::InvalidDomain {
            field: "statement_id",
            detail: "statement_id must be non-empty".to_string(),
        });
    }
    if input.rows.is_empty() {
        return Err(EconError::InvalidDomain {
            field: "rows",
            detail: "resource statement requires at least one category row".to_string(),
        });
    }

    let mut cell_map: BTreeMap<String, (Cell, String)> = BTreeMap::new();
    let mut identities: Vec<Identity> = Vec::new();
    let mut rules = Rules::new(input.convention);

    let mut insert_cell = |rc: &ResourcePrintedCell, unit_tag: &str| -> Result<(), EconError> {
        let cell = rc.to_feas_cell()?;
        if let Some((existing, existing_unit)) = cell_map.get(&cell.locator) {
            if existing_unit != unit_tag {
                return Err(EconError::UnitMismatch {
                    detail: format!(
                        "locator '{}' declared with conflicting units '{}' vs '{}'",
                        cell.locator, existing_unit, unit_tag
                    ),
                });
            }
            if existing != &cell {
                return Err(EconError::InvalidDomain {
                    field: "cell",
                    detail: format!(
                        "locator '{}' repeated with differing values/steps",
                        cell.locator
                    ),
                });
            }
        } else {
            cell_map.insert(cell.locator.clone(), (cell, unit_tag.to_string()));
        }
        Ok(())
    };

    for row in &input.rows {
        if row.category_id.trim().is_empty() {
            return Err(EconError::InvalidDomain {
                field: "category_id",
                detail: "category_id must be non-empty".to_string(),
            });
        }
        if row.tonnes.printed.signum() <= 0 {
            return Err(EconError::InvalidDomain {
                field: "tonnes",
                detail: format!("row '{}' tonnes must be positive", row.category_id),
            });
        }
        insert_cell(&row.tonnes, row.mass_unit.as_str())?;
        insert_cell(&row.grade, row.grade_unit.as_str())?;
        insert_cell(&row.metal, row.metal_unit.as_str())?;

        let factor =
            tonnes_grade_metal_ratio_factor(row.mass_unit, row.grade_unit, row.metal_unit)?;
        identities.push(Identity {
            id: format!("metal_balance:{}", row.category_id),
            family: "resource_metal_balance".to_string(),
            closure: Closure::Definitional,
            kind: IdentityKind::Ratio {
                rate: row.grade.locator.clone(),
                num: row.metal.locator.clone(),
                den: row.tonnes.locator.clone(),
                factor,
            },
        });
    }

    for sum in &input.category_sums {
        if sum.id.trim().is_empty() || sum.family.trim().is_empty() || sum.components.is_empty() {
            return Err(EconError::InvalidDomain {
                field: "category_sums",
                detail: "sum check requires non-empty id, family, and components".to_string(),
            });
        }
        let Some((_, total_unit)) = cell_map.get(&sum.total_locator) else {
            return Err(EconError::InvalidDomain {
                field: "total_locator",
                detail: format!("unknown total locator '{}'", sum.total_locator),
            });
        };
        if total_unit != &sum.unit_tag {
            return Err(EconError::UnitMismatch {
                detail: format!(
                    "sum '{}': total '{}' has unit '{}' != declared '{}'",
                    sum.id, sum.total_locator, total_unit, sum.unit_tag
                ),
            });
        }
        let mut lines = Vec::with_capacity(sum.components.len());
        let mut signs = Vec::with_capacity(sum.components.len());
        for (loc, comp_unit) in &sum.components {
            if comp_unit != &sum.unit_tag {
                return Err(EconError::UnitMismatch {
                    detail: format!(
                        "sum '{}': component '{}' unit '{}' != total unit '{}' (no implicit conversion)",
                        sum.id, loc, comp_unit, sum.unit_tag
                    ),
                });
            }
            let Some((_, registered_unit)) = cell_map.get(loc) else {
                return Err(EconError::InvalidDomain {
                    field: "component_locator",
                    detail: format!("unknown component locator '{loc}' in sum '{}'", sum.id),
                });
            };
            if registered_unit != &sum.unit_tag {
                return Err(EconError::UnitMismatch {
                    detail: format!(
                        "sum '{}': component '{}' registered unit '{}' != sum unit '{}'",
                        sum.id, loc, registered_unit, sum.unit_tag
                    ),
                });
            }
            lines.push(loc.clone());
            signs.push(1_i8);
        }
        rules = rules.with(&sum.family, input.sum_construction);
        identities.push(Identity {
            id: sum.id.clone(),
            family: sum.family.clone(),
            closure: Closure::Definitional,
            kind: IdentityKind::Sum {
                total: sum.total_locator.clone(),
                lines,
                signs,
            },
        });
    }

    let cells: Vec<Cell> = cell_map.into_values().map(|(c, _)| c).collect();
    let solved =
        exact_feas::solve(&cells, &identities, &rules).map_err(|e| EconError::InvalidDomain {
            field: "exact_feas",
            detail: format!("exact_feas::solve refused: {e}"),
        })?;
    let blamed: Vec<ComponentBlame> =
        exact_feas::blame(&cells, &identities, &rules).map_err(|e| EconError::InvalidDomain {
            field: "exact_feas_blame",
            detail: format!("exact_feas::blame refused: {e}"),
        })?;

    let mut blame_by_key: BTreeMap<Vec<String>, Vec<Vec<String>>> = BTreeMap::new();
    for cb in blamed {
        if let BlameOutcome::Blamed(b) = cb.outcome {
            let sets: Vec<Vec<String>> = b.conflicts.into_iter().map(|cs| cs.cells).collect();
            blame_by_key.insert(cb.identities, sets);
        }
    }

    let mut feasible_components = 0usize;
    let mut infeasible_components = 0usize;
    let mut indeterminate_components = 0usize;
    let mut reports = Vec::with_capacity(solved.len());
    let mut enc = Encoder::new_frame(*b"RSRC", 1);
    enc.put_str(&input.statement_id);
    enc.put_u64(identities.len() as u64);

    for comp in solved {
        let comp_cells: Vec<Cell> = cells
            .iter()
            .filter(|c| comp.cells.binary_search(&c.locator).is_ok())
            .cloned()
            .collect();
        let comp_ids: Vec<Identity> = identities
            .iter()
            .filter(|id| comp.identities.binary_search(&id.id).is_ok())
            .cloned()
            .collect();

        let (verdict, outcome_tag, digest_opt) = match comp.outcome {
            Outcome::Feasible { witness } => {
                feasible_components += 1;
                (
                    ResourceComponentVerdict::Feasible { witness },
                    "feasible",
                    None,
                )
            }
            Outcome::Infeasible { certificate } => {
                exact_feas::check_certificate(&comp_cells, &comp_ids, &rules, &certificate)
                    .map_err(|e| EconError::InvalidDomain {
                        field: "certificate",
                        detail: format!("infeasibility certificate check failed: {}", e.0),
                    })?;
                let digest =
                    exact_feas::certificate_digest(&comp_cells, &comp_ids, &rules, &certificate)
                        .map_err(|e| EconError::InvalidDomain {
                            field: "certificate_digest",
                            detail: format!("certificate_digest failed: {e}"),
                        })?;
                let blame_sets = blame_by_key
                    .get(&comp.identities)
                    .cloned()
                    .unwrap_or_default();
                infeasible_components += 1;
                (
                    ResourceComponentVerdict::Infeasible {
                        certificate,
                        certificate_digest: digest.clone(),
                        blame_conflict_sets: blame_sets,
                    },
                    "infeasible",
                    Some(digest),
                )
            }
            Outcome::NotRefuted => {
                indeterminate_components += 1;
                (
                    ResourceComponentVerdict::Indeterminate {
                        reason: "relaxation not refuted".to_string(),
                    },
                    "indeterminate",
                    None,
                )
            }
            Outcome::Indeterminate { reason } => {
                indeterminate_components += 1;
                (
                    ResourceComponentVerdict::Indeterminate { reason },
                    "indeterminate",
                    None,
                )
            }
        };

        let id_label = comp.identities.join("+");
        let digest_json = match &digest_opt {
            Some(d) => format!("\"{}\"", json_escape(d)),
            None => "null".to_string(),
        };
        let log_line = format!(
            "{{\"event\":\"resource_check\",\"identity\":\"{}\",\"cells\":{},\"outcome\":\"{}\",\"certificate_digest\":{}}}",
            json_escape(&id_label),
            json_str_array(&comp.cells),
            outcome_tag,
            digest_json
        );
        enc.put_str(&id_label);
        enc.put_str(outcome_tag);
        enc.put_str(digest_opt.as_deref().unwrap_or(""));

        reports.push(ResourceComponentReport {
            identities: comp.identities,
            cells: comp.cells,
            verdict,
            log_line,
        });
    }

    let summary_log_line = format!(
        "{{\"event\":\"resource_summary\",\"identities\":{},\"feasible\":{},\"infeasible\":{},\"refused\":{}}}",
        identities.len(),
        feasible_components,
        infeasible_components,
        indeterminate_components
    );
    let report_digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(ResourceStatementReport {
        statement_id: input.statement_id.clone(),
        identity_count: identities.len(),
        feasible_components,
        infeasible_components,
        indeterminate_components,
        components: reports,
        summary_log_line,
        report_digest_hex,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
        no_claim: RESOURCE_NO_CLAIM,
    })
}

// ---------------------------------------------------------------------------
// Part 2: Refusing Cut-Off Fixed-Point Solver (E182 & general RecoveryCard)
// ---------------------------------------------------------------------------

/// Recovery curve `R(g)` expressed in **percent** `(0, 100]` (`BD-350.S3`).
///
/// Any evaluation outside `(0, 100]%` refuses immediately — never clamped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryCard {
    /// Constant recovery `R(g) = r_pct` (%).
    ConstantPct { r_pct: ExactQty },
    /// Affine-reciprocal recovery `R(g) = a_pct - b_pct_gpt / g` (%) as in TRUG E182
    /// (`R(g) = 100.79 - 155.7 * 0.771 / g`). Since `g * R(g)` is affine in `g`, the fixed point
    /// admits an exact rational closed form.
    AffineReciprocalPct {
        a_pct: ExactQty,
        b_pct_gpt: ExactQty,
    },
    /// Saturating Michaelis-Menten curve `R(g) = r_max_pct * g / (g + half_sat_gpt)` (%).
    SaturatingPct {
        r_max_pct: ExactQty,
        half_sat_gpt: ExactQty,
    },
    /// Quadratic test/empirical curve `R(g) = c0 + c1*g + c2*g^2` (%).
    QuadraticPct {
        c0_pct: ExactQty,
        c1_pct_per_gpt: ExactQty,
        c2_pct_per_gpt2: ExactQty,
    },
}

impl RecoveryCard {
    /// Evaluate `R(g)` in percent at floating-point grade `g > 0`, returning `Err` if outside `(0, 100]`.
    fn eval_pct_f64(&self, g: f64) -> Result<f64, EconError> {
        if !g.is_finite() || g <= 0.0 {
            return Err(EconError::InvalidDomain {
                field: "grade_gpt",
                detail: format!("grade must be finite and > 0, got {g}"),
            });
        }
        let r = match self {
            Self::ConstantPct { r_pct } => r_pct.to_f64(),
            Self::AffineReciprocalPct { a_pct, b_pct_gpt } => {
                a_pct.to_f64() - b_pct_gpt.to_f64() / g
            }
            Self::SaturatingPct {
                r_max_pct,
                half_sat_gpt,
            } => {
                let hs = half_sat_gpt.to_f64();
                if hs < 0.0 || (g + hs) <= 0.0 {
                    return Err(EconError::InvalidDomain {
                        field: "half_sat_gpt",
                        detail: "half_sat_gpt must be >= 0".to_string(),
                    });
                }
                r_max_pct.to_f64() * g / (g + hs)
            }
            Self::QuadraticPct {
                c0_pct,
                c1_pct_per_gpt,
                c2_pct_per_gpt2,
            } => c0_pct.to_f64() + c1_pct_per_gpt.to_f64() * g + c2_pct_per_gpt2.to_f64() * g * g,
        };
        if !r.is_finite() || r <= 0.0 || r > 100.0 {
            return Err(EconError::InvalidDomain {
                field: "recovery_pct",
                detail: format!(
                    "recovery {r}% at grade {g} g/t is outside (0, 100]% (never clamped)"
                ),
            });
        }
        Ok(r)
    }
}

/// Method used to solve `g = cost / (net_per_g * R(g)/100)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutoffMethod {
    ClosedForm,
    RootFinder,
}

impl CutoffMethod {
    /// Canonical E2E log label (`closed_form` or `root`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClosedForm => "closed_form",
            Self::RootFinder => "root",
        }
    }
}

/// Request for [`cutoff_fixed_point`] (zero bare `f64` parameters; L-6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutoffSolveRequest {
    pub cost_usd_per_t: ExactQty,
    pub net_price_usd_per_g: ExactQty,
    pub recovery: RecoveryCard,
    /// Search bracket `[lo, hi]` in `g/t` (used by root-finder path and validated positive).
    pub bracket_lo_gpt: ExactQty,
    pub bracket_hi_gpt: ExactQty,
    /// Root tolerance in `g/t` (`> 0`).
    pub tol_gpt: ExactQty,
    /// Maximum Brent iterations (`>= 1`).
    pub max_iter: usize,
    /// When `true`, forces the refusing bracketed root finder even when a closed form exists.
    pub force_root_finder: bool,
}

/// Converged cut-off fixed-point result (`BD-350.S3`).
#[derive(Debug, Clone, PartialEq)]
pub struct CutoffFixedPointReport {
    /// Non-additive contained cut-off grade in `g/t` dry (`INV-014`).
    pub grade_gpt: Grade<Contained>,
    /// Validated metallurgical recovery fraction in `(0, 1]` (`recovery_pct / 100`).
    pub recovery_fraction: MassFraction,
    /// Exact rational grade when solved via `CutoffMethod::ClosedForm`.
    pub grade_exact_gpt: Option<ExactQty>,
    /// Exact rational recovery (%) when solved via `CutoffMethod::ClosedForm`.
    pub recovery_exact_pct: Option<ExactQty>,
    pub method: CutoffMethod,
    pub iterations: usize,
    /// Residual `|g * R(g)/100 - cost / net_per_g|`.
    pub residual: Qty<Neutral>,
    /// Structured JSON E2E log line (`{"event":"cutoff",...}`).
    pub log_line: String,
    pub reserve_disclosure_claim: bool,
    pub no_claim: &'static str,
}

/// Compute exact net realized gold price in `$/g` from `$/oz`, ad-valorem royalty fraction, and
/// refining cost in `$/oz`, using the statutory troy-ounce factor `311_034_768 / 10_000_000`.
pub fn net_gold_price_usd_per_g(
    gold_usd_per_oz: ExactQty,
    royalty_fraction: ExactQty,
    refining_usd_per_oz: ExactQty,
) -> Result<ExactQty, EconError> {
    let zero = ExactQty::from_integer(0);
    let one = ExactQty::from_integer(1);
    if gold_usd_per_oz.checked_cmp(zero)?.is_le() {
        return Err(EconError::InvalidDomain {
            field: "gold_usd_per_oz",
            detail: "gold price must be > 0".to_string(),
        });
    }
    if royalty_fraction.checked_cmp(zero)?.is_lt() || royalty_fraction.checked_cmp(one)?.is_ge() {
        return Err(EconError::InvalidDomain {
            field: "royalty_fraction",
            detail: "royalty fraction must lie in [0, 1)".to_string(),
        });
    }
    if refining_usd_per_oz.checked_cmp(zero)?.is_lt() {
        return Err(EconError::InvalidDomain {
            field: "refining_usd_per_oz",
            detail: "refining cost must be >= 0".to_string(),
        });
    }
    let after_royalty = gold_usd_per_oz.checked_mul(one.checked_sub(royalty_fraction)?)?;
    let net_per_oz = after_royalty.checked_sub(refining_usd_per_oz)?;
    if net_per_oz.checked_cmp(zero)?.is_le() {
        return Err(EconError::InvalidDomain {
            field: "net_price_usd_per_oz",
            detail: "net realized price after royalty and refining must be > 0".to_string(),
        });
    }
    let g_per_oz = ExactQty::new(TROY_OZ_TO_GRAMS_NUM, TROY_OZ_TO_GRAMS_DEN)?;
    Ok(net_per_oz.checked_div(g_per_oz)?)
}

/// Solve the break-even cut-off fixed point `g = cost / (net_per_g · R(g)/100)` (`BD-350.S3`).
///
/// - For `AffineReciprocalPct` and `ConstantPct` (unless `force_root_finder` is set), evaluates
///   the exact rational closed form.
/// - For general recovery curves (or `force_root_finder == true`), solves via the refusing
///   bracketed root finder (`fmine_numerics::brent_root`).
/// - Refuses on non-positive inputs, recovery outside `(0, 100]%` (never clamped), `NoSignChange`,
///   `NonFinite`, or `NotConverged`.
pub fn cutoff_fixed_point(req: &CutoffSolveRequest) -> Result<CutoffFixedPointReport, EconError> {
    let zero = ExactQty::from_integer(0);
    let hundred = ExactQty::from_integer(100);
    if req.cost_usd_per_t.checked_cmp(zero)?.is_le() {
        return Err(EconError::InvalidDomain {
            field: "cost_usd_per_t",
            detail: "total cost must be > 0".to_string(),
        });
    }
    if req.net_price_usd_per_g.checked_cmp(zero)?.is_le() {
        return Err(EconError::InvalidDomain {
            field: "net_price_usd_per_g",
            detail: "net price per gram must be > 0".to_string(),
        });
    }
    if req.bracket_lo_gpt.checked_cmp(zero)?.is_le()
        || req.bracket_lo_gpt.checked_cmp(req.bracket_hi_gpt)?.is_ge()
    {
        return Err(EconError::InvalidDomain {
            field: "bracket_gpt",
            detail: "bracket must satisfy 0 < bracket_lo_gpt < bracket_hi_gpt".to_string(),
        });
    }
    if req.tol_gpt.checked_cmp(zero)?.is_le() || req.max_iter == 0 {
        return Err(EconError::InvalidDomain {
            field: "solver_params",
            detail: "tol_gpt must be > 0 and max_iter >= 1".to_string(),
        });
    }

    // Exact closed-form path when applicable and not forced to root finder.
    if !req.force_root_finder {
        match req.recovery {
            RecoveryCard::ConstantPct { r_pct } => {
                if r_pct.checked_cmp(zero)?.is_le() || r_pct.checked_cmp(hundred)?.is_gt() {
                    return Err(EconError::InvalidDomain {
                        field: "recovery_pct",
                        detail: "constant recovery must lie in (0, 100]% (never clamped)"
                            .to_string(),
                    });
                }
                let rhs = req
                    .cost_usd_per_t
                    .checked_mul(hundred)?
                    .checked_div(req.net_price_usd_per_g)?;
                let g_exact = rhs.checked_div(r_pct)?;
                let g_f = g_exact.to_f64();
                let r_f = r_pct.to_f64();
                let log_line = format!(
                    "{{\"event\":\"cutoff\",\"g\":{g_f:.6},\"r\":{r_f:.4},\"method\":\"closed_form\",\"outcome\":\"reproduces\"}}"
                );
                let recovery_fraction =
                    MassFraction::new(r_f / 100.0).map_err(|_| EconError::InvalidDomain {
                        field: "recovery_pct",
                        detail: format!("recovery {r_f:.4}% is outside (0, 100]% (never clamped)"),
                    })?;
                return Ok(CutoffFixedPointReport {
                    grade_gpt: Grade::from_g_per_t(g_f),
                    recovery_fraction,
                    grade_exact_gpt: Some(g_exact),
                    recovery_exact_pct: Some(r_pct),
                    method: CutoffMethod::ClosedForm,
                    iterations: 0,
                    residual: Qty::new(0.0),
                    log_line,
                    reserve_disclosure_claim: false,
                    no_claim: RESOURCE_NO_CLAIM,
                });
            }
            RecoveryCard::AffineReciprocalPct { a_pct, b_pct_gpt } => {
                if a_pct.checked_cmp(zero)?.is_le() {
                    return Err(EconError::InvalidDomain {
                        field: "a_pct",
                        detail: "affine recovery intercept a_pct must be > 0".to_string(),
                    });
                }
                // g * (a_pct - b_pct_gpt / g) = 100 * cost / net  =>  g = (100 * cost / net + b_pct_gpt) / a_pct
                let target_pct_gpt = req
                    .cost_usd_per_t
                    .checked_mul(hundred)?
                    .checked_div(req.net_price_usd_per_g)?;
                let g_exact = target_pct_gpt.checked_add(b_pct_gpt)?.checked_div(a_pct)?;
                if g_exact.checked_cmp(zero)?.is_le() {
                    return Err(EconError::InvalidDomain {
                        field: "grade_gpt",
                        detail: "closed-form cut-off grade is non-positive".to_string(),
                    });
                }
                let r_exact = a_pct.checked_sub(b_pct_gpt.checked_div(g_exact)?)?;
                if r_exact.checked_cmp(zero)?.is_le() || r_exact.checked_cmp(hundred)?.is_gt() {
                    return Err(EconError::InvalidDomain {
                        field: "recovery_pct",
                        detail: format!(
                            "closed-form recovery {:.4}% is outside (0, 100]% (never clamped)",
                            r_exact.to_f64()
                        ),
                    });
                }
                let g_f = g_exact.to_f64();
                let r_f = r_exact.to_f64();
                let log_line = format!(
                    "{{\"event\":\"cutoff\",\"g\":{g_f:.6},\"r\":{r_f:.4},\"method\":\"closed_form\",\"outcome\":\"reproduces\"}}"
                );
                let recovery_fraction =
                    MassFraction::new(r_f / 100.0).map_err(|_| EconError::InvalidDomain {
                        field: "recovery_pct",
                        detail: format!(
                            "closed-form recovery {r_f:.4}% is outside (0, 100]% (never clamped)"
                        ),
                    })?;
                return Ok(CutoffFixedPointReport {
                    grade_gpt: Grade::from_g_per_t(g_f),
                    recovery_fraction,
                    grade_exact_gpt: Some(g_exact),
                    recovery_exact_pct: Some(r_exact),
                    method: CutoffMethod::ClosedForm,
                    iterations: 0,
                    residual: Qty::new(0.0),
                    log_line,
                    reserve_disclosure_claim: false,
                    no_claim: RESOURCE_NO_CLAIM,
                });
            }
            RecoveryCard::SaturatingPct { .. } | RecoveryCard::QuadraticPct { .. } => {}
        }
    }

    // General refusing bracketed root-finder path (`fmine_numerics::brent_root`).
    let lo = req.bracket_lo_gpt.to_f64();
    let hi = req.bracket_hi_gpt.to_f64();
    let tol = req.tol_gpt.to_f64();
    let target = req.cost_usd_per_t.to_f64() / req.net_price_usd_per_g.to_f64();
    if !lo.is_finite() || !hi.is_finite() || !tol.is_finite() || !target.is_finite() {
        return Err(EconError::InvalidDomain {
            field: "cutoff_f64",
            detail: "non-finite solver input".to_string(),
        });
    }

    // Validate both bracket endpoints strictly before invoking Brent so domain errors surface directly.
    let _ = req.recovery.eval_pct_f64(lo)?;
    let _ = req.recovery.eval_pct_f64(hi)?;

    let mut domain_violation: Option<EconError> = None;
    let root_res = brent_root(lo, hi, tol, req.max_iter, |g| {
        match req.recovery.eval_pct_f64(g) {
            Ok(r_pct) => g * (r_pct / 100.0) - target,
            Err(err) => {
                if domain_violation.is_none() {
                    domain_violation = Some(err);
                }
                f64::NAN
            }
        }
    });

    if let Some(err) = domain_violation {
        return Err(err);
    }

    let root = root_res.map_err(|err| match err {
        RootError::NoSignChange { fa, fb } => EconError::NumericalRootFailed {
            detail: format!("cutoff bracket [{lo}, {hi}] has no sign change (f(a)={fa}, f(b)={fb})"),
        },
        RootError::NonFinite { at } => EconError::NumericalRootFailed {
            detail: format!("cutoff objective non-finite at g={at}"),
        },
        RootError::NotConverged {
            iterations,
            bracket_width,
            f_b,
        } => EconError::NumericalRootFailed {
            detail: format!(
                "cutoff root did not converge in {iterations} iterations (width={bracket_width}, f={f_b})"
            ),
        },
    })?;

    let r_pct = req.recovery.eval_pct_f64(root.x)?;
    let residual = (root.x * (r_pct / 100.0) - target).abs();
    let log_line = format!(
        "{{\"event\":\"cutoff\",\"g\":{:.6},\"r\":{:.4},\"method\":\"root\",\"outcome\":\"reproduces\"}}",
        root.x, r_pct
    );

    let recovery_fraction =
        MassFraction::new(r_pct / 100.0).map_err(|_| EconError::InvalidDomain {
            field: "recovery_pct",
            detail: format!("solved recovery {r_pct:.4}% is outside (0, 100]% (never clamped)"),
        })?;
    Ok(CutoffFixedPointReport {
        grade_gpt: Grade::from_g_per_t(root.x),
        recovery_fraction,
        grade_exact_gpt: None,
        recovery_exact_pct: None,
        method: CutoffMethod::RootFinder,
        iterations: root.iterations,
        residual: Qty::new(residual),
        log_line,
        reserve_disclosure_claim: false,
        no_claim: RESOURCE_NO_CLAIM,
    })
}

// ---------------------------------------------------------------------------
// Part 3: Reasonable-Prospects Price Comparison vs Registered Deck (E143/E606)
// ---------------------------------------------------------------------------

/// Metal commodity for reasonable-prospects price comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProspectMetal {
    GoldUsdPerOz,
    CopperUsdPerLb,
}

/// One registered reserve price-deck row (`FACT E143`, `FACT E606`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredPriceDeckRow {
    pub deck_id: String,
    pub year: u16,
    pub gold_usd_per_oz: ExactQty,
    pub copper_usd_per_lb: ExactQty,
    pub evidence_id: String,
}

/// Barrick's registered annual reserve price decks (`FACT E143` 2020–2025; 2023–2025 also in `E606`).
#[must_use]
pub fn e143_barrick_reserve_decks() -> Vec<RegisteredPriceDeckRow> {
    let row = |year: u16, au: i128, cu_cents: i128, ev: &str| RegisteredPriceDeckRow {
        deck_id: format!("BARRICK-RESERVE-{year}"),
        year,
        gold_usd_per_oz: ExactQty::from_integer(au),
        copper_usd_per_lb: ExactQty::new(cu_cents, 100).unwrap_or(ExactQty::from_integer(0)),
        evidence_id: ev.to_string(),
    };
    vec![
        row(2020, 1_200, 275, "E143"),
        row(2021, 1_200, 275, "E143"),
        row(2022, 1_300, 300, "E143"),
        row(2023, 1_300, 300, "E143/E606"),
        row(2024, 1_400, 300, "E143/E606"),
        row(2025, 1_500, 325, "E143/E606"),
    ]
}

/// Request for [`compare_reasonable_prospects_price`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReasonableProspectsRequest {
    pub metal: ProspectMetal,
    pub statement_price: ExactQty,
    /// Optional statement year; when supplied, also compares directly against that year's deck.
    pub statement_year: Option<u16>,
}

/// Descriptive comparison of a statement's "reasonable prospects" price against registered decks.
///
/// Never a verdict on the target (`is_verdict_on_target == false`, `reserve_disclosure_claim == false`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReasonableProspectsComparison {
    pub metal: ProspectMetal,
    pub statement_price: ExactQty,
    /// All registered decks whose price matches `statement_price` exactly `(deck_id, evidence_id)`.
    pub exact_deck_matches: Vec<(String, String)>,
    /// Reference deck chosen for the delta (same year if present, else nearest-price deck).
    pub reference_deck_id: String,
    pub reference_evidence_id: String,
    pub reference_price: ExactQty,
    /// `statement_price - reference_price` (exact).
    pub signed_delta: ExactQty,
    /// Always `false`: price-deck comparison is descriptive, never a verdict on the target.
    pub is_verdict_on_target: bool,
    pub reserve_disclosure_claim: bool,
    pub no_claim: &'static str,
}

/// Compare a resource statement's reasonable-prospects metal price against registered decks (`E143`).
pub fn compare_reasonable_prospects_price(
    req: &ReasonableProspectsRequest,
    decks: &[RegisteredPriceDeckRow],
) -> Result<ReasonableProspectsComparison, EconError> {
    let zero = ExactQty::from_integer(0);
    if req.statement_price.checked_cmp(zero)?.is_le() {
        return Err(EconError::InvalidDomain {
            field: "statement_price",
            detail: "statement metal price must be > 0".to_string(),
        });
    }
    if decks.is_empty() {
        return Err(EconError::InvalidDomain {
            field: "decks",
            detail: "registered price deck table must be non-empty".to_string(),
        });
    }

    let deck_price = |d: &RegisteredPriceDeckRow| match req.metal {
        ProspectMetal::GoldUsdPerOz => d.gold_usd_per_oz,
        ProspectMetal::CopperUsdPerLb => d.copper_usd_per_lb,
    };

    let mut exact_deck_matches = Vec::new();
    for d in decks {
        if deck_price(d).checked_cmp(req.statement_price)?.is_eq() {
            exact_deck_matches.push((d.deck_id.clone(), d.evidence_id.clone()));
        }
    }

    // Pick same-year deck if present; otherwise pick minimum absolute difference (tie-broken by latest year).
    let ref_deck = if let Some(yr) = req.statement_year {
        decks.iter().find(|d| d.year == yr)
    } else {
        None
    };
    let abs_qty = |x: ExactQty| -> Result<ExactQty, EconError> {
        if x.signum() < 0 {
            Ok(x.checked_neg()?)
        } else {
            Ok(x)
        }
    };

    let chosen = if let Some(d) = ref_deck {
        d
    } else {
        let mut best = &decks[0];
        let mut best_abs = abs_qty(req.statement_price.checked_sub(deck_price(best))?)?;
        for d in &decks[1..] {
            let diff_abs = abs_qty(req.statement_price.checked_sub(deck_price(d))?)?;
            let ord = diff_abs.checked_cmp(best_abs)?;
            if ord.is_lt() || (ord.is_eq() && d.year > best.year) {
                best = d;
                best_abs = diff_abs;
            }
        }
        best
    };

    let reference_price = deck_price(chosen);
    let signed_delta = req.statement_price.checked_sub(reference_price)?;

    Ok(ReasonableProspectsComparison {
        metal: req.metal,
        statement_price: req.statement_price,
        exact_deck_matches,
        reference_deck_id: chosen.deck_id.clone(),
        reference_evidence_id: chosen.evidence_id.clone(),
        reference_price,
        signed_delta,
        is_verdict_on_target: false,
        reserve_disclosure_claim: false,
        no_claim: RESOURCE_NO_CLAIM,
    })
}

// ---------------------------------------------------------------------------
// Part 4: Pure TOML Worksheet Evaluator (`fmine.resource-check.v1`, BD-350.S3)
// ---------------------------------------------------------------------------

/// Canonical worksheet schema for target resource-statement and cut-off checks (`BD-350.S3`).
pub const RESOURCE_WORKSHEET_SCHEMA: &str = "fmine.resource-check.v1";

/// Complete evaluated output of a `fmine.resource-check.v1` TOML worksheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceWorksheetEval {
    pub document: String,
    pub report_digest_hex: String,
    pub feasible_components: usize,
    pub infeasible_components: usize,
    pub payload_json: String,
    pub rendered_markdown: String,
    pub no_claim: &'static str,
}

fn parse_exact_qty_field(raw: &str, field: &'static str) -> Result<ExactQty, EconError> {
    if let Some((num_s, den_s)) = raw.split_once('/') {
        let num = num_s
            .trim()
            .parse::<i128>()
            .map_err(|_| EconError::InvalidDomain {
                field,
                detail: format!("invalid rational numerator in '{raw}'"),
            })?;
        let den = den_s
            .trim()
            .parse::<i128>()
            .map_err(|_| EconError::InvalidDomain {
                field,
                detail: format!("invalid rational denominator in '{raw}'"),
            })?;
        Ok(ExactQty::new(num, den)?)
    } else {
        Ok(ExactQty::from_decimal_str(raw.trim())?)
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (i, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            '#' if !in_quotes => return &line[..i],
            _ => {}
        }
    }
    line
}

fn parse_quoted_toml_str(raw: &str, line_no: usize) -> Result<String, EconError> {
    let t = raw.trim();
    if !(t.starts_with('"') && t.ends_with('"') && t.len() >= 2) {
        return Err(EconError::RegistryParse {
            detail: format!("line {line_no}: expected quoted string value"),
        });
    }
    let inner = &t[1..t.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                _ => {
                    return Err(EconError::RegistryParse {
                        detail: format!("line {line_no}: unsupported escape sequence"),
                    });
                }
            }
        } else if ch.is_control() {
            return Err(EconError::RegistryParse {
                detail: format!("line {line_no}: control character not allowed in string"),
            });
        } else {
            out.push(ch);
        }
    }
    if out.is_empty() || out.trim() != out || out.len() > 4096 {
        return Err(EconError::RegistryParse {
            detail: format!("line {line_no}: non-empty unpadded string <= 4096 bytes required"),
        });
    }
    Ok(out)
}

fn check_allowed_fields(
    map: &BTreeMap<String, String>,
    required: &[&str],
    optional: &[&str],
    context: &str,
) -> Result<(), EconError> {
    for k in map.keys() {
        if !required.contains(&k.as_str()) && !optional.contains(&k.as_str()) {
            return Err(EconError::RegistryParse {
                detail: format!("{context}: unknown field '{k}'"),
            });
        }
    }
    for &req in required {
        if !map.contains_key(req) {
            return Err(EconError::RegistryParse {
                detail: format!("{context}: missing required field '{req}'"),
            });
        }
    }
    Ok(())
}

fn req_str<'a>(map: &'a BTreeMap<String, String>, key: &str) -> Result<&'a str, EconError> {
    map.get(key)
        .map(String::as_str)
        .ok_or_else(|| EconError::RegistryParse {
            detail: format!("missing required field '{key}'"),
        })
}

fn parse_mass_unit_str(s: &str) -> Result<MassUnit, EconError> {
    match s {
        "t" => Ok(MassUnit::Tonnes),
        "kt" => Ok(MassUnit::Kt),
        "Mt" => Ok(MassUnit::Mt),
        "st" => Ok(MassUnit::ShortTons),
        "kst" => Ok(MassUnit::Kst),
        "Mst" => Ok(MassUnit::Mst),
        _ => Err(EconError::UnitMismatch {
            detail: format!("unsupported mass unit '{s}'"),
        }),
    }
}

fn parse_grade_unit_str(s: &str) -> Result<GradeUnit, EconError> {
    match s {
        "g/t" => Ok(GradeUnit::GramsPerTonne),
        "oz/st" => Ok(GradeUnit::TroyOzPerShortTon),
        _ => Err(EconError::UnitMismatch {
            detail: format!("unsupported grade unit '{s}'"),
        }),
    }
}

fn parse_metal_unit_str(s: &str) -> Result<MetalUnit, EconError> {
    match s {
        "g" => Ok(MetalUnit::Grams),
        "kg" => Ok(MetalUnit::Kilograms),
        "oz" => Ok(MetalUnit::TroyOz),
        "koz" => Ok(MetalUnit::Koz),
        "Moz" => Ok(MetalUnit::Moz),
        _ => Err(EconError::UnitMismatch {
            detail: format!("unsupported metal unit '{s}'"),
        }),
    }
}

/// Evaluate a pure `fmine.resource-check.v1` TOML worksheet end-to-end (`BD-350.S3`).
///
/// Performs zero I/O; `source_json` and `sha256_hex` are caller-supplied source provenance.
pub fn evaluate_resource_worksheet_toml(
    toml: &str,
    source_json: &str,
    sha256_hex: &str,
) -> Result<ResourceWorksheetEval, EconError> {
    if sha256_hex.trim().is_empty() {
        return Err(EconError::InvalidDomain {
            field: "sha256_hex",
            detail: "sha256_hex must be non-empty".to_string(),
        });
    }

    let mut top: BTreeMap<String, String> = BTreeMap::new();
    let mut tables: Vec<(String, usize, BTreeMap<String, String>)> = Vec::new();

    for (idx, raw_line) in toml.lines().enumerate() {
        let line_no = idx + 1;
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("[[") && line.ends_with("]]") {
            let name = line[2..line.len() - 2].trim();
            if name.is_empty() {
                return Err(EconError::RegistryParse {
                    detail: format!("line {line_no}: empty table header"),
                });
            }
            tables.push((name.to_string(), line_no, BTreeMap::new()));
            continue;
        }
        let Some((k_raw, v_raw)) = line.split_once('=') else {
            return Err(EconError::RegistryParse {
                detail: format!("line {line_no}: expected 'key = \"value\"'"),
            });
        };
        let key = k_raw.trim();
        if key.is_empty() {
            return Err(EconError::RegistryParse {
                detail: format!("line {line_no}: empty key"),
            });
        }
        let val = parse_quoted_toml_str(v_raw, line_no)?;
        let target = if let Some((_, _, cur)) = tables.last_mut() {
            cur
        } else {
            &mut top
        };
        if target.insert(key.to_string(), val).is_some() {
            return Err(EconError::RegistryParse {
                detail: format!("line {line_no}: duplicate field '{key}'"),
            });
        }
    }

    check_allowed_fields(
        &top,
        &["schema", "document", "evidence"],
        &[
            "convention",
            "sum_construction",
            "prospect_metal",
            "prospect_price",
            "prospect_year",
        ],
        "top",
    )?;
    if req_str(&top, "schema")? != RESOURCE_WORKSHEET_SCHEMA {
        return Err(EconError::RegistryParse {
            detail: format!("expected schema '{RESOURCE_WORKSHEET_SCHEMA}'"),
        });
    }
    let document = req_str(&top, "document")?;
    let evidence = req_str(&top, "evidence")?;
    if !matches!(evidence, "synthetic" | "declared_public") {
        return Err(EconError::RegistryParse {
            detail: format!(
                "{RESOURCE_WORKSHEET_SCHEMA} requires evidence synthetic or declared_public"
            ),
        });
    }
    let convention = match top
        .get("convention")
        .map(String::as_str)
        .unwrap_or("closed")
    {
        "closed" => Convention::Closed,
        "half_up" => Convention::HalfUp,
        "half_down" => Convention::HalfDown,
        "half_even" => Convention::HalfEven,
        "truncate" => Convention::Truncate,
        other => {
            return Err(EconError::RegistryParse {
                detail: format!("unsupported convention '{other}'"),
            });
        }
    };
    let sum_construction = match top
        .get("sum_construction")
        .map(String::as_str)
        .unwrap_or("rounded_once")
    {
        "rounded_once" => Construction::RoundedOnce,
        "component_sum" => Construction::ComponentSum,
        other => {
            return Err(EconError::RegistryParse {
                detail: format!("unsupported sum_construction '{other}'"),
            });
        }
    };

    let mut rows = Vec::new();
    let mut category_sums = Vec::new();
    let mut cutoff_req: Option<CutoffSolveRequest> = None;

    for (tname, line_no, fields) in &tables {
        let ctx = format!("line {line_no} [[{tname}]]");
        match tname.as_str() {
            "row" => {
                check_allowed_fields(
                    fields,
                    &[
                        "category",
                        "tonnes",
                        "tonnes_step",
                        "tonnes_unit",
                        "tonnes_locator",
                        "grade",
                        "grade_step",
                        "grade_unit",
                        "grade_locator",
                        "metal",
                        "metal_step",
                        "metal_unit",
                        "metal_locator",
                    ],
                    &[],
                    &ctx,
                )?;
                let mk = |loc_k: &str,
                          tok_k: &str,
                          step_k: &str|
                 -> Result<ResourcePrintedCell, EconError> {
                    let token = req_str(fields, tok_k)?;
                    Ok(ResourcePrintedCell {
                        locator: req_str(fields, loc_k)?.to_string(),
                        sha256: sha256_hex.to_string(),
                        token: token.to_string(),
                        printed: parse_exact_qty_field(token, "printed")?,
                        step: parse_exact_qty_field(req_str(fields, step_k)?, "step")?,
                        scope: Scope::Pdf,
                    })
                };
                rows.push(ResourceCategoryRow {
                    category_id: req_str(fields, "category")?.to_string(),
                    tonnes: mk("tonnes_locator", "tonnes", "tonnes_step")?,
                    mass_unit: parse_mass_unit_str(req_str(fields, "tonnes_unit")?)?,
                    grade: mk("grade_locator", "grade", "grade_step")?,
                    grade_unit: parse_grade_unit_str(req_str(fields, "grade_unit")?)?,
                    metal: mk("metal_locator", "metal", "metal_step")?,
                    metal_unit: parse_metal_unit_str(req_str(fields, "metal_unit")?)?,
                });
            }
            "sum" => {
                check_allowed_fields(
                    fields,
                    &["id", "family", "unit", "total_locator", "components"],
                    &[],
                    &ctx,
                )?;
                let mut components = Vec::new();
                for pair in req_str(fields, "components")?.split(',') {
                    let trimmed = pair.trim();
                    let Some((loc, unit)) = trimmed.rsplit_once(':') else {
                        return Err(EconError::RegistryParse {
                            detail: format!("{ctx}: component '{trimmed}' must be 'locator:unit'"),
                        });
                    };
                    let (loc, unit) = (loc.trim(), unit.trim());
                    if loc.is_empty() || unit.is_empty() {
                        return Err(EconError::RegistryParse {
                            detail: format!("{ctx}: empty locator or unit in '{trimmed}'"),
                        });
                    }
                    components.push((loc.to_string(), unit.to_string()));
                }
                category_sums.push(CategorySumCheck {
                    id: req_str(fields, "id")?.to_string(),
                    family: req_str(fields, "family")?.to_string(),
                    unit_tag: req_str(fields, "unit")?.to_string(),
                    total_locator: req_str(fields, "total_locator")?.to_string(),
                    components,
                });
            }
            "cutoff" => {
                if cutoff_req.is_some() {
                    return Err(EconError::RegistryParse {
                        detail: format!("{ctx}: at most one [[cutoff]] table is supported"),
                    });
                }
                check_allowed_fields(
                    fields,
                    &[
                        "cost_usd_per_t",
                        "gold_usd_per_oz",
                        "royalty_fraction",
                        "refining_usd_per_oz",
                        "recovery_kind",
                        "param_a",
                        "bracket_lo_gpt",
                        "bracket_hi_gpt",
                    ],
                    &["param_b", "tol_gpt", "max_iter", "force_root_finder"],
                    &ctx,
                )?;
                let net_per_g = net_gold_price_usd_per_g(
                    parse_exact_qty_field(req_str(fields, "gold_usd_per_oz")?, "gold_usd_per_oz")?,
                    parse_exact_qty_field(
                        req_str(fields, "royalty_fraction")?,
                        "royalty_fraction",
                    )?,
                    parse_exact_qty_field(
                        req_str(fields, "refining_usd_per_oz")?,
                        "refining_usd_per_oz",
                    )?,
                )?;
                let param_a = parse_exact_qty_field(req_str(fields, "param_a")?, "param_a")?;
                let recovery = match req_str(fields, "recovery_kind")? {
                    "constant_pct" => RecoveryCard::ConstantPct { r_pct: param_a },
                    "affine_reciprocal_pct" => RecoveryCard::AffineReciprocalPct {
                        a_pct: param_a,
                        b_pct_gpt: parse_exact_qty_field(req_str(fields, "param_b")?, "param_b")?,
                    },
                    "saturating_pct" => RecoveryCard::SaturatingPct {
                        r_max_pct: param_a,
                        half_sat_gpt: parse_exact_qty_field(
                            req_str(fields, "param_b")?,
                            "param_b",
                        )?,
                    },
                    other => {
                        return Err(EconError::RegistryParse {
                            detail: format!("{ctx}: unsupported recovery_kind '{other}'"),
                        });
                    }
                };
                let tol_gpt = match fields.get("tol_gpt") {
                    Some(v) => parse_exact_qty_field(v, "tol_gpt")?,
                    None => ExactQty::new(1, 1_000_000_000)?,
                };
                let max_iter = match fields.get("max_iter") {
                    Some(v) => v.parse::<usize>().map_err(|_| EconError::InvalidDomain {
                        field: "max_iter",
                        detail: "max_iter must be a positive integer".to_string(),
                    })?,
                    None => 100,
                };
                let force_root_finder =
                    fields.get("force_root_finder").map(String::as_str) == Some("true");
                cutoff_req = Some(CutoffSolveRequest {
                    cost_usd_per_t: parse_exact_qty_field(
                        req_str(fields, "cost_usd_per_t")?,
                        "cost_usd_per_t",
                    )?,
                    net_price_usd_per_g: net_per_g,
                    recovery,
                    bracket_lo_gpt: parse_exact_qty_field(
                        req_str(fields, "bracket_lo_gpt")?,
                        "bracket_lo_gpt",
                    )?,
                    bracket_hi_gpt: parse_exact_qty_field(
                        req_str(fields, "bracket_hi_gpt")?,
                        "bracket_hi_gpt",
                    )?,
                    tol_gpt,
                    max_iter,
                    force_root_finder,
                });
            }
            other => {
                return Err(EconError::RegistryParse {
                    detail: format!("{ctx}: unexpected table [[{other}]]"),
                });
            }
        }
    }

    let stmt = check_resource_statement(&ResourceStatementInput {
        statement_id: document.to_string(),
        convention,
        sum_construction,
        rows,
        category_sums,
    })?;
    let cutoff = match &cutoff_req {
        Some(req) => Some(cutoff_fixed_point(req)?),
        None => None,
    };
    let price = match (top.get("prospect_metal"), top.get("prospect_price")) {
        (Some(m), Some(p)) => {
            let metal = match m.as_str() {
                "gold_usd_per_oz" => ProspectMetal::GoldUsdPerOz,
                "copper_usd_per_lb" => ProspectMetal::CopperUsdPerLb,
                other => {
                    return Err(EconError::RegistryParse {
                        detail: format!("unsupported prospect_metal '{other}'"),
                    });
                }
            };
            let statement_year = match top.get("prospect_year") {
                Some(y) => Some(y.parse::<u16>().map_err(|_| EconError::InvalidDomain {
                    field: "prospect_year",
                    detail: "prospect_year must be a four-digit year".to_string(),
                })?),
                None => None,
            };
            Some(compare_reasonable_prospects_price(
                &ReasonableProspectsRequest {
                    metal,
                    statement_price: parse_exact_qty_field(p, "prospect_price")?,
                    statement_year,
                },
                &e143_barrick_reserve_decks(),
            )?)
        }
        (None, None) => None,
        _ => {
            return Err(EconError::RegistryParse {
                detail: "prospect_metal and prospect_price must be supplied together".to_string(),
            });
        }
    };

    let mut events = Vec::new();
    for c in &stmt.components {
        events.push(c.log_line.clone());
    }
    if let Some(co) = &cutoff {
        events.push(co.log_line.clone());
    }
    events.push(stmt.summary_log_line.clone());

    let cutoff_json = match &cutoff {
        Some(co) => format!(
            "{{\"grade_gpt\":{:.6},\"recovery_pct\":{:.4},\"method\":\"{}\",\"iterations\":{},\"residual\":{:.3e}}}",
            co.grade_gpt.g_per_t(),
            co.recovery_fraction.value() * 100.0,
            co.method.as_str(),
            co.iterations,
            co.residual.value()
        ),
        None => "null".to_string(),
    };
    let deck_json = match &price {
        Some(pr) => format!(
            "{{\"reference_deck_id\":\"{}\",\"reference_evidence_id\":\"{}\",\"reference_price\":\"{}/{}\",\"signed_delta\":\"{}/{}\",\"is_verdict_on_target\":false}}",
            json_escape(&pr.reference_deck_id),
            json_escape(&pr.reference_evidence_id),
            pr.reference_price.num(),
            pr.reference_price.den(),
            pr.signed_delta.num(),
            pr.signed_delta.den()
        ),
        None => "null".to_string(),
    };
    let comp_json: Vec<String> = stmt
        .components
        .iter()
        .map(|c| match &c.verdict {
            ResourceComponentVerdict::Feasible { .. } => format!(
                "{{\"identities\":{},\"outcome\":\"feasible\"}}",
                json_str_array(&c.identities)
            ),
            ResourceComponentVerdict::Infeasible {
                certificate_digest,
                blame_conflict_sets,
                ..
            } => format!(
                "{{\"identities\":{},\"outcome\":\"infeasible\",\"certificate_digest\":\"{}\",\"blame_conflict_sets\":[{}]}}",
                json_str_array(&c.identities),
                json_escape(certificate_digest),
                blame_conflict_sets
                    .iter()
                    .map(|s| json_str_array(s))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            ResourceComponentVerdict::Indeterminate { reason } => format!(
                "{{\"identities\":{},\"outcome\":\"indeterminate\",\"reason\":\"{}\"}}",
                json_str_array(&c.identities),
                json_escape(reason)
            ),
        })
        .collect();

    let payload_json = format!(
        "{{\"schema\":\"{}\",\"document\":\"{}\",\"evidence\":\"{}\",\"source\":{source_json},\"report_digest_hex\":\"{}\",\"feasible_components\":{},\"infeasible_components\":{},\"components\":[{}],\"cutoff\":{},\"price_deck\":{},\"events\":[{}]}}",
        json_escape(RESOURCE_WORKSHEET_SCHEMA),
        json_escape(document),
        json_escape(evidence),
        json_escape(&stmt.report_digest_hex),
        stmt.feasible_components,
        stmt.infeasible_components,
        comp_json.join(","),
        cutoff_json,
        deck_json,
        events.join(",")
    );

    let mut md = format!(
        "# Resource statement check: {}\n\nIdentities: {} (feasible components: {}, infeasible: {}, indeterminate: {}). Report digest `{}`.\n",
        document,
        stmt.identity_count,
        stmt.feasible_components,
        stmt.infeasible_components,
        stmt.indeterminate_components,
        stmt.report_digest_hex
    );
    if let Some(co) = &cutoff {
        let _ = writeln!(
            md,
            "\nCut-off fixed point ({}): `{:.3} g/t` at `{:.1}%` recovery.",
            co.method.as_str(),
            co.grade_gpt.g_per_t(),
            co.recovery_fraction.value() * 100.0
        );
    }
    if let Some(pr) = &price {
        let _ = writeln!(
            md,
            "\nReasonable-prospects price vs `{}` ({}): signed delta `{}/{}` (descriptive only, not a verdict).",
            pr.reference_deck_id,
            pr.reference_evidence_id,
            pr.signed_delta.num(),
            pr.signed_delta.den()
        );
    }
    md.push('\n');
    md.push_str(RESOURCE_NO_CLAIM);
    md.push('\n');

    Ok(ResourceWorksheetEval {
        document: document.to_string(),
        report_digest_hex: stmt.report_digest_hex,
        feasible_components: stmt.feasible_components,
        infeasible_components: stmt.infeasible_components,
        payload_json,
        rendered_markdown: md,
        no_claim: RESOURCE_NO_CLAIM,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(s: &str) -> ExactQty {
        ExactQty::from_decimal_str(s).expect("valid exact decimal")
    }

    fn trug_e182_request(force_root_finder: bool) -> CutoffSolveRequest {
        // FACT E182: TRUG resource COG 5.66 g/t (T p.168 Table 14-5; C2 §4).
        // Cost $243.89/t, gold $1,700/oz, AB495 1.02%, refining $0.38/oz,
        // R(g) = 100.79 - 155.7 * 0.771 / g (%).
        let net_per_g = net_gold_price_usd_per_g(q("1700"), q("0.0102"), q("0.38"))
            .expect("valid net gold price");
        let b_pct_gpt = q("155.7").checked_mul(q("0.771")).expect("b_pct_gpt");
        CutoffSolveRequest {
            cost_usd_per_t: q("243.89"),
            net_price_usd_per_g: net_per_g,
            recovery: RecoveryCard::AffineReciprocalPct {
                a_pct: q("100.79"),
                b_pct_gpt,
            },
            bracket_lo_gpt: q("2.0"),
            bracket_hi_gpt: q("30.0"),
            tol_gpt: q("0.000000001"),
            max_iter: 100,
            force_root_finder,
        }
    }

    #[test]
    fn test_e182_trug_cutoff_fixed_point_5_665() {
        let rep = cutoff_fixed_point(&trug_e182_request(false)).expect("E182 reproduces");
        assert_eq!(rep.method, CutoffMethod::ClosedForm);
        assert!(
            (rep.grade_gpt.g_per_t() - 5.665).abs() < 5e-4,
            "expected g = 5.665 to 3 decimals, got {:.6}",
            rep.grade_gpt.g_per_t()
        );
        assert!(
            (rep.recovery_fraction.value() * 100.0 - 79.6).abs() < 5e-2,
            "expected R = 79.6%, got {:.4}%",
            rep.recovery_fraction.value() * 100.0
        );
        assert!(!rep.reserve_disclosure_claim);
        assert!(rep.log_line.contains("\"event\":\"cutoff\""));
        assert!(rep.log_line.contains("\"method\":\"closed_form\""));
    }

    #[test]
    fn test_e182_closed_form_equals_root_finder() {
        let closed = cutoff_fixed_point(&trug_e182_request(false)).expect("closed form");
        let root = cutoff_fixed_point(&trug_e182_request(true)).expect("root finder");
        assert_eq!(closed.method, CutoffMethod::ClosedForm);
        assert_eq!(root.method, CutoffMethod::RootFinder);
        assert!(
            (closed.grade_gpt.g_per_t() - root.grade_gpt.g_per_t()).abs() < 1e-8,
            "closed={:.10} vs root={:.10}",
            closed.grade_gpt.g_per_t(),
            root.grade_gpt.g_per_t()
        );
        assert!(
            (closed.recovery_fraction.value() - root.recovery_fraction.value()).abs() * 100.0
                < 1e-7,
            "closed_r={:.8} vs root_r={:.8}",
            closed.recovery_fraction.value() * 100.0,
            root.recovery_fraction.value() * 100.0
        );
    }

    #[test]
    fn test_cutoff_refuses_on_nonconvergence() {
        let mut req = trug_e182_request(true);
        // 1 iteration on wide bracket [2, 30] with tol=1e-12 cannot converge.
        req.tol_gpt = q("0.000000000001");
        req.max_iter = 1;
        let err = cutoff_fixed_point(&req).expect_err("must refuse on non-convergence");
        assert!(
            matches!(err, EconError::NumericalRootFailed { .. }),
            "expected NumericalRootFailed, got {err:?}"
        );
        assert_eq!(err.to_refusal().code, "FMINE-REF-207");
    }

    #[test]
    fn test_cutoff_refuses_recovery_outside_unit_interval() {
        let net_per_g = net_gold_price_usd_per_g(q("1700"), q("0.0102"), q("0.38")).expect("net");
        // Constant 115% recovery (> 100%) must refuse, never clamp.
        let req_over = CutoffSolveRequest {
            cost_usd_per_t: q("200"),
            net_price_usd_per_g: net_per_g,
            recovery: RecoveryCard::ConstantPct { r_pct: q("115") },
            bracket_lo_gpt: q("1"),
            bracket_hi_gpt: q("20"),
            tol_gpt: q("0.000001"),
            max_iter: 100,
            force_root_finder: false,
        };
        let err_over = cutoff_fixed_point(&req_over).expect_err("R > 100% must refuse");
        assert!(matches!(err_over, EconError::InvalidDomain { .. }));

        // Constant -5% recovery (<= 0%) must refuse, never clamp.
        let req_neg = CutoffSolveRequest {
            recovery: RecoveryCard::ConstantPct { r_pct: q("-5") },
            ..req_over
        };
        let err_neg = cutoff_fixed_point(&req_neg).expect_err("R <= 0% must refuse");
        assert!(matches!(err_neg, EconError::InvalidDomain { .. }));
    }

    #[test]
    fn test_old_solve_cutoff_grade_clamp_regression() {
        // Pinned to the 2026-10-29 defect where legacy `solve_cutoff_grade` clamped recovery to
        // [0.05, 0.999] and returned a fabricated grade even when R(g) <= 0% or R(g) > 100%.
        // With R(g) = 100.79 - 120.0447 / g evaluated on a low-grade bracket [0.5, 5.0]:
        // at g = 0.5 g/t, R(0.5) = -139.3% (strictly negative!). A clamping solver [0.05, 0.999]
        // silently substitutes R = 5% and emits a bogus number, whereas `cutoff_fixed_point` refuses.
        let net_per_g = net_gold_price_usd_per_g(q("1700"), q("0.0102"), q("0.38")).expect("net");
        let bad_curve = RecoveryCard::AffineReciprocalPct {
            a_pct: q("100.79"),
            b_pct_gpt: q("120.0447"),
        };
        // Demonstrate the old clamping bug would have fabricated a positive finite iterate:
        let legacy_clamped_r = (100.79 - 120.0447 / 0.5_f64) / 100.0;
        assert!(
            legacy_clamped_r < 0.0,
            "true recovery at 0.5 g/t is negative"
        );
        let legacy_clamped = legacy_clamped_r.clamp(0.05, 0.999);
        assert!((legacy_clamped - 0.05).abs() < 1e-12);

        // New refusing solver rejects this bracket immediately with zero clamping:
        let req = CutoffSolveRequest {
            cost_usd_per_t: q("243.89"),
            net_price_usd_per_g: net_per_g,
            recovery: bad_curve,
            bracket_lo_gpt: q("0.5"),
            bracket_hi_gpt: q("10.0"),
            tol_gpt: q("0.000001"),
            max_iter: 100,
            force_root_finder: true,
        };
        let err = cutoff_fixed_point(&req).expect_err("must refuse negative recovery endpoint");
        assert!(matches!(
            err,
            EconError::InvalidDomain {
                field: "recovery_pct",
                ..
            }
        ));

        // Also test an interior out-of-domain excursion (> 100%) during root finding:
        let req_quad = CutoffSolveRequest {
            cost_usd_per_t: q("200"),
            net_price_usd_per_g: net_per_g,
            recovery: RecoveryCard::QuadraticPct {
                c0_pct: q("50"),
                c1_pct_per_gpt: q("40"),
                c2_pct_per_gpt2: q("-5"), // at g=4, R(4)=50+160-80=130% > 100%; at g=0.5, R=68.75%; at g=7.5, R=68.75%
            },
            bracket_lo_gpt: q("0.5"),
            bracket_hi_gpt: q("7.5"),
            tol_gpt: q("0.000001"),
            max_iter: 100,
            force_root_finder: true,
        };
        let err_quad =
            cutoff_fixed_point(&req_quad).expect_err("must refuse interior excursion above 100%");
        assert!(matches!(
            err_quad,
            EconError::InvalidDomain {
                field: "recovery_pct",
                ..
            }
        ));
    }

    fn cell(loc: &str, token: &str, step: &str) -> ResourcePrintedCell {
        ResourcePrintedCell {
            locator: loc.to_string(),
            sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            token: token.to_string(),
            printed: q(token),
            step: q(step),
            scope: Scope::Pdf,
        }
    }

    #[test]
    fn test_tonnes_grade_metal_identity_on_intervals() {
        // Synthetic consistent statement:
        // Measured: 10.0 Mt @ 3.11 g/t -> 10 * 3.11 / 31.1034768 = 0.999888 Moz -> prints 1.00 Moz (step 0.01)
        // Indicated: 20.0 Mt @ 1.56 g/t -> 20 * 1.56 / 31.1034768 = 1.003103 Moz -> prints 1.00 Moz (step 0.01)
        // M&I: 30.0 Mt @ 2.07 g/t -> 30 * 2.07 / 31.1034768 = 1.996561 Moz -> prints 2.00 Moz (step 0.01)
        let input = ResourceStatementInput {
            statement_id: "SYNTH-RES-01".to_string(),
            convention: Convention::Closed,
            sum_construction: Construction::RoundedOnce,
            rows: vec![
                ResourceCategoryRow {
                    category_id: "measured".to_string(),
                    tonnes: cell("doc:p1:meas_t", "10.0", "0.1"),
                    mass_unit: MassUnit::Mt,
                    grade: cell("doc:p1:meas_g", "3.11", "0.01"),
                    grade_unit: GradeUnit::GramsPerTonne,
                    metal: cell("doc:p1:meas_oz", "1.00", "0.01"),
                    metal_unit: MetalUnit::Moz,
                },
                ResourceCategoryRow {
                    category_id: "indicated".to_string(),
                    tonnes: cell("doc:p1:ind_t", "20.0", "0.1"),
                    mass_unit: MassUnit::Mt,
                    grade: cell("doc:p1:ind_g", "1.56", "0.01"),
                    grade_unit: GradeUnit::GramsPerTonne,
                    metal: cell("doc:p1:ind_oz", "1.00", "0.01"),
                    metal_unit: MetalUnit::Moz,
                },
                ResourceCategoryRow {
                    category_id: "mi".to_string(),
                    tonnes: cell("doc:p1:mi_t", "30.0", "0.1"),
                    mass_unit: MassUnit::Mt,
                    grade: cell("doc:p1:mi_g", "2.07", "0.01"),
                    grade_unit: GradeUnit::GramsPerTonne,
                    metal: cell("doc:p1:mi_oz", "2.00", "0.01"),
                    metal_unit: MetalUnit::Moz,
                },
            ],
            category_sums: vec![
                CategorySumCheck {
                    id: "sum_mi_tonnes".to_string(),
                    family: "resource_category_sums".to_string(),
                    unit_tag: "Mt".to_string(),
                    total_locator: "doc:p1:mi_t".to_string(),
                    components: vec![
                        ("doc:p1:meas_t".to_string(), "Mt".to_string()),
                        ("doc:p1:ind_t".to_string(), "Mt".to_string()),
                    ],
                },
                CategorySumCheck {
                    id: "sum_mi_metal".to_string(),
                    family: "resource_category_sums".to_string(),
                    unit_tag: "Moz".to_string(),
                    total_locator: "doc:p1:mi_oz".to_string(),
                    components: vec![
                        ("doc:p1:meas_oz".to_string(), "Moz".to_string()),
                        ("doc:p1:ind_oz".to_string(), "Moz".to_string()),
                    ],
                },
            ],
        };
        let rep = check_resource_statement(&input).expect("consistent statement solves");
        assert_eq!(rep.infeasible_components, 0);
        assert_eq!(rep.indeterminate_components, 0);
        assert!(rep.feasible_components >= 1);
        assert!(!rep.reserve_disclosure_claim);
        assert!(
            rep.summary_log_line
                .contains("\"event\":\"resource_summary\"")
        );
    }

    #[test]
    fn test_category_sum_conflict_certificate() {
        // Seed a clear Measured + Indicated != M&I conflict (10.0 + 20.0 != 35.0 Mt) and verify
        // Infeasible verdict carries a checked certificate, canonical digest, and BD-340 S3 blame.
        let input = ResourceStatementInput {
            statement_id: "SYNTH-RES-CONFLICT".to_string(),
            convention: Convention::Closed,
            sum_construction: Construction::RoundedOnce,
            rows: vec![
                ResourceCategoryRow {
                    category_id: "measured".to_string(),
                    tonnes: cell("doc:p2:meas_t", "10.0", "0.1"),
                    mass_unit: MassUnit::Mt,
                    grade: cell("doc:p2:meas_g", "3.11", "0.01"),
                    grade_unit: GradeUnit::GramsPerTonne,
                    metal: cell("doc:p2:meas_oz", "1.00", "0.01"),
                    metal_unit: MetalUnit::Moz,
                },
                ResourceCategoryRow {
                    category_id: "indicated".to_string(),
                    tonnes: cell("doc:p2:ind_t", "20.0", "0.1"),
                    mass_unit: MassUnit::Mt,
                    grade: cell("doc:p2:ind_g", "1.56", "0.01"),
                    grade_unit: GradeUnit::GramsPerTonne,
                    metal: cell("doc:p2:ind_oz", "1.00", "0.01"),
                    metal_unit: MetalUnit::Moz,
                },
                ResourceCategoryRow {
                    category_id: "mi".to_string(),
                    tonnes: cell("doc:p2:mi_t", "35.0", "0.1"), // seeded +5 Mt conflict!
                    mass_unit: MassUnit::Mt,
                    grade: cell("doc:p2:mi_g", "1.78", "0.01"),
                    grade_unit: GradeUnit::GramsPerTonne,
                    metal: cell("doc:p2:mi_oz", "2.00", "0.01"),
                    metal_unit: MetalUnit::Moz,
                },
            ],
            category_sums: vec![CategorySumCheck {
                id: "sum_mi_tonnes".to_string(),
                family: "resource_category_sums".to_string(),
                unit_tag: "Mt".to_string(),
                total_locator: "doc:p2:mi_t".to_string(),
                components: vec![
                    ("doc:p2:meas_t".to_string(), "Mt".to_string()),
                    ("doc:p2:ind_t".to_string(), "Mt".to_string()),
                ],
            }],
        };
        let rep = check_resource_statement(&input).expect("conflict produces checked certificate");
        assert_eq!(rep.infeasible_components, 1);
        let inf = rep
            .components
            .iter()
            .find(|c| matches!(c.verdict, ResourceComponentVerdict::Infeasible { .. }))
            .expect("infeasible component");
        if let ResourceComponentVerdict::Infeasible {
            certificate_digest,
            blame_conflict_sets,
            ..
        } = &inf.verdict
        {
            assert_eq!(certificate_digest.len(), 64);
            assert!(
                !blame_conflict_sets.is_empty(),
                "BD-340 S3 blame must return at least one inclusion-minimal conflict set"
            );
            assert!(
                blame_conflict_sets
                    .iter()
                    .any(|s| s.contains(&"doc:p2:mi_t".to_string())),
                "blame conflict set must implicate conflicting M&I tonnes cell"
            );
        }
        assert!(inf.log_line.contains("\"outcome\":\"infeasible\""));
    }

    #[test]
    fn test_reasonable_prospects_price_vs_registered_deck() {
        let decks = e143_barrick_reserve_decks();
        // 2021 gold $1,200/oz matches 2020 and 2021 E143 decks (outside PriceDeck::barrick_reserve 2023-2025!).
        let comp_2021 = compare_reasonable_prospects_price(
            &ReasonableProspectsRequest {
                metal: ProspectMetal::GoldUsdPerOz,
                statement_price: q("1200"),
                statement_year: Some(2021),
            },
            &decks,
        )
        .expect("2021 deck comparison");
        assert_eq!(comp_2021.reference_deck_id, "BARRICK-RESERVE-2021");
        assert_eq!(comp_2021.reference_evidence_id, "E143");
        assert_eq!(comp_2021.signed_delta, ExactQty::from_integer(0));
        assert!(
            comp_2021
                .exact_deck_matches
                .iter()
                .any(|(id, ev)| id == "BARRICK-RESERVE-2021" && ev == "E143")
        );
        assert!(!comp_2021.is_verdict_on_target);
        assert!(!comp_2021.reserve_disclosure_claim);

        // E182 TRUG resource price $1,700/oz compared against 2025 deck ($1,500/oz) -> +$200/oz delta.
        let comp_1700 = compare_reasonable_prospects_price(
            &ReasonableProspectsRequest {
                metal: ProspectMetal::GoldUsdPerOz,
                statement_price: q("1700"),
                statement_year: Some(2025),
            },
            &decks,
        )
        .expect("1700 comparison");
        assert_eq!(comp_1700.reference_deck_id, "BARRICK-RESERVE-2025");
        assert_eq!(comp_1700.reference_evidence_id, "E143/E606");
        assert_eq!(comp_1700.signed_delta, q("200"));
        assert!(comp_1700.exact_deck_matches.is_empty());
    }

    #[test]
    fn test_unit_change_g_per_t_vs_oz_per_st_invariant() {
        // Metamorphic invariance under exact statutory unit transform (240/7 g/t per oz/st and
        // 907,184,740 / 1,000,000,000 t per short ton):
        // 10 Mst @ 0.140 oz/st -> exactly 1.400 Moz.
        // Same deposit in metric units:
        // 9.0718474 Mt @ (0.140 * 240/7 = 4.800 g/t) -> 9.0718474 * 4.8 / 31.1034768 = 1.4000000 Moz!
        let f_imp = tonnes_grade_metal_ratio_factor(
            MassUnit::Mst,
            GradeUnit::TroyOzPerShortTon,
            MetalUnit::Moz,
        )
        .expect("imperial factor");
        assert_eq!(
            f_imp,
            ExactQty::from_integer(1),
            "Mst * oz/st = Moz has exact unit factor 1"
        );

        let imperial = ResourceStatementInput {
            statement_id: "META-IMPERIAL".to_string(),
            convention: Convention::Closed,
            sum_construction: Construction::RoundedOnce,
            rows: vec![ResourceCategoryRow {
                category_id: "ind".to_string(),
                tonnes: cell("imp:t", "10.000", "0.001"),
                mass_unit: MassUnit::Mst,
                grade: cell("imp:g", "0.140", "0.001"),
                grade_unit: GradeUnit::TroyOzPerShortTon,
                metal: cell("imp:oz", "1.400", "0.001"),
                metal_unit: MetalUnit::Moz,
            }],
            category_sums: vec![],
        };
        let metric = ResourceStatementInput {
            statement_id: "META-METRIC".to_string(),
            convention: Convention::Closed,
            sum_construction: Construction::RoundedOnce,
            rows: vec![ResourceCategoryRow {
                category_id: "ind".to_string(),
                tonnes: cell("met:t", "9.072", "0.001"),
                mass_unit: MassUnit::Mt,
                grade: cell("met:g", "4.800", "0.001"),
                grade_unit: GradeUnit::GramsPerTonne,
                metal: cell("met:oz", "1.400", "0.001"),
                metal_unit: MetalUnit::Moz,
            }],
            category_sums: vec![],
        };
        let r_imp = check_resource_statement(&imperial).expect("imperial feasible");
        let r_met = check_resource_statement(&metric).expect("metric feasible");
        assert_eq!(r_imp.feasible_components, 1);
        assert_eq!(r_met.feasible_components, 1);

        // Mixing Mst and Mt in a single category sum MUST refuse with BasisMismatch105 (no implicit conversion).
        let mixed = ResourceStatementInput {
            statement_id: "META-MIXED-UNIT".to_string(),
            convention: Convention::Closed,
            sum_construction: Construction::RoundedOnce,
            rows: vec![
                ResourceCategoryRow {
                    category_id: "a".to_string(),
                    tonnes: cell("mix:a_t", "10.0", "0.1"),
                    mass_unit: MassUnit::Mst,
                    grade: cell("mix:a_g", "0.14", "0.01"),
                    grade_unit: GradeUnit::TroyOzPerShortTon,
                    metal: cell("mix:a_oz", "1.40", "0.01"),
                    metal_unit: MetalUnit::Moz,
                },
                ResourceCategoryRow {
                    category_id: "b".to_string(),
                    tonnes: cell("mix:b_t", "10.0", "0.1"),
                    mass_unit: MassUnit::Mt,
                    grade: cell("mix:b_g", "4.80", "0.01"),
                    grade_unit: GradeUnit::GramsPerTonne,
                    metal: cell("mix:b_oz", "1.54", "0.01"),
                    metal_unit: MetalUnit::Moz,
                },
            ],
            category_sums: vec![CategorySumCheck {
                id: "bad_sum".to_string(),
                family: "resource_category_sums".to_string(),
                unit_tag: "Mt".to_string(),
                total_locator: "mix:b_t".to_string(),
                components: vec![("mix:a_t".to_string(), "Mst".to_string())],
            }],
        };
        let err = check_resource_statement(&mixed).expect_err("mixed Mst/Mt sum must refuse");
        assert!(matches!(err, EconError::UnitMismatch { .. }));
        assert_eq!(err.to_refusal().code, "FMINE-REF-105");
    }

    #[test]
    fn test_evaluate_resource_worksheet_toml_e182_and_identities() {
        let toml = r#"
schema = "fmine.resource-check.v1"
document = "TRUG-E182-WORKSHEET"
evidence = "synthetic"
prospect_metal = "gold_usd_per_oz"
prospect_price = "1700"
prospect_year = "2025"

[[row]]
category = "measured"
tonnes = "10.0"
tonnes_step = "0.1"
tonnes_unit = "Mt"
tonnes_locator = "doc:p1:meas_t"
grade = "3.11"
grade_step = "0.01"
grade_unit = "g/t"
grade_locator = "doc:p1:meas_g"
metal = "1.00"
metal_step = "0.01"
metal_unit = "Moz"
metal_locator = "doc:p1:meas_oz"

[[row]]
category = "indicated"
tonnes = "20.0"
tonnes_step = "0.1"
tonnes_unit = "Mt"
tonnes_locator = "doc:p1:ind_t"
grade = "1.56"
grade_step = "0.01"
grade_unit = "g/t"
grade_locator = "doc:p1:ind_g"
metal = "1.00"
metal_step = "0.01"
metal_unit = "Moz"
metal_locator = "doc:p1:ind_oz"

[[row]]
category = "mi"
tonnes = "30.0"
tonnes_step = "0.1"
tonnes_unit = "Mt"
tonnes_locator = "doc:p1:mi_t"
grade = "2.07"
grade_step = "0.01"
grade_unit = "g/t"
grade_locator = "doc:p1:mi_g"
metal = "2.00"
metal_step = "0.01"
metal_unit = "Moz"
metal_locator = "doc:p1:mi_oz"

[[sum]]
id = "sum_mi_tonnes"
family = "resource_category_sums"
unit = "Mt"
total_locator = "doc:p1:mi_t"
components = "doc:p1:meas_t:Mt,doc:p1:ind_t:Mt"

[[cutoff]]
cost_usd_per_t = "243.89"
gold_usd_per_oz = "1700"
royalty_fraction = "0.0102"
refining_usd_per_oz = "0.38"
recovery_kind = "affine_reciprocal_pct"
param_a = "100.79"
param_b = "120.0447"
bracket_lo_gpt = "2.0"
bracket_hi_gpt = "30.0"
"#;
        let eval = evaluate_resource_worksheet_toml(
            toml,
            "{\"path\":\"tests/e182.toml\"}",
            &"aa".repeat(32),
        )
        .expect("worksheet evaluates cleanly");
        assert_eq!(eval.infeasible_components, 0);
        assert!(eval.feasible_components >= 1);
        assert!(eval.payload_json.contains("5.664947"));
        assert!(eval.payload_json.contains("BARRICK-RESERVE-2025"));
        assert!(eval.payload_json.contains("\"event\":\"resource_summary\""));
        assert_eq!(eval.no_claim, RESOURCE_NO_CLAIM);
    }

    #[test]
    fn test_evaluate_resource_worksheet_toml_conflict_and_clamped_recovery_refusal() {
        let bad_rec = r#"
schema = "fmine.resource-check.v1"
document = "BAD-REC"
evidence = "synthetic"

[[row]]
category = "ind"
tonnes = "10.0"
tonnes_step = "0.1"
tonnes_unit = "Mt"
tonnes_locator = "doc:t"
grade = "3.11"
grade_step = "0.01"
grade_unit = "g/t"
grade_locator = "doc:g"
metal = "1.00"
metal_step = "0.01"
metal_unit = "Moz"
metal_locator = "doc:oz"

[[cutoff]]
cost_usd_per_t = "200"
gold_usd_per_oz = "1700"
royalty_fraction = "0.01"
refining_usd_per_oz = "0.38"
recovery_kind = "constant_pct"
param_a = "115"
bracket_lo_gpt = "1.0"
bracket_hi_gpt = "20.0"
"#;
        let err = evaluate_resource_worksheet_toml(bad_rec, "null", &"bb".repeat(32))
            .expect_err("R > 100% must refuse");
        assert_eq!(err.to_refusal().code, "FMINE-REF-109");

        let conflict = r#"
schema = "fmine.resource-check.v1"
document = "CONFLICT-WS"
evidence = "synthetic"

[[row]]
category = "measured"
tonnes = "10.0"
tonnes_step = "0.1"
tonnes_unit = "Mt"
tonnes_locator = "c:m_t"
grade = "3.11"
grade_step = "0.01"
grade_unit = "g/t"
grade_locator = "c:m_g"
metal = "1.00"
metal_step = "0.01"
metal_unit = "Moz"
metal_locator = "c:m_oz"

[[row]]
category = "indicated"
tonnes = "20.0"
tonnes_step = "0.1"
tonnes_unit = "Mt"
tonnes_locator = "c:i_t"
grade = "1.56"
grade_step = "0.01"
grade_unit = "g/t"
grade_locator = "c:i_g"
metal = "1.00"
metal_step = "0.01"
metal_unit = "Moz"
metal_locator = "c:i_oz"

[[row]]
category = "mi"
tonnes = "35.0"
tonnes_step = "0.1"
tonnes_unit = "Mt"
tonnes_locator = "c:mi_t"
grade = "1.78"
grade_step = "0.01"
grade_unit = "g/t"
grade_locator = "c:mi_g"
metal = "2.00"
metal_step = "0.01"
metal_unit = "Moz"
metal_locator = "c:mi_oz"

[[sum]]
id = "sum_mi"
family = "resource_category_sums"
unit = "Mt"
total_locator = "c:mi_t"
components = "c:m_t:Mt,c:i_t:Mt"
"#;
        let eval = evaluate_resource_worksheet_toml(conflict, "null", &"cc".repeat(32))
            .expect("conflict yields checked infeasible report");
        assert_eq!(eval.infeasible_components, 1);
        assert!(eval.payload_json.contains("\"outcome\":\"infeasible\""));
        assert!(eval.payload_json.contains("blame_conflict_sets"));
    }
}
