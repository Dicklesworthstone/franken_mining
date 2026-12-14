//! The region tree and capability profiles of plan §26.6 (BD-077), as types.
//!
//! A capability set is `CapSet<SPAWN, TIME, RANDOM, IO, REMOTE>`, in the plan's order. A context [`Cx<C>`] carries
//! one as its type and only narrows: [`Cx::open`] gives a child region's context, and [`Cx::narrow`] a context for a
//! call that needs less, each only when the new set is within the old one, which the compiler checks. The uses of
//! TIME and IO this crate has, [`Cx::clock`] and [`Cx::run`], exist only on a context holding that capability.
//!
//! Each region of the tree is a type whose set is the plan's row, and each region's set is checked against its
//! parent's when this crate compiles. Interior regions, for which the plan gives no set, hold the union of their
//! children's: the least that lets every child narrow from it. So RANDOM, which no region's row grants, stays with
//! the process root, and engines get seeds as inputs (INV-010).
//!
//! This module is the compile-time half. [`crate::host::RegionHost`] executes synchronous, budgeted scopes
//! with these contexts and cooperative cancellation; it is not an asynchronous executor. [`REGIONS`] records
//! each region's supervisor, instances and role for AppSpec, budgets and the capability-mask lab (BD-097).
//!
//! ```
//! use fmine_runtime::region::{
//!     AuthorityRegion, Cx, LedgerWriterRegion, NodeRegion, ObjectStoreRegion, Region,
//! };
//!
//! let root = Cx::ambient_root();
//! let writer = root.open::<NodeRegion>().open::<AuthorityRegion>().open::<LedgerWriterRegion>();
//! assert!(writer.caps().time && writer.caps().io && !writer.caps().remote);
//! // The writer's context may give up TIME for the object store's, but not the reverse (see `Cx::narrow`).
//! let store = writer.narrow::<<ObjectStoreRegion as Region>::Caps>();
//! assert!(!store.caps().time);
//! ```

use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;
use std::process::Command;

use crate::HostWallClock;
use crate::budget::{
    Budget, BudgetError, BudgetRow, Exhausted, FaBuild, Meter, OnExhaust, Params, Stop,
    budget_table,
};
use crate::obligations::{ObligationError, ObligationRegistry};
use crate::process::{PipedOutput, ProcessError, output_with_input};

/// A capability set as a type: `CapSet<false, true, false, true, false>` is the plan's `CapSet<0,1,0,1,0>`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CapSet<
    const SPAWN: bool,
    const TIME: bool,
    const RANDOM: bool,
    const IO: bool,
    const REMOTE: bool,
>;

/// A capability set as values, for tables and runtime checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Mask {
    pub spawn: bool,
    pub time: bool,
    pub random: bool,
    pub io: bool,
    pub remote: bool,
}

impl Mask {
    pub const NONE: Self = Self::of([false; 5]);
    pub const ALL: Self = Self::of([true; 5]);

    /// The set from its five bits in the plan's order.
    #[must_use]
    pub const fn of(bits: [bool; 5]) -> Self {
        Self {
            spawn: bits[0],
            time: bits[1],
            random: bits[2],
            io: bits[3],
            remote: bits[4],
        }
    }

    /// The five bits in the plan's order.
    #[must_use]
    pub const fn bits(self) -> [bool; 5] {
        [self.spawn, self.time, self.random, self.io, self.remote]
    }

    /// Whether `parent` holds every capability `self` holds.
    #[must_use]
    pub const fn within(self, parent: Self) -> bool {
        let (a, b) = (self.bits(), parent.bits());
        let mut i = 0;
        while i < 5 {
            if a[i] && !b[i] {
                return false;
            }
            i += 1;
        }
        true
    }

    /// The capabilities either set holds.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        let (a, b) = (self.bits(), other.bits());
        Self::of([
            a[0] || b[0],
            a[1] || b[1],
            a[2] || b[2],
            a[3] || b[3],
            a[4] || b[4],
        ])
    }
}

/// The value of a [`CapSet`] type.
pub trait Caps {
    const MASK: Mask;
}

impl<const S: bool, const T: bool, const R: bool, const I: bool, const M: bool> Caps
    for CapSet<S, T, R, I, M>
{
    const MASK: Mask = Mask::of([S, T, R, I, M]);
}

/// The per-capability rule behind [`Within`]. Public only because [`Within`]'s impl names it; nothing outside this
/// crate can add a case, since both the type and the trait are this crate's.
#[doc(hidden)]
pub mod rule {
    /// One capability, held by the parent (`P`) and asked for by the child (`C`).
    pub struct Bit<const P: bool, const C: bool>;

    /// The child may hold a capability only if the parent does.
    pub trait Allowed {}

    impl Allowed for Bit<true, true> {}
    impl Allowed for Bit<true, false> {}
    impl Allowed for Bit<false, false> {}
}

use rule::{Allowed, Bit};

/// `Self` is within `P`: `P` holds every capability `Self` holds. There is no impl that adds one.
pub trait Within<P> {}

impl<
    const S: bool,
    const T: bool,
    const R: bool,
    const I: bool,
    const M: bool,
    const PS: bool,
    const PT: bool,
    const PR: bool,
    const PI: bool,
    const PM: bool,
> Within<CapSet<PS, PT, PR, PI, PM>> for CapSet<S, T, R, I, M>
where
    Bit<PS, S>: Allowed,
    Bit<PT, T>: Allowed,
    Bit<PR, R>: Allowed,
    Bit<PI, I>: Allowed,
    Bit<PM, M>: Allowed,
{
}

/// The capabilities as types, for [`Has`].
#[derive(Debug)]
pub struct Spawn;
#[derive(Debug)]
pub struct Time;
#[derive(Debug)]
pub struct Random;
#[derive(Debug)]
pub struct Io;
#[derive(Debug)]
pub struct Remote;

/// `Self` holds capability `K`.
pub trait Has<K> {}

impl<const T: bool, const R: bool, const I: bool, const M: bool> Has<Spawn>
    for CapSet<true, T, R, I, M>
{
}
impl<const S: bool, const R: bool, const I: bool, const M: bool> Has<Time>
    for CapSet<S, true, R, I, M>
{
}
impl<const S: bool, const T: bool, const I: bool, const M: bool> Has<Random>
    for CapSet<S, T, true, I, M>
{
}
impl<const S: bool, const T: bool, const R: bool, const M: bool> Has<Io>
    for CapSet<S, T, R, true, M>
{
}
impl<const S: bool, const T: bool, const R: bool, const I: bool> Has<Remote>
    for CapSet<S, T, R, I, true>
{
}

/// The node roles of `fmined` (§26.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    Site,
    Regional,
    Enterprise,
    Relay,
}

impl Role {
    pub const ALL: [Self; 4] = [Self::Site, Self::Regional, Self::Enterprise, Self::Relay];
}

/// How a region restarts its children when one fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Supervisor {
    /// The failed child and every child started after it.
    RestForOne,
    /// The failed child alone.
    OneForOne,
    /// Every child.
    OneForAll,
}

/// How many of a region a node runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instances {
    One,
    /// One per value of the named key, such as `cell` for `LedgerWriterRegion{cell}*`.
    PerKey(&'static str),
    /// Any number, with no key (`EstimationRunRegion*`).
    Many,
}

/// A region: its place in [`RegionKind`] and its capability set as a type.
pub trait Region {
    const KIND: RegionKind;
    type Caps: Caps;
}

/// One row of the region tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionSpec {
    pub kind: RegionKind,
    /// `None` for the process root.
    pub parent: Option<RegionKind>,
    pub caps: Mask,
    /// How it restarts its children, as the plan names it; `None` where it names none (the root and the leaves).
    pub supervisor: Option<Supervisor>,
    pub instances: Instances,
    /// The one role that runs it, or `None` for every role.
    pub only: Option<Role>,
}

const fn bit(digit: u8) -> bool {
    digit != 0
}

macro_rules! regions {
    ($($ty:ident = $kind:ident < $parent:ident: [$s:literal, $t:literal, $r:literal, $i:literal, $m:literal],
       $sup:expr, $inst:expr, $only:expr;)*) => {
        /// The regions of §26.6, one variant per row.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum RegionKind { $($kind),* }

        $(
            #[doc = concat!("The `", stringify!($ty), "` of §26.6.")]
            #[derive(Debug, Clone, Copy)]
            pub struct $ty;

            impl Region for $ty {
                const KIND: RegionKind = RegionKind::$kind;
                type Caps = CapSet<{ bit($s) }, { bit($t) }, { bit($r) }, { bit($i) }, { bit($m) }>;
            }

            // The edge to the parent, checked when the crate compiles: the region's set is within its parent's.
            const _: () = {
                const fn edge<C: Within<P>, P>() {}
                edge::<<$ty as Region>::Caps, <$parent as Region>::Caps>();
            };
        )*

        /// Every region, parents before children, in the plan's order.
        pub const REGIONS: &[RegionSpec] = &[$(RegionSpec {
            kind: RegionKind::$kind,
            parent: if matches!(RegionKind::$kind, RegionKind::Process) {
                None
            } else {
                Some(<$parent as Region>::KIND)
            },
            caps: Mask::of([bit($s), bit($t), bit($r), bit($i), bit($m)]),
            supervisor: $sup,
            instances: $inst,
            only: $only,
        }),*];
    };
}

use Instances::{Many, One, PerKey};
use Supervisor::{OneForAll, OneForOne, RestForOne};

// Type = kind < parent: [SPAWN, TIME, RANDOM, IO, REMOTE], supervisor, instances, role. Leaf rows are the plan's;
// an interior row is the union of its children's.
regions! {
    ProcessRegion = Process < ProcessRegion: [1, 1, 1, 1, 1], None, One, None;
    NodeRegion = Node < ProcessRegion: [1, 1, 0, 1, 1], Some(RestForOne), One, None;
    AuthorityRegion = Authority < NodeRegion: [0, 1, 0, 1, 0], Some(RestForOne), One, None;
    LedgerWriterRegion = LedgerWriter < AuthorityRegion: [0, 1, 0, 1, 0], None, PerKey("cell"), None;
    ObjectStoreRegion = ObjectStore < AuthorityRegion: [0, 0, 0, 1, 0], None, One, None;
    IngestRegion = Ingest < NodeRegion: [0, 1, 0, 1, 0], Some(OneForOne), One, Some(Role::Site);
    TelemetryRegion = Telemetry < IngestRegion: [0, 1, 0, 1, 0], None, PerKey("source"), Some(Role::Site);
    ImportQuarantineRegion = ImportQuarantine < IngestRegion: [0, 0, 0, 1, 0], None, PerKey("fmt"),
        Some(Role::Site);
    ComputeRegion = Compute < NodeRegion: [1, 0, 0, 0, 0], Some(OneForOne), One, None;
    LawRegion = Law < ComputeRegion: [0, 0, 0, 0, 0], None, One, None;
    EstimationRunRegion = EstimationRun < ComputeRegion: [1, 0, 0, 0, 0], None, Many, None;
    ProjectionRegion = Projection < NodeRegion: [1, 0, 0, 1, 0], None, One, None;
    SyncRegion = Sync < NodeRegion: [1, 1, 0, 1, 1], Some(OneForAll), One, None;
    PeerSessionRegion = PeerSession < SyncRegion: [1, 1, 0, 1, 1], None, PerKey("peer"), None;
    TransferRegion = Transfer < SyncRegion: [0, 1, 0, 1, 1], None, PerKey("root"), None;
    FinanceBridgeRegion = FinanceBridge < NodeRegion: [0, 1, 0, 1, 0], None, One, Some(Role::Enterprise);
    EffectRegion = Effect < NodeRegion: [0, 1, 0, 0, 0], None, One, None;
    OperationsRegion = Operations < NodeRegion: [1, 1, 0, 1, 0], None, One, None;
}

impl RegionKind {
    /// This region's row.
    #[must_use]
    pub fn spec(self) -> &'static RegionSpec {
        // `REGIONS` holds one row per variant, in variant order.
        &REGIONS[self as usize]
    }
}

/// The regions a node of `role` runs, parents before children.
#[must_use]
pub fn profile(role: Role) -> Vec<RegionSpec> {
    REGIONS
        .iter()
        .filter(|r| r.only.is_none_or(|only| only == role))
        .copied()
        .collect()
}

/// What code running in a region may do, as the type `C`. It narrows and never widens.
#[derive(Debug)]
pub struct Cx<C> {
    kind: RegionKind,
    caps: PhantomData<C>,
}

impl Cx<<ProcessRegion as Region>::Caps> {
    /// The process root, which holds every capability: the one source of ambient authority. Only the process
    /// entry point may call it. `xtask check-caps` bans the name outside this crate, so other code only receives a
    /// context and narrows it.
    #[must_use]
    pub const fn ambient_root() -> Self {
        Self {
            kind: RegionKind::Process,
            caps: PhantomData,
        }
    }
}

impl<C: Caps> Cx<C> {
    /// The region this context belongs to.
    #[must_use]
    pub const fn region(&self) -> RegionKind {
        self.kind
    }

    /// The capabilities, as values.
    #[must_use]
    pub const fn caps(&self) -> Mask {
        C::MASK
    }

    /// The context of region `R`, which compiles only when `R`'s set is within this one's.
    ///
    /// ```compile_fail,E0277
    /// use fmine_runtime::region::{ComputeRegion, Cx, LawRegion, NodeRegion, ProjectionRegion};
    /// // A law region holds nothing, so it cannot open the projection region, which holds IO.
    /// let law = Cx::ambient_root().open::<NodeRegion>().open::<ComputeRegion>().open::<LawRegion>();
    /// let _ = law.open::<ProjectionRegion>();
    /// ```
    #[must_use]
    pub fn open<R: Region>(&self) -> Cx<R::Caps>
    where
        R::Caps: Within<C>,
    {
        Cx {
            kind: R::KIND,
            caps: PhantomData,
        }
    }

    /// This region's context with fewer capabilities, as for a call into an engine (layers K and E get
    /// `CapSet<0,0,0,0,0>`, or SPAWN alone for estimation tiles). It compiles only when `D` is within `C`.
    ///
    /// ```compile_fail,E0277
    /// use fmine_runtime::region::{AuthorityRegion, CapSet, Cx, NodeRegion, ObjectStoreRegion};
    /// // The object store has no TIME, so its context cannot be widened to the ledger writer's.
    /// let node = Cx::ambient_root().open::<NodeRegion>();
    /// let store = node.open::<AuthorityRegion>().open::<ObjectStoreRegion>();
    /// let _ = store.narrow::<CapSet<false, true, false, true, false>>();
    /// ```
    #[must_use]
    pub fn narrow<D: Caps + Within<C>>(&self) -> Cx<D> {
        Cx {
            kind: self.kind,
            caps: PhantomData,
        }
    }

    /// The host wall clock, on a context holding TIME.
    ///
    /// ```compile_fail,E0277
    /// use fmine_runtime::region::{ComputeRegion, Cx, EstimationRunRegion, NodeRegion};
    /// // An estimation run gets its times as inputs; it has no clock.
    /// let compute = Cx::ambient_root().open::<NodeRegion>().open::<ComputeRegion>();
    /// let _ = compute.open::<EstimationRunRegion>().clock();
    /// ```
    #[must_use]
    pub fn clock(&self) -> HostWallClock
    where
        C: Has<Time>,
    {
        HostWallClock
    }

    /// Runs `command` through [`output_with_input`], on a context holding IO.
    ///
    /// ```compile_fail,E0277
    /// use fmine_runtime::region::{Cx, EffectRegion, NodeRegion};
    /// // The effect region prepares documents and never actuates: it has no IO.
    /// let effect = Cx::ambient_root().open::<NodeRegion>().open::<EffectRegion>();
    /// let _ = effect.run(&mut std::process::Command::new("true"), b"", 16);
    /// ```
    ///
    /// # Errors
    /// As [`output_with_input`].
    pub fn run(
        &self,
        command: &mut Command,
        input: &[u8],
        limit: usize,
    ) -> Result<PipedOutput, ProcessError>
    where
        C: Has<Io>,
    {
        output_with_input(command, input, limit)
    }
}

/// Deterministic production budget parameters matching plan §26.7 defaults (`NB-20.1`).
#[must_use]
pub const fn default_budget_params() -> Params {
    Params {
        estimation_deadline_ns: 4 * 3_600 * 1_000_000_000,
        estimation_blocks: 100_000,
        estimation_realizations: 100,
        peer_window_ns: 60 * 1_000_000_000,
        peer_window_bytes: 64 * (1 << 20),
        fa_build: FaBuild::Release,
    }
}

/// Structured audit record emitted for every [`RegionHost`] lifecycle transition (`NB-20.1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionTransition {
    pub seq: u64,
    pub at_ns: u64,
    pub action: &'static str,
    pub scope_id: String,
    pub region: RegionKind,
    pub verdict: &'static str,
    pub detail: String,
}

impl RegionTransition {
    /// Render this transition as one deterministic JSONL line for structured observability.
    #[must_use]
    pub fn to_jsonl(&self) -> String {
        format!(
            "{{\"seq\":{},\"at_ns\":{},\"action\":\"{}\",\"scope_id\":\"{}\",\"region\":\"{:?}\",\"verdict\":\"{}\",\"detail\":\"{}\"}}",
            self.seq,
            self.at_ns,
            self.action,
            escape_json_str(&self.scope_id),
            self.region,
            self.verdict,
            escape_json_str(&self.detail),
        )
    }
}

fn escape_json_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Metadata tracked for one currently active child scope inside [`RegionHost`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveScope {
    pub scope_id: String,
    pub region: RegionKind,
    pub parent_scope: Option<String>,
    pub caps: Mask,
    pub opened_at_ns: u64,
    pub ops_executed: u64,
}

/// Typed errors raised by [`RegionHost`] (`NB-20.1`, `INT-AS-001` criterion 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegionHostError {
    RoleMismatch {
        role: Role,
        region: RegionKind,
    },
    CapabilityEscalation {
        parent_scope: String,
        parent_region: RegionKind,
        child_region: RegionKind,
    },
    ParentScopeMissing {
        parent_scope: String,
    },
    ScopeAlreadyOpen {
        scope_id: String,
    },
    ScopeNotOpen {
        scope_id: String,
    },
    ScopeRegionMismatch {
        scope_id: String,
        expected: RegionKind,
        actual: RegionKind,
    },
    UnclosedChildren {
        scope_id: String,
        children: Vec<String>,
    },
    BudgetExhausted {
        region: RegionKind,
        exhausted: Exhausted,
    },
    BudgetInvalid {
        region: RegionKind,
        error: BudgetError,
    },
    ObligationLeak(ObligationError),
}

impl RegionHostError {
    /// Plan §30.1 exit code when this error surfaces to CLI/IPC (`6` for `RefuseBatch`, `9` for
    /// `Reconcile`, `6` for `ObligationLeak`).
    #[must_use]
    pub const fn exit_code(&self) -> Option<u8> {
        match self {
            Self::BudgetExhausted { exhausted, .. } => exhausted.on_exhaust.exit_code(),
            Self::ObligationLeak(_) => Some(6),
            _ => None,
        }
    }
}

impl fmt::Display for RegionHostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RoleMismatch { role, region } => {
                write!(f, "region {region:?} is not permitted on role {role:?}")
            }
            Self::CapabilityEscalation {
                parent_scope,
                parent_region,
                child_region,
            } => write!(
                f,
                "capability escalation refused: {child_region:?} is not within parent scope '{parent_scope}' ({parent_region:?})"
            ),
            Self::ParentScopeMissing { parent_scope } => {
                write!(f, "parent region scope '{parent_scope}' is not open")
            }
            Self::ScopeAlreadyOpen { scope_id } => {
                write!(f, "region scope '{scope_id}' is already open")
            }
            Self::ScopeNotOpen { scope_id } => {
                write!(f, "region scope '{scope_id}' is not open")
            }
            Self::ScopeRegionMismatch {
                scope_id,
                expected,
                actual,
            } => write!(
                f,
                "region scope '{scope_id}' is {actual:?}, expected {expected:?}"
            ),
            Self::UnclosedChildren { scope_id, children } => write!(
                f,
                "cannot close region scope '{scope_id}' with {} unclosed child scope(s): {}",
                children.len(),
                children.join(", ")
            ),
            Self::BudgetExhausted { region, exhausted } => write!(
                f,
                "region {region:?} exhausted {:?} budget (action {:?})",
                exhausted.limit, exhausted.on_exhaust
            ),
            Self::BudgetInvalid { region, error } => {
                write!(
                    f,
                    "region {region:?} budget clock/charge invalid: {error:?}"
                )
            }
            Self::ObligationLeak(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for RegionHostError {}

/// Live region lifecycle host executing, metering (`BudgetMeter`), cancelling, and draining
/// narrowed `Cx<CapSet>` child scopes (`NB-20.1`, `INT-AS-001` criterion 2).
///
/// Acquires the process capability root strictly inside `fmine-runtime` and narrows it down to
/// `NodeRegion` so callers in V/U layers never touch `Cx::ambient_root()` directly (`L-3`).
pub struct RegionHost {
    role: Role,
    node_cx: Cx<<NodeRegion as Region>::Caps>,
    allowed_regions: BTreeMap<RegionKind, RegionSpec>,
    budgets: BTreeMap<RegionKind, BudgetRow>,
    active_scopes: BTreeMap<String, ActiveScope>,
    transitions: Vec<RegionTransition>,
    next_seq: u64,
}

impl fmt::Debug for RegionHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegionHost")
            .field("role", &self.role)
            .field("active_scopes", &self.active_scopes.len())
            .field("transitions", &self.transitions.len())
            .finish()
    }
}

impl RegionHost {
    /// Construct a live [`RegionHost`] for `role` and validated §26.7 budget parameters.
    pub fn for_role(role: Role, params: &Params) -> Result<Self, BudgetError> {
        let rows = budget_table(params)?;
        let mut budgets = BTreeMap::new();
        for row in rows {
            budgets.insert(row.region, row);
        }
        let mut allowed_regions = BTreeMap::new();
        for spec in profile(role) {
            allowed_regions.insert(spec.kind, spec);
        }
        let node_cx = Cx::ambient_root().open::<NodeRegion>();
        Ok(Self {
            role,
            node_cx,
            allowed_regions,
            budgets,
            active_scopes: BTreeMap::new(),
            transitions: Vec::new(),
            next_seq: 0,
        })
    }

    #[must_use]
    pub const fn role(&self) -> Role {
        self.role
    }

    #[must_use]
    pub fn budget_for(&self, region: RegionKind) -> Option<BudgetRow> {
        self.budgets.get(&region).copied()
    }

    /// Build a fresh [`Meter`] for `region` met with `parent_budget` starting at `now_ns`.
    #[must_use]
    pub fn meter_for(&self, region: RegionKind, parent_budget: Budget, now_ns: u64) -> Meter {
        match self.budgets.get(&region) {
            Some(row) => row.meter(parent_budget, now_ns),
            None => Meter::start(parent_budget, OnExhaust::Cancel, now_ns),
        }
    }

    /// Open a supervised child region scope, checking role membership and monotonic capability
    /// narrowing (`child_caps.within(parent_caps)`).
    pub fn open_scope(
        &mut self,
        scope_id: impl Into<String>,
        region: RegionKind,
        parent_scope: Option<&str>,
        now_ns: u64,
    ) -> Result<(), RegionHostError> {
        let scope_id = scope_id.into();
        let Some(spec) = self.allowed_regions.get(&region).copied() else {
            return Err(RegionHostError::RoleMismatch {
                role: self.role,
                region,
            });
        };
        if self.active_scopes.contains_key(&scope_id) {
            return Err(RegionHostError::ScopeAlreadyOpen { scope_id });
        }
        let parent_mask = if let Some(parent_id) = parent_scope {
            let parent = self.active_scopes.get(parent_id).ok_or_else(|| {
                RegionHostError::ParentScopeMissing {
                    parent_scope: parent_id.to_string(),
                }
            })?;
            if !spec.caps.within(parent.caps) {
                return Err(RegionHostError::CapabilityEscalation {
                    parent_scope: parent_id.to_string(),
                    parent_region: parent.region,
                    child_region: region,
                });
            }
            parent.caps
        } else {
            if region != RegionKind::Node
                && region != RegionKind::Process
                && !spec.caps.within(self.node_cx.caps())
            {
                return Err(RegionHostError::CapabilityEscalation {
                    parent_scope: "Node".to_string(),
                    parent_region: RegionKind::Node,
                    child_region: region,
                });
            }
            self.node_cx.caps()
        };
        let _ = parent_mask;
        self.active_scopes.insert(
            scope_id.clone(),
            ActiveScope {
                scope_id: scope_id.clone(),
                region,
                parent_scope: parent_scope.map(ToOwned::to_owned),
                caps: spec.caps,
                opened_at_ns: now_ns,
                ops_executed: 0,
            },
        );
        self.record(now_ns, "open_scope", &scope_id, region, "PASS", "opened");
        Ok(())
    }

    /// Execute one operation inside an open typed region scope `R` using an existing [`Meter`],
    /// polling and charging `charge_cost` BEFORE invoking `f` so budget exhaustion returns
    /// `Err(RegionHostError::BudgetExhausted)` with zero mutation to authority state.
    pub fn run_in_meter<R, T, F>(
        &mut self,
        scope_id: &str,
        meter: &mut Meter,
        now_ns: u64,
        charge_cost: Option<u64>,
        f: F,
    ) -> Result<T, RegionHostError>
    where
        R: Region,
        R::Caps: Within<<NodeRegion as Region>::Caps>,
        F: FnOnce(Cx<R::Caps>, &mut Meter) -> Result<T, RegionHostError>,
    {
        let actual_region = self
            .active_scopes
            .get(scope_id)
            .ok_or_else(|| RegionHostError::ScopeNotOpen {
                scope_id: scope_id.to_string(),
            })?
            .region;
        if actual_region != R::KIND {
            return Err(RegionHostError::ScopeRegionMismatch {
                scope_id: scope_id.to_string(),
                expected: R::KIND,
                actual: actual_region,
            });
        }

        if let Err(stop) = meter.poll(now_ns) {
            return Err(self.handle_stop(scope_id, R::KIND, now_ns, stop));
        }
        if let Some(cost) = charge_cost
            && let Err(stop) = meter.charge(cost, now_ns)
        {
            return Err(self.handle_stop(scope_id, R::KIND, now_ns, stop));
        }

        let cx = self.node_cx.open::<R>();
        let result = f(cx, meter);
        if let Some(scope) = self.active_scopes.get_mut(scope_id) {
            scope.ops_executed = scope.ops_executed.saturating_add(1);
        }
        match &result {
            Ok(_) => self.record(now_ns, "run_metered", scope_id, R::KIND, "PASS", "executed"),
            Err(err) => self.record(
                now_ns,
                "run_metered",
                scope_id,
                R::KIND,
                "REFUSED",
                &err.to_string(),
            ),
        }
        result
    }

    /// Convenience wrapper creating a single-operation [`Meter`] met with `parent_budget`.
    pub fn run_metered<R, T, F>(
        &mut self,
        scope_id: &str,
        parent_budget: Budget,
        now_ns: u64,
        charge_cost: Option<u64>,
        f: F,
    ) -> Result<T, RegionHostError>
    where
        R: Region,
        R::Caps: Within<<NodeRegion as Region>::Caps>,
        F: FnOnce(Cx<R::Caps>, &mut Meter) -> Result<T, RegionHostError>,
    {
        let mut meter = self.meter_for(R::KIND, parent_budget, now_ns);
        self.run_in_meter::<R, T, F>(scope_id, &mut meter, now_ns, charge_cost, f)
    }

    fn handle_stop(
        &mut self,
        scope_id: &str,
        region: RegionKind,
        now_ns: u64,
        stop: Stop,
    ) -> RegionHostError {
        match stop {
            Stop::Exhausted(exhausted) => {
                let err = RegionHostError::BudgetExhausted { region, exhausted };
                self.record(
                    now_ns,
                    "budget_exhausted",
                    scope_id,
                    region,
                    "REFUSED",
                    &err.to_string(),
                );
                err
            }
            Stop::Invalid(error) => {
                let err = RegionHostError::BudgetInvalid { region, error };
                self.record(
                    now_ns,
                    "budget_invalid",
                    scope_id,
                    region,
                    "REFUSED",
                    &err.to_string(),
                );
                err
            }
        }
    }

    /// Cancel `scope_id` and every transitive child scope in deterministic leaf-before-parent
    /// order, draining them cleanly so zero orphaned scopes remain (`INT-AS-001` criterion 2).
    pub fn cancel_scope(&mut self, scope_id: &str, now_ns: u64) -> Vec<String> {
        let mut drained = Vec::new();
        self.drain_subtree(scope_id, now_ns, &mut drained);
        drained
    }

    fn drain_subtree(&mut self, scope_id: &str, now_ns: u64, drained: &mut Vec<String>) {
        let children: Vec<String> = self
            .active_scopes
            .values()
            .filter(|s| s.parent_scope.as_deref() == Some(scope_id))
            .map(|s| s.scope_id.clone())
            .collect();
        for child in children {
            self.drain_subtree(&child, now_ns, drained);
        }
        if let Some(removed) = self.active_scopes.remove(scope_id) {
            self.record(
                now_ns,
                "cancel_scope",
                &removed.scope_id,
                removed.region,
                "PASS",
                "cancelled and drained",
            );
            drained.push(removed.scope_id);
        }
    }

    /// Close `scope_id` cleanly, refusing if any child scope remains open (`UnclosedChildren`) or
    /// if `obligations` still holds open obligations owned by this scope's region (`PO-BED-5`).
    pub fn close_scope(
        &mut self,
        scope_id: &str,
        obligations: Option<&ObligationRegistry>,
        now_ns: u64,
    ) -> Result<(), RegionHostError> {
        let Some(scope) = self.active_scopes.get(scope_id) else {
            return Err(RegionHostError::ScopeNotOpen {
                scope_id: scope_id.to_string(),
            });
        };
        let region = scope.region;
        let open_children: Vec<String> = self
            .active_scopes
            .values()
            .filter(|s| s.parent_scope.as_deref() == Some(scope_id))
            .map(|s| s.scope_id.clone())
            .collect();
        if !open_children.is_empty() {
            return Err(RegionHostError::UnclosedChildren {
                scope_id: scope_id.to_string(),
                children: open_children,
            });
        }
        if let Some(reg) = obligations
            && let Err(leak) = reg.check_region_close(region)
        {
            self.record(
                now_ns,
                "close_scope",
                scope_id,
                region,
                "REFUSED",
                &leak.to_string(),
            );
            return Err(RegionHostError::ObligationLeak(leak));
        }
        self.active_scopes.remove(scope_id);
        self.record(now_ns, "close_scope", scope_id, region, "PASS", "closed");
        Ok(())
    }

    /// Drain all active scopes in leaf-before-parent order, checking `obligations` on each close.
    /// Returns the list of closed scope IDs; guarantees `active_count() == 0` when `Ok`.
    pub fn drain_all(
        &mut self,
        obligations: Option<&ObligationRegistry>,
        now_ns: u64,
    ) -> Result<Vec<String>, RegionHostError> {
        let mut closed = Vec::new();
        while !self.active_scopes.is_empty() {
            let parents_with_children: std::collections::BTreeSet<String> = self
                .active_scopes
                .values()
                .filter_map(|s| s.parent_scope.clone())
                .collect();
            let leaves: Vec<String> = self
                .active_scopes
                .keys()
                .filter(|id| !parents_with_children.contains(*id))
                .cloned()
                .collect();
            if leaves.is_empty() {
                break;
            }
            for leaf in leaves {
                self.close_scope(&leaf, obligations, now_ns)?;
                closed.push(leaf);
            }
        }
        Ok(closed)
    }

    #[must_use]
    pub fn is_scope_open(&self, scope_id: &str) -> bool {
        self.active_scopes.contains_key(scope_id)
    }

    #[must_use]
    pub fn active_count(&self) -> usize {
        self.active_scopes.len()
    }

    #[must_use]
    pub fn active_scope_ids(&self) -> Vec<String> {
        self.active_scopes.keys().cloned().collect()
    }

    #[must_use]
    pub fn transitions(&self) -> &[RegionTransition] {
        &self.transitions
    }

    fn record(
        &mut self,
        at_ns: u64,
        action: &'static str,
        scope_id: &str,
        region: RegionKind,
        verdict: &'static str,
        detail: &str,
    ) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.transitions.push(RegionTransition {
            seq,
            at_ns,
            action,
            scope_id: scope_id.to_string(),
            region,
            verdict,
            detail: detail.to_string(),
        });
    }
}

#[cfg(test)]
mod tests;
