//! Determinism: BitwisePortable
//! DESIGN (NS-10). Screen one 100% project stockpile before using its closing
//! survey. Dispatch and belt share the receipt term, so compare the withdrawals
//! directly as well. Neither instrument can correct the other.

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::{anchor::SourceAnchor, codec::Encoder, hash::blake3_hash};
use fmine_evidence::{
    EpistemicStatus, EvidenceClass, KnowledgeState, KuKind, Refusal, RefusalCode,
};
use fmine_flow::{
    balance::BalanceTolerance,
    compensation::InvestigationTrigger,
    graph::{FlowGraph, NodeClass},
};
use fmine_time::{Anchor, QuadTemporalStamp, ValidTime};
use fmine_units::{ExactQty, UnitsError};

use crate::error::ReconError;

mod bounds;
pub use bounds::{Allocation, Bounds, TwoLots};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Channel {
    OpeningSurvey,
    ClosingSurvey,
    DispatchReceipt,
    DispatchReclaim,
    BeltReclaim,
}

/// DESIGN. One source row covers the mass, moisture and absolute dry error
/// bound together. Roots identify original instruments, including upstream
/// feeds behind a copied reading, not the names of the exporting systems.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub channel: Channel,
    pub site: String,
    /// Survey node ID or directed stream ID, according to channel.
    pub boundary: String,
    pub stamp: QuadTemporalStamp,
    pub source: SourceAnchor,
    pub supersedes: Option<SourceAnchor>,
    pub roots: BTreeSet<String>,
    pub wet_tonnes: ExactQty,
    pub moisture_fraction: Option<ExactQty>,
    pub dry_error_tonnes: ExactQty,
}

pub struct StockpileCut<'a> {
    pub site: &'a str,
    pub pile: &'a str,
    pub period: ValidTime,
    pub tolerance: &'a BalanceTolerance,
    pub registration: &'a SourceAnchor,
    pub lots: &'a TwoLots,
}

/// Signed differences in dry metric tonnes. Positive means excess net
/// receipts vs survey, or excess dispatch withdrawals vs belt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Residuals {
    pub dispatch_minus_survey: ExactQty,
    pub belt_minus_survey: ExactQty,
    pub dispatch_minus_belt_reclaim: ExactQty,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Assessment {
    residuals: Residuals,
    tolerance: ExactQty,
    readings: BTreeMap<Channel, Reading>,
    digest: String,
    lots: TwoLots,
    bounds: Option<Bounds>,
    outcome: Result<Claim<ExactQty>, Box<InvestigationTrigger<Residuals>>>,
}

impl Assessment {
    /// DESIGN. An infeasible joint balance has no physical witnesses.
    pub fn bounds(&self) -> Option<&Bounds> {
        self.bounds.as_ref()
    }

    /// DESIGN. Condition the feasible set on the actual dry quantity used.
    /// Costing also fixes opening and both posted movements to their declared
    /// dry readings. The belt remains an independent check in either case.
    pub fn bounds_at_close(&self, fix_posted_flows: bool) -> Result<Bounds, ReconError> {
        self.closing_dry_tonnes()?;
        let mut rows = self.readings.clone();
        let mut lots = self.lots.clone();
        let zero = ExactQty::from_integer(0);
        if fix_posted_flows {
            lots.max_dispatch_offset_t = zero;
        }
        for (channel, row) in &mut rows {
            if *channel == Channel::ClosingSurvey
                || (fix_posted_flows && *channel != Channel::BeltReclaim)
            {
                row.dry_error_tonnes = zero;
            }
        }
        lots.solve(&rows)?
            .ok_or_else(|| ReconError::ConservationGrossError {
                detail: "no feasible allocation at the requested stockpile quantities".into(),
            })
    }

    pub fn state(&self) -> KnowledgeState {
        match &self.outcome {
            Ok(claim) => claim.state,
            Err(_) => KnowledgeState::Conflicted,
        }
    }

    pub fn residuals(&self) -> Residuals {
        self.residuals
    }

    pub fn tolerance(&self) -> ExactQty {
        self.tolerance
    }

    pub fn readings(&self) -> &BTreeMap<Channel, Reading> {
        &self.readings
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub fn investigation(&self) -> Option<&InvestigationTrigger<Residuals>> {
        self.outcome.as_ref().err().map(Box::as_ref)
    }

    /// DESIGN. Only the unchanged closing survey can be used as inventory.
    pub fn closing_dry_tonnes(&self) -> Result<&Claim<ExactQty>, Refusal> {
        self.outcome.as_ref().map_err(|case| {
            Refusal::new(
                RefusalCode::Conservation101,
                format!("conflicted {} {}", case.case_key, case.summary),
            )
        })
    }
}

fn support(detail: &str) -> ReconError {
    ReconError::StockpileDecouplingRefused {
        detail: detail.into(),
    }
}

fn arithmetic(_: UnitsError) -> ReconError {
    ReconError::invalid("stockpile", "dry mass exceeds exact arithmetic range")
}

fn within(delta: ExactQty, tolerance: ExactQty) -> Result<bool, ReconError> {
    let lower = tolerance.checked_neg().map_err(arithmetic)?;
    Ok(!delta.checked_cmp(lower).map_err(arithmetic)?.is_lt()
        && !delta.checked_cmp(tolerance).map_err(arithmetic)?.is_gt())
}

fn named(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && !s.chars().any(char::is_control)
}

fn anchored(a: &SourceAnchor) -> bool {
    named(&a.artifact_path) && named(&a.locator) && a.artifact_sha256 != [0; 32]
}

impl Reading {
    pub fn dry_tonnes(&self) -> Result<ExactQty, ReconError> {
        let moisture =
            self.moisture_fraction
                .ok_or_else(|| ReconError::MissingDefinitionVersion {
                    detail: format!("{:?} has no moisture fraction", self.channel),
                })?;
        if self.wet_tonnes.signum() < 0
            || moisture.signum() < 0
            || moisture.num() >= moisture.den()
            || self.dry_error_tonnes.signum() < 0
        {
            return Err(ReconError::invalid(
                "stockpile",
                "require nonnegative mass and error, moisture in [0,1)",
            ));
        }
        let dry = ExactQty::from_integer(1)
            .checked_sub(moisture)
            .and_then(|fraction| self.wet_tonnes.checked_mul(fraction))
            .map_err(arithmetic)?;
        if self
            .dry_error_tonnes
            .checked_cmp(dry)
            .map_err(arithmetic)?
            .is_gt()
        {
            return Err(ReconError::invalid(
                "dry_error_tonnes",
                "error interval extends below zero",
            ));
        }
        Ok(dry)
    }
}

impl StockpileCut<'_> {
    /// DESIGN. Replaying an earlier anchor or decision cut selects its own
    /// visible prefix. A second visible version must name the previous one.
    pub fn reconcile(
        &self,
        graph: &FlowGraph,
        history: &[Reading],
        anchor: &Anchor,
        decision_ns: i64,
    ) -> Result<Assessment, ReconError> {
        use Channel::*;
        let period = self.period;
        let tolerance = self.tolerance.dry_mass;
        if !named(self.site)
            || !named(self.pile)
            || period.start_ns >= period.end_ns
            || !anchored(self.registration)
            || tolerance.signum() < 0
        {
            return Err(ReconError::invalid(
                "stockpile cut",
                "require site, pile, interval and registered dry tolerance",
            ));
        }
        let (incoming, outgoing) = (
            graph.incoming_streams(self.pile),
            graph.outgoing_streams(self.pile),
        );
        let ([receipt], [reclaim]) = (incoming.as_slice(), outgoing.as_slice()) else {
            return Err(support(
                "require exactly one receipt and one reclaim stream",
            ));
        };
        if !graph
            .node(self.pile)
            .is_some_and(|n| n.class == NodeClass::StockpileOrPad && n.holds_inventory)
        {
            return Err(support("expected a stockpile inventory node"));
        }
        let mut readings = BTreeMap::<Channel, Reading>::new();
        let mut sources = BTreeSet::new();
        for row in history {
            if !row
                .stamp
                .as_of(decision_ns, anchor)
                .map_err(|_| support("unanchored stockpile authority"))?
            {
                continue;
            }
            let (boundary, time) = match row.channel {
                OpeningSurvey => (self.pile, ValidTime::instant(period.start_ns)),
                ClosingSurvey => (self.pile, ValidTime::instant(period.end_ns)),
                DispatchReceipt => (receipt.id.as_str(), period),
                DispatchReclaim | BeltReclaim => (reclaim.id.as_str(), period),
            };
            if row.site != self.site
                || row.boundary != boundary
                || row.stamp.physical_valid_time() != time
                || row.stamp.collection_time() < time.end_ns
            {
                return Err(support(
                    "wrong site, survey cut or directed stream interval",
                ));
            }
            let previous = readings.get(&row.channel);
            if !anchored(&row.source)
                || !sources.insert((row.source.artifact_sha256, &row.source.locator))
                || row.supersedes.as_ref() != previous.map(|r| &r.source)
                || previous.is_some_and(|r| {
                    r.stamp.record_time().commit_order(row.stamp.record_time())
                        != Some(std::cmp::Ordering::Less)
                })
            {
                return Err(support(
                    "require distinct source rows and ordered, explicit supersession",
                ));
            }
            readings.insert(row.channel, row.clone());
        }
        let mut instruments = BTreeMap::new();
        let mut enc = Encoder::new_frame(*b"SPIL", 1);
        enc.put_str(self.site);
        enc.put_str(self.pile);
        enc.put_i64(period.start_ns);
        enc.put_i64(period.end_ns);
        let case_key = format!("INV-STOCK:{}", blake3_hash(&enc.clone().finish()).to_hex());
        enc.put_str(&receipt.from);
        enc.put_str(&reclaim.to);
        enc.put_i128(tolerance.num());
        enc.put_i128(tolerance.den());
        self.lots.bind(period, &mut enc)?;
        let mut anchors = vec![self.registration.clone(), self.lots.source.clone()];
        let mut mass = |channel| {
            let row = readings
                .get(&channel)
                .ok_or_else(|| ReconError::InsufficientRedundancy {
                    context: "stockpile".into(),
                    detail: format!("missing visible {channel:?}"),
                })?;
            let family = match channel {
                OpeningSurvey | ClosingSurvey => "survey",
                DispatchReceipt | DispatchReclaim => "dispatch",
                BeltReclaim => "belt",
            };
            if row.roots.is_empty() || row.roots.iter().any(|r| !named(r)) {
                return Err(ReconError::NonIdentifiable {
                    detail: format!("unknown {family} instrument ancestry"),
                });
            }
            for root in &row.roots {
                if let Some(other) = instruments.insert(root, family)
                    && other != family
                {
                    return Err(ReconError::NonIdentifiable {
                        detail: format!("{other} and {family} share instrument {root}"),
                    });
                }
            }
            let dry = row.dry_tonnes()?;
            anchors.push(row.source.clone());
            if let Some(parent) = &row.supersedes {
                enc.put_u8(1);
                enc.put_str(&parent.artifact_path);
                enc.put_fixed(&parent.artifact_sha256);
                enc.put_str(&parent.locator);
            } else {
                enc.put_u8(0);
            }
            enc.put_str(&row.boundary);
            enc.put_u64(row.roots.len() as u64);
            for root in &row.roots {
                enc.put_str(root);
            }
            enc.put_i64(row.stamp.collection_time());
            enc.put_i64(row.stamp.availability_time());
            enc.put_str(row.stamp.record_time().cell());
            enc.put_u64(row.stamp.record_time().seq());
            enc.put_i64(row.stamp.record_time().wall_ns());
            for q in [row.wet_tonnes, dry, row.dry_error_tonnes]
                .into_iter()
                .chain(row.moisture_fraction)
            {
                enc.put_i128(q.num());
                enc.put_i128(q.den());
            }
            Ok(dry)
        };
        let opening = mass(OpeningSurvey)?;
        let closing = mass(ClosingSurvey)?;
        let received = mass(DispatchReceipt)?;
        let dispatched = mass(DispatchReclaim)?;
        let weighed = mass(BeltReclaim)?;
        let survey = closing.checked_sub(opening).map_err(arithmetic)?;
        let residual = |withdrawal| {
            received
                .checked_sub(withdrawal)
                .and_then(|net| net.checked_sub(survey))
                .map_err(arithmetic)
        };
        let residuals = Residuals {
            dispatch_minus_survey: residual(dispatched)?,
            belt_minus_survey: residual(weighed)?,
            dispatch_minus_belt_reclaim: dispatched.checked_sub(weighed).map_err(arithmetic)?,
        };
        for a in &anchors {
            enc.put_str(&a.artifact_path);
            enc.put_fixed(&a.artifact_sha256);
            enc.put_str(&a.locator);
        }
        let digest = blake3_hash(&enc.finish()).to_hex();
        let bounds = self.lots.solve(&readings)?;
        let mut outside = false;
        for r in [
            residuals.dispatch_minus_survey,
            residuals.belt_minus_survey,
            residuals.dispatch_minus_belt_reclaim,
        ] {
            outside |= !within(r, tolerance)?;
        }
        let interval = bounds.as_ref().map(|b| b.dry_tonnes.map(|a| a.closing_t));
        let outcome = if let Some([lo, hi]) = interval
            && !outside
            && !closing.checked_cmp(lo).map_err(arithmetic)?.is_lt()
            && !closing.checked_cmp(hi).map_err(arithmetic)?.is_gt()
        {
            Ok(Claim::new(
                "stockpile.closing_dry_tonnes.project_total",
                closing,
                &digest,
                Representation::Interval {
                    lo: lo.to_f64(),
                    hi: hi.to_f64(),
                },
                SpatialSupport::PlantLot,
                AdditivityClass::ExtensiveAdditive,
                EvidenceClass::Assumed,
                EpistemicStatus::KnownUnknown(KuKind::Parametric),
                KnowledgeState::Estimated,
                Confidentiality::internal(),
                vec![],
                vec![],
                anchors,
            ))
        } else {
            let reason = if bounds.is_none() {
                "no feasible allocation"
            } else if outside {
                "residual outside tolerance"
            } else {
                "closing survey outside jointly feasible interval"
            };
            let q = |v: ExactQty| format!("{}/{}", v.num(), v.den());
            Err(Box::new(InvestigationTrigger {
                case_key,
                site_id: self.site.into(),
                period: format!("[{},{})", period.start_ns, period.end_ns),
                factor_key: format!("NS-10.{}", self.pile),
                ownership_basis: "100% project".into(),
                class: residuals,
                summary: format!(
                    "{} {reason} in dry tonnes, tolerance {}, dispatch minus survey {}, belt minus survey {}, dispatch minus belt reclaim {}, evidence {digest}",
                    self.pile,
                    q(tolerance),
                    q(residuals.dispatch_minus_survey),
                    q(residuals.belt_minus_survey),
                    q(residuals.dispatch_minus_belt_reclaim)
                ),
                source_e_ids: vec![],
            }))
        };
        Ok(Assessment {
            bounds,
            lots: self.lots.clone(),
            residuals,
            tolerance,
            readings,
            digest,
            outcome,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Channel::*, *};
    use fmine_flow::graph::{FlowNode, FlowStream, StockpileMixingModel};
    use fmine_time::{RecordTime, TimeEvidence};

    const SHIFT: ValidTime = ValidTime {
        start_ns: 10,
        end_ns: 20,
    };
    const Q: fn(i128) -> ExactQty = ExactQty::from_integer;

    fn stamp(physical: ValidTime, seq: u64, available: i64) -> QuadTemporalStamp {
        QuadTemporalStamp::new(
            physical,
            physical.end_ns,
            available,
            RecordTime::new("yard", seq, available, TimeEvidence::HostSynced),
        )
        .unwrap()
    }

    fn shift() -> Vec<Reading> {
        // DESIGN. Synthetic lot calculation: 100 + 50 × 0.90 − 20 × 0.75 = 130 dry t.
        [
            (
                OpeningSurvey,
                "pad",
                "survey",
                ValidTime::instant(10),
                100,
                0,
            ),
            (
                ClosingSurvey,
                "pad",
                "survey",
                ValidTime::instant(20),
                130,
                0,
            ),
            (DispatchReceipt, "haul", "dispatch", SHIFT, 50, 10),
            (DispatchReclaim, "feed", "dispatch", SHIFT, 20, 25),
            (BeltReclaim, "feed", "scale", SHIFT, 15, 0),
        ]
        .into_iter()
        .enumerate()
        .map(
            |(i, (channel, boundary, instrument, period, wet, moisture))| Reading {
                channel,
                site: "synthetic".into(),
                boundary: boundary.into(),
                stamp: stamp(period, i as u64 + 1, 21),
                source: SourceAnchor::new("shift", [7; 32], format!("row {i}")),
                supersedes: None,
                roots: BTreeSet::from([instrument.into()]),
                wet_tonnes: Q(wet),
                moisture_fraction: Some(ExactQty::new(moisture, 100).unwrap()),
                dry_error_tonnes: Q(1),
            },
        )
        .collect()
    }

    fn run(rows: &[Reading], seq: u64, now: i64) -> Result<Assessment, ReconError> {
        run_lots(rows, seq, now, &lots())
    }

    fn lots() -> TwoLots {
        TwoLots {
            source: SourceAnchor::new("shift", [7; 32], "grade and calibration"),
            receipt_ns: 11,
            reclaim_ns: 17,
            opening_g_per_t: Q(1),
            receipt_g_per_t: Q(5),
            cutoff_g_per_t: ExactQty::new(11, 5).unwrap(),
            max_dispatch_offset_t: Q(1),
        }
    }

    fn run_lots(
        rows: &[Reading],
        seq: u64,
        now: i64,
        lots: &TwoLots,
    ) -> Result<Assessment, ReconError> {
        let graph = FlowGraph::build(
            [
                FlowNode::new("pit", "pit", NodeClass::Transport, false, None)?,
                FlowNode::new(
                    "pad",
                    "pad",
                    NodeClass::StockpileOrPad,
                    true,
                    Some(StockpileMixingModel::WellMixed),
                )?,
                FlowNode::new("mill", "mill", NodeClass::PlantUnit, false, None)?,
            ],
            [
                FlowStream::new("haul", "pit", "pad", true, ["Au"])?,
                FlowStream::new("feed", "pad", "mill", true, ["Au"])?,
            ],
        )?;
        StockpileCut {
            site: "synthetic",
            pile: "pad",
            period: SHIFT,
            tolerance: &BalanceTolerance {
                dry_mass: Q(1),
                ..BalanceTolerance::exact_zero()
            },
            registration: &SourceAnchor::new("policy", [1; 32], "dry t"),
            lots,
        }
        .reconcile(&graph, rows, &Anchor::new([("yard", seq)]).unwrap(), now)
    }

    #[test]
    fn dry_mass_uses_all_sources_and_inclusive_signed_tolerance() {
        let mut rows = shift();
        for hundredths in [-101, -100, -99, 0, 99, 100, 101] {
            let offset = ExactQty::new(hundredths, 100).unwrap();
            let closing = Q(130).checked_add(offset).unwrap();
            rows[1].wet_tonnes = closing;
            let result = run(&rows, 5, 21).unwrap();
            let signed = offset.checked_neg().unwrap();
            assert_eq!(
                result.residuals(),
                Residuals {
                    dispatch_minus_survey: signed,
                    belt_minus_survey: signed,
                    dispatch_minus_belt_reclaim: Q(0),
                }
            );
            if hundredths.abs() <= 100 {
                let claim = result.closing_dry_tonnes().unwrap();
                assert_eq!(claim.value, closing);
                assert_eq!(claim.evidence, EvidenceClass::Assumed);
                assert_eq!(claim.anchors.len(), 7);
                assert!(rows.iter().all(|row| claim.anchors.contains(&row.source)));
                assert!(result.investigation().is_none());
                claim.check_id().unwrap();
            } else {
                assert_eq!(result.state(), KnowledgeState::Conflicted);
                let case = result.investigation().unwrap();
                assert_eq!(case.class, result.residuals());
                assert_eq!(
                    result.closing_dry_tonnes().unwrap_err().code,
                    "FMINE-REF-101"
                );
                assert_eq!(run(&rows, 5, 21).unwrap(), result);
            }
        }
    }

    #[test]
    fn joint_extrema_match_lot_enumeration_and_preserve_routing_reversals() {
        let mut rows = shift();
        for r in &mut rows {
            r.dry_error_tonnes = Q(0);
        }
        let mut basis = lots();
        for (old, new) in [(1, 5), (5, 1)] {
            basis.opening_g_per_t = Q(old);
            basis.receipt_g_per_t = Q(new);
            let result = run_lots(&rows, 5, 21, &basis).unwrap();
            let bounds = result.bounds().unwrap();
            assert_eq!(bounds.dry_tonnes.map(|a| a.closing_t), [Q(130); 2]);
            // DESIGN. Enumerate all whole-tonne splits. The endpoints also
            // bound the continuous line because metal is affine in the split.
            let candidates = (0..=15).map(|taken| (100 - taken) * old + (30 + taken) * new);
            assert_eq!(
                bounds.contained_grams.map(|a| a.contained_g),
                [
                    Q(candidates.clone().min().unwrap()),
                    Q(candidates.max().unwrap())
                ]
            );
            for a in bounds.routing_margin {
                assert_eq!(a.reclaimed[0].checked_add(a.reclaimed[1]).unwrap(), Q(15));
                assert_eq!(a.retained[1].checked_add(a.reclaimed[1]).unwrap(), Q(45));
                assert_eq!(a.margin_g, a.contained_g.checked_sub(Q(286)).unwrap());
            }
            assert_eq!(bounds.separating_observation().is_some(), old == 1);
        }
        basis.receipt_ns = 18;
        let result = run_lots(&rows, 5, 21, &basis).unwrap();
        assert_eq!(
            result
                .bounds()
                .unwrap()
                .contained_grams
                .map(|a| a.contained_g),
            [Q(470); 2]
        );
    }

    #[test]
    fn one_shared_offset_cannot_fix_an_inconsistent_net_receipt() {
        let mut rows = shift();
        for r in &mut rows {
            r.dry_error_tonnes = Q(0);
        }
        rows[2].wet_tonnes = Q(46);
        rows[2].moisture_fraction = Some(Q(0));
        let conflict = run(&rows, 5, 21).unwrap();
        assert_eq!(
            conflict.residuals().dispatch_minus_survey,
            conflict.tolerance()
        );
        assert!(conflict.bounds().is_none());
        assert!(
            conflict
                .investigation()
                .unwrap()
                .summary
                .contains("no feasible allocation")
        );
        assert!(conflict.closing_dry_tonnes().is_err());
        rows[3].wet_tonnes = Q(16);
        rows[3].moisture_fraction = Some(Q(0));
        let matched = run(&rows, 5, 21).unwrap();
        assert_eq!(matched.closing_dry_tonnes().unwrap().value, Q(130));
        assert_eq!(
            matched
                .bounds()
                .unwrap()
                .dry_tonnes
                .map(|a| a.dispatch_offset_t),
            [Q(1); 2]
        );
    }

    #[test]
    fn agreement_with_survey_alone_cannot_hide_opposing_errors() {
        let mut rows = shift();
        rows[3].moisture_fraction = Some(ExactQty::new(1, 5).unwrap());
        rows[4].wet_tonnes = Q(14);
        let result = run(&rows, 5, 21).unwrap();
        assert_eq!(
            result.investigation().unwrap().class,
            Residuals {
                dispatch_minus_survey: Q(-1),
                belt_minus_survey: Q(1),
                dispatch_minus_belt_reclaim: Q(2),
            }
        );
        assert!(result.closing_dry_tonnes().is_err());
    }

    #[test]
    fn refuses_unknown_shared_or_misaligned_evidence() {
        let refused = |rows: &[Reading]| run(rows, 5, 21).unwrap_err().to_refusal().code;
        let mut rows = shift();
        assert_eq!(refused(&rows[..4]), "FMINE-REF-201");
        rows[4].roots.insert("dispatch".into());
        assert_eq!(refused(&rows), "FMINE-REF-104");
        rows[4].roots.clear();
        assert_eq!(refused(&rows), "FMINE-REF-104");
        let mut rows = shift();
        rows[4].source = rows[3].source.clone();
        rows[4].source.artifact_path = "renamed".into();
        assert_eq!(refused(&rows), "FMINE-REF-102");
        let mut rows = shift();
        rows[2].moisture_fraction = None;
        assert_eq!(refused(&rows), "FMINE-REF-107");
        rows[2].moisture_fraction = Some(Q(1));
        assert_eq!(refused(&rows), "FMINE-REF-109");
        let mut rows = shift();
        rows[3].boundary = "haul".into();
        assert_eq!(refused(&rows), "FMINE-REF-102");
        let mut rows = shift();
        rows[1].stamp = stamp(ValidTime::instant(19), 2, 21);
        assert_eq!(refused(&rows), "FMINE-REF-102");
    }

    #[test]
    fn corrections_preserve_prior_anchors_and_cannot_fork() {
        let mut rows = shift();
        rows[1].wet_tonnes = Q(120);
        let before = run(&rows, 5, 21).unwrap();
        let mut correction = rows[1].clone();
        correction.stamp = stamp(ValidTime::instant(20), 6, 30);
        correction.source = SourceAnchor::new("revision", [8; 32], "closing");
        correction.wet_tonnes = Q(130);
        rows.push(correction);
        assert!(run(&rows, 6, 30).is_err());
        rows[5].supersedes = Some(rows[1].source.clone());
        assert_eq!(run(&rows, 5, 30).unwrap(), before);
        assert_eq!(run(&rows, 6, 29).unwrap(), before);
        let after = run(&rows, 6, 30).unwrap();
        assert_ne!(before.digest(), after.digest());
        assert_eq!(after.closing_dry_tonnes().unwrap().value, Q(130));
        assert!(
            after
                .closing_dry_tonnes()
                .unwrap()
                .anchors
                .contains(&rows[5].source)
        );
        assert_eq!(
            before.investigation().unwrap().class.belt_minus_survey,
            Q(10)
        );
        let mut fork = rows[5].clone();
        fork.stamp = stamp(ValidTime::instant(20), 7, 31);
        fork.source.locator = "fork".into();
        rows.push(fork);
        assert!(run(&rows, 7, 31).is_err());
    }
}
