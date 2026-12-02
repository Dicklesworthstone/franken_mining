//! DESIGN (BD-290, GB-20): exact recoverable book roll-forward, separate from latent leach estimates.
//! Determinism: Exact

use std::{collections::BTreeMap, marker::PhantomData};

use fmine_claim::{AdditivityClass, Claim, Representation, SpatialSupport};
use fmine_core::{codec::Encoder, hash::blake3_hash};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Contained, ExactQty, Produced, Recoverable};

use super::{Result, arithmetic, invalid, inventory, is_fraction, named, put_exact};
use crate::{cards::CardVersion, reconciliation::Metadata};

pub const INPUT_METRIC: &str = "plant.heap.book_inputs/1";
pub const OUTPUT_METRIC: &str = "plant.heap.book_roll_forward/1";

/// Exact troy ounces of a declared metal stage, with no implicit conversions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TroyOunces<Stage>(ExactQty, PhantomData<Stage>);

impl<Stage> TroyOunces<Stage> {
    pub const fn new(oz_t: ExactQty) -> Self {
        Self(oz_t, PhantomData)
    }

    pub const fn value(&self) -> ExactQty {
        self.0
    }
}

/// Amount credited to the book for one placed parcel or explicitly disclosed
/// aggregate. A card fraction is the evaluated, versioned book assumption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookPlacement {
    ReportedRecoverable(TroyOunces<Recoverable>),
    BookCard {
        contained: TroyOunces<Contained>,
        card: CardVersion,
        r_card: ExactQty,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookPeriod {
    /// Exclusive end of the period starting at the preceding boundary.
    pub end_ns: i64,
    /// Complete population. An empty map declares no placements.
    pub placements: BTreeMap<String, BookPlacement>,
    pub produced: TroyOunces<Produced>,
    pub reported_close: Option<TroyOunces<Recoverable>>,
}

/// Ownership basis already applied to every source amount in the series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookOwnership {
    ProjectTotal,
    Attributable { interest: ExactQty },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeapBookInput {
    pub pad: String,
    pub element: String,
    pub ownership: BookOwnership,
    pub opening_at_ns: i64,
    pub opening: TroyOunces<Recoverable>,
    pub periods: Vec<BookPeriod>,
    /// Explicit tolerance for comparing declared rounded source closes.
    pub comparison_tolerance_oz_t: ExactQty,
}

impl HeapBookInput {
    pub fn canonical_tag(&self) -> String {
        let mut enc = Encoder::new_frame(*b"HPBK", 1);
        enc.put_str(&self.pad);
        enc.put_str(&self.element);
        match self.ownership {
            BookOwnership::ProjectTotal => enc.put_u8(1),
            BookOwnership::Attributable { interest } => {
                enc.put_u8(2);
                put_exact(&mut enc, interest);
            }
        }
        enc.put_i64(self.opening_at_ns);
        put_exact(&mut enc, self.opening.value());
        put_exact(&mut enc, self.comparison_tolerance_oz_t);
        enc.put_u64(self.periods.len() as u64);
        for period in &self.periods {
            enc.put_i64(period.end_ns);
            put_exact(&mut enc, period.produced.value());
            enc.put_u8(u8::from(period.reported_close.is_some()));
            if let Some(reported) = &period.reported_close {
                put_exact(&mut enc, reported.value());
            }
            enc.put_u64(period.placements.len() as u64);
            for (id, placement) in &period.placements {
                enc.put_str(id);
                match placement {
                    BookPlacement::ReportedRecoverable(placed) => {
                        enc.put_u8(1);
                        put_exact(&mut enc, placed.value());
                    }
                    BookPlacement::BookCard {
                        contained,
                        card,
                        r_card,
                    } => {
                        enc.put_u8(2);
                        put_exact(&mut enc, contained.value());
                        enc.put_str(&card.id);
                        enc.put_str(&card.revision);
                        put_exact(&mut enc, *r_card);
                    }
                }
            }
        }
        blake3_hash(&enc.finish()).to_hex()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookComparison {
    pub reported: TroyOunces<Recoverable>,
    pub residual_oz_t: ExactQty,
    pub within_tolerance: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookPeriodBalance {
    pub start_ns: i64,
    pub end_ns: i64,
    pub opening: TroyOunces<Recoverable>,
    pub credited: TroyOunces<Recoverable>,
    pub produced: TroyOunces<Produced>,
    pub closing: TroyOunces<Recoverable>,
    pub comparison: Option<BookComparison>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeapBookBalance {
    pub pad: String,
    pub element: String,
    pub ownership: BookOwnership,
    pub comparison_tolerance_oz_t: ExactQty,
    pub periods: Vec<BookPeriodBalance>,
}

fn credit(id: &str, placement: &BookPlacement) -> Result<ExactQty> {
    if !named(id) {
        return Err(invalid(
            "book placement requires a named parcel or source row",
        ));
    }
    match placement {
        BookPlacement::ReportedRecoverable(recoverable) if recoverable.value().signum() >= 0 => {
            Ok(recoverable.value())
        }
        BookPlacement::BookCard {
            contained,
            card,
            r_card,
        } if contained.value().signum() >= 0
            && named(&card.id)
            && named(&card.revision)
            && is_fraction(*r_card) =>
        {
            contained.value().checked_mul(*r_card).map_err(arithmetic)
        }
        _ => Err(invalid(format!("invalid book recovery for placement {id}"))),
    }
}

/// Apply opening + recoverable placements − production period by period.
/// Reported closes are observations of the computed balance. No observed
/// residual enters a later opening. A computed negative book refuses.
pub fn roll_forward_heap_book(input: &Claim<HeapBookInput>) -> Result<Claim<HeapBookBalance>> {
    let value = &input.value;
    if !named(&value.pad)
        || !named(&value.element)
        || value.periods.is_empty()
        || value.opening.value().signum() < 0
        || value.comparison_tolerance_oz_t.signum() < 0
    {
        return Err(invalid(
            "heap book requires named support, a nonnegative opening and tolerance, and at least one period",
        ));
    }
    inventory::admit_source(
        input,
        INPUT_METRIC,
        &value.canonical_tag(),
        AdditivityClass::NonAdditive,
    )?;
    if let BookOwnership::Attributable { interest } = value.ownership
        && (!is_fraction(interest) || interest.signum() == 0)
    {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            "heap book requires a positive attributable interest of at most 100%",
        ));
    }
    let mut metadata = Metadata::new();
    metadata.include(input)?;
    let mut enc = Encoder::new_frame(*b"HBRC", 1);
    inventory::put_source_envelope(&mut enc, input, 1);

    let tolerance = value.comparison_tolerance_oz_t;
    let lower = tolerance.checked_neg().map_err(arithmetic)?;
    let mut balances = Vec::with_capacity(value.periods.len());
    let (mut start, mut opening) = (value.opening_at_ns, value.opening);
    for period in &value.periods {
        if period.end_ns <= start
            || period.produced.value().signum() < 0
            || period
                .reported_close
                .is_some_and(|qty| qty.value().signum() < 0)
        {
            return Err(invalid(format!(
                "invalid heap book interval starting at {start}"
            )));
        }
        let credited = period.placements.iter().try_fold(
            ExactQty::from_integer(0),
            |total, (id, placement)| {
                total
                    .checked_add(credit(id, placement)?)
                    .map_err(arithmetic)
            },
        )?;
        let closing = opening
            .value()
            .checked_add(credited)
            .and_then(|available| available.checked_sub(period.produced.value()))
            .map_err(arithmetic)?;
        if closing.signum() < 0 {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "heap book closes with negative recoverable metal at {}",
                    period.end_ns
                ),
            ));
        }
        let comparison = if let Some(reported) = period.reported_close {
            let residual = reported.value().checked_sub(closing).map_err(arithmetic)?;
            Some(BookComparison {
                reported,
                residual_oz_t: residual,
                within_tolerance: residual.checked_cmp(lower).map_err(arithmetic)?.is_ge()
                    && residual.checked_cmp(tolerance).map_err(arithmetic)?.is_le(),
            })
        } else {
            None
        };
        put_exact(&mut enc, credited);
        put_exact(&mut enc, closing);
        balances.push(BookPeriodBalance {
            start_ns: start,
            end_ns: period.end_ns,
            opening,
            credited: TroyOunces::new(credited),
            produced: period.produced,
            closing: TroyOunces::new(closing),
            comparison,
        });
        (start, opening) = (period.end_ns, TroyOunces::new(closing));
    }
    let balance = HeapBookBalance {
        pad: value.pad.clone(),
        element: value.element.clone(),
        ownership: value.ownership,
        comparison_tolerance_oz_t: tolerance,
        periods: balances,
    };
    Ok(Claim::new(
        OUTPUT_METRIC,
        balance,
        &blake3_hash(&enc.finish()).to_hex(),
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        metadata.evidence,
        metadata.epistemic,
        metadata.state,
        metadata.confidentiality,
        metadata.uu.into_values().collect(),
        metadata.parents.into_iter().collect(),
        metadata.anchors.into_iter().collect(),
    ))
}

include!("../../../../xtask/testdata/plant_heap_inventory_book_unit_tests.rs");
