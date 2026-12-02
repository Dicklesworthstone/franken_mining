#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::PeriodKind;

    #[test]
    fn test_pair_registry_shares_exact_and_sum_le_one() {
        let fy2025 = Period {
            year: 2025,
            kind: PeriodKind::FullYear,
        };
        let one = ExactQty::from_integer(1);

        // NGM: 615/1000 Barrick + 385/1000 Newmont = 1 (E457).
        let ngm = resolve_pair(AssetId::Ngm, fy2025).expect("resolve NGM FY2025");
        assert_eq!(ngm.perimeter_evidence, "E457");
        assert_eq!(ngm.reporters.len(), 2);
        let b_ngm = ngm
            .reporters
            .iter()
            .find(|r| r.issuer == "barrick")
            .unwrap();
        let n_ngm = ngm
            .reporters
            .iter()
            .find(|r| r.issuer == "newmont")
            .unwrap();
        assert_eq!(b_ngm.share, qty(615, 1_000).unwrap());
        assert_eq!(n_ngm.share, qty(385, 1_000).unwrap());
        assert_eq!(b_ngm.evidence, "E457");
        assert_eq!(b_ngm.share.checked_add(n_ngm.share).unwrap(), one);
        assert_eq!(
            ngm.coarsest_common_granularity,
            PerimeterGranularity::Segment
        );

        // Pueblo Viejo: 3/5 Barrick + 2/5 Newmont = 1 (E672).
        let pv = resolve_pair(AssetId::PuebloViejo, fy2025).expect("resolve PV FY2025");
        let b_pv = pv.reporters.iter().find(|r| r.issuer == "barrick").unwrap();
        let n_pv = pv.reporters.iter().find(|r| r.issuer == "newmont").unwrap();
        assert_eq!(b_pv.share, qty(3, 5).unwrap());
        assert_eq!(n_pv.share, qty(2, 5).unwrap());
        assert_eq!(b_pv.share.checked_add(n_pv.share).unwrap(), one);

        // Kibali: 9/20 Barrick + 9/20 AngloGold Ashanti + 1/10 SOKIMO (non-reporter) = 1 exact (E560).
        let kib = resolve_pair(AssetId::Kibali, fy2025).expect("resolve Kibali FY2025");
        assert_eq!(kib.reporters.len(), 2);
        assert_eq!(kib.non_reporter_holders.len(), 1);
        assert_eq!(kib.non_reporter_holders[0].holder, "sokimo");
        let kib_sum = kib
            .reporters
            .iter()
            .map(|r| r.share)
            .chain(kib.non_reporter_holders.iter().map(|n| n.share))
            .try_fold(ExactQty::from_integer(0), |acc, s| acc.checked_add(s))
            .unwrap();
        assert_eq!(kib_sum, one);
    }

    #[test]
    fn test_ngm_2026_perimeter_change_represented() {
        let pairs = pair_registry().expect("pair registry");
        let ngm = pairs.iter().find(|p| p.asset == AssetId::Ngm).expect("NGM");
        assert_eq!(ngm.perimeter.len(), 2);
        assert_eq!(ngm.perimeter[0].evidence, "E457");
        assert_eq!(ngm.perimeter[1].evidence, "E658,E558");
        assert_eq!(
            ngm.perimeter[1].from,
            CivilDate {
                year: 2026,
                month: 8,
                day: 9
            }
        );
        assert!(ngm.perimeter[1].operations.contains(&"Fourmile"));
        assert!(ngm.perimeter[1].operations.contains(&"Mike"));
        assert!(ngm.perimeter[1].operations.contains(&"Fiberline"));

        // Pre-change 2026Q2 (ends 2026-06-30 < 2026-08-09) still resolves cleanly on E457.
        let q2_2026 = resolve_pair(
            AssetId::Ngm,
            Period {
                year: 2026,
                kind: PeriodKind::Quarter(2),
            },
        )
        .expect("2026Q2 resolves pre-vend-in");
        assert_eq!(q2_2026.perimeter_evidence, "E457");
        assert!(!q2_2026.operations.contains(&"Fourmile"));
    }

    #[test]
    fn test_pv_region_move_is_not_perimeter_change() {
        let q3_2025 = Period {
            year: 2025,
            kind: PeriodKind::Quarter(3),
        };
        let q4_2025 = Period {
            year: 2025,
            kind: PeriodKind::Quarter(4),
        };
        // E461: Barrick moved Pueblo Viejo into North America starting Q4 2025 (BD-332 Scope::Region).
        assert_eq!(
            barrick_pv_reporting_region(q3_2025).unwrap(),
            ("Latin America & Asia Pacific", 1)
        );
        assert_eq!(
            barrick_pv_reporting_region(q4_2025).unwrap(),
            ("North America", 2)
        );
        assert_ne!(
            barrick_pv_reporting_scope(q3_2025).unwrap(),
            barrick_pv_reporting_scope(q4_2025).unwrap()
        );
        assert!(matches!(
            barrick_pv_reporting_scope(q4_2025).unwrap(),
            Scope::Region { ref map_version } if map_version.contains("North America")
        ));

        // Perimeter and ownership shares remain completely unchanged across the region move.
        let r_q3 = resolve_pair(AssetId::PuebloViejo, q3_2025).expect("PV 2025Q3");
        let r_q4 = resolve_pair(AssetId::PuebloViejo, q4_2025).expect("PV 2025Q4");
        assert_eq!(r_q3.operations, r_q4.operations);
        assert_eq!(r_q3.perimeter_evidence, r_q4.perimeter_evidence);
        assert_eq!(r_q3.reporters, r_q4.reporters);

        let pairs = pair_registry().unwrap();
        let pv = pairs
            .iter()
            .find(|p| p.asset == AssetId::PuebloViejo)
            .unwrap();
        assert_eq!(pv.perimeter.len(), 1);
    }

    #[test]
    fn test_pair_registry_golden_digest() {
        let report = check_pair_registry().expect("canonical pair registry valid");
        assert_eq!(report.assets, 3);
        assert_eq!(report.perimeter_entries, 4);
        assert_eq!(report.unresolved_entries, 2);
        let hex = report.digest.to_hex();
        assert_eq!(
            hex,
            PAIR_REGISTRY_GOLDEN_SHA256,
            "pair_registry golden digest mismatch; log={}",
            report.to_json_log()
        );
        let log = report.to_json_log();
        assert!(log.contains("\"event\":\"pair_registry\""));
        assert!(log.contains("\"assets\":3"));
        assert!(log.contains("\"perimeter_entries\":4"));
        assert!(log.contains("\"unresolved_entries\":2"));
    }

    #[test]
    fn test_period_straddling_perimeter_change_refuses() {
        for kind in [
            PeriodKind::Quarter(3),
            PeriodKind::NineMonths,
            PeriodKind::FullYear,
        ] {
            let err = resolve_pair(AssetId::Ngm, Period { year: 2026, kind })
                .expect_err("2026 straddling period must refuse");
            assert_eq!(err.code, "FMINE-REF-104");
            assert!(
                err.what.contains("ngm_2026_vend_in_effective_date"),
                "refusal must name missing parameter, got: {}",
                err.what
            );
        }
    }

    #[test]
    fn test_unresolved_post_vend_share_refuses_naming_parameter() {
        // 2026Q4 falls wholly after 2026-08-09 -> refuses naming the unresolved perimeter/share parameter.
        let err_peri = resolve_pair(
            AssetId::Ngm,
            Period {
                year: 2026,
                kind: PeriodKind::Quarter(4),
            },
        )
        .expect_err("2026Q4 post-vend-in must refuse");
        assert_eq!(err_peri.code, "FMINE-REF-104");
        assert!(err_peri.what.contains("ngm_2026_vend_in_effective_date"));

        // Even once the effective date is fixed, an unresolved post-vend-in share STILL refuses
        // naming `ngm_post_vend_in_barrick_share`.
        let mut pairs = pair_registry().unwrap();
        let ngm = pairs.iter_mut().find(|p| p.asset == AssetId::Ngm).unwrap();
        ngm.perimeter[1].effective_date_parameter = None;
        let err_share = resolve_pair_in(
            &pairs,
            AssetId::Ngm,
            Period {
                year: 2026,
                kind: PeriodKind::Quarter(4),
            },
        )
        .expect_err("unresolved share must refuse");
        assert_eq!(err_share.code, "FMINE-REF-104");
        assert!(
            err_share.what.contains("ngm_post_vend_in_barrick_share"),
            "refusal must name missing share parameter, got: {}",
            err_share.what
        );
    }

    #[test]
    fn test_share_never_defaults_to_one() {
        // Unprinted basis or Consolidated100 on a JV mirror reporter MUST refuse (never default 100%).
        let mut pairs = pair_registry().unwrap();
        let pv_idx = pairs
            .iter()
            .position(|p| p.asset == AssetId::PuebloViejo)
            .unwrap();
        pairs[pv_idx].reporters[0].basis = OwnershipBasis::Unprinted;
        let err_unprinted = resolve_pair_in(
            &pairs,
            AssetId::PuebloViejo,
            Period {
                year: 2025,
                kind: PeriodKind::FullYear,
            },
        )
        .expect_err("Unprinted basis must refuse");
        assert_eq!(err_unprinted.code, "FMINE-REF-104");

        pairs[pv_idx].reporters[0].basis = OwnershipBasis::Consolidated100;
        let err_100 = resolve_pair_in(
            &pairs,
            AssetId::PuebloViejo,
            Period {
                year: 2025,
                kind: PeriodKind::FullYear,
            },
        )
        .expect_err("Consolidated100 on JV mirror reporter must refuse");
        assert_eq!(err_100.code, "FMINE-REF-104");

        // Unknown asset and out-of-range quarter refuse cleanly with FMINE-REF-107 (never panic).
        assert_eq!(
            AssetId::parse("mystery_mine").unwrap_err().code,
            "FMINE-REF-107"
        );
        let bad_q = Period {
            year: 2025,
            kind: PeriodKind::Quarter(0),
        };
        assert_eq!(
            resolve_pair(AssetId::Ngm, bad_q).unwrap_err().code,
            "FMINE-REF-107"
        );
        assert_eq!(period_date_bounds(bad_q).unwrap_err().code, "FMINE-REF-107");
        assert_eq!(
            barrick_pv_reporting_scope(bad_q).unwrap_err().code,
            "FMINE-REF-107"
        );

        // Fresh-eyes guards: inverted date spans, unreduced OwnershipBasis, duplicate assets,
        // and single-reporter pairs all refuse instead of silently passing.
        let mut inverted = pair_registry().unwrap();
        inverted[pv_idx].perimeter[0].to = Some(CivilDate {
            year: 2010,
            month: 1,
            day: 1,
        });
        assert_eq!(
            resolve_pair_in(
                &inverted,
                AssetId::PuebloViejo,
                Period {
                    year: 2025,
                    kind: PeriodKind::FullYear,
                }
            )
            .unwrap_err()
            .code,
            "FMINE-REF-109"
        );

        let mut unreduced = pair_registry().unwrap();
        unreduced[pv_idx].reporters[0].basis = OwnershipBasis::Attributable {
            num: 60,
            den: 100,
            source: ShareSource::Registry,
        };
        assert_eq!(
            check_pair_registry_slice(&unreduced).unwrap_err().code,
            "FMINE-REF-109"
        );
        assert_eq!(
            resolve_pair_in(
                &unreduced,
                AssetId::PuebloViejo,
                Period {
                    year: 2025,
                    kind: PeriodKind::FullYear,
                }
            )
            .unwrap_err()
            .code,
            "FMINE-REF-109"
        );

        let mut single_reporter = pair_registry().unwrap();
        single_reporter[pv_idx].reporters.truncate(1);
        assert_eq!(
            check_pair_registry_slice(&single_reporter)
                .unwrap_err()
                .code,
            "FMINE-REF-107"
        );

        let mut dup_asset = pair_registry().unwrap();
        let clone_pv = dup_asset[pv_idx].clone();
        dup_asset.push(clone_pv);
        assert_eq!(
            resolve_pair_in(
                &dup_asset,
                AssetId::PuebloViejo,
                Period {
                    year: 2025,
                    kind: PeriodKind::FullYear,
                }
            )
            .unwrap_err()
            .code,
            "FMINE-REF-107"
        );
    }
}
