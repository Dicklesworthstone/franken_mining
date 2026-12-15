//! DESIGN (bd-7ehc). Retrospective settlement sensitivity alongside unchanged stock Claims.
//! Determinism: Exact

use super::quarter::Close;
use super::{Count, KG_PER_T, Mass, Review, dollars, mismatch, review};
use crate::{CostPool, ValuationTerms, ZERO, arithmetic, in_currency};
use fmine_claim::Claim;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_flow::balance::ExtensiveQuantities;
use fmine_metalacct::{Route, StockInput, shipment_restatement::Observation};
use fmine_plant::import::MetBalanceMonth;
use fmine_units::ExactQty;
use std::collections::BTreeSet;

struct Previous {
    site: String,
    account: String,
    end_ns: i64,
    review_ns: i64,
    closing: ExtensiveQuantities,
    minor: ExactQty,
    replay: CostPool,
}

#[derive(Default)]
pub struct RollForward {
    pub(super) history: Vec<Close>,
    previous: Option<Previous>,
    lots: BTreeSet<String>,
    counts: BTreeSet<String>,
    latest_change: Option<(String, i64)>,
}

pub struct Timing {
    pub issue: String,
    pub issued_ns: i64,
    pub prior_lot: String,
    pub available_ns: i64,
}

pub struct Sensitivity {
    pub opening: Mass,
    pub opening_usd: ExactQty,
    pub opening_delta_usd: ExactQty,
    pub issued: Mass,
    pub issued_usd: ExactQty,
    pub issued_delta_usd: ExactQty,
    pub closing: Mass,
    pub closing_usd: ExactQty,
    pub closing_delta_usd: ExactQty,
    pub count_minus_replay: Mass,
    pub before_prior_settlement: Vec<Timing>,
}

impl RollForward {
    /// Consume the chain so a refused period can never leave a partially advanced book.
    pub fn append<'a>(
        mut self,
        stock: &Claim<StockInput>,
        terms: &Claim<ValuationTerms>,
        month: &MetBalanceMonth,
        settled: &'a [Observation],
        count: &Count,
    ) -> Result<(Self, Review<'a>, Sensitivity), Refusal> {
        let r = review(stock, terms, month, settled, count)?;
        let book = &r.physical.value;
        let account = book
            .accounts
            .keys()
            .next()
            .ok_or_else(|| mismatch("missing store"))?;
        let costs = &terms.value;
        let minor = in_currency(costs.opening_costs[account], costs.currency)?;
        let mut replay = if let Some(prev) = self.previous.take() {
            if prev.end_ns != book.start_ns || prev.site != book.site || prev.account != *account {
                return Err(mismatch(
                    "require consecutive periods for the same site and concentrate account",
                ));
            }
            if count.review_ns < prev.review_ns {
                return Err(Refusal::new(
                    RefusalCode::TemporalConeViolation110,
                    "later close reviewed before the prior worksheet was available",
                ));
            }
            if prev.closing != book.opening || prev.minor != minor {
                return Err(Refusal::new(
                    RefusalCode::Conservation101,
                    "next opening dry mass, water, Cu and USD must equal the prior book close exactly",
                ));
            }
            prev.replay
        } else {
            CostPool {
                stock: book.opening.clone(),
                minor,
            }
        };
        if !self.counts.insert(count.id.clone()) {
            return Err(mismatch(format!("count {} reused across closes", count.id)));
        }
        let opening = Mass::book(&replay.stock)?;
        let opening_usd = dollars(replay.minor)?;
        let mut issues = r.issues.iter();
        let mut issued = ZERO;
        let mut settled_mass = Mass {
            dry_t: ZERO,
            cu_t: ZERO,
        };
        let mut timing = Vec::new();
        // DESIGN. Hold every receipt and water entry fixed. Substitute dry tonnes and
        // contained Cu only at the original issue, never at the settlement timestamp.
        for step in &stock.value.movements {
            match step.route {
                Route::Receipt { .. } => {
                    let cost = in_currency(costs.receipt_costs[&step.id], costs.currency)?;
                    replay.deposit(&step.quantity, cost, &step.id)?;
                }
                Route::Issue { .. } => {
                    let issue = issues
                        .next()
                        .filter(|i| i.shipment.lot == step.id)
                        .ok_or_else(|| mismatch("settled lots out of posting order"))?;
                    if !self.lots.insert(step.id.clone()) {
                        return Err(mismatch(format!(
                            "settled lot {} reused across closes",
                            step.id
                        )));
                    }
                    if let Some((lot, at)) = &self.latest_change
                        && step.at_ns < *at
                    {
                        timing.push(Timing {
                            issue: step.id.clone(),
                            issued_ns: step.at_ns,
                            prior_lot: lot.clone(),
                            available_ns: *at,
                        });
                    }
                    let at = issue.shipment.availability_ns;
                    if issue.check.differs()
                        && self.latest_change.as_ref().is_none_or(|(_, t)| at > *t)
                    {
                        self.latest_change = Some((step.id.clone(), at));
                    }
                    let mass = issue.check.external;
                    settled_mass.dry_t = settled_mass
                        .dry_t
                        .checked_add(mass.dry_t)
                        .map_err(arithmetic)?;
                    settled_mass.cu_t = settled_mass
                        .cu_t
                        .checked_add(mass.cu_t)
                        .map_err(arithmetic)?;
                    let mut q = step.quantity.clone();
                    q.dry_mass = mass.dry_t;
                    q.elements.insert(
                        "Cu".into(),
                        mass.cu_t.checked_mul(KG_PER_T).map_err(arithmetic)?,
                    );
                    // A later receipt cannot fund a withdrawal, even in a sensitivity.
                    let after = replay.stock.checked_sub(&q).map_err(|e| e.to_refusal())?;
                    Mass::book(&after).map_err(|mut error| {
                        error.what = format!("settled issue {}: {}", step.id, error.what);
                        error
                    })?;
                    let cost = replay.withdraw(&q, &step.id)?;
                    issued = issued.checked_add(cost).map_err(arithmetic)?;
                }
                Route::Transfer { .. } => {
                    return Err(mismatch("unexpected transfer in concentrate store"));
                }
            }
        }
        let closing = Mass::book(&replay.stock)?;
        let closing_usd = dollars(replay.minor)?;
        let issued_usd = dollars(issued)?;
        let sensitivity = Sensitivity {
            opening,
            opening_usd,
            opening_delta_usd: opening_usd.checked_sub(r.opening_usd).map_err(arithmetic)?,
            issued: settled_mass,
            issued_usd,
            closing,
            closing_usd,
            issued_delta_usd: issued_usd.checked_sub(r.issued_usd).map_err(arithmetic)?,
            closing_delta_usd: closing_usd
                .checked_sub(r.closing.cost_usd)
                .map_err(arithmetic)?,
            count_minus_replay: r.closing.external.minus(closing)?,
            before_prior_settlement: timing,
        };
        if sensitivity
            .issued_delta_usd
            .checked_add(sensitivity.closing_delta_usd)
            .map_err(arithmetic)?
            != sensitivity.opening_delta_usd
        {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                "settlement replay failed to conserve carrying cost",
            ));
        }
        self.history.push(Close {
            period: month.period.clone(),
            start_ns: book.start_ns,
            end_ns: book.end_ns,
            review_ns: count.review_ns,
            opening: sensitivity.opening_delta_usd,
            issued: sensitivity.issued_delta_usd,
            closing: sensitivity.closing_delta_usd,
            count_minus_replay: sensitivity.count_minus_replay,
            changed_weight: r
                .issues
                .iter()
                .rev()
                .find(|i| i.check.difference.dry_t != ZERO)
                .map(|i| i.shipment.lot.clone()),
        });
        self.previous = Some(Previous {
            site: book.site.clone(),
            account: account.clone(),
            end_ns: book.end_ns,
            review_ns: count.review_ns,
            closing: book.closing.clone(),
            minor: r.valuation.value.closing_cost_minor,
            replay,
        });
        Ok((self, r, sensitivity))
    }
}
