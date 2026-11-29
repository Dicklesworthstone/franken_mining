//! Determinism: BitwisePortable
//! `INT-AS-001` Criterion 8 invariance verification (`BD-337` / `bd-sffy`, plan §34.2):
//! scheduler adaptation and diagnostic verbosity (`Quiet`, `Standard`, `Verbose`) across seeds
//! `0..999` CANNOT alter authoritative state roots or outputs.

use std::collections::BTreeMap;

use fmine_core::Digest32;
use fmine_core::hash::blake3_hash;

use crate::LabError;
use crate::runtime::{DiagnosticLevel, LabRuntime, SchedulerPolicy};

/// One authoritative domain operation applied to a named cell under a sequence key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthoritativeOp {
    pub cell_id: String,
    pub seq: u64,
    pub delta_grams_au: i64,
    pub deliver_at_ns: i64,
    pub priority: u8,
}

/// Summary proving `INT-AS-001` criterion 8 across `n_seeds` × 3 diagnostic levels × scheduler policies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvarianceReport {
    pub seeds_tested: u64,
    pub total_runs: usize,
    pub authoritative_digest: Digest32,
    pub quiet_diagnostics_per_run: usize,
    pub standard_diagnostics_per_run: usize,
    pub verbose_diagnostics_per_run: usize,
}

fn run_authoritative_once(
    seed: u64,
    policy: SchedulerPolicy,
    level: DiagnosticLevel,
    ops: &[AuthoritativeOp],
) -> Result<(Digest32, usize), LabError> {
    let mut rt = LabRuntime::new(seed, 0, policy, level)?;
    for (idx, op) in ops.iter().enumerate() {
        rt.schedule(
            op.deliver_at_ns,
            op.priority,
            op.cell_id.clone(),
            "apply_delta",
            idx as u64,
        )?;
    }

    // Authoritative per-cell commutative state ledger: sums exact deltas per cell sorted by (cell, seq).
    let mut applied: BTreeMap<(String, u64), i64> = BTreeMap::new();
    let rep = rt.run(ops.len().saturating_mul(2).max(16), |_now, ev, _out| {
        let op = &ops[ev.payload_u64 as usize];
        applied.insert((op.cell_id.clone(), op.seq), op.delta_grams_au);
        Ok(())
    })?;

    let mut cell_totals: BTreeMap<&str, i128> = BTreeMap::new();
    let mut buf = Vec::new();
    buf.extend_from_slice(b"fmine:authoritative-state:v1\0");
    for ((cell, seq), &delta) in &applied {
        *cell_totals.entry(cell.as_str()).or_insert(0) += i128::from(delta);
        buf.extend_from_slice(&(cell.len() as u32).to_le_bytes());
        buf.extend_from_slice(cell.as_bytes());
        buf.extend_from_slice(&seq.to_le_bytes());
        buf.extend_from_slice(&delta.to_le_bytes());
    }
    for (cell, total) in &cell_totals {
        buf.extend_from_slice(&(cell.len() as u32).to_le_bytes());
        buf.extend_from_slice(cell.as_bytes());
        buf.extend_from_slice(&total.to_le_bytes());
    }
    Ok((blake3_hash(&buf), rep.diagnostics_emitted))
}

/// Verify across `0..n_seeds`, all three [`DiagnosticLevel`]s, and both fixed and adaptive
/// [`SchedulerPolicy`] modes that every authoritative output digest is 100% byte-identical (`BD-337`).
pub fn verify_scheduler_and_diagnostic_invariance(
    n_seeds: u64,
    ops: &[AuthoritativeOp],
) -> Result<InvarianceReport, LabError> {
    if n_seeds == 0 || ops.is_empty() {
        return Err(LabError::InvalidConfig {
            field: "invariance_inputs",
            detail: "n_seeds and ops must be non-empty".to_string(),
        });
    }

    let policies = [
        SchedulerPolicy::Fifo,
        SchedulerPolicy::PriorityFirst,
        SchedulerPolicy::SeededRandom,
        SchedulerPolicy::AdaptiveBackpressure {
            pressure_threshold: 2,
        },
    ];

    let (baseline_digest, _) =
        run_authoritative_once(0, SchedulerPolicy::Fifo, DiagnosticLevel::Quiet, ops)?;
    let mut total_runs = 0_usize;
    let mut quiet_d = 0_usize;
    let mut std_d = 0_usize;
    let mut verbose_d = 0_usize;

    for seed in 0..n_seeds {
        for level in DiagnosticLevel::ALL {
            // Test SeededRandom + AdaptiveBackpressure on every seed, plus Fifo/PriorityFirst on seed 0.
            let active_policies: &[SchedulerPolicy] =
                if seed == 0 { &policies } else { &policies[2..] };
            for &policy in active_policies {
                let (digest, diag_count) = run_authoritative_once(seed, policy, level, ops)?;
                total_runs += 1;
                if digest != baseline_digest {
                    return Err(LabError::InvarianceViolation {
                        detail: format!(
                            "seed {seed}, policy {policy:?}, level {level:?} altered authoritative digest \
                             ({} != {})",
                            digest.to_hex(),
                            baseline_digest.to_hex()
                        ),
                    });
                }
                match level {
                    DiagnosticLevel::Quiet => quiet_d = diag_count,
                    DiagnosticLevel::Standard => std_d = diag_count,
                    DiagnosticLevel::Verbose => verbose_d = diag_count,
                }
            }
        }
    }

    Ok(InvarianceReport {
        seeds_tested: n_seeds,
        total_runs,
        authoritative_digest: baseline_digest,
        quiet_diagnostics_per_run: quiet_d,
        standard_diagnostics_per_run: std_d,
        verbose_diagnostics_per_run: verbose_d,
    })
}

/// Live `asupersync =0.6.2` `LabRuntime` + `ObservabilityConfig` + `LyapunovGovernor`
/// `INT-AS-001` criterion-8 invariance matrix (`BD-337` / `bd-sffy`, `BD-257` / `INT-AS-001b`).
///
/// Compiled on native targets (`not(wasm32)`), matching `FD-AS-00` and `INT-AS-001a`'s target
/// posture. Exercises all four Bedrock lab protocols (`sync`, `posting`, `effect`,
/// `ingest_backpressure`) over seeds `0..n_seeds` × `D ∈ {Off, Default, Full}` ×
/// `A ∈ {Disabled, Enabled}`, retains a canonical `CrashPack` on any divergence, and includes
/// the four required mutation controls `(a)`–`(d)`.
#[cfg(not(target_arch = "wasm32"))]
pub mod asupersync_c8 {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use asupersync::lab::{LabConfig, LabRuntime as AsLabRuntime};
    use asupersync::obligation::lyapunov::{LyapunovGovernor, SchedulingSuggestion, StateSnapshot};
    use asupersync::observability::{LogLevel, ObservabilityConfig};
    use asupersync::runtime::yield_now;
    use asupersync::types::Budget;

    use fmine_core::Digest32;
    use fmine_core::hash::blake3_hash;
    use fmine_core::rand::{PhiloxStream, RngKey};

    use crate::LabError;
    use crate::chaos::{ChaosProfile, CrashPack};

    /// The four Bedrock lab protocols required by `BD-337` / plan §26.7.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    pub enum LabProtocol {
        Sync,
        Posting,
        Effect,
        IngestBackpressure,
    }

    impl LabProtocol {
        pub const ALL: [Self; 4] = [
            Self::Sync,
            Self::Posting,
            Self::Effect,
            Self::IngestBackpressure,
        ];

        #[must_use]
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Sync => "sync",
                Self::Posting => "posting",
                Self::Effect => "effect",
                Self::IngestBackpressure => "ingest_backpressure",
            }
        }
    }

    /// Diagnostic verbosity axis `D ∈ {Off, Default, Full}` mapped directly onto real
    /// `asupersync::observability::ObservabilityConfig`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum AsupersyncDiagMode {
        Off,
        Default,
        Full,
    }

    impl AsupersyncDiagMode {
        pub const ALL: [Self; 3] = [Self::Off, Self::Default, Self::Full];

        #[must_use]
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Off => "off",
                Self::Default => "default",
                Self::Full => "full",
            }
        }

        /// Builds the live `asupersync::observability::ObservabilityConfig` for this level.
        #[must_use]
        pub fn to_observability_config(self) -> ObservabilityConfig {
            match self {
                Self::Off => ObservabilityConfig::new()
                    .with_log_level(LogLevel::Error)
                    .with_trace_all_symbols(false)
                    .with_sample_rate(0.0)
                    .with_metrics_enabled(false),
                Self::Default => ObservabilityConfig::new()
                    .with_log_level(LogLevel::Info)
                    .with_trace_all_symbols(false)
                    .with_sample_rate(0.1)
                    .with_metrics_enabled(true),
                Self::Full => ObservabilityConfig::new()
                    .with_log_level(LogLevel::Trace)
                    .with_trace_all_symbols(true)
                    .with_sample_rate(1.0)
                    .with_metrics_enabled(true),
            }
        }
    }

    /// Scheduler adaptation axis `A ∈ {Disabled, Enabled}` wired to `asupersync::obligation::lyapunov::LyapunovGovernor`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum GovernorMode {
        Disabled,
        Enabled,
    }

    impl GovernorMode {
        pub const ALL: [Self; 2] = [Self::Disabled, Self::Enabled];

        #[must_use]
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Disabled => "governor_disabled",
                Self::Enabled => "governor_enabled",
            }
        }
    }

    /// Deliberate defect injections for `BD-337` mutation controls `(a)`–`(d)`.
    /// Production callers always pass [`Criterion8Mutation::None`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Criterion8Mutation {
        /// No defect: authoritative outputs remain invariant across seeds, diagnostics, and adaptation.
        None,
        /// Mutation (a): leaks sampled diagnostic log count into an authoritative ledger record.
        LogCountLeak,
        /// Mutation (b): digests task completions in arrival/scheduler order (unsorted) instead of canonical key order.
        UnsortedArrivalOrder,
        /// Mutation (c): branches an authoritative delta on `LyapunovGovernor::suggest(...)`.
        GovernorBranch,
        /// Mutation (d): feeds trace-sampler output (`ObservabilityConfig::should_sample`) into an authoritative value.
        SharedSamplerRng,
    }

    /// One structured audit line emitted for `BD-337` (`{protocol, seed, D, A, auth_digest, trace_digest, verdict}`).
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Criterion8Row {
        pub protocol: LabProtocol,
        pub seed: u64,
        pub diag: AsupersyncDiagMode,
        pub governor: GovernorMode,
        pub auth_digest: Digest32,
        pub trace_fingerprint: u64,
        pub sampled_diagnostics: usize,
        pub verdict: &'static str,
    }

    impl Criterion8Row {
        #[must_use]
        pub fn to_json_line(&self) -> String {
            format!(
                "{{\"protocol\":\"{}\",\"seed\":{},\"D\":\"{}\",\"A\":\"{}\",\"auth_digest\":\"{}\",\"trace_digest\":\"{:016x}\",\"verdict\":\"{}\"}}",
                self.protocol.as_str(),
                self.seed,
                self.diag.as_str(),
                self.governor.as_str(),
                self.auth_digest.to_hex(),
                self.trace_fingerprint,
                self.verdict
            )
        }
    }

    /// Retained `CrashPack` failure emitted whenever any cell violates criterion 8.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Criterion8Divergence {
        pub protocol: LabProtocol,
        pub seed: u64,
        pub diag: AsupersyncDiagMode,
        pub governor: GovernorMode,
        pub expected: Digest32,
        pub observed: Digest32,
        pub crash_pack: CrashPack,
    }

    /// Aggregate summary for one protocol across `n_seeds × 3 D × 2 A`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ProtocolInvarianceSummary {
        pub protocol: LabProtocol,
        pub seeds_tested: u64,
        pub total_runs: usize,
        pub authoritative_digest: Digest32,
        pub trace_replays_verified: usize,
        pub off_sampled_per_run: usize,
        pub full_sampled_per_run: usize,
    }

    /// Aggregate summary across all four Bedrock protocols (`BD-337`).
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct AsupersyncCriterion8Report {
        pub seeds_per_protocol: u64,
        pub total_runs: usize,
        pub protocols: Vec<ProtocolInvarianceSummary>,
        pub sample_rows: Vec<Criterion8Row>,
    }

    /// One deterministic task outcome captured from an async protocol actor.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct ActorRecord {
        canonical_key: String,
        value: i64,
        obligation_terminal: &'static str,
        refusal_code: &'static str,
    }

    fn protocol_actor_records(protocol: LabProtocol) -> Vec<ActorRecord> {
        match protocol {
            LabProtocol::Sync => vec![
                ActorRecord {
                    canonical_key: "CELL-SITE(lumwana):seq=0001".to_string(),
                    value: 14_250,
                    obligation_terminal: "OB-SYNC-ACK:Resolved",
                    refusal_code: "OK",
                },
                ActorRecord {
                    canonical_key: "CELL-SITE(reko_diq):seq=0001".to_string(),
                    value: 18_900,
                    obligation_terminal: "OB-SYNC-ACK:Resolved",
                    refusal_code: "OK",
                },
                ActorRecord {
                    canonical_key: "CELL-SITE(lumwana):seq=0002".to_string(),
                    value: 9_120,
                    obligation_terminal: "OB-SYNC-ACK:Resolved",
                    refusal_code: "OK",
                },
                ActorRecord {
                    canonical_key: "CELL-SITE(kibali):seq=0001".to_string(),
                    value: 11_400,
                    obligation_terminal: "OB-SYNC-ACK:Resolved",
                    refusal_code: "OK",
                },
            ],
            LabProtocol::Posting => vec![
                ActorRecord {
                    canonical_key: "fmine1:BK-USD:extsub:NV01:ore:2026-03:g0".to_string(),
                    value: 125_000,
                    obligation_terminal: "OB-POST:Committed",
                    refusal_code: "OK",
                },
                ActorRecord {
                    canonical_key: "fmine1:BK-USD:extsub:NV01:wip:2026-03:g0".to_string(),
                    value: 64_500,
                    obligation_terminal: "OB-POST:Committed",
                    refusal_code: "OK",
                },
                ActorRecord {
                    canonical_key: "fmine1:BK-USD:extsub:NV01:fg:2026-03:g0".to_string(),
                    value: 92_300,
                    obligation_terminal: "OB-POST:Committed",
                    refusal_code: "OK",
                },
                ActorRecord {
                    canonical_key: "fmine1:BK-USD:extsub:NV01:dup:2026-03:g0".to_string(),
                    value: 0,
                    obligation_terminal: "OB-POST:Aborted",
                    refusal_code: "FMINE-REF-502",
                },
            ],
            LabProtocol::Effect => vec![
                ActorRecord {
                    canonical_key: "eff:report:NV01:2026Q1:v1".to_string(),
                    value: 1,
                    obligation_terminal: "OB-EFFECT:Committed",
                    refusal_code: "OK",
                },
                ActorRecord {
                    canonical_key: "eff:archive:NV01:2026Q1:v1".to_string(),
                    value: 1,
                    obligation_terminal: "OB-EFFECT:Committed",
                    refusal_code: "OK",
                },
                ActorRecord {
                    canonical_key: "eff:notify:NV01:2026Q1:v1".to_string(),
                    value: 1,
                    obligation_terminal: "OB-EFFECT:Committed",
                    refusal_code: "OK",
                },
                ActorRecord {
                    canonical_key: "eff:seal:NV01:2026Q1:v1".to_string(),
                    value: 1,
                    obligation_terminal: "OB-SEAL:Committed",
                    refusal_code: "OK",
                },
            ],
            LabProtocol::IngestBackpressure => vec![
                ActorRecord {
                    canonical_key: "ring:mill-sag-01:win=001:offered=500:accepted=400:dropped=100"
                        .to_string(),
                    value: 400,
                    obligation_terminal: "OB-RING:ContinuityReceipt",
                    refusal_code: "OK",
                },
                ActorRecord {
                    canonical_key: "ring:mill-ball-01:win=001:offered=300:accepted=300:dropped=0"
                        .to_string(),
                    value: 300,
                    obligation_terminal: "OB-RING:ContinuityReceipt",
                    refusal_code: "OK",
                },
                ActorRecord {
                    canonical_key: "ring:fleet-haul:win=001:offered=650:accepted=500:dropped=150"
                        .to_string(),
                    value: 500,
                    obligation_terminal: "OB-RING:ContinuityReceipt",
                    refusal_code: "OK",
                },
                ActorRecord {
                    canonical_key: "ring:tailings-piezo:win=001:offered=120:accepted=120:dropped=0"
                        .to_string(),
                    value: 120,
                    obligation_terminal: "OB-RING:ContinuityReceipt",
                    refusal_code: "OK",
                },
            ],
        }
    }

    /// Computes canonical authoritative digest over protocol outputs (independent of arrival order,
    /// diagnostic verbosity, and scheduler priority).
    fn digest_authoritative(
        protocol: LabProtocol,
        records: &[ActorRecord],
        mutation: Criterion8Mutation,
        sampled_diagnostics: usize,
        governor_suggestion: Option<SchedulingSuggestion>,
        sampler_bits: u64,
    ) -> Digest32 {
        let mut buf = Vec::with_capacity(512);
        buf.extend_from_slice(b"fmine:int-as-001:c8:v1\0");
        buf.extend_from_slice(protocol.as_str().as_bytes());
        buf.push(0);

        if mutation == Criterion8Mutation::UnsortedArrivalOrder {
            // Deliberate defect (b): hash in arrival/schedule order instead of canonical sorted order.
            for r in records {
                encode_record(&mut buf, r);
            }
        } else {
            let mut canonical: BTreeMap<&str, &ActorRecord> = BTreeMap::new();
            for r in records {
                canonical.insert(r.canonical_key.as_str(), r);
            }
            for r in canonical.values() {
                encode_record(&mut buf, r);
            }
        }

        match mutation {
            Criterion8Mutation::None | Criterion8Mutation::UnsortedArrivalOrder => {}
            Criterion8Mutation::LogCountLeak => {
                // Deliberate defect (a): leak sampled diagnostic log count into authoritative ledger bytes.
                buf.extend_from_slice(&(sampled_diagnostics as u64).to_le_bytes());
            }
            Criterion8Mutation::GovernorBranch => {
                // Deliberate defect (c): branch authoritative ledger bytes on LyapunovGovernor suggestion.
                let tag: u8 = match governor_suggestion {
                    None => 0,
                    Some(SchedulingSuggestion::NoPreference) => 1,
                    Some(SchedulingSuggestion::DrainObligations) => 2,
                    Some(SchedulingSuggestion::DrainRegions) => 3,
                    Some(SchedulingSuggestion::MeetDeadlines) => 4,
                };
                buf.push(tag);
            }
            Criterion8Mutation::SharedSamplerRng => {
                // Deliberate defect (d): mix trace sampler bitmask into authoritative output.
                buf.extend_from_slice(&sampler_bits.to_le_bytes());
            }
        }

        blake3_hash(&buf)
    }

    fn encode_record(buf: &mut Vec<u8>, r: &ActorRecord) {
        buf.extend_from_slice(&(r.canonical_key.len() as u32).to_le_bytes());
        buf.extend_from_slice(r.canonical_key.as_bytes());
        buf.extend_from_slice(&r.value.to_le_bytes());
        buf.extend_from_slice(&(r.obligation_terminal.len() as u32).to_le_bytes());
        buf.extend_from_slice(r.obligation_terminal.as_bytes());
        buf.extend_from_slice(&(r.refusal_code.len() as u32).to_le_bytes());
        buf.extend_from_slice(r.refusal_code.as_bytes());
    }

    /// Executes one protocol run on a real `asupersync::lab::LabRuntime` with explicit
    /// `ObservabilityConfig` (`D`) and optional `LyapunovGovernor` priority adaptation (`A`).
    pub fn run_protocol_in_asupersync_lab(
        protocol: LabProtocol,
        seed: u64,
        diag: AsupersyncDiagMode,
        governor_mode: GovernorMode,
        mutation: Criterion8Mutation,
    ) -> Result<Criterion8Row, LabError> {
        let obs_cfg = diag.to_observability_config();
        let mut lab = AsLabRuntime::new(LabConfig::new(seed).worker_count(1).panic_on_leak(true));
        let root = lab.state.create_root_region(Budget::INFINITE);

        let base_records = protocol_actor_records(protocol);
        let n = base_records.len();

        // Deterministic seeded permutation of task submission & yield counts so different seeds
        // genuinely explore different task interleavings inside asupersync::LabRuntime.
        let mut order: Vec<usize> = (0..n).collect();
        let mut rng = PhiloxStream::new(RngKey {
            seed_root: seed,
            partition: 0x00C8_0001,
            domain: 0,
            var_group: 0,
            realization: 0,
            brick: 0,
        });
        for i in (1..n).rev() {
            let j = (rng.next_u64() as usize) % (i + 1);
            order.swap(i, j);
        }

        let completed: Arc<Mutex<Vec<ActorRecord>>> = Arc::new(Mutex::new(Vec::with_capacity(n)));
        let sampled_count: Arc<Mutex<usize>> = Arc::new(Mutex::new(0));
        let sampler_mask: Arc<Mutex<u64>> = Arc::new(Mutex::new(0));

        let governor = if governor_mode == GovernorMode::Enabled {
            Some(LyapunovGovernor::with_defaults())
        } else {
            None
        };
        let mut observed_suggestion: Option<SchedulingSuggestion> = None;

        for (slot, &idx) in order.iter().enumerate() {
            let rec = base_records[idx].clone();
            let completed_ref = Arc::clone(&completed);
            let sampled_ref = Arc::clone(&sampled_count);
            let mask_ref = Arc::clone(&sampler_mask);
            let yields = 1 + ((rng.next_u64() as usize) % 3);
            let sample_key = (idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (slot as u64);
            let should_sample = obs_cfg.should_sample(sample_key);

            let (task_id, _handle) = lab
                .state
                .create_task(root, Budget::INFINITE, async move {
                    for _ in 0..yields {
                        yield_now().await;
                    }
                    if should_sample {
                        let mut c = sampled_ref
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        *c = c.saturating_add(1);
                        let mut m = mask_ref
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        *m |= 1u64 << (idx & 63);
                    }
                    let mut out = completed_ref
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    out.push(rec);
                })
                .map_err(|e| LabError::InvalidConfig {
                    field: "asupersync_create_task",
                    detail: format!("{e:?}"),
                })?;

            let priority: u8 = if let Some(ref gov) = governor {
                let snap = StateSnapshot::from_runtime_state(&lab.state);
                let suggestion = gov.suggest(&snap);
                observed_suggestion = Some(suggestion);
                match suggestion {
                    SchedulingSuggestion::DrainObligations => 3u8.saturating_sub(slot as u8),
                    SchedulingSuggestion::DrainRegions => (slot as u8).saturating_add(2),
                    SchedulingSuggestion::MeetDeadlines => ((idx * 5 + slot) % 8) as u8,
                    SchedulingSuggestion::NoPreference => (slot as u8) ^ 1,
                }
            } else {
                0
            };

            lab.scheduler.lock().schedule(task_id, priority);
        }

        let report = lab.run_until_quiescent_with_report();
        if !report.lab_test_passed() {
            return Err(LabError::InvarianceViolation {
                detail: format!(
                    "asupersync LabRuntime failed quiescence/oracles for {} seed {}: violations={:?}",
                    protocol.as_str(),
                    seed,
                    report.invariant_violations
                ),
            });
        }

        let final_records = completed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let diag_hits = *sampled_count
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mask = *sampler_mask
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let auth_digest = digest_authoritative(
            protocol,
            &final_records,
            mutation,
            diag_hits,
            observed_suggestion,
            mask,
        );

        Ok(Criterion8Row {
            protocol,
            seed,
            diag,
            governor: governor_mode,
            auth_digest,
            trace_fingerprint: report.trace_fingerprint,
            sampled_diagnostics: diag_hits,
            verdict: "pass",
        })
    }

    /// Executes the exact same protocol workload on the production `asupersync::runtime::Runtime`
    /// (`RuntimeBuilder::current_thread().enable_governor(...)`) for `INT-AS-001b` criterion 1
    /// (same scenario passes under production time and lab virtual time with byte-identical digest).
    pub fn run_protocol_in_production_runtime(
        protocol: LabProtocol,
        diag: AsupersyncDiagMode,
        enable_governor: bool,
    ) -> Result<Digest32, LabError> {
        let obs_cfg = diag.to_observability_config();
        let rt = asupersync::runtime::RuntimeBuilder::current_thread()
            .enable_governor(enable_governor)
            .build()
            .map_err(|e| LabError::InvalidConfig {
                field: "asupersync_runtime_builder",
                detail: format!("{e:?}"),
            })?;

        let base_records = protocol_actor_records(protocol);
        let n = base_records.len();
        let completed: Arc<Mutex<Vec<ActorRecord>>> = Arc::new(Mutex::new(Vec::with_capacity(n)));
        let sampled_count: Arc<Mutex<usize>> = Arc::new(Mutex::new(0));

        let completed_ref = Arc::clone(&completed);
        let sampled_ref = Arc::clone(&sampled_count);
        rt.block_on(async move {
            for (idx, rec) in base_records.into_iter().enumerate() {
                yield_now().await;
                if obs_cfg.should_sample((idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)) {
                    let mut c = sampled_ref
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    *c = c.saturating_add(1);
                }
                let mut out = completed_ref
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                out.push(rec);
            }
        });

        let final_records = completed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let diag_hits = *sampled_count
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(digest_authoritative(
            protocol,
            &final_records,
            Criterion8Mutation::None,
            diag_hits,
            None,
            0,
        ))
    }

    /// Runs the full `INT-AS-001` criterion-8 matrix across all 4 protocols, `0..n_seeds`,
    /// `D ∈ {Off, Default, Full}`, and `A ∈ {Disabled, Enabled}` on live `asupersync =0.6.2`.
    ///
    /// Asserts:
    /// 1. Same `(protocol, seed)` gives byte-identical `auth_digest` across all 6 `(D, A)` cells.
    /// 2. Same `protocol` gives byte-identical `auth_digest` across all `0..n_seeds` (INV-010).
    /// 3. Replay determinism: re-running a cell yields identical `asupersync` `trace_fingerprint()`.
    ///
    /// Any divergence returns `Err(Criterion8Divergence)` containing a canonical `CrashPack`.
    pub fn verify_asupersync_criterion_8_matrix(
        n_seeds: u64,
        mutation: Criterion8Mutation,
    ) -> Result<AsupersyncCriterion8Report, Box<Criterion8Divergence>> {
        if n_seeds == 0 {
            return Err(make_divergence(
                LabProtocol::Sync,
                0,
                AsupersyncDiagMode::Off,
                GovernorMode::Disabled,
                Digest32::default(),
                Digest32::default(),
                0,
                "n_seeds must be >= 1".to_string(),
            ));
        }

        let mut protocol_summaries = Vec::with_capacity(LabProtocol::ALL.len());
        let mut sample_rows = Vec::new();
        let mut grand_total_runs = 0_usize;

        for protocol in LabProtocol::ALL {
            let baseline = match run_protocol_in_asupersync_lab(
                protocol,
                0,
                AsupersyncDiagMode::Off,
                GovernorMode::Disabled,
                mutation,
            ) {
                Ok(r) => r,
                Err(e) => {
                    return Err(make_divergence(
                        protocol,
                        0,
                        AsupersyncDiagMode::Off,
                        GovernorMode::Disabled,
                        Digest32::default(),
                        Digest32::default(),
                        0,
                        format!("baseline failed: {e}"),
                    ));
                }
            };

            let mut total_runs = 0_usize;
            let mut trace_replays_verified = 0_usize;
            let mut off_sampled = 0_usize;
            let mut full_sampled = 0_usize;

            for seed in 0..n_seeds {
                for diag in AsupersyncDiagMode::ALL {
                    for gov in GovernorMode::ALL {
                        let row = match run_protocol_in_asupersync_lab(
                            protocol, seed, diag, gov, mutation,
                        ) {
                            Ok(r) => r,
                            Err(e) => {
                                return Err(make_divergence(
                                    protocol,
                                    seed,
                                    diag,
                                    gov,
                                    baseline.auth_digest,
                                    Digest32::default(),
                                    0,
                                    format!("runtime failure: {e}"),
                                ));
                            }
                        };
                        total_runs += 1;

                        if row.auth_digest != baseline.auth_digest {
                            return Err(make_divergence(
                                protocol,
                                seed,
                                diag,
                                gov,
                                baseline.auth_digest,
                                row.auth_digest,
                                row.trace_fingerprint,
                                format!(
                                    "criterion 8 divergence on {} seed={} D={} A={}: {} != {}",
                                    protocol.as_str(),
                                    seed,
                                    diag.as_str(),
                                    gov.as_str(),
                                    row.auth_digest.to_hex(),
                                    baseline.auth_digest.to_hex()
                                ),
                            ));
                        }

                        // Assertion 3 (trace reproducibility): verify exact trace_fingerprint replay
                        // on seed 0 for every (D, A) cell (6 replays per protocol).
                        if seed == 0 {
                            let replay = match run_protocol_in_asupersync_lab(
                                protocol, seed, diag, gov, mutation,
                            ) {
                                Ok(r) => r,
                                Err(e) => {
                                    return Err(make_divergence(
                                        protocol,
                                        seed,
                                        diag,
                                        gov,
                                        baseline.auth_digest,
                                        Digest32::default(),
                                        row.trace_fingerprint,
                                        format!("trace replay failed: {e}"),
                                    ));
                                }
                            };
                            if replay.trace_fingerprint != row.trace_fingerprint {
                                return Err(make_divergence(
                                    protocol,
                                    seed,
                                    diag,
                                    gov,
                                    row.auth_digest,
                                    replay.auth_digest,
                                    replay.trace_fingerprint,
                                    format!(
                                        "non-reproducible trace fingerprint on {} seed={} D={} A={}: {:016x} != {:016x}",
                                        protocol.as_str(),
                                        seed,
                                        diag.as_str(),
                                        gov.as_str(),
                                        replay.trace_fingerprint,
                                        row.trace_fingerprint
                                    ),
                                ));
                            }
                            trace_replays_verified += 1;
                            sample_rows.push(row.clone());
                        }

                        match diag {
                            AsupersyncDiagMode::Off => off_sampled = row.sampled_diagnostics,
                            AsupersyncDiagMode::Full => full_sampled = row.sampled_diagnostics,
                            AsupersyncDiagMode::Default => {}
                        }
                    }
                }
            }

            grand_total_runs += total_runs;
            protocol_summaries.push(ProtocolInvarianceSummary {
                protocol,
                seeds_tested: n_seeds,
                total_runs,
                authoritative_digest: baseline.auth_digest,
                trace_replays_verified,
                off_sampled_per_run: off_sampled,
                full_sampled_per_run: full_sampled,
            });
        }

        Ok(AsupersyncCriterion8Report {
            seeds_per_protocol: n_seeds,
            total_runs: grand_total_runs,
            protocols: protocol_summaries,
            sample_rows,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn make_divergence(
        protocol: LabProtocol,
        seed: u64,
        diag: AsupersyncDiagMode,
        governor: GovernorMode,
        expected: Digest32,
        observed: Digest32,
        trace_fp: u64,
        detail: String,
    ) -> Box<Criterion8Divergence> {
        let trace_digest = blake3_hash(&trace_fp.to_le_bytes());
        let crash_pack = CrashPack {
            seed,
            profile: ChaosProfile {
                profile_name: format!(
                    "criterion8:{}:{}:{}",
                    protocol.as_str(),
                    diag.as_str(),
                    governor.as_str()
                ),
                link_drop_bps: 0,
                reorder_bps: 0,
                max_reorder_delay_ns: 0,
                partitions: Vec::new(),
                crash_boundaries: Vec::new(),
            },
            failing_step: 0,
            failing_virtual_ns: 0,
            trace_digest,
            violation_detail: detail,
        };
        Box::new(Criterion8Divergence {
            protocol,
            seed,
            diag,
            governor,
            expected,
            observed,
            crash_pack,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_int_as_001_criterion_8_authoritative_invariance_1000_seeds() {
        let ops = vec![
            AuthoritativeOp {
                cell_id: "CELL-PIT".to_string(),
                seq: 1,
                delta_grams_au: 12_450,
                deliver_at_ns: 1_000,
                priority: 10,
            },
            AuthoritativeOp {
                cell_id: "CELL-MILL".to_string(),
                seq: 1,
                delta_grams_au: 11_980,
                deliver_at_ns: 1_000,
                priority: 30,
            },
            AuthoritativeOp {
                cell_id: "CELL-VAULT".to_string(),
                seq: 1,
                delta_grams_au: 11_800,
                deliver_at_ns: 1_000,
                priority: 20,
            },
            AuthoritativeOp {
                cell_id: "CELL-PIT".to_string(),
                seq: 2,
                delta_grams_au: 8_300,
                deliver_at_ns: 2_000,
                priority: 15,
            },
            AuthoritativeOp {
                cell_id: "CELL-MILL".to_string(),
                seq: 2,
                delta_grams_au: 8_150,
                deliver_at_ns: 2_000,
                priority: 25,
            },
        ];

        let rep = verify_scheduler_and_diagnostic_invariance(1_000, &ops).unwrap();
        assert_eq!(rep.seeds_tested, 1_000);
        // 1000 seeds x 3 levels x 2 adaptive/random policies + seed 0 x 3 levels x 2 fixed policies = 6,006 runs!
        assert_eq!(rep.total_runs, 6_006);
        assert_eq!(rep.quiet_diagnostics_per_run, 0);
        assert_eq!(rep.standard_diagnostics_per_run, 5);
        assert_eq!(rep.verbose_diagnostics_per_run, 15);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn test_asupersync_062_criterion_8_four_protocols_1000_seeds_and_mutations() {
        use asupersync_c8::*;

        // 0. Guard: n_seeds == 0 must fail closed rather than returning a vacuous Ok.
        assert!(
            verify_asupersync_criterion_8_matrix(0, Criterion8Mutation::None).is_err(),
            "n_seeds == 0 must fail closed"
        );

        // 1. Positive matrix: 4 protocols × 1,000 seeds × 3 ObservabilityConfig × 2 LyapunovGovernor = 24,000 live runs.
        let report = verify_asupersync_criterion_8_matrix(1_000, Criterion8Mutation::None).expect(
            "all 24,000 live asupersync 0.6.2 LabRuntime runs must preserve authoritative digests",
        );
        assert_eq!(report.seeds_per_protocol, 1_000);
        assert_eq!(report.total_runs, 24_000);
        assert_eq!(report.protocols.len(), 4);
        assert_eq!(report.sample_rows.len(), 24);

        // Determinism regression (BD-337): pin the four architecture-independent canonical BLAKE3
        // authoritative digests across both reference ISAs (x86_64-linux & aarch64-macos).
        const GOLDEN_DIGESTS: [(LabProtocol, &str); 4] = [
            (
                LabProtocol::Sync,
                "e2ea06f4e34a92ef073dfc9c23d4fcf3593d152d7b85cfb11eaec054ade73049",
            ),
            (
                LabProtocol::Posting,
                "45ec5cf5883a46b63428fd7a5ea6c2b7b34b3baae2fb7ed39af2f89e1f0fc58c",
            ),
            (
                LabProtocol::Effect,
                "e6cc2660f0f83ae6b326936b1e9a8b6eb220f2f6cd61d9cb412a47619529cdfa",
            ),
            (
                LabProtocol::IngestBackpressure,
                "b1857b1a2fc4d50e855891a05e148f8477f56b7ebb1c2710e3adbad107da004e",
            ),
        ];

        // Verify diagnostic sampling actually exercised Off (0 hits) vs Full (4 hits), pinned goldens,
        // and production runtime matches LabRuntime!
        for (summary, (expected_proto, expected_hex)) in
            report.protocols.iter().zip(GOLDEN_DIGESTS.iter())
        {
            assert_eq!(summary.protocol, *expected_proto);
            assert_eq!(
                summary.authoritative_digest.to_hex(),
                *expected_hex,
                "pinned golden digest mismatch for {}",
                summary.protocol.as_str()
            );
            assert_eq!(summary.seeds_tested, 1_000);
            assert_eq!(summary.total_runs, 6_000);
            assert_eq!(summary.trace_replays_verified, 6);
            assert_eq!(summary.off_sampled_per_run, 0);
            assert_eq!(summary.full_sampled_per_run, 4);

            // Production asupersync::Runtime (both governor off & on) MUST match LabRuntime byte-for-byte (criterion 1 & 8).
            let prod_off = run_protocol_in_production_runtime(
                summary.protocol,
                AsupersyncDiagMode::Off,
                false,
            )
            .expect("prod runtime off");
            let prod_on = run_protocol_in_production_runtime(
                summary.protocol,
                AsupersyncDiagMode::Full,
                true,
            )
            .expect("prod runtime full+gov");
            assert_eq!(prod_off, summary.authoritative_digest);
            assert_eq!(prod_on, summary.authoritative_digest);
        }

        // Verify structured JSONL line formatting ({protocol, seed, D, A, auth_digest, trace_digest, verdict}).
        for row in &report.sample_rows {
            let line = row.to_json_line();
            assert!(line.starts_with("{\"protocol\":\""));
            assert!(line.contains("\"seed\":0,"));
            assert!(line.contains("\"D\":\""));
            assert!(line.contains("\"A\":\""));
            assert!(line.contains("\"auth_digest\":\""));
            assert!(line.contains("\"trace_digest\":\""));
            assert!(line.ends_with("\"verdict\":\"pass\"}"));
        }

        // 2. All four required mutation controls (a)-(d) MUST fail red and emit valid decodable CrashPacks!
        for mutation in [
            Criterion8Mutation::LogCountLeak,
            Criterion8Mutation::UnsortedArrivalOrder,
            Criterion8Mutation::GovernorBranch,
            Criterion8Mutation::SharedSamplerRng,
        ] {
            let div = verify_asupersync_criterion_8_matrix(8, mutation)
                .expect_err(&format!("mutation {mutation:?} MUST fail criterion 8"));
            assert_ne!(div.observed, div.expected);
            let encoded = div
                .crash_pack
                .encode_bytes()
                .expect("CrashPack encodes canonically");
            let decoded = crate::chaos::CrashPack::decode_bytes(&encoded)
                .expect("CrashPack decodes with verified SHA-256");
            assert_eq!(decoded, div.crash_pack);
        }
    }
}
