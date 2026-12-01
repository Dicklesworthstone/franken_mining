//! Known answers and invented panels; no issuer data or calibrated-forecast claim.
//! Determinism: Exact (keyed integer panels and exact rational assertions).

use super::*;

fn r(n: i128, d: i128) -> Rat {
    Rat::new(n, d).unwrap()
}

fn member(site: usize, year: u16, value: Rat) -> Member {
    Member {
        id: format!("site-{site}/{year}"),
        site: format!("site-{site}"),
        year,
        guidance: Some(Guidance::Range {
            lo: r(-1, 1),
            hi: r(1, 1),
        }),
        outcome: Some(PrintedOutcome {
            value,
            interval: closed(value, value),
        }),
    }
}

#[test]
fn exact_equal_cluster_estimand_differs_from_pooled_mean_and_retains_missing_members() {
    let mut rows = vec![
        member(0, 2030, r(1, 1)),
        member(1, 2030, r(3, 1)),
        member(0, 2031, r(10, 1)),
    ];
    let report = assess(&rows, Axis::Year).unwrap();
    assert_eq!(report.bias.point, Some(r(6, 1)));
    assert_eq!(report.bias.unavailable, Some("fewer_than_20_clusters"));
    assert_eq!(report.years[0].observed_mean_z, Some(r(2, 1)));
    assert_eq!(report.sites[0].observed_mean_z, Some(r(11, 2)));
    assert_eq!(report.hit.point, Some(r(1, 4)));
    let site = assess(&rows, Axis::Site).unwrap();
    assert_eq!(site.bias.point, Some(r(17, 4)));
    rows[1].outcome = None;
    let missing = assess(&rows, Axis::Year).unwrap();
    assert_eq!(missing.n_members, 3);
    assert_eq!(missing.n_unresolved, 1);
    assert_eq!(missing.years[0].members.len(), 2);
    assert_eq!(missing.years[0].observed_mean_z, Some(r(1, 1)));
    assert_eq!(
        missing.hit.completion_bounds,
        Some(closed(r(1, 4), r(1, 2)))
    );
    assert_eq!(missing.bias.point, None);
    assert_eq!(missing.bias.unavailable, Some("unresolved_members"));
    assert_eq!(missing.hit.unavailable, Some("unresolved_members"));
}

#[test]
fn percentile_known_answer_retains_separate_rounding_enclosure() {
    // Two equally probable blocks, with two draws: mean 0, 1, 2 with masses 1/4, 1/2, 1/4.
    // Every block's lower/upper bound shifts by one, so the enclosure is exactly [-1, 3].
    let values = [
        (r(0, 1), closed(r(-1, 1), r(1, 1))),
        (r(2, 1), closed(r(1, 1), r(3, 1))),
    ];
    let (point, rounding) = bootstrap(&values, Axis::Year, 1, REPLICATES).unwrap();
    assert_eq!(point, closed(r(0, 1), r(2, 1)));
    assert_eq!(rounding, closed(r(-1, 1), r(3, 1)));

    let mut row = member(0, 2030, r(0, 1));
    row.outcome.as_mut().unwrap().interval = Interval {
        lo: r(-1, 10),
        hi: r(1, 10),
        lo_strict: true,
        hi_strict: false,
    };
    let report = assess(&[row], Axis::Year).unwrap();
    let expected = Interval {
        lo: r(-1, 10),
        hi: r(1, 10),
        lo_strict: true,
        hi_strict: false,
    };
    assert_eq!(report.years[0].observed_mean_z_rounding, Some(expected));
    assert_eq!(report.bias.rounding_bounds, Some(expected));
}

#[test]
fn block_resampling_never_counts_replicated_members_as_new_independent_clusters() {
    let rows: Vec<_> = (2000..2040)
        .flat_map(|year| (0..2).map(move |site| member(site, year, r(i128::from(year) - 2020, 10))))
        .collect();
    let base = assess(&rows, Axis::Year).unwrap();
    assert!(base.bias.interval_90.is_some());
    let duplicate: Vec<_> = rows
        .iter()
        .flat_map(|row| {
            [
                row.clone(),
                Member {
                    id: format!("copy/{}", row.id),
                    site: format!("copy/{}", row.site),
                    ..row.clone()
                },
            ]
        })
        .collect();
    let copied = assess(&duplicate, Axis::Year).unwrap();
    assert_eq!(base.bias, copied.bias);
    assert_eq!(base.hit, copied.hit);
    assert_eq!(base.years.len(), copied.years.len());
    let mut reversed = rows.clone();
    reversed.reverse();
    assert_eq!(base, assess(&reversed, Axis::Year).unwrap());
    let scaled: Vec<_> = rows
        .iter()
        .map(|row| {
            let factor = r(311034768, 10000000); // exact oz-to-gram unit change
            let scale = |x: Rat| x.checked_mul(factor).unwrap();
            let o = row.outcome.unwrap();
            Member {
                guidance: Some(Guidance::Range {
                    lo: scale(r(-1, 1)),
                    hi: scale(r(1, 1)),
                }),
                outcome: Some(PrintedOutcome {
                    value: scale(o.value),
                    interval: closed(scale(o.interval.lo), scale(o.interval.hi)),
                }),
                ..row.clone()
            }
        })
        .collect();
    assert_eq!(base, assess(&scaled, Axis::Year).unwrap());
}

#[test]
fn sparse_degenerate_unknown_and_nonrange_populations_never_gain_false_intervals() {
    let mut rows: Vec<_> = (2000..2020).map(|year| member(0, year, r(0, 1))).collect();
    let constant = assess(&rows, Axis::Year).unwrap();
    assert_eq!(
        constant.hit.unavailable,
        Some("no_between_cluster_variation")
    );
    assert_eq!(
        constant.bias.unavailable,
        Some("no_between_cluster_variation")
    );
    let sparse = assess(&rows[..19], Axis::Year).unwrap();
    assert_eq!(sparse.bias.unavailable, Some("fewer_than_20_clusters"));
    assert_eq!(sparse.bias.point, Some(r(0, 1)));
    rows[0].guidance = Some(Guidance::AtMost { upper: r(1, 1) });
    let nonrange = assess(&rows, Axis::Year).unwrap();
    assert_eq!(
        nonrange.bias.unavailable,
        Some("cluster_without_range_guidance")
    );
    assert_eq!(nonrange.hit.point, Some(r(1, 1)));
    rows[0].guidance = None;
    rows[0].outcome = None;
    let unknown = assess(&rows, Axis::Year).unwrap();
    assert_eq!(unknown.years[0].unknown_guidance, 1);
    assert_eq!(
        unknown.hit.completion_bounds,
        Some(closed(r(19, 20), r(1, 1)))
    );
    assert_eq!(unknown.bias.unavailable, Some("unresolved_members"));
    let mut duplicate = rows.clone();
    duplicate.push(rows[0].clone());
    assert!(assess(&duplicate, Axis::Year).is_err());
    rows[0].outcome = rows[1].outcome;
    assert!(assess(&rows, Axis::Year).is_err());
    assert_eq!(
        assess(&[], Axis::Year).unwrap().hit.unavailable,
        Some("empty_population")
    );
}

#[test]
fn exact_bootstrap_overflow_refuses_instead_of_approximating_or_dropping_a_cluster() {
    let values = [
        (
            r(i128::MAX - 1, 1),
            closed(r(i128::MAX - 1, 1), r(i128::MAX - 1, 1)),
        ),
        (
            r(i128::MAX - 2, 1),
            closed(r(i128::MAX - 2, 1), r(i128::MAX - 2, 1)),
        ),
    ];
    assert_eq!(
        bootstrap(&values, Axis::Year, 1, REPLICATES)
            .unwrap_err()
            .code,
        "FMINE-REF-207"
    );
}

#[test]
fn crossed_panel_retains_both_shocks_exact_means_rounding_and_order_invariance() {
    let mut rows: Vec<_> = (0..20)
        .flat_map(|year| {
            (0..20).map(move |site| {
                let value = r(
                    (if year < 10 { -2 } else { 2 }) + (if site < 10 { -2 } else { 2 }),
                    1,
                );
                let mut row = member(site, 2000 + year, value);
                row.outcome.as_mut().unwrap().interval = closed(
                    value.checked_sub(r(1, 10)).unwrap(),
                    value.checked_add(r(1, 10)).unwrap(),
                );
                row
            })
        })
        .collect();
    let report = assess(&rows, Axis::Crossed).unwrap();
    assert_eq!(report.bias.point, Some(r(0, 1)));
    assert_eq!(
        report.bias.rounding_bounds,
        Some(closed(r(-1, 10), r(1, 10)))
    );
    assert_eq!(report.hit.point, Some(r(1, 2)));
    let bounds = report.bias.interval_90.unwrap();
    let rounded = report.bias.interval_90_rounding_enclosure.unwrap();
    assert_eq!(rounded.lo, bounds.lo.checked_sub(r(1, 10)).unwrap());
    assert_eq!(rounded.hi, bounds.hi.checked_add(r(1, 10)).unwrap());
    // Both latent components contribute to uncertainty. Selecting either axis alone
    // conditions away the other shared component on this fixed balanced control.
    for axis in [Axis::Year, Axis::Site] {
        let one = assess(&rows, axis).unwrap().bias.interval_90.unwrap();
        assert!(
            bounds.lo.checked_cmp(one.lo).unwrap().is_lt()
                && bounds.hi.checked_cmp(one.hi).unwrap().is_gt()
        );
    }
    rows.reverse();
    assert_eq!(report, assess(&rows, Axis::Crossed).unwrap());
    for row in &mut rows {
        let factor = r(311034768, 10000000);
        let scale = |x: Rat| x.checked_mul(factor).unwrap();
        row.guidance = Some(Guidance::Range {
            lo: scale(r(-1, 1)),
            hi: scale(r(1, 1)),
        });
        let outcome = row.outcome.as_mut().unwrap();
        outcome.value = scale(outcome.value);
        outcome.interval = closed(scale(outcome.interval.lo), scale(outcome.interval.hi));
    }
    assert_eq!(report, assess(&rows, Axis::Crossed).unwrap());
}

#[test]
fn crossed_admission_never_silently_drops_missing_cells_or_nonrange_targets() {
    let rows: Vec<_> = (0..20)
        .flat_map(|year| {
            (0..20).map(move |site| {
                member(
                    site,
                    2000 + year,
                    r(i128::from(year) + site as i128 - 19, 10),
                )
            })
        })
        .collect();
    let mut changed = rows.clone();
    changed.pop();
    let incomplete = assess(&changed, Axis::Crossed).unwrap();
    assert_eq!(incomplete.n_members, 399);
    assert_eq!(incomplete.years.len(), 20);
    assert_eq!(incomplete.sites.len(), 20);
    assert_eq!(
        incomplete.bias.unavailable,
        Some("incomplete_site_year_panel")
    );
    assert!(incomplete.bias.point.is_some());
    assert!(incomplete.bias.interval_90.is_none());

    let mut changed = rows.clone();
    changed[0].outcome = None;
    let missing = assess(&changed, Axis::Crossed).unwrap();
    assert_eq!(missing.n_members, 400);
    assert_eq!(missing.n_unresolved, 1);
    assert_eq!(missing.bias.unavailable, Some("unresolved_members"));
    assert!(missing.bias.point.is_none());
    let completion = missing.hit.completion_bounds.unwrap();
    assert_eq!(completion.hi.checked_sub(completion.lo).unwrap(), r(1, 400));

    let mut changed = rows.clone();
    changed[0].guidance = Some(Guidance::AtMost { upper: r(1, 1) });
    let nonrange = assess(&changed, Axis::Crossed).unwrap();
    assert_eq!(
        nonrange.bias.unavailable,
        Some("member_without_range_guidance")
    );
    assert!(nonrange.hit.interval_90.is_some());

    let sparse: Vec<_> = rows
        .iter()
        .filter(|row| row.site != "site-19")
        .cloned()
        .collect();
    assert_eq!(
        assess(&sparse, Axis::Crossed).unwrap().bias.unavailable,
        Some("fewer_than_20_clusters_on_either_axis")
    );
    let constant: Vec<_> = rows
        .iter()
        .map(|row| Member {
            outcome: Some(PrintedOutcome {
                value: r(0, 1),
                interval: closed(r(0, 1), r(0, 1)),
            }),
            ..row.clone()
        })
        .collect();
    assert_eq!(
        assess(&constant, Axis::Crossed).unwrap().bias.unavailable,
        Some("no_between_member_variation")
    );
    assert_eq!(
        assess(&[], Axis::Crossed).unwrap().hit.unavailable,
        Some("empty_population")
    );
}

#[test]
fn crossed_synthetic_coverage_keeps_cell_only_conservatism_visible() {
    // DESIGN: two-way shared shocks are present simultaneously, unlike the one-axis controls.
    // A second cell-only case records conservatism rather than claiming nominal coverage there.
    let truth_hit = fmine_core::det::norm_cdf(0.8) - fmine_core::det::norm_cdf(-1.2);
    let contains = |interval: Option<Interval>, truth: f64| {
        interval.is_some_and(|i| i.lo.to_f64() <= truth && truth <= i.hi.to_f64())
    };
    for (scenario, shared_sd, residual_sd) in [
        (
            "crossed_shared",
            fmine_core::det::sqrt(0.45),
            fmine_core::det::sqrt(0.1),
        ),
        ("cell_only", 0.0, 1.0),
    ] {
        let (mut bias_cover, mut hit_cover) = (0, 0);
        for replication in 0..200 {
            let mut rng = PhiloxStream::new(RngKey {
                seed_root: 0x0341_c205,
                partition: 341,
                domain: 99,
                var_group: 0,
                realization: replication,
                brick: 0,
            });
            let years: Vec<_> = (0..20).map(|_| shared_sd * rng.next_normal()).collect();
            let sites: Vec<_> = (0..20).map(|_| shared_sd * rng.next_normal()).collect();
            let mut rows = Vec::with_capacity(400);
            for (y, effect_y) in years.iter().enumerate() {
                for (s, effect_s) in sites.iter().enumerate() {
                    let z = 0.2 + effect_y + effect_s + residual_sd * rng.next_normal();
                    rows.push(member(
                        s,
                        2000 + y as u16,
                        r((z * 1_000_000.0).round() as i128, 1_000_000),
                    ));
                }
            }
            let report = assess_with_replicates(&rows, Axis::Crossed, 399).unwrap();
            bias_cover += usize::from(contains(report.bias.interval_90, 0.2));
            hit_cover += usize::from(contains(report.hit.interval_90, truth_hit));
        }
        println!(
            "synthetic_guidance_crossed scenario={scenario} panels=200 sites=20 years=20 bootstrap_replicates=399 bias_cover={bias_cover}/200 hit_cover={hit_cover}/200"
        );
        if scenario == "crossed_shared" {
            assert!(
                (170..=190).contains(&bias_cover),
                "{bias_cover}/200 bias coverage"
            );
            assert!(
                (170..=190).contains(&hit_cover),
                "{hit_cover}/200 hit coverage"
            );
        } else {
            assert!(
                bias_cover >= 190 && hit_cover >= 190,
                "cell-only conservatism was not reproduced: {bias_cover}/{hit_cover}"
            );
        }
    }
}

#[test]
fn synthetic_coverage_reports_correct_and_wrong_cluster_axes_over_200_panels() {
    // DESIGN: 40x40 balanced panels, mu=0.2, unit marginal variance. The two dominant
    // cases deliberately have only one nonzero shared component. The opposite axis is
    // misspecified: its false precision must remain visible rather than being advertised as robust.
    let truth_hit = fmine_core::det::norm_cdf(0.8) - fmine_core::det::norm_cdf(-1.2);
    let contains = |interval: Option<Interval>, value: f64| {
        interval.is_some_and(|i| i.lo.to_f64() <= value && value <= i.hi.to_f64())
    };
    for (scenario, year_sd, site_sd, residual_sd, axis) in [
        ("independent", 0.0, 0.0, 1.0, Axis::Year),
        (
            "year_dominant",
            fmine_core::det::sqrt(0.99),
            0.0,
            0.1,
            Axis::Year,
        ),
        (
            "site_dominant",
            0.0,
            fmine_core::det::sqrt(0.99),
            0.1,
            Axis::Site,
        ),
    ] {
        let (mut bias_cover, mut hit_cover, mut wrong_bias_cover, mut wrong_hit_cover) =
            (0, 0, 0, 0);
        for replication in 0..200 {
            let mut rng = PhiloxStream::new(RngKey {
                seed_root: 0x0341_5ca1,
                partition: 341,
                domain: 99,
                var_group: 0,
                realization: replication,
                brick: 0,
            });
            let years: Vec<_> = (0..40).map(|_| year_sd * rng.next_normal()).collect();
            let sites: Vec<_> = (0..40).map(|_| site_sd * rng.next_normal()).collect();
            let mut rows = Vec::with_capacity(1600);
            for (y, effect_y) in years.iter().enumerate() {
                for (s, effect_s) in sites.iter().enumerate() {
                    let z = 0.2 + effect_y + effect_s + residual_sd * rng.next_normal();
                    rows.push(member(
                        s,
                        2000 + y as u16,
                        r((z * 1_000_000.0).round() as i128, 1_000_000),
                    ));
                }
            }
            let report = assess_with_replicates(&rows, axis, 399).unwrap();
            bias_cover += usize::from(contains(report.bias.interval_90, 0.2));
            hit_cover += usize::from(contains(report.hit.interval_90, truth_hit));
            if scenario != "independent" {
                let opposite = if axis == Axis::Year {
                    Axis::Site
                } else {
                    Axis::Year
                };
                let wrong = assess_with_replicates(&rows, opposite, 399).unwrap();
                wrong_bias_cover += usize::from(contains(wrong.bias.interval_90, 0.2));
                wrong_hit_cover += usize::from(contains(wrong.hit.interval_90, truth_hit));
            }
        }
        println!(
            "synthetic_guidance_clusters scenario={scenario} panels=200 sites=40 years=40 bootstrap_replicates=399 bias_cover={bias_cover}/200 hit_cover={hit_cover}/200 wrong_axis_bias_cover={wrong_bias_cover}/200 wrong_axis_hit_cover={wrong_hit_cover}/200"
        );
        assert!(
            (170..=190).contains(&bias_cover),
            "{scenario}: {bias_cover}/200 bias coverage"
        );
        assert!(
            (170..=190).contains(&hit_cover),
            "{scenario}: {hit_cover}/200 hit coverage"
        );
        if scenario != "independent" {
            assert!(
                wrong_bias_cover < 120 && wrong_hit_cover < 120,
                "misspecified axis must expose common-shock failure"
            );
        }
    }
}

fn observed_rectangle(side: u16) -> Vec<Member> {
    (0..side)
        .flat_map(|year| {
            (0..side).map(move |site| {
                member(
                    usize::from(site),
                    2000 + year,
                    r(i128::from(year) + i128::from(site) - i128::from(side), 10),
                )
            })
        })
        .collect()
}

fn observed_unbalanced_panel() -> Vec<Member> {
    (0..40_u16)
        .flat_map(|year| {
            (0..40_usize).filter_map(move |site| {
                if (usize::from(year) + 3 * site).is_multiple_of(7) {
                    return None;
                }
                Some(member(
                    site,
                    2000 + year,
                    r(i128::from(year % 5) + (site % 7) as i128 - 5, 2),
                ))
            })
        })
        .collect()
}

#[test]
fn observed_crossed_complete_panels_preserve_existing_mathematics_and_old_policy() {
    let rows = observed_rectangle(20);
    let previous = assess(&rows, Axis::Crossed).unwrap();
    let observed = assess(&rows, Axis::CrossedObserved).unwrap();
    assert_eq!(observed.selected_axis.as_str(), "crossed-observed");
    assert_ne!(Axis::Crossed.rule(), Axis::CrossedObserved.rule());
    assert_eq!(observed.n_members, previous.n_members);
    assert_eq!(observed.years, previous.years);
    assert_eq!(observed.sites, previous.sites);
    for (mut new, old) in [(observed.hit, previous.hit), (observed.bias, previous.bias)] {
        assert_eq!(new.zero_weight_replicates, Some(0));
        assert!(new.interval_90.is_some());
        new.zero_weight_replicates = None;
        assert_eq!(new, old);
    }
    for axis in [Axis::Year, Axis::Site, Axis::Crossed] {
        let report = assess(&rows, axis).unwrap();
        assert_eq!(report.hit.zero_weight_replicates, None);
        assert_eq!(report.bias.zero_weight_replicates, None);
    }
}

#[test]
fn observed_crossed_unbalanced_panels_are_deterministic_and_enclose_rounding_changes() {
    let rows = observed_unbalanced_panel();
    let report = assess(&rows, Axis::CrossedObserved).unwrap();
    assert_eq!(report.years.len(), 40);
    assert_eq!(report.sites.len(), 40);
    assert!(report.n_members < 1600);
    assert!(report.hit.interval_90.is_some());
    assert!(report.bias.interval_90.is_some());
    assert_eq!(report.hit.zero_weight_replicates, Some(0));
    assert_eq!(report.bias.zero_weight_replicates, Some(0));

    let mut reordered = rows.clone();
    reordered.reverse();
    assert_eq!(report, assess(&reordered, Axis::CrossedObserved).unwrap());
    let original = assess(&rows, Axis::Crossed).unwrap();
    assert_eq!(
        original.bias.unavailable,
        Some("incomplete_site_year_panel")
    );
    assert_eq!(original.bias.zero_weight_replicates, None);
    assert_eq!(original.bias.point, report.bias.point);

    let wider: Vec<_> = rows
        .iter()
        .map(|row| {
            let mut changed = row.clone();
            let printed = changed.outcome.as_mut().unwrap();
            printed.interval = closed(
                printed.value.checked_sub(r(1, 5)).unwrap(),
                printed.value.checked_add(r(1, 5)).unwrap(),
            );
            changed
        })
        .collect();
    let widened = assess(&wider, Axis::CrossedObserved).unwrap();
    assert_eq!(widened.bias.point, report.bias.point);
    assert_eq!(widened.bias.interval_90, report.bias.interval_90);
    assert_eq!(widened.hit.point, report.hit.point);
    assert_eq!(widened.hit.interval_90, report.hit.interval_90);
    let point = report.bias.interval_90.unwrap();
    assert_eq!(
        widened.bias.interval_90_rounding_enclosure,
        Some(closed(
            point.lo.checked_sub(r(1, 5)).unwrap(),
            point.hi.checked_add(r(1, 5)).unwrap(),
        ))
    );
    let original_hit = report.hit.interval_90_rounding_enclosure.unwrap();
    let wider_hit = widened.hit.interval_90_rounding_enclosure.unwrap();
    assert!(!wider_hit.lo.checked_cmp(original_hit.lo).unwrap().is_gt());
    assert!(!wider_hit.hi.checked_cmp(original_hit.hi).unwrap().is_lt());
}

#[test]
fn observed_crossed_structural_absence_never_resolves_a_declared_missing_member() {
    let rows = observed_rectangle(20);
    let omitted = assess(&rows[1..], Axis::CrossedObserved).unwrap();
    assert_eq!(omitted.n_members, 399);
    assert_eq!(omitted.n_unresolved, 0);
    assert_eq!(omitted.bias.zero_weight_replicates, Some(0));
    assert!(omitted.bias.interval_90.is_some());

    let mut unresolved = rows.clone();
    unresolved[0].outcome = None;
    let missing = assess(&unresolved, Axis::CrossedObserved).unwrap();
    assert_eq!(missing.n_members, 400);
    assert_eq!(missing.n_unresolved, 1);
    assert_eq!(missing.hit.unavailable, Some("unresolved_members"));
    assert_eq!(missing.bias.unavailable, Some("unresolved_members"));
    assert_eq!(missing.hit.zero_weight_replicates, None);
    assert_eq!(missing.bias.zero_weight_replicates, None);
    assert!(missing.bias.point.is_none());
    assert!(missing.bias.interval_90.is_none());
    let completion = missing.hit.completion_bounds.unwrap();
    assert_eq!(completion.hi.checked_sub(completion.lo).unwrap(), r(1, 400));

    let mut duplicate = rows.clone();
    let mut copied = rows[0].clone();
    copied.id = "different-id-same-site-year".into();
    duplicate.push(copied);
    assert_eq!(
        assess(&duplicate, Axis::CrossedObserved).unwrap_err().code,
        "FMINE-REF-105"
    );
}

#[test]
fn observed_crossed_empty_draws_keep_descriptive_results_and_the_full_declared_population() {
    // Twenty years and twenty sites, but only the first row and first column exist.
    // The sample is empty exactly when neither distinguished level is resampled.
    let mut rows: Vec<_> = (0..20_u16)
        .map(|year| member(0, 2000 + year, r(2 * i128::from(year % 2), 1)))
        .collect();
    rows.extend((1..20).map(|site| member(site, 2000, r(2 * (site % 2) as i128, 1))));
    let report = assess(&rows, Axis::CrossedObserved).unwrap();
    assert_eq!(report.n_members, 39);
    assert_eq!(report.n_unresolved, 0);
    assert_eq!(report.years.len(), 20);
    assert_eq!(report.sites.len(), 20);
    assert_eq!(report.hit.point, Some(r(19, 39)));
    assert_eq!(report.bias.point, Some(r(40, 39)));
    assert_eq!(
        report.hit.completion_bounds,
        Some(closed(r(19, 39), r(19, 39)))
    );
    for projection in [report.hit, report.bias] {
        assert_eq!(projection.unavailable, Some("zero_weight_replicates"));
        let empty = projection.zero_weight_replicates.unwrap();
        assert!(empty > 0 && empty < REPLICATES);
        assert!(projection.interval_90.is_none());
        assert!(projection.interval_90_rounding_enclosure.is_none());
        assert!(projection.rounding_bounds.is_some());
    }
}

#[test]
fn observed_crossed_retains_range_cluster_and_variation_gates_before_resampling() {
    let rows = observed_rectangle(20);
    let mut nonrange = rows.clone();
    nonrange[0].guidance = Some(Guidance::AtMost { upper: r(1, 1) });
    let report = assess(&nonrange, Axis::CrossedObserved).unwrap();
    assert_eq!(
        report.bias.unavailable,
        Some("member_without_range_guidance")
    );
    assert_eq!(report.bias.zero_weight_replicates, None);
    assert!(report.bias.point.is_none());
    assert!(report.hit.interval_90.is_some());

    let sparse: Vec<_> = rows
        .iter()
        .filter(|row| row.site != "site-19")
        .cloned()
        .collect();
    let insufficient = assess(&sparse, Axis::CrossedObserved).unwrap();
    assert_eq!(
        insufficient.bias.unavailable,
        Some("fewer_than_20_clusters_on_either_axis")
    );
    assert_eq!(insufficient.bias.zero_weight_replicates, None);
    assert!(insufficient.bias.point.is_some());

    let constant: Vec<_> = rows
        .iter()
        .map(|row| Member {
            outcome: Some(PrintedOutcome {
                value: ZERO,
                interval: closed(ZERO, ZERO),
            }),
            ..row.clone()
        })
        .collect();
    let degenerate = assess(&constant, Axis::CrossedObserved).unwrap();
    assert_eq!(
        degenerate.bias.unavailable,
        Some("no_between_member_variation")
    );
    assert_eq!(degenerate.bias.zero_weight_replicates, None);

    let empty = assess(&[], Axis::CrossedObserved).unwrap();
    assert_eq!(empty.hit.unavailable, Some("empty_population"));
    assert_eq!(empty.hit.zero_weight_replicates, None);
    assert_eq!(empty.bias.zero_weight_replicates, None);
}
