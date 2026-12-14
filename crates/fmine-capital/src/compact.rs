//! DESIGN (bd-oul0). Stream the complete static population, retaining only extremal witnesses.
//! Determinism: Exact (ascending masks over byte-sorted candidate IDs, exact joint-state risk).

use super::*;
use render::{ids, js, md, ratio, rq};

pub const MAX_CANDIDATES: usize = 20;
pub(super) const MAX_ROWS: usize = 8_388_608;

#[derive(Debug, Clone, PartialEq)]
pub struct Witness {
    pub mask: usize,
    pub selected: Vec<String>,
    pub spend: Money,
    pub minimum_cash_slack: Option<Rat>,
    pub mean: Rat,
    pub tail_loss: Rat,
    pub outcomes: Vec<(String, Rat)>,
    pub ties: usize,
    /// Bit i (least significant first in each byte) selects mask + i, including the first winner.
    pub tied_offsets: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub subsets: usize,
    pub feasible: usize,
    /// Disjoint first failures, with the count and lowest failing mask for each reason.
    pub rejected: BTreeMap<&'static str, (usize, usize)>,
    pub unit: &'static str,
    pub before_limit: Option<Witness>,
    pub minimum_loss: Option<Witness>,
    pub winner: Option<Witness>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedCompact {
    inputs: ProgramInputs,
    claim: Claim<Summary>,
    digest: String,
}

impl Summary {
    fn reject(&mut self, reason: &'static str, mask: usize) {
        self.rejected.entry(reason).or_insert((0, mask)).0 += 1;
    }
}

fn retain(
    current: &mut Option<Witness>,
    mask: usize,
    order: impl FnOnce(&Witness) -> std::cmp::Ordering,
    witness: impl FnOnce() -> Witness,
) {
    if let Some(best) = current {
        match order(best) {
            std::cmp::Ordering::Less => return,
            std::cmp::Ordering::Equal => {
                // DESIGN. Offset from the first optimum so a strict improvement resets in constant space.
                let offset = mask - best.mask;
                best.tied_offsets.resize(1 + offset / 8, 0);
                best.tied_offsets[offset / 8] |= 1 << (offset % 8);
                best.ties += 1;
                return;
            }
            std::cmp::Ordering::Greater => {}
        }
    }
    *current = Some(witness());
}

pub(super) fn check_size(n: usize, states: usize, periods: usize) -> Result<()> {
    if !(1..=MAX_CANDIDATES).contains(&n)
        || !(1..=MAX_STATES).contains(&states)
        || periods > MAX_CASH_PERIODS
        || states * (periods + 1) > MAX_ROWS >> n
    {
        return Err(bad(
            RefusalCode::NoClaimInDomain201,
            "compact comparison requires 1..=20 candidates, 1..=256 states, at most 16 periods and at most 8388608 subset-state checkpoints",
        ));
    }
    Ok(())
}

/// Exact static selection. A missing winner means every declared subset failed a constraint.
pub fn evaluate(inputs: &ProgramInputs) -> Result<EvaluatedCompact> {
    let n = inputs.candidates.len();
    check_size(
        n,
        inputs.weights.value.states.len(),
        inputs
            .funding_schedule
            .as_ref()
            .map_or(0, |s| s.value.periods.len()),
    )?;
    if inputs.entity_funding.is_some()
        || !inputs.entity_valuations.is_empty()
        || inputs.selection_stability.is_some()
        || inputs.robustness.is_some()
        || inputs.permits.is_some()
    {
        return Err(bad(
            RefusalCode::NoClaimInDomain201,
            "compact comparison requires a single static objective without entity funding, secondary valuations, stability, robustness or permits",
        ));
    }
    let (metadata, _, _) = validate_with_limits(inputs, MAX_CANDIDATES, MAX_ROWS)?;
    let inputs = canonicalized(inputs);
    let policy = &inputs.policy.value;
    let states = &inputs.weights.value.states;
    let candidates = &inputs.candidates;
    let funding = inputs.funding.as_ref().map(|c| FundingIndex::new(&c.value));
    let schedule = inputs
        .funding_schedule
        .as_ref()
        .map(|c| FundingScheduleIndex {
            declaration: &c.value,
            candidate_count: n,
        });
    let equity = inputs
        .equity
        .as_ref()
        .map(|c| EquityIndex::new(&c.value, candidates))
        .transpose()?;
    let limit = match &inputs.equity {
        Some(c) => c.value.max_tail_loss_per_share,
        None => policy.max_tail_loss.map(amount).transpose()?,
    };
    let mut summary = Summary {
        subsets: 1 << n,
        feasible: 0,
        rejected: BTreeMap::new(),
        unit: if equity.is_some() {
            "USD/actual share"
        } else {
            "USD"
        },
        before_limit: None,
        minimum_loss: None,
        winner: None,
    };
    let mut requires = vec![0_usize; n];
    let mut excludes = vec![0_usize; n];
    for (i, c) in candidates.iter().enumerate() {
        for (j, other) in candidates.iter().enumerate() {
            if c.value.requires.contains(&other.value.candidate_id) {
                requires[i] |= 1 << j;
            }
            if i != j
                && c.value.exclusion_group.is_some()
                && c.value.exclusion_group == other.value.exclusion_group
            {
                excludes[i] |= 1 << j;
            }
        }
    }
    let mut outcomes = Vec::with_capacity(states.len());
    'subsets: for mask in 0..summary.subsets {
        let selected = || (0..n).filter(|i| mask & (1 << i) != 0);
        let names = || {
            selected()
                .map(|i| candidates[i].value.candidate_id.clone())
                .collect::<Vec<_>>()
        };
        let mut spend = 0;
        let mut required = 0;
        let mut excluded = 0;
        for i in selected() {
            spend = checked_minor_add(spend, candidates[i].value.cost.minor)?;
            required |= requires[i];
            excluded |= excludes[i];
        }
        if spend > policy.budget.minor {
            summary.reject("budget", mask);
            continue;
        }
        if required & !mask != 0 {
            summary.reject("prerequisite", mask);
            continue;
        }
        if excluded & mask != 0 {
            summary.reject("exclusion", mask);
            continue;
        }
        let slack = if let Some(index) = &funding {
            Some(index.assess(&names())?.minimum_slack.major)
        } else if let Some(index) = &schedule {
            let initial = if policy.payoff_convention == CASH_PAYOFF_CONVENTION {
                spend
            } else {
                0
            };
            Some(index.assess(mask, initial)?.minimum_slack.major)
        } else {
            None
        };
        if slack.is_some_and(|s| s.signum() < 0) {
            summary.reject("funding", mask);
            continue;
        }
        outcomes.clear();
        let shares = equity
            .as_ref()
            .map(|index| index.assess(mask))
            .transpose()?;
        for (state, (_, weight)) in states.iter().enumerate() {
            let payoff = if let Some(shares) = &shares {
                let Some(change) = &shares.states[state].delta_nav_per_share else {
                    summary.reject("nonpositive_shares", mask);
                    continue 'subsets;
                };
                change.major
            } else {
                let minor = selected().try_fold(0, |sum, i| {
                    checked_minor_add(sum, candidates[i].value.payoffs[state].1.minor)
                })?;
                arithmetic(Rat::new(minor, Money::SCALE))?
            };
            outcomes.push((payoff, *weight));
        }
        let law = ExactDistribution::new(&outcomes)?;
        let mean = law.mean();
        let tail_loss = law.tail_loss(policy.tail_mass)?;
        let witness = || Witness {
            mask,
            selected: names(),
            spend: Money::from_minor(policy.currency, spend),
            minimum_cash_slack: slack,
            mean,
            tail_loss,
            outcomes: states
                .iter()
                .zip(&outcomes)
                .map(|((id, _), (value, _))| (id.clone(), *value))
                .collect(),
            ties: 1,
            tied_offsets: vec![1],
        };
        let better = |w: &Witness| exact_compare(mean, w.mean);
        retain(&mut summary.before_limit, mask, better, witness);
        retain(
            &mut summary.minimum_loss,
            mask,
            |w| exact_compare(w.tail_loss, tail_loss),
            witness,
        );
        if limit.is_some_and(|cap| exact_compare(tail_loss, cap).is_gt()) {
            summary.reject("tail_loss", mask);
            continue;
        }
        summary.feasible += 1;
        retain(&mut summary.winner, mask, better, witness);
    }
    let mut binding = Encoder::new_frame(*b"CAPC", 1);
    binding.put_str(&render::inputs_json(&inputs));
    binding.put_str(&summary.json());
    binding.put_str(no_claim_for(&inputs));
    let digest = sha256(&binding.finish()).to_hex();
    let claim = metadata.claim(
        "capital.compact-static/1",
        summary,
        &format!("capital-compact/v1:{digest}"),
        AdditivityClass::NonAdditive,
        false,
    );
    Ok(EvaluatedCompact {
        inputs,
        claim,
        digest,
    })
}

impl Summary {
    fn json(&self) -> String {
        let witness = |item: &Option<Witness>| {
            let Some(w) = item else { return "null".into() };
            let outcomes = w
                .outcomes
                .iter()
                .map(|(id, value)| format!("[{},{}]", js(id), rq(*value)))
                .collect::<Vec<_>>()
                .join(",");
            format!(
                r#"{{"mask":{},"selected":{},"spend_usd":{},"minimum_cash_slack_usd":{},"mean":{},"tail_loss":{},"outcomes":[{outcomes}],"ties":{},"tied_offsets_lsb0_hex":{}}}"#,
                w.mask,
                ids(&w.selected),
                render::mq(w.spend),
                w.minimum_cash_slack.map_or_else(|| "null".into(), rq),
                rq(w.mean),
                rq(w.tail_loss),
                w.ties,
                js(&render::hex(&w.tied_offsets))
            )
        };
        let rejected = self
            .rejected
            .iter()
            .map(|(reason, (count, mask))| {
                format!(r#"{}:{{"count":{count},"first_mask":{mask}}}"#, js(reason))
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            r#"{{"subsets":{},"feasible":{},"first_failures":{{{rejected}}},"unit":{},"tie_break":"lowest mask over ascending candidate IDs","before_limit":{},"minimum_loss":{},"winner":{}}}"#,
            self.subsets,
            self.feasible,
            js(self.unit),
            witness(&self.before_limit),
            witness(&self.minimum_loss),
            witness(&self.winner)
        )
    }
}

impl EvaluatedCompact {
    #[must_use]
    pub fn claim(&self) -> &Claim<Summary> {
        &self.claim
    }

    #[must_use]
    pub fn no_claim(&self) -> &'static str {
        no_claim_for(&self.inputs)
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        let summary = self.claim.value.json();
        format!(
            r#"{{"schema":"fmine.capital-compact.v1","digest":{},"summary":{summary},"claim":{},"inputs":{},"no_claim":{},"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}"#,
            js(&self.digest),
            render::claim_json(&self.claim, &summary),
            render::inputs_json(&self.inputs),
            js(self.no_claim())
        )
    }

    #[must_use]
    pub fn to_brief(&self) -> String {
        let s = &self.claim.value;
        let p = &self.inputs.policy.value;
        let cap = match &self.inputs.equity {
            Some(equity) => equity.value.max_tail_loss_per_share.map(ratio),
            None => p.max_tail_loss.map(render::money_ratio),
        };
        let mut lines = vec![format!(
            "# Static capital comparison\n\n{} of {} subsets meet all declared limits. Budget {} USD. Tail mass {}. Signed loss limit {}. Mean and loss are in {}. Ties show the lowest mask over ascending candidate IDs.\n",
            s.feasible,
            s.subsets,
            render::money_ratio(p.budget),
            ratio(p.tail_mass),
            cap.unwrap_or_else(|| "undeclared".into()),
            s.unit
        )];
        if s.winner.is_none() {
            lines.push("No feasible subset.".into());
        }
        for (label, item) in [
            ("Selected", &s.winner),
            ("Before the risk limit", &s.before_limit),
            ("Lowest signed loss CVaR", &s.minimum_loss),
        ] {
            if let Some(w) = item {
                let names = if w.selected.is_empty() {
                    "Hold cash".into()
                } else {
                    md(&w.selected.join(", "))
                };
                lines.push(format!(
                    "- {label} — {names} (mask {}, {} tied). Spend {} USD, mean {}, signed loss CVaR {}.",
                    w.mask,
                    w.ties,
                    render::money_ratio(w.spend),
                    ratio(w.mean),
                    ratio(w.tail_loss)
                ));
            }
        }
        for (reason, (count, mask)) in &s.rejected {
            lines.push(format!(
                "- First failure `{reason}` for {count} subsets, starting at mask {mask}."
            ));
        }
        lines.push(format!("\nComparison SHA-256 `{}`.", self.digest));
        lines.join("\n")
    }

    #[must_use]
    pub fn to_markdown(&self) -> String {
        format!("{}\n\n{}\n", self.to_brief(), self.no_claim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{
        candidate_claim, equity_claim, inputs, policy_claim, r, schedule_claim, set_candidate_flow,
        set_share_change, usd, with_cash_valuation, with_equity, with_schedule,
    };

    fn singles(n: usize) -> ProgramInputs {
        let names: Vec<_> = (0..n).map(|i| format!("c{i:02}")).collect();
        let rows: Vec<_> = names.iter().map(|id| (id.as_str(), 1, &[1][..])).collect();
        inputs(&rows, &[ONE], 1, ONE, None)
    }

    #[test]
    fn complete_masks_and_stable_ties_across_word_boundaries() {
        for n in [1, 8, 9, 16, 17, 20] {
            let mut p = singles(n);
            let first = evaluate(&p).unwrap();
            let s = &first.claim.value;
            assert_eq!((s.subsets, s.feasible), (1 << n, n + 1));
            let best = s.winner.as_ref().unwrap();
            assert_eq!((best.mask, best.ties), (1, n));
            assert_eq!(
                s.rejected.values().map(|v| v.0).sum::<usize>(),
                (1 << n) - n - 1
            );
            if n <= 8 {
                let full = crate::evaluate(&p).unwrap();
                assert_eq!(full.summary().feasible_winners.len(), best.ties);
                assert_eq!(full.summary().choices[best.mask].selected, best.selected);
            } else {
                assert!(crate::evaluate(&p).is_err());
            }
            p.candidates.reverse();
            assert_eq!(first, evaluate(&p).unwrap());
        }
        for n in [0, 21] {
            assert!(evaluate(&singles(n)).is_err());
        }
    }

    #[test]
    fn twenty_candidates_preserve_high_bits_in_prerequisites_and_selection() {
        let mut p = singles(20);
        for (i, c) in p.candidates.iter_mut().enumerate() {
            let mut v = c.value.clone();
            if i >= 16 {
                v.cost = usd(0);
                v.payoffs[0].1 = usd(10);
                if i < 19 {
                    v.requires.push(format!("c{}", i + 1));
                }
            } else {
                v.cost = usd(2);
            }
            *c = candidate_claim(v);
        }
        let report = evaluate(&p).unwrap();
        let s = &report.claim.value;
        assert_eq!((s.subsets, s.feasible), (1_048_576, 5));
        assert_eq!(s.rejected["prerequisite"], (11, 1 << 16));
        let best = s.winner.as_ref().unwrap();
        assert_eq!(best.mask, 0xf0000);
        assert_eq!(best.selected, ["c16", "c17", "c18", "c19"]);
        assert_eq!(best.mean, r(40, 1));
        let mut end = p.candidates[19].value.clone();
        end.requires.push("c16".into());
        p.candidates[19] = candidate_claim(end);
        assert!(evaluate(&p).unwrap_err().what.contains("cycle"));
    }

    #[test]
    fn fractional_tail_separates_equal_means_and_respects_exclusion() {
        let mut p = inputs(
            &[("acquisition", 1, &[-6, 6]), ("stream", 1, &[3, 3])],
            &[r(1, 4), r(3, 4)],
            2,
            r(1, 2),
            Some(-3),
        );
        for c in &mut p.candidates {
            let mut v = c.value.clone();
            v.exclusion_group = Some("same-royalty".into());
            v.payoffs.reverse();
            *c = candidate_claim(v);
        }
        let s = evaluate(&p).unwrap().claim.value;
        assert_eq!(s.rejected["exclusion"], (1, 3));
        let before = s.before_limit.unwrap();
        assert_eq!(
            (before.ties, before.mean, before.tail_loss),
            (2, r(3, 1), ZERO)
        );
        let best = s.winner.unwrap();
        assert_eq!(best.selected, ["stream"]);
        assert_eq!(best.tail_loss, r(-3, 1));
        let mut policy = p.policy.value.clone();
        policy.max_tail_loss = Some(usd(-4));
        p.policy = policy_claim(policy);
        let s = evaluate(&p).unwrap().claim.value;
        assert_eq!((s.feasible, s.winner), (0, None));
        assert_eq!(s.minimum_loss.unwrap().tail_loss, r(-3, 1));
    }

    #[test]
    fn joint_cash_shortfall_precedes_later_recovery_and_shares_are_actual() {
        let p = inputs(&[("a", 1, &[1]), ("b", 1, &[2])], &[ONE], 2, ONE, None);
        let mut cash = with_schedule(with_cash_valuation(p.clone()));
        let mut schedule = cash.funding_schedule.as_ref().unwrap().value.clone();
        for id in ["a", "b"] {
            set_candidate_flow(&mut schedule, "start", id, "s0", -40);
            set_candidate_flow(&mut schedule, "finish", id, "s0", 100);
        }
        cash.funding_schedule = Some(schedule_claim(schedule));
        let s = evaluate(&cash).unwrap().claim.value;
        assert_eq!(s.rejected["funding"], (1, 3));
        assert_eq!(s.winner.unwrap().minimum_cash_slack, Some(r(39, 1)));
        let mut equity = with_equity(p, &[100], r(10, 1));
        let mut basis = equity.equity.as_ref().unwrap().value.clone();
        set_share_change(&mut basis, "a", "s0", r(-1, 1));
        set_share_change(&mut basis, "b", "s0", r(-9, 1));
        basis.max_tail_loss_per_share = Some(r(-92, 1));
        equity.equity = Some(equity_claim(basis));
        let s = evaluate(&equity).unwrap().claim.value;
        assert_eq!(s.rejected["nonpositive_shares"], (1, 3));
        assert_eq!(s.winner.unwrap().mean, r(92, 1));
    }

    #[test]
    fn oversized_work_and_checked_spend_overflow_refuse() {
        let mut p = singles(20);
        p.weights.value.states.resize(9, ("surplus".into(), ONE));
        assert_eq!(evaluate(&p).unwrap_err().code, "FMINE-REF-201");
        let mut p = singles(2);
        let mut v = p.candidates[0].value.clone();
        v.cost = Money::from_minor(Currency::USD, i128::MAX);
        p.candidates[0] = candidate_claim(v);
        assert_eq!(evaluate(&p).unwrap_err().code, "FMINE-REF-207");
    }
}
