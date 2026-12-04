//! Determinism: BitwisePortable

use super::*;

fn model(values: &[[i64; 2]], uses: &[Vec<[i64; 2]>], limits: &[Vec<i64>]) -> PcpspModel {
    PcpspModel {
        name: "joint period/route oracle".into(),
        periods: limits[0].len(),
        destinations: 2,
        values: values.iter().flatten().copied().collect(),
        uses: uses
            .iter()
            .map(|row| row.iter().flatten().copied().collect())
            .collect(),
        limits: limits.to_vec(),
        requires: vec![vec![]; values.len()],
        discount_rate: 0,
        rounded_values: 0,
        rounded_uses: 0,
        rounded_limits: 0,
    }
}

#[test]
fn joint_fraction_and_period_gain_crosses_the_fixed_fraction_capacity_barrier() {
    let m = model(&[[0, 20]], &[vec![[0, 4]]], &[vec![2, 3]]);
    let text = "0 0 1 0.25\n0 1 1 0.75\n";
    let original = candidate::parse_solution(text, &m, 2).unwrap();
    let fixed = super::super::reschedule(&m, &original, &[2, 1], 8).unwrap();
    assert_eq!(fixed.schedule, original);
    let p = improve(&m, &original, &[2, 1], 8).unwrap();
    assert_eq!((p.search.before, p.search.after), (1_500, 2_000));
    assert_eq!(
        (p.search.moves, p.search.period_moves, p.search.route_moves),
        (1, 1, 1)
    );
    assert_eq!(p.checked.used, [vec![200, 0]]);
    assert_eq!(
        candidate::write_solution(&p.schedule),
        "0 0 0 0.5\n0 1 0 0.5\n"
    );
    assert_eq!(candidate::write_solution(&original), text);
    assert_eq!(improve(&m, &original, &[2, 1], 8).unwrap(), p);
    // Independent enumeration at the requested hundredth grid. Each complete
    // block uses 4*x and earns 20*x*factor; no production checker is called.
    let oracle = [2_i64, 1]
        .into_iter()
        .enumerate()
        .flat_map(|(t, factor)| {
            (0..=100_i64)
                .filter(move |&x| 4 * x <= [2, 3][t] * 100)
                .map(move |x| 20 * x * factor)
        })
        .max()
        .unwrap();
    assert_eq!(p.search.after, i128::from(oracle));
}

#[test]
fn signed_rows_intersect_exact_lower_and_upper_fraction_limits() {
    let m = PcpspModel {
        name: "opposing signed bounds".into(),
        periods: 1,
        destinations: 3,
        values: vec![1, 3, 5],
        uses: vec![vec![0, 1, -1], vec![0, -1, 1]],
        limits: vec![vec![0], vec![0]],
        requires: vec![vec![]],
        discount_rate: 0,
        rounded_values: 0,
        rounded_uses: 0,
        rounded_limits: 0,
    };
    let original = candidate::parse_solution("0 0 0 1\n", &m, 1).unwrap();
    let p = improve(&m, &original, &[1], 4).unwrap();
    assert_eq!((p.search.before, p.search.after), (10, 40));
    assert_eq!((p.search.period_moves, p.search.route_moves), (0, 1));
    assert_eq!(p.checked.used, [vec![0], vec![0]]);
    assert_eq!(
        candidate::write_solution(&p.schedule),
        "0 1 0 0.5\n0 2 0 0.5\n"
    );
    // An odd denominator cannot be silently rounded across either signed row.
    let mut thirds = m;
    thirds.uses = vec![vec![0, 2, -1], vec![0, -2, 1]];
    let original = candidate::parse_solution("0 0 0 1\n", &thirds, 3).unwrap();
    assert_eq!(
        improve(&thirds, &original, &[1], 4).unwrap().schedule,
        original
    );
}

#[test]
fn vacated_blend_credits_and_both_precedence_directions_are_binding() {
    let m = model(
        &[[-4, -4], [10, 10]],
        &[vec![[-1, -1], [1, 1]]],
        &[vec![0, 0]],
    );
    let original = candidate::parse_solution("0 0 0 1\n1 0 0 1\n", &m, 1).unwrap();
    // Moving the negative-value credit later would raise NPV but leave its
    // positive-use partner infeasible in the old period.
    assert_eq!(
        improve(&m, &original, &[2, 1], 4).unwrap().schedule,
        original
    );

    let mut m = model(&[[0, 0], [10, 10]], &[vec![[0, 0], [0, 0]]], &[vec![0, 0]]);
    m.requires[1] = vec![0];
    let original = candidate::parse_solution("0 0 1 1\n1 0 1 1\n", &m, 1).unwrap();
    assert_eq!(
        improve(&m, &original, &[2, 1], 4).unwrap().schedule,
        original
    );
    m.values = vec![-4, -4, 10, 10];
    let original = candidate::parse_solution("0 0 0 1\n1 0 0 1\n", &m, 1).unwrap();
    assert_eq!(
        improve(&m, &original, &[2, 1], 4).unwrap().schedule,
        original
    );
}

#[test]
fn zero_rounds_empty_ties_and_exhausted_work_preserve_a_checked_incumbent() {
    let m = model(&[[0, 20]], &[vec![[0, 4]]], &[vec![2, 3]]);
    let original = candidate::parse_solution("0 0 1 0.25\n0 1 1 0.75\n", &m, 2).unwrap();
    assert_eq!(
        improve(&m, &original, &[2, 1], 0).unwrap().schedule,
        original
    );
    assert_eq!(
        improve(&m, &original, &[0, 0], 8).unwrap().schedule,
        original
    );
    for budget in 0..30 {
        let p = improve_bounded(&m, &original, &[2, 1], 8, budget).unwrap();
        assert!(p.search.work <= budget);
        assert!(p.search.after >= p.search.before);
        assert!(p.checked.feasible());
        assert_eq!(p.checked.discounted_value(&[2, 1]).unwrap(), p.search.after);
    }
    let stopped = improve_bounded(&m, &original, &[2, 1], 8, 0).unwrap();
    assert_eq!(stopped.schedule, original);
    assert!(stopped.search.work_exhausted);
    let empty = candidate::SplitSchedule::new(&m, vec![], 2).unwrap();
    let p = improve(&m, &empty, &[2, 1], 8).unwrap();
    assert_eq!(p.schedule, empty);
    assert_eq!(p.search.work, 0);
}

#[test]
fn same_period_routing_equal_factors_and_single_destination_remain_supported() {
    let m = model(&[[0, 20]], &[vec![[0, 4]]], &[vec![2, 3]]);
    let original = candidate::parse_solution("0 0 1 1\n", &m, 2).unwrap();
    let p = improve(&m, &original, &[1, 1], 4).unwrap();
    assert_eq!(p.search.after, 1_500);
    assert_eq!(p.search.period_moves, 0);
    assert_eq!(p.search.route_moves, 1);
    let single = PcpspModel {
        destinations: 1,
        values: vec![10],
        uses: vec![vec![1]],
        limits: vec![vec![1, 1]],
        requires: vec![vec![0]],
        ..m
    };
    let original = candidate::parse_solution("0 0 1 1\n", &single, 2).unwrap();
    let p = improve(&single, &original, &[2, 1], 4).unwrap();
    assert_eq!(p.search.after, 2_000);
    assert_eq!(p.search.route_moves, 0);
    assert_eq!(candidate::write_solution(&p.schedule), "0 0 0 1\n");
}

#[test]
fn every_single_block_solution_matches_independent_signed_grid_enumeration() {
    for seed in 0..100_i64 {
        let values = [seed % 7 - 3, (seed * 3) % 13 - 5];
        let use_rows = [[0, seed % 9 - 4], [0, (seed * 5) % 11 - 5]];
        let caps = [[seed % 3, (seed + 1) % 4], [seed % 2, (seed + 2) % 3]];
        let m = model(
            &[values],
            &[vec![use_rows[0]], vec![use_rows[1]]],
            &[caps[0].to_vec(), caps[1].to_vec()],
        );
        let original = candidate::parse_solution("0 0 1 1\n", &m, 1).unwrap();
        let p = improve(&m, &original, &[3, 2], 4).unwrap();
        let mut oracle = i128::MIN;
        for (t, factor) in [3, 2].into_iter().enumerate() {
            for x in 0..=10_i64 {
                if (0..2).all(|r| use_rows[r][0] * (10 - x) + use_rows[r][1] * x <= caps[r][t] * 10)
                {
                    oracle =
                        oracle.max(i128::from((values[0] * (10 - x) + values[1] * x) * factor));
                }
            }
        }
        assert_eq!(p.search.after, oracle, "seed {seed}");
        assert!(p.checked.feasible());
    }
}

#[test]
fn multiple_block_results_preserve_feasibility_and_stay_below_an_independent_global_oracle() {
    for seed in 0..12_i64 {
        let values: Vec<_> = (0..3).map(|b| [0, (seed + b * 7) % 13 - 3]).collect();
        let uses: Vec<Vec<_>> = (0..2)
            .map(|r| (0..3).map(|b| [0, (seed + b * 3 + r) % 9 - 4]).collect())
            .collect();
        let caps = vec![vec![seed % 3, 2], vec![1, seed % 2]];
        let mut m = model(&values, &uses, &caps);
        m.requires[2] = vec![0];
        let original = candidate::parse_solution("0 0 1 1\n1 0 1 1\n2 0 1 1\n", &m, 1).unwrap();
        let p = improve(&m, &original, &[3, 2], 8).unwrap();
        let mut oracle = 0_i64;
        for periods in 0..8 {
            let t = [periods & 1, (periods >> 1) & 1, (periods >> 2) & 1];
            if t[0] > t[2] {
                continue;
            }
            for shares in 0..1331 {
                let x = [shares % 11, (shares / 11) % 11, shares / 121];
                if (0..2).all(|r| {
                    (0..2).all(|period| {
                        (0..3)
                            .filter(|&b| t[b] == period)
                            .map(|b| uses[r][b][1] * x[b])
                            .sum::<i64>()
                            <= caps[r][period] * 10
                    })
                }) {
                    oracle = oracle.max((0..3).map(|b| values[b][1] * x[b] * [3, 2][t[b]]).sum());
                }
            }
        }
        assert!(
            p.search.after >= p.search.before && p.search.after <= i128::from(oracle),
            "seed {seed}"
        );
        assert!(p.checked.feasible());
        assert_eq!(p.checked.mined, 3);
        assert_eq!(p.checked.discounted_value(&[3, 2]).unwrap(), p.search.after);
        assert_eq!(improve(&m, &original, &[3, 2], 8).unwrap(), p);
    }
}

#[test]
fn invalid_starts_factor_dimensions_rounds_and_overflow_refuse() {
    let m = model(&[[0, 20]], &[vec![[0, 4]]], &[vec![2, 3]]);
    let original = candidate::parse_solution("0 0 1 1\n", &m, 2).unwrap();
    assert!(improve(&m, &original, &[1], 8).is_err());
    assert!(improve(&m, &original, &[2, -1], 8).is_err());
    assert!(improve(&m, &original, &[2, 1], 1_001).is_err());
    let infeasible = candidate::parse_solution("0 1 0 1\n", &m, 2).unwrap();
    assert!(improve(&m, &infeasible, &[2, 1], 8).is_err());
    let incomplete = candidate::parse_solution("0 0 1 0.5\n", &m, 2).unwrap();
    assert!(improve(&m, &incomplete, &[2, 1], 8).is_err());
    let huge = model(
        &[[0, 1_000_000_000_000_000_000]],
        &[vec![[0, 0]]],
        &[vec![1, 1]],
    );
    let original = candidate::parse_solution("0 0 1 1\n", &huge, 9).unwrap();
    assert!(
        improve(&huge, &original, &[i64::MAX, 1], 8)
            .unwrap_err()
            .what
            .contains("overflows")
    );
}

#[test]
fn inserts_a_profitable_block_that_is_feasible_only_as_a_split() {
    let m = model(
        &[[10, 12]],
        &[vec![[2, 0]], vec![[0, 2]]],
        &[vec![1], vec![1]],
    );
    let empty = candidate::SplitSchedule::new(&m, vec![], 1).unwrap();
    for destination in 0..2 {
        let whole = candidate::parse_solution(&format!("0 {destination} 0 1\n"), &m, 1).unwrap();
        assert!(!candidate::check(&m, &whole).unwrap().feasible());
    }
    let p = insert(&m, &empty, &[3], 4).unwrap();
    assert_eq!(
        (p.search.before, p.search.after, p.search.insertions),
        (0, 330, 1)
    );
    assert_eq!(p.checked.used, [vec![10], vec![10]]);
    assert_eq!(p.checked.mined, 1);
    assert_eq!(
        candidate::write_solution(&p.schedule),
        "0 0 0 0.5\n0 1 0 0.5\n"
    );
    assert_eq!(insert(&m, &empty, &[3], 4).unwrap(), p);
}

#[test]
fn three_route_insertions_match_independent_signed_grid_enumeration() {
    let mut inserted = 0;
    let mut empty_results = 0;
    for seed in 0..50_i64 {
        let m = PcpspModel {
            destinations: 3,
            values: vec![seed % 5 - 2, 7, 11],
            uses: vec![
                vec![10, 0, 0],
                vec![0, 10, 0],
                vec![0, 0, 10],
                vec![seed % 7 - 3, -2, 3],
                vec![2, (seed * 3) % 9 - 4, -1],
            ],
            limits: vec![vec![3, 4], vec![4, 3], vec![5, 5], vec![0, 1], vec![1, 0]],
            ..model(&[[0, 0]], &[vec![[0, 0]]], &[vec![0, 0]])
        };
        let factors = [3, 2];
        let empty = candidate::SplitSchedule::new(&m, vec![], 1).unwrap();
        let p = insert(&m, &empty, &factors, 1).unwrap();
        let mut best = 0;
        for (t, &factor) in factors.iter().enumerate() {
            for a in 0..=10 {
                for b in 0..=10 - a {
                    let c = 10 - a - b;
                    let rows_fit = m
                        .uses
                        .iter()
                        .zip(&m.limits)
                        .all(|(u, cap)| u[0] * a + u[1] * b + u[2] * c <= 10 * cap[t]);
                    if rows_fit {
                        assert!(a > 0 && b > 0 && c > 0);
                        best = best
                            .max((m.values[0] * a + m.values[1] * b + m.values[2] * c) * factor);
                    }
                }
            }
        }
        assert_eq!(p.search.after, i128::from(best), "seed {seed}");
        assert!(p.checked.feasible());
        assert_eq!(p.search.three_destination_insertions, usize::from(best > 0));
        inserted += usize::from(best > 0);
        empty_results += usize::from(best == 0);
    }
    assert!(inserted > 0 && empty_results > 0);
}

#[test]
fn three_route_intersections_find_a_narrow_decimal_split_missed_by_uniform_samples() {
    // The two pairs of opposite rows require y/x = 234567/123456 and
    // z/x = 641977/123456. With x+y+z=1 the sole feasible split is the
    // stated decimal triple. The old third-share samples straddle 641977
    // at 637419 and 645806; neither a whole route nor a pair can fit.
    let shares = [123_456, 234_567, 641_977];
    let values = [5, 10, 30];
    let rows = [
        [-234_567, 123_456, 0],
        [234_567, -123_456, 0],
        [-641_977, 0, 123_456],
        [641_977, 0, -123_456],
    ];
    for order in [
        [0, 1, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
        [1, 0, 2],
        [0, 2, 1],
    ] {
        let m = PcpspModel {
            destinations: 3,
            values: order.map(|i| values[i]).to_vec(),
            uses: rows
                .iter()
                .map(|row| order.map(|i| row[i]).to_vec())
                .collect(),
            limits: vec![vec![0]; 4],
            ..model(&[[0, 0]], &[vec![[0, 0]]], &[vec![0]])
        };
        let empty = candidate::SplitSchedule::new(&m, vec![], 6).unwrap();
        let expected = candidate::SplitSchedule::new(
            &m,
            order
                .iter()
                .enumerate()
                .map(|(destination, &i)| candidate::DestinationShare {
                    block: 0,
                    destination: destination as u32,
                    period: 0,
                    fraction: shares[i],
                })
                .collect(),
            6,
        )
        .unwrap();
        assert!(candidate::check(&m, &expected).unwrap().feasible());
        let p = insert(&m, &empty, &[1], 1).unwrap();
        assert_eq!(p.schedule, expected, "destination order {order:?}");
        assert_eq!(p.search.after, 22_222_260);
        assert_eq!(p.search.three_destination_insertions, 1);
        assert_eq!(p.checked.used, vec![vec![0]; 4]);
        assert_eq!(insert(&m, &empty, &[1], 1).unwrap(), p);

        // A coarser declaration must not round the unique split into feasibility.
        let coarse = candidate::SplitSchedule::new(&m, vec![], 5).unwrap();
        assert_eq!(insert(&m, &coarse, &[1], 1).unwrap().schedule, coarse);
    }
}

#[test]
fn intersection_hints_round_both_signs_exactly_and_skip_unrepresentable_products() {
    for (line, expected) in [([0, 2, 3], [1, 2]), ([0, 2, -3], [-2, -1])] {
        assert_eq!(intersection_shares([1, 0, 0], line), Some(expected));
        assert_eq!(intersection_shares(line, [1, 0, 0]), Some(expected));
    }
    assert_eq!(intersection_shares([1, 2, 3], [2, 4, 6]), None);
    assert_eq!(intersection_shares([0, 0, 0], [1, 2, 3]), None);
    let large = i128::from(i64::MAX);
    // Reduction is essential: the unreduced determinant is -3*large^2,
    // while the lines reduce to 2*y+z=5 and y-z=0, hence z=5/3.
    assert_eq!(
        intersection_shares([2 * large, large, 5 * large], [large, -large, 0]),
        Some([1, 2])
    );
    assert_eq!(reduced_boundary([0, 0, i128::MIN]), [0, 0, i128::MIN]);
    assert_eq!(
        intersection_shares(
            [large, large - 1, large * 1_000_000_000],
            [large - 2, large - 3, (large - 1) * 1_000_000_000]
        ),
        None
    );
}

#[test]
fn repeated_boundaries_do_not_hide_narrow_splits_or_admit_non_decimal_thirds() {
    let mut m = PcpspModel {
        destinations: 3,
        values: vec![5, 10, 30],
        // Sixty repeated rows would consume the pair budget without reduction/deduplication.
        uses: vec![vec![-234_567, 123_456, 0]; 60],
        limits: vec![vec![0]; 63],
        ..model(&[[0, 0]], &[vec![[0, 0]]], &[vec![0]])
    };
    m.uses.extend([
        vec![234_567, -123_456, 0],
        vec![-641_977, 0, 123_456],
        vec![641_977, 0, -123_456],
    ]);
    let empty = candidate::SplitSchedule::new(&m, vec![], 6).unwrap();
    let p = insert(&m, &empty, &[1], 1).unwrap();
    assert_eq!(p.search.after, 22_222_260);
    assert!(p.checked.feasible());
    assert!(p.search.work <= WORK && !p.search.work_exhausted);

    m.uses = vec![
        vec![1, -1, 0],
        vec![-1, 1, 0],
        vec![1, 0, -1],
        vec![-1, 0, 1],
    ];
    m.limits = vec![vec![0]; 4];
    for decimals in 0..=9 {
        let empty = candidate::SplitSchedule::new(&m, vec![], decimals).unwrap();
        let p = insert(&m, &empty, &[1], 1).unwrap();
        assert_eq!(p.schedule, empty, "thirds at decimal scale {decimals}");
        assert_eq!(p.search.insertions, 0);
        assert!(p.checked.feasible());
    }
}

#[test]
fn overflowing_optional_intersections_preserve_the_sampled_feasible_insertion() {
    let large = i64::MAX;
    let m = PcpspModel {
        destinations: 3,
        values: vec![10, 20, 30],
        uses: vec![
            vec![1_000, 0, 0],
            vec![0, 1_000, 0],
            vec![0, 0, 1_000],
            vec![0, large, large - 1],
            vec![0, large - 2, large - 3],
        ],
        limits: vec![
            vec![203],
            vec![317],
            vec![480],
            vec![large],
            vec![large - 1],
        ],
        ..model(&[[0, 0]], &[vec![[0, 0]]], &[vec![0]])
    };
    let empty = candidate::SplitSchedule::new(&m, vec![], 9).unwrap();
    let p = insert(&m, &empty, &[1], 1).unwrap();
    assert_eq!(p.search.after, 22_770_000_000);
    assert_eq!(
        candidate::write_solution(&p.schedule),
        "0 0 0 0.203\n0 1 0 0.317\n0 2 0 0.48\n"
    );
    assert!(p.checked.feasible());
    // This budget fits the original samples but not all optional geometry.
    let reserved = insert_bounded(&m, &empty, &[1], 1, 1_700).unwrap();
    assert_eq!(reserved.schedule, p.schedule);
    assert!(reserved.search.work <= 1_700);
}

#[test]
fn fine_grid_three_route_insertion_obeys_exact_caps_and_work_budget() {
    let mut m = PcpspModel {
        destinations: 3,
        values: vec![10, 20, 30],
        uses: vec![vec![1_000, 0, 0], vec![0, 1_000, 0], vec![0, 0, 1_000]],
        limits: vec![vec![203], vec![317], vec![480]],
        ..model(&[[0, 0]], &[vec![[0, 0]]], &[vec![0]])
    };
    let empty = candidate::SplitSchedule::new(&m, vec![], 9).unwrap();
    let p = insert(&m, &empty, &[1], 1).unwrap();
    assert_eq!(
        candidate::write_solution(&p.schedule),
        "0 0 0 0.203\n0 1 0 0.317\n0 2 0 0.48\n"
    );
    assert_eq!(p.search.after, 22_770_000_000);
    for budget in [0, p.search.work - 1, p.search.work] {
        let limited = insert_bounded(&m, &empty, &[1], 1, budget).unwrap();
        assert!(limited.search.work <= budget);
        assert!(limited.checked.feasible());
        // A smaller budget may omit optional geometry while completing the
        // reserved samples. A completed search must still return the exact answer.
        if !limited.search.work_exhausted {
            assert_eq!(limited.schedule, p.schedule);
            assert_eq!(limited.search.after, p.search.after);
        }
        if budget == 0 {
            assert!(limited.search.work_exhausted);
        }
        assert_eq!(
            limited.checked.discounted_value(&[1]).unwrap(),
            limited.search.after
        );
        assert!(limited.search.after <= p.search.after);
    }
    let coarse = candidate::SplitSchedule::new(&m, vec![], 2).unwrap();
    assert_eq!(insert(&m, &coarse, &[1], 1).unwrap().schedule, coarse);
    m.requires[0] = vec![0];
    assert_eq!(insert(&m, &empty, &[1], 1).unwrap().schedule, p.schedule);
}

#[test]
fn insertion_preserves_existing_routes_and_waits_for_predecessors() {
    let mut m = model(
        &[[7, 9], [5, 6], [1, 2]],
        &[vec![[0, 0], [0, 0], [0, 0]]],
        &[vec![0, 0]],
    );
    m.requires = vec![vec![1], vec![2], vec![2]];
    let source = "2 0 1 0.3\n2 1 1 0.7\n";
    let original = candidate::parse_solution(source, &m, 1).unwrap();
    let once = insert(&m, &original, &[3, 2], 1).unwrap();
    assert_eq!(once.search.insertions, 1);
    assert_eq!(
        candidate::write_solution(&once.schedule),
        "1 1 1 1\n2 0 1 0.3\n2 1 1 0.7\n"
    );
    let all = insert(&m, &original, &[3, 2], 4).unwrap();
    assert_eq!(all.search.insertions, 2);
    assert_eq!(
        candidate::write_solution(&all.schedule),
        "0 1 1 1\n1 1 1 1\n2 0 1 0.3\n2 1 1 0.7\n"
    );
    assert_eq!(candidate::write_solution(&original), source);
    assert!(all.checked.feasible());

    // Neither an absent negative-value prerequisite nor a nontrivial cycle is
    // silently mined or treated as satisfied by a partial destination share.
    m.requires = vec![vec![1], vec![0], vec![2]];
    assert_eq!(
        insert(&m, &original, &[3, 2], 4).unwrap().schedule,
        original
    );
    m.requires = vec![vec![1], vec![], vec![2]];
    m.values[2..4].copy_from_slice(&[-3, -2]);
    assert_eq!(
        insert(&m, &original, &[3, 2], 4).unwrap().schedule,
        original
    );
}

#[test]
fn insertion_enforces_signed_rows_without_rounding_an_unrepresentable_split() {
    let mut m = model(
        &[[4, 10]],
        &[vec![[1, -1]], vec![[-1, 1]]],
        &[vec![0], vec![0]],
    );
    let empty = candidate::SplitSchedule::new(&m, vec![], 1).unwrap();
    let p = insert(&m, &empty, &[1], 4).unwrap();
    assert_eq!(p.search.after, 70);
    assert_eq!(p.checked.used, [vec![0], vec![0]]);
    assert_eq!(
        candidate::write_solution(&p.schedule),
        "0 0 0 0.5\n0 1 0 0.5\n"
    );
    // Simultaneous opposite inequalities force right share exactly 2/3,
    // which no finite decimal grid represents. Leaving the block unmined is
    // feasible; rounding either way would violate a different signed row.
    m.uses = vec![vec![2, -1], vec![-2, 1]];
    for decimals in 0..=9 {
        let empty = candidate::SplitSchedule::new(&m, vec![], decimals).unwrap();
        let p = insert(&m, &empty, &[1], 4).unwrap();
        assert_eq!(p.schedule, empty);
        assert_eq!((p.search.after, p.search.insertions), (0, 0));
        assert!(p.checked.feasible());
    }
}

#[test]
fn every_single_block_insertion_matches_independent_signed_grid_enumeration() {
    for seed in 0..100_i64 {
        let values = [seed % 11 - 4, (seed * 7) % 13 - 5];
        let use_rows = [
            [seed % 7 - 3, (seed * 3) % 9 - 4],
            [(seed * 5) % 11 - 5, (seed * 7) % 7 - 3],
        ];
        let caps = [[seed % 3, (seed + 1) % 4], [seed % 2, (seed + 2) % 3]];
        let m = model(
            &[values],
            &[vec![use_rows[0]], vec![use_rows[1]]],
            &[caps[0].to_vec(), caps[1].to_vec()],
        );
        let empty = candidate::SplitSchedule::new(&m, vec![], 1).unwrap();
        let p = insert(&m, &empty, &[3, 2], 4).unwrap();
        let mut oracle = 0_i128;
        for (t, factor) in [3, 2].into_iter().enumerate() {
            for x in 0..=10_i64 {
                if (0..2).all(|r| use_rows[r][0] * (10 - x) + use_rows[r][1] * x <= caps[r][t] * 10)
                {
                    oracle =
                        oracle.max(i128::from((values[0] * (10 - x) + values[1] * x) * factor));
                }
            }
        }
        assert_eq!(p.search.after, oracle, "seed {seed}");
        assert!(p.checked.feasible());
        assert_eq!(p.checked.discounted_value(&[3, 2]).unwrap(), oracle);
        assert_eq!(insert(&m, &empty, &[3, 2], 4).unwrap(), p);
    }
}

#[test]
fn insertion_checks_remaining_capacity_against_existing_signed_uses() {
    let m = model(
        &[[1, 1], [4, 10]],
        &[vec![[-2, -2], [5, 1]], vec![[0, 0], [0, 2]]],
        &[vec![0], vec![1]],
    );
    let empty = candidate::SplitSchedule::new(&m, vec![], 1).unwrap();
    let without_credit = insert(&m, &empty, &[1], 1).unwrap();
    assert_eq!(without_credit.search.insertions, 1);
    // Block 0's credit is insufficient: block 1 requires right share at least
    // 3/4 in the first row and at most 1/2 in the second.
    assert_eq!(
        candidate::write_solution(&without_credit.schedule),
        "0 0 0 1\n"
    );
    let mut m = m;
    m.uses[0][0..2].copy_from_slice(&[-3, -3]);
    let original = candidate::parse_solution("0 0 0 0.4\n0 1 0 0.6\n", &m, 1).unwrap();
    let p = insert(&m, &original, &[1], 4).unwrap();
    assert_eq!(p.search.insertions, 1);
    assert_eq!(p.checked.used, [vec![0], vec![10]]);
    assert_eq!(
        candidate::write_solution(&p.schedule),
        "0 0 0 0.4\n0 1 0 0.6\n1 0 0 0.5\n1 1 0 0.5\n"
    );
}

#[test]
fn insertion_budget_zero_rounds_and_zero_gain_keep_complete_feasible_blocks() {
    let m = model(
        &[[10, 12]],
        &[vec![[2, 0]], vec![[0, 2]]],
        &[vec![1], vec![1]],
    );
    let empty = candidate::SplitSchedule::new(&m, vec![], 1).unwrap();
    assert_eq!(insert(&m, &empty, &[1], 0).unwrap().schedule, empty);
    assert_eq!(insert(&m, &empty, &[0], 4).unwrap().schedule, empty);
    for budget in 0..40 {
        let p = insert_bounded(&m, &empty, &[1], 4, budget).unwrap();
        assert!(p.search.work <= budget);
        assert!(p.checked.feasible());
        assert_eq!(p.checked.discounted_value(&[1]).unwrap(), p.search.after);
        assert_eq!(p.checked.mined, p.search.insertions);
        assert!(p.search.after == 0 || p.search.after == 110);
    }
    let stopped = insert_bounded(&m, &empty, &[1], 4, 0).unwrap();
    assert_eq!(stopped.schedule, empty);
    assert!(stopped.search.work_exhausted);
    let complete = insert(&m, &empty, &[1], 4).unwrap();
    let again = insert(&m, &complete.schedule, &[1], 4).unwrap();
    assert_eq!(again.schedule, complete.schedule);
    assert_eq!(again.search.work, 0);
}

#[test]
fn insertion_ties_self_arcs_and_single_destinations_are_deterministic() {
    let mut m = model(&[[7, 7]], &[vec![[0, 0]]], &[vec![0, 0]]);
    m.requires[0] = vec![0];
    let empty = candidate::SplitSchedule::new(&m, vec![], 1).unwrap();
    let p = insert(&m, &empty, &[1, 1], 4).unwrap();
    assert_eq!(candidate::write_solution(&p.schedule), "0 0 0 1\n");
    let single = PcpspModel {
        destinations: 1,
        values: vec![7],
        uses: vec![vec![0]],
        ..m
    };
    let empty = candidate::SplitSchedule::new(&single, vec![], 1).unwrap();
    assert_eq!(
        candidate::write_solution(&insert(&single, &empty, &[1, 1], 4).unwrap().schedule),
        "0 0 0 1\n"
    );
}

#[test]
fn invalid_insertion_starts_factors_work_and_overflow_refuse() {
    let m = model(
        &[[10, 12]],
        &[vec![[2, 0]], vec![[0, 2]]],
        &[vec![1], vec![1]],
    );
    let empty = candidate::SplitSchedule::new(&m, vec![], 1).unwrap();
    assert!(insert(&m, &empty, &[], 4).is_err());
    assert!(insert(&m, &empty, &[-1], 4).is_err());
    assert!(insert(&m, &empty, &[1], 1_001).is_err());
    let whole = candidate::parse_solution("0 0 0 1\n", &m, 1).unwrap();
    assert!(insert(&m, &whole, &[1], 4).is_err());
    let partial = candidate::parse_solution("0 0 0 0.5\n", &m, 1).unwrap();
    assert!(insert(&m, &partial, &[1], 4).is_err());
    let huge = model(
        &[[0, 1_000_000_000_000_000_000]],
        &[vec![[0, 0]]],
        &[vec![1]],
    );
    let empty = candidate::SplitSchedule::new(&huge, vec![], 9).unwrap();
    assert!(
        insert(&huge, &empty, &[i64::MAX], 4)
            .unwrap_err()
            .what
            .contains("overflows")
    );
}

#[test]
fn insertion_checks_every_route_pair_and_preserves_existing_larger_splits() {
    let m = PcpspModel {
        name: "three destinations, only one admissible pair".into(),
        periods: 1,
        destinations: 3,
        values: vec![1, 1, 1, 3, 5, 9],
        uses: vec![vec![0, 0, 0, 2, 1, -1], vec![0, 0, 0, 2, -1, 1]],
        limits: vec![vec![0], vec![0]],
        requires: vec![vec![], vec![]],
        discount_rate: 0,
        rounded_values: 0,
        rounded_uses: 0,
        rounded_limits: 0,
    };
    let original = candidate::parse_solution("0 0 0 0.1\n0 1 0 0.2\n0 2 0 0.7\n", &m, 1).unwrap();
    let p = insert(&m, &original, &[1], 4).unwrap();
    assert_eq!(
        (p.search.before, p.search.after, p.search.insertions),
        (10, 80, 1)
    );
    assert_eq!(
        candidate::write_solution(&p.schedule),
        "0 0 0 0.1\n0 1 0 0.2\n0 2 0 0.7\n1 1 0 0.5\n1 2 0 0.5\n"
    );
}
