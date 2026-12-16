//! Exact, decision-support-only recovery bounds with all admitted source metadata retained.
//! Determinism: Exact

use std::fmt::Write as _;

use super::coverage::{BandChoice, BandMinimum, BandTestPlan, BandTests};
use super::parcels::{FeedCase, PartialHoldback};
use crate::card::render::{claim_json, js, rq, short_decimal};

use super::{
    BoundCard, BoundSummary, Interval, NO_CLAIM, RecoveryBoundModel, ShareRange, TestCondition,
    WeightBasis,
};

fn interval(value: Interval) -> String {
    format!(
        "{{\"lower\":{},\"upper\":{}}}",
        rq(value.lower),
        rq(value.upper)
    )
}

fn weights(value: &WeightBasis) -> String {
    match value {
        WeightBasis::Parcels(lots) => {
            let rows = lots
                .iter()
                .map(|(id, lot)| {
                    format!(
                        r#"{{"id":{},"role":{},"dry_tonnes":{},"grade_g_per_t":{}}}"#,
                        js(id),
                        js(lot.testwork.as_str()),
                        interval(lot.dry_tonnes),
                        interval(lot.grade_g_per_t)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!(r#"{{"basis":"parcels","lots":[{rows}]}}"#)
        }
        WeightBasis::ContainedMetal { untested_fraction } => format!(
            "{{\"basis\":\"contained_metal\",\"untested_fraction\":{}}}",
            interval(*untested_fraction)
        ),
        WeightBasis::DryTonnesAndGrade {
            tested_tonnes,
            tested_grade_g_per_t,
            untested_tonnes,
            untested_grade_g_per_t,
        } => format!(
            "{{\"basis\":\"dry_tonnes_and_grade\",\"tested_dry_metric_tonnes\":{},\"tested_grade_g_per_t\":{},\"untested_dry_metric_tonnes\":{},\"untested_grade_g_per_t\":{}}}",
            interval(*tested_tonnes),
            interval(*tested_grade_g_per_t),
            interval(*untested_tonnes),
            interval(*untested_grade_g_per_t)
        ),
    }
}

fn feed_fields(case: &FeedCase) -> String {
    let assessment = match &case.recovery {
        Ok((r, s)) => format!(
            r#""recovery":{},"stability":{},"refusal":null"#,
            interval(*r),
            js(s.as_str())
        ),
        Err(e) => format!(
            r#""recovery":null,"stability":null,"refusal":{{"code":{},"what":{},"fix":{}}}"#,
            js(e.code),
            js(&e.what),
            js(e.fix)
        ),
    };
    format!(
        r#""dry_tonnes":{},"contained_grams":{},"recovered_grams":{},"forgone_recovered_grams":{},{assessment}"#,
        interval(case.dry_tonnes),
        interval(case.contained_grams),
        interval(case.recovered_grams),
        interval(case.forgone_recovered_grams)
    )
}

fn case_json(case: &FeedCase) -> String {
    let held = case.held_back.as_deref().map_or_else(|| "null".into(), js);
    format!(r#"{{"held_back":{held},{}}}"#, feed_fields(case))
}

fn partial_holdback_json(value: &PartialHoldback, include_action: bool) -> String {
    let lot = js(&value.lot);
    let action = if include_action {
        let value = value
            .selection_action()
            .map_or_else(|| "null".into(), |id| js(&id));
        format!(r#","journal_action":{value}"#)
    } else {
        String::new()
    };
    match &value.minimum {
        Ok(minimum) => format!(
            r#"{{"lot":{lot},"status":"minimum","minimum_dry_tonne_fraction":{},"held_dry_tonnes":{},"retained_feed":{{{}}}{action}}}"#,
            rq(minimum.fraction),
            interval(minimum.held_dry_tonnes),
            feed_fields(&minimum.retained_feed)
        ),
        Err(limit) => format!(
            r#"{{"lot":{lot},"status":"impossible","reason":{},"what":{}{action}}}"#,
            js(limit.as_str()),
            js(limit.description())
        ),
    }
}

fn holdback_input(lot: &str) -> String {
    format!(r#"{{"lot":{},"basis":"proportional_same_grade"}}"#, js(lot))
}

pub(super) fn model_json(value: &RecoveryBoundModel) -> String {
    let interactions = value
        .interactions
        .iter()
        .map(|v| js(v))
        .collect::<Vec<_>>()
        .join(",");
    let partial = match value.partial_holdbacks.len() {
        0 => String::new(),
        1 => value
            .partial_holdbacks
            .first()
            .map_or_else(String::new, |lot| {
                format!(r#","partial_holdback":{}"#, holdback_input(lot))
            }),
        _ => {
            let inputs = value
                .partial_holdbacks
                .iter()
                .map(|lot| holdback_input(lot))
                .collect::<Vec<_>>()
                .join(",");
            format!(r#","partial_holdbacks":[{inputs}]"#)
        }
    };
    format!(
        "{{\"model_key\":{},\"question\":{},\"route\":{},\"metal\":{},\"additivity_basis\":{},\"untested_bound_basis\":{},\"weights\":{},\"tested_recovery\":{},\"untested_recovery\":{},\"threshold\":{},\"rule\":\"proceed_if_at_least\",\"interactions\":[{interactions}]{partial}}}",
        js(&value.model_key),
        js(&value.question),
        js(&value.route),
        js(&value.metal),
        js(&value.additivity_basis),
        js(&value.untested_bound_basis),
        weights(&value.weights),
        interval(value.tested_recovery),
        interval(value.untested_recovery),
        rq(value.threshold)
    )
}

fn condition(value: &TestCondition) -> String {
    match value {
        TestCondition::AlreadyStable => "{\"kind\":\"already_stable\"}".into(),
        TestCondition::RecoveryLowerAtLeast(bound) => format!(
            "{{\"kind\":\"untested_lower_at_least\",\"comparison\":\">=\",\"value\":{}}}",
            rq(*bound)
        ),
        TestCondition::RecoveryUpperBelow(bound) => format!(
            "{{\"kind\":\"untested_upper_below\",\"comparison\":\"<\",\"value\":{}}}",
            rq(*bound)
        ),
        TestCondition::Impossible { reason } => {
            format!("{{\"kind\":\"impossible\",\"reason\":{}}}", js(reason))
        }
    }
}

impl BandChoice {
    fn json(&self) -> String {
        let ids = js(&self.id);
        format!(
            r#"{{"bands":[{ids}],"contained_grams":{},"share_of_untested_metal":{},"proceed_condition":{},"stop_condition":{}}}"#,
            rq(self.grams),
            rq(self.share),
            condition(&self.proceed),
            condition(&self.stop)
        )
    }

    fn row(&self, out: &mut String) {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            md(&self.id),
            ratio(self.grams),
            ratio(self.share),
            requirement(&self.proceed),
            requirement(&self.stop)
        );
    }
}

fn requirement(condition: &TestCondition) -> String {
    match condition {
        TestCondition::RecoveryLowerAtLeast(x) => format!("lower ≥ {}", ratio(*x)),
        TestCondition::RecoveryUpperBelow(x) => format!("upper < {}", ratio(*x)),
        TestCondition::AlreadyStable => "Already stable".into(),
        TestCondition::Impossible { .. } => "Impossible in range".into(),
    }
}

impl BandMinimum {
    fn json(&self) -> String {
        match self {
            Self::AlreadyStable => r#"{"status":"already_stable","count":0}"#.into(),
            Self::Impossible => r#"{"status":"impossible","count":null}"#.into(),
            Self::Selected {
                ids,
                grams,
                condition: test,
            } => format!(
                r#"{{"status":"attainable","count":{},"bands":[{}],"contained_grams":{},"condition":{}}}"#,
                ids.len(),
                ids.iter().map(|id| js(id)).collect::<Vec<_>>().join(","),
                rq(*grams),
                condition(test)
            ),
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::AlreadyStable => {
                "No test needed. The current bounds already establish this.".into()
            }
            Self::Impossible => {
                "Impossible within the declared range, even with every band tested.".into()
            }
            Self::Selected {
                ids,
                grams,
                condition,
            } => format!(
                "{} {} ({}, {} contained grams), with {} on the group’s metal-weighted recovery.",
                ids.len(),
                if ids.len() == 1 { "band" } else { "bands" },
                md(&ids.join(", ")),
                short_decimal(*grams),
                requirement(condition)
            ),
        }
    }
}

impl BandTests {
    pub(super) fn json(&self) -> String {
        let rows = self
            .singles
            .iter()
            .map(BandChoice::json)
            .collect::<Vec<_>>()
            .join(",");
        format!(
            r#"{{"basis":{},"coverage_digest":{},"card_digest":{},"single_bands":[{rows}],"minimum_to_meet":{},"minimum_to_miss":{}}}"#,
            js(&self.basis),
            js(&self.coverage_digest),
            js(&self.card_digest),
            self.meet.json(),
            self.miss.json()
        )
    }
}

impl BandTestPlan {
    #[must_use]
    pub fn to_json(&self) -> String {
        claim_json(&self.0, &self.0.value.json())
    }

    #[must_use]
    pub fn to_markdown(&self) -> String {
        let tests = &self.0.value;
        let mut out = format!(
            "\n## Which untested bands could settle the decision?\n\nAssumption for individual bands — {}\n\n",
            md(&tests.basis)
        );
        if tests.singles.is_empty() {
            out.push_str("No uncovered band contains metal. There is no band test to propose.\n");
            return out;
        }
        let _ = writeln!(
            out,
            "**Fewest bands that could settle each outcome**\n\n- Meet the target — {}\n- Miss the target — {}\n\nThe calculation selects the most contained metal for each band count, breaking ties by band ID. Testing costs and the likelihood of those results are unknown.\n",
            tests.meet.describe(),
            tests.miss.describe()
        );
        out.push_str("Each row asks what a representative test must establish for the indicated metal. The declared untested range applies separately to each band. All other bands retain their full uncertainty. Shares refer to untested metal only. Equality with the target meets it.\n\n");
        out.push_str("| Band | Contained grams | Share | To meet target | To miss target |\n|---|---:|---:|---|---|\n");
        for choice in &tests.singles {
            choice.row(&mut out);
        }
        out
    }
}

pub(super) fn summary_json(value: &BoundSummary) -> String {
    let vertices = value.vertices.iter().map(|v| format!(
        "{{\"untested_metal_fraction\":{},\"tested_recovery\":{},\"untested_recovery\":{},\"aggregate_recovery\":{}}}",
        rq(v.untested_metal_fraction), rq(v.tested_recovery), rq(v.untested_recovery), rq(v.aggregate_recovery)
    )).collect::<Vec<_>>().join(",");
    let cases = if value.parcel_cases.is_empty() {
        String::new()
    } else {
        let rows = value
            .parcel_cases
            .iter()
            .map(case_json)
            .collect::<Vec<_>>()
            .join(",");
        format!(r#","parcel_cases":[{rows}]"#)
    };
    let partial = match value.partial_holdbacks.as_slice() {
        [] => String::new(),
        [holdback] => format!(
            r#","partial_holdback":{}"#,
            partial_holdback_json(holdback, false)
        ),
        options => {
            let options = options
                .iter()
                .map(|option| partial_holdback_json(option, true))
                .collect::<Vec<_>>()
                .join(",");
            let preferred = value
                .preferred_partial_holdbacks
                .iter()
                .map(|lot| js(lot))
                .collect::<Vec<_>>()
                .join(",");
            format!(
                r#","partial_holdback_comparison":{{"objective":"maximize_lower_bound_recovered_grams","preferred_lots":[{preferred}],"options":[{options}]}}"#
            )
        }
    };
    format!(
        "{{\"untested_metal_fraction\":{},\"recovery\":{},\"threshold\":{},\"stability\":{},\"proceed_condition\":{},\"stop_condition\":{},\"vertices\":[{vertices}]{cases}{partial}}}",
        interval(value.untested_metal_fraction),
        interval(value.recovery),
        rq(value.threshold),
        js(value.stability.as_str()),
        condition(&value.proceed_condition),
        condition(&value.stop_condition)
    )
}

fn md(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('*', "\\*")
        .replace('_', "\\_")
        .replace('[', "\\[")
        .replace(']', "\\]")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('`', "\\`")
}

fn ratio(value: super::Rat) -> String {
    format!("{}/{}", value.num(), value.den())
}

fn interval_text(value: Interval) -> String {
    format!("[{}, {}]", ratio(value.lower), ratio(value.upper))
}

fn lot_range(bounds: Interval, format: impl Fn(super::Rat) -> String) -> String {
    let lower = format(bounds.lower);
    if bounds.lower == bounds.upper {
        lower
    } else {
        format!("{lower}–{}", format(bounds.upper))
    }
}

fn write_holdback_comparison(out: &mut String, summary: &BoundSummary) {
    out.push_str("\n## Compare proportional holdbacks\n\nEach option splits one eligible lot at its stated grade. The objective is the largest lower bound on recovered metal among splits that meet the recovery target.\n\n");
    if summary.preferred_partial_holdbacks.is_empty() {
        out.push_str(
            "No declared single-lot split guarantees the target with positive retained metal.\n\n",
        );
    } else {
        let preferred = summary
            .preferred_partial_holdbacks
            .iter()
            .map(|lot| md(lot))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            out,
            "Greatest guaranteed recovered metal: **{preferred}**.\n"
        );
    }
    out.push_str("| Lot | Minimum dry-mass fraction held | Held dry tonnes | Retained recovered metal (g) | Forgone recovered metal (g) | Journal action |\n|---|---:|---:|---:|---:|---|\n");
    for option in &summary.partial_holdbacks {
        let lot = md(&option.lot);
        match &option.minimum {
            Ok(split) => {
                let action = option
                    .selection_action()
                    .map_or_else(|| "—".into(), |id| format!("`{id}`"));
                let _ = writeln!(
                    out,
                    "| {lot} | {} | {} | {} | {} | {action} |",
                    ratio(split.fraction),
                    lot_range(split.held_dry_tonnes, short_decimal),
                    lot_range(split.retained_feed.recovered_grams, short_decimal),
                    lot_range(split.retained_feed.forgone_recovered_grams, short_decimal)
                );
            }
            Err(limit) => {
                let _ = writeln!(out, "| {lot} | {} | — | — | — | — |", limit.description());
            }
        }
    }
}

fn condition_text(value: &TestCondition) -> String {
    match value {
        TestCondition::AlreadyStable => "Already stable under the admitted bounds.".into(),
        TestCondition::RecoveryLowerAtLeast(bound) => format!(
            "Untested recovery lower bound must be at least {} (inclusive).",
            ratio(*bound)
        ),
        TestCondition::RecoveryUpperBelow(bound) => format!(
            "Untested recovery upper bound must be below {} (strict; equality does not establish stopping).",
            ratio(*bound)
        ),
        TestCondition::Impossible { reason } => format!(
            "No admissible tightening can establish this choice: {}.",
            md(reason)
        ),
    }
}

fn windows_json(rule: &str, windows: super::Result<super::ShareWindows>) -> String {
    let range_json = |range: Option<ShareRange>| match range {
        None => "null".into(),
        Some(r) => format!(
            "{{\"lower\":{},\"upper\":{},\"lower_inclusive\":{},\"upper_inclusive\":{}}}",
            rq(r.interval.lower),
            rq(r.interval.upper),
            r.lower_inclusive,
            r.upper_inclusive
        ),
    };
    match windows {
        Ok((proceed, stop)) => format!(
            "{{\"rule\":{},\"status\":\"ok\",\"proceed\":{},\"stop\":{}}}",
            js(rule),
            range_json(proceed),
            range_json(stop)
        ),
        Err(e) => format!(
            "{{\"rule\":{},\"status\":\"refused\",\"code\":{},\"what\":{},\"fix\":{}}}",
            js(rule),
            js(e.code),
            js(&e.what),
            js(e.fix)
        ),
    }
}

impl BoundCard {
    /// Evaluated whole-feed choices with their exact journal actions, when the action fits.
    /// Actions are a view of the comparison and do not enter the bound card's digest.
    pub fn feed_journal_actions(&self) -> impl Iterator<Item = (&FeedCase, Option<String>)> + '_ {
        self.summary().parcel_cases.iter().map(|case| {
            let action = super::parcels::whole_feed_action(case.held_back.as_deref());
            (case, action)
        })
    }

    /// Deterministic exact report; the digest binds full input metadata and the checked summary.
    #[must_use]
    pub fn to_json(&self) -> String {
        let shares = windows_json("additive-contained-metal-share/v1", self.share_ranges());
        let dry = self.dry_share_ranges().transpose().map_or_else(
            || "null".into(),
            |windows| windows_json("additive-dry-tonne-share/v1", windows),
        );
        format!(
            "{{\"schema\":\"fmine.recovery-bounds-card.v1\",\"digest\":{},\"calibration\":\"not_established\",\"disclosure_eligible\":false,\"no_claim\":{},\"inputs\":{},\"result\":{},\"guaranteed_share_ranges\":{shares},\"guaranteed_dry_tonne_share_ranges\":{dry}}}",
            js(self.digest()),
            js(NO_CLAIM),
            claim_json(self.inputs(), &model_json(&self.inputs().value)),
            claim_json(self.claim(), &summary_json(self.summary()))
        )
    }

    /// A private decision-support card. Recovery fractions are exact and are not probability intervals.
    #[must_use]
    pub fn to_markdown(&self) -> String {
        let model = &self.inputs().value;
        let summary = self.summary();
        let mut out = format!(
            "# Untested-ore recovery bounds\n\n{}\n\nModel: {}. Route: {}. Metal: {}.\n\n**Decision: {}.** Proceed when aggregate recovery is at least {}. All fractions below are exact.\n\n| Quantity | Closed bounds |\n|---|---|\n| Untested share of contained metal | {} |\n| Tested recovery | {} |\n| Untested recovery | {} |\n| Aggregate recovery | {} |\n\n",
            md(&model.question),
            md(&model.model_key),
            md(&model.route),
            md(&model.metal),
            summary.stability.as_str(),
            ratio(summary.threshold),
            interval_text(summary.untested_metal_fraction),
            interval_text(model.tested_recovery),
            interval_text(model.untested_recovery),
            interval_text(summary.recovery)
        );
        out.push_str("## Untested share of contained metal\n\nWithin the declared share range, the following choices hold for every recovery in the stated bands. Shares outside both windows need more evidence.\n\n");
        let write_windows =
            |out: &mut String, windows: super::Result<super::ShareWindows>| match windows {
                Ok((proceed, stop)) => {
                    for (action, window) in [("Proceed", proceed), ("Stop", stop)] {
                        let description = window.map_or_else(
                            || "no admitted share".to_owned(),
                            |r| {
                                format!(
                                    "{}{}, {}{}",
                                    if r.lower_inclusive { "[" } else { "(" },
                                    ratio(r.interval.lower),
                                    ratio(r.interval.upper),
                                    if r.upper_inclusive { "]" } else { ")" }
                                )
                            },
                        );
                        let _ = writeln!(out, "- {action} — {description}");
                    }
                }
                Err(e) => {
                    let _ = writeln!(
                        out,
                        "Share calculation refused ({}). {} {}",
                        e.code,
                        md(&e.what),
                        md(e.fix)
                    );
                }
            };
        write_windows(&mut out, self.share_ranges());
        if !summary.parcel_cases.is_empty() {
            out.push_str("\n## Whole-lot holdbacks\n\nEach row uses the remaining feed without replacement. Forgone metal is the recovery lost this period with the same feed and recovery assumptions. Recovery percentages are rounded for display. Verdicts use the exact bounds in the JSON card. Pass the selected row's journal action to `decide journal record --action`.\n\n| Feed scenario | Dry tonnes | Contained metal (g) | Recovered metal (g) | Forgone metal (g) | Recovery (%) | Target verdict | Journal action |\n|---|---:|---:|---:|---:|---:|---|---|\n");
            for (case, action) in self.feed_journal_actions() {
                let label = case
                    .held_back
                    .as_ref()
                    .map_or_else(|| "All feed".into(), |id| format!("Hold back {}", md(id)));
                let (recovery, status) = match &case.recovery {
                    Ok((r, s)) => (
                        lot_range(*r, |v| format!("{:.2}", v.to_f64() * 100.0)),
                        s.as_str().replace('_', " "),
                    ),
                    Err(e) => ("—".into(), format!("{} · {}", e.code, md(&e.what))),
                };
                let action = action.map_or_else(
                    || "Action ID exceeds the journal limit".into(),
                    |id| format!("`{id}`"),
                );
                let _ = writeln!(
                    out,
                    "| {label} | {} | {} | {} | {} | {recovery} | {status} | {action} |",
                    lot_range(case.dry_tonnes, short_decimal),
                    lot_range(case.contained_grams, short_decimal),
                    lot_range(case.recovered_grams, short_decimal),
                    lot_range(case.forgone_recovered_grams, short_decimal)
                );
            }
        }
        if let [holdback] = summary.partial_holdbacks.as_slice() {
            let lot = md(&holdback.lot);
            out.push_str("\n## Minimum proportional holdback\n\n");
            out.push_str(
                "The split scales dry mass and contained metal at each admitted grade.\n\n",
            );
            match &holdback.minimum {
                Ok(minimum) => {
                    let feed = &minimum.retained_feed;
                    let action = if minimum.fraction == super::ZERO {
                        "All feed already meets the target for every admitted input.".into()
                    } else {
                        format!(
                            "Hold back **{} of the dry mass of {lot}** at the stated grade. This holds back {} dry tonnes and meets the target across all admitted inputs.",
                            ratio(minimum.fraction),
                            lot_range(minimum.held_dry_tonnes, short_decimal)
                        )
                    };
                    let _ = writeln!(
                        out,
                        "{action} Retained dry tonnes {}. Recovered metal {} g. Forgone recovered metal {} g.",
                        lot_range(feed.dry_tonnes, short_decimal),
                        lot_range(feed.recovered_grams, short_decimal),
                        lot_range(feed.forgone_recovered_grams, short_decimal),
                    );
                }
                Err(limit) => {
                    let _ = writeln!(out, "{lot}. {}", limit.description());
                }
            }
            if let Some(action) = holdback.journal_action() {
                let _ = writeln!(
                    out,
                    "\nRecord this split with `decide journal record --action {action}`."
                );
            }
        }
        if summary.partial_holdbacks.len() > 1 {
            write_holdback_comparison(&mut out, summary);
        }
        if let Some(windows) = self.dry_share_ranges().transpose() {
            out.push_str("\n## Untested share of dry feed tonnes\n\nThese windows use the available dry tonnes and hold across both declared grade and recovery ranges.\n\n");
            write_windows(&mut out, windows);
        }
        out.push('\n');
        if let WeightBasis::DryTonnesAndGrade {
            tested_tonnes,
            tested_grade_g_per_t,
            untested_tonnes,
            untested_grade_g_per_t,
        } = model.weights
        {
            let _ = writeln!(
                out,
                "Metal weights use dry tonnes multiplied by grade, never tonne shares.\n\n| Stratum | Dry metric tonnes | Grade, g/t |\n|---|---|---|\n| Tested | {} | {} |\n| Untested | {} | {} |\n",
                interval_text(tested_tonnes),
                interval_text(tested_grade_g_per_t),
                interval_text(untested_tonnes),
                interval_text(untested_grade_g_per_t)
            );
        }
        let _ = writeln!(
            out,
            "## What would resolve the decision\n\n- Stable proceed: {}\n- Stable stop: {}\n\nThese conditions tighten the admitted untested recovery bounds while retaining the other assumptions. They assign no probability or monetary value to a test.\n\n## Declared validity\n\nAdditivity: {}\n\nUntested-bound basis: {}\n\nThe bound is conditional on these declarations. A declared blending interaction refuses aggregation.\n\n## Endpoint checks\n\n| Untested metal share | Tested recovery | Untested recovery | Aggregate recovery |\n|---|---|---|---|",
            condition_text(&summary.proceed_condition),
            condition_text(&summary.stop_condition),
            md(&model.additivity_basis),
            md(&model.untested_bound_basis)
        );
        for v in &summary.vertices {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} |",
                ratio(v.untested_metal_fraction),
                ratio(v.tested_recovery),
                ratio(v.untested_recovery),
                ratio(v.aggregate_recovery)
            );
        }
        let _ = writeln!(
            out,
            "\n## Evidence and residual uncertainty\n\nInput Claim: `{}`. Result Claim: `{}`. Receipt: `{}`.\n\nInput evidence: {:?}; output evidence: {:?}. Confidentiality: {}. Calibration is not established.\n",
            self.inputs().claim_id,
            self.claim().claim_id,
            self.digest(),
            self.inputs().evidence,
            self.claim().evidence,
            md(&self.claim().confidentiality().to_string())
        );
        for u in &self.claim().uu_terms {
            let _ = writeln!(
                out,
                "- {}: {}. Trigger: {}. Declared downside: {} USD million.",
                md(&u.scenario_id),
                md(&u.description),
                md(&u.trigger_indicator),
                u.downside_exposure_usd_m
            );
        }
        let _ = writeln!(
            out,
            "\n| Source | SHA-256 | Locator / original token |\n|---|---|---|"
        );
        for a in &self.inputs().anchors {
            let hash = a
                .artifact_sha256
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            let _ = writeln!(
                out,
                "| {} | {} | {} |",
                md(&a.artifact_path),
                hash,
                md(&a.locator)
            );
        }
        let _ = writeln!(out, "\n{NO_CLAIM}");
        out
    }
}
