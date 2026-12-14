//! Determinism: BitwisePortable
//! DESIGN (bd-bud6). One source-bound NS-10 shift for stock costing and the
//! next production period. No revision or derived number is read from a path.

use fmine_core::{anchor::SourceAnchor, codec::Encoder, hash::sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_flow::{
    balance::{BalanceTolerance, ExtensiveQuantities},
    graph::{FlowGraph, FlowNode, FlowStream, NodeClass, StockpileMixingModel},
};
use fmine_metalacct::{Route, StockBasis, StockClass, StockInput};
use fmine_plant::production::{ProductionInputs, ProductionSupply};
use fmine_recon::stockpile::admission::{
    Allocation, Assessment, Bounds, Channel, Reading, StockpileCut, TwoLots,
};
use fmine_registry::toml_subset::{TomlField, TomlRow, TomlValue};
use fmine_time::{Anchor, QuadTemporalStamp, RecordTime, TimeEvidence, ValidTime};
use fmine_units::{Currency, ExactQty, Money};
use std::collections::BTreeMap;

fn invalid(what: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::UndeclaredUnitBasisOrTz107, what)
}

/// DESIGN. Both worksheet owners consume each declared field exactly once.
pub struct Fields<'a> {
    label: String,
    entries: BTreeMap<&'a str, &'a TomlValue>,
}

impl<'a> Fields<'a> {
    pub fn new(label: String, entries: &'a [TomlField]) -> Self {
        Self {
            label,
            entries: entries
                .iter()
                .map(|field| (field.key.as_str(), &field.value))
                .collect(),
        }
    }

    fn bad_field(&self, key: &str, expected: &str) -> Refusal {
        invalid(format!("{} requires {key} as {expected}", self.label))
    }

    pub fn text(&mut self, key: &str) -> Result<&'a str, Refusal> {
        match self.entries.remove(key) {
            Some(TomlValue::Str(text))
                if !text.is_empty()
                    && text.trim() == text
                    && !text.chars().any(char::is_control) =>
            {
                Ok(text)
            }
            _ => Err(self.bad_field(key, "a nonblank quoted string")),
        }
    }

    pub fn instant(&mut self, key: &str) -> Result<i64, Refusal> {
        match self.entries.remove(key) {
            Some(TomlValue::Int(ns)) => Ok(*ns),
            _ => Err(self.bad_field(key, "an integer UTC Unix nanosecond")),
        }
    }

    pub fn quantity(&mut self, key: &str) -> Result<ExactQty, Refusal> {
        ExactQty::from_decimal_str(self.text(key)?)
            .map_err(|_| self.bad_field(key, "an exact decimal"))
    }

    pub fn model_input(&mut self, key: &str, maximum: Option<i128>) -> Result<ExactQty, Refusal> {
        let exact = self.quantity(key)?;
        let projected = exact.to_f64();
        if !projected.is_finite() || exact.signum() < 0 || (exact.signum() != 0 && projected == 0.0)
        {
            return Err(self.bad_field(key, "a representable model parameter"));
        }
        if let Some(maximum) = maximum {
            let order = exact
                .checked_cmp(ExactQty::from_integer(maximum))
                .map_err(|_| self.bad_field(key, "a model parameter within numeric range"))?;
            if order.is_gt() {
                return Err(
                    self.bad_field(key, "a model parameter inside its exact physical bounds")
                );
            }
        }
        Ok(exact)
    }

    pub fn money(&mut self, key: &str) -> Result<Money, Refusal> {
        let minor = self
            .quantity(key)?
            .checked_mul(ExactQty::from_integer(Money::SCALE))
            .map_err(|_| self.bad_field(key, "a representable USD amount"))?;
        if minor.den() != 1 || minor.signum() < 0 {
            return Err(self.bad_field(key, "nonnegative USD in exact 0.0001 units"));
        }
        Ok(Money::from_minor(Currency::USD, minor.num()))
    }

    pub fn masses(&mut self, element: &str) -> Result<ExtensiveQuantities, Refusal> {
        ExtensiveQuantities::new(
            self.quantity("dry_t")?,
            self.quantity("water_t")?,
            BTreeMap::from([(element.into(), self.quantity("contained_kg")?)]),
        )
        .map_err(|error| error.to_refusal())
    }

    pub fn finish(self) -> Result<(), Refusal> {
        if let Some(key) = self.entries.keys().next() {
            return Err(invalid(format!(
                "{} has unsupported field {key}",
                self.label
            )));
        }
        Ok(())
    }
}

/// DESIGN. Content addresses of canonical section values survive an append
/// or use in another worksheet. The container has its own whole-file SHA-256.
fn anchor(row: &TomlRow, id: &str) -> SourceAnchor {
    let mut enc = Encoder::new_frame(*b"SPRW", 1);
    enc.put_str(&row.table);
    for field in &row.fields {
        enc.put_str(&field.key);
        match &field.value {
            TomlValue::Str(s) => {
                enc.put_u8(0);
                enc.put_str(s);
            }
            TomlValue::Int(n) => {
                enc.put_u8(1);
                enc.put_i64(*n);
            }
        }
    }
    SourceAnchor::new("embedded/stockpile/v1", sha256(&enc.finish()).0, id)
}

fn history(rows: &[TomlRow]) -> Result<Vec<Reading>, Refusal> {
    let mut sources = BTreeMap::new();
    let mut history = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if row.table != "reading" {
            return Err(invalid("expected only reading rows after stockpile"));
        }
        let mut f = Fields::new(format!("reading line {}", row.line), &row.fields);
        let id = f.text("id")?;
        let source = anchor(row, id);
        let supersedes = if row.get("supersedes").is_some() {
            Some(
                sources
                    .get(f.text("supersedes")?)
                    .cloned()
                    .ok_or_else(|| invalid("unknown predecessor"))?,
            )
        } else {
            None
        };
        if sources.insert(id, source.clone()).is_some() {
            return Err(invalid("duplicate reading ID"));
        }
        let channel = match f.text("channel")? {
            "opening" => Channel::OpeningSurvey,
            "closing" => Channel::ClosingSurvey,
            "receipt" => Channel::DispatchReceipt,
            "reclaim" => Channel::DispatchReclaim,
            "belt" => Channel::BeltReclaim,
            _ => return Err(invalid("unknown stockpile channel")),
        };
        let time = ValidTime {
            start_ns: f.instant("from_ns")?,
            end_ns: f.instant("to_ns")?,
        };
        let stamp = QuadTemporalStamp::new(
            time,
            f.instant("collected_ns")?,
            f.instant("available_ns")?,
            RecordTime::new(
                "shift",
                i as u64 + 1,
                f.instant("recorded_ns")?,
                TimeEvidence::OfflineUncertain,
            ),
        )
        .map_err(|e| invalid(e.to_string()))?;
        if history.last().is_some_and(|previous: &Reading| {
            previous.stamp.record_time().wall_ns() > stamp.record_time().wall_ns()
        }) {
            return Err(invalid(
                "shift history must be in nondecreasing record time",
            ));
        }
        history.push(Reading {
            channel,
            source,
            supersedes,
            stamp,
            boundary: f.text("boundary")?.into(),
            site: f.text("site")?.into(),
            roots: f.text("roots")?.split(',').map(String::from).collect(),
            wet_tonnes: f.quantity("wet_t")?,
            moisture_fraction: row
                .get("moisture")
                .map(|_| f.quantity("moisture"))
                .transpose()?,
            dry_error_tonnes: f.quantity("error_dry_t")?,
        });
        f.finish()?;
    }
    Ok(history)
}

#[derive(Debug)]
pub struct Shift {
    pub decision_ns: i64,
    assessment: Assessment,
    bounds: Bounds,
    lots: TwoLots,
    site: String,
    pile: String,
    element: String,
    period: ValidTime,
}

fn mismatch(message: &str) -> Refusal {
    Refusal::new(RefusalCode::SupportMismatch102, message)
}

fn shift_graph(pile: &str, element: &str) -> Result<FlowGraph, fmine_flow::FlowError> {
    FlowGraph::build(
        [
            FlowNode::new("haul", "haul", NodeClass::Transport, false, None)?,
            FlowNode::new(
                pile,
                pile,
                NodeClass::StockpileOrPad,
                true,
                Some(StockpileMixingModel::Layered),
            )?,
            FlowNode::new("mill", "mill", NodeClass::PlantUnit, false, None)?,
        ],
        [
            FlowStream::new("receipt", "haul", pile, true, [element])?,
            FlowStream::new("reclaim", pile, "mill", true, [element])?,
        ],
    )
}

impl Shift {
    fn read(rows: &[TomlRow], fix_posted_flows: bool) -> Result<Self, Refusal> {
        let [header, rest @ ..] = rows else {
            return Err(invalid("missing stockpile evidence"));
        };
        if header.table != "stockpile" || rest.len() > 256 {
            return Err(invalid(
                "require stockpile followed by at most 256 readings",
            ));
        }
        let mut f = Fields::new("stockpile".into(), &header.fields);
        let site = f.text("site")?;
        let pile = f.text("pile")?;
        let element = f.text("element")?;
        let period = ValidTime {
            start_ns: f.instant("from_ns")?,
            end_ns: f.instant("to_ns")?,
        };
        let decision_ns = f.instant("decision_ns")?;
        let tolerance = BalanceTolerance {
            dry_mass: f.quantity("tolerance_dry_t")?,
            ..BalanceTolerance::exact_zero()
        };
        let lots = TwoLots {
            source: anchor(header, "lots"),
            receipt_ns: f.instant("receipt_ns")?,
            reclaim_ns: f.instant("reclaim_ns")?,
            opening_g_per_t: f.quantity("opening_g_per_t")?,
            receipt_g_per_t: f.quantity("receipt_g_per_t")?,
            cutoff_g_per_t: f.quantity("cutoff_g_per_t")?,
            max_dispatch_offset_t: f.quantity("max_dispatch_offset_t")?,
        };
        let registration = anchor(header, f.text("policy")?);
        f.finish()?;
        let graph = shift_graph(pile, element).map_err(|e| e.to_refusal())?;
        let records = history(rest)?;
        let seq = records.partition_point(|r| r.stamp.record_time().wall_ns() <= decision_ns);
        let mark = Anchor::new([("shift", seq as u64)]).map_err(|e| invalid(e.to_string()))?;
        let assessment = StockpileCut {
            site,
            pile,
            period,
            tolerance: &tolerance,
            registration: &registration,
            lots: &lots,
        }
        .reconcile(&graph, &records, &mark, decision_ns)
        .map_err(|e| e.to_refusal())?;
        let bounds = assessment
            .bounds_at_close(fix_posted_flows)
            .map_err(|e| e.to_refusal())?;
        Ok(Self {
            decision_ns,
            assessment,
            bounds,
            lots,
            site: site.into(),
            pile: pile.into(),
            element: element.into(),
            period,
        })
    }

    fn check_close(&self, dry: ExactQty, grams: ExactQty) -> Result<(), Refusal> {
        let [lo, hi] = &self.bounds.contained_grams;
        if self.assessment.closing_dry_tonnes()?.value != dry
            || grams
                .checked_cmp(lo.contained_g)
                .map_err(super::arithmetic)?
                .is_lt()
            || grams
                .checked_cmp(hi.contained_g)
                .map_err(super::arithmetic)?
                .is_gt()
        {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                "dry tonnes and metal do not jointly fit the admitted stockpile",
            ));
        }
        Ok(())
    }

    pub fn for_supply(
        rows: &[TomlRow],
        inputs: &ProductionInputs,
        supply: &ProductionSupply,
    ) -> Result<Self, Refusal> {
        let shift = Self::read(rows, false)?;
        let scope = &inputs.grinding_scope;
        if supply.supply_basis != "NS-10"
            || scope.boundary != shift.site
            || scope.blend != shift.pile
            || inputs.recovery_scope.element != shift.element
            || shift.decision_ns > scope.interval.start_ns
            || inputs.recovery_scope.dry_basis != "total-non-water-dry-matter/v1"
            || inputs.scenarios.len() != supply.scenarios.len()
        {
            return Err(mismatch(
                "NS-10 requires the same site, blend, dry basis and element available by production start",
            ));
        }
        for (scenario, feed) in inputs.scenarios.iter().zip(&supply.scenarios) {
            if scenario.id != feed.id {
                return Err(mismatch("stockpile scenario order"));
            }
            let dry = feed.available_dry_tonnes;
            shift.check_close(
                dry,
                dry.checked_mul(scenario.grade_g_per_dry_t)
                    .map_err(super::arithmetic)?,
            )?;
        }
        Ok(shift)
    }

    pub fn for_stock(rows: &[TomlRow], stock: &StockInput, element: &str) -> Result<Self, Refusal> {
        let shift = Self::read(rows, true)?;
        let opening = stock
            .openings
            .get(&shift.pile)
            .ok_or_else(|| mismatch("missing stockpile account"))?;
        if stock.openings.len() != 1
            || opening.class != StockClass::Stockpile
            || stock.site != shift.site
            || stock.basis != StockBasis::ProjectTotal
            || stock.start_ns != shift.period.start_ns
            || stock.end_ns != shift.period.end_ns
            || element != shift.element
            || stock.movements.len() != 2
        {
            return Err(mismatch(
                "require one project-total stockpile, one receipt and one issue on the same shift",
            ));
        }
        let mut closing = opening.quantity.clone();
        let check = |mass: &ExtensiveQuantities, channel, grade: Option<ExactQty>| {
            let row = shift
                .assessment
                .readings()
                .get(&channel)
                .ok_or_else(|| mismatch("missing reading"))?;
            if mass.dry_mass != row.dry_tonnes().map_err(|e| e.to_refusal())?
                || mass
                    .dry_mass
                    .checked_add(mass.water_mass)
                    .map_err(super::arithmetic)?
                    != row.wet_tonnes
            {
                return Err(mismatch("stock wet or dry mass differs from its reading"));
            }
            if let Some(g) = grade {
                let grams = mass.dry_mass.checked_mul(g).map_err(super::arithmetic)?;
                if mass.elements.get(element).copied()
                    != Some(
                        grams
                            .checked_div(ExactQty::from_integer(1000))
                            .map_err(super::arithmetic)?,
                    )
                {
                    return Err(mismatch("stock metal differs from the cited lot grade"));
                }
            }
            Ok(())
        };
        check(
            &opening.quantity,
            Channel::OpeningSurvey,
            Some(shift.lots.opening_g_per_t),
        )?;
        let mut seen = [false; 2];
        for m in &stock.movements {
            closing = match &m.route {
                Route::Receipt { into, .. }
                    if into == &shift.pile && m.at_ns == shift.lots.receipt_ns =>
                {
                    seen[0] = true;
                    check(
                        &m.quantity,
                        Channel::DispatchReceipt,
                        Some(shift.lots.receipt_g_per_t),
                    )?;
                    closing.checked_add(&m.quantity)
                }
                Route::Issue { from, .. }
                    if from == &shift.pile && m.at_ns == shift.lots.reclaim_ns =>
                {
                    seen[1] = true;
                    check(&m.quantity, Channel::DispatchReclaim, None)?;
                    closing.checked_sub(&m.quantity)
                }
                _ => {
                    return Err(mismatch(
                        "movement outside the stockpile boundary or dated shift",
                    ));
                }
            }
            .map_err(|e| e.to_refusal())?;
        }
        if seen != [true; 2] {
            return Err(mismatch("expected both receipt and reclaim"));
        }
        check(&closing, Channel::ClosingSurvey, None)?;
        let kg = closing
            .elements
            .get(element)
            .ok_or_else(|| mismatch("missing closing metal"))?;
        shift.check_close(
            closing.dry_mass,
            kg.checked_mul(ExactQty::from_integer(1000))
                .map_err(super::arithmetic)?,
        )?;
        Ok(shift)
    }

    pub fn json_field(&self) -> String {
        let r = self.assessment.residuals();
        let q = |v: ExactQty| format!("\"{}/{}\"", v.num(), v.den());
        let witness = |a: Allocation| {
            format!(
                "{{\"retained_t\":[{},{}],\"reclaimed_t\":[{},{}],\"offset_t\":{},\"contained_g\":{},\"margin_g\":{}}}",
                q(a.retained[0]),
                q(a.retained[1]),
                q(a.reclaimed[0]),
                q(a.reclaimed[1]),
                q(a.dispatch_offset_t),
                q(a.contained_g),
                q(a.margin_g)
            )
        };
        let sources = self
            .assessment
            .readings()
            .iter()
            .map(|(channel, row)| {
                format!(
                    "\"{channel:?}\":\"{}\"",
                    fmine_core::Digest32(row.source.artifact_sha256)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let [low, high] = self.bounds.routing_margin;
        format!(
            ",\"stockpile\":{{\"evidence\":\"assumed\",\"ownership\":\"project_total\",\"decision_ns\":\"{}\",\"digest\":\"{}\",\"reading_sha256\":{{{sources}}},\"closing_dry_t\":{},\"tolerance_dry_t\":{},\"dispatch_minus_survey_t\":{},\"belt_minus_survey_t\":{},\"dispatch_minus_belt_reclaim_t\":{},\"routing_ambiguous\":{},\"margin_extrema\":[{},{}]}}",
            self.decision_ns,
            self.assessment.digest(),
            q(low.closing_t),
            q(self.assessment.tolerance()),
            q(r.dispatch_minus_survey),
            q(r.belt_minus_survey),
            q(r.dispatch_minus_belt_reclaim),
            self.bounds.separating_observation().is_some(),
            witness(low),
            witness(high)
        )
    }

    pub fn markdown(&self) -> String {
        let [low, high] = self.bounds.routing_margin;
        let note = self
            .bounds
            .separating_observation()
            .unwrap_or("No strict routing reversal at this cutoff");
        format!(
            "\n\nNS-10 · Assumed project inventory at the admitted close. Contained metal spans {}/{} to {}/{} g. {note}. Evidence '{}'.\n",
            low.contained_g.num(),
            low.contained_g.den(),
            high.contained_g.num(),
            high.contained_g.den(),
            self.assessment.digest()
        )
    }
}
