//! Determinism: BitwisePortable
//! Synthetic JV mirror generator, sealed truth, and power study (`BD-346.S6`, `bd-xzvb.6`).
//!
//! Generates paired partner disclosures over one latent 100%-basis physical/cost series with
//! distinct ownership shares, rounding steps, rounding conventions, fiscal-calendar offset, and
//! signed cost-bridge layers. Sealed truth is isolated inside [`SealedTruth`]; the mirror checker
//! receives only rounded `Claim`s ([`JvCheckerInput`]). All outputs are explicitly synthetic
//! (`INV-006`) and never gate-eligible for real-filing claims.

use std::collections::BTreeMap;

use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::anchor::SourceAnchor;
use fmine_core::det::sqrt;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_core::{Digest32, Encoder, blake3_hash};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState};
use fmine_metrics::guidance::{Ownership, Period};
use fmine_metrics::mirror::cost::{
    self as mirror_cost, CostDefinition, CostLayer, CostMetric, CostReading, CostReport, CostValue,
    DefinitionField,
};
use fmine_metrics::mirror::{
    self, MirrorMetric, MirrorQuantity, MirrorReading, MirrorReport, MirrorVerdict, Perimeter,
    READING_METRIC,
};
use fmine_numerics::exact_feas::discover::{Factor, share_interval};
use fmine_numerics::exact_feas::generator::round;
use fmine_numerics::exact_feas::{Bound, Convention, End, Interval, Rat};
use fmine_time::CivilDate;

use crate::GenError;
use crate::seal::{SealKey, SealedTruth};

/// Explicit synthetic label for every JV mirror power-study artifact (`INV-006`).
pub const SYNTHETIC_JV_MIRROR_LABEL: &str = "SYNTHETIC_JV_MIRROR_POWER_STUDY_NOT_REAL_FILINGS";

fn cfg_err(field: &'static str, detail: &str) -> GenError {
    GenError::InvalidConfig {
        field,
        detail: detail.into(),
    }
}

fn valid_reporter_key(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Injected misreport on one reporter in one period, measured in integer multiples of that
/// reporter's rounding step `steps[reporter]` (so `size = 1` equals `1 koz` when `step = 1 koz`,
/// and `0.1 Moz` when `step = 0.1 Moz`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JvMisreport {
    /// `0` for reporter A, `1` for reporter B.
    pub reporter: usize,
    /// Period index in `0..periods`.
    pub period_index: usize,
    /// Signed integer shift in multiples of `steps[reporter]`.
    pub size: i128,
}

/// Configuration for generating a synthetic two-partner JV world (`BD-346.S6`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JvWorldConfig {
    pub asset: String,
    pub reporters: [String; 2],
    pub shares: [Rat; 2],
    pub steps: [Rat; 2],
    pub conventions: [Convention; 2],
    pub periods: usize,
    pub start_year: u16,
    /// Fiscal-period month offset (`0..12`) between reporter 1 and reporter 0 (`0` = aligned CY).
    pub calendar_offset_months: u8,
    /// True 100%-basis cost-bridge gap (USD millions) separating reporter 1's `ga=excluded` total
    /// from reporter 0's `ga=included` total when testing S5 cost-layer recovery.
    pub cost_layer_gap_100pct: Rat,
    pub misreport: Option<JvMisreport>,
}

impl JvWorldConfig {
    /// NGM-shaped synthetic world (`61.5%` / `38.5%`, `1 koz` step, `HalfUp` vs `HalfEven`).
    #[must_use]
    pub fn synthetic_ngm(periods: usize, misreport: Option<JvMisreport>) -> Self {
        Self {
            asset: "SYNTH-NGM".into(),
            reporters: ["partner_a".into(), "partner_b".into()],
            shares: [
                Rat::new(615, 1_000).unwrap_or(Rat::from_integer(1)),
                Rat::new(385, 1_000).unwrap_or(Rat::from_integer(1)),
            ],
            steps: [Rat::from_integer(1), Rat::from_integer(1)],
            conventions: [Convention::HalfUp, Convention::HalfEven],
            periods,
            start_year: 2025,
            calendar_offset_months: 0,
            cost_layer_gap_100pct: Rat::from_integer(48),
            misreport,
        }
    }

    /// Pueblo-Viejo-shaped synthetic world (`60%` / `40%`, `1 koz` step).
    #[must_use]
    pub fn synthetic_pv(periods: usize, misreport: Option<JvMisreport>) -> Self {
        Self {
            asset: "SYNTH-PV".into(),
            reporters: ["partner_a".into(), "partner_b".into()],
            shares: [
                Rat::new(60, 100).unwrap_or(Rat::from_integer(1)),
                Rat::new(40, 100).unwrap_or(Rat::from_integer(1)),
            ],
            steps: [Rat::from_integer(1), Rat::from_integer(1)],
            conventions: [Convention::HalfUp, Convention::HalfDown],
            periods,
            start_year: 2025,
            calendar_offset_months: 0,
            cost_layer_gap_100pct: Rat::from_integer(30),
            misreport,
        }
    }

    fn validate(&self) -> Result<(), GenError> {
        let one = Rat::from_integer(1);
        let max_gap = Rat::from_integer(1_500);
        let min_gap = Rat::from_integer(-1_500);
        if self.asset.trim().is_empty() || self.asset != self.asset.trim() {
            return Err(cfg_err("asset", "asset must be trimmed and non-empty"));
        }
        if self.periods == 0 || self.periods > 64 {
            return Err(cfg_err("periods", "periods must be in 1..=64"));
        }
        if self.start_year == 0 || usize::from(self.start_year) + self.periods > 9_999 {
            return Err(cfg_err("start_year", "year range must stay in 1..=9998"));
        }
        if self.calendar_offset_months >= 12 {
            return Err(cfg_err(
                "calendar_offset_months",
                "calendar_offset_months must be in 0..=11",
            ));
        }
        if !valid_reporter_key(&self.reporters[0])
            || !valid_reporter_key(&self.reporters[1])
            || self.reporters[0] == self.reporters[1]
        {
            return Err(cfg_err(
                "reporters",
                "reporters must be two distinct canonical lowercase keys",
            ));
        }
        if self
            .cost_layer_gap_100pct
            .checked_cmp(max_gap)
            .is_ok_and(|o| o.is_gt())
            || self
                .cost_layer_gap_100pct
                .checked_cmp(min_gap)
                .is_ok_and(|o| o.is_lt())
        {
            return Err(cfg_err(
                "cost_layer_gap_100pct",
                "cost_layer_gap_100pct must lie in [-1500, 1500] USD_m",
            ));
        }
        for i in 0..2 {
            if self.shares[i].signum() <= 0
                || self.shares[i].checked_cmp(one).is_ok_and(|o| o.is_gt())
            {
                return Err(cfg_err("shares", "each ownership share must lie in (0, 1]"));
            }
            if self.steps[i].signum() <= 0 {
                return Err(cfg_err(
                    "steps",
                    "each rounding step must be strictly positive",
                ));
            }
            if matches!(
                self.conventions[i],
                Convention::Closed | Convention::Truncate
            ) {
                return Err(cfg_err(
                    "conventions",
                    "use HalfUp, HalfDown, or HalfEven for symmetric half-step rounding",
                ));
            }
        }
        if let Some(m) = self.misreport
            && (m.reporter >= 2 || m.period_index >= self.periods)
        {
            return Err(cfg_err(
                "misreport",
                "misreport reporter must be 0 or 1 and period_index < periods",
            ));
        }
        Ok(())
    }
}

/// Sealed latent truth of a generated JV world — never passed to `mirror::compare`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JvWorldTruth {
    pub seed: RngKey,
    pub true_100pct_production: Vec<Rat>,
    pub true_100pct_cost_usd_m: Vec<Rat>,
    pub true_cost_layer_100pct: Vec<Rat>,
    pub shares: [Rat; 2],
    pub steps: [Rat; 2],
    pub conventions: [Convention; 2],
    pub calendar_offset_months: u8,
    pub misreport: Option<JvMisreport>,
}

impl JvWorldTruth {
    /// Deterministic canonical serialization used for `SealedTruth` commitment hashing.
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut enc = Encoder::new_frame(*b"JVWT", 1);
        enc.put_u64(self.seed.seed_root);
        enc.put_u32(self.seed.partition);
        enc.put_u32(self.seed.domain);
        enc.put_u32(self.seed.var_group);
        enc.put_u32(self.seed.realization);
        enc.put_u64(self.seed.brick);
        enc.put_u8(self.calendar_offset_months);
        for series in [
            &self.true_100pct_production,
            &self.true_100pct_cost_usd_m,
            &self.true_cost_layer_100pct,
        ] {
            enc.put_u64(series.len() as u64);
            for r in series {
                enc.put_i128(r.num());
                enc.put_i128(r.den());
            }
        }
        for i in 0..2 {
            enc.put_i128(self.shares[i].num());
            enc.put_i128(self.shares[i].den());
            enc.put_i128(self.steps[i].num());
            enc.put_i128(self.steps[i].den());
            encode_convention(&mut enc, self.conventions[i]);
        }
        if let Some(m) = self.misreport {
            enc.put_u8(1);
            enc.put_u64(m.reporter as u64);
            enc.put_u64(m.period_index as u64);
            enc.put_i128(m.size);
        } else {
            enc.put_u8(0);
        }
        enc.finish()
    }
}

/// One period's observable, checker-facing readings (strictly no ground-truth fields).
#[derive(Debug, Clone, PartialEq)]
pub struct JvPeriodObservations {
    pub period: Period,
    pub production_claims: [Claim<MirrorReading>; 2],
    pub printed_production: [Rat; 2],
    pub steps: [Rat; 2],
    pub cost_claims: Vec<Claim<CostReading>>,
}

/// Complete checker-visible input for a generated JV world; contains NO truth fields.
#[derive(Debug, Clone, PartialEq)]
pub struct JvCheckerInput {
    pub asset: String,
    pub world_digest: Digest32,
    pub periods: Vec<JvPeriodObservations>,
}

/// One point on the synthetic misreport power curve (`BD-346.S6` Criterion 4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JvPowerPoint {
    pub size: i128,
    pub replicates: usize,
    pub detected: usize,
    pub power: f64,
    pub mc_se: f64,
}

impl JvPowerPoint {
    /// Emits the required NDJSON log line (`{"event":"jv_power",...}`).
    #[must_use]
    pub fn to_ndjson(&self) -> String {
        format!(
            r#"{{"event":"jv_power","size":{},"replicates":{},"detected":{},"power":{:.6},"mc_se":{:.6}}}"#,
            self.size, self.replicates, self.detected, self.power, self.mc_se
        )
    }
}

/// Summary of the clean-pair zero-conflict campaign (`BD-346.S6` Criterion 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JvCleanSummary {
    pub pairs: usize,
    pub certified_conflicts: usize,
    pub seed_root: u64,
}

impl JvCleanSummary {
    /// Emits the required NDJSON log line (`{"event":"jv_clean_summary",...}`).
    #[must_use]
    pub fn to_ndjson(&self) -> String {
        format!(
            r#"{{"event":"jv_clean_summary","pairs":{},"certified_conflicts":{},"seed_root":{}}}"#,
            self.pairs, self.certified_conflicts, self.seed_root
        )
    }
}

/// Summary of parameter-interval coverage across replicates (`BD-346.S6` Criterion 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JvRecoverySummary {
    pub parameter: &'static str,
    pub covered: usize,
    pub replicates: usize,
}

impl JvRecoverySummary {
    /// Emits the required NDJSON log line (`{"event":"jv_recovery",...}`).
    #[must_use]
    pub fn to_ndjson(&self) -> String {
        format!(
            r#"{{"event":"jv_recovery","parameter":"{}","covered":{},"replicates":{}}}"#,
            self.parameter, self.covered, self.replicates
        )
    }
}

/// **INFERENCE** (BD-346.S6 Criterion 4): exact smallest integer misreport size `d` (in multiples
/// of `steps[reporter_idx]`) guaranteed to be detected by `mirror::compare` with `power = 1.0`
/// across all true 100%-basis values `x` and all symmetric half-step rounding conventions.
///
/// Derivation:
/// - Clean printed values satisfy `|p_r - s_r * x| <= h_r / 2` and `|p_o - s_o * x| <= h_o / 2`.
/// - Shifting `p_r` by `+d * h_r` (or `-d * h_r` by symmetry) places reporter `r`'s 100%-basis
///   closed half-step interval lower bound at `(p_r + d*h_r - h_r/2) / s_r >= x + (d - 1)*h_r/s_r`,
///   while reporter `o`'s upper bound is `(p_o + h_o/2) / s_o <= x + h_o/s_o`.
/// - The two closed 100%-basis intervals are strictly disjoint for every `x` iff
///   `(d - 1) * h_r / s_r > h_o / s_o`, equivalently `d > 1 + (s_r / s_o) * (h_o / h_r)`.
/// - Therefore the smallest guaranteed integer step count is
///   `d_guar = floor(1 + (s_r / s_o) * (h_o / h_r)) + 1`.
pub fn guaranteed_detection_size(
    shares: [Rat; 2],
    steps: [Rat; 2],
    reporter_idx: usize,
) -> Result<i128, GenError> {
    if reporter_idx >= 2 {
        return Err(cfg_err("reporter_idx", "reporter_idx must be 0 or 1"));
    }
    let other = 1 - reporter_idx;
    if shares[0].signum() <= 0
        || shares[1].signum() <= 0
        || steps[0].signum() <= 0
        || steps[1].signum() <= 0
    {
        return Err(cfg_err("shares/steps", "shares and steps must be positive"));
    }
    let share_ratio = shares[reporter_idx]
        .checked_div(shares[other])
        .map_err(|_| cfg_err("shares", "share ratio overflow"))?;
    let step_ratio = steps[other]
        .checked_div(steps[reporter_idx])
        .map_err(|_| cfg_err("steps", "step ratio overflow"))?;
    let slack_steps = Rat::from_integer(1)
        .checked_add(
            share_ratio
                .checked_mul(step_ratio)
                .map_err(|_| cfg_err("steps", "slack multiplication overflow"))?,
        )
        .map_err(|_| cfg_err("steps", "slack addition overflow"))?;
    let floor_slack = slack_steps.num().div_euclid(slack_steps.den());
    floor_slack
        .checked_add(1)
        .ok_or_else(|| cfg_err("guaranteed_size", "overflow computing guaranteed size"))
}

fn half_step_interval(printed: Rat, step: Rat) -> Result<Interval, GenError> {
    let half = step
        .checked_div(Rat::from_integer(2))
        .map_err(|_| cfg_err("step", "half-step overflow"))?;
    let lo = printed
        .checked_sub(half)
        .map_err(|_| cfg_err("printed", "interval lower bound overflow"))?;
    let hi = printed
        .checked_add(half)
        .map_err(|_| cfg_err("printed", "interval upper bound overflow"))?;
    Ok(Interval {
        lo,
        hi,
        lo_strict: false,
        hi_strict: false,
    })
}

fn synthetic_perimeter(asset: &str, year: u16) -> Result<Perimeter, GenError> {
    let y = i32::from(year);
    let valid_from = CivilDate::new(y, 1, 1).map_err(|_| cfg_err("start_year", "bad start"))?;
    let valid_through = CivilDate::new(y, 12, 31).map_err(|_| cfg_err("start_year", "bad end"))?;
    Ok(Perimeter {
        id: format!("{asset}-perimeter"),
        operations: vec![format!("{asset}-op-1"), format!("{asset}-op-2")],
        valid_from,
        valid_through,
    })
}

fn build_production_claim(
    asset: &str,
    reporter: &str,
    period: Period,
    perimeter: &Perimeter,
    ownership: Ownership,
    interval: Interval,
    anchor_tag: u8,
) -> Claim<MirrorReading> {
    let anchor = SourceAnchor::new(
        format!("synthetic/{reporter}/{asset}.pdf"),
        [anchor_tag; 32],
        format!("{asset}:{reporter}:p1:prod:{year}", year = period.year),
    );
    let reading = MirrorReading {
        reporter: reporter.to_string(),
        source: anchor.clone(),
        basis_source: None,
        perimeter: perimeter.clone(),
        quantity: MirrorQuantity {
            subject: asset.to_string(),
            period,
            ownership,
            kind: MirrorMetric::ProductionKoz,
            capex_basis: None,
            interval,
        },
    };
    let tag = reading.canonical_tag();
    Claim::new(
        READING_METRIC,
        reading,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::ExtensiveAdditive,
        EvidenceClass::Assumed,
        EpistemicStatus::KnownKnown,
        KnowledgeState::Known,
        Confidentiality::public(),
        Vec::new(),
        Vec::new(),
        vec![anchor],
    )
}

fn base_cost_definition(ga_treatment: &str) -> CostDefinition {
    CostDefinition {
        fields: BTreeMap::from([
            (DefinitionField::Metal, "gold".into()),
            (DefinitionField::Denominator, "sold".into()),
            (DefinitionField::Allocation, "by_product".into()),
            (DefinitionField::Credits, "separate_line".into()),
            (DefinitionField::Inventory, "included".into()),
            (DefinitionField::Ga, ga_treatment.into()),
            (DefinitionField::Reclamation, "operating_only".into()),
            (DefinitionField::Accounting, "as_reported".into()),
        ]),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_cost_claim(
    asset: &str,
    reporter: &str,
    period: Period,
    perimeter: &Perimeter,
    ownership: Ownership,
    definition: CostDefinition,
    printed_int_usd_m: Rat,
    layer: Option<CostLayer>,
    anchor_tag: u8,
) -> Result<Claim<CostReading>, GenError> {
    let kind_label = if layer.is_some() { "ga_layer" } else { "aisc" };
    let path = format!("synthetic/{reporter}/{asset}.pdf");
    let source = SourceAnchor::new(
        path.clone(),
        [anchor_tag; 32],
        format!("{asset}:{reporter}:p1:{kind_label}:{}", period.year),
    );
    let def_source = SourceAnchor::new(
        path,
        [anchor_tag; 32],
        format!("{asset}:{reporter}:p2:reconciliation:{}", period.year),
    );
    let step_cost = Rat::from_integer(1);
    let interval = half_step_interval(printed_int_usd_m, step_cost)?;
    let raw_token = if printed_int_usd_m.den() == 1 {
        format!("{}", printed_int_usd_m.num())
    } else {
        return Err(cfg_err(
            "cost",
            "printed cost token must be an integer USD_m for scale-0 token parity",
        ));
    };
    let reading = CostReading {
        reporter: reporter.to_string(),
        source: source.clone(),
        definition_source: def_source.clone(),
        ownership,
        value: CostValue {
            asset: asset.to_string(),
            period,
            metric: CostMetric::Aisc,
            perimeter: perimeter.clone(),
            definition,
            interval,
        },
        layer,
        basis: format!("synthetic:{kind_label}"),
        publication: format!("{}-02-15", period.year + 1),
        raw_token,
        readers: vec!["reader_a".into(), "reader_b".into()],
    };
    let tag = reading.canonical_tag();
    Ok(Claim::new(
        mirror_cost::SOURCE_METRIC,
        reading,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::ExtensiveAdditive,
        EvidenceClass::Assumed,
        EpistemicStatus::KnownKnown,
        KnowledgeState::Known,
        Confidentiality::public(),
        Vec::new(),
        Vec::new(),
        vec![source, def_source],
    ))
}

fn encode_convention(enc: &mut Encoder, conv: Convention) {
    let code = match conv {
        Convention::Closed => 0,
        Convention::HalfUp => 1,
        Convention::HalfDown => 2,
        Convention::HalfEven => 3,
        Convention::Truncate => 4,
    };
    enc.put_u8(code);
}

/// Generates a deterministic synthetic JV world with sealed truth (`BD-346.S6`, `INV-010`).
pub fn generate_jv_world(
    seed: RngKey,
    cfg: &JvWorldConfig,
    seal_key: &SealKey,
) -> Result<(JvCheckerInput, SealedTruth<JvWorldTruth>), GenError> {
    cfg.validate()?;
    let mut rng = PhiloxStream::new(seed);
    let mut true_prod = Vec::with_capacity(cfg.periods);
    let mut true_cost = Vec::with_capacity(cfg.periods);
    let mut true_layer = Vec::with_capacity(cfg.periods);
    let mut period_obs = Vec::with_capacity(cfg.periods);

    let mut enc = Encoder::new_frame(*b"JVWD", 1);
    enc.put_str(&cfg.asset);
    enc.put_u64(seed.seed_root);
    enc.put_u64(u64::from(seed.realization));
    enc.put_u64(cfg.periods as u64);
    enc.put_u8(cfg.calendar_offset_months);
    for i in 0..2 {
        enc.put_str(&cfg.reporters[i]);
        enc.put_i128(cfg.shares[i].num());
        enc.put_i128(cfg.shares[i].den());
        enc.put_i128(cfg.steps[i].num());
        enc.put_i128(cfg.steps[i].den());
        encode_convention(&mut enc, cfg.conventions[i]);
    }

    for p_idx in 0..cfg.periods {
        let year = cfg.start_year + u16::try_from(p_idx).unwrap_or(0);
        let period_0 = Period {
            year,
            first_month: 1,
            last_month: 12,
        };
        let period_1 = if cfg.calendar_offset_months == 0 {
            period_0
        } else {
            // Non-zero fiscal offset shifts reporter 1's reported calendar window; mirror::compare
            // refuses unaligned periods (FMINE-REF-102) rather than interpolating across calendars.
            Period {
                year,
                first_month: 1 + cfg.calendar_offset_months,
                last_month: 12,
            }
        };
        let perimeter = synthetic_perimeter(&cfg.asset, year)?;

        // Latent 100%-basis production in [1_500.000, 4_500.000] koz with sub-unit rational tail.
        let prod_milli = 1_500_000_i128 + i128::from(rng.next_u64() % 3_000_000);
        let x_prod = Rat::new(prod_milli, 1_000).map_err(|_| cfg_err("production", "overflow"))?;
        // Latent 100%-basis AISC spend in [2_000.00, 5_000.00] USD_m (on ga=included basis).
        let cost_centi = 200_000_i128 + i128::from(rng.next_u64() % 300_000);
        let x_cost = Rat::new(cost_centi, 100).map_err(|_| cfg_err("cost", "overflow"))?;
        // Latent 100%-basis G&A bridge layer around cfg.cost_layer_gap_100pct + [-10, +10] jitter.
        let jitter = Rat::new(i128::from(rng.next_u64() % 2_000) - 1_000, 100)
            .map_err(|_| cfg_err("cost_layer_gap_100pct", "jitter overflow"))?;
        let layer_100 = cfg
            .cost_layer_gap_100pct
            .checked_add(jitter)
            .map_err(|_| cfg_err("cost_layer_gap_100pct", "layer sum overflow"))?;

        true_prod.push(x_prod);
        true_cost.push(x_cost);
        true_layer.push(layer_100);

        let periods_pair = [period_0, period_1];
        let mut printed = [Rat::from_integer(0); 2];
        let mut prod_claims_vec = Vec::with_capacity(2);
        for r in 0..2 {
            let attr = x_prod
                .checked_mul(cfg.shares[r])
                .map_err(|_| cfg_err("shares", "attributable production overflow"))?;
            let mut p = round(attr, cfg.steps[r], cfg.conventions[r])
                .map_err(|_| cfg_err("conventions", "rounding failed"))?;
            if let Some(m) = cfg.misreport
                && m.reporter == r
                && m.period_index == p_idx
            {
                let shift = Rat::from_integer(m.size)
                    .checked_mul(cfg.steps[r])
                    .map_err(|_| cfg_err("misreport", "misreport shift overflow"))?;
                p = p
                    .checked_add(shift)
                    .map_err(|_| cfg_err("misreport", "shifted value overflow"))?;
            }
            printed[r] = p;
            let iv = half_step_interval(p, cfg.steps[r])?;
            let claim = build_production_claim(
                &cfg.asset,
                &cfg.reporters[r],
                periods_pair[r],
                &perimeter,
                Ownership::Attributable {
                    share: cfg.shares[r],
                },
                iv,
                (r as u8) + 1,
            );
            enc.put_str(&claim.claim_id.to_string());
            enc.put_i128(p.num());
            enc.put_i128(p.den());
            prod_claims_vec.push(claim);
        }

        // S5 cost-line bridge readings:
        // - Reporter 0 reports ga="included" plus a printed-zero adjustment layer to ga="included".
        // - Reporter 1 reports ga="excluded" (x_cost - layer_100) plus a signed adjustment layer
        //   (+layer_100 * share_1) to target ga="included".
        let step_cost = Rat::from_integer(1);
        let c0_attr = x_cost
            .checked_mul(cfg.shares[0])
            .map_err(|_| cfg_err("cost", "c0 overflow"))?;
        let c0_printed = round(c0_attr, step_cost, cfg.conventions[0])
            .map_err(|_| cfg_err("cost", "c0 rounding failed"))?;
        let c1_excl_100 = x_cost
            .checked_sub(layer_100)
            .map_err(|_| cfg_err("cost", "c1 excl overflow"))?;
        let c1_attr = c1_excl_100
            .checked_mul(cfg.shares[1])
            .map_err(|_| cfg_err("cost", "c1 overflow"))?;
        let c1_printed = round(c1_attr, step_cost, cfg.conventions[1])
            .map_err(|_| cfg_err("cost", "c1 rounding failed"))?;
        let l1_attr = layer_100
            .checked_mul(cfg.shares[1])
            .map_err(|_| cfg_err("cost_layer", "layer overflow"))?;
        let l1_printed = round(l1_attr, step_cost, cfg.conventions[1])
            .map_err(|_| cfg_err("cost_layer", "layer rounding failed"))?;

        let cost_claims = vec![
            build_cost_claim(
                &cfg.asset,
                &cfg.reporters[0],
                period_0,
                &perimeter,
                Ownership::Attributable {
                    share: cfg.shares[0],
                },
                base_cost_definition("included"),
                c0_printed,
                None,
                11,
            )?,
            build_cost_claim(
                &cfg.asset,
                &cfg.reporters[0],
                period_0,
                &perimeter,
                Ownership::Attributable {
                    share: cfg.shares[0],
                },
                base_cost_definition("included"),
                Rat::from_integer(0),
                Some(CostLayer {
                    field: DefinitionField::Ga,
                    target: "included".into(),
                }),
                11,
            )?,
            build_cost_claim(
                &cfg.asset,
                &cfg.reporters[1],
                period_1,
                &perimeter,
                Ownership::Attributable {
                    share: cfg.shares[1],
                },
                base_cost_definition("excluded"),
                c1_printed,
                None,
                12,
            )?,
            build_cost_claim(
                &cfg.asset,
                &cfg.reporters[1],
                period_1,
                &perimeter,
                Ownership::Attributable {
                    share: cfg.shares[1],
                },
                base_cost_definition("excluded"),
                l1_printed,
                Some(CostLayer {
                    field: DefinitionField::Ga,
                    target: "included".into(),
                }),
                12,
            )?,
        ];
        for c in &cost_claims {
            enc.put_str(&c.claim_id.to_string());
        }

        let mut iter = prod_claims_vec.into_iter();
        let (Some(c0), Some(c1)) = (iter.next(), iter.next()) else {
            return Err(cfg_err("reporters", "missing generated reporter claim"));
        };
        period_obs.push(JvPeriodObservations {
            period: period_0,
            production_claims: [c0, c1],
            printed_production: printed,
            steps: cfg.steps,
            cost_claims,
        });
    }

    let world_digest = blake3_hash(&enc.finish());
    let truth = JvWorldTruth {
        seed,
        true_100pct_production: true_prod,
        true_100pct_cost_usd_m: true_cost,
        true_cost_layer_100pct: true_layer,
        shares: cfg.shares,
        steps: cfg.steps,
        conventions: cfg.conventions,
        calendar_offset_months: cfg.calendar_offset_months,
        misreport: cfg.misreport,
    };
    let truth_bytes = truth.canonical_bytes();
    let sealed = SealedTruth::seal(&cfg.asset, seed.seed_root, &truth_bytes, seal_key, truth);
    Ok((
        JvCheckerInput {
            asset: cfg.asset.clone(),
            world_digest,
            periods: period_obs,
        },
        sealed,
    ))
}

/// Evaluates one period's production claims through `fmine-metrics::mirror::compare`.
pub fn check_period_production(obs: &JvPeriodObservations) -> Result<MirrorReport, GenError> {
    mirror::compare(&obs.production_claims).map_err(|e| GenError::InvalidPrediction {
        detail: format!("mirror::compare failed: {e}"),
    })
}

/// Evaluates one period's S5 cost-bridge claims through `fmine-metrics::mirror::cost::compare`.
pub fn check_period_cost_bridge(obs: &JvPeriodObservations) -> Result<CostReport, GenError> {
    mirror_cost::compare(&obs.cost_claims).map_err(|e| GenError::InvalidPrediction {
        detail: format!("mirror::cost::compare failed: {e}"),
    })
}

/// Recovers the exact implied share ratio `s_0 / s_1` from printed values via BD-340.S4 `share_interval`.
pub fn recover_implied_share_ratio(obs: &JvPeriodObservations) -> Result<Bound, GenError> {
    let f0 = Factor {
        printed: obs.printed_production[0],
        step: obs.steps[0],
    };
    let f1 = Factor {
        printed: obs.printed_production[1],
        step: obs.steps[1],
    };
    share_interval(Rat::from_integer(1), &[f0], &[f1], Convention::Closed).map_err(|e| {
        GenError::InvalidPrediction {
            detail: format!("share_interval refused: {e:?}"),
        }
    })
}

/// Checks whether a `Rat` lies inside a `Bound` (`lo..=hi`, respecting strict/unbounded endpoints).
#[must_use]
pub fn bound_contains(bound: Bound, value: Rat) -> bool {
    let check_lo = |end: Option<End>| match end {
        None => true,
        Some(e) => match value.checked_cmp(e.at) {
            Ok(std::cmp::Ordering::Greater) => true,
            Ok(std::cmp::Ordering::Equal) => !e.strict,
            _ => false,
        },
    };
    let check_hi = |end: Option<End>| match end {
        None => true,
        Some(e) => match value.checked_cmp(e.at) {
            Ok(std::cmp::Ordering::Less) => true,
            Ok(std::cmp::Ordering::Equal) => !e.strict,
            _ => false,
        },
    };
    check_lo(bound.lo) && check_hi(bound.hi)
}

/// Runs the Criterion-3 clean-pair sweep (`n_pairs` single-period worlds, zero misreports).
pub fn run_clean_jv_campaign(
    seed_root: u64,
    base_cfg: &JvWorldConfig,
    n_pairs: usize,
) -> Result<JvCleanSummary, GenError> {
    let mut cfg = base_cfg.clone();
    cfg.periods = 1;
    cfg.misreport = None;
    let key = SealKey::mint(seed_root, "jv-clean-campaign");
    let mut conflicts = 0_usize;
    for r in 0..n_pairs {
        let rk = RngKey {
            seed_root,
            partition: 1,
            domain: 346,
            var_group: 0,
            realization: u32::try_from(r)
                .map_err(|_| cfg_err("n_pairs", "replicate index exceeds u32"))?,
            brick: 0,
        };
        let (obs, _sealed) = generate_jv_world(rk, &cfg, &key)?;
        let report = check_period_production(&obs.periods[0])?;
        if matches!(report.verdict, MirrorVerdict::Conflict { .. }) {
            conflicts += 1;
        }
    }
    Ok(JvCleanSummary {
        pairs: n_pairs,
        certified_conflicts: conflicts,
        seed_root,
    })
}

/// Runs the Criterion-4 injected-misreport power curve over `sizes`, computing exact Monte Carlo SE
/// via `fmine_core::det::sqrt` (`BitwisePortable`).
pub fn run_misreport_power_study(
    seed_root: u64,
    base_cfg: &JvWorldConfig,
    reporter_idx: usize,
    sizes: &[i128],
    replicates_per_size: usize,
) -> Result<Vec<JvPowerPoint>, GenError> {
    if replicates_per_size == 0 {
        return Err(cfg_err("replicates_per_size", "must be >= 1"));
    }
    let key = SealKey::mint(seed_root ^ 0x5057_0000, "jv-power-study");
    let mut table = Vec::with_capacity(sizes.len());
    for (s_idx, &size) in sizes.iter().enumerate() {
        let mut cfg = base_cfg.clone();
        cfg.periods = 1;
        cfg.misreport = if size == 0 {
            None
        } else {
            Some(JvMisreport {
                reporter: reporter_idx,
                period_index: 0,
                size,
            })
        };
        let mut detected = 0_usize;
        for r in 0..replicates_per_size {
            let rk = RngKey {
                seed_root,
                partition: 2,
                domain: 346,
                var_group: u32::try_from(s_idx)
                    .map_err(|_| cfg_err("sizes", "size index exceeds u32"))?,
                realization: u32::try_from(r)
                    .map_err(|_| cfg_err("replicates_per_size", "replicate index exceeds u32"))?,
                brick: 0,
            };
            let (obs, _sealed) = generate_jv_world(rk, &cfg, &key)?;
            let report = check_period_production(&obs.periods[0])?;
            if matches!(report.verdict, MirrorVerdict::Conflict { .. }) {
                detected += 1;
            }
        }
        let n_f = replicates_per_size as f64;
        let p = (detected as f64) / n_f;
        let mc_se = sqrt((p * (1.0 - p)) / n_f);
        table.push(JvPowerPoint {
            size,
            replicates: replicates_per_size,
            detected,
            power: p,
            mc_se,
        });
    }
    Ok(table)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;

    #[test]
    fn test_clean_jv_pairs_zero_conflicts_10k() {
        let cfg = JvWorldConfig::synthetic_ngm(1, None);
        let summary = run_clean_jv_campaign(0xBD34_6001, &cfg, 10_000).expect("10k clean sweep");
        assert_eq!(summary.pairs, 10_000);
        assert_eq!(
            summary.certified_conflicts, 0,
            "Criterion 3: zero certified conflicts over 10^4 synthetic clean JV pairs"
        );
        let log = summary.to_ndjson();
        assert!(log.contains(r#""event":"jv_clean_summary""#));
        assert!(log.contains(r#""pairs":10000"#));
        assert!(log.contains(r#""certified_conflicts":0"#));
    }

    #[test]
    fn test_injected_misreport_power_curve() {
        let cfg = JvWorldConfig::synthetic_ngm(1, None);
        let sizes = [0, 1, 2, 3, 4, 5];
        let table =
            run_misreport_power_study(0xBD34_6002, &cfg, 0, &sizes, 250).expect("power study runs");
        assert_eq!(table.len(), sizes.len());
        assert_eq!(
            table[0].detected, 0,
            "size 0 (clean) has zero false positives"
        );
        assert!(
            table[1].power > 0.0 && table[1].power < 1.0,
            "size 1 koz lies strictly inside rounding slack: power={}",
            table[1].power
        );
        assert!(
            table[2].power >= table[1].power,
            "power is monotone non-decreasing across size 1 -> 2"
        );
        for row in &table {
            assert!(row.mc_se.is_finite() && row.mc_se >= 0.0);
            let line = row.to_ndjson();
            assert!(line.contains(r#""event":"jv_power""#));
            assert!(line.contains(r#""mc_se":"#));
        }
    }

    #[test]
    fn test_power_one_at_and_above_guaranteed_size() {
        // INFERENCE arithmetic check:
        // - NGM (61.5% / 38.5%, step 1/1):    1 + (615/385)*(1/1)   = 200/77 ≈ 2.597 -> d_guar = 3.
        // - PV  (60% / 40%,     step 1/1):    1 + (60/40)*(1/1)     = 5/2    = 2.500 -> d_guar = 3.
        // - Fractional equal steps (0.1/0.1): 1 + (60/40)*(0.1/0.1) = 5/2    = 2.500 -> d_guar = 3.
        // - Unequal steps (60/40, 1 vs 10):   1 + (60/40)*(10/1)    = 16             -> d_guar = 17.
        let ngm = JvWorldConfig::synthetic_ngm(1, None);
        let d_ngm = guaranteed_detection_size(ngm.shares, ngm.steps, 0).unwrap();
        assert_eq!(d_ngm, 3, "NGM floor(200/77) + 1 = 3 steps");

        let pv = JvWorldConfig::synthetic_pv(1, None);
        let d_pv = guaranteed_detection_size(pv.shares, pv.steps, 0).unwrap();
        assert_eq!(d_pv, 3, "PV floor(5/2) + 1 = 3 steps");

        let mut frac = JvWorldConfig::synthetic_pv(1, None);
        frac.steps = [Rat::new(1, 10).unwrap(), Rat::new(1, 10).unwrap()];
        let d_frac = guaranteed_detection_size(frac.shares, frac.steps, 0).unwrap();
        assert_eq!(
            d_frac, 3,
            "0.1/0.1 fractional steps also yield d_guar = 3 ticks"
        );

        let mut asym = JvWorldConfig::synthetic_pv(1, None);
        asym.steps = [Rat::from_integer(1), Rat::from_integer(10)];
        let d_asym = guaranteed_detection_size(asym.shares, asym.steps, 0).unwrap();
        assert_eq!(
            d_asym, 17,
            "60/40 with 1 vs 10 koz steps yields d_guar = 17"
        );

        for (label, cfg, d_guar) in [
            ("NGM", ngm, d_ngm),
            ("PV", pv, d_pv),
            ("PV-0.1", frac, d_frac),
            ("PV-1v10", asym, d_asym),
        ] {
            let sizes = [-d_guar, d_guar, d_guar + 1, d_guar + 3];
            let table = run_misreport_power_study(0xBD34_6003, &cfg, 0, &sizes, 150).unwrap();
            for row in table {
                assert_eq!(
                    row.detected,
                    row.replicates,
                    "{label}: power must be 1.0 at |size|={} >= d_guar={}",
                    row.size.abs(),
                    d_guar
                );
                assert!((row.power - 1.0).abs() < 1e-12);
                assert!((row.mc_se - 0.0).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn test_recovered_share_interval_contains_truth() {
        let cfg = JvWorldConfig::synthetic_ngm(1, None);
        let key = SealKey::mint(0xBD34_6004, "jv-share-recovery");
        let replicates = 200_usize;
        let mut covered = 0_usize;
        for r in 0..replicates {
            let rk = RngKey {
                seed_root: 0xBD34_6004,
                partition: 3,
                domain: 346,
                var_group: 0,
                realization: r as u32,
                brick: 0,
            };
            let (obs, sealed) = generate_jv_world(rk, &cfg, &key).unwrap();
            let bound = recover_implied_share_ratio(&obs.periods[0]).unwrap();
            let truth = sealed.open(&key).unwrap();
            let true_ratio = truth.shares[0].checked_div(truth.shares[1]).unwrap();
            if bound_contains(bound, true_ratio) {
                covered += 1;
            }
        }
        let rec = JvRecoverySummary {
            parameter: "share_ratio_s0_over_s1",
            covered,
            replicates,
        };
        assert_eq!(rec.covered, replicates);
        assert!(rec.to_ndjson().contains(r#""event":"jv_recovery""#));
    }

    #[test]
    fn test_recovered_layer_interval_contains_truth() {
        let cfg = JvWorldConfig::synthetic_ngm(1, None);
        let key = SealKey::mint(0xBD34_6005, "jv-layer-recovery");
        let replicates = 200_usize;
        let mut covered = 0_usize;
        for r in 0..replicates {
            let rk = RngKey {
                seed_root: 0xBD34_6005,
                partition: 4,
                domain: 346,
                var_group: 0,
                realization: r as u32,
                brick: 0,
            };
            let (obs, sealed) = generate_jv_world(rk, &cfg, &key).unwrap();
            let report = check_period_cost_bridge(&obs.periods[0]).unwrap();
            assert_eq!(report.status(), "explained");
            assert_eq!(report.layers, vec![DefinitionField::Ga]);
            let common = report.common.expect("explained bridge yields common cost");
            let truth = sealed.open(&key).unwrap();
            let true_cost = truth.true_100pct_cost_usd_m[0];
            let iv = common.value.interval;
            let lo_ok = true_cost.checked_cmp(iv.lo).unwrap().is_ge();
            let hi_ok = true_cost.checked_cmp(iv.hi).unwrap().is_le();
            // Verify reporter 1's recovered 100%-basis layer encloses true_cost_layer_100pct.
            let layer_reading = obs.periods[0]
                .cost_claims
                .iter()
                .find(|c| c.value.reporter == "partner_b" && c.value.layer.is_some())
                .unwrap();
            let layer_lo_100 = layer_reading
                .value
                .value
                .interval
                .lo
                .checked_div(truth.shares[1])
                .unwrap();
            let layer_hi_100 = layer_reading
                .value
                .value
                .interval
                .hi
                .checked_div(truth.shares[1])
                .unwrap();
            let true_layer = truth.true_cost_layer_100pct[0];
            let layer_ok = true_layer.checked_cmp(layer_lo_100).unwrap().is_ge()
                && true_layer.checked_cmp(layer_hi_100).unwrap().is_le();
            if lo_ok && hi_ok && layer_ok {
                covered += 1;
            }
        }
        let rec = JvRecoverySummary {
            parameter: "cost_bridge_common_and_ga_layer",
            covered,
            replicates,
        };
        assert_eq!(rec.covered, replicates);
        assert!(rec.to_ndjson().contains(r#""event":"jv_recovery""#));
    }

    #[test]
    fn test_generator_deterministic_world_digest() {
        let cfg = JvWorldConfig::synthetic_ngm(4, None);
        let key = SealKey::mint(0xBD34_6006, "jv-determinism");
        let rk1 = RngKey {
            seed_root: 0xBD34_6006,
            partition: 0,
            domain: 346,
            var_group: 0,
            realization: 7,
            brick: 0,
        };
        let rk2 = RngKey {
            realization: 8,
            ..rk1
        };
        let (w1, _) = generate_jv_world(rk1, &cfg, &key).unwrap();
        let (w1_repeat, _) = generate_jv_world(rk1, &cfg, &key).unwrap();
        let (w2, _) = generate_jv_world(rk2, &cfg, &key).unwrap();
        assert_eq!(w1.world_digest, w1_repeat.world_digest);
        assert_eq!(w1, w1_repeat);
        assert_ne!(w1.world_digest, w2.world_digest);

        let mut offset_cfg = cfg.clone();
        offset_cfg.calendar_offset_months = 6;
        let (w_off, _) = generate_jv_world(rk1, &offset_cfg, &key).unwrap();
        assert_ne!(w1.world_digest, w_off.world_digest);
        assert!(
            check_period_production(&w_off.periods[0]).is_err(),
            "non-zero fiscal calendar offset must be refused without interpolation"
        );
    }

    #[test]
    fn test_swap_reporters_metamorphic_on_generated() {
        let key = SealKey::mint(0xBD34_6007, "jv-swap-metamorphic");
        for size in [0_i128, 1, 2, 3, 4] {
            let cfg = JvWorldConfig::synthetic_ngm(
                3,
                if size == 0 {
                    None
                } else {
                    Some(JvMisreport {
                        reporter: 0,
                        period_index: 1,
                        size,
                    })
                },
            );
            let rk = RngKey {
                seed_root: 0xBD34_6007,
                partition: 5,
                domain: 346,
                var_group: size as u32,
                realization: 0,
                brick: 0,
            };
            let (obs, _) = generate_jv_world(rk, &cfg, &key).unwrap();
            for p in &obs.periods {
                let r_orig = mirror::compare(&p.production_claims).unwrap();
                let swapped = [
                    p.production_claims[1].clone(),
                    p.production_claims[0].clone(),
                ];
                let r_swap = mirror::compare(&swapped).unwrap();
                assert_eq!(
                    matches!(r_orig.verdict, MirrorVerdict::Conflict { .. }),
                    matches!(r_swap.verdict, MirrorVerdict::Conflict { .. }),
                    "swapping reporters must preserve conflict verdict (size={size})"
                );
                assert_eq!(
                    matches!(r_orig.verdict, MirrorVerdict::Consistent { .. }),
                    matches!(r_swap.verdict, MirrorVerdict::Consistent { .. }),
                    "swapping reporters must preserve consistent verdict (size={size})"
                );
            }
        }
    }

    #[test]
    fn test_restate_at_100pct_metamorphic_on_generated() {
        let key = SealKey::mint(0xBD34_6008, "jv-restate-metamorphic");
        for size in [0_i128, 1, 2, 3, 4] {
            let cfg = JvWorldConfig::synthetic_ngm(
                3,
                if size == 0 {
                    None
                } else {
                    Some(JvMisreport {
                        reporter: 0,
                        period_index: 0,
                        size,
                    })
                },
            );
            let rk = RngKey {
                seed_root: 0xBD34_6008,
                partition: 6,
                domain: 346,
                var_group: size as u32,
                realization: 0,
                brick: 0,
            };
            let (obs, _) = generate_jv_world(rk, &cfg, &key).unwrap();
            for p in &obs.periods {
                let r_orig = mirror::compare(&p.production_claims).unwrap();
                let restated: Vec<Claim<MirrorReading>> = p
                    .production_claims
                    .iter()
                    .enumerate()
                    .map(|(idx, c)| {
                        let s = cfg.shares[idx];
                        let iv_attr = c.value.quantity.interval;
                        let iv_full = Interval {
                            lo: iv_attr.lo.checked_div(s).unwrap(),
                            hi: iv_attr.hi.checked_div(s).unwrap(),
                            lo_strict: false,
                            hi_strict: false,
                        };
                        build_production_claim(
                            &obs.asset,
                            &c.value.reporter,
                            p.period,
                            &c.value.perimeter,
                            Ownership::Full,
                            iv_full,
                            (idx as u8) + 21,
                        )
                    })
                    .collect();
                let r_full = mirror::compare(&restated).unwrap();
                assert_eq!(
                    matches!(r_orig.verdict, MirrorVerdict::Conflict { .. }),
                    matches!(r_full.verdict, MirrorVerdict::Conflict { .. }),
                    "100% restatement must preserve conflict verdict (size={size})"
                );
                assert_eq!(
                    matches!(r_orig.verdict, MirrorVerdict::Consistent { .. }),
                    matches!(r_full.verdict, MirrorVerdict::Consistent { .. }),
                    "100% restatement must preserve consistent verdict (size={size})"
                );
            }
        }
    }

    #[test]
    fn test_generator_truth_not_visible_to_checker() {
        let cfg = JvWorldConfig::synthetic_ngm(2, None);
        let owner_key = SealKey::mint(0xBD34_6009, "jv-truth-isolation");
        let wrong_key = SealKey::mint(0xDEAD_BEEF, "jv-wrong-harness");
        let rk = RngKey {
            seed_root: 0xBD34_6009,
            partition: 7,
            domain: 346,
            var_group: 0,
            realization: 0,
            brick: 0,
        };
        let (checker_input, sealed_truth) = generate_jv_world(rk, &cfg, &owner_key).unwrap();
        // Checker consumes only `JvCheckerInput` (no truth fields); wrong key cannot unseal truth.
        assert!(sealed_truth.open(&wrong_key).is_err());
        let report = check_period_production(&checker_input.periods[0]).unwrap();
        assert!(matches!(report.verdict, MirrorVerdict::Consistent { .. }));
        // Only the holder of owner_key can open the sealed truth post-hoc.
        let truth = sealed_truth.open(&owner_key).unwrap();
        assert_eq!(truth.true_100pct_production.len(), 2);
    }
}
