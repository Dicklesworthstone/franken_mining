//! Conditional exact GEO enclosures under an explicitly selected nearest-rounding policy.
//! Determinism: Exact

use std::fmt::Write as _;

use fmine_numerics::exact_feas::{Convention, Interval};

use super::{DeckKey, ExactQty, Metal, ROLES, Refusal, RefusalCode, Report, bad, exact};
use crate::definitions::declared::{join_json, js, qty};

pub const SCHEMA: &str = "fmine.production-geo.filing.v2";
pub const POLICY: &str = "closed_half_step";
pub const INTERPRETATION: &str = "Conditional arithmetic enclosures under the caller-selected closed half-step nearest-rounding policy, not an inferred issuer convention. Distinct printed readings vary independently; physical quantities are shared across decks and each deck shares its gold denominator. Nonnegative production intersects the printed boxes explicitly. Endpoints include all nearest-rounding tie rules. These are not confidence intervals, calibrated forecasts, evidence of source accuracy or disclosure authority.";

const ZERO: ExactQty = ExactQty::from_integer(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperandBounds {
    pub role: String,
    pub printed: Interval,
    pub admitted: Interval,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckBounds {
    pub deck: DeckKey,
    pub total_geo_oz: Interval,
    pub difference_from_reference_oz: Interval,
}

/// Immutable optional enclosure, retaining the original v1 point report without changing its digest.
#[derive(Debug)]
pub struct RoundedReport {
    source: Report,
    operands: Vec<OperandBounds>,
    decks: Vec<DeckBounds>,
    digest: String,
}

fn interval(lo: ExactQty, hi: ExactQty) -> Interval {
    Interval {
        lo,
        hi,
        lo_strict: false,
        hi_strict: false,
    }
}

fn add(a: Interval, b: Interval) -> Result<Interval, Refusal> {
    Ok(interval(
        exact(a.lo.checked_add(b.lo))?,
        exact(a.hi.checked_add(b.hi))?,
    ))
}

fn ratio(price: Interval, gold: Interval) -> Result<Interval, Refusal> {
    Ok(interval(
        exact(price.lo.checked_div(gold.hi))?,
        exact(price.hi.checked_div(gold.lo))?,
    ))
}

// The quantity is nonnegative; a difference of price ratios may have either sign.
fn product(quantity: Interval, coefficient: Interval) -> Result<Interval, Refusal> {
    let low = if coefficient.lo.signum() < 0 {
        quantity.hi
    } else {
        quantity.lo
    };
    let high = if coefficient.hi.signum() < 0 {
        quantity.lo
    } else {
        quantity.hi
    };
    Ok(interval(
        exact(low.checked_mul(coefficient.lo))?,
        exact(high.checked_mul(coefficient.hi))?,
    ))
}

impl Report {
    /// Selects a conditional rounding model explicitly; the original point receipt stays unchanged.
    pub fn with_closed_half_step_rounding(self) -> Result<RoundedReport, Refusal> {
        let mut operands = Vec::with_capacity(self.readings.len());
        for reading in &self.readings {
            let role = ROLES
                .iter()
                .find(|role| reading.accepted.quantity.ends_with(&format!("_{role}")))
                .ok_or_else(|| bad(RefusalCode::NoClaimInDomain201, "missing admitted GEO role"))?;
            let half = exact(
                reading
                    .normalized_step
                    .checked_div(ExactQty::from_integer(2)),
            )?;
            let printed = Convention::Closed
                .interval(reading.normalized_amount, half)
                .map_err(|_| {
                    bad(
                        RefusalCode::NumericalCertificateFailed207,
                        "rounding interval overflow",
                    )
                })?;
            let mut admitted = printed;
            if role.ends_with("_produced") {
                if admitted.lo.signum() < 0 {
                    admitted.lo = ZERO;
                }
            } else if admitted.lo.signum() <= 0 {
                return Err(bad(
                    RefusalCode::OutsidePhysicalDomain109,
                    "rounding price interval must stay positive",
                ));
            }
            operands.push(OperandBounds {
                role: (*role).into(),
                printed,
                admitted,
            });
        }
        operands.sort_by(|a, b| a.role.cmp(&b.role));
        let read = |role: &str| -> Result<Interval, Refusal> {
            operands
                .iter()
                .find(|r| r.role == role)
                .map(|r| r.admitted)
                .ok_or_else(|| {
                    bad(
                        RefusalCode::NoClaimInDomain201,
                        "missing GEO rounding operand",
                    )
                })
        };
        let gold = [
            read("reference_gold_price")?,
            read("comparison_gold_price")?,
        ];
        let mut totals = [interval(ZERO, ZERO); 2];
        let mut delta = interval(ZERO, ZERO);
        for metal in &self.receipt().summary().metals {
            let quantity = read(&format!("{}_produced", metal.name()))?;
            if *metal == Metal::Gold {
                // P_Au/P_Au = 1 in each deck, and the same Q_Au cancels from the difference.
                for total in &mut totals {
                    *total = add(*total, quantity)?;
                }
                continue;
            }
            let prices = [
                read(&format!("reference_{}_price", metal.name()))?,
                read(&format!("comparison_{}_price", metal.name()))?,
            ];
            let ratios = [ratio(prices[0], gold[0])?, ratio(prices[1], gold[1])?];
            for i in 0..2 {
                totals[i] = add(totals[i], product(quantity, ratios[i])?)?;
            }
            let coefficient = interval(
                exact(ratios[1].lo.checked_sub(ratios[0].hi))?,
                exact(ratios[1].hi.checked_sub(ratios[0].lo))?,
            );
            delta = add(delta, product(quantity, coefficient)?)?;
        }
        // All ratio extrema use the same denominator endpoints, so they are jointly attainable.
        let summary = self.receipt().summary();
        let decks = summary
            .decks
            .iter()
            .map(|d| {
                let reference = d.deck.key == summary.reference;
                DeckBounds {
                    deck: d.deck.key.clone(),
                    total_geo_oz: totals[usize::from(!reference)],
                    difference_from_reference_oz: if reference {
                        interval(ZERO, ZERO)
                    } else {
                        delta
                    },
                }
            })
            .collect();
        let mut result = RoundedReport {
            source: self,
            operands,
            decks,
            digest: String::new(),
        };
        let mut enc = fmine_core::Encoder::new_frame(*b"GEOB", 1);
        for text in [
            SCHEMA,
            POLICY,
            INTERPRETATION,
            &result.source.to_json(),
            &result.operands_json(),
            &result.decks_json(),
        ] {
            enc.put_str(text);
        }
        result.digest = fmine_core::blake3_hash(&enc.finish()).to_hex();
        Ok(result)
    }
}

fn interval_json(value: Interval) -> String {
    format!(
        "{{\"lo\":{},\"hi\":{},\"endpoints\":\"closed\"}}",
        js(&qty(value.lo)),
        js(&qty(value.hi))
    )
}

impl RoundedReport {
    #[must_use]
    pub fn source(&self) -> &Report {
        &self.source
    }

    #[must_use]
    pub fn digest(&self) -> &str {
        &self.digest
    }

    #[must_use]
    pub fn operands(&self) -> &[OperandBounds] {
        &self.operands
    }

    #[must_use]
    pub fn decks(&self) -> &[DeckBounds] {
        &self.decks
    }

    fn operands_json(&self) -> String {
        join_json(&self.operands, |r| {
            format!(
                "{{\"role\":{},\"printed_box\":{},\"admitted_box\":{}}}",
                js(&r.role),
                interval_json(r.printed),
                interval_json(r.admitted)
            )
        })
    }

    fn decks_json(&self) -> String {
        join_json(&self.decks, |d| {
            format!(
                "{{\"deck\":{{\"id\":{},\"version\":{}}},\"total_geo_oz\":{},\"difference_from_reference_oz\":{}}}",
                js(&d.deck.id),
                js(&d.deck.version),
                interval_json(d.total_geo_oz),
                interval_json(d.difference_from_reference_oz)
            )
        })
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        format!(
            "{{\"schema\":{},\"digest\":{},\"rounding_policy\":{},\"interpretation\":{},\"filing_report\":{},\"operand_bounds\":[{}],\"deck_bounds\":[{}]}}",
            js(SCHEMA),
            js(&self.digest),
            js(POLICY),
            js(INTERPRETATION),
            self.source.to_json(),
            self.operands_json(),
            self.decks_json()
        )
    }

    #[must_use]
    pub fn to_markdown(&self) -> String {
        let mut out = self.source.to_markdown();
        let _ = writeln!(
            out,
            "\n## Conditional rounding enclosures\n\n{INTERPRETATION}\n\nPolicy: {POLICY}.\n\n| Deck / version | GEO oz | Difference from reference, oz |\n|---|---|---|"
        );
        let clean = |s: &str| {
            s.replace('\\', "\\\\")
                .replace('|', "\\|")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        for d in &self.decks {
            let _ = writeln!(
                out,
                "| {} / {} | [{}, {}] | [{}, {}] |",
                clean(&d.deck.id),
                clean(&d.deck.version),
                qty(d.total_geo_oz.lo),
                qty(d.total_geo_oz.hi),
                qty(d.difference_from_reference_oz.lo),
                qty(d.difference_from_reference_oz.hi)
            );
        }
        out.push_str("\n| Operand | Printed box | Admitted physical box |\n|---|---|---|\n");
        for r in &self.operands {
            let _ = writeln!(
                out,
                "| {} | [{}, {}] | [{}, {}] |",
                r.role,
                qty(r.printed.lo),
                qty(r.printed.hi),
                qty(r.admitted.lo),
                qty(r.admitted.hi)
            );
        }
        let _ = writeln!(out, "\nRounding report digest: {}.", self.digest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_registry::sources::DocumentRow;
    use fmine_registry::transcriptions::{Accepted, Locator, parse_token};

    fn q(n: i128, d: i128) -> ExactQty {
        ExactQty::new(n, d).unwrap()
    }

    fn source(metals: &str, tokens: [&str; 9]) -> Report {
        let document = DocumentRow {
            file: "invented.pdf".into(),
            dir: "synthetic".into(),
            kind: "mda".into(),
            url: "https://example.invalid/invented.pdf".into(),
            url_basis: "synthetic test".into(),
            published_at: "2026-08-01".into(),
            published_at_basis: "FACT: invented release".into(),
            pages: 2,
            bytes: 42,
            sha256: "12".repeat(32),
        };
        let basis = format!(
            "subject=example;ownership=full;basis=reported;population=declared;currency=USD;metals={metals};reference_deck=a;reference_version=1;reference_basis=budget;comparison_deck=b;comparison_version=1;comparison_basis=realized;definition_page=2;definition_table=Definitions;definition_row=GEO;definition_col=Basis"
        );
        let units = [
            "oz", "lb", "oz", "USD/oz", "USD/lb", "USD/oz", "USD/oz", "USD/lb", "USD/oz",
        ];
        let rows: Vec<_> = ROLES
            .iter()
            .zip(tokens)
            .zip(units)
            .filter(|((role, _), _)| {
                ["gold", "copper", "silver"].iter().any(|metal| {
                    role.contains(metal)
                        && (metals.split(',').any(|m| m == *metal)
                            || (*metal == "gold" && role.ends_with("_price")))
                })
            })
            .map(|((role, token), unit)| Accepted {
                locator: Locator {
                    doc: document.file.clone(),
                    page: 1,
                    table: "Data".into(),
                    row: (*role).into(),
                    col: "H1".into(),
                },
                doc_sha256: document.sha256.clone(),
                token: token.into(),
                value: parse_token(token).unwrap(),
                quantity: format!("geo_test_{role}"),
                unit: unit.into(),
                basis: basis.clone(),
                period: "2026H1".into(),
                readers: vec!["reader_a".into(), "reader_b".into()],
            })
            .collect();
        super::super::evaluate(
            "synthetic",
            "geo_test",
            super::super::period("2026H1").unwrap(),
            &document,
            &rows,
        )
        .unwrap()
    }

    fn deck<'a>(report: &'a RoundedReport, id: &str) -> &'a DeckBounds {
        report.decks().iter().find(|d| d.deck.id == id).unwrap()
    }

    #[test]
    fn known_endpoints_preserve_shared_quantity_and_the_original_point_report() {
        let original = source("copper", ["0", "10", "0", "2", "1", "1", "4", "3", "1"]);
        let point_json = original.to_json();
        let point_digest = original.digest().to_owned();
        let report = original.with_closed_half_step_rounding().unwrap();
        assert_eq!(
            deck(&report, "a").total_geo_oz,
            interval(q(19, 10), q(21, 2))
        );
        assert_eq!(
            deck(&report, "b").total_geo_oz,
            interval(q(95, 18), q(21, 2))
        );
        assert_eq!(
            deck(&report, "b").difference_from_reference_oz,
            interval(q(-14, 3), q(42, 5))
        );
        assert_eq!(
            deck(&report, "a").difference_from_reference_oz,
            interval(ZERO, ZERO)
        );
        assert_eq!(report.source().to_json(), point_json);
        assert_eq!(report.source().digest(), point_digest);
        assert_ne!(report.digest(), point_digest);
        assert!(
            report
                .to_json()
                .contains("\"rounding_policy\":\"closed_half_step\"")
        );
        assert!(report.to_markdown().contains("not confidence intervals"));
        assert_eq!(
            report.source().receipt().claim().evidence,
            fmine_evidence::EvidenceClass::Assumed
        );
    }

    #[test]
    fn gold_price_and_shared_gold_production_cancel_exactly() {
        for token in ["1000", "1000.0"] {
            let report = source("gold", [token, "0", "0", "2", "1", "1", "4", "3", "1"])
                .with_closed_half_step_rounding()
                .unwrap();
            let half = if token.contains('.') {
                q(1, 20)
            } else {
                q(1, 2)
            };
            let expected = interval(
                q(1000, 1).checked_sub(half).unwrap(),
                q(1000, 1).checked_add(half).unwrap(),
            );
            for d in report.decks() {
                assert_eq!(d.total_geo_oz, expected);
                assert_eq!(d.difference_from_reference_oz, interval(ZERO, ZERO));
            }
        }
    }

    #[test]
    fn mixed_signed_ratio_bounds_contain_all_512_independent_box_corners() {
        let report = source(
            "gold,copper,silver",
            [
                "1000", "10", "20", "10.0", "1.0", "3.0", "10.0", "3.0", "1.0",
            ],
        )
        .with_closed_half_step_rounding()
        .unwrap();
        assert_eq!(
            deck(&report, "b").difference_from_reference_oz,
            interval(q(-102400, 39999), q(-57600, 39999))
        );
        let centers = [1000, 10, 20, 10, 1, 3, 10, 3, 1];
        for mask in 0..512 {
            // Independent direct evaluation of each source-box vertex, not interval arithmetic.
            let x: [ExactQty; 9] = std::array::from_fn(|i| {
                let half = q(
                    if mask & (1 << i) == 0 { -1 } else { 1 },
                    if i < 3 { 2 } else { 20 },
                );
                q(centers[i], 1).checked_add(half).unwrap()
            });
            let total = |i: usize| {
                x[0].checked_add(
                    x[1].checked_mul(x[i + 1])
                        .unwrap()
                        .checked_add(x[2].checked_mul(x[i + 2]).unwrap())
                        .unwrap()
                        .checked_div(x[i])
                        .unwrap(),
                )
                .unwrap()
            };
            let (a, b) = (total(3), total(6));
            assert!(deck(&report, "a").total_geo_oz.contains(a).unwrap());
            assert!(deck(&report, "b").total_geo_oz.contains(b).unwrap());
            assert!(
                deck(&report, "b")
                    .difference_from_reference_oz
                    .contains(b.checked_sub(a).unwrap())
                    .unwrap()
            );
        }
    }

    #[test]
    fn zero_keeps_its_printed_box_and_overflow_refuses() {
        let report = source("gold", ["0", "0", "0", "2", "1", "1", "4", "3", "1"])
            .with_closed_half_step_rounding()
            .unwrap();
        let production = report
            .operands()
            .iter()
            .find(|r| r.role == "gold_produced")
            .unwrap();
        assert_eq!(production.printed, interval(q(-1, 2), q(1, 2)));
        assert_eq!(production.admitted, interval(ZERO, q(1, 2)));
        assert_eq!(deck(&report, "a").total_geo_oz, interval(ZERO, q(1, 2)));
        let maximum = i128::MAX.to_string();
        let report = source("gold", [&maximum, "0", "0", "2", "1", "1", "4", "3", "1"]);
        assert_eq!(
            report.with_closed_half_step_rounding().unwrap_err().code,
            "FMINE-REF-207"
        );
    }
}
