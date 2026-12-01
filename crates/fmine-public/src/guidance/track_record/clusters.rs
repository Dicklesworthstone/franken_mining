//! DESIGN (BD-341.S4): source-bound cluster projection beside the unchanged dated track record.
//! No source, vintage or missing member is selected by its numerical value or bootstrap result.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use fmine_calib::guidance_scores::{self, clusters as kernel};
use fmine_core::{Digest32, Encoder, blake3_hash};
use fmine_evidence::{Refusal, RefusalCode};

use super::{
    Interval, Rat, TrackRecordReport, TrackRecordRow, js, normalized_basis, stated_guidance,
};

pub use kernel::Axis;

pub const SCHEMA: &str = "fmine.guidance.track-record.clusters.v1";
pub const NO_CLAIM: &str = "Descriptive site/year partitions with an explicitly selected one-axis percentile block bootstrap. Independent selected clusters are assumed, not established; simultaneous site and year dependence is not covered. The estimand gives each cluster equal weight. Sparse, incomplete or degenerate populations retain their evidence and have no sampling interval. No calibration, site ranking, effective-sample-size estimate, causal attribution or historical-registration claim.";
pub const CROSSED_SCHEMA: &str = "fmine.guidance.track-record.clusters.v2";
pub const CROSSED_NO_CLAIM: &str = "Descriptive site/year partitions with an explicitly selected crossed pigeonhole bootstrap and an equal-cell estimand. Exchangeable year and site levels are assumed, not established; serial dependence and trends are not covered. Nominal percentile intervals are approximate and may be conservative; no two-way-robust or calibrated coverage guarantee is made. Incomplete, sparse or degenerate panels retain all declared evidence without a sampling interval. No site ranking, effective-sample-size estimate, causal attribution or historical-registration claim.";
pub const CROSSED_OBSERVED_SCHEMA: &str = "fmine.guidance.track-record.clusters.v3";
pub const CROSSED_OBSERVED_NO_CLAIM: &str = "Descriptive site/year partitions with an explicitly selected crossed pigeonhole bootstrap for the mean of registered observed cells. Absent site/year intersections are not imputed; declared members with unresolved outcomes remain in the population and block sampling inference. Each resample is normalized by its total weight on declared cells. At least 20 distinct years and 20 distinct sites and varying resolved values are required. Any zero-total-weight resample leaves the sampling interval unavailable; no draw is discarded or retried. Exchangeable year and site levels are assumed, not established; serial dependence and trends are not covered. Nominal percentile intervals are approximate, with no calibrated or two-way-robust coverage guarantee. No site ranking, effective-sample-size estimate, causal attribution or historical-registration claim.";

#[derive(Debug, Clone)]
pub struct MemberSources {
    pub id: String,
    pub guidance: Vec<String>,
    pub outcomes: Vec<String>,
    pub outcome_claims: Vec<String>,
    pub status: String,
}

#[derive(Debug, Clone)]
pub struct Group {
    pub metric: String,
    pub unit: String,
    pub basis: String,
    pub selector: &'static str,
    pub sources: Vec<MemberSources>,
    pub assessment: kernel::ClusterReport,
}

/// The immutable wrapper binds the entire original source report, both outcome selectors and inference policy.
#[derive(Debug, Clone)]
pub struct Report {
    source: TrackRecordReport,
    axis: Axis,
    groups: Vec<Group>,
    digest: Digest32,
}

fn error(message: &str) -> Refusal {
    Refusal::new(
        RefusalCode::FrozenRecordMutation507,
        format!("guidance cluster projection: {message}"),
    )
}

type Families<'a> =
    BTreeMap<(String, String, String), BTreeMap<(String, u16), Vec<&'a TrackRecordRow>>>;

/// The source adapter already verified bytes, dates, bases and reader agreement. Recheck its bound
/// interpretation, then retain every earliest-guidance family, including ties and unusable outcomes.
pub fn assess(source: TrackRecordReport, axis: Axis) -> Result<Report, Refusal> {
    if source.rows.iter().any(|row| {
        [&row.first_published, &row.latest_registered]
            .iter()
            .any(|outcome| outcome.score.is_some() && outcome.sources.is_empty())
    }) {
        return Err(error("scored outcome has no retained source citation"));
    }
    if source.digest != blake3_hash(source.body().as_bytes()) {
        return Err(error("base report differs from its bound digest"));
    }
    let mut families = Families::new();
    for row in source.rows.iter().filter(|row| row.earliest_registered) {
        families
            .entry((
                row.metric.clone(),
                row.guidance.unit.clone(),
                normalized_basis(&row.guidance, &row.metric),
            ))
            .or_default()
            .entry((row.site.clone(), row.year))
            .or_default()
            .push(row);
    }
    let mut groups = Vec::new();
    for ((metric, unit, basis), family) in families {
        for latest in [false, true] {
            let mut members = Vec::new();
            let mut sources = Vec::new();
            for ((site, year), rows) in &family {
                let id = format!("{site}/{year}");
                let mut member = kernel::Member {
                    id: id.clone(),
                    site: site.clone(),
                    year: *year,
                    guidance: None,
                    outcome: None,
                };
                let mut links = MemberSources {
                    id,
                    guidance: Vec::new(),
                    outcomes: Vec::new(),
                    outcome_claims: Vec::new(),
                    status: "ambiguous_earliest_guidance".into(),
                };
                for row in rows {
                    links.guidance.push(format!(
                        "{}@{}",
                        row.guidance.locator, row.guidance.doc_sha256
                    ));
                    let outcome = if latest {
                        &row.latest_registered
                    } else {
                        &row.first_published
                    };
                    for cell in &outcome.sources {
                        links.outcomes.push(format!(
                            "{}@{}",
                            cell.locator, cell.key.reporting_vintage.file_sha256
                        ));
                        links.outcome_claims.push(cell.claim.claim_id.to_string());
                    }
                    if rows.len() == 1 && !row.ambiguous_earliest {
                        let guidance = stated_guidance(&row.guidance)?;
                        let score = outcome
                            .printed
                            .map(|p| guidance_scores::score(guidance, p))
                            .transpose()
                            .map_err(|_| error("retained source outcome cannot be scored"))?;
                        if score != outcome.score
                            || (outcome.printed.is_some() && outcome.refusal.is_some())
                        {
                            return Err(error("retained outcome and source-bound score disagree"));
                        }
                        member.guidance = Some(guidance);
                        member.outcome = outcome.printed;
                        links.status = outcome.status.into();
                    }
                }
                links.guidance.sort();
                links.outcomes.sort();
                links.outcome_claims.sort();
                links.outcome_claims.dedup();
                members.push(member);
                sources.push(links);
            }
            groups.push(Group {
                metric: metric.clone(),
                unit: unit.clone(),
                basis: basis.clone(),
                selector: if latest {
                    "latest_registered"
                } else {
                    "first_published"
                },
                assessment: kernel::assess(&members, axis)?,
                sources,
            });
        }
    }
    let mut report = Report {
        source,
        axis,
        groups,
        digest: Digest32::default(),
    };
    let version = match axis {
        Axis::Year | Axis::Site => 1,
        Axis::Crossed => 2,
        Axis::CrossedObserved => 3,
    };
    let mut frame = Encoder::new_frame(*b"GTCL", version);
    frame.put_str(&report.body());
    report.digest = blake3_hash(&frame.finish());
    Ok(report)
}

fn rat(value: Rat) -> String {
    js(&format!("{}/{}", value.num(), value.den()))
}
fn optional(value: Option<Rat>) -> String {
    value.map_or_else(|| "null".into(), rat)
}
fn interval(value: Option<Interval>) -> String {
    value.map_or_else(
        || "null".into(),
        |i| {
            format!(
                "{{\"lo\":{},\"hi\":{},\"lo_strict\":{},\"hi_strict\":{}}}",
                rat(i.lo),
                rat(i.hi),
                i.lo_strict,
                i.hi_strict
            )
        },
    )
}
fn strings(values: &[String]) -> String {
    values.iter().map(|s| js(s)).collect::<Vec<_>>().join(",")
}

fn cluster_json(c: &kernel::Cluster) -> String {
    format!(
        "{{\"id\":{},\"members\":[{}],\"n_members\":{},\"n_resolved\":{},\"n_unknown_guidance\":{},\"n_range_members\":{},\"n_resolved_ranges\":{},\"observed_hit_rate\":{},\"hit_completion_bounds\":{},\"rounding_hit_completion_bounds\":{},\"observed_mean_z\":{},\"observed_mean_z_rounding_bounds\":{}}}",
        js(&c.id),
        strings(&c.members),
        c.members.len(),
        c.resolved,
        c.unknown_guidance,
        c.range_members,
        c.resolved_ranges,
        optional(c.hit_rate),
        interval(Some(c.hit_completion)),
        interval(Some(c.rounding_hit_completion)),
        optional(c.observed_mean_z),
        interval(c.observed_mean_z_rounding),
    )
}

fn projection_json(p: &kernel::Projection, axis: Axis) -> String {
    let point_name = if matches!(axis, Axis::Crossed | Axis::CrossedObserved) {
        "equal_cell_point"
    } else {
        "equal_cluster_point"
    };
    let diagnostics = if axis == Axis::CrossedObserved {
        format!(
            ",\"bootstrap_replicates_attempted\":{},\"zero_weight_replicates\":{}",
            p.zero_weight_replicates
                .map_or_else(|| "null".into(), |_| kernel::REPLICATES.to_string()),
            p.zero_weight_replicates
                .map_or_else(|| "null".into(), |n| n.to_string()),
        )
    } else {
        String::new()
    };
    format!(
        "{{\"{point_name}\":{},\"rounding_bounds\":{},\"completion_bounds\":{},\"nominal_90_percentile_interval\":{},\"percentile_interval_rounding_enclosure\":{},\"inference_unavailable\":{}{diagnostics}}}",
        optional(p.point),
        interval(p.rounding_bounds),
        interval(p.completion_bounds),
        interval(p.interval_90),
        interval(p.interval_90_rounding_enclosure),
        p.unavailable.map_or_else(|| "null".into(), js),
    )
}

impl Report {
    #[must_use]
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }
    #[must_use]
    pub fn source(&self) -> &TrackRecordReport {
        &self.source
    }
    #[must_use]
    pub fn digest(&self) -> Digest32 {
        self.digest
    }

    #[must_use]
    pub fn no_claim(&self) -> &'static str {
        match self.axis {
            Axis::Year | Axis::Site => NO_CLAIM,
            Axis::Crossed => CROSSED_NO_CLAIM,
            Axis::CrossedObserved => CROSSED_OBSERVED_NO_CLAIM,
        }
    }

    fn body(&self) -> String {
        let crossed = matches!(self.axis, Axis::Crossed | Axis::CrossedObserved);
        let schema = match self.axis {
            Axis::Year | Axis::Site => SCHEMA,
            Axis::Crossed => CROSSED_SCHEMA,
            Axis::CrossedObserved => CROSSED_OBSERVED_SCHEMA,
        };
        let floor = if crossed {
            "minimum_clusters_per_axis"
        } else {
            "minimum_clusters"
        };
        let policy = match self.axis {
            Axis::Crossed => {
                ",\"sampling_axes\":[\"year\",\"site\"],\"estimand\":\"equal_registered_site_year_mean\",\"panel_requirement\":\"complete_rectangle\""
            }
            Axis::CrossedObserved => {
                ",\"sampling_axes\":[\"year\",\"site\"],\"estimand\":\"equal_registered_observed_site_year_mean\",\"panel_requirement\":\"declared_cells_only\",\"replicate_normalization\":\"declared_cell_weight_sum\",\"zero_weight_policy\":\"sampling_interval_unavailable\""
            }
            Axis::Year | Axis::Site => "",
        };
        let groups = self.groups.iter().map(|g| {
            let a = &g.assessment;
            let panel = if crossed {
                let cells = a.years.len() * a.sites.len();
                format!(",\"n_panel_cells\":{cells},\"n_unrepresented_cells\":{},\"complete_site_year_panel\":{}", cells - a.n_members, cells == a.n_members)
            } else { String::new() };
            let sources = g.sources.iter().map(|s| format!(
                "{{\"id\":{},\"status\":{},\"guidance_sources\":[{}],\"outcome_sources\":[{}],\"outcome_claims\":[{}]}}",
                js(&s.id), js(&s.status), strings(&s.guidance), strings(&s.outcomes), strings(&s.outcome_claims),
            )).collect::<Vec<_>>().join(",");
            format!(
                "{{\"metric\":{},\"unit\":{},\"basis\":{},\"selector\":{},\"n_members\":{},\"n_unresolved\":{},\"n_year_clusters\":{},\"n_site_clusters\":{}{panel},\"members\":[{sources}],\"year_clusters\":[{}],\"site_clusters\":[{}],\"hit_rate\":{},\"mean_z\":{}}}",
                js(&g.metric), js(&g.unit), js(&g.basis), js(g.selector), a.n_members, a.n_unresolved, a.years.len(), a.sites.len(),
                a.years.iter().map(cluster_json).collect::<Vec<_>>().join(","), a.sites.iter().map(cluster_json).collect::<Vec<_>>().join(","),
                projection_json(&a.hit, self.axis), projection_json(&a.bias, self.axis),
            )
        }).collect::<Vec<_>>().join(",");
        format!(
            "\"schema\":\"{schema}\",\"source_report_digest\":{},\"selected_axis\":{},\"rules_version\":{},\"bootstrap_replicates\":{},\"seed\":{},\"{floor}\":{},\"method\":{}{policy},\"assumption_verified\":false,\"two_way_cluster_robust\":false,\"effective_sample_size\":null,\"flag\":\"descriptive\",\"groups\":[{groups}],\"source_report\":{},\"no_claim\":{}",
            js(&self.source.digest.to_hex()),
            js(self.axis.as_str()),
            js(self.axis.rule()),
            kernel::REPLICATES,
            js(&format!("{:016x}", kernel::SEED)),
            kernel::MIN_CLUSTERS,
            js(self.axis.method()),
            self.source.to_json(),
            js(self.no_claim()),
        )
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        format!(
            "{{\"digest\":{},{}}}",
            js(&self.digest.to_hex()),
            self.body()
        )
    }

    #[must_use]
    pub fn to_markdown(&self) -> String {
        let crossed = matches!(self.axis, Axis::Crossed | Axis::CrossedObserved);
        let no_claim = self.no_claim();
        let mean_label = if crossed {
            "Equal-cell"
        } else {
            "Equal-cluster"
        };
        let assumption_label = if crossed {
            "resampling"
        } else {
            "independent-cluster"
        };
        let mut out = format!(
            "# Guidance cluster uncertainty\n\n{no_claim}\n\nSelected {assumption_label} assumption: **{}**. {method}\n\nThis projection's nominal intervals are approximate sampling intervals. They are not the legacy report's IID binomial intervals. Rounding enclosures additionally propagate the source intervals through the same draws; they are not another confidence level.\n\n",
            self.axis.as_str(),
            method = self.axis.method()
        );
        let shown = |x: Option<Rat>| {
            x.map_or_else(
                || "unavailable".into(),
                |v| format!("{}/{}", v.num(), v.den()),
            )
        };
        let bounds = |x: Option<Interval>| {
            x.map_or_else(
                || "unavailable".into(),
                |i| format!("[{}, {}]", shown(Some(i.lo)), shown(Some(i.hi))),
            )
        };
        let text = |s: &str| s.replace('|', "\\|").replace(['\r', '\n'], " ");
        for group in &self.groups {
            let a = &group.assessment;
            let _ = writeln!(
                out,
                "## {} / {} / {}\n\n{} members; {} unresolved; {} year clusters; {} site clusters. Unit: {}.\n\n| Statistic | {mean_label} mean | Nominal 90% sampling interval | Rounding enclosure of interval | Unavailable reason |\n|---|---|---|---|---|",
                text(&group.metric),
                text(&group.basis),
                group.selector,
                a.n_members,
                a.n_unresolved,
                a.years.len(),
                a.sites.len(),
                text(&group.unit)
            );
            for (name, p) in [
                ("Printed guidance hit rate", &a.hit),
                ("Normalized range position z", &a.bias),
            ] {
                let _ = writeln!(
                    out,
                    "| {name} | {} | {} | {} | {} |",
                    shown(p.point),
                    bounds(p.interval_90),
                    bounds(p.interval_90_rounding_enclosure),
                    p.unavailable.unwrap_or("—")
                );
            }
            let _ = writeln!(
                out,
                "\n{mean_label} missing-outcome hit bounds: {}. Rounding-aware bounds: {}. These describe the registered finite population, not a sampling confidence interval.\n",
                bounds(a.hit.completion_bounds),
                bounds(a.hit.rounding_bounds)
            );
            if crossed {
                let panel_cells = a.years.len() * a.sites.len();
                let _ = writeln!(
                    out,
                    "Declared panel: {panel_cells} site/year intersections; {} unrepresented. Completion bounds cover declared members only; absent intersections are not imputed.\n",
                    panel_cells - a.n_members
                );
            }
            if self.axis == Axis::CrossedObserved {
                let empty_draws = |p: &kernel::Projection| {
                    p.zero_weight_replicates.map_or_else(
                        || "not attempted".into(),
                        |n| format!("{n}/{}", kernel::REPLICATES),
                    )
                };
                let _ = writeln!(
                    out,
                    "Zero-total-weight resamples: hit rate — {}; mean z — {}. Counts include every attempted draw; any nonzero count leaves the sampling interval unavailable.\n",
                    empty_draws(&a.hit),
                    empty_draws(&a.bias),
                );
            }
            out.push_str("| Partition | Cluster | Declared / resolved members | Range / resolved range members | Observed mean z |\n|---|---|---|---|---|\n");
            for (axis, clusters) in [("year", &a.years), ("site", &a.sites)] {
                for c in clusters {
                    let _ = writeln!(
                        out,
                        "| {axis} | {} | {} / {} | {} / {} | {} |",
                        text(&c.id),
                        c.members.len(),
                        c.resolved,
                        c.range_members,
                        c.resolved_ranges,
                        shown(c.observed_mean_z)
                    );
                }
            }
            out.push('\n');
        }
        let _ = writeln!(
            out,
            "Cluster projection digest: `{}`. Unchanged base report digest: `{}`.\n\n## Complete source comparison\n\n{}",
            self.digest.to_hex(),
            self.source.digest.to_hex(),
            self.source.to_markdown()
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_bound_projection_keeps_original_missing_and_later_appearance_separate() {
        let source = super::super::synthetic().unwrap();
        let bytes = source.to_json();
        let projection = assess(source.clone(), Axis::Year).unwrap();
        assert_eq!(projection.source().to_json(), bytes);
        assert_eq!(projection.groups.len(), 2);
        assert!(
            projection
                .groups
                .iter()
                .all(|g| g.assessment.n_members == 2 && g.assessment.n_unresolved == 1)
        );
        assert_ne!(
            projection.groups[0].assessment.years[0].observed_mean_z,
            projection.groups[1].assessment.years[0].observed_mean_z
        );
        assert!(
            projection
                .groups
                .iter()
                .all(|g| g.assessment.bias.unavailable == Some("unresolved_members"))
        );
        let json = projection.to_json();
        assert!(json.contains(&source.digest.to_hex()));
        assert!(json.contains("\"two_way_cluster_robust\":false"));
        assert!(json.contains(&source.rows[0].guidance.doc_sha256));
        assert!(
            projection
                .to_markdown()
                .contains("Complete source comparison")
        );
        assert_eq!(
            projection.to_json(),
            assess(source.clone(), Axis::Year).unwrap().to_json()
        );
        assert_ne!(
            projection.digest(),
            assess(source.clone(), Axis::Site).unwrap().digest()
        );
        let mut tampered = source;
        tampered.rows[0].guidance.token = "200 - 300".into();
        assert_eq!(
            assess(tampered, Axis::Year).unwrap_err().code,
            "FMINE-REF-507"
        );
    }

    #[test]
    fn cached_printed_outcome_cannot_override_the_source_bound_score() {
        let mut source = super::super::synthetic().unwrap();
        let outcome = &mut source.rows[0].first_published;
        let value = Rat::from_integer(115);
        outcome.printed = Some(guidance_scores::PrintedOutcome {
            value,
            interval: Interval {
                lo: value,
                hi: value,
                lo_strict: false,
                hi_strict: false,
            },
        });
        assert_eq!(
            assess(source, Axis::Year).unwrap_err().code,
            "FMINE-REF-507"
        );

        // The legacy renderer indexes the cited source of a score. Refuse malformed public
        // report structures before recomputing their body, so tampering never reaches that index.
        let mut source = super::super::synthetic().unwrap();
        assert!(source.rows[0].first_published.score.is_some());
        source.rows[0].first_published.sources.clear();
        assert_eq!(
            assess(source, Axis::Year).unwrap_err().code,
            "FMINE-REF-507"
        );
    }

    #[test]
    fn crossed_projection_binds_its_policy_and_keeps_original_source_bytes() {
        let source = super::super::synthetic().unwrap();
        let bytes = source.to_json();
        let report = assess(source.clone(), Axis::Crossed).unwrap();
        assert_eq!(report.source().to_json(), bytes);
        assert_eq!(report.groups().len(), 2);
        assert!(
            report
                .groups()
                .iter()
                .all(|g| g.assessment.n_members == 2 && g.assessment.n_unresolved == 1)
        );
        let json = report.to_json();
        assert!(json.contains(CROSSED_SCHEMA));
        assert!(json.contains("\"equal_cell_point\":"));
        assert!(json.contains("\"sampling_axes\":[\"year\",\"site\"]"));
        assert!(json.contains("\"inference_unavailable\":\"unresolved_members\""));
        assert!(json.contains(&source.rows[0].guidance.doc_sha256));
        assert_eq!(report.no_claim(), CROSSED_NO_CLAIM);
        assert!(report.to_markdown().contains("Equal-cell mean"));
        assert!(report.to_markdown().contains("unrepresented"));
        assert_ne!(
            report.digest(),
            assess(source.clone(), Axis::Year).unwrap().digest()
        );
        assert_eq!(json, assess(source, Axis::Crossed).unwrap().to_json());
    }

    #[test]
    fn observed_projection_binds_its_policy_without_dropping_unresolved_sources() {
        let source = super::super::synthetic().unwrap();
        let report = assess(source.clone(), Axis::CrossedObserved).unwrap();
        assert_eq!(report.source().to_json(), source.to_json());
        assert_eq!(report.groups().len(), 2);
        for group in report.groups() {
            assert_eq!(group.assessment.n_members, 2);
            assert_eq!(group.assessment.n_unresolved, 1);
            assert_eq!(group.sources.len(), 2);
            for p in [&group.assessment.hit, &group.assessment.bias] {
                assert_eq!(p.unavailable, Some("unresolved_members"));
                assert_eq!(p.zero_weight_replicates, None);
                assert_eq!(p.interval_90, None);
            }
        }
        assert_eq!(report.groups()[0].selector, "first_published");
        assert_eq!(report.groups()[1].selector, "latest_registered");
        assert!(
            report.groups()[0]
                .sources
                .iter()
                .zip(&report.groups()[1].sources)
                .any(|(first, latest)| first.outcomes != latest.outcomes)
        );
        let json = report.to_json();
        assert!(json.contains(CROSSED_OBSERVED_SCHEMA));
        assert!(json.contains("\"selected_axis\":\"crossed-observed\""));
        assert!(json.contains("\"panel_requirement\":\"declared_cells_only\""));
        assert!(json.contains("\"replicate_normalization\":\"declared_cell_weight_sum\""));
        assert!(
            json.contains(
                "\"bootstrap_replicates_attempted\":null,\"zero_weight_replicates\":null"
            )
        );
        assert!(json.contains(&source.rows[0].guidance.doc_sha256));
        assert_eq!(report.no_claim(), CROSSED_OBSERVED_NO_CLAIM);
        assert!(report.to_markdown().contains("hit rate — not attempted"));
        assert!(report.to_markdown().contains("Complete source comparison"));
        let mut frame = Encoder::new_frame(*b"GTCL", 3);
        frame.put_str(&report.body());
        assert_eq!(report.digest(), blake3_hash(&frame.finish()));
        for axis in [Axis::Year, Axis::Site, Axis::Crossed] {
            let prior = assess(source.clone(), axis).unwrap();
            assert_ne!(report.digest(), prior.digest());
            assert!(!prior.to_json().contains("zero_weight_replicates"));
            assert!(!prior.to_markdown().contains("Zero-total-weight resamples"));
        }
        assert_eq!(
            json,
            assess(source.clone(), Axis::CrossedObserved)
                .unwrap()
                .to_json()
        );
        let mut tampered = source;
        tampered.rows[0].guidance.token = "200 - 300".into();
        assert_eq!(
            assess(tampered, Axis::CrossedObserved).unwrap_err().code,
            "FMINE-REF-507"
        );
    }
}
