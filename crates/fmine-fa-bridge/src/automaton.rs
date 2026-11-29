//! Table-driven posting-slot protocol automaton and `§26.9 A1` verifier
//! (`registries/automata/posting.toml`, `BD-214`, `PO-BED-4`, `PO-BED-5`, `PO-BED-9`,
//! `ADR-ERP-MIRROR-01`).
//!
//! Every runtime transition passes through [`PostingAutomaton::step`]; there are no ad-hoc state
//! flips anywhere in the bridge. [`check_a1`] statically verifies all five `§26.9 A1` checks plus
//! `ADR-ERP-MIRROR-01` ERP-branch isolation (`PlannedAtFa` and `Committed` unreachable in `erp`
//! mode) and `PO-BED-4` (`live_originals <= 1`).
//!
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::fs;
use std::path::Path;

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_registry::books::LedgerOfRecord;
use fmine_registry::toml_subset::{TomlField, TomlRow, TomlValue, parse_subset};

/// Relative path from the workspace root to the posting-slot automaton registry.
pub const POSTING_AUTOMATON_REL_PATH: &str = "registries/automata/posting.toml";

/// Expected `schema_version` of `registries/automata/posting.toml`.
pub const AUTOMATON_SCHEMA_VERSION: i64 = 1;

/// Accounting mode under which a posting slot executes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AutomatonMode {
    /// `ledger_of_record = "fa"`.
    Fa,
    /// `ledger_of_record = "erp:<system>"`.
    Erp,
}

impl AutomatonMode {
    /// Derives the automaton mode from a validated [`LedgerOfRecord`].
    #[must_use]
    pub const fn from_ledger_of_record(mode: &LedgerOfRecord) -> Self {
        match mode {
            LedgerOfRecord::Fa => Self::Fa,
            LedgerOfRecord::Erp(_) => Self::Erp,
        }
    }

    /// Stable string tag (`"fa"` or `"erp"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fa => "fa",
            Self::Erp => "erp",
        }
    }
}

/// Guard or state-scope mode declaration inside `posting.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ModeScope {
    Any,
    Fa,
    Erp,
}

impl ModeScope {
    fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "any" => Ok(Self::Any),
            "fa" => Ok(Self::Fa),
            "erp" => Ok(Self::Erp),
            other => Err(format!(
                "invalid mode '{other}'; expected 'any', 'fa' or 'erp'"
            )),
        }
    }

    /// Returns `true` if `mode` satisfies this guard/scope.
    #[must_use]
    pub const fn admits(self, mode: AutomatonMode) -> bool {
        match (self, mode) {
            (Self::Any, _) | (Self::Fa, AutomatonMode::Fa) | (Self::Erp, AutomatonMode::Erp) => {
                true
            }
            (Self::Fa, AutomatonMode::Erp) | (Self::Erp, AutomatonMode::Fa) => false,
        }
    }
}

/// Lifecycle kind of a state in `posting.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StateKind {
    /// Entry state of every slot (`Planned`); non-terminal with cancel edge.
    Initial,
    /// In-flight state requiring at least one forward edge and one cancel edge.
    NonTerminal,
    /// Quiescent live committed state (`Committed`); zero live obligations, may open `Drift`.
    TerminalLive,
    /// Final absorbing state with zero live obligations.
    Terminal,
}

impl StateKind {
    fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "initial" => Ok(Self::Initial),
            "non_terminal" => Ok(Self::NonTerminal),
            "terminal_live" => Ok(Self::TerminalLive),
            "terminal" => Ok(Self::Terminal),
            other => Err(format!(
                "invalid state kind '{other}'; expected 'initial', 'non_terminal', 'terminal_live' or 'terminal'"
            )),
        }
    }

    /// Returns `true` for `Initial` and `NonTerminal` (in-flight states requiring forward + cancel edges).
    #[must_use]
    pub const fn is_in_flight(self) -> bool {
        matches!(self, Self::Initial | Self::NonTerminal)
    }

    /// Returns `true` for `Terminal` and `TerminalLive` (quiescent states requiring 0 live obligations).
    #[must_use]
    pub const fn is_quiescent(self) -> bool {
        matches!(self, Self::Terminal | Self::TerminalLive)
    }
}

/// One declared `[[state]]` row from `posting.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateSpec {
    pub name: String,
    pub kind: StateKind,
    pub mode_scope: ModeScope,
}

/// One declared `[[transition]]` row from `posting.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitionSpec {
    pub from: String,
    pub event: String,
    pub to: String,
    pub guard_mode: ModeScope,
    pub is_cancel: bool,
    pub reserve: Option<String>,
    pub commit: Option<String>,
    pub abort: Option<String>,
    pub grants_live_original: bool,
}

/// Errors encountered while loading or parsing `posting.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomatonLoadError {
    pub detail: String,
}

impl fmt::Display for AutomatonLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "posting automaton load error: {}", self.detail)
    }
}

impl std::error::Error for AutomatonLoadError {}

/// Compiled, table-driven posting-slot automaton loaded from `registries/automata/posting.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostingAutomaton {
    pub schema_version: i64,
    pub automaton_id: String,
    pub initial_state: String,
    pub states: BTreeMap<String, StateSpec>,
    pub transitions: Vec<TransitionSpec>,
}

/// Per-obligation Petri accounting counters (`reserved == committed + aborted + live`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ObligationCounts {
    pub reserved: u64,
    pub committed: u64,
    pub aborted: u64,
    pub live: u64,
}

impl ObligationCounts {
    /// Petri token-conservation law (`§26.9 A1`): `reserved == committed + aborted + live`.
    #[must_use]
    pub const fn conserved(self) -> bool {
        match self.committed.checked_add(self.aborted) {
            Some(done) => match done.checked_add(self.live) {
                Some(total) => total == self.reserved,
                None => false,
            },
            None => false,
        }
    }
}

/// Runtime obligation ledger tracking every obligation kind on a single posting slot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ObligationLedger {
    pub by_kind: BTreeMap<String, ObligationCounts>,
}

impl ObligationLedger {
    /// Total live obligations currently open across all obligation kinds.
    #[must_use]
    pub fn total_live(&self) -> u64 {
        self.by_kind.values().map(|c| c.live).sum()
    }

    /// Returns `true` iff every obligation kind satisfies `reserved == committed + aborted + live`.
    #[must_use]
    pub fn all_conserved(&self) -> bool {
        self.by_kind.values().all(|c| c.conserved())
    }

    fn apply(
        &mut self,
        commit: Option<&str>,
        abort: Option<&str>,
        reserve: Option<&str>,
    ) -> Result<(), Refusal> {
        if let Some(kind) = commit {
            let entry = self.by_kind.entry(kind.to_string()).or_default();
            if entry.live == 0 {
                return Err(Refusal::new(
                    RefusalCode::Conservation101,
                    format!("cannot commit obligation '{kind}' with 0 live tokens"),
                ));
            }
            entry.live -= 1;
            entry.committed += 1;
        }
        if let Some(kind) = abort {
            let entry = self.by_kind.entry(kind.to_string()).or_default();
            if entry.live == 0 {
                return Err(Refusal::new(
                    RefusalCode::Conservation101,
                    format!("cannot abort obligation '{kind}' with 0 live tokens"),
                ));
            }
            entry.live -= 1;
            entry.aborted += 1;
        }
        if let Some(kind) = reserve {
            let entry = self.by_kind.entry(kind.to_string()).or_default();
            entry.reserved += 1;
            entry.live += 1;
        }
        if !self.all_conserved() {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                "Petri obligation conservation invariant violated",
            ));
        }
        Ok(())
    }
}

/// One deterministic entry in a slot's append-only transition log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitionLogEntry {
    pub step_index: u64,
    pub from: String,
    pub event: String,
    pub to: String,
    pub mode: AutomatonMode,
    pub commit: Option<String>,
    pub abort: Option<String>,
    pub reserve: Option<String>,
    pub step_digest: [u8; 32],
}

/// Live state of a single posting slot driven exclusively via [`PostingAutomaton::step`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotRuntime {
    pub mode: AutomatonMode,
    pub state: String,
    pub obligations: ObligationLedger,
    /// Number of live `Original` entries committed in this slot (`PO-BED-4`: always `<= 1`).
    pub live_originals: u64,
    pub log: Vec<TransitionLogEntry>,
    pub trace_digest: [u8; 32],
}

/// Result of statically verifying all five `§26.9 A1` checks on a [`PostingAutomaton`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A1Report {
    pub states_total: usize,
    pub transitions_total: usize,
    pub reachable_states: usize,
    pub fa_reachable_states: usize,
    pub erp_reachable_states: usize,
    pub non_terminal_states: usize,
    pub max_live_obligations: u64,
    pub max_live_originals: u64,
}

impl A1Report {
    /// Canonical JSON check log line printed by `xtask check-all`.
    #[must_use]
    pub fn log_line(&self) -> String {
        format!(
            "{{\"check\":\"a1-posting\",\"states\":{},\"transitions\":{},\"reachable\":{},\
             \"fa_reachable\":{},\"erp_reachable\":{},\"non_terminal\":{},\"max_live_obligations\":{},\
             \"max_live_originals\":{}}}",
            self.states_total,
            self.transitions_total,
            self.reachable_states,
            self.fa_reachable_states,
            self.erp_reachable_states,
            self.non_terminal_states,
            self.max_live_obligations,
            self.max_live_originals
        )
    }
}

impl PostingAutomaton {
    /// Loads and parses `<workspace_root>/registries/automata/posting.toml`.
    pub fn load_from_root(workspace_root: &Path) -> Result<Self, AutomatonLoadError> {
        let path = workspace_root.join(POSTING_AUTOMATON_REL_PATH);
        let text = fs::read_to_string(&path).map_err(|e| AutomatonLoadError {
            detail: format!("failed to read {}: {e}", path.display()),
        })?;
        Self::parse(&text)
    }

    /// Parses a `posting.toml` document using the strict TOML subset parser.
    pub fn parse(toml_text: &str) -> Result<Self, AutomatonLoadError> {
        let doc = parse_subset(toml_text).map_err(|e| AutomatonLoadError {
            detail: format!("TOML subset violation: {e}"),
        })?;

        let mut schema_version: Option<i64> = None;
        let mut automaton_id: Option<String> = None;
        let mut initial_state: Option<String> = None;

        for field in &doc.top {
            match field.key.as_str() {
                "schema_version" => match field.value {
                    TomlValue::Int(v) if v == AUTOMATON_SCHEMA_VERSION => schema_version = Some(v),
                    TomlValue::Int(v) => {
                        return Err(load_err(
                            field.line,
                            format!(
                                "unsupported schema_version {v} (expected {AUTOMATON_SCHEMA_VERSION})"
                            ),
                        ));
                    }
                    TomlValue::Str(_) => {
                        return Err(load_err(field.line, "schema_version must be integer 1"));
                    }
                },
                "automaton_id" => automaton_id = Some(expect_nonempty_str(field)?),
                "initial_state" => initial_state = Some(expect_nonempty_str(field)?),
                other => {
                    return Err(load_err(
                        field.line,
                        format!("unknown top-level key '{other}'"),
                    ));
                }
            }
        }

        let schema_version = schema_version
            .ok_or_else(|| load_err(1, "missing required top-level 'schema_version = 1'"))?;
        let automaton_id =
            automaton_id.ok_or_else(|| load_err(1, "missing required top-level 'automaton_id'"))?;
        let initial_state = initial_state
            .ok_or_else(|| load_err(1, "missing required top-level 'initial_state'"))?;

        let mut states = BTreeMap::new();
        let mut transitions = Vec::new();
        let mut seen_edges: BTreeSet<(String, String, ModeScope)> = BTreeSet::new();

        for row in &doc.rows {
            match row.table.as_str() {
                "state" => {
                    let st = parse_state_row(row)?;
                    if states.contains_key(&st.name) {
                        return Err(load_err(row.line, format!("duplicate state '{}'", st.name)));
                    }
                    states.insert(st.name.clone(), st);
                }
                "transition" => {
                    let tr = parse_transition_row(row)?;
                    let key = (tr.from.clone(), tr.event.clone(), tr.guard_mode);
                    if !seen_edges.insert(key) {
                        return Err(load_err(
                            row.line,
                            format!(
                                "duplicate transition ({}, {}, {:?})",
                                tr.from, tr.event, tr.guard_mode
                            ),
                        ));
                    }
                    transitions.push(tr);
                }
                other => {
                    return Err(load_err(
                        row.line,
                        format!(
                            "unexpected table '[[{other}]]' (expected 'state' or 'transition')"
                        ),
                    ));
                }
            }
        }

        // Validate deterministic lookup: for each concrete mode, (from, event) must have <= 1 transition.
        for mode in [AutomatonMode::Fa, AutomatonMode::Erp] {
            let mut mode_edges: BTreeSet<(&str, &str)> = BTreeSet::new();
            for tr in &transitions {
                if tr.guard_mode.admits(mode)
                    && !mode_edges.insert((tr.from.as_str(), tr.event.as_str()))
                {
                    return Err(load_err(
                        1,
                        format!(
                            "nondeterministic transition ({}, {}) in mode '{}'",
                            tr.from,
                            tr.event,
                            mode.as_str()
                        ),
                    ));
                }
            }
        }

        if !states.contains_key(&initial_state) {
            return Err(load_err(
                1,
                format!("initial_state '{initial_state}' is not declared in [[state]]"),
            ));
        }

        for tr in &transitions {
            if !states.contains_key(&tr.from) {
                return Err(load_err(
                    1,
                    format!("transition references undeclared from-state '{}'", tr.from),
                ));
            }
            if !states.contains_key(&tr.to) {
                return Err(load_err(
                    1,
                    format!("transition references undeclared to-state '{}'", tr.to),
                ));
            }
        }

        Ok(Self {
            schema_version,
            automaton_id,
            initial_state,
            states,
            transitions,
        })
    }

    /// Initializes a fresh [`SlotRuntime`] at `initial_state` with zero live obligations.
    #[must_use]
    pub fn new_slot(&self, mode: AutomatonMode) -> SlotRuntime {
        let mut enc = Encoder::new_frame(*b"AUTM", 1);
        enc.put_str(&self.automaton_id);
        enc.put_str(mode.as_str());
        enc.put_str(&self.initial_state);
        let init_digest = blake3_hash(&enc.finish()).0;

        SlotRuntime {
            mode,
            state: self.initial_state.clone(),
            obligations: ObligationLedger::default(),
            live_originals: 0,
            log: Vec::new(),
            trace_digest: init_digest,
        }
    }

    /// Lists all legal event labels from `(state, mode)` in canonical sorted order.
    #[must_use]
    pub fn allowed_events<'a>(&'a self, state: &str, mode: AutomatonMode) -> Vec<&'a str> {
        let mut events: Vec<&'a str> = self
            .transitions
            .iter()
            .filter(|t| t.from == state && t.guard_mode.admits(mode))
            .map(|t| t.event.as_str())
            .collect();
        events.sort_unstable();
        events
    }

    /// Single runtime transition function (`§26.9 A1`): advances `slot` strictly through the
    /// loaded transition table, enforcing mode guards, Petri obligation conservation, and
    /// `PO-BED-4` (`live_originals <= 1`). No ad-hoc state flips exist anywhere.
    pub fn step(&self, slot: &mut SlotRuntime, event: &str) -> Result<TransitionLogEntry, Refusal> {
        let matched = self
            .transitions
            .iter()
            .find(|t| t.from == slot.state && t.event == event && t.guard_mode.admits(slot.mode));

        let Some(tr) = matched else {
            // Distinguish mode-guard refusal (e.g. ERP slot attempting FA-only dry_run) from illegal event.
            let blocked_by_mode = self
                .transitions
                .iter()
                .find(|t| t.from == slot.state && t.event == event);
            if let Some(other) = blocked_by_mode {
                return Err(Refusal::new(
                    RefusalCode::Conservation101,
                    format!(
                        "automaton guard refused ({} --{}--> {}) in mode '{}' (transition requires {:?}; ADR-ERP-MIRROR-01)",
                        slot.state,
                        event,
                        other.to,
                        slot.mode.as_str(),
                        other.guard_mode
                    ),
                ));
            }
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "no transition from state '{}' on event '{}' in mode '{}'",
                    slot.state,
                    event,
                    slot.mode.as_str()
                ),
            ));
        };

        let next_originals = if tr.grants_live_original {
            slot.live_originals + 1
        } else {
            slot.live_originals
        };
        if next_originals > 1 {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "PO-BED-4 violation: slot would exceed 1 live Original ({next_originals}) on ({} --{}--> {})",
                    tr.from, tr.event, tr.to
                ),
            ));
        }

        // Validate obligation transition atomically on a cloned ledger before mutating slot.
        let mut next_obs = slot.obligations.clone();
        next_obs.apply(
            tr.commit.as_deref(),
            tr.abort.as_deref(),
            tr.reserve.as_deref(),
        )?;

        if let Some(st) = self.states.get(&tr.to)
            && st.kind.is_quiescent()
            && next_obs.total_live() != 0
        {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "PO-BED-5 violation: quiescent state '{}' entered with {} live obligations",
                    tr.to,
                    next_obs.total_live()
                ),
            ));
        }

        let step_index = slot.log.len() as u64;
        let mut enc = Encoder::new_frame(*b"AUTS", 1);
        enc.put_bytes(&slot.trace_digest);
        enc.put_u64(step_index);
        enc.put_str(slot.mode.as_str());
        enc.put_str(&tr.from);
        enc.put_str(&tr.event);
        enc.put_str(&tr.to);
        enc.put_str(tr.commit.as_deref().unwrap_or(""));
        enc.put_str(tr.abort.as_deref().unwrap_or(""));
        enc.put_str(tr.reserve.as_deref().unwrap_or(""));
        let step_digest = blake3_hash(&enc.finish()).0;

        let entry = TransitionLogEntry {
            step_index,
            from: tr.from.clone(),
            event: tr.event.clone(),
            to: tr.to.clone(),
            mode: slot.mode,
            commit: tr.commit.clone(),
            abort: tr.abort.clone(),
            reserve: tr.reserve.clone(),
            step_digest,
        };

        slot.state = tr.to.clone();
        slot.obligations = next_obs;
        slot.live_originals = next_originals;
        slot.trace_digest = step_digest;
        slot.log.push(entry.clone());

        Ok(entry)
    }

    /// Deterministically replays a recorded sequence of events from `initial_state` (`§26.9 A1` #5).
    pub fn replay(&self, mode: AutomatonMode, events: &[&str]) -> Result<SlotRuntime, Refusal> {
        let mut slot = self.new_slot(mode);
        for ev in events {
            self.step(&mut slot, ev)?;
        }
        Ok(slot)
    }
}

/// Runs all five `§26.9 A1` static verification checks plus `ADR-ERP-MIRROR-01` ERP isolation
/// and `PO-BED-4` (`live_originals <= 1`) over `automaton`.
pub fn check_a1(automaton: &PostingAutomaton) -> Result<A1Report, Vec<String>> {
    let mut errors = Vec::new();

    // Verify mode-scoped reachability and path-independent Petri live-obligation invariants via BFS.
    let (fa_states, fa_max_obs, fa_max_orig, fa_errs) = explore_mode(automaton, AutomatonMode::Fa);
    let (erp_states, erp_max_obs, erp_max_orig, erp_errs) =
        explore_mode(automaton, AutomatonMode::Erp);
    errors.extend(fa_errs);
    errors.extend(erp_errs);

    let reachable: BTreeSet<String> = fa_states.union(&erp_states).cloned().collect();

    // A1 Check 1: every declared state is reachable.
    for name in automaton.states.keys() {
        if !reachable.contains(name) {
            errors.push(format!("A1 reachability: state '{name}' is unreachable"));
        }
    }

    // ADR-ERP-MIRROR-01 invariant: ERP mode must never reach FA trunk states.
    for forbidden in ["PlannedAtFa", "Committed"] {
        if erp_states.contains(forbidden) {
            errors.push(format!(
                "ADR-ERP-MIRROR-01 violation: ERP mode can reach forbidden FA trunk state '{forbidden}'"
            ));
        }
    }

    // Check mode_scope consistency: FA-only states unreachable in ERP, ERP-only unreachable in FA.
    for (name, spec) in &automaton.states {
        if spec.mode_scope == ModeScope::Fa && erp_states.contains(name) {
            errors.push(format!(
                "mode scope violation: FA-only state '{name}' is reachable in ERP mode"
            ));
        }
        if spec.mode_scope == ModeScope::Erp && fa_states.contains(name) {
            errors.push(format!(
                "mode scope violation: ERP-only state '{name}' is reachable in FA mode"
            ));
        }
    }

    // A1 Check 2 & Check 3: every non-terminal (in-flight) state is non-dead AND has a cancel edge
    // in every mode that can reach it.
    let mut non_terminal_count = 0usize;
    for (name, spec) in &automaton.states {
        if !spec.kind.is_in_flight() {
            continue;
        }
        non_terminal_count += 1;

        for (mode, mode_reachable) in [
            (AutomatonMode::Fa, &fa_states),
            (AutomatonMode::Erp, &erp_states),
        ] {
            if !mode_reachable.contains(name) {
                continue;
            }
            let outgoing: Vec<&TransitionSpec> = automaton
                .transitions
                .iter()
                .filter(|t| t.from == *name && t.guard_mode.admits(mode))
                .collect();
            let has_forward = outgoing.iter().any(|t| !t.is_cancel);
            let has_cancel = outgoing.iter().any(|t| t.is_cancel);
            if !has_forward {
                errors.push(format!(
                    "A1 liveness: non-terminal state '{name}' is dead (no non-cancel edge in mode '{}')",
                    mode.as_str()
                ));
            }
            if !has_cancel {
                errors.push(format!(
                    "A1 cancellation: non-terminal state '{name}' has no cancel edge in mode '{}'",
                    mode.as_str()
                ));
            }
        }
    }

    // Terminal (strictly absorbing) states must have no outgoing edges.
    for (name, spec) in &automaton.states {
        if spec.kind == StateKind::Terminal && automaton.transitions.iter().any(|t| t.from == *name)
        {
            errors.push(format!(
                "A1 terminal: absorbing terminal state '{name}' must not have outgoing edges"
            ));
        }
    }

    if !errors.is_empty() {
        return Err(errors);
    }

    Ok(A1Report {
        states_total: automaton.states.len(),
        transitions_total: automaton.transitions.len(),
        reachable_states: reachable.len(),
        fa_reachable_states: fa_states.len(),
        erp_reachable_states: erp_states.len(),
        non_terminal_states: non_terminal_count,
        max_live_obligations: fa_max_obs.max(erp_max_obs),
        max_live_originals: fa_max_orig.max(erp_max_orig),
    })
}

/// Exhaustive BFS exploration for one [`AutomatonMode`], checking:
/// - path-independent live-obligation multiset at every reachable state (A1 Petri conservation),
/// - zero live obligations on quiescent (`Terminal` / `TerminalLive`) states (PO-BED-5),
/// - `live_originals <= 1` on every reachable path including cycles (PO-BED-4).
fn explore_mode(
    automaton: &PostingAutomaton,
    mode: AutomatonMode,
) -> (BTreeSet<String>, u64, u64, Vec<String>) {
    type LiveSet = BTreeMap<String, u64>;

    let mut errors = Vec::new();
    let mut state_live_invariant: BTreeMap<String, LiveSet> = BTreeMap::new();
    let mut visited: BTreeSet<(String, LiveSet, u64)> = BTreeSet::new();
    let mut queue: VecDeque<(String, LiveSet, u64)> = VecDeque::new();
    let mut max_live_obs = 0u64;
    let mut max_live_orig = 0u64;

    let init_live = LiveSet::new();
    state_live_invariant.insert(automaton.initial_state.clone(), init_live.clone());
    visited.insert((automaton.initial_state.clone(), init_live.clone(), 0));
    queue.push_back((automaton.initial_state.clone(), init_live, 0));

    while let Some((state, live, originals)) = queue.pop_front() {
        let total_live: u64 = live.values().sum();
        max_live_obs = max_live_obs.max(total_live);
        max_live_orig = max_live_orig.max(originals);

        if let Some(spec) = automaton.states.get(&state)
            && spec.kind.is_quiescent()
            && total_live != 0
        {
            errors.push(format!(
                "A1 Petri leak (mode '{}'): quiescent state '{}' reached with live obligations {:?}",
                mode.as_str(),
                state,
                live
            ));
        }

        for tr in automaton
            .transitions
            .iter()
            .filter(|t| t.from == state && t.guard_mode.admits(mode))
        {
            let mut next_live = live.clone();
            let mut valid = true;

            if let Some(ref kind) = tr.commit {
                match next_live.get_mut(kind) {
                    Some(cnt) if *cnt > 0 => {
                        *cnt -= 1;
                        if *cnt == 0 {
                            next_live.remove(kind);
                        }
                    }
                    _ => {
                        errors.push(format!(
                            "A1 Petri underflow (mode '{}'): ({} --{}--> {}) commits '{}' with 0 live",
                            mode.as_str(),
                            tr.from,
                            tr.event,
                            tr.to,
                            kind
                        ));
                        valid = false;
                    }
                }
            }
            if let Some(ref kind) = tr.abort {
                match next_live.get_mut(kind) {
                    Some(cnt) if *cnt > 0 => {
                        *cnt -= 1;
                        if *cnt == 0 {
                            next_live.remove(kind);
                        }
                    }
                    _ => {
                        errors.push(format!(
                            "A1 Petri underflow (mode '{}'): ({} --{}--> {}) aborts '{}' with 0 live",
                            mode.as_str(),
                            tr.from,
                            tr.event,
                            tr.to,
                            kind
                        ));
                        valid = false;
                    }
                }
            }
            if let Some(ref kind) = tr.reserve {
                *next_live.entry(kind.clone()).or_insert(0) += 1;
            }
            if !valid {
                continue;
            }

            let next_orig = if tr.grants_live_original {
                originals + 1
            } else {
                originals
            };
            if next_orig > 1 {
                errors.push(format!(
                    "PO-BED-4 violation (mode '{}'): ({} --{}--> {}) allows {} live Originals",
                    mode.as_str(),
                    tr.from,
                    tr.event,
                    tr.to,
                    next_orig
                ));
                continue;
            }

            if let Some(expected_live) = state_live_invariant.get(&tr.to) {
                if *expected_live != next_live {
                    errors.push(format!(
                        "A1 Petri inconsistency (mode '{}'): state '{}' reachable with both {:?} and {:?} via ({} --{}--> {})",
                        mode.as_str(),
                        tr.to,
                        expected_live,
                        next_live,
                        tr.from,
                        tr.event,
                        tr.to
                    ));
                    continue;
                }
            } else {
                state_live_invariant.insert(tr.to.clone(), next_live.clone());
            }

            let next_node = (tr.to.clone(), next_live, next_orig);
            if visited.insert(next_node.clone()) {
                queue.push_back(next_node);
            }
        }
    }

    let reachable_names: BTreeSet<String> = state_live_invariant.into_keys().collect();
    (reachable_names, max_live_obs, max_live_orig, errors)
}

fn parse_state_row(row: &TomlRow) -> Result<StateSpec, AutomatonLoadError> {
    for f in &row.fields {
        if !matches!(f.key.as_str(), "name" | "kind" | "mode_scope") {
            return Err(load_err(
                f.line,
                format!("unknown field '{}' in [[state]]", f.key),
            ));
        }
    }
    let name = required_str(row, "name")?;
    let kind_raw = required_str(row, "kind")?;
    let kind = StateKind::parse(&kind_raw).map_err(|e| load_err(row.line, e))?;
    let scope_raw = required_str(row, "mode_scope")?;
    let mode_scope = ModeScope::parse(&scope_raw).map_err(|e| load_err(row.line, e))?;
    Ok(StateSpec {
        name,
        kind,
        mode_scope,
    })
}

fn parse_transition_row(row: &TomlRow) -> Result<TransitionSpec, AutomatonLoadError> {
    for f in &row.fields {
        if !matches!(
            f.key.as_str(),
            "from"
                | "event"
                | "to"
                | "guard_mode"
                | "is_cancel"
                | "reserve"
                | "commit"
                | "abort"
                | "grants_live_original"
        ) {
            return Err(load_err(
                f.line,
                format!("unknown field '{}' in [[transition]]", f.key),
            ));
        }
    }
    let from = required_str(row, "from")?;
    let event = required_str(row, "event")?;
    let to = required_str(row, "to")?;
    let guard_raw = required_str(row, "guard_mode")?;
    let guard_mode = ModeScope::parse(&guard_raw).map_err(|e| load_err(row.line, e))?;
    let is_cancel = parse_yes_no(&required_str(row, "is_cancel")?, row.line, "is_cancel")?;
    let grants_live_original = match optional_str(row, "grants_live_original")? {
        Some(v) => parse_yes_no(&v, row.line, "grants_live_original")?,
        None => false,
    };
    let reserve = optional_str(row, "reserve")?;
    let commit = optional_str(row, "commit")?;
    let abort = optional_str(row, "abort")?;

    Ok(TransitionSpec {
        from,
        event,
        to,
        guard_mode,
        is_cancel,
        reserve,
        commit,
        abort,
        grants_live_original,
    })
}

fn parse_yes_no(raw: &str, line: usize, key: &str) -> Result<bool, AutomatonLoadError> {
    match raw {
        "yes" => Ok(true),
        "no" => Ok(false),
        other => Err(load_err(
            line,
            format!("field '{key}' must be 'yes' or 'no', got '{other}'"),
        )),
    }
}

fn required_str(row: &TomlRow, key: &str) -> Result<String, AutomatonLoadError> {
    let field = row
        .get(key)
        .ok_or_else(|| load_err(row.line, format!("missing required field '{key}'")))?;
    expect_nonempty_str(field)
}

fn optional_str(row: &TomlRow, key: &str) -> Result<Option<String>, AutomatonLoadError> {
    let Some(field) = row.get(key) else {
        return Ok(None);
    };
    match &field.value {
        TomlValue::Str(s) if s.trim().is_empty() => Ok(None),
        TomlValue::Str(s) => Ok(Some(s.clone())),
        TomlValue::Int(_) => Err(load_err(
            field.line,
            format!("field '{key}' must be a string"),
        )),
    }
}

fn expect_nonempty_str(field: &TomlField) -> Result<String, AutomatonLoadError> {
    match &field.value {
        TomlValue::Str(s) if !s.trim().is_empty() => Ok(s.clone()),
        TomlValue::Str(_) => Err(load_err(
            field.line,
            format!("field '{}' must not be empty", field.key),
        )),
        TomlValue::Int(_) => Err(load_err(
            field.line,
            format!("field '{}' must be a string", field.key),
        )),
    }
}

fn load_err(line: usize, detail: impl Into<String>) -> AutomatonLoadError {
    AutomatonLoadError {
        detail: format!("line {line}: {}", detail.into()),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use std::path::PathBuf;

    use fmine_core::rand::{PhiloxStream, RngKey};

    use super::*;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf()
    }

    #[test]
    fn test_workspace_posting_automaton_passes_all_a1_checks() {
        let automaton = PostingAutomaton::load_from_root(&workspace_root())
            .expect("registries/automata/posting.toml must parse");
        let report = check_a1(&automaton).expect("all five A1 checks must pass");
        assert_eq!(report.states_total, 17);
        assert_eq!(report.reachable_states, 17);
        assert_eq!(report.fa_reachable_states, 14);
        assert_eq!(report.erp_reachable_states, 8);
        assert_eq!(report.non_terminal_states, 9);
        assert_eq!(report.max_live_obligations, 1);
        assert_eq!(report.max_live_originals, 1);
        assert!(report.log_line().contains("\"check\":\"a1-posting\""));
    }

    #[test]
    fn test_erp_mode_refuses_fa_trunk_transitions_and_reaches_matched_or_exception() {
        let automaton = PostingAutomaton::load_from_root(&workspace_root()).expect("load");
        let mut slot = automaton.new_slot(AutomatonMode::Erp);
        automaton.step(&mut slot, "prepare").expect("prepare");
        automaton.step(&mut slot, "import").expect("import");
        automaton.step(&mut slot, "review").expect("review");

        // Attempting FA dry_run on an ERP slot is refused by the single table guard.
        let refusal = automaton
            .step(&mut slot, "dry_run")
            .expect_err("ERP mode must refuse dry_run");
        assert_eq!(refusal.code, "FMINE-REF-101");
        assert_eq!(refusal.exit_code, 3);
        assert_eq!(slot.state, "Reviewed");
        assert_eq!(slot.live_originals, 0);

        automaton.step(&mut slot, "hand_off").expect("hand_off");
        assert_eq!(slot.obligations.total_live(), 1);
        automaton
            .step(&mut slot, "match_in_erp")
            .expect("match_in_erp");
        assert_eq!(slot.state, "MatchedInErp");
        assert_eq!(slot.obligations.total_live(), 0);
        assert!(slot.obligations.all_conserved());
        assert_eq!(slot.live_originals, 0);
    }

    #[test]
    fn test_1000_seeded_philox_traces_replay_deterministically_and_conserve_obligations() {
        let automaton = PostingAutomaton::load_from_root(&workspace_root()).expect("load");

        for seed in 0u64..1_000 {
            let mode = if seed % 2 == 0 {
                AutomatonMode::Fa
            } else {
                AutomatonMode::Erp
            };
            let mut rng = PhiloxStream::new(RngKey {
                seed_root: seed,
                partition: 0xA1,
                domain: 1,
                var_group: 0,
                realization: 0,
                brick: 0,
            });
            let mut slot = automaton.new_slot(mode);
            let mut chosen_events: Vec<&str> = Vec::new();

            for _ in 0..24 {
                let allowed = automaton.allowed_events(&slot.state, mode);
                if allowed.is_empty() {
                    break;
                }
                let idx = (rng.next_u64() as usize) % allowed.len();
                let ev = allowed[idx];
                automaton.step(&mut slot, ev).expect("legal step must pass");
                chosen_events.push(ev);

                assert!(
                    slot.obligations.all_conserved(),
                    "seed {seed}: Petri obligation conservation violated"
                );
                assert!(
                    slot.obligations.total_live() <= 1,
                    "seed {seed}: Petri slot token bound <= 1 violated"
                );
                assert!(
                    slot.live_originals <= 1,
                    "seed {seed}: PO-BED-4 live_originals <= 1 violated"
                );
                if mode == AutomatonMode::Erp {
                    assert_ne!(slot.state, "PlannedAtFa");
                    assert_ne!(slot.state, "Committed");
                }
            }

            // Deterministic replay check (A1 #5, PO-BED-9).
            let replayed = automaton
                .replay(mode, &chosen_events)
                .expect("deterministic replay must match");
            assert_eq!(replayed.state, slot.state);
            assert_eq!(replayed.obligations, slot.obligations);
            assert_eq!(replayed.live_originals, slot.live_originals);
            assert_eq!(replayed.trace_digest, slot.trace_digest);
            assert_eq!(replayed.log, slot.log);
        }
    }

    #[test]
    fn test_a1_catches_unreachable_dead_uncancellable_leaky_and_erp_escape_mutations() {
        let base = PostingAutomaton::load_from_root(&workspace_root()).expect("load");

        // 1. Unreachable state mutation.
        let mut unreachable = base.clone();
        unreachable.states.insert(
            "Orphan".to_string(),
            StateSpec {
                name: "Orphan".to_string(),
                kind: StateKind::Terminal,
                mode_scope: ModeScope::Any,
            },
        );
        let errs = check_a1(&unreachable).expect_err("unreachable state must fail A1");
        assert!(errs.iter().any(|e| e.contains("unreachable")));

        // 2. Missing cancel edge mutation.
        let mut no_cancel = base.clone();
        no_cancel
            .transitions
            .retain(|t| !(t.from == "Prepared" && t.is_cancel));
        let errs = check_a1(&no_cancel).expect_err("missing cancel edge must fail A1");
        assert!(errs.iter().any(|e| e.contains("no cancel edge")));

        // 3. Dead non-terminal state mutation.
        let mut dead = base.clone();
        dead.transitions
            .retain(|t| !(t.from == "HandedToController" && !t.is_cancel));
        let errs = check_a1(&dead).expect_err("dead non-terminal state must fail A1");
        assert!(errs.iter().any(|e| e.contains("is dead")));

        // 4. Obligation leak on terminal state mutation.
        let mut leaky = base.clone();
        for tr in &mut leaky.transitions {
            if tr.from == "HandedToController" && tr.event == "match_in_erp" {
                tr.commit = None;
            }
        }
        let errs = check_a1(&leaky).expect_err("obligation leak into terminal state must fail A1");
        assert!(errs.iter().any(|e| e.contains("Petri leak")));

        // 5. ERP escape to PlannedAtFa mutation (ADR-ERP-MIRROR-01 violation).
        let mut erp_escape = base.clone();
        for tr in &mut erp_escape.transitions {
            if tr.from == "Reviewed" && tr.event == "dry_run" {
                tr.guard_mode = ModeScope::Any;
            }
        }
        let errs = check_a1(&erp_escape).expect_err("ERP escape to PlannedAtFa must fail A1");
        assert!(errs.iter().any(|e| e.contains("ADR-ERP-MIRROR-01")));
    }
}
