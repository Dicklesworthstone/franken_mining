//! DESIGN (bd-87xv.1): synchronous, typed region execution with shared ancestor budgets.
//!
//! Every scope admission and effect consumes one poll; an effect also charges its declared cost.
//! All live meters approve together before a closure runs. Parent meters survive children, so
//! opening a sibling cannot renew a deadline or quota. Times are explicit, monotonic inputs.
//!
//! Cancellation is cooperative at admission boundaries. Draining stops new work and lets the
//! current synchronous closure return. There is no executor, preemption, automatic rollback or
//! task-spawn API here. Effects must use `run`, declare their cost in the row's unit, and supply
//! fresh timestamps; arbitrary effects or threads created inside a closure are not sandboxed.
//! Panics unwind normally, closing borrowed scopes and cancelling their host.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::budget::{BudgetError, BudgetRow, Exhausted, Meter, OnExhaust, Stop};
use crate::region::{Caps, Cx, NodeRegion, REGIONS, Region, RegionKind, Within};

/// At most one live scope per edge of the finite region tree; no caller-sized allocation.
const MAX_ACTIVE_REGIONS: usize = REGIONS.len();

/// A cooperative cancellation request, including from a shutdown thread.
#[derive(Clone, Debug, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionState {
    Running,
    Draining,
    Cancelled,
    Closed,
}

/// Typed refusals; the service maps them to its registered refusal vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostRefusal {
    Budget {
        region: RegionKind,
        stop: Stop,
    },
    State {
        region: RegionKind,
        state: RegionState,
    },
    InvalidRow {
        expected: RegionKind,
        actual: RegionKind,
    },
    InvalidParent {
        parent: RegionKind,
        child: RegionKind,
    },
    CapabilityMismatch {
        region: RegionKind,
    },
    MissingCostUnit {
        region: RegionKind,
    },
    CostUnitMismatch {
        parent: RegionKind,
        child: RegionKind,
    },
    ClockWentBackwards {
        previous_ns: u64,
        now_ns: u64,
    },
    DepthLimit,
}

impl fmt::Display for HostRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Budget { region, stop } => write!(f, "{region:?} budget refused: {stop:?}"),
            Self::State { region, state } => write!(f, "{region:?} is {state:?}"),
            Self::InvalidRow { expected, actual } => {
                write!(f, "{actual:?} budget row supplied for {expected:?}")
            }
            Self::InvalidParent { parent, child } => {
                write!(f, "{child:?} is not a direct child of {parent:?}")
            }
            Self::CapabilityMismatch { region } => {
                write!(f, "capabilities exceed the {region:?} profile")
            }
            Self::MissingCostUnit { region } => {
                write!(f, "{region:?} cost requires an explicit unit")
            }
            Self::CostUnitMismatch { parent, child } => {
                write!(f, "{child:?} cost unit differs from {parent:?}")
            }
            Self::ClockWentBackwards {
                previous_ns,
                now_ns,
            } => {
                write!(f, "region time decreased from {previous_ns} to {now_ns}")
            }
            Self::DepthLimit => f.write_str("active scope depth exceeds the region tree"),
        }
    }
}

impl std::error::Error for HostRefusal {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostError<E> {
    Refused(HostRefusal),
    Operation(E),
}

impl<E> From<HostRefusal> for HostError<E> {
    fn from(value: HostRefusal) -> Self {
        Self::Refused(value)
    }
}

impl<E: fmt::Display> fmt::Display for HostError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(error) => error.fmt(f),
            Self::Operation(error) => write!(f, "region operation failed: {error}"),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for HostError<E> {}

/// A live meter, observable but not resettable by a child.
///
/// Exhaustion is stored separately from `Meter` so a failed combined poll/charge preserves all
/// counters, including when the poll passed but the charge did not. Priority is metadata here;
/// this synchronous host executes in caller order and does not implement priority scheduling.
#[derive(Clone, Copy, Debug)]
pub struct BudgetMeter {
    row: BudgetRow,
    meter: Meter,
    exhausted: Option<Exhausted>,
}

impl BudgetMeter {
    fn start(row: BudgetRow, now_ns: u64) -> Self {
        Self {
            row,
            meter: Meter::start(row.budget, row.on_exhaust, now_ns),
            exhausted: None,
        }
    }

    #[must_use]
    pub const fn row(&self) -> BudgetRow {
        self.row
    }

    #[must_use]
    pub const fn spent(&self) -> (u64, u64) {
        self.meter.spent()
    }

    #[must_use]
    pub const fn exhausted(&self) -> Option<Exhausted> {
        self.exhausted
    }

    fn prepare(&self, cost: u64, now_ns: u64) -> Result<Meter, Stop> {
        if let Some(exhausted) = self.exhausted {
            return Err(Stop::Exhausted(exhausted));
        }
        if self.meter.spent().0 == u64::MAX {
            return Err(Stop::Invalid(BudgetError::Overflow));
        }
        let mut candidate = self.meter;
        candidate.poll(now_ns)?;
        // An ancestor without a declared unit has no cost quota and records no mixed-unit sum.
        candidate.charge(
            if self.row.cost_unit.is_some() {
                cost
            } else {
                0
            },
            now_ns,
        )?;
        Ok(candidate)
    }
}

#[derive(Debug)]
struct Frame {
    meter: BudgetMeter,
    state: RegionState,
    cancellation: CancellationToken,
}

impl Frame {
    fn new(row: BudgetRow, now_ns: u64) -> Self {
        Self {
            meter: BudgetMeter::start(row, now_ns),
            state: RegionState::Running,
            cancellation: CancellationToken::default(),
        }
    }

    fn state(&self) -> RegionState {
        if self.state != RegionState::Closed && self.cancellation.is_cancelled() {
            RegionState::Cancelled
        } else {
            self.state
        }
    }

    fn refusal(&self, completing: bool) -> Option<HostRefusal> {
        let region = self.meter.row.region;
        if let Some(exhausted) = self.meter.exhausted {
            return Some(HostRefusal::Budget {
                region,
                stop: Stop::Exhausted(exhausted),
            });
        }
        let state = self.state();
        if state == RegionState::Running || (completing && state == RegionState::Draining) {
            None
        } else {
            Some(HostRefusal::State { region, state })
        }
    }
}

#[derive(Debug)]
struct ActiveScopes {
    frames: Vec<Frame>,
    last_ns: u64,
}

impl ActiveScopes {
    fn state_through(&self, index: usize) -> RegionState {
        let mut state = RegionState::Running;
        for frame in self.frames.iter().take(index + 1) {
            match frame.state() {
                RegionState::Closed => return RegionState::Closed,
                RegionState::Cancelled => state = RegionState::Cancelled,
                RegionState::Draining if state == RegionState::Running => {
                    state = RegionState::Draining;
                }
                RegionState::Running | RegionState::Draining => {}
            }
        }
        state
    }

    fn check_states(&self, completing: bool) -> Result<(), HostRefusal> {
        for frame in &self.frames {
            if let Some(refusal) = frame.refusal(completing) {
                return Err(refusal);
            }
        }
        Ok(())
    }

    fn admit(&mut self, cost: u64, now_ns: u64) -> Result<(), HostRefusal> {
        self.check_states(false)?;
        if now_ns < self.last_ns {
            return Err(HostRefusal::ClockWentBackwards {
                previous_ns: self.last_ns,
                now_ns,
            });
        }
        self.last_ns = now_ns;
        let mut prepared = [None; MAX_ACTIVE_REGIONS];
        for (index, frame) in self.frames.iter_mut().enumerate() {
            match frame.meter.prepare(cost, now_ns) {
                Ok(candidate) => prepared[index] = Some(candidate),
                Err(stop) => {
                    if let Stop::Exhausted(exhausted) = stop {
                        frame.meter.exhausted = Some(exhausted);
                        frame.state = match exhausted.on_exhaust {
                            OnExhaust::Cancel => RegionState::Cancelled,
                            _ => RegionState::Draining,
                        };
                    }
                    return Err(HostRefusal::Budget {
                        region: frame.meter.row.region,
                        stop,
                    });
                }
            }
        }
        for (frame, candidate) in self.frames.iter_mut().zip(prepared) {
            if let Some(candidate) = candidate {
                frame.meter.meter = candidate;
            }
        }
        Ok(())
    }

    fn cancel_all(&mut self) {
        for frame in &mut self.frames {
            frame.cancellation.cancel();
        }
    }
}

/// Root ownership of a synchronous region tree. It has no public meter reset or mutable context.
#[derive(Debug)]
pub struct RegionHost<C> {
    cx: Cx<C>,
    active: ActiveScopes,
}

impl RegionHost<<NodeRegion as Region>::Caps> {
    /// Node entry-point adapter; ambient authority is acquired inside the runtime crate only.
    pub fn node(row: BudgetRow, now_ns: u64) -> Result<Self, HostRefusal> {
        Self::new(Cx::ambient_root().open::<NodeRegion>(), row, now_ns)
    }
}

impl<C: Caps> RegionHost<C> {
    pub fn new(cx: Cx<C>, row: BudgetRow, now_ns: u64) -> Result<Self, HostRefusal> {
        validate_row::<C>(cx.region(), row)?;
        let mut frames = Vec::with_capacity(MAX_ACTIVE_REGIONS);
        frames.push(Frame::new(row, now_ns));
        Ok(Self {
            cx,
            active: ActiveScopes {
                frames,
                last_ns: now_ns,
            },
        })
    }

    #[must_use]
    pub fn state(&self) -> RegionState {
        self.active.frames[0].state()
    }

    #[must_use]
    pub fn meter(&self) -> &BudgetMeter {
        &self.active.frames[0].meter
    }

    #[must_use]
    pub fn active_scopes(&self) -> usize {
        self.active.frames.len() - 1
    }

    #[must_use]
    pub fn cancellation(&self) -> CancellationToken {
        self.active.frames[0].cancellation.clone()
    }

    pub fn cancel(&mut self) {
        self.active.cancel_all();
    }

    pub fn drain(&mut self) {
        if self.state() == RegionState::Running {
            self.active.frames[0].state = RegionState::Draining;
        }
    }

    /// No child can still be borrowed when the host closes; all child closures have returned.
    pub fn close(&mut self) {
        self.active.frames[0].state = RegionState::Closed;
    }

    pub fn run<T, E>(
        &mut self,
        cost: u64,
        now_ns: u64,
        work: impl FnOnce(&Cx<C>) -> Result<T, E>,
    ) -> Result<T, HostError<E>> {
        execute(&self.cx, &mut self.active, cost, now_ns, work)
    }

    /// Run a direct child with a strictly narrower or equal capability set.
    ///
    /// ```compile_fail
    /// use fmine_runtime::budget::{Budget, BudgetRow, OnExhaust};
    /// use fmine_runtime::host::RegionHost;
    /// use fmine_runtime::region::{Cx, LawRegion, ProjectionRegion, RegionKind};
    /// let row = BudgetRow { region: RegionKind::Law, budget: Budget::UNLIMITED,
    ///     cost_unit: None, on_exhaust: OnExhaust::Cancel };
    /// let mut host = RegionHost::new(Cx::ambient_root().open::<LawRegion>(), row, 0).unwrap();
    /// // Law holds no IO or SPAWN, so it cannot execute Projection's closure.
    /// let _ = host.scope::<ProjectionRegion, (), ()>(row, 0, |_| Ok(()));
    /// ```
    pub fn scope<R: Region, T, E>(
        &mut self,
        row: BudgetRow,
        now_ns: u64,
        work: impl FnOnce(&mut RegionScope<'_, R::Caps>) -> Result<T, HostError<E>>,
    ) -> Result<T, HostError<E>>
    where
        R::Caps: Within<C>,
    {
        child_scope::<C, R, T, E>(&self.cx, &mut self.active, row, now_ns, work)
    }
}

/// Lexically borrowed child execution. It cannot be detached, cloned or returned from its scope.
#[derive(Debug)]
pub struct RegionScope<'a, C> {
    cx: Cx<C>,
    active: &'a mut ActiveScopes,
    index: usize,
}

impl<C: Caps> RegionScope<'_, C> {
    /// Effective state, including cancellation or draining inherited from any live ancestor.
    #[must_use]
    pub fn state(&self) -> RegionState {
        self.active.state_through(self.index)
    }

    #[must_use]
    pub fn meter(&self) -> &BudgetMeter {
        &self.active.frames[self.index].meter
    }

    #[must_use]
    pub fn active_scopes(&self) -> usize {
        self.active.frames.len() - 1
    }

    #[must_use]
    pub fn cancellation(&self) -> CancellationToken {
        self.active.frames[self.index].cancellation.clone()
    }

    pub fn cancel(&mut self) {
        self.active.frames[self.index].cancellation.cancel();
    }

    pub fn drain(&mut self) {
        if self.state() == RegionState::Running {
            self.active.frames[self.index].state = RegionState::Draining;
        }
    }

    pub fn run<T, E>(
        &mut self,
        cost: u64,
        now_ns: u64,
        work: impl FnOnce(&Cx<C>) -> Result<T, E>,
    ) -> Result<T, HostError<E>> {
        execute(&self.cx, self.active, cost, now_ns, work)
    }

    pub fn scope<R: Region, T, E>(
        &mut self,
        row: BudgetRow,
        now_ns: u64,
        work: impl FnOnce(&mut RegionScope<'_, R::Caps>) -> Result<T, HostError<E>>,
    ) -> Result<T, HostError<E>>
    where
        R::Caps: Within<C>,
    {
        child_scope::<C, R, T, E>(&self.cx, self.active, row, now_ns, work)
    }
}

impl<C> Drop for RegionScope<'_, C> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.active.cancel_all();
        }
        self.active.frames.truncate(self.index);
    }
}

struct EffectGuard<'a>(&'a mut ActiveScopes);

impl Drop for EffectGuard<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.cancel_all();
        }
    }
}

fn validate_row<C: Caps>(region: RegionKind, row: BudgetRow) -> Result<(), HostRefusal> {
    if region != row.region {
        return Err(HostRefusal::InvalidRow {
            expected: region,
            actual: row.region,
        });
    }
    if !C::MASK.within(region.spec().caps) {
        return Err(HostRefusal::CapabilityMismatch { region });
    }
    if row.budget.cost_quota.is_some() && row.cost_unit.is_none() {
        return Err(HostRefusal::MissingCostUnit { region });
    }
    Ok(())
}

fn child_scope<C: Caps, R: Region, T, E>(
    cx: &Cx<C>,
    active: &mut ActiveScopes,
    row: BudgetRow,
    now_ns: u64,
    work: impl FnOnce(&mut RegionScope<'_, R::Caps>) -> Result<T, HostError<E>>,
) -> Result<T, HostError<E>>
where
    R::Caps: Within<C>,
{
    validate_row::<R::Caps>(R::KIND, row)?;
    if R::KIND.spec().parent != Some(cx.region()) {
        return Err(HostRefusal::InvalidParent {
            parent: cx.region(),
            child: R::KIND,
        }
        .into());
    }
    for ancestor in &active.frames {
        if ancestor.meter.row.cost_unit.is_some() && ancestor.meter.row.cost_unit != row.cost_unit {
            return Err(HostRefusal::CostUnitMismatch {
                parent: ancestor.meter.row.region,
                child: R::KIND,
            }
            .into());
        }
    }
    let index = active.frames.len();
    if index >= MAX_ACTIVE_REGIONS {
        return Err(HostRefusal::DepthLimit.into());
    }
    active.frames.push(Frame::new(row, now_ns));
    let mut scope = RegionScope {
        cx: cx.open::<R>(),
        active,
        index,
    };
    scope.active.admit(0, now_ns)?;
    let result = work(&mut scope)?;
    scope.active.check_states(true)?;
    Ok(result)
}

fn execute<C: Caps, T, E>(
    cx: &Cx<C>,
    active: &mut ActiveScopes,
    cost: u64,
    now_ns: u64,
    work: impl FnOnce(&Cx<C>) -> Result<T, E>,
) -> Result<T, HostError<E>> {
    if cost != 0
        && active
            .frames
            .last()
            .is_none_or(|frame| frame.meter.row.cost_unit.is_none())
    {
        return Err(HostRefusal::MissingCostUnit {
            region: cx.region(),
        }
        .into());
    }
    active.admit(cost, now_ns)?;
    let _guard = EffectGuard(active);
    work(cx).map_err(HostError::Operation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::{Budget, CostUnit, Limit};
    use crate::region::{AuthorityRegion, LedgerWriterRegion, ObjectStoreRegion, ProjectionRegion};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    fn row(region: RegionKind, budget: Budget) -> BudgetRow {
        BudgetRow {
            region,
            budget,
            cost_unit: Some(CostUnit::Bytes),
            on_exhaust: OnExhaust::Cancel,
        }
    }

    fn root(budget: Budget) -> RegionHost<<NodeRegion as Region>::Caps> {
        RegionHost::node(row(RegionKind::Node, budget), 0).unwrap()
    }

    #[test]
    fn effects_execute_in_typed_nested_scopes_and_all_scopes_close() {
        let mut host = root(Budget::UNLIMITED);
        let mut authority_head = 0;
        host.scope::<AuthorityRegion, _, ()>(
            row(RegionKind::Authority, Budget::UNLIMITED),
            1,
            |authority| {
                authority.scope::<LedgerWriterRegion, _, ()>(
                    row(RegionKind::LedgerWriter, Budget::UNLIMITED),
                    2,
                    |writer| {
                        assert_eq!(writer.active_scopes(), 2);
                        writer.run(7, 3, |cx| {
                            assert_eq!(cx.region(), RegionKind::LedgerWriter);
                            assert!(cx.caps().io && cx.caps().time && !cx.caps().remote);
                            authority_head = 42;
                            Ok(())
                        })
                    },
                )
            },
        )
        .unwrap();
        assert_eq!(authority_head, 42);
        assert_eq!(host.meter().spent(), (3, 7));
        assert_eq!(host.active_scopes(), 0);
        host.close();
        assert_eq!(host.state(), RegionState::Closed);
        assert!(host.run(0, 4, |_| Ok::<_, ()>(())).is_err());
    }

    #[test]
    fn refusal_is_atomic_and_siblings_cannot_renew_parent_quotas() {
        let mut host = root(Budget {
            cost_quota: Some(10),
            ..Budget::UNLIMITED
        });
        for cost in [6, 4] {
            host.scope::<ProjectionRegion, _, ()>(
                row(RegionKind::Projection, Budget::UNLIMITED),
                1,
                |scope| scope.run(cost, 1, |_| Ok(())),
            )
            .unwrap();
        }
        assert_eq!(host.meter().spent(), (4, 10));
        let mut ran = false;
        let refused = host.scope::<ProjectionRegion, _, ()>(
            row(RegionKind::Projection, Budget::UNLIMITED),
            1,
            |scope| {
                let before = scope.meter().spent();
                let result = scope.run(1, 1, |_| {
                    ran = true;
                    Ok(())
                });
                assert_eq!(scope.meter().spent(), before);
                result
            },
        );
        assert!(matches!(
            refused,
            Err(HostError::Refused(HostRefusal::Budget {
                region: RegionKind::Node,
                stop: Stop::Exhausted(Exhausted {
                    limit: Limit::Cost,
                    ..
                })
            }))
        ));
        assert!(!ran);
        // The admitted child costs a poll, but its refused effect costs neither poll nor bytes.
        assert_eq!(host.meter().spent(), (5, 10));
        assert_eq!(host.active_scopes(), 0);
        assert!(host.run(0, 1, |_| Ok::<_, ()>(())).is_err());
        assert_eq!(host.meter().spent(), (5, 10));
    }

    #[test]
    fn child_exhaustion_does_not_spend_ancestors_or_poison_siblings() {
        let mut host = root(Budget::UNLIMITED);
        let refused = host.scope::<ProjectionRegion, (), ()>(
            row(
                RegionKind::Projection,
                Budget {
                    cost_quota: Some(2),
                    ..Budget::UNLIMITED
                },
            ),
            0,
            |scope| scope.run(3, 0, |_| panic!("refused effect ran")),
        );
        assert!(matches!(
            refused,
            Err(HostError::Refused(HostRefusal::Budget {
                region: RegionKind::Projection,
                ..
            }))
        ));
        assert_eq!(host.meter().spent(), (1, 0));
        assert_eq!(host.state(), RegionState::Running);
        host.scope::<ProjectionRegion, _, ()>(
            row(RegionKind::Projection, Budget::UNLIMITED),
            0,
            |scope| scope.run(2, 0, |_| Ok(())),
        )
        .unwrap();
        assert_eq!(host.meter().spent(), (3, 2));
    }

    #[test]
    fn deadlines_and_polls_are_shared_and_time_cannot_rewind() {
        let mut host = root(Budget {
            deadline_ns: Some(10),
            ..Budget::UNLIMITED
        });
        let refused = host.scope::<AuthorityRegion, (), ()>(
            row(RegionKind::Authority, Budget::UNLIMITED),
            9,
            |authority| {
                authority.scope::<ObjectStoreRegion, (), ()>(
                    row(RegionKind::ObjectStore, Budget::UNLIMITED),
                    10,
                    |_| panic!("expired scope ran"),
                )
            },
        );
        assert!(matches!(
            refused,
            Err(HostError::Refused(HostRefusal::Budget {
                region: RegionKind::Node,
                stop: Stop::Exhausted(Exhausted {
                    limit: Limit::Deadline,
                    ..
                })
            }))
        ));
        assert_eq!(host.meter().spent(), (1, 0));
        assert_eq!(host.active_scopes(), 0);

        let mut host = root(Budget {
            poll_quota: Some(2),
            ..Budget::UNLIMITED
        });
        host.scope::<ProjectionRegion, _, ()>(
            row(RegionKind::Projection, Budget::UNLIMITED),
            4,
            |scope| scope.run(1, 4, |_| Ok(())),
        )
        .unwrap();
        assert!(matches!(
            host.scope::<ProjectionRegion, (), ()>(
                row(RegionKind::Projection, Budget::UNLIMITED),
                5,
                |_| panic!("poll-exhausted scope ran")
            ),
            Err(HostError::Refused(HostRefusal::Budget {
                stop: Stop::Exhausted(Exhausted {
                    limit: Limit::Polls,
                    ..
                }),
                ..
            }))
        ));
        assert_eq!(host.meter().spent(), (2, 1));

        let mut host = root(Budget::UNLIMITED);
        host.run(0, 5, |_| Ok::<_, ()>(())).unwrap();
        assert!(matches!(
            host.run(0, 4, |_| Ok::<_, ()>(())),
            Err(HostError::Refused(HostRefusal::ClockWentBackwards { .. }))
        ));
        assert_eq!(host.meter().spent(), (1, 0));
    }

    #[test]
    fn cancellation_draining_and_close_prevent_new_effects() {
        let mut host = root(Budget::UNLIMITED);
        let token = host.cancellation();
        let result = host.scope::<ProjectionRegion, (), ()>(
            row(RegionKind::Projection, Budget::UNLIMITED),
            0,
            |scope| {
                token.cancel();
                assert_eq!(scope.state(), RegionState::Cancelled);
                scope.run(1, 0, |_| panic!("cancelled effect ran"))
            },
        );
        assert!(matches!(
            result,
            Err(HostError::Refused(HostRefusal::State {
                region: RegionKind::Node,
                state: RegionState::Cancelled
            }))
        ));
        assert_eq!(host.state(), RegionState::Cancelled);
        assert_eq!(host.active_scopes(), 0);
        assert_eq!(host.meter().spent(), (1, 0));

        let mut host = root(Budget::UNLIMITED);
        host.scope::<ProjectionRegion, _, ()>(
            row(RegionKind::Projection, Budget::UNLIMITED),
            0,
            |scope| {
                scope.drain();
                assert!(scope.run(0, 0, |_| Ok::<_, ()>(())).is_err());
                Ok(())
            },
        )
        .unwrap();
        host.drain();
        assert_eq!(host.state(), RegionState::Draining);
        assert!(host.run(0, 0, |_| Ok::<_, ()>(())).is_err());
        host.close();
        assert_eq!(host.state(), RegionState::Closed);
    }

    #[test]
    fn errors_keep_usage_and_panics_cancel_host_without_live_scopes() {
        let mut host = root(Budget::UNLIMITED);
        let error = host.scope::<ProjectionRegion, _, &str>(
            row(RegionKind::Projection, Budget::UNLIMITED),
            0,
            |scope| scope.run(3, 0, |_| Err::<(), _>("operation failed")),
        );
        assert_eq!(error, Err(HostError::Operation("operation failed")));
        assert_eq!(host.meter().spent(), (2, 3));
        assert_eq!(host.active_scopes(), 0);
        assert_eq!(host.state(), RegionState::Running);
        let panic = catch_unwind(AssertUnwindSafe(|| {
            let _ = host.scope::<AuthorityRegion, (), ()>(
                row(RegionKind::Authority, Budget::UNLIMITED),
                1,
                |authority| {
                    authority.scope::<LedgerWriterRegion, (), ()>(
                        row(RegionKind::LedgerWriter, Budget::UNLIMITED),
                        1,
                        |writer| writer.run(4, 1, |_| panic!("effect panic")),
                    )
                },
            );
        }));
        assert!(panic.is_err());
        assert_eq!(host.active_scopes(), 0);
        assert_eq!(host.state(), RegionState::Cancelled);
        assert_eq!(host.meter().spent(), (5, 7));
        assert!(host.run(0, 1, |_| Ok::<_, ()>(())).is_err());

        let mut host = root(Budget::UNLIMITED);
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _ = host.run::<(), ()>(0, 0, |_| panic!("root effect panic"));
            }))
            .is_err()
        );
        assert_eq!(host.state(), RegionState::Cancelled);
    }

    #[test]
    fn invalid_edges_rows_units_and_zero_budget_never_enter_closures() {
        let mut host = root(Budget::UNLIMITED);
        assert!(matches!(
            host.scope::<LedgerWriterRegion, (), ()>(
                row(RegionKind::LedgerWriter, Budget::UNLIMITED),
                0,
                |_| panic!("skipped parent")
            ),
            Err(HostError::Refused(HostRefusal::InvalidParent { .. }))
        ));
        assert!(matches!(
            host.scope::<ProjectionRegion, (), ()>(
                row(RegionKind::Authority, Budget::UNLIMITED),
                0,
                |_| panic!("wrong row")
            ),
            Err(HostError::Refused(HostRefusal::InvalidRow { .. }))
        ));
        let mut other = row(RegionKind::Projection, Budget::UNLIMITED);
        other.cost_unit = Some(CostUnit::BlockRealizations);
        assert!(matches!(
            host.scope::<ProjectionRegion, (), ()>(other, 0, |_| panic!("mixed units")),
            Err(HostError::Refused(HostRefusal::CostUnitMismatch { .. }))
        ));
        assert!(
            host.scope::<ProjectionRegion, (), ()>(
                row(
                    RegionKind::Projection,
                    Budget {
                        poll_quota: Some(0),
                        ..Budget::UNLIMITED
                    }
                ),
                0,
                |_| panic!("zero budget")
            )
            .is_err()
        );
        assert_eq!(host.meter().spent(), (0, 0));
        assert_eq!(host.active_scopes(), 0);
    }
}
