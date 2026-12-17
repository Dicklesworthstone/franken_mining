//! DESIGN (bd-uxg1, §15.8 and §19.3). Compare a fixed shift quote with the existing roster.
//! Determinism: BitwisePortable

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrewHours;

/// One bottleneck role in one period. Other roles keep their binary availability.
/// The quoted incremental cost is excluded from all block contributions.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub role: String,
    pub available_at_ns: i64,
    pub source: SourceAnchor,
    pub regular_hours: Qty<CrewHours>,
    pub extra_hours: Qty<CrewHours>,
    pub fee_usd: Qty<Usd>,
    /// Hours to extract the entire remaining inventory, by actual block ID.
    pub block_hours: BTreeMap<String, Qty<CrewHours>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Usage {
    pub used_hours: Qty<CrewHours>,
    /// Blocks where the shared hour limit actually reduced feasible extraction.
    pub limited_blocks: BTreeSet<String>,
}

#[derive(Clone, Copy)]
pub(super) struct Shift<'a> {
    offer: &'a Offer,
    hours: ExactQty,
    expanded: bool,
}

impl Shift<'_> {
    pub(super) fn validate(self, input: &ExecutionInput) -> Result<(), Refusal> {
        let o = self.offer;
        label(&o.role)?;
        source(&o.source)?;
        if o.available_at_ns > input.decision_cutoff_ns {
            return Err(Refusal::new(
                RefusalCode::AssayLookahead108,
                "crew offer was unavailable at the decision cut",
            ));
        }
        if o.block_hours.is_empty()
            || o.block_hours.len() > input.blocks.len()
            || exact(o.regular_hours.value())?.signum() < 0
            || exact(o.extra_hours.value())?.signum() <= 0
            || exact(o.fee_usd.value())?.signum() < 0
        {
            return Err(domain(
                "crew offer requires matching blocks, nonnegative regular hours and fee, and positive extra hours",
            ));
        }
        let mut count = 0;
        for b in &input.blocks {
            if b.crew_role.as_ref() == Some(&o.role) {
                count += 1;
                let id = &b.block.block_id;
                let h = o
                    .block_hours
                    .get(id)
                    .ok_or_else(|| domain(format!("missing crew hours for block {id}")))?;
                if exact(h.value())?.signum() <= 0 {
                    return Err(domain(format!("block {id} requires positive crew hours")));
                }
            }
        }
        if count != o.block_hours.len() {
            return Err(domain(
                "crew hours name an unknown block or a different role",
            ));
        }
        Ok(())
    }

    pub(super) fn encode(self, enc: &mut Encoder) -> Result<(), Refusal> {
        let o = self.offer;
        enc.put_str(&o.role);
        encode_source(enc, &o.source);
        enc.put_i64(o.available_at_ns);
        enc.put_u8(u8::from(self.expanded));
        let mut number = |q: ExactQty| {
            enc.put_i128(q.num());
            enc.put_i128(q.den());
        };
        for v in [
            o.regular_hours.value(),
            o.extra_hours.value(),
            o.fee_usd.value(),
        ] {
            number(exact(v)?);
        }
        enc.put_u64(o.block_hours.len() as u64);
        for (id, h) in &o.block_hours {
            enc.put_str(id);
            let q = exact(h.value())?;
            enc.put_i128(q.num());
            enc.put_i128(q.den());
        }
        Ok(())
    }
}

pub(super) struct Ledger<'a> {
    shift: Shift<'a>,
    used: ExactQty,
    limited: BTreeSet<String>,
}

impl<'a> Ledger<'a> {
    pub(super) fn new(shift: Shift<'a>) -> Self {
        Self {
            shift,
            used: ZERO,
            limited: BTreeSet::new(),
        }
    }

    pub(super) fn allocate(
        &mut self,
        id: &str,
        request: ExactQty,
        mass: ExactQty,
    ) -> Result<ExactQty, Refusal> {
        let Some(hours) = self.shift.offer.block_hours.get(id) else {
            return Ok(request);
        };
        let full = exact(hours.value())?;
        let left = self.shift.hours.checked_sub(self.used).map_err(numerical)?;
        let required = request
            .checked_div(mass)
            .and_then(|share| share.checked_mul(full))
            .map_err(numerical)?;
        if required.checked_cmp(left).map_err(numerical)?.is_gt() {
            self.limited.insert(id.to_owned());
            self.used = self.shift.hours;
            left.checked_div(full)
                .and_then(|share| share.checked_mul(mass))
                .map_err(numerical)
        } else {
            self.used = self.used.checked_add(required).map_err(numerical)?;
            Ok(request)
        }
    }

    pub(super) fn finish(self) -> Result<Usage, Refusal> {
        Ok(Usage {
            used_hours: reported(self.used)?,
            limited_blocks: self.limited,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub plan_id: String,
    pub scenario_id: String,
    pub best_regular_plan_id: String,
    pub best_regular_usd: Qty<Usd>,
    pub same_plan_gain_usd: Qty<Usd>,
    /// None if even free extra hours cannot match the best regular plan.
    pub break_even_fee_usd: Option<Qty<Usd>>,
    pub after_fee_usd: Qty<Usd>,
    pub margin_vs_best_regular_usd: Qty<Usd>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub regular: ExecutionReport,
    pub expanded: ExecutionReport,
    pub offer: Offer,
    pub comparisons: Vec<Comparison>,
    pub digest_hex: String,
}

/// Re-execute the same block orders, including substitutions and precedence, under both rosters.
/// The best regular alternative is conditional on each scenario, never an ex-ante switch policy.
pub fn compare(input: &ExecutionInput, offer: &Offer) -> Result<Report, Refusal> {
    let hours = exact(offer.regular_hours.value())?;
    let regular = evaluate(
        input,
        Some(Shift {
            offer,
            hours,
            expanded: false,
        }),
    )?;
    let expanded = evaluate(
        input,
        Some(Shift {
            offer,
            hours: hours
                .checked_add(exact(offer.extra_hours.value())?)
                .map_err(numerical)?,
            expanded: true,
        }),
    )?;
    let fee = exact(offer.fee_usd.value())?;
    let mut comparisons = Vec::with_capacity(regular.cases.len());
    // Both evaluations have identical canonical scenario-major, plan-minor order.
    let n = input.plans.len();
    for (base, extra) in regular.cases.chunks(n).zip(expanded.cases.chunks(n)) {
        let mut best = &base[0];
        let mut value = exact(best.executed_net_value_usd.value())?;
        for case in &base[1..] {
            let amount = exact(case.executed_net_value_usd.value())?;
            if amount.checked_cmp(value).map_err(numerical)?.is_gt() {
                best = case;
                value = amount;
            }
        }
        for (old, new) in base.iter().zip(extra) {
            let gross = exact(new.executed_net_value_usd.value())?;
            let after_fee = gross.checked_sub(fee).map_err(numerical)?;
            let limit = gross.checked_sub(value).map_err(numerical)?;
            comparisons.push(Comparison {
                plan_id: new.plan_id.clone(),
                scenario_id: new.scenario_id.clone(),
                best_regular_plan_id: best.plan_id.clone(),
                best_regular_usd: best.executed_net_value_usd,
                same_plan_gain_usd: reported(
                    gross
                        .checked_sub(exact(old.executed_net_value_usd.value())?)
                        .map_err(numerical)?,
                )?,
                break_even_fee_usd: (limit.signum() >= 0).then(|| reported(limit)).transpose()?,
                after_fee_usd: reported(after_fee)?,
                margin_vs_best_regular_usd: reported(
                    after_fee.checked_sub(value).map_err(numerical)?,
                )?,
            });
        }
    }
    let mut enc = Encoder::new_frame(*b"SCOV", 1);
    enc.put_str(&regular.digest_hex);
    enc.put_str(&expanded.digest_hex);
    Ok(Report {
        regular,
        expanded,
        offer: offer.clone(),
        comparisons,
        digest_hex: blake3_hash(&enc.finish()).to_hex(),
    })
}
