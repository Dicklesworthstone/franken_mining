//! FrankenMining CLI (`fmine`) implementation (`WP-06`, `BD-111`–`BD-117`, `BD-071`).

mod acct;
#[path = "assure_report/figures.rs"]
mod assure_figures;
pub mod assure_html;
mod assure_replay;
mod assure_report;
mod assure_tables;
mod capital;
pub mod capital_return;
mod citation_check;
mod claim_inspection;
mod compare;
pub mod cost;
mod decision;
mod doctor;
pub mod drill;
pub mod drill_censored;
pub mod drill_monitor;
pub mod drill_qaqc;
pub mod drill_quality;
pub mod drill_umpire;
pub mod drill_verify_index;
mod explore;
mod forecast;
pub mod geo;
mod geotech;
mod guidance;
mod guidance_capacity;
pub mod html;
mod investment;
pub mod issued;
mod lane_cutoff;
mod lint;
mod lint_guidance;
mod lint_html;
mod lint_publicness;
mod lint_reserve;
pub mod mirror;
mod ops;
pub mod packet;
pub mod pit;
mod plan_certificate;
pub mod plant;
mod recon;
pub mod recovery;
pub mod reliance;
mod reliance_binding;
pub mod reliance_explicit;
mod repair;
pub mod reserve;
mod robot;
mod route_blend;
pub mod schedule;
mod screen_target;
mod spatial;
mod stock_value;
mod strata;
mod tables;
mod tailings;
mod track_record;
mod track_record_as_of;
pub mod track_record_binding;
pub mod track_record_clusters;
mod track_record_data;
mod track_record_price;
mod triage;
pub mod verb_catalog;
mod view;
pub mod waterfall;
mod workforce;
mod worksheet_input;

pub use decision::journal as decision_journal;
pub use forecast::live as forecast_journal;
pub use forecast::record_build as forecast_candidate;
pub use forecast::record_check as forecast_preflight;
pub use forecast::record_score as forecast_record;

use std::path::{Path, PathBuf};

use fmine_core::hash::sha256;
use fmine_evidence::{CATALOG, Refusal, RefusalCode};
use fmine_metrics::cutoff;
use fmine_public::sources::{
    is_issuer_name, is_through_bound, load_issuer_profile, registered_issuers, registry_path,
};
use fmine_public::{AssuranceCountFormat, run_public_assurance, synthetic};

/// Output serialization format (`BD-111`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Json,
    Markdown,
}

/// Parsed CLI command (`BD-111`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    /// Locate imported drill surveys and assay intervals with declared positional covariance.
    DrillDesurvey(drill::Command),
    DrillComposite(drill::Command),
    DrillQaqc(drill_qaqc::Command),
    DrillQuality(drill_quality::Command),
    DrillUmpire(geotech::SliceInput),
    DrillMonitor(drill_monitor::Command),
    DrillCensored(drill_censored::Command),
    /// Render a non-classifying technical-report data-verification evidence index skeleton.
    DrillVerifyIndex(drill_verify_index::Command),
    /// Calculate a declared complete cost population under an explicitly selected AISC/AIC definition.
    MetricsCost(cost::Command),
    /// Value a declared physical stock close and selected reclaim schedules.
    MetricsStockValue(PathBuf),
    /// Compare unchanged production quantities under explicit named and versioned price decks.
    MetricsGeo(geo::Command),
    /// Explain public AISC or TCC changes using two quarters' original releases.
    MetricsWaterfall(waterfall::Command),
    /// Explain declared copper C1 or AISC changes from two complete cost worksheets.
    MetricsCopperWaterfall(waterfall::worksheets::Command),
    /// Assess capital return with explicit earnings definitions, dated balances and source evidence.
    CapitalReturn(capital_return::Command),
    /// Compare source-bound peer metrics without dropping incompatible or unavailable issuers.
    Compare(compare::Command),
    /// A certified ultimate pit from a MineLib pair or explicitly declared OMF model (BD-194/250).
    PlanPit(pit::Command),
    /// Lane limiting grades for a declared single-product scenario (BD-252).
    PlanCutoff(PathBuf),
    /// Exact one-period ore routing from a declared worksheet (BD-252).
    PlanBlend(PathBuf),
    /// Checked PCPSP production schedule, external destination splits and a verified global bound.
    PlanSchedule(schedule::Command),
    /// Compare an approved period schedule with observed block movements and carried debt.
    PlanCompliance(PathBuf),
    /// Stress-test paired plan execution with finite substitutes, blockages and carried debt.
    PlanExecution(PathBuf),
    /// Checked OMF period schedules and nested revenue-factor shells under explicit declarations.
    PlanOmf(schedule::omf::Command),
    /// Account or reconcile declared elemental inventory with original observations retained.
    Plant(plant::Command),
    /// Compare planned and observed dry tonnes, grade and contained metal on matched material, or run posterior reconciliation.
    ReconRun(PathBuf, Option<String>),
    /// Recompute a portable period close without issuing a new certificate.
    ReconReplay(PathBuf, Option<String>),
    /// Seal an attested Touchstone ReconciliationCertificate and offline-verifiable FMT-CERT-1.
    ReconClose(recon::CloseCommand),
    /// Refit historical reconciliation bias forecasts and score separately pinned outcomes.
    ReconHindcast(recon::hindcast::Command),
    /// Project exact registered HTML cells with source-verified semantic labels into canonical Claims.
    HtmlClaims(html::Command),
    /// Compute complete registered reserve-replacement windows from explicitly selected PDF assertions.
    ReserveReplacement(reserve::Command),
    /// Compare explicit monetary alternatives on one declared finite scenario set (BD-225).
    DecideCard {
        model: PathBuf,
    },
    DecideCardBrief {
        model: PathBuf,
    },
    /// Derive immediate cash-margin alternatives from matched plant and commercial scenarios.
    DecideProduction(decision::production::Command),
    /// Compare discounted incremental production cash flows and explicit initial investment.
    DecideInvestment {
        manifest: PathBuf,
    },
    /// Retain an explicit choice, rationale and exact evaluated artifact in a local append-only history.
    DecisionJournal(decision_journal::Command),
    /// Bound recovery for explicit tested and untested strata on one additive route (BD-351.S1).
    RecoveryBounds {
        model: PathBuf,
    },
    /// Derive an exact recovery decision from dated SMU testwork coverage.
    CoverageBounds {
        coverage: PathBuf,
        input: PathBuf,
    },
    /// Evaluate exact piecewise compensation-formula exposure (`BD-353`, zero personal data).
    DecideScheme(decision::scheme::Command),
    /// Construct affordable static project bundles on shared declared scenarios (BD-229).
    CapitalProgram {
        model: PathBuf,
    },
    CapitalProgramBrief {
        model: PathBuf,
    },
    /// Freeze a capital approval or score a separately supplied outcome against a pinned approval.
    CapitalHindcast(capital::hindcast::Command),
    /// Compare public JV production, sales, capital and cost assertions on a common dated perimeter.
    Mirror(mirror::Command),
    /// Local issuance status, recall and owner-authorized journal events (BD-347).
    RelianceExplicit(reliance_explicit::Command),
    /// Verified assurance issuance or gated current-use retrieval (BD-347).
    Issued(issued::Command),
    /// `fmine assure public --issuer <issuer> [--through YYYYQn]` (`BD-071`): the gate-eligible run over the
    /// filings in `registries/sources/<issuer>.toml`, optionally only those at or before a quarter.
    AssurePublic {
        issuer: String,
        through: Option<String>,
    },
    /// Public workbook assurance with separately checked, explicitly declared PDF identities.
    AssurePublicTables {
        issuer: String,
        definitions: PathBuf,
        table_as_of: Option<String>,
    },
    /// Public workbook assurance with explicitly selected HTML Claims and optional document tables.
    AssurePublicHtml(assure_html::Command),
    /// `fmine assure public --synthetic`: the known-answer run over synthetic workbooks (never gate-eligible).
    AssureSynthetic,
    /// Save individual internal drafts alongside an ordinary assurance preview.
    AssurePacketFiles {
        issuer: Option<String>,
        through: Option<String>,
        format: OutputFormat,
    },
    /// Replay a saved JSON report against the explicitly selected current assurance inputs.
    AssureReplay {
        input: PathBuf,
        issuer: Option<String>,
        through: Option<String>,
        challenges: bool,
        verify_packets: Option<OutputFormat>,
    },
    /// Replay a complete report including its explicitly selected declared-table appendix.
    AssureReplayTables {
        input: PathBuf,
        issuer: String,
        definitions: PathBuf,
        table_as_of: Option<String>,
    },
    /// Replay the complete report with explicitly selected HTML and optional document-table appendices.
    AssureReplayHtml {
        input: PathBuf,
        selection: assure_html::Command,
    },
    /// Save exact assurance bytes and register their recipient under release authority.
    AssureExport(reliance::Command),
    /// Prepare cited internal-review evidence challenges from an assurance snapshot (BD-349).
    AssureChallenges {
        /// `None` selects the explicitly requested synthetic lane.
        issuer: Option<String>,
        through: Option<String>,
    },
    /// Check a locally transcribed set of drill intercepts using exact remainder arithmetic.
    CheckDrillRelease(PathBuf),
    /// Compare three timing conventions over a cited developer cash-flow schedule.
    CheckDeveloperNpv(PathBuf),
    /// Verify saved numeric citations, optionally against registered workbooks.
    CheckCitations {
        input: PathBuf,
        issuer: Option<String>,
        ndjson: bool,
        tables: Option<(PathBuf, Option<String>)>,
    },
    /// Screen a pack of local drill-release and developer NPV worksheets.
    ScreenTarget {
        docs: PathBuf,
        table_as_of: Option<String>,
    },
    /// Highwall TARP stream, LEM/GLE, and 3D S2 stereographic kinematic evaluation (`BD-9VSU`, `NB-23.1`).
    GeotechTarp(geotech::GeotechOptions),
    /// Freeboard GISTM evidence matrix & B-bar rate-of-rise TARP (`BD-9VSU`).
    TailingsGistm(tailings::TailingsOptions),
    /// Muster pseudonymous shift-roster feasibility, MUE CCV & optional DiD/EB productivity (`BD-9VSU`, `NB-23.3`).
    WorkforceRoster(workforce::WorkforceOptions),
    /// Headframe GMG time usage, queue bounds, load-and-haul DES & optional ventilation/depletion (`BD-9VSU`, `NB-23.2`).
    OpsHaul(ops::OpsHaulOptions),
    /// Headframe Kuz-Ram/Swebrec fragmentation and PPV charge-limit model (`BD-9VSU`).
    OpsBlast(ops::OpsBlastOptions),
    /// Pushback Four Corners roaster, PV Float+POX cost, and stochastic LOM (`BD-9VSU`).
    PlanRefractory(geotech::SliceInput),
    /// Strata ordinary kriging & sealed geomaterial corpus (`BD-9VSU`, `NB-21.1`).
    StrataKrige(strata::StrataOptions),
    /// Strata belief estimation, tonnage-grade certificate, and QP replay (`BD-9VSU`, `NB-21.1`).
    StrataEstimate(strata::StrataOptions),
    /// Rebuild affected Strata bricks from two source-bound, declared data vintages.
    StrataUpdate(strata::update::Options),
    /// Lodestar public-basis drill-portfolio optimization & MCMC diagnostics (`BD-9VSU`).
    ExplorePortfolio(explore::ExploreOptions),
    /// Adit in-memory 3D voxel mesh & GLB 2.0 / static HTML digests (`BD-9VSU`).
    ViewExport(geotech::SliceInput),
    /// Bullion posting automaton A1, FMT-POST-1 fold, ERP I2 match, trunk guard (`BD-9VSU`).
    AcctCheck(geotech::SliceInput),
    /// Inspect workbook identities, or explicitly declared PDF sums and reserve roll-forwards.
    CheckTables {
        /// `None` selects the invented workbook known answers.
        issuer: Option<String>,
        through: Option<String>,
        /// A strict identity registry selects only its cited PDF documents and quantities.
        definitions: Option<PathBuf>,
        /// Every declared PDF must have been publicly available by this date; no members are dropped.
        as_of: Option<String>,
        /// Explicitly selected comparable cost-rate identities, in before/after order.
        cost_bridge: Option<(String, String)>,
    },
    /// Necessary conditions for completing cited annual guidance under historical sales persistence (BD-342).
    GuidanceCompletion {
        issuer: String,
        site: String,
        through: String,
        as_of: String,
        /// Optional registered technical report with three explicit physical upper limits.
        capacity_document: Option<String>,
        /// Explicit cost definition; C1 is supported only for copper.
        metric: fmine_metrics::guidance::CostMetric,
    },
    /// Invented evidence exercising the same guidance completion adapter and exact kernel.
    GuidanceSynthetic,
    /// Retrospective guidance report, optionally limited to a workbook release.
    TrackRecord {
        /// `None` selects the explicitly requested synthetic lane.
        issuer: Option<String>,
        site: Option<String>,
        /// Selects source releases, not a historical information-availability cut.
        through: Option<String>,
        /// Explicit commodity-price subject; a different subject is a disclosed proxy, never inferred.
        price_subject: Option<String>,
    },
    /// Compare earliest registered guidance and paired outcomes at an explicit evidence cut.
    TrackRecordAsOf {
        issuer: String,
        site: Option<String>,
        as_of: String,
        /// Explicit commodity-price subject, evaluated only against evidence available at the cut.
        price_subject: Option<String>,
    },
    /// Separate publication cohorts with original outcomes at an explicit evidence-availability date.
    TrackRecordCohortAsOf {
        issuer: String,
        site: Option<String>,
        through: Option<String>,
        as_of: String,
    },
    /// Invented guidance, missing outcomes and restatements through the same cohort adapter.
    TrackRecordCohortAsOfSynthetic {
        as_of: String,
    },
    /// Explicit one-axis cluster inference beside a source-bound dated track record.
    TrackRecordClusters(track_record_clusters::Command),
    /// Descriptive recovery comparison against an agreed historical grade/tails relation.
    RecoveryGap {
        issuer: String,
        /// Selects workbook releases, not a historical information or forecast cut.
        through: Option<String>,
    },
    /// Invented annual and quarterly observations through the same recovery models.
    RecoverySynthetic,
    /// Explicit nominal copper-price assumptions applied to each signed quarterly model difference.
    RecoverySensitivity(recovery::Options),
    /// Check cited draft equalities against a verified public Claim snapshot (BD-345).
    Lint {
        draft: PathBuf,
        /// `None` selects the explicitly requested synthetic lane.
        issuer: Option<String>,
        through: Option<String>,
        /// Search the selected snapshot for uncited, fully specified equalities (BD-345.S3).
        discover: bool,
        /// Assess dated publication evidence independently of numeric equality (BD-345.S4).
        as_of: Option<String>,
        /// Explicit source-bound reserve definitions, separate from workbook equalities.
        reserve_bindings: Option<PathBuf>,
    },
    /// Check a disclosure draft against explicitly mapped, registered HTML source Claims.
    LintHtml {
        quarterly_releases: bool,
        draft: PathBuf,
        issuer: String,
        definitions: PathBuf,
        discover: bool,
        as_of: Option<String>,
    },
    /// Replay a forecast transcript and assess its frozen cohort without dropping missing outcomes (BD-343).
    ForecastAssess {
        ledger: PathBuf,
        cohort: String,
        as_of: String,
        selector: String,
        /// Optional complete ancestry, checked at each forecast's own registration cut.
        provenance: Option<PathBuf>,
    },
    /// Register, resolve and assess forecasts in a durable journal using the declared host-clock policy.
    ForecastJournal(forecast_journal::Command),
    /// Assess an explicitly declared mining-front sequence under a source-bound spatial model.
    ForecastSpatial {
        input: PathBuf,
        as_of_ns: Option<i64>,
    },
    /// Score a time-proved frozen record against original outcomes and its registered baselines (BD-076).
    ForecastRecord(forecast_record::Command),
    /// Prepare an unissued empirical candidate from original source releases at an explicit cut.
    ForecastCandidate(forecast_candidate::Command),
    /// Check a prepared record and its source evidence before obtaining external timestamp proofs.
    ForecastPreflight(forecast_preflight::Command),
    /// Issue, withdraw, supersede, inspect and gate reuse of exact report artifacts (BD-347).
    Reliance(reliance::Command),
    /// Render a deterministic, digest-verified M0 public-lane Markdown report (`BD-072`, `BD-123`).
    ReportPublic {
        issuer: Option<String>,
        through: Option<String>,
    },
    /// Hallmark exact statement-to-statement reserve roll-forward & Shapley attribution (`PO-HALL-2`).
    ReservesRollforward {
        worksheet: PathBuf,
    },
    /// Hallmark deterministic statement table draft renderer with `G-HALL-1..5` guards (`PO-HALL-1`).
    ReservesRender {
        worksheet: PathBuf,
        price_as_of: Option<String>,
    },
    /// `fmine doctor` (`BD-115`).
    Doctor,
    /// Bare `fmine`: triage of what in the workspace needs attention (`BD-114`, plan §30.2).
    Triage,
    /// Read an existing public Claim from a verified issuer snapshot or the explicit synthetic lane
    /// (`BD-115`). Without a selector, search the current canonical projections.
    ClaimShow {
        id: String,
        issuer: Option<String>,
        through: Option<String>,
        synthetic: bool,
    },
    /// `fmine claim why <id>`: evidence, interpretation and the actual Claim admission guards.
    ClaimWhy {
        id: String,
        issuer: Option<String>,
        through: Option<String>,
        synthetic: bool,
    },
    /// `fmine claim trace <id>`: source anchors and the available provenance boundary.
    ClaimTrace {
        id: String,
        issuer: Option<String>,
        through: Option<String>,
        synthetic: bool,
    },
    /// `fmine claim trace <node_id> --socket ...` (`bd-sa9g`): pinned historical lineage read via `fmined`.
    ClaimTraceHistorical(claim_inspection::HistoricalTraceArgs),
    /// `fmine doctor --segment ... --journal ...` (`BD-117`).
    DoctorInspect(doctor::Command),
    /// `fmine robot schema [target]` (`BD-116`).
    RobotSchema(robot::Command),
    /// `fmine repair plan|apply ...` (`BD-118`, `PO-ADIT-3`).
    Repair(repair::Command),
    /// `fmine robot-docs` (`BD-117`).
    RobotDocs,
}

/// The four `INV-002` flags, all false. They are a constant, with no field and no setter, so no code path can
/// set one (`BD-111`, `PO-ADIT-1`).
const FLAGS_JSON: &str = "{\"reserve_disclosure_claim\":false,\"execution_authorized\":false,\
                          \"geotechnical_signoff\":false,\"regulatory_compliance_claim\":false}";

/// Standalone payloads carry the same immutable INV-002 members as their enclosing response.
fn authority_fields_json() -> &'static str {
    FLAGS_JSON.trim_matches(['{', '}'])
}

/// A command worth running next, and why (`next_actions`). An `fmine` command parses with [`parse_args`].
/// A bundled script command starts with its path relative to the repository root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextAction {
    pub command: String,
    pub why: String,
}

impl NextAction {
    #[must_use]
    pub fn new(command: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            why: why.into(),
        }
    }
}

/// The envelope's fields, in print order, as `robot-docs` documents them.
const ENVELOPE_FIELDS: &str = "{\"schema_version\":\"fmine.env.v1\",\"verb\":\"the verb run\",\
\"status\":\"ok, refused or usage_error\",\"exit_code\":\"0, 2 (usage error) or the refusal's exit code\",\
\"anchor_id\":\"the report's ledger anchor, or null\",\"flags\":\"the four INV-002 flags, always false\",\
\"certificate\":\"the report's state root (hex), or null\",\"warnings\":\"array of strings\",\
\"next_actions\":\"array of {command, why}; an fmine command or repository-relative script\",\
\"no_claim\":\"report verbs only: what the report does not claim\",\
\"payload\":\"the verb's result, refusal diagnostics when available, otherwise null\",\"refusal\":\"{code, exit_code, what, fix}, or null\"}";

const DOCTOR_WHY: &str = "which registered files are present, and whether every registry loads";
const ROBOT_DOCS_WHY: &str = "verbs, envelope fields and exit codes";

/// `FMT-ENV-1` structured CLI response envelope (`BD-111`, `BD-329.S3`). Field names are this crate's; the
/// renaming to FMT-ENV-1's (`v`, `event`, `node`, `anchor`, `data`) is open for the FMT-ENV-1 owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    pub schema_version: &'static str,
    pub verb: String,
    pub status: &'static str,
    pub exit_code: u8,
    pub anchor_id: Option<String>,
    /// The ledger state root (hex) of a report verb; `None` for every other verb.
    pub certificate: Option<String>,
    pub warnings: Vec<String>,
    pub next_actions: Vec<NextAction>,
    /// What a report verb does not claim; `None` for every other verb.
    pub no_claim: Option<&'static str>,
    pub payload_json: String,
    pub refusal: Option<Refusal>,
    /// Optional human rendition of the same result. JSON envelopes never include presentation text.
    pub rendered_markdown: Option<String>,
}

impl Envelope {
    fn new(verb: String, status: &'static str, exit_code: u8, payload_json: String) -> Self {
        Self {
            schema_version: "fmine.env.v1",
            verb,
            status,
            exit_code,
            anchor_id: None,
            certificate: None,
            warnings: Vec::new(),
            next_actions: Vec::new(),
            no_claim: None,
            payload_json,
            refusal: None,
            rendered_markdown: None,
        }
    }

    /// A successful envelope for a verb that writes no report (`exit_code = 0`, no certificate).
    #[must_use]
    pub fn ok(
        verb: impl Into<String>,
        payload_json: String,
        next_actions: Vec<NextAction>,
    ) -> Self {
        Self {
            next_actions,
            ..Self::new(verb.into(), "ok", 0, payload_json)
        }
    }

    /// A successful report envelope: the anchor, the state root as `certificate`, and the no-claim line.
    #[must_use]
    pub fn report(
        verb: impl Into<String>,
        anchor_id: String,
        state_root_hex: String,
        payload_json: String,
        next_actions: Vec<NextAction>,
    ) -> Self {
        Self {
            anchor_id: Some(anchor_id),
            certificate: Some(state_root_hex),
            next_actions,
            no_claim: Some(fmine_public::NO_CLAIM),
            ..Self::new(verb.into(), "ok", 0, payload_json)
        }
    }

    /// A usage-error envelope (`exit_code = 2`, no refusal code), pointing to `fmine robot-docs`.
    #[must_use]
    pub fn usage_error(verb: impl Into<String>, message: &str) -> Self {
        Self {
            next_actions: vec![NextAction::new("fmine robot-docs", ROBOT_DOCS_WHY)],
            ..Self::new(
                verb.into(),
                "usage_error",
                2,
                format!("{{\"error\":\"{}\"}}", escape_json(message)),
            )
        }
    }

    /// A refusal envelope (`exit_code = refusal.exit_code`).
    #[must_use]
    pub fn refused(
        verb: impl Into<String>,
        refusal: Refusal,
        next_actions: Vec<NextAction>,
    ) -> Self {
        let exit_code = refusal.exit_code;
        Self {
            next_actions,
            refusal: Some(refusal),
            ..Self::new(verb.into(), "refused", exit_code, "null".to_string())
        }
    }

    /// The selected presentation before stdout or issuance appends its final LF.
    fn render(&self, format: OutputFormat) -> String {
        match format {
            OutputFormat::Json => self.to_json(),
            OutputFormat::Markdown => self.rendered_markdown.clone().unwrap_or_else(|| {
                format!(
                    "# fmine `{}` ({})\n\n```json\n{}\n```",
                    self.verb,
                    self.status,
                    self.to_json()
                )
            }),
        }
    }

    /// Serializes this `FMT-ENV-1` envelope to canonical JSON. After `anchor_id` come, in this order, `flags`,
    /// `certificate`, `warnings`, `next_actions`, `no_claim` (report verbs only), `payload` and `refusal`.
    #[must_use]
    pub fn to_json(&self) -> String {
        let opt = |s: Option<&str>| {
            s.map_or_else(|| "null".to_string(), |v| format!("\"{}\"", escape_json(v)))
        };
        let refusal_str = match &self.refusal {
            Some(r) => format!(
                "{{\"code\":\"{}\",\"exit_code\":{},\"what\":\"{}\",\"fix\":\"{}\"}}",
                escape_json(r.code),
                r.exit_code,
                escape_json(&r.what),
                escape_json(r.fix)
            ),
            None => "null".to_string(),
        };
        let warnings: Vec<String> = self
            .warnings
            .iter()
            .map(|w| format!("\"{}\"", escape_json(w)))
            .collect();
        let actions: Vec<String> = self
            .next_actions
            .iter()
            .map(|a| {
                format!(
                    "{{\"command\":\"{}\",\"why\":\"{}\"}}",
                    escape_json(&a.command),
                    escape_json(&a.why)
                )
            })
            .collect();
        let no_claim = self
            .no_claim
            .map(|n| format!("\"no_claim\":\"{}\",", escape_json(n)))
            .unwrap_or_default();
        format!(
            "{{\"schema_version\":\"{}\",\"verb\":\"{}\",\"status\":\"{}\",\"exit_code\":{},\"anchor_id\":{},\
             \"flags\":{FLAGS_JSON},\"certificate\":{},\"warnings\":[{}],\"next_actions\":[{}],{no_claim}\
             \"payload\":{},\"refusal\":{}}}",
            self.schema_version,
            escape_json(&self.verb),
            self.status,
            self.exit_code,
            opt(self.anchor_id.as_deref()),
            opt(self.certificate.as_deref()),
            warnings.join(","),
            actions.join(","),
            self.payload_json,
            refusal_str
        )
    }
}

/// Runs `fmine` on `args` (without the program name) and returns the text for stdout and the exit code.
/// A parse error becomes a usage-error envelope (exit 2), so every invocation prints exactly one envelope.
#[must_use]
pub fn run(args: &[String], default_root: &Path) -> (String, u8) {
    let (env, format) = invoke(args, default_root);
    (env.render(format), env.exit_code)
}

/// The envelope for `args`, and the output format: [`run`] before printing. A parse error is a usage-error
/// envelope in JSON.
#[must_use]
pub fn invoke(args: &[String], default_root: &Path) -> (Envelope, OutputFormat) {
    match parse_args(args, default_root) {
        Ok((cmd, format, workspace)) => (execute_command(&cmd, &workspace), format),
        Err(message) => (
            Envelope::usage_error(verb_hint(args), &message),
            OutputFormat::Json,
        ),
    }
}

/// The verb a failed parse was aiming at, for its usage-error envelope: the verb the first word names, or
/// `unknown`.
fn verb_hint(args: &[String]) -> &'static str {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "--format"
            | "--packets"
            | "--workspace"
            | "--issuer"
            | "--through"
            | "--site"
            | "--as-of"
            | "--table-as-of"
            | "--html-as-of"
            | "--cohort-as-of"
            | "--price-subject"
            | "--ledger"
            | "--cohort"
            | "--selector"
            | "--provenance"
            | "--timestamp-head"
            | "--timestamp-receipt"
            | "--timestamp-roots"
            | "--timestamp-intermediates"
            | "--definitions"
            | "--html-definitions"
            | "--definition"
            | "--input"
            | "--worksheet"
            | "--bindings"
            | "--capacity-document"
            | "--output"
            | "--journal"
            | "--head"
            | "--release-key"
            | "--recipient-role"
            | "--purpose"
            | "--code-revision"
            | "--artifact-format"
            | "--source-issuance" => i += 2,
            flag if flag.starts_with("--") => i += 1,
            "assure" => {
                let mut next = i + 1;
                loop {
                    match args.get(next).map(String::as_str) {
                        Some(
                            "--format" | "--packets" | "--workspace" | "--issuer" | "--through",
                        ) => next += 2,
                        Some("--json" | "--synthetic" | "--challenges") => next += 1,
                        Some("challenges") => return "assure challenges",
                        Some("issue") => return "assure issue",
                        Some("replay") => return assure_replay::VERB,
                        _ => return "assure public",
                    }
                }
            }
            "report" => return "report public",
            "reserves" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--format" | "--workspace" | "--worksheet" => next += 2,
                        "--json" => next += 1,
                        "render" => return "reserves render",
                        _ => return "reserves rollforward",
                    }
                }
                return "reserves rollforward";
            }
            "recall" => return "recall",
            "reliance" => {
                return match args.get(i + 1).map(String::as_str) {
                    Some("init") => "reliance init",
                    Some("withdraw") => "reliance withdraw",
                    Some("supersede") => "reliance supersede",
                    Some("refresh") => "reliance refresh",
                    Some("export") => "reliance export",
                    Some("issue") => "reliance issue",
                    Some("reuse") => "reliance reuse",
                    Some("reissue") => "reliance reissue",
                    Some("recall") => "reliance recall",
                    _ => "reliance check",
                };
            }
            "guidance" => return "guidance completion",
            "compare" => return "compare",
            "decide" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--format" | "--workspace" => next += 2,
                        "--json" => next += 1,
                        "program" => return "decide program",
                        "journal" => return "decide journal",
                        "production" => return "decide production",
                        "investment" => return "decide investment",
                        "hindcast" => return "decide hindcast",
                        "recovery-bounds" => return "decide recovery-bounds",
                        "coverage-bounds" => return decision::coverage::VERB,
                        "scheme" => return decision::scheme::VERB,
                        _ => return "decide card",
                    }
                }
                return "decide card";
            }
            "metrics" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--format" | "--workspace" => next += 2,
                        "--json" => next += 1,
                        "geo" => return "metrics geo",
                        "waterfall" => return "metrics waterfall",
                        "roce" => return "metrics roce",
                        "stock-value" => return stock_value::VERB,
                        _ => return "metrics cost",
                    }
                }
                return "metrics cost";
            }
            "plan" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--format" | "--workspace" => next += 2,
                        "--json" => next += 1,
                        "schedule" => return "plan schedule",
                        "compliance" => return schedule::compliance::VERB,
                        "execution" => return schedule::execution::VERB,
                        "cutoff" => return lane_cutoff::VERB,
                        "blend" => return route_blend::VERB,
                        "shells" => return "plan shells",
                        "design" => return "plan design",
                        "refractory" => return ops::PLAN_VERB,
                        _ => return "plan pit",
                    }
                }
                return "plan pit";
            }
            "drill" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--format" | "--workspace" => next += 2,
                        "--json" => next += 1,
                        "composite" => return drill::COMPOSITE_VERB,
                        "qaqc" => return drill_qaqc::VERB,
                        "blanks" => return drill_quality::BLANKS_VERB,
                        "duplicates" => return drill_quality::DUPLICATES_VERB,
                        "umpire" => return drill_umpire::VERB,
                        "monitor" => return drill_monitor::VERB,
                        "censored" => return drill_censored::VERB,
                        "verify-index" => return drill_verify_index::VERB,
                        _ => return drill::VERB,
                    }
                }
                return drill::VERB;
            }
            "plant" => return "plant",
            "recon" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--format" | "--workspace" => next += 2,
                        "--json" => next += 1,
                        "close" => return recon::CLOSE_VERB,
                        "hindcast" => return recon::hindcast::VERB,
                        _ => return "recon run",
                    }
                }
                return "recon run";
            }
            "html" => return "html claims",
            "mirror" => return "mirror",
            "reserve" => return "reserve replacement",
            "screen" => return screen_target::VERB,
            "geotech" => return geotech::VERB,
            "tailings" => return tailings::VERB,
            "workforce" => return workforce::VERB,
            "ops" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--format" | "--workspace" => next += 2,
                        "--json" => next += 1,
                        "blast" => return ops::BLAST_VERB,
                        _ => return ops::HAUL_VERB,
                    }
                }
                return ops::HAUL_VERB;
            }
            "strata" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--format" | "--workspace" => next += 2,
                        "--json" => next += 1,
                        "estimate" => return strata::ESTIMATE_VERB,
                        "update" => return strata::update::VERB,
                        _ => return strata::KRIGE_VERB,
                    }
                }
                return strata::KRIGE_VERB;
            }
            "explore" => return explore::VERB,
            "view" => return view::VERB,
            "acct" => return acct::VERB,
            "check" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--format" | "--workspace" => next += 2,
                        "--json" => next += 1,
                        "drill-release" => return capital::drill_release::VERB,
                        "developer-npv" => return capital::npv_replay::VERB,
                        "citations" => return citation_check::VERB,
                        _ => break,
                    }
                }
                return "check tables";
            }
            "track-record" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--json" | "--synthetic" => next += 1,
                        flag if flag.starts_with("--") => next += 2,
                        "clusters" => return "track-record clusters",
                        _ => return "track-record",
                    }
                }
                return "track-record";
            }
            "recovery" => return "recovery gap",
            "lint" => return "lint",
            "forecast" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--json" | "--trust-host-clock" => next += 1,
                        flag if flag.starts_with("--") => next += 2,
                        "journal" => return "forecast journal",
                        "spatial-monitor" => return "forecast spatial-monitor",
                        "record" => {
                            next += 1;
                            while let Some(word) = args.get(next) {
                                match word.as_str() {
                                    "--json" => next += 1,
                                    flag if flag.starts_with("--") => next += 2,
                                    "build" => return "forecast record build",
                                    "check" => return "forecast record check",
                                    _ => return "forecast record score",
                                }
                            }
                            return "forecast record score";
                        }
                        _ => return "forecast assess",
                    }
                }
                return "forecast assess";
            }
            "claim" => {
                i += 1;
                while let Some(arg) = args.get(i) {
                    match arg.as_str() {
                        "--format"
                        | "--workspace"
                        | "--issuer"
                        | "--through"
                        | "--site"
                        | "--as-of"
                        | "--cohort-as-of"
                        | "--price-subject"
                        | "--capacity-document" => i += 2,
                        flag if flag.starts_with("--") => i += 1,
                        "why" => return "claim why",
                        "trace" => return "claim trace",
                        _ => return "claim show",
                    }
                }
                return "claim show";
            }
            "doctor" => return "doctor",
            "robot" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--json" => next += 1,
                        flag if flag.starts_with("--") => next += 2,
                        "schema" => return "robot schema",
                        _ => return "robot",
                    }
                }
                return "robot";
            }
            "repair" => {
                let mut next = i + 1;
                while let Some(word) = args.get(next) {
                    match word.as_str() {
                        "--json" => next += 1,
                        flag if flag.starts_with("--") => next += 2,
                        "plan" => return "repair plan",
                        "apply" => return "repair apply",
                        _ => return "repair",
                    }
                }
                return "repair";
            }
            "robot-docs" => return "robot-docs",
            _ => return "unknown",
        }
    }
    "unknown"
}

/// Tokenize journal options without interpreting authority, time, or operation-specific values.
fn journal_arguments<'a>(
    args: &'a [String],
    switches: &[&str],
) -> Result<(std::collections::BTreeMap<String, String>, Vec<&'a str>), String> {
    let mut fields = std::collections::BTreeMap::new();
    let mut words = Vec::new();
    let mut index = 0;
    while let Some(argument) = args.get(index) {
        if argument.starts_with("--") {
            let value = if switches.contains(&argument.as_str()) {
                String::new()
            } else {
                index += 1;
                args.get(index)
                    .filter(|value| !value.starts_with("--"))
                    .ok_or_else(|| format!("missing value for {argument}"))?
                    .clone()
            };
            if fields.insert(argument.clone(), value).is_some() {
                return Err(format!("duplicate option {argument}"));
            }
        } else {
            words.push(argument.as_str());
        }
        index += 1;
    }
    Ok((fields, words))
}

fn journal_timestamp(
    fields: &mut std::collections::BTreeMap<String, String>,
) -> Result<Option<forecast_journal::TimestampProof>, String> {
    if ![
        "--timestamp-head",
        "--timestamp-receipt",
        "--timestamp-roots",
        "--timestamp-intermediates",
    ]
    .iter()
    .any(|key| fields.contains_key(*key))
    {
        return Ok(None);
    }
    let has_intermediates = fields.contains_key("--timestamp-intermediates");
    let mut take = |name: &str| {
        fields
            .remove(name)
            .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
            .ok_or_else(|| format!("missing or empty {name}"))
    };
    let prefix_head = fmine_calib::record::parse_hex32(&take("--timestamp-head")?)
        .map(fmine_core::hash::Digest32)
        .ok_or("digest requires 64 lowercase hexadecimal characters")?;
    Ok(Some(forecast_journal::TimestampProof {
        prefix_head,
        receipt: take("--timestamp-receipt")?.into(),
        trust_roots: take("--timestamp-roots")?.into(),
        intermediates: has_intermediates
            .then(|| take("--timestamp-intermediates").map(PathBuf::from))
            .transpose()?,
    }))
}

fn parse_forecast_journal(
    args: &[String],
    default_root: &Path,
) -> Result<(forecast_journal::Command, OutputFormat, PathBuf), String> {
    use std::collections::BTreeMap;

    use fmine_calib::ledger::comparison::PairedScore;
    use fmine_calib::ledger::correction::CorrectionMethod;
    use fmine_core::hash::Digest32;
    use forecast_journal::Command;

    fn take(fields: &mut BTreeMap<String, String>, name: &str) -> Result<String, String> {
        fields
            .remove(name)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| format!("missing or empty {name}"))
    }

    fn digest(value: &str) -> Result<Digest32, String> {
        fmine_calib::record::parse_hex32(value)
            .map(Digest32)
            .ok_or_else(|| "digest requires 64 lowercase hexadecimal characters".to_string())
    }

    fn correction_method(
        fields: &mut BTreeMap<String, String>,
    ) -> Result<CorrectionMethod, String> {
        match fields
            .remove("--method")
            .as_deref()
            .unwrap_or("multiplicative-log")
        {
            "multiplicative-log" => Ok(CorrectionMethod::MultiplicativeLog),
            "additive-residual" => Ok(CorrectionMethod::AdditiveResidual),
            _ => Err("--method requires multiplicative-log or additive-residual".into()),
        }
    }

    fn assessments(fields: &mut BTreeMap<String, String>) -> Result<(Vec<Digest32>, bool), String> {
        match (
            fields.remove("--assessment"),
            fields.remove("--assessments"),
        ) {
            (Some(value), None) => Ok((vec![digest(&value)?], false)),
            (None, Some(values)) => {
                let values = values
                    .split(',')
                    .map(digest)
                    .collect::<Result<Vec<_>, _>>()?;
                if values.len() < 2 {
                    return Err(
                        "--assessments requires at least two saved assessment digests".into(),
                    );
                }
                let mut unique = values.clone();
                unique.sort();
                unique.dedup();
                if unique.len() != values.len() {
                    return Err("--assessments must not repeat a saved assessment".into());
                }
                Ok((values, true))
            }
            _ => Err("select exactly one of --assessment or --assessments".into()),
        }
    }

    let (mut fields, words) = journal_arguments(
        args,
        &["--json", "--trust-host-clock", "--duration-adjusted"],
    )?;
    let ["forecast", "journal", verb] = words.as_slice() else {
        return Err(
            "expected forecast journal init|register|register-plant|resolve-plant|verify-plant|explain-plant-change|register-correction|freeze|outcome|resolve|restate|assess|investigate|resolve-investigation|rearm-investigation|inspect|report|compare|correction"
                .to_string(),
        );
    };
    let format = match fields.remove("--format").as_deref().unwrap_or("json") {
        "json" => OutputFormat::Json,
        "markdown" | "md" => OutputFormat::Markdown,
        _ => return Err("format must be json or markdown".to_string()),
    };
    if fields.remove("--json").is_some() && format != OutputFormat::Json {
        return Err("--json conflicts with --format markdown".to_string());
    }
    let workspace = match fields.remove("--workspace") {
        Some(path) if path.trim().is_empty() => return Err("empty --workspace".to_string()),
        Some(path) => PathBuf::from(path),
        None => default_root.to_path_buf(),
    };
    let journal = PathBuf::from(take(&mut fields, "--journal")?);
    let trust_host_clock = fields.remove("--trust-host-clock").is_some();
    let read_only = matches!(
        *verb,
        "inspect" | "verify-plant" | "explain-plant-change" | "report" | "compare" | "correction"
    );
    if !read_only && !trust_host_clock {
        return Err(
            "forecast journal mutations require --trust-host-clock for the declared clock policy"
                .to_string(),
        );
    }
    if read_only && trust_host_clock {
        return Err(format!(
            "{verb} reads recorded history and takes no --trust-host-clock"
        ));
    }
    let command = match *verb {
        "init" => {
            let bound = fields
                .remove("--max-clock-skew-ms")
                .map_or(Ok(1_000), |value| {
                    value.parse::<u64>().map_err(|error| error.to_string())
                })?;
            let clock_skew_ns = bound
                .checked_mul(1_000_000)
                .filter(|bound| *bound <= i64::MAX as u64)
                .ok_or("clock-skew bound overflows signed nanoseconds")?;
            Command::Init {
                journal,
                cell_id: take(&mut fields, "--cell")?,
                clock_skew_ns,
            }
        }
        "register"
        | "freeze"
        | "outcome"
        | "investigate"
        | "resolve-investigation"
        | "rearm-investigation" => {
            let head = digest(&take(&mut fields, "--head")?)?;
            let request = PathBuf::from(take(&mut fields, "--request")?);
            match *verb {
                "register" => Command::Register {
                    journal,
                    head,
                    request,
                },
                "freeze" => Command::Freeze {
                    journal,
                    head,
                    request,
                },
                "investigate" => Command::Investigate {
                    journal,
                    head,
                    request,
                },
                "resolve-investigation" => Command::ResolveInvestigation {
                    journal,
                    head,
                    request,
                },
                "rearm-investigation" => Command::RearmInvestigation {
                    journal,
                    head,
                    request,
                },
                _ => Command::Outcome {
                    journal,
                    head,
                    request,
                },
            }
        }
        "register-assumption" => Command::RegisterAssumption {
            journal,
            head: digest(&take(&mut fields, "--head")?)?,
            input: PathBuf::from(take(&mut fields, "--input")?),
        },
        "resolve-assumption" => Command::ResolveAssumption {
            journal,
            head: digest(&take(&mut fields, "--head")?)?,
            forecast: take(&mut fields, "--forecast")?,
        },
        "resolve-plant" => Command::ResolvePlant {
            journal,
            head: digest(&take(&mut fields, "--head")?)?,
            cohort: take(&mut fields, "--cohort")?,
            forecast: take(&mut fields, "--forecast")?,
            input: PathBuf::from(take(&mut fields, "--input")?),
        },
        "register-plant" => Command::RegisterPlant {
            journal,
            head: digest(&take(&mut fields, "--head")?)?,
            input: PathBuf::from(take(&mut fields, "--input")?),
            grinding: PathBuf::from(take(&mut fields, "--grinding")?),
            recovery: PathBuf::from(take(&mut fields, "--recovery")?),
            id: take(&mut fields, "--id")?,
            target: forecast::plant::Target::parse(&take(&mut fields, "--target")?)
                .map_err(|refusal| refusal.what)?,
            author_role: take(&mut fields, "--author-role")?,
            time_basis: take(&mut fields, "--time-basis")?,
        },
        "register-correction" => {
            let (assessments, series) = assessments(&mut fields)?;
            Command::RegisterCorrection {
                journal,
                head: digest(&take(&mut fields, "--head")?)?,
                id: take(&mut fields, "--id")?,
                forecast: take(&mut fields, "--forecast")?,
                assessments,
                series,
                method: correction_method(&mut fields)?,
                expected_proposal: digest(&take(&mut fields, "--expected-proposal")?)?,
                model_key: take(&mut fields, "--model-key")?,
                author_role: take(&mut fields, "--author-role")?,
            }
        }
        "resolve" => Command::Resolve {
            journal,
            head: digest(&take(&mut fields, "--head")?)?,
            cohort: take(&mut fields, "--cohort")?,
            forecast: take(&mut fields, "--forecast")?,
        },
        "restate" => {
            let release = take(&mut fields, "--release")?;
            if !fmine_registry::sources::is_quarter(&release) {
                return Err(
                    "--release requires a canonical YYYYQ1..4 reporting quarter".to_string()
                );
            }
            Command::Restate {
                journal,
                head: digest(&take(&mut fields, "--head")?)?,
                cohort: take(&mut fields, "--cohort")?,
                forecast: take(&mut fields, "--forecast")?,
                release,
            }
        }
        "assess" => {
            let head = digest(&take(&mut fields, "--head")?)?;
            let cohort = take(&mut fields, "--cohort")?;
            let as_of = take(&mut fields, "--as-of")?;
            if fmine_calib::record::parse_utc(&as_of).is_none() {
                return Err("--as-of requires YYYY-MM-DDTHH:MM:SSZ".to_string());
            }
            let selector = fields
                .remove("--selector")
                .unwrap_or_else(|| "first-published".to_string());
            if !matches!(selector.as_str(), "first-published" | "latest-as-of") {
                return Err("--selector must be first-published or latest-as-of".to_string());
            }
            let expected_digest = fields
                .remove("--expected-digest")
                .map(|value| digest(&value))
                .transpose()?;
            Command::Assess {
                journal,
                head,
                cohort,
                as_of,
                selector,
                expected_digest,
            }
        }
        "inspect" => Command::Inspect {
            journal,
            head: fields
                .remove("--head")
                .map(|value| digest(&value))
                .transpose()?,
        },
        "verify-plant" => Command::VerifyPlant {
            journal,
            head: fields
                .remove("--head")
                .map(|value| digest(&value))
                .transpose()?,
            forecast: take(&mut fields, "--forecast")?,
        },
        "explain-plant-change" => Command::ExplainPlantChange {
            journal,
            head: digest(&take(&mut fields, "--head")?)?,
            baseline: take(&mut fields, "--baseline")?,
            current: take(&mut fields, "--current")?,
            duration_adjusted: fields.remove("--duration-adjusted").is_some(),
        },
        "compare" => {
            let head = fields
                .remove("--head")
                .map(|value| digest(&value))
                .transpose()?;
            let left = digest(&take(&mut fields, "--left")?)?;
            let right = digest(&take(&mut fields, "--right")?)?;
            let score = match fields.remove("--score").as_deref().unwrap_or("interval") {
                "interval" => PairedScore::Interval,
                "crps" => PairedScore::Crps,
                "brier" => PairedScore::Brier,
                _ => return Err("compare --score must be interval, crps or brier".into()),
            };
            match fields.remove("--targets").as_deref().unwrap_or("public") {
                "supplied" => Command::CompareSupplied {
                    journal,
                    head,
                    left,
                    right,
                    score,
                },
                "public" if score == PairedScore::Brier => {
                    return Err("compare --score brier requires --targets supplied".into());
                }
                "public" if score == PairedScore::Crps => Command::CompareCrps {
                    journal,
                    head,
                    left,
                    right,
                },
                "public" => Command::Compare {
                    journal,
                    head,
                    left,
                    right,
                },
                _ => return Err("compare --targets must be public or supplied".into()),
            }
        }
        "correction" => {
            let head = fields
                .remove("--head")
                .map(|value| digest(&value))
                .transpose()?;
            let forecast = take(&mut fields, "--forecast")?;
            let (assessments, series) = assessments(&mut fields)?;
            let method = correction_method(&mut fields)?;
            if series {
                Command::CorrectionSeries {
                    journal,
                    head,
                    assessments,
                    forecast,
                    method,
                }
            } else {
                Command::Correction {
                    journal,
                    head,
                    assessment: assessments[0],
                    forecast,
                    method,
                }
            }
        }
        "report" => {
            let timestamp = journal_timestamp(&mut fields)?;
            Command::Report {
                journal,
                head: fields
                    .remove("--head")
                    .map(|value| digest(&value))
                    .transpose()?,
                assessment: digest(&take(&mut fields, "--assessment")?)?,
                provenance: fields
                    .remove("--provenance")
                    .map(|path| {
                        if path.trim().is_empty() {
                            Err("empty --provenance".to_string())
                        } else {
                            Ok(PathBuf::from(path))
                        }
                    })
                    .transpose()?,
                timestamp,
            }
        }
        _ => return Err("unknown forecast journal operation".to_string()),
    };
    if let Some(option) = fields.keys().next() {
        return Err(format!(
            "option {option} does not apply to forecast journal {verb}"
        ));
    }
    Ok((command, format, workspace))
}

/// Remove shared output/workspace options before a strict command-specific parser runs.
fn common_options(
    args: &[String],
    default_root: &Path,
) -> Result<(Vec<String>, OutputFormat, PathBuf), String> {
    let mut words = Vec::new();
    let mut format = None;
    let mut workspace = None;
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        if flag == "--json" {
            if format.replace(OutputFormat::Json).is_some() {
                return Err("output format may be supplied only once".into());
            }
        } else if matches!(flag, "--format" | "--workspace") {
            i += 1;
            let value = args
                .get(i)
                .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                .ok_or_else(|| format!("missing {flag} value"))?;
            if flag == "--format" {
                let selected = match value.as_str() {
                    "json" => OutputFormat::Json,
                    "markdown" | "md" => OutputFormat::Markdown,
                    _ => return Err("--format requires json or markdown".into()),
                };
                if format.replace(selected).is_some() {
                    return Err("output format may be supplied only once".into());
                }
            } else if workspace.replace(PathBuf::from(value)).is_some() {
                return Err("--workspace may be supplied only once".into());
            }
        } else {
            words.push(args[i].clone());
        }
        i += 1;
    }
    Ok((
        words,
        format.unwrap_or(OutputFormat::Json),
        workspace.unwrap_or_else(|| default_root.to_path_buf()),
    ))
}

/// Parses command-line arguments into `(CliCommand, OutputFormat, PathBuf)`.
pub fn parse_args(
    args: &[String],
    default_root: &Path,
) -> Result<(CliCommand, OutputFormat, PathBuf), String> {
    // Bare `fmine`: nothing beyond the output format and the workspace root.
    if let Ok((words, format, root)) = common_options(args, default_root)
        && words.is_empty()
    {
        return Ok((CliCommand::Triage, format, root));
    }
    let verb = verb_hint(args);
    if verb == "track-record clusters" {
        let (words, format, root) = common_options(args, default_root)?;
        return Ok((
            CliCommand::TrackRecordClusters(track_record_clusters::parse(&words, &root)?),
            format,
            root,
        ));
    }
    if verb == "recovery gap" && args.iter().any(|arg| arg == "--price") {
        let (options, format, root) = recovery::parse(args, default_root)?;
        return Ok((CliCommand::RecoverySensitivity(options), format, root));
    }
    if matches!(
        verb,
        "metrics cost"
            | stock_value::VERB
            | "metrics geo"
            | "metrics waterfall"
            | "metrics roce"
            | drill::VERB
            | drill::COMPOSITE_VERB
            | drill_qaqc::VERB
            | drill_quality::BLANKS_VERB
            | drill_quality::DUPLICATES_VERB
            | drill_umpire::VERB
            | drill_monitor::VERB
            | drill_censored::VERB
            | drill_verify_index::VERB
            | "forecast spatial-monitor"
            | "decide production"
            | "decide investment"
            | "decide hindcast"
            | decision::coverage::VERB
            | decision::scheme::VERB
            | capital::drill_release::VERB
            | capital::npv_replay::VERB
            | citation_check::VERB
            | screen_target::VERB
            | geotech::VERB
            | tailings::VERB
            | workforce::VERB
            | ops::HAUL_VERB
            | ops::BLAST_VERB
            | ops::PLAN_VERB
            | strata::KRIGE_VERB
            | strata::ESTIMATE_VERB
            | strata::update::VERB
            | explore::VERB
            | view::VERB
            | acct::VERB
            | "compare"
            | "plan pit"
            | lane_cutoff::VERB
            | route_blend::VERB
            | "plan schedule"
            | schedule::compliance::VERB
            | schedule::execution::VERB
            | "plan shells"
            | "plan design"
            | "html claims"
            | "plant"
            | "recon run"
            | recon::CLOSE_VERB
            | recon::hindcast::VERB
            | "doctor"
            | "reserves rollforward"
            | "reserves render"
            | "robot schema"
            | "robot"
            | "repair plan"
            | "repair apply"
            | "repair"
    ) {
        let (words, format, root) = common_options(args, default_root)?;
        let command = match verb {
            "metrics cost" => CliCommand::MetricsCost(cost::parse(&words)?),
            stock_value::VERB => CliCommand::MetricsStockValue(stock_value::parse(&words)?),
            "metrics geo" => CliCommand::MetricsGeo(geo::parse(&words)?),
            "metrics waterfall" if waterfall::worksheets::selected(&words) => {
                CliCommand::MetricsCopperWaterfall(waterfall::worksheets::parse(&words)?)
            }
            "metrics waterfall" => CliCommand::MetricsWaterfall(waterfall::parse(&words)?),
            "metrics roce" => CliCommand::CapitalReturn(capital_return::parse(&words)?),
            drill::VERB => CliCommand::DrillDesurvey(drill::parse(&words)?),
            drill::COMPOSITE_VERB => CliCommand::DrillComposite(drill::parse_composite(&words)?),
            drill_qaqc::VERB => CliCommand::DrillQaqc(drill_qaqc::parse(&words)?),
            drill_quality::BLANKS_VERB => {
                CliCommand::DrillQuality(drill_quality::parse(&words, drill_quality::Kind::Blanks)?)
            }
            drill_quality::DUPLICATES_VERB => CliCommand::DrillQuality(drill_quality::parse(
                &words,
                drill_quality::Kind::Duplicates,
            )?),
            drill_umpire::VERB => CliCommand::DrillUmpire(drill_umpire::parse(&words)?),
            drill_monitor::VERB => CliCommand::DrillMonitor(drill_monitor::parse(&words)?),
            drill_censored::VERB => CliCommand::DrillCensored(drill_censored::parse(&words)?),
            drill_verify_index::VERB => {
                CliCommand::DrillVerifyIndex(drill_verify_index::parse(&words)?)
            }
            "forecast spatial-monitor" => spatial::parse(&words)?,
            "decide production" => {
                CliCommand::DecideProduction(decision::production::parse(&words)?)
            }
            "decide hindcast" => CliCommand::CapitalHindcast(capital::hindcast::parse(&words)?),
            decision::coverage::VERB => {
                let (coverage, input) = decision::coverage::parse(&words)?;
                CliCommand::CoverageBounds { coverage, input }
            }
            decision::scheme::VERB => CliCommand::DecideScheme(decision::scheme::parse(&words)?),
            screen_target::VERB => screen_target::parse(&words)?,
            geotech::VERB => CliCommand::GeotechTarp(geotech::parse(&words)?),
            tailings::VERB => CliCommand::TailingsGistm(tailings::parse(&words)?),
            workforce::VERB => CliCommand::WorkforceRoster(workforce::parse(&words)?),
            ops::HAUL_VERB => CliCommand::OpsHaul(ops::parse_haul(&words)?),
            ops::BLAST_VERB => CliCommand::OpsBlast(ops::parse_blast(&words)?),
            ops::PLAN_VERB => CliCommand::PlanRefractory(ops::parse_plan(&words)?),
            strata::KRIGE_VERB => CliCommand::StrataKrige(strata::parse_krige(&words)?),
            strata::ESTIMATE_VERB => CliCommand::StrataEstimate(strata::parse_estimate(&words)?),
            strata::update::VERB => CliCommand::StrataUpdate(strata::update::parse(&words)?),
            explore::VERB => CliCommand::ExplorePortfolio(explore::parse(&words)?),
            view::VERB => CliCommand::ViewExport(view::parse(&words)?),
            acct::VERB => CliCommand::AcctCheck(acct::parse(&words)?),
            citation_check::VERB => citation_check::parse(&words)?,
            capital::drill_release::VERB | capital::npv_replay::VERB => match words.as_slice() {
                [check, mode, path]
                    if check == "check"
                        && matches!(mode.as_str(), "drill-release" | "developer-npv")
                        && !path.trim().is_empty()
                        && !path.starts_with("--") =>
                {
                    if mode == "drill-release" {
                        CliCommand::CheckDrillRelease(path.into())
                    } else {
                        CliCommand::CheckDeveloperNpv(path.into())
                    }
                }
                _ => {
                    let usage = if verb == capital::drill_release::VERB {
                        capital::drill_release::USAGE
                    } else {
                        capital::npv_replay::USAGE
                    };
                    return Err(format!("expected 'fmine {usage}'"));
                }
            },
            "decide investment" => {
                let [decide, investment, flag, path] = words.as_slice() else {
                    return Err(format!("expected 'fmine {}'", investment::USAGE));
                };
                if decide != "decide"
                    || investment != "investment"
                    || flag != "--manifest"
                    || path.trim().is_empty()
                    || path.starts_with("--")
                {
                    return Err(format!("expected 'fmine {}'", investment::USAGE));
                }
                CliCommand::DecideInvestment {
                    manifest: PathBuf::from(path),
                }
            }
            "reserves rollforward" | "reserves render" => {
                let expected = verb.strip_prefix("reserves ").unwrap_or("");
                let [reserves, sub, flag, path, rest @ ..] = words.as_slice() else {
                    return Err(format!("expected 'fmine {verb} --worksheet <path>'"));
                };
                if reserves != "reserves"
                    || sub != expected
                    || flag != "--worksheet"
                    || path.trim().is_empty()
                    || path.starts_with("--")
                {
                    return Err(format!("expected 'fmine {verb} --worksheet <path>'"));
                }
                let worksheet = PathBuf::from(path);
                if sub == "rollforward" {
                    if !rest.is_empty() {
                        return Err(format!("expected 'fmine {verb} --worksheet <path>'"));
                    }
                    CliCommand::ReservesRollforward { worksheet }
                } else {
                    let price_as_of = match rest {
                        [] => None,
                        [option, day]
                            if option == "--price-as-of"
                                && fmine_registry::sources::is_date(day) =>
                        {
                            Some(day.clone())
                        }
                        _ => return Err("expected optional --price-as-of YYYY-MM-DD".into()),
                    };
                    CliCommand::ReservesRender {
                        worksheet,
                        price_as_of,
                    }
                }
            }
            "compare" => CliCommand::Compare(compare::parse(&words)?),
            "plan pit" => CliCommand::PlanPit(pit::parse(&words)?),
            lane_cutoff::VERB => match words.as_slice() {
                [plan, cutoff, input, path]
                    if plan == "plan"
                        && cutoff == "cutoff"
                        && input == "--input"
                        && !path.trim().is_empty()
                        && !path.starts_with("--") =>
                {
                    CliCommand::PlanCutoff(path.into())
                }
                _ => return Err(format!("expected 'fmine {}'", lane_cutoff::USAGE)),
            },
            route_blend::VERB => match words.as_slice() {
                [plan, blend, input, path]
                    if plan == "plan"
                        && blend == "blend"
                        && input == "--input"
                        && !path.trim().is_empty()
                        && !path.starts_with("--") =>
                {
                    CliCommand::PlanBlend(path.into())
                }
                _ => return Err(format!("expected 'fmine {}'", route_blend::USAGE)),
            },
            schedule::compliance::VERB => match words.as_slice() {
                [plan, compliance, input, path]
                    if plan == "plan"
                        && compliance == "compliance"
                        && input == "--input"
                        && !path.trim().is_empty()
                        && !path.starts_with("--") =>
                {
                    CliCommand::PlanCompliance(path.into())
                }
                _ => return Err(format!("expected 'fmine {}'", schedule::compliance::USAGE)),
            },
            schedule::execution::VERB => match words.as_slice() {
                [plan, execution, input, path]
                    if plan == "plan"
                        && execution == "execution"
                        && input == "--input"
                        && !path.trim().is_empty()
                        && !path.starts_with("--") =>
                {
                    CliCommand::PlanExecution(path.into())
                }
                _ => return Err(format!("expected 'fmine {}'", schedule::execution::USAGE)),
            },
            "plan schedule" if words.iter().any(|word| word == "--omf" || word == "--spec") => {
                CliCommand::PlanOmf(schedule::omf::parse(&words)?)
            }
            "plan shells" | "plan design" => CliCommand::PlanOmf(schedule::omf::parse(&words)?),
            "plan schedule" => CliCommand::PlanSchedule(schedule::parse(&words)?),
            "plant" => CliCommand::Plant(plant::parse(&words)?),
            "recon run" => match &words[..] {
                [group, verb, flag, path, rest @ ..]
                    if group == "recon"
                        && verb == "run"
                        && !path.trim().is_empty()
                        && !path.starts_with("--") =>
                {
                    match (flag.as_str(), rest) {
                        ("--input", []) => CliCommand::ReconRun(path.into(), None),
                        ("--input", [key, revision])
                            if key == "--code-revision"
                                && !revision.trim().is_empty()
                                && !revision.starts_with("--") =>
                        {
                            CliCommand::ReconRun(path.into(), Some(revision.clone()))
                        }
                        ("--replay-close", []) => CliCommand::ReconReplay(path.into(), None),
                        ("--replay-close", [key, digest]) if key == "--expected-cert-digest" => {
                            CliCommand::ReconReplay(path.into(), Some(digest.clone()))
                        }
                        _ => return Err(recon::USAGE.to_owned()),
                    }
                }
                _ => return Err(recon::USAGE.to_owned()),
            },
            recon::CLOSE_VERB => CliCommand::ReconClose(recon::parse_close(&words)?),
            recon::hindcast::VERB => CliCommand::ReconHindcast(recon::hindcast::parse(&words)?),
            "doctor" => {
                let parsed = doctor::parse(&words)?;
                if parsed.is_default() {
                    CliCommand::Doctor
                } else {
                    CliCommand::DoctorInspect(parsed)
                }
            }
            "robot schema" | "robot" => CliCommand::RobotSchema(robot::parse(&words)?),
            "repair plan" | "repair apply" | "repair" => CliCommand::Repair(repair::parse(&words)?),
            _ => CliCommand::HtmlClaims(html::parse(&words)?),
        };
        return Ok((command, format, root));
    }
    if verb_hint(args) == "claim trace" && claim_inspection::has_historical_flags(args) {
        return claim_inspection::parse_historical(args, default_root);
    }
    if verb_hint(args) == "reserve replacement" {
        return reserve::parse(args, default_root).map(|(command, format, root)| {
            (CliCommand::ReserveReplacement(command), format, root)
        });
    }
    if verb_hint(args) == "assure public" && args.iter().any(|arg| arg == "--output") {
        if args.iter().any(|arg| arg == "--packets") {
            return Err("internal --packets drafts cannot accompany --output issuance".into());
        }
        return reliance::parse_export(args, default_root)
            .map(|(command, format, root)| (CliCommand::AssureExport(command), format, root));
    }
    if verb_hint(args) == "forecast journal" {
        return parse_forecast_journal(args, default_root)
            .map(|(command, format, root)| (CliCommand::ForecastJournal(command), format, root));
    }
    if verb == "decide journal" {
        return decision_journal::parse(args, default_root)
            .map(|(command, format, root)| (CliCommand::DecisionJournal(command), format, root));
    }
    if verb_hint(args) == "forecast record score" {
        return forecast_record::parse(args, default_root)
            .map(|(command, format, root)| (CliCommand::ForecastRecord(command), format, root));
    }
    if verb_hint(args) == "forecast record build" {
        return forecast_candidate::parse(args, default_root)
            .map(|(command, format, root)| (CliCommand::ForecastCandidate(command), format, root));
    }
    if verb_hint(args) == "forecast record check" {
        return forecast_preflight::parse(args, default_root)
            .map(|(command, format, root)| (CliCommand::ForecastPreflight(command), format, root));
    }
    if let Some(command) = parse_reliance_args(args, default_root)? {
        return Ok(command);
    }
    let mut format = OutputFormat::Json;
    let mut workspace = default_root.to_path_buf();
    let mut positional = Vec::new();
    let mut brief = false;
    let mut explicit_json = false;
    let mut issuer: Option<String> = None;
    let mut synthetic = false;
    let mut replay_challenges = false;
    let mut packet_format = None;
    let mut through = None;
    let mut site = None;
    let mut price_subject = None;
    let mut as_of = None;
    let mut cohort_as_of = None;
    let mut ledger = None;
    let mut cohort = None;
    let mut selector = None;
    let mut capacity_document = None;
    let mut guidance_metric = None;
    let mut discover = false;
    let mut provenance = None;
    let mut definitions = None;
    let mut table_as_of = None;
    let mut cost_bridge = None;
    let mut html_definitions = None;
    let mut html_as_of = None;
    let mut quarterly_releases = false;
    let mut reserve_bindings = None;

    // DESIGN (bd-p9bi). Check each option when consumed, before a second
    // selection can replace an issuer, evidence cut or worksheet path.
    let mut supplied = std::collections::BTreeSet::new();
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let flag = arg.as_str();
        if flag.starts_with("--")
            && !matches!(flag, "--format" | "--json")
            && !supplied.insert(flag)
        {
            return Err(format!("{flag} may be supplied only once"));
        }
        let selection = |index: usize| {
            args.get(index)
                .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                .ok_or_else(|| format!("missing value for {flag}"))
        };
        match flag {
            "--format" => {
                i += 1;
                let val = args.get(i).ok_or("missing value for --format")?;
                explicit_json |= val == "json";
                format = match val.as_str() {
                    "json" => OutputFormat::Json,
                    "markdown" | "md" => OutputFormat::Markdown,
                    other => {
                        return Err(format!(
                            "unsupported --format '{other}' (expected json|markdown)"
                        ));
                    }
                };
            }
            "--json" => {
                explicit_json = true;
                format = OutputFormat::Json;
            }
            "--brief" => brief = true,
            "--packets" => {
                i += 1;
                let value = match args.get(i).map(String::as_str) {
                    Some("json") => OutputFormat::Json,
                    Some("md") => OutputFormat::Markdown,
                    _ => return Err("--packets requires md or json".into()),
                };
                packet_format = Some(value);
            }
            "--workspace" => {
                i += 1;
                workspace = PathBuf::from(selection(i)?);
            }
            "--issuer" => {
                i += 1;
                issuer = Some(selection(i)?.clone());
            }
            "--through" => {
                i += 1;
                let val = args.get(i).ok_or("missing value for --through")?;
                if !is_through_bound(val) {
                    return Err(format!("--through '{val}' is not a quarter YYYYQ1..YYYYQ4"));
                }
                through = Some(val.clone());
            }
            "--synthetic" => synthetic = true,
            "--challenges" => replay_challenges = true,
            "--discover" => discover = true,
            "--quarterly-releases" => quarterly_releases = true,
            "--site" => {
                i += 1;
                site = Some(selection(i)?.clone());
            }
            "--price-subject" => {
                i += 1;
                let subject = selection(i)?;
                if subject.chars().any(char::is_control) {
                    return Err(
                        "--price-subject requires a nonempty subject without control characters"
                            .into(),
                    );
                }
                price_subject = Some(subject.clone());
            }
            "--as-of" => {
                i += 1;
                let value = args.get(i).ok_or("missing value for --as-of")?;
                if !fmine_registry::sources::is_date(value)
                    && fmine_calib::record::parse_utc(value).is_none()
                {
                    return Err("--as-of must be YYYY-MM-DD or YYYY-MM-DDTHH:MM:SSZ".to_string());
                }
                as_of = Some(value.clone());
            }
            "--cohort-as-of" => {
                i += 1;
                let value = args.get(i).ok_or("missing value for --cohort-as-of")?;
                if !fmine_registry::sources::is_date(value) {
                    return Err("--cohort-as-of requires YYYY-MM-DD".to_string());
                }
                cohort_as_of = Some(value.clone());
            }
            "--ledger" => {
                i += 1;
                ledger = Some(PathBuf::from(selection(i)?));
            }
            "--cohort" => {
                i += 1;
                cohort = Some(selection(i)?.clone());
            }
            "--selector" => {
                i += 1;
                selector = Some(selection(i)?.clone());
            }
            "--capacity-document" => {
                i += 1;
                capacity_document = Some(selection(i)?.clone());
            }
            "--metric" => {
                i += 1;
                let metric = match args.get(i).map(String::as_str) {
                    Some("aisc") => fmine_metrics::guidance::CostMetric::Aisc,
                    Some("c1") => fmine_metrics::guidance::CostMetric::C1,
                    Some("tcc") => fmine_metrics::guidance::CostMetric::Tcc,
                    _ => return Err("guidance completion --metric requires aisc, c1 or tcc".into()),
                };
                guidance_metric = Some(metric);
            }
            "--provenance" => {
                i += 1;
                provenance = Some(PathBuf::from(selection(i)?));
            }
            "--definitions" => {
                i += 1;
                definitions = Some(PathBuf::from(selection(i)?));
            }
            "--table-as-of" => {
                i += 1;
                let value = args.get(i).ok_or("missing value for --table-as-of")?;
                if !fmine_registry::sources::is_date(value) {
                    return Err("--table-as-of requires YYYY-MM-DD".into());
                }
                table_as_of = Some(value.clone());
            }
            "--html-as-of" => {
                i += 1;
                let value = args.get(i).ok_or("missing value for --html-as-of")?;
                if !fmine_registry::sources::is_date(value) {
                    return Err("--html-as-of requires YYYY-MM-DD".into());
                }
                html_as_of = Some(value.clone());
            }
            "--html-definitions" => {
                i += 1;
                html_definitions = Some(PathBuf::from(selection(i)?));
            }
            "--cost-bridge" => {
                i += 1;
                let value = args.get(i).ok_or("missing value for --cost-bridge")?;
                let (before, after) = value
                    .split_once(',')
                    .ok_or("--cost-bridge requires before_id,after_id")?;
                if before == after
                    || [before, after].iter().any(|id| {
                        id.is_empty()
                            || id.starts_with("--")
                            || id
                                .chars()
                                .any(|c| c == ',' || c.is_whitespace() || c.is_control())
                    })
                {
                    return Err("--cost-bridge requires two distinct nonempty identity IDs".into());
                }
                cost_bridge = Some((before.to_owned(), after.to_owned()));
            }
            "--reserve-bindings" => {
                i += 1;
                reserve_bindings = Some(PathBuf::from(selection(i)?));
            }
            flag if flag.starts_with("--") => return Err(format!("unknown flag '{flag}'")),
            arg => positional.push(arg.to_string()),
        }
        i += 1;
    }

    if positional.is_empty() {
        return Err(
            "missing command verb (try: assure public --issuer barrick | assure public --synthetic | doctor | robot-docs)"
                .to_string(),
        );
    }
    if brief {
        if positional.first().map(String::as_str) != Some("decide")
            || !matches!(
                positional.get(1).map(String::as_str),
                Some("card" | "program")
            )
            || explicit_json
        {
            return Err(
                "--brief requires decide card or decide program with Markdown output".into(),
            );
        }
        format = OutputFormat::Markdown;
    }

    // The words each verb takes, the verb included. A surplus word or a flag the verb does not take is a usage
    // error, never ignored, so every next action that parses means what it says.
    let words = match positional[0].as_str() {
        "assure" if positional.get(1).is_some_and(|word| word == "replay") => 3,
        "assure" | "report" | "check" | "guidance" | "recovery" | "forecast" | "lint" => 2,
        "claim" | "decide" => 3,
        "doctor" | "robot-docs" | "track-record" => 1,
        other => return Err(format!("unknown verb '{other}'")),
    };
    if let Some(extra) = positional.get(words) {
        return Err(format!(
            "unexpected argument '{extra}' after '{}'",
            positional[..words].join(" ")
        ));
    }
    if !matches!(
        positional[0].as_str(),
        "assure" | "report" | "check" | "claim" | "guidance" | "recovery" | "lint" | "track-record"
    ) && (issuer.is_some() || synthetic || through.is_some())
    {
        return Err(
            "--issuer, --synthetic and --through require a source-reading command".to_string(),
        );
    }
    if !matches!(positional[0].as_str(), "guidance" | "track-record") && site.is_some() {
        return Err("--site requires 'guidance completion' or 'track-record'".to_string());
    }
    if positional[0] != "track-record" && price_subject.is_some() {
        return Err("--price-subject requires 'track-record'".to_string());
    }
    if positional[0] != "track-record" && cohort_as_of.is_some() {
        return Err("--cohort-as-of requires 'track-record'".to_string());
    }
    if !matches!(
        positional[0].as_str(),
        "guidance" | "forecast" | "track-record" | "lint" | "check"
    ) && as_of.is_some()
    {
        return Err(
            "--as-of requires 'guidance completion', 'track-record', 'forecast assess', 'lint' or PDF 'check tables'"
                .to_string(),
        );
    }
    if positional[0] != "guidance" && capacity_document.is_some() {
        return Err("--capacity-document requires 'guidance completion'".to_string());
    }
    if positional[0] != "guidance" && guidance_metric.is_some() {
        return Err("--metric requires 'guidance completion'".to_string());
    }
    if positional[0] != "forecast"
        && (ledger.is_some() || cohort.is_some() || selector.is_some() || provenance.is_some())
    {
        return Err(
            "--ledger, --cohort, --selector and --provenance require 'forecast assess'".to_string(),
        );
    }
    if discover && positional[0] != "lint" {
        return Err("--discover requires 'lint'".to_string());
    }
    if packet_format.is_some()
        && !replay_challenges
        && (positional[0] != "assure"
            || positional.get(1).map(String::as_str) != Some("public")
            || definitions.is_some()
            || html_definitions.is_some())
    {
        return Err("--packets requires 'assure public' or 'assure replay --challenges' without source appendices".into());
    }
    if replay_challenges
        && (positional[0] != "assure"
            || positional.get(1).map(String::as_str) != Some("replay")
            || definitions.is_some()
            || html_definitions.is_some())
    {
        return Err(
            "--challenges requires 'assure replay' without table or HTML appendices".into(),
        );
    }
    let assurance_tables = positional[0] == "assure"
        && matches!(
            positional.get(1).map(String::as_str),
            Some("public" | "replay")
        );
    if definitions.is_some() && positional[0] != "check" && !assurance_tables {
        return Err(
            "--definitions requires 'check tables', 'assure public' or 'assure replay'".to_string(),
        );
    }
    if table_as_of.is_some() && (!assurance_tables || definitions.is_none()) {
        return Err(
            "--table-as-of requires 'assure public' or 'assure replay' with --definitions".into(),
        );
    }
    if cost_bridge.is_some()
        && (positional[0] != "check" || definitions.is_none() || issuer.is_none())
    {
        return Err(
            "--cost-bridge requires 'check tables --issuer <issuer> --definitions <path>'".into(),
        );
    }
    if quarterly_releases && (html_definitions.is_none() || positional[0] != "lint") {
        return Err("--quarterly-releases requires lint with --html-definitions".into());
    }
    if html_definitions.is_some() && positional[0] != "lint" && !assurance_tables {
        return Err(
            "--html-definitions requires 'lint', 'assure public' or 'assure replay'".into(),
        );
    }
    if html_as_of.is_some() && (!assurance_tables || html_definitions.is_none()) {
        return Err(
            "--html-as-of requires 'assure public' or 'assure replay' with --html-definitions"
                .into(),
        );
    }
    if reserve_bindings.is_some()
        && (positional[0] != "lint"
            || issuer.is_none()
            || as_of.is_none()
            || synthetic
            || html_definitions.is_some())
    {
        return Err(
            "--reserve-bindings requires 'lint' with --issuer and --as-of, without --synthetic or --html-definitions"
                .into(),
        );
    }

    let cmd = match positional[0].as_str() {
        "decide" => {
            let usage = "expected 'fmine decide card|program|recovery-bounds <model-file>'";
            let [_, subcommand, model] = positional.as_slice() else {
                return Err(usage.into());
            };
            if model.trim().is_empty() {
                return Err(usage.into());
            }
            match subcommand.as_str() {
                "card" if brief => CliCommand::DecideCardBrief {
                    model: PathBuf::from(model),
                },
                "card" => CliCommand::DecideCard {
                    model: PathBuf::from(model),
                },
                "recovery-bounds" => CliCommand::RecoveryBounds {
                    model: PathBuf::from(model),
                },
                "program" if brief => CliCommand::CapitalProgramBrief {
                    model: PathBuf::from(model),
                },
                "program" => CliCommand::CapitalProgram {
                    model: PathBuf::from(model),
                },
                _ => return Err(usage.into()),
            }
        }
        "check" => {
            if positional.get(1).map(String::as_str) != Some("tables") {
                return Err("expected 'fmine check tables'".to_string());
            }
            if let Some(cut) = &as_of
                && (definitions.is_none() || !fmine_registry::sources::is_date(cut))
            {
                return Err("check tables --as-of requires --definitions and YYYY-MM-DD".into());
            }
            if synthetic {
                if issuer.is_some() || through.is_some() || definitions.is_some() {
                    return Err(
                        "--synthetic is exclusive with --issuer, --through and --definitions"
                            .into(),
                    );
                }
            } else {
                let name = issuer
                    .as_deref()
                    .ok_or("check tables needs --issuer <issuer> or --synthetic")?;
                if !is_issuer_name(name) || !registry_path(&workspace, name).is_file() {
                    return Err(format!("unknown issuer '{name}'"));
                }
                if definitions.is_some() && through.is_some() {
                    return Err(
                        "--definitions selects PDF identities; --through selects workbook releases"
                            .into(),
                    );
                }
            }
            CliCommand::CheckTables {
                issuer,
                through,
                definitions,
                as_of,
                cost_bridge,
            }
        }
        "assure" | "report" => {
            let is_report = positional[0] == "report";
            let mode = positional.get(1).map(String::as_str);
            let challenges = !is_report && mode == Some("challenges");
            let replay = !is_report && mode == Some("replay");
            if is_report {
                if mode != Some("public") {
                    return Err(
                        "expected 'fmine report public' with --issuer or --synthetic".into(),
                    );
                }
            } else if !matches!(mode, Some("public" | "challenges" | "replay")) {
                return Err("expected 'fmine assure public', 'assure challenges' or 'assure replay' with an explicit source selector".into());
            }
            if definitions.is_some() || html_definitions.is_some() {
                if synthetic || through.is_some() {
                    return Err("assurance source appendices require --issuer without --synthetic or --through".into());
                }
                let issuer = issuer.ok_or("assurance source appendices require --issuer")?;
                if !is_issuer_name(&issuer) || !registry_path(&workspace, &issuer).is_file() {
                    return Err(format!("unknown issuer '{issuer}'"));
                }
                let input = if replay {
                    Some(PathBuf::from(
                        positional
                            .get(2)
                            .filter(|path| !path.trim().is_empty())
                            .ok_or("assure replay requires a saved JSON report path")?,
                    ))
                } else {
                    None
                };
                let command = if let Some(html_definitions) = html_definitions {
                    if issuer == "synthetic" {
                        return Err("HTML assurance requires a registered issuer".into());
                    }
                    let selection = assure_html::Command {
                        issuer,
                        html_definitions,
                        html_as_of,
                        table_definitions: definitions,
                        table_as_of,
                    };
                    match input {
                        Some(input) => CliCommand::AssureReplayHtml { input, selection },
                        None => CliCommand::AssurePublicHtml(selection),
                    }
                } else if let Some(definitions) = definitions {
                    match input {
                        Some(input) => CliCommand::AssureReplayTables {
                            input,
                            issuer,
                            definitions,
                            table_as_of,
                        },
                        None => CliCommand::AssurePublicTables {
                            issuer,
                            definitions,
                            table_as_of,
                        },
                    }
                } else {
                    return Err("assurance source appendices require definitions".into());
                };
                return Ok((command, format, workspace));
            }
            let registered = || registered_issuers(&workspace).join(", ");
            let selected = match (issuer.as_deref(), synthetic) {
                (Some(_), true) => return Err("--issuer and --synthetic are exclusive".to_string()),
                (None, true) if through.is_some() => {
                    return Err("--through applies to --issuer runs only".to_string());
                }
                (None, true) => CliCommand::AssureSynthetic,
                (None, false) => {
                    return Err(format!(
                        "missing --issuer <issuer> (registered: {}) or --synthetic",
                        registered()
                    ));
                }
                (Some(name), false) => {
                    if !is_issuer_name(name)
                        || (!registry_path(&workspace, name).is_file()
                            && fmine_public::refuse_if_salted(&workspace).is_ok())
                    {
                        return Err(format!(
                            "unknown issuer '{name}': no registries/sources/{name}.toml under {} (registered: {})",
                            workspace.display(),
                            registered()
                        ));
                    }
                    CliCommand::AssurePublic {
                        issuer: name.to_string(),
                        through,
                    }
                }
            };
            if is_report {
                match selected {
                    CliCommand::AssurePublic { issuer, through } => CliCommand::ReportPublic {
                        issuer: Some(issuer),
                        through,
                    },
                    CliCommand::AssureSynthetic => CliCommand::ReportPublic {
                        issuer: None,
                        through: None,
                    },
                    _ => return Err("expected a report source".to_string()),
                }
            } else if replay {
                let input = positional
                    .get(2)
                    .filter(|path| !path.trim().is_empty())
                    .ok_or("assure replay requires a saved JSON report path")?;
                let (issuer, through) = match selected {
                    CliCommand::AssurePublic { issuer, through } => (Some(issuer), through),
                    CliCommand::AssureSynthetic => (None, None),
                    _ => return Err("expected an assurance source".to_string()),
                };
                CliCommand::AssureReplay {
                    input: PathBuf::from(input),
                    issuer,
                    through,
                    challenges: replay_challenges,
                    verify_packets: packet_format,
                }
            } else if challenges || packet_format.is_some() {
                let (issuer, through) = match selected {
                    CliCommand::AssurePublic { issuer, through } => (Some(issuer), through),
                    CliCommand::AssureSynthetic => (None, None),
                    _ => return Err("expected an assurance source".to_string()),
                };
                if let Some(format) = packet_format {
                    CliCommand::AssurePacketFiles {
                        issuer,
                        through,
                        format,
                    }
                } else {
                    CliCommand::AssureChallenges { issuer, through }
                }
            } else {
                selected
            }
        }
        "guidance" => {
            if positional.get(1).map(String::as_str) != Some("completion") {
                return Err("expected 'fmine guidance completion'".to_string());
            }
            if synthetic {
                if issuer.is_some()
                    || site.is_some()
                    || through.is_some()
                    || as_of.is_some()
                    || capacity_document.is_some()
                    || guidance_metric.is_some()
                {
                    return Err(
                        "guidance --synthetic takes no issuer, site, through, as-of, metric or capacity-document selection"
                            .to_string(),
                    );
                }
                CliCommand::GuidanceSynthetic
            } else {
                if as_of
                    .as_deref()
                    .is_some_and(|v| !fmine_registry::sources::is_date(v))
                {
                    return Err("guidance completion --as-of requires YYYY-MM-DD".to_string());
                }
                let issuer =
                    issuer.ok_or("guidance completion requires --issuer or --synthetic")?;
                if !is_issuer_name(&issuer) || !registry_path(&workspace, &issuer).is_file() {
                    return Err(format!("unknown issuer '{issuer}'"));
                }
                CliCommand::GuidanceCompletion {
                    issuer,
                    site: site
                        .filter(|s| !s.is_empty())
                        .ok_or("guidance completion requires --site")?,
                    through: through.ok_or("guidance completion requires --through YYYYQn")?,
                    as_of: as_of.ok_or("guidance completion requires --as-of YYYY-MM-DD")?,
                    capacity_document,
                    metric: guidance_metric.unwrap_or(fmine_metrics::guidance::CostMetric::Aisc),
                }
            }
        }
        "track-record" => {
            if as_of.is_some() && cohort_as_of.is_some() {
                return Err("track-record selects either --as-of or --cohort-as-of".to_string());
            }
            if through.is_some() && as_of.is_some() {
                return Err("track-record selects either --through or --as-of".to_string());
            }
            if cohort_as_of.is_some() && price_subject.is_some() {
                return Err("track-record --cohort-as-of cannot be combined with --price-subject; price sensitivity is available in retrospective or --as-of mode".to_string());
            }
            if synthetic {
                if issuer.is_some()
                    || site.is_some()
                    || through.is_some()
                    || as_of.is_some()
                    || price_subject.is_some()
                {
                    return Err(
                        "track-record --synthetic takes no issuer, site, through, as-of or price-subject selection"
                            .to_string(),
                    );
                }
                match cohort_as_of {
                    Some(as_of) => CliCommand::TrackRecordCohortAsOfSynthetic { as_of },
                    None => CliCommand::TrackRecord {
                        issuer: None,
                        site: None,
                        through: None,
                        price_subject: None,
                    },
                }
            } else {
                let issuer = issuer.ok_or("track-record requires --issuer or --synthetic")?;
                if !is_issuer_name(&issuer) || !registry_path(&workspace, &issuer).is_file() {
                    return Err(format!("unknown issuer '{issuer}'"));
                }
                if site.as_deref().is_some_and(|value| value.trim().is_empty()) {
                    return Err("track-record --site requires a nonempty subject key".to_string());
                }
                if let Some(as_of) = as_of {
                    if !fmine_registry::sources::is_date(&as_of) {
                        return Err("track-record --as-of requires YYYY-MM-DD".to_string());
                    }
                    CliCommand::TrackRecordAsOf {
                        issuer,
                        site,
                        as_of,
                        price_subject,
                    }
                } else if let Some(as_of) = cohort_as_of {
                    CliCommand::TrackRecordCohortAsOf {
                        issuer,
                        site,
                        through,
                        as_of,
                    }
                } else {
                    CliCommand::TrackRecord {
                        issuer: Some(issuer),
                        site,
                        through,
                        price_subject,
                    }
                }
            }
        }
        "recovery" => {
            if positional.get(1).map(String::as_str) != Some("gap") {
                return Err("expected 'fmine recovery gap'".to_string());
            }
            if synthetic {
                if issuer.is_some() || through.is_some() {
                    return Err(
                        "recovery --synthetic takes no issuer or through selection".to_string()
                    );
                }
                CliCommand::RecoverySynthetic
            } else {
                let issuer = issuer.ok_or("recovery gap requires --issuer or --synthetic")?;
                if !is_issuer_name(&issuer) || !registry_path(&workspace, &issuer).is_file() {
                    return Err(format!("unknown issuer '{issuer}'"));
                }
                CliCommand::RecoveryGap { issuer, through }
            }
        }
        "lint" => {
            let draft = positional
                .get(1)
                .ok_or("lint requires a local draft path")?;
            if html_definitions.is_some() && (synthetic || through.is_some()) {
                return Err(
                    "--html-definitions is exclusive with --synthetic and --through".into(),
                );
            }
            if issuer.is_some() && synthetic || issuer.is_none() && !synthetic {
                return Err("lint requires --issuer <issuer> or --synthetic".to_string());
            }
            if through.is_some() && issuer.is_none() {
                return Err("--through applies to --issuer runs only".to_string());
            }
            if let Some(name) = &issuer
                && (!is_issuer_name(name) || !registry_path(&workspace, name).is_file())
            {
                return Err(format!("unknown issuer '{name}'"));
            }
            if as_of.is_some() && issuer.is_none() {
                return Err("lint --as-of requires registered --issuer sources".to_string());
            }
            if as_of
                .as_deref()
                .is_some_and(|cut| !fmine_registry::sources::is_date(cut))
            {
                return Err("lint --as-of requires YYYY-MM-DD".to_string());
            }
            if let Some(definitions) = html_definitions {
                CliCommand::LintHtml {
                    quarterly_releases,
                    draft: PathBuf::from(draft),
                    issuer: issuer.ok_or("HTML lint requires --issuer")?,
                    definitions,
                    discover,
                    as_of,
                }
            } else {
                CliCommand::Lint {
                    draft: PathBuf::from(draft),
                    issuer,
                    through,
                    discover,
                    as_of,
                    reserve_bindings,
                }
            }
        }
        "forecast" => {
            if positional.get(1).map(String::as_str) != Some("assess") {
                return Err("expected 'fmine forecast assess'".to_string());
            }
            let as_of = as_of.ok_or("forecast assess requires --as-of YYYY-MM-DDTHH:MM:SSZ")?;
            if fmine_calib::record::parse_utc(&as_of).is_none() {
                return Err("forecast assess --as-of requires YYYY-MM-DDTHH:MM:SSZ".to_string());
            }
            let selector = selector.unwrap_or_else(|| "first-published".to_string());
            if !matches!(selector.as_str(), "first-published" | "latest-as-of") {
                return Err("--selector must be first-published or latest-as-of".to_string());
            }
            CliCommand::ForecastAssess {
                ledger: ledger.ok_or("forecast assess requires --ledger <path>")?,
                cohort: cohort
                    .filter(|v| !v.trim().is_empty())
                    .ok_or("forecast assess requires --cohort <name>")?,
                as_of,
                selector,
                provenance,
            }
        }
        "doctor" => CliCommand::Doctor,
        "claim" => {
            let action = positional.get(1).map(String::as_str);
            let Some(action @ ("show" | "why" | "trace")) = action else {
                return Err("expected 'fmine claim show|why|trace <id>'".to_string());
            };
            let id = positional
                .get(2)
                .ok_or_else(|| format!("missing <id> for 'fmine claim {action} <id>'"))?
                .clone();
            if issuer.is_some() && synthetic {
                return Err("--issuer and --synthetic are exclusive".to_string());
            }
            if through.is_some() && issuer.is_none() {
                return Err("--through applies to --issuer runs only".to_string());
            }
            if let Some(name) = &issuer
                && (!is_issuer_name(name) || !registry_path(&workspace, name).is_file())
            {
                return Err(format!("unknown issuer '{name}'"));
            }
            match action {
                "why" => CliCommand::ClaimWhy {
                    id,
                    issuer,
                    through,
                    synthetic,
                },
                "trace" => CliCommand::ClaimTrace {
                    id,
                    issuer,
                    through,
                    synthetic,
                },
                _ => CliCommand::ClaimShow {
                    id,
                    issuer,
                    through,
                    synthetic,
                },
            }
        }
        "robot-docs" => CliCommand::RobotDocs,
        other => return Err(format!("unknown verb '{other}'")),
    };

    Ok((cmd, format, workspace))
}

/// DESIGN (BD-347, BD-346): commands with strict selectors keep their own argument grammar. Only
/// presentation and workspace selection are global; evidence, keys and timestamps are never inferred.
fn parse_reliance_args(
    args: &[String],
    default_root: &Path,
) -> Result<Option<(CliCommand, OutputFormat, PathBuf)>, String> {
    let mut command = Vec::new();
    let mut flags = Vec::new();
    let mut format = OutputFormat::Json;
    let mut workspace = default_root.to_path_buf();
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "--json" => format = OutputFormat::Json,
            "--format" => {
                i += 1;
                format = match args.get(i).map(String::as_str) {
                    Some("json") => OutputFormat::Json,
                    Some("markdown" | "md") => OutputFormat::Markdown,
                    Some(other) => {
                        return Err(format!(
                            "unsupported --format '{other}' (expected json|markdown)"
                        ));
                    }
                    None => return Err("missing value for --format".to_string()),
                };
            }
            "--workspace" => {
                i += 1;
                workspace = PathBuf::from(
                    args.get(i)
                        .filter(|value| !value.is_empty() && !value.starts_with("--"))
                        .ok_or("missing value for --workspace")?,
                );
            }
            flag if flag.starts_with("--") => {
                flags.push(flag);
                command.push(arg.clone());
                if !matches!(
                    flag,
                    "--synthetic" | "--trust-host-clock" | "--all-claims" | "--require-current"
                ) && let Some(value) = args.get(i + 1)
                {
                    // DESIGN: preserve even malformed flag-looking values for the strict parser.
                    // Stripping a global option here would silently repair a missing authority value.
                    command.push(value.clone());
                    i += 1;
                }
            }
            _ => command.push(arg.clone()),
        }
        i += 1;
    }
    let first = command.first().map(String::as_str);
    let second = command.get(1).map(String::as_str);
    let explicit = flags.iter().any(|flag| {
        matches!(
            *flag,
            "--key"
                | "--expected-head"
                | "--now"
                | "--uncertainty-ns"
                | "--max-age-ns"
                | "--max-skew-ns"
        )
    });
    let parsed = match (first, second) {
        (Some("mirror"), _) => CliCommand::Mirror(mirror::parse(&command)?),
        (Some("assure"), Some("issue")) | (Some("reliance"), Some("export")) => {
            CliCommand::Issued(issued::parse(&command, &workspace)?)
        }
        (Some("reliance"), Some("issue" | "reuse" | "reissue" | "recall")) => {
            return reliance::parse(args, default_root).map(|(command, format, root)| {
                Some((CliCommand::Reliance(command), format, root))
            });
        }
        (Some("reliance"), Some("check")) if flags.contains(&"--digest") => {
            return reliance::parse(args, default_root).map(|(command, format, root)| {
                Some((CliCommand::Reliance(command), format, root))
            });
        }
        (Some("reliance"), Some("check")) | (Some("recall"), _) => {
            CliCommand::RelianceExplicit(reliance_explicit::parse(&command)?)
        }
        (Some("reliance"), _) if explicit => {
            CliCommand::RelianceExplicit(reliance_explicit::parse(&command)?)
        }
        (Some("reliance"), _) => {
            return reliance::parse(args, default_root).map(|(command, format, root)| {
                Some((CliCommand::Reliance(command), format, root))
            });
        }
        _ => return Ok(None),
    };
    Ok(Some((parsed, format, workspace)))
}

/// The envelope of a finished `assure public` report.
/// The published cut-offs of an issuer run (BD-274, plan §15): `fmine_metrics::cutoff::section` over the workspace
/// registry, or `None` where the workspace registers no cut-offs for this issuer. A registry that does not read, or a
/// row that cannot be computed, refuses the run (`FMINE-REF-506`), so a report never shows fewer than are registered.
fn published_cutoffs(workspace_root: &Path, issuer: &str) -> Result<Option<String>, Refusal> {
    let refuse = |why: String| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("{}: {why}", cutoff::CUTOFFS_REGISTRY),
        )
    };
    let bytes = match std::fs::read(workspace_root.join(cutoff::CUTOFFS_REGISTRY)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(refuse(e.to_string())),
    };
    match cutoff::section(&bytes) {
        Ok(section) => Ok((section.issuer == issuer).then_some(section.json)),
        Err(e) => Err(refuse(e.to_string())),
    }
}

/// The workbook assurance snapshot shared by explicitly selected source appendices.
struct LoadedPublic {
    profile: fmine_public::sources::IssuerProfile,
    report: fmine_public::PublicAssuranceReport,
    cutoffs: Option<String>,
}

fn load_public_assurance(
    issuer: &str,
    through: Option<&str>,
    workspace_root: &Path,
) -> Result<LoadedPublic, Box<Envelope>> {
    if let Err(refusal) = fmine_public::refuse_if_salted(workspace_root) {
        return Err(Box::new(Envelope::refused(
            "assure public",
            refusal,
            to_doctor(),
        )));
    }
    if let Some(bound) = through
        && !is_through_bound(bound)
    {
        return Err(Box::new(Envelope::usage_error(
            "assure public",
            &format!("--through '{bound}' is not a quarter YYYYQ1..YYYYQ4"),
        )));
    }
    if !is_issuer_name(issuer) || !registry_path(workspace_root, issuer).is_file() {
        return Err(Box::new(Envelope::usage_error(
            "assure public",
            &format!(
                "unknown issuer '{issuer}' (registered: {})",
                registered_issuers(workspace_root).join(", ")
            ),
        )));
    }
    let profile = load_issuer_profile(workspace_root, issuer)
        .and_then(|profile| match through {
            Some(bound) => profile.through(bound),
            None => Ok(profile),
        })
        .map_err(|refusal| Box::new(Envelope::refused("assure public", refusal, to_doctor())))?;
    let cutoffs = published_cutoffs(workspace_root, issuer)
        .map_err(|refusal| Box::new(Envelope::refused("assure public", refusal, to_doctor())))?;
    let report = match run_public_assurance(&profile, workspace_root) {
        Ok(report) => report,
        Err(refusal) => {
            let mut next_actions = to_doctor();
            if issuer == "barrick"
                && profile.issuer == "barrick"
                && refusal.code == RefusalCode::InputMissingOrUnreadable506.as_str()
            {
                let corpus = workspace_root.join(&profile.corpus_dir);
                let missing = profile.sources.iter().any(|source| {
                    // A dangling link still occupies the path used by the fetch script.
                    std::fs::symlink_metadata(corpus.join(&source.file_name))
                        .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
                });
                if missing {
                    let action = match profile.through.as_deref() {
                        Some(bound) => NextAction::new(
                            format!("repro/barrick/fetch.sh --through {bound}"),
                            format!(
                                "from the repository checkout, fetch missing Barrick workbooks and verify those registered through {bound}. Resolve doctor findings for existing files within that range first. Set FMINE_WORKSPACE if assurance uses another workspace"
                            ),
                        ),
                        None => NextAction::new(
                            "repro/barrick/fetch.sh",
                            "from the repository checkout, fetch missing Barrick workbooks and verify the full registered corpus after resolving doctor findings for existing entries. Set FMINE_WORKSPACE if assurance uses another workspace",
                        ),
                    };
                    next_actions.push(action);
                }
            }
            return Err(Box::new(Envelope::refused(
                "assure public",
                refusal,
                next_actions,
            )));
        }
    };
    Ok(LoadedPublic {
        profile,
        report,
        cutoffs,
    })
}

fn render_loaded_public(
    loaded: &mut LoadedPublic,
    workspace_root: &Path,
    count_format: AssuranceCountFormat,
) -> Envelope {
    render_public_with_drafts(loaded, workspace_root, count_format, None)
}

fn render_public_with_drafts(
    loaded: &mut LoadedPublic,
    workspace_root: &Path,
    count_format: AssuranceCountFormat,
    drafts: Option<OutputFormat>,
) -> Envelope {
    let sections = (|| {
        Ok((
            tables::assurance_cutoffs(workspace_root, &loaded.profile, &loaded.report)?,
            reserve::in_assurance(workspace_root, &loaded.profile, &loaded.report)?,
        ))
    })();
    match sections {
        Ok((appendix, replacement)) => report_envelope_with_counts(
            &mut loaded.report,
            loaded.cutoffs.as_deref(),
            appendix.as_ref().map(|a| &a.report),
            replacement.as_ref(),
            count_format,
            drafts.map(|format| (workspace_root, format)),
        ),
        Err(refusal) => Envelope::refused("assure public", refusal, to_doctor()),
    }
}

/// The assurance envelope carries cut-off appendices outside the workbook certificate.
fn report_envelope(
    report: &mut fmine_public::PublicAssuranceReport,
    cutoffs: Option<&str>,
    source_cutoffs: Option<&fmine_metrics::cutoff::source::SourceReport>,
    replacement: Option<&reserve::Loaded>,
) -> Envelope {
    report_envelope_with_counts(
        report,
        cutoffs,
        source_cutoffs,
        replacement,
        AssuranceCountFormat::Cited,
        None,
    )
}

fn report_envelope_with_counts(
    report: &mut fmine_public::PublicAssuranceReport,
    cutoffs: Option<&str>,
    source_cutoffs: Option<&fmine_metrics::cutoff::source::SourceReport>,
    replacement: Option<&reserve::Loaded>,
    count_format: AssuranceCountFormat,
    drafts: Option<(&Path, OutputFormat)>,
) -> Envelope {
    let next_actions = report
        .next_actions()
        .into_iter()
        .map(|(command, why)| NextAction::new(command, why))
        .collect();
    let figures = match assure_figures::bind(report, replacement) {
        Ok(figures) => figures,
        Err(refusal) => return Envelope::refused("assure public", refusal, next_actions),
    };
    let rendered = if drafts.is_some() {
        assure_report::markdown_and_packets(report)
    } else {
        assure_report::markdown(report).map(|text| (text, Vec::new()))
    };
    let (mut markdown, packets) = match rendered {
        Ok(rendered) => rendered,
        Err(refusal) => return Envelope::refused("assure public", refusal, next_actions),
    };
    let mut payload = report.to_json_with_counts(count_format);
    if payload.ends_with('}') {
        payload.pop();
        payload.push_str(",\"aisc_component_comparisons\":");
        payload.push_str(&assure_report::consolidation_json(report));
        if let Some(figures) = &figures {
            let key = if report.company_figures.is_none() {
                "company_figures"
            } else {
                "filed_company_figures"
            };
            payload.push_str(",\"");
            payload.push_str(key);
            payload.push_str("\":");
            payload.push_str(&figures.json);
        }
        if let Some(replacement) = replacement {
            payload.push_str(",\"reserve_replacement\":");
            payload.push_str(&replacement.to_json());
            markdown.push('\n');
            markdown.push_str(&reserve::to_markdown(replacement, None));
        }
        if let Some(cutoffs) = source_cutoffs {
            payload.push_str(",\"source_cutoffs\":");
            payload.push_str(&cutoffs.to_json());
            markdown.push('\n');
            markdown.push_str(&cutoffs.to_markdown());
        }
        payload.push('}');
    }
    if let Some(section) = cutoffs
        && payload.ends_with('}')
    {
        payload.pop();
        payload.push_str(",\"published_cutoffs\":");
        payload.push_str(section);
        payload.push('}');
        markdown.push_str(
            "\n## Published cut-offs: reference-input arithmetic\n\n\
             This separate appendix retains the registered cut-off calculations exactly. \
             Source report bytes and independent reader agreement were not checked; \
             these results are outside the identity-ledger certificate and are not gate-eligible.\n\n\
             ```json\n",
        );
        markdown.push_str(section);
        markdown.push_str("\n```\n");
    }
    let mut envelope = Envelope::report(
        "assure public",
        report.ledger_anchor.anchor_id().to_string(),
        report.ledger_anchor.state_root.to_hex(),
        payload,
        next_actions,
    );
    envelope.rendered_markdown = Some(markdown);
    if count_format == AssuranceCountFormat::Cited || drafts.is_some() {
        envelope = enforce_cited_assurance_envelope(envelope);
    }
    if envelope.exit_code == 0
        && let Some((root, format)) = drafts
    {
        // Check both the ordinary report and the exact packet population before writing.
        let (checked, _) = checked_packet_set(report, &packets);
        if let Some(refusal) = checked.refusal {
            return Envelope::refused("assure public", refusal, to_doctor());
        }
        if let Err(refusal) = packet::write_drafts(root, &packets, format) {
            return Envelope::refused("assure public", refusal, to_doctor());
        }
    }
    envelope
}

/// Pre-emission structural citation gate (`bd-sjrh.2` / `BD-329.S2`, `FMINE-REF-508`, exit `8`).
///
/// Audits an emitted `assure public` envelope before printing and refuses if any numeric value lacks
/// a valid extracted locator+sha256 or registered derivation rule+version+inputs, naming the first
/// offending JSON paths.
#[must_use]
pub fn enforce_cited_assurance_envelope(envelope: Envelope) -> Envelope {
    let serialized = envelope.to_json();
    let findings = fmine_public::citation::uncited(&serialized);
    if findings.is_empty() {
        return envelope;
    }
    const MAX_SHOWN: usize = 16;
    let shown: Vec<String> = findings
        .iter()
        .take(MAX_SHOWN)
        .map(|f| format!("{} ({})", f.path, f.kind))
        .collect();
    let overflow = findings.len().saturating_sub(MAX_SHOWN);
    let suffix = if overflow > 0 {
        format!("; +{overflow} more")
    } else {
        String::new()
    };
    let verb = envelope.verb;
    let next = if envelope.next_actions.is_empty() {
        to_doctor()
    } else {
        envelope.next_actions
    };
    Envelope::refused(
        verb,
        Refusal::new(
            RefusalCode::UncitedOutput508,
            format!(
                "pre-emission citation gate found {} uncited or invalid numeric item(s): {}{suffix}",
                findings.len(),
                shown.join(", ")
            ),
        ),
        next,
    )
}

/// Recreate the frozen one-quarter receipt with cited counts. Historical formats are replay-only.
pub fn synthetic_baseline(root: &Path) -> Envelope {
    synthetic_baseline_with_counts(root, AssuranceCountFormat::Cited)
}

fn synthetic_baseline_with_counts(root: &Path, counts: AssuranceCountFormat) -> Envelope {
    match fmine_public::refuse_if_salted(root)
        .and_then(|()| fmine_public::run_synthetic_assurance(&[]))
    {
        Ok(mut r) => report_envelope_with_counts(&mut r, None, None, None, counts, None),
        Err(refusal) => Envelope::refused("assure public", refusal, to_doctor()),
    }
}

fn load_public_summary(
    issuer: Option<&str>,
    through: Option<&str>,
    root: &Path,
) -> Result<
    (
        fmine_public::PublicAssuranceReport,
        Option<assure_figures::BoundFigures>,
    ),
    Refusal,
> {
    fmine_public::refuse_if_salted(root)?;
    let Some(name) = issuer else {
        return synthetic::demo_assurance().map(|r| (r, None));
    };
    let mut profile = load_issuer_profile(root, name)?;
    if let Some(bound) = through {
        profile = profile.through(bound)?;
    }
    let mut report = run_public_assurance(&profile, root)?;
    let replacement = reserve::in_assurance(root, &profile, &report)?;
    let figures = assure_figures::bind(&mut report, replacement.as_ref())?;
    Ok((report, figures))
}

fn challenge_envelope(report: &fmine_public::PublicAssuranceReport) -> Result<Envelope, Refusal> {
    challenge_with_packets(report).map(|(env, _)| env)
}

fn challenge_with_packets(
    report: &fmine_public::PublicAssuranceReport,
) -> Result<(Envelope, Vec<packet::ChallengePacket>), Refusal> {
    let packets = packet::packets_from_report(report)?;
    let (mut env, digest) = checked_packet_set(report, &packets);
    if env.exit_code == 0 {
        env.rendered_markdown = Some(format!(
            "# Evidence challenge packets\n\n{}\n\n{}Source state root: `{}`\n\nPacket set SHA-256: `{digest}`\n\n{}{}",
            packet::REVIEW_BOUNDARY,
            report
                .through
                .as_deref()
                .map_or_else(String::new, |cut| format!("Through quarter `{cut}`\n\n")),
            report.ledger_anchor.state_root.to_hex(),
            packets
                .iter()
                .map(packet::ChallengePacket::to_markdown)
                .collect::<Vec<_>>()
                .join("\n---\n\n"),
            packet::hidden_exclusions(report)?
        ));
    }
    Ok((env, packets))
}

fn checked_packet_set(
    report: &fmine_public::PublicAssuranceReport,
    packets: &[packet::ChallengePacket],
) -> (Envelope, String) {
    let bodies: Vec<String> = packets
        .iter()
        .map(packet::ChallengePacket::to_json)
        .collect();
    let packet_set = format!("[{}]", bodies.join(","));
    let digest = sha256(packet_set.as_bytes()).to_hex();
    let mut sources_map = std::collections::BTreeMap::new();
    for s in &report.sources {
        sources_map.insert(
            s.file_name.as_str(),
            fmine_core::Digest32(s.workbook.sha256).to_hex(),
        );
    }
    let sources_json = sources_map
        .iter()
        .map(|(file, sha)| {
            format!(
                "{{\"file\":\"{}\",\"sha256\":\"{sha}\"}}",
                escape_json(file)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    // The same sources can qualify at multiple cuts. Bind the requested quarter
    // in the envelope while keeping the digest of the packet array independent.
    let through = report.through.as_deref().map_or_else(String::new, |cut| {
        format!(r#""through":{},"#, json_string(cut))
    });
    let payload = format!(
        "{{\"schema\":\"fmine.challenge_packets.v1\",\"issuer\":\"{}\",\"lane\":\"{}\",{through}\
         \"source_state_root\":\"{}\",\"packet_set_sha256\":\"{digest}\",\"sources\":[{sources_json}],\"count\":{},\"packets\":{packet_set}}}",
        escape_json(&report.issuer),
        report.lane.as_str(),
        report.ledger_anchor.state_root.to_hex(),
        packets.len()
    );
    let env = Envelope::report(
        "assure challenges",
        report.ledger_anchor.anchor_id().to_string(),
        report.ledger_anchor.state_root.to_hex(),
        payload,
        report
            .next_actions()
            .into_iter()
            .map(|(command, why)| NextAction::new(command, why))
            .collect(),
    );
    (enforce_cited_assurance_envelope(env), digest)
}

fn guidance_envelope(
    result: Result<fmine_public::guidance::GuidanceCompletionReport, Refusal>,
    selection: &str,
) -> Envelope {
    let actions = vec![NextAction::new("fmine doctor", DOCTOR_WHY)];
    match result {
        Ok(report) => {
            let mut env = Envelope::ok("guidance completion", report.to_json(), actions);
            // The payload digest binds evidence and assumptions. This computation has no authority-ledger
            // registration, so both the ledger certificate and anchor deliberately remain absent.
            env.no_claim = Some(fmine_public::guidance::NO_CLAIM);
            env.rendered_markdown = Some(guidance::render(&report, selection));
            env
        }
        Err(refusal) => Envelope::refused("guidance completion", refusal, actions),
    }
}

fn guidance_capacity_envelope(
    report: &fmine_public::guidance::GuidanceCompletionReport,
    capacity: &guidance_capacity::GuidanceCapacityReport,
    selection: &str,
) -> Envelope {
    let body = format!(
        "\"schema\":\"fmine.guidance.capacity-completion.v1\",\"guidance\":{},\"capacity\":{}",
        report.to_json(),
        capacity.to_json()
    );
    let digest = fmine_core::hash::blake3_hash(body.as_bytes()).to_hex();
    let payload = format!("{{\"digest\":\"{digest}\",{body}}}");
    let mut env = Envelope::ok(
        "guidance completion",
        payload,
        vec![NextAction::new("fmine doctor", DOCTOR_WHY)],
    );
    env.no_claim = Some(
        "Arithmetic requirements, finite historical comparisons and a production-only ceiling from explicitly stated limits. No forecast, probability of meeting guidance, joint production-cost feasibility or regulatory claim.",
    );
    let mut markdown = guidance::render_with_capacity(report, selection, &capacity.to_markdown());
    markdown.push_str(&format!("\nComposite report BLAKE3: `{digest}`.\n"));
    env.rendered_markdown = Some(markdown);
    env
}

fn recovery_envelope(result: Result<fmine_public::recovery::RecoveryReport, Refusal>) -> Envelope {
    let actions = vec![NextAction::new("fmine doctor", DOCTOR_WHY)];
    match result {
        Ok(report) => {
            let mut env = Envelope::ok("recovery gap", report.to_json(), actions);
            // The model's own digest binds its inputs and results; it is not an authority-ledger root.
            env.no_claim = Some(fmine_metrics::recovery::NO_CLAIM);
            env
        }
        Err(refusal) => Envelope::refused("recovery gap", refusal, actions),
    }
}

fn track_record_envelope(
    result: Result<fmine_public::guidance::track_record::TrackRecordReport, Refusal>,
) -> Envelope {
    let actions = vec![NextAction::new("fmine doctor", DOCTOR_WHY)];
    match result {
        Ok(report) => {
            let mut env = Envelope::ok("track-record", report.to_json(), actions);
            // The report binds its cited evidence with a payload digest. Historical source selection does
            // not create an authority-ledger registration or an external timestamp proof.
            env.no_claim = Some(fmine_public::guidance::track_record::NO_CLAIM);
            env.rendered_markdown = Some(report.to_markdown());
            env
        }
        Err(refusal) => Envelope::refused("track-record", refusal, actions),
    }
}

fn to_doctor() -> Vec<NextAction> {
    vec![NextAction::new("fmine doctor", DOCTOR_WHY)]
}

/// Executes a parsed `CliCommand` against `workspace_root` and returns an `FMT-ENV-1` `Envelope`.
#[must_use]
pub fn execute_command(cmd: &CliCommand, workspace_root: &Path) -> Envelope {
    execute_command_with_counts(cmd, workspace_root, AssuranceCountFormat::Cited)
}

fn execute_command_with_counts(
    cmd: &CliCommand,
    workspace_root: &Path,
    count_format: AssuranceCountFormat,
) -> Envelope {
    let drafts = match cmd {
        CliCommand::AssurePacketFiles {
            issuer: None,
            through: Some(_),
            ..
        } => return Envelope::usage_error("assure public", "--through requires --issuer"),
        CliCommand::AssurePacketFiles { format, .. } => Some(*format),
        _ => None,
    };
    match cmd {
        CliCommand::DrillDesurvey(command) => drill::execute(command, workspace_root),
        CliCommand::DrillComposite(command) => drill::execute_composite(command, workspace_root),
        CliCommand::DrillQaqc(command) => drill_qaqc::execute(command, workspace_root),
        CliCommand::DrillQuality(command) => drill_quality::execute(command, workspace_root),
        CliCommand::DrillUmpire(input) => drill_umpire::execute(input, workspace_root),
        CliCommand::DrillMonitor(command) => drill_monitor::execute(command, workspace_root),
        CliCommand::DrillCensored(command) => drill_censored::execute(command, workspace_root),
        CliCommand::DrillVerifyIndex(command) => {
            drill_verify_index::execute(command, workspace_root)
        }
        CliCommand::MetricsCost(command) => cost::execute(command, workspace_root),
        CliCommand::MetricsStockValue(input) => stock_value::execute(input, workspace_root),
        CliCommand::MetricsGeo(command) => geo::execute(command, workspace_root),
        CliCommand::MetricsWaterfall(command) => waterfall::execute(command, workspace_root),
        CliCommand::MetricsCopperWaterfall(command) => {
            waterfall::worksheets::execute(command, workspace_root)
        }
        CliCommand::CapitalReturn(command) => capital_return::execute(command, workspace_root),
        CliCommand::Compare(command) => compare::execute(command, workspace_root),
        CliCommand::PlanPit(command) => pit::execute(command, workspace_root),
        CliCommand::PlanCutoff(path) => lane_cutoff::execute(path, workspace_root),
        CliCommand::PlanBlend(path) => route_blend::execute(path, workspace_root),
        CliCommand::PlanSchedule(command) => schedule::execute(command, workspace_root),
        CliCommand::PlanCompliance(path) => schedule::compliance::execute(path, workspace_root),
        CliCommand::PlanExecution(path) => schedule::execution::execute(path, workspace_root),
        CliCommand::PlanOmf(command) => schedule::omf::execute(command, workspace_root),
        CliCommand::Plant(command) => plant::execute(command, workspace_root),
        CliCommand::ReconRun(path, revision) => {
            recon::execute(path, workspace_root, revision.as_deref())
        }
        CliCommand::ReconReplay(dir, expected) => {
            recon::posterior::execute_replay(&workspace_root.join(dir), expected.as_deref())
        }
        CliCommand::ReconClose(command) => recon::execute_close(command, workspace_root),
        CliCommand::ReconHindcast(command) => recon::hindcast::execute(command, workspace_root),
        CliCommand::HtmlClaims(command) => html::execute(command, workspace_root),
        CliCommand::ReserveReplacement(command) => reserve::execute(command, workspace_root),
        CliCommand::DecideCard { model } => {
            decision::execute(model, workspace_root, decision::View::Card)
        }
        CliCommand::DecideCardBrief { model } => {
            decision::execute(model, workspace_root, decision::View::Brief)
        }
        CliCommand::DecideProduction(command) => {
            decision::production::execute(command, workspace_root)
        }
        CliCommand::DecideInvestment { manifest } => investment::execute(manifest, workspace_root),
        CliCommand::DecisionJournal(command) => decision_journal::execute(command, workspace_root),
        CliCommand::RecoveryBounds { model } => {
            decision::execute(model, workspace_root, decision::View::RecoveryBounds)
        }
        CliCommand::CoverageBounds { coverage, input } => {
            decision::coverage::execute(coverage, input, workspace_root)
        }
        CliCommand::DecideScheme(command) => decision::scheme::execute(command, workspace_root),
        CliCommand::CapitalProgram { model } => capital::execute(model, workspace_root, false),
        CliCommand::CapitalProgramBrief { model } => capital::execute(model, workspace_root, true),
        CliCommand::CapitalHindcast(command) => capital::hindcast::execute(command, workspace_root),
        CliCommand::Mirror(command) => mirror::execute(command, workspace_root),
        CliCommand::RelianceExplicit(command) => {
            reliance_explicit::execute(command, workspace_root)
        }
        CliCommand::Issued(command) => issued::execute(command, workspace_root),
        CliCommand::Reliance(command) => reliance::execute(command, workspace_root),
        CliCommand::AssureExport(command) => {
            if let Err(refusal) = fmine_public::refuse_if_salted(workspace_root) {
                return Envelope::refused("assure public", refusal, to_doctor());
            }
            let mut envelope = reliance::execute(command, workspace_root);
            envelope.verb = "assure public".to_string();
            envelope
        }
        CliCommand::ForecastJournal(command) => forecast_journal::execute(command, workspace_root),
        CliCommand::ForecastSpatial { input, as_of_ns } => {
            spatial::execute(input, *as_of_ns, workspace_root)
        }
        CliCommand::ForecastRecord(command) => forecast_record::execute(command, workspace_root),
        CliCommand::ForecastCandidate(command) => {
            forecast_candidate::execute(command, workspace_root)
        }
        CliCommand::ForecastPreflight(command) => {
            forecast_preflight::execute(command, workspace_root)
        }
        CliCommand::CheckDrillRelease(path) => {
            capital::drill_release::execute(path, workspace_root)
        }
        CliCommand::CheckDeveloperNpv(path) => capital::npv_replay::execute(path, workspace_root),
        CliCommand::CheckCitations {
            input,
            issuer,
            ndjson,
            tables,
        } => citation_check::execute(
            input,
            issuer.as_deref(),
            *ndjson,
            tables.as_ref(),
            workspace_root,
        ),
        CliCommand::ScreenTarget { docs, table_as_of } => {
            screen_target::execute(docs, workspace_root, table_as_of.as_deref())
        }
        CliCommand::GeotechTarp(input) => geotech::execute(input, workspace_root),
        CliCommand::TailingsGistm(input) => tailings::execute(input, workspace_root),
        CliCommand::WorkforceRoster(input) => workforce::execute(input, workspace_root),
        CliCommand::OpsHaul(input) => ops::execute_haul(input, workspace_root),
        CliCommand::OpsBlast(input) => ops::execute_blast(input, workspace_root),
        CliCommand::PlanRefractory(input) => ops::execute_plan(input, workspace_root),
        CliCommand::StrataKrige(input) => strata::execute_krige(input, workspace_root),
        CliCommand::StrataEstimate(input) => strata::execute_estimate(input, workspace_root),
        CliCommand::StrataUpdate(input) => strata::update::execute(input, workspace_root),
        CliCommand::ExplorePortfolio(input) => explore::execute(input, workspace_root),
        CliCommand::ViewExport(input) => view::execute(input, workspace_root),
        CliCommand::AcctCheck(input) => acct::execute(input, workspace_root),
        CliCommand::CheckTables {
            issuer,
            through,
            definitions,
            as_of,
            cost_bridge,
        } => tables::execute(
            workspace_root,
            issuer.as_deref(),
            through.as_deref(),
            definitions.as_deref(),
            as_of.as_deref(),
            cost_bridge
                .as_ref()
                .map(|(before, after)| (before.as_str(), after.as_str())),
        ),
        CliCommand::AssurePublic { issuer, through }
        | CliCommand::AssurePacketFiles {
            issuer: Some(issuer),
            through,
            ..
        } => match load_public_assurance(issuer, through.as_deref(), workspace_root) {
            Ok(mut loaded) => {
                render_public_with_drafts(&mut loaded, workspace_root, count_format, drafts)
            }
            Err(envelope) => *envelope,
        },
        CliCommand::AssurePublicHtml(selection) => {
            assure_html::execute_with_counts(selection, workspace_root, count_format)
        }
        CliCommand::AssurePublicTables {
            issuer,
            definitions,
            table_as_of,
        } => assure_tables::execute(
            workspace_root,
            issuer,
            definitions,
            table_as_of.as_deref(),
            count_format,
        ),
        CliCommand::AssureSynthetic | CliCommand::AssurePacketFiles { issuer: None, .. } => {
            match load_public_summary(None, None, workspace_root) {
                Ok((mut report, _)) => report_envelope_with_counts(
                    &mut report,
                    None,
                    None,
                    None,
                    count_format,
                    drafts.map(|format| (workspace_root, format)),
                ),
                Err(refusal) => Envelope::refused("assure public", refusal, to_doctor()),
            }
        }
        CliCommand::AssureReplay {
            input,
            issuer,
            through,
            challenges,
            verify_packets,
        } => assure_replay::execute(
            input,
            issuer.as_deref(),
            through.as_deref(),
            *challenges,
            *verify_packets,
            workspace_root,
        ),
        CliCommand::AssureReplayTables {
            input,
            issuer,
            definitions,
            table_as_of,
        } => assure_replay::execute_tables(
            input,
            issuer,
            definitions,
            table_as_of.as_deref(),
            workspace_root,
        ),
        CliCommand::AssureReplayHtml { input, selection } => {
            assure_replay::execute_html(input, selection, workspace_root)
        }
        CliCommand::ReportPublic { issuer, through }
        | CliCommand::AssureChallenges { issuer, through } => {
            let is_report = matches!(cmd, CliCommand::ReportPublic { .. });
            let verb = if is_report {
                "report public"
            } else {
                "assure challenges"
            };
            if issuer.is_none() && through.is_some() {
                return Envelope::usage_error(verb, "--through requires --issuer");
            }
            let report = load_public_summary(issuer.as_deref(), through.as_deref(), workspace_root);
            let result = if is_report {
                report.and_then(|(r, figures)| {
                    use fmine_report::public_m0 as m0_report;
                    let (rendered, payload) = if let Some(figures) = figures {
                        let rendered = m0_report::render_public_m0_report_with_figures(
                            &r,
                            figures.entries,
                            figures.anchors,
                        )?;
                        let payload = m0_report::render_public_m0_payload_json_with_figures(
                            &rendered,
                            Some(&figures.json),
                        );
                        (rendered, payload)
                    } else {
                        let rendered = m0_report::render_public_m0_report(&r)?;
                        let payload = m0_report::render_public_m0_payload_json(&rendered);
                        (rendered, payload)
                    };
                    let mut env = Envelope::report(
                        verb,
                        r.ledger_anchor.anchor_id().to_string(),
                        r.ledger_anchor.state_root.to_hex(),
                        payload,
                        to_doctor(),
                    );
                    env.rendered_markdown = Some(rendered.markdown);
                    Ok(env)
                })
            } else {
                report.and_then(|(r, _)| challenge_envelope(&r))
            };
            match result {
                Ok(env) => env,
                Err(refusal) => Envelope::refused(verb, refusal, to_doctor()),
            }
        }
        CliCommand::ReservesRollforward { worksheet }
        | CliCommand::ReservesRender { worksheet, .. } => {
            let verb = if matches!(cmd, CliCommand::ReservesRender { .. }) {
                "reserves render"
            } else {
                "reserves rollforward"
            };
            let path = if worksheet.is_absolute() {
                worksheet.clone()
            } else {
                workspace_root.join(worksheet)
            };
            let (text, source) = match worksheet_input::read(&path, verb, 1024 * 1024) {
                Ok(ok) => ok,
                Err(refusal) => return Envelope::refused(verb, refusal, to_doctor()),
            };
            let res = if let CliCommand::ReservesRender { price_as_of, .. } = cmd {
                fmine_reserves::render::evaluate_render_worksheet_at(&text, price_as_of.as_deref())
                    .map(|r| (r.json, r.markdown))
                    .map_err(|e| e.to_refusal())
            } else {
                fmine_reserves::rollforward::evaluate_rollforward_worksheet(&text)
                    .map(|r| (r.json, r.markdown))
                    .map_err(|e| e.to_refusal())
            };
            match res {
                Ok((payload, markdown)) => {
                    let src = worksheet_input::source_json(&source, text.len());
                    let body = payload
                        .strip_prefix('{')
                        .map_or(payload.clone(), |rest| format!("{{\"source\":{src},{rest}"));
                    let mut env = Envelope::ok(verb, body, to_doctor());
                    env.no_claim = Some(fmine_reserves::register::WORKSHEET_NO_CLAIM);
                    env.rendered_markdown = Some(markdown);
                    env
                }
                Err(refusal) => Envelope::refused(verb, refusal, to_doctor()),
            }
        }
        CliCommand::GuidanceCompletion {
            issuer,
            site,
            through,
            as_of,
            capacity_document,
            metric,
        } => {
            let result = fmine_public::guidance::run_public_with_metric(
                workspace_root,
                issuer,
                site,
                through,
                as_of,
                *metric,
            );
            let selection =
                format!("Issuer: {issuer}; actuals through {through}; evidence as of {as_of}.");
            match capacity_document {
                None => guidance_envelope(result, &selection),
                Some(document) => match result.and_then(|report| {
                    guidance_capacity::assess(
                        workspace_root,
                        issuer,
                        site,
                        through,
                        as_of,
                        document,
                        &report,
                    )
                    .map(|capacity| (report, capacity))
                }) {
                    Ok((report, capacity)) => {
                        guidance_capacity_envelope(&report, &capacity, &selection)
                    }
                    Err(refusal) => Envelope::refused("guidance completion", refusal, to_doctor()),
                },
            }
        }
        CliCommand::GuidanceSynthetic => guidance_envelope(
            fmine_public::guidance::run_synthetic(),
            "Invented synthetic evidence; this example is not an issuer finding.",
        ),
        CliCommand::TrackRecordClusters(command) => {
            track_record_clusters::execute(command, workspace_root)
        }
        CliCommand::TrackRecord {
            issuer,
            site,
            through,
            price_subject,
        } => track_record::execute(
            issuer.as_deref(),
            site.as_deref(),
            through.as_deref(),
            price_subject.as_deref(),
            workspace_root,
        ),
        CliCommand::TrackRecordAsOf {
            issuer,
            site,
            as_of,
            price_subject,
        } => track_record::execute_as_of(
            issuer,
            site.as_deref(),
            as_of,
            price_subject.as_deref(),
            workspace_root,
        ),
        CliCommand::TrackRecordCohortAsOf {
            issuer,
            site,
            through,
            as_of,
        } => track_record_as_of::envelope(track_record_binding::run(
            workspace_root,
            issuer,
            site.as_deref(),
            through.as_deref(),
            as_of,
        )),
        CliCommand::TrackRecordCohortAsOfSynthetic { as_of } => {
            track_record_as_of::envelope(track_record_binding::synthetic_as_of(as_of))
        }
        CliCommand::RecoveryGap { issuer, through } => recovery_envelope(
            fmine_public::recovery::run_public(workspace_root, issuer, through.as_deref()),
        ),
        CliCommand::RecoverySynthetic => recovery_envelope(fmine_public::recovery::run_synthetic()),
        CliCommand::RecoverySensitivity(options) => recovery::execute(options, workspace_root),
        CliCommand::LintHtml {
            quarterly_releases,
            draft,
            issuer,
            definitions,
            discover,
            as_of,
        } => lint_html::execute(
            draft,
            issuer,
            definitions,
            *discover,
            *quarterly_releases,
            as_of.as_deref(),
            workspace_root,
        ),
        CliCommand::Lint {
            draft,
            issuer,
            through,
            discover,
            as_of,
            reserve_bindings,
        } => lint::execute(
            draft,
            issuer.as_deref(),
            through.as_deref(),
            *discover,
            as_of.as_deref(),
            reserve_bindings.as_deref(),
            workspace_root,
        ),
        CliCommand::ForecastAssess {
            ledger,
            cohort,
            as_of,
            selector,
            provenance,
        } => {
            let path = workspace_root.join(ledger);
            let provenance = provenance.as_ref().map(|p| workspace_root.join(p));
            let actions = vec![NextAction::new("fmine robot-docs", ROBOT_DOCS_WHY)];
            match forecast::assess(&path, cohort, as_of, selector, provenance.as_deref()) {
                Ok(payload) => {
                    let mut env = Envelope::ok("forecast assess", payload, actions);
                    env.no_claim = Some(
                        "Read-only assessment of supplied forecast records. Record times and source citations are not independently time-proved or source-verified; this does not issue a forecast or establish forecasting skill.",
                    );
                    env
                }
                Err(failure) => {
                    let mut env = Envelope::refused("forecast assess", failure.refusal, actions);
                    if let Some(diagnostics) = failure.diagnostics {
                        env.payload_json = diagnostics;
                    }
                    env
                }
            }
        }
        CliCommand::Doctor => doctor::execute(&doctor::Command::default(), workspace_root),
        CliCommand::Triage => triage::execute(workspace_root),
        CliCommand::DoctorInspect(cmd) => doctor::execute(cmd, workspace_root),
        CliCommand::RobotSchema(cmd) => robot::execute(cmd, workspace_root),
        CliCommand::Repair(cmd) => repair::execute(cmd, workspace_root),
        CliCommand::ClaimTraceHistorical(args) => claim_inspection::run_historical(args),
        CliCommand::ClaimShow {
            id,
            issuer,
            through,
            synthetic,
        }
        | CliCommand::ClaimWhy {
            id,
            issuer,
            through,
            synthetic,
        }
        | CliCommand::ClaimTrace {
            id,
            issuer,
            through,
            synthetic,
        } => {
            let view = match cmd {
                CliCommand::ClaimWhy { .. } => ClaimView::Why,
                CliCommand::ClaimTrace { .. } => ClaimView::Trace,
                _ => ClaimView::Show,
            };
            if issuer.is_some() && *synthetic || through.is_some() && issuer.is_none() {
                return Envelope::usage_error(
                    view.verb(),
                    "choose --issuer [--through YYYYQn] or --synthetic",
                );
            }
            let selected = if let Some(name) = issuer {
                if !is_issuer_name(name) || !registry_path(workspace_root, name).is_file() {
                    return Envelope::usage_error(view.verb(), &format!("unknown issuer '{name}'"));
                }
                let selector = format!(
                    "--issuer {name}{}",
                    through
                        .as_ref()
                        .map_or_else(String::new, |q| format!(" --through {q}"))
                );
                let loaded =
                    load_issuer_profile(workspace_root, name).and_then(|p| match through {
                        Some(bound) => p.through(bound),
                        None => Ok(p),
                    });
                Some((
                    selector,
                    loaded.and_then(|profile| {
                        run_public_assurance(&profile, workspace_root)
                            .map(|report| (report, profile))
                    }),
                ))
            } else if *synthetic {
                Some((
                    "--synthetic".to_string(),
                    synthetic::demo_assurance().map(|report| (report, synthetic::demo_profile())),
                ))
            } else {
                None
            };
            if let Some((selector, snapshot)) = selected {
                return match snapshot {
                    Ok((mut report, profile)) => claim_inspection::selected(
                        &mut report,
                        &profile,
                        workspace_root,
                        id,
                        view,
                        &selector,
                    ),
                    Err(refusal) => Envelope::refused(view.verb(), refusal, to_doctor()),
                };
            }
            inspect_public_claim(id, workspace_root, view)
        }
        CliCommand::RobotDocs => {
            let refusals: Vec<String> = CATALOG
                .iter()
                .map(|r| {
                    format!(
                        "{{\"code\":\"{}\",\"exit_code\":{},\"status\":\"{}\",\"summary\":\"{}\"}}",
                        r.code,
                        r.exit_code,
                        r.status.as_str(),
                        escape_json(r.summary)
                    )
                })
                .collect();
            let issuers: Vec<String> = registered_issuers(workspace_root)
                .iter()
                .map(|i| format!("\"{}\"", escape_json(i)))
                .collect();
            let verbs = [
                cost::USAGE,
                stock_value::USAGE,
                geo::USAGE,
                waterfall::USAGE,
                waterfall::worksheets::USAGE,
                capital_return::USAGE,
                compare::USAGE,
                pit::USAGE,
                lane_cutoff::USAGE,
                route_blend::USAGE,
                schedule::USAGE,
                schedule::compliance::USAGE,
                schedule::execution::USAGE,
                schedule::omf::USAGE,
                schedule::omf::SHELLS_USAGE,
                schedule::omf::DESIGN_USAGE,
                plant::BALANCE_USAGE,
                plant::TWO_PRODUCT_USAGE,
                recon::USAGE,
                recon::CLOSE_USAGE,
                recon::hindcast::USAGE,
                plant::RECONCILE_USAGE,
                plant::RAW_BALANCE_USAGE,
                plant::PROJECT_USAGE,
                plant::TRANSFER_USAGE,
                plant::NETWORK_USAGE,
                plant::INFER_USAGE,
                plant::RECOVERY_USAGE,
                plant::COVERAGE_USAGE,
                plant::CALIBRATION_USAGE,
                plant::SAMPLER_USAGE,
                plant::RTD_USAGE,
                plant::RTD_INVERSE_USAGE,
                plant::GRINDING_USAGE,
                plant::PRODUCTION_USAGE,
                plant::TRAJECTORY_USAGE,
                plant::MET_IMPORT_USAGE,
                html::USAGE,
                "decide card <model-file>",
                decision::production::USAGE,
                investment::USAGE,
                decision_journal::INIT_USAGE,
                decision_journal::RECORD_USAGE,
                decision_journal::SHOW_USAGE,
                decision_journal::ASSESS_USAGE,
                "decide recovery-bounds <model-file>",
                decision::coverage::USAGE,
                decision::scheme::USAGE,
                "decide hindcast freeze <approval>",
                "decide hindcast score <approval> --outcome <outcome> --approval-digest <digest>",
                "decide hindcast score-recorded <journal> --head <digest> --decision <id> --outcome <outcome>",
                capital::USAGE,
                "assure public --issuer <issuer> [--through YYYYQn]",
                "assure public --issuer <issuer> --definitions <path> [--table-as-of YYYY-MM-DD]",
                assure_html::USAGE,
                "assure public --synthetic",
                "assure public (--issuer <issuer> [--through YYYYQn] | --synthetic) --packets md|json",
                assure_replay::USAGE,
                "assure challenges --issuer <issuer> [--through YYYYQn]",
                "assure challenges --synthetic",
                "report public --issuer <issuer> [--through YYYYQn]",
                "report public --synthetic",
                "reserves rollforward --worksheet <path>",
                "reserves render --worksheet <path> [--price-as-of YYYY-MM-DD]",
                "check tables --issuer <issuer> [--through YYYYQn]",
                "check tables --issuer <issuer> --definitions <path> [--as-of YYYY-MM-DD]",
                "check tables --issuer <issuer> --definitions <path> --cost-bridge <before_id,after_id> [--as-of YYYY-MM-DD]",
                "check tables --synthetic",
                citation_check::USAGE,
                capital::drill_release::USAGE,
                capital::npv_replay::USAGE,
                screen_target::USAGE,
                geotech::USAGE,
                tailings::USAGE,
                workforce::USAGE,
                ops::HAUL_USAGE,
                ops::BLAST_USAGE,
                ops::PLAN_USAGE,
                strata::KRIGE_USAGE,
                strata::ESTIMATE_USAGE,
                strata::update::USAGE,
                explore::USAGE,
                view::USAGE,
                acct::USAGE,
                "assure issue (--issuer <issuer> [--through YYYYQn] | --synthetic) --output <path> --journal <path> --expected-head <hex> --key <path> --role <generic-role> --purpose <text> --now <UTC> --uncertainty-ns <n>",
                "reliance init --journal <path> --key <path> --now <UTC> --uncertainty-ns <n> --max-age-ns <n> --max-skew-ns <n>",
                "reliance check <digest|file> --journal <path> [--head <hex>] [--now <UTC> --uncertainty-ns <n>] [--as-of <UTC>]",
                "reliance withdraw <digest> --journal <path> --expected-head <hex> --key <path> --now <UTC> --uncertainty-ns <n> --reason <text> --defect code-defect|source-restated|scope-error --claim <id> [--claim <id>]",
                "reliance supersede <digest> --replacement <hex> --journal <path> --expected-head <hex> --key <path> --now <UTC> --uncertainty-ns <n>",
                "reliance refresh --journal <path> --expected-head <hex> --key <path> --now <UTC> --uncertainty-ns <n>",
                "reliance export <file> --output <path> --journal <path> --head <hex> --now <UTC> --uncertainty-ns <n>",
                "recall --journal <path> [--revision <build-revision>] [--claim <id>] [--head <hex>] (at least one selector)",
                "guidance completion --issuer <issuer> --site <site> --through YYYYQn --as-of YYYY-MM-DD [--metric aisc|c1|tcc] [--capacity-document <registered file>]",
                "guidance completion --synthetic",
                "mirror --asset <ngm|pueblo-viejo|kibali> --period <YYYY|YYYYQn> --as-of YYYY-MM-DD [--metric production|sold]",
                "mirror --asset <asset> --period <period> --as-of YYYY-MM-DD --left-issuer <issuer> --left-document <file> --right-issuer <issuer> --right-document <file> --metric cash-costs|aisc|cost-of-sales",
                "mirror --asset <kibali|pueblo-viejo> --period <period> --as-of YYYY-MM-DD --left-issuer <issuer> --left-document <file> --right-issuer <issuer> --right-document <file> [--left-html-definitions <mapping.toml>] [--right-html-definitions <mapping.toml>] [--metric production|sold|copper-production|copper-sold]",
                "track-record --issuer <issuer> [--site <subject>] [--through YYYYQn] [--price-subject <subject>]",
                "track-record --issuer <issuer> [--site <site>] --as-of YYYY-MM-DD [--price-subject <subject>]",
                "track-record --issuer <issuer> --cohort-as-of YYYY-MM-DD [--site <site>] [--through YYYYQn]",
                "track-record --synthetic --cohort-as-of YYYY-MM-DD",
                "track-record --synthetic [--json]",
                "track-record clusters --issuer <issuer> --as-of YYYY-MM-DD --axis year|site|crossed|crossed-observed [--site <site>]",
                "track-record clusters --synthetic --axis year|site|crossed|crossed-observed",
                "recovery gap --issuer <issuer> [--through YYYYQn] [--price SCENARIO=USD_PER_LB]...",
                "recovery gap --synthetic [--price SCENARIO=USD_PER_LB]...",
                "lint <draft> --issuer <issuer> [--through YYYYQn] [--discover] [--as-of YYYY-MM-DD]",
                "lint <draft> --issuer <issuer> --html-definitions <mapping.toml> [--discover] [--as-of YYYY-MM-DD] [--quarterly-releases]",
                "lint <draft> --synthetic [--discover]",
                "lint <draft> --issuer <issuer> --reserve-bindings <bindings.toml> --as-of YYYY-MM-DD [--discover]",
                "forecast assess --ledger <path> --cohort <name> --as-of YYYY-MM-DDTHH:MM:SSZ [--selector first-published|latest-as-of] [--provenance <path>]",
                "forecast journal init --journal <new-path> --cell <cell-id> --trust-host-clock [--max-clock-skew-ms <bound>]",
                "forecast journal register --journal <path> --head <hex> --request <path> --trust-host-clock",
                "forecast journal register-assumption --journal <path> --head <hex> --input <assumption.toml> --trust-host-clock",
                "forecast journal resolve-assumption --journal <path> --head <hex> --forecast <alias> --trust-host-clock",
                "forecast journal register-plant --journal <path> --head <hex> --input <coupling.toml> --grinding <grinding.toml> --recovery <recovery.toml> --id <alias> --target <plant-target> --author-role <role> --time-basis utc-unix-ns --trust-host-clock",
                "forecast journal resolve-plant --journal <path> --head <hex> --cohort <name> --forecast <alias> --input <observation.toml> --trust-host-clock",
                "forecast journal verify-plant --journal <path> --forecast <alias> [--head <hex>]",
                "forecast journal explain-plant-change --journal <path> --head <hex> --baseline <earlier-forecast> --current <later-forecast> [--duration-adjusted]",
                "forecast journal register-correction --journal <path> --head <hex> --id <new-alias> --forecast <raw-alias> (--assessment <digest> | --assessments <digests>) --expected-proposal <digest> --model-key <corrected-model> --author-role <role> --trust-host-clock",
                "forecast journal freeze --journal <path> --head <hex> --request <path> --trust-host-clock",
                "forecast journal outcome --journal <path> --head <hex> --request <path> --trust-host-clock",
                "forecast journal resolve --journal <path> --head <hex> --cohort <name> --forecast <alias> --trust-host-clock",
                "forecast journal restate --journal <path> --head <hex> --cohort <name> --forecast <alias> --release YYYYQn --trust-host-clock",
                "forecast journal assess --journal <path> --head <hex> --cohort <name> --as-of YYYY-MM-DDTHH:MM:SSZ --trust-host-clock [--selector first-published|latest-as-of] [--expected-digest <hex>]",
                "forecast journal investigate --journal <path> --head <hex> --request <path> --trust-host-clock",
                "forecast journal resolve-investigation --journal <path> --head <hex> --request <path> --trust-host-clock",
                "forecast journal rearm-investigation --journal <path> --head <hex> --request <path> --trust-host-clock",
                "forecast journal inspect --journal <path> [--head <hex>]",
                "forecast journal compare --journal <path> --left <assessment-digest> --right <assessment-digest> [--score interval|crps|brier] [--targets public|supplied] [--head <hex>]",
                "forecast journal correction --journal <path> (--assessment <digest> | --assessments <digests>) --forecast <alias> [--head <hex>]",
                "forecast record score --record <directory> --as-of YYYY-MM-DDTHH:MM:SSZ --tsa-roots <trusted-pem>",
                forecast_candidate::USAGE,
                forecast_preflight::USAGE,
                spatial::USAGE,
                drill::USAGE,
                drill::COMPOSITE_USAGE,
                drill_qaqc::USAGE,
                drill_quality::BLANKS_USAGE,
                drill_quality::DUPLICATES_USAGE,
                drill_umpire::USAGE,
                drill_monitor::USAGE,
                drill_censored::USAGE,
                drill_verify_index::USAGE,
                "forecast journal report --journal <path> --assessment <digest> [--head <hex>] [--provenance <path>] [--timestamp-head <hex> --timestamp-receipt <path> --timestamp-roots <pem> [--timestamp-intermediates <pem>]]",
                doctor::USAGE,
                repair::PLAN_USAGE,
                repair::APPLY_USAGE,
                reserve::VERB_USAGE,
                "claim show <id> [--issuer <issuer> [--through YYYYQn] | --synthetic]",
                "claim why <id> [--issuer <issuer> [--through YYYYQn] | --synthetic]",
                "claim trace <id> [--issuer <issuer> [--through YYYYQn] | --synthetic]",
                claim_inspection::HISTORICAL_TRACE_USAGE,
                "robot-docs",
                robot::USAGE,
            ].map(|verb| format!("\"{}\"", escape_json(verb))).join(",");
            let reliance_verbs = reliance::VERBS_JSON;
            let reliance_docs = reliance::ROBOT_DOCS_JSON;
            let reserve_lint_docs = lint_reserve::ROBOT_DOCS_JSON;
            let track_record_modes = concat!(
                "{\"mode\":\"retrospective_descriptive\",\"schema\":\"fmine.guidance.track-record.v1\",",
                "\"input\":\"Hash-verified registered workbooks and agreed document transcriptions\",",
                "\"outcome_selector\":\"Original annual releases and comparative-only populations remain separate\",",
                "\"capital_expenditure\":{\"unit\":\"usd_m\",\"ownership\":\"100% or attributable:n/d, followed by the required definition suffix\",\"definitions\":{\"capex_usd_m\":\";capex=issuer-reported-total\",\"capex_sustaining_usd_m\":\";capex=issuer-reported-minesite-sustaining\",\"capex_projects_usd_m\":\";capex=issuer-reported-projects\"},\"scope\":\"Direct annual reported rows in all three modes; no component reconstruction, FX, ownership, cash/accrual or lease bridge\"},",
                "\"price_sensitivity\":\"Paired AISC sensitivity on complete declared quarterly evidence, exact proportionality and current-period compatibility; --price-subject explicitly selects a commodity-price proxy\",",
                "\"as_of\":{\"mode\":\"descriptive_source_comparison\",\"schema\":\"fmine.guidance.track-record.as-of.v1\",",
                "\"cut\":\"Explicit --as-of YYYY-MM-DD; no inferred wall clock; exclusive with --through\",",
                "\"price_sensitivity\":\"Separate paired price sensitivities for first-published and latest registered outcomes; prices and completed quarterly history are bounded by the evidence cut\",",
                "\"population\":\"Earliest registered agreed guidance per subject, metric, fiscal year and ownership basis; revisions remain visible\",",
                "\"outcomes\":\"First-published and latest registered assessments retain missing members\"},",
                "\"cohort_as_of\":{\"mode\":\"publication_cohorts\",\"schema\":\"fmine.guidance.track_record.v1\",",
                "\"cut\":\"Explicit --cohort-as-of YYYY-MM-DD; optional --through bounds releases; exclusive with --as-of and --price-subject\",",
                "\"population\":\"Each guidance publication has a separate metric/year cohort through the shared Claim-checked source binder\",",
                "\"outcomes\":\"Original annual outcomes only; later comparatives remain separate\",",
                "\"missing\":\"Every admitted guidance member remains in its denominator\"},",
                "\"scope\":\"Registered transcription population; no completeness, historical forecast registration, ranking or calibration verdict\"}"
            );
            let mut payload = format!(
                "{{\"binary\":\"fmine\",\"envelope\":\"FMT-ENV-1\",\"envelope_fields\":{ENVELOPE_FIELDS},\"verbs\":[{verbs},{reliance_verbs}],\"issuers\":[{}],\"issuer_registry\":\"registries/sources/<issuer>.toml\",\"exit_codes\":{{\"0\":\"ok; lint verdicts and track-record misses are data\",\"2\":\"usage error (unknown verb, flag, issuer or selection); the envelope still prints\"}},\"claim_inspection\":{{\"lookup\":\"Exact canonical IDs from the synthetic run or hash-verified registered sources; explicit selectors bind the ledger snapshot and claims digest\",\"why\":\"Recorded evidence, interpretation, computed color and Claim admission guards; absent assessments remain absent\",\"trace\":\"Available source anchors and registered provenance; unresolved parents are explicit\"}},\"lint\":{{\"mode\":\"cited equality by default; --discover searches uncited equalities\",\"link\":\"[printed number and unit](fmine:clm_ID)\",\"predicate\":\"One explicit subject, reporting period, ownership basis, supported metric, unit and equality per sentence or line; other prose is unchecked\",\"discovery\":\"All semantic candidates remain visible; multiple matches stay ambiguous and the amount never selects a vintage\",\"scope\":\"Selected registered source snapshot; optional --as-of adds a separate dated public-record assessment with citations and explicit unknown publication dates; no disclosure permission\"}},\"forecast_assessment\":{{\"mode\":\"read_only_replay\",\"input\":\"Ordered forecast, cohort, outcome and assessment TOML rows\",\"default_selector\":\"first-published\",\"provenance\":{{\"schema\":\"fmine.forecast-provenance.v1\",\"tables\":[\"node\",\"anchor\",\"binding\"],\"cut\":\"Each frozen forecast registered_at, not the assessment date\",\"coverage\":\"Every cohort member, including unresolved outcomes\",\"without_bundle\":\"not_checked\",\"generator_replay\":\"not_performed\",\"example\":\"tests/forecasts/provenance_synthetic.toml\"}},\"times_and_citations\":\"Supplied records, not external time proof or independently verified sources\"}},\"reliance\":{reliance_docs},\"reserve_replacement_lint\":{reserve_lint_docs},\"track_record\":{track_record_modes},\"refusals\":[{}]}}",
                issuers.join(","),
                refusals.join(",")
            );
            payload.pop();
            payload.push_str(",\"decision\":");
            payload.push_str(decision::ROBOT_DOCS_JSON);
            payload.push_str(",\"production_decision\":");
            payload.push_str(decision::production::ROBOT_DOCS_JSON);
            payload.push_str(",\"investment_decision\":");
            payload.push_str(investment::ROBOT_DOCS_JSON);
            payload.push_str(",\"decision_journal\":");
            payload.push_str(decision_journal::ROBOT_DOCS_JSON);
            payload.push_str(",\"recovery_bounds\":");
            payload.push_str(fmine_decide::bounds::model::ROBOT_DOCS_JSON);
            payload.push_str(",\"forecast_candidate\":");
            payload.push_str(forecast_candidate::ROBOT_DOCS_JSON);
            payload.push_str(",\"forecast_record_check\":");
            payload.push_str(forecast_preflight::ROBOT_DOCS_JSON);
            payload.push_str(concat!(
                ",\"table_checks\":{\"schema\":\"fmine.table-check.v1\",",
                "\"workbooks\":\"Existing assurance identities, source citations and ledger certificate\",",
                "\"definitions\":\"fmine.table-identities.v1; explicit document, member periods and signs, construction per family and convention per document\",",
                "\"pdf_inputs\":\"Every declared document must match its registered bytes; each operand needs agreeing independent reader roles\",",
                "\"findings\":\"Joint exact feasibility, checked conflict certificates, correction sets and implied ranges; no selected correction\",",
                "\"cost_bridge\":\"Explicit --cost-bridge before_id,after_id compares independently cited USD costs and sold metal under identical declared subject, ownership and definition; exact aggregate cost/sales effects and separate printed-rate gaps, no causal attribution\",",
                "\"exit\":\"Infeasible identities are findings with exit zero; unreadable or altered bytes and reader disagreements retain typed refusals\"},",
                "\"reliance_explicit\":{\"clock\":\"Caller-supplied --now UTC and --uncertainty-ns; no host clock inference\",",
                "\"trust\":\"Independent final head required for current reuse; historical --as-of never authorizes reuse\",",
                "\"identity\":\"assure issue binds the build-time revision, dirty marker and BLAKE3 of the running Linux executable\",",
                "\"compatibility\":\"Shares the report metadata and journal with reliance issue; grammars cannot be mixed\",",
                "\"recall\":\"Known issuances and generic roles only; retrieval registers no new recipient and sends no messages\"}}"
            ));
            payload.pop();
            payload.push_str(",\"assurance_replay\":");
            payload.push_str(assure_replay::ROBOT_DOCS_JSON);
            payload.push_str(",\"assurance_tables\":");
            payload.push_str(assure_tables::ROBOT_DOCS_JSON);
            payload.push_str(",\"assurance_html\":");
            payload.push_str(assure_html::ROBOT_DOCS_JSON);
            payload.push_str(",\"citation_check\":");
            payload.push_str(citation_check::ROBOT_DOCS_JSON);
            payload.push_str(",\"reserve_replacement\":");
            payload.push_str(reserve::ROBOT_DOCS_JSON);
            payload.push_str(",\"cost_worksheet\":");
            payload.push_str(cost::ROBOT_DOCS_JSON);
            payload.push_str(",\"stock_valuation\":");
            payload.push_str(stock_value::ROBOT_DOCS_JSON);
            payload.push_str(",\"copper_cost_waterfall\":");
            payload.push_str(waterfall::worksheets::ROBOT_DOCS_JSON);
            payload.push_str(",\"guidance_clusters\":");
            payload.push_str(track_record_clusters::ROBOT_DOCS_JSON);
            payload.push_str(",\"production_geo\":");
            payload.push_str(geo::ROBOT_DOCS_JSON);
            payload.push_str(",\"capital_return\":");
            payload.push_str(capital_return::ROBOT_DOCS_JSON);
            payload.push_str(",\"plan_pit\":");
            payload.push_str(pit::ROBOT_DOCS_JSON);
            payload.push_str(",\"plan_cutoff\":");
            payload.push_str(lane_cutoff::ROBOT_DOCS_JSON);
            payload.push_str(",\"plan_blend\":");
            payload.push_str(route_blend::ROBOT_DOCS_JSON);
            payload.push_str(",\"plan_schedule\":");
            payload.push_str(schedule::ROBOT_DOCS_JSON);
            payload.push_str(",\"strata_update\":");
            payload.push_str(strata::update::ROBOT_DOCS_JSON);
            payload.push_str(",\"plan_compliance\":");
            payload.push_str(schedule::compliance::ROBOT_DOCS_JSON);
            payload.push_str(",\"plan_execution\":");
            payload.push_str(schedule::execution::ROBOT_DOCS_JSON);
            payload.push_str(",\"plan_schedule_omf\":");
            payload.push_str(fmine_io::omf::scheduling::ROBOT_DOCS_JSON);
            payload.push_str(",\"plan_shells\":");
            payload.push_str(fmine_io::omf::shells_report::ROBOT_DOCS_JSON);
            payload.push_str(",\"plan_design\":");
            payload.push_str(fmine_io::omf::design_report::ROBOT_DOCS_JSON);
            payload.push_str(",\"plant_inventory\":");
            payload.push_str(plant::ROBOT_DOCS_JSON);
            payload.push_str(",\"plant_raw_balance\":");
            payload.push_str(plant::RAW_BALANCE_DOCS_JSON);
            payload.push_str(",\"plant_material\":");
            payload.push_str(plant::PROJECT_DOCS_JSON);
            payload.push_str(",\"plant_transfer\":");
            payload.push_str(plant::TRANSFER_DOCS_JSON);
            payload.push_str(",\"plant_flowsheet\":");
            payload.push_str(plant::NETWORK_DOCS_JSON);
            payload.push_str(",\"plant_inference\":");
            payload.push_str(plant::INFERENCE_DOCS_JSON);
            payload.push_str(",\"plant_recovery\":");
            payload.push_str(plant::RECOVERY_DOCS_JSON);
            payload.push_str(",\"plant_coverage\":");
            payload.push_str(plant::COVERAGE_DOCS_JSON);
            payload.push_str(",\"coverage_bounds\":");
            payload.push_str(decision::coverage::ROBOT_DOCS_JSON);
            payload.push_str(",\"scheme_exposure\":");
            payload.push_str(decision::scheme::ROBOT_DOCS_JSON);
            payload.push_str(",\"plant_recovery_audit\":");
            payload.push_str(plant::CALIBRATION_DOCS_JSON);
            payload.push_str(",\"plant_sampler_audit\":");
            payload.push_str(plant::SAMPLER_DOCS_JSON);
            payload.push_str(",\"plant_rtd\":");
            payload.push_str(plant::RTD_DOCS_JSON);
            payload.push_str(",\"plant_rtd_inverse\":");
            payload.push_str(plant::RTD_INVERSE_DOCS_JSON);
            payload.push_str(",\"plant_grinding\":");
            payload.push_str(plant::GRINDING_DOCS_JSON);
            payload.push_str(",\"plant_production\":");
            payload.push_str(plant::PRODUCTION_DOCS_JSON);
            payload.push_str(",\"plant_forecast_registration\":");
            payload.push_str(forecast::plant::ROBOT_DOCS_JSON);
            payload.push_str(",\"plant_change\":");
            payload.push_str(forecast::plant::CHANGE_DOCS_JSON);
            payload.push_str(",\"plant_trajectory\":");
            payload.push_str(plant::TRAJECTORY_DOCS_JSON);
            payload.push_str(",\"plant_met_import\":");
            payload.push_str(plant::MET_IMPORT_DOCS_JSON);
            payload.push_str(",\"html_claims\":");
            payload.push_str(html::ROBOT_DOCS_JSON);
            payload.push_str(",\"forecast_distributions\":");
            payload.push_str(forecast::DISTRIBUTIONS_JSON);
            payload.push_str(",\"forecast_coverage_monitor\":");
            payload.push_str(forecast::COVERAGE_MONITOR_JSON);
            payload.push_str(",\"forecast_gold\":");
            payload.push_str(forecast::gold::ROBOT_DOCS_JSON);
            payload.push_str(",\"forecast_spatial_monitor\":");
            payload.push_str(spatial::ROBOT_DOCS_JSON);
            payload.push_str(",\"drill_desurvey\":");
            payload.push_str(drill::ROBOT_DOCS_JSON);
            payload.push_str(",\"drill_composite\":");
            payload.push_str(drill::COMPOSITE_ROBOT_DOCS_JSON);
            payload.push_str(",\"drill_qaqc\":");
            payload.push_str(drill_qaqc::ROBOT_DOCS_JSON);
            payload.push_str(",\"drill_blanks\":");
            payload.push_str(drill_quality::BLANKS_DOCS);
            payload.push_str(",\"drill_duplicates\":");
            payload.push_str(drill_quality::DUPLICATES_DOCS);
            payload.push_str(",\"drill_umpire\":");
            payload.push_str(drill_umpire::ROBOT_DOCS_JSON);
            payload.push_str(",\"drill_monitor\":");
            payload.push_str(drill_monitor::ROBOT_DOCS_JSON);
            payload.push_str(",\"drill_censored\":");
            payload.push_str(drill_censored::ROBOT_DOCS_JSON);
            payload.push_str(",\"drill_verify_index\":");
            payload.push_str(drill_verify_index::ROBOT_DOCS_JSON);
            payload.push_str(",\"recon\":");
            payload.push_str(recon::ROBOT_DOCS_JSON);
            payload.push_str(",\"recon_hindcast\":");
            payload.push_str(recon::hindcast::ROBOT_DOCS_JSON);
            payload.push_str(",\"forecast_cusum_monitor\":");
            payload.push_str(forecast::CUSUM_MONITOR_JSON);
            payload.push_str(",\"forecast_event_log\":");
            payload.push_str(forecast::EVENT_LOG_JSON);
            payload.push_str(",\"forecast_metadata\":");
            payload.push_str(forecast::METADATA_JSON);
            payload.push_str(",\"forecast_diagnostics\":");
            payload.push_str(forecast::DIAGNOSTICS_JSON);
            payload.push_str(",\"forecast_comparison\":");
            payload.push_str(forecast::comparison::ROBOT_DOCS_JSON);
            payload.push_str(",\"forecast_correction\":");
            payload.push_str(forecast::CORRECTION_JSON);
            payload.push_str(",\"forecast_correction_registration\":");
            payload.push_str(forecast::CORRECTION_REGISTRATION_JSON);
            payload.push_str(",\"forecast_investigations\":");
            payload.push_str(forecast::INVESTIGATION_JSON);
            payload.push_str(",\"forecast_plant_verification\":");
            payload.push_str(forecast::plant::VERIFICATION_DOCS_JSON);
            payload.push_str(",\"forecast_plant_outcome\":");
            payload.push_str(forecast::plant::OUTCOME_DOCS_JSON);
            payload.push_str(",\"peer_comparison\":");
            payload.push_str(compare::ROBOT_DOCS_JSON);
            payload.push_str(",\"capital_program\":");
            payload.push_str(capital::ROBOT_DOCS_JSON);
            payload.push_str(",\"capital_hindcast\":");
            payload.push_str(capital::hindcast::ROBOT_DOCS_JSON);
            payload.push_str(",\"doctor\":");
            payload.push_str(doctor::ROBOT_DOCS_JSON);
            payload.push_str(",\"triage\":");
            payload.push_str(triage::ROBOT_DOCS_JSON);
            payload.push_str(",\"robot_schema\":");
            payload.push_str(robot::ROBOT_DOCS_JSON);
            payload.push_str(",\"verb_catalog\":[");
            for (idx, spec) in verb_catalog::VERB_CATALOG.iter().enumerate() {
                if idx > 0 {
                    payload.push(',');
                }
                payload.push_str(&format!(
                    "{{\"path\":\"{}\",\"subsystem\":\"{}\",\"mutates_authority\":{},\"description\":\"{}\"}}",
                    escape_json(spec.path),
                    escape_json(spec.subsystem),
                    spec.mutates_authority,
                    escape_json(spec.description),
                ));
            }
            payload.push(']');
            payload.push_str(",\"repair\":");
            payload.push_str(repair::ROBOT_DOCS_JSON);
            payload.push_str(concat!(
                ",\"html_lint\":{\"selection\":\"Explicit --html-definitions selects only mapped registered HTML Claims\",",
                "\"equality\":\"Exact existing equality, precision, vintage and ambiguity checks; printed credit treatment is not inferred\",",
                "\"period_arithmetic\":\"Exact production/sales cumulative differences and quarter sums; conditional gold AISC/cost-of-sales quarterly rates require four unique cumulative rate/sales operands in one filing, matching ownership and strictly positive incremental sales. Shared-variable rounding bounds retain signed rates, source Claims and explicit cost-definition assumptions; no rate subtraction or credit treatment is inferred\",",
                "\"cumulative_rates\":\"H1, 9M and FY use each quarter's gold or copper cost rate and sold-metal quantity in one filing. Optional --quarterly-releases requires each pair in a single document whose registered release matches its printed quarter, with publication on or after quarter end. Competing eligible documents remain ambiguous.\",",
                "\"publication\":\"Optional --as-of filters future source bytes before reads; registered dates are reported separately from equality\",",
                "\"mapping_history\":\"Current mapping and registry bytes are bound; historical mapping availability is not established\"}"
            ));
            payload.push('}');
            Envelope::ok(
                "robot-docs",
                payload,
                vec![NextAction::new("fmine doctor", DOCTOR_WHY)],
            )
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClaimView {
    Show,
    Why,
    Trace,
}

impl ClaimView {
    const fn verb(self) -> &'static str {
        match self {
            Self::Show => "claim show",
            Self::Why => "claim why",
            Self::Trace => "claim trace",
        }
    }
}

fn claim_actions(id: &str, view: ClaimView, selector: &str) -> Vec<NextAction> {
    let mut actions = Vec::new();
    for (next, why) in [
        (
            ClaimView::Show,
            "the canonical value, semantic key and source citation",
        ),
        (
            ClaimView::Why,
            "the recorded evidence and Claim admission guards",
        ),
        (
            ClaimView::Trace,
            "the source anchors and available provenance",
        ),
    ] {
        if next != view {
            actions.push(NextAction::new(
                format!("fmine {} {id} {selector}", next.verb()),
                why,
            ));
        }
    }
    actions.push(NextAction::new(
        format!("fmine assure public {selector}"),
        "the verified source snapshot containing these public Claims",
    ));
    actions
}

/// DESIGN (BD-332, BD-115): all three views resolve the same canonical Claim. Synthetic IDs must match an
/// existing fixture Claim exactly; registered public IDs still require verified source bytes. Mine Stats
/// uses its direct reader and AISC the existing assurance projection, without a parallel Claim store.
fn inspect_public_claim(id: &str, root: &Path, view: ClaimView) -> Envelope {
    let verb = view.verb();
    let actions = || vec![NextAction::new("fmine doctor", DOCTOR_WHY)];
    let found = |cell: &fmine_public::key::KeyedCell,
                 profile: &fmine_public::sources::IssuerProfile,
                 built_in: bool| {
        let payload = match view {
            ClaimView::Show => cell.to_json(),
            ClaimView::Why => fmine_public::key::inspect::why_json(cell),
            ClaimView::Trace => fmine_public::key::inspect::trace_json(cell, profile),
        };
        let selector = if built_in {
            "--synthetic".into()
        } else {
            format!("--issuer {}", profile.issuer)
        };
        Envelope::ok(verb, payload, claim_actions(id, view, &selector))
    };
    if !id.starts_with("clm_") || id.parse::<fmine_core::id::ObjectId>().is_err() {
        return Envelope::refused(
            verb,
            Refusal::new(
                RefusalCode::NoClaimInDomain201,
                format!("invalid public claim id '{id}'"),
            ),
            actions(),
        );
    }
    if let Ok(report) = synthetic::demo_assurance()
        && let Some(cell) = report
            .public_claims
            .cells
            .values()
            .find(|cell| cell.claim.claim_id.to_string() == id)
    {
        return found(cell, &synthetic::demo_profile(), true);
    }
    let mut input_errors = Vec::new();
    let mut source_failure = None;
    for issuer in registered_issuers(root) {
        let profile = match load_issuer_profile(root, &issuer) {
            Ok(profile) => profile,
            Err(refusal) => {
                if source_failure.is_none() {
                    source_failure = Some(refusal);
                }
                continue;
            }
        };
        let claims = fmine_public::key::mine_stats::load_claims(&profile, root);
        match claims {
            Ok(claims) => {
                if let Some(c) = claims
                    .claims
                    .iter()
                    .find(|c| c.claim.claim_id.to_string() == id)
                {
                    return found(c, &profile, false);
                }
                input_errors.extend(
                    claims
                        .refusals
                        .into_iter()
                        .map(|r| format!("{}: {}", r.locator, r.reason)),
                );
                match run_public_assurance(&profile, root) {
                    Ok(mut report) => {
                        if let Some(c) = report
                            .public_claims
                            .cells
                            .values()
                            .find(|c| c.claim.claim_id.to_string() == id)
                        {
                            return found(c, &profile, false);
                        }
                        let selector = format!("--issuer {issuer}");
                        match claim_inspection::reserve_claim(
                            &mut report,
                            &profile,
                            root,
                            id,
                            view,
                            &selector,
                        ) {
                            Ok(Some(envelope)) => return envelope,
                            Err(refusal) if source_failure.is_none() => {
                                source_failure = Some(refusal)
                            }
                            _ => {}
                        }
                    }
                    Err(refusal) if source_failure.is_none() => source_failure = Some(refusal),
                    Err(_) => {}
                }
            }
            Err(refusal) => {
                if source_failure.is_none() {
                    source_failure = Some(refusal);
                }
            }
        }
    }
    if let Some(refusal) = source_failure {
        return Envelope::refused(verb, refusal, actions());
    }
    let detail = if input_errors.is_empty() {
        String::new()
    } else {
        format!("; unreadable claim inputs: {}", input_errors.join("; "))
    };
    Envelope::refused(
        verb,
        Refusal::new(
            RefusalCode::NoClaimInDomain201,
            format!("public claim '{id}' is absent from the registered public sources{detail}"),
        ),
        actions(),
    )
}

fn json_string(s: &str) -> String {
    format!("\"{}\"", escape_json(s))
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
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

include!("../../xtask/testdata/cli_routing_unit_tests.rs");
