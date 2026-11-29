//! DESIGN (BD-341.S4): complete-panel pigeonhole bootstrap, Owen (2007), section 3.2.
//! Primary method: https://arxiv.org/pdf/0712.1111, DOI 10.1214/07-AOAS122.
//! Determinism: Exact (integer multiplicities and exact inverse empirical CDF).
//! Independent year and site resamples retain shared effects along both axes. Approximate
//! variance results do not establish percentile coverage, especially for cell-only variation.

use super::*;

pub(super) const RULE: &str = "guidance.crossed-pigeonhole-bootstrap/1";
pub(super) const METHOD: &str = "Equal-cell mean over declared site-years. Owen (2007), The Pigeonhole Bootstrap, section 3.2, DOI 10.1214/07-AOAS122: independently resample years and sites with replacement and give each cell the product of its year and site multiplicities. Use 1999 keyed Philox replicates and inverse-ECDF 5th/95th percentiles without interpolation. Sampling intervals require a complete rectangular panel, resolved outcomes, at least 20 distinct years and 20 distinct sites, and varying cell values; mean z additionally requires range guidance at every cell. These are admission rules, not a coverage theorem. Exchangeable levels on both axes and a representative population are unverified assumptions; serial year dependence, trends and dependence across distinct sites are not modeled. Pigeonhole intervals are approximate and can be conservative when cell-specific variation dominates; no uniform coverage or two-way-robust guarantee is made. Unrepresented site-years never acquire invented outcomes. Source-rounding and declared-population completion bounds remain separate from sampling uncertainty.";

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
) -> Result<Projection> {
    let mut result = Projection {
        point: None,
        rounding_bounds: None,
        completion_bounds: None,
        interval_90: None,
        interval_90_rounding_enclosure: None,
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
    // Full rectangular range support avoids choosing a different site/year population for bias.
    if bias
        && members
            .iter()
            .any(|(_, score)| score.is_none_or(|s| s.z.is_none()))
    {
        result.unavailable = Some("member_without_range_guidance");
        return Ok(result);
    }
    let values = members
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
        .collect::<Result<BTreeMap<_, _>>>()?
        .into_values()
        .collect::<Vec<_>>();
    result.point = Some(mean(&values.iter().map(|(v, _)| *v).collect::<Vec<_>>())?);
    result.rounding_bounds = Some(mean_bounds(
        &values.iter().map(|(_, b)| *b).collect::<Vec<_>>(),
    )?);
    if members.len() != n_years * n_sites {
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
    let (interval, rounding) = bootstrap(&values, n_years, n_sites, u32::from(bias), replicates)?;
    result.interval_90 = Some(interval);
    result.interval_90_rounding_enclosure = Some(rounding);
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
}
