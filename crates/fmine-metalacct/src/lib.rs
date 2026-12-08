//! DESIGN (BD-219, plan §21). Exact roll-forward of a declared physical inventory book.
//! Determinism: Exact

pub mod shipment_restatement;

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::{AdditivityClass, Claim, Representation, SpatialSupport};
use fmine_core::{codec::Encoder, hash::blake3_hash};
use fmine_evidence::{KnowledgeState, Refusal, RefusalCode};
use fmine_flow::{FlowError, balance::ExtensiveQuantities};
use fmine_units::ExactQty;

pub const INPUT_METRIC: &str = "bullion.metal_stock_inputs/1";
pub const OUTPUT_METRIC: &str = "bullion.metal_stock_close/1";

/// The basis already applied consistently to all quantities in one site book.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StockBasis {
    ProjectTotal,
    Attributable { interest: ExactQty },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StockClass {
    RunOfMine = 1,
    Stockpile = 2,
    Heap = 3,
    Circuit = 4,
    Dore = 5,
    Concentrate = 6,
    Cathode = 7,
    Supplies = 8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountOpening {
    pub class: StockClass,
    pub quantity: ExtensiveQuantities,
}

/// A receipt or issue names a counterparty outside the declared account set.
/// A transfer posts the same physical quantities at both internal endpoints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Receipt { source: String, into: String },
    Transfer { from: String, into: String },
    Issue { from: String, destination: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Movement {
    pub id: String,
    pub at_ns: i64,
    pub route: Route,
    pub quantity: ExtensiveQuantities,
}

/// One declared complete physical close. Dry solids and water are in metric
/// tonnes, and contained elements are in kilograms. The interval is [start,
/// end). Array order is the source's posting order for equal timestamps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockInput {
    pub site: String,
    pub basis: StockBasis,
    pub start_ns: i64,
    pub end_ns: i64,
    /// Complete tracked population. Each quantity supplies every channel, including zero.
    pub tracked_elements: BTreeSet<String>,
    pub openings: BTreeMap<String, AccountOpening>,
    pub movements: Vec<Movement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountClose {
    pub class: StockClass,
    pub opening: ExtensiveQuantities,
    pub closing: ExtensiveQuantities,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockClose {
    pub site: String,
    pub basis: StockBasis,
    pub start_ns: i64,
    pub end_ns: i64,
    pub accounts: BTreeMap<String, AccountClose>,
    pub opening: ExtensiveQuantities,
    pub receipts: ExtensiveQuantities,
    pub issues: ExtensiveQuantities,
    pub closing: ExtensiveQuantities,
}

fn put_exact(enc: &mut Encoder, value: ExactQty) {
    enc.put_i128(value.num());
    enc.put_i128(value.den());
}

fn put_quantity(enc: &mut Encoder, quantity: &ExtensiveQuantities) {
    put_exact(enc, quantity.dry_mass);
    put_exact(enc, quantity.water_mass);
    enc.put_u64(quantity.elements.len() as u64);
    for (element, mass) in &quantity.elements {
        enc.put_str(element);
        put_exact(enc, *mass);
    }
}

impl StockInput {
    /// Bind the complete ordered input and all custody and unit-basis declarations.
    pub fn canonical_tag(&self) -> String {
        let mut enc = Encoder::new_frame(*b"MSBI", 1);
        enc.put_str(&self.site);
        match self.basis {
            StockBasis::ProjectTotal => enc.put_u8(1),
            StockBasis::Attributable { interest } => {
                enc.put_u8(2);
                put_exact(&mut enc, interest);
            }
        }
        enc.put_i64(self.start_ns);
        enc.put_i64(self.end_ns);
        enc.put_u64(self.tracked_elements.len() as u64);
        for element in &self.tracked_elements {
            enc.put_str(element);
        }
        enc.put_u64(self.openings.len() as u64);
        for (id, account) in &self.openings {
            enc.put_str(id);
            enc.put_u8(account.class as u8);
            put_quantity(&mut enc, &account.quantity);
        }
        enc.put_u64(self.movements.len() as u64);
        for movement in &self.movements {
            enc.put_str(&movement.id);
            enc.put_i64(movement.at_ns);
            let (kind, from, to) = match &movement.route {
                Route::Receipt { source, into } => (1, source, into),
                Route::Transfer { from, into } => (2, from, into),
                Route::Issue { from, destination } => (3, from, destination),
            };
            enc.put_u8(kind);
            enc.put_str(from);
            enc.put_str(to);
            put_quantity(&mut enc, &movement.quantity);
        }
        blake3_hash(&enc.finish()).to_hex()
    }
}

fn named(id: &str) -> bool {
    !id.is_empty() && id.trim() == id && !id.chars().any(char::is_control)
}

fn element_symbol(element: &str) -> bool {
    match element.as_bytes() {
        [first] => first.is_ascii_uppercase(),
        [first, second] => first.is_ascii_uppercase() && second.is_ascii_lowercase(),
        _ => false,
    }
}

fn nonnegative(quantity: &ExtensiveQuantities) -> bool {
    quantity.dry_mass.signum() >= 0
        && quantity.water_mass.signum() >= 0
        && quantity.elements.values().all(|mass| mass.signum() >= 0)
}

fn validate_quantity(
    quantity: &ExtensiveQuantities,
    tracked: &BTreeSet<String>,
    context: &str,
) -> Result<(), Refusal> {
    if !quantity.elements.keys().eq(tracked) {
        return Err(Refusal::new(
            RefusalCode::NotObservable202,
            format!("{context} does not report the complete tracked element set"),
        ));
    }
    if !nonnegative(quantity) {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("invalid extensive quantity for {context}"),
        ));
    }
    Ok(())
}

fn arithmetic(error: FlowError) -> Refusal {
    Refusal::new(
        RefusalCode::NumericalCertificateFailed207,
        error.to_string(),
    )
}

fn admit(input: &Claim<StockInput>) -> Result<(), Refusal> {
    input.check_id()?;
    if input.metric_key != INPUT_METRIC || input.value_tag() != input.value.canonical_tag() {
        return Err(Refusal::new(
            RefusalCode::FrozenRecordMutation507,
            "metal book input value or metric differs from its bound identity",
        ));
    }
    if input.support != SpatialSupport::PeriodAggregate {
        return Err(Refusal::new(
            RefusalCode::SupportMismatch102,
            "metal book requires site-period support",
        ));
    }
    if input.additivity != AdditivityClass::NonAdditive {
        return Err(Refusal::new(
            RefusalCode::NonAdditiveAverage103,
            "metal book input is a complete stock-and-flow population",
        ));
    }
    if input.stale || input.state == KnowledgeState::Stale {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            "stale metal book input",
        ));
    }
    if input.calibration_failed {
        return Err(Refusal::new(
            RefusalCode::CalibrationRequired205,
            "metal book input failed calibration",
        ));
    }
    if input.representation != Representation::Deterministic
        || !matches!(
            input.state,
            KnowledgeState::Known | KnowledgeState::Estimated
        )
    {
        return Err(Refusal::new(
            RefusalCode::NotObservable202,
            "metal book requires usable deterministic nominal quantities",
        ));
    }
    if input.anchors.is_empty()
        || input.anchors.iter().any(|anchor| {
            !named(&anchor.artifact_path)
                || !named(&anchor.locator)
                || anchor.artifact_sha256 == [0; 32]
        })
    {
        return Err(Refusal::new(
            RefusalCode::NoClaimInDomain201,
            "movement quantities and completeness require source anchors",
        ));
    }
    Ok(())
}

fn post(
    accounts: &mut BTreeMap<String, AccountClose>,
    account: &str,
    movement: &Movement,
    withdraw: bool,
) -> Result<(), Refusal> {
    let stock = accounts.get_mut(account).ok_or_else(|| {
        Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!(
                "movement {} names undeclared account {account}",
                movement.id
            ),
        )
    })?;
    let next = if withdraw {
        stock.closing.checked_sub(&movement.quantity)
    } else {
        stock.closing.checked_add(&movement.quantity)
    }
    .map_err(arithmetic)?;
    if !nonnegative(&next) {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            format!(
                "movement {} exceeds physical stock in {account}",
                movement.id
            ),
        ));
    }
    stock.closing = next;
    Ok(())
}

/// Replay a site's exact custody movements. Refusals return without changing
/// the input or emitting a partial close.
pub fn close_stocks(input: &Claim<StockInput>) -> Result<Claim<StockClose>, Refusal> {
    admit(input)?;
    let value = &input.value;
    if !named(&value.site)
        || value.start_ns >= value.end_ns
        || value.openings.is_empty()
        || !value
            .tracked_elements
            .iter()
            .all(|element| element_symbol(element))
    {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "metal book requires a site, a nonempty period, declared accounts and canonical element symbols",
        ));
    }
    if let StockBasis::Attributable { interest } = value.basis
        && !(1..=interest.den()).contains(&interest.num())
    {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            "attributable interest must be in (0, 1]",
        ));
    }
    let zero = ExtensiveQuantities {
        elements: value
            .tracked_elements
            .iter()
            .map(|element| (element.clone(), ExactQty::from_integer(0)))
            .collect(),
        ..ExtensiveQuantities::zero()
    };
    let mut accounts = BTreeMap::new();
    let mut opening = zero.clone();
    for (id, account) in &value.openings {
        if !named(id) {
            return Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                "unnamed account",
            ));
        }
        validate_quantity(&account.quantity, &value.tracked_elements, id)?;
        opening = opening.checked_add(&account.quantity).map_err(arithmetic)?;
        accounts.insert(
            id.clone(),
            AccountClose {
                class: account.class,
                opening: account.quantity.clone(),
                closing: account.quantity.clone(),
            },
        );
    }
    let mut receipts = zero.clone();
    let mut issues = zero.clone();
    let mut previous_ns = value.start_ns;
    let mut seen = BTreeSet::new();
    for movement in &value.movements {
        if !named(&movement.id)
            || !seen.insert(&movement.id)
            || movement.at_ns < previous_ns
            || movement.at_ns >= value.end_ns
        {
            return Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                format!(
                    "duplicate, unnamed, out-of-period, or unordered movement {}",
                    movement.id
                ),
            ));
        }
        previous_ns = movement.at_ns;
        validate_quantity(&movement.quantity, &value.tracked_elements, &movement.id)?;
        match &movement.route {
            Route::Receipt { source, into } if named(source) && !accounts.contains_key(source) => {
                post(&mut accounts, into, movement, false)?;
                receipts = receipts
                    .checked_add(&movement.quantity)
                    .map_err(arithmetic)?;
            }
            Route::Transfer { from, into } if from != into => {
                post(&mut accounts, from, movement, true)?;
                post(&mut accounts, into, movement, false)?;
            }
            Route::Issue { from, destination }
                if named(destination) && !accounts.contains_key(destination) =>
            {
                post(&mut accounts, from, movement, true)?;
                issues = issues.checked_add(&movement.quantity).map_err(arithmetic)?;
            }
            _ => {
                return Err(Refusal::new(
                    RefusalCode::UndeclaredUnitBasisOrTz107,
                    format!("invalid route for movement {}", movement.id),
                ));
            }
        }
    }
    let mut enc = Encoder::new_frame(*b"MSBC", 1);
    enc.put_str(&input.claim_id.to_string());
    let mut closing = zero;
    for (id, account) in &accounts {
        enc.put_str(id);
        put_quantity(&mut enc, &account.closing);
        closing = closing.checked_add(&account.closing).map_err(arithmetic)?;
    }
    put_quantity(&mut enc, &receipts);
    put_quantity(&mut enc, &issues);
    let result = StockClose {
        site: value.site.clone(),
        basis: value.basis,
        start_ns: value.start_ns,
        end_ns: value.end_ns,
        accounts,
        opening,
        receipts,
        issues,
        closing,
    };
    Ok(Claim::new(
        OUTPUT_METRIC,
        result,
        &blake3_hash(&enc.finish()).to_hex(),
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        input.evidence.meet(fmine_evidence::EvidenceClass::Derived),
        input.epistemic,
        input.state,
        input.confidentiality().clone(),
        input.uu_terms.clone(),
        vec![input.claim_id],
        input.anchors.clone(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_claim::Confidentiality;
    use fmine_core::anchor::SourceAnchor;
    use fmine_evidence::{EpistemicStatus, EvidenceClass};

    fn qty(text: &str) -> ExactQty {
        ExactQty::from_decimal_str(text).unwrap()
    }

    fn mass(dry: &str, water: &str, au: &str, cu: &str) -> ExtensiveQuantities {
        ExtensiveQuantities::new(
            qty(dry),
            qty(water),
            BTreeMap::from([("Au".into(), qty(au)), ("Cu".into(), qty(cu))]),
        )
        .unwrap()
    }

    fn declared() -> StockInput {
        StockInput {
            site: "example-site".into(),
            start_ns: 100,
            end_ns: 200,
            basis: StockBasis::ProjectTotal,
            tracked_elements: BTreeSet::from(["Au".into(), "Cu".into()]),
            openings: BTreeMap::from([
                (
                    "rom".into(),
                    AccountOpening {
                        class: StockClass::RunOfMine,
                        quantity: mass("120", "6", "1.2", "24"),
                    },
                ),
                (
                    "circuit".into(),
                    AccountOpening {
                        class: StockClass::Circuit,
                        quantity: mass("0", "0", "0", "0"),
                    },
                ),
                (
                    "product".into(),
                    AccountOpening {
                        class: StockClass::Concentrate,
                        quantity: mass("5", "1", "0.15", "1"),
                    },
                ),
            ]),
            movements: vec![
                Movement {
                    id: "mined".into(),
                    at_ns: 100,
                    route: Route::Receipt {
                        source: "pit".into(),
                        into: "rom".into(),
                    },
                    quantity: mass("20", "1", "0.2", "4"),
                },
                Movement {
                    id: "feed".into(),
                    at_ns: 120,
                    route: Route::Transfer {
                        from: "rom".into(),
                        into: "circuit".into(),
                    },
                    quantity: mass("60", "3", "0.6", "12"),
                },
                Movement {
                    id: "produced".into(),
                    at_ns: 120,
                    route: Route::Transfer {
                        from: "circuit".into(),
                        into: "product".into(),
                    },
                    quantity: mass("10", "0.5", "0.5", "9"),
                },
                Movement {
                    id: "dispatched".into(),
                    at_ns: 199,
                    route: Route::Issue {
                        from: "product".into(),
                        destination: "shipment".into(),
                    },
                    quantity: mass("12", "1", "0.6", "8.5"),
                },
            ],
        }
    }

    fn source(value: StockInput) -> Claim<StockInput> {
        let tag = value.canonical_tag();
        Claim::new(
            INPUT_METRIC,
            value,
            &tag,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            AdditivityClass::NonAdditive,
            EvidenceClass::Assumed,
            EpistemicStatus::KnownKnown,
            KnowledgeState::Known,
            Confidentiality::internal(),
            vec![],
            vec![],
            vec![SourceAnchor::new(
                "synthetic-custody-stock",
                fmine_core::hash::sha256(tag.as_bytes()).0,
                "opening stocks and four movements",
            )],
        )
    }

    #[test]
    fn test_exact_multimetal_close_pins_accounts_and_external_flows() {
        let input = source(declared());
        let output = close_stocks(&input).unwrap();
        let close = &output.value;
        assert_eq!(close.accounts["rom"].closing, mass("80", "4", "0.8", "16"));
        assert_eq!(
            close.accounts["circuit"].closing,
            mass("50", "2.5", "0.1", "3")
        );
        assert_eq!(
            close.accounts["product"].closing,
            mass("3", "0.5", "0.05", "1.5")
        );
        assert_eq!(close.opening, mass("125", "7", "1.35", "25"));
        assert_eq!(close.receipts, mass("20", "1", "0.2", "4"));
        assert_eq!(close.issues, mass("12", "1", "0.6", "8.5"));
        assert_eq!(close.closing, mass("133", "7", "0.95", "20.5"));
        assert_eq!(output.parents, [input.claim_id]);
        assert_eq!(output.anchors, input.anchors);
        assert_eq!(output.confidentiality(), input.confidentiality());
        assert_eq!(output.evidence, input.evidence);
        assert_eq!(output, close_stocks(&input).unwrap());
    }

    #[test]
    fn test_incomplete_and_double_posted_stocks_refuse() {
        let mut input = declared();
        input.movements[0].quantity.elements.remove("Cu");
        assert_eq!(
            close_stocks(&source(input)).unwrap_err().code,
            "FMINE-REF-202"
        );

        let mut input = declared();
        input.movements[2].id = input.movements[1].id.clone();
        assert_eq!(
            close_stocks(&source(input)).unwrap_err().code,
            "FMINE-REF-107"
        );

        let mut input = declared();
        input.movements[3].at_ns = input.end_ns;
        assert_eq!(
            close_stocks(&source(input)).unwrap_err().code,
            "FMINE-REF-107"
        );

        let mut input = declared();
        input.openings.remove("product");
        assert_eq!(
            close_stocks(&source(input)).unwrap_err().code,
            "FMINE-REF-107"
        );

        let mut input = declared();
        input.movements.swap(1, 2);
        // The circuit end balance would be positive. Production before feed
        // at the same timestamp still overdraws its opening stock.
        assert_eq!(
            close_stocks(&source(input)).unwrap_err().code,
            "FMINE-REF-101"
        );

        let mut input = declared();
        input.movements[2]
            .quantity
            .elements
            .insert("Au".into(), qty("0.61"));
        assert_eq!(
            close_stocks(&source(input)).unwrap_err().code,
            "FMINE-REF-101"
        );
    }

    #[test]
    fn test_internal_accounts_cannot_masquerade_as_external_counterparties() {
        let mut input = declared();
        input.movements[0].route = Route::Receipt {
            source: "product".into(),
            into: "rom".into(),
        };
        assert_eq!(
            close_stocks(&source(input)).unwrap_err().code,
            "FMINE-REF-107"
        );

        let mut input = declared();
        input.movements[3].route = Route::Issue {
            from: "product".into(),
            destination: "rom".into(),
        };
        assert_eq!(
            close_stocks(&source(input)).unwrap_err().code,
            "FMINE-REF-107"
        );
    }

    #[test]
    fn test_stock_close_checks_bound_payload_basis_and_source_state() {
        let mut input = source(declared());
        input.value.movements[3].quantity.dry_mass = qty("11");
        assert_eq!(close_stocks(&input).unwrap_err().code, "FMINE-REF-507");

        let mut input = declared();
        input.basis = StockBasis::Attributable {
            interest: qty("0.625"),
        };
        let output = close_stocks(&source(input.clone())).unwrap();
        assert_eq!(output.value.basis, input.basis);
        input.basis = StockBasis::Attributable {
            interest: qty("1.01"),
        };
        assert_eq!(
            close_stocks(&source(input)).unwrap_err().code,
            "FMINE-REF-105"
        );

        let mut input = source(declared());
        input.stale = true;
        assert_eq!(close_stocks(&input).unwrap_err().code, "FMINE-REF-502");
    }

    #[test]
    fn test_declared_quiet_period_preserves_zero_channels() {
        let mut input = declared();
        input.movements.clear();
        let output = close_stocks(&source(input)).unwrap();
        let close = &output.value;
        assert_eq!(close.receipts, mass("0", "0", "0", "0"));
        assert_eq!(close.issues, close.receipts);
        assert_eq!(close.opening, close.closing);
    }
}
