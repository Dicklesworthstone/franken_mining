//! DESIGN (bd-7ehc). One project-total concentrate store, after the plant boundary.
//! Determinism: Exact

use super::{StockValuation, ValuationTerms, arithmetic, composites, cost_close};
use fmine_claim::Claim;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_flow::balance::ExtensiveQuantities;
use fmine_metalacct::{
    Route, StockBasis, StockClass, StockClose, StockInput, close_stocks,
    shipment_restatement::{Observation, compare},
};
use fmine_plant::import::{MetBalanceMonth, Species, StreamRole, evaluate_month_parity};
use fmine_units::{Currency, ExactQty, Money};
use std::collections::BTreeMap;

pub mod carry;
pub mod quarter;

const KG_PER_T: ExactQty = ExactQty::from_integer(1000);

/// A separate dry inventory determination at the end of the period. The review
/// instant is the declared availability of the complete worksheet, not a forecast.
pub struct Count {
    pub id: String,
    pub at_ns: i64,
    pub review_ns: i64,
    pub dry_t: ExactQty,
    pub cu_kg: ExactQty,
}

#[derive(Clone, Copy)]
pub struct Mass {
    pub dry_t: ExactQty,
    pub cu_t: ExactQty,
}

impl Mass {
    fn from_kg(dry_t: ExactQty, kg: ExactQty) -> Result<Self, Refusal> {
        let cu_t = kg.checked_div(KG_PER_T).map_err(arithmetic)?;
        if cu_t.signum() < 0 || dry_t.checked_cmp(cu_t).map_err(arithmetic)?.is_lt() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "contained copper must be between zero and dry stock mass",
            ));
        }
        Ok(Self { dry_t, cu_t })
    }

    fn book(q: &ExtensiveQuantities) -> Result<Self, Refusal> {
        let kg = q
            .elements
            .get("Cu")
            .ok_or_else(|| mismatch("missing Cu channel"))?;
        Self::from_kg(q.dry_mass, *kg)
    }

    fn minus(self, rhs: Self) -> Result<Self, Refusal> {
        Ok(Self {
            dry_t: self.dry_t.checked_sub(rhs.dry_t).map_err(arithmetic)?,
            cu_t: self.cu_t.checked_sub(rhs.cu_t).map_err(arithmetic)?,
        })
    }
}

pub struct Check {
    pub book: Mass,
    pub external: Mass,
    /// External minus book, never a posting to the stock ledger.
    pub difference: Mass,
    pub cost_usd: ExactQty,
}

impl Check {
    fn new(book: Mass, external: Mass, minor: ExactQty) -> Result<Self, Refusal> {
        Ok(Self {
            book,
            external,
            difference: external.minus(book)?,
            cost_usd: dollars(minor)?,
        })
    }

    pub fn differs(&self) -> bool {
        self.difference.dry_t.num() != 0 || self.difference.cu_t.num() != 0
    }
}

fn dollars(minor: ExactQty) -> Result<ExactQty, Refusal> {
    minor
        .checked_div(ExactQty::from_integer(Money::SCALE))
        .map_err(arithmetic)
}

pub struct Dispatch<'a> {
    pub shipment: &'a Observation,
    pub issued_ns: i64,
    pub check: Check,
}

pub struct Review<'a> {
    pub physical: Claim<StockClose>,
    pub valuation: Claim<StockValuation>,
    pub opening: Mass,
    pub opening_usd: ExactQty,
    pub receipts: Check,
    pub issues: Vec<Dispatch<'a>>,
    pub issued_usd: ExactQty,
    pub closing: Check,
    /// Count minus (opening + statement production - settled shipments).
    pub residual: Mass,
}

fn mismatch(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::SupportMismatch102, detail)
}

/// Receipts are the whole period's concentrate production. A lot may draw
/// from opening stock. No assumption assigns a shipment to a production batch.
pub fn review<'a>(
    stock: &Claim<StockInput>,
    terms: &Claim<ValuationTerms>,
    month: &MetBalanceMonth,
    settled: &'a [Observation],
    count: &Count,
) -> Result<Review<'a>, Refusal> {
    let physical = close_stocks(stock)?;
    let book = &physical.value;
    if book.basis != StockBasis::ProjectTotal || terms.value.currency != Currency::USD {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            "require project-total USD stock",
        ));
    }
    let source = &stock.value;
    if book.accounts.len() != 1
        || book
            .accounts
            .values()
            .any(|a| a.class != StockClass::Concentrate)
        || source.tracked_elements.len() != 1
        || !source.tracked_elements.contains("Cu")
        || !terms.value.nrv_by_account.is_empty()
        || month.species != Species::CuT
    {
        return Err(mismatch(
            "require one copper concentrate account, CuT statement and cost-only book",
        ));
    }
    let parity = evaluate_month_parity(month)?;
    let product = month
        .streams
        .iter()
        .find(|r| r.stream == StreamRole::Concentrate)
        .ok_or_else(|| mismatch("missing concentrate"))?;
    let interval = product.stamp.physical_valid_time();
    if (interval.start_ns, interval.end_ns) != (book.start_ns, book.end_ns)
        || count.at_ns != book.end_ns
        || count.id.trim().is_empty()
    {
        return Err(mismatch(
            "require identical stock and plant intervals with a named count at the end",
        ));
    }
    if count.review_ns < book.end_ns || composites::statement_cut(month)? > count.review_ns {
        return Err(Refusal::new(
            RefusalCode::TemporalConeViolation110,
            "statement or count unavailable at review",
        ));
    }
    let produced = Mass {
        dry_t: product.dry_tonnes,
        cu_t: parity.mcf.conc_metal_t,
    };
    if product
        .stated_contained_t
        .is_some_and(|q| q != produced.cu_t)
    {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            "statement concentrate tonnes disagree with dry mass × grade",
        ));
    }
    let counted = Mass::from_kg(count.dry_t, count.cu_kg)?;
    let opening = Mass::book(&book.opening)?;
    let mut lots = BTreeMap::new();
    // Reuse the shipment admission rules even for a settled-only review.
    compare(&[], settled)?;
    for row in settled {
        if row.start_ns < book.start_ns
            || row.end_ns > book.end_ns
            || lots.insert(row.lot.as_str(), row).is_some()
        {
            return Err(mismatch(format!(
                "settled row {} needs one unique whole lot in this period",
                row.source_row
            )));
        }
        if row.availability_ns > count.review_ns {
            return Err(Refusal::new(
                RefusalCode::TemporalConeViolation110,
                format!("settled row {} unavailable at review", row.source_row),
            ));
        }
    }
    let mut issues = Vec::new();
    let mut received: Option<ExactQty> = None;
    let plant = format!("plant:{}", month.period);
    let valuation = cost_close(stock, terms, &physical, |step, cost, after| {
        let mass = Mass::book(&step.quantity)?;
        // A withdrawal can leave nonnegative balances yet more Cu than dry solids.
        Mass::book(after)?;
        match &step.route {
            Route::Receipt { source, .. } if *source == plant => {
                received = Some(
                    received
                        .unwrap_or(super::ZERO)
                        .checked_add(cost)
                        .map_err(arithmetic)?,
                );
            }
            Route::Issue { .. } => {
                let row = lots
                    .remove(step.id.as_str())
                    .ok_or_else(|| mismatch(format!("issue {} needs its settled lot", step.id)))?;
                if step.at_ns < row.start_ns
                    || (step.at_ns >= row.end_ns && step.at_ns != row.start_ns)
                {
                    return Err(mismatch(format!(
                        "issue {} falls outside shipment row {}",
                        step.id, row.source_row
                    )));
                }
                let external = Mass {
                    dry_t: row.dry_t,
                    cu_t: row
                        .dry_t
                        .checked_mul(row.settlement_cu_fraction)
                        .map_err(arithmetic)?,
                };
                issues.push(Dispatch {
                    shipment: row,
                    issued_ns: step.at_ns,
                    check: Check::new(mass, external, cost)?,
                });
            }
            _ => {
                return Err(mismatch(format!(
                    "expected receipt from {plant} or shipment issue at {}",
                    step.id
                )));
            }
        }
        Ok(())
    })?;
    if let Some(id) = lots.keys().next() {
        return Err(mismatch(format!("settled lot {id} has no issue")));
    }
    if issues.is_empty() {
        return Err(mismatch(
            "supply shipment issues for this concentrate account",
        ));
    }
    let received = received.ok_or_else(|| mismatch("missing plant receipts"))?;
    let issued = valuation.value.issued_cost_minor;
    let closing = valuation.value.closing_cost_minor;
    let opening_minor = ExactQty::from_integer(
        terms
            .value
            .opening_costs
            .values()
            .next()
            .ok_or_else(|| mismatch("missing opening cost"))?
            .minor,
    );
    if opening_minor.checked_add(received).map_err(arithmetic)?
        != issued.checked_add(closing).map_err(arithmetic)?
    {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            "concentrate costs do not close",
        ));
    }
    let mut residual = counted.minus(opening)?.minus(produced)?;
    for dispatch in &issues {
        let external = dispatch.check.external;
        residual.dry_t = residual
            .dry_t
            .checked_add(external.dry_t)
            .map_err(arithmetic)?;
        residual.cu_t = residual
            .cu_t
            .checked_add(external.cu_t)
            .map_err(arithmetic)?;
    }
    Ok(Review {
        residual,
        opening,
        opening_usd: dollars(opening_minor)?,
        receipts: Check::new(Mass::book(&book.receipts)?, produced, received)?,
        issues,
        issued_usd: dollars(issued)?,
        closing: Check::new(Mass::book(&book.closing)?, counted, closing)?,
        physical,
        valuation,
    })
}
