//! Determinism: BitwisePortable
//!
//! MNPI & joint-venture wall caveat compilation, wall-scoped query non-interference (`PO-SEC-1`),
//! monotone taint export guard (`PO-SEC-2`, `INV-007`), and hash-chained insider-list-ready
//! `AccessEvent` logging (`BD-093`, plan §31.1–§31.2).

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::{Confidentiality, LabelRegistry, VentureId, WallId};
use fmine_core::codec::Encoder;
use fmine_core::hash::sha256;
use fmine_evidence::RefusalCode;

use crate::AuthzError;
use crate::macaroon::{Caveat, FmKeyRing, Macaroon, PrincipalKind};

/// Embargo / disclosure lifecycle attached to sensitive exploration or assay records (§31.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisclosureState {
    /// Embargoed behind an MNPI wall since `since_ns`.
    Embargoed { wall: WallId, since_ns: i64 },
    /// Publicly released citing a filing or news-release reference and its valid time.
    Released {
        public_ref: String,
        released_at_ns: i64,
    },
}

/// Principal clearance compiled from a verified first-party macaroon before query expansion (§31).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledClearance {
    pub principal_kind: PrincipalKind,
    pub principal_id: String,
    pub clearance: Confidentiality,
    /// Only `PrincipalKind::Human` carrying `Caveat::MnpiRelease` may release embargoed rows.
    pub can_release_mnpi: bool,
    /// Whether the principal holds an explicit cross-venture capability (`Caveat::CrossVenture`).
    pub can_cross_venture: bool,
}

/// Compiles a verified first-party macaroon into a [`CompiledClearance`] against `registry` at `now_ns`.
pub fn compile_clearance(
    keyring: &FmKeyRing,
    token: &Macaroon,
    registry: &LabelRegistry,
    now_ns: i64,
) -> Result<CompiledClearance, AuthzError> {
    keyring.verify(token)?;

    let mut principal: Option<(PrincipalKind, String)> = None;
    let mut clearance = Confidentiality::public();
    let mut has_public_read_scope = false;
    let mut has_internal_scope = false;
    let mut wants_mnpi_release = false;
    let mut can_cross_venture = false;
    let mut issued_at_ns: Option<i64> = None;
    let mut expires_at_ns: Option<i64> = None;
    let mut ventures_claimed: BTreeSet<VentureId> = BTreeSet::new();

    for caveat in &token.caveats {
        match caveat {
            Caveat::Principal { kind, id } => {
                if id.is_empty()
                    || id.len() > 256
                    || id.trim() != id
                    || id.chars().any(char::is_control)
                {
                    return Err(AuthzError::SignatureInvalid {
                        detail: "malformed Principal caveat id".to_string(),
                    });
                }
                if principal.replace((*kind, id.clone())).is_some() {
                    return Err(AuthzError::SignatureInvalid {
                        detail: "multiple Principal caveats in clearance token".to_string(),
                    });
                }
            }
            Caveat::Scope(s) => {
                if s.is_empty() || s.len() > 128 || s.trim() != s || s.chars().any(char::is_control)
                {
                    return Err(AuthzError::SignatureInvalid {
                        detail: "malformed Scope caveat".to_string(),
                    });
                }
                if s == "public_read" {
                    has_public_read_scope = true;
                } else {
                    has_internal_scope = true;
                }
            }
            Caveat::Venture(v) => {
                let vid = registry
                    .venture(v)
                    .map_err(|_| AuthzError::VentureWallRefused {
                        detail: format!("unregistered venture caveat '{v}'"),
                    })?;
                ventures_claimed.insert(vid.clone());
                clearance = clearance.join(&Confidentiality::venture(vid));
            }
            Caveat::MnpiWall(w) => {
                let wid = registry.wall(w).map_err(|_| AuthzError::MnpiWallRefused {
                    detail: format!("unregistered MNPI wall caveat '{w}'"),
                })?;
                clearance = clearance.join(&Confidentiality::mnpi(wid));
            }
            Caveat::MnpiRelease => wants_mnpi_release = true,
            Caveat::CrossVenture => can_cross_venture = true,
            Caveat::IssuedAtNs(ns) => {
                issued_at_ns = Some(issued_at_ns.map_or(*ns, |prev| prev.max(*ns)));
            }
            Caveat::ExpiresAtNs(ns) => {
                expires_at_ns = Some(expires_at_ns.map_or(*ns, |prev| prev.min(*ns)));
            }
            _ => {}
        }
    }

    if let (Some(issued), Some(exp)) = (issued_at_ns, expires_at_ns)
        && issued > exp
    {
        return Err(AuthzError::TokenTemporalInvalid {
            detail: format!("contradictory token validity window: issued {issued} > expires {exp}"),
        });
    }
    if let Some(issued) = issued_at_ns
        && now_ns < issued
    {
        return Err(AuthzError::TokenTemporalInvalid {
            detail: format!("clearance token not yet valid: {now_ns} < {issued}"),
        });
    }
    if let Some(exp) = expires_at_ns
        && now_ns > exp
    {
        return Err(AuthzError::TokenTemporalInvalid {
            detail: format!("clearance token expired: {now_ns} > {exp}"),
        });
    }

    let (principal_kind, principal_id) = principal.ok_or_else(|| AuthzError::SignatureInvalid {
        detail: "clearance token missing Principal caveat".to_string(),
    })?;

    // §31.1: a public-lane (`public_read`) token may not carry private scopes, venture/MNPI walls,
    // `mnpi_release`, or `cross_venture` capabilities.
    if has_public_read_scope
        && (has_internal_scope || !clearance.is_public() || wants_mnpi_release || can_cross_venture)
    {
        return Err(AuthzError::MnpiWallRefused {
            detail: format!(
                "public_read token for principal '{principal_id}' cannot carry private scope or wall caveats"
            ),
        });
    }

    if has_internal_scope && clearance.is_public() {
        clearance = Confidentiality::internal();
    }

    // §31.2: holding multiple distinct venture clearances requires explicit CrossVenture capability.
    if ventures_claimed.len() > 1 && !can_cross_venture {
        return Err(AuthzError::VentureWallRefused {
            detail: format!(
                "principal '{principal_id}' claims {} ventures without cross_venture capability",
                ventures_claimed.len()
            ),
        });
    }

    // §31.1 / §30.4: only a human principal may hold `mnpi_release`.
    if wants_mnpi_release && principal_kind != PrincipalKind::Human {
        return Err(AuthzError::MnpiWallRefused {
            detail: format!(
                "non-human principal ({principal_kind:?} '{principal_id}') cannot hold mnpi_release"
            ),
        });
    }

    Ok(CompiledClearance {
        principal_kind,
        principal_id,
        clearance,
        can_release_mnpi: wants_mnpi_release,
        can_cross_venture,
    })
}

/// Kind of access recorded in the insider-list-ready [`AccessLog`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessAction {
    Query,
    ReadObject,
    PublicExport,
}

impl AccessAction {
    const fn tag(self) -> u8 {
        match self {
            Self::Query => 1,
            Self::ReadObject => 2,
            Self::PublicExport => 3,
        }
    }
}

/// Recorded disposition of an access attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessDecision {
    Allowed,
    Refused(RefusalCode),
}

/// One hash-chained entry in the insider-list-ready access audit log (§31.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessEvent {
    pub seq: u64,
    pub timestamp_ns: i64,
    pub principal_kind: PrincipalKind,
    pub principal_id: String,
    pub action: AccessAction,
    pub target_id: String,
    pub walls_touched: Vec<String>,
    pub ventures_touched: Vec<String>,
    pub decision: AccessDecision,
    pub prev_digest: [u8; 32],
    pub event_digest: [u8; 32],
}

/// Append-only hash-chained access log supporting insider-list audits per MNPI wall (§31.1).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AccessLog {
    events: Vec<AccessEvent>,
    head_digest: [u8; 32],
}

impl AccessLog {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            events: Vec::new(),
            head_digest: [0u8; 32],
        }
    }

    #[must_use]
    pub fn events(&self) -> &[AccessEvent] {
        &self.events
    }

    #[must_use]
    pub const fn head_digest(&self) -> [u8; 32] {
        self.head_digest
    }

    /// Appends a hash-chained `AccessEvent` and returns a reference to it.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        timestamp_ns: i64,
        clearance: &CompiledClearance,
        action: AccessAction,
        target_id: impl Into<String>,
        walls_touched: Vec<String>,
        ventures_touched: Vec<String>,
        decision: AccessDecision,
    ) -> &AccessEvent {
        let seq = (self.events.len() as u64) + 1;
        let target_id = target_id.into();
        let mut walls_touched = walls_touched;
        walls_touched.sort();
        walls_touched.dedup();
        let mut ventures_touched = ventures_touched;
        ventures_touched.sort();
        ventures_touched.dedup();
        let prev_digest = self.head_digest;
        let event_digest = compute_event_digest(
            seq,
            timestamp_ns,
            clearance.principal_kind,
            &clearance.principal_id,
            action,
            &target_id,
            &walls_touched,
            &ventures_touched,
            &decision,
            &prev_digest,
        );
        self.head_digest = event_digest;
        self.events.push(AccessEvent {
            seq,
            timestamp_ns,
            principal_kind: clearance.principal_kind,
            principal_id: clearance.principal_id.clone(),
            action,
            target_id,
            walls_touched,
            ventures_touched,
            decision,
            prev_digest,
            event_digest,
        });
        &self.events[self.events.len() - 1]
    }

    /// Recomputes every link in the chain and returns `true` iff every digest is intact.
    #[must_use]
    pub fn verify_chain(&self) -> bool {
        let mut expected_prev = [0u8; 32];
        for (idx, ev) in self.events.iter().enumerate() {
            if ev.seq != (idx as u64) + 1 || ev.prev_digest != expected_prev {
                return false;
            }
            let recomputed = compute_event_digest(
                ev.seq,
                ev.timestamp_ns,
                ev.principal_kind,
                &ev.principal_id,
                ev.action,
                &ev.target_id,
                &ev.walls_touched,
                &ev.ventures_touched,
                &ev.decision,
                &ev.prev_digest,
            );
            if recomputed != ev.event_digest {
                return false;
            }
            expected_prev = ev.event_digest;
        }
        expected_prev == self.head_digest
    }

    /// Returns all insider-list access events touching a specific MNPI wall id.
    #[must_use]
    pub fn events_for_wall(&self, wall_id: &str) -> Vec<&AccessEvent> {
        self.events
            .iter()
            .filter(|ev| ev.walls_touched.iter().any(|w| w == wall_id))
            .collect()
    }

    /// Returns all access events touching a specific joint venture id.
    #[must_use]
    pub fn events_for_venture(&self, venture_id: &str) -> Vec<&AccessEvent> {
        self.events
            .iter()
            .filter(|ev| ev.ventures_touched.iter().any(|v| v == venture_id))
            .collect()
    }

    /// Returns the deduplicated, sorted list of principal IDs that have an `Allowed` access event
    /// touching `wall_id` (insider-list-ready per-wall roster, plan §31.1).
    #[must_use]
    pub fn insider_principals_for_wall(&self, wall_id: &str) -> Vec<String> {
        let set: BTreeSet<String> = self
            .events
            .iter()
            .filter(|ev| {
                ev.decision == AccessDecision::Allowed
                    && ev.walls_touched.iter().any(|w| w == wall_id)
            })
            .map(|ev| ev.principal_id.clone())
            .collect();
        set.into_iter().collect()
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_event_digest(
    seq: u64,
    timestamp_ns: i64,
    principal_kind: PrincipalKind,
    principal_id: &str,
    action: AccessAction,
    target_id: &str,
    walls: &[String],
    ventures: &[String],
    decision: &AccessDecision,
    prev_digest: &[u8; 32],
) -> [u8; 32] {
    let mut enc = Encoder::new_frame(*b"ACEV", 1);
    enc.put_u64(seq);
    enc.put_i64(timestamp_ns);
    enc.put_u8(match principal_kind {
        PrincipalKind::Human => 1,
        PrincipalKind::Agent => 2,
        PrincipalKind::Service => 3,
    });
    enc.put_str(principal_id);
    enc.put_u8(action.tag());
    enc.put_str(target_id);
    enc.put_u32(walls.len() as u32);
    for w in walls {
        enc.put_str(w);
    }
    enc.put_u32(ventures.len() as u32);
    for v in ventures {
        enc.put_str(v);
    }
    match decision {
        AccessDecision::Allowed => enc.put_u8(1),
        AccessDecision::Refused(code) => {
            enc.put_u8(2);
            enc.put_str(code.spec().code);
        }
    }
    enc.put_fixed(prev_digest);
    sha256(&enc.finish()).0
}

/// One labeled item stored inside a wall-scoped catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallRecord<T> {
    pub object_id: String,
    pub label: Confidentiality,
    pub disclosure: Option<DisclosureState>,
    pub payload: T,
}

impl<T> WallRecord<T> {
    /// Effective label including any active [`DisclosureState::Embargoed`] wall.
    #[must_use]
    pub fn effective_label(&self) -> Confidentiality {
        match &self.disclosure {
            Some(DisclosureState::Embargoed { wall, .. }) => {
                self.label.join(&Confidentiality::mnpi(wall.clone()))
            }
            _ => self.label.clone(),
        }
    }

    /// Effective label at `now_ns`: if [`DisclosureState::Released`] is scheduled in the future
    /// (`now_ns < released_at_ns`), the record is at least `Internal` (never publicly exportable
    /// before its release valid time).
    #[must_use]
    pub fn effective_label_at(&self, now_ns: i64) -> Confidentiality {
        match &self.disclosure {
            Some(DisclosureState::Embargoed { wall, .. }) => {
                self.label.join(&Confidentiality::mnpi(wall.clone()))
            }
            Some(DisclosureState::Released { released_at_ns, .. }) if now_ns < *released_at_ns => {
                self.label.join(&Confidentiality::internal())
            }
            _ => self.label.clone(),
        }
    }
}

/// Wall-scoped query output (`PO-SEC-1`): contains ONLY visible records and their count,
/// never exposing total store size or hidden-wall existence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallQueryResult<T> {
    pub visible_count: usize,
    pub items: Vec<(String, T)>,
}

/// In-memory wall-scoped store enforcing `PO-SEC-1`, `PO-SEC-2`, and `AccessLog` recording.
#[derive(Debug, Clone)]
pub struct WallScopedCatalog<T> {
    records: BTreeMap<String, WallRecord<T>>,
    log: AccessLog,
}

impl<T> Default for WallScopedCatalog<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> WallScopedCatalog<T> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            records: BTreeMap::new(),
            log: AccessLog::new(),
        }
    }

    /// Inserts a record by unique `object_id`. If an entry with the same `object_id` already
    /// exists, its effective confidentiality label and any future `Released` embargo timestamp
    /// are monotonically tightened (`INV-007`) so re-inserting can never silently lower taint
    /// or move a scheduled disclosure earlier.
    pub fn insert(&mut self, mut record: WallRecord<T>) {
        if let Some(prev) = self.records.get(&record.object_id) {
            record.label = prev.effective_label().join(&record.label);
            record.disclosure = match (&prev.disclosure, record.disclosure) {
                (
                    Some(DisclosureState::Released {
                        public_ref: prev_ref,
                        released_at_ns: prev_ts,
                    }),
                    None,
                ) => Some(DisclosureState::Released {
                    public_ref: prev_ref.clone(),
                    released_at_ns: *prev_ts,
                }),
                (
                    Some(DisclosureState::Released {
                        released_at_ns: prev_ts,
                        ..
                    }),
                    Some(DisclosureState::Released {
                        public_ref,
                        released_at_ns,
                    }),
                ) => Some(DisclosureState::Released {
                    public_ref,
                    released_at_ns: (*prev_ts).max(released_at_ns),
                }),
                (_, incoming) => incoming,
            };
        }
        self.records.insert(record.object_id.clone(), record);
    }

    /// Strict append-only insert refusing empty/control-char IDs, malformed disclosure references,
    /// or duplicate `object_id`s.
    pub fn try_insert(&mut self, record: WallRecord<T>) -> Result<(), AuthzError> {
        if record.object_id.is_empty()
            || record.object_id.trim() != record.object_id
            || record.object_id.chars().any(char::is_control)
        {
            return Err(AuthzError::WireFormat {
                detail: "invalid wall record object_id".to_string(),
            });
        }
        if let Some(DisclosureState::Released { public_ref, .. }) = &record.disclosure
            && (public_ref.is_empty()
                || public_ref.len() > 256
                || public_ref.trim() != public_ref
                || public_ref.chars().any(char::is_control))
        {
            return Err(AuthzError::WireFormat {
                detail: "invalid wall record disclosure public_ref".to_string(),
            });
        }
        if self.records.contains_key(&record.object_id) {
            return Err(AuthzError::WireFormat {
                detail: format!("duplicate wall record object_id '{}'", record.object_id),
            });
        }
        self.records.insert(record.object_id.clone(), record);
        Ok(())
    }

    /// Returns a fresh catalog purged of all records above `clearance` at `now_ns` (`PO-SEC-1` /
    /// `BD-348` non-interference oracle).
    #[must_use]
    pub fn purge_above(&self, clearance: &CompiledClearance, now_ns: i64) -> Self
    where
        T: Clone,
    {
        let records = self
            .records
            .iter()
            .filter(|(_, rec)| rec.effective_label_at(now_ns).leq(&clearance.clearance))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        Self {
            records,
            log: AccessLog::new(),
        }
    }

    #[must_use]
    pub fn access_log(&self) -> &AccessLog {
        &self.log
    }

    /// Runs a wall-scoped query (`PO-SEC-1`): items outside `clearance` are completely excluded from
    /// both `items` and `visible_count` so outputs are indistinguishable with or without hidden walls.
    pub fn query(&mut self, clearance: &CompiledClearance, now_ns: i64) -> WallQueryResult<T>
    where
        T: Clone,
    {
        self.query_filtered(clearance, now_ns, |_, _| true)
    }

    /// Runs a wall-scoped filtered query (`PO-SEC-1`): the clearance check ALWAYS executes before
    /// `predicate`, so caller predicates never observe or branch on hidden records.
    pub fn query_filtered<F>(
        &mut self,
        clearance: &CompiledClearance,
        now_ns: i64,
        mut predicate: F,
    ) -> WallQueryResult<T>
    where
        T: Clone,
        F: FnMut(&str, &T) -> bool,
    {
        let mut items = Vec::new();
        let mut touched_walls = BTreeSet::new();
        let mut touched_ventures = BTreeSet::new();
        for rec in self.records.values() {
            let eff = rec.effective_label_at(now_ns);
            if eff.leq(&clearance.clearance) && predicate(&rec.object_id, &rec.payload) {
                for w in eff.walls() {
                    touched_walls.insert(w.as_str().to_string());
                }
                for v in eff.ventures() {
                    touched_ventures.insert(v.as_str().to_string());
                }
                items.push((rec.object_id.clone(), rec.payload.clone()));
            }
        }
        let visible_count = items.len();
        self.log.record(
            now_ns,
            clearance,
            AccessAction::Query,
            format!("query:visible={visible_count}"),
            touched_walls.into_iter().collect(),
            touched_ventures.into_iter().collect(),
            AccessDecision::Allowed,
        );
        WallQueryResult {
            visible_count,
            items,
        }
    }

    /// Executes a venture-scoped query enforcing plan §31.2:
    /// - Unknown venture ids refuse with `FMINE-REF-302`.
    /// - Spanning more than one distinct venture without `CrossVenture` refuses with `FMINE-REF-302`.
    /// - Requesting any venture outside the principal's clearance refuses with `FMINE-REF-302`
    ///   without revealing whether matching records exist.
    pub fn query_ventures(
        &mut self,
        clearance: &CompiledClearance,
        requested_ventures: &[&str],
        registry: &LabelRegistry,
        now_ns: i64,
    ) -> Result<WallQueryResult<T>, AuthzError>
    where
        T: Clone,
    {
        let mut resolved = BTreeSet::new();
        for &v in requested_ventures {
            let vid = registry
                .venture(v)
                .map_err(|_| AuthzError::VentureWallRefused {
                    detail: format!("unregistered venture '{v}' in venture query"),
                })?;
            resolved.insert(vid);
        }
        if resolved.is_empty() {
            return Err(AuthzError::VentureWallRefused {
                detail: "venture query requires at least one venture".to_string(),
            });
        }
        let req_names: Vec<String> = resolved.iter().map(|v| v.as_str().to_string()).collect();
        if resolved.len() > 1 && !clearance.can_cross_venture {
            self.log.record(
                now_ns,
                clearance,
                AccessAction::Query,
                format!("query_ventures:{}", req_names.join("+")),
                Vec::new(),
                req_names,
                AccessDecision::Refused(RefusalCode::VentureWall302),
            );
            return Err(AuthzError::VentureWallRefused {
                detail: "query spans multiple ventures without cross_venture capability"
                    .to_string(),
            });
        }
        for vid in &resolved {
            if !Confidentiality::venture(vid.clone()).leq(&clearance.clearance) {
                self.log.record(
                    now_ns,
                    clearance,
                    AccessAction::Query,
                    format!("query_ventures:{}", req_names.join("+")),
                    Vec::new(),
                    Vec::new(),
                    AccessDecision::Refused(RefusalCode::VentureWall302),
                );
                return Err(AuthzError::VentureWallRefused {
                    detail: "requested venture is outside principal clearance".to_string(),
                });
            }
        }
        let mut items = Vec::new();
        let mut touched_walls = BTreeSet::new();
        let mut touched_ventures = BTreeSet::new();
        for rec in self.records.values() {
            let eff = rec.effective_label_at(now_ns);
            // Only return records whose venture set is a non-empty SUBSET of `resolved`,
            // preventing cross-venture composites from leaking out-of-scope venture data
            // when a CrossVenture principal requests a narrower venture slice.
            if eff.leq(&clearance.clearance)
                && eff.ventures().next().is_some()
                && eff.ventures().all(|v| resolved.contains(v))
            {
                for w in eff.walls() {
                    touched_walls.insert(w.as_str().to_string());
                }
                for v in eff.ventures() {
                    touched_ventures.insert(v.as_str().to_string());
                }
                items.push((rec.object_id.clone(), rec.payload.clone()));
            }
        }
        let visible_count = items.len();
        self.log.record(
            now_ns,
            clearance,
            AccessAction::Query,
            format!(
                "query_ventures:{}:visible={visible_count}",
                req_names.join("+")
            ),
            touched_walls.into_iter().collect(),
            touched_ventures.into_iter().collect(),
            AccessDecision::Allowed,
        );
        Ok(WallQueryResult {
            visible_count,
            items,
        })
    }

    /// Reads one object by ID (`PO-SEC-1` existence-hiding): missing objects and objects above
    /// `clearance` return the exact same refusal so outside principals cannot probe existence or
    /// wall names.
    pub fn read_object(
        &mut self,
        clearance: &CompiledClearance,
        object_id: &str,
        now_ns: i64,
    ) -> Result<T, AuthzError>
    where
        T: Clone,
    {
        if let Some(rec) = self.records.get(object_id) {
            let eff = rec.effective_label_at(now_ns);
            if eff.leq(&clearance.clearance) {
                let walls: Vec<String> = eff.walls().map(|w| w.as_str().to_string()).collect();
                let ventures: Vec<String> =
                    eff.ventures().map(|v| v.as_str().to_string()).collect();
                self.log.record(
                    now_ns,
                    clearance,
                    AccessAction::ReadObject,
                    object_id,
                    walls,
                    ventures,
                    AccessDecision::Allowed,
                );
                return Ok(rec.payload.clone());
            }
        }
        self.log.record(
            now_ns,
            clearance,
            AccessAction::ReadObject,
            object_id,
            Vec::new(),
            Vec::new(),
            AccessDecision::Refused(RefusalCode::MnpiWall301),
        );
        Err(AuthzError::MnpiWallRefused {
            detail: format!("object '{object_id}' not found or not visible"),
        })
    }

    /// Exports one object to the public lane (`PO-SEC-2`, `INV-007`):
    /// - Any MNPI-tainted or embargoed object is refused (`FMINE-REF-301`) unless the principal is a
    ///   human holding `can_release_mnpi` AND full clearance for the object's label.
    /// - Any venture-labeled or internal object without public clearance is refused (`FMINE-REF-302`
    ///   for venture boundary, `FMINE-REF-301` for internal/MNPI boundary).
    /// - Unauthorized refusal text never leaks hidden wall or venture names.
    pub fn export_public(
        &mut self,
        clearance: &CompiledClearance,
        object_id: &str,
        now_ns: i64,
    ) -> Result<T, AuthzError>
    where
        T: Clone,
    {
        let Some(rec) = self.records.get(object_id) else {
            self.log.record(
                now_ns,
                clearance,
                AccessAction::PublicExport,
                object_id,
                Vec::new(),
                Vec::new(),
                AccessDecision::Refused(RefusalCode::MnpiWall301),
            );
            return Err(AuthzError::MnpiWallRefused {
                detail: format!("object '{object_id}' not found or not visible"),
            });
        };
        let eff = rec.effective_label_at(now_ns);
        let walls: Vec<String> = eff.walls().map(|w| w.as_str().to_string()).collect();
        let ventures: Vec<String> = eff.ventures().map(|v| v.as_str().to_string()).collect();

        if eff.is_public() {
            self.log.record(
                now_ns,
                clearance,
                AccessAction::PublicExport,
                object_id,
                walls,
                ventures,
                AccessDecision::Allowed,
            );
            return Ok(rec.payload.clone());
        }

        // First check whether the principal can even see this label; never leak hidden wall names.
        if let Some(code) = eff.refusal_over(&clearance.clearance) {
            self.log.record(
                now_ns,
                clearance,
                AccessAction::PublicExport,
                object_id,
                walls,
                ventures,
                AccessDecision::Refused(code),
            );
            return Err(match code {
                RefusalCode::VentureWall302 => AuthzError::VentureWallRefused {
                    detail: format!("object '{object_id}' crosses venture wall outside clearance"),
                },
                _ => AuthzError::MnpiWallRefused {
                    detail: format!(
                        "object '{object_id}' crosses MNPI/internal wall outside clearance"
                    ),
                },
            });
        }

        // Even when the reader holds clearance, non-public / embargoed objects NEVER reach a public
        // export unless a human explicitly holds `mnpi_release` and the object is not venture-walled
        // without cross-venture authority.
        let has_ventures = eff.ventures().next().is_some();
        if has_ventures && !clearance.can_cross_venture {
            self.log.record(
                now_ns,
                clearance,
                AccessAction::PublicExport,
                object_id,
                walls,
                ventures,
                AccessDecision::Refused(RefusalCode::VentureWall302),
            );
            return Err(AuthzError::VentureWallRefused {
                detail: format!(
                    "venture-scoped object '{object_id}' cannot export publicly without cross_venture"
                ),
            });
        }
        if !clearance.can_release_mnpi {
            self.log.record(
                now_ns,
                clearance,
                AccessAction::PublicExport,
                object_id,
                walls,
                ventures,
                AccessDecision::Refused(RefusalCode::MnpiWall301),
            );
            return Err(AuthzError::MnpiWallRefused {
                detail: format!(
                    "embargoed/non-public object '{object_id}' refused on public export without human mnpi_release"
                ),
            });
        }

        self.log.record(
            now_ns,
            clearance,
            AccessAction::PublicExport,
            object_id,
            walls,
            ventures,
            AccessDecision::Allowed,
        );
        Ok(rec.payload.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macaroon::{KeyId, SecretKey};

    fn test_ring() -> FmKeyRing {
        FmKeyRing::with_derived_retired(
            KeyId::new("k-wall-1").expect("id"),
            SecretKey::from_bytes([0x77; 32], "active").expect("key"),
            b"wall-test-entropy",
        )
        .expect("ring")
    }

    fn test_registry() -> LabelRegistry {
        LabelRegistry::new(["ngm", "reko_diq"], ["W-DRILL-26", "W-MA-26"]).expect("registry")
    }

    /// PO-SEC-1: differential test proving a store WITH hidden wall/venture objects produces
    /// byte-identical query results and counts as a store WITHOUT them for an outside principal.
    #[test]
    fn test_po_sec_1_wall_differential_hides_data_counts_and_absence_across_walls() {
        let ring = test_ring();
        let reg = test_registry();
        let ngm = reg.venture("ngm").expect("ngm");
        let reko = reg.venture("reko_diq").expect("reko");
        let w_drill = reg.wall("W-DRILL-26").expect("w_drill");
        let w_ma = reg.wall("W-MA-26").expect("w_ma");

        let ngm_partner_tok = ring
            .mint(
                "tok-ngm-partner",
                "fmine://ngm",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "partner-newmont".into(),
                    },
                    Caveat::Scope("read".into()),
                    Caveat::Venture("ngm".into()),
                ],
            )
            .expect("mint");
        let ngm_clearance =
            compile_clearance(&ring, &ngm_partner_tok, &reg, 1_000).expect("compile");

        // Store A: only public + NGM venture data.
        let mut store_a = WallScopedCatalog::new();
        store_a.insert(WallRecord {
            object_id: "obj-pub-1".into(),
            label: Confidentiality::public(),
            disclosure: None,
            payload: "Q2 2026 published gold oz",
        });
        store_a.insert(WallRecord {
            object_id: "obj-ngm-1".into(),
            label: Confidentiality::venture(ngm.clone()),
            disclosure: None,
            payload: "NGM Carlin mine plan",
        });

        // Store B: Store A PLUS hidden Reko Diq venture data, MNPI drill intercept behind W-DRILL-26,
        // and cross-tainted NGM+W-MA-26 valuation!
        let mut store_b = store_a.clone();
        store_b.insert(WallRecord {
            object_id: "obj-reko-secret".into(),
            label: Confidentiality::venture(reko),
            disclosure: None,
            payload: "Reko Diq confidential budget",
        });
        store_b.insert(WallRecord {
            object_id: "obj-mnpi-intercept".into(),
            label: Confidentiality::internal(),
            disclosure: Some(DisclosureState::Embargoed {
                wall: w_drill.clone(),
                since_ns: 500,
            }),
            payload: "Hole RD-99 120m @ 1.8% Cu",
        });
        store_b.insert(WallRecord {
            object_id: "obj-ngm-ma-tainted".into(),
            label: Confidentiality::venture(ngm).join(&Confidentiality::mnpi(w_ma)),
            disclosure: None,
            payload: "Confidential M&A valuation",
        });

        let res_a = store_a.query(&ngm_clearance, 1_000);
        let res_b = store_b.query(&ngm_clearance, 1_000);
        // PO-SEC-1: identical results, identical visible_count, zero leakage of hidden objects!
        assert_eq!(res_a, res_b);
        assert_eq!(res_b.visible_count, 2);
        assert!(store_b.access_log().verify_chain());

        // An insider cleared for W-DRILL-26 sees the embargoed intercept and leaves an insider-list event.
        let insider_tok = ring
            .mint(
                "tok-insider",
                "fmine://enterprise",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "geo-chief".into(),
                    },
                    Caveat::Scope("read".into()),
                    Caveat::MnpiWall("W-DRILL-26".into()),
                ],
            )
            .expect("mint insider");
        let insider_clearance =
            compile_clearance(&ring, &insider_tok, &reg, 1_000).expect("compile insider");
        let res_insider = store_b.query(&insider_clearance, 1_100);
        assert_eq!(res_insider.visible_count, 2); // obj-pub-1 + obj-mnpi-intercept
        assert_eq!(
            store_b.access_log().events_for_wall(w_drill.as_str()).len(),
            1
        );
        assert!(store_b.access_log().verify_chain());
    }

    /// PO-SEC-2: embargoed and MNPI-derived bytes never reach a public export without a human
    /// `mnpi_release` capability; agents cannot hold `mnpi_release`; venture walls emit FMINE-REF-302.
    #[test]
    fn test_po_sec_2_embargoed_and_mnpi_derived_bytes_refused_on_public_export() {
        let ring = test_ring();
        let reg = test_registry();
        let ngm = reg.venture("ngm").expect("ngm");
        let w_drill = reg.wall("W-DRILL-26").expect("w_drill");

        let mut catalog = WallScopedCatalog::new();
        catalog.insert(WallRecord {
            object_id: "pub-1".into(),
            label: Confidentiality::public(),
            disclosure: None,
            payload: "public",
        });
        catalog.insert(WallRecord {
            object_id: "embargo-1".into(),
            label: Confidentiality::public().join(&Confidentiality::mnpi(w_drill.clone())),
            disclosure: Some(DisclosureState::Embargoed {
                wall: w_drill,
                since_ns: 100,
            }),
            payload: "embargoed-assay",
        });
        catalog.insert(WallRecord {
            object_id: "venture-1".into(),
            label: Confidentiality::venture(ngm),
            disclosure: None,
            payload: "ngm-private",
        });

        let public_tok = ring
            .mint(
                "tok-pub",
                "fmine://public",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Agent,
                        id: "agent-pub".into(),
                    },
                    Caveat::Scope("public_read".into()),
                ],
            )
            .expect("mint");
        let pub_clear = compile_clearance(&ring, &public_tok, &reg, 500).expect("compile");
        assert_eq!(
            catalog
                .export_public(&pub_clear, "pub-1", 500)
                .expect("public ok"),
            "public"
        );
        let err_mnpi = catalog
            .export_public(&pub_clear, "embargo-1", 500)
            .expect_err("embargo refused");
        assert_eq!(
            (err_mnpi.to_refusal().code, err_mnpi.to_refusal().exit_code),
            ("FMINE-REF-301", 7)
        );

        // Internal reader without ngm venture hits FMINE-REF-302 (venture wall).
        let internal_tok = ring
            .mint(
                "tok-int",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "analyst-1".into(),
                    },
                    Caveat::Scope("read".into()),
                ],
            )
            .expect("mint");
        let int_clear = compile_clearance(&ring, &internal_tok, &reg, 500).expect("compile");
        let err_vent = catalog
            .export_public(&int_clear, "venture-1", 500)
            .expect_err("venture refused");
        assert_eq!(
            (err_vent.to_refusal().code, err_vent.to_refusal().exit_code),
            ("FMINE-REF-302", 7)
        );

        // Agent attempting to hold MnpiRelease is refused at clearance compilation!
        let bad_agent = ring
            .mint(
                "tok-bad-agent",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Agent,
                        id: "agent-rogue".into(),
                    },
                    Caveat::MnpiWall("W-DRILL-26".into()),
                    Caveat::MnpiRelease,
                ],
            )
            .expect("mint");
        assert!(matches!(
            compile_clearance(&ring, &bad_agent, &reg, 500),
            Err(AuthzError::MnpiWallRefused { .. })
        ));

        // Human cleared for W-DRILL-26 WITHOUT MnpiRelease is still refused on public export.
        let insider_no_rel = ring
            .mint(
                "tok-human-no-rel",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "geo-chief".into(),
                    },
                    Caveat::MnpiWall("W-DRILL-26".into()),
                ],
            )
            .expect("mint");
        let no_rel_clear = compile_clearance(&ring, &insider_no_rel, &reg, 500).expect("compile");
        assert!(matches!(
            catalog.export_public(&no_rel_clear, "embargo-1", 500),
            Err(AuthzError::MnpiWallRefused { .. })
        ));

        // Human WITH W-DRILL-26 AND MnpiRelease may release.
        let releaser = insider_no_rel
            .attenuate(Caveat::MnpiRelease)
            .expect("attenuate");
        let rel_clear = compile_clearance(&ring, &releaser, &reg, 500).expect("compile");
        assert_eq!(
            catalog
                .export_public(&rel_clear, "embargo-1", 500)
                .expect("human release"),
            "embargoed-assay"
        );
        assert!(catalog.access_log().verify_chain());
    }

    /// §31.1–§31.2 security hardening regressions:
    /// 1. Multiple Venture caveats without CrossVenture refuse with FMINE-REF-302.
    /// 2. `read_object` returns identical refusal for missing vs hidden-wall objects (zero existence/name leak).
    /// 3. `query_ventures` enforces CrossVenture and clearance boundaries.
    /// 4. Pre-release `DisclosureState::Released` stays non-public until `released_at_ns`.
    /// 5. `insert` on duplicate object_id monotonically joins taint (`INV-007`), `try_insert` rejects duplicates.
    /// 6. Tampering any `AccessEvent` breaks `verify_chain()`, and `insider_principals_for_wall` tracks insiders.
    #[test]
    fn test_bd093_cross_venture_read_existence_hiding_prerelease_and_log_tamper() {
        let ring = test_ring();
        let reg = test_registry();
        let ngm = reg.venture("ngm").expect("ngm");
        let reko = reg.venture("reko_diq").expect("reko");
        let w_drill = reg.wall("W-DRILL-26").expect("w_drill");

        // 1. Multi-venture token without CrossVenture is refused at compile_clearance (FMINE-REF-302).
        let multi_no_cv = ring
            .mint(
                "tok-multi-no-cv",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "analyst-multi".into(),
                    },
                    Caveat::Venture("ngm".into()),
                    Caveat::Venture("reko_diq".into()),
                ],
            )
            .expect("mint");
        let err_cv = compile_clearance(&ring, &multi_no_cv, &reg, 1_000).expect_err("must refuse");
        assert_eq!(err_cv.to_refusal().code, "FMINE-REF-302");

        // With CrossVenture it compiles cleanly.
        let multi_cv = multi_no_cv
            .attenuate(Caveat::CrossVenture)
            .expect("attenuate");
        let cv_clear = compile_clearance(&ring, &multi_cv, &reg, 1_000).expect("compile cv");
        assert!(cv_clear.can_cross_venture);

        // Contradictory issued > expires window is refused.
        let bad_win = ring
            .mint(
                "tok-bad-win",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "u1".into(),
                    },
                    Caveat::IssuedAtNs(2_000),
                    Caveat::ExpiresAtNs(1_000),
                ],
            )
            .expect("mint");
        assert!(matches!(
            compile_clearance(&ring, &bad_win, &reg, 1_500),
            Err(AuthzError::TokenTemporalInvalid { .. })
        ));

        // 2. read_object existence-hiding & no wall-name leak on unauthorized export.
        let ngm_tok = ring
            .mint(
                "tok-ngm-only",
                "fmine://ngm",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "partner-1".into(),
                    },
                    Caveat::Venture("ngm".into()),
                ],
            )
            .expect("mint");
        let ngm_clear = compile_clearance(&ring, &ngm_tok, &reg, 1_000).expect("compile");

        let mut store = WallScopedCatalog::new();
        store
            .try_insert(WallRecord {
                object_id: "ngm-plan".into(),
                label: Confidentiality::venture(ngm),
                disclosure: None,
                payload: "ngm-data",
            })
            .expect("insert ngm");
        store
            .try_insert(WallRecord {
                object_id: "reko-secret".into(),
                label: Confidentiality::venture(reko),
                disclosure: None,
                payload: "reko-data",
            })
            .expect("insert reko");
        store
            .try_insert(WallRecord {
                object_id: "scheduled-release".into(),
                label: Confidentiality::public(),
                disclosure: Some(DisclosureState::Released {
                    public_ref: "PR-2026-07".into(),
                    released_at_ns: 2_000,
                }),
                payload: "q3-release",
            })
            .expect("insert scheduled");
        // Duplicate try_insert refuses.
        assert!(
            store
                .try_insert(WallRecord {
                    object_id: "reko-secret".into(),
                    label: Confidentiality::public(),
                    disclosure: None,
                    payload: "overwrite",
                })
                .is_err()
        );
        // Re-inserting via `insert` preserves monotone taint (cannot downgrade reko-secret to public!).
        let mut mono_store = store.clone();
        mono_store.insert(WallRecord {
            object_id: "reko-secret".into(),
            label: Confidentiality::public(),
            disclosure: None,
            payload: "overwrite",
        });
        assert!(
            mono_store
                .read_object(&ngm_clear, "reko-secret", 1_000)
                .is_err()
        );

        let err_hidden = store
            .read_object(&ngm_clear, "reko-secret", 1_000)
            .expect_err("hidden");
        let err_missing = store
            .read_object(&ngm_clear, "nonexistent", 1_000)
            .expect_err("missing");
        // Exact same refusal kind and no leak of "reko_diq" wall name!
        assert_eq!(err_hidden.to_refusal().code, err_missing.to_refusal().code);
        assert!(!err_hidden.to_string().contains("reko_diq"));

        // Unauthorized export_public also never leaks hidden venture/wall names.
        let exp_err = store
            .export_public(&ngm_clear, "reko-secret", 1_000)
            .expect_err("venture export refused");
        assert_eq!(exp_err.to_refusal().code, "FMINE-REF-302");
        assert!(!exp_err.to_string().contains("reko_diq"));

        // 3. query_ventures refuses multi-venture query without CrossVenture, succeeds with CrossVenture.
        assert_eq!(
            store
                .query_ventures(&ngm_clear, &["ngm", "reko_diq"], &reg, 1_000)
                .expect_err("multi-venture refused")
                .to_refusal()
                .code,
            "FMINE-REF-302"
        );
        let cv_res = store
            .query_ventures(&cv_clear, &["ngm", "reko_diq"], &reg, 1_000)
            .expect("cross-venture allowed");
        assert_eq!(cv_res.visible_count, 2);

        // 4. Pre-release record is blocked from public export before released_at_ns=2_000 and open at 2_000.
        let pub_tok = ring
            .mint(
                "tok-pub2",
                "fmine://public",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Agent,
                        id: "pub-bot".into(),
                    },
                    Caveat::Scope("public_read".into()),
                ],
            )
            .expect("mint");
        let pub_clear = compile_clearance(&ring, &pub_tok, &reg, 1_500).expect("compile");
        assert_eq!(
            store
                .export_public(&pub_clear, "scheduled-release", 1_500)
                .expect_err("pre-release refused")
                .to_refusal()
                .code,
            "FMINE-REF-301"
        );
        assert_eq!(
            store
                .export_public(&pub_clear, "scheduled-release", 2_000)
                .expect("at release time allowed"),
            "q3-release"
        );

        // 5. Insider-list roster and hash-chain tamper detection.
        store
            .try_insert(WallRecord {
                object_id: "drill-embargo".into(),
                label: Confidentiality::internal(),
                disclosure: Some(DisclosureState::Embargoed {
                    wall: w_drill,
                    since_ns: 100,
                }),
                payload: "assay-gold",
            })
            .expect("insert embargo");
        let ins_tok = ring
            .mint(
                "tok-ins2",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "vp-exploration".into(),
                    },
                    Caveat::MnpiWall("W-DRILL-26".into()),
                ],
            )
            .expect("mint");
        let ins_clear = compile_clearance(&ring, &ins_tok, &reg, 1_500).expect("compile");
        assert_eq!(
            store
                .read_object(&ins_clear, "drill-embargo", 1_500)
                .expect("insider read"),
            "assay-gold"
        );
        assert_eq!(
            store.access_log().insider_principals_for_wall("W-DRILL-26"),
            vec!["vp-exploration".to_string()]
        );
        assert!(store.access_log().verify_chain());
        let mut tampered_log = store.access_log().clone();
        tampered_log.events[0].target_id = "tampered".to_string();
        assert!(!tampered_log.verify_chain());
    }

    /// Fresh-eyes security regressions:
    /// 1. `insert` never drops or moves earlier a scheduled `DisclosureState::Released` timestamp.
    /// 2. `try_insert` rejects blank/control-char `DisclosureState::Released::public_ref`.
    /// 3. `query_ventures` enforces subset matching so cross-venture composites never leak into a
    ///    single-venture scoped extract requested by a `CrossVenture` principal.
    /// 4. `compile_clearance` rejects malformed `Scope` caveats and rejects mixing `Scope("public_read")`
    ///    with private scopes, walls, ventures, `MnpiRelease`, or `CrossVenture`.
    /// 5. `AccessLog::record` canonicalizes unsorted/duplicate wall and venture lists before hashing.
    #[test]
    fn test_fresh_eyes_disclosure_monotonicity_subset_ventures_scope_and_log_canonicalization() {
        let ring = test_ring();
        let reg = test_registry();
        let ngm = reg.venture("ngm").expect("ngm");
        let reko = reg.venture("reko_diq").expect("reko");

        // 1. insert preserves future Released timestamp and never pulls it earlier.
        let mut catalog = WallScopedCatalog::new();
        catalog.insert(WallRecord {
            object_id: "sched-1".into(),
            label: Confidentiality::public(),
            disclosure: Some(DisclosureState::Released {
                public_ref: "PR-2026-09".into(),
                released_at_ns: 5_000,
            }),
            payload: "v1",
        });
        // Re-inserting with disclosure: None must NOT wipe out the future release guard!
        catalog.insert(WallRecord {
            object_id: "sched-1".into(),
            label: Confidentiality::public(),
            disclosure: None,
            payload: "v2",
        });
        let pub_tok = ring
            .mint(
                "tok-pub-re",
                "fmine://public",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Agent,
                        id: "pub-bot".into(),
                    },
                    Caveat::Scope("public_read".into()),
                ],
            )
            .expect("mint");
        let pub_clear = compile_clearance(&ring, &pub_tok, &reg, 3_000).expect("compile");
        assert!(catalog.export_public(&pub_clear, "sched-1", 3_000).is_err());
        // Re-inserting with an earlier timestamp (2_000 < 5_000) keeps 5_000.
        catalog.insert(WallRecord {
            object_id: "sched-1".into(),
            label: Confidentiality::public(),
            disclosure: Some(DisclosureState::Released {
                public_ref: "PR-2026-09-REV".into(),
                released_at_ns: 2_000,
            }),
            payload: "v3",
        });
        assert!(catalog.export_public(&pub_clear, "sched-1", 4_999).is_err());
        assert_eq!(
            catalog
                .export_public(&pub_clear, "sched-1", 5_000)
                .expect("at 5_000"),
            "v3"
        );

        // 2. try_insert rejects empty or control-char public_ref.
        assert!(
            catalog
                .try_insert(WallRecord {
                    object_id: "bad-ref".into(),
                    label: Confidentiality::public(),
                    disclosure: Some(DisclosureState::Released {
                        public_ref: "   ".into(),
                        released_at_ns: 1_000,
                    }),
                    payload: "x",
                })
                .is_err()
        );

        // 3. query_ventures subset rule prevents cross-venture composite leak into single-venture query.
        catalog
            .try_insert(WallRecord {
                object_id: "ngm-only".into(),
                label: Confidentiality::venture(ngm.clone()),
                disclosure: None,
                payload: "ngm",
            })
            .expect("insert ngm-only");
        catalog
            .try_insert(WallRecord {
                object_id: "ngm-plus-reko".into(),
                label: Confidentiality::venture(ngm).join(&Confidentiality::venture(reko)),
                disclosure: None,
                payload: "composite-mixed",
            })
            .expect("insert mixed");
        let cv_tok = ring
            .mint(
                "tok-cv-exec",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "cfo".into(),
                    },
                    Caveat::Venture("ngm".into()),
                    Caveat::Venture("reko_diq".into()),
                    Caveat::CrossVenture,
                ],
            )
            .expect("mint cv");
        let cv_clear = compile_clearance(&ring, &cv_tok, &reg, 3_000).expect("compile cv");
        let ngm_slice = catalog
            .query_ventures(&cv_clear, &["ngm"], &reg, 3_000)
            .expect("single venture slice");
        assert_eq!(ngm_slice.items, vec![("ngm-only".to_string(), "ngm")]);
        let both_slice = catalog
            .query_ventures(&cv_clear, &["ngm", "reko_diq"], &reg, 3_000)
            .expect("both ventures");
        assert_eq!(both_slice.visible_count, 2);

        // 4. mint refuses empty Scope; compile_clearance rejects whitespace-padded Scope and
        //    rejects public_read mixed with private caveats.
        assert!(matches!(
            ring.mint(
                "tok-empty-scope",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "u".into(),
                    },
                    Caveat::Scope(String::new()),
                ],
            ),
            Err(AuthzError::WireFormat { .. })
        ));
        let padded_scope_tok = ring
            .mint(
                "tok-padded-scope",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "u".into(),
                    },
                    Caveat::Scope(" read ".into()),
                ],
            )
            .expect("mint");
        assert!(matches!(
            compile_clearance(&ring, &padded_scope_tok, &reg, 3_000),
            Err(AuthzError::SignatureInvalid { .. })
        ));
        let mixed_pub_tok = ring
            .mint(
                "tok-mixed-pub",
                "fmine://public",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "u".into(),
                    },
                    Caveat::Scope("public_read".into()),
                    Caveat::MnpiWall("W-DRILL-26".into()),
                ],
            )
            .expect("mint");
        assert!(matches!(
            compile_clearance(&ring, &mixed_pub_tok, &reg, 3_000),
            Err(AuthzError::MnpiWallRefused { .. })
        ));

        // 5. AccessLog::record canonicalizes wall/venture ordering and duplicates.
        let mut log_a = AccessLog::new();
        let mut log_b = AccessLog::new();
        log_a.record(
            100,
            &cv_clear,
            AccessAction::Query,
            "q",
            vec!["W-B".into(), "W-A".into(), "W-B".into()],
            vec!["reko_diq".into(), "ngm".into()],
            AccessDecision::Allowed,
        );
        log_b.record(
            100,
            &cv_clear,
            AccessAction::Query,
            "q",
            vec!["W-A".into(), "W-B".into()],
            vec!["ngm".into(), "reko_diq".into(), "ngm".into()],
            AccessDecision::Allowed,
        );
        assert_eq!(log_a.head_digest(), log_b.head_digest());
        assert!(log_a.verify_chain());
    }
}
