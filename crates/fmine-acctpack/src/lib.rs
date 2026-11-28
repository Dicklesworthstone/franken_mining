//! DESIGN (BD-220, plan §21.5). Dry-tonne moving-average cost and point NRV.
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::{AdditivityClass, Claim, ClaimId, Representation, SpatialSupport, UuTerm};
use fmine_core::{codec::Encoder, hash::blake3_hash};
use fmine_evidence::{EvidenceClass, KnowledgeState, Refusal, RefusalCode};
use fmine_flow::balance::ExtensiveQuantities;
use fmine_metalacct::{AccountClose, Route, StockBasis, StockClass, StockInput, close_stocks};
use fmine_units::{Currency, ExactQty, Money, UnitsError};

pub mod heap;

pub const TERMS_METRIC: &str = "bullion.stock_valuation_terms/1";
pub const OUTPUT_METRIC: &str = "bullion.stock_valuation/1";
const ZERO: ExactQty = ExactQty::from_integer(0);

/// Proceeds basis expressly selected in the named policy revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PriceBasis {
    ExpectedSelling = 1,
    PolicyLongTermStockpile = 2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaleableMetal {
    pub recoverable_kg: ExactQty,
    pub price_per_kg: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NrvTerms {
    pub policy_revision: String,
    pub price_basis: PriceBasis,
    /// Saleable constituents used by the policy. Other elements earn no proceeds here.
    pub metals: BTreeMap<String, SaleableMetal>,
    pub completion_cost: Money,
    pub selling_cost: Money,
}

/// Cost and price terms already expressed on the physical source's ownership
/// basis. Opening costs cover every account. Receipt costs cover each external
/// receipt, including explicitly zero cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValuationTerms {
    pub stock_source: ClaimId,
    pub currency: Currency,
    pub opening_costs: BTreeMap<String, Money>,
    pub receipt_costs: BTreeMap<String, Money>,
    pub nrv_by_account: BTreeMap<String, NrvTerms>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NrvCheck {
    pub policy_revision: String,
    pub price_basis: PriceBasis,
    pub gross_proceeds_minor: ExactQty,
    pub completion_minor: ExactQty,
    pub selling_minor: ExactQty,
    pub nrv_minor: ExactQty,
    /// Signed NRV less carrying cost.
    pub headroom_minor: ExactQty,
    /// Omitted for multiple saleable elements or zero recovery.
    pub cost_minor_per_recoverable_troy_oz: Option<ExactQty>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountValuation {
    pub carrying_minor: ExactQty,
    pub nrv: Option<NrvCheck>,
}

/// Monetary quantities are exact rational counts of the currency's four-decimal
/// Money units. Rounding to a posting precision belongs to the downstream policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockValuation {
    pub site: String,
    pub basis: StockBasis,
    pub start_ns: i64,
    pub end_ns: i64,
    pub currency: Currency,
    pub accounts: BTreeMap<String, AccountValuation>,
    pub closing_cost_minor: ExactQty,
    pub issued_cost_minor: ExactQty,
}

fn exact(enc: &mut Encoder, amount: ExactQty) {
    enc.put_i128(amount.num());
    enc.put_i128(amount.den());
}

fn money(enc: &mut Encoder, amount: Money) {
    enc.put_str(&format!("{:?}", amount.ccy));
    enc.put_i128(amount.minor);
}

impl ValuationTerms {
    pub fn canonical_tag(&self) -> String {
        let mut enc = Encoder::new_frame(*b"SVTR", 1);
        enc.put_str(&self.stock_source.to_string());
        enc.put_str(&format!("{:?}", self.currency));
        for entries in [&self.opening_costs, &self.receipt_costs] {
            enc.put_u64(entries.len() as u64);
            for (key, &value) in entries {
                enc.put_str(key);
                money(&mut enc, value);
            }
        }
        enc.put_u64(self.nrv_by_account.len() as u64);
        for (account, terms) in &self.nrv_by_account {
            enc.put_str(account);
            enc.put_str(&terms.policy_revision);
            enc.put_u8(terms.price_basis as u8);
            enc.put_u64(terms.metals.len() as u64);
            for (element, quote) in &terms.metals {
                enc.put_str(element);
                exact(&mut enc, quote.recoverable_kg);
                money(&mut enc, quote.price_per_kg);
            }
            money(&mut enc, terms.completion_cost);
            money(&mut enc, terms.selling_cost);
        }
        blake3_hash(&enc.finish()).to_hex()
    }
}

fn admit(terms: &Claim<ValuationTerms>, stock: ClaimId) -> Result<(), Refusal> {
    terms.check_id()?;
    if terms.metric_key != TERMS_METRIC || terms.value_tag() != terms.value.canonical_tag() {
        return Err(Refusal::new(
            RefusalCode::FrozenRecordMutation507,
            "valuation terms differ from their bound identity",
        ));
    }
    if terms.value.stock_source != stock || terms.support != SpatialSupport::PeriodAggregate {
        return Err(Refusal::new(
            RefusalCode::SupportMismatch102,
            "valuation terms must bind this physical stock population and period",
        ));
    }
    if terms.additivity != AdditivityClass::NonAdditive {
        return Err(Refusal::new(
            RefusalCode::NonAdditiveAverage103,
            "valuation terms require non-additive period support",
        ));
    }
    if terms.stale || terms.state == KnowledgeState::Stale {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            "stale valuation terms",
        ));
    }
    if terms.calibration_failed {
        return Err(Refusal::new(
            RefusalCode::CalibrationRequired205,
            "valuation terms failed calibration",
        ));
    }
    if terms.representation != Representation::Deterministic
        || !matches!(
            terms.state,
            KnowledgeState::Known | KnowledgeState::Estimated
        )
    {
        return Err(Refusal::new(
            RefusalCode::NotObservable202,
            "requires usable nominal valuation terms",
        ));
    }
    if terms.anchors.is_empty()
        || terms.anchors.iter().any(|anchor| {
            anchor.artifact_sha256 == [0; 32]
                || anchor.artifact_path.trim().is_empty()
                || anchor.locator.trim().is_empty()
        })
    {
        return Err(Refusal::new(
            RefusalCode::NoClaimInDomain201,
            "costs, policy and rate terms require source anchors",
        ));
    }
    Ok(())
}

fn arithmetic(error: UnitsError) -> Refusal {
    Refusal::new(
        RefusalCode::NumericalCertificateFailed207,
        error.to_string(),
    )
}

fn in_currency(amount: Money, currency: Currency) -> Result<ExactQty, Refusal> {
    if amount.ccy != currency {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            "stock valuation cannot mix currencies",
        ));
    }
    if amount.minor < 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "cost and price inputs must be nonnegative",
        ));
    }
    Ok(ExactQty::from_integer(amount.minor))
}

struct CostPool {
    stock: ExtensiveQuantities,
    minor: ExactQty,
}

impl CostPool {
    fn deposit(
        &mut self,
        quantity: &ExtensiveQuantities,
        minor: ExactQty,
        context: &str,
    ) -> Result<(), Refusal> {
        if quantity.dry_mass == ZERO && minor != ZERO {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                format!("{context} has nonzero cost without a dry-tonne allocation basis"),
            ));
        }
        let after = self
            .stock
            .checked_add(quantity)
            .map_err(|error| error.to_refusal())?;
        require_dry_driver(&after, context)?;
        self.stock = after;
        self.minor = self.minor.checked_add(minor).map_err(arithmetic)?;
        Ok(())
    }

    fn withdraw(
        &mut self,
        quantity: &ExtensiveQuantities,
        context: &str,
    ) -> Result<ExactQty, Refusal> {
        // Physical replay already checked the withdrawal against this account.
        let after = self
            .stock
            .checked_sub(quantity)
            .map_err(|error| error.to_refusal())?;
        require_dry_driver(&after, context)?;
        let cost = if quantity.dry_mass == ZERO {
            ZERO
        } else {
            let fraction = quantity
                .dry_mass
                .checked_div(self.stock.dry_mass)
                .map_err(arithmetic)?;
            self.minor.checked_mul(fraction).map_err(arithmetic)?
        };
        self.stock = after;
        self.minor = self.minor.checked_sub(cost).map_err(arithmetic)?;
        Ok(cost)
    }
}

fn check_nrv(
    terms: &NrvTerms,
    stock: &AccountClose,
    carrying: ExactQty,
    currency: Currency,
) -> Result<NrvCheck, Refusal> {
    if terms.policy_revision.is_empty()
        || terms.policy_revision.trim() != terms.policy_revision
        || terms.policy_revision.chars().any(char::is_control)
        || terms.metals.is_empty()
    {
        return Err(Refusal::new(
            RefusalCode::NotObservable202,
            "NRV requires a policy revision and saleable metal terms",
        ));
    }
    if terms.price_basis == PriceBasis::PolicyLongTermStockpile
        && stock.class != StockClass::Stockpile
    {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            "long-term price is restricted to declared stockpiles",
        ));
    }
    let mut gross = ZERO;
    for (element, quote) in &terms.metals {
        let contained = stock.closing.elements.get(element).ok_or_else(|| {
            Refusal::new(
                RefusalCode::SupportMismatch102,
                format!("NRV element {element} is absent from physical stock"),
            )
        })?;
        if quote.recoverable_kg.signum() < 0
            || quote
                .recoverable_kg
                .checked_cmp(*contained)
                .map_err(arithmetic)?
                .is_gt()
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("recoverable {element} exceeds its physical domain"),
            ));
        }
        let price = in_currency(quote.price_per_kg, currency)?;
        gross = price
            .checked_mul(quote.recoverable_kg)
            .and_then(|part| gross.checked_add(part))
            .map_err(arithmetic)?;
    }
    let completion = in_currency(terms.completion_cost, currency)?;
    let selling = in_currency(terms.selling_cost, currency)?;
    let nrv = gross
        .checked_sub(completion)
        .and_then(|net| net.checked_sub(selling))
        .map_err(arithmetic)?;
    let headroom = nrv.checked_sub(carrying).map_err(arithmetic)?;
    let cost_per_ounce = match terms.metals.values().next() {
        Some(quote) if terms.metals.len() == 1 && quote.recoverable_kg != ZERO => {
            let ounces = quote
                .recoverable_kg
                .checked_mul(ExactQty::from_integer(1_000))
                .and_then(ExactQty::grams_to_troy_oz)
                .map_err(arithmetic)?;
            Some(carrying.checked_div(ounces).map_err(arithmetic)?)
        }
        _ => None,
    };
    Ok(NrvCheck {
        policy_revision: terms.policy_revision.clone(),
        price_basis: terms.price_basis,
        gross_proceeds_minor: gross,
        completion_minor: completion,
        selling_minor: selling,
        nrv_minor: nrv,
        headroom_minor: headroom,
        cost_minor_per_recoverable_troy_oz: cost_per_ounce,
    })
}

fn require_dry_driver(quantity: &ExtensiveQuantities, context: &str) -> Result<(), Refusal> {
    if quantity.dry_mass == ZERO && quantity.elements.values().any(|metal| *metal != ZERO) {
        return Err(Refusal::new(
            RefusalCode::NotObservable202,
            format!("{context} needs a cost driver for metal without dry tonnes"),
        ));
    }
    Ok(())
}

fn merge_uu(left: &[UuTerm], right: &[UuTerm]) -> Result<Vec<UuTerm>, Refusal> {
    let mut uu = BTreeMap::new();
    for term in left.iter().chain(right) {
        if let Some(previous) = uu.insert(&term.scenario_id, term)
            && previous != term
        {
            return Err(Refusal::new(
                RefusalCode::UnbudgetedUnknowns204,
                "conflicting unknown-unknown metadata",
            ));
        }
    }
    Ok(uu.into_values().cloned().collect())
}

fn pool<'a>(
    pools: &'a mut BTreeMap<String, CostPool>,
    account: &str,
) -> Result<&'a mut CostPool, Refusal> {
    pools.get_mut(account).ok_or_else(|| {
        Refusal::new(
            RefusalCode::SupportMismatch102,
            format!("missing cost pool for {account}"),
        )
    })
}

/// Recompute the physical close before applying the agreed dry-tonne costing policy.
/// The result carries exact economics and makes no posting or accounting decision.
pub fn value_stocks(
    stock: &Claim<StockInput>,
    terms: &Claim<ValuationTerms>,
) -> Result<Claim<StockValuation>, Refusal> {
    let physical = close_stocks(stock)?;
    admit(terms, stock.claim_id)?;
    let value = &terms.value;
    let currency = value.currency;
    let receipts: BTreeSet<_> = stock
        .value
        .movements
        .iter()
        .filter(|movement| matches!(movement.route, Route::Receipt { .. }))
        .map(|movement| &movement.id)
        .collect();
    if !value.opening_costs.keys().eq(stock.value.openings.keys())
        || !value.receipt_costs.keys().eq(receipts)
        || !value
            .nrv_by_account
            .keys()
            .all(|key| physical.value.accounts.contains_key(key))
    {
        return Err(Refusal::new(
            RefusalCode::NotObservable202,
            "require complete costs and declared accounts for the supplied NRV terms",
        ));
    }
    let mut pools = BTreeMap::new();
    for (id, opening) in &stock.value.openings {
        let mut cost_pool = CostPool {
            stock: ExtensiveQuantities::zero(),
            minor: ZERO,
        };
        cost_pool.deposit(
            &opening.quantity,
            in_currency(value.opening_costs[id], currency)?,
            id,
        )?;
        pools.insert(id.clone(), cost_pool);
    }
    let mut issued = ZERO;
    for step in &stock.value.movements {
        require_dry_driver(&step.quantity, &step.id)?;
        match &step.route {
            Route::Receipt { into, .. } => {
                pool(&mut pools, into)?.deposit(
                    &step.quantity,
                    in_currency(value.receipt_costs[&step.id], currency)?,
                    &step.id,
                )?;
            }
            Route::Transfer { from, into } => {
                let amount = pool(&mut pools, from)?.withdraw(&step.quantity, &step.id)?;
                pool(&mut pools, into)?.deposit(&step.quantity, amount, &step.id)?;
            }
            Route::Issue { from, .. } => {
                let cost = pool(&mut pools, from)?.withdraw(&step.quantity, &step.id)?;
                issued = issued.checked_add(cost).map_err(arithmetic)?;
            }
        }
    }
    let mut accounts = BTreeMap::new();
    let mut closing = ZERO;
    let mut enc = Encoder::new_frame(*b"SVCL", 1);
    enc.put_str(&physical.claim_id.to_string());
    enc.put_str(&terms.claim_id.to_string());
    for (key, cost) in pools {
        let nrv = value
            .nrv_by_account
            .get(&key)
            .map(|policy| check_nrv(policy, &physical.value.accounts[&key], cost.minor, currency))
            .transpose()?;
        closing = closing.checked_add(cost.minor).map_err(arithmetic)?;
        enc.put_str(&key);
        exact(&mut enc, cost.minor);
        if let Some(check) = &nrv {
            exact(&mut enc, check.nrv_minor);
        }
        accounts.insert(
            key,
            AccountValuation {
                carrying_minor: cost.minor,
                nrv,
            },
        );
    }
    exact(&mut enc, issued);
    let result = StockValuation {
        site: physical.value.site.clone(),
        basis: physical.value.basis,
        start_ns: physical.value.start_ns,
        end_ns: physical.value.end_ns,
        currency,
        accounts,
        closing_cost_minor: closing,
        issued_cost_minor: issued,
    };
    Ok(Claim::new(
        OUTPUT_METRIC,
        result,
        &blake3_hash(&enc.finish()).to_hex(),
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        physical
            .evidence
            .meet(terms.evidence)
            .meet(EvidenceClass::Derived),
        physical.epistemic.and(terms.epistemic),
        physical
            .state
            .and(terms.state)
            .and(KnowledgeState::Estimated),
        physical.confidentiality().join(terms.confidentiality()),
        merge_uu(&stock.uu_terms, &terms.uu_terms)?,
        vec![stock.claim_id, terms.claim_id],
        stock
            .anchors
            .iter()
            .chain(&terms.anchors)
            .cloned()
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_claim::Confidentiality;
    use fmine_core::{anchor::SourceAnchor, hash::sha256};
    use fmine_evidence::EpistemicStatus;
    use fmine_metalacct::{AccountOpening, Movement};

    fn qty(decimal: &str) -> ExactQty {
        ExactQty::from_decimal_str(decimal).unwrap()
    }

    fn usd(major: i128) -> Money {
        Money::from_major(Currency::USD, major)
    }

    fn volume(tonnes: &str, au: &str) -> ExtensiveQuantities {
        ExtensiveQuantities::new(qty(tonnes), ZERO, BTreeMap::from([("Au".into(), qty(au))]))
            .unwrap()
    }

    fn bound<T>(metric: &str, value: T, tag: &str, label: Confidentiality) -> Claim<T> {
        Claim::new(
            metric,
            value,
            tag,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            AdditivityClass::NonAdditive,
            EvidenceClass::Assumed,
            EpistemicStatus::KnownKnown,
            KnowledgeState::Known,
            label,
            vec![],
            vec![],
            vec![SourceAnchor::new(
                "synthetic-close",
                sha256(tag.as_bytes()).0,
                metric,
            )],
        )
    }

    fn physical() -> Claim<StockInput> {
        let value = StockInput {
            site: "example-site".into(),
            basis: StockBasis::ProjectTotal,
            start_ns: 100,
            end_ns: 200,
            tracked_elements: BTreeSet::from(["Au".into()]),
            openings: BTreeMap::from([
                (
                    "rom".into(),
                    AccountOpening {
                        class: StockClass::RunOfMine,
                        quantity: volume("100", "4"),
                    },
                ),
                (
                    "pile".into(),
                    AccountOpening {
                        class: StockClass::Stockpile,
                        quantity: volume("50", "3"),
                    },
                ),
            ]),
            movements: vec![
                Movement {
                    id: "receive".into(),
                    at_ns: 100,
                    route: Route::Receipt {
                        source: "pit".into(),
                        into: "rom".into(),
                    },
                    quantity: volume("50", "2"),
                },
                Movement {
                    id: "stack".into(),
                    at_ns: 110,
                    route: Route::Transfer {
                        from: "rom".into(),
                        into: "pile".into(),
                    },
                    quantity: volume("30", "1.5"),
                },
                Movement {
                    id: "draw".into(),
                    at_ns: 180,
                    route: Route::Issue {
                        from: "pile".into(),
                        destination: "mill".into(),
                    },
                    quantity: volume("20", "0.5"),
                },
            ],
        };
        bind_physical(value)
    }

    fn bind_physical(value: StockInput) -> Claim<StockInput> {
        let tag = value.canonical_tag();
        bound(
            fmine_metalacct::INPUT_METRIC,
            value,
            &tag,
            Confidentiality::public(),
        )
    }

    fn terms(input: &Claim<StockInput>) -> ValuationTerms {
        ValuationTerms {
            stock_source: input.claim_id,
            currency: Currency::USD,
            opening_costs: BTreeMap::from([("rom".into(), usd(1_000)), ("pile".into(), usd(900))]),
            receipt_costs: BTreeMap::from([("receive".into(), usd(1_100))]),
            nrv_by_account: BTreeMap::from([(
                "pile".into(),
                NrvTerms {
                    policy_revision: "stockpiles-v3".into(),
                    price_basis: PriceBasis::PolicyLongTermStockpile,
                    metals: BTreeMap::from([(
                        "Au".into(),
                        SaleableMetal {
                            recoverable_kg: qty("2"),
                            price_per_kg: usd(550),
                        },
                    )]),
                    completion_cost: usd(180),
                    selling_cost: usd(30),
                },
            )]),
        }
    }

    fn term_claim(value: ValuationTerms) -> Claim<ValuationTerms> {
        let tag = value.canonical_tag();
        bound(TERMS_METRIC, value, &tag, Confidentiality::internal())
    }

    #[test]
    fn test_moving_average_stockpile_valuation_and_nrv_known_answer() {
        let stock = physical();
        let terms = term_claim(terms(&stock));
        let calculated = value_stocks(&stock, &terms).unwrap();
        let output = &calculated.value;
        // ROM: 150 t cost USD 2,100. The 30 t transfer carries USD 420.
        // Pile: 80 t cost USD 1,320. The 20 t draw carries USD 330.
        assert_eq!(output.accounts["rom"].carrying_minor, qty("16800000"));
        assert_eq!(output.accounts["pile"].carrying_minor, qty("9900000"));
        assert_eq!(output.issued_cost_minor, qty("3300000"));
        assert_eq!(output.closing_cost_minor, qty("26700000"));
        let nrv = output.accounts["pile"].nrv.as_ref().unwrap();
        // 2 kg at USD 550/kg less USD 180 completion and USD 30 sale costs.
        assert_eq!(nrv.gross_proceeds_minor, qty("11000000"));
        assert_eq!(nrv.nrv_minor, qty("8900000"));
        assert_eq!(nrv.headroom_minor, qty("-1000000"));
        assert_eq!(
            nrv.cost_minor_per_recoverable_troy_oz,
            Some(qty("153962.21016"))
        );
        assert_eq!(calculated.parents, [stock.claim_id, terms.claim_id]);
        assert_eq!(calculated.anchors.len(), 2);
        assert_eq!(calculated.confidentiality(), terms.confidentiality());
        assert_eq!(calculated, value_stocks(&stock, &terms).unwrap());
    }

    #[test]
    fn test_fractional_cost_conservation_and_signed_nrv() {
        let stock = physical();
        let mut value = terms(&stock);
        value.opening_costs.get_mut("pile").unwrap().minor += 1;
        value
            .nrv_by_account
            .get_mut("pile")
            .unwrap()
            .metals
            .get_mut("Au")
            .unwrap()
            .recoverable_kg = ZERO;
        let output = value_stocks(&stock, &term_claim(value)).unwrap().value;
        assert_eq!(output.issued_cost_minor, qty("3300000.25"));
        assert_eq!(output.closing_cost_minor, qty("26700000.75"));
        let nrv = output.accounts["pile"].nrv.as_ref().unwrap();
        assert_eq!(nrv.nrv_minor, qty("-2100000"));
        assert_eq!(nrv.cost_minor_per_recoverable_troy_oz, None);
    }

    #[test]
    fn test_cost_close_runs_before_valuation_quotes_are_available() {
        let stock = physical();
        let mut cost_terms = terms(&stock);
        cost_terms.nrv_by_account.clear();
        let result = value_stocks(&stock, &term_claim(cost_terms)).unwrap().value;
        assert_eq!(result.closing_cost_minor, qty("26700000"));
        assert_eq!(result.issued_cost_minor, qty("3300000"));
        assert!(
            result
                .accounts
                .values()
                .all(|account| account.nrv.is_none())
        );
    }

    #[test]
    fn test_dry_tonne_costing_refuses_metal_without_a_carrier() {
        let mut opening = physical().value;
        opening.movements.clear();
        opening.openings.get_mut("pile").unwrap().quantity.dry_mass = ZERO;
        let opening = bind_physical(opening);
        let mut valuation = terms(&opening);
        valuation.opening_costs.insert("pile".into(), usd(0));
        valuation.receipt_costs.clear();
        assert_eq!(
            value_stocks(&opening, &term_claim(valuation))
                .unwrap_err()
                .code,
            "FMINE-REF-202"
        );

        let mut closing = physical().value;
        closing.movements[2].quantity.dry_mass = qty("80");
        let closing = bind_physical(closing);
        assert_eq!(
            value_stocks(&closing, &term_claim(terms(&closing)))
                .unwrap_err()
                .code,
            "FMINE-REF-202"
        );
    }

    #[test]
    fn test_later_receipt_cannot_hide_an_exhausted_dry_carrier() {
        let mut movements = physical().value;
        movements.movements[2].route = Route::Transfer {
            from: "pile".into(),
            into: "rom".into(),
        };
        movements.movements[2].quantity.dry_mass = qty("80");
        movements.movements.push(Movement {
            id: "refill".into(),
            at_ns: 190,
            route: Route::Receipt {
                source: "pit".into(),
                into: "pile".into(),
            },
            quantity: volume("10", "0.2"),
        });
        let stock = bind_physical(movements);
        assert_eq!(
            close_stocks(&stock).unwrap().value.accounts["pile"]
                .closing
                .dry_mass,
            qty("10")
        );
        let mut valuation = terms(&stock);
        valuation.receipt_costs.insert("refill".into(), usd(250));
        let refusal = value_stocks(&stock, &term_claim(valuation)).unwrap_err();
        assert_eq!(refusal.code, "FMINE-REF-202");
        assert!(refusal.what.contains("draw"));
    }

    #[test]
    fn test_nrv_refuses_missing_costs_fx_and_unsupportable_recovery() {
        let stock = physical();
        let mut value = terms(&stock);
        value.receipt_costs.clear();
        assert_eq!(
            value_stocks(&stock, &term_claim(value)).unwrap_err().code,
            "FMINE-REF-202"
        );

        let mut value = terms(&stock);
        value.receipt_costs.get_mut("receive").unwrap().ccy = Currency::CAD;
        assert_eq!(
            value_stocks(&stock, &term_claim(value)).unwrap_err().code,
            "FMINE-REF-105"
        );

        let mut value = terms(&stock);
        let policy = value.nrv_by_account.remove("pile").unwrap();
        value.nrv_by_account.insert("rom".into(), policy);
        assert_eq!(
            value_stocks(&stock, &term_claim(value)).unwrap_err().code,
            "FMINE-REF-105"
        );

        let mut value = terms(&stock);
        value
            .nrv_by_account
            .get_mut("pile")
            .unwrap()
            .metals
            .get_mut("Au")
            .unwrap()
            .recoverable_kg = qty("4.1");
        assert_eq!(
            value_stocks(&stock, &term_claim(value)).unwrap_err().code,
            "FMINE-REF-109"
        );

        let mut bound = term_claim(terms(&stock));
        bound.value.opening_costs.insert("rom".into(), usd(0));
        assert_eq!(
            value_stocks(&stock, &bound).unwrap_err().code,
            "FMINE-REF-507"
        );
    }
}
