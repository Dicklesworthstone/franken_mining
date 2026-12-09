//! DESIGN (BD-161, BD-344): rolling-origin predictions of declared linear bias contrasts.
//! Determinism: DeterministicPerIsa (the existing hierarchical Gaussian posterior owner).
//!
//! Each origin starts from the same declared prior and admits only physically historical observations
//! available and committed at that origin. Every admitted root, including the model and prediction recipe,
//! must pass the existing complete temporal-cone check. Outcomes are deliberately absent from this API.
//! These conditional predictions do not prove that supplied clocks or histories are authentic, establish
//! site calibration, attribute confounded biases, or authorize applying an F-factor as a multiplier.

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::dag::{CheckedCone, ConeCut, TemporalGraph};
use fmine_core::{Digest32, Encoder, ObjectId, blake3_hash, det};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_time::{QuadTemporalStamp, ValidTime};
use fmine_units::{Neutral, Qty};

use super::{
    BiasObservation, HierarchicalBiasRequest, HierarchicalBiasResult, HierarchicalGroupPrior,
    MAX_HIERARCHICAL_PARAMS, NodeBiasSpec, fit_hierarchical_bias_posteriors,
};
use crate::{Probability, ReconError, VarianceUnit};

/// Most origins admitted in a single bounded replay.
pub const MAX_ORIGINS: usize = 128;
/// Most historical observation rows supplied to one replay.
pub const MAX_OBSERVATIONS: usize = 4096;

/// Common prior and model declarations, with no observations or outcomes hidden in the request.
#[derive(Clone, Debug, PartialEq)]
pub struct HindcastModel {
    /// Temporal root covering all priors, fitted parameters and model-selection inputs.
    pub root: ObjectId,
    /// Central predictive interval level, strictly between zero and one.
    pub confidence_level: Qty<Probability>,
    /// Retained investigation safeguard; this operation never applies a posterior update.
    pub surprise_alarm_active: bool,
    pub groups: Vec<HierarchicalGroupPrior>,
    pub nodes: Vec<NodeBiasSpec>,
}

/// One historical observation with its supplied four clocks and complete ancestry root.
#[derive(Clone, Debug, PartialEq)]
pub struct DatedBiasObservation {
    pub root: ObjectId,
    pub stamp: QuadTemporalStamp,
    pub observation: BiasObservation,
}

/// A future scalar contrast in the same declared units as the model's observations.
#[derive(Clone, Debug, PartialEq)]
pub struct PredictionTarget {
    pub id: String,
    /// Root covering the target operator, error scale and all recipe-selection inputs.
    pub root: ObjectId,
    pub physical_window: ValidTime,
    pub terms: Vec<(String, Qty<Neutral>)>,
    /// Known future observation noise, independent of the fitted history, strictly positive.
    pub observation_sd: Qty<Neutral>,
}

/// One explicit historical decision cut and the prediction it is allowed to make.
#[derive(Clone, Debug, PartialEq)]
pub struct HindcastOrigin {
    pub id: String,
    pub cut: ConeCut,
    pub target: PredictionTarget,
}

/// A row actually used at an origin, with the checked temporal ancestry digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmittedObservation {
    pub label: String,
    pub root: ObjectId,
    pub cone_digest: Digest32,
}

/// A conditional Gaussian forecast made without an outcome input.
#[derive(Clone, Debug, PartialEq)]
pub struct FrozenBiasForecast {
    pub origin_id: String,
    pub target_id: String,
    pub origin_cut_ns: i64,
    pub physical_window: ValidTime,
    pub mean: Qty<Neutral>,
    pub standard_deviation: Qty<Neutral>,
    pub parameter_variance: Qty<VarianceUnit>,
    pub observation_variance: Qty<VarianceUnit>,
    pub lower: Qty<Neutral>,
    pub upper: Qty<Neutral>,
    pub confidence_level: Qty<Probability>,
    /// Fixed prior predictive baseline, with the same target operator and future noise.
    pub prior_mean: Qty<Neutral>,
    pub prior_standard_deviation: Qty<Neutral>,
    pub prior_parameter_variance: Qty<VarianceUnit>,
    pub prior_lower: Qty<Neutral>,
    pub prior_upper: Qty<Neutral>,
    pub admitted_observations: Vec<AdmittedObservation>,
    /// Diagnostic only: deliberately excluded from `digest` so future append/delete cannot rewrite it.
    pub withheld_observations: usize,
    pub posterior: HierarchicalBiasResult,
    /// Binds admitted numerical inputs, stamps, checked ancestry, target, origin and prediction.
    pub digest: Digest32,
}

fn invalid(field: &str, detail: impl Into<String>) -> ReconError {
    ReconError::invalid(field, detail)
}

fn temporal(detail: impl Into<String>) -> ReconError {
    Refusal::new(RefusalCode::TemporalConeViolation110, detail).into()
}

fn label(field: &str, value: &str) -> Result<(), ReconError> {
    if value.is_empty()
        || value.len() > 256
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        return Err(invalid(
            field,
            "needs 1–256 bytes without edge whitespace or controls",
        ));
    }
    Ok(())
}

fn ordered_terms(
    terms: &[(String, Qty<Neutral>)],
) -> Result<Vec<(String, Qty<Neutral>)>, ReconError> {
    if terms.is_empty() || terms.len() > MAX_HIERARCHICAL_PARAMS {
        return Err(invalid("hindcast.terms", "empty or excessive operator"));
    }
    let mut seen = BTreeMap::new();
    for (node, value) in terms {
        label("hindcast.terms.node", node)?;
        if !value.value().is_finite() || seen.insert(node.clone(), *value).is_some() {
            return Err(invalid(
                "hindcast.terms",
                "non-finite coefficient or repeated node",
            ));
        }
    }
    if seen.values().all(|v| v.value() == 0.0) {
        return Err(invalid("hindcast.terms", "all-zero operator"));
    }
    Ok(seen.into_iter().collect())
}

fn check_cone(
    graph: &TemporalGraph,
    root: ObjectId,
    cut: &ConeCut,
) -> Result<CheckedCone, ReconError> {
    graph.check(root, cut).map_err(|e| e.refusal().into())
}

/// Fit independently at every origin and freeze a future linear Gaussian prediction.
///
/// Model and target ancestry must be known at every origin. Observations are retained only when their
/// entire physical window has ended, their availability is at or before the cut, and its anchor holds
/// their commit. An admitted observation's graph record and effective availability must exactly match its
/// stamp. A late ancestor refuses the fold; it is never silently dropped to improve the fit.
///
/// Origins return in ascending `(decision_ns, id)` order; admitted observations and operator terms have
/// canonical label/node order. Each fold refits the common prior, preventing earlier data being counted
/// twice through a carried posterior. Positive `observation_sd` makes this a predictive interval for a
/// noisy future observation, rather than a parameter credible interval. All declared errors are Gaussian
/// and independent across historical rows and from the future observation.
pub fn freeze_rolling_origins(
    model: &HindcastModel,
    observations: &[DatedBiasObservation],
    origins: &[HindcastOrigin],
    graph: &TemporalGraph,
) -> Result<Vec<FrozenBiasForecast>, ReconError> {
    if origins.is_empty() || origins.len() > MAX_ORIGINS || observations.len() > MAX_OBSERVATIONS {
        return Err(invalid(
            "hindcast",
            "origin or observation population exceeds its bound",
        ));
    }
    if model.groups.len() + model.nodes.len() > MAX_HIERARCHICAL_PARAMS {
        return Err(invalid(
            "hindcast.model",
            "too many hierarchical parameters",
        ));
    }
    let mut names = BTreeSet::new();
    let mut roots = BTreeSet::new();
    for row in observations {
        label("hindcast.observation", &row.observation.label)?;
        if !names.insert(row.observation.label.as_str()) || !roots.insert(row.root) {
            return Err(invalid(
                "hindcast.observations",
                "repeated label or evidence root",
            ));
        }
    }
    names.clear();
    for origin in origins {
        label("hindcast.origin", &origin.id)?;
        label("hindcast.target", &origin.target.id)?;
        if !names.insert(origin.id.as_str()) {
            return Err(invalid("hindcast.origins", "repeated origin identifier"));
        }
    }
    let mut ordered: Vec<_> = origins.iter().collect();
    ordered.sort_by(|a, b| {
        a.cut
            .decision_ns
            .cmp(&b.cut.decision_ns)
            .then(a.id.cmp(&b.id))
    });
    ordered
        .into_iter()
        .map(|origin| {
            let forecast = freeze_one(model, observations.iter(), origin, graph)?;
            verify_purged_replay(model, observations, origin, graph, &forecast)?;
            Ok(forecast)
        })
        .collect()
}

/// Rebuild a fold with access only to the rows observable at the cut and their declared
/// dependencies. Select the inputs from source stamps, independently of the full run's read list.
/// Recompute the posterior from the original prior. Only the full-store withheld count may differ.
fn verify_purged_replay(
    model: &HindcastModel,
    observations: &[DatedBiasObservation],
    origin: &HindcastOrigin,
    graph: &TemporalGraph,
    full: &FrozenBiasForecast,
) -> Result<(), ReconError> {
    let mut historical = Vec::new();
    let mut pending = vec![model.root, origin.target.root];
    for row in observations {
        let stamp = &row.stamp;
        let cut = &origin.cut;
        if stamp.physical_valid_time().end_ns <= cut.decision_ns
            && stamp.availability_time() <= cut.decision_ns
            && cut
                .anchor
                .has_committed(stamp.record_time())
                .map_err(|e| temporal(e.to_string()))?
        {
            historical.push(row);
            pending.push(row.root);
        }
    }
    let mut visited = BTreeSet::new();
    let mut nodes = Vec::new();
    while let Some(id) = pending.pop() {
        if visited.insert(id) {
            let node = graph
                .node(&id)
                .ok_or_else(|| temporal(format!("missing replay input {id}")))?;
            pending.extend(node.parents.iter().copied());
            nodes.push(node.clone());
        }
    }
    let purged = TemporalGraph::new(nodes).map_err(|e| e.refusal())?;
    let replay = freeze_one(model, historical.into_iter(), origin, &purged)?;
    if replay.withheld_observations != 0
        || replay.digest != full.digest
        || replay.posterior != full.posterior
    {
        return Err(temporal(format!(
            "origin {} purged replay disagrees with full forecast ({} versus {})",
            origin.id, replay.digest, full.digest
        )));
    }
    Ok(())
}

fn freeze_one<'a>(
    model: &HindcastModel,
    observations: impl ExactSizeIterator<Item = &'a DatedBiasObservation>,
    origin: &HindcastOrigin,
    graph: &TemporalGraph,
) -> Result<FrozenBiasForecast, ReconError> {
    let window = origin.target.physical_window;
    if window.start_ns > window.end_ns || window.start_ns <= origin.cut.decision_ns {
        return Err(Refusal::new(
            RefusalCode::AssayLookahead108,
            "hindcast target must begin strictly after the origin cut and have an ordered physical window",
        ).into());
    }
    let noise = origin.target.observation_sd.value();
    if !noise.is_finite() || noise <= 0.0 || !(noise * noise).is_finite() || noise * noise == 0.0 {
        return Err(invalid(
            "hindcast.target.observation_sd",
            "needs a finite positive representable variance",
        ));
    }
    let target_terms = ordered_terms(&origin.target.terms)?;
    let model_cone = check_cone(graph, model.root, &origin.cut)?;
    let target_cone = check_cone(graph, origin.target.root, &origin.cut)?;
    let observation_count = observations.len();
    let mut admitted = Vec::new();
    for row in observations {
        if row.stamp.availability_time() > origin.cut.decision_ns
            || row.stamp.physical_valid_time().end_ns > origin.cut.decision_ns
        {
            continue;
        }
        if !row
            .stamp
            .as_of(origin.cut.decision_ns, &origin.cut.anchor)
            .map_err(|e| temporal(e.to_string()))?
        {
            continue;
        }
        let cone = check_cone(graph, row.root, &origin.cut)?;
        let node = graph
            .node(&row.root)
            .ok_or_else(|| temporal("missing admitted observation root"))?;
        if node.recorded_at.as_ref() != Some(row.stamp.record_time())
            || cone.available_at(&row.root) != Some(row.stamp.availability_time())
        {
            return Err(temporal(format!(
                "observation '{}' stamp contradicts its ancestry root",
                row.observation.label
            )));
        }
        let mut observation = row.observation.clone();
        observation.terms = ordered_terms(&observation.terms)?;
        admitted.push((row, observation, cone));
    }
    admitted.sort_by(|a, b| a.1.label.cmp(&b.1.label));
    let request = HierarchicalBiasRequest {
        evidence_cut_id: format!("rolling-origin:{}:{}", origin.id, origin.cut.decision_ns),
        surprise_alarm_active: model.surprise_alarm_active,
        confidence_level: model.confidence_level,
        groups: model.groups.clone(),
        nodes: model.nodes.clone(),
        observations: admitted.iter().map(|(_, row, _)| row.clone()).collect(),
    };
    let posterior = fit_hierarchical_bias_posteriors(&request)?;
    let k = posterior.node_ids.len();
    let mut h = vec![0.0; k];
    for (id, coefficient) in &target_terms {
        let index = posterior
            .node_ids
            .binary_search(id)
            .map_err(|_| invalid("hindcast.target.terms", format!("unknown bias node '{id}'")))?;
        h[index] = coefficient.value();
    }
    let mut mean = 0.0;
    let mut parameter_variance = 0.0;
    let mut prior_mean = 0.0;
    let mut prior_parameter_variance = 0.0;
    for i in 0..k {
        mean += h[i] * posterior.node_posteriors[i].posterior_mean.value();
        prior_mean += h[i] * posterior.node_posteriors[i].prior_mean.value();
        for j in 0..k {
            parameter_variance +=
                h[i] * posterior.node_posterior_covariance[i * k + j].value() * h[j];
            prior_parameter_variance +=
                h[i] * posterior.node_prior_covariance[i * k + j].value() * h[j];
        }
    }
    let observation_variance = noise * noise;
    let standard_deviation = det::sqrt(parameter_variance + observation_variance);
    let z = det::norm_ppf(0.5 + 0.5 * model.confidence_level.value());
    let lower = mean - z * standard_deviation;
    let upper = mean + z * standard_deviation;
    let prior_standard_deviation = det::sqrt(prior_parameter_variance + observation_variance);
    let prior_lower = prior_mean - z * prior_standard_deviation;
    let prior_upper = prior_mean + z * prior_standard_deviation;
    if ![
        mean,
        parameter_variance,
        standard_deviation,
        lower,
        upper,
        prior_mean,
        prior_parameter_variance,
        prior_standard_deviation,
        prior_lower,
        prior_upper,
    ]
    .iter()
    .all(|v| v.is_finite())
        || parameter_variance < 0.0
        || standard_deviation <= 0.0
        || prior_parameter_variance < 0.0
        || prior_standard_deviation <= 0.0
    {
        return Err(ReconError::NumericalFailure {
            detail: "hindcast predictive moments exceed the numerical domain".into(),
        });
    }
    let mut forecast = FrozenBiasForecast {
        origin_id: origin.id.clone(),
        target_id: origin.target.id.clone(),
        origin_cut_ns: origin.cut.decision_ns,
        physical_window: window,
        mean: Qty::new(mean),
        standard_deviation: Qty::new(standard_deviation),
        parameter_variance: Qty::new(parameter_variance),
        observation_variance: Qty::new(observation_variance),
        lower: Qty::new(lower),
        upper: Qty::new(upper),
        confidence_level: model.confidence_level,
        prior_mean: Qty::new(prior_mean),
        prior_standard_deviation: Qty::new(prior_standard_deviation),
        prior_parameter_variance: Qty::new(prior_parameter_variance),
        prior_lower: Qty::new(prior_lower),
        prior_upper: Qty::new(prior_upper),
        admitted_observations: admitted
            .iter()
            .map(|(row, _, cone)| AdmittedObservation {
                label: row.observation.label.clone(),
                root: row.root,
                cone_digest: cone.digest(),
            })
            .collect(),
        withheld_observations: observation_count - admitted.len(),
        posterior,
        digest: blake3_hash(&[]),
    };
    forecast.digest = forecast_digest(
        model,
        origin,
        &target_terms,
        &model_cone,
        &target_cone,
        &admitted,
        &forecast,
    );
    Ok(forecast)
}

fn put_float(e: &mut Encoder, value: f64) {
    e.put_u64(value.to_bits());
}

fn put_terms(e: &mut Encoder, terms: &[(String, Qty<Neutral>)]) {
    e.put_u64(terms.len() as u64);
    for (id, value) in terms {
        e.put_str(id);
        put_float(e, value.value());
    }
}

fn forecast_digest(
    model: &HindcastModel,
    origin: &HindcastOrigin,
    target_terms: &[(String, Qty<Neutral>)],
    model_cone: &CheckedCone,
    target_cone: &CheckedCone,
    admitted: &[(&DatedBiasObservation, BiasObservation, CheckedCone)],
    forecast: &FrozenBiasForecast,
) -> Digest32 {
    let mut e = Encoder::new_frame(*b"RHBF", 1);
    e.put_str(&origin.id);
    e.put_i64(origin.cut.decision_ns);
    e.put_fixed(model_cone.digest().as_bytes());
    e.put_fixed(target_cone.digest().as_bytes());
    put_float(&mut e, model.confidence_level.value());
    e.put_u8(u8::from(model.surprise_alarm_active));
    let mut groups: Vec<_> = model.groups.iter().collect();
    groups.sort_by(|a, b| a.group_id.cmp(&b.group_id));
    e.put_u64(groups.len() as u64);
    for group in groups {
        e.put_str(&group.group_id);
        e.put_str(group.source.as_str());
        e.put_str(group.target.as_str());
        put_float(&mut e, group.hyper_mean.value());
        put_float(&mut e, group.hyper_sd.value());
        put_float(&mut e, group.between_node_sd.value());
        e.put_str(group.refclass_id.as_ref().map_or("", |id| id.as_str()));
    }
    let mut nodes: Vec<_> = model.nodes.iter().collect();
    nodes.sort_by(|a, b| a.node_id.cmp(&b.node_id));
    e.put_u64(nodes.len() as u64);
    for node in nodes {
        e.put_str(&node.node_id);
        e.put_str(node.source.as_str());
        e.put_str(node.target.as_str());
        e.put_str(node.group_id.as_deref().unwrap_or(""));
        e.put_u8(u8::from(node.standalone_prior.is_some()));
        if let Some(prior) = node.standalone_prior {
            put_float(&mut e, prior.mean.value());
            put_float(&mut e, prior.std_dev.value());
        }
        e.put_str(node.refclass_id.as_ref().map_or("", |id| id.as_str()));
    }
    e.put_str(&origin.target.id);
    e.put_i64(origin.target.physical_window.start_ns);
    e.put_i64(origin.target.physical_window.end_ns);
    put_terms(&mut e, target_terms);
    put_float(&mut e, origin.target.observation_sd.value());
    e.put_u64(admitted.len() as u64);
    for (dated, row, cone) in admitted {
        e.put_fixed(cone.digest().as_bytes());
        e.put_str(&row.label);
        e.put_u32(row.period_index);
        put_terms(&mut e, &row.terms);
        put_float(&mut e, row.observed.value());
        put_float(&mut e, row.obs_sd.value());
        e.put_i64(dated.stamp.physical_valid_time().start_ns);
        e.put_i64(dated.stamp.physical_valid_time().end_ns);
        e.put_i64(dated.stamp.collection_time());
        e.put_i64(dated.stamp.availability_time());
    }
    for value in [
        forecast.mean.value(),
        forecast.standard_deviation.value(),
        forecast.parameter_variance.value(),
        forecast.observation_variance.value(),
        forecast.lower.value(),
        forecast.upper.value(),
        forecast.prior_mean.value(),
        forecast.prior_standard_deviation.value(),
        forecast.prior_parameter_variance.value(),
        forecast.prior_lower.value(),
        forecast.prior_upper.value(),
    ] {
        put_float(&mut e, value);
    }
    blake3_hash(&e.finish())
}

#[cfg(test)]
mod tests;
