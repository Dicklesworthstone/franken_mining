//! DESIGN (BD-341.S4): complete-panel and explicit observed-cell pigeonhole bootstrap.
//! Primary method: Owen (2007), section 3.2.
//! Primary method: https://arxiv.org/pdf/0712.1111, DOI 10.1214/07-AOAS122.
//! Determinism: Exact (integer multiplicities and exact inverse empirical CDF).
//! Independent year and site resamples retain shared effects along both axes. Approximate
//! variance results do not establish percentile coverage, especially for cell-only variation.

use super::*;

pub(super) const RULE: &str = "guidance.crossed-pigeonhole-bootstrap/1";
pub(super) const METHOD: &str = "Equal-cell mean over declared site-years. Owen (2007), The Pigeonhole Bootstrap, section 3.2, DOI 10.1214/07-AOAS122: independently resample years and sites with replacement and give each cell the product of its year and site multiplicities. Use 1999 keyed Philox replicates and inverse-ECDF 5th/95th percentiles without interpolation. Sampling intervals require a complete rectangular panel, resolved outcomes, at least 20 distinct years and 20 distinct sites, and varying cell values; mean z additionally requires range guidance at every cell. These are admission rules, not a coverage theorem. Exchangeable levels on both axes and a representative population are unverified assumptions; serial year dependence, trends and dependence across distinct sites are not modeled. Pigeonhole intervals are approximate and can be conservative when cell-specific variation dominates; no uniform coverage or two-way-robust guarantee is made. Unrepresented site-years never acquire invented outcomes. Source-rounding and declared-population completion bounds remain separate from sampling uncertainty.";

pub(super) const OBSERVED_RULE: &str = "guidance.crossed-observed-pigeonhole-bootstrap/1";
pub(super) const OBSERVED_METHOD: &str = "Equal-cell mean over the explicitly declared site-years, including a nonrectangular observed-cell population. Owen (2007), The Pigeonhole Bootstrap, section 3.2, DOI 10.1214/07-AOAS122: independently resample years and sites with replacement and weight each declared cell by the product of its year and site multiplicities. Divide by the actual declared-cell weight in each replicate. Use 1999 keyed Philox replicates and inverse-ECDF 5th/95th percentiles without interpolation. Every attempted replicate is retained in the empty-draw count; any zero-total-weight replicate makes sampling intervals unavailable, without dropping or redrawing it. Sampling intervals require resolved declared members, at least 20 distinct years and 20 distinct sites, and varying cell values; mean z additionally requires range guidance at every declared cell. Unrepresented site-years are outside the estimand, not imputed observations or resolved missing outcomes. Exchangeable levels on both axes, a representative declared population and the observation pattern are unverified assumptions; informative absence, serial dependence, trends and dependence across distinct sites are not corrected. These admission rules and approximate percentile intervals establish neither calibrated coverage nor a two-way-robust guarantee. Source-rounding enclosures and declared-population completion bounds remain separate from sampling uncertainty.";

#[derive(Debug, Clone, Copy)]
struct ObservedCell {
    year: usize,
    site: usize,
    coordinates: [i128; 3],
}

#[derive(Debug)]
struct ObservedBootstrap {
    intervals: Option<(Interval, Interval)>,
    zero_weight_replicates: usize,
}

/// Return the actual observed-cell weight and corresponding point/lower/upper totals.
/// No value or weight is supplied for an unrepresented intersection.
fn observed_total(
    cells: &[ObservedCell],
    years: &[i128],
    sites: &[i128],
) -> Result<(i128, [i128; 3])> {
    let mut weight_sum = 0_i128;
    let mut total = [0_i128; 3];
    for cell in cells {
        let weight = years[cell.year]
            .checked_mul(sites[cell.site])
            .ok_or_else(arithmetic)?;
        weight_sum = weight_sum.checked_add(weight).ok_or_else(arithmetic)?;
        for (sum, value) in total.iter_mut().zip(cell.coordinates) {
            *sum = sum
                .checked_add(value.checked_mul(weight).ok_or_else(arithmetic)?)
                .ok_or_else(arithmetic)?;
        }
    }
    Ok((weight_sum, total))
}

fn observed_replicate(
    cells: &[ObservedCell],
    years: &[i128],
    sites: &[i128],
    denominator: i128,
) -> Result<Option<[Rat; 3]>> {
    let (weight, total) = observed_total(cells, years, sites)?;
    if weight == 0 {
        return Ok(None);
    }
    let scaled_weight = denominator.checked_mul(weight).ok_or_else(arithmetic)?;
    Ok(Some([
        exact(Rat::new(total[0], scaled_weight))?,
        exact(Rat::new(total[1], scaled_weight))?,
        exact(Rat::new(total[2], scaled_weight))?,
    ]))
}

/// Merge sorting propagates a checked rational comparison failure without substituting an
/// approximate ordering or giving the standard library an inconsistent comparator.
fn sort_exact(values: &mut [Rat], scratch: &mut [Rat]) -> Result<()> {
    if values.len() < 2 {
        return Ok(());
    }
    let middle = values.len() / 2;
    sort_exact(&mut values[..middle], &mut scratch[..middle])?;
    sort_exact(&mut values[middle..], &mut scratch[middle..])?;
    let (mut left, mut right) = (0, middle);
    for next in scratch.iter_mut() {
        let take_left = left < middle
            && (right == values.len()
                || exact(values[left].checked_cmp(values[right]))? != std::cmp::Ordering::Greater);
        if take_left {
            *next = values[left];
            left += 1;
        } else {
            *next = values[right];
            right += 1;
        }
    }
    values.copy_from_slice(scratch);
    Ok(())
}

fn observed_percentiles(mut values: Vec<Rat>) -> Result<Interval> {
    let count = values.len();
    if count == 0 {
        return Err(invalid(
            "an observed-cell percentile needs a nonempty draw population",
        ));
    }
    sort_exact(&mut values, &mut vec![ZERO; count])?;
    let lo = count.div_ceil(20) - 1;
    let hi = (count * 19).div_ceil(20) - 1;
    Ok(closed(values[lo], values[hi]))
}

fn observed_bootstrap(
    values: &BTreeMap<(u16, &str), (Rat, Interval)>,
    statistic: u32,
    replicates: usize,
) -> Result<ObservedBootstrap> {
    if values.is_empty() || replicates == 0 {
        return Err(invalid(
            "observed-cell resampling needs declared cells and positive replicates",
        ));
    }
    let year_indices: BTreeMap<_, _> = values
        .keys()
        .map(|(year, _)| *year)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .enumerate()
        .map(|(index, year)| (year, index))
        .collect();
    let site_indices: BTreeMap<_, _> = values
        .keys()
        .map(|(_, site)| *site)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .enumerate()
        .map(|(index, site)| (site, index))
        .collect();
    let (denominator, coordinates) = coordinates(&values.values().copied().collect::<Vec<_>>())?;
    let cells = values
        .keys()
        .zip(coordinates)
        .map(|((year, site), coordinates)| {
            Ok(ObservedCell {
                year: *year_indices
                    .get(year)
                    .ok_or_else(|| invalid("observed cell lost its year"))?,
                site: *site_indices
                    .get(site)
                    .ok_or_else(|| invalid("observed cell lost its site"))?,
                coordinates,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let (n_years, n_sites) = (year_indices.len(), site_indices.len());
    // Keep the old crossed stream domains and ordering: a complete panel has exactly the
    // same multiplicities and mathematical result, under a separately identified policy.
    let stream = |domain| {
        PhiloxStream::new(RngKey {
            seed_root: SEED,
            partition: 341,
            domain,
            var_group: statistic,
            realization: 0,
            brick: ((n_years as u64) << 32) | n_sites as u64,
        })
    };
    let (mut year_rng, mut site_rng) = (stream(2), stream(3));
    let (mut years, mut sites) = (vec![0_i128; n_years], vec![0_i128; n_sites]);
    let (mut points, mut lowers, mut uppers) = (
        Vec::with_capacity(replicates),
        Vec::with_capacity(replicates),
        Vec::with_capacity(replicates),
    );
    let mut zero_weight_replicates = 0;
    for _ in 0..replicates {
        years.fill(0);
        sites.fill(0);
        for _ in 0..n_years {
            years[draw_index(&mut year_rng, n_years)] += 1;
        }
        for _ in 0..n_sites {
            sites[draw_index(&mut site_rng, n_sites)] += 1;
        }
        let Some([point, lower, upper]) = observed_replicate(&cells, &years, &sites, denominator)?
        else {
            zero_weight_replicates += 1;
            continue;
        };
        points.push(point);
        lowers.push(lower);
        uppers.push(upper);
    }
    // Nonempty draws are never treated as a replacement sampling population. Count every
    // empty draw across the full requested run, then leave both sampling intervals absent.
    let intervals = if zero_weight_replicates == 0 {
        let point = observed_percentiles(points)?;
        let lower = observed_percentiles(lowers)?;
        let upper = observed_percentiles(uppers)?;
        Some((point, closed(lower.lo, upper.hi)))
    } else {
        None
    };
    Ok(ObservedBootstrap {
        intervals,
        zero_weight_replicates,
    })
}

fn draw_index(draws: &mut PhiloxStream, n: usize) -> usize {
    let n = n as u64;
    let threshold = n.wrapping_neg() % n;
    loop {
        let value = draws.next_u64();
        if value >= threshold {
            return (value % n) as usize;
        }
    }
}

/// Exact multiplicities are nonnegative, so the same weighted reduction encloses every
/// source-rounding realization. Values are ordered by year then site, never caller order.
fn weighted_total(values: &[[i128; 3]], years: &[i128], sites: &[i128]) -> Result<[i128; 3]> {
    let mut total = [0_i128; 3];
    for (year, yw) in years.iter().enumerate().filter(|(_, w)| **w != 0) {
        for (site, sw) in sites.iter().enumerate().filter(|(_, w)| **w != 0) {
            let weight = yw.checked_mul(*sw).ok_or_else(arithmetic)?;
            for (sum, value) in total.iter_mut().zip(values[year * sites.len() + site]) {
                *sum = sum
                    .checked_add(value.checked_mul(weight).ok_or_else(arithmetic)?)
                    .ok_or_else(arithmetic)?;
            }
        }
    }
    Ok(total)
}

fn bootstrap(
    values: &[(Rat, Interval)],
    n_years: usize,
    n_sites: usize,
    statistic: u32,
    replicates: usize,
) -> Result<(Interval, Interval)> {
    let (denominator, values) = coordinates(values)?;
    let denominator = denominator
        .checked_mul(values.len() as i128)
        .ok_or_else(arithmetic)?;
    let stream = |domain| {
        PhiloxStream::new(RngKey {
            seed_root: SEED,
            partition: 341,
            domain,
            var_group: statistic,
            realization: 0,
            brick: ((n_years as u64) << 32) | n_sites as u64,
        })
    };
    let (mut year_rng, mut site_rng) = (stream(2), stream(3));
    let (mut years, mut sites) = (vec![0_i128; n_years], vec![0_i128; n_sites]);
    let (mut points, mut lowers, mut uppers) = (
        Vec::with_capacity(replicates),
        Vec::with_capacity(replicates),
        Vec::with_capacity(replicates),
    );
    for _ in 0..replicates {
        years.fill(0);
        sites.fill(0);
        for _ in 0..n_years {
            years[draw_index(&mut year_rng, n_years)] += 1;
        }
        for _ in 0..n_sites {
            sites[draw_index(&mut site_rng, n_sites)] += 1;
        }
        let [point, lower, upper] = weighted_total(&values, &years, &sites)?;
        points.push(point);
        lowers.push(lower);
        uppers.push(upper);
    }
    points.sort_unstable();
    lowers.sort_unstable();
    uppers.sort_unstable();
    let lo = replicates.div_ceil(20) - 1;
    let hi = (replicates * 19).div_ceil(20) - 1;
    let at = |values: &[i128], i| exact(Rat::new(values[i], denominator));
    Ok((
        closed(at(&points, lo)?, at(&points, hi)?),
        closed(at(&lowers, lo)?, at(&uppers, hi)?),
    ))
}

pub(super) fn projection(
    members: &[(&Member, Option<GuidanceScore>)],
    n_years: usize,
    n_sites: usize,
    bias: bool,
    replicates: usize,
    observed: bool,
) -> Result<Projection> {
    let mut result = Projection {
        point: None,
        rounding_bounds: None,
        completion_bounds: None,
        interval_90: None,
        interval_90_rounding_enclosure: None,
        zero_weight_replicates: None,
        unavailable: None,
    };
    if members.is_empty() {
        result.unavailable = Some("empty_population");
        return Ok(result);
    }
    let resolved = members.iter().filter(|(_, score)| score.is_some()).count();
    if !bias {
        let scores = members.iter().filter_map(|(_, score)| *score);
        let hits = scores.clone().filter(|s| s.side == Side::Inside).count();
        let definite = scores.clone().filter(|s| s.definitely_inside).count();
        let possible = scores.filter(|s| s.possibly_inside).count();
        let missing = members.len() - resolved;
        result.completion_bounds = Some(closed(
            ratio(hits, members.len())?,
            ratio(hits + missing, members.len())?,
        ));
        result.rounding_bounds = Some(closed(
            ratio(definite, members.len())?,
            ratio(possible + missing, members.len())?,
        ));
    }
    if resolved != members.len() {
        result.unavailable = Some("unresolved_members");
        return Ok(result);
    }
    // Require range guidance on every declared member; bias never selects a smaller population.
    if bias
        && members
            .iter()
            .any(|(_, score)| score.is_none_or(|s| s.z.is_none()))
    {
        result.unavailable = Some("member_without_range_guidance");
        return Ok(result);
    }
    let keyed_values = members
        .iter()
        .map(|(m, score)| {
            let score = score.ok_or_else(|| invalid("resolved member has no score"))?;
            let value = if bias {
                score.z.zip(score.z_interval)
            } else {
                Some((
                    Rat::from_integer(i128::from(score.side == Side::Inside)),
                    closed(
                        Rat::from_integer(i128::from(score.definitely_inside)),
                        Rat::from_integer(i128::from(score.possibly_inside)),
                    ),
                ))
            }
            .ok_or_else(|| invalid("complete range member has no normalized score"))?;
            Ok(((m.year, m.site.as_str()), value))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let values = keyed_values.values().copied().collect::<Vec<_>>();
    result.point = Some(mean(&values.iter().map(|(v, _)| *v).collect::<Vec<_>>())?);
    result.rounding_bounds = Some(mean_bounds(
        &values.iter().map(|(_, b)| *b).collect::<Vec<_>>(),
    )?);
    if !observed && members.len() != n_years * n_sites {
        result.unavailable = Some("incomplete_site_year_panel");
        return Ok(result);
    }
    if n_years < MIN_CLUSTERS || n_sites < MIN_CLUSTERS {
        result.unavailable = Some("fewer_than_20_clusters_on_either_axis");
        return Ok(result);
    }
    if values.iter().all(|(v, _)| *v == values[0].0) {
        result.unavailable = Some("no_between_member_variation");
        return Ok(result);
    }
    if observed && members.len() != n_years * n_sites {
        let sampled = observed_bootstrap(&keyed_values, u32::from(bias), replicates)?;
        result.zero_weight_replicates = Some(sampled.zero_weight_replicates);
        if let Some((interval, rounding)) = sampled.intervals {
            result.interval_90 = Some(interval);
            result.interval_90_rounding_enclosure = Some(rounding);
        } else {
            result.unavailable = Some("zero_weight_replicates");
        }
    } else {
        // A complete rectangle has constant observed weight and cannot draw an empty sample.
        // Reuse its existing integer sort and arithmetic capacity exactly in either mode.
        let (interval, rounding) =
            bootstrap(&values, n_years, n_sites, u32::from(bias), replicates)?;
        result.interval_90 = Some(interval);
        result.interval_90_rounding_enclosure = Some(rounding);
        if observed {
            result.zero_weight_replicates = Some(0);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_two_by_two_multiplicities_match_all_sixteen_literal_resamples() {
        // A non-square layout checks the row-major stride independently: two copies of
        // row [1, 2, 3], selecting column 2 once and column 3 twice, sum to 16.
        assert_eq!(
            weighted_total(
                &[
                    [1, 0, 2],
                    [2, 1, 3],
                    [3, 2, 4],
                    [4, 3, 5],
                    [5, 4, 6],
                    [6, 5, 7]
                ],
                &[2, 0],
                &[0, 1, 2],
            )
            .unwrap(),
            [16, 10, 22],
        );
        let values = [[0, -1, 1], [2, 1, 3], [4, 3, 5], [6, 5, 7]];
        let selections = [[0, 0], [0, 1], [1, 0], [1, 1]];
        let mut distribution = Vec::new();
        for rows in selections {
            for columns in selections {
                let yw = [
                    rows.iter().filter(|&&r| r == 0).count() as i128,
                    rows.iter().filter(|&&r| r == 1).count() as i128,
                ];
                let sw = [
                    columns.iter().filter(|&&c| c == 0).count() as i128,
                    columns.iter().filter(|&&c| c == 1).count() as i128,
                ];
                let expected =
                    4 * (rows[0] + rows[1]) as i128 + 2 * (columns[0] + columns[1]) as i128;
                // Each selected row appears in both selected columns, and conversely.
                let expected = expected * 2;
                assert_eq!(
                    weighted_total(&values, &yw, &sw).unwrap(),
                    [expected, expected - 4, expected + 4]
                );
                distribution.push(expected / 4);
            }
        }
        distribution.sort_unstable();
        assert_eq!(
            distribution,
            [0, 1, 1, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 5, 5, 6]
        );
        let values: Vec<_> = values
            .into_iter()
            .map(|[v, lo, hi]| {
                (
                    Rat::from_integer(v),
                    closed(Rat::from_integer(lo), Rat::from_integer(hi)),
                )
            })
            .collect();
        let (interval, rounding) = bootstrap(&values, 2, 2, 1, REPLICATES).unwrap();
        assert_eq!(interval, closed(Rat::from_integer(0), Rat::from_integer(6)));
        assert_eq!(
            rounding,
            closed(Rat::from_integer(-1), Rat::from_integer(7))
        );
    }

    #[test]
    fn multiplicative_weights_refuse_arithmetic_overflow() {
        assert_eq!(
            weighted_total(&[[i128::MAX, 0, 0]], &[2], &[2])
                .unwrap_err()
                .code,
            "FMINE-REF-207"
        );
    }

    #[test]
    fn observed_three_cell_panel_checks_all_sixteen_literal_resamples() {
        // Missing (1,1) is structural. The other three cell values are 0, 2 and 4;
        // each rounding interval extends exactly one unit on both sides.
        let cells = [
            ObservedCell {
                year: 0,
                site: 0,
                coordinates: [0, -1, 1],
            },
            ObservedCell {
                year: 0,
                site: 1,
                coordinates: [2, 1, 3],
            },
            ObservedCell {
                year: 1,
                site: 0,
                coordinates: [4, 3, 5],
            },
        ];
        let weights = [[2, 0], [1, 1], [1, 1], [0, 2]];
        // Literal observed counts and point/lower/upper numerators. In particular,
        // the middle 2x2 block has denominator 3, and the final cell has no mean.
        let expected = [
            (4, [0, -4, 4]),
            (4, [4, 0, 8]),
            (4, [4, 0, 8]),
            (4, [8, 4, 12]),
            (4, [8, 4, 12]),
            (3, [6, 3, 9]),
            (3, [6, 3, 9]),
            (2, [4, 2, 6]),
            (4, [8, 4, 12]),
            (3, [6, 3, 9]),
            (3, [6, 3, 9]),
            (2, [4, 2, 6]),
            (4, [16, 12, 20]),
            (2, [8, 6, 10]),
            (2, [8, 6, 10]),
            (0, [0, 0, 0]),
        ];
        for (row, years) in weights.iter().enumerate() {
            for (column, sites) in weights.iter().enumerate() {
                let (weight, totals) = expected[row * 4 + column];
                assert_eq!(
                    observed_total(&cells, years, sites).unwrap(),
                    (weight, totals)
                );
                let means =
                    (weight != 0).then(|| totals.map(|total| Rat::new(total, weight).unwrap()));
                assert_eq!(observed_replicate(&cells, years, sites, 1).unwrap(), means);
            }
        }
        assert_eq!(
            observed_replicate(&cells, &[1, 1], &[1, 1], 2).unwrap(),
            Some([
                Rat::from_integer(1),
                Rat::new(1, 2).unwrap(),
                Rat::new(3, 2).unwrap(),
            ])
        );
    }

    #[test]
    fn observed_empty_resamples_are_counted_without_redrawing_or_replacing_them() {
        let values = BTreeMap::from([
            ((2000, "a"), (Rat::from_integer(0), closed(ZERO, ZERO))),
            (
                (2000, "b"),
                (
                    Rat::from_integer(2),
                    closed(Rat::from_integer(2), Rat::from_integer(2)),
                ),
            ),
            (
                (2001, "a"),
                (
                    Rat::from_integer(4),
                    closed(Rat::from_integer(4), Rat::from_integer(4)),
                ),
            ),
        ]);
        let run = observed_bootstrap(&values, 1, REPLICATES).unwrap();
        let stream = |domain| {
            PhiloxStream::new(RngKey {
                seed_root: SEED,
                partition: 341,
                domain,
                var_group: 1,
                realization: 0,
                brick: (2_u64 << 32) | 2,
            })
        };
        let (mut row_rng, mut column_rng) = (stream(2), stream(3));
        // Independent literal support oracle: only a draw of the absent bottom-right
        // cell four times is empty. Every original attempt consumes four indices.
        let mut empty = 0;
        for _ in 0..REPLICATES {
            let rows = [draw_index(&mut row_rng, 2), draw_index(&mut row_rng, 2)];
            let columns = [
                draw_index(&mut column_rng, 2),
                draw_index(&mut column_rng, 2),
            ];
            empty += usize::from(rows == [1, 1] && columns == [1, 1]);
        }
        assert!(empty > 0);
        assert!(empty < REPLICATES);
        assert_eq!(run.zero_weight_replicates, empty);
        assert!(run.intervals.is_none());
    }

    #[test]
    fn observed_percentiles_sort_rationals_exactly_and_refuse_overflow() {
        let values = (1..=20).rev().map(|n| Rat::new(n, 20).unwrap()).collect();
        assert_eq!(
            observed_percentiles(values).unwrap(),
            closed(Rat::new(1, 20).unwrap(), Rat::new(19, 20).unwrap())
        );
        let scale = 9_007_199_254_740_992;
        let below = Rat::new(scale - 1, scale).unwrap();
        let above = Rat::new(scale + 1, scale).unwrap();
        assert_eq!(
            observed_percentiles(vec![above, Rat::from_integer(1), below]).unwrap(),
            closed(below, above)
        );
        assert_eq!(
            observed_percentiles(vec![Rat::from_integer(i128::MAX), Rat::new(1, 2).unwrap(),])
                .unwrap_err()
                .code,
            "FMINE-REF-207"
        );
        let overflow = [ObservedCell {
            year: 0,
            site: 0,
            coordinates: [i128::MAX, 0, 0],
        }];
        assert_eq!(
            observed_replicate(&overflow, &[2], &[1], 1)
                .unwrap_err()
                .code,
            "FMINE-REF-207"
        );
    }
}
