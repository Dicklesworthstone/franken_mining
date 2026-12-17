//! DESIGN (bd-84gk, §23.8): gold acquisition, minority stake or an earn-in with one drilling signal.
//! Determinism: Exact (USD at the decision date, except for explicitly nominal review amounts).

use super::*;
use crate::render::{js, rq, value_tag};

#[derive(Debug, Clone)]
pub struct Terms {
    pub indicated_oz: Rat,
    pub inferred_oz: Rat,
    pub haircut_retained: Rat,
    pub indicated_conversion: Rat,
    pub review_discount_factor: Rat,
    pub buy_usd: Rat,
    pub stake_fraction: Rat,
    pub stake_usd: Rat,
    pub earn_fraction: Rat,
    pub fee_usd: Rat,
    pub strike_usd: Rat,
    pub opening_room_usd: Rat,
    pub min_life_years: Rat,
    pub min_annual_oz: Rat,
    pub max_cost_percentile: Rat,
    pub states: BTreeMap<String, Scenario>,
}

#[derive(Debug, Clone)]
pub struct Scenario {
    pub signal: String,
    pub weight: Rat,
    pub inferred_conversion: Rat,
    pub development: Rat,
    pub usd_per_oz: Rat,
    /// Liability at review outside the per-ounce margin, independent of development.
    pub other_cost_usd: Rat,
    /// Before this deal, net of other commitments and the treasury floor.
    pub review_room_usd: Rat,
    pub life_years: Rat,
    pub annual_oz: Rat,
    pub cost_percentile: Rat,
}

impl Terms {
    pub fn canonical_tag(&self) -> String {
        let mut enc = Encoder::new_frame(*b"DEAL", 1);
        let put = |enc: &mut Encoder, values: &[Rat]| {
            for q in values {
                enc.put_i128(q.num());
                enc.put_i128(q.den());
            }
        };
        put(
            &mut enc,
            &[
                self.indicated_oz,
                self.inferred_oz,
                self.haircut_retained,
                self.indicated_conversion,
                self.review_discount_factor,
                self.buy_usd,
                self.stake_fraction,
                self.stake_usd,
                self.earn_fraction,
                self.fee_usd,
                self.strike_usd,
                self.opening_room_usd,
                self.min_life_years,
                self.min_annual_oz,
                self.max_cost_percentile,
            ],
        );
        for (id, s) in &self.states {
            enc.put_str(id);
            enc.put_str(&s.signal);
            put(
                &mut enc,
                &[
                    s.weight,
                    s.inferred_conversion,
                    s.development,
                    s.usd_per_oz,
                    s.other_cost_usd,
                    s.review_room_usd,
                    s.life_years,
                    s.annual_oz,
                    s.cost_percentile,
                ],
            );
        }
        format!("gold-deal/1:{}", sha256(&enc.finish()))
    }
}

#[derive(Debug)]
pub struct Alternative {
    pub id: &'static str,
    pub label: &'static str,
    pub expected_usd: Rat,
    pub expected_loss_usd: Rat,
    pub worst_usd: Rat,
    pub funding_slack_usd: Rat,
    pub margin_usd: Option<Rat>,
    pub max_upfront_usd: Option<Rat>,
    exercise_cases_usd: Rat,
}

#[derive(Debug)]
pub struct Branch {
    pub probability: Rat,
    // Unconditional contribution if exercised, excluding the fee already paid.
    contribution: Rat,
    pub conditional_gain_usd: Rat,
    pub exercise_room_usd: Rat,
    pub exercise: bool,
}

#[derive(Debug)]
pub struct Comparison {
    pub choices: Vec<Alternative>,
    pub branches: BTreeMap<String, Branch>,
    pub buy_implied_conversion: Option<Rat>,
    pub stake_implied_conversion: Option<Rat>,
    pub information_value_usd: Option<Rat>,
    pub screen_weight: Rat,
    pub sensitivity: Option<ExerciseSensitivity>,
    paths: Vec<String>,
}

/// Reweight the two groups without changing their internal joint distributions.
/// Cash limits still apply to the original support, including at weights zero and one.
#[derive(Debug)]
pub struct ExerciseSensitivity {
    pub weight: Rat,
    pub interval: Option<CompetitiveInterval>,
}

#[derive(Debug)]
pub struct CompetitiveInterval {
    pub low: Rat,
    pub high: Rat,
    pub low_rival: Option<&'static str>,
    pub high_rival: Option<&'static str>,
}

impl ExerciseSensitivity {
    fn to_json(&self) -> String {
        let weight = rq(self.weight);
        let Some(band) = &self.interval else {
            return format!(r#"{{"weight":{weight},"competitive":false}}"#);
        };
        format!(
            r#"{{"weight":{weight},"competitive":true,"low":{},"high":{},"low_rival":{},"high_rival":{}}}"#,
            rq(band.low),
            rq(band.high),
            band.low_rival.map_or_else(|| "null".into(), js),
            band.high_rival.map_or_else(|| "null".into(), js)
        )
    }
}

fn optional(q: Option<Rat>) -> String {
    q.map_or_else(|| "null".into(), rq)
}

impl Comparison {
    pub fn to_json(&self) -> String {
        let choices = self.choices.iter().map(|a| format!(
            r#"{{"id":{},"funded":{},"expected_usd":{},"expected_loss_usd":{},"worst_usd":{},"funding_slack_usd":{},"margin_vs_best_funded_other_usd":{},"max_competitive_upfront_usd":{}}}"#,
            js(a.id), a.funding_slack_usd.signum() >= 0, rq(a.expected_usd), rq(a.expected_loss_usd),
            rq(a.worst_usd), rq(a.funding_slack_usd), optional(a.margin_usd), optional(a.max_upfront_usd),
        )).collect::<Vec<_>>().join(",");
        let branches = self.branches.iter().map(|(signal, b)| format!(
            r#"{{"signal":{},"probability":{},"conditional_gain_pv_usd":{},"room_after_strike_usd":{},"exercise":{}}}"#,
            js(signal), rq(b.probability), rq(b.conditional_gain_usd), rq(b.exercise_room_usd), b.exercise,
        )).collect::<Vec<_>>().join(",");
        format!(
            r#"{{"alternatives":[{choices}],"branches":[{branches}],"states":[{}],"buy_implied_conversion":{},"stake_implied_conversion":{},"information_value_usd":{},"screen_weight":{},"exercise_weight_sensitivity":{}}}"#,
            self.paths.join(","),
            optional(self.buy_implied_conversion),
            optional(self.stake_implied_conversion),
            optional(self.information_value_usd),
            rq(self.screen_weight),
            self.sensitivity
                .as_ref()
                .map_or_else(|| "null".into(), ExerciseSensitivity::to_json)
        )
    }
}

fn min(a: Rat, b: Rat) -> Rat {
    if exact_compare(a, b).is_lt() { a } else { b }
}
fn add(a: Rat, b: Rat) -> Result<Rat> {
    arithmetic(a.checked_add(b))
}
fn sub(a: Rat, b: Rat) -> Result<Rat> {
    arithmetic(a.checked_sub(b))
}
fn mul(a: Rat, b: Rat) -> Result<Rat> {
    arithmetic(a.checked_mul(b))
}

struct Path<'a> {
    id: &'a str,
    state: &'a Scenario,
    pv: Rat,
    exercise_gain: Rat,
    distances: [Rat; 3],
}

// Every signal offers a binary exercise choice. Enumerate these few policies so that
// increasing the fee may cut off a profitable signal, even before cash runs out today.
fn fee_limit(
    branches: &BTreeMap<String, Branch>,
    room: Rat,
    fee: Rat,
    rival: Rat,
) -> Result<Option<Rat>> {
    let mut best = None;
    for mask in 0..(1 << branches.len()) {
        let mut limit = room;
        let mut gross = ZERO;
        for (i, branch) in branches.values().enumerate() {
            if mask & (1 << i) != 0 {
                limit = min(limit, add(branch.exercise_room_usd, fee)?);
                gross = add(gross, branch.contribution)?;
            }
        }
        let cap = min(limit, sub(gross, rival)?);
        if cap.signum() >= 0 && best.is_none_or(|prev| exact_compare(cap, prev).is_gt()) {
            best = Some(cap);
        }
    }
    Ok(best)
}

fn competitive_interval(
    choices: &[Alternative],
    weight: Rat,
) -> Result<Option<CompetitiveInterval>> {
    let earn = choices
        .iter()
        .find(|c| c.id == "earn")
        .ok_or_else(|| internal("missing earn-in"))?;
    let mut band = CompetitiveInterval {
        low: ZERO,
        high: ONE,
        low_rival: None,
        high_rival: None,
    };
    for rival in choices
        .iter()
        .filter(|c| c.id != "earn" && c.funding_slack_usd.signum() >= 0)
    {
        // The advantage over each rival is affine in the new exercise weight.
        // Its two endpoints are the conditional means on lapse and exercise.
        let exercised = sub(earn.exercise_cases_usd, rival.exercise_cases_usd)?;
        let lapsed = sub(sub(earn.expected_usd, rival.expected_usd)?, exercised)?;
        let left = arithmetic(lapsed.checked_div(sub(ONE, weight)?))?;
        let right = arithmetic(exercised.checked_div(weight))?;
        if left.signum() < 0 && right.signum() < 0 {
            return Ok(None);
        }
        if left.signum() >= 0 && right.signum() >= 0 {
            continue;
        }
        let crossing = arithmetic(left.checked_div(sub(left, right)?))?;
        if left.signum() < 0 && exact_compare(crossing, band.low).is_gt() {
            band.low = crossing;
            band.low_rival = Some(rival.id);
        } else if right.signum() < 0 && exact_compare(crossing, band.high).is_lt() {
            band.high = crossing;
            band.high_rival = Some(rival.id);
        }
    }
    Ok(exact_compare(band.low, band.high).is_le().then_some(band))
}

/// Only the signal is observed. Hidden state payoffs and treasury limits stay paired.
pub fn compare(input: &Claim<Terms>) -> Result<Claim<Comparison>> {
    let t = &input.value;
    admit(input, &t.canonical_tag(), AdditivityClass::NonAdditive)?;
    let unit = |q: Rat| q.signum() >= 0 && exact_compare(q, ONE).is_le();
    if t.states.is_empty()
        || t.states.len() > MAX_STATES
        || [
            t.haircut_retained,
            t.indicated_conversion,
            t.review_discount_factor,
            t.stake_fraction,
            t.earn_fraction,
        ]
        .iter()
        .any(|&x| !unit(x) || x == ZERO)
        || [
            t.indicated_oz,
            t.inferred_oz,
            t.buy_usd,
            t.stake_usd,
            t.fee_usd,
            t.strike_usd,
            t.opening_room_usd,
        ]
        .iter()
        .any(|x| x.signum() < 0)
        || exact_compare(t.stake_fraction, arithmetic(Rat::new(1, 2))?).is_ge()
        || t.min_life_years.signum() <= 0
        || t.min_annual_oz.signum() <= 0
        || !unit(t.max_cost_percentile)
    {
        return Err(invalid(
            "invalid gold quantities, fractions, cash or screen limits",
        ));
    }
    let mut room = t.opening_room_usd;
    let mut mass = ZERO;
    let mut screen_weight = ZERO;
    let mut base = ZERO;
    let mut slope = ZERO;
    let mut branches = BTreeMap::new();
    let mut paths = Vec::new();
    let scale = mul(t.haircut_retained, t.indicated_conversion)?;
    let strike = mul(t.review_discount_factor, t.strike_usd)?;
    for (id, s) in &t.states {
        if !key(id)
            || !key(&s.signal)
            || !unit(s.weight)
            || s.weight == ZERO
            || !unit(s.inferred_conversion)
            || !unit(s.development)
            || !unit(s.cost_percentile)
            || [
                s.usd_per_oz,
                s.other_cost_usd,
                s.review_room_usd,
                s.life_years,
                s.annual_oz,
            ]
            .iter()
            .any(|x| x.signum() < 0)
        {
            return Err(invalid(format!("invalid gold deal state {id}")));
        }
        mass = add(mass, s.weight)?;
        room = min(room, s.review_room_usd);
        let per_oz = mul(mul(scale, s.development)?, s.usd_per_oz)?;
        let fixed = mul(
            t.review_discount_factor,
            sub(mul(per_oz, t.indicated_oz)?, s.other_cost_usd)?,
        )?;
        let variable = mul(t.review_discount_factor, mul(per_oz, t.inferred_oz)?)?;
        base = add(base, mul(s.weight, fixed)?)?;
        slope = add(slope, mul(s.weight, variable)?)?;
        let pv = add(fixed, mul(variable, s.inferred_conversion)?)?;
        let exercise_gain = sub(mul(t.earn_fraction, pv)?, strike)?;
        let slack = sub(sub(s.review_room_usd, t.strike_usd)?, t.fee_usd)?;
        let b = branches.entry(s.signal.clone()).or_insert(Branch {
            probability: ZERO,
            contribution: ZERO,
            conditional_gain_usd: ZERO,
            exercise_room_usd: slack,
            exercise: false,
        });
        b.probability = add(b.probability, s.weight)?;
        b.contribution = add(b.contribution, mul(s.weight, exercise_gain)?)?;
        b.exercise_room_usd = min(b.exercise_room_usd, slack);
        let distances = [
            sub(s.life_years, t.min_life_years)?,
            sub(s.annual_oz, t.min_annual_oz)?,
            sub(t.max_cost_percentile, s.cost_percentile)?,
        ];
        if distances.iter().all(|d| d.signum() >= 0) {
            screen_weight = add(screen_weight, s.weight)?;
        }
        paths.push(Path {
            id,
            state: s,
            pv,
            exercise_gain,
            distances,
        });
    }
    if mass != ONE || branches.len() > MAX_OBSERVATIONS {
        return Err(invalid(
            "gold deal weights must sum to one with at most four observation classes",
        ));
    }
    let mut adaptive = ZERO;
    let mut exercise_weight = ZERO;
    let mut blind = ZERO;
    let mut earn_room = sub(room, t.fee_usd)?;
    let mut blind_funded = earn_room.signum() >= 0;
    for b in branches.values_mut() {
        b.conditional_gain_usd = arithmetic(b.contribution.checked_div(b.probability))?;
        blind = add(blind, b.contribution)?;
        blind_funded &= b.exercise_room_usd.signum() >= 0;
        b.exercise = b.contribution.signum() > 0
            && b.exercise_room_usd.signum() >= 0
            && earn_room.signum() >= 0;
        if b.exercise {
            exercise_weight = add(exercise_weight, b.probability)?;
            earn_room = min(earn_room, b.exercise_room_usd);
            adaptive = add(adaptive, b.contribution)?;
        }
    }
    let information_value_usd = if earn_room.signum() < 0 {
        None
    } else {
        Some(sub(
            adaptive,
            if blind_funded && blind.signum() > 0 {
                blind
            } else {
                ZERO
            },
        )?)
    };
    let mut choices = Vec::new();
    let mut outcomes = Vec::new();
    for (id, label, price) in [
        ("walk", "Walk away", ZERO),
        ("buy", "Buy outright", t.buy_usd),
        ("stake", "Minority stake", t.stake_usd),
        ("earn", "Staged earn-in", t.fee_usd),
    ] {
        choices.push(Alternative {
            id,
            label,
            expected_usd: ZERO,
            expected_loss_usd: ZERO,
            exercise_cases_usd: ZERO,
            worst_usd: ZERO,
            funding_slack_usd: if id == "earn" {
                earn_room
            } else {
                sub(room, price)?
            },
            margin_usd: None,
            max_upfront_usd: None,
        });
    }
    for (i, p) in paths.iter().enumerate() {
        let signal = &p.state.signal;
        let exercise = branches
            .get(signal)
            .ok_or_else(|| internal("missing drilling signal"))?
            .exercise;
        let gain = if exercise { p.exercise_gain } else { ZERO };
        let net = [
            ZERO,
            sub(p.pv, t.buy_usd)?,
            sub(mul(p.pv, t.stake_fraction)?, t.stake_usd)?,
            sub(gain, t.fee_usd)?,
        ];
        for (a, value) in choices.iter_mut().zip(net) {
            let weighted = mul(p.state.weight, value)?;
            if exercise {
                a.exercise_cases_usd = add(a.exercise_cases_usd, weighted)?;
            }
            a.expected_usd = add(a.expected_usd, weighted)?;
            if value.signum() < 0 {
                a.expected_loss_usd = sub(a.expected_loss_usd, weighted)?;
            }
            a.worst_usd = if i == 0 {
                value
            } else {
                min(a.worst_usd, value)
            };
        }
        let [life, annual, cost] = p.distances;
        outcomes.push(format!(
            r#"{{"id":{},"signal":{},"weight":{},"full_pv_usd":{},"buy_net_usd":{},"stake_net_usd":{},"earn_net_usd":{},"life_margin_years":{},"annual_margin_oz":{},"cost_percentile_headroom":{}}}"#,
            js(p.id), js(signal), rq(p.state.weight), rq(p.pv), rq(net[1]),rq(net[2]),rq(net[3]),rq(life),rq(annual),rq(cost)
        ));
    }
    let funded: Vec<_> = choices
        .iter()
        .filter(|a| a.funding_slack_usd.signum() >= 0)
        .map(|a| (a.id, a.expected_usd))
        .collect();
    for a in &mut choices {
        let rival = funded
            .iter()
            .filter(|(id, _)| *id != a.id)
            .map(|(_, v)| *v)
            .max_by(|a, b| exact_compare(*a, *b));
        // Walk is always funded. When it is the only possibility, it has no rival.
        if let Some(rival) = rival {
            let margin = sub(a.expected_usd, rival)?;
            a.margin_usd = Some(margin);
            a.max_upfront_usd = match a.id {
                "walk" => None,
                "earn" => fee_limit(&branches, room, t.fee_usd, rival)?,
                _ => {
                    let price = if a.id == "buy" {
                        t.buy_usd
                    } else {
                        t.stake_usd
                    };
                    let limit = min(room, add(price, margin)?);
                    (limit.signum() >= 0).then_some(limit)
                }
            };
        }
    }
    let implied = |price| {
        if slope == ZERO {
            return Ok(None);
        }
        arithmetic(sub(price, base)?.checked_div(slope)).map(Some)
    };
    let sensitivity = if exercise_weight == ZERO || exercise_weight == ONE {
        None
    } else {
        Some(ExerciseSensitivity {
            weight: exercise_weight,
            interval: competitive_interval(&choices, exercise_weight)?,
        })
    };
    let comparison = Comparison {
        sensitivity,
        choices,
        branches,
        paths: outcomes,
        screen_weight,
        information_value_usd,
        buy_implied_conversion: implied(t.buy_usd)?,
        stake_implied_conversion: implied(arithmetic(t.stake_usd.checked_div(t.stake_fraction))?)?,
    };
    let mut meta = Metadata::new();
    meta.include(input)?;
    let tag = value_tag("gold-deal-result/1", &comparison.to_json());
    Ok(meta.claim(
        "capital.gold-deal/1",
        comparison,
        &tag,
        AdditivityClass::NonAdditive,
        false,
    ))
}
