//! Determinism: BitwisePortable
//!
//! MNPI & joint-venture wall caveat compilation, wall-scoped query non-interference (`PO-SEC-1`),
//! monotone taint export guard (`PO-SEC-2`, `INV-007`), and hash-chained insider-list-ready
//! `AccessEvent` logging (`BD-093`, plan §31.1–§31.2).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use fmine_claim::{Confidentiality, LabelRegistry, VentureId, WallId};
use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_evidence::{Refusal, RefusalCode};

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

    /// Iterates over every stored [`WallRecord`] in deterministic `object_id` order.
    pub fn iter_records(&self) -> impl Iterator<Item = &WallRecord<T>> {
        self.records.values()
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

// ============================================================================
// BD-348 (`bd-rxeb`): Disclosure Calendar Registry & Wall Non-Interference
// ============================================================================

/// Expected schema header for `registries/disclosure_calendar.toml` (`BD-348`).
pub const DISCLOSURE_CALENDAR_SCHEMA: &str = "fmine.disclosure_calendar/1";

/// Relative path to the committed issuer disclosure calendar registry.
pub const DISCLOSURE_CALENDAR_REL_PATH: &str = "registries/disclosure_calendar.toml";

/// Event kind registered in `registries/disclosure_calendar.toml` (`BD-348`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DisclosureEventKind {
    QuarterlyResults,
    Annual,
    Aif,
    BlackoutStart,
    BlackoutEnd,
}

impl DisclosureEventKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::QuarterlyResults => "quarterly_results",
            Self::Annual => "annual",
            Self::Aif => "aif",
            Self::BlackoutStart => "blackout_start",
            Self::BlackoutEnd => "blackout_end",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "quarterly_results" | "quarterly results" => Some(Self::QuarterlyResults),
            "annual" => Some(Self::Annual),
            "aif" | "AIF" => Some(Self::Aif),
            "blackout_start" => Some(Self::BlackoutStart),
            "blackout_end" => Some(Self::BlackoutEnd),
            _ => None,
        }
    }

    /// Returns `true` when this event advances the issuer's last public-filing cut `t_pub`.
    #[must_use]
    pub const fn is_public_filing(self) -> bool {
        matches!(self, Self::QuarterlyResults | Self::Annual | Self::Aif)
    }
}

/// One validated issuer disclosure calendar entry (`BD-348`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisclosureEventRow {
    pub issuer: String,
    pub event: DisclosureEventKind,
    pub period: String,
    pub at_rfc3339: String,
    pub at_utc_ns: i64,
    pub source_locator: String,
    pub source_sha256: String,
}

/// Validated issuer disclosure calendar loaded from `registries/disclosure_calendar.toml` (`BD-348`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisclosureCalendar {
    schema: String,
    calendar_epoch: u64,
    rows: Vec<DisclosureEventRow>,
    digest_hex: String,
}

impl DisclosureCalendar {
    /// Loads and validates `<workspace_root>/registries/disclosure_calendar.toml`.
    pub fn load_from_workspace(workspace_root: &Path) -> Result<Self, AuthzError> {
        let path = workspace_root.join(DISCLOSURE_CALENDAR_REL_PATH);
        let text = fs::read_to_string(&path).map_err(|e| AuthzError::Io {
            path: path.display().to_string(),
            detail: e.to_string(),
        })?;
        Self::parse(&text)
    }

    /// Strictly parses and validates a `fmine.disclosure_calendar/1` TOML document.
    pub fn parse(toml: &str) -> Result<Self, AuthzError> {
        let mut schema: Option<String> = None;
        let mut calendar_epoch: Option<u64> = None;
        let mut raw_rows: Vec<(usize, BTreeMap<String, String>)> = Vec::new();
        let mut in_row = false;

        for (idx, raw_line) in toml.lines().enumerate() {
            let line_no = idx + 1;
            let trimmed = strip_toml_comment(raw_line).trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed == "[[row]]" {
                in_row = true;
                raw_rows.push((line_no, BTreeMap::new()));
                continue;
            }
            if trimmed.starts_with('[') {
                return Err(AuthzError::WireFormat {
                    detail: format!(
                        "disclosure_calendar line {line_no}: unexpected table header {trimmed:?}"
                    ),
                });
            }
            let Some((raw_k, raw_v)) = trimmed.split_once('=') else {
                return Err(AuthzError::WireFormat {
                    detail: format!("disclosure_calendar line {line_no}: expected key = value"),
                });
            };
            let key = raw_k.trim();
            let val = raw_v.trim();
            if !in_row {
                match key {
                    "schema" => {
                        let s = parse_toml_basic_string(val, line_no)?;
                        if schema.replace(s).is_some() {
                            return Err(AuthzError::WireFormat {
                                detail: format!(
                                    "disclosure_calendar line {line_no}: duplicate schema key"
                                ),
                            });
                        }
                    }
                    "calendar_epoch" => {
                        let parsed = val.parse::<u64>().map_err(|_| AuthzError::WireFormat {
                            detail: format!(
                                "disclosure_calendar line {line_no}: invalid calendar_epoch {val:?}"
                            ),
                        })?;
                        if parsed == 0 || calendar_epoch.replace(parsed).is_some() {
                            return Err(AuthzError::WireFormat {
                                detail: format!(
                                    "disclosure_calendar line {line_no}: calendar_epoch must be positive and unique"
                                ),
                            });
                        }
                    }
                    other => {
                        return Err(AuthzError::WireFormat {
                            detail: format!(
                                "disclosure_calendar line {line_no}: unknown top-level key {other:?}"
                            ),
                        });
                    }
                }
            } else {
                let Some((_, current)) = raw_rows.last_mut() else {
                    return Err(AuthzError::WireFormat {
                        detail: format!("disclosure_calendar line {line_no}: missing [[row]]"),
                    });
                };
                if !matches!(
                    key,
                    "issuer" | "event" | "period" | "at" | "source_locator" | "source_sha256"
                ) {
                    return Err(AuthzError::WireFormat {
                        detail: format!(
                            "disclosure_calendar line {line_no}: unknown row key {key:?}"
                        ),
                    });
                }
                let s = parse_toml_basic_string(val, line_no)?;
                if current.insert(key.to_string(), s).is_some() {
                    return Err(AuthzError::WireFormat {
                        detail: format!(
                            "disclosure_calendar line {line_no}: duplicate row key {key:?}"
                        ),
                    });
                }
            }
        }

        let schema = schema.ok_or_else(|| AuthzError::WireFormat {
            detail: "disclosure_calendar missing required top-level schema".to_string(),
        })?;
        if schema != DISCLOSURE_CALENDAR_SCHEMA {
            return Err(AuthzError::WireFormat {
                detail: format!(
                    "disclosure_calendar unsupported schema {schema:?} (expected {DISCLOSURE_CALENDAR_SCHEMA:?})"
                ),
            });
        }
        let calendar_epoch = calendar_epoch.ok_or_else(|| AuthzError::WireFormat {
            detail: "disclosure_calendar missing required top-level calendar_epoch".to_string(),
        })?;
        if raw_rows.is_empty() {
            return Err(AuthzError::WireFormat {
                detail: "disclosure_calendar must declare at least one [[row]]".to_string(),
            });
        }

        let mut rows = Vec::with_capacity(raw_rows.len());
        let mut seen_keys: BTreeSet<(String, DisclosureEventKind, i64)> = BTreeSet::new();
        for (line_no, map) in raw_rows {
            let need = |k: &str| -> Result<String, AuthzError> {
                let v = map.get(k).ok_or_else(|| AuthzError::WireFormat {
                    detail: format!(
                        "disclosure_calendar row at line {line_no}: missing required field {k:?}"
                    ),
                })?;
                if v.is_empty() || v.trim() != v || v.chars().any(char::is_control) {
                    return Err(AuthzError::WireFormat {
                        detail: format!(
                            "disclosure_calendar row at line {line_no}: invalid field {k:?}"
                        ),
                    });
                }
                Ok(v.clone())
            };
            let issuer = need("issuer")?.to_ascii_lowercase();
            let event_raw = need("event")?;
            let event =
                DisclosureEventKind::parse(&event_raw).ok_or_else(|| AuthzError::WireFormat {
                    detail: format!(
                        "disclosure_calendar row at line {line_no}: invalid event {event_raw:?}"
                    ),
                })?;
            let period = need("period")?;
            let at_rfc3339 = need("at")?;
            let at_utc_ns = parse_rfc3339_utc_ns(&at_rfc3339)?;
            let source_locator = need("source_locator")?;
            let source_sha256 = need("source_sha256")?;
            if source_sha256.len() != 64
                || !source_sha256
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                return Err(AuthzError::WireFormat {
                    detail: format!(
                        "disclosure_calendar row at line {line_no}: source_sha256 must be 64 lowercase hex chars"
                    ),
                });
            }
            if !seen_keys.insert((issuer.clone(), event, at_utc_ns)) {
                return Err(AuthzError::WireFormat {
                    detail: format!(
                        "disclosure_calendar row at line {line_no}: duplicate (issuer, event, at) row"
                    ),
                });
            }
            rows.push(DisclosureEventRow {
                issuer,
                event,
                period,
                at_rfc3339,
                at_utc_ns,
                source_locator,
                source_sha256,
            });
        }

        rows.sort_by(|a, b| {
            a.issuer
                .cmp(&b.issuer)
                .then(a.at_utc_ns.cmp(&b.at_utc_ns))
                .then(a.event.cmp(&b.event))
                .then(a.period.cmp(&b.period))
        });

        let mut enc = Encoder::new_frame(*b"DCAL", 1);
        enc.put_str(&schema);
        enc.put_u64(calendar_epoch);
        enc.put_u32(rows.len() as u32);
        for r in &rows {
            enc.put_str(&r.issuer);
            enc.put_str(r.event.as_str());
            enc.put_str(&r.period);
            enc.put_str(&r.at_rfc3339);
            enc.put_i64(r.at_utc_ns);
            enc.put_str(&r.source_locator);
            enc.put_str(&r.source_sha256);
        }
        let digest_hex = blake3_hash(&enc.finish()).to_hex();

        Ok(Self {
            schema,
            calendar_epoch,
            rows,
            digest_hex,
        })
    }

    #[must_use]
    pub fn schema(&self) -> &str {
        &self.schema
    }

    #[must_use]
    pub const fn calendar_epoch(&self) -> u64 {
        self.calendar_epoch
    }

    #[must_use]
    pub fn rows(&self) -> &[DisclosureEventRow] {
        &self.rows
    }

    #[must_use]
    pub fn digest_hex(&self) -> &str {
        &self.digest_hex
    }

    /// Returns the UTC timestamp (ns) of the latest public filing (`quarterly_results`, `annual`,
    /// or `aif`) for `issuer` at or before `now_ns` (`t_pub` in `BD-348`).
    #[must_use]
    pub fn last_public_filing_ns(&self, issuer: &str, now_ns: i64) -> Option<i64> {
        let needle = issuer.to_ascii_lowercase();
        self.rows
            .iter()
            .filter(|r| r.issuer == needle && r.event.is_public_filing() && r.at_utc_ns <= now_ns)
            .map(|r| r.at_utc_ns)
            .max()
    }

    /// Returns `true` when `issuer` is inside a declared blackout window at `now_ns` (the latest
    /// `blackout_start` / `blackout_end` event at or before `now_ns` is `BlackoutStart`).
    #[must_use]
    pub fn in_blackout(&self, issuer: &str, now_ns: i64) -> bool {
        let needle = issuer.to_ascii_lowercase();
        let mut latest: Option<(i64, DisclosureEventKind)> = None;
        for r in self.rows.iter().filter(|r| {
            r.issuer == needle
                && matches!(
                    r.event,
                    DisclosureEventKind::BlackoutStart | DisclosureEventKind::BlackoutEnd
                )
                && r.at_utc_ns <= now_ns
        }) {
            match latest {
                None => latest = Some((r.at_utc_ns, r.event)),
                Some((ts, prev))
                    if r.at_utc_ns > ts
                        || (r.at_utc_ns == ts
                            && r.event == DisclosureEventKind::BlackoutStart
                            && prev != DisclosureEventKind::BlackoutStart) =>
                {
                    latest = Some((r.at_utc_ns, r.event));
                }
                _ => {}
            }
        }
        matches!(latest, Some((_, DisclosureEventKind::BlackoutStart)))
    }
}

/// Pure-Rust RFC 3339 timestamp parser (`YYYY-MM-DDTHH:MM:SS[.fff...](Z|+HH:MM|-HH:MM)`) returning
/// exact UTC nanoseconds since Unix epoch without external date/time crates (`L-5`).
pub fn parse_rfc3339_utc_ns(input: &str) -> Result<i64, AuthzError> {
    let bytes = input.as_bytes();
    if !input.is_ascii()
        || bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return Err(AuthzError::WireFormat {
            detail: format!("invalid RFC 3339 timestamp {input:?}"),
        });
    }
    let year = parse_ascii_i64(&input[0..4], input)?;
    let month = parse_ascii_i64(&input[5..7], input)?;
    let day = parse_ascii_i64(&input[8..10], input)?;
    let hour = parse_ascii_i64(&input[11..13], input)?;
    let minute = parse_ascii_i64(&input[14..16], input)?;
    let second = parse_ascii_i64(&input[17..19], input)?;

    if !(1970..=2261).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=days_in_month(year, month)).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=59).contains(&second)
    {
        return Err(AuthzError::WireFormat {
            detail: format!("out-of-range RFC 3339 date/time component in {input:?}"),
        });
    }

    let mut pos = 19usize;
    let mut nanos: i64 = 0;
    if bytes.get(pos) == Some(&b'.') {
        pos += 1;
        let frac_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        let frac_len = pos - frac_start;
        if frac_len == 0 || frac_len > 9 {
            return Err(AuthzError::WireFormat {
                detail: format!("invalid fractional seconds in RFC 3339 timestamp {input:?}"),
            });
        }
        let mut scale = 100_000_000i64;
        for &d in &bytes[frac_start..pos] {
            nanos += i64::from(d - b'0') * scale;
            scale /= 10;
        }
    }

    let offset_secs: i64 = match bytes.get(pos) {
        Some(&b'Z') if pos + 1 == bytes.len() => 0,
        Some(&sign @ (b'+' | b'-')) if pos + 6 == bytes.len() && bytes[pos + 3] == b':' => {
            let off_h = parse_ascii_i64(&input[pos + 1..pos + 3], input)?;
            let off_m = parse_ascii_i64(&input[pos + 4..pos + 6], input)?;
            if !(0..=23).contains(&off_h) || !(0..=59).contains(&off_m) {
                return Err(AuthzError::WireFormat {
                    detail: format!("out-of-range RFC 3339 timezone offset in {input:?}"),
                });
            }
            let mag = off_h * 3600 + off_m * 60;
            if sign == b'+' { mag } else { -mag }
        }
        _ => {
            return Err(AuthzError::WireFormat {
                detail: format!("invalid RFC 3339 timezone suffix in {input:?}"),
            });
        }
    };

    let days = days_from_civil(year, month, day);
    let local_secs = days
        .checked_mul(86_400)
        .and_then(|s| s.checked_add(hour * 3600 + minute * 60 + second))
        .ok_or_else(|| AuthzError::WireFormat {
            detail: format!("RFC 3339 seconds overflow in {input:?}"),
        })?;
    let utc_secs = local_secs
        .checked_sub(offset_secs)
        .ok_or_else(|| AuthzError::WireFormat {
            detail: format!("RFC 3339 offset arithmetic overflow in {input:?}"),
        })?;
    utc_secs
        .checked_mul(1_000_000_000)
        .and_then(|ns| ns.checked_add(nanos))
        .ok_or_else(|| AuthzError::WireFormat {
            detail: format!("RFC 3339 nanosecond overflow in {input:?}"),
        })
}

fn parse_ascii_i64(slice: &str, full: &str) -> Result<i64, AuthzError> {
    if slice.is_empty() || !slice.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AuthzError::WireFormat {
            detail: format!("invalid numeric field {slice:?} in RFC 3339 timestamp {full:?}"),
        });
    }
    slice.parse::<i64>().map_err(|_| AuthzError::WireFormat {
        detail: format!("unparseable numeric field {slice:?} in RFC 3339 timestamp {full:?}"),
    })
}

const fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

const fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Howard Hinnant's exact civil-date to days-since-1970-01-01 conversion.
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if in_quotes {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quotes = false;
            }
        } else if ch == '"' {
            in_quotes = true;
        } else if ch == '#' {
            return &line[..idx];
        }
    }
    line
}

fn parse_toml_basic_string(raw: &str, line_no: usize) -> Result<String, AuthzError> {
    let bytes = raw.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'"' || bytes[bytes.len() - 1] != b'"' {
        return Err(AuthzError::WireFormat {
            detail: format!(
                "disclosure_calendar line {line_no}: expected double-quoted string, got {raw:?}"
            ),
        });
    }
    let mut out = String::with_capacity(bytes.len() - 2);
    let mut chars = raw[1..raw.len() - 1].chars();
    while let Some(ch) = chars.next() {
        if ch == '"' || ch.is_control() {
            return Err(AuthzError::WireFormat {
                detail: format!(
                    "disclosure_calendar line {line_no}: unescaped quote or control character in string"
                ),
            });
        }
        if ch == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                other => {
                    return Err(AuthzError::WireFormat {
                        detail: format!(
                            "disclosure_calendar line {line_no}: unsupported escape \\{other:?}"
                        ),
                    });
                }
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

/// Determinism declaration of a verb crossing a wall boundary (`BD-348`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerbDeterminism {
    /// Registered deterministic verb eligible for dual-run non-interference verification.
    Deterministic,
    /// Non-deterministic or LLM-mediated verb — ALWAYS refused fail-closed at the wall boundary.
    NonDeterministic,
}

/// Store object evaluated by the wall-crossing non-interference check (`BD-348`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonInterferenceObject<T> {
    pub object_id: String,
    pub label: Confidentiality,
    pub disclosure: Option<DisclosureState>,
    /// Availability timestamp (UTC ns) compared against `t_pub` for public recipients.
    pub available_at_ns: i64,
    /// True iff this object is itself a filed public disclosure.
    pub is_public_filing: bool,
    pub payload: T,
}

impl<T> NonInterferenceObject<T> {
    /// Effective confidentiality label at `now_ns`, tightening active embargoes and future
    /// scheduled releases (`INV-007`).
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

    /// Implements the `BD-348` purge rule: keep object `o` iff:
    /// 1. `effective_label_at(now_ns) <= clearance` in the confidentiality join-semilattice; AND
    /// 2. for `Public` recipients, `o.available_at_ns <= now_ns` AND
    ///    (`o.is_public_filing || t_pub_ns.is_some_and(|cut| o.available_at_ns <= cut)`).
    #[must_use]
    pub fn visible_to(
        &self,
        clearance: &CompiledClearance,
        now_ns: i64,
        t_pub_ns: Option<i64>,
    ) -> bool {
        if !self.effective_label_at(now_ns).leq(&clearance.clearance) {
            return false;
        }
        if clearance.clearance.is_public() {
            if self.available_at_ns > now_ns {
                return false;
            }
            return self.is_public_filing
                || t_pub_ns.is_some_and(|cut| self.available_at_ns <= cut);
        }
        true
    }
}

/// Deterministic output bytes and canonical BLAKE3 digest compared across full vs. purged runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryOutput {
    payload_bytes: Vec<u8>,
    digest: Digest32,
}

impl BoundaryOutput {
    #[must_use]
    pub fn from_bytes(payload_bytes: Vec<u8>) -> Self {
        let digest = blake3_hash(&payload_bytes);
        Self {
            payload_bytes,
            digest,
        }
    }

    #[must_use]
    pub fn payload_bytes(&self) -> &[u8] {
        &self.payload_bytes
    }

    #[must_use]
    pub const fn digest(&self) -> Digest32 {
        self.digest
    }
}

/// Parameters for one wall-crossing non-interference check (`BD-348`).
#[derive(Debug, Clone)]
pub struct NonInterferenceRequest<'a> {
    pub verb: &'a str,
    pub determinism: VerbDeterminism,
    pub recipient_id: &'a str,
    pub clearance: &'a CompiledClearance,
    pub now_ns: i64,
    /// Public-filing cut `t_pub` from [`DisclosureCalendar::last_public_filing_ns`] (UTC ns).
    pub t_pub_ns: Option<i64>,
}

/// Structured audit summary emitted for every wall-crossing non-interference check (`BD-348`).
///
/// Never carries private influencer object IDs; influencer IDs are recorded exclusively in the
/// internal hash-chained [`AccessLog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryCheckRecord {
    pub verb: String,
    pub recipient: String,
    pub clearance: String,
    pub t_pub_ns: Option<i64>,
    pub digest_full: Option<String>,
    pub digest_purged: Option<String>,
    pub verdict: &'static str,
    pub n_influencers: usize,
}

impl BoundaryCheckRecord {
    /// Emits the canonical one-line JSON log `{verb, recipient, clearance, t_pub, digest_full,
    /// digest_purged, verdict, n_influencers}` required by `BD-348`.
    #[must_use]
    pub fn to_log_json(&self) -> String {
        let opt_str = |v: &Option<String>| match v {
            Some(s) => format!("\"{}\"", escape_json_minimal(s)),
            None => "null".to_string(),
        };
        let t_pub = match self.t_pub_ns {
            Some(ns) => ns.to_string(),
            None => "null".to_string(),
        };
        format!(
            "{{\"verb\":\"{}\",\"recipient\":\"{}\",\"clearance\":\"{}\",\"t_pub\":{},\"digest_full\":{},\"digest_purged\":{},\"verdict\":\"{}\",\"n_influencers\":{}}}",
            escape_json_minimal(&self.verb),
            escape_json_minimal(&self.recipient),
            escape_json_minimal(&self.clearance),
            t_pub,
            opt_str(&self.digest_full),
            opt_str(&self.digest_purged),
            self.verdict,
            self.n_influencers
        )
    }
}

/// Outcome of [`check_wall_non_interference`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NonInterferenceVerdict {
    /// Full-store and purged-store digests match identically; output may cross the boundary.
    Crosses {
        output: BoundaryOutput,
        audit: BoundaryCheckRecord,
    },
    /// Non-deterministic verb or digest divergence detected; output is blocked fail-closed.
    /// Outbound `refusal.what` never names hidden object IDs (those live only in `wall_log`).
    Refused {
        refusal: Refusal,
        audit: BoundaryCheckRecord,
    },
}

/// Returns the canonically sorted (by `object_id`) subset of `store` visible to `clearance` at
/// `(now_ns, t_pub_ns)` under the `BD-348` purge rule.
#[must_use]
pub fn purge_for_recipient<'a, T>(
    store: &'a [NonInterferenceObject<T>],
    clearance: &CompiledClearance,
    now_ns: i64,
    t_pub_ns: Option<i64>,
) -> Vec<&'a NonInterferenceObject<T>> {
    let mut kept: Vec<&'a NonInterferenceObject<T>> = store
        .iter()
        .filter(|obj| obj.visible_to(clearance, now_ns, t_pub_ns))
        .collect();
    kept.sort_by(|a, b| a.object_id.cmp(&b.object_id));
    kept
}

/// Runs the `BD-348` dual-run wall-crossing non-interference check:
/// 1. Refuses non-deterministic verbs fail-closed before executing `eval`.
/// 2. Evaluates `eval` on the canonically sorted full store AND on a freshly purged store
///    containing ONLY objects visible to `req.clearance` at `(req.now_ns, req.t_pub_ns)`.
/// 3. Lets the output cross ONLY if `digest(eval(full)) == digest(eval(purged))`.
/// 4. On divergence, computes an inclusion-minimal set of hidden influencing objects and logs
///    their IDs exclusively into the internal hash-chained `wall_log` (never in the outbound
///    `Refusal` or structured log line).
pub fn check_wall_non_interference<T, F>(
    store: &[NonInterferenceObject<T>],
    req: &NonInterferenceRequest<'_>,
    wall_log: &mut AccessLog,
    eval: F,
) -> NonInterferenceVerdict
where
    F: Fn(&[&NonInterferenceObject<T>]) -> BoundaryOutput,
{
    let clearance_summary = summarize_clearance(&req.clearance.clearance);

    // 1. Non-deterministic or LLM-mediated verbs NEVER cross the wall non-interference boundary.
    if req.determinism == VerbDeterminism::NonDeterministic {
        wall_log.record(
            req.now_ns,
            req.clearance,
            AccessAction::PublicExport,
            format!("ni-nondet:{}:{}", req.verb, req.recipient_id),
            Vec::new(),
            Vec::new(),
            AccessDecision::Refused(RefusalCode::MnpiWall301),
        );
        let audit = BoundaryCheckRecord {
            verb: req.verb.to_string(),
            recipient: req.recipient_id.to_string(),
            clearance: clearance_summary,
            t_pub_ns: req.t_pub_ns,
            digest_full: None,
            digest_purged: None,
            verdict: "refused_nondeterministic",
            n_influencers: 0,
        };
        return NonInterferenceVerdict::Refused {
            refusal: Refusal::new(
                RefusalCode::MnpiWall301,
                format!(
                    "non-deterministic verb '{}' refused at wall non-interference boundary (BD-348)",
                    req.verb
                ),
            ),
            audit,
        };
    }

    // 2. Partition into canonically sorted full, purged, and hidden views, refusing duplicate
    //    object_ids fail-closed so shadowed labels can never create unstable store ordering.
    let mut full_view: Vec<&NonInterferenceObject<T>> = store.iter().collect();
    full_view.sort_by(|a, b| a.object_id.cmp(&b.object_id));
    if full_view
        .windows(2)
        .any(|w| w[0].object_id == w[1].object_id)
    {
        wall_log.record(
            req.now_ns,
            req.clearance,
            AccessAction::PublicExport,
            format!("ni-dup-id:{}:{}", req.verb, req.recipient_id),
            Vec::new(),
            Vec::new(),
            AccessDecision::Refused(RefusalCode::MnpiWall301),
        );
        let audit = BoundaryCheckRecord {
            verb: req.verb.to_string(),
            recipient: req.recipient_id.to_string(),
            clearance: clearance_summary,
            t_pub_ns: req.t_pub_ns,
            digest_full: None,
            digest_purged: None,
            verdict: "refused_duplicate_id",
            n_influencers: 0,
        };
        return NonInterferenceVerdict::Refused {
            refusal: Refusal::new(
                RefusalCode::MnpiWall301,
                format!(
                    "duplicate object_id detected in store for verb '{}' at wall boundary (BD-348)",
                    req.verb
                ),
            ),
            audit,
        };
    }

    let mut purged_view: Vec<&NonInterferenceObject<T>> = Vec::new();
    let mut hidden_view: Vec<&NonInterferenceObject<T>> = Vec::new();
    for obj in &full_view {
        if obj.visible_to(req.clearance, req.now_ns, req.t_pub_ns) {
            purged_view.push(*obj);
        } else {
            hidden_view.push(*obj);
        }
    }

    // 3. Execute the dual deterministic run over full vs. freshly purged store views.
    let out_full = eval(&full_view);
    let out_purged = eval(&purged_view);
    let full_hex = out_full.digest().to_hex();
    let purged_hex = out_purged.digest().to_hex();

    if out_full.digest() == out_purged.digest() {
        let (vis_walls, vis_ventures) = collect_labels(&purged_view, req.now_ns);
        wall_log.record(
            req.now_ns,
            req.clearance,
            AccessAction::PublicExport,
            format!("ni-cross:{}:{}", req.verb, req.recipient_id),
            vis_walls,
            vis_ventures,
            AccessDecision::Allowed,
        );
        let audit = BoundaryCheckRecord {
            verb: req.verb.to_string(),
            recipient: req.recipient_id.to_string(),
            clearance: clearance_summary,
            t_pub_ns: req.t_pub_ns,
            digest_full: Some(full_hex),
            digest_purged: Some(purged_hex),
            verdict: "crosses",
            n_influencers: 0,
        };
        return NonInterferenceVerdict::Crosses {
            output: out_purged,
            audit,
        };
    }

    // 4. Divergence detected: first confirm `eval` is deterministic on `purged_view` itself so a
    //    secretly non-deterministic verb cannot falsely blame innocent hidden records.
    let purged_recheck = if hidden_view.is_empty() {
        false
    } else {
        eval(&purged_view).digest() == out_purged.digest()
    };
    if hidden_view.is_empty() || !purged_recheck {
        wall_log.record(
            req.now_ns,
            req.clearance,
            AccessAction::PublicExport,
            format!("ni-nondet-runtime:{}:{}", req.verb, req.recipient_id),
            Vec::new(),
            Vec::new(),
            AccessDecision::Refused(RefusalCode::MnpiWall301),
        );
        let audit = BoundaryCheckRecord {
            verb: req.verb.to_string(),
            recipient: req.recipient_id.to_string(),
            clearance: clearance_summary,
            t_pub_ns: req.t_pub_ns,
            digest_full: Some(full_hex),
            digest_purged: Some(purged_hex),
            verdict: "refused_nondeterministic",
            n_influencers: 0,
        };
        return NonInterferenceVerdict::Refused {
            refusal: Refusal::new(
                RefusalCode::MnpiWall301,
                format!(
                    "verb '{}' produced diverging digests across identical store views and was refused at the wall boundary (BD-348)",
                    req.verb
                ),
            ),
            audit,
        };
    }

    // 5. True interference detected: find an inclusion-minimal influencing set from `hidden_view`.
    let influencers =
        find_minimal_influencers(&purged_view, &hidden_view, out_purged.digest(), &eval);

    let refusal_code = classify_influencer_refusal(&influencers, req.clearance, req.now_ns);
    let (inf_walls, inf_ventures) = collect_labels(&influencers, req.now_ns);

    // Record each influencing object ID strictly inside the internal hash-chained wall log.
    for obj in &influencers {
        let eff = obj.effective_label_at(req.now_ns);
        let w: Vec<String> = eff.walls().map(|x| x.as_str().to_string()).collect();
        let v: Vec<String> = eff.ventures().map(|x| x.as_str().to_string()).collect();
        wall_log.record(
            req.now_ns,
            req.clearance,
            AccessAction::PublicExport,
            format!("ni-influencer:{}:{}", req.verb, obj.object_id),
            w,
            v,
            AccessDecision::Refused(refusal_code),
        );
    }
    wall_log.record(
        req.now_ns,
        req.clearance,
        AccessAction::PublicExport,
        format!("ni-refused:{}:{}", req.verb, req.recipient_id),
        inf_walls,
        inf_ventures,
        AccessDecision::Refused(refusal_code),
    );

    let audit = BoundaryCheckRecord {
        verb: req.verb.to_string(),
        recipient: req.recipient_id.to_string(),
        clearance: clearance_summary,
        t_pub_ns: req.t_pub_ns,
        digest_full: Some(full_hex),
        digest_purged: Some(purged_hex),
        verdict: "refused_interference",
        n_influencers: influencers.len(),
    };

    // Outbound refusal NEVER discloses hidden object IDs, contents, or influencer counts.
    let detail = format!(
        "output of verb '{}' depends on records outside recipient clearance or public cut and was refused at the wall boundary (BD-348)",
        req.verb
    );
    NonInterferenceVerdict::Refused {
        refusal: Refusal::new(refusal_code, detail),
        audit,
    }
}

fn find_minimal_influencers<'a, T, F>(
    purged: &[&'a NonInterferenceObject<T>],
    hidden: &[&'a NonInterferenceObject<T>],
    purged_digest: Digest32,
    eval: &F,
) -> Vec<&'a NonInterferenceObject<T>>
where
    F: Fn(&[&NonInterferenceObject<T>]) -> BoundaryOutput,
{
    // Delta-debugging chunk reduction (`ddmin`) followed by exact 1-minimal pruning so large
    // multi-site stores converge quickly while staying guaranteed inclusion-minimal.
    let mut witness: Vec<&'a NonInterferenceObject<T>> = hidden.to_vec();
    let mut gran: usize = 2;
    while witness.len() >= 2 && gran <= witness.len() {
        let chunk_size = witness.len().div_ceil(gran);
        let mut reduced = false;
        let mut start = 0usize;
        while start < witness.len() {
            let end = (start + chunk_size).min(witness.len());
            let mut complement = Vec::with_capacity(witness.len() - (end - start));
            complement.extend_from_slice(&witness[..start]);
            complement.extend_from_slice(&witness[end..]);
            if diverges_from_purged(purged, &complement, purged_digest, eval) {
                witness = complement;
                gran = (gran - 1).max(2);
                reduced = true;
                break;
            }
            start = end;
        }
        if !reduced {
            if gran == witness.len() {
                break;
            }
            gran = (gran * 2).min(witness.len());
        }
    }

    // Final exact single-element pass guarantees strict 1-minimality on the reduced witness.
    let mut idx = 0usize;
    while idx < witness.len() && witness.len() > 1 {
        let mut trial = Vec::with_capacity(witness.len() - 1);
        trial.extend_from_slice(&witness[..idx]);
        trial.extend_from_slice(&witness[idx + 1..]);
        if diverges_from_purged(purged, &trial, purged_digest, eval) {
            witness = trial;
        } else {
            idx += 1;
        }
    }
    witness
}

fn diverges_from_purged<T, F>(
    purged: &[&NonInterferenceObject<T>],
    extra: &[&NonInterferenceObject<T>],
    purged_digest: Digest32,
    eval: &F,
) -> bool
where
    F: Fn(&[&NonInterferenceObject<T>]) -> BoundaryOutput,
{
    let mut combined = Vec::with_capacity(purged.len() + extra.len());
    combined.extend_from_slice(purged);
    combined.extend_from_slice(extra);
    combined.sort_by(|a, b| a.object_id.cmp(&b.object_id));
    eval(&combined).digest() != purged_digest
}

fn classify_influencer_refusal<T>(
    influencers: &[&NonInterferenceObject<T>],
    clearance: &CompiledClearance,
    now_ns: i64,
) -> RefusalCode {
    if clearance.clearance.is_public() {
        return RefusalCode::MnpiWall301;
    }
    let mut saw_venture_only = false;
    for obj in influencers {
        let eff = obj.effective_label_at(now_ns);
        if let Some(code) = eff.refusal_over(&clearance.clearance) {
            if code == RefusalCode::MnpiWall301 {
                return RefusalCode::MnpiWall301;
            }
            if code == RefusalCode::VentureWall302 {
                saw_venture_only = true;
            }
        }
    }
    if saw_venture_only {
        RefusalCode::VentureWall302
    } else {
        RefusalCode::MnpiWall301
    }
}

fn collect_labels<T>(
    objects: &[&NonInterferenceObject<T>],
    now_ns: i64,
) -> (Vec<String>, Vec<String>) {
    let mut walls = BTreeSet::new();
    let mut ventures = BTreeSet::new();
    for obj in objects {
        let eff = obj.effective_label_at(now_ns);
        for w in eff.walls() {
            walls.insert(w.as_str().to_string());
        }
        for v in eff.ventures() {
            ventures.insert(v.as_str().to_string());
        }
    }
    (walls.into_iter().collect(), ventures.into_iter().collect())
}

fn summarize_clearance(c: &Confidentiality) -> String {
    if c.is_public() {
        return "Public".to_string();
    }
    let walls: Vec<&str> = c.walls().map(WallId::as_str).collect();
    let ventures: Vec<&str> = c.ventures().map(VentureId::as_str).collect();
    if walls.is_empty() && ventures.is_empty() {
        return "Internal".to_string();
    }
    format!(
        "Internal+ventures:[{}]+walls:[{}]",
        ventures.join(","),
        walls.join(",")
    )
}

fn escape_json_minimal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(&mut out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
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

    #[test]
    fn test_bd348_rfc3339_timezones_and_committed_disclosure_calendar_golden() {
        // 1. Exact RFC 3339 parsing across time zones (ET -05:00 == UTC Z == JST +09:00) and leap years.
        let et = parse_rfc3339_utc_ns("2026-11-09T06:00:00-05:00").expect("ET");
        let utc = parse_rfc3339_utc_ns("2026-11-09T11:00:00Z").expect("UTC");
        let jst = parse_rfc3339_utc_ns("2026-11-09T20:00:00+09:00").expect("JST");
        assert_eq!(et, utc);
        assert_eq!(utc, jst);
        let frac = parse_rfc3339_utc_ns("2026-11-09T11:00:00.250Z").expect("frac");
        assert_eq!(frac - utc, 250_000_000);
        assert!(parse_rfc3339_utc_ns("2024-02-29T12:00:00Z").is_ok());
        assert!(parse_rfc3339_utc_ns("2025-02-29T12:00:00Z").is_err());
        assert!(parse_rfc3339_utc_ns("2026-11-09T06:00:00").is_err());
        assert!(parse_rfc3339_utc_ns("2026-11-09T24:00:00Z").is_err());
        assert!(parse_rfc3339_utc_ns("2026-11-09T06:00:00+25:00").is_err());
        // Multi-byte UTF-8 input must refuse cleanly without slicing panics.
        assert!(parse_rfc3339_utc_ns("20€€-11-09T06:00:00Z").is_err());

        // 2. Load committed `registries/disclosure_calendar.toml` and verify deterministic digest + cuts.
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root");
        let cal = DisclosureCalendar::load_from_workspace(root).expect("load committed calendar");
        assert_eq!(cal.schema(), DISCLOSURE_CALENDAR_SCHEMA);
        assert_eq!(cal.calendar_epoch(), 1);
        assert_eq!(cal.rows().len(), 11);
        let cal2 = DisclosureCalendar::load_from_workspace(root).expect("reload");
        assert_eq!(cal.digest_hex(), cal2.digest_hex());
        assert_eq!(
            cal.digest_hex(),
            "405a8dea4632dee43ac7793e61ee34eb35a1e71eee5f3f01682eaeb14393a3ec",
            "committed registries/disclosure_calendar.toml golden digest drift"
        );

        // One second before Barrick Q3 2026 release (05:59:59 ET) -> Q2 2026 cut (2026-08-10T00:00:00Z).
        let q2_ns = parse_rfc3339_utc_ns("2026-08-10T00:00:00Z").expect("q2");
        let q3_ns = parse_rfc3339_utc_ns("2026-11-09T06:00:00-05:00").expect("q3");
        assert_eq!(cal.last_public_filing_ns("barrick", q3_ns - 1), Some(q2_ns));
        // Exactly at Q3 2026 release (expressed in UTC or +09:00) -> Q3 2026 cut!
        assert_eq!(cal.last_public_filing_ns("BARRICK", q3_ns), Some(q3_ns));
        assert_eq!(
            cal.last_public_filing_ns(
                "barrick",
                parse_rfc3339_utc_ns("2024-01-01T00:00:00Z").expect("pre")
            ),
            None
        );

        // 3. Blackout windows do NOT advance `t_pub` and toggle `in_blackout` cleanly across timezones.
        let synthetic_cal = DisclosureCalendar::parse(
            r#"
schema = "fmine.disclosure_calendar/1"
calendar_epoch = 1

[[row]]
issuer = "syn"
event = "quarterly_results"
period = "2026Q2"
at = "2026-08-10T06:00:00-04:00"
source_locator = "syn_q2.pdf"
source_sha256 = "0000000000000000000000000000000000000000000000000000000000000001"

[[row]]
issuer = "syn"
event = "blackout_start"
period = "2026Q3"
at = "2026-10-01T00:00:00-04:00"
source_locator = "syn_policy.pdf"
source_sha256 = "0000000000000000000000000000000000000000000000000000000000000002"

[[row]]
issuer = "syn"
event = "blackout_end"
period = "2026Q3"
at = "2026-11-11T00:00:00-05:00"
source_locator = "syn_policy.pdf"
source_sha256 = "0000000000000000000000000000000000000000000000000000000000000003"
"#,
        )
        .expect("parse synthetic cal");
        let t_q2 = parse_rfc3339_utc_ns("2026-08-10T10:00:00Z").expect("q2");
        let t_mid_bo = parse_rfc3339_utc_ns("2026-10-15T12:00:00Z").expect("mid");
        let t_after_bo = parse_rfc3339_utc_ns("2026-11-11T05:00:00Z").expect("after");
        assert_eq!(
            synthetic_cal.last_public_filing_ns("syn", t_mid_bo),
            Some(t_q2)
        );
        assert!(synthetic_cal.in_blackout("syn", t_mid_bo));
        assert!(!synthetic_cal.in_blackout("syn", t_after_bo));

        // Exact timestamp tie between blackout_start and blackout_end fails closed (in_blackout == true).
        let tie_cal = DisclosureCalendar::parse(
            r#"
schema = "fmine.disclosure_calendar/1"
calendar_epoch = 1

[[row]]
issuer = "tie"
event = "blackout_start"
period = "2026Q3"
at = "2026-10-01T00:00:00Z"
source_locator = "tie_policy.pdf"
source_sha256 = "0000000000000000000000000000000000000000000000000000000000000001"

[[row]]
issuer = "tie"
event = "blackout_end"
period = "2026Q3"
at = "2026-10-01T00:00:00Z"
source_locator = "tie_policy.pdf"
source_sha256 = "0000000000000000000000000000000000000000000000000000000000000002"
"#,
        )
        .expect("parse tie cal");
        let t_tie = parse_rfc3339_utc_ns("2026-10-01T00:00:00Z").expect("tie");
        assert!(tie_cal.in_blackout("tie", t_tie));

        // 4. Malformed calendars fail closed (bad schema, bad sha256, unknown key, unescaped inner quote, duplicate row).
        assert!(DisclosureCalendar::parse("schema = \"wrong\"\ncalendar_epoch = 1\n").is_err());
        assert!(
            DisclosureCalendar::parse(
                "schema = \"fmine.disclosure_calendar/1\"\ncalendar_epoch = 1\n[[row]]\nissuer = \"a\" junk \"b\"\nevent = \"annual\"\nperiod = \"2025\"\nat = \"2026-02-05T00:00:00Z\"\nsource_locator = \"x\"\nsource_sha256 = \"0000000000000000000000000000000000000000000000000000000000000001\"\n"
            )
            .is_err()
        );
        assert!(
            DisclosureCalendar::parse(
                "schema = \"fmine.disclosure_calendar/1\"\ncalendar_epoch = 1\n[[row]]\nissuer = \"a\"\nevent = \"annual\"\nperiod = \"2025\"\nat = \"2026-02-05T00:00:00Z\"\nsource_locator = \"x\"\nsource_sha256 = \"NOTHEX\"\n"
            )
            .is_err()
        );
    }

    #[test]
    fn test_bd348_purge_partial_order_ranking_count_absence_and_nondet_refusals() {
        let reg = LabelRegistry::new(["V1", "V2"], ["W-Q3-OPS"]).expect("labels");
        let v1 = reg.venture("V1").expect("v1");
        let v2 = reg.venture("V2").expect("v2");
        let w_q3 = reg.wall("W-Q3-OPS").expect("w_q3");

        let pub_clearance = CompiledClearance {
            principal_kind: PrincipalKind::Agent,
            principal_id: "public-ir-agent".to_string(),
            clearance: Confidentiality::public(),
            can_release_mnpi: false,
            can_cross_venture: false,
        };
        let v1_clearance = CompiledClearance {
            principal_kind: PrincipalKind::Agent,
            principal_id: "jv-v1-agent".to_string(),
            clearance: Confidentiality::venture(v1.clone()),
            can_release_mnpi: false,
            can_cross_venture: false,
        };

        let t_pub = parse_rfc3339_utc_ns("2026-08-10T00:00:00Z").expect("t_pub");
        let now_ns = parse_rfc3339_utc_ns("2026-10-15T12:00:00Z").expect("now");

        // 1. Purge partial order: Venture(V1) sees Public/Internal/V1, NEVER V2 or Mnpi(W-Q3-OPS).
        let objects = vec![
            NonInterferenceObject {
                object_id: "pub_q2_site_a".to_string(),
                label: Confidentiality::public(),
                disclosure: None,
                available_at_ns: t_pub - 1_000,
                is_public_filing: true,
                payload: ("Site A", 1_450i64, false),
            },
            NonInterferenceObject {
                object_id: "pub_q2_site_b".to_string(),
                label: Confidentiality::public(),
                disclosure: None,
                available_at_ns: t_pub - 1_000,
                is_public_filing: true,
                payload: ("Site B", 1_400i64, false),
            },
            NonInterferenceObject {
                object_id: "pub_post_cut_unfiled".to_string(),
                label: Confidentiality::public(),
                disclosure: None,
                available_at_ns: t_pub + 1_000,
                is_public_filing: false,
                payload: ("Site C", 1_300i64, false),
            },
            NonInterferenceObject {
                object_id: "v1_plan".to_string(),
                label: Confidentiality::venture(v1),
                disclosure: None,
                available_at_ns: now_ns - 10,
                is_public_filing: false,
                payload: ("Site A", 1_460i64, false),
            },
            NonInterferenceObject {
                object_id: "v2_plan".to_string(),
                label: Confidentiality::venture(v2),
                disclosure: None,
                available_at_ns: now_ns - 10,
                is_public_filing: false,
                payload: ("Site D", 1_900i64, false),
            },
            NonInterferenceObject {
                object_id: "mnpi-flash-site-b-q3".to_string(),
                label: Confidentiality::mnpi(w_q3.clone()),
                disclosure: Some(DisclosureState::Embargoed {
                    wall: w_q3,
                    since_ns: t_pub + 500,
                }),
                available_at_ns: now_ns - 100,
                is_public_filing: false,
                payload: ("Site B", 2_100i64, true), // Site B throughput -15% -> highest review score + open investigation!
            },
        ];

        let purged_v1: Vec<&str> =
            purge_for_recipient(&objects, &v1_clearance, now_ns, Some(t_pub))
                .into_iter()
                .map(|o| o.object_id.as_str())
                .collect();
        assert!(purged_v1.contains(&"pub_q2_site_a"));
        assert!(purged_v1.contains(&"v1_plan"));
        assert!(!purged_v1.contains(&"v2_plan"));
        assert!(!purged_v1.contains(&"mnpi-flash-site-b-q3"));

        let purged_pub: Vec<&str> =
            purge_for_recipient(&objects, &pub_clearance, now_ns, Some(t_pub))
                .into_iter()
                .map(|o| o.object_id.as_str())
                .collect();
        assert_eq!(purged_pub, vec!["pub_q2_site_a", "pub_q2_site_b"]);

        // Future-dated public filing (available_at_ns > now_ns) must NOT be visible before now_ns.
        let future_filing = NonInterferenceObject {
            object_id: "pub_future_q4".to_string(),
            label: Confidentiality::public(),
            disclosure: None,
            available_at_ns: now_ns + 1_000,
            is_public_filing: true,
            payload: ("Site A", 999i64, false),
        };
        assert!(!future_filing.visible_to(&pub_clearance, now_ns, Some(t_pub)));
        assert!(future_filing.visible_to(&pub_clearance, now_ns + 1_000, Some(t_pub)));

        let mut wall_log = AccessLog::new();

        // 2. Worked example (K.5 row 12): "Which site most needs review?" — full ranks Site B first
        //    due to MNPI flash note, purged ranks Site A first -> REFUSED (FMINE-REF-301), exact
        //    influencer recorded ONLY in internal wall_log!
        let rank_req = NonInterferenceRequest {
            verb: "triage rank-sites",
            determinism: VerbDeterminism::Deterministic,
            recipient_id: "external-ir-briefing",
            clearance: &pub_clearance,
            now_ns,
            t_pub_ns: Some(t_pub),
        };
        let rank_verdict =
            check_wall_non_interference(&objects, &rank_req, &mut wall_log, |view| {
                let mut site_risk: BTreeMap<&str, i64> = BTreeMap::new();
                for obj in view {
                    if obj.object_id.starts_with("pub_q2_") || obj.object_id.starts_with("mnpi-") {
                        let entry = site_risk.entry(obj.payload.0).or_insert(0);
                        *entry = (*entry).max(obj.payload.1);
                    }
                }
                let top = site_risk
                    .into_iter()
                    .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0)))
                    .map_or("none", |(site, _)| site);
                BoundaryOutput::from_bytes(format!("top_review_site={top}").into_bytes())
            });
        match rank_verdict {
            NonInterferenceVerdict::Refused { refusal, audit } => {
                assert_eq!(refusal.code, RefusalCode::MnpiWall301.as_str());
                assert_eq!(refusal.exit_code, 7);
                assert!(!refusal.what.contains("mnpi-flash-site-b-q3"));
                assert!(!refusal.what.contains("Site B"));
                assert_eq!(audit.verdict, "refused_interference");
                assert_eq!(audit.n_influencers, 1);
                let log_line = audit.to_log_json();
                assert!(!log_line.contains("mnpi-flash-site-b-q3"));
                assert!(log_line.contains("\"n_influencers\":1"));
            }
            NonInterferenceVerdict::Crosses { .. } => {
                panic!("MNPI ranking leak MUST be refused at wall boundary");
            }
        }
        assert!(wall_log.verify_chain());
        assert!(
            wall_log
                .events_for_wall("W-Q3-OPS")
                .iter()
                .any(|e| e.target_id.contains("mnpi-flash-site-b-q3"))
        );

        // 3. Purely public historical query (Q2 2026 AISC for Site A) -> equal digests -> CROSSES!
        let pub_req = NonInterferenceRequest {
            verb: "assure public-aisc-site-a",
            determinism: VerbDeterminism::Deterministic,
            recipient_id: "external-ir-briefing",
            clearance: &pub_clearance,
            now_ns,
            t_pub_ns: Some(t_pub),
        };
        let pub_verdict = check_wall_non_interference(&objects, &pub_req, &mut wall_log, |view| {
            let val = view
                .iter()
                .find(|o| o.object_id == "pub_q2_site_a")
                .map_or(0, |o| o.payload.1);
            BoundaryOutput::from_bytes(format!("site_a_q2_aisc={val}").into_bytes())
        });
        match pub_verdict {
            NonInterferenceVerdict::Crosses { output, audit } => {
                assert_eq!(output.payload_bytes(), b"site_a_q2_aisc=1450");
                assert_eq!(audit.verdict, "crosses");
                assert_eq!(audit.digest_full, audit.digest_purged);
                assert_eq!(audit.n_influencers, 0);
            }
            NonInterferenceVerdict::Refused { refusal, .. } => {
                panic!("purely public historical query must cross: {refusal:?}");
            }
        }

        // 4. Count-only & absence-only leak ("how many sites have an open investigation?" 0 -> 1) caught!
        let count_req = NonInterferenceRequest {
            verb: "ops open-investigations-count",
            determinism: VerbDeterminism::Deterministic,
            recipient_id: "external-ir-briefing",
            clearance: &pub_clearance,
            now_ns,
            t_pub_ns: Some(t_pub),
        };
        let count_verdict =
            check_wall_non_interference(&objects, &count_req, &mut wall_log, |view| {
                let open_count = view.iter().filter(|o| o.payload.2).count();
                BoundaryOutput::from_bytes(format!("open_investigations={open_count}").into_bytes())
            });
        match count_verdict {
            NonInterferenceVerdict::Refused { refusal, audit } => {
                assert_eq!(refusal.code, RefusalCode::MnpiWall301.as_str());
                assert_eq!(audit.n_influencers, 1);
            }
            NonInterferenceVerdict::Crosses { .. } => {
                panic!("count-only leak MUST be caught by non-interference check");
            }
        }

        // 5. Non-deterministic verb ALWAYS refuses fail-closed without executing `eval`.
        let nondet_req = NonInterferenceRequest {
            verb: "llm narrative-summary",
            determinism: VerbDeterminism::NonDeterministic,
            recipient_id: "external-ir-briefing",
            clearance: &pub_clearance,
            now_ns,
            t_pub_ns: Some(t_pub),
        };
        let nondet_verdict =
            check_wall_non_interference(&objects, &nondet_req, &mut wall_log, |_| {
                panic!("non-deterministic verb must be refused BEFORE executing eval");
            });
        match nondet_verdict {
            NonInterferenceVerdict::Refused { refusal, audit } => {
                assert_eq!(refusal.code, RefusalCode::MnpiWall301.as_str());
                assert_eq!(refusal.exit_code, 7);
                assert_eq!(audit.verdict, "refused_nondeterministic");
                assert_eq!(audit.digest_full, None);
                assert_eq!(audit.digest_purged, None);
            }
            NonInterferenceVerdict::Crosses { .. } => {
                panic!("non-deterministic verb must never cross");
            }
        }
        assert!(wall_log.verify_chain());

        // 6. Duplicate object_id (shadowing attempt) refuses fail-closed before invoking eval.
        let dup_store = vec![objects[0].clone(), objects[0].clone()];
        let dup_verdict = check_wall_non_interference(&dup_store, &pub_req, &mut wall_log, |_| {
            panic!("duplicate object_id must refuse before eval");
        });
        match dup_verdict {
            NonInterferenceVerdict::Refused { refusal, audit } => {
                assert_eq!(refusal.code, RefusalCode::MnpiWall301.as_str());
                assert_eq!(audit.verdict, "refused_duplicate_id");
            }
            NonInterferenceVerdict::Crosses { .. } => {
                panic!("duplicate object_id must refuse");
            }
        }
        // 7. Secretly non-deterministic eval declared as Deterministic is detected on the purged
        //    re-check and refused as `refused_nondeterministic` with 0 blamed hidden influencers.
        let calls = std::cell::Cell::new(0u64);
        let flaky_verdict = check_wall_non_interference(&objects, &pub_req, &mut wall_log, |_| {
            let n = calls.get();
            calls.set(n + 1);
            BoundaryOutput::from_bytes(format!("flaky_call={n}").into_bytes())
        });
        match flaky_verdict {
            NonInterferenceVerdict::Refused { refusal, audit } => {
                assert_eq!(refusal.code, RefusalCode::MnpiWall301.as_str());
                assert_eq!(audit.verdict, "refused_nondeterministic");
                assert_eq!(audit.n_influencers, 0);
            }
            NonInterferenceVerdict::Crosses { .. } => {
                panic!("secretly non-deterministic eval must be refused");
            }
        }
        assert!(wall_log.verify_chain());
    }
}
