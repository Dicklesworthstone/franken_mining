//! DESIGN (BD-061, plan §21.6): convert certified period activity through an explicitly approved account map.
//! Determinism: Exact

use std::collections::BTreeMap;

use fmine_claim::{Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::{Digest32, Encoder, anchor::SourceAnchor, hash::sha256};
use fmine_evidence::{
    EpistemicStatus, EvidenceClass, KnowledgeState, KuKind, Refusal, RefusalCode,
};
use fmine_metrics::definitions::claims::{self, CostInput, CostReceipt, CostValue};
use fmine_registry::metrics::MetricRegistry;
use fmine_units::{Currency, Money};

use crate::client::CertifiedActivity;
use crate::merkle_fold::PostingSide;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountCostTreatment<'a> {
    Exclude,
    Map {
        item: &'a str,
        positive_side: PostingSide,
    },
}

/// The controller supplies a treatment for each account that appears in the period report.
/// The book and fiscal period are native FA identifiers. The metric Rule binds the calendar,
/// subject, ownership and metric definition separately.
#[derive(Debug)]
pub struct AccountCostMap<'a> {
    native_book: [u8; 16],
    fiscal_period: &'a str,
    rules: BTreeMap<&'a str, AccountCostTreatment<'a>>,
}

impl<'a> AccountCostMap<'a> {
    pub fn new(
        native_book: [u8; 16],
        fiscal_period: &'a str,
        accounts: impl IntoIterator<Item = (&'a str, AccountCostTreatment<'a>)>,
    ) -> Result<Self, Refusal> {
        if native_book == [0; 16] || !named(fiscal_period) {
            return Err(refuse(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                "an explicit native book and fiscal period are required",
            ));
        }
        let mut rules = BTreeMap::new();
        for (account, treatment) in accounts {
            if !named(account)
                || matches!(treatment, AccountCostTreatment::Map { item, .. } if !named(item))
                || rules.insert(account, treatment).is_some()
            {
                return Err(refuse(
                    RefusalCode::BasisMismatch105,
                    "invalid account or item name, or duplicate account treatment",
                ));
            }
        }
        Ok(Self {
            native_book,
            fiscal_period,
            rules,
        })
    }

    /// Canonical bytes for independent review. Their SHA-256 pins the exact account treatments,
    /// native book and period, and the selected metric Rule including its declared scope.
    pub fn binding_bytes(&self, rule: &CostInput) -> Vec<u8> {
        let mut encoded = Encoder::new_frame(*b"ACMP", 1);
        encoded.put_bytes(&self.native_book);
        encoded.put_str(self.fiscal_period);
        encoded.put_str(&rule.canonical_tag());
        encoded.put_u64(self.rules.len() as u64);
        for (account, treatment) in &self.rules {
            encoded.put_str(account);
            match treatment {
                AccountCostTreatment::Exclude => encoded.put_u8(0),
                AccountCostTreatment::Map {
                    item,
                    positive_side,
                } => {
                    encoded.put_u8(match positive_side {
                        PostingSide::Debit => 1,
                        PostingSide::Credit => 2,
                    });
                    encoded.put_str(item);
                }
            }
        }
        encoded.finish()
    }
}

/// Evaluate the same exact metric used by cost worksheets, using only certified activity for
/// its cost lines. The caller supplies the independently approved map hash, Rule, sold-metal
/// Claim and any co-product allocation. The caller also supplies the activity's wall label.
pub fn evaluate_certified_activity(
    registry: &MetricRegistry,
    activity: &CertifiedActivity<'_>,
    mapping: &AccountCostMap<'_>,
    approved_mapping_sha256: Digest32,
    inputs: &[Claim<CostInput>],
    activity_confidentiality: &Confidentiality,
) -> Result<CostReceipt, Refusal> {
    let actual = activity.scope();
    if actual.native_book != mapping.native_book || actual.period != mapping.fiscal_period {
        return Err(refuse(
            RefusalCode::BasisMismatch105,
            "account map differs from the certified native book or fiscal period",
        ));
    }
    if inputs.iter().any(|input| {
        !matches!(
            input.value.value,
            CostValue::Rule { .. }
                | CostValue::SoldOunces(_)
                | CostValue::SoldPounds(_)
                | CostValue::GoldShare(_)
                | CostValue::CopperShare(_)
        )
    }) {
        return Err(refuse(
            RefusalCode::BasisMismatch105,
            "certified activity supplies the entire cost population",
        ));
    }
    let Some((rule, definition)) = inputs.iter().find_map(|input| {
        if let CostValue::Rule { definition, .. } = &input.value.value {
            Some((&input.value, definition))
        } else {
            None
        }
    }) else {
        return Err(refuse(
            RefusalCode::NoClaimInDomain201,
            "missing metric Rule",
        ));
    };
    if sha256(&mapping.binding_bytes(rule)) != approved_mapping_sha256 {
        return Err(refuse(
            RefusalCode::DigestMismatch505,
            "account map differs from the independently approved binding",
        ));
    }

    let allowed = registry.lines_of(definition);
    let excluded = registry.excluded_of(definition);
    for treatment in mapping.rules.values() {
        if let AccountCostTreatment::Map { item, .. } = treatment
            && !allowed.contains_key(*item)
            && !excluded.contains(*item)
        {
            return Err(refuse(
                RefusalCode::BasisMismatch105,
                format!("account maps to an unregistered cost item {item}"),
            ));
        }
    }

    let activity_sha256 = sha256(activity.response_bytes());
    let activity_uri = format!("fa:activity:{}", actual.certificate);
    let mapping_uri = format!("fmine:cost-account-map:{approved_mapping_sha256}");
    let mut amounts: BTreeMap<&str, (i128, Vec<SourceAnchor>)> = BTreeMap::new();
    let overflow = || {
        refuse(
            RefusalCode::NumericalCertificateFailed207,
            "mapped USD exceeds exact Money",
        )
    };
    for (index, row) in activity.rows().iter().enumerate() {
        let treatment = mapping.rules.get(row.account.as_str()).ok_or_else(|| {
            refuse(
                RefusalCode::BasisMismatch105,
                format!("missing treatment for FA account {}", row.account),
            )
        })?;
        let AccountCostTreatment::Map {
            item,
            positive_side,
        } = treatment
        else {
            continue;
        };
        let cents = match positive_side {
            PostingSide::Debit => row.debit_usd_cents.checked_sub(row.credit_usd_cents),
            PostingSide::Credit => row.credit_usd_cents.checked_sub(row.debit_usd_cents),
        }
        .ok_or_else(overflow)?;
        let (total, anchors) = amounts.entry(item).or_default();
        *total = total.checked_add(cents).ok_or_else(overflow)?;
        anchors.push(SourceAnchor::new(
            &activity_uri,
            activity_sha256.0,
            format!("/data/rows/{index} account {}", row.account),
        ));
    }

    let mut admitted = inputs.to_vec();
    let label = Confidentiality::internal().join(activity_confidentiality);
    for (item, (cents, mut anchors)) in amounts {
        anchors.push(SourceAnchor::new(
            &mapping_uri,
            approved_mapping_sha256.0,
            format!("account treatments for {item}"),
        ));
        let input = CostInput {
            scope: rule.scope.clone(),
            value: CostValue::Line {
                item: item.into(),
                amount: Money::from_minor(
                    Currency::USD,
                    cents.checked_mul(Money::SCALE / 100).ok_or_else(overflow)?,
                ),
            },
        };
        let tag = input.canonical_tag();
        let additivity = input.additivity();
        admitted.push(Claim::new(
            claims::INPUT_METRIC,
            input,
            &tag,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            additivity,
            EvidenceClass::Assumed,
            EpistemicStatus::KnownUnknown(KuKind::Parametric),
            KnowledgeState::Known,
            label.clone(),
            Vec::new(),
            Vec::new(),
            anchors,
        ));
    }
    claims::evaluate(registry, &admitted)
}

fn named(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.chars().any(char::is_control)
}

fn refuse(code: RefusalCode, detail: impl AsRef<str>) -> Refusal {
    Refusal::new(code, format!("FA cost activity: {}", detail.as_ref()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fmine_metrics::definitions::claims::Scope;
    use fmine_metrics::guidance::{Ownership, Period};
    use fmine_units::ExactQty;

    // Invoked after the bridge admits the complete simulated FA subprocess reply.
    pub(crate) fn maps_replayed_activity(activity: &CertifiedActivity<'_>) {
        use AccountCostTreatment::{Exclude, Map};

        let metric = "aisc@wgc-2018";
        let registry = fmine_metrics::definitions::bundled_registry().unwrap();
        let scope = Scope {
            issuer: "synthetic".into(),
            subject: "Mine A".into(),
            period: Period {
                year: 2026,
                first_month: 3,
                last_month: 3,
            },
            ownership: Ownership::Full,
            basis: "USD accrual".into(),
        };
        let input = |value| {
            let input = CostInput {
                scope: scope.clone(),
                value,
            };
            let tag = input.canonical_tag();
            let additivity = input.additivity();
            Claim::new(
                claims::INPUT_METRIC,
                input,
                &tag,
                Representation::Deterministic,
                SpatialSupport::PeriodAggregate,
                additivity,
                EvidenceClass::Assumed,
                EpistemicStatus::KnownUnknown(KuKind::Parametric),
                KnowledgeState::Known,
                Confidentiality::public(),
                vec![],
                vec![],
                vec![SourceAnchor::new(
                    "synthetic-assumptions",
                    [8; 32],
                    "basis input",
                )],
            )
        };
        let basis = [
            input(CostValue::Rule {
                definition: metric.into(),
                definition_tag: claims::definition_tag(&registry, metric).unwrap(),
                complete: true,
            }),
            input(CostValue::SoldOunces(ExactQty::from_integer(100))),
        ];
        let actual = activity.scope();
        let debit = Map {
            item: "on_site_mining_costs",
            positive_side: PostingSide::Debit,
        };
        let rules = [("6100", debit), ("2100", Exclude), ("6101", debit)];
        let map = |rules| AccountCostMap::new(actual.native_book, actual.period, rules).unwrap();
        let approved = map(rules);
        let approved_hash = sha256(&approved.binding_bytes(&basis[0].value));
        assert_eq!(
            approved_hash,
            sha256(&map([rules[2], rules[1], rules[0]]).binding_bytes(&basis[0].value)),
        );
        let calculate = |mapping: &AccountCostMap<'_>, digest, inputs: &[Claim<CostInput>]| {
            evaluate_certified_activity(
                &registry,
                activity,
                mapping,
                digest,
                inputs,
                &Confidentiality::public(),
            )
        };
        let receipt = calculate(&approved, approved_hash, &basis).unwrap();
        assert_eq!(
            receipt.summary().numerator_usd,
            ExactQty::new(150_001, 100).unwrap()
        );
        assert_eq!(
            receipt.summary().usd_per_unit,
            ExactQty::new(150_001, 10_000).unwrap()
        );
        assert_eq!(receipt.summary().contributions.len(), 1);
        assert_eq!(
            receipt.claim().confidentiality(),
            &Confidentiality::internal()
        );
        let activity_sha = sha256(activity.response_bytes()).0;
        let sources: Vec<_> = receipt
            .claim()
            .anchors
            .iter()
            .filter(|a| a.artifact_sha256 == activity_sha)
            .collect();
        assert_eq!(sources.len(), 2);
        assert!(sources.iter().any(|a| a.locator.ends_with("account 6100")));
        assert!(sources.iter().any(|a| a.locator.ends_with("account 6101")));
        assert!(
            receipt
                .claim()
                .anchors
                .iter()
                .any(|a| a.artifact_sha256 == approved_hash.0)
        );

        let changed = map([("6100", Exclude), ("2100", Exclude), ("6101", debit)]);
        assert_eq!(
            calculate(&changed, approved_hash, &basis).unwrap_err().code,
            "FMINE-REF-505"
        );
        let incomplete =
            AccountCostMap::new(actual.native_book, actual.period, [rules[0], rules[2]]).unwrap();
        assert!(
            calculate(
                &incomplete,
                sha256(&incomplete.binding_bytes(&basis[0].value)),
                &basis
            )
            .unwrap_err()
            .what
            .contains("missing treatment for FA account 2100")
        );
        let foreign = AccountCostMap::new([9; 16], actual.period, rules).unwrap();
        assert_eq!(
            calculate(
                &foreign,
                sha256(&foreign.binding_bytes(&basis[0].value)),
                &basis
            )
            .unwrap_err()
            .code,
            "FMINE-REF-105"
        );
        let mixed = [
            basis[0].clone(),
            basis[1].clone(),
            input(CostValue::Line {
                item: "on_site_mining_costs".into(),
                amount: Money::from_minor(Currency::USD, 1),
            }),
        ];
        assert_eq!(
            calculate(&approved, approved_hash, &mixed)
                .unwrap_err()
                .code,
            "FMINE-REF-105"
        );
        assert!(
            AccountCostMap::new(actual.native_book, actual.period, [rules[0], rules[0]]).is_err()
        );
    }
}
