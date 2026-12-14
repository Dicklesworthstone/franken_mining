//! DESIGN (bd-7ehc). Recompute metal in a monthly statement at the grades of
//! its explicitly named composite samples, keeping all dry weights fixed.
//! Determinism: Exact

use std::collections::BTreeMap;

use fmine_evidence::{Refusal, RefusalCode};
use fmine_plant::import::{
    AssayRecord, GradeReading, GradeUnit, MetBalanceMonth, RecoveryMethodLabel, RowMethod,
    SamplerRecord, Species, StreamRole, TwoProductResult, evaluate_month_parity,
};
use fmine_time::QuadTemporalStamp;
use fmine_units::ExactQty;

use super::arithmetic;

/// Row numbers refer to the respective quarantined files, including the header.
#[derive(Default)]
pub struct Evidence {
    links: BTreeMap<(String, Species, StreamRole), (usize, String)>,
    samplers: BTreeMap<String, Vec<(usize, SamplerRecord)>>,
    assays: BTreeMap<(String, Species), Vec<(usize, AssayRecord)>>,
}

pub struct StreamCheck<'a> {
    pub role: StreamRole,
    pub balance_row: usize,
    pub sampler_row: usize,
    pub assay_row: usize,
    pub sampler: &'a SamplerRecord,
    /// Maximum cuts on the declared cadence over the full calendar window.
    /// A shortfall can reflect plant downtime or a gap in sampling.
    pub calendar_cuts: u64,
    pub assay: &'a AssayRecord,
    pub balance_t: ExactQty,
    pub assay_t: ExactQty,
    pub difference_t: ExactQty,
}

pub struct Comparison<'a> {
    pub streams: Vec<StreamCheck<'a>>,
    pub unaccounted_t: ExactQty,
    pub dry_residual_t: ExactQty,
    pub formula: &'static str,
    pub recovery_pct: ExactQty,
    pub matches_printed: bool,
    pub statement_reproduced: bool,
}

impl Comparison<'_> {
    pub fn next_check(&self) -> Option<&'static str> {
        let gap = self
            .streams
            .iter()
            .any(|s| s.sampler.increments < s.calendar_cuts);
        let changed = self.streams.iter().any(|s| s.difference_t.num() != 0);
        match (gap, changed) {
            (true, true) => Some(
                "Check the cut log against operating hours, then check the named certificates and balance adjustments.",
            ),
            (true, false) => {
                Some("Check the cut log against operating hours. Downtime may explain the gap.")
            }
            (false, true) => Some(
                "Check the named certificates against the balance entries and adjustment log. If unresolved, re-assay a retained split.",
            ),
            _ if !self.statement_reproduced
                || !self.matches_printed
                || self.unaccounted_t.num() != 0
                || self.dry_residual_t.num() != 0 =>
            {
                Some("Check the recovery formula, weights and opening and closing inventories.")
            }
            _ => None,
        }
    }
}

/// The statement is first complete at the latest availability of its three
/// required streams. Ancillary zero flows cannot move the cut forward.
pub fn statement_cut(month: &MetBalanceMonth) -> Result<i64, Refusal> {
    [StreamRole::Feed, StreamRole::Concentrate, StreamRole::Tail]
        .into_iter()
        .try_fold(i64::MIN, |cut, role| {
            let row = month
                .streams
                .iter()
                .find(|r| r.stream == role)
                .ok_or_else(|| {
                    Refusal::new(RefusalCode::NoClaimInDomain201, format!("missing {role:?}"))
                })?;
            Ok(cut.max(row.stamp.availability_time()))
        })
}

fn visible<'a, T>(
    rows: Option<&'a Vec<(usize, T)>>,
    stamp: impl Fn(&T) -> &QuadTemporalStamp,
    cut: i64,
    role: StreamRole,
    kind: &str,
    id: &str,
) -> Result<&'a (usize, T), Refusal> {
    // Filter *before* testing uniqueness. A later re-assay must not invalidate
    // the earlier comparison, even when the later row comes first in the CSV.
    let mut candidates = rows.into_iter().flatten().filter(|(_, record)| {
        let time = stamp(record);
        time.availability_time() <= cut && time.record_time().wall_ns() <= cut
    });
    let first = candidates.next().ok_or_else(|| {
        Refusal::new(
            RefusalCode::NoClaimInDomain201,
            format!("{role:?} sample {id} needs a matching {kind} at close. Check the sample ID and release log for evidence available at that time."),
        )
    })?;
    if let Some(second) = candidates.next() {
        return Err(Refusal::new(
            RefusalCode::FrozenRecordMutation507,
            format!(
                "{role:?} sample {id} has multiple {kind} rows at close ({} and {}). Resolve the duplicate or supply the revision history",
                first.0, second.0
            ),
        ));
    }
    Ok(first)
}

impl Evidence {
    pub fn link(
        &mut self,
        period: &str,
        species: &Species,
        role: StreamRole,
        row: usize,
        sample: &str,
    ) -> Result<(), Refusal> {
        let key = (period.to_owned(), species.clone(), role);
        if self.links.contains_key(&key) {
            return Err(Refusal::new(
                RefusalCode::FrozenRecordMutation507,
                format!("duplicate composite declaration in balance row {row}"),
            ));
        }
        self.links.insert(key, (row, sample.to_owned()));
        Ok(())
    }

    pub fn add_sampler(&mut self, row: usize, sample: &str, record: SamplerRecord) {
        self.samplers
            .entry(sample.to_owned())
            .or_default()
            .push((row, record));
    }

    pub fn add_assay(&mut self, row: usize, record: AssayRecord) {
        self.assays
            .entry((record.sample_id.clone(), record.species.clone()))
            .or_default()
            .push((row, record));
    }

    /// Conditional comparison only. Never replace the published statement or
    /// treat a reduction in its residual as proof that a sampler was biased.
    pub fn compare(&self, month: &MetBalanceMonth) -> Result<Comparison<'_>, Refusal> {
        let cut = statement_cut(month)?;
        let original = evaluate_month_parity(month)?;
        if original.reconciled_assertion_only
            || month.stated_recovery.method_label == RecoveryMethodLabel::Unstated
        {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                "Obtain the recovery convention and unadjusted stream measurements before comparing assays",
            ));
        }
        let mut replay = month.clone();
        let mut streams = Vec::with_capacity(3);
        let mut dry = ExactQty::from_integer(0);
        replay.streams.sort_by_key(|r| r.stream);
        for row in &mut replay.streams {
            let role = row.stream;
            let balance_t = match role {
                StreamRole::Feed => original.mcf.feed_metal_t,
                StreamRole::Concentrate => original.mcf.conc_metal_t,
                StreamRole::Tail => original.mcf.tail_metal_t,
                StreamRole::Other => continue,
            };
            let (balance_row, id) = self
                .links
                .get(&(month.period.clone(), month.species.clone(), role))
                .filter(|(_, id)| !id.trim().is_empty())
                .ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::NoClaimInDomain201,
                        format!("{role:?} needs a full-period COMPOSITE_SAMPLE_ID"),
                    )
                })?;
            let (sampler_row, sampler) = visible(
                self.samplers.get(id),
                |r| &r.stamp,
                cut,
                role,
                "sampler",
                id,
            )?;
            let (assay_row, assay) = visible(
                self.assays.get(&(id.clone(), month.species.clone())),
                |r| &r.stamp,
                cut,
                role,
                "same-species assay",
                id,
            )?;
            let window = row.stamp.physical_valid_time();
            if row.method != RowMethod::Measured
                || sampler.stream != role
                || window.start_ns == window.end_ns
                || sampler.stamp.physical_valid_time() != window
                || assay.stamp.physical_valid_time() != window
                || sampler.stamp.collection_time() < window.end_ns
                || assay.stamp.collection_time() < sampler.stamp.collection_time()
            {
                return Err(Refusal::new(
                    RefusalCode::SupportMismatch102,
                    format!(
                        "{role:?} sample {id} needs a measured stream and a full-period composite with matching sampler and assay times"
                    ),
                ));
            }
            if sampler.cut_interval_s == 0 || sampler.increments < 2 {
                return Err(Refusal::new(
                    RefusalCode::SupportMismatch102,
                    format!(
                        "{role:?} sample {id} needs multiple increments at a positive interval. Check the composite preparation log."
                    ),
                ));
            }
            // A cut at the exclusive end belongs to the next period. Divide
            // twice to avoid multiplying a user-supplied interval by 10^9.
            let calendar_cuts = window
                .end_ns
                .abs_diff(window.start_ns)
                .div_ceil(1_000_000_000)
                .div_ceil(sampler.cut_interval_s);
            if sampler.increments > calendar_cuts {
                return Err(Refusal::new(
                    RefusalCode::SupportMismatch102,
                    format!(
                        "{role:?} sample {id} reports {} cuts. At {} s intervals only {calendar_cuts} fit the period. Check the cut log and interval units.",
                        sampler.increments, sampler.cut_interval_s
                    ),
                ));
            }
            let grade = assay.value_mass_fraction;
            if grade
                .checked_cmp(assay.detection_limit_fraction)
                .map_err(arithmetic)?
                .is_lt()
            {
                return Err(Refusal::new(
                    RefusalCode::NotObservable202,
                    format!(
                        "{role:?} sample {id} is below detection. Obtain a more sensitive assay"
                    ),
                ));
            }
            let assay_t = row.dry_tonnes.checked_mul(grade).map_err(arithmetic)?;
            streams.push(StreamCheck {
                role,
                balance_row: *balance_row,
                sampler_row: *sampler_row,
                assay_row: *assay_row,
                sampler,
                calendar_cuts,
                assay,
                balance_t,
                assay_t,
                difference_t: assay_t.checked_sub(balance_t).map_err(arithmetic)?,
            });
            dry = if role == StreamRole::Feed {
                dry.checked_add(row.dry_tonnes)
            } else {
                dry.checked_sub(row.dry_tonnes)
            }
            .map_err(arithmetic)?;
            // The statement's contained-tonne assertion belongs only to the
            // original grade. Recompute both formulas with the plant kernel.
            row.stated_contained_t = None;
            row.grades = vec![GradeReading {
                species: month.species.clone(),
                value: grade
                    .checked_mul(ExactQty::from_integer(100))
                    .map_err(arithmetic)?,
                unit: GradeUnit::WtPct,
                raw_token: assay.raw_token.clone(),
            }];
        }
        let result = evaluate_month_parity(&replay)?;
        let TwoProductResult::Solved {
            recovery_pct: two_product,
            ..
        } = result.two_product
        else {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "Verify composite grades and stream assignments. Require tail < feed < concentrate",
            ));
        };
        let (formula, recovery_pct) = match month.stated_recovery.method_label {
            RecoveryMethodLabel::MassMeasured => {
                ("mass_measured", result.mass_measured_recovery_pct)
            }
            RecoveryMethodLabel::TwoProduct => ("two_product", two_product),
            _ => {
                return Err(Refusal::new(
                    RefusalCode::NotObservable202,
                    "Declare a recovery formula",
                ));
            }
        };
        if recovery_pct
            .checked_cmp(ExactQty::from_integer(100))
            .map_err(arithmetic)?
            .is_gt()
        {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                "Composite recovery exceeds 100%. Check the inventory change and balance boundary",
            ));
        }
        Ok(Comparison {
            statement_reproduced: matches!(
                original.state,
                fmine_plant::import::ParityState::StateIReproduced { .. }
            ),
            streams,
            dry_residual_t: dry,
            unaccounted_t: result.mcf.unaccounted_t,
            formula,
            recovery_pct,
            matches_printed: matches!(
                result.state,
                fmine_plant::import::ParityState::StateIReproduced { .. }
            ),
        })
    }
}
